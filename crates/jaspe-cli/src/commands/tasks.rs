use anyhow::Result;
use jaspe_runtime::TaskRunner;
use jaspe_runtime::environment::parse_assignment;
use jaspe_utils::time::format_elapsed;
use serde_json::json;

use crate::app::{App, TaskPrinter};
use crate::cli::RunTaskArgs;

pub fn run(app: &App, args: RunTaskArgs) -> Result<()> {
    let ui = &app.ui;
    let handle = app.project()?;

    let Some(task) = args.task.clone() else {
        return list(app, &handle);
    };

    let mut options = app.run_options(&handle, args.env.clone())?;
    options.extra_args = args.args.clone();
    options.dry_run = args.dry_run;
    options.skip_dependencies = args.no_deps;
    for assignment in &args.overrides {
        let (key, value) = parse_assignment(assignment).map_err(jaspe_core::CoreError::from)?;
        options.overrides.insert(key, value);
    }

    if !ui.is_json() {
        ui.header("Task Runner");
        let config_task = handle.config.tasks.get(&task);
        let mut rows = vec![
            ("Project", ui.bold(&handle.config.project.name)),
            ("Task", task.clone()),
        ];
        if let Some(found) = config_task {
            rows.push(("Command", found.command.clone()));
            if !found.depends.is_empty() {
                rows.push(("Depends on", found.depends.join(", ")));
            }
        }
        ui.kv(&rows);
        ui.blank();
    }

    let runner = TaskRunner::new(&handle.root, &handle.config);
    let started = std::time::Instant::now();
    let mut printer = TaskPrinter {
        ui,
        quiet_tasks: ui.is_json(),
    };
    let outcomes = runner
        .run(&task, &options, &mut printer)
        .map_err(jaspe_core::CoreError::from)?;
    let elapsed = started.elapsed();

    if ui.is_json() {
        return ui.json(&json!({
            "task": task,
            "dry_run": args.dry_run,
            "seconds": elapsed.as_secs_f64(),
            "ran": outcomes.iter().map(|o| json!({"task": o.task, "command": o.command})).collect::<Vec<_>>(),
        }));
    }
    if args.dry_run {
        ui.note("dry run: nothing was executed");
    } else {
        ui.ok(format!("{task} completed in {}", format_elapsed(elapsed)));
    }
    Ok(())
}

fn list(app: &App, handle: &jaspe_config::ProjectHandle) -> Result<()> {
    let ui = &app.ui;
    let tasks = &handle.config.tasks;
    if ui.is_json() {
        return ui.json(&json!(
            tasks
                .iter()
                .map(|(name, t)| json!({
                    "name": name,
                    "command": t.command,
                    "description": t.description,
                    "depends": t.depends,
                }))
                .collect::<Vec<_>>()
        ));
    }
    ui.header("Tasks");
    if tasks.is_empty() {
        ui.note(
            "No tasks defined. Add a `[tasks.<name>]` table to jaspe.toml, or run `jaspe init`.",
        );
        return Ok(());
    }
    let rows: Vec<Vec<String>> = tasks
        .iter()
        .map(|(name, task)| {
            vec![
                name.clone(),
                task.description.clone().unwrap_or_default(),
                ui.dim(&task.command),
            ]
        })
        .collect();
    ui.table(&["Task", "Description", "Command"], &rows);
    ui.blank();
    ui.hint("run one with `jaspe run <task>`");
    Ok(())
}
