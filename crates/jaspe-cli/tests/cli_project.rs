mod common;

use common::Jaspe;

const NODE_PACKAGE: &str = r#"{
  "name": "fixture-app",
  "version": "1.0.0",
  "scripts": { "dev": "vite", "build": "vite build", "test": "vitest run" },
  "dependencies": { "react": "^19.0.0" }
}"#;

fn project(jaspe: &Jaspe, extra: &str) {
    jaspe.write(
        "jaspe.toml",
        &format!("schema_version = 1\n\n[project]\nname = \"fixture\"\n\n{extra}"),
    );
}

#[test]
fn init_detects_the_project_and_refuses_to_overwrite() {
    let jaspe = Jaspe::new();
    jaspe.write("package.json", NODE_PACKAGE);
    let preview = jaspe.run(&["init", "--dry-run"]).success();
    assert!(preview.stdout().contains("[tasks"));
    assert!(
        !jaspe.path("jaspe.toml").exists(),
        "a dry run must not write"
    );

    jaspe.run(&["init"]).success();
    let written = std::fs::read_to_string(jaspe.path("jaspe.toml")).unwrap();
    assert!(written.contains("fixture-app"));
    assert!(written.contains("npm run dev") || written.contains("vite"));

    let again = jaspe.run(&["init"]).failure(8);
    assert!(again.stderr().contains("--force"));
    jaspe.run(&["init", "--force"]).success();
}

#[test]
fn inspect_emits_json_for_a_node_project() {
    let jaspe = Jaspe::new();
    jaspe.write("package.json", NODE_PACKAGE);
    let report = jaspe.run(&["inspect", "--json"]).success().json();
    assert_eq!(report["name"], "fixture-app");
    assert!(
        report["frameworks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "react")
    );
}

#[test]
fn tasks_run_in_dependency_order_and_failures_have_exit_code_five() {
    let jaspe = Jaspe::new();
    project(
        &jaspe,
        "[tasks.first]\ncommand = \"echo step-one\"\n\n[tasks.second]\ncommand = \"echo step-two\"\ndepends = [\"first\"]\n\n[tasks.broken]\ncommand = \"exit 3\"\n",
    );
    let run = jaspe.run(&["run", "second"]).success();
    let output = run.stdout();
    let lines: Vec<&str> = output.lines().map(str::trim).collect();
    let one = lines
        .iter()
        .position(|l| *l == "step-one")
        .expect("first task output");
    let two = lines
        .iter()
        .position(|l| *l == "step-two")
        .expect("second task output");
    assert!(one < two);

    let failed = jaspe.run(&["run", "broken"]).failure(5);
    assert!(failed.stderr().contains("exit code 3"));

    let unknown = jaspe.run(&["run", "secnod"]).failure(4);
    assert!(
        unknown.stderr().contains("second"),
        "should suggest the closest task"
    );
}

#[test]
fn run_lists_tasks_and_supports_dry_runs() {
    let jaspe = Jaspe::new();
    project(
        &jaspe,
        "[tasks.hello]\ncommand = \"echo made> made.txt\"\ndescription = \"Say hello\"\n",
    );
    let listing = jaspe.run(&["run"]).success();
    assert!(listing.stdout().contains("hello") && listing.stdout().contains("Say hello"));
    jaspe.run(&["run", "hello", "--dry-run"]).success();
    assert!(
        !jaspe.path("made.txt").exists(),
        "a dry run must not execute the task"
    );
    jaspe.run(&["run", "hello"]).success();
    assert!(jaspe.path("made.txt").exists());
}

#[test]
fn build_uses_the_configured_command_and_reports_output() {
    let jaspe = Jaspe::new();
    project(
        &jaspe,
        "[build]\ncommand = \"echo building\"\noutput = \"out\"\n",
    );
    jaspe.write("out/a.txt", "hello");
    let run = jaspe.run(&["build"]).success();
    assert!(run.stdout().contains("building"));
    assert!(run.stderr().contains("Build finished") || run.stdout().contains("Build finished"));
    let json = jaspe.run(&["build", "--json"]).success();
    assert!(json.stdout().contains("\"output\""));
}

#[test]
fn clean_dry_runs_then_removes_only_configured_paths() {
    let jaspe = Jaspe::new();
    project(&jaspe, "[clean]\npaths = [\"dist\"]\n");
    jaspe.write("dist/bundle.js", "x");
    jaspe.write("src/keep.rs", "fn main() {}");
    jaspe.run(&["clean", "--dry-run"]).success();
    assert!(jaspe.path("dist/bundle.js").exists());
    jaspe.run(&["clean", "--yes"]).success();
    assert!(!jaspe.path("dist").exists());
    assert!(jaspe.path("src/keep.rs").exists());
    assert!(jaspe.path("jaspe.toml").exists());
    jaspe.run(&["clean", "--path", "..", "--yes"]).failure(8);
}

#[test]
fn clean_without_yes_refuses_in_non_interactive_mode() {
    let jaspe = Jaspe::new();
    project(&jaspe, "[clean]\npaths = [\"dist\"]\n");
    jaspe.write("dist/bundle.js", "x");
    jaspe.run(&["clean"]).failure(2);
    assert!(jaspe.path("dist/bundle.js").exists());
}

#[test]
fn env_variables_profiles_and_required_checks() {
    let jaspe = Jaspe::new();
    project(&jaspe, "[env]\nfile = \".env\"\nrequired = [\"API_URL\"]\n");
    jaspe.run(&["env", "check"]).failure(3);
    jaspe
        .run(&[
            "env",
            "set",
            "API_URL=http://localhost:1",
            "SECRET_TOKEN=abc",
        ])
        .success();
    jaspe.run(&["env", "check"]).success();

    let listing = jaspe.run(&["env", "list"]).success();
    assert!(listing.stdout().contains("API_URL"));
    assert!(
        !listing.stdout().contains("abc"),
        "secrets must be masked by default"
    );
    let revealed = jaspe.run(&["env", "list", "--reveal"]).success();
    assert!(revealed.stdout().contains("abc"));

    jaspe
        .run(&[
            "env",
            "set",
            "API_URL=https://prod.test",
            "--profile",
            "production",
        ])
        .success();
    jaspe.run(&["env", "use", "production"]).success();
    let exported = jaspe
        .run(&["env", "export", "--format", "json"])
        .success()
        .stdout();
    assert!(exported.contains("https://prod.test"));
    jaspe.run(&["env", "use", "--clear"]).success();
    jaspe.run(&["env", "use", "missing"]).failure(4);
    jaspe.run(&["env", "unset", "SECRET_TOKEN"]).success();
    jaspe.run(&["env", "set", "bad key=1"]).failure(2);
}

#[test]
fn git_helpers_work_on_a_fresh_repository() {
    if !jaspe_core::gitops::is_available() {
        return;
    }
    let jaspe = Jaspe::new();
    jaspe.write("a.txt", "one");
    jaspe.run(&["git", "init"]).success();
    assert!(jaspe.path(".gitignore").exists());
    let status = jaspe.run(&["git", "status", "--json"]).success().json();
    assert_eq!(status["branch"], "main");
    jaspe
        .run(&["config", "set", "user.name", "Test User"])
        .success();
    jaspe
        .run(&["config", "set", "user.email", "test@example.com"])
        .success();
    jaspe
        .run(&["git", "commit", "--all", "-m", "initial"])
        .success();
    jaspe
        .run(&["git", "branch", "feature/x", "--switch"])
        .success();
    jaspe.run(&["git", "switch", "main"]).success();
    jaspe.run(&["git", "ignore", "*.log"]).success();
    assert!(
        std::fs::read_to_string(jaspe.path(".gitignore"))
            .unwrap()
            .contains("*.log")
    );
    jaspe.run(&["git", "sync"]).failure(8);
}

#[test]
fn deploy_to_a_local_directory_with_a_backup() {
    let jaspe = Jaspe::new();
    project(
        &jaspe,
        "[deploy]\ndefault = \"site\"\nbuild_first = false\n\n[deploy.targets.site]\nprovider = \"local\"\nsource = \"dist\"\ndestination = \"live\"\nkeep_backups = 1\n",
    );
    jaspe.write("dist/index.html", "v1");
    let dry = jaspe.run(&["deploy", "--dry-run"]).success();
    assert!(dry.stderr().contains("dry run") || dry.stdout().contains("dry run"));
    assert!(!jaspe.path("live").exists());
    jaspe.run(&["deploy", "--yes"]).success();
    assert_eq!(
        std::fs::read_to_string(jaspe.path("live/index.html")).unwrap(),
        "v1"
    );
    jaspe.write("dist/index.html", "v2");
    jaspe.run(&["deploy", "--yes"]).success();
    assert_eq!(
        std::fs::read_to_string(jaspe.path("live/index.html")).unwrap(),
        "v2"
    );
    assert!(jaspe.path("live.jaspe-backups").exists());
    jaspe.run(&["deploy", "nowhere", "--yes"]).failure(4);
    jaspe.run(&["deploy"]).failure(2);
}

#[test]
fn workspaces_track_projects_and_detect_missing_ones() {
    let jaspe = Jaspe::new();
    jaspe.write("one/package.json", NODE_PACKAGE);
    jaspe.write(
        "two/Cargo.toml",
        "[package]\nname = \"two\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    jaspe.run(&["workspace", "init", "main"]).success();
    jaspe.run(&["workspace", "add", "one"]).success();
    jaspe.run(&["workspace", "add", "two"]).success();
    jaspe.run(&["workspace", "add", "two"]).failure(8);

    let list = jaspe.run(&["workspace", "list", "--json"]).success().json();
    assert_eq!(list["projects"].as_array().unwrap().len(), 2);

    let opened = jaspe.run(&["workspace", "open", "two"]).success();
    assert!(opened.stdout().trim().ends_with("two"));

    std::fs::remove_dir_all(jaspe.path("one")).unwrap();
    let list = jaspe.run(&["workspace", "list", "--json"]).success().json();
    let states: Vec<&str> = list["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["state"].as_str().unwrap())
        .collect();
    assert!(states.contains(&"missing"));
    jaspe.run(&["workspace", "open", "one"]).failure(4);

    jaspe.run(&["workspace", "remove", "one"]).success();
    jaspe.run(&["workspace", "remove", "one"]).failure(4);
    jaspe.run(&["workspace", "init", "second"]).success();
    jaspe.run(&["workspace", "use", "second"]).success();
    let all = jaspe
        .run(&["workspace", "list", "--all", "--json"])
        .success()
        .json();
    assert_eq!(all["active"], "second");
}
