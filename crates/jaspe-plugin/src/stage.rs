use std::fs;
use std::path::{Path, PathBuf};

use jaspe_cache::{DownloadRequest, Downloader};
use jaspe_utils::archive::{extract_tar_gz, pack_tar_gz, top_level_dir};
use jaspe_utils::fs::{ensure_dir, io_error, read, remove_dir_if_exists, unique_suffix};
use jaspe_utils::hash::sha256_bytes;

use crate::error::{PluginError, PluginResult};
use crate::host::PluginHost;
use crate::manifest::{INSTALLED_WASM, MANIFEST_FILE, PluginManifest};
use crate::source::PluginSource;

const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
const DOC_FILES: [&str; 5] = [
    "README.md",
    "LICENSE",
    "LICENSE-MIT",
    "LICENSE-APACHE",
    "CHANGELOG.md",
];

#[derive(Debug)]
pub struct Prepared {
    pub manifest: PluginManifest,
    pub sha256: String,
    pub source: String,
    pub staged: PathBuf,
    scratch: PathBuf,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = remove_dir_if_exists(&self.scratch);
    }
}

pub(crate) fn find_plugin_root(dir: &Path) -> PluginResult<PathBuf> {
    if dir.join(MANIFEST_FILE).is_file() {
        return Ok(dir.to_path_buf());
    }
    if let Some(inner) = top_level_dir(dir)
        && inner.join(MANIFEST_FILE).is_file()
    {
        return Ok(inner);
    }
    Err(PluginError::Invalid {
        path: dir.to_path_buf(),
        message: format!("no `{MANIFEST_FILE}` found at the top level"),
    })
}

pub fn stage_plugin(root: &Path, dest: &Path) -> PluginResult<(PluginManifest, String)> {
    let mut manifest = PluginManifest::load(root)?;
    let wasm = manifest.entry_path(root)?;
    if !wasm.is_file() {
        return Err(PluginError::Invalid {
            path: wasm,
            message: format!(
                "the module `{}` does not exist; build it first with `cargo build --target wasm32-wasip1 --release`",
                manifest.entry.file
            ),
        });
    }
    let size = fs::metadata(&wasm)
        .map_err(io_error("inspect", &wasm))?
        .len();
    if size > MAX_WASM_BYTES {
        return Err(PluginError::Invalid {
            path: wasm,
            message: format!("the module is {size} bytes, above the {MAX_WASM_BYTES} byte limit"),
        });
    }
    let bytes = read(&wasm)?;
    PluginHost::new()
        .inspect_module(&bytes)
        .map_err(|message| PluginError::Invalid {
            path: wasm.clone(),
            message,
        })?;
    let sha256 = sha256_bytes(&bytes);

    ensure_dir(dest)?;
    let target = dest.join(INSTALLED_WASM);
    fs::write(&target, &bytes).map_err(io_error("write", &target))?;
    manifest.entry.file = INSTALLED_WASM.to_string();
    let text = toml::to_string_pretty(&manifest).map_err(|err| PluginError::Invalid {
        path: root.to_path_buf(),
        message: format!("the manifest could not be rewritten: {err}"),
    })?;
    let manifest_target = dest.join(MANIFEST_FILE);
    fs::write(&manifest_target, text).map_err(io_error("write", &manifest_target))?;
    for doc in DOC_FILES {
        let from = root.join(doc);
        if from.is_file() {
            let to = dest.join(doc);
            fs::copy(&from, &to).map_err(io_error("copy", &from))?;
        }
    }
    Ok((manifest, sha256))
}

pub fn pack_plugin(root: &Path, output: &Path) -> PluginResult<PackReport> {
    let scratch = root
        .join("target")
        .join(format!(".jaspe-pack-{}", unique_suffix()));
    let outcome = (|| {
        let stage = scratch.join("stage");
        let (manifest, sha256) = stage_plugin(root, &stage)?;
        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_dir(parent)?;
        }
        let bytes = pack_tar_gz(&stage, output, None)?;
        Ok(PackReport {
            name: manifest.plugin.name.clone(),
            version: manifest.plugin.version.clone(),
            sha256,
            archive_bytes: bytes,
        })
    })();
    let _ = remove_dir_if_exists(&scratch);
    outcome
}

#[derive(Debug, Clone)]
pub struct PackReport {
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub archive_bytes: u64,
}

pub fn prepare(
    plugins_dir: &Path,
    source: &PluginSource,
    downloader: Option<&Downloader>,
    refresh: bool,
) -> PluginResult<Prepared> {
    ensure_dir(plugins_dir)?;
    let scratch = plugins_dir.join(format!(".staging-{}", unique_suffix()));
    ensure_dir(&scratch)?;
    let mut guard = Prepared {
        manifest: placeholder_manifest(),
        sha256: String::new(),
        source: source.canonical(),
        staged: scratch.join("stage"),
        scratch: scratch.clone(),
    };

    let extract_to = scratch.join("extract");
    let root = match source {
        PluginSource::Dir(path) => path.clone(),
        PluginSource::Archive(file) => {
            extract_tar_gz(file, &extract_to, 0)?;
            find_plugin_root(&extract_to)?
        }
        PluginSource::Url(_) | PluginSource::GitHub { .. } => {
            let downloader = downloader.ok_or_else(|| PluginError::BadSource {
                source_text: source.canonical(),
                message: "remote sources need a download cache".to_string(),
            })?;
            let url = source.download_url().unwrap_or_default();
            let request = DownloadRequest::new(&url)
                .max_bytes(MAX_DOWNLOAD_BYTES)
                .revalidate(refresh || source.tracks_latest());
            let downloaded = downloader.fetch(&request)?;
            let extracted = extract_tar_gz(&downloaded.path, &extract_to, 0);
            downloaded.cleanup();
            extracted?;
            find_plugin_root(&extract_to)?
        }
    };

    let (manifest, sha256) = stage_plugin(&root, &guard.staged)?;
    guard.manifest = manifest;
    guard.sha256 = sha256;
    Ok(guard)
}

fn placeholder_manifest() -> PluginManifest {
    PluginManifest {
        plugin: crate::manifest::PluginMeta {
            name: String::new(),
            version: "0.0.0".to_string(),
            description: String::new(),
            authors: Vec::new(),
            license: None,
            homepage: None,
        },
        compatibility: Default::default(),
        entry: crate::manifest::Entry {
            kind: crate::manifest::EntryKind::Wasm,
            file: INSTALLED_WASM.to_string(),
        },
        commands: Vec::new(),
        capabilities: Default::default(),
        options: Vec::new(),
        limits: Default::default(),
    }
}
