# Configuration

Jaspe reads two files, both TOML, both with a `schema_version`:

| File | Scope | Location |
| --- | --- | --- |
| `jaspe.toml` | One project | The project root. Jaspe looks in the current directory and its parents |
| `config.toml` | The user | `<jaspe home>/config.toml` (`jaspe config path` prints it) |

Unknown keys are rejected with a message naming the key, so typos never go unnoticed. `jaspe config set` validates before it writes and leaves the file untouched when the change would be invalid.

## jaspe.toml

```toml
schema_version = 1

[project]
name = "my-app"
version = "1.2.0"
description = "What it does"
authors = ["Ada <ada@example.com>"]
template = "next"

[dev]
command = "npm run dev"

[build]
task = "bundle"
output = "dist"

[tasks.lint]
command = "npm run lint"
description = "Lint the sources"

[tasks.bundle]
command = "npm run build"
depends = ["lint"]
cwd = "web"
env = { NODE_ENV = "production" }
profile = "production"
timeout = "10m"
shell = ["bash", "-c"]

[env]
file = ".env"
required = ["API_URL"]

[env.profiles.production]
API_URL = "https://api.example.com"

[clean]
paths = ["dist", ".cache"]
deps = ["node_modules"]
preserve = ["dist/keep.txt"]

[deploy]
default = "site"
build_first = true

[deploy.targets.site]
provider = "local"
source = "dist"
destination = "/var/www/site"
keep_backups = 3

[plugins.my-plugin]
level = 3
```

### `[project]`

| Key | Type | Notes |
| --- | --- | --- |
| `name` | string | Required for `jaspe init`; shown in `inspect` and used by deploy artifacts |
| `version`, `description`, `authors` | | Informational; templates fill them in |
| `template` | string | The template the project was created from |

### `[dev]` and `[build]`

| Key | Notes |
| --- | --- |
| `command` | Shell command to run |
| `task` | Name of a `[tasks.*]` entry to run instead (and its dependencies). Use either `command` or `task` |
| `output` | Directory the build produces (used by `clean` and as the default deploy source) |

When neither key is set, Jaspe falls back to the command it detected for the project (for example `npm run dev`, `cargo run`). `jaspe dev --dry-run` shows what would run.

### `[tasks.<name>]`

A task is either a string (`lint = "npm run lint"`) or a table.

| Key | Default | Notes |
| --- | --- | --- |
| `command` | required | Run through the shell. Arguments after `--` on the command line are appended |
| `description` | | Shown in `jaspe run` |
| `cwd` | project root | Project-relative; a path that leaves the project is rejected |
| `env` | `{}` | Extra variables for this task |
| `depends` | `[]` | Tasks that run first, in order. Cycles and unknown names are rejected when the file loads |
| `profile` | active profile | Environment profile to apply |
| `shell` | `cli.shell`, then the platform default | Program and flags, e.g. `["pwsh", "-Command"]` |
| `timeout` | none | `30s`, `10m`, `1h` |

Task names start with a letter or digit and may contain letters, digits, `-`, `_`, `:` and `.`.

### `[env]`

| Key | Notes |
| --- | --- |
| `file` | dotenv file loaded for every task. Ignored when it does not exist; it must stay inside the project |
| `required` | Names that must be defined; `jaspe env check` and `jaspe run` fail with exit code 3 when one is missing |
| `profiles.<name>` | Tables of values layered over the file; select one with `jaspe env use <name>` or `--env <name>`. A profile called `default` applies when none is selected |

Precedence, lowest to highest: process environment, env file, active profile, task `env`, `--set KEY=VALUE`.

### `[clean]`

| Key | Notes |
| --- | --- |
| `paths` | Extra build artifacts to remove (globs allowed). Detected artifacts such as `target`, `dist`, `.next`, `__pycache__` are included automatically |
| `deps` | Extra dependency directories removed only with `--deps` |
| `preserve` | Paths that are never removed, even when a pattern matches |

Every entry must stay inside the project. `jaspe clean` shows what it will remove and how much space that frees before it asks.

### `[deploy]`

| Key | Notes |
| --- | --- |
| `default` | Target used when `jaspe deploy` is called without a name |
| `build_first` | Run the build before deploying (`--no-build` overrides) |
| `targets.<name>.provider` | `local`, `archive` or `command` |
| `targets.<name>.source` | Directory to publish; defaults to `build.output` |
| `targets.<name>.destination` | `local`: directory to receive the files. `archive`: path ending in `.tar.gz` or `.tgz` (placeholders `{name}`, `{version}`, `{timestamp}`; default `dist/{name}-{timestamp}.tar.gz`) |
| `targets.<name>.command`, `cwd`, `env` | `command` provider: what to run, where, and with which variables |
| `targets.<name>.keep_backups` | `local`: how many previous deployments to keep (default 3) |

### `[plugins.<name>]`

Free-form settings for one plugin, validated against the `[[options]]` the plugin declares in its manifest. Plugins only see this table when their manifest requests `project_config = "plugin"` and you granted it.

## config.toml

```toml
schema_version = 1

[user]
name = "Ada Lovelace"
email = "ada@example.com"

[cli]
editor = "code"
shell = ["bash", "-c"]
color = "auto"
animation = true

[cache]
enabled = true
ttl = "7d"
max_size = "1GB"
offline = false

[update]
repository = "owner/repo"
source = "https://example.com/jaspe/releases.json"
prerelease = false
```

| Key | Default | Notes |
| --- | --- | --- |
| `user.name`, `user.email` | `$USERNAME` or `$USER` for the name, empty for the email | Fill the `{{ author }}` and `{{ email }}` template variables |
| `cli.editor` | `$EDITOR` | Used by `jaspe workspace open --editor` |
| `cli.shell` | `sh -c` / `cmd /C` | Shell for tasks and hooks |
| `cli.color` | `auto` | `auto`, `always`, `never`. `NO_COLOR` and `--no-color` always win |
| `cli.animation` | `true` | Animate the logo on the home screen. It only plays in an interactive, colour terminal; `jaspe config set cli.animation false` turns it off |
| `cache.enabled` | `true` | |
| `cache.ttl` | `7d` | Units: `s`, `m`, `h`, `d`, `w` |
| `cache.max_size` | `1GB` | Units: `B`, `KB`, `MB`, `GB`, `TB` |
| `cache.offline` | `false` | Use only cached data; network operations fail with exit code 6 |
| `update.repository` | `jaspe-cli/jaspe` | GitHub `owner/repo` that publishes releases. This default is a placeholder |
| `update.source` | | A release manifest (path or URL) that replaces GitHub |
| `update.prerelease` | `false` | Consider pre-releases |

Read and change values with `jaspe config get|set|unset` (add `--project` for `jaspe.toml`).

## Environment variables

| Variable | Effect |
| --- | --- |
| `JASPE_HOME` | Use this directory instead of the platform data directory |
| `JASPE_LOG` | `tracing` filter, e.g. `debug` or `jaspe_plugin=trace` |
| `JASPE_NO_INTERACTIVE` | Same as `--no-interactive` |
| `JASPE_ASCII` | Use the plain ASCII logo on the home screen |
| `NO_COLOR` | Disable colour |

## Migrations

`schema_version` identifies the layout of a file. When Jaspe reads a file with an older version it applies the registered migrations in memory and continues; `jaspe config migrate [--project]` writes the upgraded file to disk and lists the steps it applied. A file with a *newer* version than the binary understands is refused with a message to update Jaspe, instead of being misread. Migrations are listed in `crates/jaspe-config/src/migrate.rs`.
