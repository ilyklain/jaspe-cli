use std::fs;
use std::path::{Path, PathBuf};

use jaspe_utils::fs::{
    copy_dir_filtered, ensure_dir, io_error, read_to_string, remove_dir_if_exists, temp_sibling,
    unique_suffix, write_atomic,
};
use jaspe_utils::hash::hash_dir;
use jaspe_utils::text::suggest;
use jaspe_utils::time::now_unix;
use serde::{Deserialize, Serialize};

use crate::builtin;
use crate::error::{TemplateError, TemplateResult};
use crate::fetch::{FetchOptions, Fetcher, locate_root};
use crate::manifest::{TemplateKind, TemplateManifest};
use crate::source::Source;
use crate::validate::validate_template_dir;

pub const INSTALL_META_FILE: &str = ".jaspe-install.toml";
const EXCLUDED_DIRS: [&str; 3] = [".git", "node_modules", "target"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledMeta {
    pub source: Source,
    pub installed_at: u64,
    pub updated_at: u64,
    pub version: String,
    pub content_hash: String,
    #[serde(default)]
    pub revision: Option<String>,
}

#[derive(Debug, Clone)]
pub enum TemplateOrigin {
    BuiltIn,
    Installed(InstalledMeta),
}

#[derive(Debug, Clone)]
pub struct TemplateEntry {
    pub manifest: TemplateManifest,
    pub origin: TemplateOrigin,
    pub path: Option<PathBuf>,
}

impl TemplateEntry {
    pub fn name(&self) -> &str {
        self.manifest.name()
    }

    pub fn kind(&self) -> &TemplateKind {
        &self.manifest.template.kind
    }

    pub fn is_builtin(&self) -> bool {
        matches!(self.origin, TemplateOrigin::BuiltIn)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOutcome {
    pub name: String,
    pub changed: bool,
    pub from_version: String,
    pub to_version: String,
    pub from_revision: Option<String>,
    pub to_revision: Option<String>,
}

pub struct ResolvedDir {
    pub path: PathBuf,
    guard: Option<PathBuf>,
}

impl Drop for ResolvedDir {
    fn drop(&mut self) {
        if let Some(dir) = &self.guard {
            let _ = remove_dir_if_exists(dir);
        }
    }
}

pub struct Registry {
    templates_dir: PathBuf,
    scratch_dir: PathBuf,
}

impl Registry {
    pub fn new(templates_dir: impl Into<PathBuf>, scratch_dir: impl Into<PathBuf>) -> Self {
        Self {
            templates_dir: templates_dir.into(),
            scratch_dir: scratch_dir.into(),
        }
    }

    pub fn templates_dir(&self) -> &Path {
        &self.templates_dir
    }

    fn install_dir(&self, name: &str) -> PathBuf {
        self.templates_dir.join(name)
    }

    fn read_installed(&self, dir: &Path) -> TemplateResult<TemplateEntry> {
        let manifest = TemplateManifest::load(dir)?;
        let meta_text = read_to_string(&dir.join(INSTALL_META_FILE))?;
        let meta: InstalledMeta =
            toml::from_str(&meta_text).map_err(|err| TemplateError::Invalid {
                path: dir.join(INSTALL_META_FILE),
                message: err.message().to_string(),
            })?;
        Ok(TemplateEntry {
            manifest,
            origin: TemplateOrigin::Installed(meta),
            path: Some(dir.to_path_buf()),
        })
    }

    pub fn installed(&self) -> TemplateResult<Vec<TemplateEntry>> {
        let mut entries = Vec::new();
        if !self.templates_dir.is_dir() {
            return Ok(entries);
        }
        let mut dirs: Vec<PathBuf> = fs::read_dir(&self.templates_dir)
            .map_err(io_error("read directory", &self.templates_dir))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && !p
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            if let Ok(entry) = self.read_installed(&dir) {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    pub fn list(&self) -> TemplateResult<Vec<TemplateEntry>> {
        let mut entries: Vec<TemplateEntry> = builtin::list()
            .into_iter()
            .map(|template| TemplateEntry {
                manifest: template.manifest,
                origin: TemplateOrigin::BuiltIn,
                path: None,
            })
            .collect();
        entries.extend(self.installed()?);
        entries.sort_by(|a, b| (a.kind().label(), a.name()).cmp(&(b.kind().label(), b.name())));
        Ok(entries)
    }

    pub fn find(&self, name: &str, kind: Option<&TemplateKind>) -> TemplateResult<TemplateEntry> {
        let entries = self.list()?;
        let matches = |entry: &TemplateEntry| {
            entry.name() == name && kind.is_none_or(|wanted| entry.kind() == wanted)
        };
        if let Some(entry) = entries.iter().find(|e| matches(e)) {
            return Ok(entry.clone());
        }
        let candidates = entries
            .iter()
            .filter(|e| kind.is_none_or(|wanted| e.kind() == wanted))
            .map(|e| e.name());
        Err(TemplateError::NotFound {
            name: name.to_string(),
            suggestion: suggest(name, candidates),
        })
    }

    pub fn resolve_dir(&self, entry: &TemplateEntry) -> TemplateResult<ResolvedDir> {
        match &entry.origin {
            TemplateOrigin::Installed(_) => Ok(ResolvedDir {
                path: entry.path.clone().unwrap_or_default(),
                guard: None,
            }),
            TemplateOrigin::BuiltIn => {
                let template = builtin::list()
                    .into_iter()
                    .find(|t| {
                        t.manifest.name() == entry.name()
                            && t.manifest.template.kind == entry.manifest.template.kind
                    })
                    .ok_or_else(|| TemplateError::NotFound {
                        name: entry.name().to_string(),
                        suggestion: None,
                    })?;
                let dir = self
                    .scratch_dir
                    .join(format!("builtin-{}", unique_suffix()));
                template.extract(&dir)?;
                Ok(ResolvedDir {
                    path: dir.clone(),
                    guard: Some(dir),
                })
            }
        }
    }

    fn validated_manifest(root: &Path, current_version: &str) -> TemplateResult<TemplateManifest> {
        let report = validate_template_dir(root);
        if !report.is_valid() {
            return Err(TemplateError::Invalid {
                path: root.to_path_buf(),
                message: report.errors.join("; "),
            });
        }
        let manifest = report.manifest.ok_or_else(|| TemplateError::Invalid {
            path: root.to_path_buf(),
            message: "missing manifest".to_string(),
        })?;
        manifest.check_compatible(current_version)?;
        Ok(manifest)
    }

    fn write_installation(
        &self,
        root: &Path,
        manifest: &TemplateManifest,
        meta: &InstalledMeta,
    ) -> TemplateResult<PathBuf> {
        ensure_dir(&self.templates_dir)?;
        let final_dir = self.install_dir(manifest.name());
        let staging = temp_sibling(&final_dir, "stage");
        let result = (|| {
            copy_dir_filtered(root, &staging, &|rel| {
                !rel.components()
                    .any(|c| EXCLUDED_DIRS.iter().any(|d| c.as_os_str() == *d))
                    && rel != Path::new(INSTALL_META_FILE)
            })?;
            let text = toml::to_string_pretty(meta)
                .map_err(|err| TemplateError::Render(err.to_string()))?;
            write_atomic(&staging.join(INSTALL_META_FILE), text.as_bytes())?;
            remove_dir_if_exists(&final_dir)?;
            fs::rename(&staging, &final_dir).map_err(io_error("install template", &final_dir))?;
            Ok::<(), TemplateError>(())
        })();
        if let Err(err) = result {
            let _ = remove_dir_if_exists(&staging);
            return Err(err);
        }
        Ok(final_dir)
    }

    pub fn install(
        &self,
        source: &Source,
        fetcher: &Fetcher<'_>,
        force: bool,
        jaspe_version: &str,
    ) -> TemplateResult<TemplateEntry> {
        let fetched = fetcher.fetch(source, FetchOptions::default())?;
        let root = locate_root(&fetched.dir);
        let manifest = Self::validated_manifest(&root, jaspe_version)?;

        if let Some(existing) = self
            .list()?
            .into_iter()
            .find(|e| e.name() == manifest.name() && e.kind() == &manifest.template.kind)
        {
            if existing.is_builtin() {
                return Err(TemplateError::BuiltIn(manifest.name().to_string()));
            }
            if !force {
                return Err(TemplateError::AlreadyInstalled(manifest.name().to_string()));
            }
        }

        let now = now_unix();
        let meta = InstalledMeta {
            source: source.clone(),
            installed_at: now,
            updated_at: now,
            version: manifest.template.version.clone(),
            content_hash: hash_dir(&root)?,
            revision: fetched.revision.clone(),
        };
        let path = self.write_installation(&root, &manifest, &meta)?;
        Ok(TemplateEntry {
            manifest,
            origin: TemplateOrigin::Installed(meta),
            path: Some(path),
        })
    }

    pub fn update(
        &self,
        name: &str,
        fetcher: &Fetcher<'_>,
        jaspe_version: &str,
    ) -> TemplateResult<UpdateOutcome> {
        let entry = self.find(name, None)?;
        let TemplateOrigin::Installed(old_meta) = &entry.origin else {
            return Err(TemplateError::BuiltIn(name.to_string()));
        };
        let fetched = fetcher.fetch(&old_meta.source, FetchOptions { refresh: true })?;
        let root = locate_root(&fetched.dir);
        let manifest = Self::validated_manifest(&root, jaspe_version)?;
        if manifest.name() != entry.name() {
            return Err(TemplateError::Invalid {
                path: root,
                message: format!(
                    "the source now provides a template named `{}` instead of `{}`",
                    manifest.name(),
                    entry.name()
                ),
            });
        }
        let new_hash = hash_dir(&root)?;
        let changed = new_hash != old_meta.content_hash;
        let mut meta = InstalledMeta {
            updated_at: now_unix(),
            version: manifest.template.version.clone(),
            content_hash: new_hash,
            revision: fetched.revision.clone(),
            ..old_meta.clone()
        };
        if changed {
            self.write_installation(&root, &manifest, &meta)?;
        } else {
            meta.revision = old_meta.revision.clone().or(meta.revision);
            let path = entry.path.clone().unwrap_or_default();
            let text = toml::to_string_pretty(&meta)
                .map_err(|err| TemplateError::Render(err.to_string()))?;
            write_atomic(&path.join(INSTALL_META_FILE), text.as_bytes())?;
        }
        Ok(UpdateOutcome {
            name: name.to_string(),
            changed,
            from_version: old_meta.version.clone(),
            to_version: meta.version,
            from_revision: old_meta.revision.clone(),
            to_revision: meta.revision,
        })
    }

    pub fn remove(&self, name: &str) -> TemplateResult<TemplateEntry> {
        let entry = self.find(name, None)?;
        if entry.is_builtin() {
            return Err(TemplateError::BuiltIn(name.to_string()));
        }
        if let Some(path) = &entry.path {
            remove_dir_if_exists(path)?;
        }
        Ok(entry)
    }
}
