use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{TemplateError, TemplateResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Source {
    Local {
        path: PathBuf,
    },
    GitHub {
        owner: String,
        repo: String,
        reference: Option<String>,
    },
    Git {
        url: String,
        reference: Option<String>,
    },
    Archive {
        url: String,
    },
}

fn bad(source: &str, message: impl Into<String>) -> TemplateError {
    TemplateError::BadSource {
        source_text: source.to_string(),
        message: message.into(),
    }
}

fn valid_repo_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_reference(reference: &str) -> bool {
    !reference.is_empty()
        && !reference.starts_with('-')
        && !reference.contains("..")
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+'))
}

fn split_reference(text: &str) -> (&str, Option<String>) {
    match text.rsplit_once('#') {
        Some((base, reference)) if !reference.is_empty() => (base, Some(reference.to_string())),
        _ => (text, None),
    }
}

fn github_from_path(raw: &str, source: &str, reference: Option<String>) -> TemplateResult<Source> {
    let trimmed = raw.trim_matches('/').trim_end_matches(".git");
    let mut parts = trimmed.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad(source, "expected `owner/repo`"));
    };
    if !valid_repo_part(owner) || !valid_repo_part(repo) {
        return Err(bad(
            source,
            "owner and repository may only contain letters, digits, `-`, `_` and `.`",
        ));
    }
    if let Some(reference) = &reference
        && !valid_reference(reference)
    {
        return Err(bad(
            source,
            format!("`{reference}` is not a valid git reference"),
        ));
    }
    Ok(Source::GitHub {
        owner: owner.to_string(),
        repo: repo.to_string(),
        reference,
    })
}

impl Source {
    pub fn parse(input: &str, cwd: &Path) -> TemplateResult<Source> {
        let input = input.trim();
        if input.is_empty() {
            return Err(bad(input, "the source is empty"));
        }
        let (base, reference) = split_reference(input);

        if let Some(rest) = base.strip_prefix("github:") {
            return github_from_path(rest, input, reference);
        }
        if let Some(rest) = base.strip_prefix("git+") {
            return Self::git(rest, input, reference);
        }
        if base.starts_with("git@") || base.starts_with("ssh://") || base.starts_with("git://") {
            return Self::git(base, input, reference);
        }
        if base.starts_with("http://") || base.starts_with("https://") {
            for host in [
                "https://github.com/",
                "http://github.com/",
                "https://www.github.com/",
            ] {
                if let Some(rest) = base.strip_prefix(host) {
                    return github_from_path(rest, input, reference);
                }
            }
            if base.ends_with(".tar.gz") || base.ends_with(".tgz") {
                return Ok(Source::Archive {
                    url: input.to_string(),
                });
            }
            if base.ends_with(".git") {
                return Self::git(base, input, reference);
            }
            return Err(bad(
                input,
                "HTTP sources must be a .tar.gz/.tgz archive, a `.git` URL or a github.com repository",
            ));
        }

        let looks_like_path = base.starts_with('.')
            || base.starts_with('/')
            || base.starts_with('~')
            || base.contains('\\')
            || base.chars().nth(1) == Some(':');
        let candidate = resolve_local(base, cwd);
        if candidate.exists() {
            if reference.is_some() {
                return Err(bad(input, "`#ref` is only valid for remote sources"));
            }
            return Ok(Source::Local { path: candidate });
        }
        if looks_like_path {
            return Err(bad(
                input,
                format!("path `{}` does not exist", candidate.display()),
            ));
        }
        if base.matches('/').count() == 1 {
            return github_from_path(base, input, reference);
        }
        Err(bad(
            input,
            "not an existing path; use a directory, `owner/repo`, `github:owner/repo`, a git URL or a .tar.gz URL",
        ))
    }

    fn git(url: &str, source: &str, reference: Option<String>) -> TemplateResult<Source> {
        if url.starts_with('-') || url.chars().any(char::is_whitespace) {
            return Err(bad(source, "the repository URL is not valid"));
        }
        if let Some(reference) = &reference
            && !valid_reference(reference)
        {
            return Err(bad(
                source,
                format!("`{reference}` is not a valid git reference"),
            ));
        }
        Ok(Source::Git {
            url: url.to_string(),
            reference,
        })
    }

    pub fn is_remote(&self) -> bool {
        !matches!(self, Source::Local { .. })
    }

    pub fn canonical(&self) -> String {
        match self {
            Source::Local { path } => path.display().to_string(),
            Source::GitHub {
                owner,
                repo,
                reference,
            } => match reference {
                Some(reference) => format!("github:{owner}/{repo}#{reference}"),
                None => format!("github:{owner}/{repo}"),
            },
            Source::Git { url, reference } => match reference {
                Some(reference) => format!("git+{url}#{reference}"),
                None => format!("git+{url}"),
            },
            Source::Archive { url } => url.clone(),
        }
    }

    pub fn with_reference(mut self, new_reference: Option<String>) -> Self {
        if new_reference.is_none() {
            return self;
        }
        match &mut self {
            Source::GitHub { reference, .. } | Source::Git { reference, .. } => {
                *reference = new_reference;
            }
            _ => {}
        }
        self
    }
}

fn resolve_local(text: &str, cwd: &Path) -> PathBuf {
    let expanded = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => {
            match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
                Some(home) => PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])),
                None => PathBuf::from(text),
            }
        }
        _ => PathBuf::from(text),
    };
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    joined.components().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> TemplateResult<Source> {
        Source::parse(text, Path::new("."))
    }

    #[test]
    fn github_forms() {
        let expected = Source::GitHub {
            owner: "acme".into(),
            repo: "tpl".into(),
            reference: None,
        };
        assert_eq!(parse("acme/tpl").unwrap(), expected);
        assert_eq!(parse("github:acme/tpl").unwrap(), expected);
        assert_eq!(parse("https://github.com/acme/tpl").unwrap(), expected);
        assert_eq!(parse("https://github.com/acme/tpl.git").unwrap(), expected);
        assert_eq!(
            parse("acme/tpl#v1.2.0").unwrap(),
            Source::GitHub {
                owner: "acme".into(),
                repo: "tpl".into(),
                reference: Some("v1.2.0".into())
            }
        );
        assert_eq!(
            parse("github:acme/tpl#feature/x").unwrap().canonical(),
            "github:acme/tpl#feature/x"
        );
    }

    #[test]
    fn git_and_archive_forms() {
        assert!(matches!(
            parse("git@github.com:acme/tpl.git").unwrap(),
            Source::Git { .. }
        ));
        assert!(matches!(
            parse("https://example.com/x/tpl.git#main").unwrap(),
            Source::Git {
                reference: Some(_),
                ..
            }
        ));
        assert!(matches!(
            parse("git+https://example.com/tpl").unwrap(),
            Source::Git { .. }
        ));
        assert!(matches!(
            parse("https://example.com/tpl-1.0.tar.gz").unwrap(),
            Source::Archive { .. }
        ));
        assert!(parse("https://example.com/page").is_err());
    }

    #[test]
    fn local_paths() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("my-template");
        std::fs::create_dir(&tpl).unwrap();
        let parsed = Source::parse("my-template", dir.path()).unwrap();
        assert_eq!(parsed, Source::Local { path: tpl.clone() });
        assert!(Source::parse("./missing", dir.path()).is_err());
        assert!(Source::parse("my-template#main", dir.path()).is_err());
    }

    #[test]
    fn rejects_hostile_input() {
        assert!(parse("").is_err());
        assert!(parse("acme/tpl#--upload-pack=evil").is_err());
        assert!(parse("acme/../tpl").is_err());
        assert!(parse("git+-oProxyCommand=evil").is_err());
        assert!(parse("just-a-word").is_err());
        assert!(parse("https://github.com/only-owner").is_err());
    }
}
