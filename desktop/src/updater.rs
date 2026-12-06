//! Self-hosted SHA-256 verified OTA update checker and Windows installer runner.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Deserialize;

const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const INSTALLER_FILENAME: &str = "Soulbeet-hawkz-Setup.exe";

/// Returns the compile-time build number injected via `HAWKZ_BUILD_NUMBER`, or `0` for dev builds.
pub fn current_build_number() -> u64 {
    option_env!("HAWKZ_BUILD_NUMBER")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AvailableUpdate {
    pub version: String,
    pub build: u64,
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
struct VersionManifest {
    windows: Option<AvailableUpdate>,
}

fn is_update_eligible(update: &AvailableUpdate, current_build: u64) -> bool {
    update.build > current_build
        && update.url.starts_with("https://")
        && update.sha256.len() == 64
}

fn parse_windows_update(body: &str, current_build: u64) -> Option<AvailableUpdate> {
    let manifest: VersionManifest = serde_json::from_str(body).ok()?;
    let update = manifest.windows?;
    if is_update_eligible(&update, current_build) {
        Some(update)
    } else {
        None
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = crate::oidc::sha256(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn verify_sha256(data: &[u8], expected_hex: &str) -> Result<(), String> {
    let actual = sha256_hex(data);
    let expected = expected_hex.to_ascii_lowercase();
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "SHA-256 verification failed (expected {expected}, got {actual})"
        ))
    }
}

fn resolve_manifest_url(base_url: &str, configured_manifest_url: &str) -> Option<String> {
    let configured = configured_manifest_url.trim();
    if !configured.is_empty() {
        return Some(configured.to_string());
    }
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        None
    } else {
        Some(format!("{base}/downloads/version.json"))
    }
}

/// Checks compile-time `OTA_MANIFEST_URL` (if non-empty) or `GET {base_url}/downloads/version.json` for a newer verified Windows installer.
pub async fn check_for_update(base_url: &str) -> Option<AvailableUpdate> {
    let manifest_url =
        resolve_manifest_url(base_url, option_env!("OTA_MANIFEST_URL").unwrap_or(""))?;

    let client = reqwest::Client::builder()
        .connect_timeout(CHECK_TIMEOUT)
        .timeout(CHECK_TIMEOUT)
        .build()
        .ok()?;

    let resp = client.get(&manifest_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }

    let body = resp.text().await.ok()?;
    parse_windows_update(&body, current_build_number())
}

/// Downloads `update.url` to `%TEMP%/Soulbeet-hawkz-Setup.exe`, verifies SHA-256, and launches it on Windows.
pub async fn download_and_install(update: &AvailableUpdate) -> Result<(), String> {
    if !update.url.starts_with("https://") {
        return Err("Update URL must use HTTPS.".to_string());
    }
    if update.sha256.len() != 64 {
        return Err("Invalid update SHA-256 checksum length.".to_string());
    }

    let client = reqwest::Client::builder()
        .connect_timeout(CHECK_TIMEOUT)
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(|e| format!("Failed to initialize download client: {e}"))?;

    let resp = client
        .get(&update.url)
        .send()
        .await
        .map_err(|e| format!("Failed to download update: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Update download failed (HTTP {})",
            resp.status().as_u16()
        ));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed to read downloaded installer: {e}"))?;

    let path = std::env::temp_dir().join(INSTALLER_FILENAME);
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| format!("Failed to write installer to temp directory: {e}"))?;

    if let Err(err) = verify_sha256(&bytes, &update.sha256) {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(err);
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new(&path)
            .args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
            .spawn()
            .map_err(|e| format!("Failed to launch installer: {e}"))?;
        std::process::exit(0);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err("Auto-installer is Windows-only; download the latest release manually.".into())
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    const VALID_HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn version_comparison_and_manifest_validation() {
        let valid_json = format!(
            r#"{{
                "windows": {{
                    "version": "1.2.3",
                    "build": 42,
                    "url": "https://music.example.com/downloads/Soulbeet-Setup.exe",
                    "sha256": "{VALID_HASH}"
                }}
            }}"#
        );

        let newer = parse_windows_update(&valid_json, 41).expect("build 42 > 41 should pass");
        assert_eq!(newer.version, "1.2.3");
        assert_eq!(newer.build, 42);

        assert!(parse_windows_update(&valid_json, 42).is_none());
        assert!(parse_windows_update(&valid_json, 99).is_none());

        let http_url_json = format!(
            r#"{{
                "windows": {{
                    "version": "1.2.3",
                    "build": 42,
                    "url": "http://music.example.com/downloads/Soulbeet-Setup.exe",
                    "sha256": "{VALID_HASH}"
                }}
            }}"#
        );
        assert!(parse_windows_update(&http_url_json, 1).is_none());

        let short_hash_json = r#"{
            "windows": {
                "version": "1.2.3",
                "build": 42,
                "url": "https://music.example.com/downloads/Soulbeet-Setup.exe",
                "sha256": "deadbeef"
            }
        }"#;
        assert!(parse_windows_update(short_hash_json, 1).is_none());

        assert!(parse_windows_update(r#"{"android": {}}"#, 1).is_none());
    }

    #[test]
    fn sha256_hex_matches_known_vectors_and_verifies_case_insensitively() {
        assert_eq!(sha256_hex(b"abc"), VALID_HASH);
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        assert!(verify_sha256(b"abc", VALID_HASH).is_ok());
        assert!(verify_sha256(b"abc", &VALID_HASH.to_ascii_uppercase()).is_ok());
        let err = verify_sha256(b"abcd", VALID_HASH).unwrap_err();
        assert!(err.contains("SHA-256 verification failed"));
    }

    #[test]
    fn current_build_number_parses_non_negative_u64() {
        let expected = option_env!("HAWKZ_BUILD_NUMBER")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        assert_eq!(current_build_number(), expected);
    }

    #[test]
    fn resolve_manifest_url_prefers_configured_override_and_falls_back_to_base() {
        assert_eq!(
            resolve_manifest_url(
                "https://music.example.com/",
                "https://cdn.example.com/downloads/version.json",
            ),
            Some("https://cdn.example.com/downloads/version.json".to_string())
        );
        assert_eq!(
            resolve_manifest_url("https://music.example.com/", ""),
            Some("https://music.example.com/downloads/version.json".to_string())
        );
        assert_eq!(resolve_manifest_url("  ", "  "), None);
    }

    #[tokio::test]
    async fn check_for_update_fetches_manifest_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let body = format!(
            r#"{{"windows":{{"version":"2.0.0","build":100,"url":"https://music.example.com/downloads/Soulbeet-Setup.exe","sha256":"{VALID_HASH}"}}}}"#
        );

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("GET /downloads/version.json "));

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let update = check_for_update(&format!("http://{addr}/"))
            .await
            .expect("expected update from mock server");
        assert_eq!(update.version, "2.0.0");
        assert_eq!(update.build, 100);
        server.await.unwrap();
    }
}
