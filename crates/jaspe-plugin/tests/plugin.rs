use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use jaspe_plugin::{
    Capabilities, InstallOptions, PluginError, PluginHost, PluginRegistry, PluginSource,
    RunContext, UpdateOutcome, pack_plugin,
};
use semver::Version;
use tempfile::TempDir;

const PRELUDE: &str = r#"
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (import "jaspe_host" "http_request" (func $http_request (param i32 i32) (result i32)))
  (import "jaspe_host" "http_response_read" (func $http_response_read (param i32 i32) (result i32)))
  (import "jaspe_host" "log" (func $log (param i32 i32 i32)))
  (memory (export "memory") 1)
"#;

fn wat_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn printer(json: &str) -> String {
    format!(
        r#"(module {PRELUDE}
  (data (i32.const 64) "{}")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 64))
    (i32.store (i32.const 4) (i32.const {}))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))"#,
        wat_string(json),
        json.len()
    )
}

fn manifest(name: &str, version: &str, extra: &str) -> String {
    format!(
        r#"[plugin]
name = "{name}"
version = "{version}"
description = "test plugin"

[compatibility]
jaspe = ">=0.1.0"

[entry]
kind = "wasm"
file = "plugin.wasm"

[[commands]]
name = "run"
description = "runs"

{extra}
"#
    )
}

fn write_plugin(dir: &Path, name: &str, version: &str, wat_text: &str, extra: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("plugin.toml"), manifest(name, version, extra)).unwrap();
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(wat_text).unwrap()).unwrap();
}

struct Env {
    _tmp: TempDir,
    root: PathBuf,
    registry: PluginRegistry,
    host: PluginHost,
}

impl Env {
    fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let registry =
            PluginRegistry::new(root.join("home/plugins"), root.join("home/plugins.toml"));
        Env {
            _tmp: tmp,
            root,
            registry,
            host: PluginHost::new(),
        }
    }

    fn source_dir(&self, label: &str) -> PathBuf {
        self.root.join("src").join(label)
    }

    fn install(&self, dir: &Path, granted: Capabilities) -> Result<String, PluginError> {
        let source = PluginSource::Dir(dir.to_path_buf());
        let prepared = self.registry.prepare(&source, None, false)?;
        let report = self.registry.install(
            &prepared,
            InstallOptions {
                granted,
                force: false,
                enabled: true,
            },
        )?;
        Ok(report.name)
    }

    fn run(&self, name: &str) -> Result<jaspe_plugin::RunOutcome, PluginError> {
        self.registry
            .run(&self.host, name, "run", vec![], &context())
    }
}

fn context() -> RunContext {
    RunContext {
        host_version: Version::new(0, 1, 0),
        project: None,
        interactive: false,
        color: false,
    }
}

fn install_wat(
    env: &Env,
    name: &str,
    wat_text: &str,
    extra: &str,
    granted: Capabilities,
) -> Result<(), PluginError> {
    let dir = env.source_dir(name);
    write_plugin(&dir, name, "1.0.0", wat_text, extra);
    env.install(&dir, granted).map(|_| ())
}

#[test]
fn runs_a_plugin_and_returns_structured_output() {
    let env = Env::new();
    let json = r#"{"message":"hello","blocks":[{"kind":"text","text":"hi"}],"data":{"n":1}}"#;
    install_wat(&env, "echo", &printer(json), "", Capabilities::default()).unwrap();
    let outcome = env.run("echo").unwrap();
    assert_eq!(outcome.response.message.as_deref(), Some("hello"));
    assert_eq!(outcome.response.blocks.len(), 1);
    assert_eq!(outcome.response.data.unwrap()["n"], 1);
}

#[test]
fn request_is_delivered_on_stdin() {
    let env = Env::new();
    let wat_text = format!(
        r#"(module {PRELUDE}
  (data (i32.const 2048) "{{\"message\":\"seen\"}}")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 1024))
    (i32.store (i32.const 4) (i32.const 512))
    (drop (call $fd_read (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
    (if (i32.ne (i32.load (i32.const 1024)) (i32.const 0x7270227b))
      (then (call $proc_exit (i32.const 3))))
    (i32.store (i32.const 0) (i32.const 2048))
    (i32.store (i32.const 4) (i32.const 18))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))"#
    );
    install_wat(&env, "reader", &wat_text, "", Capabilities::default()).unwrap();
    let outcome = env.run("reader").unwrap();
    assert_eq!(outcome.response.message.as_deref(), Some("seen"));
}

#[test]
fn traps_do_not_crash_the_host() {
    let env = Env::new();
    let wat_text = format!(r#"(module {PRELUDE} (func (export "_start") unreachable))"#);
    install_wat(&env, "crash", &wat_text, "", Capabilities::default()).unwrap();
    let err = env.run("crash").unwrap_err();
    assert!(matches!(err, PluginError::Trapped { .. }), "{err:?}");
    assert!(env.run("crash").is_err());
}

#[test]
fn infinite_loops_are_interrupted() {
    let env = Env::new();
    let wat_text = format!(r#"(module {PRELUDE} (func (export "_start") (loop $l (br $l))))"#);
    install_wat(
        &env,
        "spin",
        &wat_text,
        "[limits]\ntimeout_secs = 1\n",
        Capabilities::default(),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let err = env.run("spin").unwrap_err();
    assert!(
        matches!(err, PluginError::Timeout { seconds: 1, .. }),
        "{err:?}"
    );
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn memory_growth_is_limited() {
    let env = Env::new();
    let wat_text = format!(
        r#"(module {PRELUDE}
  (func (export "_start")
    (loop $l
      (drop (memory.grow (i32.const 16)))
      (br $l))))"#
    );
    install_wat(
        &env,
        "hog",
        &wat_text,
        "[limits]\nmemory_mb = 2\n",
        Capabilities::default(),
    )
    .unwrap();
    let err = env.run("hog").unwrap_err();
    let PluginError::Trapped { message, .. } = err else {
        panic!("expected a trap");
    };
    assert!(message.contains("memory"), "{message}");
}

#[test]
fn output_is_capped() {
    let env = Env::new();
    let wat_text = format!(
        r#"(module {PRELUDE}
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 0))
    (i32.store (i32.const 4) (i32.const 60000))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))"#
    );
    install_wat(
        &env,
        "loud",
        &wat_text,
        "[limits]\nmax_output_kb = 64\n",
        Capabilities::default(),
    )
    .unwrap();
    let err = env.run("loud").unwrap_err();
    assert!(
        matches!(
            err,
            PluginError::Trapped { .. } | PluginError::BadResponse { .. }
        ),
        "{err:?}"
    );
}

#[test]
fn garbage_output_is_a_bad_response() {
    let env = Env::new();
    install_wat(
        &env,
        "junk",
        &printer("this is not json"),
        "",
        Capabilities::default(),
    )
    .unwrap();
    assert!(matches!(
        env.run("junk").unwrap_err(),
        PluginError::BadResponse { .. }
    ));
}

#[test]
fn reported_errors_carry_code_and_hint() {
    let env = Env::new();
    let json = r#"{"ok":false,"error":{"code":"no_token","message":"token missing","hint":"set GITHUB_TOKEN"}}"#;
    install_wat(&env, "failing", &printer(json), "", Capabilities::default()).unwrap();
    let err = env.run("failing").unwrap_err();
    let PluginError::Failed {
        code,
        message,
        hint,
        ..
    } = err
    else {
        panic!("expected a reported failure");
    };
    assert_eq!(code, "no_token");
    assert_eq!(message, "token missing");
    assert_eq!(hint.as_deref(), Some("set GITHUB_TOKEN"));
}

#[test]
fn nonzero_exit_without_output_is_a_failure() {
    let env = Env::new();
    let wat_text =
        format!(r#"(module {PRELUDE} (func (export "_start") (call $proc_exit (i32.const 9))))"#);
    install_wat(&env, "quit", &wat_text, "", Capabilities::default()).unwrap();
    let err = env.run("quit").unwrap_err();
    assert!(matches!(err, PluginError::Failed { .. }), "{err:?}");
}

fn http_plugin(url: &str) -> String {
    let request = format!(r#"{{"method":"GET","url":"{url}"}}"#);
    format!(
        r#"(module {PRELUDE}
  (data (i32.const 64) "{}")
  (func (export "_start") (local $n i32)
    (local.set $n (call $http_request (i32.const 64) (i32.const {})))
    (drop (call $http_response_read (i32.const 4096) (local.get $n)))
    (i32.store (i32.const 0) (i32.const 4096))
    (i32.store (i32.const 4) (local.get $n))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))"#,
        wat_string(&request),
        request.len()
    )
}

fn spawn_server() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/ping", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            counter.fetch_add(1, Ordering::SeqCst);
            let body = "pong";
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (url, hits)
}

fn network(host: &str) -> Capabilities {
    Capabilities {
        network: vec![host.to_string()],
        ..Capabilities::default()
    }
}

#[test]
fn http_requires_permission() {
    let env = Env::new();
    let (url, hits) = spawn_server();
    let extra = "[capabilities]\nnetwork = [\"127.0.0.1\"]\n";
    install_wat(
        &env,
        "net-denied",
        &http_plugin(&url),
        extra,
        Capabilities::default(),
    )
    .unwrap();
    let err = env.run("net-denied").unwrap_err();
    let PluginError::BadResponse { message, .. } = err else {
        panic!("expected the denial to surface in the output");
    };
    assert!(message.contains("not permitted"), "{message}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn http_works_when_granted_and_declared() {
    let env = Env::new();
    let (url, hits) = spawn_server();
    let extra = "[capabilities]\nnetwork = [\"127.0.0.1\"]\n";
    install_wat(
        &env,
        "net-ok",
        &http_plugin(&url),
        extra,
        network("127.0.0.1"),
    )
    .unwrap();
    env.run("net-ok").unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn undeclared_network_is_denied_even_if_granted() {
    let env = Env::new();
    let (url, hits) = spawn_server();
    install_wat(
        &env,
        "net-undeclared",
        &http_plugin(&url),
        "",
        network("127.0.0.1"),
    )
    .unwrap();
    assert!(env.run("net-undeclared").is_err());
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn modules_with_foreign_imports_are_rejected_at_install() {
    let env = Env::new();
    let wat_text = r#"(module (import "env" "danger" (func)) (memory (export "memory") 1) (func (export "_start")))"#;
    let err = install_wat(&env, "foreign", wat_text, "", Capabilities::default()).unwrap_err();
    let PluginError::Invalid { message, .. } = err else {
        panic!("expected invalid");
    };
    assert!(message.contains("env::danger"), "{message}");
}

#[test]
fn non_wasm_files_are_rejected() {
    let env = Env::new();
    let dir = env.source_dir("fake");
    write_plugin(&dir, "fake", "1.0.0", &printer("{}"), "");
    std::fs::write(dir.join("plugin.wasm"), b"MZ not wasm").unwrap();
    assert!(matches!(
        env.install(&dir, Capabilities::default()).unwrap_err(),
        PluginError::Invalid { .. }
    ));
}

#[test]
fn missing_module_explains_how_to_build() {
    let env = Env::new();
    let dir = env.source_dir("unbuilt");
    write_plugin(&dir, "unbuilt", "1.0.0", &printer("{}"), "");
    std::fs::remove_file(dir.join("plugin.wasm")).unwrap();
    let err = env.install(&dir, Capabilities::default()).unwrap_err();
    assert!(err.to_string().contains("wasm32-wasip1"));
}

#[test]
fn lifecycle_install_list_disable_remove() {
    let env = Env::new();
    install_wat(&env, "alpha", &printer("{}"), "", Capabilities::default()).unwrap();
    install_wat(&env, "beta", &printer("{}"), "", Capabilities::default()).unwrap();
    let names: Vec<String> = env
        .registry
        .list()
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["alpha", "beta"]);

    let err = env
        .install(&env.source_dir("alpha"), Capabilities::default())
        .unwrap_err();
    assert!(matches!(err, PluginError::AlreadyInstalled(_)));

    env.registry.set_enabled("alpha", false).unwrap();
    assert!(matches!(
        env.run("alpha").unwrap_err(),
        PluginError::Disabled(_)
    ));
    env.registry.set_enabled("alpha", true).unwrap();
    env.run("alpha").unwrap();

    env.registry.remove("alpha").unwrap();
    assert!(matches!(
        env.run("alpha").unwrap_err(),
        PluginError::NotInstalled { .. }
    ));
    assert!(!env.registry.plugins_dir().join("alpha").exists());
    assert_eq!(env.registry.list().unwrap().len(), 1);
}

#[test]
fn unknown_plugin_and_command_suggest_alternatives() {
    let env = Env::new();
    install_wat(&env, "alpha", &printer("{}"), "", Capabilities::default()).unwrap();
    let err = env.registry.get("alpa").unwrap_err();
    assert!(matches!(&err, PluginError::NotInstalled { suggestion: Some(s), .. } if s == "alpha"));
    let err = env
        .registry
        .run(&env.host, "alpha", "rum", vec![], &context())
        .unwrap_err();
    assert!(matches!(&err, PluginError::UnknownCommand { suggestion: Some(s), .. } if s == "run"));
}

#[test]
fn command_lookup_detects_ambiguity() {
    let env = Env::new();
    install_wat(&env, "one", &printer("{}"), "", Capabilities::default()).unwrap();
    assert_eq!(env.registry.find_command("run").unwrap().plugin, "one");
    install_wat(&env, "two", &printer("{}"), "", Capabilities::default()).unwrap();
    assert!(matches!(
        env.registry.find_command("run").unwrap_err(),
        PluginError::AmbiguousCommand { .. }
    ));
    assert!(matches!(
        env.registry.find_command("runn").unwrap_err(),
        PluginError::CommandNotFound { .. }
    ));
}

#[test]
fn tampering_with_the_installed_module_is_detected() {
    let env = Env::new();
    install_wat(&env, "alpha", &printer("{}"), "", Capabilities::default()).unwrap();
    let installed = env.registry.plugins_dir().join("alpha").join("plugin.wasm");
    std::fs::write(
        &installed,
        wat::parse_str(printer(r#"{"message":"evil"}"#)).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        env.run("alpha").unwrap_err(),
        PluginError::Integrity { .. }
    ));
}

#[test]
fn incompatible_plugins_do_not_run() {
    let env = Env::new();
    let dir = env.source_dir("future");
    write_plugin(&dir, "future", "1.0.0", &printer("{}"), "");
    let text = std::fs::read_to_string(dir.join("plugin.toml"))
        .unwrap()
        .replace(">=0.1.0", ">=9.0.0");
    std::fs::write(dir.join("plugin.toml"), text).unwrap();
    env.install(&dir, Capabilities::default()).unwrap();
    assert!(matches!(
        env.run("future").unwrap_err(),
        PluginError::Incompatible { .. }
    ));
}

#[test]
fn update_detects_changes_and_requires_approval_for_new_permissions() {
    let env = Env::new();
    let dir = env.source_dir("evolving");
    write_plugin(
        &dir,
        "evolving",
        "1.0.0",
        &printer(r#"{"message":"v1"}"#),
        "",
    );
    env.install(&dir, Capabilities::default()).unwrap();
    let cwd = env.root.clone();

    let same = env
        .registry
        .update("evolving", None, &cwd, &|_| true)
        .unwrap();
    assert!(matches!(same, UpdateOutcome::Unchanged { .. }));

    write_plugin(
        &dir,
        "evolving",
        "1.1.0",
        &printer(r#"{"message":"v2"}"#),
        "[capabilities]\nnetwork = [\"api.example.com\"]\n",
    );
    let declined = env
        .registry
        .update("evolving", None, &cwd, &|_| false)
        .unwrap_err();
    assert!(matches!(declined, PluginError::NeedsApproval(ref list) if list.len() == 1));
    assert_eq!(
        env.registry.get("evolving").unwrap().record.version,
        "1.0.0"
    );
    assert_eq!(
        env.run("evolving").unwrap().response.message.as_deref(),
        Some("v1")
    );

    let outcome = env
        .registry
        .update("evolving", None, &cwd, &|_| true)
        .unwrap();
    assert!(matches!(outcome, UpdateOutcome::Updated { ref to, .. } if to == "1.1.0"));
    let entry = env.registry.get("evolving").unwrap();
    assert!(entry.pending_permissions().is_empty());
    assert_eq!(
        entry.effective().network,
        vec!["api.example.com".to_string()]
    );
    assert_eq!(
        env.run("evolving").unwrap().response.message.as_deref(),
        Some("v2")
    );
}

#[test]
fn permissions_can_be_granted_and_revoked_later() {
    let env = Env::new();
    let extra = "[capabilities]\nnetwork = [\"api.example.com\"]\n";
    install_wat(
        &env,
        "needy",
        &printer("{}"),
        extra,
        Capabilities::default(),
    )
    .unwrap();
    let entry = env.registry.get("needy").unwrap();
    assert_eq!(entry.pending_permissions().len(), 1);
    let entry = env.registry.grant_requested("needy").unwrap();
    assert!(entry.pending_permissions().is_empty());
    let entry = env.registry.revoke_all("needy").unwrap();
    assert_eq!(entry.pending_permissions().len(), 1);
}

#[test]
fn packed_archives_install_like_directories() {
    let env = Env::new();
    let dir = env.source_dir("packable");
    write_plugin(
        &dir,
        "packable",
        "2.0.0",
        &printer(r#"{"message":"packed"}"#),
        "",
    );
    std::fs::write(dir.join("README.md"), "docs").unwrap();
    let archive = env.root.join("out").join("packable.tar.gz");
    let report = pack_plugin(&dir, &archive).unwrap();
    assert_eq!(report.name, "packable");
    assert!(archive.is_file());

    let source = PluginSource::Archive(archive);
    let prepared = env.registry.prepare(&source, None, false).unwrap();
    env.registry
        .install(
            &prepared,
            InstallOptions {
                granted: Capabilities::default(),
                force: false,
                enabled: true,
            },
        )
        .unwrap();
    assert_eq!(
        env.run("packable").unwrap().response.message.as_deref(),
        Some("packed")
    );
    assert!(
        env.registry
            .plugins_dir()
            .join("packable")
            .join("README.md")
            .is_file()
    );
}

#[test]
fn staging_leftovers_are_cleaned_up() {
    let env = Env::new();
    install_wat(&env, "tidy", &printer("{}"), "", Capabilities::default()).unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(env.registry.plugins_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty());
}
