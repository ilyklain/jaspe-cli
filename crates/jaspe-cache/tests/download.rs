use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use jaspe_cache::{Cache, CacheError, CachePolicy, CacheStatus, DownloadRequest, Downloader};
use jaspe_utils::hash::sha256_bytes;

struct TestServer {
    base: String,
    requests: Arc<AtomicUsize>,
    conditional: Arc<AtomicUsize>,
}

fn serve(body: &'static [u8], etag: &'static str) -> TestServer {
    serve_limited(body, etag, usize::MAX)
}

fn serve_limited(body: &'static [u8], etag: &'static str, limit: usize) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let conditional = Arc::new(AtomicUsize::new(0));
    let (req_count, cond_count) = (requests.clone(), conditional.clone());
    thread::spawn(move || {
        for stream in listener.incoming().take(limit) {
            let Ok(stream) = stream else { break };
            let (req_count, cond_count) = (req_count.clone(), cond_count.clone());
            thread::spawn(move || handle(stream, body, etag, &req_count, &cond_count));
        }
    });
    TestServer {
        base,
        requests,
        conditional,
    }
}

fn handle(
    mut stream: TcpStream,
    body: &[u8],
    etag: &str,
    requests: &AtomicUsize,
    conditional: &AtomicUsize,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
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
    requests.fetch_add(1, Ordering::SeqCst);
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if path == "/missing" {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        return;
    }
    if if_none_match.is_some_and(|v| v == etag.to_ascii_lowercase()) {
        conditional.fetch_add(1, Ordering::SeqCst);
        let response =
            format!("HTTP/1.1 304 Not Modified\r\netag: {etag}\r\nconnection: close\r\n\r\n");
        let _ = stream.write_all(response.as_bytes());
        return;
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: {etag}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let mut sink = Vec::new();
    let _ = reader.read_to_end(&mut sink);
}

fn downloader(dir: &std::path::Path, policy: CachePolicy) -> Downloader {
    Downloader::new(Cache::open(dir.join("cache"), policy)).unwrap()
}

#[test]
fn second_fetch_is_served_from_cache_without_network() {
    let server = serve(b"hello templates", "\"v1\"");
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::default());
    let url = format!("{}/a.tar.gz", server.base);

    let first = dl.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(first.status, CacheStatus::Downloaded);
    assert_eq!(std::fs::read(&first.path).unwrap(), b"hello templates");

    let second = dl.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(second.status, CacheStatus::Hit);
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn expired_entries_are_revalidated_with_etag() {
    let server = serve(b"payload", "\"abc\"");
    let dir = tempfile::tempdir().unwrap();
    let policy = CachePolicy::default().with_ttl(Duration::from_secs(0));
    let dl = downloader(dir.path(), policy);
    let url = format!("{}/x", server.base);

    assert_eq!(
        dl.fetch(&DownloadRequest::new(&url)).unwrap().status,
        CacheStatus::Downloaded
    );
    let again = dl.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(again.status, CacheStatus::Revalidated);
    assert_eq!(server.conditional.load(Ordering::SeqCst), 1);
    assert_eq!(std::fs::read(&again.path).unwrap(), b"payload");
}

#[test]
fn force_refresh_downloads_again() {
    let server = serve(b"payload", "\"abc\"");
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::default());
    let url = format!("{}/x", server.base);
    dl.fetch(&DownloadRequest::new(&url)).unwrap();
    let forced = dl
        .fetch(&DownloadRequest::new(&url).force_refresh(true))
        .unwrap();
    assert_eq!(forced.status, CacheStatus::Downloaded);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);
}

#[test]
fn checksum_is_enforced_and_nothing_is_cached_on_mismatch() {
    let server = serve(b"payload", "\"abc\"");
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::default());
    let url = format!("{}/x", server.base);
    let wrong = sha256_bytes(b"something else");
    let err = dl
        .fetch(&DownloadRequest::new(&url).expect_sha256(&wrong))
        .unwrap_err();
    assert!(matches!(err, CacheError::Checksum { .. }));
    assert_eq!(dl.cache().info().unwrap().downloads.entries, 0);

    let right = sha256_bytes(b"payload");
    let ok = dl
        .fetch(&DownloadRequest::new(&url).expect_sha256(&right))
        .unwrap();
    assert_eq!(ok.sha256, right);
}

#[test]
fn http_errors_and_size_limits_are_reported() {
    let server = serve(b"0123456789", "\"e\"");
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::default());
    let missing = format!("{}/missing", server.base);
    assert!(matches!(
        dl.fetch(&DownloadRequest::new(&missing)).unwrap_err(),
        CacheError::Status { status: 404, .. }
    ));
    let url = format!("{}/big", server.base);
    assert!(matches!(
        dl.fetch(&DownloadRequest::new(&url).max_bytes(4))
            .unwrap_err(),
        CacheError::TooLarge { .. }
    ));
    assert!(matches!(
        dl.fetch(&DownloadRequest::new("ftp://example.com/x"))
            .unwrap_err(),
        CacheError::UnsupportedScheme(_)
    ));
}

#[test]
fn offline_mode_uses_cache_or_fails_cleanly() {
    let server = serve(b"payload", "\"abc\"");
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{}/x", server.base);
    let online = downloader(
        dir.path(),
        CachePolicy::default().with_ttl(Duration::from_secs(0)),
    );
    online.fetch(&DownloadRequest::new(&url)).unwrap();

    let offline_policy = CachePolicy {
        offline: true,
        ..CachePolicy::default()
    };
    let offline = downloader(dir.path(), offline_policy);
    let served = offline.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(served.status, CacheStatus::StaleFallback);
    let other = format!("{}/other", server.base);
    assert!(matches!(
        offline.fetch(&DownloadRequest::new(&other)).unwrap_err(),
        CacheError::Offline(_)
    ));
}

#[test]
fn disabled_cache_still_downloads_but_does_not_store() {
    let server = serve(b"payload", "\"abc\"");
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::disabled());
    let url = format!("{}/x", server.base);
    let result = dl.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(result.status, CacheStatus::Uncached);
    assert_eq!(std::fs::read(&result.path).unwrap(), b"payload");
    assert_eq!(dl.cache().info().unwrap().downloads.entries, 0);
    result.cleanup();
    assert!(!result.path.exists());
}

#[test]
fn unreachable_server_falls_back_to_stale_entry() {
    let server = serve_limited(b"payload", "\"abc\"", 1);
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{}/x", server.base);
    let policy = CachePolicy::default().with_ttl(Duration::from_secs(0));
    let dl = downloader(dir.path(), policy);
    assert_eq!(
        dl.fetch(&DownloadRequest::new(&url)).unwrap().status,
        CacheStatus::Downloaded
    );

    thread::sleep(Duration::from_millis(200));
    let fallback = dl.fetch(&DownloadRequest::new(&url)).unwrap();
    assert_eq!(fallback.status, CacheStatus::StaleFallback);
    assert_eq!(std::fs::read(&fallback.path).unwrap(), b"payload");
}

#[test]
fn unreachable_server_without_cache_is_a_download_error() {
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = dead.local_addr().unwrap();
    drop(dead);
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), CachePolicy::default());
    let url = format!("http://{addr}/x");
    assert!(matches!(
        dl.fetch(&DownloadRequest::new(&url)).unwrap_err(),
        CacheError::Download { .. }
    ));
}
