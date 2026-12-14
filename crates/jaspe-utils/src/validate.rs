const WINDOWS_RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

pub fn validate_project_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("project name cannot be empty".to_string());
    }
    if name.len() > 214 {
        return Err("project name must be at most 214 characters".to_string());
    }
    if name == "." || name == ".." {
        return Err("project name cannot be `.` or `..`".to_string());
    }
    if name.starts_with('.') || name.starts_with('-') {
        return Err(format!(
            "project name `{name}` cannot start with `.` or `-`"
        ));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    {
        return Err(format!(
            "project name `{name}` contains `{bad}`; use letters, digits, `-`, `_` or `.`"
        ));
    }
    let stem = name.split('.').next().unwrap_or(name).to_lowercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        return Err(format!("`{name}` is a reserved file name on Windows"));
    }
    Ok(())
}

pub fn validate_identifier(kind: &str, name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(format!("{kind} name cannot be empty"));
    };
    if !first.is_ascii_lowercase() {
        return Err(format!(
            "{kind} name `{name}` must start with a lowercase letter"
        ));
    }
    if name.len() > 64 {
        return Err(format!(
            "{kind} name `{name}` must be at most 64 characters"
        ));
    }
    if let Some(bad) =
        chars.find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_')))
    {
        return Err(format!(
            "{kind} name `{name}` contains `{bad}`; use lowercase letters, digits, `-` or `_`"
        ));
    }
    if name.ends_with('-') || name.ends_with('_') {
        return Err(format!("{kind} name `{name}` cannot end with `-` or `_`"));
    }
    Ok(())
}

pub fn validate_task_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err("task name cannot be empty".to_string());
    };
    if !first.is_ascii_alphanumeric() {
        return Err(format!(
            "task name `{name}` must start with a letter or digit"
        ));
    }
    if let Some(bad) =
        chars.find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
    {
        return Err(format!(
            "task name `{name}` contains `{bad}`; use letters, digits, `-`, `_`, `:` or `.`"
        ));
    }
    Ok(())
}

pub fn validate_package_name(name: &str) -> Result<(), String> {
    validate_identifier("package", name)
}

pub fn validate_env_key(key: &str) -> Result<(), String> {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return Err("environment variable name cannot be empty".to_string());
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(format!(
            "environment variable `{key}` must start with a letter or `_`"
        ));
    }
    if let Some(bad) = chars.find(|c| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '.')) {
        return Err(format!("environment variable `{key}` contains `{bad}`"));
    }
    Ok(())
}

pub fn validate_branch_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name cannot be empty".to_string());
    }
    let invalid = name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name == "@"
        || name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c));
    if invalid {
        return Err(format!("`{name}` is not a valid git branch name"));
    }
    Ok(())
}

pub fn validate_email(email: &str) -> Result<(), String> {
    let mut parts = email.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("`{email}` is not a valid email address"));
    };
    if local.is_empty() || !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.')
    {
        return Err(format!("`{email}` is not a valid email address"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names() {
        assert!(validate_project_name("my-app").is_ok());
        assert!(validate_project_name("my.app_2").is_ok());
        assert!(validate_project_name("").is_err());
        assert!(validate_project_name("../evil").is_err());
        assert!(validate_project_name("con").is_err());
        assert!(validate_project_name("a b").is_err());
        assert!(validate_project_name(".hidden").is_err());
    }

    #[test]
    fn identifiers() {
        assert!(validate_identifier("plugin", "github").is_ok());
        assert!(validate_identifier("plugin", "my-plugin_2").is_ok());
        assert!(validate_identifier("plugin", "Github").is_err());
        assert!(validate_identifier("plugin", "9lives").is_err());
        assert!(validate_identifier("plugin", "bad-").is_err());
    }

    #[test]
    fn tasks_and_env() {
        assert!(validate_task_name("build:prod").is_ok());
        assert!(validate_task_name("-x").is_err());
        assert!(validate_env_key("DATABASE_URL").is_ok());
        assert!(validate_env_key("1ABC").is_err());
        assert!(validate_env_key("A-B").is_err());
    }

    #[test]
    fn branches_and_email() {
        assert!(validate_branch_name("feature/login").is_ok());
        assert!(validate_branch_name("bad..name").is_err());
        assert!(validate_branch_name("has space").is_err());
        assert!(validate_email("dev@example.com").is_ok());
        assert!(validate_email("nope").is_err());
    }
}
