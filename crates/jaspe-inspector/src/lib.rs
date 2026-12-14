mod context;
mod docker;
mod git;
mod model;
mod monorepo;
mod node;
mod python;
mod rust_lang;

pub use model::{
    Commands, DockerInfo, Ecosystem, Framework, GitInfo, InspectOptions, Issue, Monorepo,
    MonorepoMember, PackageManager, ProjectReport, Recommendation, Severity,
};

use std::path::Path;

use jaspe_utils::fs::canonicalize;
use jaspe_utils::{Diagnostic, ErrorCategory};

use crate::context::Context;

#[derive(Debug, thiserror::Error)]
pub enum InspectError {
    #[error("`{0}` is not a directory")]
    NotADirectory(String),
    #[error(transparent)]
    Fs(#[from] jaspe_utils::fs::FsError),
}

impl Diagnostic for InspectError {
    fn category(&self) -> ErrorCategory {
        match self {
            InspectError::NotADirectory(_) => ErrorCategory::Usage,
            InspectError::Fs(inner) => inner.category(),
        }
    }
}

pub fn inspect(root: &Path, options: &InspectOptions) -> Result<ProjectReport, InspectError> {
    if !root.is_dir() {
        return Err(InspectError::NotADirectory(root.display().to_string()));
    }
    let root = canonicalize(root)?;
    let ctx = Context::new(&root, options);
    let mut report = ProjectReport::empty(&root);

    node::detect(&ctx, &mut report);
    rust_lang::detect(&ctx, &mut report);
    python::detect(&ctx, &mut report);
    docker::detect(&ctx, &mut report);
    monorepo::detect(&ctx, &mut report);
    git::detect(&ctx, &mut report);

    report.finalize(&ctx);
    Ok(report)
}

#[cfg(test)]
mod tests;
