use std::path::{Path, PathBuf};

use jaspe_utils::fs::{read_optional, write_atomic};
use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, ConfigResult};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_deploy: Option<LastDeploy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastDeploy {
    pub target: String,
    pub provider: String,
    pub at: u64,
}

impl ProjectState {
    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join("state.toml")
    }

    pub fn load(state_dir: &Path) -> ConfigResult<Self> {
        let file = Self::path(state_dir);
        match read_optional(&file)? {
            Some(text) => toml::from_str(&text).map_err(|err| ConfigError::Parse {
                path: file,
                message: err.message().to_string(),
            }),
            None => Ok(Self::default()),
        }
    }

    pub fn save(&self, state_dir: &Path) -> ConfigResult<()> {
        let text =
            toml::to_string_pretty(self).map_err(|err| ConfigError::Serialize(err.to_string()))?;
        write_atomic(&Self::path(state_dir), text.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join(".jaspe");
        assert_eq!(
            ProjectState::load(&state_dir).unwrap(),
            ProjectState::default()
        );
        let state = ProjectState {
            active_env: Some("production".into()),
            last_deploy: Some(LastDeploy {
                target: "staging".into(),
                provider: "local".into(),
                at: 42,
            }),
        };
        state.save(&state_dir).unwrap();
        assert_eq!(ProjectState::load(&state_dir).unwrap(), state);
    }
}
