# Architecture

Jaspe is a Cargo workspace. Each crate has one job and depends only on crates below it in the diagram.

```text
                     jaspe-cli
                         |
                     jaspe-core
      ______________/  |   |   \______________
 jaspe-template  jaspe-plugin  jaspe-workspace  jaspe-inspector
        |  \          |   \          |                 |
        |   jaspe-cache   jaspe-runtime               |
        |        |             |                      |
        +--------+---- jaspe-config ------------------+
                         |
                     jaspe-utils
```

| Crate | Responsibility |
| --- | --- |
| `jaspe-utils` | Error categories and the `Diagnostic` trait, atomic writes, path safety (`normalize_relative`, `is_within`), tar.gz packing, case conversion, durations and sizes, "did you mean" suggestions |
| `jaspe-config` | Schemas for `jaspe.toml` and the global `config.toml`, validation, migrations, the on-disk layout (`JaspePaths`), per-project state |
| `jaspe-cache` | A checksummed, expiring, size-capped store and a downloader that verifies content before it is accepted |
| `jaspe-runtime` | Process execution with timeouts and streamed output, environment resolution (dotenv, profiles, overrides), shell selection |
| `jaspe-inspector` | Detection of Node, Next, React, Vue, Svelte, Rust, Python, Docker, git and monorepos; issues and recommendations |
| `jaspe-template` | `template.toml`, the renderer, scaffolding, the registry of installed templates, built-in templates compiled into the binary |
| `jaspe-workspace` | Workspace files, project fingerprints, missing and moved project detection |
| `jaspe-plugin` | Plugin manifests, permissions, the registry, installation from directories, archives and releases, and the Wasmtime host |
| `jaspe-core` | The logic behind every command, with no terminal I/O: create, init, lifecycle (dev/build), clean, environments, git, deploy, doctor, update, plugin invocation |
| `jaspe-cli` | `clap` definitions, the terminal UI (colour, spinners, prompts, tables), error reporting, one thin module per command |

## Why the split matters

`jaspe-core` returns data (plans, reports, outcomes). `jaspe-cli` decides how to show it. That is why `--json`, `--quiet` and `--dry-run` are cheap to support everywhere, and why almost all behaviour can be tested without a terminal. Prompts go through the `Prompter` trait in `jaspe-template`, so tests supply answers directly and `--no-interactive` is a prompter that refuses.

## Errors

Every crate defines a `thiserror` enum that implements `jaspe_utils::Diagnostic`:

- `category()` selects the exit code and the label printed before the message.
- `hint()` gives a concrete next step (`run \`jaspe init\` to create a jaspe.toml in this directory`).

`jaspe_core::classify` walks an `anyhow::Error` chain, finds the first `Diagnostic`, and produces the category, hint and exit code that `main` prints. Failures that were already reported, for example a task whose own output explained the problem, travel as `SilentExit(code)` so nothing is printed twice. A panic anywhere is caught at the top level and exits with 101 and a request to file a bug.

## Files Jaspe owns

The Jaspe home is `$JASPE_HOME` when set, otherwise the platform data directory (`%APPDATA%\jaspe`, `~/.local/share/jaspe`, `~/Library/Application Support/jaspe`).

```text
<home>/
  config.toml        global configuration
  cache/             downloaded archives and cloned templates, with a manifest of checksums and expiry
  templates/         installed templates, one directory each, with install metadata
  plugins/           installed plugins: plugin.toml, plugin.wasm, install metadata
  plugins.toml       registry: enabled flag, source, granted permissions, wasm checksum
  workspaces/        one <name>.toml per workspace
  state.toml         active workspace
  tmp/               staging area for installs and updates
```

Per project, `.jaspe/state.toml` stores the active environment profile and the last deploy. Add `.jaspe/` to `.gitignore`; every built-in template does.

All writes that matter (configuration, registries, installed files) go to a temporary sibling and are renamed into place, so an interrupted command never leaves half a file.

## Plugin execution

```text
jaspe my-plugin cmd args
   |
   v
registry lookup -> enabled? -> wasm checksum matches the recorded one?
   |
   v
effective permissions = requested by the manifest  ∩  granted by the user
   |
   v
Wasmtime: fresh store per run, memory cap, epoch-based timeout, output cap
   |   stdin  <- JSON Request
   |   stdout -> JSON Response
   |   imports: WASI preview 1 (only the mounted directories) + jaspe_host.{http_request, http_response_read, log}
   v
Response parsed and validated -> rendered by the CLI, or mapped to exit code 7
```

Any failure in that pipeline (trap, timeout, bad output, denied permission, missing file) becomes a `PluginError`. Nothing a plugin does can unwind into the host: the call is additionally wrapped in `catch_unwind`.

## Extension points

- **Deploy providers** implement `DeployProvider` in `jaspe-core::deploy` (`local`, `archive` and `command` ship today).
- **Update sources** implement `ReleaseSource` in `jaspe-core::update` (GitHub releases and a JSON manifest ship today).
- **Detectors** are modules in `jaspe-inspector` that add to the shared `Context`.
- **Template sources** are variants of `jaspe_template::Source`.
