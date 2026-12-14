use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;

const AFTER_HELP: &str = "Run `jaspe <command> --help` for details on a command.\nDocumentation: https://github.com/jaspe-cli/jaspe/tree/main/docs";

#[derive(Debug, Parser)]
#[command(
    name = "jaspe",
    version,
    about = "A developer toolkit for scaffolding, running, inspecting and extending projects",
    after_help = AFTER_HELP,
    allow_external_subcommands = true,
    propagate_version = true
)]
pub struct Cli {
    #[arg(short, long, global = true, action = clap::ArgAction::Count, help = "Show more detail (repeat for debug output)")]
    pub verbose: u8,
    #[arg(
        short,
        long,
        global = true,
        conflicts_with = "verbose",
        help = "Only print results and errors"
    )]
    pub quiet: bool,
    #[arg(long, global = true, env = "JASPE_NO_INTERACTIVE", value_parser = clap::builder::FalseyValueParser::new(), help = "Never prompt; fail instead of asking")]
    pub no_interactive: bool,
    #[arg(long, global = true, help = "Disable colors (also honours NO_COLOR)")]
    pub no_color: bool,
    #[arg(
        long,
        global = true,
        help = "Print machine-readable JSON where supported"
    )]
    pub json: bool,
    #[arg(
        short = 'C',
        long = "directory",
        global = true,
        value_name = "DIR",
        help = "Run as if started in DIR"
    )]
    pub directory: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(about = "Add a jaspe.toml to an existing project")]
    Init(InitArgs),
    #[command(about = "Create a project (or a plugin) from a template")]
    Create(CreateArgs),
    #[command(about = "Start the development workflow")]
    Dev(RunLifecycleArgs),
    #[command(about = "Build the project")]
    Build(RunLifecycleArgs),
    #[command(about = "Remove build artifacts and, optionally, dependencies")]
    Clean(CleanArgs),
    #[command(about = "Check the toolchain, configuration, plugins and cache")]
    Doctor(DoctorArgs),
    #[command(subcommand, about = "Manage environment variables and profiles")]
    Env(EnvCommand),
    #[command(about = "Update Jaspe CLI itself")]
    Update(UpdateArgs),
    #[command(subcommand, about = "Git helpers for the current project")]
    Git(GitCommand),
    #[command(about = "Deploy the build output to a configured target")]
    Deploy(DeployArgs),
    #[command(about = "Run a task from jaspe.toml (lists tasks when omitted)")]
    Run(RunTaskArgs),
    #[command(about = "Inspect frameworks, tools, issues and recommendations")]
    Inspect(InspectArgs),
    #[command(subcommand, about = "Browse, install and validate templates")]
    Template(TemplateCommand),
    #[command(subcommand, about = "Group projects into workspaces")]
    Workspace(WorkspaceCommand),
    #[command(
        subcommand,
        about = "Inspect and maintain the download and template cache"
    )]
    Cache(CacheCommand),
    #[command(subcommand, about = "Install, run and manage plugins")]
    Plugin(PluginCommand),
    #[command(subcommand, about = "Read and change configuration")]
    Config(ConfigCommand),
    #[command(about = "Generate shell completions")]
    Completions(CompletionsArgs),
    #[command(external_subcommand)]
    External(Vec<OsString>),
}

#[derive(Debug, Args)]
pub struct InitArgs {
    #[arg(help = "Directory to initialise (defaults to the current directory)")]
    pub path: Option<PathBuf>,
    #[arg(long, help = "Project name (defaults to the detected name)")]
    pub name: Option<String>,
    #[arg(long, help = "Replace an existing jaspe.toml")]
    pub force: bool,
    #[arg(long, help = "Show what would be written")]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct ScaffoldArgs {
    #[arg(short, long, help = "Template to use (see `jaspe template list`)")]
    pub template: Option<String>,
    #[arg(
        long,
        value_name = "DIR",
        help = "Parent directory for the new project"
    )]
    pub dir: Option<PathBuf>,
    #[arg(
        long = "var",
        value_name = "NAME=VALUE",
        help = "Set a template variable"
    )]
    pub vars: Vec<String>,
    #[arg(long, help = "Description for the new project")]
    pub description: Option<String>,
    #[arg(
        long,
        help = "Allow generating into a non-empty directory (never overwrites files)"
    )]
    pub force: bool,
    #[arg(long, help = "List the files that would be created")]
    pub dry_run: bool,
    #[arg(long, help = "Initialise a git repository")]
    pub git: bool,
    #[arg(
        long,
        conflicts_with = "no_hooks",
        help = "Run the template's post-create hooks without asking"
    )]
    pub run_hooks: bool,
    #[arg(long, help = "Skip the template's post-create hooks")]
    pub no_hooks: bool,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct CreateArgs {
    #[arg(help = "Name of the new project")]
    pub name: Option<String>,
    #[command(flatten)]
    pub scaffold: ScaffoldArgs,
    #[command(subcommand)]
    pub kind: Option<CreateKind>,
}

#[derive(Debug, Subcommand)]
pub enum CreateKind {
    #[command(
        about = "Create a plugin project (basic, rust-command, http-integration, github, filesystem, custom)"
    )]
    Plugin(CreatePluginArgs),
}

#[derive(Debug, Args)]
pub struct CreatePluginArgs {
    #[arg(help = "Name of the new plugin")]
    pub name: String,
    #[command(flatten)]
    pub scaffold: ScaffoldArgs,
}

#[derive(Debug, Args)]
pub struct RunLifecycleArgs {
    #[arg(
        short,
        long,
        value_name = "PROFILE",
        help = "Environment profile to use"
    )]
    pub env: Option<String>,
    #[arg(long, help = "Show the command without running it")]
    pub dry_run: bool,
    #[arg(
        last = true,
        value_name = "ARGS",
        help = "Arguments passed to the command (after `--`)"
    )]
    pub args: Vec<String>,
}

#[derive(Debug, Args)]
pub struct CleanArgs {
    #[arg(
        long,
        help = "Also remove installed dependencies (node_modules, .venv, ...)"
    )]
    pub deps: bool,
    #[arg(long, help = "Show what would be removed")]
    pub dry_run: bool,
    #[arg(short, long, help = "Remove without asking")]
    pub yes: bool,
    #[arg(
        short,
        long = "path",
        value_name = "PATH",
        help = "Extra project-relative path to remove"
    )]
    pub paths: Vec<String>,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    #[arg(long, help = "Also check network connectivity")]
    pub online: bool,
}

#[derive(Debug, Subcommand)]
pub enum EnvCommand {
    #[command(about = "List variables defined by the project")]
    List {
        #[arg(short, long, help = "Show a profile on top of the env file")]
        profile: Option<String>,
        #[arg(long, help = "Show secret values")]
        reveal: bool,
    },
    #[command(about = "Set KEY=VALUE in the env file or a profile")]
    Set {
        #[arg(
            required = true,
            value_name = "KEY=VALUE",
            help = "One or more KEY=VALUE pairs"
        )]
        assignments: Vec<String>,
        #[arg(
            short,
            long,
            help = "Write to this profile in jaspe.toml instead of the env file"
        )]
        profile: Option<String>,
    },
    #[command(about = "Remove variables")]
    Unset {
        #[arg(required = true, help = "Variable names to remove")]
        keys: Vec<String>,
        #[arg(short, long, help = "Remove from this profile instead of the env file")]
        profile: Option<String>,
    },
    #[command(name = "use", about = "Select the active profile for this project")]
    Use {
        #[arg(help = "Profile name")]
        name: Option<String>,
        #[arg(long, conflicts_with = "name", help = "Deselect the active profile")]
        clear: bool,
    },
    #[command(about = "List profiles")]
    Profiles,
    #[command(about = "Print variables for another tool (dotenv, shell, powershell, json)")]
    Export {
        #[arg(
            short,
            long,
            default_value = "dotenv",
            help = "dotenv, shell, powershell or json"
        )]
        format: String,
        #[arg(short, long, help = "Include this profile's values")]
        profile: Option<String>,
    },
    #[command(about = "Verify that required variables are set")]
    Check {
        #[arg(short, long, help = "Check with this profile applied")]
        profile: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    #[arg(long, help = "Only check whether a newer version exists")]
    pub check: bool,
    #[arg(long, help = "Consider pre-releases")]
    pub prerelease: bool,
    #[arg(short, long, help = "Install without asking")]
    pub yes: bool,
    #[arg(
        long,
        value_name = "FILE_OR_URL",
        help = "Read releases from a manifest instead of GitHub"
    )]
    pub from: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum GitCommand {
    #[command(about = "Show branch, upstream and working tree state")]
    Status,
    #[command(about = "Initialise a repository with a suitable .gitignore")]
    Init {
        #[arg(long, default_value = "main", help = "Name of the initial branch")]
        branch: String,
        #[arg(long, help = "Do not create a .gitignore")]
        no_ignore: bool,
    },
    #[command(about = "List branches, or create one")]
    Branch {
        #[arg(help = "Branch to create; omit to list branches")]
        name: Option<String>,
        #[arg(short, long, help = "Switch to the new branch")]
        switch: bool,
    },
    #[command(about = "Switch branches")]
    Switch {
        #[arg(help = "Branch to switch to")]
        name: String,
    },
    #[command(about = "Commit staged changes (or everything with --all)")]
    Commit {
        #[arg(short, long, help = "Commit message")]
        message: String,
        #[arg(short, long, help = "Stage every tracked change first")]
        all: bool,
    },
    #[command(about = "Show recent commits")]
    Log {
        #[arg(
            short = 'n',
            long,
            default_value_t = 10,
            help = "Number of commits to show"
        )]
        count: usize,
    },
    #[command(about = "Fetch, fast-forward and optionally push")]
    Sync {
        #[arg(long, help = "Push local commits afterwards")]
        push: bool,
    },
    #[command(about = "Delete branches already merged into the main branch")]
    Prune {
        #[arg(long, help = "Show which branches would be deleted")]
        dry_run: bool,
        #[arg(short, long, help = "Delete without asking")]
        yes: bool,
    },
    #[command(about = "Add patterns to .gitignore")]
    Ignore {
        #[arg(required = true, help = "Patterns to append to .gitignore")]
        patterns: Vec<String>,
    },
}

#[derive(Debug, Args)]
pub struct DeployArgs {
    #[arg(help = "Target name (defaults to `deploy.default`)")]
    pub target: Option<String>,
    #[arg(long, help = "Show the steps without performing them")]
    pub dry_run: bool,
    #[arg(long, help = "Skip the build step even if the project asks for one")]
    pub no_build: bool,
    #[arg(short, long, help = "Deploy without asking")]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RunTaskArgs {
    #[arg(help = "Task name; omit to list tasks")]
    pub task: Option<String>,
    #[arg(
        short,
        long,
        value_name = "PROFILE",
        help = "Environment profile to use"
    )]
    pub env: Option<String>,
    #[arg(
        long = "set",
        value_name = "KEY=VALUE",
        help = "Override an environment variable"
    )]
    pub overrides: Vec<String>,
    #[arg(long, help = "Show the commands without running them")]
    pub dry_run: bool,
    #[arg(long, help = "Do not run the task's dependencies")]
    pub no_deps: bool,
    #[arg(
        last = true,
        value_name = "ARGS",
        help = "Arguments appended to the task command"
    )]
    pub args: Vec<String>,
}

#[derive(Debug, Args)]
pub struct InspectArgs {
    #[arg(help = "Project directory (defaults to the current directory)")]
    pub path: Option<PathBuf>,
    #[arg(long, help = "Also run installed tools to report their versions")]
    pub tools: bool,
}

#[derive(Debug, Subcommand)]
pub enum TemplateCommand {
    #[command(about = "List available templates")]
    List {
        #[arg(long, help = "Only show `project` or `plugin` templates")]
        kind: Option<String>,
    },
    #[command(about = "Install a template from a directory, GitHub, git or an archive URL")]
    Install {
        #[arg(help = "Directory, github:owner/repo[#ref], git+URL[#ref] or .tar.gz URL")]
        source: String,
        #[arg(long, help = "Replace an installed template with the same name")]
        force: bool,
    },
    #[command(about = "Update an installed template (or all of them)")]
    Update {
        #[arg(help = "Template to update; omit to update all")]
        name: Option<String>,
    },
    #[command(about = "Show details and variables of a template")]
    Info {
        #[arg(help = "Template name")]
        name: String,
    },
    #[command(about = "Remove an installed template")]
    Remove {
        #[arg(help = "Template name")]
        name: String,
    },
    #[command(about = "Check a template directory for problems")]
    Validate {
        #[arg(default_value = ".", help = "Template directory")]
        path: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorkspaceCommand {
    #[command(about = "Create a workspace")]
    Init {
        #[arg(help = "Workspace name")]
        name: String,
        #[arg(long, default_value = "", help = "Short description of the workspace")]
        description: String,
    },
    #[command(about = "Add a project directory to the workspace")]
    Add {
        #[arg(help = "Project directory")]
        path: PathBuf,
        #[arg(long, help = "Name to register the project under")]
        name: Option<String>,
        #[arg(short, long, help = "Workspace to add to (defaults to the active one)")]
        workspace: Option<String>,
    },
    #[command(about = "List projects and detect missing or moved ones")]
    List {
        #[arg(short, long, help = "Workspace to list (defaults to the active one)")]
        workspace: Option<String>,
        #[arg(long, help = "List workspaces instead of projects")]
        all: bool,
    },
    #[command(about = "Print the path of a project, or open it in your editor")]
    Open {
        #[arg(help = "Project name")]
        name: String,
        #[arg(long, help = "Open with the configured editor")]
        editor: bool,
        #[arg(short, long, help = "Workspace to search (defaults to the active one)")]
        workspace: Option<String>,
    },
    #[command(about = "Remove a project from the workspace (files are untouched)")]
    Remove {
        #[arg(help = "Project name")]
        name: String,
        #[arg(
            short,
            long,
            help = "Workspace to remove from (defaults to the active one)"
        )]
        workspace: Option<String>,
    },
    #[command(name = "use", about = "Choose the active workspace")]
    Use {
        #[arg(help = "Workspace name")]
        name: String,
    },
    #[command(about = "Point a project at its new location")]
    Relocate {
        #[arg(help = "Project name")]
        name: String,
        #[arg(help = "New project directory")]
        path: PathBuf,
        #[arg(short, long, help = "Workspace to change (defaults to the active one)")]
        workspace: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CacheCommand {
    #[command(about = "Show cache location, size and settings")]
    Info {
        #[arg(long, help = "List individual entries")]
        entries: bool,
    },
    #[command(about = "Remove cached data")]
    Clean {
        #[arg(long, default_value = "all", help = "all, downloads or templates")]
        only: String,
        #[arg(short, long, help = "Remove without asking")]
        yes: bool,
    },
    #[command(about = "Remove expired, damaged and excess entries")]
    Prune,
}

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    #[command(about = "List installed plugins")]
    List,
    #[command(about = "Install a plugin from a directory, archive, URL or GitHub release")]
    Install {
        #[arg(help = "Directory, .tar.gz archive or URL, or github:owner/repo[#tag]")]
        source: String,
        #[arg(long, help = "Replace an installed plugin")]
        force: bool,
        #[arg(short, long, help = "Grant the requested permissions without asking")]
        yes: bool,
    },
    #[command(about = "Remove a plugin")]
    Remove {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Update a plugin (or all plugins) from where it was installed")]
    Update {
        #[arg(help = "Plugin to update; omit to update all")]
        name: Option<String>,
        #[arg(short, long, help = "Approve new permissions without asking")]
        yes: bool,
    },
    #[command(about = "Show a plugin's manifest, commands, options and permissions")]
    Info {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Enable a plugin")]
    Enable {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Disable a plugin")]
    Disable {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Run a plugin command")]
    Run {
        #[arg(help = "Plugin name")]
        plugin: String,
        #[arg(help = "Command declared in the plugin manifest")]
        command: String,
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            help = "Arguments passed to the plugin command"
        )]
        args: Vec<String>,
    },
    #[command(about = "Grant everything a plugin requests")]
    Grant {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Revoke all permissions from a plugin")]
    Revoke {
        #[arg(help = "Plugin name")]
        name: String,
    },
    #[command(about = "Package a built plugin as a .tar.gz for distribution")]
    Pack {
        #[arg(default_value = ".", help = "Plugin project directory")]
        path: PathBuf,
        #[arg(
            short,
            long,
            help = "Output file (defaults to dist/<name>-<version>.tar.gz)"
        )]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    #[command(about = "Print the configuration file locations")]
    Path,
    #[command(about = "Print the configuration")]
    Show {
        #[arg(
            long,
            help = "Show the project's jaspe.toml instead of the global file"
        )]
        project: bool,
    },
    #[command(about = "Print one value, e.g. `cache.ttl`")]
    Get {
        #[arg(help = "Dotted key, e.g. cache.ttl")]
        key: String,
        #[arg(
            long,
            help = "Read from the project's jaspe.toml instead of the global file"
        )]
        project: bool,
    },
    #[command(about = "Set a value, e.g. `jaspe config set cache.ttl 3d`")]
    Set {
        #[arg(help = "Dotted key, e.g. cache.ttl")]
        key: String,
        #[arg(help = "New value")]
        value: String,
        #[arg(
            long,
            help = "Change the project's jaspe.toml instead of the global file"
        )]
        project: bool,
    },
    #[command(about = "Remove a value")]
    Unset {
        #[arg(help = "Dotted key to remove")]
        key: String,
        #[arg(
            long,
            help = "Change the project's jaspe.toml instead of the global file"
        )]
        project: bool,
    },
    #[command(about = "Upgrade a configuration file to the current schema")]
    Migrate {
        #[arg(
            long,
            help = "Migrate the project's jaspe.toml instead of the global file"
        )]
        project: bool,
    },
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    #[arg(help = "Target shell")]
    pub shell: Shell,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn definition_is_consistent() {
        Cli::command().debug_assert();
    }

    fn undocumented(command: &clap::Command, path: &str, found: &mut Vec<String>) {
        for arg in command.get_arguments() {
            let id = arg.get_id().as_str();
            if id == "help" || id == "version" {
                continue;
            }
            if arg.get_help().is_none() {
                found.push(format!("{path} --{id}"));
            }
        }
        for sub in command.get_subcommands() {
            if sub.get_name() == "help" {
                continue;
            }
            if sub.get_about().is_none() {
                found.push(format!("{path} {}", sub.get_name()));
            }
            undocumented(sub, &format!("{path} {}", sub.get_name()), found);
        }
    }

    #[test]
    fn every_argument_and_command_has_help_text() {
        let mut found = Vec::new();
        undocumented(&Cli::command(), "jaspe", &mut found);
        assert!(found.is_empty(), "missing help: {found:#?}");
    }

    #[test]
    fn create_plugin_is_a_subcommand_and_names_are_positional() {
        let cli = Cli::try_parse_from(["jaspe", "create", "plugin", "tool", "--template", "basic"])
            .unwrap();
        let Some(Command::Create(args)) = cli.command else {
            panic!("expected create")
        };
        assert!(matches!(args.kind, Some(CreateKind::Plugin(_))));

        let cli = Cli::try_parse_from(["jaspe", "create", "my-app", "-t", "next"]).unwrap();
        let Some(Command::Create(args)) = cli.command else {
            panic!("expected create")
        };
        assert_eq!(args.name.as_deref(), Some("my-app"));
        assert_eq!(args.scaffold.template.as_deref(), Some("next"));
    }

    #[test]
    fn external_subcommands_capture_plugin_commands() {
        let cli = Cli::try_parse_from(["jaspe", "hello", "greet", "--name", "x"]).unwrap();
        assert!(matches!(cli.command, Some(Command::External(args)) if args.len() == 4));
    }

    #[test]
    fn global_flags_work_anywhere() {
        let cli =
            Cli::try_parse_from(["jaspe", "doctor", "--json", "-q", "--no-interactive"]).unwrap();
        assert!(cli.json && cli.quiet && cli.no_interactive);
        assert!(Cli::try_parse_from(["jaspe", "-v", "-q", "doctor"]).is_err());
    }
}
