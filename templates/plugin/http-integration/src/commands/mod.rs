mod client;

use serde_json::{Value, json};

use crate::sdk::{Failure, HttpResponse, Output, Request, Result, Transport};

pub use client::{Client, join_url};

fn describe(response: &HttpResponse, limit: usize) -> Output {
    let content_type = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let rows = [
        ("Status", response.status.to_string()),
        ("Content type", content_type),
        ("Size", format!("{} bytes", response.body.len())),
    ];
    let output = Output::new().key_values(Some("Response"), &rows);
    let output = match response.json() {
        Ok(value) => output.json(value),
        Err(_) => {
            let shown: String = response.body.chars().take(limit).collect();
            let truncated = response.body.chars().count() > limit;
            let output = output.text(shown);
            if truncated {
                output.warning(format!("the body was cut to {limit} characters"))
            } else {
                output
            }
        }
    };
    output.data(json!({ "status": response.status, "body": response.body }))
}

fn limit(request: &Request) -> usize {
    request
        .config_i64("max_body_chars")
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(4000)
}

pub fn get(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let path = request.args().require(0, "path")?;
    let client = Client::from_request(request, transport)?;
    let response = client.get(path)?;
    ensure_success(&response)?;
    Ok(describe(&response, limit(request)))
}

pub fn post(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let args = request.args();
    let path = args.require(0, "path")?;
    let body = args.require(1, "json")?;
    serde_json::from_str::<Value>(body)
        .map_err(|err| Failure::new("bad_json", format!("the body is not valid JSON: {err}")))?;
    let client = Client::from_request(request, transport)?;
    let response = client.post_json(path, body)?;
    ensure_success(&response)?;
    Ok(describe(&response, limit(request)))
}

pub fn check(request: &Request, transport: &dyn Transport) -> Result<Output> {
    let client = Client::from_request(request, transport)?;
    let response = client.get("/")?;
    let reachable = response.status < 500;
    let rows = [
        ("Base URL", client.base_url().to_string()),
        ("Status", response.status.to_string()),
        ("Authenticated", client.has_token().to_string()),
    ];
    let output = Output::new().key_values(Some("API check"), &rows);
    let output = if reachable {
        output.success("the API answered")
    } else {
        output.warning("the API answered with a server error")
    };
    Ok(output.data(json!({ "reachable": reachable, "status": response.status })))
}

fn ensure_success(response: &HttpResponse) -> Result<()> {
    if response.is_success() {
        return Ok(());
    }
    let hint = match response.status {
        401 | 403 => Some("set API_TOKEN in your environment and grant the plugin the `env` permission"),
        404 => Some("check the path"),
        429 => Some("you are being rate limited; try again later"),
        _ => None,
    };
    let mut failure = Failure::new("http_status", format!("the server answered with HTTP {}", response.status));
    failure.hint = hint.map(str::to_string);
    Err(failure)
}
