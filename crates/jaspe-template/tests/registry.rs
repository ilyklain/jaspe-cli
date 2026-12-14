use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;
use jaspe_cache::{Cache, CachePolicy, Downloader};
use jaspe_template::fetch::Fetcher;
use jaspe_template::manifest::TemplateKind;
use jaspe_template::render::Values;
use jaspe_template::{
    GenerateOptions, Registry, Source, TemplateError, TemplateManifest, TemplateOrigin, generate,
};

const VERSION: &str = "0.1.0";

fn template_files(version: &str, readme: &str) -> Vec<(String, String)> {
    vec![
        (
            "template.toml".to_string(),
            format!(
                "[template]\nname = \"demo\"\nversion = \"{version}\"\ndescription = \"Demo\"\n\n[[variables]]\nname = \"greeting\"\ndefault = \"hello\"\n"
            ),
        ),
        (
            "README.md.tmpl".to_string(),
            format!("{readme} {{{{ name }}}} {{{{ greeting }}}}\n"),
        ),
        ("src/main.txt".to_string(), "main".to_string()),
    ]
}

fn write_template(dir: &Path, version: &str, readme: &str) {
    for (rel, content) in template_files(version, readme) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
}

fn tarball(prefix: &str, files: &[(String, String)]) -> Vec<u8> {
    let encoder = GzEncoder::new(Vec::new(), Compression::fast());
    let mut builder = tar::Builder::new(encoder);
    for (name, content) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, format!("{prefix}/{name}"), content.as_bytes())
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

struct Server {
    base: String,
    state: Arc<Mutex<(Vec<u8>, String)>>,
    requests: Arc<AtomicUsize>,
}

fn serve(initial: Vec<u8>, etag: &str) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new((initial, etag.to_string())));
    let requests = Arc::new(AtomicUsize::new(0));
    let (shared, counter) = (state.clone(), requests.clone());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let (shared, counter) = (shared.clone(), counter.clone());
            thread::spawn(move || respond(stream, &shared, &counter));
        }
    });
    Server {
        base,
        state,
        requests,
    }
}

fn respond(mut stream: TcpStream, state: &Mutex<(Vec<u8>, String)>, counter: &AtomicUsize) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let mut if_none_match = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("if-none-match:") {
            if_none_match = Some(value.trim().to_string());
        }
    }
    counter.fetch_add(1, Ordering::SeqCst);
    let (body, etag) = state.lock().unwrap().clone();
    if if_none_match.is_some_and(|v| v == etag.to_ascii_lowercase()) {
        let _ = stream.write_all(
            format!("HTTP/1.1 304 Not Modified\r\netag: {etag}\r\nconnection: close\r\n\r\n")
                .as_bytes(),
        );
        return;
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: {etag}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    registry: Registry,
    downloader: Downloader,
}

fn env(policy: CachePolicy) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let cache = Cache::open(root.join("cache"), policy);
    let registry = Registry::new(root.join("templates"), root.join("cache").join("tmp"));
    Env {
        downloader: Downloader::new(cache).unwrap(),
        registry,
        root,
        _dir: dir,
    }
}

fn values() -> Values {
    [
        ("name", "my-app"),
        ("package_name", "my-app"),
        ("greeting", "hi"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
    .collect()
}

#[test]
fn local_template_lifecycle() {
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let src = env.root.join("src-template");
    write_template(&src, "1.0.0", "v1");
    let source = Source::parse(src.to_str().unwrap(), &env.root).unwrap();

    let installed = env
        .registry
        .install(&source, &fetcher, false, VERSION)
        .unwrap();
    assert_eq!(installed.name(), "demo");
    assert!(matches!(installed.origin, TemplateOrigin::Installed(_)));

    let found = env.registry.find("demo", None).unwrap();
    assert_eq!(found.manifest.template.version, "1.0.0");
    assert!(matches!(
        env.registry
            .install(&source, &fetcher, false, VERSION)
            .unwrap_err(),
        TemplateError::AlreadyInstalled(_)
    ));
    env.registry
        .install(&source, &fetcher, true, VERSION)
        .unwrap();

    let resolved = env.registry.resolve_dir(&found).unwrap();
    let out = env.root.join("generated");
    generate(
        &resolved.path,
        &found.manifest,
        &values(),
        &out,
        &GenerateOptions::default(),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(out.join("README.md")).unwrap(),
        "v1 my-app hi\n"
    );

    let unchanged = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(!unchanged.changed);

    write_template(&src, "1.1.0", "v2");
    let updated = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(updated.changed);
    assert_eq!(
        (updated.from_version.as_str(), updated.to_version.as_str()),
        ("1.0.0", "1.1.0")
    );
    assert_eq!(
        env.registry
            .find("demo", None)
            .unwrap()
            .manifest
            .template
            .version,
        "1.1.0"
    );

    env.registry.remove("demo").unwrap();
    assert!(matches!(
        env.registry.find("demo", None).unwrap_err(),
        TemplateError::NotFound { .. }
    ));
}

#[test]
fn invalid_templates_are_rejected_at_install() {
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let src = env.root.join("bad");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("template.toml"),
        "[template]\nname = \"bad\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(src.join("x.txt.tmpl"), "{{ nope }}").unwrap();
    let source = Source::parse(src.to_str().unwrap(), &env.root).unwrap();
    assert!(matches!(
        env.registry
            .install(&source, &fetcher, false, VERSION)
            .unwrap_err(),
        TemplateError::Invalid { .. }
    ));
    assert!(env.registry.installed().unwrap().is_empty());
}

#[test]
fn incompatible_templates_are_rejected() {
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let src = env.root.join("future");
    write_template(&src, "1.0.0", "x");
    let manifest = fs::read_to_string(src.join("template.toml")).unwrap();
    fs::write(
        src.join("template.toml"),
        manifest.replace(
            "description = \"Demo\"",
            "description = \"Demo\"\nmin_jaspe = \">=9.0.0\"",
        ),
    )
    .unwrap();
    let source = Source::parse(src.to_str().unwrap(), &env.root).unwrap();
    assert!(matches!(
        env.registry
            .install(&source, &fetcher, false, VERSION)
            .unwrap_err(),
        TemplateError::Incompatible { .. }
    ));
}

#[test]
fn archive_sources_are_cached_and_revalidated() {
    let server = serve(
        tarball("demo-main", &template_files("1.0.0", "v1")),
        "\"e1\"",
    );
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let url = format!("{}/demo.tar.gz", server.base);
    let source = Source::parse(&url, &env.root).unwrap();

    let installed = env
        .registry
        .install(&source, &fetcher, false, VERSION)
        .unwrap();
    assert_eq!(installed.name(), "demo");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    let again = fetcher.fetch(&source, Default::default()).unwrap();
    assert_eq!(again.origin, jaspe_template::fetch::FetchOrigin::CacheFresh);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);

    let outcome = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(!outcome.changed);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);

    *server.state.lock().unwrap() = (
        tarball("demo-main", &template_files("2.0.0", "v2")),
        "\"e2\"".to_string(),
    );
    let outcome = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(outcome.changed);
    assert_eq!(outcome.to_version, "2.0.0");

    let info = env.downloader.cache().info().unwrap();
    assert_eq!(info.templates.entries, 1);
    assert_eq!(info.downloads.entries, 1);
}

#[test]
fn archive_without_manifest_is_rejected_and_not_cached() {
    let body = tarball(
        "x-main",
        &[("readme.txt".to_string(), "no manifest".to_string())],
    );
    let server = serve(body, "\"e\"");
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let source = Source::parse(&format!("{}/x.tgz", server.base), &env.root).unwrap();
    assert!(
        env.registry
            .install(&source, &fetcher, false, VERSION)
            .is_err()
    );
    assert_eq!(env.downloader.cache().info().unwrap().templates.entries, 0);
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn git_sources_install_and_update() {
    if !git_available() {
        eprintln!("git not available; skipping");
        return;
    }
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let repo = env.root.join("repo");
    write_template(&repo, "1.0.0", "v1");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    let url = format!("git+file://{}", repo.to_string_lossy().replace('\\', "/"));
    let source = Source::parse(&format!("{url}#main"), &env.root).unwrap();
    let installed = env
        .registry
        .install(&source, &fetcher, false, VERSION)
        .unwrap();
    assert_eq!(installed.manifest.template.version, "1.0.0");
    let TemplateOrigin::Installed(meta) = &installed.origin else {
        panic!("expected installed")
    };
    assert!(meta.revision.as_deref().is_some_and(|r| r.len() == 12));
    assert!(!installed.path.as_ref().unwrap().join(".git").exists());

    let same = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(!same.changed);

    write_template(&repo, "1.2.0", "v2");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "bump"]);
    let updated = env.registry.update("demo", &fetcher, VERSION).unwrap();
    assert!(updated.changed);
    assert_eq!(updated.to_version, "1.2.0");
    assert_ne!(updated.from_revision, updated.to_revision);
}

#[test]
fn git_failures_are_reported_cleanly() {
    if !git_available() {
        return;
    }
    let env = env(CachePolicy::default());
    let fetcher = Fetcher::new(&env.downloader);
    let missing = env.root.join("nope");
    let source = Source::parse(
        &format!(
            "git+file://{}",
            missing.to_string_lossy().replace('\\', "/")
        ),
        &env.root,
    )
    .unwrap();
    assert!(matches!(
        env.registry
            .install(&source, &fetcher, false, VERSION)
            .unwrap_err(),
        TemplateError::Git { .. }
    ));
}

#[test]
fn kind_filter_and_suggestions() {
    let env = env(CachePolicy::default());
    let err = env
        .registry
        .find("pluginn", Some(&TemplateKind::Plugin))
        .unwrap_err();
    assert!(matches!(err, TemplateError::NotFound { .. }));
    let manifest = TemplateManifest::parse(
        "[template]\nname = \"x\"\nversion = \"1.0.0\"\n",
        Path::new("t"),
    )
    .unwrap();
    assert_eq!(manifest.name(), "x");
}
