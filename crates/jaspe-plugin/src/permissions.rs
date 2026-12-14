use std::path::{Path, PathBuf};

use jaspe_utils::fs::normalize_relative;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigAccess {
    #[default]
    None,
    Plugin,
    Full,
}

impl ConfigAccess {
    pub fn label(self) -> &'static str {
        match self {
            ConfigAccess::None => "none",
            ConfigAccess::Plugin => "own configuration table",
            ConfigAccess::Full => "entire jaspe.toml",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Capabilities {
    pub filesystem_read: Vec<String>,
    pub filesystem_write: Vec<String>,
    pub network: Vec<String>,
    pub env: Vec<String>,
    pub project_config: ConfigAccess,
}

pub fn normalize_path_entry(entry: &str) -> Result<String, String> {
    let path = normalize_relative(entry).map_err(|_| {
        format!("path `{entry}` must be relative to the project and must not contain `..`")
    })?;
    let text = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    Ok(if text.is_empty() {
        ".".to_string()
    } else {
        text
    })
}

pub fn validate_host_pattern(pattern: &str) -> Result<(), String> {
    let body = pattern.strip_prefix("*.").unwrap_or(pattern);
    let valid = !body.is_empty()
        && body.len() <= 253
        && body.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "network entry `{pattern}` must be a host name such as `api.github.com` or `*.example.com`, without scheme or port"
        ))
    }
}

pub fn host_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    match pattern.strip_prefix("*.") {
        Some(suffix) => host.len() > suffix.len() + 1 && host.ends_with(&format!(".{suffix}")),
        None => pattern == host,
    }
}

fn path_covers(parent: &str, child: &str) -> bool {
    if parent == "." {
        return true;
    }
    child == parent || child.starts_with(&format!("{parent}/"))
}

impl Capabilities {
    pub fn normalize(&mut self) -> Result<(), String> {
        for list in [&mut self.filesystem_read, &mut self.filesystem_write] {
            let mut normalized = Vec::with_capacity(list.len());
            for entry in list.iter() {
                let value = normalize_path_entry(entry)?;
                if !normalized.contains(&value) {
                    normalized.push(value);
                }
            }
            *list = normalized;
        }
        for host in &mut self.network {
            validate_host_pattern(host)?;
            *host = host.to_ascii_lowercase();
        }
        self.network.dedup();
        for key in &self.env {
            jaspe_utils::validate::validate_env_key(key)?;
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.filesystem_read.is_empty()
            && self.filesystem_write.is_empty()
            && self.network.is_empty()
            && self.env.is_empty()
            && self.project_config == ConfigAccess::None
    }

    pub fn read_covered(&self, path: &str) -> bool {
        self.filesystem_read
            .iter()
            .chain(self.filesystem_write.iter())
            .any(|granted| path_covers(granted, path))
    }

    pub fn write_covered(&self, path: &str) -> bool {
        self.filesystem_write
            .iter()
            .any(|granted| path_covers(granted, path))
    }

    pub fn network_covered(&self, host: &str) -> bool {
        self.network
            .iter()
            .any(|pattern| host_matches(pattern, host))
    }

    pub fn network_pattern_covered(&self, requested: &str) -> bool {
        self.network.iter().any(|granted| {
            granted == requested
                || match (granted.strip_prefix("*."), requested.strip_prefix("*.")) {
                    (Some(suffix), Some(req_suffix)) => {
                        req_suffix == suffix || req_suffix.ends_with(&format!(".{suffix}"))
                    }
                    (Some(_), None) => host_matches(granted, requested),
                    _ => false,
                }
        })
    }

    pub fn env_covered(&self, key: &str) -> bool {
        self.env.iter().any(|granted| granted == key)
    }

    pub fn effective(&self, granted: &Capabilities) -> Capabilities {
        Capabilities {
            filesystem_read: self
                .filesystem_read
                .iter()
                .filter(|path| granted.read_covered(path))
                .cloned()
                .collect(),
            filesystem_write: self
                .filesystem_write
                .iter()
                .filter(|path| granted.write_covered(path))
                .cloned()
                .collect(),
            network: self
                .network
                .iter()
                .filter(|host| granted.network_pattern_covered(host))
                .cloned()
                .collect(),
            env: self
                .env
                .iter()
                .filter(|key| granted.env_covered(key))
                .cloned()
                .collect(),
            project_config: self.project_config.min(granted.project_config),
        }
    }

    pub fn missing_from(&self, granted: &Capabilities) -> Vec<String> {
        let effective = self.effective(granted);
        let mut missing = Vec::new();
        for path in &self.filesystem_read {
            if !effective.filesystem_read.contains(path) {
                missing.push(format!("read files in `{path}`"));
            }
        }
        for path in &self.filesystem_write {
            if !effective.filesystem_write.contains(path) {
                missing.push(format!("write files in `{path}`"));
            }
        }
        for host in &self.network {
            if !effective.network.contains(host) {
                missing.push(format!("connect to `{host}`"));
            }
        }
        for key in &self.env {
            if !effective.env.contains(key) {
                missing.push(format!("read environment variable `{key}`"));
            }
        }
        if self.project_config > effective.project_config {
            missing.push(format!("read {}", self.project_config.label()));
        }
        missing
    }

    pub fn union(&self, other: &Capabilities) -> Capabilities {
        fn merge(a: &[String], b: &[String]) -> Vec<String> {
            let mut out = a.to_vec();
            for item in b {
                if !out.contains(item) {
                    out.push(item.clone());
                }
            }
            out
        }
        Capabilities {
            filesystem_read: merge(&self.filesystem_read, &other.filesystem_read),
            filesystem_write: merge(&self.filesystem_write, &other.filesystem_write),
            network: merge(&self.network, &other.network),
            env: merge(&self.env, &other.env),
            project_config: self.project_config.max(other.project_config),
        }
    }

    pub fn describe(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for path in &self.filesystem_read {
            lines.push(format!("read files in `{path}`"));
        }
        for path in &self.filesystem_write {
            lines.push(format!("write files in `{path}`"));
        }
        for host in &self.network {
            lines.push(format!("connect to `{host}`"));
        }
        for key in &self.env {
            lines.push(format!("read environment variable `{key}`"));
        }
        if self.project_config != ConfigAccess::None {
            lines.push(format!("read {}", self.project_config.label()));
        }
        lines
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub host: PathBuf,
    pub guest: String,
    pub writable: bool,
}

pub fn plan_mounts(project_root: &Path, effective: &Capabilities) -> Vec<Mount> {
    let mut mounts: Vec<Mount> = Vec::new();
    let mut push = |relative: &str, writable: bool| {
        let host = if relative == "." {
            project_root.to_path_buf()
        } else {
            project_root.join(relative)
        };
        let guest = if relative == "." {
            "/project".to_string()
        } else {
            format!("/project/{relative}")
        };
        if let Some(existing) = mounts.iter_mut().find(|m| m.guest == guest) {
            existing.writable |= writable;
        } else {
            mounts.push(Mount {
                host,
                guest,
                writable,
            });
        }
    };
    for path in &effective.filesystem_read {
        push(path, false);
    }
    for path in &effective.filesystem_write {
        push(path, true);
    }
    mounts.sort_by_key(|m| m.guest.len());
    mounts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(read: &[&str], write: &[&str], network: &[&str]) -> Capabilities {
        let mut value = Capabilities {
            filesystem_read: read.iter().map(|s| s.to_string()).collect(),
            filesystem_write: write.iter().map(|s| s.to_string()).collect(),
            network: network.iter().map(|s| s.to_string()).collect(),
            ..Capabilities::default()
        };
        value.normalize().unwrap();
        value
    }

    #[test]
    fn normalization_rejects_escapes() {
        let mut value = Capabilities {
            filesystem_read: vec!["../secrets".into()],
            ..Capabilities::default()
        };
        assert!(value.normalize().is_err());
        let mut absolute = Capabilities {
            filesystem_write: vec!["/etc".into()],
            ..Capabilities::default()
        };
        assert!(absolute.normalize().is_err());
    }

    #[test]
    fn normalization_cleans_paths_and_hosts() {
        let value = caps(&["./src//", "src"], &[], &["API.GitHub.com"]);
        assert_eq!(value.filesystem_read, vec!["src".to_string()]);
        assert_eq!(value.network, vec!["api.github.com".to_string()]);
    }

    #[test]
    fn invalid_hosts_are_rejected() {
        for bad in [
            "https://example.com",
            "exa mple.com",
            "",
            "-a.com",
            "a..com",
            "example.com:80",
        ] {
            assert!(validate_host_pattern(bad).is_err(), "{bad}");
        }
        assert!(validate_host_pattern("*.example.com").is_ok());
    }

    #[test]
    fn wildcard_matching() {
        assert!(host_matches("*.example.com", "api.example.com"));
        assert!(host_matches("*.example.com", "a.b.example.com"));
        assert!(!host_matches("*.example.com", "example.com"));
        assert!(!host_matches("*.example.com", "badexample.com"));
        assert!(host_matches("api.github.com", "API.github.com"));
    }

    #[test]
    fn effective_is_intersection() {
        let requested = caps(
            &["src", "docs"],
            &["dist"],
            &["api.github.com", "evil.test"],
        );
        let granted = caps(&["src"], &[], &["api.github.com"]);
        let effective = requested.effective(&granted);
        assert_eq!(effective.filesystem_read, vec!["src".to_string()]);
        assert!(effective.filesystem_write.is_empty());
        assert_eq!(effective.network, vec!["api.github.com".to_string()]);
        assert_eq!(requested.missing_from(&granted).len(), 3);
    }

    #[test]
    fn root_grant_covers_children_and_write_implies_read() {
        let granted = caps(&["."], &["dist"], &[]);
        assert!(granted.read_covered("src/deep"));
        assert!(granted.read_covered("dist/out"));
        assert!(granted.write_covered("dist/out"));
        assert!(!granted.write_covered("src"));
    }

    #[test]
    fn config_access_is_capped_by_grant() {
        let requested = Capabilities {
            project_config: ConfigAccess::Full,
            ..Capabilities::default()
        };
        let granted = Capabilities {
            project_config: ConfigAccess::Plugin,
            ..Capabilities::default()
        };
        assert_eq!(
            requested.effective(&granted).project_config,
            ConfigAccess::Plugin
        );
        assert_eq!(requested.missing_from(&granted).len(), 1);
    }

    #[test]
    fn mounts_merge_write_over_read() {
        let value = caps(&["src", "dist"], &["dist"], &[]);
        let mounts = plan_mounts(Path::new("/p"), &value);
        let dist = mounts.iter().find(|m| m.guest == "/project/dist").unwrap();
        assert!(dist.writable);
        let src = mounts.iter().find(|m| m.guest == "/project/src").unwrap();
        assert!(!src.writable);
        assert_eq!(mounts.len(), 2);
    }
}
