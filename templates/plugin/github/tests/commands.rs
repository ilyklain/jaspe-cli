use std::cell::RefCell;
use std::collections::BTreeMap;

use plugin::github::Repository;
use plugin::handle_with;
use plugin::sdk::{HttpRequest, HttpResponse, Request, Result, Transport};
use serde_json::json;

struct Canned {
    status: u16,
    body: String,
    headers: BTreeMap<String, String>,
    seen: RefCell<Vec<HttpRequest>>,
}

impl Canned {
    fn new(status: u16, body: serde_json::Value) -> Self {
        Self {
            status,
            body: body.to_string(),
            headers: BTreeMap::new(),
            seen: RefCell::new(Vec::new()),
        }
    }
}

impl Transport for Canned {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse> {
        self.seen.borrow_mut().push(request.clone());
        Ok(HttpResponse {
            status: self.status,
            headers: self.headers.clone(),
            body: self.body.clone(),
        })
    }
}

#[test]
fn repository_names_are_validated() {
    assert_eq!(Repository::parse("rust-lang/rust").unwrap().slug(), "rust-lang/rust");
    for bad in ["rust", "a/b/c", "/x", "x/", "a b/c", "../etc"] {
        assert!(Repository::parse(bad).is_err(), "{bad} should be rejected");
    }
}

#[test]
fn repo_summarises_the_api_response() {
    let transport = Canned::new(
        200,
        json!({
            "full_name": "o/r", "description": "d", "stargazers_count": 42, "forks_count": 7,
            "open_issues_count": 3, "language": "Rust", "license": {"spdx_id": "MIT"},
            "default_branch": "main", "pushed_at": "2025-01-02T03:04:05Z", "html_url": "https://github.com/o/r"
        }),
    );
    let output = handle_with(&Request::for_test("repo", &["o/r"]), &transport).unwrap();
    assert_eq!(transport.seen.borrow()[0].url, "https://api.github.com/repos/o/r");
    assert_eq!(output.data_value().unwrap()["stars"], 42);
    let items = output.blocks()[0]["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["key"] == "License" && i["value"] == "MIT"));
    assert!(items.iter().any(|i| i["key"] == "Updated" && i["value"] == "2025-01-02"));
}

#[test]
fn the_default_repository_comes_from_configuration() {
    let transport = Canned::new(200, json!({}));
    let request = Request::for_test("repo", &[]).with_config(json!({ "default_repo": "a/b" }));
    handle_with(&request, &transport).unwrap();
    assert!(transport.seen.borrow()[0].url.ends_with("/repos/a/b"));
    let failure = handle_with(&Request::for_test("repo", &[]), &transport).unwrap_err();
    assert_eq!(failure.code, "missing_argument");
}

#[test]
fn releases_are_listed_with_their_kind() {
    let transport = Canned::new(
        200,
        json!([
            {"tag_name": "v2.0.0-rc1", "name": "", "prerelease": true, "published_at": "2025-03-01T00:00:00Z"},
            {"tag_name": "v1.0.0", "name": "First", "prerelease": false, "published_at": "2024-01-01T00:00:00Z"}
        ]),
    );
    let output = handle_with(&Request::for_test("releases", &["o/r", "--limit", "2"]), &transport).unwrap();
    assert!(transport.seen.borrow()[0].url.ends_with("per_page=2"));
    let rows = output.blocks()[0]["rows"].as_array().unwrap();
    assert_eq!(rows[0][1], "v2.0.0-rc1");
    assert_eq!(rows[0][2], "pre-release");
    assert_eq!(rows[1][2], "stable");
}

#[test]
fn issues_skip_pull_requests() {
    let transport = Canned::new(
        200,
        json!([
            {"number": 1, "title": "bug", "state": "open", "user": {"login": "ann"}, "created_at": "2025-01-01T00:00:00Z"},
            {"number": 2, "title": "a pr", "state": "open", "pull_request": {}, "user": {"login": "bob"}, "created_at": "2025-01-02T00:00:00Z"}
        ]),
    );
    let output = handle_with(&Request::for_test("issues", &["o/r"]), &transport).unwrap();
    let rows = output.blocks()[0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], "#1");
}

#[test]
fn bad_options_are_rejected_before_any_request() {
    let transport = Canned::new(200, json!([]));
    let failure = handle_with(&Request::for_test("issues", &["o/r", "--state", "weird"]), &transport).unwrap_err();
    assert_eq!(failure.code, "bad_option");
    let failure = handle_with(&Request::for_test("releases", &["o/r", "--limit", "x"]), &transport).unwrap_err();
    assert_eq!(failure.code, "bad_option");
    assert!(transport.seen.borrow().is_empty());
}

#[test]
fn api_errors_carry_helpful_hints() {
    let missing = handle_with(&Request::for_test("repo", &["o/r"]), &Canned::new(404, json!({}))).unwrap_err();
    assert_eq!(missing.code, "not_found");

    let mut limited = Canned::new(403, json!({}));
    limited.headers.insert("X-RateLimit-Remaining".to_string(), "0".to_string());
    let failure = handle_with(&Request::for_test("repo", &["o/r"]), &limited).unwrap_err();
    assert!(failure.hint.unwrap().contains("rate limit"));
}

#[test]
fn the_token_is_forwarded_when_granted() {
    let transport = Canned::new(200, json!({}));
    let request = Request::for_test("repo", &["o/r"]).with_env("GITHUB_TOKEN", "t0ken");
    let output = handle_with(&request, &transport).unwrap();
    assert_eq!(transport.seen.borrow()[0].headers["Authorization"], "Bearer t0ken");
    assert_eq!(output.data_value().unwrap()["authenticated"], true);
}
