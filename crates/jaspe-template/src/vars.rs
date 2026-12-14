use jaspe_utils::case::to_kebab_case;
use jaspe_utils::time::current_year;
use jaspe_utils::validate::{validate_email, validate_identifier, validate_project_name};

use crate::error::{TemplateError, TemplateResult};
use crate::manifest::{TemplateManifest, Validator, Variable, VariableKind};
use crate::render::{Values, render};

pub trait Prompter {
    fn text(
        &mut self,
        prompt: &str,
        default: Option<&str>,
        validate: &dyn Fn(&str) -> Result<(), String>,
    ) -> TemplateResult<String>;

    fn confirm(&mut self, prompt: &str, default: bool) -> TemplateResult<bool>;

    fn choose(
        &mut self,
        prompt: &str,
        choices: &[String],
        default: Option<usize>,
    ) -> TemplateResult<String>;
}

pub struct ResolveOptions<'a> {
    pub provided: Values,
    pub builtin: Values,
    pub prompter: Option<&'a mut dyn Prompter>,
}

pub fn builtin_values(
    name: &str,
    author: &str,
    email: &str,
    description: &str,
    jaspe_version: &str,
) -> Values {
    let mut values = Values::new();
    values.insert("name".to_string(), name.to_string());
    values.insert("package_name".to_string(), to_kebab_case(name));
    values.insert("author".to_string(), author.to_string());
    values.insert("email".to_string(), email.to_string());
    values.insert("description".to_string(), description.to_string());
    values.insert("year".to_string(), current_year().to_string());
    values.insert("jaspe_version".to_string(), jaspe_version.to_string());
    values
}

pub fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" | "1" | "on" => Some(true),
        "false" | "no" | "n" | "0" | "off" => Some(false),
        _ => None,
    }
}

fn check_value(variable: &Variable, value: &str) -> Result<(), String> {
    match variable.validate {
        Validator::None => {}
        Validator::NonEmpty => {
            if value.trim().is_empty() {
                return Err("value cannot be empty".to_string());
            }
        }
        Validator::ProjectName => validate_project_name(value)?,
        Validator::Identifier => validate_identifier(&variable.name, value)?,
        Validator::Email => {
            if !value.is_empty() {
                validate_email(value)?;
            }
        }
    }
    if variable.kind == VariableKind::Choice && !variable.choices.iter().any(|c| c == value) {
        return Err(format!("must be one of: {}", variable.choices.join(", ")));
    }
    if variable.kind == VariableKind::Bool && parse_bool(value).is_none() {
        return Err("must be true or false".to_string());
    }
    if value.contains('\0') {
        return Err("value contains a NUL character".to_string());
    }
    Ok(())
}

fn normalize(variable: &Variable, value: &str) -> String {
    if variable.kind == VariableKind::Bool {
        return parse_bool(value).unwrap_or(false).to_string();
    }
    value.to_string()
}

pub fn resolve_variables(
    manifest: &TemplateManifest,
    mut options: ResolveOptions<'_>,
) -> TemplateResult<Values> {
    let mut values = options.builtin.clone();

    for key in options.provided.keys() {
        let declared = manifest.variable(key).is_some();
        if !declared && !options.builtin.contains_key(key) {
            let known: Vec<&str> = manifest.variables.iter().map(|v| v.name.as_str()).collect();
            return Err(TemplateError::Variable {
                name: key.clone(),
                message: if known.is_empty() {
                    "the template declares no variables".to_string()
                } else {
                    format!(
                        "unknown variable; the template declares: {}",
                        known.join(", ")
                    )
                },
            });
        }
    }
    for key in ["name", "package_name", "author", "email", "description"] {
        if let Some(value) = options.provided.get(key) {
            values.insert(key.to_string(), value.clone());
        }
    }

    for variable in &manifest.variables {
        let fail = |message: String| TemplateError::Variable {
            name: variable.name.clone(),
            message,
        };
        if let Some(provided) = options.provided.get(&variable.name) {
            check_value(variable, provided).map_err(&fail)?;
            values.insert(variable.name.clone(), normalize(variable, provided));
            continue;
        }

        let default = match &variable.default {
            Some(template) => Some(render(template, &values)?),
            None => options.builtin.get(&variable.name).cloned(),
        };

        let chosen = match (variable.ask, options.prompter.as_deref_mut()) {
            (true, Some(prompter)) => {
                let label = variable
                    .prompt
                    .clone()
                    .unwrap_or_else(|| variable.name.clone());
                match variable.kind {
                    VariableKind::Bool => {
                        let initial = default.as_deref().and_then(parse_bool).unwrap_or(false);
                        prompter.confirm(&label, initial)?.to_string()
                    }
                    VariableKind::Choice => {
                        let index = default
                            .as_ref()
                            .and_then(|d| variable.choices.iter().position(|c| c == d));
                        prompter.choose(&label, &variable.choices, index)?
                    }
                    VariableKind::String => {
                        let validate = |text: &str| check_value(variable, text);
                        prompter.text(&label, default.as_deref(), &validate)?
                    }
                }
            }
            _ => match default {
                Some(value) => value,
                None if variable.required => {
                    return Err(fail(format!(
                        "a value is required; pass --var {}=<value>",
                        variable.name
                    )));
                }
                None => String::new(),
            },
        };

        check_value(variable, &chosen).map_err(&fail)?;
        values.insert(variable.name.clone(), normalize(variable, &chosen));
    }

    validate_project_name(values.get("name").map_or("", String::as_str)).map_err(|message| {
        TemplateError::Variable {
            name: "name".to_string(),
            message,
        }
    })?;
    Ok(values)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn manifest() -> TemplateManifest {
        TemplateManifest::parse(
            r#"
[template]
name = "t"
version = "1.0.0"

[[variables]]
name = "description"
default = "A {{ name | title }} project"

[[variables]]
name = "framework"
kind = "choice"
choices = ["a", "b"]
default = "a"

[[variables]]
name = "use_docker"
kind = "bool"
default = "false"

[[variables]]
name = "owner"
required = true
validate = "identifier"
"#,
            Path::new("t"),
        )
        .unwrap()
    }

    fn builtin() -> Values {
        builtin_values("my-app", "Ada", "ada@example.com", "desc", "0.1.0")
    }

    fn options(provided: &[(&str, &str)]) -> ResolveOptions<'static> {
        ResolveOptions {
            provided: provided
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            builtin: builtin(),
            prompter: None,
        }
    }

    #[test]
    fn uses_defaults_and_provided_values() {
        let values = resolve_variables(
            &manifest(),
            options(&[("owner", "acme"), ("use_docker", "yes")]),
        )
        .unwrap();
        assert_eq!(values["description"], "A My App project");
        assert_eq!(values["framework"], "a");
        assert_eq!(values["use_docker"], "true");
        assert_eq!(values["owner"], "acme");
        assert_eq!(values["package_name"], "my-app");
    }

    #[test]
    fn required_and_invalid_values_fail() {
        assert!(matches!(
            resolve_variables(&manifest(), options(&[])).unwrap_err(),
            TemplateError::Variable { name, .. } if name == "owner"
        ));
        assert!(resolve_variables(&manifest(), options(&[("owner", "Bad Owner")])).is_err());
        assert!(
            resolve_variables(&manifest(), options(&[("owner", "x"), ("framework", "z")])).is_err()
        );
        assert!(
            resolve_variables(
                &manifest(),
                options(&[("owner", "x"), ("use_docker", "maybe")])
            )
            .is_err()
        );
        assert!(resolve_variables(&manifest(), options(&[("owner", "x"), ("typo", "1")])).is_err());
    }

    struct Scripted;

    impl Prompter for Scripted {
        fn text(
            &mut self,
            prompt: &str,
            default: Option<&str>,
            validate: &dyn Fn(&str) -> Result<(), String>,
        ) -> TemplateResult<String> {
            let answer = if prompt == "owner" {
                "scripted"
            } else {
                default.unwrap_or("")
            };
            validate(answer).map_err(|message| TemplateError::Variable {
                name: prompt.into(),
                message,
            })?;
            Ok(answer.to_string())
        }
        fn confirm(&mut self, _: &str, _: bool) -> TemplateResult<bool> {
            Ok(true)
        }
        fn choose(
            &mut self,
            _: &str,
            choices: &[String],
            _: Option<usize>,
        ) -> TemplateResult<String> {
            Ok(choices[1].clone())
        }
    }

    #[test]
    fn prompter_answers_are_validated_and_used() {
        let mut prompter = Scripted;
        let values = resolve_variables(
            &manifest(),
            ResolveOptions {
                provided: Values::new(),
                builtin: builtin(),
                prompter: Some(&mut prompter),
            },
        )
        .unwrap();
        assert_eq!(values["owner"], "scripted");
        assert_eq!(values["framework"], "b");
        assert_eq!(values["use_docker"], "true");
    }

    #[test]
    fn invalid_project_name_is_rejected() {
        let mut opts = options(&[("owner", "x")]);
        opts.builtin.insert("name".into(), "../evil".into());
        assert!(resolve_variables(&manifest(), opts).is_err());
    }
}
