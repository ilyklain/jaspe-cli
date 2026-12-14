use anyhow::Result;
use jaspe_cache::EntryKind;
use jaspe_cache::store::EntryState;
use jaspe_core::CoreError;
use jaspe_utils::error::UsageError;
use jaspe_utils::time::{format_relative, format_utc};
use jaspe_utils::units::format_bytes;
use serde_json::json;

use crate::app::App;
use crate::cli::CacheCommand;

pub fn run(app: &App, command: CacheCommand) -> Result<()> {
    let ui = &app.ui;
    let cache = app.ctx.cache();
    match command {
        CacheCommand::Info { entries } => {
            let info = cache.info().map_err(CoreError::from)?;
            let list = if entries {
                cache.entries(true).map_err(CoreError::from)?
            } else {
                Vec::new()
            };
            if ui.is_json() {
                return ui.json(&json!({"info": info, "entries": list}));
            }
            ui.header("Cache");
            ui.kv(&[
                ("Location", info.root.display().to_string()),
                (
                    "Enabled",
                    if info.enabled {
                        "yes".to_string()
                    } else {
                        ui.warn_text("no")
                    },
                ),
                (
                    "Mode",
                    if info.offline {
                        "offline (never downloads)".to_string()
                    } else {
                        "online".to_string()
                    },
                ),
                (
                    "Expiration",
                    jaspe_utils::units::format_duration(std::time::Duration::from_secs(
                        info.ttl_secs,
                    )),
                ),
                ("Size limit", format_bytes(info.max_bytes)),
                ("Total size", ui.bold(format_bytes(info.total_bytes))),
            ]);
            ui.blank();
            let describe = |kind: &jaspe_cache::store::KindInfo| {
                let mut text = format!("{} entries, {}", kind.entries, format_bytes(kind.bytes));
                if kind.expired > 0 {
                    text.push_str(&format!(", {} expired", kind.expired));
                }
                if kind.corrupt > 0 {
                    text.push_str(&format!(", {} damaged", kind.corrupt));
                }
                text
            };
            ui.kv(&[
                ("Downloads", describe(&info.downloads)),
                ("Templates", describe(&info.templates)),
            ]);
            if !list.is_empty() {
                ui.blank();
                let rows: Vec<Vec<String>> = list
                    .iter()
                    .map(|e| {
                        vec![
                            e.kind.label().to_string(),
                            e.source.clone(),
                            format_bytes(e.size),
                            format_relative(e.last_used),
                            match &e.state {
                                EntryState::Fresh => ui.good("fresh"),
                                EntryState::Expired => {
                                    ui.warn_text(format!("expired {}", format_utc(e.expires_at)))
                                }
                                EntryState::Corrupt(reason) => ui.bad(format!("damaged: {reason}")),
                            },
                        ]
                    })
                    .collect();
                ui.table(&["Kind", "Source", "Size", "Used", "State"], &rows);
            }
            Ok(())
        }
        CacheCommand::Clean { only, yes } => {
            let kinds: Vec<EntryKind> = match only.as_str() {
                "all" => EntryKind::ALL.to_vec(),
                "downloads" => vec![EntryKind::Download],
                "templates" => vec![EntryKind::Template],
                other => {
                    return Err(UsageError::new(format!("unknown cache section `{other}`"))
                        .with_hint("use all, downloads or templates")
                        .into());
                }
            };
            let info = cache.info().map_err(CoreError::from)?;
            if info.total_bytes == 0 {
                ui.ok("The cache is already empty");
                return Ok(());
            }
            if !ui.confirm(
                &format!(
                    "Delete cached {only} data ({})?",
                    format_bytes(info.total_bytes)
                ),
                true,
                yes,
            )? {
                ui.note("cancelled");
                return Ok(());
            }
            let report = cache.clean(&kinds).map_err(CoreError::from)?;
            if ui.is_json() {
                return ui.json(&json!({"entries": report.entries, "bytes": report.bytes}));
            }
            ui.ok(format!(
                "Removed {} entries, freed {}",
                report.entries,
                format_bytes(report.bytes)
            ));
            Ok(())
        }
        CacheCommand::Prune => {
            let report = cache.prune().map_err(CoreError::from)?;
            if ui.is_json() {
                return ui.json(&json!({
                    "expired": report.expired.entries,
                    "corrupt": report.corrupt.entries,
                    "evicted": report.evicted.entries,
                    "leftovers": report.leftovers.entries,
                    "bytes": report.total_bytes(),
                }));
            }
            if report.total_entries() == 0 && report.leftovers.bytes == 0 {
                ui.ok("Nothing to prune");
                return Ok(());
            }
            ui.ok(format!(
                "Removed {} expired, {} damaged, {} over-limit entries; freed {}",
                report.expired.entries,
                report.corrupt.entries,
                report.evicted.entries,
                format_bytes(report.total_bytes())
            ));
            Ok(())
        }
    }
}
