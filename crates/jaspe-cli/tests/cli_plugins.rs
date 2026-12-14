mod common;

use std::path::Path;

use common::Jaspe;

const PRELUDE: &str = r#"
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
"#;

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn printing_module(json: &str) -> Vec<u8> {
    let source = format!(
        r#"(module {PRELUDE}
  (data (i32.const 64) "{}")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 64))
    (i32.store (i32.const 4) (i32.const {}))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))))"#,
        escape(json),
        json.len()
    );
    wat::parse_str(source).unwrap()
}

fn crashing_module() -> Vec<u8> {
    wat::parse_str(format!(
        "(module {PRELUDE} (func (export \"_start\") unreachable))"
    ))
    .unwrap()
}

fn write_plugin(
    dir: &Path,
    name: &str,
    version: &str,
    command: &str,
    wasm: &[u8],
    capabilities: &str,
) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("plugin.toml"),
        format!(
            "[plugin]\nname = \"{name}\"\nversion = \"{version}\"\ndescription = \"test plugin\"\n\n[compatibility]\njaspe = \">=0.1.0\"\n\n[entry]\nkind = \"wasm\"\nfile = \"plugin.wasm\"\n\n[[commands]]\nname = \"{command}\"\ndescription = \"does {command}\"\n\n[capabilities]\n{capabilities}\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("plugin.wasm"), wasm).unwrap();
}

const HELLO: &str = r#"{"message":"hello from wasm","blocks":[{"kind":"success","text":"all done"},{"kind":"table","headers":["a","b"],"rows":[["1","2"]]}],"data":{"answer":42}}"#;

#[test]
fn plugin_lifecycle_from_install_to_removal() {
    let jaspe = Jaspe::new();
    write_plugin(
        &jaspe.path("hello"),
        "hello",
        "1.0.0",
        "greet",
        &printing_module(HELLO),
        "",
    );

    jaspe
        .run(&["plugin", "install", "hello", "--yes"])
        .success();
    jaspe
        .run(&["plugin", "install", "hello", "--yes"])
        .failure(8);
    jaspe
        .run(&["plugin", "install", "hello", "--yes", "--force"])
        .success();

    let list = jaspe.run(&["plugin", "list", "--json"]).success().json();
    assert_eq!(list[0]["name"], "hello");
    assert_eq!(list[0]["enabled"], true);

    let info = jaspe.run(&["plugin", "info", "hello"]).success();
    assert!(info.stdout().contains("greet"));

    let by_plugin = jaspe.run(&["hello", "greet"]).success();
    assert!(by_plugin.stdout().contains("hello from wasm"));
    assert!(by_plugin.stdout().contains("all done"));
    let by_command = jaspe.run(&["greet"]).success();
    assert!(by_command.stdout().contains("hello from wasm"));
    let explicit = jaspe.run(&["plugin", "run", "hello", "greet"]).success();
    assert!(explicit.stdout().contains("all done"));

    let json = jaspe.run(&["--json", "hello", "greet"]).success().json();
    assert_eq!(json["data"]["answer"], 42);

    jaspe.run(&["plugin", "disable", "hello"]).success();
    let disabled = jaspe.run(&["hello", "greet"]).failure(7);
    assert!(disabled.stderr().contains("disabled"));
    jaspe.run(&["plugin", "enable", "hello"]).success();
    jaspe.run(&["hello", "greet"]).success();

    jaspe.run(&["hello", "gret"]).failure(4);
    jaspe.run(&["plugin", "remove", "hello"]).success();
    jaspe.run(&["plugin", "remove", "hello"]).failure(4);
    jaspe.run(&["hello", "greet"]).failure(2);
}

#[test]
fn a_crashing_plugin_never_takes_the_cli_down() {
    let jaspe = Jaspe::new();
    write_plugin(
        &jaspe.path("boom"),
        "boom",
        "1.0.0",
        "go",
        &crashing_module(),
        "",
    );
    jaspe.run(&["plugin", "install", "boom", "--yes"]).success();
    let run = jaspe.run(&["boom", "go"]).failure(7);
    assert!(run.stderr().contains("boom"));
    jaspe.run(&["plugin", "list"]).success();
    jaspe.run(&["doctor"]).success();
}

#[test]
fn reported_failures_surface_message_and_hint() {
    let jaspe = Jaspe::new();
    let failing = r#"{"ok":false,"error":{"code":"nope","message":"cannot do that","hint":"try something else"}}"#;
    write_plugin(
        &jaspe.path("fails"),
        "fails",
        "1.0.0",
        "go",
        &printing_module(failing),
        "",
    );
    jaspe
        .run(&["plugin", "install", "fails", "--yes"])
        .success();
    let run = jaspe.run(&["fails", "go"]).failure(7);
    assert!(run.stderr().contains("cannot do that"));
    assert!(run.stderr().contains("try something else"));
}

#[test]
fn permissions_require_approval_and_can_be_granted_or_revoked() {
    let jaspe = Jaspe::new();
    write_plugin(
        &jaspe.path("net"),
        "net",
        "1.0.0",
        "go",
        &printing_module(HELLO),
        "network = [\"example.com\"]\nenv = [\"HOME\"]",
    );
    let unattended = jaspe.run(&["plugin", "install", "net"]).success();
    assert!(
        unattended.stdout().contains("example.com"),
        "requested permissions are always shown"
    );
    assert!(
        unattended.stderr().contains("not granted"),
        "without approval nothing is granted"
    );
    let info = jaspe.run(&["plugin", "info", "net"]).success();
    assert!(info.all().contains("Requested but not granted"));
    jaspe
        .run(&["plugin", "install", "net", "--yes", "--force"])
        .success();
    let info = jaspe.run(&["plugin", "info", "net"]).success();
    assert!(info.stdout().contains("example.com"));
    assert!(!info.all().contains("Requested but not granted"));

    jaspe.run(&["plugin", "revoke", "net"]).success();
    let after = jaspe.run(&["plugin", "info", "net"]).success();
    assert!(after.all().contains("not granted"));
    jaspe.run(&["plugin", "grant", "net"]).success();
}

#[test]
fn invalid_plugins_are_rejected_before_installation() {
    let jaspe = Jaspe::new();
    std::fs::create_dir_all(jaspe.path("empty")).unwrap();
    jaspe
        .run(&["plugin", "install", "empty", "--yes"])
        .failure(3);

    write_plugin(
        &jaspe.path("notwasm"),
        "notwasm",
        "1.0.0",
        "go",
        b"not a module",
        "",
    );
    jaspe
        .run(&["plugin", "install", "notwasm", "--yes"])
        .failure(3);

    let foreign = wat::parse_str(
        r#"(module (import "env" "danger" (func)) (memory (export "memory") 1) (func (export "_start")))"#,
    )
    .unwrap();
    write_plugin(
        &jaspe.path("foreign"),
        "foreign",
        "1.0.0",
        "go",
        &foreign,
        "",
    );
    let run = jaspe
        .run(&["plugin", "install", "foreign", "--yes"])
        .failure(3);
    assert!(run.stderr().contains("env::danger"));
    jaspe.run(&["plugin", "list", "--json"]).success();
    assert_eq!(
        jaspe
            .run(&["plugin", "list", "--json"])
            .success()
            .json()
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn packed_archives_install_and_update() {
    let jaspe = Jaspe::new();
    let dir = jaspe.path("pack-me");
    write_plugin(&dir, "pack-me", "1.0.0", "go", &printing_module(HELLO), "");
    jaspe.run(&["plugin", "pack", "pack-me"]).success();
    let archive = dir.join("dist/pack-me-1.0.0.tar.gz");
    assert!(archive.is_file());
    let archive_arg = archive.to_string_lossy().into_owned();
    jaspe
        .run(&["plugin", "install", &archive_arg, "--yes"])
        .success();
    jaspe.run(&["pack-me", "go"]).success();

    write_plugin(
        &jaspe.path("src2"),
        "pack-me",
        "1.1.0",
        "go",
        &printing_module(HELLO),
        "",
    );
    jaspe
        .run(&["plugin", "install", "src2", "--yes", "--force"])
        .success();
    let updated = jaspe
        .run(&["plugin", "update", "pack-me", "--yes"])
        .success();
    assert!(updated.stderr().contains("pack-me"));
    jaspe.run(&["plugin", "update", "ghost"]).failure(4);
}

#[test]
fn tampering_with_an_installed_module_is_detected() {
    let jaspe = Jaspe::new();
    write_plugin(
        &jaspe.path("safe"),
        "safe",
        "1.0.0",
        "go",
        &printing_module(HELLO),
        "",
    );
    jaspe.run(&["plugin", "install", "safe", "--yes"]).success();
    let installed = jaspe.home.path().join("plugins/safe/plugin.wasm");
    std::fs::write(&installed, printing_module(r#"{"message":"evil"}"#)).unwrap();
    let run = jaspe.run(&["safe", "go"]).failure(7);
    assert!(
        run.stderr().contains("changed since it was installed")
            || run.stderr().contains("integrity")
            || run.stderr().contains("checksum")
    );
    let doctor = jaspe.run(&["doctor", "--json"]);
    let checks = doctor.json();
    assert!(
        checks["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "Plugin safe" && c["status"] == "fail")
    );
    doctor.failure(1);
}

#[test]
fn project_configuration_is_validated_and_passed_to_plugins() {
    let jaspe = Jaspe::new();
    let dir = jaspe.path("opts");
    write_plugin(
        &dir,
        "opts",
        "1.0.0",
        "go",
        &printing_module(HELLO),
        "project_config = \"plugin\"",
    );
    let mut manifest = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    manifest.push_str("\n[[options]]\nname = \"level\"\ntype = \"integer\"\ndefault = 1\n");
    std::fs::write(dir.join("plugin.toml"), manifest).unwrap();
    jaspe.run(&["plugin", "install", "opts", "--yes"]).success();

    jaspe.write(
        "proj/jaspe.toml",
        "schema_version = 1\n[project]\nname = \"proj\"\n[plugins.opts]\nlevel = \"high\"\n",
    );
    let bad = jaspe
        .run_in(&jaspe.path("proj"), &["opts", "go"])
        .failure(3);
    assert!(bad.stderr().contains("level"));
    jaspe.write(
        "proj/jaspe.toml",
        "schema_version = 1\n[project]\nname = \"proj\"\n[plugins.opts]\nlevel = 3\n",
    );
    jaspe.run_in(&jaspe.path("proj"), &["opts", "go"]).success();
}
