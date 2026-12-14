use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use jaspe_config::ProjectHandle;
use jaspe_config::project::DeployTarget;
use jaspe_config::state::{LastDeploy, ProjectState};
use jaspe_runtime::Environment;
use jaspe_runtime::environment::EnvironmentRequest;
use jaspe_runtime::exec::{OutputMode, ProcessSpec, run};
use jaspe_utils::archive::pack_tar_gz;
use jaspe_utils::fs::{
    copy_dir_all, count_files, dir_size, ensure_dir, io_error, normalize_relative,
    remove_dir_if_exists, temp_sibling, unique_suffix,
};
use jaspe_utils::text::suggest;
use jaspe_utils::time::{compact_timestamp, now_unix};

use crate::error::{CoreError, CoreResult};

pub const PROVIDERS: [&str; 3] = ["local", "archive", "command"];

#[derive(Debug, Clone)]
pub struct DeployPlan {
    pub name: String,
    pub target: DeployTarget,
    pub build_first: bool,
    pub source: Option<PathBuf>,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DeployReport {
    pub target: String,
    pub provider: String,
    pub steps: Vec<String>,
    pub files: u64,
    pub bytes: u64,
    pub backup: Option<PathBuf>,
    pub artifact: Option<PathBuf>,
    pub dry_run: bool,
    pub seconds: f64,
}

pub struct ProviderContext<'a> {
    pub handle: &'a ProjectHandle,
    pub name: &'a str,
    pub target: &'a DeployTarget,
    pub source: Option<PathBuf>,
    pub shell: Option<Vec<String>>,
}

pub trait DeployProvider {
    fn name(&self) -> &'static str;
    fn describe(&self, context: &ProviderContext<'_>) -> CoreResult<Vec<String>>;
    fn deploy(&self, context: &ProviderContext<'_>) -> CoreResult<DeployReport>;
}

pub fn provider(name: &str) -> CoreResult<Box<dyn DeployProvider>> {
    match name {
        "local" => Ok(Box::new(LocalProvider)),
        "archive" => Ok(Box::new(ArchiveProvider)),
        "command" => Ok(Box::new(CommandProvider)),
        other => Err(CoreError::Invalid(format!(
            "unknown deploy provider `{other}`; available providers: {}",
            PROVIDERS.join(", ")
        ))),
    }
}

fn fail(context: &ProviderContext<'_>, message: impl Into<String>) -> CoreError {
    CoreError::Deploy {
        target: context.name.to_string(),
        message: message.into(),
    }
}

pub fn select_target<'a>(
    handle: &'a ProjectHandle,
    requested: Option<&str>,
) -> CoreResult<(&'a str, &'a DeployTarget)> {
    let deploy = &handle.config.deploy;
    if deploy.targets.is_empty() {
        return Err(CoreError::NoTargets);
    }
    let name = match requested {
        Some(name) => name.to_string(),
        None => match &deploy.default {
            Some(default) => default.clone(),
            None if deploy.targets.len() == 1 => {
                deploy.targets.keys().next().cloned().unwrap_or_default()
            }
            None => {
                return Err(CoreError::UnknownTarget {
                    name: String::new(),
                    suggestion: None,
                    available: deploy.targets.keys().cloned().collect(),
                });
            }
        },
    };
    match deploy.targets.get_key_value(&name) {
        Some((key, target)) => Ok((key.as_str(), target)),
        None => Err(CoreError::UnknownTarget {
            suggestion: suggest(&name, deploy.targets.keys().map(String::as_str)),
            available: deploy.targets.keys().cloned().collect(),
            name,
        }),
    }
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_outside_ok(root: &Path, text: &str) -> PathBuf {
    let path = Path::new(text);
    if path.is_absolute() {
        lexical(path)
    } else {
        lexical(&root.join(path))
    }
}

fn fill_placeholders(template: &str, handle: &ProjectHandle) -> String {
    template
        .replace("{name}", &handle.config.project.name)
        .replace(
            "{version}",
            handle.config.project.version.as_deref().unwrap_or("0.0.0"),
        )
        .replace("{timestamp}", &compact_timestamp(now_unix()))
}

pub fn plan(handle: &ProjectHandle, requested: Option<&str>) -> CoreResult<DeployPlan> {
    let (name, target) = select_target(handle, requested)?;
    let source = resolve_source(handle, target)?;
    let context = ProviderContext {
        handle,
        name,
        target,
        source: source.clone(),
        shell: None,
    };
    let steps = provider(&target.provider)?.describe(&context)?;
    Ok(DeployPlan {
        name: name.to_string(),
        target: target.clone(),
        build_first: handle.config.deploy.build_first,
        source,
        steps,
    })
}

fn resolve_source(handle: &ProjectHandle, target: &DeployTarget) -> CoreResult<Option<PathBuf>> {
    let relative = target
        .source
        .clone()
        .or_else(|| handle.config.build.output.clone());
    match relative {
        Some(relative) => Ok(Some(handle.resolve(&relative)?)),
        None => Ok(None),
    }
}

pub fn execute(
    handle: &ProjectHandle,
    plan: &DeployPlan,
    shell: Option<Vec<String>>,
    dry_run: bool,
) -> CoreResult<DeployReport> {
    let provider = provider(&plan.target.provider)?;
    let context = ProviderContext {
        handle,
        name: &plan.name,
        target: &plan.target,
        source: plan.source.clone(),
        shell,
    };
    if dry_run {
        return Ok(DeployReport {
            target: plan.name.clone(),
            provider: plan.target.provider.clone(),
            steps: provider.describe(&context)?,
            dry_run: true,
            ..DeployReport::default()
        });
    }
    let started = Instant::now();
    let mut report = provider.deploy(&context)?;
    report.seconds = started.elapsed().as_secs_f64();
    let state_dir = handle.state_dir();
    let mut state = ProjectState::load(&state_dir)?;
    state.last_deploy = Some(LastDeploy {
        target: plan.name.clone(),
        provider: plan.target.provider.clone(),
        at: now_unix(),
    });
    state.save(&state_dir)?;
    Ok(report)
}

fn require_source<'a>(context: &'a ProviderContext<'_>) -> CoreResult<&'a Path> {
    let source = context.source.as_deref().ok_or_else(|| {
        fail(
            context,
            "no source directory: set `source` on the target or `[build] output` in jaspe.toml",
        )
    })?;
    if !source.is_dir() {
        return Err(fail(
            context,
            format!(
                "source `{}` is not a directory; run `jaspe build` first",
                jaspe_utils::fs::display_relative(source, &context.handle.root)
            ),
        ));
    }
    Ok(source)
}

struct LocalProvider;

impl LocalProvider {
    fn destination(&self, context: &ProviderContext<'_>) -> CoreResult<PathBuf> {
        let text = context.target.destination.as_deref().ok_or_else(|| {
            fail(
                context,
                "the `local` provider needs a `destination` directory",
            )
        })?;
        let destination = resolve_outside_ok(
            &context.handle.root,
            &fill_placeholders(text, context.handle),
        );
        let root = lexical(&context.handle.root);
        if destination == root || root.starts_with(&destination) {
            return Err(fail(
                context,
                "the destination must not be the project directory or one of its parents",
            ));
        }
        if let Some(source) = &context.source {
            let source = lexical(source);
            if destination == source
                || destination.starts_with(&source)
                || source.starts_with(&destination)
            {
                return Err(fail(
                    context,
                    "the destination and the source directory must not contain each other",
                ));
            }
        }
        Ok(destination)
    }

    fn backups_dir(destination: &Path) -> PathBuf {
        let name = destination
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "deploy".to_string());
        destination.with_file_name(format!("{name}.jaspe-backups"))
    }
}

impl DeployProvider for LocalProvider {
    fn name(&self) -> &'static str {
        "local"
    }

    fn describe(&self, context: &ProviderContext<'_>) -> CoreResult<Vec<String>> {
        let destination = self.destination(context)?;
        let source = context
            .source
            .as_deref()
            .map(|s| jaspe_utils::fs::display_relative(s, &context.handle.root))
            .unwrap_or_else(|| "(no source)".to_string());
        let mut steps = vec![format!("copy `{source}` to `{}`", destination.display())];
        if destination.exists() && context.target.keep_backups > 0 {
            steps.push(format!(
                "keep the previous release in `{}` (newest {} kept)",
                Self::backups_dir(&destination).display(),
                context.target.keep_backups
            ));
        } else if destination.exists() {
            steps.push("replace the existing destination".to_string());
        }
        Ok(steps)
    }

    fn deploy(&self, context: &ProviderContext<'_>) -> CoreResult<DeployReport> {
        let source = require_source(context)?;
        let destination = self.destination(context)?;
        if let Some(parent) = destination.parent() {
            ensure_dir(parent)?;
        }
        let staging = temp_sibling(&destination, "deploy");
        let copied = copy_dir_all(source, &staging)?;
        let bytes = dir_size(&staging)?;

        let mut backup = None;
        if destination.exists() {
            if context.target.keep_backups > 0 {
                let backups = Self::backups_dir(&destination);
                ensure_dir(&backups)?;
                let slot = backups.join(format!(
                    "{}-{}",
                    compact_timestamp(now_unix()),
                    unique_suffix()
                ));
                fs::rename(&destination, &slot).map_err(|err| {
                    let _ = remove_dir_if_exists(&staging);
                    fail(
                        context,
                        format!("could not move the current release aside: {err}"),
                    )
                })?;
                backup = Some(slot);
            } else {
                remove_dir_if_exists(&destination)?;
            }
        }
        if let Err(err) = fs::rename(&staging, &destination) {
            if let Some(slot) = &backup {
                let _ = fs::rename(slot, &destination);
            }
            let _ = remove_dir_if_exists(&staging);
            return Err(fail(
                context,
                format!("could not activate the new release: {err}"),
            ));
        }
        if context.target.keep_backups > 0 {
            prune_backups(
                &Self::backups_dir(&destination),
                context.target.keep_backups as usize,
            )?;
        }
        Ok(DeployReport {
            target: context.name.to_string(),
            provider: "local".to_string(),
            steps: vec![format!(
                "copied {copied} files to `{}`",
                destination.display()
            )],
            files: copied,
            bytes,
            backup,
            artifact: Some(destination),
            ..DeployReport::default()
        })
    }
}

fn prune_backups(dir: &Path, keep: usize) -> CoreResult<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut slots: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(io_error("read directory", dir))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    slots.sort();
    while slots.len() > keep {
        let oldest = slots.remove(0);
        remove_dir_if_exists(&oldest)?;
    }
    Ok(())
}

struct ArchiveProvider;

impl ArchiveProvider {
    fn destination(&self, context: &ProviderContext<'_>) -> CoreResult<PathBuf> {
        let text = context
            .target
            .destination
            .clone()
            .unwrap_or_else(|| "dist/{name}-{timestamp}.tar.gz".to_string());
        let filled = fill_placeholders(&text, context.handle);
        if !(filled.ends_with(".tar.gz") || filled.ends_with(".tgz")) {
            return Err(fail(
                context,
                "the `archive` destination must end with .tar.gz or .tgz",
            ));
        }
        let destination = resolve_outside_ok(&context.handle.root, &filled);
        if let Some(source) = &context.source
            && destination.starts_with(lexical(source))
        {
            return Err(fail(
                context,
                "the archive must not be written inside the directory being archived",
            ));
        }
        Ok(destination)
    }
}

impl DeployProvider for ArchiveProvider {
    fn name(&self) -> &'static str {
        "archive"
    }

    fn describe(&self, context: &ProviderContext<'_>) -> CoreResult<Vec<String>> {
        let destination = self.destination(context)?;
        Ok(vec![format!(
            "pack the build output into `{}`",
            destination.display()
        )])
    }

    fn deploy(&self, context: &ProviderContext<'_>) -> CoreResult<DeployReport> {
        let source = require_source(context)?;
        let destination = self.destination(context)?;
        if let Some(parent) = destination.parent() {
            ensure_dir(parent)?;
        }
        let temp = temp_sibling(&destination, "pack");
        let size = pack_tar_gz(source, &temp, None).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;
        fs::rename(&temp, &destination).map_err(|err| {
            let _ = fs::remove_file(&temp);
            fail(
                context,
                format!("could not write `{}`: {err}", destination.display()),
            )
        })?;
        Ok(DeployReport {
            target: context.name.to_string(),
            provider: "archive".to_string(),
            steps: vec![format!("wrote `{}`", destination.display())],
            files: count_files(source)?,
            bytes: size,
            artifact: Some(destination),
            ..DeployReport::default()
        })
    }
}

struct CommandProvider;

impl CommandProvider {
    fn command<'a>(&self, context: &'a ProviderContext<'_>) -> CoreResult<&'a str> {
        context
            .target
            .command
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .ok_or_else(|| fail(context, "the `command` provider needs a `command`"))
    }

    fn cwd(&self, context: &ProviderContext<'_>) -> CoreResult<PathBuf> {
        match &context.target.cwd {
            Some(cwd) => {
                let relative = normalize_relative(cwd).map_err(|_| {
                    fail(context, format!("cwd `{cwd}` must stay inside the project"))
                })?;
                Ok(context.handle.root.join(relative))
            }
            None => Ok(context.handle.root.clone()),
        }
    }
}

impl DeployProvider for CommandProvider {
    fn name(&self) -> &'static str {
        "command"
    }

    fn describe(&self, context: &ProviderContext<'_>) -> CoreResult<Vec<String>> {
        let command = self.command(context)?;
        self.cwd(context)?;
        Ok(vec![format!("run `{command}`")])
    }

    fn deploy(&self, context: &ProviderContext<'_>) -> CoreResult<DeployReport> {
        let command = self.command(context)?.to_string();
        let cwd = self.cwd(context)?;
        if !cwd.is_dir() {
            return Err(fail(
                context,
                format!("working directory `{}` does not exist", cwd.display()),
            ));
        }
        let state = ProjectState::load(&context.handle.state_dir())?;
        let overrides = BTreeMap::new();
        let environment = Environment::build(EnvironmentRequest {
            root: &context.handle.root,
            config: &context.handle.config,
            profile: None,
            active_profile: state.active_env.as_deref(),
            task: Some((context.name, &context.target.env)),
            overrides: &overrides,
            inherited: Environment::system(),
        })?;
        environment.ensure_required(&context.handle.config.env.required)?;
        let mut vars = environment.overlay().clone();
        vars.insert("JASPE_DEPLOY_TARGET".to_string(), context.name.to_string());
        vars.insert(
            "JASPE_PROJECT_ROOT".to_string(),
            context.handle.root.display().to_string(),
        );
        vars.insert(
            "JASPE_PROJECT_NAME".to_string(),
            context.handle.config.project.name.clone(),
        );
        if let Some(source) = &context.source {
            vars.insert(
                "JASPE_DEPLOY_SOURCE".to_string(),
                source.display().to_string(),
            );
        }
        let outcome = run(&ProcessSpec {
            script: command.clone(),
            shell: context.shell.clone(),
            cwd,
            env: vars,
            output: OutputMode::Inherit,
            timeout: None,
        })?;
        if !outcome.success {
            return Err(fail(
                context,
                format!("`{command}` failed with {}", outcome.describe()),
            ));
        }
        Ok(DeployReport {
            target: context.name.to_string(),
            provider: "command".to_string(),
            steps: vec![format!("ran `{command}`")],
            ..DeployReport::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_config::project::PROJECT_FILE;

    fn project(toml: &str) -> (tempfile::TempDir, ProjectHandle) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join("dist")).unwrap();
        fs::write(root.join("dist/index.html"), "<h1>v1</h1>").unwrap();
        fs::write(root.join(PROJECT_FILE), toml).unwrap();
        let handle = ProjectHandle::load(&root).unwrap();
        (dir, handle)
    }

    fn local_config(extra: &str) -> String {
        format!(
            "[project]\nname = \"app\"\nversion = \"1.2.0\"\n[build]\noutput = \"dist\"\n[deploy.targets.prod]\nprovider = \"local\"\ndestination = \"../site\"\n{extra}"
        )
    }

    #[test]
    fn target_selection_and_errors() {
        let (_d, handle) = project(&local_config(""));
        assert_eq!(select_target(&handle, None).unwrap().0, "prod");
        assert!(matches!(
            select_target(&handle, Some("prd")),
            Err(CoreError::UnknownTarget { suggestion: Some(s), .. }) if s == "prod"
        ));
        let (_d, empty) = project("[project]\nname = \"app\"\n");
        assert!(matches!(
            select_target(&empty, None),
            Err(CoreError::NoTargets)
        ));
    }

    #[test]
    fn local_deploy_keeps_and_prunes_backups() {
        let (dir, handle) = project(&local_config("keep_backups = 2\n"));
        let site = dir.path().join("site");
        for version in ["v1", "v2", "v3", "v4"] {
            fs::write(
                handle.root.join("dist/index.html"),
                format!("<h1>{version}</h1>"),
            )
            .unwrap();
            let plan = plan(&handle, None).unwrap();
            let report = execute(&handle, &plan, None, false).unwrap();
            assert_eq!(report.files, 1);
            assert_eq!(
                fs::read_to_string(site.join("index.html")).unwrap(),
                format!("<h1>{version}</h1>")
            );
        }
        let backups: Vec<_> = fs::read_dir(dir.path().join("site.jaspe-backups"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(backups.len(), 2);
        let state = ProjectState::load(&handle.state_dir()).unwrap();
        assert_eq!(state.last_deploy.unwrap().target, "prod");
    }

    #[test]
    fn dry_run_changes_nothing() {
        let (dir, handle) = project(&local_config(""));
        let plan = plan(&handle, None).unwrap();
        let report = execute(&handle, &plan, None, true).unwrap();
        assert!(report.dry_run);
        assert!(!report.steps.is_empty());
        assert!(!dir.path().join("site").exists());
        assert!(
            ProjectState::load(&handle.state_dir())
                .unwrap()
                .last_deploy
                .is_none()
        );
    }

    #[test]
    fn unsafe_destinations_are_refused() {
        for destination in [".", "dist/out", "..", "dist"] {
            let toml = format!(
                "[project]\nname = \"app\"\n[build]\noutput = \"dist\"\n[deploy.targets.t]\nprovider = \"local\"\ndestination = \"{destination}\"\n"
            );
            let (_d, handle) = project(&toml);
            assert!(plan(&handle, None).is_err(), "{destination}");
        }
    }

    #[test]
    fn archive_provider_packs_the_output() {
        let toml = "[project]\nname = \"app\"\nversion = \"2.0.0\"\n[build]\noutput = \"dist\"\n[deploy.targets.ship]\nprovider = \"archive\"\ndestination = \"releases/{name}-{version}.tar.gz\"\n";
        let (_d, handle) = project(toml);
        let plan = plan(&handle, None).unwrap();
        let report = execute(&handle, &plan, None, false).unwrap();
        let artifact = report.artifact.unwrap();
        assert!(artifact.ends_with("app-2.0.0.tar.gz"));
        let out = tempfile::tempdir().unwrap();
        jaspe_utils::archive::extract_tar_gz(&artifact, out.path(), 0).unwrap();
        assert!(out.path().join("index.html").is_file());
    }

    #[test]
    fn archive_cannot_be_written_into_its_source() {
        let toml = "[project]\nname = \"app\"\n[build]\noutput = \"dist\"\n[deploy.targets.ship]\nprovider = \"archive\"\ndestination = \"dist/x.tar.gz\"\n";
        let (_d, handle) = project(toml);
        assert!(plan(&handle, None).is_err());
    }

    #[test]
    fn command_provider_runs_with_context_and_reports_failure() {
        let toml = "[project]\nname = \"app\"\n[deploy.targets.run]\nprovider = \"command\"\ncommand = \"echo deployed > marker.txt\"\n";
        let (_d, handle) = project(toml);
        let plan = plan(&handle, None).unwrap();
        execute(&handle, &plan, None, false).unwrap();
        assert!(handle.root.join("marker.txt").is_file());

        let failing = "[project]\nname = \"app\"\n[deploy.targets.run]\nprovider = \"command\"\ncommand = \"exit 3\"\n";
        let (_d, handle) = project(failing);
        let plan = super::plan(&handle, None).unwrap();
        assert!(matches!(
            execute(&handle, &plan, None, false),
            Err(CoreError::Deploy { .. })
        ));
    }

    #[test]
    fn unknown_provider_lists_the_available_ones() {
        let toml = "[project]\nname = \"app\"\n[deploy.targets.x]\nprovider = \"ftp\"\n";
        let (_d, handle) = project(toml);
        let err = plan(&handle, None).unwrap_err();
        assert!(err.to_string().contains("local, archive, command"));
    }
}
