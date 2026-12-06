//! Native desktop OIDC PKCE loopback flow (`127.0.0.1:0`).
//!
//! Opens the user's system browser to `{base}/api/auth/oidc/login`, waits for the
//! loopback `/callback` redirect with `code` + `state`, and exchanges the code for a
//! Soulbeet JWT via `POST {base}/api/auth/oidc/exchange`.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::desktop_state::try_build_desktop_http_client;

const CALLBACK_PATH: &str = "/callback";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_HTTP_HEAD_BYTES: usize = 16 * 1024;

/// Response from `GET {base}/api/auth/options`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AuthOptions {
    #[serde(default)]
    pub sso_provider: Option<String>,
    #[serde(default)]
    pub proxy_auth_enabled: bool,
}

/// Response from `POST {base}/api/auth/oidc/exchange`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OidcExchangeResult {
    pub token: String,
    #[serde(default)]
    pub username: Option<String>,
}

/// Validates and normalizes a Soulbeet server base URL (trims whitespace & trailing `/`).
pub fn normalize_base_url(base_url: &str) -> Result<String, String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Enter the Soulbeet server URL first.".to_string());
    }
    let parsed = url::Url::parse(base).map_err(|e| format!("Invalid Soulbeet server URL: {e}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Soulbeet server URL must start with http:// or https://".to_string());
    }
    Ok(base.to_string())
}

/// Fetches `GET {base}/api/auth/options` to detect whether SSO is configured.
pub async fn fetch_auth_options(base_url: &str) -> Result<AuthOptions, String> {
    let base = normalize_base_url(base_url)?;
    let client =
        try_build_desktop_http_client().map_err(|e| format!("HTTP client error: {e}"))?;
    let url = format!("{base}/api/auth/options");
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Failed to query auth options (HTTP {})",
            resp.status().as_u16()
        ));
    }
    resp.json::<AuthOptions>()
        .await
        .map_err(|e| format!("Invalid auth options response: {e}"))
}

fn random_base64url_32() -> String {
    // Two UUID v4 values provide 256 bits from the OS CSPRNG without adding crates to Cargo.lock.
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    base64url_nopad(&bytes)
}

fn pkce_s256_challenge(verifier: &str) -> String {
    base64url_nopad(&sha256(verifier.as_bytes()))
}

fn base64url_nopad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        }
    }
    out
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() + 8) % 64 != 0 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn build_oidc_login_url(
    base: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
) -> Result<String, String> {
    let mut url = url::Url::parse(&format!("{base}/api/auth/oidc/login"))
        .map_err(|e| format!("Invalid Soulbeet server URL: {e}"))?;
    url.query_pairs_mut()
        .append_pair("client_redirect_uri", redirect_uri)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("client_state", state);
    Ok(url.into())
}

/// Opens a URL in the user's default system browser without flashing a console window on Windows.
pub fn open_system_browser(url: &str) -> Result<(), String> {
    if url.contains(['"', '\r', '\n', '\0']) {
        return Err("Refusing to open malformed OIDC login URL.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        // Quote the URL in raw_arg so cmd.exe does not split `&` query separators into commands.
        std::process::Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{url}\""))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open system browser: {e}"))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open system browser: {e}"))?;
        return Ok(());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open system browser: {e}"))?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Err("Opening the system browser is not supported on this platform.".to_string())
}

/// Runs the full OIDC PKCE browser sign-in flow and exchanges the callback code for a JWT.
pub async fn sign_in_with_oidc(
    base_url: &str,
    cancel: Option<Arc<Notify>>,
) -> Result<OidcExchangeResult, String> {
    let base = normalize_base_url(base_url)?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed to bind local OIDC callback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read local OIDC callback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");

    let code_verifier = random_base64url_32();
    let code_challenge = pkce_s256_challenge(&code_verifier);
    let expected_state = random_base64url_32();

    let login_url = build_oidc_login_url(&base, &redirect_uri, &code_challenge, &expected_state)?;
    open_system_browser(&login_url)?;

    let code = wait_for_oidc_callback(&listener, &expected_state, CALLBACK_TIMEOUT, cancel).await?;
    exchange_oidc_code(&base, &code, &code_verifier, &redirect_uri).await
}

async fn wait_for_oidc_callback(
    listener: &TcpListener,
    expected_state: &str,
    timeout: Duration,
    cancel: Option<Arc<Notify>>,
) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        let accepted = match &cancel {
            Some(notify) => {
                tokio::select! {
                    _ = notify.notified() => {
                        return Err("Browser sign-in cancelled.".to_string());
                    }
                    res = tokio::time::timeout_at(deadline, listener.accept()) => res,
                }
            }
            None => tokio::time::timeout_at(deadline, listener.accept()).await,
        };

        let (mut stream, _) = match accepted {
            Ok(Ok(conn)) => conn,
            Ok(Err(e)) => return Err(format!("Local OIDC callback error: {e}")),
            Err(_) => {
                return Err(
                    "Timed out waiting for browser sign-in (180s). Please try again.".to_string(),
                );
            }
        };

        match handle_callback_connection(&mut stream, expected_state, deadline).await {
            CallbackOutcome::Ignore => continue,
            CallbackOutcome::Done(result) => return result,
        }
    }
}

enum CallbackOutcome {
    Ignore,
    Done(Result<String, String>),
}

async fn handle_callback_connection(
    stream: &mut TcpStream,
    expected_state: &str,
    deadline: tokio::time::Instant,
) -> CallbackOutcome {
    let Some(request_line) = read_http_request_line(stream, deadline).await else {
        return CallbackOutcome::Ignore;
    };

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    let parsed = match parse_request_target(target) {
        Some(url) => url,
        None => {
            let _ = write_http_response(stream, 400, "Bad Request", "text/plain; charset=utf-8", "Bad request").await;
            return CallbackOutcome::Ignore;
        }
    };

    if method != "GET" || parsed.path() != CALLBACK_PATH {
        let _ = write_http_response(stream, 404, "Not Found", "text/plain; charset=utf-8", "Not found").await;
        return CallbackOutcome::Ignore;
    }

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;
    let mut error_description: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error_description = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(err) = error.filter(|s| !s.trim().is_empty()) {
        let detail = error_description
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| err.clone());
        let html = render_callback_html(
            "Sign-in failed",
            "The identity provider returned an error. Please close this tab and try again in Soulbeet.",
            false,
        );
        let _ = write_http_response(stream, 400, "Bad Request", "text/html; charset=utf-8", &html).await;
        return CallbackOutcome::Done(Err(format!("OIDC sign-in failed: {detail}")));
    }

    if state.as_deref() != Some(expected_state) {
        let html = render_callback_html(
            "Invalid sign-in state",
            "Security state verification failed. Please close this tab and try signing in again.",
            false,
        );
        let _ = write_http_response(stream, 400, "Bad Request", "text/html; charset=utf-8", &html).await;
        return CallbackOutcome::Done(Err(
            "OIDC callback state mismatch. Please try signing in again.".to_string(),
        ));
    }

    let Some(code) = code.filter(|s| !s.trim().is_empty()) else {
        let html = render_callback_html(
            "Missing authorization code",
            "No authorization code was received. Please close this tab and try again.",
            false,
        );
        let _ = write_http_response(stream, 400, "Bad Request", "text/html; charset=utf-8", &html).await;
        return CallbackOutcome::Done(Err(
            "OIDC callback did not include an authorization code.".to_string(),
        ));
    };

    let html = render_callback_html(
        "Signed in!",
        "Signed in! You can close this tab and return to Soulbeet.",
        true,
    );
    let _ = write_http_response(stream, 200, "OK", "text/html; charset=utf-8", &html).await;
    CallbackOutcome::Done(Ok(code))
}

async fn read_http_request_line(
    stream: &mut TcpStream,
    deadline: tokio::time::Instant,
) -> Option<String> {
    let read_deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(5));
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];

    while buf.len() < MAX_HTTP_HEAD_BYTES {
        let n = match tokio::time::timeout_at(read_deadline, stream.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => n,
            _ => return None,
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.windows(2).any(|w| w == b"\n\n") {
            break;
        }
    }

    if buf.is_empty() {
        return None;
    }

    let text = String::from_utf8_lossy(&buf);
    text.lines().next().map(|line| line.trim_end_matches('\r').to_string())
}

fn parse_request_target(target: &str) -> Option<url::Url> {
    if target.starts_with('/') {
        url::Url::parse(&format!("http://127.0.0.1{target}")).ok()
    } else {
        url::Url::parse(target).ok()
    }
}

async fn write_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    reason: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status_code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

fn render_callback_html(title: &str, message: &str, ok: bool) -> String {
    let accent = if ok { "#4ade80" } else { "#f87171" };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title} — Soulbeet</title>\
<style>body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#0f0518;color:#f4f0f8;font-family:system-ui,-apple-system,sans-serif;}}\
.card{{max-width:420px;padding:32px;border-radius:16px;background:#1a1026;border:1px solid rgba(255,255,255,0.12);text-align:center;}}\
.badge{{display:inline-block;width:12px;height:12px;border-radius:999px;background:{accent};margin-bottom:12px;}}\
h1{{margin:0 0 8px;font-size:20px;}}p{{margin:0;color:#b8adc6;font-size:14px;line-height:1.5;}}</style></head>\
<body><div class=\"card\"><div class=\"badge\"></div><h1>{title}</h1><p>{message}</p></div></body></html>"
    )
}

/// Exchanges an OIDC authorization `code` + PKCE `code_verifier` for a Soulbeet JWT.
pub async fn exchange_oidc_code(
    base_url: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<OidcExchangeResult, String> {
    let base = normalize_base_url(base_url)?;
    let client =
        try_build_desktop_http_client().map_err(|e| format!("HTTP client error: {e}"))?;
    let url = format!("{base}/api/auth/oidc/exchange");
    let resp = client
        .post(&url)
        .json(&serde_json::json!({
            "code": code,
            "code_verifier": code_verifier,
            "redirect_uri": redirect_uri,
        }))
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let detail = body.trim();
        return Err(if detail.is_empty() {
            format!("OIDC token exchange failed (HTTP {})", status.as_u16())
        } else {
            format!(
                "OIDC token exchange failed (HTTP {}): {detail}",
                status.as_u16()
            )
        });
    }

    let parsed: OidcExchangeResult = resp
        .json()
        .await
        .map_err(|e| format!("Invalid OIDC exchange response: {e}"))?;
    if parsed.token.trim().is_empty() {
        return Err("Server succeeded but returned an empty token.".to_string());
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_urls_and_builds_pkce_login_url() {
        assert_eq!(
            normalize_base_url("  https://music.example.com/// ").unwrap(),
            "https://music.example.com"
        );
        assert!(normalize_base_url("   ").is_err());
        assert!(normalize_base_url("ftp://music.example.com").is_err());

        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_s256_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );

        let url = build_oidc_login_url(
            "https://music.example.com",
            "http://127.0.0.1:43210/callback",
            "challenge123",
            "state456",
        )
        .unwrap();
        let parsed = url::Url::parse(&url).unwrap();
        assert_eq!(parsed.path(), "/api/auth/oidc/login");
        let pairs: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(
            pairs.get("client_redirect_uri").map(String::as_str),
            Some("http://127.0.0.1:43210/callback")
        );
        assert_eq!(pairs.get("code_challenge").map(String::as_str), Some("challenge123"));
        assert_eq!(
            pairs.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(pairs.get("client_state").map(String::as_str), Some("state456"));
    }

    #[tokio::test]
    async fn loopback_listener_ignores_favicon_rejects_bad_state_and_accepts_valid_callback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            wait_for_oidc_callback(&listener, "expected-state", Duration::from_secs(5), None).await
        });

        // Browser side-request for /favicon.ico should receive 404 and not abort wait.
        let mut fav = TcpStream::connect(addr).await.unwrap();
        fav.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let mut fav_resp = String::new();
        fav.read_to_string(&mut fav_resp).await.unwrap();
        assert!(fav_resp.starts_with("HTTP/1.1 404"));

        // Valid callback delivers code and receives the confirmation HTML page.
        let mut cb = TcpStream::connect(addr).await.unwrap();
        cb.write_all(
            b"GET /callback?code=auth-code-99&state=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await
        .unwrap();
        let mut cb_resp = String::new();
        cb.read_to_string(&mut cb_resp).await.unwrap();
        assert!(cb_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(cb_resp.contains("Signed in! You can close this tab and return to Soulbeet."));

        let code = server.await.unwrap().unwrap();
        assert_eq!(code, "auth-code-99");
    }

    #[tokio::test]
    async fn loopback_listener_rejects_state_mismatch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            wait_for_oidc_callback(&listener, "good-state", Duration::from_secs(5), None).await
        });

        let mut cb = TcpStream::connect(addr).await.unwrap();
        cb.write_all(
            b"GET /callback?code=auth-code&state=wrong-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await
        .unwrap();
        let mut resp = String::new();
        cb.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 400"));

        let err = server.await.unwrap().unwrap_err();
        assert!(err.contains("state mismatch"));
    }
}
