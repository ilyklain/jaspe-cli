use anyhow::Result;
use jaspe_core::lifecycle::{Lifecycle, execute, plan, summarize_output};
use jaspe_utils::time::format_elapsed;
use jaspe_utils::units::format_bytes;
use serde_json::json;

use crate::app::{App, TaskPrinter};
use crate::cli::RunLifecycleArgs;

pub fn run(app: &App, lifecycle: Lifecycle, args: RunLifecycleArgs) -> Result<()> {
    let ui = &app.ui;
    let handle = app.project()?;
    let plan = plan(&handle, lifecycle)?;

    let mut options = app.run_options(&handle, args.env.clone())?;
    options.extra_args = args.args.clone();
    options.dry_run = args.dry_run;

    let title = match lifecycle {
        Lifecycle::Dev => "Development",
        Lifecycle::Build => "Build",
    };
    if !ui.is_json() {
        ui.header(title);
        let mut rows = vec![
            ("Project", ui.bold(&handle.config.project.name)),
            ("Task", plan.task.clone()),
            ("Command", plan.command.clone()),
            ("Source", ui.dim(plan.origin.label())),
        ];
        if let Some(profile) = args.env.as_ref().or(options.active_profile.as_ref()) {
            rows.push(("Profile", profile.clone()));
        }
        ui.kv(&rows);
        ui.blank();
    }

    let started = std::time::Instant::now();
    let mut printer = TaskPrinter {
        ui,
        quiet_tasks: ui.is_json(),
    };
    let outcomes = execute(&handle, &plan, &options, &mut printer)?;
    let elapsed = started.elapsed();

    let summary = if lifecycle == Lifecycle::Build && !args.dry_run {
        summarize_output(&handle, &plan)
    } else {
        None
    };

    if ui.is_json() {
        return ui.json(&json!({
            "task": plan.task,
            "command": plan.command,
            "dry_run": args.dry_run,
            "seconds": elapsed.as_secs_f64(),
            "output": summary.as_ref().map(|s| json!({"path": s.path, "files": s.files, "bytes": s.bytes})),
            "tasks": outcomes.iter().map(|o| &o.task).collect::<Vec<_>>(),
        }));
    }
    if args.dry_run {
        ui.note("dry run: nothing was executed");
        return Ok(());
    }
    match lifecycle {
        Lifecycle::Dev => ui.ok(format!(
            "Development session ended after {}",
            format_elapsed(elapsed)
        )),
        Lifecycle::Build => {
            ui.ok(format!("Build finished in {}", format_elapsed(elapsed)));
            if let Some(summary) = summary {
                ui.kv(&[(
                    "Output",
                    format!(
                        "{} {}",
                        summary.path,
                        ui.dim(format!(
                            "{} files, {}",
                            summary.files,
                            format_bytes(summary.bytes)
                        ))
                    ),
                )]);
            }
        }
    }
    Ok(())
}
