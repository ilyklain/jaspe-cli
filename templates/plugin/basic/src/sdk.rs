use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL_VERSION: u32 = 1;
pub const PROJECT_MOUNT: &str = "/project";

#[derive(Debug, Clone, Deserialize)]
pub struct Project {
    pub name: Option<String>,
    pub root: String,
    pub config: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    pub protocol: u32,
    pub jaspe_version: String,
    pub plugin: String,
    pub command: String,
    pub args: Vec<String>,
    pub config: Value,
    pub project: Option<Project>,
    pub env: BTreeMap<String, String>,
    pub interactive: bool,
    pub color: bool,
}

impl Request {
    pub fn for_test(command: &str, args: &[&str]) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            jaspe_version: "0.0.0".to_string(),
            plugin: "test".to_string(),
            command: command.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            config: Value::Object(Default::default()),
            project: None,
            env: BTreeMap::new(),
            interactive: false,
            color: false,
        }
    }

    pub fn with_config(mut self, config: Value) -> Self {
        self.config = config;
        self
    }

    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.insert(key.to_string(), value.to_string());
        self
    }

    pub fn config_str(&self, key: &str) -> Option<&str> {
        self.config.get(key).and_then(Value::as_str)
    }

    pub fn config_bool(&self, key: &str) -> Option<bool> {
        self.config.get(key).and_then(Value::as_bool)
    }

    pub fn config_i64(&self, key: &str) -> Option<i64> {
        self.config.get(key).and_then(Value::as_i64)
    }

    pub fn args(&self) -> Args<'_> {
        Args::new(&self.args)
    }

    pub fn project_path(&self, relative: &str) -> PathBuf {
        let trimmed = relative.trim_start_matches("./").trim_start_matches('/');
        if trimmed.is_empty() || trimmed == "." {
            PathBuf::from(PROJECT_MOUNT)
        } else {
            PathBuf::from(PROJECT_MOUNT).join(trimmed)
        }
    }
}

#[derive(Debug, Clone)]
pub struct Args<'a> {
    positional: Vec<&'a str>,
    options: BTreeMap<&'a str, &'a str>,
    flags: Vec<&'a str>,
}

impl<'a> Args<'a> {
    pub fn new(raw: &'a [String]) -> Self {
        let mut positional = Vec::new();
        let mut options = BTreeMap::new();
        let mut flags = Vec::new();
        let mut index = 0;
        while index < raw.len() {
            let item = raw[index].as_str();
            if let Some(body) = item.strip_prefix("--").filter(|b| !b.is_empty()) {
                if let Some((key, value)) = body.split_once('=') {
                    options.insert(key, value);
                } else if raw.get(index + 1).is_some_and(|next| !next.starts_with("--")) {
                    options.insert(body, raw[index + 1].as_str());
                    index += 1;
                } else {
                    flags.push(body);
                }
            } else {
                positional.push(item);
            }
            index += 1;
        }
        Self {
            positional,
            options,
            flags,
        }
    }

    pub fn positional(&self) -> &[&'a str] {
        &self.positional
    }

    pub fn get(&self, index: usize) -> Option<&'a str> {
        self.positional.get(index).copied()
    }

    pub fn require(&self, index: usize, name: &str) -> Result<&'a str> {
        self.get(index).ok_or_else(|| {
            Failure::new("missing_argument", format!("the <{name}> argument is required"))
                .with_hint("see `jaspe plugin info` for the command usage")
        })
    }

    pub fn option(&self, name: &str) -> Option<&'a str> {
        self.options.get(name).copied()
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Failure {}

impl From<std::io::Error> for Failure {
    fn from(err: std::io::Error) -> Self {
        let hint = match err.kind() {
            std::io::ErrorKind::NotFound => Some("the path does not exist, or the plugin is not allowed to see it"),
            std::io::ErrorKind::PermissionDenied => Some("grant the plugin access with `jaspe plugin grant <name>`"),
            _ => None,
        };
        let mut failure = Failure::new("io", err.to_string());
        failure.hint = hint.map(str::to_string);
        failure
    }
}

impl From<serde_json::Error> for Failure {
    fn from(err: serde_json::Error) -> Self {
        Failure::new("json", err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Output {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    blocks: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl Output {
    pub fn new() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    pub fn message(mut self, text: impl Into<String>) -> Self {
        self.message = Some(text.into());
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(json!({"kind": "text", "text": text.into()}));
        self
    }

    pub fn success(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(json!({"kind": "success", "text": text.into()}));
        self
    }

    pub fn warning(mut self, text: impl Into<String>) -> Self {
        self.blocks.push(json!({"kind": "warning", "text": text.into()}));
        self
    }

    pub fn table(mut self, headers: &[&str], rows: Vec<Vec<String>>) -> Self {
        self.blocks.push(json!({"kind": "table", "headers": headers, "rows": rows}));
        self
    }

    pub fn key_values(mut self, title: Option<&str>, items: &[(&str, String)]) -> Self {
        let items: Vec<Value> = items.iter().map(|(k, v)| json!({"key": k, "value": v})).collect();
        self.blocks.push(json!({"kind": "keyvalue", "title": title, "items": items}));
        self
    }

    pub fn list(mut self, title: Option<&str>, items: Vec<String>) -> Self {
        self.blocks.push(json!({"kind": "list", "title": title, "items": items}));
        self
    }

    pub fn json(mut self, value: Value) -> Self {
        self.blocks.push(json!({"kind": "json", "value": value}));
        self
    }

    pub fn data(mut self, value: Value) -> Self {
        self.data = Some(value);
        self
    }

    pub fn blocks(&self) -> &[Value] {
        &self.blocks
    }

    pub fn message_text(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn data_value(&self) -> Option<&Value> {
        self.data.as_ref()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| failure_json(&Failure::new("encode", "the result could not be encoded")))
    }
}

pub fn failure_json(failure: &Failure) -> String {
    json!({
        "ok": false,
        "error": {"code": failure.code, "message": failure.message, "hint": failure.hint},
    })
    .to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
}

impl HttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            method: "POST".to_string(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: Some(body.into()),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.insert(name.to_string(), value.to_string());
        self
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: String,
}

impl HttpResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.body)
            .map_err(|err| Failure::new("bad_response", format!("the server did not return valid JSON: {err}")))
    }
}

pub trait Transport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse>;
}

pub struct HostTransport;

impl Transport for HostTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse> {
        let payload = serde_json::to_vec(request)?;
        let raw = host::http(&payload)?;
        let envelope: Value = serde_json::from_slice(&raw)?;
        if envelope.get("ok").and_then(Value::as_bool) != Some(true) {
            let reason = envelope
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the request failed")
                .to_string();
            return Err(Failure::new("http", reason)
                .with_hint("check the plugin's `network` permission with `jaspe plugin info <name>`"));
        }
        Ok(serde_json::from_value(envelope)?)
    }
}

pub fn log(level: LogLevel, message: &str) {
    host::log(level, message);
}

#[cfg(target_arch = "wasm32")]
mod host {
    use super::{Failure, LogLevel, Result};

    #[link(wasm_import_module = "jaspe_host")]
    unsafe extern "C" {
        fn http_request(ptr: *const u8, len: i32) -> i32;
        fn http_response_read(ptr: *mut u8, len: i32) -> i32;
        #[link_name = "log"]
        fn host_log(level: i32, ptr: *const u8, len: i32);
    }

    pub fn http(payload: &[u8]) -> Result<Vec<u8>> {
        let len = i32::try_from(payload.len()).map_err(|_| Failure::new("http", "the request is too large"))?;
        let total = unsafe { http_request(payload.as_ptr(), len) };
        let total = usize::try_from(total).map_err(|_| Failure::new("http", "the host rejected the request"))?;
        let mut buffer = vec![0u8; total];
        let mut filled = 0;
        while filled < total {
            let want = i32::try_from(total - filled).unwrap_or(i32::MAX);
            let read = unsafe { http_response_read(buffer[filled..].as_mut_ptr(), want) };
            let read = usize::try_from(read).map_err(|_| Failure::new("http", "reading the response failed"))?;
            if read == 0 {
                return Err(Failure::new("http", "the response ended early"));
            }
            filled += read;
        }
        Ok(buffer)
    }

    pub fn log(level: LogLevel, message: &str) {
        let len = i32::try_from(message.len()).unwrap_or(i32::MAX);
        unsafe { host_log(level as i32, message.as_ptr(), len) };
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod host {
    use super::{Failure, LogLevel, Result};

    pub fn http(_payload: &[u8]) -> Result<Vec<u8>> {
        Err(Failure::new("http", "HTTP is only available when the plugin runs inside Jaspe"))
    }

    pub fn log(level: LogLevel, message: &str) {
        eprintln!("[{level:?}] {message}");
    }
}

pub fn serve(handler: impl FnOnce(&Request) -> Result<Output>) {
    let mut input = String::new();
    let outcome = std::io::stdin()
        .read_to_string(&mut input)
        .map_err(Failure::from)
        .and_then(|_| {
            serde_json::from_str::<Request>(&input)
                .map_err(|err| Failure::new("bad_request", format!("the request from Jaspe could not be read: {err}")))
        })
        .and_then(|request| {
            if request.protocol != PROTOCOL_VERSION {
                return Err(Failure::new(
                    "protocol",
                    format!("this plugin speaks protocol {PROTOCOL_VERSION}, Jaspe sent {}", request.protocol),
                )
                .with_hint("update the plugin or Jaspe"));
            }
            handler(&request)
        });
    let text = match outcome {
        Ok(output) => output.to_json(),
        Err(failure) => failure_json(&failure),
    };
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}
