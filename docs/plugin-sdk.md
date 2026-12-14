# Plugin protocol and SDK

## Execution contract

Jaspe starts the module's `_start` export (a WASI preview 1 command). The plugin:

1. reads **one JSON request** from standard input until EOF,
2. does its work,
3. writes **one JSON response** to standard output and returns from `_start` (or calls `proc_exit(0)`).

Standard error is captured and shown with `-v` and when the plugin fails; it is never mixed into the result. A non-zero exit, a trap, output that is not valid JSON or exceeds the limit, or exceeding the timeout or memory limit are reported to the user as plugin failures (exit code 7), with the tail of the plugin's stderr.

An empty standard output counts as success with no output.

### Request

```json
{
  "protocol": 1,
  "jaspe_version": "0.1.0",
  "plugin": "my-tool",
  "command": "hello",
  "args": ["Ada", "--shout"],
  "config": { "greeting": "Hello" },
  "project": {
    "name": "my-app",
    "root": "/project",
    "config": null
  },
  "env": { "GITHUB_TOKEN": "…" },
  "interactive": true,
  "color": true
}
```

| Field | Meaning |
| --- | --- |
| `protocol` | Contract version. Plugins should refuse versions they do not understand |
| `command`, `args` | The command and the raw arguments after it |
| `config` | The plugin's `[plugins.<name>]` table from `jaspe.toml` merged with the defaults from `[[options]]`, already validated. The project's table is only read when `project_config` is `plugin` or `full` and was granted; otherwise `config` holds just the defaults |
| `project` | `null` outside a project. `root` is the mount point (`/project`) for granted directories; `config` holds the full `jaspe.toml` only when `project_config = "full"` was granted |
| `env` | Only the granted variable names that are set |
| `interactive`, `color` | Whether the user can be prompted and whether output is shown with colour. Plugins cannot prompt through Jaspe; these are hints |

### Response

```json
{
  "ok": true,
  "message": "Greeted Ada",
  "blocks": [
    { "kind": "text", "text": "HELLO, ADA!" },
    { "kind": "success", "text": "done" },
    { "kind": "warning", "text": "careful" },
    { "kind": "table", "headers": ["name", "size"], "rows": [["a.txt", "12"]] },
    { "kind": "keyvalue", "title": "Context", "items": [{ "key": "project", "value": "my-app" }] },
    { "kind": "list", "title": "Files", "items": ["a.txt", "b.txt"] },
    { "kind": "json", "value": { "any": "value" } }
  ],
  "data": { "machine": "readable" }
}
```

A failure:

```json
{
  "ok": false,
  "error": {
    "code": "missing_argument",
    "message": "the <name> argument is required",
    "hint": "see `jaspe plugin info my-tool` for the command usage"
  }
}
```

| Field | Rules |
| --- | --- |
| `ok` | Defaults to `true`. When `false`, `error` is required |
| `message` | One-line summary, printed first |
| `blocks` | Rendered by Jaspe in order, with its own colours and tables, so every plugin looks native. Unknown block kinds are rejected |
| `data` | Arbitrary JSON, included in `--json` output |
| `error.code` | A short machine-readable identifier |
| `error.hint` | Optional next step shown under the message |

## Host functions

Imported from the module `jaspe_host`. All pointers refer to the plugin's linear memory.

| Function | Signature | Behaviour |
| --- | --- | --- |
| `http_request` | `(ptr: i32, len: i32) -> i32` | Sends the JSON request at `ptr..ptr+len` and returns the length of the JSON envelope now waiting in the host buffer, or `-1` if the memory range was invalid |
| `http_response_read` | `(ptr: i32, len: i32) -> i32` | Copies up to `len` bytes of the pending envelope to `ptr`, returns the number copied (0 when drained), or `-1` on error |
| `log` | `(level: i32, ptr: i32, len: i32)` | Records a log line (`0` debug, `1` info, `2` warn, `3` error). At most 500 lines per run; shown with `-v` |

HTTP request (`method` defaults to `GET`; allowed: GET, POST, PUT, PATCH, DELETE, HEAD):

```json
{ "method": "POST", "url": "https://api.example.com/items", "headers": { "authorization": "Bearer …" }, "body": "{\"a\":1}" }
```

Envelope returned:

```json
{ "ok": true, "status": 200, "headers": { "content-type": "application/json" }, "body": "…" }
{ "ok": false, "error": "network access to `evil.example` is not permitted for this plugin" }
```

A denied permission is an `ok: false` envelope, not a trap, so plugins can report it clearly. Limits: request body 8 MiB, response body 16 MiB (a larger response is an error), 64 requests per run, 30 s per request and never beyond the plugin's own timeout. Only `http` and `https` URLs are accepted.

## The Rust SDK

Generated projects contain `src/sdk.rs`, a single dependency-light file (`serde`, `serde_json`) that implements the contract. The same file compiles natively, where it is used by unit tests, and for `wasm32-wasip1`, where it calls the host functions.

```rust
use sdk::{Failure, Output, Request, Result};

pub fn handle(request: &Request) -> Result<Output> {
    match request.command.as_str() {
        "hello" => {
            let args = request.args();
            let who = args.get(0).unwrap_or("world");
            let greeting = request.config_str("greeting").unwrap_or("Hello");
            Ok(Output::new()
                .message(format!("Greeted {who}"))
                .success(format!("{greeting}, {who}!")))
        }
        other => Err(Failure::new("unknown_command", format!("no command `{other}`"))),
    }
}

pub fn run() {
    sdk::serve(handle);
}
```

`src/main.rs` is `fn main() { plugin::run(); }`.

| Item | Purpose |
| --- | --- |
| `Request` | The decoded request. Helpers: `args()`, `config_str/bool/i64(key)`, `project_path(relative)` (maps to `/project/…`), `for_test(command, &[args])`, `with_config(json)`, `with_env(key, value)` |
| `Args` | Splits raw arguments: `positional()`, `get(i)`, `require(i, "name")` (returns a failure with a hint), `option("name")` for `--name value` or `--name=value`, `flag("name")` |
| `Output` | Builder: `message`, `text`, `success`, `warning`, `table(headers, rows)`, `key_values(title, items)`, `list(title, items)`, `json`, `data`. Inspect results in tests with `blocks()`, `message_text()`, `data_value()` |
| `Failure` | `Failure::new(code, message).with_hint(hint)`. Converts from `std::io::Error` and `serde_json::Error` |
| `Transport`, `HttpRequest`, `HttpResponse` | `HttpRequest::get(url)`, `post(url, body)`, `header(name, value)`; `HostTransport` sends through Jaspe. Implement `Transport` with a mock to test HTTP logic natively |
| `log(level, message)` | Host log (stderr when running natively) |
| `serve(handler)` | Reads the request, checks the protocol version, calls the handler and writes the response. A handler error is turned into a failure response |

Build and test:

```sh
cargo test                                      # native
cargo build --release --target wasm32-wasip1    # the module Jaspe loads
```

The release profile in generated projects (`opt-level = "s"`, LTO, `panic = "abort"`, stripped) keeps modules small.

## Testing a plugin without the CLI

Because handlers are plain functions, most behaviour is tested natively:

```rust
#[test]
fn greets() {
    let request = Request::for_test("hello", &["Ada"]).with_config(json!({ "greeting": "Hi" }));
    let output = plugin::handle(&request).unwrap();
    assert_eq!(output.message_text(), Some("Greeted Ada"));
}
```

For end-to-end checks, install the built module into an isolated home:

```sh
JASPE_HOME=$(mktemp -d) jaspe plugin install . --yes
JASPE_HOME=… jaspe my-tool hello Ada
```
