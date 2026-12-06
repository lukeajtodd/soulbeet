use std::collections::HashMap;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::StatusCode;
use serde::{Deserialize, Deserializer, Serialize};
use shared::mornye::normalize_source_id;
use url::Url;

use super::error::MornyeError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone)]
pub struct MornyeClient {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl std::fmt::Debug for MornyeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MornyeClient")
            .field("base_url", &self.base_url)
            .field("has_token", &self.token.is_some())
            .finish()
    }
}

impl MornyeClient {
    pub fn new(base_url: &str, token: Option<String>) -> Result<Self, MornyeError> {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(MornyeError::NotConfigured("MORNYE_URL is not configured"));
        }
        let parsed = Url::parse(trimmed).map_err(|e| MornyeError::InvalidUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(MornyeError::InvalidUrl(
                "MORNYE_URL must use http:// or https://".to_string(),
            ));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| MornyeError::Http {
                status: None,
                message: format!("Failed to build Mornye HTTP client: {e}"),
            })?;
        let token = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        Ok(Self {
            base_url: trimmed.to_string(),
            token,
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.token {
            Some(tok) => req.header(AUTHORIZATION, format!("Bearer {tok}")),
            None => req,
        }
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
        context: &str,
    ) -> Result<T, MornyeError> {
        let resp = self.apply_auth(req).send().await.map_err(|e| MornyeError::Http {
            status: None,
            message: format!("{context}: {e}"),
        })?;
        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body = resp.text().await.map_err(|e| MornyeError::Http {
            status: Some(status.as_u16()),
            message: format!("{context}: failed to read response body: {e}"),
        })?;
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(MornyeError::RateLimited {
                retry_after,
                message: summarize_error_body(&body),
            });
        }
        if !status.is_success() {
            return Err(MornyeError::Http {
                status: Some(status.as_u16()),
                message: format!("{context}: {}", summarize_error_body(&body)),
            });
        }
        serde_json::from_str::<T>(&body).map_err(|e| {
            MornyeError::Unreadable(format!("{context}: invalid JSON ({e})"))
        })
    }

    pub async fn healthz(&self) -> Result<(), MornyeError> {
        let url = format!("{}/healthz", self.base_url);
        let resp = self
            .apply_auth(self.http.get(&url))
            .send()
            .await
            .map_err(|e| MornyeError::Http {
                status: None,
                message: format!("Mornye healthz unreachable: {e}"),
            })?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            return Err(MornyeError::Http {
                status: Some(status),
                message: format!("Mornye healthz returned HTTP {status}"),
            });
        }
        Ok(())
    }

    pub async fn sources(&self) -> Result<MornyeApiSources, MornyeError> {
        let url = format!("{}/api/v1/sources", self.base_url);
        let value: serde_json::Value = self
            .send_json(self.http.get(&url), "GET /api/v1/sources")
            .await?;
        parse_sources_value(value)
    }

    pub async fn search(
        &self,
        query: &str,
        sources: &[String],
        limit: usize,
    ) -> Result<MornyeApiSearchResponse, MornyeError> {
        let mut url = Url::parse(&format!("{}/api/v1/search", self.base_url))
            .map_err(|e| MornyeError::InvalidUrl(e.to_string()))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("q", query);
            if !sources.is_empty() {
                pairs.append_pair("sources", &sources.join(","));
            }
            pairs.append_pair("limit", &limit.clamp(1, 50).to_string());
        }
        self.send_json(self.http.get(url), "GET /api/v1/search")
            .await
    }

    pub async fn resolve(&self, target_url: &str) -> Result<MornyeApiResolveResponse, MornyeError> {
        let url = format!("{}/api/v1/resolve", self.base_url);
        self.send_json(
            self.http
                .post(&url)
                .header(CONTENT_TYPE, "application/json")
                .json(&serde_json::json!({ "url": target_url, "include_featuring": true })),
            "POST /api/v1/resolve",
        )
        .await
    }

    pub async fn start_download(
        &self,
        req: &MornyeStartDownloadRequest,
    ) -> Result<MornyeDownloadJob, MornyeError> {
        let url = format!("{}/api/v1/downloads", self.base_url);
        self.send_json(
            self.http
                .post(&url)
                .header(CONTENT_TYPE, "application/json")
                .json(req),
            "POST /api/v1/downloads",
        )
        .await
    }

    pub async fn get_download(&self, job_id: &str) -> Result<MornyeDownloadJob, MornyeError> {
        let url = format!("{}/api/v1/downloads/{job_id}", self.base_url);
        self.send_json(self.http.get(&url), "GET /api/v1/downloads/{id}")
            .await
    }

    pub async fn cancel_download(&self, job_id: &str) -> Result<(), MornyeError> {
        let url = format!("{}/api/v1/downloads/{job_id}/cancel", self.base_url);
        let resp = self
            .apply_auth(self.http.post(&url))
            .send()
            .await
            .map_err(|e| MornyeError::Http {
                status: None,
                message: format!("POST /api/v1/downloads/{job_id}/cancel: {e}"),
            })?;
        if resp.status().is_success() || resp.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        Err(MornyeError::Http {
            status: Some(status),
            message: format!("Cancel download failed: {}", summarize_error_body(&body)),
        })
    }
}

fn summarize_error_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "empty error response".to_string();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(detail) = v
            .get("detail")
            .or_else(|| v.get("message"))
            .or_else(|| v.get("error"))
            .and_then(|d| d.as_str())
        {
            return detail.chars().take(300).collect();
        }
    }
    trimmed.chars().take(300).collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeApiSources {
    pub search_providers: Vec<MornyeApiProvider>,
    pub download_sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeApiProvider {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

fn parse_sources_value(value: serde_json::Value) -> Result<MornyeApiSources, MornyeError> {
    let mut out = MornyeApiSources::default();
    let push_provider = |out: &mut MornyeApiSources, raw_id: &str, name: Option<&str>, enabled: bool| {
        let id = normalize_source_id(raw_id);
        if id.is_empty() || out.search_providers.iter().any(|p| p.id == id) {
            return;
        }
        let display = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| shared::mornye::source_display_name(&id))
            .to_string();
        out.search_providers.push(MornyeApiProvider {
            id,
            name: display,
            enabled,
        });
    };

    match value {
        serde_json::Value::Array(arr) => {
            for item in arr {
                match item {
                    serde_json::Value::String(s) => push_provider(&mut out, &s, None, true),
                    serde_json::Value::Object(obj) => {
                        if let Some(id) = obj
                            .get("id")
                            .or_else(|| obj.get("name"))
                            .and_then(|v| v.as_str())
                        {
                            let name = obj.get("label").or_else(|| obj.get("name")).and_then(|v| v.as_str());
                            let enabled = obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                            push_provider(&mut out, id, name, enabled);
                        }
                    }
                    _ => {}
                }
            }
        }
        serde_json::Value::Object(obj) => {
            if let Some(arr) = obj.get("sources").and_then(|v| v.as_array()) {
                for item in arr {
                    match item {
                        serde_json::Value::String(s) => push_provider(&mut out, s, None, true),
                        serde_json::Value::Object(p) => {
                            let is_search = p.get("search").and_then(|v| v.as_bool()).unwrap_or(true);
                            let installed = p.get("installed").and_then(|v| v.as_bool()).unwrap_or(true);
                            if !is_search {
                                continue;
                            }
                            if let Some(id) = p
                                .get("id")
                                .or_else(|| p.get("source"))
                                .or_else(|| p.get("name"))
                                .and_then(|v| v.as_str())
                            {
                                let name = p
                                    .get("display_name")
                                    .or_else(|| p.get("label"))
                                    .or_else(|| p.get("name"))
                                    .and_then(|v| v.as_str());
                                let enabled = p
                                    .get("enabled")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(installed);
                                push_provider(&mut out, id, name, enabled);
                            }
                        }
                        _ => {}
                    }
                }
            }
            let list = obj
                .get("search_providers")
                .or_else(|| obj.get("search_sources"))
                .or_else(|| obj.get("providers"))
                .and_then(|v| v.as_array());
            if let Some(arr) = list {
                for item in arr {
                    match item {
                        serde_json::Value::String(s) => push_provider(&mut out, s, None, true),
                        serde_json::Value::Object(p) => {
                            if let Some(id) = p
                                .get("id")
                                .or_else(|| p.get("source"))
                                .or_else(|| p.get("name"))
                                .and_then(|v| v.as_str())
                            {
                                let name = p
                                    .get("display_name")
                                    .or_else(|| p.get("label"))
                                    .or_else(|| p.get("name"))
                                    .and_then(|v| v.as_str());
                                let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                                push_provider(&mut out, id, name, enabled);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(dl) = obj
                .get("download_services")
                .or_else(|| obj.get("download_sources"))
                .or_else(|| obj.get("services"))
                .and_then(|v| v.as_array())
            {
                for item in dl {
                    if let Some(s) = item.as_str() {
                        let norm = normalize_source_id(s);
                        if !norm.is_empty() && !out.download_sources.contains(&norm) {
                            out.download_sources.push(norm);
                        }
                    }
                }
            }
        }
        _ => {
            return Err(MornyeError::Unreadable(
                "GET /api/v1/sources returned unexpected JSON type".to_string(),
            ));
        }
    }

    if out.download_sources.is_empty() {
        out.download_sources = shared::mornye::DEFAULT_AUTO_SERVICES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
    }
    Ok(out)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeApiSearchResponse {
    #[serde(default)]
    pub tracks: Vec<MornyeApiTrack>,
    #[serde(default)]
    pub albums: Vec<MornyeApiAlbum>,
    #[serde(default)]
    pub playlists: Vec<MornyeApiPlaylist>,
    #[serde(default)]
    pub provider_errors: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeApiTrack {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artists_string")]
    pub artists: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_name: Option<String>,
    #[serde(default)]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub duration_s: Option<u32>,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub track_number: Option<u32>,
    #[serde(default)]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub is_explicit: Option<bool>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

impl MornyeApiTrack {
    pub fn effective_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            return t.to_string();
        }
        self.name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    pub fn effective_artist(&self) -> String {
        if let Some(a) = self.artist.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return a.to_string();
        }
        let a = self.artists.trim();
        if !a.is_empty() {
            return a.to_string();
        }
        String::new()
    }

    pub fn effective_album(&self) -> Option<String> {
        self.album
            .as_deref()
            .or(self.album_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_cover_url(&self) -> Option<String> {
        self.cover_url
            .as_deref()
            .or(self.cover.as_deref())
            .or(self.image.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_external_url(&self) -> Option<String> {
        self.external_url
            .as_deref()
            .or(self.url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_duration_s(&self) -> Option<u32> {
        self.duration_s
            .or(self.duration)
            .filter(|&s| s > 0)
            .or_else(|| self.duration_ms.map(|ms| (ms / 1000) as u32).filter(|&s| s > 0))
    }

    pub fn effective_source(&self, fallback: &str) -> String {
        self.source
            .as_deref()
            .or(self.provider.as_deref())
            .map(normalize_source_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| normalize_source_id(fallback))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeApiAlbum {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artists_string")]
    pub artists: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

impl MornyeApiAlbum {
    pub fn effective_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            return t.to_string();
        }
        self.name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    pub fn effective_artist(&self) -> String {
        if let Some(a) = self.artist.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return a.to_string();
        }
        self.artists.trim().to_string()
    }

    pub fn effective_cover_url(&self) -> Option<String> {
        self.cover_url
            .as_deref()
            .or(self.cover.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_external_url(&self) -> Option<String> {
        self.external_url
            .as_deref()
            .or(self.url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_source(&self, fallback: &str) -> String {
        self.source
            .as_deref()
            .or(self.provider.as_deref())
            .map(normalize_source_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| normalize_source_id(fallback))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeApiPlaylist {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

impl MornyeApiPlaylist {
    pub fn effective_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            return t.to_string();
        }
        self.name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    pub fn effective_external_url(&self) -> Option<String> {
        self.external_url
            .as_deref()
            .or(self.url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub fn effective_source(&self, fallback: &str) -> String {
        self.source
            .as_deref()
            .or(self.provider.as_deref())
            .map(normalize_source_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| normalize_source_id(fallback))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeApiResolveResponse {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub track_count: Option<usize>,
    #[serde(default)]
    pub total: Option<usize>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub tracks: Vec<MornyeApiTrack>,
}

impl MornyeApiResolveResponse {
    pub fn effective_title(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            return t.to_string();
        }
        self.name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    pub fn effective_kind(&self) -> String {
        let k = self.kind.trim();
        if !k.is_empty() {
            return k.to_ascii_lowercase();
        }
        self.r#type
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "playlist".to_string())
    }

    pub fn effective_source(&self) -> Option<String> {
        let s = self.source.trim();
        if !s.is_empty() {
            return Some(normalize_source_id(s));
        }
        self.provider
            .as_deref()
            .map(normalize_source_id)
            .filter(|p| !p.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MornyeStartDownloadRequest {
    pub url: String,
    pub quality: String,
    pub services: Vec<String>,
    pub output_dir: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeJobPayload {
    #[serde(default)]
    pub items: Option<u64>,
    #[serde(default)]
    pub completed_items: Option<u64>,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MornyeDownloadJob {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub downloaded_bytes: Option<u64>,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub payload: Option<MornyeJobPayload>,
}

impl MornyeDownloadJob {
    pub fn is_done(&self) -> bool {
        matches!(
            self.status.trim().to_ascii_lowercase().as_str(),
            "done" | "completed" | "finished" | "success"
        )
    }

    pub fn is_failed(&self) -> bool {
        matches!(
            self.status.trim().to_ascii_lowercase().as_str(),
            "failed" | "error"
        )
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(
            self.status.trim().to_ascii_lowercase().as_str(),
            "cancelled" | "canceled"
        )
    }

    pub fn effective_progress_percent(&self) -> Option<f64> {
        if let Some(p) = self.progress {
            return Some(p.clamp(0.0, 100.0));
        }
        if let (Some(dl), Some(total)) = (self.downloaded_bytes, self.total_bytes) {
            if total > 0 {
                return Some((dl as f64 / total as f64) * 100.0);
            }
        }
        if let Some(ref p) = self.payload {
            if let (Some(done), Some(total)) = (p.completed_items, p.items) {
                if total > 0 {
                    return Some((done as f64 / total as f64) * 100.0);
                }
            }
        }
        None
    }

    pub fn effective_files(&self) -> Vec<String> {
        if !self.files.is_empty() {
            return self.files.clone();
        }
        self.payload
            .as_ref()
            .map(|p| p.files.clone())
            .unwrap_or_default()
    }
}

fn deserialize_artists_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Artists {
        One(String),
        Many(Vec<String>),
        Objs(Vec<ArtistObj>),
        Null,
    }
    #[derive(Deserialize)]
    struct ArtistObj {
        name: String,
    }
    match Option::<Artists>::deserialize(deserializer)? {
        Some(Artists::One(s)) => Ok(s),
        Some(Artists::Many(v)) => Ok(v.join(", ")),
        Some(Artists::Objs(v)) => Ok(v.into_iter().map(|a| a.name).collect::<Vec<_>>().join(", ")),
        Some(Artists::Null) | None => Ok(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{serve, Reply};

    #[tokio::test]
    async fn client_sends_bearer_token_and_parses_sources_search_resolve() {
        let sources_body = serde_json::json!({
            "search_providers": [
                {"id": "spotify", "name": "Spotify", "enabled": true},
                {"id": "apple-music", "name": "Apple Music", "enabled": true},
                {"id": "ytmusic-spotiflac", "name": "YT Music", "enabled": true}
            ],
            "download_sources": ["tidal", "qobuz", "deezer", "apple_music", "youtube_music"]
        })
        .to_string();

        let search_body = serde_json::json!({
            "tracks": [
                {
                    "id": "sp-1",
                    "title": "Get Lucky",
                    "artists": ["Daft Punk", "Pharrell Williams"],
                    "album": "Random Access Memories",
                    "duration_ms": 369000,
                    "cover_url": "https://example.com/ram.jpg",
                    "external_url": "https://open.spotify.com/track/1",
                    "isrc": "USQX91300108",
                    "provider": "spotify"
                }
            ],
            "albums": [
                {
                    "id": "alb-1",
                    "title": "Random Access Memories",
                    "artists": "Daft Punk",
                    "release_date": "2013-05-17",
                    "cover_url": "https://example.com/ram.jpg",
                    "external_url": "https://music.apple.com/us/album/1",
                    "provider": "apple-music"
                }
            ],
            "provider_errors": {}
        })
        .to_string();

        let resolve_body = serde_json::json!({
            "title": "Homework",
            "kind": "album",
            "source": "spotify",
            "cover_url": "https://example.com/homework.jpg",
            "tracks": [
                {
                    "id": "t1",
                    "title": "Around the World",
                    "artists": ["Daft Punk"],
                    "album": "Homework",
                    "duration_ms": 429000,
                    "track_number": 7,
                    "external_url": "https://open.spotify.com/track/7"
                }
            ]
        })
        .to_string();

        let (url, seen) = serve(vec![
            Reply {
                status: 200,
                body: sources_body,
            },
            Reply {
                status: 200,
                body: search_body,
            },
            Reply {
                status: 200,
                body: resolve_body,
            },
        ]);

        let client = MornyeClient::new(&url, Some("secret-token-123".into())).unwrap();

        let sources = client.sources().await.unwrap();
        assert_eq!(sources.search_providers.len(), 3);
        assert_eq!(sources.search_providers[1].id, "apple_music");
        assert_eq!(sources.search_providers[2].id, "youtube_music");

        let search = client
            .search("daft punk", &["spotify".into(), "apple-music".into()], 10)
            .await
            .unwrap();
        assert_eq!(search.tracks.len(), 1);
        assert_eq!(search.tracks[0].effective_artist(), "Daft Punk, Pharrell Williams");
        assert_eq!(search.tracks[0].effective_duration_s(), Some(369));
        assert_eq!(search.tracks[0].effective_source(""), "spotify");
        assert_eq!(search.albums.len(), 1);

        let resolved = client
            .resolve("https://open.spotify.com/album/123")
            .await
            .unwrap();
        assert_eq!(resolved.title, "Homework");
        assert_eq!(resolved.kind, "album");
        assert_eq!(resolved.tracks.len(), 1);

        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 3);
        for req in requests.iter() {
            assert_eq!(req.authorization.as_deref(), Some("Bearer secret-token-123"));
        }
        assert!(requests[1].target.contains("q=daft+punk"));
        assert!(requests[1].target.contains("sources=spotify%2Capple-music"));
    }

    #[tokio::test]
    async fn client_maps_rate_limit_and_auth_failures() {
        let (url, _) = serve(vec![
            Reply {
                status: 429,
                body: r#"{"detail":"Too many requests"}"#.into(),
            },
            Reply {
                status: 401,
                body: r#"{"detail":"Unauthorized"}"#.into(),
            },
        ]);
        let client = MornyeClient::new(&url, None).unwrap();

        let err1 = client.sources().await.unwrap_err();
        assert!(matches!(err1, MornyeError::RateLimited { .. }));
        assert_eq!(
            err1.failure(shared::failure::Stage::Metadata, "rate limited").code,
            shared::failure::FailureCode::RateLimited
        );

        let err2 = client.sources().await.unwrap_err();
        assert!(matches!(err2, MornyeError::Http { status: Some(401), .. }));
        assert_eq!(
            err2.failure(shared::failure::Stage::Metadata, "unauthorized").code,
            shared::failure::FailureCode::BackendNotConfigured
        );
    }

    #[tokio::test]
    async fn parses_live_phase1_dual_key_mornye_payloads() {
        let sources_body = serde_json::json!({
            "sources": [
                {"id": "spotify", "label": "Spotify", "extension_id": "spotify-web", "search": true, "resolve": true, "download": false, "installed": true},
                {"id": "apple_music", "label": "Apple Music", "extension_id": "apple-music", "search": true, "resolve": true, "download": true, "installed": true}
            ],
            "search_sources": ["spotify", "apple_music", "youtube_music", "tidal", "qobuz", "deezer"],
            "download_services": ["apple_music", "deezer", "qobuz", "tidal", "youtube_music"]
        })
        .to_string();

        let search_body = serde_json::json!({
            "query": "daft punk",
            "sources": ["spotify", "youtube_music"],
            "tracks": [{
                "id": "1",
                "title": "Instant Crush",
                "artist": "Daft Punk",
                "artists": ["Daft Punk", "Julian Casablancas"],
                "album": "Random Access Memories",
                "album_artist": "Daft Punk",
                "isrc": "USQX91300108",
                "duration_ms": 337000,
                "track_number": 5,
                "disc_number": 1,
                "release_date": "2013-05-17",
                "cover_url": "https://example.com/ram.jpg",
                "url": "https://open.spotify.com/track/1",
                "external_url": "https://open.spotify.com/track/1",
                "is_explicit": false,
                "source": "spotify",
                "provider": "spotify"
            }],
            "albums": [],
            "artists": [],
            "playlists": [],
            "provider_errors": {}
        })
        .to_string();

        let resolve_body = serde_json::json!({
            "title": "Random Access Memories",
            "name": "Random Access Memories",
            "type": "album",
            "kind": "album",
            "source": "spotify",
            "cover_url": "https://example.com/ram.jpg",
            "track_count": 13,
            "total": 13,
            "url": "https://open.spotify.com/album/1",
            "tracks": [{
                "id": "1",
                "title": "Give Life Back to Music",
                "artist": "Daft Punk",
                "artists": ["Daft Punk"],
                "album": "Random Access Memories",
                "duration_ms": 274000,
                "url": "https://open.spotify.com/track/1",
                "external_url": "https://open.spotify.com/track/1",
                "source": "spotify",
                "provider": "spotify"
            }]
        })
        .to_string();

        let (url, _) = serve(vec![
            Reply { status: 200, body: sources_body },
            Reply { status: 200, body: search_body },
            Reply { status: 200, body: resolve_body },
        ]);
        let client = MornyeClient::new(&url, Some("tok".into())).unwrap();

        let srcs = client.sources().await.unwrap();
        assert_eq!(srcs.search_providers.len(), 6);
        assert_eq!(srcs.download_sources.len(), 5);

        let search = client.search("daft punk", &["spotify".into()], 10).await.unwrap();
        assert_eq!(search.tracks[0].effective_title(), "Instant Crush");
        assert_eq!(search.tracks[0].effective_artist(), "Daft Punk");
        assert_eq!(search.tracks[0].effective_external_url().as_deref(), Some("https://open.spotify.com/track/1"));

        let resolved = client.resolve("https://open.spotify.com/album/1").await.unwrap();
        assert_eq!(resolved.effective_title(), "Random Access Memories");
        assert_eq!(resolved.effective_kind(), "album");
        assert_eq!(resolved.tracks.len(), 1);
    }
}
