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
use reqwest::header::{ETAG, IF_NONE_MATCH, USER_AGENT};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

pub const DEFAULT_OWNER: &str = "chestserva";
pub const DEFAULT_REPO: &str = "termivex";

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
    owner: String,
    repo: String,
    etag: Option<String>,
}

impl GitHubUpdater {
    pub fn new(owner: impl Into<String>, repo: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("build reqwest client");
        Self {
            client,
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
    pub async fn download_and_verify<F>(
        &self,
        release: &ReleaseInfo,
        dest_dir: &Path,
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

        let resp = self
            .client
            .get(asset_url)
            .header(USER_AGENT, "termivex-updater")
            .send()
            .await?
            .error_for_status()?;

        let total = resp.content_length().unwrap_or(0);
        let mut downloaded = 0u64;
        let mut hasher = Sha256::new();
        let mut file = tokio::fs::File::create(&dest_path).await?;
        let mut stream = resp.bytes_stream();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush().await?;
        drop(file);

        let actual_hex = hex_encode(&hasher.finalize());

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
}
