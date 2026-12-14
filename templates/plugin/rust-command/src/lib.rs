pub mod commands;
pub mod sdk;

use sdk::{Failure, Output, Request, Result};

pub fn handle(request: &Request) -> Result<Output> {
    match request.command.as_str() {
        "case" => commands::case::run(request),
        "slug" => commands::slug::run(request),
        "stats" => commands::stats::run(request),
        other => Err(Failure::new("unknown_command", format!("this plugin has no command `{other}`"))),
    }
}

pub fn run() {
    sdk::serve(handle);
}
