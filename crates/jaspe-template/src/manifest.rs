use std::collections::BTreeSet;
use std::path::Path;

use jaspe_utils::fs::read_to_string;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use crate::error::{TemplateError, TemplateResult};

pub const MANIFEST_FILE: &str = "template.toml";
pub const RESERVED_VARIABLES: [&str; 7] = [
    "name",
    "package_name",
    "author",
    "email",
    "description",
    "year",
    "jaspe_version",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateKind {
    #[default]
    Project,
    Plugin,
}

impl TemplateKind {
    pub fn label(&self) -> &'static str {
        match self {
            TemplateKind::Project => "project",
            TemplateKind::Plugin => "plugin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateManifest {
    pub template: TemplateSection,
    #[serde(default, rename = "variables")]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub files: FilesSection,
    #[serde(default)]
    pub conditional: Vec<Conditional>,
    #[serde(default)]
    pub hooks: HooksSection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateSection {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: TemplateKind,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub min_jaspe: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableKind {
    #[default]
    String,
    Bool,
    Choice,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Validator {
    #[default]
    None,
    ProjectName,
    Identifier,
    Email,
    NonEmpty,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    pub name: String,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub kind: VariableKind,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub validate: Validator,
    #[serde(default)]
    pub required: bool,
    #[serde(default = "default_true")]
    pub ask: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FilesSection {
    pub ignore: Vec<String>,
    pub executable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditional {
    pub when: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HooksSection {
    pub post_create: Vec<String>,
}

impl TemplateManifest {
    pub fn parse(text: &str, origin: &Path) -> TemplateResult<Self> {
        let manifest: TemplateManifest =
            toml::from_str(text).map_err(|err| TemplateError::Invalid {
                path: origin.to_path_buf(),
                message: err.message().to_string(),
            })?;
        let problems = manifest.problems();
        if problems.is_empty() {
            Ok(manifest)
        } else {
            Err(TemplateError::Invalid {
                path: origin.to_path_buf(),
                message: problems.join("; "),
            })
        }
    }

    pub fn load(dir: &Path) -> TemplateResult<Self> {
        let file = dir.join(MANIFEST_FILE);
        if !file.is_file() {
            return Err(TemplateError::Invalid {
                path: dir.to_path_buf(),
                message: format!("missing {MANIFEST_FILE}"),
            });
        }
        Self::parse(&read_to_string(&file)?, &file)
    }

    pub fn name(&self) -> &str {
        &self.template.name
    }

    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.template.version).ok()
    }

    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|v| v.name == name)
    }

    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Err(message) =
            jaspe_utils::validate::validate_identifier("template", &self.template.name)
        {
            problems.push(message);
        }
        if Version::parse(&self.template.version).is_err() {
            problems.push(format!(
                "version `{}` is not valid semver (expected e.g. 1.2.0)",
                self.template.version
            ));
        }
        if let Some(requirement) = &self.template.min_jaspe
            && VersionReq::parse(requirement).is_err()
        {
            problems.push(format!(
                "min_jaspe `{requirement}` is not a valid version requirement"
            ));
        }
        let mut seen = BTreeSet::new();
        for variable in &self.variables {
            if let Err(message) =
                jaspe_utils::validate::validate_identifier("variable", &variable.name)
            {
                problems.push(message);
            }
            if !seen.insert(variable.name.as_str()) {
                problems.push(format!("variable `{}` is declared twice", variable.name));
            }
            if variable.kind == VariableKind::Choice {
                if variable.choices.is_empty() {
                    problems.push(format!(
                        "choice variable `{}` has no choices",
                        variable.name
                    ));
                }
                if let Some(default) = &variable.default
                    && !default.contains("{{")
                    && !variable.choices.contains(default)
                {
                    problems.push(format!(
                        "default `{default}` of variable `{}` is not one of its choices",
                        variable.name
                    ));
                }
            }
            if variable.kind == VariableKind::Bool
                && let Some(default) = &variable.default
                && default != "true"
                && default != "false"
            {
                problems.push(format!(
                    "bool variable `{}` must default to true or false",
                    variable.name
                ));
            }
        }
        for conditional in &self.conditional {
            match self.variable(&conditional.when) {
                Some(variable) if variable.kind == VariableKind::Bool => {}
                Some(_) => problems.push(format!(
                    "conditional `when = \"{}\"` must reference a bool variable",
                    conditional.when
                )),
                None => problems.push(format!(
                    "conditional references undeclared variable `{}`",
                    conditional.when
                )),
            }
            if conditional.paths.is_empty() {
                problems.push(format!(
                    "conditional on `{}` lists no paths",
                    conditional.when
                ));
            }
        }
        for command in &self.hooks.post_create {
            if command.trim().is_empty() {
                problems.push("hooks.post_create contains an empty command".to_string());
            }
        }
        problems
    }

    pub fn check_compatible(&self, current: &str) -> TemplateResult<()> {
        let Some(requirement) = &self.template.min_jaspe else {
            return Ok(());
        };
        let (Ok(req), Ok(version)) = (VersionReq::parse(requirement), Version::parse(current))
        else {
            return Ok(());
        };
        if req.matches(&version) {
            Ok(())
        } else {
            Err(TemplateError::Incompatible {
                required: requirement.clone(),
                current: current.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[template]
name = "demo"
version = "1.2.0"
description = "A demo"
tags = ["web"]
min_jaspe = ">=0.1.0"

[[variables]]
name = "framework"
kind = "choice"
choices = ["a", "b"]
default = "a"

[[variables]]
name = "use_docker"
kind = "bool"
default = "false"

[[conditional]]
when = "use_docker"
paths = ["Dockerfile"]

[hooks]
post_create = ["npm install"]
"#;

    #[test]
    fn parses_full_manifest() {
        let manifest = TemplateManifest::parse(SAMPLE, Path::new("template.toml")).unwrap();
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.version().unwrap(), Version::new(1, 2, 0));
        assert_eq!(manifest.variables.len(), 2);
        assert_eq!(manifest.template.kind, TemplateKind::Project);
        assert!(manifest.check_compatible("0.1.0").is_ok());
        assert!(manifest.check_compatible("0.0.9").is_err());
    }

    #[test]
    fn rejects_bad_manifests() {
        let bad_version = SAMPLE.replace("1.2.0", "one");
        assert!(TemplateManifest::parse(&bad_version, Path::new("t")).is_err());
        let bad_name = SAMPLE.replace("name = \"demo\"", "name = \"Bad Name\"");
        assert!(TemplateManifest::parse(&bad_name, Path::new("t")).is_err());
        let bad_default = SAMPLE.replace("default = \"a\"", "default = \"z\"");
        assert!(TemplateManifest::parse(&bad_default, Path::new("t")).is_err());
        let unknown = format!("{SAMPLE}\n[extra]\nx = 1\n");
        assert!(TemplateManifest::parse(&unknown, Path::new("t")).is_err());
        let bad_when = SAMPLE.replace("when = \"use_docker\"", "when = \"missing\"");
        assert!(TemplateManifest::parse(&bad_when, Path::new("t")).is_err());
    }
}
