use serde_json::json;

use super::words;
use crate::sdk::{Failure, Output, Request, Result};

pub fn slugify(text: &str, max: usize) -> String {
    let ascii: String = text
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .filter(|c| c.is_ascii() || c.is_whitespace())
        .collect();
    let mut slug = words(&ascii)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join("-");
    if slug.len() > max {
        slug.truncate(max);
        while slug.ends_with('-') {
            slug.pop();
        }
    }
    slug
}

pub fn run(request: &Request) -> Result<Output> {
    let args = request.args();
    let default_max = request
        .config_i64("slug_max_length")
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(60);
    let max = match args.option("max") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| Failure::new("bad_option", format!("--max expects a number, got `{raw}`")))?,
        None => default_max,
    };
    let text = args.positional().join(" ");
    if text.trim().is_empty() {
        return Err(Failure::new("missing_argument", "there is no text to slugify")
            .with_hint("usage: slug <text...> [--max N]"));
    }
    let slug = slugify(&text, max);
    Ok(Output::new()
        .success(slug.clone())
        .data(json!({ "input": text, "slug": slug })))
}
