use std::collections::BTreeMap;
use std::path::PathBuf;

use jaspe_config::ProjectHandle;
use jaspe_config::edit::EditableDocument;
use jaspe_config::state::ProjectState;
use jaspe_runtime::Environment;
use jaspe_runtime::dotenv::quote_value;
use jaspe_runtime::environment::{EnvExport, EnvironmentRequest, ExportFormat, is_sensitive, mask};
use jaspe_utils::fs::{read_optional, safe_join, write_atomic};
use jaspe_utils::validate::{validate_env_key, validate_identifier};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvTarget {
    File,
    Profile(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarRow {
    pub key: String,
    pub value: String,
    pub source: String,
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    pub name: String,
    pub variables: usize,
    pub active: bool,
}

const DEFAULT_FILE: &str = ".env";

fn build(
    handle: &ProjectHandle,
    profile: Option<&str>,
    with_system: bool,
) -> CoreResult<Environment> {
    let state = ProjectState::load(&handle.state_dir())?;
    let overrides = BTreeMap::new();
    Ok(Environment::build(EnvironmentRequest {
        root: &handle.root,
        config: &handle.config,
        profile,
        active_profile: state.active_env.as_deref(),
        task: None,
        overrides: &overrides,
        inherited: if with_system {
            Environment::system()
        } else {
            BTreeMap::new()
        },
    })?)
}

pub fn list(
    handle: &ProjectHandle,
    profile: Option<&str>,
    reveal: bool,
) -> CoreResult<Vec<VarRow>> {
    let environment = build(handle, profile, false)?;
    Ok(environment
        .overlay()
        .iter()
        .map(|(key, value)| {
            let sensitive = is_sensitive(key);
            VarRow {
                key: key.clone(),
                value: if sensitive && !reveal {
                    mask(value)
                } else {
                    value.clone()
                },
                source: environment.source_of(key).label(),
                sensitive,
            }
        })
        .collect())
}

pub fn resolved_profile(
    handle: &ProjectHandle,
    profile: Option<&str>,
) -> CoreResult<Option<String>> {
    Ok(build(handle, profile, false)?.profile)
}

pub fn profiles(handle: &ProjectHandle) -> CoreResult<Vec<ProfileInfo>> {
    let state = ProjectState::load(&handle.state_dir())?;
    Ok(handle
        .config
        .env
        .profiles
        .iter()
        .map(|(name, vars)| ProfileInfo {
            name: name.clone(),
            variables: vars.len(),
            active: state.active_env.as_deref() == Some(name.as_str()),
        })
        .collect())
}

pub fn use_profile(handle: &ProjectHandle, name: &str) -> CoreResult<()> {
    if !handle.config.env.profiles.contains_key(name) {
        return Err(jaspe_runtime::RuntimeError::UnknownProfile {
            name: name.to_string(),
            available: handle.config.profile_names().into_iter().collect(),
        }
        .into());
    }
    let mut state = ProjectState::load(&handle.state_dir())?;
    state.active_env = Some(name.to_string());
    state.save(&handle.state_dir())?;
    Ok(())
}

pub fn clear_profile(handle: &ProjectHandle) -> CoreResult<bool> {
    let mut state = ProjectState::load(&handle.state_dir())?;
    let had = state.active_env.take().is_some();
    state.save(&handle.state_dir())?;
    Ok(had)
}

pub fn missing_required(handle: &ProjectHandle, profile: Option<&str>) -> CoreResult<Vec<String>> {
    let environment = build(handle, profile, true)?;
    Ok(environment.missing_required(&handle.config.env.required))
}

pub fn export(
    handle: &ProjectHandle,
    profile: Option<&str>,
    format: ExportFormat,
) -> CoreResult<String> {
    let environment = build(handle, profile, false)?;
    Ok(EnvExport::render(environment.overlay(), format))
}

fn env_file(handle: &ProjectHandle) -> CoreResult<PathBuf> {
    let name = handle.config.env.file.as_deref().unwrap_or(DEFAULT_FILE);
    Ok(safe_join(&handle.root, name)?)
}

fn line_key(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return None;
    }
    let body = trimmed
        .strip_prefix("export ")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    let (key, _) = body.split_once('=')?;
    Some(key.trim())
}

pub fn upsert_line(text: &str, key: &str, value: &str) -> String {
    let rendered = format!("{key}={}", quote_value(value));
    let mut replaced = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            if !replaced && line_key(line) == Some(key) {
                replaced = true;
                let exported = line.trim_start().starts_with("export ");
                if exported {
                    format!("export {rendered}")
                } else {
                    rendered.clone()
                }
            } else {
                line.to_string()
            }
        })
        .collect();
    if !replaced {
        lines.push(rendered);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

pub fn remove_line(text: &str, key: &str) -> (String, bool) {
    let mut removed = false;
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| {
            let hit = line_key(line) == Some(key);
            removed |= hit;
            !hit
        })
        .collect();
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    (out, removed)
}

fn check_target(target: &EnvTarget) -> CoreResult<()> {
    if let EnvTarget::Profile(name) = target {
        validate_identifier("profile", name).map_err(CoreError::Invalid)?;
    }
    Ok(())
}

pub fn set_var(
    handle: &ProjectHandle,
    key: &str,
    value: &str,
    target: &EnvTarget,
) -> CoreResult<PathBuf> {
    validate_env_key(key).map_err(CoreError::Invalid)?;
    check_target(target)?;
    match target {
        EnvTarget::File => {
            let path = env_file(handle)?;
            let text = read_optional(&path)?.unwrap_or_default();
            write_atomic(&path, upsert_line(&text, key, value).as_bytes())?;
            Ok(path)
        }
        EnvTarget::Profile(name) => {
            let mut document = EditableDocument::open(&handle.file)?;
            document.set(
                &format!("env.profiles.{name}.{key}"),
                &toml::Value::String(value.to_string()).to_string(),
            )?;
            document.save()?;
            Ok(handle.file.clone())
        }
    }
}

pub fn unset_var(handle: &ProjectHandle, key: &str, target: &EnvTarget) -> CoreResult<bool> {
    validate_env_key(key).map_err(CoreError::Invalid)?;
    check_target(target)?;
    match target {
        EnvTarget::File => {
            let path = env_file(handle)?;
            let Some(text) = read_optional(&path)? else {
                return Ok(false);
            };
            let (updated, removed) = remove_line(&text, key);
            if removed {
                write_atomic(&path, updated.as_bytes())?;
            }
            Ok(removed)
        }
        EnvTarget::Profile(name) => {
            let mut document = EditableDocument::open(&handle.file)?;
            let removed = document.unset(&format!("env.profiles.{name}.{key}"));
            if removed {
                document.save()?;
            }
            Ok(removed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::project::PROJECT_FILE;

    fn project(toml: &str) -> (tempfile::TempDir, ProjectHandle) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PROJECT_FILE), toml).unwrap();
        let handle = ProjectHandle::load(dir.path()).unwrap();
        (dir, handle)
    }

    #[test]
    fn dotenv_editing_preserves_other_lines() {
        let text = "# comment\nA=1\nexport B=2\n";
        let updated = upsert_line(text, "B", "hello world");
        assert!(updated.contains("export B=\"hello world\""));
        assert!(updated.contains("# comment"));
        assert!(upsert_line(&updated, "C", "3").ends_with("C=3\n"));
        let (after, removed) = remove_line(&updated, "A");
        assert!(removed);
        assert!(!after.contains("A=1"));
        assert!(!remove_line(&after, "ZZ").1);
    }

    #[test]
    fn set_list_and_unset_round_trip() {
        let (dir, handle) =
            project("[project]\nname = \"p\"\n[env]\nfile = \".env\"\nrequired = [\"API_KEY\"]\n");
        set_var(&handle, "API_URL", "http://x", &EnvTarget::File).unwrap();
        set_var(&handle, "API_KEY", "secret-value", &EnvTarget::File).unwrap();
        let rows = list(&handle, None, false).unwrap();
        let url = rows.iter().find(|r| r.key == "API_URL").unwrap();
        assert_eq!(url.value, "http://x");
        let key = rows.iter().find(|r| r.key == "API_KEY").unwrap();
        assert!(key.sensitive);
        assert_ne!(key.value, "secret-value");
        let revealed = list(&handle, None, true).unwrap();
        assert_eq!(
            revealed.iter().find(|r| r.key == "API_KEY").unwrap().value,
            "secret-value"
        );
        assert!(missing_required(&handle, None).unwrap().is_empty());
        assert!(unset_var(&handle, "API_KEY", &EnvTarget::File).unwrap());
        assert!(!unset_var(&handle, "API_KEY", &EnvTarget::File).unwrap());
        assert!(dir.path().join(".env").is_file());
    }

    #[test]
    fn profiles_are_written_to_the_manifest_and_selectable() {
        let (dir, handle) = project("# keep\n[project]\nname = \"p\"\n");
        set_var(
            &handle,
            "MODE",
            "staging",
            &EnvTarget::Profile("staging".into()),
        )
        .unwrap();
        set_var(
            &handle,
            "FLAG",
            "true",
            &EnvTarget::Profile("staging".into()),
        )
        .unwrap();
        let text = std::fs::read_to_string(dir.path().join(PROJECT_FILE)).unwrap();
        assert!(text.contains("# keep"));
        let handle = ProjectHandle::load(dir.path()).unwrap();
        assert_eq!(handle.config.env.profiles["staging"]["FLAG"], "true");
        assert_eq!(profiles(&handle).unwrap()[0].variables, 2);
        assert!(use_profile(&handle, "nope").is_err());
        use_profile(&handle, "staging").unwrap();
        assert!(profiles(&handle).unwrap()[0].active);
        let rows = list(&handle, None, true).unwrap();
        assert!(rows.iter().any(|r| r.key == "MODE" && r.value == "staging"));
        assert!(clear_profile(&handle).unwrap());
    }

    #[test]
    fn invalid_keys_and_profiles_are_rejected() {
        let (_dir, handle) = project("[project]\nname = \"p\"\n");
        assert!(set_var(&handle, "bad key", "x", &EnvTarget::File).is_err());
        assert!(set_var(&handle, "OK", "x", &EnvTarget::Profile("Bad Name".into())).is_err());
    }

    #[test]
    fn exports_render_formats() {
        let (_dir, handle) =
            project("[project]\nname = \"p\"\n[env.profiles.default]\nA = \"1\"\n");
        let text = export(&handle, None, ExportFormat::Dotenv).unwrap();
        assert!(text.contains("A=1"));
    }
}
