use std::fs;
use std::path::Path;

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde_json::Value;

use crate::context::Context;
use crate::model::{Ecosystem, Monorepo, MonorepoMember, ProjectReport};

const SKIPPED_DIRS: [&str; 9] = [
    "node_modules",
    "target",
    ".git",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".venv",
    "__pycache__",
];
const MAX_DEPTH: usize = 4;

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let mut tools: Vec<String> = Vec::new();
    let mut patterns: Vec<String> = Vec::new();

    if let Some(text) = ctx.read("pnpm-workspace.yaml") {
        tools.push("pnpm workspaces".to_string());
        patterns.extend(pnpm_patterns(&text));
    }
    if let Some(text) = ctx.read("package.json")
        && let Ok(manifest) = serde_json::from_str::<Value>(&text)
    {
        let workspaces = match manifest.get("workspaces") {
            Some(Value::Array(items)) => Some(items.clone()),
            Some(Value::Object(map)) => map.get("packages").and_then(Value::as_array).cloned(),
            _ => None,
        };
        if let Some(items) = workspaces {
            let label = match report.package_manager {
                Some(crate::model::PackageManager::Yarn) => "Yarn workspaces",
                Some(crate::model::PackageManager::Bun) => "Bun workspaces",
                Some(crate::model::PackageManager::Pnpm) => "pnpm workspaces",
                _ => "npm workspaces",
            };
            if !tools.iter().any(|t| t == label) {
                tools.push(label.to_string());
            }
            patterns.extend(items.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
    }
    if let Some(text) = ctx.read("lerna.json") {
        tools.push("Lerna".to_string());
        if let Ok(value) = serde_json::from_str::<Value>(&text)
            && let Some(items) = value.get("packages").and_then(Value::as_array)
        {
            patterns.extend(items.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
    }
    for (file, label) in [
        ("nx.json", "Nx"),
        ("turbo.json", "Turborepo"),
        ("rush.json", "Rush"),
    ] {
        if ctx.is_file(file) {
            tools.push(label.to_string());
        }
    }
    if let Some(text) = ctx.read("Cargo.toml")
        && let Ok(table) = text.parse::<toml::Table>()
        && let Some(workspace) = table.get("workspace").and_then(|w| w.as_table())
    {
        tools.push("Cargo workspace".to_string());
        if let Some(members) = workspace.get("members").and_then(|m| m.as_array()) {
            patterns.extend(
                members
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string)),
            );
        }
    }

    if tools.is_empty() {
        return;
    }
    tools.dedup();

    let members = resolve_members(ctx.root, &patterns);
    for tool in &tools {
        report.add_tool(tool);
    }
    if members.is_empty() && !patterns.is_empty() {
        report.warn(
            "workspace patterns did not match any package",
            Some(format!("check the patterns: {}", patterns.join(", "))),
        );
    }
    if tools.len() > 1 && tools.iter().filter(|t| t.ends_with("workspaces")).count() > 1 {
        report.warn("multiple JavaScript workspace definitions found", None);
    }
    let count = members.len();
    report.monorepo = Some(Monorepo { tools, members });
    if count > 0 {
        report.recommend(
            "Monorepo detected: define a jaspe task per package or run tasks from each package directory.",
            None,
        );
    }
}

fn pnpm_patterns(text: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let mut in_packages = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with(char::is_whitespace) && !trimmed.starts_with('-') {
            in_packages = trimmed.starts_with("packages:");
            continue;
        }
        if in_packages && let Some(item) = trimmed.strip_prefix('-') {
            let pattern = item.trim().trim_matches(|c| c == '"' || c == '\'');
            if !pattern.is_empty() {
                patterns.push(pattern.to_string());
            }
        }
    }
    patterns
}

fn build_sets(patterns: &[String]) -> Option<(GlobSet, GlobSet)> {
    let mut include = GlobSetBuilder::new();
    let mut exclude = GlobSetBuilder::new();
    let mut any = false;
    for pattern in patterns {
        let (negated, raw) = match pattern.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, pattern.as_str()),
        };
        let cleaned = raw.trim_start_matches("./").trim_end_matches('/');
        let Ok(glob) = Glob::new(cleaned) else {
            continue;
        };
        if negated {
            exclude.add(glob);
        } else {
            include.add(glob);
            any = true;
        }
    }
    if !any {
        return None;
    }
    Some((include.build().ok()?, exclude.build().ok()?))
}

fn resolve_members(root: &Path, patterns: &[String]) -> Vec<MonorepoMember> {
    let Some((include, exclude)) = build_sets(patterns) else {
        return Vec::new();
    };
    let mut members = Vec::new();
    walk(root, "", 0, &mut |rel, dir| {
        if include.is_match(rel)
            && !exclude.is_match(rel)
            && let Some((name, ecosystem)) = manifest_info(dir)
        {
            members.push(MonorepoMember {
                name,
                path: rel.to_string(),
                ecosystem,
            });
        }
    });
    members.sort_by(|a, b| a.path.cmp(&b.path));
    members
}

fn walk(dir: &Path, rel: &str, depth: usize, visit: &mut dyn FnMut(&str, &Path)) {
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<_> = entries.flatten().collect();
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_str()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let child_rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        visit(&child_rel, &entry.path());
        walk(&entry.path(), &child_rel, depth + 1, visit);
    }
}

fn manifest_info(dir: &Path) -> Option<(String, Ecosystem)> {
    let fallback = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Ok(text) = fs::read_to_string(dir.join("package.json")) {
        let name = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("name")?.as_str().map(str::to_string))
            .unwrap_or(fallback);
        return Some((name, Ecosystem::Node));
    }
    if let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) {
        let name = text
            .parse::<toml::Table>()
            .ok()
            .and_then(|t| t.get("package")?.get("name")?.as_str().map(str::to_string))
            .unwrap_or(fallback);
        return Some((name, Ecosystem::Rust));
    }
    if dir.join("pyproject.toml").is_file() {
        return Some((fallback, Ecosystem::Python));
    }
    None
}
