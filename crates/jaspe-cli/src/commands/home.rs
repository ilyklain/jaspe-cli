use anyhow::Result;
use clap::CommandFactory;
use console::{Term, measure_text_width, truncate_str};
use serde_json::json;

use std::thread;
use std::time::Duration;

use crate::app::App;
use crate::cli::Cli;
use crate::splash::{self, INDENT};

const GROUPS: [(&str, &[&str]); 4] = [
    (
        "Build",
        &["create", "init", "dev", "build", "run", "inspect", "clean"],
    ),
    ("Ship", &["env", "git", "deploy"]),
    ("Extend", &["template", "plugin", "workspace", "cache"]),
    ("Maintain", &["doctor", "config", "update", "completions"]),
];

const MAX_WIDTH: usize = 100;
const CASCADE: Duration = Duration::from_millis(8);

struct Row {
    name: String,
    about: String,
}

fn builtin_commands() -> Vec<Row> {
    Cli::command()
        .get_subcommands()
        .filter(|sub| sub.get_name() != "help" && !sub.is_hide_set())
        .map(|sub| Row {
            name: sub.get_name().to_string(),
            about: sub.get_about().map(ToString::to_string).unwrap_or_default(),
        })
        .collect()
}

fn grouped(commands: Vec<Row>) -> Vec<(String, Vec<Row>)> {
    let mut remaining = commands;
    let mut sections = Vec::new();
    for (title, names) in GROUPS {
        let mut rows = Vec::new();
        for name in names {
            if let Some(index) = remaining.iter().position(|row| row.name == *name) {
                rows.push(remaining.remove(index));
            }
        }
        if !rows.is_empty() {
            sections.push((title.to_string(), rows));
        }
    }
    if !remaining.is_empty() {
        sections.push(("Other".to_string(), remaining));
    }
    sections
}

fn context_line(app: &App) -> String {
    let ui = &app.ui;
    match app.ctx.optional_project() {
        Ok(Some(handle)) => {
            let name = if handle.config.project.name.is_empty() {
                handle
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                handle.config.project.name.clone()
            };
            let tasks = handle.config.tasks.len();
            format!(
                "{} {}  {}",
                ui.dim("Project"),
                ui.bold(name),
                ui.dim(format!("{tasks} task{}", if tasks == 1 { "" } else { "s" }))
            )
        }
        Ok(None) => ui.dim("No jaspe.toml in this directory"),
        Err(_) => format!(
            "{} {}",
            ui.warn_text("jaspe.toml has problems"),
            ui.dim("(run `jaspe doctor`)")
        ),
    }
}

fn start_line(app: &App) -> String {
    let ui = &app.ui;
    match app.ctx.optional_project() {
        Ok(Some(_)) => format!("{} {}", ui.dim("Try"), ui.accent("jaspe run")),
        Ok(None) => format!(
            "{} {}",
            ui.dim("Start with"),
            ui.accent("jaspe create my-app --template next")
        ),
        Err(_) => format!("{} {}", ui.dim("Try"), ui.accent("jaspe doctor")),
    }
}

pub fn run(app: &App) -> Result<()> {
    let ui = &app.ui;
    let builtin = builtin_commands();
    let plugin_commands = app.ctx.plugin_registry().commands();

    if ui.is_json() {
        let plugins = plugin_commands.as_ref().map(Vec::as_slice).unwrap_or(&[]);
        return ui.json(&json!({
            "version": env!("CARGO_PKG_VERSION"),
            "commands": builtin
                .iter()
                .map(|row| json!({ "name": row.name, "description": row.about }))
                .collect::<Vec<_>>(),
            "plugin_commands": plugins
                .iter()
                .map(|c| json!({
                    "plugin": c.plugin,
                    "command": c.command,
                    "description": c.description,
                }))
                .collect::<Vec<_>>(),
        }));
    }

    let columns = Term::stdout().size().1 as usize;
    let width = columns.clamp(60, MAX_WIDTH);
    let side = [
        format!(
            "{}  {}",
            ui.accent("JASPE CLI"),
            ui.dim(format!("v{}", env!("CARGO_PKG_VERSION")))
        ),
        ui.dim("Scaffold, run, inspect and extend projects"),
        String::new(),
        context_line(app),
        String::new(),
        start_line(app),
    ];

    let animate = app.ctx.global.cli.animation
        && ui.color()
        && ui.is_interactive()
        && !ui.is_quiet()
        && Term::stdout().is_term();

    ui.blank();
    if animate {
        splash::animate(&side)?;
    } else {
        for line in splash::lines(&side) {
            ui.line(line);
        }
    }
    let pause = || {
        if animate {
            thread::sleep(CASCADE);
        }
    };

    let plugin_rows: Vec<Row> = match &plugin_commands {
        Ok(commands) => commands
            .iter()
            .map(|c| Row {
                name: format!("{} {}", c.plugin, c.command),
                about: c.description.clone(),
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    let sections = grouped(builtin);
    let name_width = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .chain(plugin_rows.iter())
        .map(|row| measure_text_width(&row.name))
        .max()
        .unwrap_or(0);
    let about_width = width.saturating_sub(INDENT.len() * 2 + name_width + 2);

    let print_section = |title: &str, rows: &[Row]| {
        ui.blank();
        ui.line(format!("{INDENT}{}", ui.accent(title.to_uppercase())));
        pause();
        for row in rows {
            let padded = format!("{:<name_width$}", row.name);
            ui.line(format!(
                "{INDENT}{INDENT}{}  {}",
                ui.bold(padded),
                ui.dim(truncate_str(&row.about, about_width, "…"))
            ));
            pause();
        }
    };
    for (title, rows) in &sections {
        print_section(title, rows);
    }
    if !plugin_rows.is_empty() {
        print_section("Plugins", &plugin_rows);
    }
    if let Err(err) = &plugin_commands {
        ui.blank();
        ui.warn(format!("could not read the installed plugins: {err}"));
    }

    ui.blank();
    ui.line(format!(
        "{INDENT}{}",
        ui.dim(
            "jaspe <command> --help for options  ·  -v verbose  ·  -q quiet  ·  --json  ·  -C <dir>"
        )
    ));
    ui.blank();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_belongs_to_a_named_group() {
        let sections = grouped(builtin_commands());
        let titles: Vec<&str> = sections.iter().map(|(title, _)| title.as_str()).collect();
        assert!(
            !titles.contains(&"Other"),
            "ungrouped commands: {sections:?}",
            sections = sections
                .iter()
                .filter(|(t, _)| t == "Other")
                .flat_map(|(_, rows)| rows.iter().map(|r| r.name.clone()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn grouping_keeps_every_command_exactly_once() {
        let all = builtin_commands().len();
        let grouped_total: usize = grouped(builtin_commands())
            .iter()
            .map(|(_, rows)| rows.len())
            .sum();
        assert_eq!(all, grouped_total);
    }
}
