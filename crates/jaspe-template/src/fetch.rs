use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_cache::store::StoreOptions;
use jaspe_cache::{CacheStatus, DownloadRequest, Downloader, Entry, EntryKind};
use jaspe_utils::fs::{ensure_dir, remove_dir_if_exists, unique_suffix};
use jaspe_utils::process::{capture_with_timeout, find_executable};
use jaspe_utils::time::now_unix;

use crate::error::{TemplateError, TemplateResult};
use crate::manifest::MANIFEST_FILE;
use crate::source::Source;
use jaspe_utils::archive::{extract_tar_gz, top_level_dir};

const GIT_TIMEOUT: Duration = Duration::from_secs(300);
const LS_REMOTE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchOrigin {
    Local,
    CacheFresh,
    CacheRevalidated,
    Network,
    StaleOffline,
}

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = remove_dir_if_exists(&self.0);
    }
}

pub struct Fetched {
    pub dir: PathBuf,
    pub revision: Option<String>,
    pub origin: FetchOrigin,
    _guard: Option<TempGuard>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FetchOptions {
    pub refresh: bool,
}

pub struct Fetcher<'a> {
    downloader: &'a Downloader,
}

impl<'a> Fetcher<'a> {
    pub fn new(downloader: &'a Downloader) -> Self {
        Self { downloader }
    }

    pub fn fetch(&self, source: &Source, options: FetchOptions) -> TemplateResult<Fetched> {
        match source {
            Source::Local { path } => {
                if !path.is_dir() {
                    return Err(TemplateError::BadSource {
                        source_text: path.display().to_string(),
                        message: "a local template must be a directory".to_string(),
                    });
                }
                Ok(Fetched {
                    dir: path.clone(),
                    revision: None,
                    origin: FetchOrigin::Local,
                    _guard: None,
                })
            }
            Source::GitHub {
                owner,
                repo,
                reference,
            } => {
                let url = format!(
                    "https://codeload.github.com/{owner}/{repo}/tar.gz/{}",
                    reference.as_deref().unwrap_or("HEAD")
                );
                self.fetch_archive(source, &url, true, options)
            }
            Source::Archive { url } => {
                let clean = url.rsplit_once('#').map_or(url.as_str(), |(base, _)| base);
                self.fetch_archive(source, clean, false, options)
            }
            Source::Git { url, reference } => {
                self.fetch_git(source, url, reference.as_deref(), options)
            }
        }
    }

    fn cached_tree(&self, source: &Source) -> TemplateResult<Option<Entry>> {
        if !self.downloader.cache().policy().enabled {
            return Ok(None);
        }
        Ok(self
            .downloader
            .cache()
            .lookup(EntryKind::Template, &source.canonical())?)
    }

    fn staging(&self) -> TemplateResult<(PathBuf, TempGuard)> {
        let dir = self
            .downloader
            .cache()
            .tmp_dir()?
            .join(format!("tpl-{}", unique_suffix()));
        ensure_dir(&dir)?;
        Ok((dir.clone(), TempGuard(dir)))
    }

    fn from_entry(entry: Entry, origin: FetchOrigin) -> Fetched {
        Fetched {
            dir: entry.path.clone(),
            revision: entry.meta.revision.clone(),
            origin,
            _guard: None,
        }
    }

    fn store(
        &self,
        source: &Source,
        tree: &Path,
        revision: Option<String>,
        guard: TempGuard,
    ) -> TemplateResult<Fetched> {
        require_manifest(tree, source)?;
        if !self.downloader.cache().policy().enabled {
            return Ok(Fetched {
                dir: tree.to_path_buf(),
                revision,
                origin: FetchOrigin::Network,
                _guard: Some(guard),
            });
        }
        let entry = self.downloader.cache().store_tree(
            &source.canonical(),
            tree,
            StoreOptions {
                revision,
                ..StoreOptions::default()
            },
        )?;
        drop(guard);
        Ok(Self::from_entry(entry, FetchOrigin::Network))
    }

    fn fetch_archive(
        &self,
        source: &Source,
        url: &str,
        github: bool,
        options: FetchOptions,
    ) -> TemplateResult<Fetched> {
        let cached = self.cached_tree(source)?;
        let policy = *self.downloader.cache().policy();
        if let Some(entry) = &cached
            && !options.refresh
            && entry.is_fresh(now_unix())
        {
            self.downloader.cache().touch(entry)?;
            return Ok(Self::from_entry(entry.clone(), FetchOrigin::CacheFresh));
        }

        let token = std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|t| !t.is_empty() && github);
        let bearer = token.as_ref().map(|t| format!("Bearer {t}"));
        let mut request = DownloadRequest::new(url).revalidate(options.refresh);
        if let Some(value) = &bearer {
            request = request.header("Authorization", value);
        }
        let result = self.downloader.fetch(&request)?;

        if let Some(entry) = cached {
            let unchanged = matches!(result.status, CacheStatus::Hit | CacheStatus::Revalidated)
                || (result.status == CacheStatus::StaleFallback && policy.offline);
            if unchanged || result.status == CacheStatus::StaleFallback {
                let renewed = if result.status == CacheStatus::StaleFallback {
                    entry
                } else {
                    self.downloader
                        .cache()
                        .mark_validated(&entry, StoreOptions::default())?
                };
                let origin = match result.status {
                    CacheStatus::StaleFallback => FetchOrigin::StaleOffline,
                    _ => FetchOrigin::CacheRevalidated,
                };
                return Ok(Self::from_entry(renewed, origin));
            }
        }

        let (staging, guard) = self.staging()?;
        let extracted = staging.join("extract");
        let outcome = extract_tar_gz(&result.path, &extracted, 1);
        result.cleanup();
        outcome?;
        let revision = Some(format!("sha256:{}", &result.sha256[..12]));
        self.store(source, &extracted, revision, guard)
    }

    fn fetch_git(
        &self,
        source: &Source,
        url: &str,
        reference: Option<&str>,
        options: FetchOptions,
    ) -> TemplateResult<Fetched> {
        let git = find_executable("git").ok_or_else(|| TemplateError::Git {
            url: url.to_string(),
            message: "the `git` executable was not found on PATH".to_string(),
        })?;
        let cached = self.cached_tree(source)?;
        let policy = *self.downloader.cache().policy();

        if let Some(entry) = &cached {
            if !options.refresh && entry.is_fresh(now_unix()) {
                self.downloader.cache().touch(entry)?;
                return Ok(Self::from_entry(entry.clone(), FetchOrigin::CacheFresh));
            }
            if policy.offline {
                return Ok(Self::from_entry(entry.clone(), FetchOrigin::StaleOffline));
            }
            if let (Some(known), Some(remote)) = (
                entry.meta.revision.as_deref(),
                remote_revision(&git, url, reference),
            ) && remote.starts_with(known)
            {
                let renewed = self
                    .downloader
                    .cache()
                    .mark_validated(entry, StoreOptions::default())?;
                return Ok(Self::from_entry(renewed, FetchOrigin::CacheRevalidated));
            }
        } else if policy.offline {
            return Err(TemplateError::Cache(jaspe_cache::CacheError::Offline(
                url.to_string(),
            )));
        }

        let (staging, guard) = self.staging()?;
        let repo_dir = staging.join("repo");
        let revision = clone(&git, url, reference, &repo_dir)?;
        remove_dir_if_exists(&repo_dir.join(".git"))?;
        self.store(source, &repo_dir, Some(revision), guard)
    }
}

fn git_command(git: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(git);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never");
    command
}

fn remote_revision(git: &Path, url: &str, reference: Option<&str>) -> Option<String> {
    let mut command = git_command(git);
    command.args(["ls-remote", "--", url]);
    command.arg(reference.unwrap_or("HEAD"));
    let output = capture_with_timeout(command, LS_REMOTE_TIMEOUT).ok()?;
    if !output.success() {
        return None;
    }
    output
        .stdout
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().next())
        .map(str::to_string)
}

fn run_git(git: &Path, url: &str, args: &[&str], cwd: Option<&Path>) -> TemplateResult<String> {
    let mut command = git_command(git);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = capture_with_timeout(command, GIT_TIMEOUT).map_err(|err| TemplateError::Git {
        url: url.to_string(),
        message: err.to_string(),
    })?;
    if output.timed_out {
        return Err(TemplateError::Git {
            url: url.to_string(),
            message: "timed out".to_string(),
        });
    }
    if !output.success() {
        return Err(TemplateError::Git {
            url: url.to_string(),
            message: output
                .stderr
                .trim()
                .lines()
                .last()
                .unwrap_or("unknown error")
                .to_string(),
        });
    }
    Ok(output.stdout)
}

fn clone(git: &Path, url: &str, reference: Option<&str>, dest: &Path) -> TemplateResult<String> {
    let dest_text = dest.to_string_lossy().into_owned();
    let shallow = match reference {
        Some(reference) => run_git(
            git,
            url,
            &[
                "clone", "--depth", "1", "--branch", reference, "--", url, &dest_text,
            ],
            None,
        ),
        None => run_git(
            git,
            url,
            &["clone", "--depth", "1", "--", url, &dest_text],
            None,
        ),
    };
    if shallow.is_err() {
        let Some(reference) = reference else {
            return shallow.map(|_| String::new());
        };
        let _ = remove_dir_if_exists(dest);
        run_git(git, url, &["clone", "--", url, &dest_text], None)?;
        run_git(git, url, &["checkout", "--detach", reference], Some(dest))?;
    }
    let head = run_git(git, url, &["rev-parse", "HEAD"], Some(dest))?;
    Ok(head.trim().chars().take(12).collect())
}

fn require_manifest(tree: &Path, source: &Source) -> TemplateResult<()> {
    if tree.join(MANIFEST_FILE).is_file() {
        return Ok(());
    }
    Err(TemplateError::Invalid {
        path: tree.to_path_buf(),
        message: format!(
            "`{}` does not contain a {MANIFEST_FILE} at its root",
            source.canonical()
        ),
    })
}

pub fn locate_root(dir: &Path) -> PathBuf {
    if dir.join(MANIFEST_FILE).is_file() {
        return dir.to_path_buf();
    }
    top_level_dir(dir)
        .filter(|inner| inner.join(MANIFEST_FILE).is_file())
        .unwrap_or_else(|| dir.to_path_buf())
}
