use serde_json::Value;

use crate::sdk::{Failure, HttpRequest, Request, Result, Transport};

const API: &str = "https://api.github.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub owner: String,
    pub name: String,
}

impl Repository {
    pub fn parse(text: &str) -> Result<Self> {
        let valid = |part: &str| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part.len() <= 100
                && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        match text.trim().split_once('/') {
            Some((owner, name)) if valid(owner) && valid(name) => Ok(Self {
                owner: owner.to_string(),
                name: name.to_string(),
            }),
            _ => Err(Failure::new("bad_repository", format!("`{text}` is not a repository name"))
                .with_hint("use the form owner/name, for example rust-lang/rust")),
        }
    }

    pub fn from_request(request: &Request, position: usize) -> Result<Self> {
        let args = request.args();
        match args.get(position).or_else(|| request.config_str("default_repo")) {
            Some(text) => Self::parse(text),
            None => Err(Failure::new("missing_argument", "no repository was given")
                .with_hint("pass owner/name, or set `default_repo` under [plugins.<name>] in jaspe.toml")),
        }
    }

    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

pub struct Api<'a> {
    transport: &'a dyn Transport,
    token: Option<String>,
}

impl<'a> Api<'a> {
    pub fn new(request: &Request, transport: &'a dyn Transport) -> Self {
        Self {
            transport,
            token: request.env.get("GITHUB_TOKEN").filter(|t| !t.is_empty()).cloned(),
        }
    }

    pub fn authenticated(&self) -> bool {
        self.token.is_some()
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        let mut request = HttpRequest::get(format!("{API}{path}"))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let response = self.transport.send(&request)?;
        match response.status {
            200..=299 => response.json(),
            404 => Err(Failure::new("not_found", "GitHub could not find that repository")
                .with_hint("check the spelling; private repositories need GITHUB_TOKEN")),
            401 | 403 | 429 => {
                let limited = response
                    .headers
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("x-ratelimit-remaining") && value == "0");
                let hint = if limited {
                    "the rate limit is exhausted; set GITHUB_TOKEN to raise it"
                } else {
                    "check GITHUB_TOKEN and approve the plugin's `env` permission"
                };
                Err(Failure::new("forbidden", format!("GitHub answered with HTTP {}", response.status)).with_hint(hint))
            }
            other => Err(Failure::new("http_status", format!("GitHub answered with HTTP {other}"))),
        }
    }
}
