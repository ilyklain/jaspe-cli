use std::collections::BTreeMap;

use jaspe_utils::process::{extract_version, tool_version};
use semver::{Version, VersionReq};
use serde_json::Value;

use crate::context::Context;
use crate::model::{Ecosystem, Framework, PackageManager, ProjectReport};

const LOCKFILES: [(&str, PackageManager); 5] = [
    ("pnpm-lock.yaml", PackageManager::Pnpm),
    ("yarn.lock", PackageManager::Yarn),
    ("bun.lockb", PackageManager::Bun),
    ("bun.lock", PackageManager::Bun),
    ("package-lock.json", PackageManager::Npm),
];

const KNOWN_TOOLS: [(&str, &str); 12] = [
    ("typescript", "TypeScript"),
    ("eslint", "ESLint"),
    ("prettier", "Prettier"),
    ("vitest", "Vitest"),
    ("jest", "Jest"),
    ("vite", "Vite"),
    ("webpack", "webpack"),
    ("tailwindcss", "Tailwind CSS"),
    ("@playwright/test", "Playwright"),
    ("cypress", "Cypress"),
    ("turbo", "Turborepo"),
    ("prisma", "Prisma"),
];

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let Some(text) = ctx.read("package.json") else {
        return;
    };
    report.add_ecosystem(Ecosystem::Node);
    let manifest: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(err) => {
            report.error(
                format!("package.json is not valid JSON: {err}"),
                Some("fix the syntax error and run `jaspe inspect` again".to_string()),
            );
            return;
        }
    };

    if let Some(name) = manifest.get("name").and_then(Value::as_str) {
        report.manifest_name.get_or_insert_with(|| name.to_string());
    } else {
        report.warn(
            "package.json has no `name` field",
            Some("add a `name` so the package can be identified".to_string()),
        );
    }

    let deps = dependency_names(&manifest);
    let scripts = scripts_of(&manifest);
    let lockfiles: Vec<(&str, PackageManager)> = LOCKFILES
        .iter()
        .filter(|(file, _)| ctx.exists(file))
        .copied()
        .collect();

    let declared = manifest
        .get("packageManager")
        .and_then(Value::as_str)
        .and_then(|value| value.split('@').next())
        .and_then(parse_manager);
    let manager = declared
        .or_else(|| lockfiles.first().map(|(_, manager)| *manager))
        .unwrap_or(PackageManager::Npm);
    report.package_manager = Some(manager);

    if lockfiles.len() > 1 {
        let names: Vec<&str> = lockfiles.iter().map(|(file, _)| *file).collect();
        report.warn(
            format!("multiple lockfiles found: {}", names.join(", ")),
            Some(format!("keep only the lockfile of {}", manager.label())),
        );
    }
    if let Some(declared) = declared
        && !lockfiles.is_empty()
        && !lockfiles.iter().any(|(_, found)| *found == declared)
    {
        report.warn(
            format!(
                "packageManager declares {} but the lockfile belongs to {}",
                declared.label(),
                lockfiles[0].1.label()
            ),
            Some("regenerate the lockfile with the declared package manager".to_string()),
        );
    }
    if lockfiles.is_empty() {
        report.warn(
            "no lockfile found",
            Some(format!(
                "run `{} install` and commit the generated lockfile for reproducible installs",
                manager.binary()
            )),
        );
    }

    let is_bun = manager == PackageManager::Bun;
    report.runtime = Some(if is_bun { "Bun" } else { "Node.js" }.to_string());
    if ctx.options.check_tools {
        let binary = if is_bun { "bun" } else { "node" };
        report.runtime_version =
            tool_version(binary, &["--version"]).and_then(|line| extract_version(&line));
    }

    let has_ts = deps.contains_key("typescript") || ctx.exists("tsconfig.json");
    report.language = Some(if has_ts { "TypeScript" } else { "JavaScript" }.to_string());
    if deps.contains_key("typescript") && !ctx.exists("tsconfig.json") {
        report.warn(
            "TypeScript is installed but tsconfig.json is missing",
            Some("run `npx tsc --init` to create one".to_string()),
        );
    }

    for (package, label) in KNOWN_TOOLS {
        if deps.contains_key(package) {
            report.add_tool(label);
        }
    }

    detect_frameworks(ctx, report, &deps);

    let install = install_command(manager, &lockfiles);
    report.commands.install = Some(install.clone());
    report.commands.dev = first_script(&scripts, &["dev", "start", "serve"])
        .map(|script| manager.run_script(&script));
    report.commands.build = scripts
        .contains_key("build")
        .then(|| manager.run_script("build"));
    report.commands.test = scripts.contains_key("test").then(|| match manager {
        PackageManager::Npm => "npm test".to_string(),
        other => other.run_script("test"),
    });
    report.commands.lint = scripts
        .contains_key("lint")
        .then(|| manager.run_script("lint"));

    if !ctx.is_dir("node_modules") && (!deps.is_empty()) {
        report.warn(
            "dependencies are not installed (node_modules is missing)",
            Some(format!("run `{install}`")),
        );
        report.recommend("Install dependencies.", Some(install));
    }

    if !report.frameworks.is_empty() || !scripts.is_empty() {
        if report.commands.dev.is_none() {
            report.warn(
                "no `dev` or `start` script defined",
                Some(
                    "add a `dev` script to package.json so `jaspe dev` can start the project"
                        .to_string(),
                ),
            );
        }
        if report.commands.build.is_none() {
            report.warn(
                "no `build` script defined",
                Some(
                    "add a `build` script to package.json so `jaspe build` can run it".to_string(),
                ),
            );
        }
    }
    if report.commands.test.is_none() && !scripts.is_empty() {
        report.recommend("Add a `test` script to enable `jaspe run test`.", None);
    }

    if ctx.exists(".env") && !ctx.gitignore_covers(".env") {
        report.warn(
            ".env exists but is not listed in .gitignore",
            Some("add `.env` to .gitignore to avoid committing secrets".to_string()),
        );
    }

    if ctx.exists(".gitignore") && !ctx.gitignore_covers("node_modules") {
        report.warn(
            "node_modules is not listed in .gitignore",
            Some("add `node_modules` to .gitignore".to_string()),
        );
    }

    check_engines(&manifest, report);
    report.scripts.extend(scripts);
}

fn parse_manager(name: &str) -> Option<PackageManager> {
    match name {
        "npm" => Some(PackageManager::Npm),
        "pnpm" => Some(PackageManager::Pnpm),
        "yarn" => Some(PackageManager::Yarn),
        "bun" => Some(PackageManager::Bun),
        _ => None,
    }
}

fn install_command(manager: PackageManager, lockfiles: &[(&str, PackageManager)]) -> String {
    let locked = lockfiles.iter().any(|(_, m)| *m == manager);
    match manager {
        PackageManager::Npm if locked => "npm ci".to_string(),
        PackageManager::Pnpm if locked => "pnpm install --frozen-lockfile".to_string(),
        PackageManager::Yarn => "yarn install".to_string(),
        PackageManager::Bun => "bun install".to_string(),
        other => format!("{} install", other.binary()),
    }
}

fn dependency_names(manifest: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for section in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if let Some(map) = manifest.get(section).and_then(Value::as_object) {
            for (name, version) in map {
                out.insert(
                    name.clone(),
                    version.as_str().unwrap_or_default().to_string(),
                );
            }
        }
    }
    out
}

fn scripts_of(manifest: &Value) -> BTreeMap<String, String> {
    manifest
        .get("scripts")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(name, command)| Some((name.clone(), command.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn first_script(scripts: &BTreeMap<String, String>, candidates: &[&str]) -> Option<String> {
    candidates
        .iter()
        .find(|candidate| scripts.contains_key(**candidate))
        .map(|candidate| (*candidate).to_string())
}

fn detect_frameworks(
    ctx: &Context<'_>,
    report: &mut ProjectReport,
    deps: &BTreeMap<String, String>,
) {
    let has = |name: &str| deps.contains_key(name);
    if has("next") {
        report.add_framework(Framework::Next);
        report.add_framework(Framework::React);
        let config = ctx.any_exists(&[
            "next.config.js",
            "next.config.mjs",
            "next.config.ts",
            "next.config.cjs",
        ]);
        let has_router = ["app", "src/app", "pages", "src/pages"]
            .iter()
            .any(|dir| ctx.is_dir(dir));
        if !has_router {
            report.warn(
                "Next.js project has no `app/` or `pages/` directory",
                Some(
                    "create `app/page.tsx` (App Router) or `pages/index.tsx` (Pages Router)"
                        .to_string(),
                ),
            );
        }
        if config.is_none() {
            report.recommend(
                "Add a next.config file to configure Next.js (images, redirects, output mode).",
                None,
            );
        }
        if has("react") && !has("react-dom") {
            report.warn("`react` is installed without `react-dom`", None);
        }
    }
    if has("nuxt") || has("nuxt3") {
        report.add_framework(Framework::Nuxt);
        report.add_framework(Framework::Vue);
    }
    if has("@sveltejs/kit") {
        report.add_framework(Framework::SvelteKit);
        report.add_framework(Framework::Svelte);
        if ctx
            .any_exists(&["svelte.config.js", "svelte.config.ts"])
            .is_none()
        {
            report.warn(
                "SvelteKit project has no svelte.config.js",
                Some("create svelte.config.js with the kit adapter".to_string()),
            );
        }
    } else if has("svelte") {
        report.add_framework(Framework::Svelte);
    }
    if has("vue") {
        report.add_framework(Framework::Vue);
    }
    if has("react") && !report.frameworks.contains(&Framework::React) {
        report.add_framework(Framework::React);
    }
    if has("@angular/core") {
        report.add_framework(Framework::Angular);
    }
    if has("express") {
        report.add_framework(Framework::Express);
    }
}

fn check_engines(manifest: &Value, report: &mut ProjectReport) {
    let Some(required) = manifest
        .get("engines")
        .and_then(|engines| engines.get("node"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let Some(installed) = report
        .runtime_version
        .as_deref()
        .filter(|_| report.runtime.as_deref() == Some("Node.js"))
        .and_then(|v| Version::parse(&normalize_version(v)).ok())
    else {
        return;
    };
    let alternatives: Vec<VersionReq> = required
        .split("||")
        .filter_map(|alternative| parse_node_range(alternative.trim()))
        .collect();
    if alternatives.is_empty() {
        return;
    }
    if !alternatives.iter().any(|req| req.matches(&installed)) {
        report.error(
            format!("Node.js {installed} does not satisfy engines.node `{required}`"),
            Some("switch Node.js versions (for example with nvm, fnm or Volta)".to_string()),
        );
    }
}

fn normalize_version(raw: &str) -> String {
    let core: String = raw
        .trim_start_matches('v')
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mut parts: Vec<&str> = core.split('.').filter(|p| !p.is_empty()).collect();
    while parts.len() < 3 {
        parts.push("0");
    }
    parts.truncate(3);
    parts.join(".")
}

fn parse_node_range(range: &str) -> Option<VersionReq> {
    let mut tokens: Vec<String> = Vec::new();
    let mut pending_operator: Option<String> = None;
    for token in range.split_whitespace() {
        if token
            .chars()
            .all(|c| matches!(c, '>' | '<' | '=' | '^' | '~'))
        {
            pending_operator = Some(token.to_string());
            continue;
        }
        match pending_operator.take() {
            Some(operator) => tokens.push(format!("{operator}{token}")),
            None => tokens.push(token.to_string()),
        }
    }
    if tokens.is_empty() {
        return None;
    }
    VersionReq::parse(&tokens.join(", ")).ok()
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn node_ranges() {
        let v20 = Version::parse("20.11.1").unwrap();
        assert!(parse_node_range(">=18").unwrap().matches(&v20));
        assert!(parse_node_range(">=18 <21").unwrap().matches(&v20));
        assert!(!parse_node_range(">=22").unwrap().matches(&v20));
        assert!(parse_node_range("^20.0.0").unwrap().matches(&v20));
        assert!(parse_node_range(">= 18").unwrap().matches(&v20));
        assert_eq!(normalize_version("v20.11"), "20.11.0");
    }
}
