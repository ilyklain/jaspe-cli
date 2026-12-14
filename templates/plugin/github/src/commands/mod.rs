use serde_json::{Value, json};

use crate::github::{Api, Repository};
use crate::sdk::{Failure, Output, Request, Result, Transport};

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "-".to_string(),
        Some(other) => other.to_string(),
    }
}

fn day(value: &Value, key: &str) -> String {
    text(value, key).chars().take(10).collect()
}

fn limit(request: &Request) -> Result<usize> {
    let raw = request.args().option("limit").map(str::to_string);
    let value = match raw {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| Failure::new("bad_option", format!("--limit expects a number, got `{raw}`")))?,
        None => request
            .config_i64("limit")
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(5),
    };
    Ok(value.clamp(1, 50))
}

pub fn repo(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let repository = Repository::from_request(request, 0)?;
    let api = Api::new(request, transport);
    let data = api.get(&format!("/repos/{}", repository.slug()))?;
    let license = data
        .get("license")
        .filter(|l| !l.is_null())
        .map(|l| text(l, "spdx_id"))
        .unwrap_or_else(|| "none".to_string());
    let rows = [
        ("Repository", text(&data, "full_name")),
        ("Description", text(&data, "description")),
        ("Stars", text(&data, "stargazers_count")),
        ("Forks", text(&data, "forks_count")),
        ("Open issues", text(&data, "open_issues_count")),
        ("Language", text(&data, "language")),
        ("License", license),
        ("Default branch", text(&data, "default_branch")),
        ("Updated", day(&data, "pushed_at")),
        ("URL", text(&data, "html_url")),
    ];
    Ok(Output::new().key_values(None, &rows).data(json!({
        "repository": repository.slug(),
        "stars": data.get("stargazers_count"),
        "forks": data.get("forks_count"),
        "authenticated": api.authenticated(),
    })))
}

pub fn releases(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let repository = Repository::from_request(request, 0)?;
    let count = limit(request)?;
    let api = Api::new(request, transport);
    let data = api.get(&format!("/repos/{}/releases?per_page={count}", repository.slug()))?;
    let list = data.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Ok(Output::new().text(format!("{} has no releases yet", repository.slug())).data(json!({ "releases": [] })));
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .take(count)
        .map(|release| {
            let name = match text(release, "name").as_str() {
                "-" | "" => text(release, "tag_name"),
                other => other.to_string(),
            };
            let kind = if release.get("prerelease").and_then(Value::as_bool) == Some(true) {
                "pre-release"
            } else {
                "stable"
            };
            vec![text(release, "tag_name"), name, kind.to_string(), day(release, "published_at")]
        })
        .collect();
    let tags: Vec<String> = rows.iter().map(|r| r[0].clone()).collect();
    Ok(Output::new()
        .table(&["Tag", "Name", "Kind", "Published"], rows)
        .data(json!({ "releases": tags })))
}

pub fn issues(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let repository = Repository::from_request(request, 0)?;
    let count = limit(request)?;
    let state = request.args().option("state").unwrap_or("open");
    if !matches!(state, "open" | "closed" | "all") {
        return Err(Failure::new("bad_option", format!("--state must be open, closed or all, got `{state}`")));
    }
    let api = Api::new(request, transport);
    let data = api.get(&format!(
        "/repos/{}/issues?state={state}&per_page={}",
        repository.slug(),
        (count * 2).min(100)
    ))?;
    let rows: Vec<Vec<String>> = data
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|issue| issue.get("pull_request").is_none())
        .take(count)
        .map(|issue| {
            let author = issue.get("user").map(|u| text(u, "login")).unwrap_or_else(|| "-".to_string());
            vec![
                format!("#{}", text(issue, "number")),
                text(issue, "title"),
                text(issue, "state"),
                author,
                day(issue, "created_at"),
            ]
        })
        .collect();
    if rows.is_empty() {
        return Ok(Output::new().text(format!("no {state} issues in {}", repository.slug())).data(json!({ "issues": [] })));
    }
    let numbers: Vec<String> = rows.iter().map(|r| r[0].clone()).collect();
    Ok(Output::new()
        .table(&["Issue", "Title", "State", "Author", "Opened"], rows)
        .data(json!({ "issues": numbers })))
}
