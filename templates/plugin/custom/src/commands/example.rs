use serde_json::json;

use crate::sdk::{Output, Request, Result};

pub fn run(request: &Request) -> Result<Output> {
    let project = request.project.as_ref().and_then(|p| p.name.clone());
    Ok(Output::new()
        .message(format!("{} {} ran", request.plugin, request.command))
        .key_values(
            Some("Received"),
            &[
                ("Arguments", request.args.join(" ")),
                ("Project", project.clone().unwrap_or_else(|| "none".to_string())),
                ("Jaspe", request.jaspe_version.clone()),
            ],
        )
        .data(json!({ "args": request.args, "project": project, "config": request.config })))
}
