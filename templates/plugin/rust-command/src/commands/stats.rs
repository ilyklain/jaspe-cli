use std::collections::BTreeMap;

use serde_json::json;

use super::words;
use crate::sdk::{Failure, Output, Request, Result};

pub fn run(request: &Request) -> Result<Output> {
    let text = request.args.join(" ");
    if text.trim().is_empty() {
        return Err(Failure::new("missing_argument", "there is no text to analyse").with_hint("usage: stats <text...>"));
    }
    let parts = words(&text);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for word in &parts {
        *counts.entry(word.to_lowercase()).or_default() += 1;
    }
    let mut ranked: Vec<(&String, &usize)> = counts.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));

    let characters = text.chars().count();
    let lines = text.lines().count().max(1);
    let rows = [
        ("Characters", characters.to_string()),
        ("Bytes", text.len().to_string()),
        ("Words", parts.len().to_string()),
        ("Unique words", counts.len().to_string()),
        ("Lines", lines.to_string()),
    ];
    let top: Vec<Vec<String>> = ranked
        .iter()
        .take(5)
        .map(|(word, count)| vec![(*word).clone(), count.to_string()])
        .collect();
    Ok(Output::new()
        .key_values(Some("Text statistics"), &rows)
        .table(&["Word", "Count"], top)
        .data(json!({
            "characters": characters,
            "words": parts.len(),
            "unique_words": counts.len(),
            "lines": lines,
        })))
}
