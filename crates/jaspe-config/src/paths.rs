use std::path::{Path, PathBuf};

use jaspe_utils::fs::ensure_dir;

use crate::error::{ConfigError, ConfigResult};

pub const HOME_ENV: &str = "JASPE_HOME";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JaspePaths {
    root: PathBuf,
}

impl JaspePaths {
    pub fn discover() -> ConfigResult<Self> {
        if let Some(value) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
            return Ok(Self::at(PathBuf::from(value)));
        }
        let base = dirs::data_dir()
            .or_else(|| dirs::home_dir().map(|home| home.join(".local").join("share")))
            .ok_or(ConfigError::NoHome)?;
        Ok(Self::at(base.join("jaspe")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn global_config(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn templates_dir(&self) -> PathBuf {
        self.root.join("templates")
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    pub fn plugin_registry(&self) -> PathBuf {
        self.root.join("plugins.toml")
    }

    pub fn workspaces_dir(&self) -> PathBuf {
        self.root.join("workspaces")
    }

    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.toml")
    }

    pub fn ensure_all(&self) -> ConfigResult<()> {
        for dir in [
            self.root.clone(),
            self.cache_dir(),
            self.templates_dir(),
            self.plugins_dir(),
            self.workspaces_dir(),
        ] {
            ensure_dir(&dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_rooted() {
        let paths = JaspePaths::at("/tmp/jaspe-test");
        assert!(paths.cache_dir().starts_with(paths.root()));
        assert!(paths.global_config().ends_with("config.toml"));
        assert!(paths.plugins_dir().ends_with("plugins"));
    }

    #[test]
    fn ensure_creates_directories() {
        let dir = tempfile::tempdir().unwrap();
        let paths = JaspePaths::at(dir.path().join("home"));
        paths.ensure_all().unwrap();
        assert!(paths.cache_dir().is_dir());
        assert!(paths.workspaces_dir().is_dir());
    }
}
