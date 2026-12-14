use anyhow::Result;
use jaspe_core::clean::{CleanOptions, EntryKind, execute, plan};
use jaspe_utils::units::format_bytes;
use serde_json::json;

use crate::app::App;
use crate::cli::CleanArgs;

pub fn run(app: &App, args: CleanArgs) -> Result<()> {
    let ui = &app.ui;
    let handle = app.project()?;
    let plan = plan(
        &handle,
        &CleanOptions {
            include_deps: args.deps,
            extra_paths: args.paths.clone(),
        },
    )?;

    if ui.is_json() && args.dry_run {
        return ui.json(&json!({
            "dry_run": true,
            "entries": plan.entries.iter().map(|e| json!({"path": e.relative, "bytes": e.bytes, "files": e.files})).collect::<Vec<_>>(),
        }));
    }
    ui.header("Clean");
    if plan.is_empty() {
        ui.ok("Nothing to clean");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = plan
        .entries
        .iter()
        .map(|e| {
            vec![
                e.relative.clone(),
                match e.kind {
                    EntryKind::Artifact => "artifact".to_string(),
                    EntryKind::Dependency => "dependency".to_string(),
                },
                format_bytes(e.bytes),
                format!("{} files", e.files),
            ]
        })
        .collect();
    ui.table(&["Path", "Kind", "Size", "Files"], &rows);
    ui.blank();
    for kept in &plan.preserved {
        ui.note(format!("keeping {kept} (preserved by jaspe.toml)"));
    }
    if args.dry_run {
        ui.note(format!(
            "dry run: would free {}",
            format_bytes(plan.total_bytes())
        ));
        return Ok(());
    }
    if !ui.confirm(
        &format!(
            "Remove {} item(s) ({})?",
            plan.entries.len(),
            format_bytes(plan.total_bytes())
        ),
        true,
        args.yes,
    )? {
        ui.note("cancelled, nothing was removed");
        return Ok(());
    }
    let result = execute(&handle, &plan)?;
    if ui.is_json() {
        return ui.json(&json!({"removed": result.removed, "freed_bytes": result.freed_bytes}));
    }
    ui.ok(format!(
        "Removed {} item(s), freed {}",
        result.removed.len(),
        format_bytes(result.freed_bytes)
    ));
    Ok(())
}
