use std::collections::BTreeMap;
use std::path::Path;

use jaspe_utils::fs::read_to_string;

use crate::error::{RuntimeError, RuntimeResult};

pub fn parse_file(
    path: &Path,
    base: &BTreeMap<String, String>,
) -> RuntimeResult<BTreeMap<String, String>> {
    let text = read_to_string(path)?;
    parse(&text, path, base)
}

pub fn parse(
    text: &str,
    origin: &Path,
    base: &BTreeMap<String, String>,
) -> RuntimeResult<BTreeMap<String, String>> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let fail = |line: usize, message: &str| RuntimeError::EnvFile {
        path: origin.to_path_buf(),
        line,
        message: message.to_string(),
    };

    let mut lines = text.lines().enumerate().peekable();
    while let Some((index, raw)) = lines.next() {
        let number = index + 1;
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, rest)) = line.split_once('=') else {
            return Err(fail(number, "expected KEY=VALUE"));
        };
        let key = key.trim();
        jaspe_utils::validate::validate_env_key(key).map_err(|message| fail(number, &message))?;
        let rest = rest.trim_start();

        let value = if let Some(body) = rest.strip_prefix('"') {
            let mut collected = String::new();
            let mut current = body.to_string();
            loop {
                match find_closing_quote(&current) {
                    Some(end) => {
                        collected.push_str(&current[..end]);
                        break;
                    }
                    None => {
                        collected.push_str(&current);
                        match lines.next() {
                            Some((_, next)) => {
                                collected.push('\n');
                                current = next.to_string();
                            }
                            None => return Err(fail(number, "unterminated double-quoted value")),
                        }
                    }
                }
            }
            expand(&unescape(&collected), &values, base)
        } else if let Some(body) = rest.strip_prefix('\'') {
            match body.find('\'') {
                Some(end) => body[..end].to_string(),
                None => return Err(fail(number, "unterminated single-quoted value")),
            }
        } else {
            let unquoted = match rest.find(" #") {
                Some(position) => &rest[..position],
                None => rest,
            };
            expand(unquoted.trim_end(), &values, base)
        };
        values.insert(key.to_string(), value);
    }
    Ok(values)
}

fn find_closing_quote(text: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some(index);
        }
    }
    None
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('$') => out.push_str("\u{0}DOLLAR\u{0}"),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

pub fn expand(
    text: &str,
    local: &BTreeMap<String, String>,
    base: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let expression = &after[..end];
        let (name, default) = match expression.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (expression, None),
        };
        let value = local
            .get(name)
            .or_else(|| base.get(name))
            .filter(|v| !v.is_empty() || default.is_none())
            .cloned()
            .or_else(|| default.map(str::to_string))
            .unwrap_or_default();
        out.push_str(&value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out.replace("\u{0}DOLLAR\u{0}", "$")
}

pub fn quote_value(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let plain = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-./:@,+=%".contains(c));
    if plain {
        return value.to_string();
    }
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('$', "\\$");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_text(text: &str) -> RuntimeResult<BTreeMap<String, String>> {
        let base: BTreeMap<String, String> =
            [("HOME_DIR".to_string(), "/home/ada".to_string())].into();
        parse(text, Path::new(".env"), &base)
    }

    #[test]
    fn parses_common_forms() {
        let values = parse_text(
            "# comment\n\nA=1\nexport B = two words # trailing\nC=\"quoted \\\"x\\\" \\n line\"\nD='raw $A'\nE=\nF=${A}-${HOME_DIR}-${MISSING:-fallback}\n",
        )
        .unwrap();
        assert_eq!(values["A"], "1");
        assert_eq!(values["B"], "two words");
        assert_eq!(values["C"], "quoted \"x\" \n line");
        assert_eq!(values["D"], "raw $A");
        assert_eq!(values["E"], "");
        assert_eq!(values["F"], "1-/home/ada-fallback");
    }

    #[test]
    fn multiline_values() {
        let values = parse_text("KEY=\"line one\nline two\"\nNEXT=1\n").unwrap();
        assert_eq!(values["KEY"], "line one\nline two");
        assert_eq!(values["NEXT"], "1");
    }

    #[test]
    fn reports_line_numbers() {
        let err = parse_text("A=1\nnot valid\n").unwrap_err();
        assert!(matches!(err, RuntimeError::EnvFile { line: 2, .. }));
        assert!(parse_text("1BAD=x").is_err());
        assert!(parse_text("A=\"open").is_err());
    }

    #[test]
    fn escaped_dollar_is_literal() {
        let values = parse_text("A=\"cost \\$5 and ${HOME_DIR}\"").unwrap();
        assert_eq!(values["A"], "cost $5 and /home/ada");
    }

    #[test]
    fn quoting_round_trips() {
        for value in ["plain", "two words", "quote\"d", "multi\nline", "dollar$x"] {
            let rendered = format!("K={}", quote_value(value));
            let parsed = parse(&rendered, Path::new("x"), &BTreeMap::new()).unwrap();
            assert_eq!(parsed["K"], value);
        }
    }
}
