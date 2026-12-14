use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::context::Context;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ecosystem {
    Node,
    Rust,
    Python,
    Docker,
}

impl Ecosystem {
    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::Node => "Node.js",
            Ecosystem::Rust => "Rust",
            Ecosystem::Python => "Python",
            Ecosystem::Docker => "Docker",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Framework {
    Next,
    Nuxt,
    SvelteKit,
    Svelte,
    Vue,
    React,
    Angular,
    Express,
    Axum,
    ActixWeb,
    Rocket,
    Django,
    Flask,
    FastApi,
}

impl Framework {
    pub fn label(self) -> &'static str {
        match self {
            Framework::Next => "Next.js",
            Framework::Nuxt => "Nuxt",
            Framework::SvelteKit => "SvelteKit",
            Framework::Svelte => "Svelte",
            Framework::Vue => "Vue",
            Framework::React => "React",
            Framework::Angular => "Angular",
            Framework::Express => "Express",
            Framework::Axum => "Axum",
            Framework::ActixWeb => "Actix Web",
            Framework::Rocket => "Rocket",
            Framework::Django => "Django",
            Framework::Flask => "Flask",
            Framework::FastApi => "FastAPI",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
    Cargo,
    Pip,
    Poetry,
    Uv,
    Pipenv,
}

impl PackageManager {
    pub fn label(self) -> &'static str {
        match self {
            PackageManager::Npm => "npm",
            PackageManager::Pnpm => "pnpm",
            PackageManager::Yarn => "Yarn",
            PackageManager::Bun => "Bun",
            PackageManager::Cargo => "Cargo",
            PackageManager::Pip => "pip",
            PackageManager::Poetry => "Poetry",
            PackageManager::Uv => "uv",
            PackageManager::Pipenv => "Pipenv",
        }
    }

    pub fn binary(self) -> &'static str {
        match self {
            PackageManager::Npm => "npm",
            PackageManager::Pnpm => "pnpm",
            PackageManager::Yarn => "yarn",
            PackageManager::Bun => "bun",
            PackageManager::Cargo => "cargo",
            PackageManager::Pip => "pip",
            PackageManager::Poetry => "poetry",
            PackageManager::Uv => "uv",
            PackageManager::Pipenv => "pipenv",
        }
    }

    pub fn run_script(self, script: &str) -> String {
        match self {
            PackageManager::Npm => format!("npm run {script}"),
            PackageManager::Pnpm => format!("pnpm {script}"),
            PackageManager::Yarn => format!("yarn {script}"),
            PackageManager::Bun => format!("bun run {script}"),
            other => format!("{} run {script}", other.binary()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Issue {
    pub fn new(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
            hint: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl Recommendation {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            command: None,
        }
    }

    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Commands {
    pub install: Option<String>,
    pub dev: Option<String>,
    pub build: Option<String>,
    pub test: Option<String>,
    pub lint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitInfo {
    pub initialized: bool,
    pub root: Option<PathBuf>,
    pub branch: Option<String>,
    pub has_gitignore: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DockerInfo {
    pub dockerfiles: Vec<String>,
    pub compose_files: Vec<String>,
    pub has_dockerignore: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonorepoMember {
    pub name: String,
    pub path: String,
    pub ecosystem: Ecosystem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Monorepo {
    pub tools: Vec<String>,
    pub members: Vec<MonorepoMember>,
}

#[derive(Debug, Clone, Default)]
pub struct InspectOptions {
    pub check_tools: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectReport {
    pub root: PathBuf,
    pub name: String,
    pub ecosystems: Vec<Ecosystem>,
    pub frameworks: Vec<Framework>,
    pub runtime: Option<String>,
    pub runtime_version: Option<String>,
    pub package_manager: Option<PackageManager>,
    pub language: Option<String>,
    pub tools: Vec<String>,
    pub scripts: BTreeMap<String, String>,
    pub commands: Commands,
    pub git: GitInfo,
    pub docker: Option<DockerInfo>,
    pub monorepo: Option<Monorepo>,
    pub has_jaspe_config: bool,
    pub issues: Vec<Issue>,
    pub recommendations: Vec<Recommendation>,
    #[serde(skip)]
    pub manifest_name: Option<String>,
}

impl ProjectReport {
    pub fn empty(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            name: root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".to_string()),
            ecosystems: Vec::new(),
            frameworks: Vec::new(),
            runtime: None,
            runtime_version: None,
            package_manager: None,
            language: None,
            tools: Vec::new(),
            scripts: BTreeMap::new(),
            commands: Commands::default(),
            git: GitInfo {
                initialized: false,
                root: None,
                branch: None,
                has_gitignore: false,
            },
            docker: None,
            monorepo: None,
            has_jaspe_config: false,
            issues: Vec::new(),
            recommendations: Vec::new(),
            manifest_name: None,
        }
    }

    pub fn add_ecosystem(&mut self, ecosystem: Ecosystem) {
        if !self.ecosystems.contains(&ecosystem) {
            self.ecosystems.push(ecosystem);
        }
    }

    pub fn add_framework(&mut self, framework: Framework) {
        if !self.frameworks.contains(&framework) {
            self.frameworks.push(framework);
        }
    }

    pub fn add_tool(&mut self, tool: &str) {
        if !self.tools.iter().any(|t| t == tool) {
            self.tools.push(tool.to_string());
        }
    }

    pub fn warn(&mut self, message: impl Into<String>, hint: Option<String>) {
        let mut issue = Issue::new(Severity::Warning, message);
        issue.hint = hint;
        self.issues.push(issue);
    }

    pub fn error(&mut self, message: impl Into<String>, hint: Option<String>) {
        let mut issue = Issue::new(Severity::Error, message);
        issue.hint = hint;
        self.issues.push(issue);
    }

    pub fn recommend(&mut self, message: impl Into<String>, command: Option<String>) {
        self.recommendations.push(Recommendation {
            message: message.into(),
            command,
        });
    }

    pub fn primary_framework(&self) -> Option<Framework> {
        self.frameworks.iter().copied().min()
    }

    pub fn primary_ecosystem(&self) -> Option<Ecosystem> {
        self.ecosystems.first().copied()
    }

    pub fn kind_label(&self) -> String {
        if let Some(framework) = self.primary_framework() {
            return framework.label().to_string();
        }
        match self.ecosystems.as_slice() {
            [] => "Unknown".to_string(),
            [single] => single.label().to_string(),
            many => many
                .iter()
                .map(|e| e.label())
                .collect::<Vec<_>>()
                .join(" + "),
        }
    }

    pub fn problem_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.severity >= Severity::Warning)
            .count()
    }

    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }

    pub(crate) fn finalize(&mut self, ctx: &Context<'_>) {
        self.has_jaspe_config = ctx.exists("jaspe.toml");
        if let Some(name) = self.manifest_name.clone() {
            self.name = name;
        }
        if let Ok(text) = std::fs::read_to_string(ctx.root.join("jaspe.toml"))
            && let Some(name) = text
                .parse::<toml::Table>()
                .ok()
                .and_then(|t| t.get("project")?.get("name")?.as_str().map(str::to_string))
        {
            self.name = name;
        }
        if self.ecosystems.is_empty() {
            self.recommend(
                "No known project type detected. Define tasks in jaspe.toml to use `jaspe run`.",
                Some("jaspe init".to_string()),
            );
        }
        if !self.has_jaspe_config && !self.ecosystems.is_empty() {
            self.recommend(
                "Add a jaspe.toml to run tasks and deploy with Jaspe.",
                Some("jaspe init".to_string()),
            );
        }
        if !self.git.initialized {
            self.recommend(
                "Put the project under version control.",
                Some("jaspe git init".to_string()),
            );
        }
        self.issues
            .sort_by_key(|issue| std::cmp::Reverse(issue.severity));
        self.ecosystems.sort();
        self.frameworks.sort();
    }
}
