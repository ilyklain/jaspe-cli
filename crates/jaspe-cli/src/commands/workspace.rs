use anyhow::Result;
use jaspe_core::CoreError;
use jaspe_utils::time::format_relative;
use jaspe_workspace::ProjectState;
use serde_json::json;

use crate::app::{App, SilentExit};
use crate::cli::WorkspaceCommand;

pub fn run(app: &App, command: WorkspaceCommand) -> Result<()> {
    let ui = &app.ui;
    let store = app.ctx.workspace_store();
    match command {
        WorkspaceCommand::Init { name, description } => {
            let workspace = store.init(&name, &description).map_err(CoreError::from)?;
            ui.ok(format!("Created workspace {}", ui.bold(&workspace.name)));
            ui.hint("add projects with `jaspe workspace add <path>`");
            Ok(())
        }
        WorkspaceCommand::Add {
            path,
            name,
            workspace,
        } => {
            let mut file = store
                .resolve(workspace.as_deref())
                .map_err(CoreError::from)?;
            let record = store
                .add(&mut file, &app.absolute(&path), name.as_deref())
                .map_err(CoreError::from)?;
            ui.ok(format!(
                "Added {} to {} {}",
                ui.bold(&record.name),
                file.name,
                ui.dim(format!("({})", record.kind))
            ));
            Ok(())
        }
        WorkspaceCommand::List { workspace, all } => {
            if all {
                let names = store.names().map_err(CoreError::from)?;
                let active = store.active_name().map_err(CoreError::from)?;
                if ui.is_json() {
                    return ui.json(&json!({"active": active, "workspaces": names}));
                }
                ui.header("Workspaces");
                if names.is_empty() {
                    ui.note("No workspaces yet. Create one with `jaspe workspace init <name>`.");
                }
                for name in names {
                    let marker = if active.as_deref() == Some(name.as_str()) {
                        ui.accent("*")
                    } else {
                        " ".to_string()
                    };
                    ui.line(format!("{marker} {name}"));
                }
                return Ok(());
            }
            let file = store
                .resolve(workspace.as_deref())
                .map_err(CoreError::from)?;
            let statuses = store.statuses(&file);
            if ui.is_json() {
                return ui.json(&json!({
                    "workspace": file.name,
                    "projects": statuses.iter().map(|s| json!({
                        "name": s.record.name,
                        "path": s.record.path,
                        "kind": s.record.kind,
                        "state": match &s.state {
                            ProjectState::Ok => "ok".to_string(),
                            ProjectState::Missing => "missing".to_string(),
                            ProjectState::Moved(to) => format!("moved:{}", to.display()),
                        },
                    })).collect::<Vec<_>>(),
                }));
            }
            ui.header("Workspace");
            ui.kv(&[
                ("Name", ui.bold(&file.name)),
                ("Projects", statuses.len().to_string()),
            ]);
            ui.blank();
            if statuses.is_empty() {
                ui.note("No projects yet. Add one with `jaspe workspace add <path>`.");
                return Ok(());
            }
            let mut problems = Vec::new();
            let rows: Vec<Vec<String>> = statuses
                .iter()
                .map(|s| {
                    let state = match &s.state {
                        ProjectState::Ok => ui.good("ok"),
                        ProjectState::Missing => {
                            problems.push(format!("{} is missing: {}", s.record.name, s.record.path.display()));
                            ui.bad("missing")
                        }
                        ProjectState::Moved(to) => {
                            problems.push(format!(
                                "{} looks like it moved to {}; run `jaspe workspace relocate {} {}`",
                                s.record.name,
                                to.display(),
                                s.record.name,
                                to.display()
                            ));
                            ui.warn_text("moved")
                        }
                    };
                    vec![
                        s.record.name.clone(),
                        s.record.kind.clone(),
                        state,
                        s.record.last_opened.map(format_relative).unwrap_or_else(|| ui.dim("never")),
                        ui.dim(s.record.path.display()),
                    ]
                })
                .collect();
            ui.table(&["Project", "Kind", "State", "Opened", "Path"], &rows);
            if !problems.is_empty() {
                ui.blank();
                for problem in &problems {
                    ui.warn(problem);
                }
            }
            Ok(())
        }
        WorkspaceCommand::Open {
            name,
            editor,
            workspace,
        } => {
            let mut file = store
                .resolve(workspace.as_deref())
                .map_err(CoreError::from)?;
            let path = store.open_path(&mut file, &name).map_err(CoreError::from)?;
            if !editor {
                ui.print(path.display());
                return Ok(());
            }
            let Some(editor) = app
                .ctx
                .global
                .cli
                .editor
                .clone()
                .or_else(|| std::env::var("EDITOR").ok())
            else {
                return Err(
                    jaspe_utils::error::UsageError::new("no editor is configured")
                        .with_hint("run `jaspe config set cli.editor code` or set $EDITOR")
                        .into(),
                );
            };
            let mut words = editor.split_whitespace();
            let program = words.next().unwrap_or("code");
            let status = std::process::Command::new(
                jaspe_utils::process::find_executable(program).unwrap_or_else(|| program.into()),
            )
            .args(words)
            .arg(&path)
            .status()
            .map_err(|err| CoreError::Invalid(format!("could not start `{editor}`: {err}")))?;
            if status.success() {
                Ok(())
            } else {
                Err(SilentExit(status.code().unwrap_or(1)).into())
            }
        }
        WorkspaceCommand::Remove { name, workspace } => {
            let mut file = store
                .resolve(workspace.as_deref())
                .map_err(CoreError::from)?;
            store.remove(&mut file, &name).map_err(CoreError::from)?;
            ui.ok(format!(
                "Removed {name} from {} (files are untouched)",
                file.name
            ));
            Ok(())
        }
        WorkspaceCommand::Use { name } => {
            store.set_active(&name).map_err(CoreError::from)?;
            ui.ok(format!("Active workspace is now {}", ui.bold(&name)));
            Ok(())
        }
        WorkspaceCommand::Relocate {
            name,
            path,
            workspace,
        } => {
            let mut file = store
                .resolve(workspace.as_deref())
                .map_err(CoreError::from)?;
            let record = store
                .relocate(&mut file, &name, &app.absolute(&path))
                .map_err(CoreError::from)?;
            ui.ok(format!(
                "{} now points to {}",
                ui.bold(&record.name),
                record.path.display()
            ));
            Ok(())
        }
    }
}
