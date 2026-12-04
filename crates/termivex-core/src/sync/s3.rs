//! S3-compatible storage backend (AWS S3, Cloudflare R2, MinIO, Backblaze B2 S3)
//! with pure-Rust AWS Signature Version 4 signing (zero new external crates).

use crate::error::{AppError, AppResult};
use crate::sync::{RemoteBlob, SyncBackend};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct S3Config {
    /// Base endpoint URL, e.g. `https://s3.us-east-1.amazonaws.com`,
    /// `https://<account>.r2.cloudflarestorage.com`, or `http://127.0.0.1:9000`.
    pub endpoint_url: String,
    /// Signing region, e.g. `us-east-1` or `auto` (Cloudflare R2).
    pub region: String,
    pub bucket: String,
    /// Object key inside the bucket, default `termivex-sync.tvex`.
    pub object_key: String,
    pub access_key_id: String,
    /// Path-style (`endpoint/bucket/key`) works universally on R2, MinIO, and S3.
    #[serde(default = "default_path_style")]
    pub path_style: bool,
}

fn default_path_style() -> bool {
    true
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            endpoint_url: "https://s3.us-east-1.amazonaws.com".into(),
            region: "us-east-1".into(),
            bucket: String::new(),
            object_key: "termivex-sync.tvex".into(),
            access_key_id: String::new(),
            path_style: true,
        }
    }
}

pub struct S3Backend {
    config: S3Config,
    secret_access_key: String,
    client: Client,
}

impl S3Backend {
    pub fn new(config: S3Config, secret_access_key: String) -> AppResult<Self> {
        if config.endpoint_url.trim().is_empty() {
            return Err(AppError::InvalidInput("S3 endpoint URL is required".into()));
        }
        if config.bucket.trim().is_empty() {
            return Err(AppError::InvalidInput("S3 bucket name is required".into()));
        }
        if config.access_key_id.trim().is_empty() || secret_access_key.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "S3 Access Key ID and Secret Access Key are required".into(),
            ));
        }
        let client = Client::builder()
            .user_agent(concat!("Termivex/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::InvalidInput(format!("Could not build HTTP client: {e}")))?;
        Ok(Self {
            config,
            secret_access_key,
            client,
        })
    }

    fn build_target(&self) -> AppResult<(String, String, String)> {
        let raw_endpoint = self.config.endpoint_url.trim().trim_end_matches('/');
        let (scheme, rest) = raw_endpoint.split_once("://").ok_or_else(|| {
            AppError::InvalidInput("S3 endpoint must start with https:// or http://".into())
        })?;
        let (base_host, base_path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{}", p.trim_matches('/'))),
            None => (rest, String::new()),
        };

        let key = self.config.object_key.trim().trim_start_matches('/');
        let key = if key.is_empty() {
            "termivex-sync.tvex"
        } else {
            key
        };
        let bucket = self.config.bucket.trim().trim_matches('/');

        let (host, canonical_uri) = if self.config.path_style {
            let path = format!(
                "{}/{}/{}",
                base_path,
                aws_uri_encode_segment(bucket),
                aws_uri_encode_path(key)
            );
            (base_host.to_string(), path)
        } else {
            let vhost = format!("{bucket}.{base_host}");
            let path = format!("{}/{}", base_path, aws_uri_encode_path(key));
            (vhost, path)
        };

        let url = format!("{scheme}://{host}{canonical_uri}");
        Ok((url, host, canonical_uri))
    }

    async fn send_signed(
        &self,
        method: Method,
        payload: &[u8],
        extra_content_type: Option<&str>,
    ) -> AppResult<reqwest::Response> {
        let (url, host, canonical_uri) = self.build_target()?;
        let region = if self.config.region.trim().is_empty() {
            "us-east-1"
        } else {
            self.config.region.trim()
        };
        let now = Utc::now();
        let signed = sign_sigv4(
            method.as_str(),
            &host,
            &canonical_uri,
            "",
            payload,
            &self.config.access_key_id,
            &self.secret_access_key,
            region,
            "s3",
            now,
        );

        let mut req = self
            .client
            .request(method, &url)
            .header("x-amz-date", signed.amz_date)
            .header("x-amz-content-sha256", signed.payload_sha256)
            .header("Authorization", signed.authorization);

        if let Some(ct) = extra_content_type {
            req = req.header("Content-Type", ct);
        }
        if !payload.is_empty() {
            req = req.body(payload.to_vec());
        }

        req.send()
            .await
            .map_err(|e| AppError::InvalidInput(format!("S3 request failed: {e}")))
    }
}

#[async_trait]
impl SyncBackend for S3Backend {
    async fn test_connection(&self) -> AppResult<()> {
        let resp = self.send_signed(Method::HEAD, b"", None).await?;
        match resp.status() {
            StatusCode::OK | StatusCode::NOT_FOUND => Ok(()),
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => Err(AppError::InvalidInput(
                "S3 authentication failed (403/401). Check your Access Key, Secret Key, Region, and Bucket permissions.".into(),
            )),
            other => Err(AppError::InvalidInput(format!(
                "S3 endpoint returned HTTP {other}"
            ))),
        }
    }

    async fn download(&self) -> AppResult<Option<RemoteBlob>> {
        let resp = self.send_signed(Method::GET, b"", None).await?;
        match resp.status() {
            StatusCode::OK => {
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim_matches('"').to_string());
                let body = resp.text().await.map_err(|e| {
                    AppError::InvalidInput(format!("Could not read S3 response: {e}"))
                })?;
                Ok(Some(RemoteBlob {
                    ciphertext: body,
                    etag,
                }))
            }
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => Err(AppError::InvalidInput(
                "S3 access denied (403/401) while downloading vault.".into(),
            )),
            other => {
                let detail = resp.text().await.unwrap_or_default();
                Err(AppError::InvalidInput(format!(
                    "S3 download failed (HTTP {other}): {}",
                    detail.chars().take(180).collect::<String>()
                )))
            }
        }
    }

    async fn upload(
        &self,
        ciphertext: &str,
        _expected_etag: Option<&str>,
    ) -> AppResult<Option<String>> {
        let resp = self
            .send_signed(Method::PUT, ciphertext.as_bytes(), Some("application/json"))
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(AppError::InvalidInput(format!(
                "S3 upload failed (HTTP {status}): {}",
                detail.chars().take(180).collect::<String>()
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

/// RFC 2104 HMAC-SHA256 implemented over `sha2::Sha256` (zero extra dependencies).
pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut result = [0u8; 32];
    result.copy_from_slice(&out);
    result
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex_lower(&Sha256::digest(data))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn aws_uri_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn aws_uri_encode_path(path: &str) -> String {
    path.split('/')
        .map(aws_uri_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) struct SigV4Headers {
    pub amz_date: String,
    pub payload_sha256: String,
    pub authorization: String,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sign_sigv4(
    method: &str,
    host: &str,
    canonical_uri: &str,
    canonical_query: &str,
    payload: &[u8],
    access_key_id: &str,
    secret_access_key: &str,
    region: &str,
    service: &str,
    now: DateTime<Utc>,
) -> SigV4Headers {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let payload_sha256 = sha256_hex(payload);

    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_sha256}"
    );

    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_secret = format!("AWS4{secret_access_key}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    SigV4Headers {
        amz_date,
        payload_sha256,
        authorization,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn hmac_sha256_matches_rfc4231_test_case_2() {
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex_lower(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn sigv4_produces_deterministic_aws4_signature() {
        // AWS S3 SigV4 GET Object reference parameters (us-east-1, 2013-05-24T00:00:00Z)
        let dt = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let headers = sign_sigv4(
            "GET",
            "examplebucket.s3.amazonaws.com",
            "/test.txt",
            "",
            b"",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "s3",
            dt,
        );
        assert_eq!(headers.amz_date, "20130524T000000Z");
        assert_eq!(
            headers.payload_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(headers.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        // Signature must be 64 lowercase hex chars
        let sig = headers.authorization.rsplit("Signature=").next().unwrap();
        assert_eq!(sig.len(), 64);
    }

    #[tokio::test]
    async fn s3_backend_roundtrip_against_local_mock_server() {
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
                let has_sig = req.contains("AWS4-HMAC-SHA256");
                assert!(has_sig, "Missing AWS SigV4 header: {req}");

                if first_line.starts_with("HEAD ") {
                    let resp =
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else if first_line.starts_with("PUT ") {
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    *store_srv.lock().unwrap() = Some(body);
                    let resp = "HTTP/1.1 200 OK\r\nETag: \"abc123\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else if first_line.starts_with("GET ") {
                    let current = store_srv.lock().unwrap().clone();
                    if let Some(body) = current {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"abc123\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        sock.write_all(resp.as_bytes()).await.unwrap();
                    } else {
                        let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        sock.write_all(resp.as_bytes()).await.unwrap();
                    }
                }
            }
        });

        let backend = S3Backend::new(
            S3Config {
                endpoint_url: format!("http://{addr}"),
                region: "auto".into(),
                bucket: "my-vault".into(),
                object_key: "termivex-sync.tvex".into(),
                access_key_id: "AKIA_TEST".into(),
                path_style: true,
            },
            "SECRET_TEST".into(),
        )
        .unwrap();

        backend.test_connection().await.unwrap();
        assert!(backend.download().await.unwrap().is_none());

        let sealed = crate::vault_transfer::seal(b"{\"hosts\":[\"secret\"]}", "sync-pw").unwrap();
        let etag = backend.upload(&sealed, None).await.unwrap();
        assert_eq!(etag.as_deref(), Some("abc123"));

        let downloaded = backend.download().await.unwrap().unwrap();
        assert_eq!(downloaded.ciphertext, sealed);
        assert!(!downloaded.ciphertext.contains("secret"));
        server.await.unwrap();
    }
}
