use std::fs;
use std::path::{Path, PathBuf};

use crate::model::InspectOptions;

pub struct Context<'a> {
    pub root: &'a Path,
    pub options: &'a InspectOptions,
}

impl<'a> Context<'a> {
    pub fn new(root: &'a Path, options: &'a InspectOptions) -> Self {
        Self { root, options }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).exists()
    }

    pub fn is_file(&self, rel: &str) -> bool {
        self.path(rel).is_file()
    }

    pub fn is_dir(&self, rel: &str) -> bool {
        self.path(rel).is_dir()
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.path(rel)).ok()
    }

    pub fn any_exists(&self, candidates: &[&str]) -> Option<String> {
        candidates
            .iter()
            .find(|candidate| self.exists(candidate))
            .map(|c| (*c).to_string())
    }

    pub fn files_with_prefix(&self, prefix: &str, suffix: &str) -> Vec<String> {
        let mut found: Vec<String> = fs::read_dir(self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (entry.path().is_file() && name.starts_with(prefix) && name.ends_with(suffix))
                    .then_some(name)
            })
            .collect();
        found.sort();
        found
    }

    pub fn gitignore_covers(&self, entry: &str) -> bool {
        let Some(text) = self.read(".gitignore") else {
            return false;
        };
        let wanted = entry.trim_matches('/');
        text.lines().map(str::trim).any(|line| {
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                return false;
            }
            let normalized = line.trim_start_matches("**/").trim_matches('/');
            normalized == wanted
                || normalized == format!("{wanted}/*")
                || normalized == format!("{wanted}/**")
        })
    }
}
