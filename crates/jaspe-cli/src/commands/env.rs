use anyhow::Result;
use jaspe_core::envs;
use jaspe_core::envs::EnvTarget;
use jaspe_runtime::environment::ExportFormat;
use jaspe_utils::error::UsageError;
use serde_json::json;

use crate::app::{App, SilentExit, parse_pairs};
use crate::cli::EnvCommand;

fn target(profile: Option<String>) -> EnvTarget {
    match profile {
        Some(name) => EnvTarget::Profile(name),
        None => EnvTarget::File,
    }
}

pub fn run(app: &App, command: EnvCommand) -> Result<()> {
    let ui = &app.ui;
    let handle = app.project()?;
    match command {
        EnvCommand::List { profile, reveal } => {
            let rows = envs::list(&handle, profile.as_deref(), reveal)?;
            let active = envs::resolved_profile(&handle, profile.as_deref())?;
            if ui.is_json() {
                return ui.json(&json!({
                    "profile": active,
                    "variables": rows.iter().map(|r| json!({"key": r.key, "value": r.value, "source": r.source, "sensitive": r.sensitive})).collect::<Vec<_>>(),
                }));
            }
            ui.header("Environment");
            ui.kv(&[("Profile", active.unwrap_or_else(|| ui.dim("none")))]);
            ui.blank();
            if rows.is_empty() {
                ui.note("No variables defined. Add one with `jaspe env set KEY=VALUE`.");
                return Ok(());
            }
            let table: Vec<Vec<String>> = rows
                .iter()
                .map(|r| vec![r.key.clone(), r.value.clone(), ui.dim(&r.source)])
                .collect();
            ui.table(&["Key", "Value", "Source"], &table);
            Ok(())
        }
        EnvCommand::Set {
            assignments,
            profile,
        } => {
            let pairs = parse_pairs(&assignments, "assignment")?;
            let destination = target(profile);
            for (key, value) in &pairs {
                let path = envs::set_var(&handle, key, value, &destination)?;
                ui.ok(format!(
                    "{key} set in {}",
                    jaspe_utils::fs::display_relative(&path, &handle.root)
                ));
            }
            Ok(())
        }
        EnvCommand::Unset { keys, profile } => {
            let destination = target(profile);
            let mut missing = Vec::new();
            for key in &keys {
                if envs::unset_var(&handle, key, &destination)? {
                    ui.ok(format!("{key} removed"));
                } else {
                    missing.push(key.clone());
                }
            }
            if !missing.is_empty() {
                ui.warn(format!("not defined: {}", missing.join(", ")));
            }
            Ok(())
        }
        EnvCommand::Use { name, clear } => {
            if clear {
                if envs::clear_profile(&handle)? {
                    ui.ok("Active profile cleared");
                } else {
                    ui.note("No profile was active");
                }
                return Ok(());
            }
            let Some(name) = name else {
                return Err(UsageError::new("a profile name is required")
                    .with_hint("use `jaspe env use <profile>` or `jaspe env use --clear`")
                    .into());
            };
            envs::use_profile(&handle, &name)?;
            ui.ok(format!("Active profile is now {}", ui.bold(&name)));
            Ok(())
        }
        EnvCommand::Profiles => {
            let profiles = envs::profiles(&handle)?;
            if ui.is_json() {
                return ui.json(&json!(profiles
                    .iter()
                    .map(|p| json!({"name": p.name, "variables": p.variables, "active": p.active}))
                    .collect::<Vec<_>>()));
            }
            ui.header("Environment Profiles");
            if profiles.is_empty() {
                ui.note("No profiles defined. Add `[env.profiles.<name>]` to jaspe.toml.");
                return Ok(());
            }
            let table: Vec<Vec<String>> = profiles
                .iter()
                .map(|p| {
                    vec![
                        if p.active {
                            ui.accent(&p.name)
                        } else {
                            p.name.clone()
                        },
                        p.variables.to_string(),
                        if p.active {
                            "active".to_string()
                        } else {
                            String::new()
                        },
                    ]
                })
                .collect();
            ui.table(&["Profile", "Variables", ""], &table);
            Ok(())
        }
        EnvCommand::Export { format, profile } => {
            let parsed = ExportFormat::parse(&format).ok_or_else(|| {
                UsageError::new(format!("unknown export format `{format}`"))
                    .with_hint("use dotenv, shell, powershell or json")
            })?;
            let text = envs::export(&handle, profile.as_deref(), parsed)?;
            ui.print(text.trim_end());
            Ok(())
        }
        EnvCommand::Check { profile } => {
            let missing = envs::missing_required(&handle, profile.as_deref())?;
            if ui.is_json() {
                ui.json(&json!({"ok": missing.is_empty(), "missing": missing}))?;
            } else if missing.is_empty() {
                ui.ok(format!(
                    "All {} required variables are set",
                    handle.config.env.required.len()
                ));
            } else {
                ui.error(format!(
                    "missing required variables: {}",
                    missing.join(", ")
                ));
                ui.hint("set them with `jaspe env set KEY=VALUE` or export them in your shell");
            }
            if missing.is_empty() {
                Ok(())
            } else {
                Err(SilentExit(3).into())
            }
        }
    }
}
