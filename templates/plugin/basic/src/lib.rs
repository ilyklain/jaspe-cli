pub mod commands;
pub mod sdk;

use sdk::{Failure, Output, Request, Result};

pub fn handle(request: &Request) -> Result<Output> {
    match request.command.as_str() {
        "hello" => commands::hello(request),
        "info" => commands::info(request),
        other => Err(Failure::new("unknown_command", format!("this plugin has no command `{other}`"))),
    }
}

pub fn run() {
    sdk::serve(handle);
}
