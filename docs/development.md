# Development

## Building and testing

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

On Windows, run cargo from PowerShell or a Developer Command Prompt so the MSVC `link.exe` is found (Git Bash's `link` shadows it).

The workspace needs Rust 1.97 or newer (edition 2024). To build and test generated plugins you also need the WebAssembly target:

```sh
rustup target add wasm32-wasip1
```

## Test layout

| Location | What it covers |
| --- | --- |
| `crates/*/src` (`#[cfg(test)]`) | Unit tests for each module |
| `crates/jaspe-plugin/tests` | Plugin host and registry behaviour using WAT modules compiled in the test: permissions, limits, timeouts, traps, tampering, installation sources, a local HTTP server for network permissions |
| `crates/jaspe-template/tests` | Registry, fetching from local servers, and the built-in templates (every one validates; shared plugin files are identical in all plugin templates) |
| `crates/jaspe-cli/tests` | The real `jaspe` binary driven end to end with an isolated `JASPE_HOME`: init, create, tasks, clean, env, git, deploy, workspaces, cache, config, templates, plugin lifecycle and exit codes |

The integration tests never touch your real Jaspe home and never need network access.

Beyond the automated suite, generated projects are worth building when you change a template:

```sh
jaspe create plugin demo --template http-integration --no-hooks
cd demo && cargo test && cargo build --release --target wasm32-wasip1
jaspe plugin install . --yes && jaspe demo get https://example.com
```

## Conventions

- No `unwrap` or `expect` outside tests; errors carry a category and a hint.
- No `unsafe` in any crate. The only `unsafe` code is in the plugin SDK template (`templates/_shared/sdk.rs`): the WebAssembly import declarations and the calls to them.
- **No comments in source files.** Names and types carry the meaning; behaviour is documented here and in the README. When you change behaviour, change the matching document.
- Paths from users, templates and plugins are always normalised with `normalize_relative` and checked with `is_within` before use.
- Anything that can destroy data supports `--dry-run` and asks for confirmation unless `--yes` is given.

## Changing templates

Plugin templates share one SDK and scaffolding in `templates/_shared/`:

```sh
$EDITOR templates/_shared/sdk.rs
scripts/sync-plugin-templates.sh
cargo test -p jaspe-template
```

Built-in templates are embedded with `include_dir`. After editing a template, touch `crates/jaspe-template/src/builtin.rs` if cargo does not notice the change.

## Regenerating the CLI reference

```sh
cargo build
scripts/generate-cli-reference.sh
```

`docs/cli-reference.md` is derived from the binary's `--help`, and a unit test fails if any command or option lacks help text.

## Releasing

Tag a version and publish one `.tar.gz` per platform whose name contains the architecture and operating system (for example `jaspe-1.0.0-x86_64-pc-windows-msvc.tar.gz`) and holds the `jaspe` (`jaspe.exe` on Windows) binary, together with a `<archive>.sha256` file or release-asset digests. `jaspe update` selects the asset by architecture and operating system, verifies the checksum, checks that the new binary runs, and swaps it in with rollback on failure.
