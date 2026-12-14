use plugin::handle;
use plugin::sdk::{Project, Request};
use serde_json::json;

#[test]
fn greets_the_world_by_default() {
    let output = handle(&Request::for_test("hello", &[])).unwrap();
    assert_eq!(output.data_value().unwrap()["greeting"], "Hello, world!");
}

#[test]
fn uses_the_configured_greeting_and_the_given_name() {
    let request = Request::for_test("hello", &["Ada"]).with_config(json!({ "greeting": "Hi" }));
    let output = handle(&request).unwrap();
    assert_eq!(output.data_value().unwrap()["greeting"], "Hi, Ada!");
}

#[test]
fn falls_back_to_the_project_name() {
    let mut request = Request::for_test("hello", &[]);
    request.project = Some(Project {
        name: Some("demo".to_string()),
        root: "/project".to_string(),
        config: None,
    });
    let output = handle(&request).unwrap();
    assert_eq!(output.data_value().unwrap()["greeting"], "Hello, demo!");
}

#[test]
fn shouting_is_a_flag() {
    let output = handle(&Request::for_test("hello", &["Ada", "--shout"])).unwrap();
    assert_eq!(output.data_value().unwrap()["greeting"], "HELLO, ADA!");
}

#[test]
fn info_reports_the_request_context() {
    let output = handle(&Request::for_test("info", &["a", "b"])).unwrap();
    assert_eq!(output.blocks().len(), 1);
    assert_eq!(output.data_value().unwrap()["project"], "none");
}

#[test]
fn unknown_commands_fail_with_a_code() {
    let failure = handle(&Request::for_test("nope", &[])).unwrap_err();
    assert_eq!(failure.code, "unknown_command");
}

#[test]
fn output_serialises_to_the_documented_shape() {
    let output = handle(&Request::for_test("hello", &[])).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.to_json()).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(value["blocks"][0]["kind"], "success");
}
