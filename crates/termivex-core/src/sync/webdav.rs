//! WebDAV storage backend (Nextcloud, Synology, Fastmail, Caddy, Apache) using workspace `reqwest`.

use crate::error::{AppError, AppResult};
use crate::sync::{RemoteBlob, SyncBackend};
use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebDavConfig {
    /// Base WebDAV folder URL, e.g. `https://cloud.example.com/remote.php/dav/files/alice/Termivex`.
    pub base_url: String,
    /// Filename / subpath relative to `base_url`, default `termivex-sync.tvex`.
    pub remote_path: String,
    pub username: String,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            remote_path: "termivex-sync.tvex".into(),
            username: String::new(),
        }
    }
}

pub struct WebDavBackend {
    config: WebDavConfig,
    password: String,
    client: Client,
}

impl WebDavBackend {
    pub fn new(config: WebDavConfig, password: String) -> AppResult<Self> {
        let base = config.base_url.trim();
        if !base.starts_with("https://") && !base.starts_with("http://") {
            return Err(AppError::InvalidInput(
                "WebDAV URL must start with https:// or http://".into(),
            ));
        }
        let client = Client::builder()
            .user_agent(concat!("Termivex/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::InvalidInput(format!("Could not build HTTP client: {e}")))?;
        Ok(Self {
            config,
            password,
            client,
        })
    }

    fn target_url(&self) -> String {
        let base = self.config.base_url.trim().trim_end_matches('/');
        let rel = self.config.remote_path.trim().trim_start_matches('/');
        let rel = if rel.is_empty() {
            "termivex-sync.tvex"
        } else {
            rel
        };
        if base.ends_with(rel) {
            base.to_string()
        } else {
            format!("{base}/{rel}")
        }
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.config.username.trim().is_empty() && self.password.is_empty() {
            req
        } else {
            req.basic_auth(self.config.username.trim(), Some(&self.password))
        }
    }
}

#[async_trait]
impl SyncBackend for WebDavBackend {
    async fn test_connection(&self) -> AppResult<()> {
        let url = self.target_url();
        let resp = self
            .apply_auth(self.client.head(&url))
            .send()
            .await
            .map_err(|e| AppError::InvalidInput(format!("WebDAV request failed: {e}")))?;

        match resp.status() {
            StatusCode::OK | StatusCode::NOT_FOUND | StatusCode::NO_CONTENT => Ok(()),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AppError::InvalidInput(
                "WebDAV authentication failed (401/403). Check your username and app password."
                    .into(),
            )),
            other => Err(AppError::InvalidInput(format!(
                "WebDAV server returned HTTP {other}"
            ))),
        }
    }

    async fn download(&self) -> AppResult<Option<RemoteBlob>> {
        let url = self.target_url();
        let resp = self
            .apply_auth(self.client.get(&url))
            .send()
            .await
            .map_err(|e| AppError::InvalidInput(format!("WebDAV download failed: {e}")))?;

        match resp.status() {
            StatusCode::OK => {
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim_matches('"').to_string());
                let body = resp.text().await.map_err(|e| {
                    AppError::InvalidInput(format!("Could not read WebDAV response: {e}"))
                })?;
                Ok(Some(RemoteBlob {
                    ciphertext: body,
                    etag,
                }))
            }
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AppError::InvalidInput(
                "WebDAV authentication failed (401/403) while downloading vault.".into(),
            )),
            other => Err(AppError::InvalidInput(format!(
                "WebDAV download failed (HTTP {other})"
            ))),
        }
    }

    async fn upload(
        &self,
        ciphertext: &str,
        _expected_etag: Option<&str>,
    ) -> AppResult<Option<String>> {
        let url = self.target_url();
        let resp = self
            .apply_auth(
                self.client
                    .put(&url)
                    .header("Content-Type", "application/json")
                    .body(ciphertext.to_string()),
            )
            .send()
            .await
            .map_err(|e| AppError::InvalidInput(format!("WebDAV upload failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(AppError::InvalidInput(format!(
                "WebDAV upload failed (HTTP {status}). Ensure the remote folder exists."
            )));
        }

        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_string());
        Ok(etag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn webdav_backend_authenticates_and_roundtrips_encrypted_blob() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let store: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let store_srv = store.clone();

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                assert!(
                    req.to_ascii_lowercase().contains("authorization: basic "),
                    "Missing Basic Auth header: {req}"
                );

                if first_line.starts_with("HEAD ") {
                    sock.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                } else if first_line.starts_with("PUT ") {
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    *store_srv.lock().unwrap() = Some(body);
                    sock.write_all(
                        b"HTTP/1.1 201 Created\r\nETag: \"dav-1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                } else if first_line.starts_with("GET ") {
                    let current = store_srv.lock().unwrap().clone();
                    if let Some(body) = current {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"dav-1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        sock.write_all(resp.as_bytes()).await.unwrap();
                    } else {
                        sock.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await
                        .unwrap();
                    }
                }
            }
        });

        let backend = WebDavBackend::new(
            WebDavConfig {
                base_url: format!("http://{addr}/dav/Termivex"),
                remote_path: "termivex-sync.tvex".into(),
                username: "alice".into(),
            },
            "app-pass-123".into(),
        )
        .unwrap();

        backend.test_connection().await.unwrap();
        assert!(backend.download().await.unwrap().is_none());

        let sealed = crate::vault_transfer::seal(b"secret-dav-vault", "sync-pass").unwrap();
        let etag = backend.upload(&sealed, None).await.unwrap();
        assert_eq!(etag.as_deref(), Some("dav-1"));

        let got = backend.download().await.unwrap().unwrap();
        assert_eq!(got.ciphertext, sealed);
        assert!(!got.ciphertext.contains("secret-dav-vault"));
        server.await.unwrap();
    }
}
