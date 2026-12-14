use std::collections::BTreeSet;

use jaspe_config::ProjectConfig;
use jaspe_utils::text::suggest;

use crate::error::{RuntimeError, RuntimeResult};

pub fn unknown_task(config: &ProjectConfig, name: &str) -> RuntimeError {
    let available: Vec<String> = config.tasks.keys().cloned().collect();
    RuntimeError::UnknownTask {
        name: name.to_string(),
        suggestion: suggest(name, available.iter().map(String::as_str)),
        available,
    }
}

pub fn execution_order(config: &ProjectConfig, target: &str) -> RuntimeResult<Vec<String>> {
    if !config.tasks.contains_key(target) {
        return Err(unknown_task(config, target));
    }
    if let Some(cycle) = config.find_cycle() {
        return Err(RuntimeError::Invalid(format!(
            "tasks form a dependency cycle: {}",
            cycle.join(" -> ")
        )));
    }
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    visit(config, target, &mut seen, &mut order)?;
    Ok(order)
}

fn visit(
    config: &ProjectConfig,
    name: &str,
    seen: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) -> RuntimeResult<()> {
    if !seen.insert(name.to_string()) {
        return Ok(());
    }
    let task = config
        .tasks
        .get(name)
        .ok_or_else(|| unknown_task(config, name))?;
    for dependency in &task.depends {
        visit(config, dependency, seen, order)?;
    }
    order.push(name.to_string());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn config(text: &str) -> ProjectConfig {
        ProjectConfig::parse(
            &format!("schema_version = 1\n{text}"),
            Path::new("jaspe.toml"),
        )
        .map(|(c, _)| c)
        .unwrap()
    }

    #[test]
    fn orders_dependencies_first_without_duplicates() {
        let config = config(
            "[tasks.lint]\ncommand = \"l\"\n[tasks.test]\ncommand = \"t\"\ndepends = [\"lint\"]\n[tasks.build]\ncommand = \"b\"\ndepends = [\"lint\"]\n[tasks.ci]\ncommand = \"c\"\ndepends = [\"test\", \"build\"]\n",
        );
        assert_eq!(
            execution_order(&config, "ci").unwrap(),
            vec!["lint", "test", "build", "ci"]
        );
        assert_eq!(execution_order(&config, "lint").unwrap(), vec!["lint"]);
    }

    #[test]
    fn unknown_tasks_get_suggestions() {
        let config = config("[tasks.build]\ncommand = \"b\"\n");
        match execution_order(&config, "biuld").unwrap_err() {
            RuntimeError::UnknownTask {
                suggestion,
                available,
                ..
            } => {
                assert_eq!(suggestion.as_deref(), Some("build"));
                assert_eq!(available, vec!["build".to_string()]);
            }
            other => panic!("unexpected error {other}"),
        }
    }
}
