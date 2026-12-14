use std::path::Path;
use std::time::Duration;

use jaspe_inspector::{InspectOptions, inspect};
use jaspe_utils::process::{capture_with_timeout, find_executable};
use serde::{Deserialize, Serialize};

const MARKER_FILES: [&str; 12] = [
    "jaspe.toml",
    "package.json",
    "Cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "Dockerfile",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "Gemfile",
    "composer.json",
    "deno.json",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<String>,
}

impl Fingerprint {
    pub fn compute(path: &Path) -> Self {
        let markers: Vec<String> = MARKER_FILES
            .iter()
            .filter(|marker| path.join(marker).exists())
            .map(|m| (*m).to_string())
            .collect();
        let manifest_name = inspect(path, &InspectOptions::default())
            .ok()
            .filter(|report| !report.ecosystems.is_empty() || report.has_jaspe_config)
            .map(|report| report.name);
        Self {
            manifest_name,
            root_commit: root_commit(path),
            markers,
        }
    }

    pub fn matches(&self, other: &Fingerprint) -> bool {
        if let (Some(a), Some(b)) = (&self.root_commit, &other.root_commit) {
            return a == b;
        }
        let names_match =
            matches!((&self.manifest_name, &other.manifest_name), (Some(a), Some(b)) if a == b);
        if !names_match {
            return false;
        }
        if self.markers.is_empty() {
            return true;
        }
        let shared = self
            .markers
            .iter()
            .filter(|m| other.markers.contains(m))
            .count();
        shared * 2 >= self.markers.len()
    }
}

fn root_commit(path: &Path) -> Option<String> {
    if !path.join(".git").exists() {
        return None;
    }
    let git = find_executable("git")?;
    let mut command = std::process::Command::new(git);
    command
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .current_dir(path);
    let output = capture_with_timeout(command, Duration::from_secs(5)).ok()?;
    if !output.success() {
        return None;
    }
    output
        .stdout
        .lines()
        .next()
        .map(|line| line.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_rules() {
        let base = Fingerprint {
            manifest_name: Some("app".into()),
            root_commit: None,
            markers: vec!["package.json".into(), "Dockerfile".into()],
        };
        let same = base.clone();
        assert!(base.matches(&same));
        let other_name = Fingerprint {
            manifest_name: Some("other".into()),
            ..base.clone()
        };
        assert!(!base.matches(&other_name));
        let committed_a = Fingerprint {
            root_commit: Some("abc".into()),
            ..base.clone()
        };
        let committed_b = Fingerprint {
            root_commit: Some("def".into()),
            manifest_name: Some("app".into()),
            ..base.clone()
        };
        assert!(!committed_a.matches(&committed_b));
        assert!(committed_a.matches(&Fingerprint {
            root_commit: Some("abc".into()),
            manifest_name: None,
            markers: vec![]
        }));
    }

    #[test]
    fn computes_from_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("package.json"), r#"{"name":"demo"}"#).unwrap();
        let fingerprint = Fingerprint::compute(dir.path());
        assert_eq!(fingerprint.manifest_name.as_deref(), Some("demo"));
        assert_eq!(fingerprint.markers, vec!["package.json".to_string()]);
    }
}
