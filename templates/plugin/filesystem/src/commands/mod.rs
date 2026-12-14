use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::json;

use crate::scan::{Entry, parse_ignore, resolve, walk};
use crate::sdk::{Failure, Output, Request, Result};

const FULL_DEPTH: usize = 64;
const REPORT_DIRECTORY: &str = "reports";
const REPORT_FILE: &str = "files.json";

fn ignore_list(request: &Request) -> Vec<String> {
    parse_ignore(request.config_str("ignore").unwrap_or(".git,target,node_modules,dist,.jaspe"))
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn tree(request: &Request, root: &Path) -> Result<Output> {
    let args = request.args();
    let start = resolve(root, args.get(0).unwrap_or("."))?;
    let default_depth = request
        .config_i64("max_depth")
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(3);
    let depth = match args.option("depth") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| Failure::new("bad_option", format!("--depth expects a number, got `{raw}`")))?,
        None => default_depth,
    };
    let entries = walk(root, &start, &ignore_list(request), depth.max(1))?;
    let lines: Vec<String> = entries
        .iter()
        .map(|entry| {
            let name = entry.relative.rsplit('/').next().unwrap_or(&entry.relative);
            let indent = "  ".repeat(entry.depth);
            if entry.is_dir {
                format!("{indent}{name}/")
            } else {
                format!("{indent}{name}  ({})", format_size(entry.size))
            }
        })
        .collect();
    let files = entries.iter().filter(|e| !e.is_dir).count();
    Ok(Output::new()
        .list(None, lines)
        .text(format!("{} entries, {files} files shown", entries.len()))
        .data(json!({ "entries": entries.len(), "files": files })))
}

pub fn find(request: &Request, root: &Path) -> Result<Output> {
    let needle = request.args().require(0, "text")?.to_lowercase();
    let entries = walk(root, root, &ignore_list(request), FULL_DEPTH)?;
    let matches: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.relative.to_lowercase().contains(&needle))
        .collect();
    let paths: Vec<String> = matches.iter().map(|e| e.relative.clone()).collect();
    if paths.is_empty() {
        return Ok(Output::new().warning(format!("nothing matches `{needle}`")).data(json!({ "matches": [] })));
    }
    Ok(Output::new()
        .list(Some(&format!("{} match(es)", paths.len())), paths.clone())
        .data(json!({ "matches": paths })))
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub bytes: u64,
    pub by_extension: BTreeMap<String, (u64, u64)>,
}

pub fn totals(request: &Request, root: &Path) -> Result<Totals> {
    let mut totals = Totals::default();
    for entry in walk(root, root, &ignore_list(request), FULL_DEPTH)?.iter().filter(|e| !e.is_dir) {
        let extension = Path::new(&entry.relative)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_lowercase()))
            .unwrap_or_else(|| "(none)".to_string());
        let slot = totals.by_extension.entry(extension).or_default();
        slot.0 += 1;
        slot.1 += entry.size;
        totals.files += 1;
        totals.bytes += entry.size;
    }
    Ok(totals)
}

pub fn summary(request: &Request, root: &Path) -> Result<Output> {
    let totals = totals(request, root)?;
    let mut rows: Vec<(&String, &(u64, u64))> = totals.by_extension.iter().collect();
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1).then(a.0.cmp(b.0)));
    let table: Vec<Vec<String>> = rows
        .iter()
        .map(|(extension, (count, bytes))| vec![(*extension).clone(), count.to_string(), format_size(*bytes)])
        .collect();
    Ok(Output::new()
        .table(&["Extension", "Files", "Size"], table)
        .text(format!("{} files, {}", totals.files, format_size(totals.bytes)))
        .data(json!({ "files": totals.files, "bytes": totals.bytes })))
}

pub fn report(request: &Request, root: &Path) -> Result<Output> {
    let totals = totals(request, root)?;
    let directory = root.join(REPORT_DIRECTORY);
    fs::create_dir_all(&directory)?;
    let document = json!({
        "files": totals.files,
        "bytes": totals.bytes,
        "extensions": totals
            .by_extension
            .iter()
            .map(|(ext, (count, bytes))| (ext.clone(), json!({ "files": count, "bytes": bytes })))
            .collect::<serde_json::Map<_, _>>(),
    });
    let path = directory.join(REPORT_FILE);
    fs::write(&path, serde_json::to_string_pretty(&document)?)?;
    let shown = format!("{REPORT_DIRECTORY}/{REPORT_FILE}");
    Ok(Output::new()
        .success(format!("wrote {shown}"))
        .data(json!({ "path": shown, "files": totals.files })))
}
