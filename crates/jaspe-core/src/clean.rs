use std::fs;
use std::path::{Path, PathBuf};

use globset::{Glob, GlobSet, GlobSetBuilder};
use jaspe_config::ProjectHandle;
use jaspe_inspector::{InspectOptions, inspect};
use jaspe_utils::fs::{count_files, dir_size, normalize_relative, remove_within};

use crate::defaults::clean_defaults;
use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Artifact,
    Dependency,
}

#[derive(Debug, Clone)]
pub struct CleanEntry {
    pub relative: String,
    pub absolute: PathBuf,
    pub kind: EntryKind,
    pub bytes: u64,
    pub files: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CleanPlan {
    pub entries: Vec<CleanEntry>,
    pub preserved: Vec<String>,
}

impl CleanPlan {
    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CleanResult {
    pub removed: Vec<String>,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CleanOptions {
    pub include_deps: bool,
    pub extra_paths: Vec<String>,
}

const PROTECTED: [&str; 3] = [".git", "jaspe.toml", ".jaspe"];

fn has_glob(text: &str) -> bool {
    text.contains(['*', '?', '['])
}

fn expand(root: &Path, pattern: &str) -> Vec<String> {
    let normalized = pattern.replace('\\', "/");
    if !has_glob(&normalized) {
        return vec![normalized];
    }
    let (parent, name) = match normalized.rsplit_once('/') {
        Some((parent, name)) => (parent.to_string(), name.to_string()),
        None => (String::new(), normalized.clone()),
    };
    if has_glob(&parent) {
        return Vec::new();
    }
    let Ok(glob) = Glob::new(&name) else {
        return Vec::new();
    };
    let matcher = glob.compile_matcher();
    let dir = if parent.is_empty() {
        root.to_path_buf()
    } else {
        root.join(&parent)
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .flatten()
        .filter(|entry| matcher.is_match(entry.file_name().to_string_lossy().as_ref()))
        .map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            if parent.is_empty() {
                file
            } else {
                format!("{parent}/{file}")
            }
        })
        .collect();
    found.sort();
    found
}

fn preserve_set(patterns: &[String]) -> CoreResult<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = Glob::new(pattern.trim_end_matches('/')).map_err(|err| {
            CoreError::Invalid(format!("invalid preserve pattern `{pattern}`: {err}"))
        })?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|err| CoreError::Invalid(format!("invalid preserve patterns: {err}")))
}

fn is_preserved(set: &GlobSet, relative: &str) -> bool {
    set.is_match(relative)
        || relative
            .split('/')
            .scan(String::new(), |acc, part| {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(part);
                Some(acc.clone())
            })
            .any(|prefix| set.is_match(&prefix))
}

pub fn plan(handle: &ProjectHandle, options: &CleanOptions) -> CoreResult<CleanPlan> {
    let config = &handle.config;
    let report = inspect(&handle.root, &InspectOptions::default())?;
    let defaults = clean_defaults(&report);

    let mut candidates: Vec<(String, EntryKind)> = Vec::new();
    let artifact_patterns: Vec<String> = if config.clean.paths.is_empty() {
        let mut list = defaults.paths.clone();
        if let Some(output) = &config.build.output {
            list.push(output.clone());
        }
        list
    } else {
        config.clean.paths.clone()
    };
    for pattern in artifact_patterns.iter().chain(options.extra_paths.iter()) {
        for path in expand(&handle.root, pattern) {
            candidates.push((path, EntryKind::Artifact));
        }
    }
    if options.include_deps {
        let deps = if config.clean.deps.is_empty() {
            &defaults.deps
        } else {
            &config.clean.deps
        };
        for pattern in deps {
            for path in expand(&handle.root, pattern) {
                candidates.push((path, EntryKind::Dependency));
            }
        }
    }

    let preserve = preserve_set(&config.clean.preserve)?;
    let mut plan = CleanPlan::default();
    for (raw, kind) in candidates {
        let normalized = normalize_relative(&raw).map_err(|_| CoreError::Refused {
            action: format!("clean `{raw}`"),
            reason: "paths must stay inside the project".to_string(),
        })?;
        let relative = normalized
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if relative.is_empty() {
            return Err(CoreError::Refused {
                action: "clean the project root".to_string(),
                reason: "a clean path resolves to the project directory itself".to_string(),
            });
        }
        let first = relative.split('/').next().unwrap_or_default();
        if PROTECTED.contains(&first) {
            return Err(CoreError::Refused {
                action: format!("clean `{relative}`"),
                reason: format!("`{first}` is protected"),
            });
        }
        if plan.entries.iter().any(|e| e.relative == relative) {
            continue;
        }
        let absolute = handle.root.join(&normalized);
        let Ok(meta) = fs::symlink_metadata(&absolute) else {
            continue;
        };
        if is_preserved(&preserve, &relative) {
            plan.preserved.push(relative);
            continue;
        }
        let is_dir = meta.is_dir() && !meta.file_type().is_symlink();
        let (bytes, files) = if is_dir {
            (dir_size(&absolute)?, count_files(&absolute)?)
        } else {
            (meta.len(), 1)
        };
        plan.entries.push(CleanEntry {
            relative,
            absolute,
            kind,
            bytes,
            files,
            is_dir,
        });
    }
    Ok(plan)
}

pub fn execute(handle: &ProjectHandle, plan: &CleanPlan) -> CoreResult<CleanResult> {
    let mut result = CleanResult::default();
    for entry in &plan.entries {
        remove_within(&entry.absolute, &handle.root)?;
        result.removed.push(entry.relative.clone());
        result.freed_bytes += entry.bytes;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::project::PROJECT_FILE;

    fn project(toml: &str) -> (tempfile::TempDir, ProjectHandle) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PROJECT_FILE), toml).unwrap();
        let handle = ProjectHandle::load(dir.path()).unwrap();
        (dir, handle)
    }

    fn touch(root: &Path, relative: &str, bytes: usize) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn removes_configured_paths_and_reports_sizes() {
        let (dir, handle) =
            project("[project]\nname = \"p\"\n[clean]\npaths = [\"out\", \"tmp.log\"]\n");
        touch(dir.path(), "out/a.txt", 10);
        touch(dir.path(), "out/deep/b.txt", 20);
        touch(dir.path(), "tmp.log", 5);
        touch(dir.path(), "keep.txt", 1);
        let plan = plan(&handle, &CleanOptions::default()).unwrap();
        assert_eq!(plan.entries.len(), 2);
        assert_eq!(plan.total_bytes(), 35);
        let result = execute(&handle, &plan).unwrap();
        assert_eq!(result.removed.len(), 2);
        assert!(!dir.path().join("out").exists());
        assert!(dir.path().join("keep.txt").exists());
    }

    #[test]
    fn preserve_patterns_and_dependencies() {
        let (dir, handle) = project(
            "[project]\nname = \"p\"\n[clean]\npaths = [\"dist\", \"build\"]\ndeps = [\"vendor\"]\npreserve = [\"dist\"]\n",
        );
        touch(dir.path(), "dist/x", 1);
        touch(dir.path(), "build/x", 1);
        touch(dir.path(), "vendor/x", 1);
        let without = plan(&handle, &CleanOptions::default()).unwrap();
        assert_eq!(without.entries.len(), 1);
        assert_eq!(without.preserved, vec!["dist".to_string()]);
        let with = plan(
            &handle,
            &CleanOptions {
                include_deps: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(with.entries.len(), 2);
        assert!(with.entries.iter().any(|e| e.kind == EntryKind::Dependency));
    }

    #[test]
    fn escapes_and_protected_paths_are_refused() {
        for bad in ["../outside", ".git", "jaspe.toml", "."] {
            let (dir, handle) = project(&format!(
                "[project]\nname = \"p\"\n[clean]\npaths = [\"{bad}\"]\n"
            ));
            touch(dir.path(), ".git/config", 1);
            assert!(plan(&handle, &CleanOptions::default()).is_err(), "{bad}");
        }
    }

    #[test]
    fn globs_expand_in_one_directory() {
        let (dir, handle) = project("[project]\nname = \"p\"\n[clean]\npaths = [\"*.egg-info\"]\n");
        touch(dir.path(), "pkg.egg-info/PKG-INFO", 1);
        touch(dir.path(), "other/x", 1);
        let plan = plan(&handle, &CleanOptions::default()).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].relative, "pkg.egg-info");
    }

    #[test]
    fn defaults_follow_the_project_type() {
        let (dir, handle) = project("[project]\nname = \"p\"\n");
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        touch(dir.path(), "target/debug/x", 3);
        let plan = plan(&handle, &CleanOptions::default()).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].relative, "target");
    }
}
