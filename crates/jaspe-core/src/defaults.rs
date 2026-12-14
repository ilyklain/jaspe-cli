use jaspe_inspector::{Ecosystem, Framework, ProjectReport};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanDefaults {
    pub paths: Vec<String>,
    pub deps: Vec<String>,
}

fn push(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}

pub fn clean_defaults(report: &ProjectReport) -> CleanDefaults {
    let mut defaults = CleanDefaults::default();
    for ecosystem in &report.ecosystems {
        match ecosystem {
            Ecosystem::Node => {
                for path in [
                    "dist",
                    "build",
                    "out",
                    ".turbo",
                    ".parcel-cache",
                    "coverage",
                ] {
                    push(&mut defaults.paths, path);
                }
                push(&mut defaults.deps, "node_modules");
            }
            Ecosystem::Rust => push(&mut defaults.paths, "target"),
            Ecosystem::Python => {
                for path in [
                    "__pycache__",
                    ".pytest_cache",
                    ".mypy_cache",
                    ".ruff_cache",
                    "build",
                    "dist",
                    "*.egg-info",
                ] {
                    push(&mut defaults.paths, path);
                }
                push(&mut defaults.deps, ".venv");
                push(&mut defaults.deps, "venv");
            }
            Ecosystem::Docker => {}
        }
    }
    for framework in &report.frameworks {
        match framework {
            Framework::Next => push(&mut defaults.paths, ".next"),
            Framework::Nuxt => {
                push(&mut defaults.paths, ".nuxt");
                push(&mut defaults.paths, ".output");
            }
            Framework::SvelteKit => push(&mut defaults.paths, ".svelte-kit"),
            Framework::Angular => push(&mut defaults.paths, ".angular"),
            _ => {}
        }
    }
    defaults
}

pub fn gitignore_for(report: &ProjectReport) -> String {
    let mut lines: Vec<String> = vec![
        ".jaspe/".to_string(),
        ".env".to_string(),
        ".env.local".to_string(),
    ];
    let defaults = clean_defaults(report);
    for path in defaults.paths.iter().chain(defaults.deps.iter()) {
        if !lines.contains(path) {
            lines.push(path.clone());
        }
    }
    for junk in [".DS_Store", "Thumbs.db", "*.log"] {
        lines.push(junk.to_string());
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}
