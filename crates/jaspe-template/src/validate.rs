use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::manifest::{RESERVED_VARIABLES, TemplateKind, TemplateManifest, VariableKind};
use crate::render::{self, Piece, Values};
use crate::scaffold::{PlannedFile, TEMPLATE_SUFFIX, materialize, plan};
use crate::vars::builtin_values;

const MAX_TEXT_SCAN: u64 = 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct ValidationReport {
    pub manifest: Option<TemplateManifest>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub file_count: usize,
}

impl ValidationReport {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }
}

fn sample_values(manifest: &TemplateManifest, bools: bool) -> Values {
    let mut values = builtin_values(
        "sample-project",
        "Sample Author",
        "sample@example.com",
        "Sample description",
        env!("CARGO_PKG_VERSION"),
    );
    for variable in &manifest.variables {
        let value = match variable.kind {
            VariableKind::Bool => bools.to_string(),
            VariableKind::Choice => variable
                .default
                .clone()
                .filter(|d| variable.choices.contains(d))
                .or_else(|| variable.choices.first().cloned())
                .unwrap_or_default(),
            VariableKind::String => match &variable.default {
                Some(default) => {
                    render::render(default, &values).unwrap_or_else(|_| "sample".to_string())
                }
                None => values
                    .get(&variable.name)
                    .cloned()
                    .unwrap_or_else(|| "sample".to_string()),
            },
        };
        values.insert(variable.name.clone(), value);
    }
    values
}

pub fn validate_template_dir(dir: &Path) -> ValidationReport {
    let mut report = ValidationReport::default();
    let manifest = match TemplateManifest::load(dir) {
        Ok(manifest) => manifest,
        Err(err) => {
            report.errors.push(err.to_string());
            return report;
        }
    };

    let mut known: BTreeSet<String> = RESERVED_VARIABLES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    known.extend(manifest.variables.iter().map(|v| v.name.clone()));

    if manifest.template.description.trim().is_empty() {
        report
            .warnings
            .push("template has no description".to_string());
    }
    if !manifest.hooks.post_create.is_empty() {
        report.warnings.push(format!(
            "defines {} post-create hook(s); they only run when the user approves them",
            manifest.hooks.post_create.len()
        ));
    }

    let mut planned_all: Vec<PlannedFile> = Vec::new();
    for bools in [false, true] {
        let values = sample_values(&manifest, bools);
        match plan(dir, &manifest, &values) {
            Ok(planned) => {
                for file in planned {
                    if !planned_all.iter().any(|p| p.source == file.source) {
                        planned_all.push(file);
                    }
                }
            }
            Err(err) => report.errors.push(err.to_string()),
        }
    }
    report.file_count = planned_all.len();
    if planned_all.is_empty() && report.errors.is_empty() {
        report
            .warnings
            .push("template produces no files".to_string());
    }

    let sample = sample_values(&manifest, true);
    for file in &planned_all {
        let shown = file.dest.to_string_lossy().replace('\\', "/");
        let source_name = file
            .source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for problem in render::check(&source_name, &|name| known.contains(name)) {
            report.errors.push(format!("{shown}: file name: {problem}"));
        }
        let text = match fs::metadata(&file.source) {
            Ok(meta) if meta.len() <= MAX_TEXT_SCAN => fs::read_to_string(&file.source).ok(),
            _ => None,
        };
        let Some(text) = text else {
            if file.render {
                report
                    .errors
                    .push(format!("{shown}: template file is not valid UTF-8 text"));
            }
            continue;
        };
        if file.render {
            for problem in render::check(&text, &|name| known.contains(name)) {
                report.errors.push(format!("{shown}: {problem}"));
            }
            if let Err(err) = materialize(file, &sample) {
                let message = err.to_string();
                if !report.errors.iter().any(|e| message.contains(e.as_str())) {
                    report.errors.push(message);
                }
            }
        } else {
            let placeholder = render::parse(&text)
                .into_iter()
                .find_map(|piece| match piece {
                    Piece::Expr(expression) if known.contains(&expression.variable) => {
                        Some(expression.variable)
                    }
                    _ => None,
                });
            if let Some(variable) = placeholder {
                report.warnings.push(format!(
                    "{shown}: contains `{{{{ {variable} }}}}` but is not named *{TEMPLATE_SUFFIX}, so it is copied verbatim"
                ));
            }
        }
    }

    for conditional in &manifest.conditional {
        let globs: Vec<_> = conditional
            .paths
            .iter()
            .filter_map(|p| globset::Glob::new(p).ok())
            .map(|g| g.compile_matcher())
            .collect();
        let matched = collect_relative_files(dir)
            .iter()
            .any(|rel| globs.iter().any(|g| g.is_match(rel)));
        if !matched {
            report.warnings.push(format!(
                "conditional on `{}` matches no template file",
                conditional.when
            ));
        }
    }

    if manifest.template.kind == TemplateKind::Plugin {
        let has_manifest = ["plugin.toml", "plugin.toml.tmpl"]
            .iter()
            .any(|name| dir.join(name).is_file());
        if !has_manifest {
            report
                .errors
                .push("plugin templates must contain plugin.toml or plugin.toml.tmpl".to_string());
        }
    }

    report.manifest = Some(manifest);
    report
}

fn collect_relative_files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, current: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if entry.file_name() != ".git" {
                    walk(base, &path, out);
                }
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, content: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    const MANIFEST: &str = "[template]\nname = \"demo\"\nversion = \"1.0.0\"\ndescription = \"d\"\n\n[[variables]]\nname = \"use_docker\"\nkind = \"bool\"\ndefault = \"false\"\n\n[[conditional]]\nwhen = \"use_docker\"\npaths = [\"Dockerfile\"]\n";

    #[test]
    fn valid_template_passes() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "template.toml", MANIFEST);
        write(
            dir.path(),
            "README.md.tmpl",
            "# {{ name }} {{ use_docker }}",
        );
        write(dir.path(), "Dockerfile", "FROM scratch");
        let report = validate_template_dir(dir.path());
        assert!(report.is_valid(), "{:?}", report.errors);
        assert_eq!(report.file_count, 2);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn finds_unknown_variables_and_unrendered_placeholders() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "template.toml", MANIFEST);
        write(dir.path(), "a.txt.tmpl", "{{ missing }} {{ name | nope }}");
        write(dir.path(), "plain.txt", "hello {{ name }}");
        write(dir.path(), "Dockerfile", "x");
        let report = validate_template_dir(dir.path());
        assert!(!report.is_valid());
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("unknown variable `missing`"))
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.contains("unknown filter `nope`"))
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("plain.txt") && w.contains("verbatim"))
        );
    }

    #[test]
    fn missing_manifest_and_plugin_manifest_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!validate_template_dir(dir.path()).is_valid());

        write(
            dir.path(),
            "template.toml",
            "[template]\nname = \"p\"\nversion = \"1.0.0\"\nkind = \"plugin\"\n",
        );
        write(dir.path(), "x.txt", "x");
        let report = validate_template_dir(dir.path());
        assert!(report.errors.iter().any(|e| e.contains("plugin.toml")));
    }

    #[test]
    fn unmatched_conditionals_warn() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "template.toml", MANIFEST);
        write(dir.path(), "a.txt", "x");
        let report = validate_template_dir(dir.path());
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("matches no template file"))
        );
    }
}
