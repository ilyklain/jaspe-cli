use anyhow::Result;
use jaspe_core::update::{Check, Platform, apply, check, default_verifier, source_for};
use jaspe_core::{CoreError, jaspe_version};
use serde_json::json;

use crate::app::App;
use crate::cli::UpdateArgs;

pub fn run(app: &App, args: UpdateArgs) -> Result<()> {
    let ui = &app.ui;
    let section = &app.ctx.global.update;
    let manifest = args.from.clone().or_else(|| section.source.clone());
    let source = source_for(&section.repository, manifest.as_deref());
    let platform = Platform::current();
    let current = jaspe_version();

    ui.header("Update");
    ui.kv(&[
        ("Installed", current.to_string()),
        ("Source", source.describe()),
    ]);
    ui.blank();

    let spinner = ui.spinner("Checking for updates");
    let result = check(
        source.as_ref(),
        &current,
        args.prerelease || section.prerelease,
        &platform,
    );
    spinner.clear();
    let plan = match result? {
        Check::UpToDate { latest, .. } => {
            if ui.is_json() {
                return ui.json(&json!({"current": current.to_string(), "latest": latest.to_string(), "update_available": false}));
            }
            ui.ok(format!("Jaspe CLI {current} is up to date"));
            return Ok(());
        }
        Check::Available(plan) => plan,
    };

    if ui.is_json() && args.check {
        return ui.json(&json!({
            "current": current.to_string(),
            "latest": plan.release.version.to_string(),
            "update_available": true,
            "asset": plan.asset.name,
        }));
    }
    ui.line(format!(
        "{} {} → {}",
        ui.accent("Update available"),
        ui.dim(current.to_string()),
        ui.bold(plan.release.version.to_string())
    ));
    if let Some(notes) = plan
        .release
        .notes
        .as_deref()
        .filter(|n| !n.trim().is_empty())
    {
        ui.blank();
        for line in notes.lines().take(12) {
            ui.line(format!("  {}", ui.dim(line)));
        }
    }
    ui.blank();
    if args.check {
        ui.hint("run `jaspe update` to install it");
        return Ok(());
    }

    if !ui.confirm(
        &format!("Install {}?", plan.release.version),
        true,
        args.yes,
    )? {
        ui.note("cancelled");
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|err| CoreError::Update(format!("cannot locate the running binary: {err}")))?;
    let downloader = app.ctx.downloader()?;
    let spinner = ui.spinner(format!("Downloading {}", plan.asset.name));
    let scratch = app.ctx.paths.root().join("tmp");
    let outcome = apply(
        &downloader,
        &plan,
        &exe,
        &scratch,
        &platform,
        &default_verifier,
    );
    spinner.clear();
    outcome?;
    if ui.is_json() {
        return ui.json(&json!({"updated_to": plan.release.version.to_string()}));
    }
    ui.ok(format!(
        "Updated to {}",
        ui.bold(plan.release.version.to_string())
    ));
    Ok(())
}
