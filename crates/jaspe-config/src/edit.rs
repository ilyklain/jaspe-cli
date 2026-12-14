use std::path::{Path, PathBuf};

use jaspe_utils::fs::{read_optional, write_atomic};
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::error::{ConfigError, ConfigResult};

pub struct EditableDocument {
    path: PathBuf,
    doc: DocumentMut,
}

impl EditableDocument {
    pub fn open(path: &Path) -> ConfigResult<Self> {
        let doc = match read_optional(path)? {
            Some(text) => text
                .parse::<DocumentMut>()
                .map_err(|err| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: err.message().to_string(),
                })?,
            None => DocumentMut::new(),
        };
        Ok(Self {
            path: path.to_path_buf(),
            doc,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn render(&self) -> String {
        self.doc.to_string()
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let mut item = self.doc.as_item();
        for part in split_key(key) {
            item = item.get(part)?;
        }
        match item {
            Item::Value(Value::String(s)) => Some(s.value().clone()),
            Item::Value(value) => Some(value.to_string().trim().to_string()),
            Item::Table(table) => Some(table.to_string()),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, raw: &str) -> ConfigResult<()> {
        let parts = split_key(key);
        let Some((last, parents)) = parts.split_last() else {
            return Err(ConfigError::UnknownKey(key.to_string()));
        };
        let value = parse_value(raw);
        let mut table = self.doc.as_table_mut();
        for part in parents {
            let entry = table
                .entry(part)
                .or_insert_with(|| Item::Table(Table::new()));
            if entry.is_value() || entry.is_none() {
                *entry = Item::Table(Table::new());
            }
            table = entry
                .as_table_mut()
                .ok_or_else(|| ConfigError::InvalidValue {
                    key: key.to_string(),
                    message: format!("`{part}` is not a table"),
                })?;
        }
        table.insert(last, Item::Value(value));
        Ok(())
    }

    pub fn unset(&mut self, key: &str) -> bool {
        let parts = split_key(key);
        let Some((last, parents)) = parts.split_last() else {
            return false;
        };
        let mut table = self.doc.as_table_mut();
        for part in parents {
            match table.get_mut(part).and_then(Item::as_table_mut) {
                Some(next) => table = next,
                None => return false,
            }
        }
        table.remove(last).is_some()
    }

    pub fn save(&self) -> ConfigResult<()> {
        write_atomic(&self.path, self.render().as_bytes())?;
        Ok(())
    }
}

fn split_key(key: &str) -> Vec<&str> {
    key.split('.').filter(|part| !part.is_empty()).collect()
}

pub fn parse_value(raw: &str) -> Value {
    let trimmed = raw.trim();
    if let Ok(value) = trimmed.parse::<Value>()
        && (!matches!(value, Value::String(_))
            || trimmed.starts_with('"')
            || trimmed.starts_with('\''))
    {
        return value;
    }
    Value::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_comments_and_sets_nested_values() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(
            &file,
            "# keep me\nschema_version = 1\n[cache]\nttl = \"7d\"\n",
        )
        .unwrap();
        let mut doc = EditableDocument::open(&file).unwrap();
        doc.set("cache.ttl", "3d").unwrap();
        doc.set("user.name", "Ada Lovelace").unwrap();
        doc.set("cache.enabled", "false").unwrap();
        doc.save().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# keep me"));
        assert!(text.contains("ttl = \"3d\""));
        assert!(text.contains("enabled = false"));
        assert!(text.contains("name = \"Ada Lovelace\""));
    }

    #[test]
    fn get_and_unset() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("c.toml");
        let mut doc = EditableDocument::open(&file).unwrap();
        doc.set("a.b.c", "5").unwrap();
        assert_eq!(doc.get("a.b.c").as_deref(), Some("5"));
        assert!(doc.unset("a.b.c"));
        assert!(!doc.unset("a.b.c"));
        assert_eq!(doc.get("a.b.c"), None);
    }

    #[test]
    fn value_parsing() {
        assert!(matches!(parse_value("true"), Value::Boolean(_)));
        assert!(matches!(parse_value("42"), Value::Integer(_)));
        assert!(matches!(parse_value("7d"), Value::String(_)));
        assert!(matches!(parse_value("hello world"), Value::String(_)));
        assert!(matches!(parse_value("[\"a\", \"b\"]"), Value::Array(_)));
    }
}
