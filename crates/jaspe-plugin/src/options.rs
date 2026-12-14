use serde_json::{Map, Value};

use crate::error::{PluginError, PluginResult};
use crate::manifest::{OptionKind, OptionSpec, PluginManifest};

pub fn check_value(spec: &OptionSpec, value: &toml::Value) -> Result<(), String> {
    match (spec.kind, value) {
        (OptionKind::String, toml::Value::String(_)) => Ok(()),
        (OptionKind::Bool, toml::Value::Boolean(_)) => Ok(()),
        (OptionKind::Integer, toml::Value::Integer(_)) => Ok(()),
        (OptionKind::Choice, toml::Value::String(choice)) => {
            if spec.choices.iter().any(|c| c == choice) {
                Ok(())
            } else {
                Err(format!(
                    "`{choice}` is not one of: {}",
                    spec.choices.join(", ")
                ))
            }
        }
        (kind, other) => Err(format!(
            "expected {}, found {}",
            kind_name(kind),
            other.type_str()
        )),
    }
}

fn kind_name(kind: OptionKind) -> &'static str {
    match kind {
        OptionKind::String | OptionKind::Choice => "a string",
        OptionKind::Bool => "a boolean",
        OptionKind::Integer => "an integer",
    }
}

fn to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(to_json).collect()),
        toml::Value::Table(table) => table_to_json(table),
    }
}

pub fn table_to_json(table: &toml::Table) -> Value {
    Value::Object(
        table
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect::<Map<_, _>>(),
    )
}

pub fn resolve_config(manifest: &PluginManifest, supplied: &toml::Table) -> PluginResult<Value> {
    let mut problems = Vec::new();
    let mut resolved = Map::new();
    for spec in &manifest.options {
        match supplied.get(&spec.name) {
            Some(value) => match check_value(spec, value) {
                Ok(()) => {
                    resolved.insert(spec.name.clone(), to_json(value));
                }
                Err(message) => problems.push(format!("`{}`: {message}", spec.name)),
            },
            None => match &spec.default {
                Some(default) => {
                    resolved.insert(spec.name.clone(), to_json(default));
                }
                None if spec.required => problems.push(format!("`{}` is required", spec.name)),
                None => {}
            },
        }
    }
    for key in supplied.keys() {
        if !manifest.options.iter().any(|o| &o.name == key) {
            problems.push(format!("unknown option `{key}`"));
        }
    }
    if problems.is_empty() {
        Ok(Value::Object(resolved))
    } else {
        Err(PluginError::BadConfig {
            plugin: manifest.name().to_string(),
            problems,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::tests::SAMPLE;
    use std::path::Path;

    fn manifest(extra: &str) -> PluginManifest {
        PluginManifest::parse(&format!("{SAMPLE}\n{extra}"), Path::new("plugin.toml")).unwrap()
    }

    #[test]
    fn defaults_fill_missing_values() {
        let value = resolve_config(&manifest(""), &toml::Table::new()).unwrap();
        assert_eq!(value["greeting"], "Hello");
    }

    #[test]
    fn supplied_values_win_and_are_typed() {
        let supplied: toml::Table = toml::from_str("greeting = \"Hi\"").unwrap();
        assert_eq!(
            resolve_config(&manifest(""), &supplied).unwrap()["greeting"],
            "Hi"
        );
        let wrong: toml::Table = toml::from_str("greeting = 4").unwrap();
        assert!(matches!(
            resolve_config(&manifest(""), &wrong),
            Err(PluginError::BadConfig { .. })
        ));
    }

    #[test]
    fn unknown_and_required_are_reported() {
        let extra = "[[options]]\nname = \"token\"\ntype = \"string\"\nrequired = true\n";
        let supplied: toml::Table = toml::from_str("bogus = true").unwrap();
        let Err(PluginError::BadConfig { problems, .. }) =
            resolve_config(&manifest(extra), &supplied)
        else {
            panic!("expected failure");
        };
        assert_eq!(problems.len(), 2);
    }

    #[test]
    fn choices_are_enforced() {
        let extra = "[[options]]\nname = \"mode\"\ntype = \"choice\"\nchoices = [\"fast\", \"slow\"]\ndefault = \"fast\"\n";
        let ok: toml::Table = toml::from_str("mode = \"slow\"").unwrap();
        assert!(resolve_config(&manifest(extra), &ok).is_ok());
        let bad: toml::Table = toml::from_str("mode = \"medium\"").unwrap();
        assert!(resolve_config(&manifest(extra), &bad).is_err());
    }
}
