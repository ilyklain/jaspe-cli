use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::sdk::{Failure, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub relative: String,
    pub is_dir: bool,
    pub size: u64,
    pub depth: usize,
}

pub fn parse_ignore(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf> {
    let candidate = Path::new(relative);
    let escapes = candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)));
    if candidate.is_absolute() || relative.starts_with(['/', '\\']) || escapes {
        return Err(Failure::new("bad_path", format!("`{relative}` must be a path inside the project"))
            .with_hint("use a relative path without `..`"));
    }
    Ok(root.join(candidate))
}

pub fn walk(base: &Path, start: &Path, ignore: &[String], max_depth: usize) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    visit(base, start, ignore, max_depth, 0, &mut entries)?;
    Ok(entries)
}

fn visit(base: &Path, dir: &Path, ignore: &[String], max_depth: usize, depth: usize, out: &mut Vec<Entry>) -> Result<()> {
    let mut children: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    children.sort_by_key(|child| child.file_name());
    for child in children {
        let name = child.file_name().to_string_lossy().into_owned();
        if ignore.iter().any(|skip| skip == &name) {
            continue;
        }
        let path = child.path();
        let metadata = child.metadata()?;
        let relative = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(Entry {
            relative,
            is_dir: metadata.is_dir(),
            size: if metadata.is_file() { metadata.len() } else { 0 },
            depth,
        });
        if metadata.is_dir() && depth + 1 < max_depth {
            visit(base, &path, ignore, max_depth, depth + 1, out)?;
        }
    }
    Ok(())
}
