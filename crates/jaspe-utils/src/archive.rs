use std::fs;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};

use crate::error::{Diagnostic, ErrorCategory};
use crate::fs::{FsError, ensure_dir, io_error, set_executable};

pub const MAX_FILES: usize = 20_000;
pub const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Fs(#[from] FsError),
}

impl Diagnostic for ArchiveError {
    fn category(&self) -> ErrorCategory {
        match self {
            ArchiveError::Invalid(_) => ErrorCategory::General,
            ArchiveError::Fs(inner) => inner.category(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtractStats {
    pub files: usize,
    pub bytes: u64,
    pub skipped_links: usize,
}

fn invalid(message: impl Into<String>) -> ArchiveError {
    ArchiveError::Invalid(message.into())
}

pub fn extract_tar_gz(
    file: &Path,
    dest: &Path,
    strip: usize,
) -> Result<ExtractStats, ArchiveError> {
    let handle = fs::File::open(file).map_err(io_error("open", file))?;
    let mut archive = Archive::new(GzDecoder::new(BufReader::new(handle)));
    ensure_dir(dest)?;
    let mut stats = ExtractStats::default();
    let entries = archive
        .entries()
        .map_err(|err| invalid(format!("cannot read `{}`: {err}", file.display())))?;
    for entry in entries {
        let mut entry = entry.map_err(|err| invalid(err.to_string()))?;
        let kind = entry.header().entry_type();
        if matches!(kind, EntryType::Symlink | EntryType::Link) {
            stats.skipped_links += 1;
            continue;
        }
        if !matches!(
            kind,
            EntryType::Regular | EntryType::Continuous | EntryType::Directory
        ) {
            continue;
        }
        let raw = entry
            .path()
            .map_err(|err| invalid(err.to_string()))?
            .into_owned();
        let Some(relative) = sanitize(&raw, strip)? else {
            continue;
        };
        let target = dest.join(&relative);
        if kind == EntryType::Directory {
            ensure_dir(&target)?;
            continue;
        }
        stats.files += 1;
        if stats.files > MAX_FILES {
            return Err(invalid(format!(
                "archive contains more than {MAX_FILES} files"
            )));
        }
        if let Some(parent) = target.parent() {
            ensure_dir(parent)?;
        }
        let remaining = MAX_TOTAL_BYTES.saturating_sub(stats.bytes);
        let mut out = fs::File::create(&target).map_err(io_error("create", &target))?;
        let mut limited = (&mut entry).take(remaining + 1);
        let written = std::io::copy(&mut limited, &mut out).map_err(io_error("write", &target))?;
        stats.bytes += written;
        if stats.bytes > MAX_TOTAL_BYTES {
            return Err(invalid(format!(
                "archive expands to more than {} MB",
                MAX_TOTAL_BYTES / (1024 * 1024)
            )));
        }
        drop(out);
        if entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0) {
            set_executable(&target)?;
        }
    }
    Ok(stats)
}

fn sanitize(raw: &Path, strip: usize) -> Result<Option<PathBuf>, ArchiveError> {
    let mut parts = Vec::new();
    for component in raw.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid(format!(
                    "unsafe path `{}` in archive",
                    raw.display()
                )));
            }
        }
    }
    if parts.len() <= strip {
        return Ok(None);
    }
    Ok(Some(parts.into_iter().skip(strip).collect()))
}

pub fn top_level_dir(dir: &Path) -> Option<PathBuf> {
    let mut entries = fs::read_dir(dir).ok()?.flatten();
    let first = entries.next()?;
    if entries.next().is_some() || !first.path().is_dir() {
        return None;
    }
    Some(first.path())
}

pub fn pack_tar_gz(
    source_dir: &Path,
    output: &Path,
    prefix: Option<&str>,
) -> Result<u64, ArchiveError> {
    use flate2::Compression;
    use flate2::write::GzEncoder;

    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_dir(parent)?;
    }
    let file = fs::File::create(output).map_err(io_error("create", output))?;
    let encoder = GzEncoder::new(file, Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut count = 0;
    pack_dir(&mut builder, source_dir, Path::new(""), prefix, &mut count)?;
    let encoder = builder
        .into_inner()
        .map_err(|err| invalid(err.to_string()))?;
    encoder.finish().map_err(|err| invalid(err.to_string()))?;
    Ok(count)
}

fn pack_dir<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    base: &Path,
    rel: &Path,
    prefix: Option<&str>,
    count: &mut u64,
) -> Result<(), ArchiveError> {
    let dir = base.join(rel);
    let mut entries = fs::read_dir(&dir)
        .map_err(io_error("read directory", &dir))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error("read directory", &dir))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_type = entry
            .file_type()
            .map_err(io_error("inspect", &entry.path()))?;
        let child = rel.join(entry.file_name());
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            pack_dir(builder, base, &child, prefix, count)?;
        } else if file_type.is_file() {
            let archive_name = match prefix {
                Some(prefix) => Path::new(prefix).join(&child),
                None => child.clone(),
            };
            builder
                .append_path_with_name(entry.path(), archive_name)
                .map_err(|err| {
                    invalid(format!("cannot add `{}`: {err}", entry.path().display()))
                })?;
            *count += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod testing {
    use std::io::Write;
    use std::path::Path;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    pub fn build_tar_gz(path: &Path, files: &[(&str, &str)]) {
        let file = std::fs::File::create(path).unwrap();
        let encoder = GzEncoder::new(file, Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        for (name, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, name, content.as_bytes())
                .unwrap();
        }
        builder
            .into_inner()
            .unwrap()
            .finish()
            .unwrap()
            .flush()
            .unwrap();
    }

    pub fn build_raw_tar_gz(path: &Path, name: &[u8], content: &str) {
        let file = std::fs::File::create(path).unwrap();
        let encoder = GzEncoder::new(file, Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.as_old_mut().name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        builder.append(&header, content.as_bytes()).unwrap();
        builder
            .into_inner()
            .unwrap()
            .finish()
            .unwrap()
            .flush()
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{build_raw_tar_gz, build_tar_gz};
    use super::*;

    #[test]
    fn extracts_and_strips_top_level() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        build_tar_gz(
            &archive,
            &[
                ("repo-abc/template.toml", "x"),
                ("repo-abc/src/main.rs", "fn main() {}"),
            ],
        );
        let dest = dir.path().join("out");
        let stats = extract_tar_gz(&archive, &dest, 1).unwrap();
        assert_eq!(stats.files, 2);
        assert_eq!(
            fs::read_to_string(dest.join("src").join("main.rs")).unwrap(),
            "fn main() {}"
        );

        let dest2 = dir.path().join("out2");
        extract_tar_gz(&archive, &dest2, 0).unwrap();
        assert_eq!(
            top_level_dir(&dest2).unwrap().file_name().unwrap(),
            "repo-abc"
        );
    }

    #[test]
    fn rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.tar.gz");
        build_raw_tar_gz(&archive, b"../escape.txt", "boom");
        let dest = dir.path().join("out");
        assert!(extract_tar_gz(&archive, &dest, 0).is_err());
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn corrupt_archives_fail_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bad.tar.gz");
        fs::write(&archive, "not an archive").unwrap();
        assert!(extract_tar_gz(&archive, &dir.path().join("out"), 0).is_err());
    }

    #[test]
    fn pack_and_extract_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(src.join("a.txt"), "a").unwrap();
        fs::write(src.join("nested").join("b.txt"), "b").unwrap();
        let archive = dir.path().join("out").join("bundle.tar.gz");
        assert_eq!(pack_tar_gz(&src, &archive, Some("bundle")).unwrap(), 2);
        let dest = dir.path().join("dest");
        extract_tar_gz(&archive, &dest, 1).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("nested").join("b.txt")).unwrap(),
            "b"
        );
    }
}
