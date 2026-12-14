use std::collections::BTreeMap;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use jaspe_utils::fs::{canonicalize, ensure_dir, is_within};
use serde::{Deserialize, Serialize};
use wasmtime::{
    Caller, Config, Engine, Extern, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
};
use wasmtime_wasi::p1::{WasiP1Ctx, add_to_linker_sync};
use wasmtime_wasi::p2::pipe::{MemoryInputPipe, MemoryOutputPipe};
use wasmtime_wasi::{FsPerms, I32Exit, WasiCtxBuilder};

use crate::error::{PluginError, PluginResult};
use crate::manifest::PluginManifest;
use crate::permissions::{Capabilities, plan_mounts};
use crate::protocol::{Request, Response};

pub const HOST_MODULE: &str = "jaspe_host";
pub const WASI_MODULE: &str = "wasi_snapshot_preview1";
pub const HOST_FUNCTIONS: [&str; 3] = ["http_request", "http_response_read", "log"];

const MAX_GUEST_READ: usize = 8 * 1024 * 1024;
const MAX_HTTP_REQUEST_BODY: usize = 8 * 1024 * 1024;
const MAX_HTTP_RESPONSE_BODY: u64 = 16 * 1024 * 1024;
const MAX_HTTP_CALLS: u32 = 64;
const MAX_LOG_ENTRIES: usize = 500;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub manifest: PluginManifest,
    pub wasm: PathBuf,
    pub effective: Capabilities,
    pub project_root: Option<PathBuf>,
    pub request: Request,
}

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub plugin: String,
    pub response: Response,
    pub logs: Vec<LogEntry>,
    pub stderr: String,
    pub duration: Duration,
    pub exit_status: i32,
    pub notes: Vec<String>,
}

impl RunOutcome {
    pub fn check(self) -> PluginResult<RunOutcome> {
        if self.response.ok {
            return Ok(self);
        }
        let error = self.response.error.clone().unwrap_or_default();
        Err(PluginError::Failed {
            plugin: self.plugin,
            code: error.code,
            message: error.message,
            hint: error.hint,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub imports: Vec<String>,
    pub exports_start: bool,
    pub exports_memory: bool,
}

struct State {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
    network: Capabilities,
    http_buffer: Vec<u8>,
    http_calls: u32,
    deadline: Instant,
    logs: Vec<LogEntry>,
}

#[derive(Debug, Default)]
pub struct PluginHost;

fn runtime_error(err: impl std::fmt::Display) -> PluginError {
    PluginError::Runtime(err.to_string())
}

fn build_engine() -> PluginResult<Engine> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    config.max_wasm_stack(1024 * 1024);
    Engine::new(&config).map_err(runtime_error)
}

impl PluginHost {
    pub fn new() -> Self {
        PluginHost
    }

    pub fn inspect_module(&self, bytes: &[u8]) -> Result<ModuleInfo, String> {
        let engine = build_engine().map_err(|e| e.to_string())?;
        let module = Module::new(&engine, bytes)
            .map_err(|err| format!("not a valid WebAssembly module: {err}"))?;
        let mut imports = Vec::new();
        for import in module.imports() {
            let module_name = import.module();
            let allowed = match module_name {
                WASI_MODULE => true,
                HOST_MODULE => HOST_FUNCTIONS.contains(&import.name()),
                _ => false,
            };
            if !allowed {
                return Err(format!(
                    "the module imports `{module_name}::{}`, which Jaspe does not provide; only `{WASI_MODULE}` and `{HOST_MODULE}` are available",
                    import.name()
                ));
            }
            imports.push(format!("{module_name}::{}", import.name()));
        }
        let exports_start = module
            .exports()
            .any(|e| e.name() == "_start" && e.ty().func().is_some());
        let exports_memory = module
            .exports()
            .any(|e| e.name() == "memory" && e.ty().memory().is_some());
        if !exports_start {
            return Err("the module does not export a `_start` function; build it as a binary for wasm32-wasip1".to_string());
        }
        if !exports_memory {
            return Err("the module does not export its linear memory".to_string());
        }
        Ok(ModuleInfo {
            imports,
            exports_start,
            exports_memory,
        })
    }

    pub fn run(&self, invocation: &Invocation) -> PluginResult<RunOutcome> {
        match catch_unwind(AssertUnwindSafe(|| self.run_guarded(invocation))) {
            Ok(result) => result,
            Err(_) => Err(PluginError::Runtime(format!(
                "the WebAssembly runtime panicked while running `{}`",
                invocation.manifest.name()
            ))),
        }
    }

    fn run_guarded(&self, invocation: &Invocation) -> PluginResult<RunOutcome> {
        let name = invocation.manifest.name().to_string();
        let limits = &invocation.manifest.limits;
        let started = Instant::now();
        let engine = build_engine()?;
        let module =
            Module::from_file(&engine, &invocation.wasm).map_err(|err| PluginError::Invalid {
                path: invocation.wasm.clone(),
                message: format!("the module could not be loaded: {err}"),
            })?;

        let mut request = invocation.request.clone();
        request
            .env
            .retain(|key, _| invocation.effective.env_covered(key));
        let request_bytes = serde_json::to_vec(&request).map_err(runtime_error)?;

        let stdout_pipe = MemoryOutputPipe::new(limits.max_output_bytes());
        let stderr_pipe = MemoryOutputPipe::new(limits.max_output_bytes().min(256 * 1024));
        let mut notes = Vec::new();

        let mut builder = WasiCtxBuilder::new();
        builder
            .stdin(MemoryInputPipe::new(request_bytes))
            .stdout(stdout_pipe.clone())
            .stderr(stderr_pipe.clone())
            .arg(&name);
        for (key, value) in &request.env {
            builder.env(key, value);
        }
        if let Some(root) = &invocation.project_root {
            self.attach_mounts(&mut builder, root, &invocation.effective, &mut notes)?;
        }
        let wasi = builder.build_p1();

        let timeout = limits.timeout();
        let state = State {
            wasi,
            limits: StoreLimitsBuilder::new()
                .memory_size(limits.memory_bytes())
                .instances(1)
                .memories(1)
                .tables(8)
                .trap_on_grow_failure(true)
                .build(),
            network: invocation.effective.clone(),
            http_buffer: Vec::new(),
            http_calls: 0,
            deadline: started + timeout,
            logs: Vec::new(),
        };
        let mut store = Store::new(&engine, state);
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(1);
        store.epoch_deadline_trap();

        let mut linker: Linker<State> = Linker::new(&engine);
        add_to_linker_sync(&mut linker, |state: &mut State| &mut state.wasi)
            .map_err(runtime_error)?;
        define_host_functions(&mut linker)?;

        let instance =
            linker
                .instantiate(&mut store, &module)
                .map_err(|err| PluginError::Trapped {
                    plugin: name.clone(),
                    message: format!("instantiation failed: {}", err.root_cause()),
                    logs: String::new(),
                })?;
        let start = instance
            .get_typed_func::<(), ()>(&mut store, "_start")
            .map_err(|err| PluginError::Invalid {
                path: invocation.wasm.clone(),
                message: format!("no usable `_start` export: {err}"),
            })?;

        let timed_out = Arc::new(AtomicBool::new(false));
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let watchdog = {
            let engine = engine.clone();
            let timed_out = Arc::clone(&timed_out);
            thread::spawn(move || {
                if matches!(
                    stop_rx.recv_timeout(timeout),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    timed_out.store(true, Ordering::SeqCst);
                    engine.increment_epoch();
                }
            })
        };
        let result = start.call(&mut store, ());
        drop(stop_tx);
        let _ = watchdog.join();

        let stderr = String::from_utf8_lossy(&stderr_pipe.contents()).into_owned();
        let logs = std::mem::take(&mut store.data_mut().logs);
        let mut exit_status = 0;
        if let Err(err) = result {
            if let Some(exit) = err.downcast_ref::<I32Exit>() {
                exit_status = exit.0;
            } else if timed_out.load(Ordering::SeqCst)
                || err.downcast_ref::<Trap>() == Some(&Trap::Interrupt)
            {
                return Err(PluginError::Timeout {
                    plugin: name,
                    seconds: limits.timeout_secs,
                });
            } else {
                let message = trap_message(
                    &err.root_cause().to_string(),
                    limits.max_output_kb,
                    limits.memory_mb,
                );
                return Err(PluginError::Trapped {
                    plugin: name,
                    message,
                    logs: tail(&stderr, 20),
                });
            }
        }

        let output = stdout_pipe.contents();
        let response = match Response::parse(&output) {
            Ok(response) => response,
            Err(_) if exit_status != 0 && output.is_empty() => Response::failure(
                "exit",
                format!("the plugin exited with status {exit_status}"),
            ),
            Err(message) => {
                return Err(PluginError::BadResponse {
                    plugin: name,
                    message,
                });
            }
        };
        let response = if exit_status != 0 && response.ok {
            let mut failed = response;
            failed.ok = false;
            failed.error = Some(crate::protocol::ErrorInfo {
                code: "exit".to_string(),
                message: format!("the plugin exited with status {exit_status}"),
                hint: None,
            });
            failed
        } else {
            response
        };

        Ok(RunOutcome {
            plugin: name,
            response,
            logs,
            stderr,
            duration: started.elapsed(),
            exit_status,
            notes,
        })
    }

    fn attach_mounts(
        &self,
        builder: &mut WasiCtxBuilder,
        root: &std::path::Path,
        effective: &Capabilities,
        notes: &mut Vec<String>,
    ) -> PluginResult<()> {
        let canonical_root = canonicalize(root)?;
        for mount in plan_mounts(&canonical_root, effective) {
            if !mount.host.exists() {
                if mount.writable {
                    ensure_dir(&mount.host)?;
                } else {
                    notes.push(format!(
                        "skipped `{}` because it does not exist",
                        mount.guest
                    ));
                    continue;
                }
            }
            let resolved = canonicalize(&mount.host)?;
            if !is_within(&resolved, &canonical_root)? {
                notes.push(format!(
                    "skipped `{}` because it resolves outside the project",
                    mount.guest
                ));
                continue;
            }
            let perms = if mount.writable {
                FsPerms::ReadWrite
            } else {
                FsPerms::ReadOnly
            };
            builder
                .preopened_dir(&resolved, &mount.guest, perms)
                .map_err(|err| {
                    PluginError::Runtime(format!("could not mount `{}`: {err}", mount.guest))
                })?;
        }
        Ok(())
    }
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

fn trap_message(raw: &str, max_output_kb: u64, memory_mb: u64) -> String {
    if raw.contains("beyond capacity") {
        return format!("it wrote more than the allowed {max_output_kb} KB of output");
    }
    if raw.contains("forcing a memory growth failure") || raw.contains("memory minimum size") {
        return format!("it exceeded its {memory_mb} MB memory limit");
    }
    raw.lines()
        .next()
        .unwrap_or("the module trapped")
        .trim()
        .to_string()
}

fn guest_memory(caller: &mut Caller<'_, State>) -> Option<wasmtime::Memory> {
    match caller.get_export("memory") {
        Some(Extern::Memory(memory)) => Some(memory),
        _ => None,
    }
}

fn read_guest(caller: &mut Caller<'_, State>, ptr: i32, len: i32) -> Option<Vec<u8>> {
    let memory = guest_memory(caller)?;
    let start = usize::try_from(ptr).ok()?;
    let length = usize::try_from(len).ok()?;
    if length > MAX_GUEST_READ {
        return None;
    }
    let end = start.checked_add(length)?;
    memory.data(&*caller).get(start..end).map(<[u8]>::to_vec)
}

fn define_host_functions(linker: &mut Linker<State>) -> PluginResult<()> {
    linker
        .func_wrap(
            HOST_MODULE,
            "http_request",
            |mut caller: Caller<'_, State>, ptr: i32, len: i32| -> i32 {
                let Some(bytes) = read_guest(&mut caller, ptr, len) else {
                    return -1;
                };
                let response = {
                    let state = caller.data_mut();
                    perform_http(state, &bytes)
                };
                let encoded = serde_json::to_vec(&response).unwrap_or_else(|_| {
                    br#"{"ok":false,"error":"the response could not be encoded"}"#.to_vec()
                });
                let length = encoded.len().min(i32::MAX as usize) as i32;
                caller.data_mut().http_buffer = encoded;
                length
            },
        )
        .map_err(runtime_error)?;
    linker
        .func_wrap(
            HOST_MODULE,
            "http_response_read",
            |mut caller: Caller<'_, State>, ptr: i32, len: i32| -> i32 {
                let Some(memory) = guest_memory(&mut caller) else {
                    return -1;
                };
                let Ok(start) = usize::try_from(ptr) else {
                    return -1;
                };
                let Ok(capacity) = usize::try_from(len) else {
                    return -1;
                };
                let take = capacity.min(caller.data().http_buffer.len());
                let chunk: Vec<u8> = caller.data_mut().http_buffer.drain(..take).collect();
                if memory.write(&mut caller, start, &chunk).is_err() {
                    return -1;
                }
                take as i32
            },
        )
        .map_err(runtime_error)?;
    linker
        .func_wrap(
            HOST_MODULE,
            "log",
            |mut caller: Caller<'_, State>, level: i32, ptr: i32, len: i32| {
                let Some(bytes) = read_guest(&mut caller, ptr, len) else {
                    return;
                };
                let state = caller.data_mut();
                if state.logs.len() >= MAX_LOG_ENTRIES {
                    return;
                }
                let level = match level {
                    0 => "debug",
                    1 => "info",
                    2 => "warn",
                    _ => "error",
                };
                state.logs.push(LogEntry {
                    level: level.to_string(),
                    message: String::from_utf8_lossy(&bytes).trim_end().to_string(),
                });
            },
        )
        .map_err(runtime_error)?;
    Ok(())
}

#[derive(Debug, Deserialize)]
struct HttpRequest {
    #[serde(default = "default_method")]
    method: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
}

fn default_method() -> String {
    "GET".to_string()
}

#[derive(Debug, Serialize)]
struct HttpResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headers: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl HttpResponse {
    fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            status: None,
            headers: None,
            body: None,
            error: Some(message.into()),
        }
    }
}

fn perform_http(state: &mut State, raw: &[u8]) -> HttpResponse {
    state.http_calls += 1;
    if state.http_calls > MAX_HTTP_CALLS {
        return HttpResponse::error(format!(
            "more than {MAX_HTTP_CALLS} HTTP requests in one run"
        ));
    }
    let request: HttpRequest = match serde_json::from_slice(raw) {
        Ok(request) => request,
        Err(err) => return HttpResponse::error(format!("invalid request: {err}")),
    };
    let url = match reqwest::Url::parse(&request.url) {
        Ok(url) => url,
        Err(err) => return HttpResponse::error(format!("invalid URL `{}`: {err}", request.url)),
    };
    if !matches!(url.scheme(), "http" | "https") {
        return HttpResponse::error(format!(
            "scheme `{}` is not allowed; use http or https",
            url.scheme()
        ));
    }
    let Some(host) = url.host_str() else {
        return HttpResponse::error("the URL has no host");
    };
    if !state.network.network_covered(host) {
        return HttpResponse::error(format!(
            "network access to `{host}` is not permitted for this plugin"
        ));
    }
    let method = match request.method.to_ascii_uppercase().as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "PATCH" => reqwest::Method::PATCH,
        "DELETE" => reqwest::Method::DELETE,
        "HEAD" => reqwest::Method::HEAD,
        other => return HttpResponse::error(format!("method `{other}` is not supported")),
    };
    if request
        .body
        .as_ref()
        .is_some_and(|b| b.len() > MAX_HTTP_REQUEST_BODY)
    {
        return HttpResponse::error("the request body is too large");
    }
    let remaining = state.deadline.saturating_duration_since(Instant::now());
    let timeout = remaining.min(HTTP_TIMEOUT);
    if timeout.is_zero() {
        return HttpResponse::error("the plugin ran out of time");
    }

    thread::scope(|scope| {
        scope
            .spawn(|| execute_request(method, url, &request, timeout))
            .join()
            .unwrap_or_else(|_| HttpResponse::error("the HTTP client failed unexpectedly"))
    })
}

fn execute_request(
    method: reqwest::Method,
    url: reqwest::Url,
    request: &HttpRequest,
    timeout: Duration,
) -> HttpResponse {
    let client = match reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(concat!("jaspe-plugin-host/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(err) => return HttpResponse::error(format!("could not create the HTTP client: {err}")),
    };
    let mut builder = client.request(method, url);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = &request.body {
        builder = builder.body(body.clone());
    }
    let response = match builder.send() {
        Ok(response) => response,
        Err(err) => return HttpResponse::error(format!("request failed: {err}")),
    };
    let status = response.status().as_u16();
    let headers: BTreeMap<String, String> = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|v| (name.as_str().to_ascii_lowercase(), v.to_string()))
        })
        .collect();
    let mut body = Vec::new();
    if let Err(err) = response
        .take(MAX_HTTP_RESPONSE_BODY + 1)
        .read_to_end(&mut body)
    {
        return HttpResponse::error(format!("reading the response failed: {err}"));
    }
    if body.len() as u64 > MAX_HTTP_RESPONSE_BODY {
        return HttpResponse::error("the response body is too large");
    }
    HttpResponse {
        ok: true,
        status: Some(status),
        headers: Some(headers),
        body: Some(String::from_utf8_lossy(&body).into_owned()),
        error: None,
    }
}
