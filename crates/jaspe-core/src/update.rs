use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_cache::{DownloadRequest, Downloader};
use jaspe_utils::archive::extract_tar_gz;
use jaspe_utils::fs::{ensure_dir, io_error, remove_dir_if_exists, set_executable, unique_suffix};
use jaspe_utils::hash::sha256_file;
use jaspe_utils::process::capture_with_timeout;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

const MAX_BINARY_ARCHIVE: u64 = 256 * 1024 * 1024;
const API_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: Version,
    pub notes: Option<String>,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

pub trait ReleaseSource {
    fn describe(&self) -> String;
    fn releases(&self) -> CoreResult<Vec<Release>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub arch: &'static str,
    pub os: &'static str,
}

impl Platform {
    pub fn current() -> Self {
        Self {
            arch: std::env::consts::ARCH,
            os: std::env::consts::OS,
        }
    }

    fn arch_aliases(&self) -> &'static [&'static str] {
        match self.arch {
            "x86_64" => &["x86_64", "amd64", "x64"],
            "aarch64" => &["aarch64", "arm64"],
            "x86" => &["i686", "i386", "x86"],
            _ => &[],
        }
    }

    fn os_aliases(&self) -> &'static [&'static str] {
        match self.os {
            "windows" => &["windows", "win64", "win32"],
            "linux" => &["linux"],
            "macos" => &["apple-darwin", "darwin", "macos", "osx"],
            _ => &[],
        }
    }

    pub fn matches(&self, asset_name: &str) -> bool {
        let name = asset_name.to_ascii_lowercase();
        (name.ends_with(".tar.gz") || name.ends_with(".tgz"))
            && self.arch_aliases().iter().any(|a| name.contains(a))
            && self.os_aliases().iter().any(|o| name.contains(o))
    }

    pub fn binary_name(&self) -> &'static str {
        if self.os == "windows" {
            "jaspe.exe"
        } else {
            "jaspe"
        }
    }
}

pub fn pick_asset<'a>(release: &'a Release, platform: &Platform) -> Option<&'a Asset> {
    release
        .assets
        .iter()
        .find(|asset| platform.matches(&asset.name))
}

pub fn newest(releases: Vec<Release>, allow_prerelease: bool) -> Option<Release> {
    releases
        .into_iter()
        .filter(|r| allow_prerelease || (!r.prerelease && r.version.pre.is_empty()))
        .max_by(|a, b| a.version.cmp(&b.version))
}

fn http_client() -> CoreResult<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("jaspe-cli/", env!("CARGO_PKG_VERSION")))
        .timeout(API_TIMEOUT)
        .build()
        .map_err(|err| CoreError::Update(err.to_string()))
}

fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text.trim().trim_start_matches('v')).ok()
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

pub struct GitHubReleases {
    repository: String,
    api_base: String,
}

impl GitHubReleases {
    pub fn new(repository: &str) -> Self {
        Self::with_api_base(repository, "https://api.github.com")
    }

    pub fn with_api_base(repository: &str, api_base: &str) -> Self {
        Self {
            repository: repository.to_string(),
            api_base: api_base.trim_end_matches('/').to_string(),
        }
    }
}

impl ReleaseSource for GitHubReleases {
    fn describe(&self) -> String {
        format!("GitHub releases of {}", self.repository)
    }

    fn releases(&self) -> CoreResult<Vec<Release>> {
        let url = format!(
            "{}/repos/{}/releases?per_page=30",
            self.api_base, self.repository
        );
        let response = http_client()?
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .map_err(|err| CoreError::Update(format!("could not reach {url}: {err}")))?;
        if !response.status().is_success() {
            return Err(CoreError::Update(format!(
                "{url} answered with HTTP {}",
                response.status().as_u16()
            )));
        }
        let parsed: Vec<GitHubRelease> = response
            .json()
            .map_err(|err| CoreError::Update(format!("unexpected response from {url}: {err}")))?;
        Ok(parsed
            .into_iter()
            .filter(|r| !r.draft)
            .filter_map(|r| {
                Some(Release {
                    version: parse_version(&r.tag_name)?,
                    notes: r.body,
                    prerelease: r.prerelease,
                    assets: r
                        .assets
                        .into_iter()
                        .map(|a| Asset {
                            sha256: a
                                .digest
                                .as_deref()
                                .and_then(|d| d.strip_prefix("sha256:"))
                                .map(str::to_string),
                            name: a.name,
                            url: a.browser_download_url,
                        })
                        .collect(),
                })
            })
            .collect())
    }
}

#[derive(Deserialize)]
struct ManifestRelease {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ManifestFile {
    Many { releases: Vec<ManifestRelease> },
    One(ManifestRelease),
}

pub struct ManifestSource {
    location: String,
}

impl ManifestSource {
    pub fn new(location: &str) -> Self {
        Self {
            location: location.to_string(),
        }
    }

    fn read(&self) -> CoreResult<String> {
        if self.location.starts_with("http://") || self.location.starts_with("https://") {
            let response = http_client()?.get(&self.location).send().map_err(|err| {
                CoreError::Update(format!("could not reach {}: {err}", self.location))
            })?;
            if !response.status().is_success() {
                return Err(CoreError::Update(format!(
                    "{} answered with HTTP {}",
                    self.location,
                    response.status().as_u16()
                )));
            }
            return response.text().map_err(|err| {
                CoreError::Update(format!("could not read {}: {err}", self.location))
            });
        }
        Ok(jaspe_utils::fs::read_to_string(Path::new(&self.location))?)
    }

    fn base_dir(&self) -> Option<PathBuf> {
        if self.location.starts_with("http") {
            return None;
        }
        Path::new(&self.location).parent().map(Path::to_path_buf)
    }
}

impl ReleaseSource for ManifestSource {
    fn describe(&self) -> String {
        format!("release manifest {}", self.location)
    }

    fn releases(&self) -> CoreResult<Vec<Release>> {
        let text = self.read()?;
        let parsed: ManifestFile = serde_json::from_str(&text).map_err(|err| {
            CoreError::Update(format!("the release manifest is not valid: {err}"))
        })?;
        let list = match parsed {
            ManifestFile::Many { releases } => releases,
            ManifestFile::One(single) => vec![single],
        };
        let base = self.base_dir();
        list.into_iter()
            .map(|r| {
                let version = parse_version(&r.version).ok_or_else(|| {
                    CoreError::Update(format!("`{}` is not a valid version", r.version))
                })?;
                let assets = r
                    .assets
                    .into_iter()
                    .map(|mut asset| {
                        let remote =
                            asset.url.starts_with("http://") || asset.url.starts_with("https://");
                        if !remote && let Some(base) = &base {
                            asset.url = base.join(&asset.url).display().to_string();
                        }
                        asset
                    })
                    .collect();
                Ok(Release {
                    version,
                    notes: r.notes,
                    prerelease: r.prerelease,
                    assets,
                })
            })
            .collect()
    }
}

pub fn source_for(repository: &str, manifest: Option<&str>) -> Box<dyn ReleaseSource> {
    match manifest {
        Some(location) => Box::new(ManifestSource::new(location)),
        None => Box::new(GitHubReleases::new(repository)),
    }
}

#[derive(Debug, Clone)]
pub struct UpdatePlan {
    pub release: Release,
    pub asset: Asset,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub enum Check {
    UpToDate { current: Version, latest: Version },
    Available(Box<UpdatePlan>),
}

fn is_remote(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn checksum_for(release: &Release, asset: &Asset) -> CoreResult<String> {
    if let Some(digest) = &asset.sha256 {
        return normalise_digest(digest);
    }
    let sibling = release
        .assets
        .iter()
        .find(|a| a.name == format!("{}.sha256", asset.name));
    let Some(sibling) = sibling else {
        return Err(CoreError::Update(format!(
            "release {} publishes no SHA-256 checksum for `{}`; refusing to install an unverified binary",
            release.version, asset.name
        )));
    };
    let text = if is_remote(&sibling.url) {
        http_client()?
            .get(&sibling.url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
            .map_err(|err| CoreError::Update(format!("could not fetch {}: {err}", sibling.url)))?
    } else {
        jaspe_utils::fs::read_to_string(Path::new(&sibling.url))?
    };
    let token = text.split_whitespace().next().unwrap_or_default();
    normalise_digest(token)
}

fn normalise_digest(text: &str) -> CoreResult<String> {
    let digest = text
        .trim()
        .trim_start_matches("sha256:")
        .to_ascii_lowercase();
    if digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(digest)
    } else {
        Err(CoreError::Update(format!(
            "`{text}` is not a SHA-256 digest"
        )))
    }
}

pub fn check(
    source: &dyn ReleaseSource,
    current: &Version,
    allow_prerelease: bool,
    platform: &Platform,
) -> CoreResult<Check> {
    let releases = source.releases()?;
    let Some(release) = newest(releases, allow_prerelease) else {
        return Err(CoreError::Update(format!(
            "{} lists no usable releases",
            source.describe()
        )));
    };
    if &release.version <= current {
        return Ok(Check::UpToDate {
            current: current.clone(),
            latest: release.version,
        });
    }
    let asset = pick_asset(&release, platform).cloned().ok_or_else(|| {
        CoreError::Update(format!(
            "release {} has no download for {}-{}",
            release.version, platform.arch, platform.os
        ))
    })?;
    let sha256 = checksum_for(&release, &asset)?;
    Ok(Check::Available(Box::new(UpdatePlan {
        release,
        asset,
        sha256,
    })))
}

pub fn default_verifier(binary: &Path, expected: &Version) -> Result<(), String> {
    let mut command = std::process::Command::new(binary);
    command.arg("--version");
    let output =
        capture_with_timeout(command, Duration::from_secs(15)).map_err(|err| err.to_string())?;
    if !output.success() {
        return Err("the downloaded binary failed to start".to_string());
    }
    if !output.stdout.contains(&expected.to_string()) {
        return Err(format!(
            "the downloaded binary reports `{}` instead of {expected}",
            output.stdout.trim()
        ));
    }
    Ok(())
}

fn find_binary(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && entry.file_name().to_string_lossy() == name {
            return Some(path);
        }
        if path.is_dir() {
            subdirs.push(path);
        }
    }
    if depth == 0 {
        return None;
    }
    subdirs
        .into_iter()
        .find_map(|d| find_binary(&d, name, depth - 1))
}

fn old_path(exe: &Path) -> PathBuf {
    let mut name = exe
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".old");
    exe.with_file_name(name)
}

pub fn cleanup_leftovers(exe: &Path) {
    let _ = fs::remove_file(old_path(exe));
}

pub fn install_binary(new_binary: &Path, exe: &Path) -> CoreResult<()> {
    let mut staged_name = exe
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    staged_name.push(format!(".new-{}", unique_suffix()));
    let staged = exe.with_file_name(staged_name);
    fs::copy(new_binary, &staged).map_err(io_error("copy", new_binary))?;
    if let Err(err) = set_executable(&staged) {
        let _ = fs::remove_file(&staged);
        return Err(err.into());
    }
    let backup = old_path(exe);
    let _ = fs::remove_file(&backup);
    if let Err(err) = fs::rename(exe, &backup) {
        let _ = fs::remove_file(&staged);
        return Err(CoreError::Update(format!(
            "could not move the current binary aside: {err}"
        )));
    }
    if let Err(err) = fs::rename(&staged, exe) {
        let _ = fs::rename(&backup, exe);
        let _ = fs::remove_file(&staged);
        return Err(CoreError::Update(format!(
            "could not install the new binary: {err}"
        )));
    }
    let _ = fs::remove_file(&backup);
    Ok(())
}

pub fn apply(
    downloader: &Downloader,
    plan: &UpdatePlan,
    exe: &Path,
    scratch_root: &Path,
    platform: &Platform,
    verify: &dyn Fn(&Path, &Version) -> Result<(), String>,
) -> CoreResult<()> {
    ensure_dir(scratch_root)?;
    let scratch = scratch_root.join(format!("update-{}", unique_suffix()));
    ensure_dir(&scratch)?;
    let outcome = (|| {
        let archive: PathBuf;
        let mut cleanup: Option<jaspe_cache::DownloadResult> = None;
        if is_remote(&plan.asset.url) {
            let request = DownloadRequest::new(&plan.asset.url)
                .expect_sha256(&plan.sha256)
                .max_bytes(MAX_BINARY_ARCHIVE)
                .force_refresh(true);
            let result = downloader.fetch(&request)?;
            archive = result.path.clone();
            cleanup = Some(result);
        } else {
            archive = PathBuf::from(&plan.asset.url);
            let actual = sha256_file(&archive)?;
            if actual != plan.sha256 {
                return Err(CoreError::Update(format!(
                    "checksum mismatch for `{}`: expected {}, got {actual}",
                    plan.asset.name, plan.sha256
                )));
            }
        }
        let extracted = scratch.join("extracted");
        extract_tar_gz(&archive, &extracted, 0)?;
        if let Some(result) = cleanup {
            result.cleanup();
        }
        let binary = find_binary(&extracted, platform.binary_name(), 3).ok_or_else(|| {
            CoreError::Update(format!(
                "the archive does not contain `{}`",
                platform.binary_name()
            ))
        })?;
        set_executable(&binary)?;
        verify(&binary, &plan.release.version).map_err(CoreError::Update)?;
        install_binary(&binary, exe)
    })();
    let _ = remove_dir_if_exists(&scratch);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use jaspe_utils::hash::sha256_bytes;

    fn linux() -> Platform {
        Platform {
            arch: "x86_64",
            os: "linux",
        }
    }

    fn windows() -> Platform {
        Platform {
            arch: "x86_64",
            os: "windows",
        }
    }

    fn release(version: &str, pre: bool, names: &[&str]) -> Release {
        Release {
            version: Version::parse(version).unwrap(),
            notes: None,
            prerelease: pre,
            assets: names
                .iter()
                .map(|n| Asset {
                    name: n.to_string(),
                    url: format!("https://x/{n}"),
                    sha256: None,
                })
                .collect(),
        }
    }

    #[test]
    fn asset_matching_by_platform() {
        let r = release(
            "1.0.0",
            false,
            &[
                "jaspe-1.0.0-x86_64-unknown-linux-gnu.tar.gz",
                "jaspe-1.0.0-x86_64-pc-windows-msvc.tar.gz",
                "jaspe-1.0.0-aarch64-apple-darwin.tar.gz",
                "jaspe-1.0.0-x86_64-pc-windows-msvc.tar.gz.sha256",
            ],
        );
        assert!(pick_asset(&r, &linux()).unwrap().name.contains("linux"));
        assert!(
            pick_asset(&r, &windows())
                .unwrap()
                .name
                .ends_with("msvc.tar.gz")
        );
        let mac = Platform {
            arch: "aarch64",
            os: "macos",
        };
        assert!(pick_asset(&r, &mac).unwrap().name.contains("darwin"));
        let other = Platform {
            arch: "aarch64",
            os: "linux",
        };
        assert!(pick_asset(&r, &other).is_none());
    }

    #[test]
    fn newest_respects_prerelease_flag() {
        let list = vec![
            release("1.0.0", false, &[]),
            release("1.1.0-beta.1", true, &[]),
            release("0.9.0", false, &[]),
        ];
        assert_eq!(
            newest(list.clone(), false).unwrap().version.to_string(),
            "1.0.0"
        );
        assert_eq!(
            newest(list, true).unwrap().version.to_string(),
            "1.1.0-beta.1"
        );
    }

    struct Fixed(Vec<Release>);

    impl ReleaseSource for Fixed {
        fn describe(&self) -> String {
            "fixed".to_string()
        }

        fn releases(&self) -> CoreResult<Vec<Release>> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn check_reports_current_newer_and_unverifiable() {
        let current = Version::new(1, 0, 0);
        let same = Fixed(vec![release("1.0.0", false, &[])]);
        assert!(matches!(
            check(&same, &current, false, &linux()).unwrap(),
            Check::UpToDate { .. }
        ));

        let mut newer = release("1.2.0", false, &["jaspe-1.2.0-x86_64-linux.tar.gz"]);
        let unverifiable = check(&Fixed(vec![newer.clone()]), &current, false, &linux());
        assert!(unverifiable.unwrap_err().to_string().contains("checksum"));

        newer.assets[0].sha256 = Some("a".repeat(64));
        assert!(matches!(
            check(&Fixed(vec![newer.clone()]), &current, false, &linux()).unwrap(),
            Check::Available(_)
        ));
        assert!(
            check(
                &Fixed(vec![newer]),
                &current,
                false,
                &Platform {
                    arch: "aarch64",
                    os: "windows"
                }
            )
            .is_err()
        );
    }

    #[test]
    fn manifest_source_resolves_relative_assets() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("releases.json");
        fs::write(
            &manifest,
            r#"{"releases":[{"version":"v2.0.0","notes":"hi","assets":[{"name":"jaspe-x86_64-linux.tar.gz","url":"pkg/a.tar.gz","sha256":"abc"}]}]}"#,
        )
        .unwrap();
        let releases = ManifestSource::new(&manifest.display().to_string())
            .releases()
            .unwrap();
        assert_eq!(releases[0].version, Version::new(2, 0, 0));
        assert!(releases[0].assets[0].url.ends_with("a.tar.gz"));
        assert!(Path::new(&releases[0].assets[0].url).starts_with(dir.path()));
    }

    #[test]
    fn manifest_with_a_bad_version_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("m.json");
        fs::write(&manifest, r#"{"version":"not-a-version","assets":[]}"#).unwrap();
        assert!(
            ManifestSource::new(&manifest.display().to_string())
                .releases()
                .is_err()
        );
    }

    fn build_package(dir: &Path, binary_name: &str, contents: &str) -> (PathBuf, String) {
        let staging = dir.join("pkg");
        fs::create_dir_all(staging.join("jaspe-2.0.0")).unwrap();
        fs::write(staging.join("jaspe-2.0.0").join(binary_name), contents).unwrap();
        let archive = dir.join("jaspe-2.0.0-x86_64-linux.tar.gz");
        jaspe_utils::archive::pack_tar_gz(&staging, &archive, None).unwrap();
        let digest = sha256_bytes(&fs::read(&archive).unwrap());
        (archive, digest)
    }

    fn plan_for(archive: &Path, digest: &str) -> UpdatePlan {
        let asset = Asset {
            name: "jaspe-2.0.0-x86_64-linux.tar.gz".to_string(),
            url: archive.display().to_string(),
            sha256: Some(digest.to_string()),
        };
        UpdatePlan {
            release: Release {
                version: Version::new(2, 0, 0),
                notes: None,
                prerelease: false,
                assets: vec![asset.clone()],
            },
            asset,
            sha256: digest.to_string(),
        }
    }

    #[test]
    fn apply_replaces_the_binary_after_verification() {
        let dir = tempfile::tempdir().unwrap();
        let (archive, digest) = build_package(dir.path(), "jaspe", "NEW BINARY");
        let exe = dir.path().join("current-jaspe");
        fs::write(&exe, "OLD BINARY").unwrap();
        let downloader = Downloader::new(jaspe_cache::Cache::open(
            dir.path().join("cache"),
            Default::default(),
        ))
        .unwrap();
        let plan = plan_for(&archive, &digest);
        apply(
            &downloader,
            &plan,
            &exe,
            &dir.path().join("scratch"),
            &linux(),
            &|_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "NEW BINARY");
        assert!(!old_path(&exe).exists());
        assert!(!dir.path().join("scratch").join("x").exists());
    }

    #[test]
    fn apply_refuses_bad_checksums_and_failed_verification() {
        let dir = tempfile::tempdir().unwrap();
        let (archive, digest) = build_package(dir.path(), "jaspe", "NEW BINARY");
        let exe = dir.path().join("current-jaspe");
        fs::write(&exe, "OLD BINARY").unwrap();
        let downloader = Downloader::new(jaspe_cache::Cache::open(
            dir.path().join("cache"),
            Default::default(),
        ))
        .unwrap();

        let mut tampered = plan_for(&archive, &digest);
        tampered.sha256 = "0".repeat(64);
        let err = apply(
            &downloader,
            &tampered,
            &exe,
            &dir.path().join("s"),
            &linux(),
            &|_, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("checksum"));

        let plan = plan_for(&archive, &digest);
        let err = apply(
            &downloader,
            &plan,
            &exe,
            &dir.path().join("s"),
            &linux(),
            &|_, _| Err("broken".into()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("broken"));
        assert_eq!(fs::read_to_string(&exe).unwrap(), "OLD BINARY");
    }

    #[test]
    fn archives_without_the_binary_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let (archive, digest) = build_package(dir.path(), "something-else", "x");
        let exe = dir.path().join("current-jaspe");
        fs::write(&exe, "OLD").unwrap();
        let downloader = Downloader::new(jaspe_cache::Cache::open(
            dir.path().join("cache"),
            Default::default(),
        ))
        .unwrap();
        let err = apply(
            &downloader,
            &plan_for(&archive, &digest),
            &exe,
            &dir.path().join("s"),
            &linux(),
            &|_, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("does not contain"));
        assert_eq!(fs::read_to_string(&exe).unwrap(), "OLD");
    }
}
