mod common;

use common::Jaspe;

#[test]
fn version_and_help_work() {
    let jaspe = Jaspe::new();
    let version = jaspe.run(&["--version"]).success();
    assert!(version.stdout().starts_with("jaspe "));
    let help = jaspe.run(&["--help"]).success();
    for command in [
        "init",
        "create",
        "dev",
        "build",
        "clean",
        "doctor",
        "env",
        "update",
        "git",
        "deploy",
        "run",
        "inspect",
        "template",
        "workspace",
        "cache",
        "plugin",
    ] {
        assert!(
            help.stdout().contains(command),
            "help should list `{command}`"
        );
    }
}

#[test]
fn usage_errors_exit_with_two_and_suggest() {
    let jaspe = Jaspe::new();
    let run = jaspe.run(&["buidl"]).failure(2);
    assert!(run.stderr().contains("hint"));
    let run = jaspe.run(&["clean", "--bogus"]).failure(2);
    assert!(run.stderr().contains("--bogus"));
    jaspe.run(&["-v", "-q", "doctor"]).failure(2);
}

#[test]
fn commands_outside_a_project_explain_what_to_do() {
    let jaspe = Jaspe::new();
    let run = jaspe.run(&["run", "build"]).failure(4);
    assert!(run.stderr().contains("jaspe.toml"));
    assert!(run.stderr().contains("jaspe init"));
}

#[test]
fn doctor_reports_json_and_exit_status() {
    let jaspe = Jaspe::new();
    let report = jaspe.run(&["doctor", "--json"]);
    let value = report.json();
    let checks = value["checks"].as_array().unwrap();
    assert!(
        checks
            .iter()
            .any(|c| c["name"] == "Jaspe home" && c["status"] == "pass")
    );
    assert!(
        checks
            .iter()
            .any(|c| c["group"] == "Project" && c["status"] == "skip")
    );
}

#[test]
fn config_round_trips_and_rejects_invalid_values() {
    let jaspe = Jaspe::new();
    jaspe.run(&["config", "set", "cache.ttl", "3d"]).success();
    assert_eq!(
        jaspe
            .run(&["config", "get", "cache.ttl"])
            .success()
            .stdout()
            .trim(),
        "3d"
    );
    let before = std::fs::read_to_string(jaspe.home.path().join("config.toml")).unwrap();
    let bad = jaspe
        .run(&["config", "set", "cache.ttl", "soon"])
        .failure(2);
    assert!(bad.stderr().contains("cannot set `cache.ttl` to `soon`"));
    assert!(bad.stderr().contains("nothing was changed"));
    jaspe
        .run(&["config", "set", "nonsense.key", "1"])
        .failure(2);
    jaspe
        .run(&["config", "set", "cli.animation", "maybe"])
        .failure(2);
    let after = std::fs::read_to_string(jaspe.home.path().join("config.toml")).unwrap();
    assert_eq!(before, after, "a rejected change must not touch the file");
    jaspe.run(&["config", "unset", "cache.ttl"]).success();
    assert_eq!(
        jaspe
            .run(&["config", "get", "cache.ttl"])
            .success()
            .stdout()
            .trim(),
        "7d"
    );
    jaspe.run(&["config", "path", "--json"]).success().json();
}

#[test]
fn cache_commands_report_an_empty_cache() {
    let jaspe = Jaspe::new();
    let info = jaspe.run(&["cache", "info", "--json"]).success().json();
    assert_eq!(info["info"]["total_bytes"], 0);
    jaspe.run(&["cache", "prune"]).success();
    jaspe.run(&["cache", "clean", "--yes"]).success();
    jaspe
        .run(&["cache", "clean", "--only", "bogus", "--yes"])
        .failure(2);
}

#[test]
fn completions_are_generated_for_every_shell() {
    let jaspe = Jaspe::new();
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let run = jaspe.run(&["completions", shell]).success();
        assert!(
            run.stdout().contains("jaspe"),
            "{shell} completions should mention the binary"
        );
    }
}

#[test]
fn quiet_mode_prints_only_results() {
    let jaspe = Jaspe::new();
    let run = jaspe.run(&["-q", "config", "get", "cache.ttl"]).success();
    assert_eq!(run.stdout().trim(), "7d");
    assert!(run.stderr().trim().is_empty());
}

#[test]
fn running_jaspe_alone_shows_the_home_screen_with_every_command() {
    let jaspe = Jaspe::new();
    let run = jaspe.run(&[]).success();
    let screen = run.stdout();
    assert!(screen.contains("JASPE CLI"));
    assert!(
        !screen.contains('\u{1b}'),
        "no colour codes when not a terminal"
    );
    for command in [
        "create",
        "init",
        "dev",
        "build",
        "run",
        "inspect",
        "clean",
        "env",
        "git",
        "deploy",
        "template",
        "plugin",
        "workspace",
        "cache",
        "doctor",
        "config",
        "update",
        "completions",
    ] {
        assert!(
            screen.contains(command),
            "home screen should list `{command}`"
        );
    }
    assert!(screen.contains("No jaspe.toml in this directory"));
}

#[test]
fn the_home_screen_knows_about_the_current_project() {
    let jaspe = Jaspe::new();
    jaspe.write(
        "jaspe.toml",
        "schema_version = 1\n[project]\nname = \"fixture\"\n[tasks.a]\ncommand = \"echo a\"\n",
    );
    let screen = jaspe.run(&[]).success().stdout();
    assert!(screen.contains("fixture"));
    assert!(screen.contains("1 task"));
}

#[test]
fn the_home_screen_has_a_json_form() {
    let jaspe = Jaspe::new();
    let value = jaspe.run(&["--json"]).success().json();
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    let names: Vec<&str> = value["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"create") && names.contains(&"plugin"));
    assert!(value["plugin_commands"].as_array().unwrap().is_empty());
}

#[test]
fn the_logo_animation_can_be_turned_off() {
    let jaspe = Jaspe::new();
    assert_eq!(
        jaspe
            .run(&["config", "get", "cli.animation"])
            .success()
            .stdout()
            .trim(),
        "true"
    );
    jaspe
        .run(&["config", "set", "cli.animation", "false"])
        .success();
    assert_eq!(
        jaspe
            .run(&["config", "get", "cli.animation"])
            .success()
            .stdout()
            .trim(),
        "false"
    );
    let screen = jaspe.run(&[]).success().stdout();
    assert!(screen.contains("JASPE CLI"));
}
