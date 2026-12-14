use anyhow::Result;
use jaspe_core::gitops::Git;
use jaspe_utils::error::UsageError;
use serde_json::json;

use crate::app::App;
use crate::cli::GitCommand;

const DEFAULT_IGNORE: &str = "node_modules/\ntarget/\ndist/\nbuild/\n.next/\n.venv/\n__pycache__/\n.env\n.env.local\n.jaspe/\n.DS_Store\n";

pub fn run(app: &App, command: GitCommand) -> Result<()> {
    let ui = &app.ui;
    let dir = app
        .ctx
        .optional_project()?
        .map(|handle| handle.root)
        .unwrap_or_else(|| app.cwd().to_path_buf());
    let git = Git::new(&dir);
    match command {
        GitCommand::Init { branch, no_ignore } => {
            let created = git.init(
                &branch,
                if no_ignore {
                    None
                } else {
                    Some(DEFAULT_IGNORE)
                },
            )?;
            if created {
                ui.ok(format!("Initialised a repository on branch {branch}"));
            } else {
                ui.note("Already a git repository");
            }
            Ok(())
        }
        GitCommand::Status => {
            let status = git.status()?;
            if ui.is_json() {
                return ui.json(&status);
            }
            ui.header("Git");
            let branch = status
                .branch
                .clone()
                .unwrap_or_else(|| ui.dim("detached HEAD"));
            let mut rows = vec![("Branch", ui.bold(branch))];
            if let Some(upstream) = &status.upstream {
                rows.push((
                    "Upstream",
                    format!(
                        "{upstream} {}",
                        ui.dim(format!(
                            "(ahead {}, behind {})",
                            status.ahead, status.behind
                        ))
                    ),
                ));
            }
            rows.push((
                "Working tree",
                if status.is_clean() {
                    ui.good("clean")
                } else {
                    format!(
                        "{} staged, {} modified, {} untracked{}",
                        status.staged,
                        status.modified,
                        status.untracked,
                        if status.conflicted > 0 {
                            format!(", {} conflicted", status.conflicted)
                        } else {
                            String::new()
                        }
                    )
                },
            ));
            ui.kv(&rows);
            Ok(())
        }
        GitCommand::Branch { name, switch } => match name {
            Some(name) => {
                git.create_branch(&name, switch)?;
                ui.ok(if switch {
                    format!("Created and switched to {name}")
                } else {
                    format!("Created {name}")
                });
                Ok(())
            }
            None => {
                let branches = git.branches()?;
                if ui.is_json() {
                    return ui.json(&branches);
                }
                for branch in branches {
                    if branch.current {
                        ui.print(format!("{} {}", ui.accent("*"), ui.bold(&branch.name)));
                    } else {
                        ui.print(format!("  {}", branch.name));
                    }
                }
                Ok(())
            }
        },
        GitCommand::Switch { name } => {
            git.switch(&name)?;
            ui.ok(format!("Switched to {name}"));
            Ok(())
        }
        GitCommand::Commit { message, all } => {
            let name = app.ctx.user_name();
            let email = app.ctx.user_email();
            let identity = if !name.is_empty() && !email.is_empty() {
                Some((name.as_str(), email.as_str()))
            } else {
                None
            };
            let hash = git.commit(&message, all, identity)?;
            ui.ok(format!("Committed {}", ui.bold(hash)));
            Ok(())
        }
        GitCommand::Log { count } => {
            let entries = git.log(count)?;
            if ui.is_json() {
                return ui.json(&entries);
            }
            if entries.is_empty() {
                ui.note("No commits yet");
            }
            for entry in entries {
                ui.print(format!(
                    "{} {} {}",
                    ui.accent(&entry.hash),
                    entry.subject,
                    ui.dim(format!("{} · {}", entry.author, entry.when))
                ));
            }
            Ok(())
        }
        GitCommand::Sync { push } => {
            let spinner = ui.spinner("Syncing with the remote");
            let report = git.sync(push)?;
            spinner.clear();
            if ui.is_json() {
                return ui.json(&report);
            }
            ui.ok(format!(
                "{}: {}{}",
                report.branch,
                if report.pulled {
                    format!("pulled {} commit(s)", report.behind_before)
                } else {
                    "already up to date".to_string()
                },
                if report.pushed {
                    format!(", pushed {} commit(s)", report.ahead_before)
                } else {
                    String::new()
                }
            ));
            Ok(())
        }
        GitCommand::Prune { dry_run, yes } => {
            let merged = git.merged_branches()?;
            if merged.is_empty() {
                ui.ok("No merged branches to delete");
                return Ok(());
            }
            ui.section("Merged branches");
            ui.bullets(&merged);
            if dry_run {
                return Ok(());
            }
            if !ui.confirm(&format!("Delete {} branch(es)?", merged.len()), false, yes)? {
                ui.note("cancelled");
                return Ok(());
            }
            for branch in &merged {
                git.delete_branch(branch)?;
            }
            ui.ok(format!("Deleted {} branch(es)", merged.len()));
            Ok(())
        }
        GitCommand::Ignore { patterns } => {
            if patterns.iter().any(|p| p.trim().is_empty()) {
                return Err(UsageError::new("patterns cannot be empty").into());
            }
            let added = git.ignore(&patterns)?;
            if added.is_empty() {
                ui.note("All patterns were already ignored");
            } else {
                ui.ok(format!("Added to .gitignore: {}", added.join(", ")));
            }
            let _ = json!(null);
            Ok(())
        }
    }
}
