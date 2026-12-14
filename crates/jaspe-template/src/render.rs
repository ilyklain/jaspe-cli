use std::collections::BTreeMap;

use jaspe_utils::case;

use crate::error::{TemplateError, TemplateResult};

pub type Values = BTreeMap<String, String>;

const FILTERS: [&str; 9] = [
    "lower",
    "upper",
    "kebab",
    "snake",
    "pascal",
    "camel",
    "title",
    "screaming",
    "trim",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub variable: String,
    pub filters: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Literal(String),
    Expr(Expression),
}

pub fn apply_filter(filter: &str, value: &str) -> Option<String> {
    Some(match filter {
        "lower" => value.to_lowercase(),
        "upper" => value.to_uppercase(),
        "kebab" => case::to_kebab_case(value),
        "snake" => case::to_snake_case(value),
        "pascal" => case::to_pascal_case(value),
        "camel" => case::to_camel_case(value),
        "title" => case::to_title_case(value),
        "screaming" => case::to_screaming_snake_case(value),
        "trim" => value.trim().to_string(),
        _ => return None,
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn parse_expression(inner: &str) -> Option<Expression> {
    let mut parts = inner.split('|').map(str::trim);
    let variable = parts.next()?;
    if !is_identifier(variable) {
        return None;
    }
    let filters: Vec<String> = parts.map(str::to_string).collect();
    if filters
        .iter()
        .any(|f| f.is_empty() || !f.chars().all(|c| c.is_ascii_lowercase()))
    {
        return None;
    }
    Some(Expression {
        variable: variable.to_string(),
        filters,
    })
}

pub fn parse(input: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut literal = String::new();
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        let escaped = rest[..start].ends_with('\\');
        if escaped {
            literal.push_str(&rest[..start - 1]);
            literal.push_str("{{");
            rest = &rest[start + 2..];
            continue;
        }
        literal.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            literal.push_str(&rest[start..]);
            rest = "";
            break;
        };
        match parse_expression(&after[..end]) {
            Some(expression) => {
                if !literal.is_empty() {
                    pieces.push(Piece::Literal(std::mem::take(&mut literal)));
                }
                pieces.push(Piece::Expr(expression));
                rest = &after[end + 2..];
            }
            None => {
                literal.push_str("{{");
                rest = after;
            }
        }
    }
    literal.push_str(rest);
    if !literal.is_empty() {
        pieces.push(Piece::Literal(literal));
    }
    pieces
}

pub fn render(input: &str, values: &Values) -> TemplateResult<String> {
    let mut out = String::with_capacity(input.len());
    for piece in parse(input) {
        match piece {
            Piece::Literal(text) => out.push_str(&text),
            Piece::Expr(expression) => out.push_str(&evaluate(&expression, values)?),
        }
    }
    Ok(out)
}

pub fn evaluate(expression: &Expression, values: &Values) -> TemplateResult<String> {
    let mut value = values.get(&expression.variable).cloned().ok_or_else(|| {
        TemplateError::Render(format!(
            "unknown variable `{}` (declare it in template.toml or escape it as `\\{{{{`)",
            expression.variable
        ))
    })?;
    for filter in &expression.filters {
        value = apply_filter(filter, &value).ok_or_else(|| {
            TemplateError::Render(format!(
                "unknown filter `{filter}` (available: {})",
                FILTERS.join(", ")
            ))
        })?;
    }
    Ok(value)
}

pub fn check(input: &str, known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut problems = Vec::new();
    for piece in parse(input) {
        if let Piece::Expr(expression) = piece {
            if !known(&expression.variable) {
                problems.push(format!("unknown variable `{}`", expression.variable));
            }
            for filter in &expression.filters {
                if !FILTERS.contains(&filter.as_str()) {
                    problems.push(format!("unknown filter `{filter}`"));
                }
            }
        }
    }
    problems
}

pub fn render_segment(input: &str, values: &Values) -> TemplateResult<String> {
    let rendered = render(input, values)?;
    if rendered.is_empty()
        || rendered == "."
        || rendered == ".."
        || rendered.contains('/')
        || rendered.contains('\\')
        || rendered.contains('\0')
        || rendered.contains(':')
    {
        return Err(TemplateError::Render(format!(
            "path segment `{input}` renders to `{rendered}`, which is not a safe file name"
        )));
    }
    Ok(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn substitutes_with_filters() {
        let v = values(&[("name", "My App"), ("author", "Ada")]);
        assert_eq!(
            render("{{name}} by {{ author | upper }}", &v).unwrap(),
            "My App by ADA"
        );
        assert_eq!(render("{{ name | kebab }}", &v).unwrap(), "my-app");
        assert_eq!(render("{{ name | pascal | lower }}", &v).unwrap(), "myapp");
    }

    #[test]
    fn unknown_variable_and_filter_fail() {
        let v = values(&[("name", "x")]);
        assert!(render("{{ nope }}", &v).is_err());
        assert!(render("{{ name | shout }}", &v).is_err());
    }

    #[test]
    fn non_expressions_are_left_alone() {
        let v = values(&[("name", "x")]);
        assert_eq!(
            render("<div style={{ color: 'red' }}>{{name}}</div>", &v).unwrap(),
            "<div style={{ color: 'red' }}>x</div>"
        );
        assert_eq!(render("{{ unclosed", &v).unwrap(), "{{ unclosed");
        assert_eq!(render("{{{ name }}}", &v).unwrap(), "{{{ name }}}");
    }

    #[test]
    fn escapes_produce_literal_braces() {
        let v = values(&[("name", "x")]);
        assert_eq!(
            render("\\{{ message }} and {{ name }}", &v).unwrap(),
            "{{ message }} and x"
        );
    }

    #[test]
    fn check_finds_problems_without_values() {
        let problems = check("{{ a }} {{ b | nope }}", &|name| name == "a");
        assert_eq!(problems.len(), 2);
    }

    #[test]
    fn segments_cannot_escape() {
        let v = values(&[("name", "../evil"), ("ok", "fine")]);
        assert!(render_segment("{{name}}", &v).is_err());
        assert_eq!(render_segment("{{ok}}.txt", &v).unwrap(), "fine.txt");
    }
}
