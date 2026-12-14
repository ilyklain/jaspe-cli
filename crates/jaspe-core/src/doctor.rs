use std::time::Duration;

use jaspe_cache::store::EntryState;
use jaspe_config::ProjectHandle;
use jaspe_inspector::{Ecosystem, InspectOptions, ProjectReport, inspect};
use jaspe_utils::fs::{ensure_dir, remove_file_if_exists, unique_suffix};
use jaspe_utils::hash::sha256_file;
use jaspe_utils::process::{capture_with_timeout, find_executable, tool_version};
use jaspe_workspace::ProjectState;
use serde::Serialize;

use crate::context::{Context, jaspe_version};
use crate::envs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    Skip,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub group: &'static str,
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub hint: Option<String>,
}

impl Check {
    fn new(
        group: &'static str,
        name: impl Into<String>,
        status: Status,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            group,
            name: name.into(),
            status,
            detail: detail.into(),
            hint: None,
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
}

impl DoctorReport {
    pub fn count(&self, status: Status) -> usize {
        self.checks.iter().filter(|c| c.status == status).count()
    }

    pub fn has_failures(&self) -> bool {
        self.count(Status::Fail) > 0
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DoctorOptions {
    pub online: bool,
}

struct Tool {
    name: &'static str,
    binary: &'static str,
    args: &'static [&'static str],
    needed_for: &'static str,
    install_hint: &'static str,
}

const TOOLS: [Tool; 7] = [
    Tool {
        name: "Git",
        binary: "git",
        args: &["--version"],
        needed_for: "version control commands",
        install_hint: "install git from https://git-scm.com",
    },
    Tool {
        name: "Node.js",
        binary: "node",
        args: &["--version"],
        needed_for: "JavaScript projects and templates",
        install_hint: "install Node.js from https://nodejs.org",
    },
    Tool {
        name: "npm",
        binary: "npm",
        args: &["--version"],
        needed_for: "JavaScript dependencies",
        install_hint: "npm ships with Node.js",
    },
    Tool {
        name: "Rust (cargo)",
        binary: "cargo",
        args: &["--version"],
        needed_for: "Rust projects and building plugins",
        install_hint: "install Rust from https://rustup.rs",
    },
    Tool {
        name: "Python",
        binary: "python",
        args: &["--version"],
        needed_for: "Python projects",
        install_hint: "install Python from https://python.org",
    },
    Tool {
        name: "Docker",
        binary: "docker",
        args: &["--version"],
        needed_for: "container workflows",
        install_hint: "install Docker from https://docs.docker.com/get-docker",
    },
    Tool {
        name: "rustup",
        binary: "rustup",
        args: &["--version"],
        needed_for: "installing the WebAssembly target for plugins",
        install_hint: "install rustup from https://rustup.rs",
    },
];

fn tool_required(tool: &Tool, report: Option<&ProjectReport>) -> bool {
    if tool.binary == "git" {
        return true;
    }
    let Some(report) = report else {
        return false;
    };
    match tool.binary {
        "node" | "npm" => report.ecosystems.contains(&Ecosystem::Node),
        "cargo" => report.ecosystems.contains(&Ecosystem::Rust),
        "python" => report.ecosystems.contains(&Ecosystem::Python),
        "docker" => report.ecosystems.contains(&Ecosystem::Docker),
        _ => false,
    }
}

fn check_tool(tool: &Tool, report: Option<&ProjectReport>) -> Check {
    let version = tool_version(tool.binary, tool.args).or_else(|| {
        if tool.binary == "python" {
            tool_version("python3", tool.args)
        } else {
            None
        }
    });
    match version {
        Some(text) => Check::new("Tools", tool.name, Status::Pass, text),
        None if tool_required(tool, report) => Check::new(
            "Tools",
            tool.name,
            Status::Fail,
            format!("not found; needed for {}", tool.needed_for),
        )
        .hint(tool.install_hint),
        None => Check::new(
            "Tools",
            tool.name,
            Status::Skip,
            format!("not installed (used for {})", tool.needed_for),
        )
        .hint(tool.install_hint),
    }
}

fn wasm_target_check() -> Option<Check> {
    find_executable("rustup")?;
    let mut command = std::process::Command::new(find_executable("rustup")?);
    command.args(["target", "list", "--installed"]);
    let output = capture_with_timeout(command, Duration::from_secs(20)).ok()?;
    if !output.success() {
        return None;
    }
    let installed = output
        .stdout
        .lines()
        .any(|line| line.trim() == "wasm32-wasip1");
    Some(if installed {
        Check::new(
            "Tools",
            "wasm32-wasip1 target",
            Status::Pass,
            "installed; plugins can be built",
        )
    } else {
        Check::new(
            "Tools",
            "wasm32-wasip1 target",
            Status::Skip,
            "not installed (needed to build plugins)",
        )
        .hint("run `rustup target add wasm32-wasip1`")
    })
}

fn check_home(ctx: &Context) -> Check {
    let root = ctx.paths.root();
    let probe = root.join(format!(".doctor-{}", unique_suffix()));
    let outcome = ensure_dir(root).and_then(|()| {
        std::fs::write(&probe, b"ok").map_err(|source| jaspe_utils::fs::FsError::Io {
            action: "write",
            path: probe.clone(),
            source,
        })
    });
    let _ = remove_file_if_exists(&probe);
    match outcome {
        Ok(()) => Check::new(
            "Environment",
            "Jaspe home",
            Status::Pass,
            root.display().to_string(),
        ),
        Err(err) => Check::new("Environment", "Jaspe home", Status::Fail, err.to_string())
            .hint("set JASPE_HOME to a writable directory"),
    }
}

fn check_global_config(ctx: &Context) -> Check {
    match jaspe_config::GlobalConfig::load_with_report(&ctx.paths) {
        Ok((_, report)) if report.changed() => Check::new(
            "Environment",
            "Global configuration",
            Status::Warn,
            format!("uses schema {}, current is {}", report.from, report.to),
        )
        .hint("run `jaspe config migrate` to upgrade it"),
        Ok(_) => Check::new(
            "Environment",
            "Global configuration",
            Status::Pass,
            ctx.paths.global_config().display().to_string(),
        ),
        Err(err) => Check::new(
            "Environment",
            "Global configuration",
            Status::Fail,
            err.to_string(),
        )
        .hint("fix the file or remove it to start from defaults"),
    }
}

fn check_cache(ctx: &Context) -> Check {
    let cache = ctx.cache();
    match (cache.info(), cache.entries(true)) {
        (Ok(info), Ok(entries)) => {
            let corrupt = entries
                .iter()
                .filter(|e| matches!(e.state, EntryState::Corrupt(_)))
                .count();
            let detail = format!(
                "{} entries, {}",
                info.downloads.entries + info.templates.entries,
                jaspe_utils::units::format_bytes(info.total_bytes)
            );
            if corrupt > 0 {
                Check::new(
                    "Environment",
                    "Cache",
                    Status::Warn,
                    format!("{detail}; {corrupt} damaged"),
                )
                .hint("run `jaspe cache prune`")
            } else {
                Check::new("Environment", "Cache", Status::Pass, detail)
            }
        }
        (Err(err), _) | (_, Err(err)) => {
            Check::new("Environment", "Cache", Status::Warn, err.to_string())
                .hint("run `jaspe cache clean`")
        }
    }
}

fn check_templates(ctx: &Context) -> Check {
    match ctx.template_registry().installed() {
        Ok(list) => Check::new(
            "Extensions",
            "Installed templates",
            Status::Pass,
            format!("{} installed", list.len()),
        ),
        Err(err) => Check::new(
            "Extensions",
            "Installed templates",
            Status::Warn,
            err.to_string(),
        )
        .hint("reinstall the affected template"),
    }
}

fn check_plugins(ctx: &Context, checks: &mut Vec<Check>) {
    let registry = ctx.plugin_registry();
    let entries = match registry.list() {
        Ok(entries) => entries,
        Err(err) => {
            checks.push(Check::new(
                "Extensions",
                "Plugin registry",
                Status::Fail,
                err.to_string(),
            ));
            return;
        }
    };
    if entries.is_empty() {
        checks.push(Check::new(
            "Extensions",
            "Plugins",
            Status::Pass,
            "none installed",
        ));
        return;
    }
    let host = jaspe_version();
    for entry in entries {
        let name = format!("Plugin {}", entry.name);
        if let Some(problem) = &entry.problem {
            checks.push(
                Check::new("Extensions", name, Status::Fail, problem.clone())
                    .hint("reinstall with `jaspe plugin install --force <source>`".to_string()),
            );
            continue;
        }
        let Some(manifest) = &entry.manifest else {
            continue;
        };
        if let Err(err) = manifest.check_compatibility(&host) {
            checks.push(
                Check::new("Extensions", name, Status::Warn, err.to_string())
                    .hint(format!("run `jaspe plugin update {}`", entry.name)),
            );
            continue;
        }
        match sha256_file(&entry.wasm_path()) {
            Ok(actual) if actual == entry.record.sha256 => {}
            _ => {
                checks.push(
                    Check::new(
                        "Extensions",
                        name,
                        Status::Fail,
                        "the installed module does not match its recorded checksum",
                    )
                    .hint("reinstall with `jaspe plugin install --force <source>`".to_string()),
                );
                continue;
            }
        }
        let pending = entry.pending_permissions();
        if !pending.is_empty() {
            checks.push(
                Check::new(
                    "Extensions",
                    name,
                    Status::Warn,
                    format!("{} permission(s) not granted", pending.len()),
                )
                .hint(format!("review with `jaspe plugin info {}`", entry.name)),
            );
        } else if !entry.record.enabled {
            checks.push(Check::new(
                "Extensions",
                name,
                Status::Skip,
                format!("{} (disabled)", entry.record.version),
            ));
        } else {
            checks.push(Check::new(
                "Extensions",
                name,
                Status::Pass,
                entry.record.version.clone(),
            ));
        }
    }
}

fn check_workspace(ctx: &Context) -> Option<Check> {
    let store = ctx.workspace_store();
    let workspace = store.resolve(None).ok()?;
    let statuses = store.statuses(&workspace);
    let broken = statuses
        .iter()
        .filter(|s| s.state != ProjectState::Ok)
        .count();
    Some(if broken == 0 {
        Check::new(
            "Extensions",
            format!("Workspace {}", workspace.name),
            Status::Pass,
            format!("{} projects", statuses.len()),
        )
    } else {
        Check::new(
            "Extensions",
            format!("Workspace {}", workspace.name),
            Status::Warn,
            format!("{broken} project(s) missing or moved"),
        )
        .hint("run `jaspe workspace list` for details")
    })
}

fn check_project(handle: &ProjectHandle, checks: &mut Vec<Check>) {
    let problems = handle.config.problems();
    if problems.is_empty() {
        checks.push(Check::new(
            "Project",
            "jaspe.toml",
            Status::Pass,
            handle.config.project.name.clone(),
        ));
    } else {
        for problem in problems {
            checks.push(Check::new("Project", "jaspe.toml", Status::Warn, problem));
        }
    }
    if handle.migration.changed() {
        checks.push(
            Check::new(
                "Project",
                "Schema",
                Status::Warn,
                format!("uses schema {}", handle.migration.from),
            )
            .hint("run `jaspe config migrate --project`"),
        );
    }
    match envs::missing_required(handle, None) {
        Ok(missing) if missing.is_empty() => {
            if !handle.config.env.required.is_empty() {
                checks.push(Check::new(
                    "Project",
                    "Required variables",
                    Status::Pass,
                    "all set",
                ));
            }
        }
        Ok(missing) => checks.push(
            Check::new(
                "Project",
                "Required variables",
                Status::Warn,
                format!("missing: {}", missing.join(", ")),
            )
            .hint("set them with `jaspe env set KEY=VALUE`"),
        ),
        Err(err) => checks.push(Check::new(
            "Project",
            "Environment",
            Status::Warn,
            err.to_string(),
        )),
    }
}

fn check_online() -> Check {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(concat!("jaspe-cli/", env!("CARGO_PKG_VERSION")))
        .build();
    let outcome = client.and_then(|c| c.head("https://github.com").send());
    match outcome {
        Ok(response) if response.status().is_success() || response.status().is_redirection() => {
            Check::new(
                "Network",
                "github.com",
                Status::Pass,
                format!("reachable (HTTP {})", response.status().as_u16()),
            )
        }
        Ok(response) => Check::new(
            "Network",
            "github.com",
            Status::Warn,
            format!("HTTP {}", response.status().as_u16()),
        ),
        Err(err) => Check::new("Network", "github.com", Status::Warn, err.to_string()).hint(
            "check your connection or proxy settings; offline use still works for cached items",
        ),
    }
}

pub fn run(ctx: &Context, options: DoctorOptions) -> DoctorReport {
    let mut checks = Vec::new();
    checks.push(Check::new(
        "Environment",
        "Jaspe CLI",
        Status::Pass,
        format!(
            "{} on {}/{}",
            jaspe_version(),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    ));
    checks.push(check_home(ctx));
    checks.push(check_global_config(ctx));
    checks.push(check_cache(ctx));

    let project = ctx.optional_project();
    let report = match &project {
        Ok(Some(handle)) => inspect(&handle.root, &InspectOptions::default()).ok(),
        _ => inspect(&ctx.cwd, &InspectOptions::default()).ok(),
    };
    for tool in &TOOLS {
        checks.push(check_tool(tool, report.as_ref()));
    }
    checks.extend(wasm_target_check());

    checks.push(check_templates(ctx));
    check_plugins(ctx, &mut checks);
    checks.extend(check_workspace(ctx));

    match project {
        Ok(Some(handle)) => check_project(&handle, &mut checks),
        Ok(None) => checks.push(Check::new(
            "Project",
            "jaspe.toml",
            Status::Skip,
            "not inside a Jaspe project",
        )),
        Err(err) => checks.push(Check::new(
            "Project",
            "jaspe.toml",
            Status::Fail,
            err.to_string(),
        )),
    }
    if options.online {
        checks.push(check_online());
    }
    DoctorReport { checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::JaspePaths;

    fn context() -> (tempfile::TempDir, Context) {
        let dir = tempfile::tempdir().unwrap();
        let paths = JaspePaths::at(dir.path().join("home"));
        let cwd = dir.path().join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let ctx = Context::with_paths(paths, cwd).unwrap();
        (dir, ctx)
    }

    #[test]
    fn healthy_environment_has_no_failures_outside_a_project() {
        let (_dir, ctx) = context();
        let report = run(&ctx, DoctorOptions::default());
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.name == "Jaspe home" && c.status == Status::Pass)
        );
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.group == "Project" && c.status == Status::Skip)
        );
        for check in &report.checks {
            if check.status == Status::Fail {
                assert_eq!(check.name, "Git", "unexpected failure: {check:?}");
            }
        }
    }

    #[test]
    fn project_problems_and_missing_variables_are_reported() {
        let (dir, mut ctx) = context();
        std::fs::write(
            ctx.cwd.join("jaspe.toml"),
            "[project]\nname = \"demo\"\n[env]\nrequired = [\"JASPE_TEST_DEFINITELY_UNSET_VAR\"]\n",
        )
        .unwrap();
        ctx.cwd = dir.path().join("work");
        let report = run(&ctx, DoctorOptions::default());
        let missing = report
            .checks
            .iter()
            .find(|c| c.name == "Required variables")
            .unwrap();
        assert_eq!(missing.status, Status::Warn);
        assert!(missing.detail.contains("JASPE_TEST_DEFINITELY_UNSET_VAR"));
    }

    #[test]
    fn broken_global_config_is_a_failure() {
        let (_dir, ctx) = context();
        std::fs::create_dir_all(ctx.paths.root()).unwrap();
        std::fs::write(ctx.paths.global_config(), "this is = = not toml").unwrap();
        let check = check_global_config(&ctx);
        assert_eq!(check.status, Status::Fail);
    }
}
