use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_utils::fs::{read_optional, write_atomic};
use jaspe_utils::process::{CapturedOutput, capture_with_timeout, find_executable, program};
use jaspe_utils::validate::validate_branch_name;
use serde::Serialize;

use crate::error::{CoreError, CoreResult};

const TIMEOUT: Duration = Duration::from_secs(120);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);
const PROTECTED_BRANCHES: [&str; 4] = ["main", "master", "develop", "trunk"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
    pub conflicted: u32,
}

impl Status {
    pub fn is_clean(&self) -> bool {
        self.staged == 0 && self.modified == 0 && self.untracked == 0 && self.conflicted == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Branch {
    pub name: String,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogEntry {
    pub hash: String,
    pub author: String,
    pub when: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    pub branch: String,
    pub pulled: bool,
    pub pushed: bool,
    pub behind_before: u32,
    pub ahead_before: u32,
}

#[derive(Debug, Clone)]
pub struct Git {
    dir: PathBuf,
    ceiling: Option<PathBuf>,
}

pub fn is_available() -> bool {
    find_executable("git").is_some()
}

fn describe(args: &[&str]) -> String {
    args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
}

impl Git {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            ceiling: None,
        }
    }

    pub fn with_ceiling(mut self, ceiling: impl Into<PathBuf>) -> Self {
        self.ceiling = Some(ceiling.into());
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn execute(
        &self,
        extra: &[String],
        args: &[&str],
        timeout: Duration,
    ) -> CoreResult<CapturedOutput> {
        if !is_available() {
            return Err(CoreError::GitMissing);
        }
        let mut command = program("git");
        command
            .current_dir(&self.dir)
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(ceiling) = &self.ceiling {
            command.env("GIT_CEILING_DIRECTORIES", ceiling);
        }
        command.args(extra);
        command.args(args);
        let output = capture_with_timeout(command, timeout).map_err(|err| CoreError::Git {
            command: describe(args),
            message: err.to_string(),
        })?;
        if output.timed_out {
            return Err(CoreError::Git {
                command: describe(args),
                message: format!("timed out after {}s", timeout.as_secs()),
            });
        }
        Ok(output)
    }

    fn run_with(&self, extra: &[String], args: &[&str], timeout: Duration) -> CoreResult<String> {
        let output = self.execute(extra, args, timeout)?;
        if output.success() {
            return Ok(output.stdout);
        }
        let message = [output.stderr.trim(), output.stdout.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or("unknown error")
            .to_string();
        Err(CoreError::Git {
            command: describe(args),
            message,
        })
    }

    fn run(&self, args: &[&str]) -> CoreResult<String> {
        self.run_with(&[], args, TIMEOUT)
    }

    pub fn is_repository(&self) -> bool {
        self.execute(&[], &["rev-parse", "--is-inside-work-tree"], TIMEOUT)
            .map(|o| o.success() && o.stdout.trim() == "true")
            .unwrap_or(false)
    }

    pub fn require_repository(&self) -> CoreResult<()> {
        if !is_available() {
            return Err(CoreError::GitMissing);
        }
        if self.is_repository() {
            Ok(())
        } else {
            Err(CoreError::NotARepository(self.dir.clone()))
        }
    }

    pub fn init(&self, branch: &str, gitignore: Option<&str>) -> CoreResult<bool> {
        validate_branch_name(branch).map_err(CoreError::Invalid)?;
        if self.is_repository() && self.dir.join(".git").exists() {
            return Err(CoreError::Refused {
                action: "initialise a repository".to_string(),
                reason: "a git repository already exists here".to_string(),
            });
        }
        self.run(&["init", "--quiet"])?;
        self.run(&["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")])?;
        let mut wrote_ignore = false;
        if let Some(contents) = gitignore {
            let path = self.dir.join(".gitignore");
            if !path.exists() {
                write_atomic(&path, contents.as_bytes())?;
                wrote_ignore = true;
            }
        }
        Ok(wrote_ignore)
    }

    pub fn status(&self) -> CoreResult<Status> {
        self.require_repository()?;
        let text = self.run(&["status", "--porcelain=v2", "--branch"])?;
        let mut status = Status::default();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("# branch.head ") {
                if rest != "(detached)" {
                    status.branch = Some(rest.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
                status.upstream = Some(rest.to_string());
            } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
                for part in rest.split_whitespace() {
                    if let Some(n) = part.strip_prefix('+') {
                        status.ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix('-') {
                        status.behind = n.parse().unwrap_or(0);
                    }
                }
            } else if line.starts_with("1 ") || line.starts_with("2 ") {
                let mut chars = line[2..].chars();
                if chars.next().is_some_and(|c| c != '.') {
                    status.staged += 1;
                }
                if chars.next().is_some_and(|c| c != '.') {
                    status.modified += 1;
                }
            } else if line.starts_with("u ") {
                status.conflicted += 1;
            } else if line.starts_with("? ") {
                status.untracked += 1;
            }
        }
        Ok(status)
    }

    pub fn branches(&self) -> CoreResult<Vec<Branch>> {
        self.require_repository()?;
        let text = self.run(&["branch", "--format=%(HEAD)%(refname:short)"])?;
        Ok(text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Branch {
                current: line.starts_with('*'),
                name: line.trim_start_matches(['*', ' ']).to_string(),
            })
            .collect())
    }

    pub fn create_branch(&self, name: &str, switch: bool) -> CoreResult<()> {
        validate_branch_name(name).map_err(CoreError::Invalid)?;
        self.require_repository()?;
        if switch {
            self.run(&["switch", "--create", name])?;
        } else {
            self.run(&["branch", name])?;
        }
        Ok(())
    }

    pub fn switch(&self, name: &str) -> CoreResult<()> {
        validate_branch_name(name).map_err(CoreError::Invalid)?;
        self.require_repository()?;
        self.run(&["switch", name])?;
        Ok(())
    }

    pub fn commit(
        &self,
        message: &str,
        all: bool,
        identity: Option<(&str, &str)>,
    ) -> CoreResult<String> {
        if message.trim().is_empty() {
            return Err(CoreError::Invalid(
                "the commit message cannot be empty".to_string(),
            ));
        }
        self.require_repository()?;
        if all {
            self.run(&["add", "--all"])?;
        }
        let staged = self.run(&["diff", "--cached", "--name-only"])?;
        if staged.trim().is_empty() {
            return Err(CoreError::Refused {
                action: "commit".to_string(),
                reason: "nothing is staged (stage files with `git add`, or pass --all)".to_string(),
            });
        }
        let mut extra = Vec::new();
        let has_identity = self
            .run(&["config", "user.name"])
            .map(|name| !name.trim().is_empty())
            .unwrap_or(false)
            && self
                .run(&["config", "user.email"])
                .map(|email| !email.trim().is_empty())
                .unwrap_or(false);
        if !has_identity {
            match identity {
                Some((name, email)) if !name.is_empty() && !email.is_empty() => {
                    extra.push("-c".to_string());
                    extra.push(format!("user.name={name}"));
                    extra.push("-c".to_string());
                    extra.push(format!("user.email={email}"));
                }
                _ => {
                    return Err(CoreError::Refused {
                        action: "commit".to_string(),
                        reason: "no git identity is configured; set one with `jaspe config set user.name ...` and `user.email`"
                            .to_string(),
                    });
                }
            }
        }
        self.run_with(
            &extra,
            &["commit", "--quiet", "--message", message],
            TIMEOUT,
        )?;
        Ok(self
            .run(&["rev-parse", "--short", "HEAD"])?
            .trim()
            .to_string())
    }

    pub fn log(&self, limit: usize) -> CoreResult<Vec<LogEntry>> {
        self.require_repository()?;
        let count = format!("--max-count={}", limit.clamp(1, 500));
        let output = self.execute(
            &[],
            &["log", &count, "--pretty=format:%h%x1f%an%x1f%ar%x1f%s"],
            TIMEOUT,
        )?;
        if !output.success() {
            if output.stderr.contains("does not have any commits")
                || output.stderr.contains("bad default revision")
            {
                return Ok(Vec::new());
            }
            return Err(CoreError::Git {
                command: "log".to_string(),
                message: output.stderr.trim().to_string(),
            });
        }
        Ok(output
            .stdout
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\u{1f}');
                Some(LogEntry {
                    hash: parts.next()?.to_string(),
                    author: parts.next()?.to_string(),
                    when: parts.next()?.to_string(),
                    subject: parts.next()?.to_string(),
                })
            })
            .collect())
    }

    pub fn sync(&self, push: bool) -> CoreResult<SyncReport> {
        let status = self.status()?;
        let Some(branch) = status.branch.clone() else {
            return Err(CoreError::Refused {
                action: "sync".to_string(),
                reason: "HEAD is detached".to_string(),
            });
        };
        let remotes = self.run(&["remote"])?;
        if remotes.trim().is_empty() {
            return Err(CoreError::Refused {
                action: "sync".to_string(),
                reason: "no remote is configured (add one with `git remote add origin <url>`)"
                    .to_string(),
            });
        }
        if !status.is_clean() && status.upstream.is_some() {
            return Err(CoreError::Refused {
                action: "sync".to_string(),
                reason: "the working tree has uncommitted changes; commit or stash them first"
                    .to_string(),
            });
        }
        self.run_with(&[], &["fetch", "--prune", "--quiet"], NETWORK_TIMEOUT)?;
        let refreshed = self.status()?;
        let mut report = SyncReport {
            branch: branch.clone(),
            behind_before: refreshed.behind,
            ahead_before: refreshed.ahead,
            ..SyncReport::default()
        };
        if refreshed.upstream.is_some() && refreshed.behind > 0 {
            self.run_with(&[], &["pull", "--ff-only", "--quiet"], NETWORK_TIMEOUT)?;
            report.pulled = true;
        }
        if push && (refreshed.ahead > 0 || refreshed.upstream.is_none()) {
            if refreshed.upstream.is_some() {
                self.run_with(&[], &["push", "--quiet"], NETWORK_TIMEOUT)?;
            } else {
                self.run_with(
                    &[],
                    &["push", "--quiet", "--set-upstream", "origin", &branch],
                    NETWORK_TIMEOUT,
                )?;
            }
            report.pushed = true;
        }
        Ok(report)
    }

    pub fn merged_branches(&self) -> CoreResult<Vec<String>> {
        let status = self.status()?;
        let branches = self.branches()?;
        let base = ["main", "master", "trunk", "develop"]
            .into_iter()
            .find(|candidate| branches.iter().any(|b| b.name == *candidate))
            .map(str::to_string)
            .or(status.branch.clone());
        let Some(base) = base else {
            return Ok(Vec::new());
        };
        let text = self.run(&["branch", "--merged", &base, "--format=%(refname:short)"])?;
        let current = status.branch.unwrap_or_default();
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|name| {
                !name.is_empty()
                    && *name != base
                    && *name != current
                    && !PROTECTED_BRANCHES.contains(name)
            })
            .map(str::to_string)
            .collect())
    }

    pub fn delete_branch(&self, name: &str) -> CoreResult<()> {
        validate_branch_name(name).map_err(CoreError::Invalid)?;
        self.run(&["branch", "--delete", name])?;
        Ok(())
    }

    pub fn ignore(&self, patterns: &[String]) -> CoreResult<Vec<String>> {
        let path = self.dir.join(".gitignore");
        let existing = read_optional(&path)?.unwrap_or_default();
        let present: Vec<&str> = existing.lines().map(str::trim).collect();
        let added: Vec<String> = patterns
            .iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty() && !p.starts_with('#') && !present.contains(&p.as_str()))
            .collect();
        if added.is_empty() {
            return Ok(added);
        }
        let mut text = existing;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        for pattern in &added {
            text.push_str(pattern);
            text.push('\n');
        }
        write_atomic(&path, text.as_bytes())?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> (tempfile::TempDir, Git) {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        git.init("main", Some("target/\n")).unwrap();
        (dir, git)
    }

    #[test]
    fn init_status_commit_and_log() {
        if !is_available() {
            return;
        }
        let (dir, git) = repo();
        assert!(git.is_repository());
        assert!(dir.path().join(".gitignore").is_file());
        let status = git.status().unwrap();
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.untracked, 1);

        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        assert!(git.commit("", true, None).is_err());
        let hash = git
            .commit("first", true, Some(("Test", "test@example.com")))
            .unwrap();
        assert!(!hash.is_empty());
        assert!(git.status().unwrap().is_clean());
        let log = git.log(10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].subject, "first");

        std::fs::write(dir.path().join("a.txt"), "changed").unwrap();
        let status = git.status().unwrap();
        assert_eq!(status.modified, 1);
        assert!(matches!(
            git.commit("nothing staged", false, Some(("T", "t@e.com"))),
            Err(CoreError::Refused { .. })
        ));
    }

    #[test]
    fn branches_create_switch_and_prune() {
        if !is_available() {
            return;
        }
        let (dir, git) = repo();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        git.commit("init", true, Some(("T", "t@e.com"))).unwrap();
        git.create_branch("feature-x", false).unwrap();
        git.create_branch("work", true).unwrap();
        let branches = git.branches().unwrap();
        assert!(branches.iter().any(|b| b.name == "work" && b.current));
        git.switch("main").unwrap();
        assert_eq!(git.merged_branches().unwrap().len(), 2);
        git.delete_branch("feature-x").unwrap();
        assert_eq!(git.merged_branches().unwrap(), vec!["work".to_string()]);
        assert!(git.create_branch("bad name", false).is_err());
    }

    #[test]
    fn empty_repository_has_empty_log_and_non_repos_are_reported() {
        if !is_available() {
            return;
        }
        let (_dir, git) = repo();
        assert!(git.log(5).unwrap().is_empty());
        let plain = tempfile::tempdir().unwrap();
        let other = Git::new(plain.path()).with_ceiling(plain.path().parent().unwrap());
        assert!(matches!(other.status(), Err(CoreError::NotARepository(_))));
    }

    #[test]
    fn ignore_appends_only_new_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let git = Git::new(dir.path());
        std::fs::write(dir.path().join(".gitignore"), "a\nb").unwrap();
        let added = git.ignore(&["b".into(), "c".into(), "c".into()]).unwrap();
        assert_eq!(added, vec!["c".to_string(), "c".to_string()]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".gitignore")).unwrap(),
            "a\nb\nc\nc\n"
        );
    }

    #[test]
    fn sync_requires_a_remote_and_pushes_to_a_bare_remote() {
        if !is_available() {
            return;
        }
        let (dir, git) = repo();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        git.commit("init", true, Some(("T", "t@e.com"))).unwrap();
        assert!(matches!(git.sync(false), Err(CoreError::Refused { .. })));

        let remote = tempfile::tempdir().unwrap();
        let bare = Git::new(remote.path());
        bare.run(&["init", "--bare", "--quiet"]).unwrap();
        git.run(&[
            "remote",
            "add",
            "origin",
            &remote.path().display().to_string(),
        ])
        .unwrap();
        let report = git.sync(true).unwrap();
        assert!(report.pushed);
        assert_eq!(
            git.status().unwrap().upstream.as_deref(),
            Some("origin/main")
        );
        let again = git.sync(true).unwrap();
        assert!(!again.pushed && !again.pulled);
    }
}
