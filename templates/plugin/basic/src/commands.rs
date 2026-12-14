use serde_json::json;

use crate::sdk::{Output, Request, Result};

pub fn hello(request: &Request) -> Result<Output> {
    let args = request.args();
    let greeting = request.config_str("greeting").unwrap_or("Hello");
    let fallback = request
        .project
        .as_ref()
        .and_then(|project| project.name.as_deref())
        .unwrap_or("world");
    let name = args.get(0).unwrap_or(fallback);
    let mut line = format!("{greeting}, {name}!");
    if args.flag("shout") {
        line = line.to_uppercase();
    }
    Ok(Output::new().success(line.clone()).data(json!({ "greeting": line })))
}

pub fn info(request: &Request) -> Result<Output> {
    let project = request.project.as_ref();
    let project_name = project
        .and_then(|p| p.name.clone())
        .unwrap_or_else(|| "none".to_string());
    let rows = [
        ("Plugin", request.plugin.clone()),
        ("Command", request.command.clone()),
        ("Jaspe", request.jaspe_version.clone()),
        ("Protocol", request.protocol.to_string()),
        ("Project", project_name.clone()),
        ("Interactive", request.interactive.to_string()),
        ("Arguments", request.args.join(" ")),
    ];
    Ok(Output::new()
        .key_values(Some("Plugin context"), &rows)
        .data(json!({
            "plugin": request.plugin,
            "project": project_name,
            "config": request.config,
        })))
}
