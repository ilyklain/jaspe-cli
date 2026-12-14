use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Download,
    Template,
}

impl EntryKind {
    pub const ALL: [EntryKind; 2] = [EntryKind::Download, EntryKind::Template];

    pub fn dir_name(self) -> &'static str {
        match self {
            EntryKind::Download => "downloads",
            EntryKind::Template => "templates",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EntryKind::Download => "downloads",
            EntryKind::Template => "templates",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "download" | "downloads" => Some(EntryKind::Download),
            "template" | "templates" => Some(EntryKind::Template),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryMeta {
    pub key: String,
    pub kind: EntryKind,
    pub source: String,
    pub created: u64,
    pub validated: u64,
    pub last_used: u64,
    pub ttl_secs: u64,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl EntryMeta {
    pub fn expires_at(&self) -> u64 {
        self.validated.saturating_add(self.ttl_secs)
    }

    pub fn freshness(&self, now: u64) -> Freshness {
        if now < self.expires_at() {
            Freshness::Fresh
        } else {
            Freshness::Expired
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    Fresh,
    Expired,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub meta: EntryMeta,
    pub path: PathBuf,
}

impl Entry {
    pub fn is_fresh(&self, now: u64) -> bool {
        self.meta.freshness(now) == Freshness::Fresh
    }
}
