use std::path::{Path, PathBuf};

use jaspe_cache::{Cache, CachePolicy, Downloader};
use jaspe_config::{GlobalConfig, JaspePaths, ProjectHandle};
use jaspe_plugin::PluginRegistry;
use jaspe_template::Registry;
use jaspe_workspace::WorkspaceStore;
use semver::Version;

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone)]
pub struct Context {
    pub paths: JaspePaths,
    pub global: GlobalConfig,
    pub cwd: PathBuf,
}

pub fn jaspe_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

impl Context {
    pub fn open(cwd: PathBuf) -> CoreResult<Self> {
        let paths = JaspePaths::discover()?;
        Self::with_paths(paths, cwd)
    }

    pub fn with_paths(paths: JaspePaths, cwd: PathBuf) -> CoreResult<Self> {
        let global = GlobalConfig::load(&paths)?;
        Ok(Self { paths, global, cwd })
    }

    pub fn cache_policy(&self) -> CachePolicy {
        let section = &self.global.cache;
        CachePolicy {
            enabled: section.enabled,
            ttl: section.ttl_duration(),
            max_bytes: section.max_bytes(),
            offline: section.offline,
        }
    }

    pub fn cache(&self) -> Cache {
        Cache::open(self.paths.cache_dir(), self.cache_policy())
    }

    pub fn downloader(&self) -> CoreResult<Downloader> {
        Ok(Downloader::new(self.cache())?)
    }

    pub fn template_registry(&self) -> Registry {
        Registry::new(self.paths.templates_dir(), self.paths.root().join("tmp"))
    }

    pub fn plugin_registry(&self) -> PluginRegistry {
        PluginRegistry::new(self.paths.plugins_dir(), self.paths.plugin_registry())
    }

    pub fn workspace_store(&self) -> WorkspaceStore {
        WorkspaceStore::new(self.paths.workspaces_dir(), self.paths.state_file())
    }

    pub fn project(&self) -> CoreResult<ProjectHandle> {
        Ok(ProjectHandle::discover(&self.cwd)?)
    }

    pub fn project_at(&self, path: &Path) -> CoreResult<ProjectHandle> {
        Ok(ProjectHandle::discover(path)?)
    }

    pub fn optional_project(&self) -> CoreResult<Option<ProjectHandle>> {
        match ProjectHandle::find_root(&self.cwd) {
            Some(root) => Ok(Some(ProjectHandle::load(&root)?)),
            None => Ok(None),
        }
    }

    pub fn user_name(&self) -> String {
        self.global
            .user
            .name
            .clone()
            .or_else(|| std::env::var("USERNAME").ok())
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_default()
    }

    pub fn user_email(&self) -> String {
        self.global.user.email.clone().unwrap_or_default()
    }

    pub fn require_valid_name(&self, name: &str) -> CoreResult<()> {
        jaspe_utils::validate::validate_project_name(name).map_err(CoreError::Invalid)
    }
}
