use std::collections::BTreeMap;
use std::path::Path;

use jaspe_config::ProjectConfig;
use jaspe_utils::validate::validate_env_key;
use serde::Serialize;

use crate::dotenv::{expand, parse_file, quote_value};
use crate::error::{RuntimeError, RuntimeResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "name", rename_all = "lowercase")]
pub enum VarSource {
    System,
    DotEnv(String),
    Profile(String),
    Task(String),
    Override,
}

impl VarSource {
    pub fn label(&self) -> String {
        match self {
            VarSource::System => "system".to_string(),
            VarSource::DotEnv(file) => format!("file {file}"),
            VarSource::Profile(name) => format!("profile {name}"),
            VarSource::Task(name) => format!("task {name}"),
            VarSource::Override => "command line".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Dotenv,
    Shell,
    PowerShell,
    Json,
}

impl ExportFormat {
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "dotenv" | "env" => Some(ExportFormat::Dotenv),
            "shell" | "sh" | "bash" | "zsh" => Some(ExportFormat::Shell),
            "powershell" | "pwsh" | "ps1" => Some(ExportFormat::PowerShell),
            "json" => Some(ExportFormat::Json),
            _ => None,
        }
    }
}

pub struct EnvExport;

impl EnvExport {
    pub fn render(vars: &BTreeMap<String, String>, format: ExportFormat) -> String {
        match format {
            ExportFormat::Dotenv => vars
                .iter()
                .map(|(k, v)| format!("{k}={}\n", quote_value(v)))
                .collect(),
            ExportFormat::Shell => vars
                .iter()
                .map(|(k, v)| format!("export {k}='{}'\n", v.replace('\'', "'\\''")))
                .collect(),
            ExportFormat::PowerShell => vars
                .iter()
                .map(|(k, v)| format!("$env:{k} = '{}'\n", v.replace('\'', "''")))
                .collect(),
            ExportFormat::Json => {
                let mut text =
                    serde_json::to_string_pretty(vars).unwrap_or_else(|_| "{}".to_string());
                text.push('\n');
                text
            }
        }
    }
}

pub fn is_sensitive(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    [
        "SECRET",
        "TOKEN",
        "PASSWORD",
        "PASSWD",
        "API_KEY",
        "APIKEY",
        "PRIVATE_KEY",
        "CREDENTIAL",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
}

pub fn mask(value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        "********".to_string()
    }
}

pub fn parse_assignment(text: &str) -> RuntimeResult<(String, String)> {
    let (key, value) = text
        .split_once('=')
        .ok_or_else(|| RuntimeError::BadAssignment(text.to_string()))?;
    let key = key.trim();
    validate_env_key(key).map_err(|_| RuntimeError::BadAssignment(text.to_string()))?;
    Ok((key.to_string(), value.to_string()))
}

#[derive(Debug, Clone, Default)]
pub struct Environment {
    inherited: BTreeMap<String, String>,
    overlay: BTreeMap<String, String>,
    sources: BTreeMap<String, VarSource>,
    pub profile: Option<String>,
}

pub struct EnvironmentRequest<'a> {
    pub root: &'a Path,
    pub config: &'a ProjectConfig,
    pub profile: Option<&'a str>,
    pub active_profile: Option<&'a str>,
    pub task: Option<(&'a str, &'a BTreeMap<String, String>)>,
    pub overrides: &'a BTreeMap<String, String>,
    pub inherited: BTreeMap<String, String>,
}

impl Environment {
    pub fn system() -> BTreeMap<String, String> {
        std::env::vars().collect()
    }

    pub fn build(request: EnvironmentRequest<'_>) -> RuntimeResult<Self> {
        let mut env = Environment {
            inherited: request.inherited,
            ..Environment::default()
        };

        if let Some(file) = &request.config.env.file {
            let path = jaspe_utils::fs::safe_join(request.root, file)?;
            if path.is_file() {
                let values = parse_file(&path, &env.inherited)?;
                for (key, value) in values {
                    env.set(key, value, VarSource::DotEnv(file.clone()));
                }
            }
        }

        let profile_name = match (request.profile, request.active_profile) {
            (Some(explicit), _) => {
                if !request.config.env.profiles.contains_key(explicit) {
                    return Err(RuntimeError::UnknownProfile {
                        name: explicit.to_string(),
                        available: request.config.profile_names().into_iter().collect(),
                    });
                }
                Some(explicit.to_string())
            }
            (None, Some(active)) if request.config.env.profiles.contains_key(active) => {
                Some(active.to_string())
            }
            (None, _) if request.config.env.profiles.contains_key("default") => {
                Some("default".to_string())
            }
            _ => None,
        };
        if let Some(name) = &profile_name {
            for (key, value) in request.config.env_for_profile(name) {
                let expanded = expand(&value, &env.overlay, &env.inherited);
                env.set(key, expanded, VarSource::Profile(name.clone()));
            }
        }
        env.profile = profile_name;

        if let Some((task_name, task_env)) = request.task {
            for (key, value) in task_env {
                let expanded = expand(value, &env.overlay, &env.inherited);
                env.set(
                    key.clone(),
                    expanded,
                    VarSource::Task(task_name.to_string()),
                );
            }
        }
        for (key, value) in request.overrides {
            env.set(key.clone(), value.clone(), VarSource::Override);
        }
        Ok(env)
    }

    fn set(&mut self, key: String, value: String, source: VarSource) {
        self.sources.insert(key.clone(), source);
        self.overlay.insert(key, value);
    }

    pub fn overlay(&self) -> &BTreeMap<String, String> {
        &self.overlay
    }

    pub fn merged(&self) -> BTreeMap<String, String> {
        let mut merged = self.inherited.clone();
        merged.extend(self.overlay.clone());
        merged
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.overlay
            .get(key)
            .or_else(|| self.inherited.get(key))
            .map(String::as_str)
    }

    pub fn source_of(&self, key: &str) -> VarSource {
        self.sources.get(key).cloned().unwrap_or(VarSource::System)
    }

    pub fn missing_required(&self, required: &[String]) -> Vec<String> {
        required
            .iter()
            .filter(|key| self.get(key).is_none_or(str::is_empty))
            .cloned()
            .collect()
    }

    pub fn ensure_required(&self, required: &[String]) -> RuntimeResult<()> {
        let missing = self.missing_required(required);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(RuntimeError::MissingRequired(missing))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ProjectConfig {
        let (config, _) = ProjectConfig::parse(
            r#"
schema_version = 1
[env]
file = ".env"
required = ["API_URL"]
[env.profiles.default]
MODE = "dev"
API_URL = "http://${HOST:-localhost}:3000"
[env.profiles.production]
MODE = "prod"
"#,
            Path::new("jaspe.toml"),
        )
        .unwrap();
        config
    }

    fn request<'a>(
        root: &'a Path,
        config: &'a ProjectConfig,
        overrides: &'a BTreeMap<String, String>,
        task_env: &'a BTreeMap<String, String>,
    ) -> EnvironmentRequest<'a> {
        EnvironmentRequest {
            root,
            config,
            profile: None,
            active_profile: None,
            task: Some(("build", task_env)),
            overrides,
            inherited: [
                ("HOST".to_string(), "example.org".to_string()),
                ("MODE".to_string(), "system".to_string()),
            ]
            .into(),
        }
    }

    #[test]
    fn layers_resolve_in_priority_order() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "MODE=file\nFROM_FILE=yes\nKEEP=1\n",
        )
        .unwrap();
        let config = config();
        let overrides: BTreeMap<String, String> =
            [("KEEP".to_string(), "override".to_string())].into();
        let task_env: BTreeMap<String, String> =
            [("TASK_ONLY".to_string(), "t".to_string())].into();
        let env = Environment::build(request(dir.path(), &config, &overrides, &task_env)).unwrap();

        assert_eq!(env.get("MODE"), Some("dev"));
        assert_eq!(env.source_of("MODE"), VarSource::Profile("default".into()));
        assert_eq!(env.get("FROM_FILE"), Some("yes"));
        assert_eq!(env.source_of("FROM_FILE"), VarSource::DotEnv(".env".into()));
        assert_eq!(env.get("KEEP"), Some("override"));
        assert_eq!(env.get("API_URL"), Some("http://example.org:3000"));
        assert_eq!(env.get("TASK_ONLY"), Some("t"));
        assert_eq!(env.source_of("HOST"), VarSource::System);
        assert!(env.ensure_required(&config.env.required).is_ok());
    }

    #[test]
    fn explicit_and_active_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let config = config();
        let none = BTreeMap::new();
        let mut req = request(dir.path(), &config, &none, &none);
        req.profile = Some("production");
        let env = Environment::build(req).unwrap();
        assert_eq!(env.get("MODE"), Some("prod"));
        assert_eq!(env.profile.as_deref(), Some("production"));

        let mut req = request(dir.path(), &config, &none, &none);
        req.active_profile = Some("production");
        assert_eq!(Environment::build(req).unwrap().get("MODE"), Some("prod"));

        let mut req = request(dir.path(), &config, &none, &none);
        req.profile = Some("missing");
        assert!(matches!(
            Environment::build(req).unwrap_err(),
            RuntimeError::UnknownProfile { .. }
        ));
    }

    #[test]
    fn missing_required_variables_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let config = config();
        let none = BTreeMap::new();
        let mut req = request(dir.path(), &config, &none, &none);
        req.profile = Some("production");
        let env = Environment::build(req).unwrap();
        assert!(matches!(
            env.ensure_required(&config.env.required).unwrap_err(),
            RuntimeError::MissingRequired(missing) if missing == vec!["API_URL".to_string()]
        ));
    }

    #[test]
    fn exports_and_masking() {
        let vars: BTreeMap<String, String> = [
            ("A".to_string(), "it's".to_string()),
            ("B".to_string(), "x y".to_string()),
        ]
        .into();
        assert_eq!(
            EnvExport::render(&vars, ExportFormat::Shell),
            "export A='it'\\''s'\nexport B='x y'\n"
        );
        assert_eq!(
            EnvExport::render(&vars, ExportFormat::PowerShell),
            "$env:A = 'it''s'\n$env:B = 'x y'\n"
        );
        assert_eq!(
            EnvExport::render(&vars, ExportFormat::Dotenv),
            "A=\"it's\"\nB=\"x y\"\n"
        );
        assert!(EnvExport::render(&vars, ExportFormat::Json).contains("\"A\": \"it's\""));
        assert!(is_sensitive("GITHUB_TOKEN"));
        assert!(!is_sensitive("NODE_ENV"));
        assert_eq!(mask("abc"), "********");
        assert_eq!(
            parse_assignment("A=b=c").unwrap(),
            ("A".to_string(), "b=c".to_string())
        );
        assert!(parse_assignment("nope").is_err());
        assert!(parse_assignment("1A=b").is_err());
    }
}
