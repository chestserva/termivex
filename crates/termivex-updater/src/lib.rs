//! Native GitHub Releases updater for Termivex (`chestserva/termivex`).
//!
//! Replaces Cloudflare R2 / Tauri updater with direct GitHub Releases API checks,
//! ETag caching (HTTP 304 costs zero rate-limit quota), and SHA-256 checksum verification.

pub mod install;

pub use install::{
    InstallCapability, InstallOutcome, can_one_click_install, cleanup_stale_update_files,
    detect_install_capability, install_and_relaunch,
};

use futures::StreamExt;
use reqwest::header::{ACCEPT_RANGES, CONTENT_LENGTH, ETAG, IF_NONE_MATCH, RANGE, USER_AGENT};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const DEFAULT_OWNER: &str = "chestserva";
pub const DEFAULT_REPO: &str = "termivex";

/// Number of independent concurrent HTTP Range streams used when downloading release binaries.
/// Using separate TCP connections dramatically speeds up GitHub Releases CDN downloads on ISPs
/// that throttle individual streams.
const PARALLEL_DOWNLOAD_STREAMS: usize = 6;
/// Minimum asset size (2 MiB) before splitting into parallel range requests.
const PARALLEL_MIN_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum retry attempts per chunk on transient stream errors.
const CHUNK_MAX_RETRIES: usize = 2;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Invalid version '{0}': {1}")]
    InvalidVersion(String, semver::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("No downloadable release asset found for this platform")]
    NoMatchingAsset,

    #[error("SHA-256 verification failed: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("Install error: {0}")]
    Install(String),
}

impl UpdaterError {
    /// Returns a polite, gentle, non-technical message suitable for end-user notices.
    pub fn user_friendly_message(&self) -> String {
        match self {
            Self::Http(err) => {
                if err.is_timeout() || err.is_body() || err.is_decode() {
                    "The update couldn't finish downloading — your internet connection may be busy or temporarily slow. Please try again in a moment."
                        .to_string()
                } else if err.is_connect() {
                    "We couldn't reach the update server right now. Please check your internet connection and try again."
                        .to_string()
                } else if matches!(
                    err.status().map(|s| s.as_u16()),
                    Some(403 | 429 | 502 | 503 | 504)
                ) {
                    "The update service is briefly busy right now. Please wait a moment and try again."
                        .to_string()
                } else {
                    "Your connection was briefly interrupted while reaching the update server. Please try again in a moment."
                        .to_string()
                }
            }
            Self::ChecksumMismatch { .. } => {
                "The downloaded update didn't pass our safety check, so nothing was changed. Please try downloading it again."
                    .to_string()
            }
            Self::NoMatchingAsset => {
                "An automatic update package isn't ready for this system just yet. You can check the latest release on GitHub anytime."
                    .to_string()
            }
            Self::InvalidVersion(..) => {
                "We received an unexpected release version while checking for updates. Please try again in a moment."
                    .to_string()
            }
            Self::Io(..) => {
                "We couldn't save the update file on your device. Please make sure there's enough free disk space and try again."
                    .to_string()
            }
            Self::Install(detail) => {
                let lower = detail.to_lowercase();
                if lower.contains("cancelled") || lower.contains("canceled") {
                    "The update was cancelled, so nothing was changed. You can start it again whenever you're ready."
                        .to_string()
                } else {
                    "We couldn't finish installing the update just now. Your current version is untouched — please try again in a moment."
                        .to_string()
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub sha256sums_url: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckResult {
    UpToDate,
    UpdateAvailable(ReleaseInfo),
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub struct GitHubUpdater {
    client: reqwest::Client,
    download_client: reqwest::Client,
    owner: String,
    repo: String,
    etag: Option<String>,
}

fn build_download_client() -> reqwest::Client {
    // Release binaries (~15–25 MB) must not abort after a fixed total wall-clock timeout
    // on busy or slower connections; only time out if connecting stalls or no bytes arrive.
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .expect("build reqwest download client")
}

impl GitHubUpdater {
    pub fn new(owner: impl Into<String>, repo: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("build reqwest client");
        let download_client = build_download_client();
        Self {
            client,
            download_client,
            owner: owner.into(),
            repo: repo.into(),
            etag: None,
        }
    }

    pub fn for_termivex() -> Self {
        Self::new(DEFAULT_OWNER, DEFAULT_REPO)
    }

    pub fn latest_api_url(&self) -> String {
        format!(
            "https://api.github.com/repos/{}/{}/releases/latest",
            self.owner, self.repo
        )
    }

    pub async fn check_for_update(
        &mut self,
        current_version: &str,
    ) -> Result<UpdateCheckResult, UpdaterError> {
        let current = Version::parse(current_version.trim_start_matches('v'))
            .map_err(|e| UpdaterError::InvalidVersion(current_version.into(), e))?;

        let mut req = self
            .client
            .get(self.latest_api_url())
            .header(USER_AGENT, format!("termivex/{current_version}"))
            .header("Accept", "application/vnd.github+json");

        if let Some(ref etag) = self.etag {
            req = req.header(IF_NONE_MATCH, etag);
        }

        let resp = req.send().await?;
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(UpdateCheckResult::UpToDate);
        }
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            // No release published yet
            return Ok(UpdateCheckResult::UpToDate);
        }
        let resp = resp.error_for_status()?;
        if let Some(val) = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()) {
            self.etag = Some(val.to_string());
        }

        let release: GhRelease = resp.json().await?;
        if release.draft || release.prerelease {
            return Ok(UpdateCheckResult::UpToDate);
        }

        let remote_str = release.tag_name.trim_start_matches('v');
        let remote = Version::parse(remote_str)
            .map_err(|e| UpdaterError::InvalidVersion(release.tag_name.clone(), e))?;

        if remote <= current {
            return Ok(UpdateCheckResult::UpToDate);
        }

        let prefer_arch_pkg = matches!(
            detect_install_capability(),
            InstallCapability::PackageManaged {
                manager_hint: Some(ref m)
            } if m == "pacman"
        );
        let selected = pick_platform_asset(&release.assets, prefer_arch_pkg);
        let sha256sums_url = release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
            .map(|a| a.browser_download_url.clone());

        Ok(UpdateCheckResult::UpdateAvailable(ReleaseInfo {
            version: remote.to_string(),
            tag_name: release.tag_name,
            notes: release.body.unwrap_or_default(),
            html_url: release.html_url,
            asset_name: selected.map(|a| a.name.clone()),
            asset_url: selected.map(|a| a.browser_download_url.clone()),
            sha256sums_url,
            published_at: release.published_at,
        }))
    }

    /// Download the platform asset and verify SHA-256 against `SHA256SUMS.txt` when present.
    ///
    /// Automatically probes for HTTP `Range` support and downloads large release binaries over
    /// multiple concurrent connections (falling back to single-stream download seamlessly if the
    /// server does not support byte ranges).
    pub async fn download_and_verify<F>(
        &self,
        release: &ReleaseInfo,
        dest_dir: &Path,
        on_progress: F,
    ) -> Result<PathBuf, UpdaterError>
    where
        F: Fn(u64, u64),
    {
        self.download_and_verify_with_threshold(release, dest_dir, PARALLEL_MIN_BYTES, on_progress)
            .await
    }

    async fn download_and_verify_with_threshold<F>(
        &self,
        release: &ReleaseInfo,
        dest_dir: &Path,
        parallel_min_bytes: u64,
        on_progress: F,
    ) -> Result<PathBuf, UpdaterError>
    where
        F: Fn(u64, u64),
    {
        let asset_name = release
            .asset_name
            .as_deref()
            .ok_or(UpdaterError::NoMatchingAsset)?;
        let asset_url = release
            .asset_url
            .as_deref()
            .ok_or(UpdaterError::NoMatchingAsset)?;

        tokio::fs::create_dir_all(dest_dir).await?;
        let dest_path = dest_dir.join(asset_name);

        let actual_hex = if let Some((resolved_url, total)) = self
            .probe_range_support(asset_url, parallel_min_bytes)
            .await
        {
            match self
                .download_parallel(
                    &resolved_url,
                    asset_name,
                    dest_dir,
                    &dest_path,
                    total,
                    &on_progress,
                )
                .await
            {
                Ok(hex) => hex,
                Err(ParallelFallback::UnsupportedByServer) => {
                    self.download_single_stream(asset_url, &dest_path, &on_progress)
                        .await?
                }
                Err(ParallelFallback::Error(e)) => return Err(e),
            }
        } else {
            self.download_single_stream(asset_url, &dest_path, &on_progress)
                .await?
        };

        if let Some(ref sums_url) = release.sha256sums_url {
            let sums_text = self
                .client
                .get(sums_url)
                .header(USER_AGENT, "termivex-updater")
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            if let Some(expected_hex) = parse_sha256_sums(&sums_text, asset_name)
                && !expected_hex.eq_ignore_ascii_case(&actual_hex)
            {
                let _ = tokio::fs::remove_file(&dest_path).await;
                return Err(UpdaterError::ChecksumMismatch {
                    expected: expected_hex,
                    actual: actual_hex,
                });
            }
        }

        Ok(dest_path)
    }

    /// Resolve redirects and inspect whether the asset server advertises `Accept-Ranges: bytes`
    /// and a known `Content-Length` large enough to benefit from parallel chunked download.
    async fn probe_range_support(&self, asset_url: &str, min_bytes: u64) -> Option<(String, u64)> {
        let resp = self
            .download_client
            .head(asset_url)
            .header(USER_AGENT, "termivex-updater")
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let accepts_bytes = resp
            .headers()
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
        if !accepts_bytes {
            return None;
        }
        let total = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .or_else(|| resp.content_length())?;
        if total < min_bytes {
            return None;
        }
        Some((resp.url().to_string(), total))
    }

    async fn download_parallel<F>(
        &self,
        resolved_url: &str,
        asset_name: &str,
        dest_dir: &Path,
        dest_path: &Path,
        total: u64,
        on_progress: &F,
    ) -> Result<String, ParallelFallback>
    where
        F: Fn(u64, u64),
    {
        let ranges = compute_byte_ranges(total, PARALLEL_DOWNLOAD_STREAMS);
        if ranges.len() <= 1 {
            return Err(ParallelFallback::UnsupportedByServer);
        }

        let part_paths: Vec<PathBuf> = (0..ranges.len())
            .map(|i| dest_dir.join(format!(".{asset_name}.part.{i}")))
            .collect();
        let downloaded = AtomicU64::new(0);

        let futures = ranges.iter().enumerate().map(|(idx, &(start, end))| {
            let part_path = part_paths[idx].clone();
            let downloaded_ref = &downloaded;
            async move {
                // Separate client per chunk guarantees independent TCP connections.
                let chunk_client = build_download_client();
                let expected_len = end - start + 1;

                for attempt in 0..=CHUNK_MAX_RETRIES {
                    let mut written_this_attempt: u64 = 0;
                    let attempt_res: Result<(), ParallelFallback> = async {
                        let resp = chunk_client
                            .get(resolved_url)
                            .header(USER_AGENT, "termivex-updater")
                            .header(RANGE, format!("bytes={start}-{end}"))
                            .send()
                            .await
                            .map_err(|e| ParallelFallback::Error(UpdaterError::Http(e)))?
                            .error_for_status()
                            .map_err(|e| ParallelFallback::Error(UpdaterError::Http(e)))?;

                        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                            return Err(ParallelFallback::UnsupportedByServer);
                        }

                        let mut file = tokio::fs::File::create(&part_path)
                            .await
                            .map_err(|e| ParallelFallback::Error(UpdaterError::Io(e)))?;
                        let mut stream = resp.bytes_stream();
                        while let Some(chunk) = stream.next().await {
                            let bytes = chunk
                                .map_err(|e| ParallelFallback::Error(UpdaterError::Http(e)))?;
                            file.write_all(&bytes)
                                .await
                                .map_err(|e| ParallelFallback::Error(UpdaterError::Io(e)))?;
                            let n = bytes.len() as u64;
                            written_this_attempt += n;
                            let done = downloaded_ref.fetch_add(n, Ordering::Relaxed) + n;
                            on_progress(done.min(total), total);
                        }
                        file.flush()
                            .await
                            .map_err(|e| ParallelFallback::Error(UpdaterError::Io(e)))?;

                        if written_this_attempt != expected_len {
                            return Err(ParallelFallback::Error(UpdaterError::Io(
                                std::io::Error::new(
                                    std::io::ErrorKind::UnexpectedEof,
                                    format!(
                                        "incomplete chunk {idx}: expected {expected_len}, got {written_this_attempt}"
                                    ),
                                ),
                            )));
                        }
                        Ok(())
                    }
                    .await;

                    match attempt_res {
                        Ok(()) => return Ok(()),
                        Err(ParallelFallback::UnsupportedByServer) => {
                            return Err(ParallelFallback::UnsupportedByServer);
                        }
                        Err(ParallelFallback::Error(e)) => {
                            if written_this_attempt > 0 {
                                downloaded_ref.fetch_sub(written_this_attempt, Ordering::Relaxed);
                            }
                            let _ = tokio::fs::remove_file(&part_path).await;
                            if attempt == CHUNK_MAX_RETRIES {
                                return Err(ParallelFallback::Error(e));
                            }
                        }
                    }
                }
                unreachable!()
            }
        });

        if let Err(err) = futures::future::try_join_all(futures).await {
            cleanup_part_files(&part_paths).await;
            return Err(err);
        }

        // Assemble parts sequentially into `dest_path` while computing SHA-256.
        let merge_res: Result<String, UpdaterError> = async {
            let mut out = tokio::fs::File::create(dest_path).await?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 128 * 1024];
            let mut total_merged: u64 = 0;

            for part_path in &part_paths {
                let mut part = tokio::fs::File::open(part_path).await?;
                loop {
                    let n = part.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    out.write_all(&buf[..n]).await?;
                    total_merged += n as u64;
                }
            }
            out.flush().await?;
            drop(out);

            if total_merged != total {
                let _ = tokio::fs::remove_file(dest_path).await;
                return Err(UpdaterError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!("assembled size mismatch: expected {total}, got {total_merged}"),
                )));
            }
            on_progress(total, total);
            Ok(hex_encode(&hasher.finalize()))
        }
        .await;

        cleanup_part_files(&part_paths).await;
        match merge_res {
            Ok(hex) => Ok(hex),
            Err(e) => {
                let _ = tokio::fs::remove_file(dest_path).await;
                Err(ParallelFallback::Error(e))
            }
        }
    }

    async fn download_single_stream<F>(
        &self,
        asset_url: &str,
        dest_path: &Path,
        on_progress: &F,
    ) -> Result<String, UpdaterError>
    where
        F: Fn(u64, u64),
    {
        let resp = self
            .download_client
            .get(asset_url)
            .header(USER_AGENT, "termivex-updater")
            .send()
            .await?
            .error_for_status()?;

        let total = resp.content_length().unwrap_or(0);
        let mut downloaded = 0u64;
        let mut hasher = Sha256::new();
        let mut file = tokio::fs::File::create(dest_path).await?;
        let mut stream = resp.bytes_stream();

        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(dest_path).await;
                    return Err(UpdaterError::Http(e));
                }
            };
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk).await {
                drop(file);
                let _ = tokio::fs::remove_file(dest_path).await;
                return Err(UpdaterError::Io(e));
            }
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush().await?;
        drop(file);

        Ok(hex_encode(&hasher.finalize()))
    }
}

enum ParallelFallback {
    UnsupportedByServer,
    Error(UpdaterError),
}

async fn cleanup_part_files(paths: &[PathBuf]) {
    for p in paths {
        let _ = tokio::fs::remove_file(p).await;
    }
}

/// Partition `total` bytes into up to `parts` contiguous inclusive `[start, end]` ranges.
pub fn compute_byte_ranges(total: u64, parts: usize) -> Vec<(u64, u64)> {
    if total == 0 || parts == 0 {
        return Vec::new();
    }
    let count = (parts as u64).min(total);
    let base = total / count;
    let rem = total % count;
    let mut ranges = Vec::with_capacity(count as usize);
    let mut cursor = 0u64;
    for i in 0..count {
        let len = base + u64::from(i < rem);
        let end = cursor + len - 1;
        ranges.push((cursor, end));
        cursor = end + 1;
    }
    ranges
}

fn pick_platform_asset(assets: &[GhAsset], prefer_arch_pkg: bool) -> Option<&GhAsset> {
    let patterns: &[&str] = if cfg!(target_os = "windows") {
        &[
            "windows-x86_64-setup.exe",
            "setup.exe",
            "windows-x86_64.zip",
            ".msi",
            ".exe",
        ]
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            &[
                "macos-aarch64.tar.gz",
                "macos-aarch64.dmg",
                ".tar.gz",
                ".dmg",
                "macos",
                "darwin",
            ]
        } else {
            &[
                "macos-x86_64.tar.gz",
                "macos-x86_64.dmg",
                ".tar.gz",
                ".dmg",
                "macos",
                "darwin",
            ]
        }
    } else if prefer_arch_pkg {
        &[".pkg.tar.zst", "linux-x86_64.tar.gz", ".AppImage", ".deb"]
    } else {
        &["linux-x86_64.tar.gz", ".AppImage", ".pkg.tar.zst", ".deb"]
    };

    for pat in patterns {
        if let Some(found) = assets
            .iter()
            .find(|a| a.name.to_lowercase().contains(&pat.to_lowercase()))
        {
            return Some(found);
        }
    }
    None
}

pub fn parse_sha256_sums(content: &str, asset_name: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if file == asset_name {
            return Some(hash.to_lowercase());
        }
    }
    None
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_sha256sums_format() {
        let sums = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  termivex-linux-x86_64.tar.gz
deadbeef00000000000000000000000000000000000000000000000000000000 *Termivex_0.3.0_x64-setup.exe
";
        assert_eq!(
            parse_sha256_sums(sums, "termivex-linux-x86_64.tar.gz").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256_sums(sums, "Termivex_0.3.0_x64-setup.exe").as_deref(),
            Some("deadbeef00000000000000000000000000000000000000000000000000000000")
        );
        assert_eq!(parse_sha256_sums(sums, "other.zip"), None);
    }

    #[test]
    fn latest_api_url_targets_termivex_repo() {
        let u = GitHubUpdater::for_termivex();
        assert_eq!(
            u.latest_api_url(),
            "https://api.github.com/repos/chestserva/termivex/releases/latest"
        );
    }

    #[test]
    fn user_friendly_messages_are_gentle_and_non_technical() {
        let cancelled =
            UpdaterError::Install("Authentication cancelled in system password dialog.".into())
                .user_friendly_message();
        assert!(cancelled.contains("cancelled"));
        assert!(!cancelled.contains("pkexec"));

        let checksum = UpdaterError::ChecksumMismatch {
            expected: "aaa".into(),
            actual: "bbb".into(),
        }
        .user_friendly_message();
        assert!(checksum.contains("safety check"));
        assert!(!checksum.contains("SHA-256"));

        let io_err = UpdaterError::Io(std::io::Error::other("broken pipe")).user_friendly_message();
        assert!(io_err.contains("disk space"));
        assert!(!io_err.contains("broken pipe"));
    }

    #[test]
    fn computes_contiguous_byte_ranges() {
        assert_eq!(compute_byte_ranges(0, 6), vec![]);
        assert_eq!(compute_byte_ranges(3, 6), vec![(0, 0), (1, 1), (2, 2)]);
        let ranges = compute_byte_ranges(100, 6);
        assert_eq!(ranges.len(), 6);
        assert_eq!(ranges.first().unwrap().0, 0);
        assert_eq!(ranges.last().unwrap().1, 99);
        for win in ranges.windows(2) {
            assert_eq!(win[0].1 + 1, win[1].0);
        }
    }

    async fn spawn_mock_asset_server(
        payload: Vec<u8>,
        support_ranges: bool,
    ) -> (String, String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncBufReadExt, BufReader};
        use tokio::net::TcpListener;

        let mut hasher = Sha256::new();
        hasher.update(&payload);
        let sha_hex = hex_encode(&hasher.finalize());
        let sums_body = format!("{sha_hex}  termivex-mock.bin\n");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = std::sync::Arc::new(payload);
        let sums = std::sync::Arc::new(sums_body);

        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let payload = payload.clone();
                let sums = sums.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(&mut stream);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");
                    let mut range_hdr: Option<String> = None;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0
                            || line == "\r\n"
                            || line == "\n"
                        {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("range")
                        {
                            range_hdr = Some(v.trim().to_string());
                        }
                    }

                    if path == "/SHA256SUMS.txt" {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            sums.len(),
                            sums
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let accept_hdr = if support_ranges {
                        "Accept-Ranges: bytes\r\n"
                    } else {
                        ""
                    };
                    if method == "HEAD" {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\n{accept_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }

                    if support_ranges
                        && let Some(r) = range_hdr.as_deref().and_then(|s| s.strip_prefix("bytes="))
                        && let Some((a, b)) = r.split_once('-')
                        && let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>())
                        && start <= end
                        && end < payload.len()
                    {
                        let slice = &payload[start..=end];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            payload.len(),
                            slice.len()
                        );
                        let _ = stream.write_all(header.as_bytes()).await;
                        let _ = stream.write_all(slice).await;
                        return;
                    }

                    let header = format!(
                        "HTTP/1.1 200 OK\r\n{accept_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&payload).await;
                });
            }
        });

        (
            format!("http://{addr}/termivex-mock.bin"),
            format!("http://{addr}/SHA256SUMS.txt"),
            handle,
        )
    }

    #[tokio::test]
    async fn parallel_range_download_matches_bytes_and_cleans_up_parts() {
        let payload: Vec<u8> = (0..(256 * 1024 + 137)).map(|i| (i % 251) as u8).collect();
        let (asset_url, sums_url, server) = spawn_mock_asset_server(payload.clone(), true).await;

        let tmp = std::env::temp_dir().join(format!(
            "termivex-parallel-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let release = ReleaseInfo {
            version: "0.3.4".into(),
            tag_name: "v0.3.4".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: Some("termivex-mock.bin".into()),
            asset_url: Some(asset_url),
            sha256sums_url: Some(sums_url),
            published_at: None,
        };

        let last_progress = AtomicU64::new(0);
        let updater = GitHubUpdater::for_termivex();
        let out = updater
            .download_and_verify_with_threshold(&release, &tmp, 1024, |done, _total| {
                last_progress.fetch_max(done, Ordering::Relaxed);
            })
            .await
            .expect("parallel download should succeed");

        assert_eq!(std::fs::read(&out).unwrap(), payload);
        assert_eq!(last_progress.load(Ordering::Relaxed), payload.len() as u64);
        // Ensure zero leftover `.part.*` files
        let entries: Vec<_> = std::fs::read_dir(&tmp)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["termivex-mock.bin"]);

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn falls_back_to_single_stream_when_ranges_unsupported() {
        let payload: Vec<u8> = (0..(64 * 1024 + 19))
            .map(|i| ((i * 7) % 251) as u8)
            .collect();
        let (asset_url, sums_url, server) = spawn_mock_asset_server(payload.clone(), false).await;

        let tmp = std::env::temp_dir().join(format!(
            "termivex-single-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let release = ReleaseInfo {
            version: "0.3.4".into(),
            tag_name: "v0.3.4".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: Some("termivex-mock.bin".into()),
            asset_url: Some(asset_url),
            sha256sums_url: Some(sums_url),
            published_at: None,
        };

        let updater = GitHubUpdater::for_termivex();
        let out = updater
            .download_and_verify_with_threshold(&release, &tmp, 1024, |_, _| {})
            .await
            .expect("single-stream fallback should succeed");

        assert_eq!(std::fs::read(&out).unwrap(), payload);

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
