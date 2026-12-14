use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_utils::fs::{
    copy_dir_all, dir_size, ensure_dir, io_error, remove_dir_if_exists, temp_sibling, write_atomic,
};
use jaspe_utils::hash::{hash_dir, sha256_file, sha256_str};
use jaspe_utils::time::now_unix;
use serde::Serialize;

use crate::entry::{Entry, EntryKind, EntryMeta, Freshness};
use crate::error::{CacheError, CacheResult};
use crate::policy::CachePolicy;

const META_FILE: &str = "meta.json";
const TMP_DIR: &str = "tmp";

#[derive(Debug, Clone)]
pub struct Cache {
    root: PathBuf,
    policy: CachePolicy,
}

#[derive(Debug, Clone, Default)]
pub struct StoreOptions {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub revision: Option<String>,
    pub ttl: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "reason", rename_all = "lowercase")]
pub enum EntryState {
    Fresh,
    Expired,
    Corrupt(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryReport {
    pub kind: EntryKind,
    pub key: String,
    pub source: String,
    pub size: u64,
    pub created: u64,
    pub last_used: u64,
    pub expires_at: u64,
    #[serde(flatten)]
    pub state: EntryState,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct KindInfo {
    pub entries: usize,
    pub bytes: u64,
    pub expired: usize,
    pub corrupt: usize,
    pub oldest: Option<u64>,
    pub newest: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CacheInfo {
    pub root: PathBuf,
    pub enabled: bool,
    pub ttl_secs: u64,
    pub max_bytes: u64,
    pub offline: bool,
    pub downloads: KindInfo,
    pub templates: KindInfo,
    pub temp_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RemovalReport {
    pub entries: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    pub expired: RemovalReport,
    pub corrupt: RemovalReport,
    pub evicted: RemovalReport,
    pub leftovers: RemovalReport,
}

impl PruneReport {
    pub fn total_entries(&self) -> usize {
        self.expired.entries + self.corrupt.entries + self.evicted.entries + self.leftovers.entries
    }

    pub fn total_bytes(&self) -> u64 {
        self.expired.bytes + self.corrupt.bytes + self.evicted.bytes + self.leftovers.bytes
    }
}

impl Cache {
    pub fn open(root: impl Into<PathBuf>, policy: CachePolicy) -> Self {
        Self {
            root: root.into(),
            policy,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn policy(&self) -> &CachePolicy {
        &self.policy
    }

    pub fn key_for(source: &str) -> String {
        sha256_str(source)
    }

    pub fn tmp_dir(&self) -> CacheResult<PathBuf> {
        let dir = self.root.join(TMP_DIR);
        ensure_dir(&dir)?;
        Ok(dir)
    }

    fn kind_dir(&self, kind: EntryKind) -> PathBuf {
        self.root.join(kind.dir_name())
    }

    fn entry_dir(&self, kind: EntryKind, key: &str) -> PathBuf {
        self.kind_dir(kind).join(key)
    }

    fn payload_path(dir: &Path, kind: EntryKind) -> PathBuf {
        match kind {
            EntryKind::Download => dir.join("data"),
            EntryKind::Template => dir.join("tree"),
        }
    }

    fn read_meta(dir: &Path) -> Result<EntryMeta, String> {
        let file = dir.join(META_FILE);
        let text =
            fs::read_to_string(&file).map_err(|err| format!("cannot read metadata: {err}"))?;
        serde_json::from_str(&text).map_err(|err| format!("invalid metadata: {err}"))
    }

    fn write_meta(dir: &Path, meta: &EntryMeta) -> CacheResult<()> {
        let text = serde_json::to_string_pretty(meta).map_err(|err| CacheError::Metadata {
            path: dir.display().to_string(),
            message: err.to_string(),
        })?;
        write_atomic(&dir.join(META_FILE), text.as_bytes())?;
        Ok(())
    }

    fn verify(dir: &Path, meta: &EntryMeta, deep: bool) -> Result<(), String> {
        let payload = Self::payload_path(dir, meta.kind);
        match meta.kind {
            EntryKind::Download => {
                let data = fs::metadata(&payload).map_err(|_| "payload is missing".to_string())?;
                if !data.is_file() || data.len() != meta.size {
                    return Err("payload size does not match its metadata".to_string());
                }
                if deep {
                    let actual = sha256_file(&payload).map_err(|err| err.to_string())?;
                    if actual != meta.sha256 {
                        return Err("payload checksum does not match its metadata".to_string());
                    }
                }
            }
            EntryKind::Template => {
                if !payload.is_dir() {
                    return Err("payload is missing".to_string());
                }
                if deep {
                    let actual = hash_dir(&payload).map_err(|err| err.to_string())?;
                    if actual != meta.sha256 {
                        return Err("payload checksum does not match its metadata".to_string());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn lookup(&self, kind: EntryKind, source: &str) -> CacheResult<Option<Entry>> {
        let key = Self::key_for(source);
        let dir = self.entry_dir(kind, &key);
        if !dir.exists() {
            return Ok(None);
        }
        let verdict = Self::read_meta(&dir).and_then(|meta| {
            if meta.source != source || meta.kind != kind {
                return Err("metadata belongs to a different source".to_string());
            }
            Self::verify(&dir, &meta, true).map(|()| meta)
        });
        match verdict {
            Ok(meta) => {
                let path = Self::payload_path(&dir, kind);
                Ok(Some(Entry { meta, path }))
            }
            Err(_) => {
                remove_dir_if_exists(&dir)?;
                Ok(None)
            }
        }
    }

    pub fn store_file(
        &self,
        source: &str,
        file: &Path,
        options: StoreOptions,
    ) -> CacheResult<Entry> {
        let size = fs::metadata(file).map_err(io_error("inspect", file))?.len();
        let sha256 = sha256_file(file)?;
        self.install(
            EntryKind::Download,
            source,
            options,
            size,
            sha256,
            |payload| {
                if fs::rename(file, payload).is_err() {
                    fs::copy(file, payload).map_err(io_error("copy", file))?;
                    let _ = fs::remove_file(file);
                }
                Ok(())
            },
        )
    }

    pub fn store_tree(
        &self,
        source: &str,
        tree: &Path,
        options: StoreOptions,
    ) -> CacheResult<Entry> {
        let sha256 = hash_dir(tree)?;
        let size = dir_size(tree)?;
        self.install(
            EntryKind::Template,
            source,
            options,
            size,
            sha256,
            |payload| {
                copy_dir_all(tree, payload)?;
                Ok(())
            },
        )
    }

    fn install(
        &self,
        kind: EntryKind,
        source: &str,
        options: StoreOptions,
        size: u64,
        sha256: String,
        place: impl FnOnce(&Path) -> CacheResult<()>,
    ) -> CacheResult<Entry> {
        let key = Self::key_for(source);
        let kind_dir = self.kind_dir(kind);
        ensure_dir(&kind_dir)?;
        let final_dir = kind_dir.join(&key);
        let staging = temp_sibling(&final_dir, "stage");
        ensure_dir(&staging)?;
        let now = now_unix();
        let meta = EntryMeta {
            key: key.clone(),
            kind,
            source: source.to_string(),
            created: now,
            validated: now,
            last_used: now,
            ttl_secs: options.ttl.unwrap_or(self.policy.ttl).as_secs(),
            size,
            sha256,
            etag: options.etag,
            last_modified: options.last_modified,
            revision: options.revision,
        };
        let outcome = (|| {
            place(&Self::payload_path(&staging, kind))?;
            Self::write_meta(&staging, &meta)
        })();
        if let Err(err) = outcome {
            let _ = remove_dir_if_exists(&staging);
            return Err(err);
        }
        remove_dir_if_exists(&final_dir)?;
        if let Err(err) = fs::rename(&staging, &final_dir) {
            let _ = remove_dir_if_exists(&staging);
            return Err(CacheError::Fs(io_error("install cache entry", &final_dir)(
                err,
            )));
        }
        Ok(Entry {
            path: Self::payload_path(&final_dir, kind),
            meta,
        })
    }

    pub fn mark_validated(&self, entry: &Entry, options: StoreOptions) -> CacheResult<Entry> {
        let dir = self.entry_dir(entry.meta.kind, &entry.meta.key);
        let mut meta = entry.meta.clone();
        let now = now_unix();
        meta.validated = now;
        meta.last_used = now;
        if let Some(ttl) = options.ttl {
            meta.ttl_secs = ttl.as_secs();
        }
        if options.etag.is_some() {
            meta.etag = options.etag;
        }
        if options.last_modified.is_some() {
            meta.last_modified = options.last_modified;
        }
        if options.revision.is_some() {
            meta.revision = options.revision;
        }
        Self::write_meta(&dir, &meta)?;
        Ok(Entry {
            meta,
            path: entry.path.clone(),
        })
    }

    pub fn touch(&self, entry: &Entry) -> CacheResult<()> {
        let dir = self.entry_dir(entry.meta.kind, &entry.meta.key);
        let mut meta = entry.meta.clone();
        meta.last_used = now_unix();
        Self::write_meta(&dir, &meta)
    }

    pub fn invalidate(&self, kind: EntryKind, source: &str) -> CacheResult<bool> {
        let dir = self.entry_dir(kind, &Self::key_for(source));
        Ok(remove_dir_if_exists(&dir)?)
    }

    pub fn entries(&self, deep: bool) -> CacheResult<Vec<EntryReport>> {
        let now = now_unix();
        let mut reports = Vec::new();
        for kind in EntryKind::ALL {
            for dir in self.entry_dirs(kind)? {
                let key = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let disk_size = dir_size(&dir).unwrap_or(0);
                let report = match Self::read_meta(&dir) {
                    Ok(meta) => {
                        let state = match Self::verify(&dir, &meta, deep) {
                            Err(reason) => EntryState::Corrupt(reason),
                            Ok(()) => match meta.freshness(now) {
                                Freshness::Fresh => EntryState::Fresh,
                                Freshness::Expired => EntryState::Expired,
                            },
                        };
                        EntryReport {
                            kind,
                            key,
                            source: meta.source.clone(),
                            size: meta.size,
                            created: meta.created,
                            last_used: meta.last_used,
                            expires_at: meta.expires_at(),
                            state,
                        }
                    }
                    Err(reason) => EntryReport {
                        kind,
                        key,
                        source: String::new(),
                        size: disk_size,
                        created: 0,
                        last_used: 0,
                        expires_at: 0,
                        state: EntryState::Corrupt(reason),
                    },
                };
                reports.push(report);
            }
        }
        Ok(reports)
    }

    fn entry_dirs(&self, kind: EntryKind) -> CacheResult<Vec<PathBuf>> {
        let dir = self.kind_dir(kind);
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut dirs = Vec::new();
        for entry in fs::read_dir(&dir).map_err(io_error("read directory", &dir))? {
            let entry = entry.map_err(io_error("read directory", &dir))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() && !name.starts_with('.') {
                dirs.push(path);
            }
        }
        dirs.sort();
        Ok(dirs)
    }

    fn leftover_dirs(&self) -> CacheResult<Vec<PathBuf>> {
        let mut leftovers = Vec::new();
        for kind in EntryKind::ALL {
            let dir = self.kind_dir(kind);
            if !dir.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&dir).map_err(io_error("read directory", &dir))? {
                let entry = entry.map_err(io_error("read directory", &dir))?;
                if entry.file_name().to_string_lossy().starts_with('.') {
                    leftovers.push(entry.path());
                }
            }
        }
        Ok(leftovers)
    }

    pub fn info(&self) -> CacheResult<CacheInfo> {
        let reports = self.entries(false)?;
        let mut downloads = KindInfo::default();
        let mut templates = KindInfo::default();
        for report in &reports {
            let info = match report.kind {
                EntryKind::Download => &mut downloads,
                EntryKind::Template => &mut templates,
            };
            info.entries += 1;
            info.bytes += report.size;
            match report.state {
                EntryState::Expired => info.expired += 1,
                EntryState::Corrupt(_) => info.corrupt += 1,
                EntryState::Fresh => {}
            }
            if report.created > 0 {
                info.oldest = Some(
                    info.oldest
                        .map_or(report.created, |v| v.min(report.created)),
                );
                info.newest = Some(
                    info.newest
                        .map_or(report.created, |v| v.max(report.created)),
                );
            }
        }
        let temp_dir = self.root.join(TMP_DIR);
        let temp_bytes = if temp_dir.is_dir() {
            dir_size(&temp_dir).unwrap_or(0)
        } else {
            0
        };
        let total_bytes = downloads.bytes + templates.bytes + temp_bytes;
        Ok(CacheInfo {
            root: self.root.clone(),
            enabled: self.policy.enabled,
            ttl_secs: self.policy.ttl.as_secs(),
            max_bytes: self.policy.max_bytes,
            offline: self.policy.offline,
            downloads,
            templates,
            temp_bytes,
            total_bytes,
        })
    }

    pub fn clean(&self, kinds: &[EntryKind]) -> CacheResult<RemovalReport> {
        let mut report = RemovalReport::default();
        for &kind in kinds {
            for dir in self.entry_dirs(kind)? {
                report.bytes += dir_size(&dir).unwrap_or(0);
                remove_dir_if_exists(&dir)?;
                report.entries += 1;
            }
        }
        if kinds.len() == EntryKind::ALL.len() {
            report.bytes += self.clear_tmp()?;
        }
        Ok(report)
    }

    fn clear_tmp(&self) -> CacheResult<u64> {
        let tmp = self.root.join(TMP_DIR);
        if !tmp.is_dir() {
            return Ok(0);
        }
        let bytes = dir_size(&tmp).unwrap_or(0);
        remove_dir_if_exists(&tmp)?;
        Ok(bytes)
    }

    pub fn prune(&self) -> CacheResult<PruneReport> {
        let mut report = PruneReport::default();
        for leftover in self.leftover_dirs()? {
            report.leftovers.bytes += dir_size(&leftover).unwrap_or(0);
            remove_dir_if_exists(&leftover)?;
            report.leftovers.entries += 1;
        }
        report.leftovers.bytes += self.clear_tmp()?;

        let mut survivors = Vec::new();
        for entry in self.entries(true)? {
            let dir = self.entry_dir(entry.kind, &entry.key);
            match entry.state {
                EntryState::Corrupt(_) => {
                    remove_dir_if_exists(&dir)?;
                    report.corrupt.entries += 1;
                    report.corrupt.bytes += entry.size;
                }
                EntryState::Expired => {
                    remove_dir_if_exists(&dir)?;
                    report.expired.entries += 1;
                    report.expired.bytes += entry.size;
                }
                EntryState::Fresh => survivors.push(entry),
            }
        }

        let mut total: u64 = survivors.iter().map(|e| e.size).sum();
        survivors.sort_by_key(|e| e.last_used);
        for entry in survivors {
            if total <= self.policy.max_bytes {
                break;
            }
            remove_dir_if_exists(&self.entry_dir(entry.kind, &entry.key))?;
            total = total.saturating_sub(entry.size);
            report.evicted.entries += 1;
            report.evicted.bytes += entry.size;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache_in(dir: &Path, policy: CachePolicy) -> Cache {
        Cache::open(dir.join("cache"), policy)
    }

    fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn stores_and_looks_up_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_in(dir.path(), CachePolicy::default());
        assert!(
            cache
                .lookup(EntryKind::Download, "https://x/a")
                .unwrap()
                .is_none()
        );
        let src = write(dir.path(), "a.bin", "payload");
        let stored = cache
            .store_file(
                "https://x/a",
                &src,
                StoreOptions {
                    etag: Some("\"v1\"".into()),
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        assert_eq!(fs::read_to_string(&stored.path).unwrap(), "payload");
        let found = cache
            .lookup(EntryKind::Download, "https://x/a")
            .unwrap()
            .unwrap();
        assert_eq!(found.meta.etag.as_deref(), Some("\"v1\""));
        assert!(found.is_fresh(now_unix()));
    }

    #[test]
    fn corrupt_payload_is_discarded_on_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_in(dir.path(), CachePolicy::default());
        let src = write(dir.path(), "a.bin", "payload");
        let stored = cache
            .store_file("https://x/a", &src, StoreOptions::default())
            .unwrap();
        fs::write(&stored.path, "tampered").unwrap();
        assert!(
            cache
                .lookup(EntryKind::Download, "https://x/a")
                .unwrap()
                .is_none()
        );
        assert!(!stored.path.exists());
    }

    #[test]
    fn trees_are_cached_with_integrity() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_in(dir.path(), CachePolicy::default());
        let tree = dir.path().join("tpl");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::write(tree.join("sub").join("f.txt"), "x").unwrap();
        cache
            .store_tree(
                "github:o/r",
                &tree,
                StoreOptions {
                    revision: Some("abc".into()),
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        let found = cache
            .lookup(EntryKind::Template, "github:o/r")
            .unwrap()
            .unwrap();
        assert_eq!(found.meta.revision.as_deref(), Some("abc"));
        assert!(found.path.join("sub").join("f.txt").is_file());
        fs::write(found.path.join("sub").join("f.txt"), "evil").unwrap();
        assert!(
            cache
                .lookup(EntryKind::Template, "github:o/r")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn prune_removes_expired_corrupt_and_oversized() {
        let dir = tempfile::tempdir().unwrap();
        let policy = CachePolicy::default().with_max_bytes(10);
        let cache = cache_in(dir.path(), policy);
        let expired = cache
            .store_file(
                "u/expired",
                &write(dir.path(), "e", "1234"),
                StoreOptions {
                    ttl: Some(Duration::from_secs(0)),
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        assert!(!expired.is_fresh(now_unix()));
        let broken = cache
            .store_file(
                "u/broken",
                &write(dir.path(), "b", "5678"),
                StoreOptions::default(),
            )
            .unwrap();
        fs::write(&broken.path, "zz").unwrap();
        cache
            .store_file(
                "u/old",
                &write(dir.path(), "o", "123456"),
                StoreOptions::default(),
            )
            .unwrap();
        cache
            .store_file(
                "u/new",
                &write(dir.path(), "n", "abcdef"),
                StoreOptions::default(),
            )
            .unwrap();
        fs::create_dir_all(cache.root().join("downloads").join(".junk-1")).unwrap();

        let old_entry = cache.lookup(EntryKind::Download, "u/old").unwrap().unwrap();
        let mut meta = old_entry.meta.clone();
        meta.last_used = 1;
        Cache::write_meta(&cache.entry_dir(EntryKind::Download, &meta.key), &meta).unwrap();

        let report = cache.prune().unwrap();
        assert_eq!(report.expired.entries, 1);
        assert_eq!(report.corrupt.entries, 1);
        assert_eq!(report.evicted.entries, 1);
        assert_eq!(report.leftovers.entries, 1);
        assert!(
            cache
                .lookup(EntryKind::Download, "u/old")
                .unwrap()
                .is_none()
        );
        assert!(
            cache
                .lookup(EntryKind::Download, "u/new")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn info_and_clean() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_in(dir.path(), CachePolicy::default());
        cache
            .store_file(
                "u/a",
                &write(dir.path(), "a", "aaaa"),
                StoreOptions::default(),
            )
            .unwrap();
        let tree = dir.path().join("t");
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join("x"), "xx").unwrap();
        cache
            .store_tree("t/a", &tree, StoreOptions::default())
            .unwrap();
        let info = cache.info().unwrap();
        assert_eq!(info.downloads.entries, 1);
        assert_eq!(info.templates.entries, 1);
        assert_eq!(info.total_bytes, 6);
        let removed = cache.clean(&[EntryKind::Download]).unwrap();
        assert_eq!(removed.entries, 1);
        assert_eq!(cache.info().unwrap().downloads.entries, 0);
        assert_eq!(cache.info().unwrap().templates.entries, 1);
        cache.clean(&EntryKind::ALL).unwrap();
        assert_eq!(cache.info().unwrap().templates.entries, 0);
    }

    #[test]
    fn mark_validated_extends_freshness() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_in(dir.path(), CachePolicy::default());
        let stored = cache
            .store_file(
                "u/a",
                &write(dir.path(), "a", "aaaa"),
                StoreOptions {
                    ttl: Some(Duration::from_secs(0)),
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        assert!(!stored.is_fresh(now_unix()));
        let renewed = cache
            .mark_validated(
                &stored,
                StoreOptions {
                    ttl: Some(Duration::from_secs(3_600)),
                    ..StoreOptions::default()
                },
            )
            .unwrap();
        assert!(renewed.is_fresh(now_unix()));
        assert!(
            cache
                .lookup(EntryKind::Download, "u/a")
                .unwrap()
                .unwrap()
                .is_fresh(now_unix())
        );
    }
}
