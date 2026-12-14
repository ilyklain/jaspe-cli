use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::fingerprint::Fingerprint;
use crate::model::{ProjectRecord, WorkspaceFile};

const MAX_SCANNED_SIBLINGS: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "candidate", rename_all = "lowercase")]
pub enum ProjectState {
    Ok,
    Missing,
    Moved(PathBuf),
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectStatus {
    pub record: ProjectRecord,
    #[serde(flatten)]
    pub state: ProjectState,
}

pub fn check(workspace: &WorkspaceFile) -> Vec<ProjectStatus> {
    let parents: Vec<PathBuf> = workspace
        .projects
        .iter()
        .filter(|p| p.path.is_dir())
        .filter_map(|p| p.path.parent().map(Path::to_path_buf))
        .collect();
    workspace
        .projects
        .iter()
        .map(|record| {
            let state = if record.path.is_dir() {
                ProjectState::Ok
            } else {
                match find_moved(record, workspace, &parents) {
                    Some(candidate) => ProjectState::Moved(candidate),
                    None => ProjectState::Missing,
                }
            };
            ProjectStatus {
                record: record.clone(),
                state,
            }
        })
        .collect()
}

fn find_moved(
    record: &ProjectRecord,
    workspace: &WorkspaceFile,
    known_parents: &[PathBuf],
) -> Option<PathBuf> {
    let mut search_roots: Vec<PathBuf> = Vec::new();
    let mut ancestor = record.path.parent();
    while let Some(dir) = ancestor {
        if dir.is_dir() {
            search_roots.push(dir.to_path_buf());
            break;
        }
        ancestor = dir.parent();
    }
    for parent in known_parents {
        if !search_roots.contains(parent) {
            search_roots.push(parent.clone());
        }
    }

    let registered: Vec<&Path> = workspace
        .projects
        .iter()
        .map(|p| p.path.as_path())
        .collect();
    let mut matches: Vec<PathBuf> = Vec::new();
    for root in search_roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten().take(MAX_SCANNED_SIBLINGS) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !path.is_dir()
                || name.starts_with('.')
                || name == "node_modules"
                || registered.contains(&path.as_path())
            {
                continue;
            }
            let candidate = Fingerprint::compute(&path);
            if candidate.matches(&record.fingerprint) && !matches.contains(&path) {
                matches.push(path);
            }
        }
    }
    if matches.len() == 1 {
        matches.pop()
    } else {
        None
    }
}
