use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use jaspe_config::ProjectHandle;
use jaspe_config::state::ProjectState;
use jaspe_core::{Context, CoreError};
use jaspe_runtime::{RunObserver, RunOptions, TaskOutcome};
use jaspe_utils::error::UsageError;
use jaspe_utils::time::format_elapsed;

use crate::ui::Ui;

#[derive(Debug)]
pub struct SilentExit(pub i32);

impl std::fmt::Display for SilentExit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit with status {}", self.0)
    }
}

impl std::error::Error for SilentExit {}

pub struct App {
    pub ctx: Context,
    pub ui: Ui,
}

impl App {
    pub fn cwd(&self) -> &Path {
        &self.ctx.cwd
    }

    pub fn project(&self) -> Result<ProjectHandle> {
        Ok(self.ctx.project()?)
    }

    pub fn absolute(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.ctx.cwd.join(path)
        }
    }

    pub fn shell(&self) -> Option<Vec<String>> {
        self.ctx.global.cli.shell.clone()
    }

    pub fn run_options(
        &self,
        handle: &ProjectHandle,
        profile: Option<String>,
    ) -> Result<RunOptions> {
        let state = ProjectState::load(&handle.state_dir()).map_err(CoreError::from)?;
        Ok(RunOptions {
            profile,
            active_profile: state.active_env,
            default_shell: self.shell(),
            ..RunOptions::default()
        })
    }
}

pub fn parse_pairs(items: &[String], what: &str) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for item in items {
        let Some((key, value)) = item.split_once('=') else {
            return Err(UsageError::new(format!("`{item}` is not a valid {what}"))
                .with_hint("use NAME=VALUE")
                .into());
        };
        let key = key.trim();
        if key.is_empty() {
            return Err(UsageError::new(format!("`{item}` has an empty name")).into());
        }
        map.insert(key.to_string(), value.to_string());
    }
    Ok(map)
}

pub struct TaskPrinter<'a> {
    pub ui: &'a Ui,
    pub quiet_tasks: bool,
}

impl RunObserver for TaskPrinter<'_> {
    fn started(&mut self, task: &str, command: &str, _cwd: &Path) {
        if self.quiet_tasks {
            return;
        }
        self.ui.step(format!(
            "{} {}",
            self.ui.bold(task),
            self.ui.dim(format!("$ {command}"))
        ));
    }

    fn finished(&mut self, outcome: &TaskOutcome) {
        if self.quiet_tasks {
            return;
        }
        if let Some(process) = &outcome.process {
            if process.success {
                self.ui.ok(format!(
                    "{} finished in {}",
                    outcome.task,
                    format_elapsed(process.duration)
                ));
            } else {
                self.ui
                    .error(format!("{} failed ({})", outcome.task, process.describe()));
            }
        }
    }
}
