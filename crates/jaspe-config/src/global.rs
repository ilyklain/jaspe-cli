use std::path::Path;
use std::time::Duration;

use jaspe_utils::fs::{read_optional, write_atomic};
use jaspe_utils::units::{parse_duration, parse_size};
use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, ConfigResult};
use crate::migrate;
use crate::paths::JaspePaths;

pub const GLOBAL_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_REPOSITORY: &str = "jaspe-cli/jaspe";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlobalConfig {
    pub schema_version: u32,
    pub user: UserSection,
    pub cli: CliSection,
    pub cache: CacheSection,
    pub update: UpdateSection,
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            schema_version: GLOBAL_SCHEMA_VERSION,
            user: UserSection::default(),
            cli: CliSection::default(),
            cache: CacheSection::default(),
            update: UpdateSection::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UserSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CliSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<Vec<String>>,
    pub color: ColorChoice,
    pub animation: bool,
}

impl Default for CliSection {
    fn default() -> Self {
        Self {
            editor: None,
            shell: None,
            color: ColorChoice::Auto,
            animation: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CacheSection {
    pub enabled: bool,
    pub ttl: String,
    pub max_size: String,
    pub offline: bool,
}

impl Default for CacheSection {
    fn default() -> Self {
        Self {
            enabled: true,
            ttl: "7d".to_string(),
            max_size: "1GB".to_string(),
            offline: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateSection {
    pub repository: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub prerelease: bool,
}

impl Default for UpdateSection {
    fn default() -> Self {
        Self {
            repository: DEFAULT_REPOSITORY.to_string(),
            source: None,
            prerelease: false,
        }
    }
}

impl CacheSection {
    pub fn ttl_duration(&self) -> Duration {
        parse_duration(&self.ttl).unwrap_or(Duration::from_secs(7 * 86_400))
    }

    pub fn max_bytes(&self) -> u64 {
        parse_size(&self.max_size).unwrap_or(1 << 30)
    }
}

impl GlobalConfig {
    pub fn parse(text: &str, path: &Path) -> ConfigResult<(Self, migrate::MigrationReport)> {
        let mut table: toml::Table =
            text.parse()
                .map_err(|err: toml::de::Error| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: err.message().to_string(),
                })?;
        let report = migrate::run(
            &mut table,
            GLOBAL_SCHEMA_VERSION,
            &migrate::global_migrations(),
            path,
        )?;
        let config: GlobalConfig =
            table
                .try_into()
                .map_err(|err: toml::de::Error| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: err.message().to_string(),
                })?;
        config.validate(path)?;
        Ok((config, report))
    }

    pub fn validate(&self, path: &Path) -> ConfigResult<()> {
        let mut problems = Vec::new();
        if let Err(message) = parse_duration(&self.cache.ttl) {
            problems.push(format!("cache.ttl: {message}"));
        }
        if let Err(message) = parse_size(&self.cache.max_size) {
            problems.push(format!("cache.max_size: {message}"));
        }
        if let Some(email) = &self.user.email
            && let Err(message) = jaspe_utils::validate::validate_email(email)
        {
            problems.push(format!("user.email: {message}"));
        }
        if self.cli.shell.as_ref().is_some_and(Vec::is_empty) {
            problems.push("cli.shell must not be empty".to_string());
        }
        if self.update.repository.split('/').count() != 2
            || self.update.repository.split('/').any(str::is_empty)
        {
            problems.push("update.repository must look like `owner/name`".to_string());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid {
                path: path.to_path_buf(),
                message: problems.join("; "),
            })
        }
    }

    pub fn load(paths: &JaspePaths) -> ConfigResult<Self> {
        let file = paths.global_config();
        match read_optional(&file)? {
            Some(text) => Ok(Self::parse(&text, &file)?.0),
            None => Ok(Self::default()),
        }
    }

    pub fn load_with_report(paths: &JaspePaths) -> ConfigResult<(Self, migrate::MigrationReport)> {
        let file = paths.global_config();
        match read_optional(&file)? {
            Some(text) => Self::parse(&text, &file),
            None => Ok((
                Self::default(),
                migrate::MigrationReport {
                    from: GLOBAL_SCHEMA_VERSION,
                    to: GLOBAL_SCHEMA_VERSION,
                    steps: Vec::new(),
                },
            )),
        }
    }

    pub fn to_toml(&self) -> ConfigResult<String> {
        let mut config = self.clone();
        config.schema_version = GLOBAL_SCHEMA_VERSION;
        toml::to_string_pretty(&config).map_err(|err| ConfigError::Serialize(err.to_string()))
    }

    pub fn save(&self, paths: &JaspePaths) -> ConfigResult<()> {
        write_atomic(&paths.global_config(), self.to_toml()?.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let config = GlobalConfig::default();
        config.validate(Path::new("config.toml")).unwrap();
        assert_eq!(config.cache.ttl_duration(), Duration::from_secs(604_800));
        assert_eq!(config.cache.max_bytes(), 1 << 30);
    }

    #[test]
    fn rejects_bad_values() {
        let text = "schema_version = 1\n[cache]\nttl = \"soon\"\n";
        assert!(GlobalConfig::parse(text, Path::new("c.toml")).is_err());
        let text = "schema_version = 1\n[user]\nemail = \"nope\"\n";
        assert!(GlobalConfig::parse(text, Path::new("c.toml")).is_err());
    }

    #[test]
    fn missing_file_yields_defaults_and_save_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let paths = JaspePaths::at(dir.path());
        let mut config = GlobalConfig::load(&paths).unwrap();
        assert_eq!(config, GlobalConfig::default());
        config.user.name = Some("Ada".to_string());
        config.cache.ttl = "2h".to_string();
        config.save(&paths).unwrap();
        let reloaded = GlobalConfig::load(&paths).unwrap();
        assert_eq!(reloaded.user.name.as_deref(), Some("Ada"));
        assert_eq!(reloaded.cache.ttl_duration(), Duration::from_secs(7_200));
    }

    #[test]
    fn legacy_author_table_migrates() {
        let (config, report) =
            GlobalConfig::parse("[author]\nname = \"Old\"\n", Path::new("c.toml")).unwrap();
        assert!(report.changed());
        assert_eq!(config.user.name.as_deref(), Some("Old"));
    }
}
