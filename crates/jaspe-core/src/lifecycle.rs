use jaspe_config::ProjectHandle;
use jaspe_config::project::{ProjectConfig, TaskConfig};
use jaspe_inspector::{InspectOptions, inspect};
use jaspe_runtime::plan::unknown_task;
use jaspe_runtime::{RunObserver, RunOptions, TaskOutcome, TaskRunner};
use jaspe_utils::fs::{count_files, dir_size};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Dev,
    Build,
}

impl Lifecycle {
    pub fn name(self) -> &'static str {
        match self {
            Lifecycle::Dev => "dev",
            Lifecycle::Build => "build",
        }
    }

    pub fn action(self) -> &'static str {
        match self {
            Lifecycle::Dev => "start in development mode",
            Lifecycle::Build => "build",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    ConfiguredTask,
    ConfiguredCommand,
    NamedTask,
    Detected,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Origin::ConfiguredTask => "task from jaspe.toml",
            Origin::ConfiguredCommand => "command from jaspe.toml",
            Origin::NamedTask => "task from jaspe.toml",
            Origin::Detected => "detected from the project",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LifecyclePlan {
    pub lifecycle: Lifecycle,
    pub config: ProjectConfig,
    pub task: String,
    pub origin: Origin,
    pub command: String,
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSummary {
    pub path: String,
    pub files: u64,
    pub bytes: u64,
}

pub fn plan(handle: &ProjectHandle, lifecycle: Lifecycle) -> CoreResult<LifecyclePlan> {
    let config = &handle.config;
    let section = match lifecycle {
        Lifecycle::Dev => &config.dev,
        Lifecycle::Build => &config.build,
    };
    let name = lifecycle.name();
    let mut effective = config.clone();

    let (task, origin) = if let Some(task) = &section.task {
        if !config.tasks.contains_key(task) {
            return Err(unknown_task(config, task).into());
        }
        (task.clone(), Origin::ConfiguredTask)
    } else if let Some(command) = &section.command {
        effective
            .tasks
            .insert(name.to_string(), TaskConfig::new(command.clone()));
        (name.to_string(), Origin::ConfiguredCommand)
    } else if config.tasks.contains_key(name) {
        (name.to_string(), Origin::NamedTask)
    } else {
        let report = inspect(&handle.root, &InspectOptions::default())?;
        let detected = match lifecycle {
            Lifecycle::Dev => report.commands.dev,
            Lifecycle::Build => report.commands.build,
        };
        match detected {
            Some(command) => {
                effective
                    .tasks
                    .insert(name.to_string(), TaskConfig::new(command));
                (name.to_string(), Origin::Detected)
            }
            None => {
                return Err(CoreError::NothingToRun {
                    action: lifecycle.action(),
                    hint: format!(
                        "define one with `[{name}] command = \"...\"` in jaspe.toml, or run `jaspe init` to detect tasks"
                    ),
                });
            }
        }
    };
    let command = effective
        .tasks
        .get(&task)
        .map(|t| t.command.clone())
        .unwrap_or_default();
    Ok(LifecyclePlan {
        lifecycle,
        output: section.output.clone(),
        config: effective,
        task,
        origin,
        command,
    })
}

pub fn execute(
    handle: &ProjectHandle,
    plan: &LifecyclePlan,
    options: &RunOptions,
    observer: &mut dyn RunObserver,
) -> CoreResult<Vec<TaskOutcome>> {
    let runner = TaskRunner::new(&handle.root, &plan.config);
    Ok(runner.run(&plan.task, options, observer)?)
}

pub fn summarize_output(handle: &ProjectHandle, plan: &LifecyclePlan) -> Option<OutputSummary> {
    let relative = plan.output.as_ref()?;
    let path = handle.resolve(relative).ok()?;
    if !path.exists() {
        return None;
    }
    let (files, bytes) = if path.is_dir() {
        (count_files(&path).ok()?, dir_size(&path).ok()?)
    } else {
        (1, std::fs::metadata(&path).ok()?.len())
    };
    Some(OutputSummary {
        path: relative.clone(),
        files,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::project::PROJECT_FILE;

    fn handle(dir: &std::path::Path, toml: &str) -> ProjectHandle {
        std::fs::write(dir.join(PROJECT_FILE), toml).unwrap();
        ProjectHandle::load(dir).unwrap()
    }

    #[test]
    fn configured_task_wins() {
        let dir = tempfile::tempdir().unwrap();
        let h = handle(
            dir.path(),
            "[project]\nname = \"p\"\n[dev]\ntask = \"serve\"\n[tasks.serve]\ncommand = \"echo hi\"\n[tasks.dev]\ncommand = \"echo other\"\n",
        );
        let plan = plan(&h, Lifecycle::Dev).unwrap();
        assert_eq!(plan.task, "serve");
        assert_eq!(plan.origin, Origin::ConfiguredTask);
    }

    #[test]
    fn command_and_named_task_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let h = handle(
            dir.path(),
            "[project]\nname = \"p\"\n[build]\ncommand = \"echo built\"\noutput = \"dist\"\n",
        );
        let plan = plan(&h, Lifecycle::Build).unwrap();
        assert_eq!(plan.origin, Origin::ConfiguredCommand);
        assert_eq!(plan.command, "echo built");
        assert_eq!(plan.output.as_deref(), Some("dist"));

        let h = handle(
            dir.path(),
            "[project]\nname = \"p\"\n[tasks.dev]\ncommand = \"echo d\"\n",
        );
        assert_eq!(
            super::plan(&h, Lifecycle::Dev).unwrap().origin,
            Origin::NamedTask
        );
    }

    #[test]
    fn detection_and_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let h = handle(dir.path(), "[project]\nname = \"p\"\n");
        let plan = plan(&h, Lifecycle::Build).unwrap();
        assert_eq!(plan.origin, Origin::Detected);
        assert!(plan.command.contains("cargo build"));

        let empty = tempfile::tempdir().unwrap();
        let h = handle(empty.path(), "[project]\nname = \"p\"\n");
        assert!(matches!(
            super::plan(&h, Lifecycle::Dev),
            Err(CoreError::NothingToRun { .. })
        ));
    }

    #[test]
    fn missing_configured_task_is_rejected_when_loading() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(PROJECT_FILE),
            "[project]\nname = \"p\"\n[dev]\ntask = \"nope\"\n",
        )
        .unwrap();
        assert!(ProjectHandle::load(dir.path()).is_err());
    }
}
