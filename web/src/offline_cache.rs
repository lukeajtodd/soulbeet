//! Browser-side offline audio caching using Cache Storage and localStorage.
//!
//! Stores decoded/streamed audio responses in Cache Storage under a stable
//! synthetic URL (`https://soulbeet.offline/track/<id>`) so expiring Subsonic
//! salt/token query parameters never invalidate cached audio, while keeping a
//! lightweight JSON metadata index in `localStorage`.

use serde::{Deserialize, Serialize};
use ui::{web_cover_art_url, PlayerTrack};

#[cfg(target_arch = "wasm32")]
const OFFLINE_CACHE_NAME: &str = "soulbeet-offline-audio-v1";
#[cfg(target_arch = "wasm32")]
const OFFLINE_INDEX_KEY: &str = "soulbeet_offline_tracks_v1";
#[cfg(any(target_arch = "wasm32", test))]
const OFFLINE_KEY_PREFIX: &str = "https://soulbeet.offline/track/";
#[cfg(target_arch = "wasm32")]
const OFFLINE_FETCH_TIMEOUT_MS: u32 = 120_000;

/// Metadata required to save a track into the browser offline cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTrackMeta {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub codec_badge: Option<String>,
}

impl CachedTrackMeta {
    pub fn from_player_track(track: &PlayerTrack, album_id: Option<String>) -> Self {
        let cover_art = track
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| (!track.id.trim().is_empty()).then(|| track.id.clone()));
        Self {
            id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            album_id: album_id.filter(|s| !s.trim().is_empty()),
            duration: track.duration_secs,
            cover_art,
            codec_badge: track.codec_badge.clone(),
        }
    }
}

/// Indexed entry persisted in `localStorage` for a cached offline track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTrackEntry {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub codec_badge: Option<String>,
    pub size_bytes: u64,
    pub cached_at: i64,
}

impl CachedTrackEntry {
    pub fn to_player_track(&self) -> PlayerTrack {
        let cover_id = self
            .cover_art
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.id.trim().is_empty()).then_some(self.id.as_str()))
            .map(ToOwned::to_owned);
        let cover_art_url = cover_id.as_deref().map(|cid| web_cover_art_url(cid, 256));
        PlayerTrack {
            id: self.id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            cover_art_url,
            cover_art_id: cover_id,
            duration_secs: self.duration,
            is_discovery: false,
            discovery_track_id: None,
            days_remaining: None,
            starred: false,
            rating: 0,
            codec_badge: self.codec_badge.clone(),
            is_offline_cached: true,
            reason_label: None,
        }
    }
}

/// Stable synthetic album ID for grouping cached tracks when `album_id` is absent.
pub fn offline_album_id_for_entry(entry: &CachedTrackEntry) -> String {
    if let Some(aid) = entry
        .album_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return aid.to_string();
    }
    let album_name = entry
        .album
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown Album");
    format!("offline-album:{}::{}", entry.artist.trim(), album_name)
}

/// Stable synthetic Cache Storage key independent of Subsonic auth tokens/salts.
#[cfg(any(target_arch = "wasm32", test))]
pub fn cache_key_for_track(track_id: &str) -> String {
    format!("{OFFLINE_KEY_PREFIX}{}", percent_encode_segment(track_id))
}

#[cfg(any(target_arch = "wasm32", test))]
fn percent_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Formats a byte count into a concise human-readable label (e.g. `"42.5 MB"`, `"1.2 GB"`).
pub fn format_byte_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", (bytes as f64) / KB)
    } else if (bytes as f64) < GB {
        format!("{:.1} MB", (bytes as f64) / MB)
    } else {
        format!("{:.2} GB", (bytes as f64) / GB)
    }
}

/// Loads the persisted offline track metadata index from `localStorage`.
pub fn load_offline_index() -> Vec<CachedTrackEntry> {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
            return Vec::new();
        };
        let Ok(Some(raw)) = storage.get_item(OFFLINE_INDEX_KEY) else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<CachedTrackEntry>>(&raw).unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Vec::new()
    }
}

#[cfg(target_arch = "wasm32")]
fn save_offline_index(entries: &[CachedTrackEntry]) -> Result<(), String> {
    let storage = web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .ok_or_else(|| "Browser localStorage unavailable".to_string())?;
    let json = serde_json::to_string(entries)
        .map_err(|e| format!("Failed to serialize offline index: {e}"))?;
    storage
        .set_item(OFFLINE_INDEX_KEY, &json)
        .map_err(|_| "Browser storage quota exceeded while saving offline index".to_string())
}

#[cfg(target_arch = "wasm32")]
async fn open_audio_cache() -> Result<web_sys::Cache, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;
    let caches = window
        .caches()
        .map_err(|_| "Browser Cache Storage is unavailable in this context".to_string())?;
    let cache_val = JsFuture::from(caches.open(OFFLINE_CACHE_NAME))
        .await
        .map_err(|_| "Could not open offline audio cache".to_string())?;
    cache_val
        .dyn_into::<web_sys::Cache>()
        .map_err(|_| "Unexpected Cache Storage object".to_string())
}

#[cfg(target_arch = "wasm32")]
fn request_storage_persist_best_effort() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(storage) = window.navigator().storage().persist() else {
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        let _ = wasm_bindgen_futures::JsFuture::from(storage).await;
    });
}

/// Fetches `stream_url`, stores the audio response in Cache Storage, and updates
/// the `localStorage` metadata index. Returns the cached audio byte length.
pub async fn cache_track(track: &CachedTrackMeta, stream_url: &str) -> Result<u64, String> {
    #[cfg(target_arch = "wasm32")]
    {
        use futures::future::{join, select, Either};
        use futures::pin_mut;
        use wasm_bindgen::JsCast;
        use wasm_bindgen_futures::JsFuture;

        if track.id.trim().is_empty() {
            return Err("Track has no ID to cache".to_string());
        }
        let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;

        let existing = load_offline_index();
        if existing.is_empty() {
            request_storage_persist_best_effort();
        }

        let controller = web_sys::AbortController::new().ok();
        let init = web_sys::RequestInit::new();
        init.set_method("GET");
        if let Some(ref ctrl) = controller {
            let signal = ctrl.signal();
            init.set_signal(Some(&signal));
        }

        let fetch_fut = JsFuture::from(window.fetch_with_str_and_init(stream_url, &init));
        let timeout_fut = ui::sleep_ms(OFFLINE_FETCH_TIMEOUT_MS);
        pin_mut!(fetch_fut);
        pin_mut!(timeout_fut);

        let resp_val = match select(fetch_fut, timeout_fut).await {
            Either::Left((res, _)) => {
                res.map_err(|_| "Network error while downloading track for offline use".to_string())?
            }
            Either::Right((_, _)) => {
                if let Some(ref ctrl) = controller {
                    ctrl.abort();
                }
                return Err("Timed out downloading track for offline use".to_string());
            }
        };

        let resp: web_sys::Response = resp_val
            .dyn_into()
            .map_err(|_| "Unexpected fetch response type".to_string())?;
        if !resp.ok() {
            return Err(format!("Server returned HTTP {} while caching track", resp.status()));
        }

        let resp_clone = resp
            .clone()
            .map_err(|_| "Could not clone audio response for sizing".to_string())?;
        let blob_promise = resp_clone
            .blob()
            .map_err(|_| "Could not read audio blob".to_string())?;

        let cache = open_audio_cache().await?;
        let key = cache_key_for_track(&track.id);
        let put_fut = JsFuture::from(cache.put_with_str(&key, &resp));
        let blob_fut = JsFuture::from(blob_promise);
        let (put_res, blob_res) = join(put_fut, blob_fut).await;

        if put_res.is_err() {
            let _ = JsFuture::from(cache.delete_with_str(&key)).await;
            return Err("Failed writing audio binary to Cache Storage".to_string());
        }
        let blob_val = match blob_res {
            Ok(v) => v,
            Err(_) => {
                let _ = JsFuture::from(cache.delete_with_str(&key)).await;
                return Err("Failed measuring cached audio size".to_string());
            }
        };
        let blob: web_sys::Blob = match blob_val.dyn_into() {
            Ok(b) => b,
            Err(_) => {
                let _ = JsFuture::from(cache.delete_with_str(&key)).await;
                return Err("Unexpected Blob object while caching audio".to_string());
            }
        };
        let size_bytes = blob.size().max(0.0) as u64;
        if size_bytes == 0 {
            let _ = JsFuture::from(cache.delete_with_str(&key)).await;
            return Err("Downloaded audio stream was empty".to_string());
        }

        let now_secs = (js_sys::Date::now() / 1000.0) as i64;
        let entry = CachedTrackEntry {
            id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            album_id: track.album_id.clone(),
            duration: track.duration,
            cover_art: track.cover_art.clone(),
            codec_badge: track.codec_badge.clone(),
            size_bytes,
            cached_at: now_secs,
        };

        let mut entries = load_offline_index();
        if let Some(slot) = entries.iter_mut().find(|e| e.id == entry.id) {
            *slot = entry;
        } else {
            entries.push(entry);
        }
        if let Err(err) = save_offline_index(&entries) {
            let _ = JsFuture::from(cache.delete_with_str(&key)).await;
            return Err(err);
        }

        Ok(size_bytes)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (track, stream_url);
        Ok(0)
    }
}

/// Removes a single track from Cache Storage and the `localStorage` index.
pub async fn remove_cached_track(track_id: &str) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen_futures::JsFuture;

        if track_id.trim().is_empty() {
            return Ok(());
        }
        if let Ok(cache) = open_audio_cache().await {
            let key = cache_key_for_track(track_id);
            let _ = JsFuture::from(cache.delete_with_str(&key)).await;
        }
        let mut entries = load_offline_index();
        let before = entries.len();
        entries.retain(|e| e.id != track_id);
        if entries.len() != before {
            save_offline_index(&entries)?;
        }
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = track_id;
        Ok(())
    }
}

/// Deletes the entire offline audio Cache Storage bucket and clears the `localStorage` index.
pub async fn clear_offline_cache() -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen_futures::JsFuture;

        if let Some(window) = web_sys::window() {
            if let Ok(caches) = window.caches() {
                let _ = JsFuture::from(caches.delete(OFFLINE_CACHE_NAME)).await;
            }
            if let Some(storage) = window.local_storage().ok().flatten() {
                let _ = storage.remove_item(OFFLINE_INDEX_KEY);
            }
        }
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(())
    }
}

/// Resolves a cached track's audio response from Cache Storage into a `blob:` URL.
/// Callers must invoke [`revoke_blob_url`] when done with the returned URL.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub async fn get_cached_audio_blob_url(track_id: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        use wasm_bindgen_futures::JsFuture;

        if track_id.trim().is_empty() {
            return None;
        }
        let cache = open_audio_cache().await.ok()?;
        let key = cache_key_for_track(track_id);
        let matched = JsFuture::from(cache.match_with_str(&key)).await.ok()?;
        if matched.is_undefined() || matched.is_null() {
            return None;
        }
        let resp: web_sys::Response = matched.dyn_into().ok()?;
        let blob_promise = resp.blob().ok()?;
        let blob_val = JsFuture::from(blob_promise).await.ok()?;
        let blob: web_sys::Blob = blob_val.dyn_into().ok()?;
        web_sys::Url::create_object_url_with_blob(&blob).ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = track_id;
        None
    }
}

/// Revokes a `blob:` URL created by [`get_cached_audio_blob_url`].
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub fn revoke_blob_url(url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        if url.starts_with("blob:") {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = url;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_byte_sizes_human_readably() {
        assert_eq!(format_byte_size(0), "0 B");
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(1536), "1.5 KB");
        assert_eq!(format_byte_size(44_564_480), "42.5 MB");
        assert_eq!(format_byte_size(1_288_490_189), "1.20 GB");
    }

    #[test]
    fn cache_key_is_stable_and_encoded() {
        assert_eq!(
            cache_key_for_track("abc-123_XYZ"),
            "https://soulbeet.offline/track/abc-123_XYZ"
        );
        assert_eq!(
            cache_key_for_track("track/with spaces?"),
            "https://soulbeet.offline/track/track%2Fwith%20spaces%3F"
        );
    }

    #[test]
    fn cached_entry_roundtrips_json_and_converts_to_player_track() {
        let entry = CachedTrackEntry {
            id: "song-42".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            album: Some("Hurry Up, We're Dreaming".into()),
            album_id: Some("alb-9".into()),
            duration: Some(244),
            cover_art: Some("cov-9".into()),
            codec_badge: Some("FLAC".into()),
            size_bytes: 28_000_000,
            cached_at: 1_700_000_000,
        };
        let raw = serde_json::to_string(&vec![entry.clone()]).unwrap();
        let parsed: Vec<CachedTrackEntry> = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed, vec![entry.clone()]);

        let pt = entry.to_player_track();
        assert_eq!(pt.id, "song-42");
        assert!(pt.is_offline_cached);
        assert_eq!(pt.cover_art_id.as_deref(), Some("cov-9"));
        assert_eq!(
            pt.cover_art_url.as_deref(),
            Some("/api/cover-art/cov-9?size=256")
        );
        assert_eq!(pt.codec_badge.as_deref(), Some("FLAC"));
    }

    #[test]
    fn non_wasm_stubs_are_safe_noops() {
        assert!(load_offline_index().is_empty());
        revoke_blob_url("blob:https://example.invalid/123");
    }
}
