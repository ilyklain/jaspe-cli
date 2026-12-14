use std::fs;
use std::path::{Path, PathBuf};

use crate::context::Context;
use crate::model::{GitInfo, ProjectReport};

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let located = ctx
        .root
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf);
    report.git = GitInfo {
        initialized: located.is_some(),
        branch: located.as_deref().and_then(current_branch),
        root: located,
        has_gitignore: ctx.is_file(".gitignore"),
    };
    if !report.git.has_gitignore && !report.ecosystems.is_empty() {
        report.warn(
            "no .gitignore found",
            Some("create one with `jaspe git ignore`".to_string()),
        );
    }
}

fn current_branch(repo_root: &Path) -> Option<String> {
    let git_path = repo_root.join(".git");
    let git_dir = if git_path.is_dir() {
        git_path
    } else {
        let pointer = fs::read_to_string(&git_path).ok()?;
        let target = pointer.trim().strip_prefix("gitdir:")?.trim();
        let target = PathBuf::from(target);
        if target.is_absolute() {
            target
        } else {
            repo_root.join(target)
        }
    };
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}
