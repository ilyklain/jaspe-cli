use jaspe_utils::process::{extract_version, tool_version};

use crate::context::Context;
use crate::model::{Ecosystem, Framework, PackageManager, ProjectReport};

const MARKERS: [&str; 7] = [
    "pyproject.toml",
    "requirements.txt",
    "setup.py",
    "setup.cfg",
    "Pipfile",
    "manage.py",
    "poetry.lock",
];

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let requirement_files = ctx.files_with_prefix("requirements", ".txt");
    if !MARKERS.iter().any(|marker| ctx.exists(marker)) && requirement_files.is_empty() {
        return;
    }
    report.add_ecosystem(Ecosystem::Python);

    let pyproject = ctx.read("pyproject.toml");
    let pyproject_table = pyproject
        .as_deref()
        .and_then(|text| text.parse::<toml::Table>().ok());
    if pyproject.is_some() && pyproject_table.is_none() {
        report.error(
            "pyproject.toml is not valid TOML",
            Some("fix the syntax error and run `jaspe inspect` again".to_string()),
        );
    }

    let mut corpus = pyproject.clone().unwrap_or_default().to_lowercase();
    for file in requirement_files
        .iter()
        .chain(["Pipfile".to_string()].iter())
    {
        if let Some(text) = ctx.read(file) {
            corpus.push('\n');
            corpus.push_str(&text.to_lowercase());
        }
    }
    let mentions = |package: &str| {
        corpus.lines().any(|line| {
            let line = line
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == ',');
            line.strip_prefix(package).is_some_and(|rest| {
                rest.is_empty()
                    || rest.starts_with(|c: char| {
                        matches!(c, '=' | '<' | '>' | '~' | '!' | '[' | ' ' | ';' | '^' | '@')
                    })
            })
        })
    };

    let uses_poetry = ctx.exists("poetry.lock")
        || pyproject_table
            .as_ref()
            .and_then(|t| t.get("tool")?.get("poetry"))
            .is_some();
    let manager = if ctx.exists("uv.lock") {
        PackageManager::Uv
    } else if uses_poetry {
        PackageManager::Poetry
    } else if ctx.exists("Pipfile") {
        PackageManager::Pipenv
    } else {
        PackageManager::Pip
    };
    if report.package_manager.is_none() {
        report.package_manager = Some(manager);
    }
    if report.runtime.is_none() {
        report.runtime = Some("Python".to_string());
    }
    if report.language.is_none() {
        report.language = Some("Python".to_string());
    }
    if ctx.options.check_tools && report.runtime_version.is_none() {
        report.runtime_version = ["python", "python3"]
            .iter()
            .find_map(|binary| tool_version(binary, &["--version"]))
            .and_then(|line| extract_version(&line));
    }

    if let Some(name) = pyproject_table
        .as_ref()
        .and_then(|t| {
            t.get("project")
                .and_then(|p| p.get("name"))
                .or_else(|| t.get("tool")?.get("poetry")?.get("name"))
        })
        .and_then(|v| v.as_str())
    {
        report.manifest_name.get_or_insert_with(|| name.to_string());
    }

    let django = ctx.is_file("manage.py") || mentions("django");
    if django {
        report.add_framework(Framework::Django);
    }
    if mentions("flask") {
        report.add_framework(Framework::Flask);
    }
    if mentions("fastapi") {
        report.add_framework(Framework::FastApi);
    }
    for (package, label) in [
        ("pytest", "pytest"),
        ("ruff", "Ruff"),
        ("black", "Black"),
        ("mypy", "mypy"),
        ("flake8", "Flake8"),
        ("sqlalchemy", "SQLAlchemy"),
    ] {
        if mentions(package) {
            report.add_tool(label);
        }
    }
    if corpus.contains("[tool.ruff") && !report.tools.iter().any(|t| t == "Ruff") {
        report.add_tool("Ruff");
    }

    let wrap = |command: &str| match manager {
        PackageManager::Poetry => format!("poetry run {command}"),
        PackageManager::Uv => format!("uv run {command}"),
        PackageManager::Pipenv => format!("pipenv run {command}"),
        _ => command.to_string(),
    };

    report.commands.install = Some(match manager {
        PackageManager::Poetry => "poetry install".to_string(),
        PackageManager::Uv => "uv sync".to_string(),
        PackageManager::Pipenv => "pipenv install --dev".to_string(),
        _ if ctx.is_file("requirements.txt") => "pip install -r requirements.txt".to_string(),
        _ if pyproject.is_some() => "pip install -e .".to_string(),
        _ => "pip install -r requirements.txt".to_string(),
    });

    if django {
        report.commands.dev = Some(wrap("python manage.py runserver"));
        report.commands.test = Some(wrap("python manage.py test"));
    } else if report.frameworks.contains(&Framework::FastApi) {
        let module = ["main.py", "app/main.py", "src/main.py"]
            .iter()
            .find(|candidate| ctx.is_file(candidate))
            .map(|path| path.trim_end_matches(".py").replace('/', "."));
        if let Some(module) = module {
            report.commands.dev = Some(wrap(&format!("uvicorn {module}:app --reload")));
        }
    } else if report.frameworks.contains(&Framework::Flask) {
        report.commands.dev = Some(wrap("flask run --debug"));
    }
    if report.commands.test.is_none() && (mentions("pytest") || ctx.is_dir("tests")) {
        report.commands.test = Some(wrap("pytest"));
    }
    if report.tools.iter().any(|t| t == "Ruff") {
        report.commands.lint = Some(wrap("ruff check ."));
    }

    let has_venv = [".venv", "venv", "env"].iter().any(|dir| ctx.is_dir(dir));
    if manager == PackageManager::Pip && !has_venv {
        report.warn(
            "no virtual environment found (.venv or venv)",
            Some(
                "create one with `python -m venv .venv` and activate it before installing"
                    .to_string(),
            ),
        );
    }
    for dir in [".venv", "venv"] {
        if ctx.is_dir(dir) && ctx.exists(".gitignore") && !ctx.gitignore_covers(dir) {
            report.warn(
                format!("`{dir}` is not listed in .gitignore"),
                Some(format!("add `{dir}/` to .gitignore")),
            );
        }
    }
    if let Some(table) = &pyproject_table
        && table.get("project").is_some()
        && table
            .get("project")
            .and_then(|p| p.get("requires-python"))
            .is_none()
    {
        report.recommend(
            "Declare `requires-python` in [project] to pin supported interpreter versions.",
            None,
        );
    }
    if matches!(manager, PackageManager::Pip) && pyproject.is_some() && requirement_files.is_empty()
    {
        report.recommend(
            "Pin dependencies in a lock file (use uv or Poetry) for reproducible installs.",
            None,
        );
    }
    if ctx.exists(".env")
        && !ctx.gitignore_covers(".env")
        && !report.issues.iter().any(|i| i.message.contains(".env"))
    {
        report.warn(
            ".env exists but is not listed in .gitignore",
            Some("add `.env` to .gitignore to avoid committing secrets".to_string()),
        );
    }
}
