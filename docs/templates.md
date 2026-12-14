# Templates

A template is a directory with a `template.toml` and the files to generate. Jaspe ships three project templates and six plugin templates inside the binary; you can install more from a directory, GitHub, any git remote or an archive.

## Using templates

```sh
jaspe template list                       # built-in and installed, with kind and version
jaspe template list --kind plugin
jaspe template info rust-api              # description, version, variables and their defaults
jaspe create billing --template rust-api --var port=8080 --var use_docker=true
jaspe create billing -t rust-api --dry-run   # list the files without writing anything
```

`jaspe create` never overwrites anything. If the target directory exists and has files, it stops with exit code 8; `--force` only allows generating into a non-empty directory when no generated file would replace an existing one. Names are validated (letters, digits, `-`, `_`, `.`; no path separators), and a failed render leaves nothing behind: files are generated in a staging directory and moved into place at the end.

Without `--no-interactive`, missing variables are asked for with their defaults. With it, a variable without a default that was not given with `--var` is an error (exit code 2).

### Built-in project templates

| Template | Generates |
| --- | --- |
| `next` | Next.js (App Router, TypeScript) with a health route, Vitest, optional Dockerfile |
| `react` | Vite + React + TypeScript with Vitest, an nginx Dockerfile and an archive deploy target |
| `rust-api` | axum JSON API with an in-memory store, graceful shutdown, integration tests that call the router directly, optional Dockerfile |

Each includes `jaspe.toml` with useful tasks (`check`, `test`, `lint`), a README and a `.gitignore`.

### Built-in plugin templates

`basic`, `rust-command`, `http-integration`, `github`, `filesystem`, `custom`: see [plugins.md](plugins.md#plugin-templates). They are used with `jaspe create plugin <name> --template <t>`.

## Installing templates

```sh
jaspe template install ./my-template
jaspe template install github:acme/templates            # default branch
jaspe template install github:acme/templates#v2         # tag, branch or commit
jaspe template install git+https://git.example.com/acme/templates.git#main
jaspe template install https://example.com/templates/service.tar.gz
jaspe template update service                           # or without a name for all
jaspe template remove service
```

Installation validates the template first and refuses invalid ones. Installed templates are copied into the Jaspe home together with metadata recording where they came from, so `update` re-fetches from the same place, compares versions and replaces the files atomically. Downloads go through the cache: repeated installs within the TTL need no network, and `cache.offline = true` forbids network access entirely.

A template that shares a name with a built-in one cannot be installed or removed; built-ins are never modified.

## Writing a template

```text
my-template/
  template.toml
  README.md.tmpl
  package.json.tmpl
  src/{{ package_name }}.ts.tmpl
  static/logo.png
  .gitignore
```

### template.toml

```toml
[template]
name = "service"
version = "1.0.0"
description = "A service with optional Docker support"
kind = "project"
authors = ["Ada <ada@example.com>"]
tags = ["rust", "api"]
min_jaspe = ">=0.1.0"
homepage = "https://example.com/service-template"

[[variables]]
name = "region"
prompt = "Deployment region"
kind = "choice"
choices = ["eu", "us"]
default = "eu"

[[variables]]
name = "owner_email"
validate = "email"
required = true

[[variables]]
name = "use_docker"
prompt = "Include a Dockerfile?"
kind = "bool"
default = "false"

[files]
ignore = ["*.draft", "notes/**"]
executable = ["scripts/*.sh"]

[[conditional]]
when = "use_docker"
paths = ["Dockerfile*", ".dockerignore"]

[hooks]
post_create = ["npm install"]
```

| Section | Key | Meaning |
| --- | --- | --- |
| `[template]` | `name`, `version` | Required. The name follows project naming rules; the version is semver |
| | `kind` | `project` (default) or `plugin` |
| | `min_jaspe` | A semver requirement; installation and creation fail on older versions of Jaspe |
| `[[variables]]` | `name` | An identifier. The names `name`, `package_name`, `author`, `email`, `description`, `year` and `jaspe_version` are built in and cannot be redefined |
| | `kind` | `string` (default), `bool` or `choice` (requires `choices`) |
| | `default`, `prompt`, `required`, `ask` | `ask = false` uses the default without prompting |
| | `validate` | `project_name`, `identifier`, `email` or `non_empty` |
| `[files]` | `ignore` | Globs of files that are never generated |
| | `executable` | Globs of files that get the executable bit on Unix |
| `[[conditional]]` | `when`, `paths` | Generate these globs only when the boolean variable `when` is true |
| `[hooks]` | `post_create` | Commands run in the new project, after asking |

### Rendering

- Files whose name ends in `.tmpl` are rendered and the suffix is removed. Everything else is copied byte for byte, so binary assets are safe.
- Path segments are rendered too: `src/{{ package_name }}.ts.tmpl`.
- `{{ variable }}` inserts a value. Filters are applied with `|`: `lower`, `upper`, `kebab`, `snake`, `pascal`, `camel`, `title`, `screaming`, `trim`, for example `{{ name | pascal }}`.
- `\{{` produces a literal `{{`. A `{{` that does not start a valid expression (such as `${{ secrets.TOKEN }}` in a GitHub workflow, written `$\{{ secrets.TOKEN }}` in a template) is left alone.
- Referencing an undefined variable or an unknown filter is an error that names the file and line, and `jaspe template validate` finds these before you publish.

### Built-in variables

| Variable | Value |
| --- | --- |
| `name` | The project name as given |
| `package_name` | `name` in kebab-case, safe for package manifests |
| `author`, `email` | From `jaspe config` (`user.name`, `user.email`) |
| `description` | `--description`, or asked |
| `year` | The current year |
| `jaspe_version` | The version of Jaspe doing the generation |

### Hooks

Hooks are shell commands in `post_create`. Because they run code from the template, Jaspe lists them and asks before running; `--run-hooks` approves them in advance and `--no-hooks` skips them. Under `--no-interactive` they do not run unless `--run-hooks` is given. A failing hook is reported as a warning and listed under "Next steps" so you can run it by hand; the generated project is kept.

### Validating

```sh
jaspe template validate ./my-template
```

Parses the manifest and renders every file with sample values (both with boolean variables on and off), which finds undefined variables, unknown filters, invalid generated file names, files that are not valid UTF-8 text and path escapes. A missing description, a template that produces no files and declared hooks are reported as warnings; errors exit with code 1.
