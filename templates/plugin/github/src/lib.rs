pub mod commands;
pub mod github;
pub mod sdk;

use sdk::{Failure, HostTransport, Output, Request, Result, Transport};

pub fn handle_with(request: &Request, transport: &dyn Transport) -> Result<Output> {
    match request.command.as_str() {
        "repo" => commands::repo(request, transport),
        "releases" => commands::releases(request, transport),
        "issues" => commands::issues(request, transport),
        other => Err(Failure::new("unknown_command", format!("this plugin has no command `{other}`"))),
    }
}

pub fn handle(request: &Request) -> Result<Output> {
    handle_with(request, &HostTransport)
}

pub fn run() {
    sdk::serve(handle);
}
