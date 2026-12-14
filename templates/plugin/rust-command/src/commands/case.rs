use serde_json::json;

use super::words;
use crate::sdk::{Failure, Output, Request, Result};

pub const STYLES: [&str; 7] = ["kebab", "snake", "camel", "pascal", "title", "upper", "lower"];

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

pub fn convert(style: &str, text: &str) -> Option<String> {
    let parts = words(text);
    let lower: Vec<String> = parts.iter().map(|w| w.to_lowercase()).collect();
    Some(match style {
        "kebab" => lower.join("-"),
        "snake" => lower.join("_"),
        "upper" => lower.join("_").to_uppercase(),
        "lower" => lower.join(" "),
        "title" => parts.iter().map(|w| capitalise(w)).collect::<Vec<_>>().join(" "),
        "pascal" => parts.iter().map(|w| capitalise(w)).collect(),
        "camel" => {
            let mut iter = lower.iter();
            let first = iter.next().cloned().unwrap_or_default();
            first + &iter.map(|w| capitalise(w)).collect::<String>()
        }
        _ => return None,
    })
}

pub fn run(request: &Request) -> Result<Output> {
    let args = request.args();
    let positional = args.positional();
    let configured = request.config_str("default_style").unwrap_or("kebab");
    let (style, text) = match positional.first() {
        Some(first) if STYLES.contains(first) => (*first, positional[1..].join(" ")),
        _ => (configured, positional.join(" ")),
    };
    if text.trim().is_empty() {
        return Err(Failure::new("missing_argument", "there is no text to convert")
            .with_hint(format!("usage: case [{}] <text...>", STYLES.join("|"))));
    }
    let converted = convert(style, &text)
        .ok_or_else(|| Failure::new("bad_style", format!("`{style}` is not a known style")))?;
    Ok(Output::new()
        .success(converted.clone())
        .data(json!({ "style": style, "input": text, "output": converted })))
}
