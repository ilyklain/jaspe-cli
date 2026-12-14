use anyhow::Result;
use jaspe_core::doctor::{DoctorOptions, Status, run as run_doctor};

use crate::app::{App, SilentExit};
use crate::cli::DoctorArgs;

pub fn run(app: &App, args: DoctorArgs) -> Result<()> {
    let ui = &app.ui;
    let report = run_doctor(
        &app.ctx,
        DoctorOptions {
            online: args.online,
        },
    );
    if ui.is_json() {
        ui.json(&report)?;
    } else {
        ui.header("Doctor");
        let mut group = "";
        for check in &report.checks {
            if check.group != group {
                if !group.is_empty() {
                    ui.blank();
                }
                ui.section(check.group);
                group = check.group;
            }
            let mark = match check.status {
                Status::Pass => ui.ok_mark(),
                Status::Warn => ui.warn_mark(),
                Status::Fail => ui.fail_mark(),
                Status::Skip => ui.dim("-"),
            };
            ui.line(format!(
                "  {mark} {:<24} {}",
                check.name,
                ui.dim(&check.detail)
            ));
            if let Some(hint) = &check.hint
                && check.status != Status::Pass
            {
                ui.line(format!("      {}", ui.dim(format!("→ {hint}"))));
            }
        }
        ui.blank();
        let summary = format!(
            "{} passed, {} warnings, {} failures",
            report.count(Status::Pass),
            report.count(Status::Warn),
            report.count(Status::Fail)
        );
        if report.has_failures() {
            ui.error(summary);
        } else if report.count(Status::Warn) > 0 {
            ui.warn(summary);
        } else {
            ui.ok(summary);
        }
    }
    if report.has_failures() {
        return Err(SilentExit(1).into());
    }
    Ok(())
}
