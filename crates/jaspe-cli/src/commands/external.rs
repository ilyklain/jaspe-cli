use std::ffi::OsString;

use anyhow::Result;
use jaspe_core::CoreError;
use jaspe_utils::error::UsageError;

use crate::app::App;
use crate::commands::plugin::invoke;

fn to_strings(args: Vec<OsString>) -> Result<Vec<String>> {
    args.into_iter()
        .map(|arg| {
            arg.into_string().map_err(|bad| {
                UsageError::new(format!("argument {bad:?} is not valid Unicode")).into()
            })
        })
        .collect()
}

pub fn run(app: &App, args: Vec<OsString>) -> Result<()> {
    let mut words = to_strings(args)?;
    if words.is_empty() {
        return Err(UsageError::new("no command was given").into());
    }
    let first = words.remove(0);
    let registry = app.ctx.plugin_registry();

    let plugin_installed = registry.get(&first).is_ok();
    if plugin_installed {
        let Some(command) = words.first().cloned() else {
            return Err(UsageError::new(format!("`jaspe {first}` needs a command"))
                .with_hint(format!(
                    "see `jaspe plugin info {first}` for the commands it provides"
                ))
                .into());
        };
        words.remove(0);
        return invoke(app, &first, &command, words);
    }

    match registry.find_command(&first) {
        Ok(found) => invoke(app, &found.plugin, &found.command, words),
        Err(jaspe_plugin::PluginError::CommandNotFound { suggestion, .. }) => {
            let mut error = UsageError::new(format!(
                "`{first}` is not a jaspe command or a plugin command"
            ));
            if let Some(suggestion) = suggestion.or_else(|| builtin_suggestion(&first)) {
                error = error.with_hint(format!("did you mean `{suggestion}`?"));
            } else {
                error = error.with_hint("run `jaspe --help` to see the available commands");
            }
            Err(error.into())
        }
        Err(other) => Err(CoreError::from(other).into()),
    }
}

fn builtin_suggestion(word: &str) -> Option<String> {
    const COMMANDS: [&str; 17] = [
        "init",
        "create",
        "dev",
        "build",
        "clean",
        "doctor",
        "env",
        "update",
        "git",
        "deploy",
        "run",
        "inspect",
        "template",
        "workspace",
        "cache",
        "plugin",
        "config",
    ];
    jaspe_utils::text::suggest(word, COMMANDS)
}
