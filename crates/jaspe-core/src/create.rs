use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use jaspe_runtime::exec::{OutputMode, ProcessOutcome, ProcessSpec, run};
use jaspe_template::render::Values;
use jaspe_template::vars::{ResolveOptions, builtin_values, resolve_variables};
use jaspe_template::{
    GenerateOptions, GenerateReport, Prompter, TemplateKind, TemplateManifest, generate,
};
use jaspe_utils::validate::{validate_identifier, validate_project_name};

use crate::context::{Context, jaspe_version};
use crate::error::{CoreError, CoreResult};

pub struct CreateRequest<'a> {
    pub kind: TemplateKind,
    pub template: String,
    pub name: String,
    pub target: PathBuf,
    pub provided: BTreeMap<String, String>,
    pub description: Option<String>,
    pub force: bool,
    pub dry_run: bool,
    pub prompter: Option<&'a mut dyn Prompter>,
}

#[derive(Debug, Clone)]
pub struct CreateReport {
    pub template: TemplateManifest,
    pub generated: GenerateReport,
    pub values: Values,
}

pub fn validate_name(kind: &TemplateKind, name: &str) -> CoreResult<()> {
    let outcome = match kind {
        TemplateKind::Project => validate_project_name(name),
        TemplateKind::Plugin => validate_identifier("plugin", name),
    };
    outcome.map_err(CoreError::Invalid)
}

pub fn create(ctx: &Context, request: CreateRequest<'_>) -> CoreResult<CreateReport> {
    validate_name(&request.kind, &request.name)?;
    let registry = ctx.template_registry();
    let entry = registry.find(&request.template, Some(&request.kind))?;
    let resolved = registry.resolve_dir(&entry)?;
    entry
        .manifest
        .check_compatible(&jaspe_version().to_string())?;

    let description = request
        .description
        .clone()
        .unwrap_or_else(|| format!("A {} created with Jaspe CLI", request.kind.label()));
    let builtin = builtin_values(
        &request.name,
        &ctx.user_name(),
        &ctx.user_email(),
        &description,
        &jaspe_version().to_string(),
    );
    let values = resolve_variables(
        &entry.manifest,
        ResolveOptions {
            provided: request.provided.clone(),
            builtin,
            prompter: request.prompter,
        },
    )?;
    let generated = generate(
        &resolved.path,
        &entry.manifest,
        &values,
        &request.target,
        &GenerateOptions {
            force: request.force,
            dry_run: request.dry_run,
        },
    )?;
    Ok(CreateReport {
        template: entry.manifest.clone(),
        generated,
        values,
    })
}

pub fn run_hook(
    cwd: &Path,
    script: &str,
    shell: Option<Vec<String>>,
) -> CoreResult<ProcessOutcome> {
    Ok(run(&ProcessSpec {
        script: script.to_string(),
        shell,
        cwd: cwd.to_path_buf(),
        env: BTreeMap::new(),
        output: OutputMode::Inherit,
        timeout: None,
    })?)
}
