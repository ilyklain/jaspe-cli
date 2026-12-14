# Exit codes and error format

| Code | Category | Meaning |
| --- | --- | --- |
| 0 | | Success |
| 1 | error | Anything not covered below, including failed checks in `jaspe doctor` |
| 2 | usage error | Bad arguments, a missing confirmation in `--no-interactive` mode, an unsafe path |
| 3 | configuration error | `jaspe.toml` or `config.toml` is invalid, a required variable is missing, an invalid plugin or template manifest |
| 4 | not found | No `jaspe.toml`, unknown task, template, plugin, workspace or project |
| 5 | process failed | A command started by Jaspe (task, dev, build, hook, git) exited non-zero |
| 6 | network error | A download failed, a host was unreachable, or offline mode blocked a download |
| 7 | plugin error | A plugin crashed, timed out, exceeded a limit, was denied a permission, returned an error or tampering was detected |
| 8 | conflict | The target already exists (project directory, installed template or plugin, workspace project) |
| 101 | internal | A bug: Jaspe panicked |
| 130 | cancelled | The user declined a prompt or pressed Ctrl+C |

## Format

Errors go to standard error:

```text
x task `secnod` not found
  hint: did you mean `second`? list tasks with `jaspe run`
```

The first line says what failed; the `hint:` line, when present, says what to do next. Add `-v` to see the chain of underlying causes and `-vv` for debug logs. `JASPE_LOG=debug` enables logs without changing other output.

With `--json`, command results go to standard output as JSON; errors still go to standard error as text, and the exit code is authoritative.
