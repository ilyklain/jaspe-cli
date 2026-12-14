use crate::context::Context;
use crate::model::{DockerInfo, Ecosystem, ProjectReport};

const COMPOSE_NAMES: [&str; 4] = [
    "docker-compose.yml",
    "docker-compose.yaml",
    "compose.yml",
    "compose.yaml",
];

pub fn detect(ctx: &Context<'_>, report: &mut ProjectReport) {
    let mut dockerfiles = Vec::new();
    if ctx.is_file("Dockerfile") {
        dockerfiles.push("Dockerfile".to_string());
    }
    dockerfiles.extend(ctx.files_with_prefix("Dockerfile.", ""));
    let compose_files: Vec<String> = COMPOSE_NAMES
        .iter()
        .filter(|name| ctx.is_file(name))
        .map(|name| (*name).to_string())
        .collect();
    if dockerfiles.is_empty() && compose_files.is_empty() {
        return;
    }
    report.add_ecosystem(Ecosystem::Docker);
    let has_dockerignore = ctx.is_file(".dockerignore");
    report.docker = Some(DockerInfo {
        dockerfiles: dockerfiles.clone(),
        compose_files: compose_files.clone(),
        has_dockerignore,
    });

    if !dockerfiles.is_empty() && !has_dockerignore {
        report.warn(
            "Dockerfile found without a .dockerignore",
            Some("add .dockerignore (node_modules, target, .git, .env) to keep images small and secrets out".to_string()),
        );
    }

    for file in &dockerfiles {
        let Some(text) = ctx.read(file) else { continue };
        lint_dockerfile(file, &text, report);
    }

    if let Some(compose) = compose_files.first() {
        if report.commands.dev.is_none() {
            report.commands.dev = Some(format!("docker compose -f {compose} up"));
        }
        if report.commands.build.is_none() && dockerfiles.is_empty() {
            report.commands.build = Some(format!("docker compose -f {compose} build"));
        }
    }
    if let Some(dockerfile) = dockerfiles.first()
        && report.commands.build.is_none()
    {
        let tag = image_tag(&report.name);
        report.commands.build = Some(if dockerfile == "Dockerfile" {
            format!("docker build -t {tag} .")
        } else {
            format!("docker build -f {dockerfile} -t {tag} .")
        });
    }
    if compose_files.is_empty() {
        report.recommend(
            "Add a compose file to describe how to run the container locally.",
            None,
        );
    }
}

fn image_tag(name: &str) -> String {
    let tag: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if tag.is_empty() {
        "app".to_string()
    } else {
        tag
    }
}

fn lint_dockerfile(file: &str, text: &str, report: &mut ProjectReport) {
    let mut has_from = false;
    let mut has_user = false;
    let mut stages: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("FROM ") {
            has_from = true;
            let mut parts = line.split_whitespace().skip(1);
            let mut image = parts.next().unwrap_or_default();
            if image.starts_with("--platform") {
                image = parts.next().unwrap_or_default();
            }
            if parts
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("as"))
                && let Some(alias) = parts.next()
            {
                stages.push(alias.to_string());
            }
            let is_stage_reference = stages.iter().any(|stage| stage == image);
            let tag = image.rsplit_once(':').map(|(_, tag)| tag);
            if !is_stage_reference && image != "scratch" && !image.contains('@') {
                match tag {
                    None => report.warn(
                        format!("{file}: base image `{image}` has no tag, so `latest` is used"),
                        Some("pin a specific version tag".to_string()),
                    ),
                    Some("latest") => report.warn(
                        format!("{file}: base image `{image}` uses the `latest` tag"),
                        Some("pin a specific version tag".to_string()),
                    ),
                    Some(_) => {}
                }
            }
        }
        if upper.starts_with("USER ") {
            has_user = true;
        }
    }
    if !has_from {
        report.error(format!("{file} has no FROM instruction"), None);
    } else if !has_user {
        report.recommend(
            format!("{file} runs as root; add a USER instruction for the final stage."),
            None,
        );
    }
}
