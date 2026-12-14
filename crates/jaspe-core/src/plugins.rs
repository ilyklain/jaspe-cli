use jaspe_config::ProjectHandle;
use jaspe_plugin::{ProjectInput, RunContext};

use crate::context::{Context, jaspe_version};
use crate::error::{CoreError, CoreResult};

pub fn project_input(handle: &ProjectHandle, plugin: &str) -> CoreResult<ProjectInput> {
    let full = toml::Table::try_from(&handle.config).map_err(|err| {
        CoreError::Invalid(format!(
            "the project configuration could not be exposed: {err}"
        ))
    })?;
    Ok(ProjectInput {
        root: handle.root.clone(),
        name: Some(handle.config.project.name.clone()).filter(|n| !n.is_empty()),
        plugin_config: handle.config.plugin_settings(plugin),
        full_config: Some(full),
    })
}

pub fn run_context(
    ctx: &Context,
    plugin: &str,
    interactive: bool,
    color: bool,
) -> CoreResult<RunContext> {
    let project = match ctx.optional_project()? {
        Some(handle) => Some(project_input(&handle, plugin)?),
        None => None,
    };
    Ok(RunContext {
        host_version: jaspe_version(),
        project,
        interactive,
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::project::PROJECT_FILE;

    #[test]
    fn plugin_tables_and_full_config_are_exposed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(PROJECT_FILE),
            "[project]\nname = \"demo\"\n[plugins.hello]\ngreeting = \"Hi\"\n",
        )
        .unwrap();
        let handle = ProjectHandle::load(dir.path()).unwrap();
        let input = project_input(&handle, "hello").unwrap();
        assert_eq!(input.name.as_deref(), Some("demo"));
        assert_eq!(input.plugin_config["greeting"].as_str(), Some("Hi"));
        assert!(input.full_config.unwrap().contains_key("project"));
        assert!(
            project_input(&handle, "other")
                .unwrap()
                .plugin_config
                .is_empty()
        );
    }
}
