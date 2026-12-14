use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use globset::{Glob, GlobSet, GlobSetBuilder};
use jaspe_utils::fs::{
    ensure_dir, io_error, is_dir_empty, remove_dir_if_exists, set_executable, temp_sibling,
};

use crate::error::{TemplateError, TemplateResult};
use crate::manifest::{MANIFEST_FILE, TemplateManifest};
use crate::registry::INSTALL_META_FILE;
use crate::render::{Values, render, render_segment};
use crate::vars::parse_bool;

pub const TEMPLATE_SUFFIX: &str = ".tmpl";

#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {
    pub force: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone)]
pub struct GenerateReport {
    pub target: PathBuf,
    pub files: Vec<PathBuf>,
    pub hooks: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub source: PathBuf,
    pub dest: PathBuf,
    pub render: bool,
    pub executable: bool,
}

fn build_globs(patterns: &[String], label: &str) -> TemplateResult<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob =
            Glob::new(pattern.trim_start_matches("./")).map_err(|err| TemplateError::Invalid {
                path: PathBuf::from(MANIFEST_FILE),
                message: format!("invalid glob `{pattern}` in {label}: {err}"),
            })?;
        builder.add(glob);
    }
    builder.build().map_err(|err| TemplateError::Invalid {
        path: PathBuf::from(MANIFEST_FILE),
        message: format!("invalid globs in {label}: {err}"),
    })
}

fn rel_text(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

fn walk(dir: &Path, rel: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> TemplateResult<()> {
    let mut entries = fs::read_dir(dir)
        .map_err(io_error("read directory", dir))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error("read directory", dir))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let file_type = entry
            .file_type()
            .map_err(io_error("inspect", &entry.path()))?;
        if file_type.is_symlink() {
            continue;
        }
        let child_rel = rel.join(&name);
        if file_type.is_dir() {
            if name == ".git" {
                continue;
            }
            walk(&entry.path(), &child_rel, out)?;
        } else if file_type.is_file() {
            out.push((entry.path(), child_rel));
        }
    }
    Ok(())
}

pub fn plan(
    template_dir: &Path,
    manifest: &TemplateManifest,
    values: &Values,
) -> TemplateResult<Vec<PlannedFile>> {
    let ignore = build_globs(&manifest.files.ignore, "[files].ignore")?;
    let executable = build_globs(&manifest.files.executable, "[files].executable")?;
    let mut skipped_by_condition: Vec<GlobSet> = Vec::new();
    for conditional in &manifest.conditional {
        let enabled = values
            .get(&conditional.when)
            .and_then(|v| parse_bool(v))
            .unwrap_or(false);
        if !enabled {
            skipped_by_condition.push(build_globs(&conditional.paths, "[[conditional]]")?);
        }
    }

    let mut found = Vec::new();
    walk(template_dir, Path::new(""), &mut found)?;

    let mut planned = Vec::new();
    let mut seen = BTreeSet::new();
    for (source, rel) in found {
        let rel_string = rel_text(&rel);
        if rel_string == MANIFEST_FILE || rel_string == INSTALL_META_FILE {
            continue;
        }
        if ignore.is_match(&rel_string)
            || skipped_by_condition
                .iter()
                .any(|set| set.is_match(&rel_string))
        {
            continue;
        }
        let mut dest = PathBuf::new();
        let components: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let mut should_render = false;
        for (index, component) in components.iter().enumerate() {
            let is_last = index + 1 == components.len();
            let mut segment = component.as_str();
            if is_last && let Some(stripped) = segment.strip_suffix(TEMPLATE_SUFFIX) {
                segment = stripped;
                should_render = true;
            }
            dest.push(render_segment(segment, values)?);
        }
        let dest_text = rel_text(&dest);
        if !seen.insert(dest_text.clone()) {
            return Err(TemplateError::Render(format!(
                "two template files render to the same destination `{dest_text}`"
            )));
        }
        planned.push(PlannedFile {
            source,
            executable: executable.is_match(&dest_text),
            dest,
            render: should_render,
        });
    }
    Ok(planned)
}

pub(crate) fn materialize(file: &PlannedFile, values: &Values) -> TemplateResult<Vec<u8>> {
    let bytes = fs::read(&file.source).map_err(io_error("read", &file.source))?;
    if !file.render {
        return Ok(bytes);
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        TemplateError::Render(format!(
            "`{}` is marked as a template but is not valid UTF-8",
            file.source.display()
        ))
    })?;
    render(&text, values)
        .map(String::into_bytes)
        .map_err(|err| TemplateError::Render(format!("{}: {err}", rel_text(&file.dest))))
}

pub fn generate(
    template_dir: &Path,
    manifest: &TemplateManifest,
    values: &Values,
    target: &Path,
    options: &GenerateOptions,
) -> TemplateResult<GenerateReport> {
    let planned = plan(template_dir, manifest, values)?;
    let mut hooks = Vec::new();
    for hook in &manifest.hooks.post_create {
        hooks.push(render(hook, values)?);
    }

    let existing = target.exists();
    if existing {
        if !target.is_dir() {
            return Err(TemplateError::TargetNotEmpty(target.to_path_buf()));
        }
        if !is_dir_empty(target)? {
            if !options.force {
                return Err(TemplateError::TargetNotEmpty(target.to_path_buf()));
            }
            let conflicts: Vec<String> = planned
                .iter()
                .filter(|file| target.join(&file.dest).exists())
                .map(|file| rel_text(&file.dest))
                .collect();
            if !conflicts.is_empty() {
                return Err(TemplateError::WouldOverwrite(conflicts));
            }
        }
    }

    let mut contents = Vec::with_capacity(planned.len());
    for file in &planned {
        contents.push(materialize(file, values)?);
    }
    let files: Vec<PathBuf> = planned.iter().map(|f| f.dest.clone()).collect();
    if options.dry_run {
        return Ok(GenerateReport {
            target: target.to_path_buf(),
            files,
            hooks,
        });
    }

    if existing {
        write_all(target, &planned, &contents)?;
    } else {
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_dir(parent)?;
        }
        let staging = temp_sibling(target, "stage");
        ensure_dir(&staging)?;
        let outcome = write_all(&staging, &planned, &contents).and_then(|()| {
            fs::rename(&staging, target)
                .map_err(|err| TemplateError::Fs(io_error("create project directory", target)(err)))
        });
        if let Err(err) = outcome {
            let _ = remove_dir_if_exists(&staging);
            return Err(err);
        }
    }
    Ok(GenerateReport {
        target: target.to_path_buf(),
        files,
        hooks,
    })
}

fn write_all(root: &Path, planned: &[PlannedFile], contents: &[Vec<u8>]) -> TemplateResult<()> {
    for (file, bytes) in planned.iter().zip(contents) {
        let path = root.join(&file.dest);
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        let mut handle = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io_error("create", &path))?;
        handle.write_all(bytes).map_err(io_error("write", &path))?;
        drop(handle);
        if file.executable {
            set_executable(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn manifest(extra: &str) -> TemplateManifest {
        TemplateManifest::parse(
            &format!(
                "[template]\nname = \"t\"\nversion = \"1.0.0\"\n\n[[variables]]\nname = \"use_docker\"\nkind = \"bool\"\ndefault = \"false\"\n{extra}"
            ),
            Path::new("template.toml"),
        )
        .unwrap()
    }

    fn values(docker: bool) -> Values {
        let mut v = Values::new();
        v.insert("name".into(), "My App".into());
        v.insert("package_name".into(), "my-app".into());
        v.insert("use_docker".into(), docker.to_string());
        v
    }

    fn make_template(dir: &Path) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("{{package_name}}-dir")).unwrap();
        fs::write(dir.join("template.toml"), "x").unwrap();
        fs::write(dir.join("README.md.tmpl"), "# {{ name }}\n").unwrap();
        fs::write(
            dir.join("src").join("main.js"),
            "const x = {{ not_rendered }};\n",
        )
        .unwrap();
        fs::write(
            dir.join("{{package_name}}-dir").join("a.txt.tmpl"),
            "{{ package_name | upper }}",
        )
        .unwrap();
        fs::write(dir.join("Dockerfile"), "FROM scratch\n").unwrap();
        fs::write(dir.join("notes.bak"), "ignored").unwrap();
        fs::write(dir.join("run.sh"), "#!/bin/sh\n").unwrap();
        fs::write(dir.join("logo.bin"), [0u8, 159, 146, 150]).unwrap();
    }

    const EXTRA: &str = "\n[files]\nignore = [\"*.bak\"]\nexecutable = [\"run.sh\"]\n\n[[conditional]]\nwhen = \"use_docker\"\npaths = [\"Dockerfile\"]\n";

    #[test]
    fn plans_and_renders_files() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        make_template(&tpl);
        let manifest = manifest(EXTRA);
        let out = dir.path().join("out").join("my-app");
        let report = generate(
            &tpl,
            &manifest,
            &values(false),
            &out,
            &GenerateOptions::default(),
        )
        .unwrap();

        assert_eq!(
            fs::read_to_string(out.join("README.md")).unwrap(),
            "# My App\n"
        );
        assert_eq!(
            fs::read_to_string(out.join("src").join("main.js")).unwrap(),
            "const x = {{ not_rendered }};\n"
        );
        assert_eq!(
            fs::read_to_string(out.join("my-app-dir").join("a.txt")).unwrap(),
            "MY-APP"
        );
        assert_eq!(
            fs::read(out.join("logo.bin")).unwrap(),
            vec![0u8, 159, 146, 150]
        );
        assert!(!out.join("Dockerfile").exists());
        assert!(!out.join("notes.bak").exists());
        assert!(!out.join("template.toml").exists());
        assert_eq!(report.files.len(), 5);
    }

    #[test]
    fn conditional_files_follow_variables() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        make_template(&tpl);
        let out = dir.path().join("with-docker");
        generate(
            &tpl,
            &manifest(EXTRA),
            &values(true),
            &out,
            &GenerateOptions::default(),
        )
        .unwrap();
        assert!(out.join("Dockerfile").is_file());
    }

    #[test]
    fn refuses_non_empty_targets_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        make_template(&tpl);
        let out = dir.path().join("existing");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("keep.txt"), "mine").unwrap();
        let manifest = manifest(EXTRA);

        let err = generate(
            &tpl,
            &manifest,
            &values(false),
            &out,
            &GenerateOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(err, TemplateError::TargetNotEmpty(_)));

        let forced = GenerateOptions {
            force: true,
            dry_run: false,
        };
        generate(&tpl, &manifest, &values(false), &out, &forced).unwrap();
        assert_eq!(fs::read_to_string(out.join("keep.txt")).unwrap(), "mine");
        assert!(out.join("README.md").is_file());

        let err = generate(&tpl, &manifest, &values(false), &out, &forced).unwrap_err();
        assert!(
            matches!(err, TemplateError::WouldOverwrite(files) if files.iter().any(|f| f == "README.md"))
        );
    }

    #[test]
    fn failed_render_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        fs::create_dir_all(&tpl).unwrap();
        fs::write(tpl.join("good.txt"), "ok").unwrap();
        fs::write(tpl.join("bad.txt.tmpl"), "{{ missing }}").unwrap();
        let out = dir.path().join("out");
        let err = generate(
            &tpl,
            &manifest(""),
            &values(false),
            &out,
            &GenerateOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(err, TemplateError::Render(_)));
        assert!(!out.exists());
        let leftovers = fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(leftovers, 1);
    }

    #[test]
    fn dry_run_writes_nothing_and_hooks_are_rendered() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        make_template(&tpl);
        let manifest = manifest("\n[hooks]\npost_create = [\"echo {{ package_name }}\"]\n");
        let out = dir.path().join("out");
        let report = generate(
            &tpl,
            &manifest,
            &values(false),
            &out,
            &GenerateOptions {
                force: false,
                dry_run: true,
            },
        )
        .unwrap();
        assert!(!out.exists());
        assert_eq!(report.hooks, vec!["echo my-app".to_string()]);
        assert!(!report.files.is_empty());
    }

    #[test]
    fn colliding_destinations_are_detected() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        fs::create_dir_all(&tpl).unwrap();
        fs::write(tpl.join("a.txt"), "1").unwrap();
        fs::write(tpl.join("a.txt.tmpl"), "2").unwrap();
        assert!(plan(&tpl, &manifest(""), &values(false)).is_err());
    }

    #[test]
    fn hostile_variable_values_cannot_escape_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("tpl");
        fs::create_dir_all(&tpl).unwrap();
        fs::write(tpl.join("{{name}}.txt"), "x").unwrap();
        let mut hostile = values(false);
        hostile.insert("name".into(), "../../evil".into());
        assert!(plan(&tpl, &manifest(""), &hostile).is_err());
    }
}
