use jaspe_utils::process::{extract_version, tool_version};
use toml::{Table, Value};

use crate::context::Context;
use crate::model::{Ecosystem, Framework, PackageManager, ProjectReport};

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let Some(text) = ctx.read("Cargo.toml") else {
        return;
    };
    report.add_ecosystem(Ecosystem::Rust);
    let manifest: Table = match text.parse() {
        Ok(table) => table,
        Err(err) => {
            report.error(
                format!("Cargo.toml is not valid TOML: {}", err.message()),
                Some("fix the syntax error and run `jaspe inspect` again".to_string()),
            );
            return;
        }
    };

    report.runtime = Some(report.runtime.take().unwrap_or_else(|| "Rust".to_string()));
    if report.package_manager.is_none() {
        report.package_manager = Some(PackageManager::Cargo);
    }
    if report.language.is_none() {
        report.language = Some("Rust".to_string());
    }
    if ctx.options.check_tools && report.runtime_version.is_none() {
        report.runtime_version =
            tool_version("rustc", &["--version"]).and_then(|line| extract_version(&line));
    }

    let package = manifest.get("package").and_then(Value::as_table);
    if let Some(name) = package.and_then(|p| p.get("name")).and_then(Value::as_str) {
        report.manifest_name.get_or_insert_with(|| name.to_string());
    }

    let is_workspace = manifest.contains_key("workspace");
    let has_bin =
        ctx.is_file("src/main.rs") || manifest.contains_key("bin") || ctx.is_dir("src/bin");
    let has_lib = ctx.is_file("src/lib.rs") || manifest.contains_key("lib");

    let dependency_names = collect_dependencies(&manifest);
    let has = |name: &str| dependency_names.iter().any(|d| d == name);
    if has("axum") {
        report.add_framework(Framework::Axum);
    }
    if has("actix-web") {
        report.add_framework(Framework::ActixWeb);
    }
    if has("rocket") {
        report.add_framework(Framework::Rocket);
    }
    for (package, label) in [
        ("tokio", "Tokio"),
        ("serde", "Serde"),
        ("clap", "Clap"),
        ("sqlx", "SQLx"),
        ("diesel", "Diesel"),
        ("wasm-bindgen", "wasm-bindgen"),
    ] {
        if has(package) {
            report.add_tool(label);
        }
    }

    if report.commands.install.is_none() {
        report.commands.install = Some("cargo fetch".to_string());
    }
    if report.commands.dev.is_none() && (has_bin || is_workspace) {
        report.commands.dev = Some("cargo run".to_string());
    }
    if report.commands.build.is_none() {
        report.commands.build = Some("cargo build --release".to_string());
    }
    if report.commands.test.is_none() {
        report.commands.test = Some("cargo test".to_string());
    }
    if report.commands.lint.is_none() {
        report.commands.lint = Some("cargo clippy --all-targets -- -D warnings".to_string());
    }

    if (has_bin || is_workspace) && !ctx.is_file("Cargo.lock") {
        report.warn(
            "Cargo.lock is missing for an application crate",
            Some("run `cargo generate-lockfile` and commit Cargo.lock".to_string()),
        );
    }

    if let Some(package) = package {
        if let Some(edition) = package.get("edition").and_then(Value::as_str) {
            if edition_year(edition).is_some_and(|year| year < 2021) {
                report.warn(
                    format!("crate uses Rust edition {edition}"),
                    Some(
                        "migrate with `cargo fix --edition` and set `edition = \"2021\"` or newer"
                            .to_string(),
                    ),
                );
            }
        } else if package.get("edition").is_none() && !package.contains_key("workspace") {
            report.warn(
                "Cargo.toml does not set an edition, so Rust 2015 is assumed",
                Some("add `edition = \"2021\"` (or newer) to [package]".to_string()),
            );
        }
        if package.get("rust-version").is_none() && has_lib {
            report.recommend(
                "Declare `rust-version` in Cargo.toml so consumers know the minimum supported Rust.",
                None,
            );
        }
    }

    if ctx.exists(".gitignore") && !ctx.gitignore_covers("target") {
        report.warn(
            "`target` is not listed in .gitignore",
            Some("add `/target` to .gitignore".to_string()),
        );
    }

    if is_workspace && package.is_none() {
        report.add_tool("Cargo workspace");
    }
    if ctx.exists("rust-toolchain.toml") || ctx.exists("rust-toolchain") {
        report.add_tool("rust-toolchain");
    }
}

fn collect_dependencies(manifest: &Table) -> Vec<String> {
    let mut names = Vec::new();
    let mut collect = |table: Option<&Value>| {
        if let Some(Value::Table(deps)) = table {
            names.extend(deps.keys().cloned());
        }
    };
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        collect(manifest.get(section));
    }
    if let Some(workspace) = manifest.get("workspace") {
        collect(workspace.get("dependencies"));
    }
    names
}

fn edition_year(edition: &str) -> Option<u32> {
    edition.parse().ok()
}
