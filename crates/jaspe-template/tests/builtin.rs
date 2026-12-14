use std::fs;
use std::path::{Path, PathBuf};

use jaspe_template::builtin;
use jaspe_template::manifest::TemplateKind;
use jaspe_template::validate_template_dir;

fn repo_templates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
}

#[test]
fn the_expected_builtin_templates_ship_with_the_binary() {
    let templates = builtin::list();
    let projects: Vec<&str> = templates
        .iter()
        .filter(|t| t.manifest.template.kind == TemplateKind::Project)
        .map(|t| t.manifest.name())
        .collect();
    let plugins: Vec<&str> = templates
        .iter()
        .filter(|t| t.manifest.template.kind == TemplateKind::Plugin)
        .map(|t| t.manifest.name())
        .collect();
    assert_eq!(projects, ["next", "react", "rust-api"]);
    assert_eq!(
        plugins,
        [
            "basic",
            "custom",
            "filesystem",
            "github",
            "http-integration",
            "rust-command"
        ]
    );
}

#[test]
fn every_builtin_template_validates_cleanly() {
    let scratch = tempfile::tempdir().unwrap();
    for template in builtin::list() {
        let dir = scratch.path().join(template.manifest.name());
        template.extract(&dir).unwrap();
        let report = validate_template_dir(&dir);
        let unexpected: Vec<&String> = report
            .warnings
            .iter()
            .filter(|w| !w.contains("post-create hook"))
            .collect();
        assert!(
            report.is_valid() && unexpected.is_empty(),
            "{}: errors {:?}, warnings {:?}",
            template.manifest.name(),
            report.errors,
            report.warnings
        );
        assert!(
            report.file_count > 5,
            "{} should ship real files",
            template.manifest.name()
        );
    }
}

#[test]
fn plugin_templates_share_one_copy_of_the_sdk_and_scaffolding() {
    let root = repo_templates();
    let shared = root.join("_shared");
    let pairs = [
        ("sdk.rs", "src/sdk.rs"),
        ("main.rs", "src/main.rs"),
        ("gitignore", ".gitignore"),
        ("jaspe.toml.tmpl", "jaspe.toml.tmpl"),
        ("workflows/ci.yml", ".github/workflows/ci.yml"),
        (
            "workflows/release.yml.tmpl",
            ".github/workflows/release.yml.tmpl",
        ),
    ];
    let mut checked = 0;
    for entry in fs::read_dir(root.join("plugin")).unwrap() {
        let template = entry.unwrap().path();
        if !template.is_dir() {
            continue;
        }
        for (source, target) in pairs {
            let expected = fs::read_to_string(shared.join(source)).unwrap();
            let actual = fs::read_to_string(template.join(target))
                .unwrap_or_else(|_| panic!("{} is missing {target}", template.display()));
            assert_eq!(
                expected,
                actual,
                "{}/{target} drifted from _shared/{source}; run scripts/sync-plugin-templates.sh",
                template.display()
            );
            checked += 1;
        }
        assert!(template.join("Cargo.toml.tmpl").is_file());
    }
    assert_eq!(checked, pairs.len() * 6);
}
