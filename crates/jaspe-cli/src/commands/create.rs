use anyhow::Result;
use dialoguer::Select;
use jaspe_core::create::{CreateRequest, create, run_hook};
use jaspe_core::gitops::Git;
use jaspe_template::TemplateKind;
use jaspe_utils::error::UsageError;
use serde_json::json;

use crate::app::{App, parse_pairs};
use crate::cli::{CreateArgs, CreateKind, CreatePluginArgs, ScaffoldArgs};
use crate::ui::TerminalPrompter;

const DEFAULT_PLUGIN_TEMPLATE: &str = "basic";

pub fn run(app: &App, args: CreateArgs) -> Result<()> {
    match args.kind {
        Some(CreateKind::Plugin(CreatePluginArgs { name, scaffold })) => {
            scaffold_project(app, TemplateKind::Plugin, &name, scaffold)
        }
        None => {
            let Some(name) = args.name else {
                return Err(UsageError::new("a project name is required")
                    .with_hint("usage: jaspe create <name> --template <template>")
                    .into());
            };
            scaffold_project(app, TemplateKind::Project, &name, args.scaffold)
        }
    }
}

fn choose_template(app: &App, kind: &TemplateKind, requested: Option<String>) -> Result<String> {
    if let Some(template) = requested {
        return Ok(template);
    }
    if *kind == TemplateKind::Plugin {
        return Ok(DEFAULT_PLUGIN_TEMPLATE.to_string());
    }
    let entries = app
        .ctx
        .template_registry()
        .list()
        .map_err(jaspe_core::CoreError::from)?;
    let names: Vec<String> = entries
        .iter()
        .filter(|e| e.kind() == kind)
        .map(|e| {
            format!(
                "{}  {}",
                e.name(),
                app.ui.dim(&e.manifest.template.description)
            )
        })
        .collect();
    let plain: Vec<String> = entries
        .iter()
        .filter(|e| e.kind() == kind)
        .map(|e| e.name().to_string())
        .collect();
    if !app.ui.is_interactive() || plain.is_empty() {
        return Err(UsageError::new("no template was chosen")
            .with_hint(format!(
                "pass --template <name>; available: {}",
                if plain.is_empty() {
                    "none".to_string()
                } else {
                    plain.join(", ")
                }
            ))
            .into());
    }
    let index = Select::with_theme(&app.ui.theme())
        .with_prompt("Template")
        .items(&names)
        .default(0)
        .interact()
        .map_err(|_| jaspe_utils::error::Cancelled)?;
    Ok(plain[index].clone())
}

fn scaffold_project(app: &App, kind: TemplateKind, name: &str, args: ScaffoldArgs) -> Result<()> {
    let ui = &app.ui;
    let template = choose_template(app, &kind, args.template.clone())?;
    let parent = args
        .dir
        .as_deref()
        .map(|p| app.absolute(p))
        .unwrap_or_else(|| app.cwd().to_path_buf());
    let target = parent.join(name);
    let provided = parse_pairs(&args.vars, "variable")?;

    let mut prompter = TerminalPrompter::new(ui);
    let report = create(
        &app.ctx,
        CreateRequest {
            kind: kind.clone(),
            template: template.clone(),
            name: name.to_string(),
            target: target.clone(),
            provided,
            description: args.description.clone(),
            force: args.force,
            dry_run: args.dry_run,
            prompter: if ui.is_interactive() && !ui.is_json() {
                Some(&mut prompter)
            } else {
                None
            },
        },
    )?;

    let files: Vec<String> = report
        .generated
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    if ui.is_json() {
        return ui.json(&json!({
            "name": name,
            "template": template,
            "kind": kind.label(),
            "path": target,
            "dry_run": args.dry_run,
            "files": files,
            "hooks": report.generated.hooks,
        }));
    }

    ui.header(if kind == TemplateKind::Plugin {
        "Create Plugin"
    } else {
        "Create Project"
    });
    ui.kv(&[
        ("Name", ui.bold(name)),
        (
            "Template",
            format!(
                "{} {}",
                template,
                ui.dim(format!("v{}", report.template.template.version))
            ),
        ),
        ("Location", target.display().to_string()),
        ("Files", files.len().to_string()),
    ]);
    ui.blank();

    if args.dry_run {
        ui.line(ui.dim("Files that would be created:"));
        for file in &files {
            ui.line(format!("  {file}"));
        }
        return Ok(());
    }

    ui.ok(format!(
        "Created {} files in {}",
        files.len(),
        jaspe_utils::fs::display_relative(&target, app.cwd())
    ));

    if args.git {
        let git = Git::new(&target);
        let ignore = "target/\nnode_modules/\n.env\n.jaspe/\ndist/\n";
        match git.init("main", Some(ignore)) {
            Ok(_) => ui.ok("Initialised a git repository"),
            Err(err) => ui.warn(format!("could not initialise git: {err}")),
        }
    }

    let hooks = report.generated.hooks.clone();
    let mut hooks_pending = Vec::new();
    if !hooks.is_empty() {
        let run_them = if args.no_hooks {
            false
        } else if args.run_hooks {
            true
        } else if ui.is_interactive() {
            ui.line(ui.dim("The template wants to run these commands:"));
            for hook in &hooks {
                ui.line(format!("  $ {hook}"));
            }
            ui.confirm("Run them now?", true, false)?
        } else {
            false
        };
        if run_them {
            for hook in &hooks {
                ui.step(format!("$ {hook}"));
                match run_hook(&target, hook, app.shell()) {
                    Ok(outcome) if outcome.success => {}
                    Ok(outcome) => {
                        ui.warn(format!(
                            "`{hook}` failed ({}); run it manually inside the project",
                            outcome.describe()
                        ));
                        hooks_pending.push(hook.clone());
                    }
                    Err(err) => {
                        ui.warn(format!("`{hook}` could not run: {err}"));
                        hooks_pending.push(hook.clone());
                    }
                }
            }
        } else {
            hooks_pending = hooks;
        }
    }

    ui.blank();
    ui.section("Next steps");
    let relative = jaspe_utils::fs::display_relative(&target, app.cwd());
    ui.line(format!("  cd {relative}"));
    for hook in &hooks_pending {
        ui.line(format!("  {hook}"));
    }
    if kind == TemplateKind::Plugin {
        ui.line("  jaspe plugin install .");
        ui.line(format!("  jaspe plugin info {name}"));
    } else {
        ui.line("  jaspe dev");
    }
    Ok(())
}
