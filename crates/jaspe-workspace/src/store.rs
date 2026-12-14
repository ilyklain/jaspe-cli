use std::fs;
use std::path::{Path, PathBuf};

use jaspe_utils::fs::{canonicalize, ensure_dir, read_optional, read_to_string, write_atomic};
use jaspe_utils::text::suggest;
use jaspe_utils::time::now_unix;
use jaspe_utils::validate::validate_project_name;

use crate::error::{WorkspaceError, WorkspaceResult};
use crate::fingerprint::Fingerprint;
use crate::model::{ProjectRecord, WorkspaceFile};
use crate::status::{ProjectStatus, check};

pub struct WorkspaceStore {
    dir: PathBuf,
    state_file: PathBuf,
}

impl WorkspaceStore {
    pub fn new(dir: impl Into<PathBuf>, state_file: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            state_file: state_file.into(),
        }
    }

    fn file_for(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.toml"))
    }

    pub fn names(&self) -> WorkspaceResult<Vec<String>> {
        if !self.dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .map_err(jaspe_utils::fs::io_error("read directory", &self.dir))?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                (path.extension().is_some_and(|ext| ext == "toml"))
                    .then(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                    .flatten()
            })
            .collect();
        names.sort();
        Ok(names)
    }

    pub fn exists(&self, name: &str) -> bool {
        self.file_for(name).is_file()
    }

    pub fn load(&self, name: &str) -> WorkspaceResult<WorkspaceFile> {
        let file = self.file_for(name);
        let Some(text) = read_optional(&file)? else {
            return Err(WorkspaceError::UnknownWorkspace(name.to_string()));
        };
        toml::from_str(&text).map_err(|err| WorkspaceError::Corrupt {
            path: file,
            message: err.message().to_string(),
        })
    }

    pub fn save(&self, workspace: &WorkspaceFile) -> WorkspaceResult<()> {
        let text = toml::to_string_pretty(workspace).map_err(|err| WorkspaceError::Corrupt {
            path: self.file_for(&workspace.name),
            message: err.to_string(),
        })?;
        write_atomic(&self.file_for(&workspace.name), text.as_bytes())?;
        Ok(())
    }

    pub fn active_name(&self) -> WorkspaceResult<Option<String>> {
        let Some(text) = read_optional(&self.state_file)? else {
            return Ok(None);
        };
        let table: toml::Table = toml::from_str(&text).unwrap_or_default();
        Ok(table
            .get("workspace")
            .and_then(|w| w.get("active"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .filter(|name| self.exists(name)))
    }

    pub fn set_active(&self, name: &str) -> WorkspaceResult<()> {
        if !self.exists(name) {
            return Err(WorkspaceError::UnknownWorkspace(name.to_string()));
        }
        let mut table: toml::Table = match read_optional(&self.state_file)? {
            Some(text) => toml::from_str(&text).unwrap_or_default(),
            None => toml::Table::new(),
        };
        let mut section = table
            .remove("workspace")
            .and_then(|v| v.try_into::<toml::Table>().ok())
            .unwrap_or_default();
        section.insert("active".to_string(), toml::Value::String(name.to_string()));
        table.insert("workspace".to_string(), toml::Value::Table(section));
        let text = toml::to_string_pretty(&table).map_err(|err| WorkspaceError::Corrupt {
            path: self.state_file.clone(),
            message: err.to_string(),
        })?;
        write_atomic(&self.state_file, text.as_bytes())?;
        Ok(())
    }

    pub fn resolve(&self, explicit: Option<&str>) -> WorkspaceResult<WorkspaceFile> {
        match explicit {
            Some(name) => self.load(name),
            None => {
                let active = self
                    .active_name()?
                    .ok_or(WorkspaceError::NoActiveWorkspace)?;
                self.load(&active)
            }
        }
    }

    pub fn init(&self, name: &str, description: &str) -> WorkspaceResult<WorkspaceFile> {
        validate_project_name(name).map_err(WorkspaceError::InvalidName)?;
        if self.exists(name) {
            return Err(WorkspaceError::WorkspaceExists(name.to_string()));
        }
        ensure_dir(&self.dir)?;
        let workspace = WorkspaceFile::new(name, description, now_unix());
        self.save(&workspace)?;
        if self.active_name()?.is_none() {
            self.set_active(name)?;
        }
        Ok(workspace)
    }

    pub fn add(
        &self,
        workspace: &mut WorkspaceFile,
        path: &Path,
        name: Option<&str>,
    ) -> WorkspaceResult<ProjectRecord> {
        if !path.is_dir() {
            return Err(WorkspaceError::NotADirectory(path.to_path_buf()));
        }
        let path = canonicalize(path)?;
        if let Some(existing) = workspace.projects.iter().find(|p| p.path == path) {
            return Err(WorkspaceError::DuplicatePath {
                name: existing.name.clone(),
                path,
            });
        }
        let fingerprint = Fingerprint::compute(&path);
        let chosen = match name {
            Some(name) => name.to_string(),
            None => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or_else(|| {
                    WorkspaceError::InvalidName("cannot derive a name from this path".to_string())
                })?,
        };
        validate_project_name(&chosen).map_err(WorkspaceError::InvalidName)?;
        if workspace.project(&chosen).is_some() {
            return Err(WorkspaceError::DuplicateName(chosen));
        }
        let kind = jaspe_inspector::inspect(&path, &jaspe_inspector::InspectOptions::default())
            .map(|report| report.kind_label())
            .unwrap_or_else(|_| "Unknown".to_string());
        let record = ProjectRecord {
            name: chosen,
            path,
            added: now_unix(),
            kind,
            last_opened: None,
            fingerprint,
        };
        workspace.projects.push(record.clone());
        workspace.projects.sort_by(|a, b| a.name.cmp(&b.name));
        self.save(workspace)?;
        Ok(record)
    }

    pub fn find<'a>(
        &self,
        workspace: &'a WorkspaceFile,
        name: &str,
    ) -> WorkspaceResult<&'a ProjectRecord> {
        workspace
            .project(name)
            .ok_or_else(|| WorkspaceError::UnknownProject {
                name: name.to_string(),
                workspace: workspace.name.clone(),
                suggestion: suggest(name, workspace.projects.iter().map(|p| p.name.as_str())),
            })
    }

    pub fn remove(
        &self,
        workspace: &mut WorkspaceFile,
        name: &str,
    ) -> WorkspaceResult<ProjectRecord> {
        let record = self.find(workspace, name)?.clone();
        workspace.projects.retain(|p| p.name != name);
        self.save(workspace)?;
        Ok(record)
    }

    pub fn statuses(&self, workspace: &WorkspaceFile) -> Vec<ProjectStatus> {
        check(workspace)
    }

    pub fn relocate(
        &self,
        workspace: &mut WorkspaceFile,
        name: &str,
        new_path: &Path,
    ) -> WorkspaceResult<ProjectRecord> {
        self.find(workspace, name)?;
        if !new_path.is_dir() {
            return Err(WorkspaceError::NotADirectory(new_path.to_path_buf()));
        }
        let path = canonicalize(new_path)?;
        if let Some(other) = workspace
            .projects
            .iter()
            .find(|p| p.path == path && p.name != name)
        {
            return Err(WorkspaceError::DuplicatePath {
                name: other.name.clone(),
                path,
            });
        }
        let fingerprint = Fingerprint::compute(&path);
        let record = workspace
            .projects
            .iter_mut()
            .find(|p| p.name == name)
            .ok_or_else(|| WorkspaceError::UnknownProject {
                name: name.to_string(),
                workspace: workspace.name.clone(),
                suggestion: None,
            })?;
        record.path = path;
        if fingerprint.manifest_name.is_some() || fingerprint.root_commit.is_some() {
            record.fingerprint = fingerprint;
        }
        let updated = record.clone();
        self.save(workspace)?;
        Ok(updated)
    }

    pub fn open_path(&self, workspace: &mut WorkspaceFile, name: &str) -> WorkspaceResult<PathBuf> {
        let record = self.find(workspace, name)?.clone();
        if !record.path.is_dir() {
            return Err(WorkspaceError::Missing {
                name: record.name,
                path: record.path,
            });
        }
        if let Some(entry) = workspace.projects.iter_mut().find(|p| p.name == name) {
            entry.last_opened = Some(now_unix());
        }
        self.save(workspace)?;
        Ok(record.path)
    }

    pub fn read_raw(&self, name: &str) -> WorkspaceResult<String> {
        Ok(read_to_string(&self.file_for(name))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::ProjectState;

    fn store(root: &Path) -> WorkspaceStore {
        WorkspaceStore::new(root.join("workspaces"), root.join("state.toml"))
    }

    fn project(root: &Path, name: &str) -> PathBuf {
        let dir = root.join("code").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), format!(r#"{{"name":"{name}"}}"#)).unwrap();
        dir
    }

    #[test]
    fn init_activates_first_workspace_and_supports_many() {
        let root = tempfile::tempdir().unwrap();
        let store = store(root.path());
        assert!(matches!(
            store.resolve(None),
            Err(WorkspaceError::NoActiveWorkspace)
        ));
        store.init("work", "Day job").unwrap();
        store.init("play", "").unwrap();
        assert_eq!(store.active_name().unwrap().as_deref(), Some("work"));
        assert_eq!(
            store.names().unwrap(),
            vec!["play".to_string(), "work".to_string()]
        );
        store.set_active("play").unwrap();
        assert_eq!(store.resolve(None).unwrap().name, "play");
        assert!(matches!(
            store.init("work", ""),
            Err(WorkspaceError::WorkspaceExists(_))
        ));
        assert!(matches!(
            store.init("bad name", ""),
            Err(WorkspaceError::InvalidName(_))
        ));
        assert!(matches!(
            store.set_active("nope"),
            Err(WorkspaceError::UnknownWorkspace(_))
        ));
    }

    #[test]
    fn add_list_remove_projects() {
        let root = tempfile::tempdir().unwrap();
        let store = store(root.path());
        let mut ws = store.init("main", "").unwrap();
        let api = project(root.path(), "api");
        let record = store.add(&mut ws, &api, None).unwrap();
        assert_eq!(record.name, "api");
        assert_eq!(record.kind, "Node.js");
        assert!(matches!(
            store.add(&mut ws, &api, None),
            Err(WorkspaceError::DuplicatePath { .. })
        ));

        let other = project(root.path(), "web");
        assert!(matches!(
            store.add(&mut ws, &other, Some("api")),
            Err(WorkspaceError::DuplicateName(_))
        ));
        store.add(&mut ws, &other, Some("frontend")).unwrap();
        assert!(matches!(
            store.add(&mut ws, &root.path().join("nope"), None),
            Err(WorkspaceError::NotADirectory(_))
        ));

        let reloaded = store.load("main").unwrap();
        assert_eq!(reloaded.projects.len(), 2);
        assert!(matches!(
            store.find(&reloaded, "fronted"),
            Err(WorkspaceError::UnknownProject { suggestion: Some(s), .. }) if s == "frontend"
        ));
        store.remove(&mut ws, "api").unwrap();
        assert_eq!(store.load("main").unwrap().projects.len(), 1);
        assert!(store.remove(&mut ws, "api").is_err());
    }

    #[test]
    fn detects_missing_and_moved_projects() {
        let root = tempfile::tempdir().unwrap();
        let store = store(root.path());
        let mut ws = store.init("main", "").unwrap();
        let api = project(root.path(), "api");
        let web = project(root.path(), "web");
        store.add(&mut ws, &api, None).unwrap();
        store.add(&mut ws, &web, None).unwrap();

        let statuses = store.statuses(&ws);
        assert!(statuses.iter().all(|s| s.state == ProjectState::Ok));

        let moved_to = root.path().join("code").join("api-renamed");
        fs::rename(&api, &moved_to).unwrap();
        let statuses = store.statuses(&ws);
        let api_status = statuses.iter().find(|s| s.record.name == "api").unwrap();
        assert!(matches!(&api_status.state, ProjectState::Moved(p) if p.ends_with("api-renamed")));

        fs::remove_dir_all(&web).unwrap();
        let statuses = store.statuses(&ws);
        let web_status = statuses.iter().find(|s| s.record.name == "web").unwrap();
        assert_eq!(web_status.state, ProjectState::Missing);
        assert!(matches!(
            store.open_path(&mut ws, "web"),
            Err(WorkspaceError::Missing { .. })
        ));

        store.relocate(&mut ws, "api", &moved_to).unwrap();
        assert_eq!(
            store.open_path(&mut ws, "api").unwrap(),
            canonicalize(&moved_to).unwrap()
        );
        assert!(
            store
                .load("main")
                .unwrap()
                .project("api")
                .unwrap()
                .last_opened
                .is_some()
        );
    }

    #[test]
    fn ambiguous_moves_are_not_guessed() {
        let root = tempfile::tempdir().unwrap();
        let store = store(root.path());
        let mut ws = store.init("main", "").unwrap();
        let api = project(root.path(), "api");
        store.add(&mut ws, &api, None).unwrap();
        fs::remove_dir_all(&api).unwrap();
        for copy in ["api-copy-1", "api-copy-2"] {
            let dir = root.path().join("code").join(copy);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("package.json"), r#"{"name":"api"}"#).unwrap();
        }
        let statuses = store.statuses(&ws);
        assert_eq!(statuses[0].state, ProjectState::Missing);
    }
}
