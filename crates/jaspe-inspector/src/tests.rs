use std::fs;
use std::path::Path;

use crate::{Ecosystem, Framework, InspectOptions, PackageManager, Severity, inspect};

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn run(root: &Path) -> crate::ProjectReport {
    inspect(root, &InspectOptions::default()).unwrap()
}

fn has_issue(report: &crate::ProjectReport, needle: &str) -> bool {
    report
        .issues
        .iter()
        .any(|issue| issue.message.contains(needle))
}

#[test]
fn detects_next_project() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"shop","scripts":{"dev":"next dev","build":"next build","test":"vitest","lint":"next lint"},
            "dependencies":{"next":"15.0.0","react":"19.0.0","react-dom":"19.0.0"},
            "devDependencies":{"typescript":"5.6.0","eslint":"9.0.0"}}"#,
    );
    write(dir.path(), "package-lock.json", "{}");
    write(dir.path(), "tsconfig.json", "{}");
    write(
        dir.path(),
        "app/page.tsx",
        "export default function Page() { return null }",
    );
    fs::create_dir(dir.path().join("node_modules")).unwrap();

    let report = run(dir.path());
    assert_eq!(report.name, "shop");
    assert_eq!(report.primary_framework(), Some(Framework::Next));
    assert!(report.frameworks.contains(&Framework::React));
    assert_eq!(report.package_manager, Some(PackageManager::Npm));
    assert_eq!(report.runtime.as_deref(), Some("Node.js"));
    assert_eq!(report.language.as_deref(), Some("TypeScript"));
    assert_eq!(report.commands.dev.as_deref(), Some("npm run dev"));
    assert_eq!(report.commands.test.as_deref(), Some("npm test"));
    assert_eq!(report.commands.install.as_deref(), Some("npm ci"));
    assert!(report.tools.iter().any(|t| t == "ESLint"));
    assert_eq!(report.kind_label(), "Next.js");
    assert!(!has_issue(&report, "node_modules"));
    assert!(!has_issue(&report, "app/"));
}

#[test]
fn flags_next_without_router_and_missing_install() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"x","dependencies":{"next":"15.0.0","react":"19.0.0"}}"#,
    );
    let report = run(dir.path());
    assert!(has_issue(&report, "no `app/` or `pages/`"));
    assert!(has_issue(&report, "node_modules is missing"));
    assert!(has_issue(&report, "no lockfile"));
    assert!(has_issue(&report, "no `build` script"));
    assert!(has_issue(&report, "react-dom"));
}

#[test]
fn detects_react_vue_and_svelte() {
    for (dep, expected) in [
        ("react", Framework::React),
        ("vue", Framework::Vue),
        ("svelte", Framework::Svelte),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "package.json",
            &format!(
                r#"{{"name":"app","scripts":{{"dev":"vite","build":"vite build"}},"dependencies":{{"{dep}":"1.0.0"}},"devDependencies":{{"vite":"6.0.0"}}}}"#
            ),
        );
        write(dir.path(), "pnpm-lock.yaml", "");
        let report = run(dir.path());
        assert_eq!(report.primary_framework(), Some(expected));
        assert_eq!(report.package_manager, Some(PackageManager::Pnpm));
        assert_eq!(report.commands.dev.as_deref(), Some("pnpm dev"));
        assert!(report.tools.iter().any(|t| t == "Vite"));
    }
}

#[test]
fn sveltekit_and_nuxt_take_priority() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"kit","scripts":{"dev":"vite dev","build":"vite build"},"devDependencies":{"@sveltejs/kit":"2.0.0","svelte":"5.0.0"}}"#,
    );
    let report = run(dir.path());
    assert_eq!(report.primary_framework(), Some(Framework::SvelteKit));
    assert!(has_issue(&report, "svelte.config.js"));

    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"n","scripts":{"dev":"nuxt dev","build":"nuxt build"},"dependencies":{"nuxt":"3.0.0","vue":"3.0.0"}}"#,
    );
    assert_eq!(run(dir.path()).primary_framework(), Some(Framework::Nuxt));
}

#[test]
fn plain_node_and_manager_from_package_manager_field() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"lib","packageManager":"yarn@4.1.0","scripts":{"build":"tsc"},"dependencies":{"left-pad":"1.0.0"}}"#,
    );
    write(dir.path(), "package-lock.json", "{}");
    let report = run(dir.path());
    assert_eq!(report.ecosystems, vec![Ecosystem::Node]);
    assert_eq!(report.package_manager, Some(PackageManager::Yarn));
    assert!(has_issue(
        &report,
        "declares Yarn but the lockfile belongs to npm"
    ));
    assert_eq!(report.commands.build.as_deref(), Some("yarn build"));

    write(dir.path(), "yarn.lock", "");
    let report = run(dir.path());
    assert!(has_issue(&report, "multiple lockfiles"));
}

#[test]
fn invalid_package_json_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", "{ not json");
    let report = run(dir.path());
    assert!(report.has_errors());
    assert!(has_issue(&report, "not valid JSON"));
}

#[test]
fn detects_rust_application() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"api\"\nversion = \"0.1.0\"\nedition = \"2018\"\n[dependencies]\naxum = \"0.8\"\ntokio = \"1\"\n",
    );
    write(dir.path(), "src/main.rs", "fn main() {}");
    write(dir.path(), ".gitignore", "node_modules\n");
    let report = run(dir.path());
    assert_eq!(report.name, "api");
    assert_eq!(report.primary_framework(), Some(Framework::Axum));
    assert_eq!(report.package_manager, Some(PackageManager::Cargo));
    assert_eq!(report.commands.dev.as_deref(), Some("cargo run"));
    assert!(has_issue(&report, "Cargo.lock is missing"));
    assert!(has_issue(&report, "edition 2018"));
    assert!(has_issue(&report, "`target` is not listed"));
}

#[test]
fn detects_python_projects() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "requirements.txt",
        "fastapi==0.115.0\nuvicorn\npytest\n",
    );
    write(dir.path(), "main.py", "app = None");
    let report = run(dir.path());
    assert_eq!(report.primary_framework(), Some(Framework::FastApi));
    assert_eq!(report.package_manager, Some(PackageManager::Pip));
    assert_eq!(
        report.commands.dev.as_deref(),
        Some("uvicorn main:app --reload")
    );
    assert_eq!(report.commands.test.as_deref(), Some("pytest"));
    assert!(has_issue(&report, "virtual environment"));

    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "pyproject.toml",
        "[project]\nname = \"site\"\ndependencies = [\"django>=5\"]\n",
    );
    write(dir.path(), "manage.py", "");
    write(dir.path(), "uv.lock", "");
    let report = run(dir.path());
    assert_eq!(report.name, "site");
    assert_eq!(report.package_manager, Some(PackageManager::Uv));
    assert_eq!(
        report.commands.dev.as_deref(),
        Some("uv run python manage.py runserver")
    );
}

#[test]
fn detects_docker_and_lints_dockerfile() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Dockerfile",
        "FROM node:latest AS build\nRUN npm ci\nFROM build\nCMD [\"node\"]\n",
    );
    write(dir.path(), "compose.yaml", "services: {}\n");
    let report = run(dir.path());
    assert!(report.ecosystems.contains(&Ecosystem::Docker));
    let docker = report.docker.as_ref().unwrap();
    assert!(!docker.has_dockerignore);
    assert_eq!(docker.compose_files, vec!["compose.yaml".to_string()]);
    assert!(has_issue(&report, ".dockerignore"));
    assert!(has_issue(&report, "`latest`"));
    assert!(!has_issue(&report, "`build` has no tag"));
    assert!(
        report
            .recommendations
            .iter()
            .any(|r| r.message.contains("runs as root"))
    );
    assert_eq!(
        report.commands.dev.as_deref(),
        Some("docker compose -f compose.yaml up")
    );
}

#[test]
fn detects_node_monorepo_with_members() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"root","private":true,"workspaces":["apps/*","packages/*"]}"#,
    );
    write(dir.path(), "turbo.json", "{}");
    write(
        dir.path(),
        "apps/web/package.json",
        r#"{"name":"@acme/web"}"#,
    );
    write(
        dir.path(),
        "packages/ui/package.json",
        r#"{"name":"@acme/ui"}"#,
    );
    write(dir.path(), "packages/empty/readme.md", "");
    let report = run(dir.path());
    let monorepo = report.monorepo.as_ref().unwrap();
    assert!(monorepo.tools.iter().any(|t| t == "Turborepo"));
    let names: Vec<&str> = monorepo.members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, vec!["@acme/web", "@acme/ui"]);
}

#[test]
fn detects_pnpm_and_cargo_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{"name":"root"}"#);
    write(
        dir.path(),
        "pnpm-workspace.yaml",
        "packages:\n  - 'libs/*'\n  - '!libs/legacy'\n",
    );
    write(dir.path(), "libs/a/package.json", r#"{"name":"a"}"#);
    write(
        dir.path(),
        "libs/legacy/package.json",
        r#"{"name":"legacy"}"#,
    );
    let report = run(dir.path());
    let members = &report.monorepo.as_ref().unwrap().members;
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "a");

    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write(
        dir.path(),
        "crates/core/Cargo.toml",
        "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\n",
    );
    let report = run(dir.path());
    let monorepo = report.monorepo.as_ref().unwrap();
    assert_eq!(monorepo.members[0].name, "core-lib");
    assert_eq!(monorepo.members[0].ecosystem, Ecosystem::Rust);
}

#[test]
fn reports_git_branch_and_env_leak() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{"name":"g","scripts":{"build":"x","dev":"y"}}"#,
    );
    write(dir.path(), ".git/HEAD", "ref: refs/heads/feature/login\n");
    write(dir.path(), ".env", "SECRET=1");
    write(dir.path(), ".gitignore", "node_modules\n");
    let report = run(dir.path());
    assert!(report.git.initialized);
    assert_eq!(report.git.branch.as_deref(), Some("feature/login"));
    assert!(has_issue(&report, ".env exists"));
}

#[test]
fn unknown_directory_gets_guidance() {
    let dir = tempfile::tempdir().unwrap();
    let report = run(dir.path());
    assert!(report.ecosystems.is_empty());
    assert_eq!(report.kind_label(), "Unknown");
    assert!(
        report
            .recommendations
            .iter()
            .any(|r| r.command.as_deref() == Some("jaspe init"))
    );
}

#[test]
fn jaspe_toml_name_wins_and_issues_sorted_by_severity() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "jaspe.toml",
        "[project]\nname = \"custom-name\"\n",
    );
    write(dir.path(), "package.json", r#"{"name":"pkg"}"#);
    write(dir.path(), "Dockerfile", "RUN echo\n");
    let report = run(dir.path());
    assert_eq!(report.name, "custom-name");
    assert!(report.has_jaspe_config);
    let severities: Vec<Severity> = report.issues.iter().map(|i| i.severity).collect();
    let mut sorted = severities.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(severities, sorted);
    assert!(report.issues.iter().any(|i| i.severity == Severity::Error));
}

#[test]
fn non_directory_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    fs::write(&file, "x").unwrap();
    assert!(inspect(&file, &InspectOptions::default()).is_err());
}
