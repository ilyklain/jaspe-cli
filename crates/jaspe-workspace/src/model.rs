use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::fingerprint::Fingerprint;

pub const WORKSPACE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub name: String,
    pub path: PathBuf,
    pub added: u64,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened: Option<u64>,
    #[serde(default)]
    pub fingerprint: Fingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFile {
    pub schema_version: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub created: u64,
    #[serde(default)]
    pub projects: Vec<ProjectRecord>,
}

impl WorkspaceFile {
    pub fn new(name: &str, description: &str, created: u64) -> Self {
        Self {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            name: name.to_string(),
            description: description.to_string(),
            created,
            projects: Vec::new(),
        }
    }

    pub fn project(&self, name: &str) -> Option<&ProjectRecord> {
        self.projects.iter().find(|p| p.name == name)
    }
}
