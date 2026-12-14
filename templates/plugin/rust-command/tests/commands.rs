use plugin::commands::case::convert;
use plugin::commands::slug::slugify;
use plugin::commands::words;
use plugin::handle;
use plugin::sdk::Request;
use serde_json::json;

#[test]
fn splits_words_on_separators_and_case_changes() {
    assert_eq!(words("helloWorld_foo-bar baz"), ["hello", "World", "foo", "bar", "baz"]);
    assert_eq!(words("  "), Vec::<String>::new());
}

#[test]
fn converts_between_styles() {
    assert_eq!(convert("kebab", "Hello World").unwrap(), "hello-world");
    assert_eq!(convert("snake", "helloWorld").unwrap(), "hello_world");
    assert_eq!(convert("camel", "hello big world").unwrap(), "helloBigWorld");
    assert_eq!(convert("pascal", "hello big world").unwrap(), "HelloBigWorld");
    assert_eq!(convert("title", "hello big world").unwrap(), "Hello Big World");
    assert_eq!(convert("upper", "hello world").unwrap(), "HELLO_WORLD");
    assert!(convert("shouty", "x").is_none());
}

#[test]
fn case_uses_the_configured_default_style() {
    let request = Request::for_test("case", &["Hello", "World"]).with_config(json!({ "default_style": "snake" }));
    let output = handle(&request).unwrap();
    assert_eq!(output.data_value().unwrap()["output"], "hello_world");
}

#[test]
fn case_accepts_an_explicit_style() {
    let output = handle(&Request::for_test("case", &["pascal", "my", "plugin"])).unwrap();
    assert_eq!(output.data_value().unwrap()["output"], "MyPlugin");
}

#[test]
fn case_without_text_explains_the_usage() {
    let failure = handle(&Request::for_test("case", &["snake"])).unwrap_err();
    assert_eq!(failure.code, "missing_argument");
    assert!(failure.hint.unwrap().contains("usage"));
}

#[test]
fn slugs_are_ascii_and_bounded() {
    assert_eq!(slugify("Crème brûlée & Co!", 60), "creme-brulee-co");
    assert_eq!(slugify("a very long title indeed", 10), "a-very-lon");
    assert_eq!(slugify("trailing dash here", 6), "traili");
}

#[test]
fn slug_validates_the_max_option() {
    let failure = handle(&Request::for_test("slug", &["hello", "--max", "lots"])).unwrap_err();
    assert_eq!(failure.code, "bad_option");
    let output = handle(&Request::for_test("slug", &["Hello", "World", "--max=7"])).unwrap();
    assert_eq!(output.data_value().unwrap()["slug"], "hello-w");
}

#[test]
fn stats_ranks_the_most_common_words() {
    let output = handle(&Request::for_test("stats", &["the cat and the hat and the bat"])).unwrap();
    let data = output.data_value().unwrap();
    assert_eq!(data["words"], 8);
    assert_eq!(data["unique_words"], 5);
    let table = &output.blocks()[1];
    assert_eq!(table["rows"][0][0], "the");
    assert_eq!(table["rows"][0][1], "3");
}
