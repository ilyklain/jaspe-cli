use std::path::Path;

use toml::{Table, Value};

use crate::error::{ConfigError, ConfigResult};

pub const SCHEMA_KEY: &str = "schema_version";

pub struct Migration {
    pub from: u32,
    pub description: &'static str,
    pub apply: fn(&mut Table) -> Result<(), String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from: u32,
    pub to: u32,
    pub steps: Vec<String>,
}

impl MigrationReport {
    pub fn changed(&self) -> bool {
        self.from != self.to
    }
}

pub fn schema_version(table: &Table) -> u32 {
    table
        .get(SCHEMA_KEY)
        .and_then(Value::as_integer)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0)
}

pub fn run(
    table: &mut Table,
    latest: u32,
    migrations: &[Migration],
    path: &Path,
) -> ConfigResult<MigrationReport> {
    let from = schema_version(table);
    if from > latest {
        return Err(ConfigError::TooNew {
            path: path.to_path_buf(),
            found: from,
            supported: latest,
        });
    }
    let mut version = from;
    let mut steps = Vec::new();
    while version < latest {
        let migration = migrations
            .iter()
            .find(|m| m.from == version)
            .ok_or_else(|| ConfigError::Invalid {
                path: path.to_path_buf(),
                message: format!("no migration available from schema version {version}"),
            })?;
        (migration.apply)(table).map_err(|message| ConfigError::Invalid {
            path: path.to_path_buf(),
            message: format!("migration from version {version} failed: {message}"),
        })?;
        steps.push(migration.description.to_string());
        version += 1;
        table.insert(SCHEMA_KEY.to_string(), Value::Integer(i64::from(version)));
    }
    Ok(MigrationReport {
        from,
        to: version,
        steps,
    })
}

pub fn project_migrations() -> Vec<Migration> {
    vec![Migration {
        from: 0,
        description: "adopt schema version 1: rename [scripts] to [tasks], [environment] to [env.profiles.default], and expand string tasks",
        apply: project_v0_to_v1,
    }]
}

pub fn global_migrations() -> Vec<Migration> {
    vec![Migration {
        from: 0,
        description: "adopt schema version 1: rename [author] to [user]",
        apply: global_v0_to_v1,
    }]
}

fn project_v0_to_v1(table: &mut Table) -> Result<(), String> {
    if let Some(scripts) = table.remove("scripts") {
        if table.contains_key("tasks") {
            return Err("both [scripts] and [tasks] are present".to_string());
        }
        table.insert("tasks".to_string(), scripts);
    }
    if let Some(Value::Table(tasks)) = table.get_mut("tasks") {
        for (_, task) in tasks.iter_mut() {
            if let Value::String(command) = task {
                let mut expanded = Table::new();
                expanded.insert(
                    "command".to_string(),
                    Value::String(std::mem::take(command)),
                );
                *task = Value::Table(expanded);
            }
        }
    }
    if let Some(environment) = table.remove("environment") {
        let mut profiles = Table::new();
        profiles.insert("default".to_string(), environment);
        let mut env = match table.remove("env") {
            Some(Value::Table(existing)) => existing,
            Some(_) => return Err("`env` must be a table".to_string()),
            None => Table::new(),
        };
        if env.contains_key("profiles") {
            return Err("both [environment] and [env.profiles] are present".to_string());
        }
        env.insert("profiles".to_string(), Value::Table(profiles));
        table.insert("env".to_string(), Value::Table(env));
    }
    Ok(())
}

fn global_v0_to_v1(table: &mut Table) -> Result<(), String> {
    if let Some(author) = table.remove("author") {
        if table.contains_key("user") {
            return Err("both [author] and [user] are present".to_string());
        }
        table.insert("user".to_string(), author);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Table {
        text.parse::<Table>().unwrap()
    }

    #[test]
    fn migrates_legacy_project() {
        let mut table = parse(
            "[project]\nname = \"x\"\n[scripts]\ndev = \"npm run dev\"\n[environment]\nA = \"1\"\n",
        );
        let report = run(
            &mut table,
            1,
            &project_migrations(),
            Path::new("jaspe.toml"),
        )
        .unwrap();
        assert!(report.changed());
        assert_eq!(report.to, 1);
        assert_eq!(
            table["tasks"]["dev"]["command"].as_str(),
            Some("npm run dev")
        );
        assert_eq!(table["env"]["profiles"]["default"]["A"].as_str(), Some("1"));
        assert!(!table.contains_key("scripts"));
        assert_eq!(schema_version(&table), 1);
    }

    #[test]
    fn current_version_is_untouched() {
        let mut table = parse("schema_version = 1\n[project]\nname = \"x\"\n");
        let report = run(
            &mut table,
            1,
            &project_migrations(),
            Path::new("jaspe.toml"),
        )
        .unwrap();
        assert!(!report.changed());
    }

    #[test]
    fn rejects_future_versions() {
        let mut table = parse("schema_version = 9\n");
        let err = run(
            &mut table,
            1,
            &project_migrations(),
            Path::new("jaspe.toml"),
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::TooNew { found: 9, .. }));
    }

    #[test]
    fn conflicting_legacy_tables_fail_loudly() {
        let mut table = parse("[scripts]\na = \"x\"\n[tasks.b]\ncommand = \"y\"\n");
        assert!(
            run(
                &mut table,
                1,
                &project_migrations(),
                Path::new("jaspe.toml")
            )
            .is_err()
        );
    }
}
