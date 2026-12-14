use std::cell::RefCell;
use std::collections::BTreeMap;

use plugin::commands::join_url;
use plugin::handle_with;
use plugin::sdk::{HttpRequest, HttpResponse, Request, Result, Transport};
use serde_json::json;

struct Canned {
    status: u16,
    body: &'static str,
    seen: RefCell<Vec<HttpRequest>>,
}

impl Canned {
    fn new(status: u16, body: &'static str) -> Self {
        Self {
            status,
            body,
            seen: RefCell::new(Vec::new()),
        }
    }
}

impl Transport for Canned {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse> {
        self.seen.borrow_mut().push(request.clone());
        Ok(HttpResponse {
            status: self.status,
            headers: BTreeMap::from([("Content-Type".to_string(), "application/json".to_string())]),
            body: self.body.to_string(),
        })
    }
}

fn configured(command: &str, args: &[&str]) -> Request {
    Request::for_test(command, args).with_config(json!({ "base_url": "https://api.test/", "max_body_chars": 10 }))
}

#[test]
fn joins_urls_without_double_slashes() {
    assert_eq!(join_url("https://a.test/", "/x"), "https://a.test/x");
    assert_eq!(join_url("https://a.test", "x/y"), "https://a.test/x/y");
}

#[test]
fn get_requests_the_joined_url_and_returns_json() {
    let transport = Canned::new(200, r#"{"hello":"world"}"#);
    let output = handle_with(&configured("get", &["/things"]), &transport).unwrap();
    let seen = transport.seen.borrow();
    assert_eq!(seen[0].url, "https://api.test/things");
    assert_eq!(seen[0].method, "GET");
    assert_eq!(output.data_value().unwrap()["status"], 200);
    assert_eq!(output.blocks()[1]["kind"], "json");
}

#[test]
fn the_token_is_sent_only_when_present() {
    let transport = Canned::new(200, "{}");
    handle_with(&configured("get", &["/a"]), &transport).unwrap();
    assert!(!transport.seen.borrow()[0].headers.contains_key("Authorization"));

    let request = configured("get", &["/a"]).with_env("API_TOKEN", "secret");
    handle_with(&request, &transport).unwrap();
    assert_eq!(transport.seen.borrow()[1].headers["Authorization"], "Bearer secret");
}

#[test]
fn post_validates_the_json_body_before_sending() {
    let transport = Canned::new(201, "{}");
    let failure = handle_with(&configured("post", &["/a", "{not json"]), &transport).unwrap_err();
    assert_eq!(failure.code, "bad_json");
    assert!(transport.seen.borrow().is_empty());

    handle_with(&configured("post", &["/a", r#"{"x":1}"#]), &transport).unwrap();
    let seen = transport.seen.borrow();
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].body.as_deref(), Some(r#"{"x":1}"#));
}

#[test]
fn error_statuses_become_failures_with_hints() {
    let failure = handle_with(&configured("get", &["/a"]), &Canned::new(401, "{}")).unwrap_err();
    assert_eq!(failure.code, "http_status");
    assert!(failure.hint.unwrap().contains("API_TOKEN"));
}

#[test]
fn long_text_bodies_are_cut() {
    let output = handle_with(&configured("get", &["/a"]), &Canned::new(200, "this is not json at all")).unwrap();
    assert_eq!(output.blocks()[1]["text"], "this is no");
    assert_eq!(output.blocks()[2]["kind"], "warning");
}

#[test]
fn check_reports_reachability() {
    let output = handle_with(&configured("check", &[]), &Canned::new(404, "{}")).unwrap();
    assert_eq!(output.data_value().unwrap()["reachable"], true);
    let output = handle_with(&configured("check", &[]), &Canned::new(503, "{}")).unwrap();
    assert_eq!(output.data_value().unwrap()["reachable"], false);
}

#[test]
fn a_missing_or_invalid_base_url_is_a_config_error() {
    let transport = Canned::new(200, "{}");
    let failure = handle_with(&Request::for_test("check", &[]), &transport).unwrap_err();
    assert_eq!(failure.code, "config");
    let request = Request::for_test("check", &[]).with_config(json!({ "base_url": "ftp://x" }));
    assert_eq!(handle_with(&request, &transport).unwrap_err().code, "config");
}

#[test]
fn missing_arguments_are_reported() {
    let failure = handle_with(&configured("get", &[]), &Canned::new(200, "{}")).unwrap_err();
    assert_eq!(failure.code, "missing_argument");
}
