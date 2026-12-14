use std::path::{Path, PathBuf};

use crate::error::{PluginError, PluginResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginSource {
    Dir(PathBuf),
    Archive(PathBuf),
    Url(String),
    GitHub {
        owner: String,
        repo: String,
        tag: Option<String>,
    },
}

fn bad(source: &str, message: impl Into<String>) -> PluginError {
    PluginError::BadSource {
        source_text: source.to_string(),
        message: message.into(),
    }
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && !tag.starts_with('-')
        && !tag.contains("..")
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

fn github(path: &str, input: &str, tag: Option<String>) -> PluginResult<PluginSource> {
    let trimmed = path.trim_matches('/').trim_end_matches(".git");
    let mut parts = trimmed.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad(input, "expected `owner/repo`"));
    };
    if !valid_part(owner) || !valid_part(repo) {
        return Err(bad(
            input,
            "owner and repository may only contain letters, digits, `-`, `_` and `.`",
        ));
    }
    if let Some(tag) = &tag
        && !valid_tag(tag)
    {
        return Err(bad(input, format!("`{tag}` is not a valid release tag")));
    }
    Ok(PluginSource::GitHub {
        owner: owner.to_string(),
        repo: repo.to_string(),
        tag,
    })
}

fn is_archive_name(name: &str) -> bool {
    name.ends_with(".tar.gz") || name.ends_with(".tgz")
}

impl PluginSource {
    pub fn parse(input: &str, cwd: &Path) -> PluginResult<PluginSource> {
        let input = input.trim();
        if input.is_empty() {
            return Err(bad(input, "the source is empty"));
        }
        let (base, tag) = match input.rsplit_once('#') {
            Some((base, tag)) if !tag.is_empty() => (base, Some(tag.to_string())),
            _ => (input, None),
        };

        if let Some(rest) = base.strip_prefix("github:") {
            return github(rest, input, tag);
        }
        if base.starts_with("http://") || base.starts_with("https://") {
            for host in [
                "https://github.com/",
                "http://github.com/",
                "https://www.github.com/",
            ] {
                if let Some(rest) = base.strip_prefix(host) {
                    return github(rest, input, tag);
                }
            }
            if is_archive_name(base) {
                return Ok(PluginSource::Url(input.to_string()));
            }
            return Err(bad(
                input,
                "HTTP sources must be a .tar.gz/.tgz archive or a github.com repository",
            ));
        }

        let candidate = {
            let raw = PathBuf::from(base);
            let joined = if raw.is_absolute() {
                raw
            } else {
                cwd.join(raw)
            };
            joined.components().collect::<PathBuf>()
        };
        if candidate.is_dir() {
            if tag.is_some() {
                return Err(bad(input, "`#tag` is only valid for remote sources"));
            }
            return Ok(PluginSource::Dir(candidate));
        }
        if candidate.is_file() {
            if !is_archive_name(base) {
                return Err(bad(input, "local files must be .tar.gz or .tgz archives"));
            }
            return Ok(PluginSource::Archive(candidate));
        }
        let looks_like_path = base.starts_with('.')
            || base.starts_with('/')
            || base.starts_with('~')
            || base.contains('\\')
            || base.chars().nth(1) == Some(':');
        if looks_like_path {
            return Err(bad(
                input,
                format!("path `{}` does not exist", candidate.display()),
            ));
        }
        if base.matches('/').count() == 1 {
            return github(base, input, tag);
        }
        Err(bad(
            input,
            "not an existing path; use a plugin directory, an archive, `owner/repo`, `github:owner/repo#tag` or a .tar.gz URL",
        ))
    }

    pub fn canonical(&self) -> String {
        match self {
            PluginSource::Dir(path) | PluginSource::Archive(path) => path.display().to_string(),
            PluginSource::Url(url) => url.clone(),
            PluginSource::GitHub { owner, repo, tag } => match tag {
                Some(tag) => format!("github:{owner}/{repo}#{tag}"),
                None => format!("github:{owner}/{repo}"),
            },
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, PluginSource::Url(_) | PluginSource::GitHub { .. })
    }

    pub fn download_url(&self) -> Option<String> {
        match self {
            PluginSource::Url(url) => Some(url.split('#').next().unwrap_or(url).to_string()),
            PluginSource::GitHub { owner, repo, tag } => Some(match tag {
                Some(tag) => format!(
                    "https://github.com/{owner}/{repo}/releases/download/{tag}/{repo}.tar.gz"
                ),
                None => format!(
                    "https://github.com/{owner}/{repo}/releases/latest/download/{repo}.tar.gz"
                ),
            }),
            _ => None,
        }
    }

    pub fn tracks_latest(&self) -> bool {
        matches!(self, PluginSource::GitHub { tag: None, .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> PluginResult<PluginSource> {
        PluginSource::parse(input, Path::new("."))
    }

    #[test]
    fn github_forms() {
        let expected = PluginSource::GitHub {
            owner: "acme".into(),
            repo: "tool".into(),
            tag: Some("v1.0.0".into()),
        };
        assert_eq!(parse("github:acme/tool#v1.0.0").unwrap(), expected);
        assert_eq!(
            parse("https://github.com/acme/tool#v1.0.0").unwrap(),
            expected
        );
        assert_eq!(parse("acme/tool#v1.0.0").unwrap(), expected);
        assert_eq!(
            parse("github:acme/tool").unwrap().canonical(),
            "github:acme/tool"
        );
    }

    #[test]
    fn release_urls() {
        let latest = parse("github:acme/tool").unwrap();
        assert!(latest.tracks_latest());
        assert_eq!(
            latest.download_url().unwrap(),
            "https://github.com/acme/tool/releases/latest/download/tool.tar.gz"
        );
        let tagged = parse("github:acme/tool#v2").unwrap();
        assert_eq!(
            tagged.download_url().unwrap(),
            "https://github.com/acme/tool/releases/download/v2/tool.tar.gz"
        );
    }

    #[test]
    fn archive_urls_and_rejections() {
        assert!(matches!(
            parse("https://example.com/p.tar.gz").unwrap(),
            PluginSource::Url(_)
        ));
        assert!(parse("https://example.com/page").is_err());
        assert!(parse("github:bad owner/repo").is_err());
        assert!(parse("github:acme/tool#bad..tag").is_err());
        assert!(parse("").is_err());
        assert!(parse("./does-not-exist").is_err());
        assert!(parse("not-a-source").is_err());
    }

    #[test]
    fn local_paths() {
        let dir = tempfile::tempdir().unwrap();
        let source =
            PluginSource::parse(&dir.path().display().to_string(), Path::new(".")).unwrap();
        assert!(matches!(source, PluginSource::Dir(_)));
        let archive = dir.path().join("p.tar.gz");
        std::fs::write(&archive, b"x").unwrap();
        assert!(matches!(
            PluginSource::parse(&archive.display().to_string(), Path::new(".")).unwrap(),
            PluginSource::Archive(_)
        ));
        let other = dir.path().join("notes.txt");
        std::fs::write(&other, b"x").unwrap();
        assert!(PluginSource::parse(&other.display().to_string(), Path::new(".")).is_err());
    }
}
