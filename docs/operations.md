# Operations guide

Day-to-day commands and how they behave. Options are listed in [cli-reference.md](cli-reference.md); configuration keys in [configuration.md](configuration.md).

## Project detection and `jaspe init`

`jaspe init` runs the same detection as `jaspe inspect` and writes a `jaspe.toml` with the project name, the detected dev and build commands and the build output directory. `--dry-run` prints the file instead, `--force` replaces an existing one (without it Jaspe stops with exit code 8). Nothing is written outside `jaspe.toml`.

`jaspe inspect [path]` reports:

- **Identity**: name, framework, runtime and version (when the tool is installed and `--tools` is given), package manager, language, tooling (TypeScript, Tailwind, Vitest, Tokio, Serde, ...), git state, Docker files, and whether a `jaspe.toml` exists.
- **Detected**: Node (npm, pnpm, yarn, bun by lockfile), Next.js, React, Vue, Svelte/SvelteKit, Nuxt, Angular, Rust (Cargo, workspaces, axum and other frameworks), Python (pyproject, requirements, Poetry, venvs), Docker and Compose, and monorepos (npm/pnpm/yarn workspaces, Cargo workspaces, Turborepo, Nx, Lerna) with their members.
- **Commands**: install, dev, build, test and lint, from `package.json` scripts, Cargo conventions or Python tooling.
- **Findings**: missing or conflicting lockfiles, `node_modules` not installed, a missing `build` script, invalid `package.json`, a Yarn/npm mismatch, a missing `Cargo.lock` or an old Rust edition, `target` not git-ignored, a missing Python virtual environment, a missing `.dockerignore` or `latest` image tags, an invalid `jaspe.toml`, and similar, each with a fix where one exists.
- **Recommendations**: concrete next steps.

`--json` prints the whole report for scripts.

## Tasks

```toml
[tasks.check]
command = "npm run typecheck && npm test"
description = "Typecheck and test"
depends = ["lint"]
```

```sh
jaspe run                    # list tasks
jaspe run check              # run `lint`, then `check`
jaspe run check -- --watch   # extra arguments are appended to the command
jaspe run check --dry-run    # show the order, commands, directories and variables
jaspe run check --no-deps
jaspe run check -e production --set API_URL=http://localhost:9
```

Dependencies run once each, in dependency order; a failing task stops the chain. Each task runs in its `cwd` through the configured shell with the resolved environment. Output is streamed live and prefixed with the task name. Failures report the exit code and exit with 5; an unknown task gets a suggestion and exit code 4. `jaspe dev` and `jaspe build` use `[dev]`/`[build]` (a `command`, or a `task` to run) and otherwise the detected command.

## Environments

```sh
jaspe env set API_URL=http://localhost:3000          # writes the env file named by [env].file
jaspe env set API_URL=https://api.example.com -p production   # writes [env.profiles.production] in jaspe.toml
jaspe env list [--reveal]    # values whose names contain SECRET, TOKEN, PASSWORD, API_KEY, PRIVATE_KEY or CREDENTIAL are masked
jaspe env use production     # remember the active profile in .jaspe/state.toml
jaspe env use --clear
jaspe env profiles
jaspe env export --format dotenv|shell|powershell|json [-p profile]
jaspe env check              # exit code 3 if a `required` variable is missing
```

Keys must be valid environment variable names. Editing the env file leaves the other lines as they were. Dotenv values support quotes, escapes, multi-line strings and `${VAR}` expansion.

## Cleaning

`jaspe clean` removes the project's build artifacts: your `[clean].paths` plus what detection knows about (`target` for Rust, `dist`, `build`, `.next`, `coverage` for Node, `__pycache__` and `*.egg-info` for Python, and so on). `--deps` adds dependency directories (`node_modules`, `.venv`, ...). `--path <p>` adds a path for this run.

- It prints every entry and the space it frees, then asks (`--yes` skips the question; `--no-interactive` without `--yes` refuses with exit code 2).
- `--dry-run` stops after the listing.
- Paths must be inside the project; `..` and absolute paths outside the project are refused (exit code 8). `.git`, `.jaspe` and `jaspe.toml` are never removed, and `[clean].preserve` patterns (globs) are kept.

## Git helpers

| Command | Behaviour |
| --- | --- |
| `jaspe git status` | Branch, upstream, ahead/behind, staged, modified and untracked counts |
| `jaspe git init` | Initialises on `main` (or `--branch`) with a `.gitignore` tailored to the detected project |
| `jaspe git branch [name] [-s]` | Lists branches, or creates one (and switches with `-s`). Names are validated |
| `jaspe git switch <name>` | Switches branches |
| `jaspe git commit -m <msg> [-a]` | Commits staged changes, or everything with `-a`. Refuses an empty message or nothing staged. Uses `user.name`/`user.email` from Jaspe's config when git has no identity |
| `jaspe git log [-n N]` | Recent commits |
| `jaspe git sync [--push]` | `fetch --prune`, then `pull --ff-only`; with `--push`, pushes (setting the upstream when there is none). Refuses with exit code 8 when there is no remote, HEAD is detached or the working tree is dirty. It never merges, rebases or force-pushes |
| `jaspe git prune [--dry-run] [-y]` | Deletes local branches already merged into the main branch; never the current or protected branches |
| `jaspe git ignore <patterns>` | Appends patterns not already present |

Git must be installed; `jaspe doctor` checks.

## Deploy

```toml
[deploy]
default = "staging"

[deploy.targets.staging]
provider = "local"
source = "dist"
destination = "/srv/www/app"
keep_backups = 3

[deploy.targets.release]
provider = "archive"
source = "dist"
destination = "releases/{name}-{version}.tar.gz"

[deploy.targets.production]
provider = "command"
command = "rsync -a --delete dist/ deploy@example.com:/srv/app/"
```

| Provider | What it does |
| --- | --- |
| `local` | Copies `source` into a staging directory next to `destination`, moves the existing destination into `<destination>.jaspe-backups/<timestamp>` and renames the staging directory into place. If any step fails the previous version is restored. Older backups beyond `keep_backups` are deleted |
| `archive` | Packs `source` into a `.tar.gz` (the destination may use `{name}`, `{version}`, `{timestamp}`; it may not be inside `source`) |
| `command` | Runs `command` in `cwd` with the target's `env` and the project environment. Credentials stay in your own tooling and environment, not in Jaspe |

`jaspe deploy [target]` builds first when `build_first` is true (`--no-build` skips), shows the plan, asks for confirmation (`--yes` to skip; refused under `--no-interactive` without it), and records the last deployment in `.jaspe/state.toml`. `--dry-run` prints the steps and changes nothing. The provider interface (`DeployProvider` in `jaspe-core`) is where cloud providers belong; today, wrap their CLIs with the `command` provider.

## Workspaces

A workspace is a named list of project directories stored in `<home>/workspaces/<name>.toml`, with the detected kind and a fingerprint (marker files and a name) for each.

```sh
jaspe workspace init company --description "All services"
jaspe workspace add ../api            # name defaults to the detected or directory name
jaspe workspace add ../web --name site -w company
jaspe workspace list                  # state per project: ok, missing, moved
jaspe workspace list --all            # all workspaces
jaspe workspace open api              # prints the path (use: cd "$(jaspe workspace open api)")
jaspe workspace open api --editor     # opens it with cli.editor or $EDITOR
jaspe workspace relocate api ../services/api
jaspe workspace remove api            # only the record; files are untouched
jaspe workspace use company           # make it the default for -w
```

`list` re-checks each path. A path that vanished but whose fingerprint matches a sibling directory is reported as **moved** with the suggested new location; otherwise it is **missing**. Duplicate names and paths are rejected (exit code 8). `workspace open` on a missing project fails with exit code 4 and a `relocate` hint.

## Cache

`jaspe cache info` shows location, total size, entry counts by state and the active TTL and size limit; `--entries` lists them.

| Command | Effect |
| --- | --- |
| `jaspe cache prune` | Removes expired entries, entries whose checksum no longer matches, leftovers of interrupted downloads, and the oldest entries beyond `cache.max_size` |
| `jaspe cache clean [--only downloads\|templates] [-y]` | Removes everything of a kind |

What is cached: downloaded archives (templates, plugins, update packages) and cloned template repositories. Each entry stores its source, size, SHA-256 and expiry. A read verifies the entry and silently re-downloads if it is damaged or expired; downloads are written to a temporary file and only renamed into place after the checksum is computed, so an interrupted download can never be served. Configure with `cache.enabled`, `cache.ttl`, `cache.max_size` and `cache.offline`. Jaspe does not cache builds.

## Updating Jaspe

```sh
jaspe update --check         # report only; exit code 0 either way
jaspe update                 # download, verify, install (asks first; --yes to skip)
jaspe update --from ./releases.json
```

Releases come from GitHub (`update.repository`, **default `jaspe-cli/jaspe` is a placeholder with no releases**) or from a manifest (`update.source` or `--from`). A manifest is JSON, a single release or `{ "releases": [...] }`:

```json
{
  "releases": [
    {
      "version": "1.2.0",
      "notes": "Fixes and speed",
      "prerelease": false,
      "assets": [
        { "name": "jaspe-1.2.0-x86_64-pc-windows-msvc.tar.gz", "url": "jaspe-1.2.0-x86_64-pc-windows-msvc.tar.gz", "sha256": "…64 hex characters…" }
      ]
    }
  ]
}
```

Relative asset URLs resolve against the manifest's location (a directory or a URL), so a release can be a folder on a file server or a network share.

Safety: the asset must match this machine's architecture and OS and be a `.tar.gz`; a SHA-256 is **required** (from the manifest, the GitHub asset digest, or a `<asset>.sha256` file next to it) and an archive that does not match is discarded; the extracted binary must run `--version` successfully before it replaces the current one. The running executable is renamed to `jaspe.old`, the new one moved in, and the old one restored if anything fails; leftovers are cleaned on the next run.

## Doctor

`jaspe doctor` runs read-only checks and prints a pass/warn/fail line per item with a fix for each problem:

- Jaspe: version, home directory writable, global config valid, cache readable.
- Tools: git (required), Node, npm, Cargo, Python, Docker, rustup, and the `wasm32-wasip1` target (needed to build plugins). Missing optional tools are warnings.
- Extensions: installed templates and plugins (damaged files, incompatible versions, integrity mismatches, permissions waiting for approval).
- Workspace: missing or moved projects in the active workspace.
- Project: `jaspe.toml` problems, missing required environment variables.
- `--online`: reachability of github.com.

The exit code is 1 when any check fails and 0 otherwise (warnings do not fail), so `jaspe doctor` works in CI. `--json` lists every check with group, name, status, detail and fix.
