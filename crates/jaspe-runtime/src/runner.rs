use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_config::ProjectConfig;
use jaspe_config::project::TaskConfig;
use jaspe_utils::process::join_args;
use jaspe_utils::units::parse_duration;

use crate::environment::{Environment, EnvironmentRequest};
use crate::error::{RuntimeError, RuntimeResult};
use crate::exec::{OutputMode, ProcessOutcome, ProcessSpec, run};
use crate::plan::{execution_order, unknown_task};

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub profile: Option<String>,
    pub active_profile: Option<String>,
    pub overrides: BTreeMap<String, String>,
    pub extra_args: Vec<String>,
    pub output: OutputMode,
    pub dry_run: bool,
    pub skip_dependencies: bool,
    pub skip_required_check: bool,
    pub default_shell: Option<Vec<String>>,
    pub inherited_env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Success,
    DryRun,
}

#[derive(Debug, Clone)]
pub struct TaskOutcome {
    pub task: String,
    pub command: String,
    pub cwd: PathBuf,
    pub status: TaskStatus,
    pub process: Option<ProcessOutcome>,
}

pub trait RunObserver {
    fn started(&mut self, _task: &str, _command: &str, _cwd: &Path) {}
    fn finished(&mut self, _outcome: &TaskOutcome) {}
}

pub struct NoObserver;

impl RunObserver for NoObserver {}

pub struct TaskRunner<'a> {
    root: &'a Path,
    config: &'a ProjectConfig,
}

#[derive(Debug, Clone)]
pub struct ResolvedTask {
    pub name: String,
    pub command: String,
    pub cwd: PathBuf,
    pub timeout: Option<Duration>,
    pub shell: Option<Vec<String>>,
    pub env: Environment,
}

impl<'a> TaskRunner<'a> {
    pub fn new(root: &'a Path, config: &'a ProjectConfig) -> Self {
        Self { root, config }
    }

    fn resolve_cwd(&self, name: &str, task: &TaskConfig) -> RuntimeResult<PathBuf> {
        let Some(relative) = &task.cwd else {
            return Ok(self.root.to_path_buf());
        };
        let path =
            jaspe_utils::fs::safe_join(self.root, relative).map_err(|_| RuntimeError::BadCwd {
                task: name.to_string(),
                cwd: relative.clone(),
            })?;
        if !path.is_dir() {
            return Err(RuntimeError::MissingCwd {
                task: name.to_string(),
                path,
            });
        }
        Ok(path)
    }

    pub fn resolve(
        &self,
        name: &str,
        options: &RunOptions,
        extra_args: &[String],
    ) -> RuntimeResult<ResolvedTask> {
        let task = self
            .config
            .tasks
            .get(name)
            .ok_or_else(|| unknown_task(self.config, name))?;
        let env = Environment::build(EnvironmentRequest {
            root: self.root,
            config: self.config,
            profile: options.profile.as_deref().or(task.profile.as_deref()),
            active_profile: options.active_profile.as_deref(),
            task: Some((name, &task.env)),
            overrides: &options.overrides,
            inherited: options
                .inherited_env
                .clone()
                .unwrap_or_else(Environment::system),
        })?;
        let mut command = task.command.trim().to_string();
        if !extra_args.is_empty() {
            command.push(' ');
            command.push_str(&join_args(extra_args));
        }
        let timeout = match &task.timeout {
            Some(text) => Some(parse_duration(text).map_err(RuntimeError::Invalid)?),
            None => None,
        };
        Ok(ResolvedTask {
            name: name.to_string(),
            command,
            cwd: self.resolve_cwd(name, task)?,
            timeout,
            shell: task.shell.clone().or_else(|| options.default_shell.clone()),
            env,
        })
    }

    pub fn run(
        &self,
        target: &str,
        options: &RunOptions,
        observer: &mut dyn RunObserver,
    ) -> RuntimeResult<Vec<TaskOutcome>> {
        let order = if options.skip_dependencies {
            if !self.config.tasks.contains_key(target) {
                return Err(unknown_task(self.config, target));
            }
            vec![target.to_string()]
        } else {
            execution_order(self.config, target)?
        };

        let mut resolved = Vec::new();
        for name in &order {
            let extra: &[String] = if name == target {
                &options.extra_args
            } else {
                &[]
            };
            resolved.push(self.resolve(name, options, extra)?);
        }
        if !options.skip_required_check
            && !options.dry_run
            && let Some(last) = resolved.last()
        {
            last.env.ensure_required(&self.config.env.required)?;
        }

        let mut outcomes = Vec::new();
        for task in resolved {
            observer.started(&task.name, &task.command, &task.cwd);
            if options.dry_run {
                let outcome = TaskOutcome {
                    task: task.name.clone(),
                    command: task.command.clone(),
                    cwd: task.cwd.clone(),
                    status: TaskStatus::DryRun,
                    process: None,
                };
                observer.finished(&outcome);
                outcomes.push(outcome);
                continue;
            }
            let process = run(&ProcessSpec {
                script: task.command.clone(),
                shell: task.shell.clone(),
                cwd: task.cwd.clone(),
                env: task.env.overlay().clone(),
                output: options.output,
                timeout: task.timeout,
            })?;
            let outcome = TaskOutcome {
                task: task.name.clone(),
                command: task.command.clone(),
                cwd: task.cwd.clone(),
                status: TaskStatus::Success,
                process: Some(process.clone()),
            };
            observer.finished(&outcome);
            if process.timed_out {
                return Err(RuntimeError::TimedOut {
                    task: task.name,
                    seconds: task.timeout.map_or(0, |d| d.as_secs()),
                });
            }
            if !process.success {
                return Err(RuntimeError::TaskFailed {
                    task: task.name,
                    detail: process.describe(),
                    code: process.code,
                });
            }
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        started: Vec<String>,
        finished: Vec<String>,
    }

    impl RunObserver for Recorder {
        fn started(&mut self, task: &str, _: &str, _: &Path) {
            self.started.push(task.to_string());
        }
        fn finished(&mut self, outcome: &TaskOutcome) {
            self.finished.push(outcome.task.clone());
        }
    }

    fn config(text: &str) -> ProjectConfig {
        ProjectConfig::parse(
            &format!("schema_version = 1\n{text}"),
            Path::new("jaspe.toml"),
        )
        .map(|(c, _)| c)
        .unwrap()
    }

    fn capture() -> RunOptions {
        RunOptions {
            output: OutputMode::Capture,
            inherited_env: Some(Environment::system()),
            ..RunOptions::default()
        }
    }

    fn echo_env(var: &str) -> String {
        if cfg!(windows) {
            format!("echo %{var}%")
        } else {
            format!("echo ${var}")
        }
    }

    #[test]
    fn runs_dependencies_in_order_with_environment() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(&format!(
            "[env.profiles.default]\nGREETING = \"hello\"\n[tasks.prep]\ncommand = \"echo prep\"\n[tasks.main]\ncommand = \"{}\"\ndepends = [\"prep\"]\nenv = {{ TARGET = \"world\" }}\n",
            echo_env("GREETING")
        ));
        let runner = TaskRunner::new(dir.path(), &config);
        let mut recorder = Recorder::default();
        let outcomes = runner.run("main", &capture(), &mut recorder).unwrap();
        assert_eq!(recorder.started, vec!["prep", "main"]);
        assert_eq!(recorder.finished, vec!["prep", "main"]);
        assert!(
            outcomes[1]
                .process
                .as_ref()
                .unwrap()
                .stdout
                .contains("hello")
        );
    }

    #[test]
    fn working_directory_and_extra_args() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let config = config(&format!(
            "[tasks.where]\ncommand = \"{}\"\ncwd = \"sub\"\n",
            if cfg!(windows) { "cd" } else { "pwd" }
        ));
        let runner = TaskRunner::new(dir.path(), &config);
        let mut options = capture();
        options.extra_args = vec!["--flag".into()];
        let resolved = runner
            .resolve("where", &options, &options.extra_args)
            .unwrap();
        assert!(resolved.command.ends_with("--flag"));
        let mut options = capture();
        options.extra_args.clear();
        let outcomes = runner.run("where", &options, &mut NoObserver).unwrap();
        assert!(
            outcomes[0]
                .process
                .as_ref()
                .unwrap()
                .stdout
                .trim()
                .ends_with("sub")
        );
    }

    #[test]
    fn failures_stop_the_chain_and_report_codes() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(
            "[tasks.bad]\ncommand = \"exit 7\"\n[tasks.after]\ncommand = \"echo never\"\ndepends = [\"bad\"]\n",
        );
        let runner = TaskRunner::new(dir.path(), &config);
        let mut recorder = Recorder::default();
        let err = runner.run("after", &capture(), &mut recorder).unwrap_err();
        assert!(
            matches!(err, RuntimeError::TaskFailed { ref task, code: Some(7), .. } if task == "bad")
        );
        assert_eq!(recorder.started, vec!["bad"]);
    }

    #[test]
    fn cwd_must_stay_inside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let config = config("[tasks.t]\ncommand = \"echo x\"\ncwd = \"../outside\"\n");
        let err = TaskRunner::new(dir.path(), &config)
            .run("t", &capture(), &mut NoObserver)
            .unwrap_err();
        assert!(matches!(err, RuntimeError::BadCwd { .. }));
        let config =
            crate::runner::tests::config("[tasks.t]\ncommand = \"echo x\"\ncwd = \"missing\"\n");
        let err = TaskRunner::new(dir.path(), &config)
            .run("t", &capture(), &mut NoObserver)
            .unwrap_err();
        assert!(matches!(err, RuntimeError::MissingCwd { .. }));
    }

    #[test]
    fn dry_run_executes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker.txt");
        let config = config("[tasks.touch]\ncommand = \"echo hi > marker.txt\"\n");
        let mut options = capture();
        options.dry_run = true;
        let outcomes = TaskRunner::new(dir.path(), &config)
            .run("touch", &options, &mut NoObserver)
            .unwrap();
        assert_eq!(outcomes[0].status, TaskStatus::DryRun);
        assert!(!marker.exists());
    }

    #[test]
    fn required_variables_are_enforced_and_timeouts_reported() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(
            "[env]\nrequired = [\"JASPE_SURELY_UNSET_VARIABLE\"]\n[tasks.t]\ncommand = \"echo x\"\n",
        );
        let err = TaskRunner::new(dir.path(), &config)
            .run("t", &capture(), &mut NoObserver)
            .unwrap_err();
        assert!(matches!(err, RuntimeError::MissingRequired(_)));

        let config = crate::runner::tests::config(&format!(
            "[tasks.slow]\ncommand = \"{}\"\ntimeout = \"1s\"\n",
            if cfg!(windows) {
                "ping -n 30 127.0.0.1 > nul"
            } else {
                "sleep 30"
            }
        ));
        let err = TaskRunner::new(dir.path(), &config)
            .run("slow", &capture(), &mut NoObserver)
            .unwrap_err();
        assert!(matches!(err, RuntimeError::TimedOut { .. }));
    }

    #[test]
    fn unknown_task_and_missing_spawn_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let config = config("[tasks.t]\ncommand = \"definitely-not-a-real-program-xyz\"\n");
        let runner = TaskRunner::new(dir.path(), &config);
        assert!(matches!(
            runner.run("nope", &capture(), &mut NoObserver).unwrap_err(),
            RuntimeError::UnknownTask { .. }
        ));
        assert!(matches!(
            runner.run("t", &capture(), &mut NoObserver).unwrap_err(),
            RuntimeError::TaskFailed { .. }
        ));
    }
}
