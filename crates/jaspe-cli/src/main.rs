mod app;
mod cli;
mod commands;
mod splash;
mod ui;

use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use jaspe_core::lifecycle::Lifecycle;
use jaspe_core::{Context, classify};
use tracing_subscriber::EnvFilter;

use crate::app::{App, SilentExit};
use crate::cli::{Cli, Command};
use crate::ui::{Ui, UiOptions, detect_color, detect_interactive};

fn init_tracing(verbose: u8, quiet: bool) {
    let default = match (quiet, verbose) {
        (true, _) => "error",
        (_, 0) => "warn",
        (_, 1) => "info",
        _ => "debug",
    };
    let filter = EnvFilter::try_from_env("JASPE_LOG").unwrap_or_else(|_| EnvFilter::new(default));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .try_init();
}

fn working_directory(cli: &Cli) -> Result<std::path::PathBuf> {
    let base = std::env::current_dir()?;
    Ok(match &cli.directory {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => base.join(dir),
        None => base,
    })
}

fn dispatch(app: &App, command: Command) -> Result<()> {
    use commands::*;
    match command {
        Command::Init(args) => init::run(app, args),
        Command::Create(args) => create::run(app, args),
        Command::Dev(args) => lifecycle::run(app, Lifecycle::Dev, args),
        Command::Build(args) => lifecycle::run(app, Lifecycle::Build, args),
        Command::Clean(args) => clean::run(app, args),
        Command::Doctor(args) => doctor::run(app, args),
        Command::Env(command) => env::run(app, command),
        Command::Update(args) => update::run(app, args),
        Command::Git(command) => git::run(app, command),
        Command::Deploy(args) => deploy::run(app, args),
        Command::Run(args) => tasks::run(app, args),
        Command::Inspect(args) => inspect::run(app, args),
        Command::Template(command) => template::run(app, command),
        Command::Workspace(command) => workspace::run(app, command),
        Command::Cache(command) => cache::run(app, command),
        Command::Plugin(command) => plugin::run(app, command),
        Command::Config(command) => config::run(app, command),
        Command::Completions(args) => completions::run(args),
        Command::External(args) => external::run(app, args),
    }
}

fn report(ui: &Ui, error: &anyhow::Error) -> u8 {
    if let Some(SilentExit(code)) = error.downcast_ref::<SilentExit>() {
        return u8::try_from(*code).unwrap_or(1);
    }
    let classified = classify(error);
    if classified.exit_code != 130 {
        ui.error(format!("{error}"));
        if ui.verbosity() > 0 {
            for cause in error.chain().skip(1) {
                ui.note(format!("caused by: {cause}"));
            }
        }
        if let Some(hint) = &classified.hint {
            ui.hint(hint);
        }
    } else {
        ui.note("cancelled");
    }
    u8::try_from(classified.exit_code).unwrap_or(1)
}

fn run() -> u8 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            return u8::try_from(err.exit_code())
                .map(|c| if c == 1 { 2 } else { c })
                .unwrap_or(2);
        }
    };
    init_tracing(cli.verbose, cli.quiet);

    let cwd = match working_directory(&cli) {
        Ok(cwd) => cwd,
        Err(err) => {
            eprintln!("error: cannot determine the working directory: {err}");
            return 1;
        }
    };
    let bootstrap_ui = |color: bool| {
        Ui::new(UiOptions {
            quiet: cli.quiet,
            verbose: cli.verbose,
            json: cli.json,
            interactive: false,
            color,
        })
    };

    let ctx = match Context::open(cwd) {
        Ok(ctx) => ctx,
        Err(err) => {
            return report(
                &bootstrap_ui(detect_color(cli.no_color, Default::default())),
                &err.into(),
            );
        }
    };
    if let Ok(exe) = std::env::current_exe() {
        jaspe_core::update::cleanup_leftovers(&exe);
    }

    let ui = Ui::new(UiOptions {
        quiet: cli.quiet,
        verbose: cli.verbose,
        json: cli.json,
        interactive: detect_interactive(cli.no_interactive || cli.json),
        color: detect_color(cli.no_color, ctx.global.cli.color),
    });
    let app = App { ctx, ui };
    let outcome = match cli.command {
        Some(command) => dispatch(&app, command),
        None => commands::home::run(&app),
    };
    match outcome {
        Ok(()) => 0,
        Err(error) => report(&app.ui, &error),
    }
}

fn main() -> ExitCode {
    let code = std::panic::catch_unwind(run).unwrap_or_else(|_| {
        eprintln!("error: jaspe hit an internal error; please report it with the command you ran");
        101
    });
    ExitCode::from(code)
}
