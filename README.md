# Jaspe CLI

Jaspe is a developer toolkit written in Rust. One binary, `jaspe`, scaffolds projects from templates, runs your tasks, inspects what a repository is made of, groups projects into workspaces, caches downloads safely, and can be extended with sandboxed WebAssembly plugins.

It runs on Windows, Linux and macOS.

```text
JASPE CLI
Project Inspector

Project           svc-api
Framework         Axum
Package manager   Cargo
Language          Rust
Tooling           Tokio, Serde
Git               branch main
Jaspe config      jaspe.toml

Commands
  Install   cargo fetch
  Dev       cargo run
  Build     cargo build --release
  Test      cargo test
  Lint      cargo clippy --all-targets -- -D warnings
```

## Install

From a checkout (requires Rust 1.97 or newer):

```sh
cargo install --path crates/jaspe-cli --locked
```

Or build without installing:

```sh
cargo build --release
./target/release/jaspe --version
```

`jaspe update` can later replace the binary from GitHub releases or from a release manifest you host yourself. See [docs/operations.md](docs/operations.md#updating-jaspe).

## Quick start

Run `jaspe` with no arguments for the home screen: an animated logo, the project you are in and every command, grouped, including the commands of installed plugins. The animation lasts about a second, plays only in an interactive colour terminal, and `jaspe config set cli.animation false` turns it off. `jaspe --json` prints the same list for scripts, `JASPE_ASCII=1` swaps the block logo for plain ASCII, and `--no-color` or `NO_COLOR` turns colour off.

```sh
jaspe create my-app --template next       # or react, rust-api
cd my-app
jaspe run                                 # list the tasks in jaspe.toml
jaspe dev                                 # run the development command
jaspe inspect                             # what is this project, and what is wrong with it?
jaspe doctor                              # is my toolchain ready?
```

Add Jaspe to a project that already exists:

```sh
jaspe init
```

## Commands

| Command | What it does |
| --- | --- |
| `jaspe init` | Detect the project and write a `jaspe.toml` |
| `jaspe create <name> --template <t>` | Generate a project from a built-in, installed or local template |
| `jaspe create plugin <name> --template <t>` | Generate a complete WebAssembly plugin project |
| `jaspe dev` / `jaspe build` | Run the configured or detected dev and build commands |
| `jaspe run <task>` | Run a task from `[tasks.*]` with dependencies, env vars and a working directory |
| `jaspe clean` | Remove build output (and dependencies with `--deps`), never outside the project |
| `jaspe inspect` | Report frameworks, tools, issues, commands and recommendations |
| `jaspe doctor` | Check toolchain, configuration, plugins, cache and project |
| `jaspe env` | List, set, export and check environment variables and profiles |
| `jaspe git` | Everyday git helpers: status, init, branch, switch, commit, log, sync, prune, ignore |
| `jaspe deploy` | Deploy build output to a local directory, a tarball or a custom command |
| `jaspe update` | Update Jaspe itself with checksum verification and rollback |
| `jaspe template` | `list`, `install`, `update`, `info`, `remove`, `validate` |
| `jaspe workspace` | `init`, `add`, `list`, `open`, `remove`, `use`, `relocate` |
| `jaspe cache` | `info`, `clean`, `prune` |
| `jaspe plugin` | `list`, `install`, `remove`, `update`, `info`, `enable`, `disable`, `run`, `grant`, `revoke`, `pack` |
| `jaspe config` | `path`, `show`, `get`, `set`, `unset`, `migrate` |
| `jaspe completions <shell>` | Shell completions for bash, zsh, fish, powershell and elvish |

The full option reference is in [docs/cli-reference.md](docs/cli-reference.md).

### Global options

| Option | Effect |
| --- | --- |
| `-v`, `-vv` | More detail, then debug output |
| `-q`, `--quiet` | Only results and errors |
| `--no-interactive` | Never prompt; fail with a hint instead (also `JASPE_NO_INTERACTIVE=1`) |
| `--no-color` | Disable colour (`NO_COLOR` is honoured too) |
| `--json` | Machine-readable output where a command supports it |
| `-C <dir>` | Run as if started in `<dir>` |

Exit codes are stable: `0` success, `1` general, `2` usage, `3` configuration, `4` not found, `5` a process failed, `6` network, `7` plugin, `8` conflict (something already exists), `130` cancelled. See [docs/exit-codes.md](docs/exit-codes.md).

## Templates

Built-in project templates: `next`, `react`, `rust-api`. Built-in plugin templates: `basic`, `rust-command`, `http-integration`, `github`, `filesystem`, `custom`.

```sh
jaspe template list
jaspe template info rust-api
jaspe template install github:acme/service-template#v2     # or a path, git+URL or .tar.gz URL
jaspe create billing --template service-template --var region=eu
```

Templates declare typed variables (project name, package name, author, description plus your own), conditional files, and optional post-create hooks that always ask before running. See [docs/templates.md](docs/templates.md).

## Plugins

Plugins are WebAssembly modules run by an embedded [Wasmtime](https://wasmtime.dev) runtime. A plugin cannot load native code, and it can only touch what its manifest requests *and* you approve: project paths, network hosts, environment variables and configuration access. Time, memory and output are limited, and a plugin that crashes, traps or misbehaves produces an error message and exit code 7, never a crashed CLI.

```sh
jaspe create plugin hello-tools --template basic
cd hello-tools
jaspe run build                  # cargo build --release --target wasm32-wasip1
jaspe plugin install .           # shows the permissions it asks for
jaspe hello-tools hello Ada      # also: jaspe plugin run hello-tools hello Ada
```

Every generated plugin contains `Cargo.toml`, `plugin.toml`, a working entry point, configuration options, a README, example commands, unit tests and CI/release workflows. See [docs/plugins.md](docs/plugins.md) and [docs/plugin-sdk.md](docs/plugin-sdk.md).

## Project configuration

`jaspe.toml` sits at the project root:

```toml
schema_version = 1

[project]
name = "my-app"

[dev]
command = "npm run dev"

[build]
command = "npm run build"
output = "dist"

[tasks.check]
command = "npm run typecheck && npm test"
description = "Typecheck and test"
depends = ["lint"]

[tasks.lint]
command = "npm run lint"
env = { CI = "1" }

[env]
file = ".env"
required = ["API_URL"]

[deploy]
default = "site"

[deploy.targets.site]
provider = "archive"
source = "dist"
destination = "releases/my-app.tar.gz"
```

The complete reference, including global configuration and migrations, is in [docs/configuration.md](docs/configuration.md).

## Workspaces and cache

```sh
jaspe workspace init company
jaspe workspace add ../api
jaspe workspace add ../web
jaspe workspace list             # flags projects that moved or disappeared
jaspe cache info
jaspe cache prune
```

Only real caches exist: downloaded templates, plugin archives and update artifacts, each with an expiry, a size cap and a checksum. Jaspe never pretends to cache builds.

## Repository layout

```text
crates/
  jaspe-cli        the binary: argument parsing, terminal UI, command wiring
  jaspe-core       command logic shared by the CLI (create, init, lifecycle, deploy, doctor, update, ...)
  jaspe-config     jaspe.toml and global config schemas, validation and migrations
  jaspe-template   template manifests, rendering, scaffolding, registry
  jaspe-plugin     plugin manifests, permissions, registry, Wasmtime host
  jaspe-runtime    process execution, environments, dotenv, timeouts
  jaspe-cache      checksummed download and template cache
  jaspe-workspace  workspace store and project status detection
  jaspe-inspector  project detection (Node, Rust, Python, Docker, monorepos, ...)
  jaspe-utils      errors, paths, text, units, archives
templates/         built-in project templates and plugin templates
docs/              documentation
scripts/           maintenance scripts
```

[docs/architecture.md](docs/architecture.md) explains how the crates fit together.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

Plugin templates share one SDK. Edit `templates/_shared/` and run `scripts/sync-plugin-templates.sh`; a test fails if a template drifts from the shared copy.

Because the project convention is *no comments in the source*, API documentation lives in `docs/` and in this README instead of in doc comments. Details in [docs/development.md](docs/development.md).

## Status and known limits

- The default update repository is `jaspe-cli/jaspe`. That is a placeholder: no releases are published there. Point `update.repository` or `update.source` at your own releases (see [docs/operations.md](docs/operations.md#updating-jaspe)) before relying on `jaspe update`.
- Plugins are WASI preview 1 command modules. Compile them for `wasm32-wasip1`.
- Deploy providers are `local`, `archive` and `command`. Cloud providers can be wrapped by a `command` target or implemented behind the `DeployProvider` trait.
- Post-create hooks of a template run on your machine through the system shell, which is why they always require consent.

## License

MIT OR Apache-2.0. The MIT text is in `LICENSE-MIT`; add the standard Apache-2.0 text as `LICENSE-APACHE` before publishing.
