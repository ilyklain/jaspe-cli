use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum FsError {
    #[error("failed to {action} `{}`: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("refusing to touch `{}` because it is outside of `{}`", path.display(), root.display())]
    OutsideRoot { path: PathBuf, root: PathBuf },
    #[error("refusing to remove `{}` because it is a protected location", .0.display())]
    Protected(PathBuf),
    #[error("`{0}` is not a safe relative path")]
    UnsafeRelative(String),
}

impl Diagnostic for FsError {
    fn category(&self) -> ErrorCategory {
        match self {
            FsError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound => {
                ErrorCategory::NotFound
            }
            FsError::Io { .. } => ErrorCategory::General,
            FsError::OutsideRoot { .. } | FsError::Protected(_) | FsError::UnsafeRelative(_) => {
                ErrorCategory::Usage
            }
        }
    }
}

pub type FsResult<T> = Result<T, FsError>;

pub fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> FsError + use<> {
    let path = path.to_path_buf();
    move |source| FsError::Io {
        action,
        path,
        source,
    }
}

pub fn ensure_dir(path: &Path) -> FsResult<()> {
    fs::create_dir_all(path).map_err(io_error("create directory", path))
}

pub fn read_to_string(path: &Path) -> FsResult<String> {
    fs::read_to_string(path).map_err(io_error("read", path))
}

pub fn read(path: &Path) -> FsResult<Vec<u8>> {
    fs::read(path).map_err(io_error("read", path))
}

pub fn read_optional(path: &Path) -> FsResult<Option<String>> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(FsError::Io {
            action: "read",
            path: path.to_path_buf(),
            source,
        }),
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{:x}-{}", std::process::id(), nanos, count)
}

pub fn temp_sibling(path: &Path, label: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "jaspe".to_string());
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}.{label}-{}", unique_suffix()))
}

pub fn write_atomic(path: &Path, contents: &[u8]) -> FsResult<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_dir(parent)?;
    }
    let tmp = temp_sibling(path, "tmp");
    let result = (|| {
        let mut file = fs::File::create(&tmp).map_err(io_error("create", &tmp))?;
        file.write_all(contents).map_err(io_error("write", &tmp))?;
        file.sync_all().map_err(io_error("flush", &tmp))?;
        drop(file);
        fs::rename(&tmp, path).map_err(io_error("replace", path))
    })();
    if result.is_err() && tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn is_dir_empty(path: &Path) -> FsResult<bool> {
    let mut entries = fs::read_dir(path).map_err(io_error("read directory", path))?;
    Ok(entries.next().is_none())
}

pub fn dir_size(path: &Path) -> FsResult<u64> {
    let meta = fs::symlink_metadata(path).map_err(io_error("inspect", path))?;
    if meta.file_type().is_symlink() {
        return Ok(0);
    }
    if meta.is_file() {
        return Ok(meta.len());
    }
    let mut total = 0;
    for entry in fs::read_dir(path).map_err(io_error("read directory", path))? {
        let entry = entry.map_err(io_error("read directory", path))?;
        total += dir_size(&entry.path())?;
    }
    Ok(total)
}

pub fn count_files(path: &Path) -> FsResult<u64> {
    let meta = fs::symlink_metadata(path).map_err(io_error("inspect", path))?;
    if meta.is_file() {
        return Ok(1);
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0;
    for entry in fs::read_dir(path).map_err(io_error("read directory", path))? {
        let entry = entry.map_err(io_error("read directory", path))?;
        total += count_files(&entry.path())?;
    }
    Ok(total)
}

pub fn copy_dir_filtered(src: &Path, dst: &Path, filter: &dyn Fn(&Path) -> bool) -> FsResult<u64> {
    copy_dir_inner(src, dst, Path::new(""), filter)
}

pub fn copy_dir_all(src: &Path, dst: &Path) -> FsResult<u64> {
    copy_dir_filtered(src, dst, &|_| true)
}

fn copy_dir_inner(
    src: &Path,
    dst: &Path,
    rel: &Path,
    filter: &dyn Fn(&Path) -> bool,
) -> FsResult<u64> {
    ensure_dir(dst)?;
    let mut copied = 0;
    let mut entries = fs::read_dir(src)
        .map_err(io_error("read directory", src))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error("read directory", src))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_type = entry
            .file_type()
            .map_err(io_error("inspect", &entry.path()))?;
        let rel_path = rel.join(entry.file_name());
        if !filter(&rel_path) || file_type.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copied += copy_dir_inner(&entry.path(), &target, &rel_path, filter)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(io_error("copy", &entry.path()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

pub fn normalize_relative(rel: &str) -> FsResult<PathBuf> {
    let candidate = rel.replace('\\', "/");
    let path = Path::new(&candidate);
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(FsError::UnsafeRelative(rel.to_string()));
            }
        }
    }
    Ok(out)
}

pub fn safe_join(root: &Path, rel: &str) -> FsResult<PathBuf> {
    Ok(root.join(normalize_relative(rel)?))
}

pub fn canonicalize(path: &Path) -> FsResult<PathBuf> {
    let canonical = fs::canonicalize(path).map_err(io_error("resolve", path))?;
    Ok(strip_verbatim(canonical))
}

pub fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

pub fn is_within(path: &Path, root: &Path) -> FsResult<bool> {
    let root = canonicalize(root)?;
    let path = canonicalize(path)?;
    Ok(path.starts_with(&root))
}

pub fn remove_within(path: &Path, root: &Path) -> FsResult<()> {
    let meta = fs::symlink_metadata(path).map_err(io_error("inspect", path))?;
    let canonical_root = canonicalize(root)?;
    let resolved = if meta.file_type().is_symlink() {
        let parent = path
            .parent()
            .ok_or_else(|| FsError::Protected(path.to_path_buf()))?;
        let name = path
            .file_name()
            .ok_or_else(|| FsError::Protected(path.to_path_buf()))?;
        canonicalize(parent)?.join(name)
    } else {
        canonicalize(path)?
    };
    if resolved == canonical_root || resolved.parent().is_none() {
        return Err(FsError::Protected(path.to_path_buf()));
    }
    if !resolved.starts_with(&canonical_root) {
        return Err(FsError::OutsideRoot {
            path: path.to_path_buf(),
            root: root.to_path_buf(),
        });
    }
    if meta.file_type().is_symlink() {
        return remove_symlink(path);
    }
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(io_error("remove directory", path))
    } else {
        fs::remove_file(path).map_err(io_error("remove file", path))
    }
}

fn remove_symlink(path: &Path) -> FsResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(_) => fs::remove_dir(path).map_err(io_error("remove link", path)),
    }
}

pub fn remove_dir_if_exists(path: &Path) -> FsResult<bool> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            clear_readonly(path);
            match fs::remove_dir_all(path) {
                Ok(()) => Ok(true),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(source) => Err(FsError::Io {
                    action: "remove directory",
                    path: path.to_path_buf(),
                    source,
                }),
            }
        }
        Err(source) => Err(FsError::Io {
            action: "remove directory",
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn clear_readonly(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut perms = meta.permissions();
    if perms.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
    if meta.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            clear_readonly(&entry.path());
        }
    }
}

pub fn remove_file_if_exists(path: &Path) -> FsResult<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(FsError::Io {
            action: "remove file",
            path: path.to_path_buf(),
            source,
        }),
    }
}

pub fn display_relative(path: &Path, base: &Path) -> String {
    let shown = path.strip_prefix(base).unwrap_or(path);
    let text = shown.to_string_lossy().replace('\\', "/");
    if text.is_empty() {
        ".".to_string()
    } else {
        text
    }
}

pub fn set_executable(path: &Path) -> FsResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)
            .map_err(io_error("inspect", path))?
            .permissions();
        perms.set_mode(perms.mode() | 0o755);
        fs::set_permissions(path, perms).map_err(io_error("set permissions on", path))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_traversal() {
        assert!(normalize_relative("../etc").is_err());
        assert!(normalize_relative("/abs").is_err());
        assert!(normalize_relative("a/../../b").is_err());
        assert_eq!(
            normalize_relative("./a/b").unwrap(),
            PathBuf::from("a").join("b")
        );
        assert_eq!(
            normalize_relative("a\\b").unwrap(),
            PathBuf::from("a").join("b")
        );
    }

    #[test]
    fn atomic_write_replaces_content() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested").join("file.txt");
        write_atomic(&file, b"one").unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        let leftovers = fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1);
    }

    #[test]
    fn remove_within_protects_root_and_outside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir_all(root.join("build")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        assert!(matches!(
            remove_within(&root, &root),
            Err(FsError::Protected(_))
        ));
        assert!(matches!(
            remove_within(&outside, &root),
            Err(FsError::OutsideRoot { .. })
        ));
        remove_within(&root.join("build"), &root).unwrap();
        assert!(!root.join("build").exists());
    }

    #[test]
    fn copy_respects_filter() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("skip")).unwrap();
        fs::write(src.join("keep.txt"), "k").unwrap();
        fs::write(src.join("skip").join("x.txt"), "x").unwrap();
        let dst = dir.path().join("dst");
        let copied = copy_dir_filtered(&src, &dst, &|p| !p.starts_with("skip")).unwrap();
        assert_eq!(copied, 1);
        assert!(dst.join("keep.txt").exists());
        assert!(!dst.join("skip").exists());
        assert_eq!(dir_size(&dst).unwrap(), 1);
    }
}
