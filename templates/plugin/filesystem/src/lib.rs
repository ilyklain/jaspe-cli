pub mod commands;
pub mod scan;
pub mod sdk;

use std::path::Path;

use sdk::{Failure, Output, Request, Result};

pub const PROJECT_ROOT: &str = "/project";

pub fn handle_in(request: &Request, root: &Path) -> Result<Output> {
    match request.command.as_str() {
        "tree" => commands::tree(request, root),
        "find" => commands::find(request, root),
        "summary" => commands::summary(request, root),
        "report" => commands::report(request, root),
        other => Err(Failure::new("unknown_command", format!("this plugin has no command `{other}`"))),
    }
}

pub fn handle(request: &Request) -> Result<Output> {
    handle_in(request, Path::new(PROJECT_ROOT))
}

pub fn run() {
    sdk::serve(handle);
}
