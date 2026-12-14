mod common;

use common::Jaspe;

const PROJECT_TEMPLATES: [&str; 3] = ["next", "react", "rust-api"];
const PLUGIN_TEMPLATES: [&str; 6] = [
    "basic",
    "rust-command",
    "http-integration",
    "github",
    "filesystem",
    "custom",
];

#[test]
fn every_builtin_template_is_listed_and_described() {
    let jaspe = Jaspe::new();
    let list = jaspe.run(&["template", "list", "--json"]).success().json();
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for name in PROJECT_TEMPLATES.iter().chain(PLUGIN_TEMPLATES.iter()) {
        assert!(names.contains(name), "missing template {name}");
    }
    let plugins = jaspe
        .run(&["template", "list", "--kind", "plugin", "--json"])
        .success()
        .json();
    assert_eq!(plugins.as_array().unwrap().len(), PLUGIN_TEMPLATES.len());
    jaspe
        .run(&["template", "list", "--kind", "weird"])
        .failure(2);

    for name in PROJECT_TEMPLATES.iter().chain(PLUGIN_TEMPLATES.iter()) {
        let info = jaspe.run(&["template", "info", name]).success();
        assert!(info.stdout().contains(name));
    }
    jaspe.run(&["template", "info", "nextjs"]).failure(4);
}

#[test]
fn project_templates_generate_runnable_layouts() {
    let jaspe = Jaspe::new();
    for template in PROJECT_TEMPLATES {
        let name = format!("app-{template}");
        jaspe
            .run(&["create", &name, "--template", template, "--no-hooks"])
            .success();
        let root = jaspe.path(&name);
        assert!(root.join("jaspe.toml").is_file(), "{template}: jaspe.toml");
        assert!(root.join("README.md").is_file(), "{template}: README.md");
        let manifest = std::fs::read_to_string(root.join("jaspe.toml")).unwrap();
        assert!(
            manifest.contains(&name),
            "{template}: project name rendered"
        );
        let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
        assert!(
            !readme.contains("{{"),
            "{template}: unrendered placeholders in README"
        );
        let tasks = jaspe.run_in(&root, &["run", "--json"]).success().json();
        assert!(
            !tasks.as_array().unwrap().is_empty(),
            "{template}: tasks defined"
        );
        jaspe.run_in(&root, &["doctor", "--json"]);
    }
}

#[test]
fn optional_files_follow_the_boolean_variables() {
    let jaspe = Jaspe::new();
    jaspe
        .run(&[
            "create",
            "with-docker",
            "-t",
            "rust-api",
            "--no-hooks",
            "--var",
            "use_docker=true",
        ])
        .success();
    assert!(jaspe.path("with-docker/Dockerfile").is_file());
    let dockerfile = std::fs::read_to_string(jaspe.path("with-docker/Dockerfile")).unwrap();
    assert!(dockerfile.contains("with-docker"));
    jaspe
        .run(&["create", "no-docker", "-t", "rust-api", "--no-hooks"])
        .success();
    assert!(!jaspe.path("no-docker/Dockerfile").exists());
    assert!(!jaspe.path("no-docker/.dockerignore").exists());
}

#[test]
fn create_refuses_to_overwrite_and_validates_names() {
    let jaspe = Jaspe::new();
    jaspe
        .run(&["create", "demo", "-t", "react", "--no-hooks"])
        .success();
    std::fs::write(jaspe.path("demo/package.json"), "SENTINEL").unwrap();
    let again = jaspe
        .run(&["create", "demo", "-t", "react", "--no-hooks"])
        .failure(8);
    assert!(again.stderr().contains("demo"));
    assert_eq!(
        std::fs::read_to_string(jaspe.path("demo/package.json")).unwrap(),
        "SENTINEL"
    );
    jaspe
        .run(&["create", "demo", "-t", "react", "--no-hooks", "--force"])
        .failure(8);
    assert_eq!(
        std::fs::read_to_string(jaspe.path("demo/package.json")).unwrap(),
        "SENTINEL"
    );

    jaspe
        .run(&["create", "bad name", "-t", "react", "--no-hooks"])
        .failure(2);
    jaspe
        .run(&["create", "../escape", "-t", "react", "--no-hooks"])
        .failure(2);
    jaspe
        .run(&["create", "ok-name", "-t", "does-not-exist", "--no-hooks"])
        .failure(4);
    jaspe
        .run(&[
            "create",
            "ok-name",
            "-t",
            "react",
            "--no-hooks",
            "--var",
            "nope=1",
        ])
        .failure(2);
    assert!(
        !jaspe.path("ok-name").exists(),
        "failed creations leave nothing behind"
    );
}

#[test]
fn dry_run_lists_files_without_writing() {
    let jaspe = Jaspe::new();
    let run = jaspe
        .run(&["create", "preview", "-t", "next", "--dry-run"])
        .success();
    assert!(run.stdout().contains("package.json"));
    assert!(!jaspe.path("preview").exists());
}

#[test]
fn template_validation_catches_broken_templates() {
    let jaspe = Jaspe::new();
    jaspe.write(
        "good/template.toml",
        "[template]\nname = \"good\"\nversion = \"1.0.0\"\n",
    );
    jaspe.write("good/README.md.tmpl", "# {{ name }}\n");
    jaspe.run(&["template", "validate", "good"]).success();
    jaspe.write(
        "bad/template.toml",
        "[template]\nname = \"bad\"\nversion = \"nope\"\n",
    );
    jaspe.run(&["template", "validate", "bad"]).failure(1);
    jaspe.run(&["template", "validate", "missing"]).failure(1);
}

#[test]
fn local_templates_install_update_and_remove() {
    let jaspe = Jaspe::new();
    jaspe.write(
        "src/mine/template.toml",
        "[template]\nname = \"mine\"\nversion = \"1.0.0\"\ndescription = \"Mine\"\n",
    );
    jaspe.write(
        "src/mine/hello.txt.tmpl",
        "hello {{ name }} by {{ author }}\n",
    );
    jaspe.run(&["template", "install", "src/mine"]).success();
    jaspe.run(&["template", "install", "src/mine"]).failure(8);
    jaspe
        .run(&["template", "install", "src/mine", "--force"])
        .success();

    jaspe.run(&["create", "made", "-t", "mine"]).success();
    assert!(
        std::fs::read_to_string(jaspe.path("made/hello.txt"))
            .unwrap()
            .starts_with("hello made by")
    );

    jaspe.write(
        "src/mine/template.toml",
        "[template]\nname = \"mine\"\nversion = \"1.1.0\"\ndescription = \"Mine\"\n",
    );
    let updated = jaspe.run(&["template", "update", "mine"]).success();
    assert!(updated.stderr().contains("1.1.0"));
    jaspe.run(&["template", "remove", "mine"]).success();
    jaspe.run(&["template", "remove", "mine"]).failure(4);
    jaspe.run(&["template", "remove", "next"]).failure(2);
}

#[test]
fn plugin_templates_generate_complete_projects() {
    let jaspe = Jaspe::new();
    for template in PLUGIN_TEMPLATES {
        let name = format!("plug-{template}");
        jaspe
            .run(&[
                "create",
                "plugin",
                &name,
                "--template",
                template,
                "--no-hooks",
            ])
            .success();
        let root = jaspe.path(&name);
        for file in [
            "Cargo.toml",
            "plugin.toml",
            "README.md",
            "src/lib.rs",
            "src/main.rs",
            "src/sdk.rs",
            "tests/commands.rs",
        ] {
            assert!(root.join(file).is_file(), "{template}: {file} missing");
        }
        let manifest = std::fs::read_to_string(root.join("plugin.toml")).unwrap();
        assert!(
            manifest.contains(&format!("name = \"{name}\"")),
            "{template}: manifest names the plugin"
        );
        assert!(
            manifest.contains("wasm32-wasip1"),
            "{template}: entry points at the wasm build"
        );
        let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
        assert!(
            readme.contains("cargo build --release --target wasm32-wasip1"),
            "{template}: build instructions"
        );
        let release = std::fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
        assert!(
            release.contains("${{ secrets.GITHUB_TOKEN }}"),
            "{template}: workflow expressions survive rendering"
        );
    }
    jaspe
        .run(&["create", "plugin", "default-kind", "--no-hooks"])
        .success();
    assert!(jaspe.path("default-kind/plugin.toml").is_file());
}

#[test]
fn custom_plugin_template_honours_its_variables() {
    let jaspe = Jaspe::new();
    jaspe
        .run(&[
            "create",
            "plugin",
            "tool",
            "-t",
            "custom",
            "--no-hooks",
            "--var",
            "command_name=scan",
        ])
        .success();
    let manifest = std::fs::read_to_string(jaspe.path("tool/plugin.toml")).unwrap();
    assert!(manifest.contains("name = \"scan\""));
    let lib = std::fs::read_to_string(jaspe.path("tool/src/lib.rs")).unwrap();
    assert!(lib.contains("(\"scan\""));
    jaspe
        .run(&[
            "create",
            "plugin",
            "tool2",
            "-t",
            "custom",
            "--no-hooks",
            "--var",
            "command_name=Bad Name",
        ])
        .failure(2);
}

#[test]
fn project_templates_cannot_be_used_as_plugin_templates() {
    let jaspe = Jaspe::new();
    jaspe
        .run(&[
            "create",
            "plugin",
            "wrong",
            "--template",
            "react",
            "--no-hooks",
        ])
        .failure(4);
    jaspe
        .run(&["create", "wrong", "--template", "basic", "--no-hooks"])
        .failure(4);
}
