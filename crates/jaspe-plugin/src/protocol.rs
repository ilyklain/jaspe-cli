use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::PROTOCOL_VERSION;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectContext {
    pub name: Option<String>,
    pub root: String,
    pub config: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub protocol: u32,
    pub jaspe_version: String,
    pub plugin: String,
    pub command: String,
    pub args: Vec<String>,
    pub config: Value,
    pub project: Option<ProjectContext>,
    pub env: BTreeMap<String, String>,
    pub interactive: bool,
    pub color: bool,
}

impl Request {
    pub fn new(plugin: &str, command: &str, args: Vec<String>) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            jaspe_version: env!("CARGO_PKG_VERSION").to_string(),
            plugin: plugin.to_string(),
            command: command.to_string(),
            args,
            config: Value::Object(Default::default()),
            project: None,
            env: BTreeMap::new(),
            interactive: false,
            color: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Block {
    Text {
        text: String,
    },
    Success {
        text: String,
    },
    Warning {
        text: String,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Keyvalue {
        #[serde(default)]
        title: Option<String>,
        items: Vec<KeyValue>,
    },
    List {
        #[serde(default)]
        title: Option<String>,
        items: Vec<String>,
    },
    Json {
        value: Value,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ErrorInfo {
    #[serde(default)]
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Response {
    #[serde(default = "default_ok")]
    pub ok: bool,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub data: Option<Value>,
    #[serde(default)]
    pub error: Option<ErrorInfo>,
}

fn default_ok() -> bool {
    true
}

impl Response {
    pub fn empty() -> Self {
        Self {
            ok: true,
            message: None,
            blocks: Vec::new(),
            data: None,
            error: None,
        }
    }

    pub fn failure(code: &str, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: None,
            blocks: Vec::new(),
            data: None,
            error: Some(ErrorInfo {
                code: code.to_string(),
                message: message.into(),
                hint: None,
            }),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Response, String> {
        let text =
            std::str::from_utf8(bytes).map_err(|_| "output is not valid UTF-8".to_string())?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(Response::empty());
        }
        let response: Response = serde_json::from_str(trimmed).map_err(|err| {
            let excerpt: String = trimmed.chars().take(120).collect();
            format!("{err} (output started with `{excerpt}`)")
        })?;
        if !response.ok && response.error.is_none() {
            return Err("a failed result must include an `error` object".to_string());
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks_and_defaults() {
        let response = Response::parse(
            br#"{"message":"done","blocks":[{"kind":"text","text":"hi"},{"kind":"table","headers":["a"],"rows":[["1"]]},{"kind":"keyvalue","items":[{"key":"k","value":"v"}]}]}"#,
        )
        .unwrap();
        assert!(response.ok);
        assert_eq!(response.blocks.len(), 3);
        assert_eq!(response.message.as_deref(), Some("done"));
    }

    #[test]
    fn empty_output_is_success() {
        assert!(Response::parse(b"  \n").unwrap().ok);
    }

    #[test]
    fn failures_need_an_error_object() {
        assert!(Response::parse(br#"{"ok":false}"#).is_err());
        let ok =
            Response::parse(br#"{"ok":false,"error":{"code":"bad","message":"nope"}}"#).unwrap();
        assert_eq!(ok.error.unwrap().code, "bad");
    }

    #[test]
    fn garbage_is_reported_with_an_excerpt() {
        let err = Response::parse(b"hello world").unwrap_err();
        assert!(err.contains("hello world"));
        assert!(Response::parse(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn request_round_trips() {
        let mut request = Request::new("demo", "run", vec!["a".into()]);
        request.env.insert("K".into(), "V".into());
        let json = serde_json::to_string(&request).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(back, request);
    }
}
