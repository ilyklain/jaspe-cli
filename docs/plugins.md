# Plugins

A plugin adds commands to Jaspe. It is a WebAssembly module plus a `plugin.toml` manifest, run by the Wasmtime runtime built into `jaspe`. Plugins never load native code and never touch anything the user has not approved.

## Security model

| Property | How it is enforced |
| --- | --- |
| No native code | The only entry kind is `wasm`; the module must import nothing except `wasi_snapshot_preview1` and `jaspe_host`. Anything else is rejected at install time, naming the import |
| Declared and approved access | The manifest lists the capabilities it needs. At install the user sees them and approves them, or does not. The effective permissions are the **intersection** of requested and granted |
| Filesystem | Only approved project-relative directories are mounted (read-only or read/write) at `/project/<path>`; nothing else is visible. `..` and absolute paths are rejected in manifests |
| Network | No sockets. HTTP goes through a host function that checks the host name against the approved list on every call. Redirects are not followed (the plugin sees the 3xx and decides), at most 64 requests per run, 30 s per request |
| Environment | Only approved variable names are put in the plugin's environment and request |
| Configuration | `project_config` is `none`, `plugin` (only `[plugins.<name>]`) or `full` (the whole `jaspe.toml`) |
| Resource limits | Per-run wall-clock timeout, memory cap and output cap, from the manifest and bounded by Jaspe (max 600 s, 1024 MB, 16 MB) |
| Integrity | The SHA-256 of the module is recorded at install and checked before each run; a changed module is refused |
| Isolation | A fresh Wasmtime store per run, no state between runs, `catch_unwind` around the call. A trap, panic, timeout, bad output or denied permission is reported as an error with exit code 7 and the CLI keeps running |

## Plugin lifecycle

```sh
jaspe create plugin my-tool --template basic   # scaffold (see "Plugin templates")
cd my-tool
cargo test                                      # native unit tests
jaspe run build                                 # cargo build --release --target wasm32-wasip1
jaspe plugin install .                          # review and approve permissions
jaspe my-tool hello Ada                         # run
jaspe plugin pack                               # dist/my-tool-0.1.0.tar.gz for distribution
```

| Command | Purpose |
| --- | --- |
| `jaspe plugin install <source>` | Install from a directory, a `.tar.gz`/`.tgz` file or URL, or `github:owner/repo[#tag]` (also `https://github.com/owner/repo`). Without `--yes`, permissions are shown and approved interactively; with `--no-interactive` and no `--yes`, the plugin is installed with no permissions granted. `--force` replaces an installed plugin |
| `jaspe plugin list` | Name, version, enabled state and where it came from |
| `jaspe plugin info <name>` | Manifest, commands, options, granted and pending permissions, limits |
| `jaspe plugin enable`/`disable <name>` | A disabled plugin stays installed but refuses to run |
| `jaspe plugin grant`/`revoke <name>` | Grant everything the plugin requests, or revoke everything |
| `jaspe plugin update [name]` | Re-fetch from the recorded source. Permissions the new version adds are *not* granted until approved |
| `jaspe plugin remove <name>` | Delete the plugin and its registry entry |
| `jaspe plugin run <plugin> <command> [args]` | Run a command explicitly |
| `jaspe plugin pack [dir]` | Package a built plugin (`plugin.toml`, the module, README and licence files) with its checksum |

### Running commands

Three equivalent forms:

```sh
jaspe plugin run my-tool hello Ada
jaspe my-tool hello Ada
jaspe hello Ada            # only when exactly one enabled plugin defines `hello`
```

A command that two plugins share must be called with the plugin name. Unknown plugins and commands get a "did you mean" suggestion. Global options such as `--json` or `--no-color` go **before** the plugin name, because everything after it belongs to the plugin.

With `--json`, the plugin's `message`, `blocks`, `data` and the plugin name are printed as one JSON object.

### Installing from GitHub

`github:owner/repo` installs the latest release; `github:owner/repo#v1.2.0` pins a tag. Jaspe looks for a release asset named like the plugin's archive (`.tar.gz` or `.tgz`). The generated release workflow builds and uploads exactly that on every tag. Downloads are cached and checksummed.

## Manifest: plugin.toml

```toml
[plugin]
name = "my-tool"
version = "0.1.0"
description = "What it does"
authors = ["Ada <ada@example.com>"]
license = "MIT"
homepage = "https://example.com/my-tool"

[compatibility]
jaspe = ">=0.1.0"
protocol = 1

[entry]
kind = "wasm"
file = "target/wasm32-wasip1/release/my-tool.wasm"

[[commands]]
name = "hello"
description = "Print a greeting"
usage = "jaspe my-tool hello [name] [--shout]"

[capabilities]
filesystem_read = ["src", "Cargo.toml"]
filesystem_write = ["reports"]
network = ["api.github.com", "*.example.com"]
env = ["GITHUB_TOKEN"]
project_config = "plugin"

[[options]]
name = "greeting"
type = "string"
default = "Hello"
description = "Word used by the hello command"

[[options]]
name = "style"
type = "choice"
choices = ["upper", "lower"]
default = "lower"

[limits]
timeout_secs = 10
memory_mb = 64
max_output_kb = 256
```

| Section | Rules |
| --- | --- |
| `[plugin]` | `name` is a lowercase identifier (letters, digits, `-`, `_`). `version` is semver. `description` is required |
| `[compatibility]` | `jaspe` is a semver requirement checked against the running version at install and at run time. `protocol` must match the host's protocol (currently 1) |
| `[entry]` | `kind = "wasm"`; `file` is a `.wasm` path inside the plugin directory. Installed plugins keep the module as `plugin.wasm` |
| `[[commands]]` | At least one. Names are identifiers and unique within the plugin; each needs a `description` |
| `[capabilities]` | All keys optional; the default is no access at all. `filesystem_*` entries are project-relative paths (`"."` means the whole project). `network` entries are host names, optionally `*.domain`, without scheme or port. `env` entries are variable names |
| `[[options]]` | Settings users put in `[plugins.<name>]` of `jaspe.toml`. `type` is `string`, `bool`, `integer` or `choice`; `default` and `required` are honoured. Jaspe validates the user's values *before* running the plugin (when `project_config` grants access to them) and passes the merged result as `request.config` |
| `[limits]` | `timeout_secs` (default 30, max 600), `memory_mb` (default 128, max 1024), `max_output_kb` (default 1024, max 16384) |

Unknown keys, duplicate names, malformed host patterns and paths that escape the project are all rejected when the manifest is loaded.

## Plugin templates

Generated with `jaspe create plugin <name> --template <t>`. Every one contains `Cargo.toml`, `plugin.toml`, `src/main.rs`, `src/lib.rs` plus command modules, the SDK (`src/sdk.rs`), unit and integration tests in `tests/`, a README with build and install instructions, a `jaspe.toml` with `build`, `test`, `pack` and `install` tasks, `.gitignore`, and CI and release workflows.

| Template | Commands | Permissions | Demonstrates |
| --- | --- | --- | --- |
| `basic` (default) | `hello`, `info` | plugin config | The smallest useful plugin; options; reading context |
| `rust-command` | `case`, `slug`, `stats` | plugin config | Argument parsing, a `choice` option, structured tables |
| `http-integration` | `get`, `post`, `check` | one host (`api_host`), `API_TOKEN`, plugin config | Permissioned HTTP; the `Transport` trait with a mock for tests |
| `github` | `repo`, `releases`, `issues` | `api.github.com`, `GITHUB_TOKEN`, plugin config | A real API client; input validation |
| `filesystem` | `tree`, `find`, `summary`, `report` | read `.`, write `reports/` | Sandboxed reads and writes; `handle_in(request, root)` so tests use a temp directory |
| `custom` | one command (`command_name`) | none | A blank skeleton with a command registry |

## Distribution

1. `jaspe run build`, then `jaspe plugin pack` creates `dist/<name>-<version>.tar.gz`.
2. Attach it to a GitHub release (the generated `release.yml` does this on tags), host it anywhere over HTTPS, or share the file.
3. Users install with `jaspe plugin install github:you/my-tool`, `jaspe plugin install https://…/my-tool-0.1.0.tar.gz` or a local path.

Archives are extracted with path-traversal protection, and the manifest and module are validated before anything is installed.

## Writing plugins in other languages

The protocol is language-neutral: any toolchain that produces a WASI preview 1 command module (`_start`, stdin/stdout) can implement it. See [plugin-sdk.md](plugin-sdk.md) for the exact contract. Rust is the supported path because the generated projects include the SDK, tests and CI.
