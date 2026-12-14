use std::fs;
use std::path::Path;

use include_dir::{Dir, DirEntry, include_dir};
use jaspe_utils::fs::{ensure_dir, io_error, set_executable};

use crate::error::TemplateResult;
use crate::manifest::{MANIFEST_FILE, TemplateManifest};

static TEMPLATES: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../templates");

#[derive(Debug, Clone)]
pub struct BuiltinTemplate {
    pub manifest: TemplateManifest,
    root: &'static Dir<'static>,
}

fn collect<'a>(dir: &'a Dir<'static>, depth: usize, out: &mut Vec<&'a Dir<'static>>) {
    if dir.get_file(dir.path().join(MANIFEST_FILE)).is_some() && depth > 0 {
        out.push(dir);
        return;
    }
    if depth >= 2 {
        return;
    }
    for entry in dir.entries() {
        if let DirEntry::Dir(child) = entry {
            collect(child, depth + 1, out);
        }
    }
}

pub fn list() -> Vec<BuiltinTemplate> {
    let mut roots = Vec::new();
    collect(&TEMPLATES, 0, &mut roots);
    let mut templates: Vec<BuiltinTemplate> = roots
        .into_iter()
        .filter_map(|root| {
            let file = root.get_file(root.path().join(MANIFEST_FILE))?;
            let text = file.contents_utf8()?;
            let manifest = TemplateManifest::parse(text, file.path()).ok()?;
            Some(BuiltinTemplate { manifest, root })
        })
        .collect();
    templates.sort_by(|a, b| {
        (a.manifest.template.kind.label(), a.manifest.name())
            .cmp(&(b.manifest.template.kind.label(), b.manifest.name()))
    });
    templates
}

impl BuiltinTemplate {
    pub fn extract(&self, dest: &Path) -> TemplateResult<()> {
        ensure_dir(dest)?;
        write_dir(self.root, self.root.path(), dest)
    }
}

fn write_dir(dir: &Dir<'static>, base: &Path, dest: &Path) -> TemplateResult<()> {
    for entry in dir.entries() {
        match entry {
            DirEntry::Dir(child) => write_dir(child, base, dest)?,
            DirEntry::File(file) => {
                let relative = file.path().strip_prefix(base).unwrap_or(file.path());
                let target = dest.join(relative);
                if let Some(parent) = target.parent() {
                    ensure_dir(parent)?;
                }
                fs::write(&target, file.contents()).map_err(io_error("write", &target))?;
                if relative.extension().is_some_and(|ext| ext == "sh") {
                    set_executable(&target)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_does_not_panic() {
        let _ = list();
    }
}
