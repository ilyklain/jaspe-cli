use std::fs;
use std::path::Path;

use plugin::handle_in;
use plugin::scan::{parse_ignore, resolve};
use plugin::sdk::Request;
use serde_json::json;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src/deep/er")).unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("README.md"), "hello").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn x() {}").unwrap();
    fs::write(root.join("src/deep/er/leaf.txt"), "leaf").unwrap();
    fs::write(root.join("target/junk.bin"), "ignored").unwrap();
    dir
}

#[test]
fn tree_skips_ignored_directories_and_respects_depth() {
    let dir = fixture();
    let output = handle_in(&Request::for_test("tree", &["--depth", "2"]), dir.path()).unwrap();
    let lines: Vec<String> = output.blocks()[0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(lines.iter().any(|l| l == "src/"));
    assert!(lines.iter().any(|l| l.trim() == "main.rs  (12 B)"));
    assert!(!lines.iter().any(|l| l.contains("junk.bin") || l.starts_with("target")));
    assert!(!lines.iter().any(|l| l.contains("leaf.txt")));
}

#[test]
fn find_is_case_insensitive() {
    let dir = fixture();
    let output = handle_in(&Request::for_test("find", &["READ"]), dir.path()).unwrap();
    assert_eq!(output.data_value().unwrap()["matches"], json!(["README.md"]));
    let none = handle_in(&Request::for_test("find", &["zzz"]), dir.path()).unwrap();
    assert_eq!(none.blocks()[0]["kind"], "warning");
}

#[test]
fn summary_groups_by_extension() {
    let dir = fixture();
    let output = handle_in(&Request::for_test("summary", &[]), dir.path()).unwrap();
    assert_eq!(output.data_value().unwrap()["files"], 4);
    let rows = output.blocks()[0]["rows"].as_array().unwrap();
    assert!(rows.iter().any(|r| r[0] == ".rs" && r[1] == "2"));
}

#[test]
fn custom_ignore_lists_are_honoured() {
    let dir = fixture();
    let request = Request::for_test("summary", &[]).with_config(json!({ "ignore": "src" }));
    let output = handle_in(&request, dir.path()).unwrap();
    assert_eq!(output.data_value().unwrap()["files"], 2);
    assert_eq!(parse_ignore(" a, b ,,c "), ["a", "b", "c"]);
}

#[test]
fn report_writes_json_into_the_reports_directory() {
    let dir = fixture();
    let output = handle_in(&Request::for_test("report", &[]), dir.path()).unwrap();
    assert_eq!(output.data_value().unwrap()["path"], "reports/files.json");
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("reports/files.json")).unwrap()).unwrap();
    assert_eq!(written["files"], 4);
    assert_eq!(written["extensions"][".rs"]["files"], 2);
}

#[test]
fn paths_cannot_leave_the_project() {
    let root = Path::new("/project");
    assert!(resolve(root, "../secrets").is_err());
    assert!(resolve(root, "/etc").is_err());
    assert!(resolve(root, "src/lib").is_ok());
    let dir = fixture();
    let failure = handle_in(&Request::for_test("tree", &["../x"]), dir.path()).unwrap_err();
    assert_eq!(failure.code, "bad_path");
}

#[test]
fn missing_directories_are_reported_with_a_hint() {
    let dir = fixture();
    let failure = handle_in(&Request::for_test("tree", &["nowhere"]), dir.path()).unwrap_err();
    assert_eq!(failure.code, "io");
    assert!(failure.hint.is_some());
}
