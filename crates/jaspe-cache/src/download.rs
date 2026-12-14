use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use jaspe_utils::fs::{io_error, unique_suffix};
use jaspe_utils::hash::StreamingHasher;
use jaspe_utils::time::now_unix;
use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::{ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};

use crate::entry::{Entry, EntryKind};
use crate::error::{CacheError, CacheResult};
use crate::store::{Cache, StoreOptions};

pub const DEFAULT_MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;

pub type ProgressFn<'a> = &'a dyn Fn(u64, Option<u64>);

pub struct DownloadRequest<'a> {
    pub url: &'a str,
    pub expected_sha256: Option<&'a str>,
    pub max_bytes: u64,
    pub headers: Vec<(&'a str, &'a str)>,
    pub ttl: Option<Duration>,
    pub force_refresh: bool,
    pub revalidate: bool,
    pub on_progress: Option<ProgressFn<'a>>,
}

impl<'a> DownloadRequest<'a> {
    pub fn new(url: &'a str) -> Self {
        Self {
            url,
            expected_sha256: None,
            max_bytes: DEFAULT_MAX_DOWNLOAD,
            headers: Vec::new(),
            ttl: None,
            force_refresh: false,
            revalidate: false,
            on_progress: None,
        }
    }

    pub fn expect_sha256(mut self, digest: &'a str) -> Self {
        self.expected_sha256 = Some(digest);
        self
    }

    pub fn max_bytes(mut self, max: u64) -> Self {
        self.max_bytes = max;
        self
    }

    pub fn header(mut self, name: &'a str, value: &'a str) -> Self {
        self.headers.push((name, value));
        self
    }

    pub fn force_refresh(mut self, force: bool) -> Self {
        self.force_refresh = force;
        self
    }

    pub fn revalidate(mut self, revalidate: bool) -> Self {
        self.revalidate = revalidate;
        self
    }

    pub fn progress(mut self, callback: ProgressFn<'a>) -> Self {
        self.on_progress = Some(callback);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheStatus {
    Hit,
    Revalidated,
    Downloaded,
    StaleFallback,
    Uncached,
}

impl CacheStatus {
    pub fn used_network(self) -> bool {
        matches!(
            self,
            CacheStatus::Revalidated | CacheStatus::Downloaded | CacheStatus::Uncached
        )
    }
}

#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub path: PathBuf,
    pub status: CacheStatus,
    pub size: u64,
    pub sha256: String,
    pub etag: Option<String>,
    pub entry: Option<Entry>,
}

impl DownloadResult {
    pub fn cleanup(&self) {
        if self.status == CacheStatus::Uncached {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct Downloader {
    cache: Cache,
    client: Client,
}

impl Downloader {
    pub fn new(cache: Cache) -> CacheResult<Self> {
        let client = Client::builder()
            .user_agent(concat!("jaspe-cli/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|err| CacheError::Download {
                url: String::new(),
                message: err.to_string(),
            })?;
        Ok(Self { cache, client })
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn fetch(&self, request: &DownloadRequest<'_>) -> CacheResult<DownloadResult> {
        let url = request.url;
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(CacheError::UnsupportedScheme(url.to_string()));
        }
        let policy = *self.cache.policy();
        let cached = if policy.enabled && !request.force_refresh {
            self.cache
                .lookup(EntryKind::Download, url)?
                .filter(|entry| {
                    request
                        .expected_sha256
                        .is_none_or(|expected| expected.eq_ignore_ascii_case(&entry.meta.sha256))
                })
        } else {
            None
        };

        if let Some(entry) = &cached
            && entry.is_fresh(now_unix())
            && !request.revalidate
        {
            self.cache.touch(entry)?;
            return Ok(result_from_entry(entry.clone(), CacheStatus::Hit));
        }

        if policy.offline {
            return match cached {
                Some(entry) => Ok(result_from_entry(entry, CacheStatus::StaleFallback)),
                None => Err(CacheError::Offline(url.to_string())),
            };
        }

        let mut builder = self.client.get(url);
        for (name, value) in &request.headers {
            builder = builder.header(*name, *value);
        }
        if let Some(entry) = &cached {
            if let Some(etag) = &entry.meta.etag {
                builder = builder.header(IF_NONE_MATCH, etag);
            }
            if let Some(modified) = &entry.meta.last_modified {
                builder = builder.header(IF_MODIFIED_SINCE, modified);
            }
        }

        let response = match builder.send() {
            Ok(response) => response,
            Err(err) => {
                return match cached {
                    Some(entry) => Ok(result_from_entry(entry, CacheStatus::StaleFallback)),
                    None => Err(CacheError::Download {
                        url: url.to_string(),
                        message: err.to_string(),
                    }),
                };
            }
        };

        let status = response.status();
        if status == StatusCode::NOT_MODIFIED
            && let Some(entry) = cached
        {
            let renewed = self.cache.mark_validated(
                &entry,
                StoreOptions {
                    ttl: request.ttl,
                    ..StoreOptions::default()
                },
            )?;
            return Ok(result_from_entry(renewed, CacheStatus::Revalidated));
        }
        if !status.is_success() {
            if status.is_server_error()
                && let Some(entry) = cached
            {
                return Ok(result_from_entry(entry, CacheStatus::StaleFallback));
            }
            return Err(CacheError::Status {
                url: url.to_string(),
                status: status.as_u16(),
            });
        }

        let etag = header_text(&response, ETAG);
        let last_modified = header_text(&response, LAST_MODIFIED);
        let total = response.content_length();
        if total.is_some_and(|len| len > request.max_bytes) {
            return Err(CacheError::TooLarge {
                url: url.to_string(),
                limit: request.max_bytes,
            });
        }

        let tmp_dir = self.cache.tmp_dir()?;
        let tmp_file = tmp_dir.join(format!("dl-{}", unique_suffix()));
        let (size, sha256) = match self.stream_to_file(response, &tmp_file, request, total) {
            Ok(done) => done,
            Err(err) => {
                let _ = fs::remove_file(&tmp_file);
                return Err(err);
            }
        };

        if let Some(expected) = request.expected_sha256
            && !expected.eq_ignore_ascii_case(&sha256)
        {
            let _ = fs::remove_file(&tmp_file);
            return Err(CacheError::Checksum {
                url: url.to_string(),
                expected: expected.to_string(),
                actual: sha256,
            });
        }

        if !policy.enabled {
            return Ok(DownloadResult {
                path: tmp_file,
                status: CacheStatus::Uncached,
                size,
                sha256,
                etag,
                entry: None,
            });
        }

        let entry = self.cache.store_file(
            url,
            &tmp_file,
            StoreOptions {
                etag: etag.clone(),
                last_modified,
                revision: None,
                ttl: request.ttl,
            },
        )?;
        Ok(DownloadResult {
            path: entry.path.clone(),
            status: CacheStatus::Downloaded,
            size,
            sha256,
            etag,
            entry: Some(entry),
        })
    }

    fn stream_to_file(
        &self,
        mut response: reqwest::blocking::Response,
        target: &std::path::Path,
        request: &DownloadRequest<'_>,
        total: Option<u64>,
    ) -> CacheResult<(u64, String)> {
        let mut file = fs::File::create(target).map_err(io_error("create", target))?;
        let mut hasher = StreamingHasher::new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut written: u64 = 0;
        loop {
            let read = response
                .read(&mut buffer)
                .map_err(|err| CacheError::Download {
                    url: request.url.to_string(),
                    message: err.to_string(),
                })?;
            if read == 0 {
                break;
            }
            written += read as u64;
            if written > request.max_bytes {
                return Err(CacheError::TooLarge {
                    url: request.url.to_string(),
                    limit: request.max_bytes,
                });
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])
                .map_err(io_error("write", target))?;
            if let Some(callback) = request.on_progress {
                callback(written, total);
            }
        }
        file.sync_all().map_err(io_error("flush", target))?;
        Ok((written, hasher.finish()))
    }
}

fn header_text(
    response: &reqwest::blocking::Response,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn result_from_entry(entry: Entry, status: CacheStatus) -> DownloadResult {
    DownloadResult {
        path: entry.path.clone(),
        status,
        size: entry.meta.size,
        sha256: entry.meta.sha256.clone(),
        etag: entry.meta.etag.clone(),
        entry: Some(entry),
    }
}
