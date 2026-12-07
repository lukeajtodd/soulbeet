//! Mornye REST API routes (`/api/mornye/*`):
//! - `GET /api/mornye/sources`
//! - `GET /api/mornye/search?q=<query>&sources=<csv>&limit=<n>`
//! - `POST /api/mornye/resolve`
//! - `POST /api/mornye/acquire-batch`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use serde::Deserialize;
use shared::download::{
    batch_folder, sanitize_filename, DownloadEvent, DownloadProgress, DownloadState,
    DownloadableGroup, DownloadableItem, SearchState, SkipKind,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::Track;
use shared::mornye::{
    normalize_source_id, source_display_name, to_mornye_provider_id, validate_acquire_batch_request,
    MornyeAcquireBackend, MornyeAcquireBatchRequest, MornyeAcquireBatchResponse,
    MornyeAcquireQuality, MornyeAcquireTrack, MornyeProviderInfo, MornyeResolveRequest,
    MornyeResolveResponse, MornyeResolvedTrack, MornyeSearchAlbum, MornyeSearchPlaylist,
    MornyeSearchResponse, MornyeSearchTrack, MornyeSourcesResponse, DEFAULT_AUTO_SERVICES,
};
use shared::search_norm::fold_search_text;
use soulbeet::mornye::{
    discover_audio_files, fill_missing_tags, staging_dirs, MornyeApiTrack, MornyeClient,
    MornyeStartDownloadRequest,
};
use soulbeet::partial::land;
use soulbeet::playlist_import::resolve_playlist_url;
use soulbeet::tags::WantedTags;
use soulbeet::verify::{verify_downloaded_audio, VerifyPolicy};
use soulbeet::{DriverChoice, ImportMode, ImportOutcome, ImportPlacement, NavidromeClient};
use tracing::{info, warn};

use crate::auth::{UserCtx, UserId};
use crate::config::CONFIG;
use crate::core::acquire::{enqueue_and_watch_with_policy, numbered, prepare_target, Acquisition, NewBatch};
use crate::core::delete_guard::Origin;
use crate::core::folders::for_user_in;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library::{find, navidrome_for, MatchKind, Reference};
use crate::core::playlists::{self, NewPlaylist};
use crate::core::scan::{start_scan_for, SCAN_ROLES};
use crate::core::settings;
use crate::db::DB;
use crate::globals::{send_user_event, send_user_event_now};
use crate::import_queue::{Duplicates, ImportJob, JobOwner, IMPORT_QUEUE};
use crate::ledger::{DuplicateRule, LEDGER};
use crate::models::folder::Folder;
use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
use crate::server_fns::AuthSession;
use crate::services::{download_backend, mornye_client, NavidromeLookupError};

const LIBRARY_CHECK_CONCURRENCY: usize = 8;
const BATCH_TRACK_CONCURRENCY: usize = 2;
const MORNYE_POLL_INTERVAL: Duration = Duration::from_secs(1);
const MORNYE_POLL_TIMEOUT: Duration = Duration::from_secs(180);
const MORNYE_ROW_TTL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
struct StoredMornyeRow {
    row: DownloadProgress,
    updated_at: Instant,
}

#[derive(Debug, Default)]
struct MornyeTransferStore {
    by_user: HashMap<String, Vec<StoredMornyeRow>>,
}

static MORNYE_TRANSFER_ROWS: LazyLock<Mutex<MornyeTransferStore>> =
    LazyLock::new(|| Mutex::new(MornyeTransferStore::default()));

fn is_terminal_state(state: &DownloadState) -> bool {
    matches!(
        state,
        DownloadState::Imported
            | DownloadState::Completed
            | DownloadState::ImportSkipped
            | DownloadState::Failed(_)
            | DownloadState::Cancelled
    )
}

fn upsert_transfer_rows_at(
    store: &mut MornyeTransferStore,
    user_id: &str,
    rows: &[DownloadProgress],
    now: Instant,
) {
    let entries = store.by_user.entry(user_id.to_string()).or_default();
    entries.retain(|e| {
        !is_terminal_state(&e.row.state) || now.saturating_duration_since(e.updated_at) < MORNYE_ROW_TTL
    });
    for row in rows {
        if let Some(existing) = entries.iter_mut().find(|e| e.row.id == row.id) {
            if existing.row.state == DownloadState::Cancelled
                && row.state != DownloadState::Cancelled
            {
                continue;
            }
            existing.row = row.clone();
            existing.updated_at = now;
        } else {
            entries.push(StoredMornyeRow {
                row: row.clone(),
                updated_at: now,
            });
        }
    }
}

fn upsert_transfer_rows(user_id: &str, rows: &[DownloadProgress]) {
    if rows.is_empty() {
        return;
    }
    let mut store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    upsert_transfer_rows_at(&mut store, user_id, rows, Instant::now());
}

fn active_transfer_rows_at(
    store: &mut MornyeTransferStore,
    user_id: &str,
    now: Instant,
) -> Vec<DownloadProgress> {
    let Some(entries) = store.by_user.get_mut(user_id) else {
        return Vec::new();
    };
    entries.retain(|e| {
        !is_terminal_state(&e.row.state) || now.saturating_duration_since(e.updated_at) < MORNYE_ROW_TTL
    });
    let rows: Vec<DownloadProgress> = entries.iter().map(|e| e.row.clone()).collect();
    if entries.is_empty() {
        store.by_user.remove(user_id);
    }
    rows
}

/// Returns active and recently-finished Mornye batch transfer rows for `user_id` in stable order,
/// pruning terminal rows older than 60 minutes.
pub fn active_transfer_rows_for_user(user_id: &str) -> Vec<DownloadProgress> {
    let mut store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    active_transfer_rows_at(&mut store, user_id, Instant::now())
}

/// Removes all terminal Mornye transfer rows (`Imported`, `Completed`, `ImportSkipped`, `Failed`,
/// `Cancelled`) for `user_id`, leaving active rows intact.
pub fn clear_finished_for_user(user_id: &str) {
    let mut store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entries) = store.by_user.get_mut(user_id) else {
        return;
    };
    entries.retain(|e| !is_terminal_state(&e.row.state));
    if entries.is_empty() {
        store.by_user.remove(user_id);
    }
}

/// Removes terminal Mornye transfer rows matching any key in `items` (by `item` or `id`), or all
/// terminal rows if `items` is empty.
pub fn clear_finished_items_for_user(user_id: &str, items: &[String]) {
    if items.is_empty() {
        clear_finished_for_user(user_id);
        return;
    }
    let mut store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entries) = store.by_user.get_mut(user_id) else {
        return;
    };
    entries.retain(|e| {
        !is_terminal_state(&e.row.state)
            || !items.iter().any(|k| k == &e.row.item || k == &e.row.id)
    });
    if entries.is_empty() {
        store.by_user.remove(user_id);
    }
}

/// Marks a queued or active Mornye transfer row as `Cancelled` for `user_id`. Returns `true` if a
/// matching active row was found and cancelled.
pub fn cancel_track_for_user(user_id: &str, id: &str) -> bool {
    let cancelled_row = {
        let mut store = MORNYE_TRANSFER_ROWS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entries) = store.by_user.get_mut(user_id) else {
            return false;
        };
        let Some(entry) = entries.iter_mut().find(|e| e.row.id == id) else {
            return false;
        };
        if is_terminal_state(&entry.row.state) {
            return false;
        }
        entry.row.state = DownloadState::Cancelled;
        entry.row.speed = 0.0;
        entry.updated_at = Instant::now();
        entry.row.clone()
    };
    send_user_event_now(&UserId::new(user_id), DownloadEvent::Progress(vec![cancelled_row]));
    true
}

fn is_track_cancelled(user_id: &str, id: &str) -> bool {
    let store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store
        .by_user
        .get(user_id)
        .is_some_and(|entries| {
            entries
                .iter()
                .any(|e| e.row.id == id && e.row.state == DownloadState::Cancelled)
        })
}

fn remove_transfer_row(user_id: &str, id: &str) {
    let mut store = MORNYE_TRANSFER_ROWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entries) = store.by_user.get_mut(user_id) {
        entries.retain(|e| e.row.id != id);
        if entries.is_empty() {
            store.by_user.remove(user_id);
        }
    }
}

async fn emit_mornye_progress(user: &UserId, rows: Vec<DownloadProgress>) {
    upsert_transfer_rows(user.as_str(), &rows);
    send_user_event(user, DownloadEvent::Progress(rows)).await;
}

/// Mounts `/api/mornye/*` routes on the Axum server router.
pub fn router() -> Router {
    Router::new()
        .route("/api/mornye/sources", get(get_sources))
        .route("/api/mornye/search", get(search))
        .route("/api/mornye/resolve", post(resolve))
        .route("/api/mornye/acquire-batch", post(acquire_batch))
}

#[derive(Debug, Deserialize, Default)]
pub struct MornyeSearchQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub sources: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn api_error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(serde_json::json!({ "error": message.into() })))
}

async fn optional_navidrome(ctx: &UserCtx) -> Option<Arc<NavidromeClient>> {
    match ServerNavidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => Some(navi),
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
        Err(err) => {
            warn!("Mornye library check skipped for {}: {err}", ctx.username);
            None
        }
    }
}

fn strip_artist_feat(artist: &str) -> String {
    let trimmed = artist.trim();
    let mut out = String::with_capacity(trimmed.len());
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        let close = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(close_ch) = close {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1 != close_ch {
                j += 1;
            }
            if j < chars.len() {
                if byte_idx > 0 {
                    let inner = &trimmed[byte_idx + ch.len_utf8()..chars[j].0];
                    if is_feat_group(&fold_search_text(inner)) {
                        i = j + 1;
                        continue;
                    }
                }
                out.push_str(&trimmed[byte_idx..chars[j].0 + close_ch.len_utf8()]);
                i = j + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }

    let lower = out.to_ascii_lowercase();
    for marker in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " with "] {
        if let Some(pos) = lower.find(marker) {
            let head = out[..pos].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    out.trim().to_string()
}

fn split_artist_display_names(artist: &str) -> Vec<String> {
    let mut normalized = artist
        .replace(['(', ')', '[', ']'], " ")
        .replace([',', ';', '×'], "\n");
    for sep in [
        " & ",
        " + ",
        " / ",
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " featuring ",
        " with ",
        " vs. ",
        " vs ",
        " x ",
    ] {
        let mut rebuilt = String::with_capacity(normalized.len());
        let lower = normalized.to_ascii_lowercase();
        let mut start = 0;
        while let Some(rel) = lower[start..].find(sep) {
            let idx = start + rel;
            rebuilt.push_str(&normalized[start..idx]);
            rebuilt.push('\n');
            start = idx + sep.len();
        }
        rebuilt.push_str(&normalized[start..]);
        normalized = rebuilt;
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for part in normalized.lines() {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let folded = fold_search_text(p);
        if !folded.is_empty() && seen.insert(folded) {
            out.push(p.to_string());
        }
    }
    out
}

fn split_artist_tokens(artist: &str) -> Vec<String> {
    split_artist_display_names(artist)
        .into_iter()
        .map(|p| fold_search_text(&p))
        .filter(|p| !p.is_empty())
        .collect()
}

fn artist_search_candidates(artist: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |cand: String| {
        let trimmed = cand.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            candidates.push(trimmed);
        }
    };

    push(strip_artist_feat(artist));
    for part in split_artist_display_names(artist) {
        push(part);
    }
    push(artist.to_string());
    candidates
}

fn is_feat_group(folded_inner: &str) -> bool {
    folded_inner == "feat"
        || folded_inner == "ft"
        || folded_inner == "featuring"
        || folded_inner.starts_with("feat ")
        || folded_inner.starts_with("ft ")
        || folded_inner.starts_with("featuring ")
}

fn is_benign_edition_group(folded_inner: &str) -> bool {
    let words: Vec<&str> = folded_inner.split_whitespace().collect();
    if words.is_empty() {
        return true;
    }
    let has = |w: &str| words.contains(&w);
    // Preserve remix/edit/live/version/mix qualifiers so distinct recordings never collide.
    if has("remix")
        || has("rmx")
        || has("edit")
        || has("mix")
        || has("live")
        || has("unplugged")
        || has("acoustic")
        || has("demo")
        || has("instrumental")
        || has("karaoke")
        || has("cover")
        || has("version")
        || has("vip")
        || has("dub")
        || has("rework")
        || has("bootleg")
        || has("mashup")
        || has("extended")
        || has("short")
        || has("radio")
        || has("original")
        || has("session")
        || has("slowed")
        || has("sped")
    {
        return false;
    }
    has("remaster")
        || has("remastered")
        || has("explicit")
        || has("clean")
        || has("deluxe")
        || has("anniversary")
        || has("reissue")
        || has("bonus")
        || has("mono")
        || has("stereo")
}

fn strip_inline_title_feat(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    for marker in [" feat. ", " ft. ", " featuring ", " feat ", " ft "] {
        if let Some(pos) = lower.find(marker) {
            let head = s[..pos].trim();
            if head.is_empty() {
                continue;
            }
            let rest = &s[pos + marker.len()..];
            // Keep any trailing parenthetical/bracketed qualifier such as "(Dubstep Remix)".
            let tail_qualifier = rest
                .find(['(', '['])
                .map(|idx| rest[idx..].trim())
                .unwrap_or("");
            return if tail_qualifier.is_empty() {
                head.to_string()
            } else {
                format!("{head} {tail_qualifier}")
            };
        }
    }
    s.trim().to_string()
}

fn strip_title_qualifiers(title: &str, strip_benign_editions: bool) -> String {
    let trimmed = title.trim();
    let mut out = String::with_capacity(trimmed.len());
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut i = 0;

    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        let close = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(close_ch) = close {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1 != close_ch {
                j += 1;
            }
            if j < chars.len() {
                if byte_idx > 0 {
                    let inner = &trimmed[byte_idx + ch.len_utf8()..chars[j].0];
                    let folded = fold_search_text(inner);
                    if is_feat_group(&folded)
                        || (strip_benign_editions && is_benign_edition_group(&folded))
                    {
                        i = j + 1;
                        continue;
                    }
                }
                out.push_str(&trimmed[byte_idx..chars[j].0 + close_ch.len_utf8()]);
                i = j + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }

    let mut res = strip_inline_title_feat(&out);
    for sep in [" - ", " \u{2010} ", " \u{2013} ", " \u{2014} "] {
        if let Some((head, tail)) = res.rsplit_once(sep) {
            let folded_tail = fold_search_text(tail);
            if (is_feat_group(&folded_tail)
                || (strip_benign_editions && is_benign_edition_group(&folded_tail)))
                && !head.trim().is_empty()
            {
                res = head.trim().to_string();
                break;
            }
        }
    }

    let collapsed = res.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        trimmed.to_string()
    } else {
        collapsed
    }
}

fn strip_title_feat_for_search(title: &str) -> String {
    strip_title_qualifiers(title, false)
}

fn normalize_title_for_library_match(title: &str) -> String {
    fold_search_text(&strip_title_qualifiers(title, true))
}

fn artists_match_for_library(a: &str, b: &str) -> bool {
    let primary_a = fold_search_text(&strip_artist_feat(a));
    let primary_b = fold_search_text(&strip_artist_feat(b));
    if !primary_a.is_empty() && primary_a == primary_b {
        return true;
    }

    let parts_a = split_artist_tokens(a);
    let parts_b = split_artist_tokens(b);
    if parts_a.is_empty() || parts_b.is_empty() {
        return false;
    }

    parts_a.iter().all(|p| parts_b.contains(p)) || parts_b.iter().all(|p| parts_a.contains(p))
}

fn tracks_match_for_library(
    ref_artist: &str,
    ref_title: &str,
    lib_artist: &str,
    lib_title: &str,
) -> bool {
    let norm_ref_title = normalize_title_for_library_match(ref_title);
    let norm_lib_title = normalize_title_for_library_match(lib_title);
    if norm_ref_title.is_empty() || norm_ref_title != norm_lib_title {
        return false;
    }
    artists_match_for_library(ref_artist, lib_artist)
}

async fn check_track_in_library(
    navi: Option<&Arc<NavidromeClient>>,
    artist: &str,
    title: &str,
    album: Option<&str>,
    duration_s: Option<u32>,
) -> (bool, Option<String>) {
    let Some(navi) = navi else {
        return (false, None);
    };
    let reference = Reference {
        artist: artist.to_string(),
        title: title.to_string(),
        album: album.map(str::to_string),
        recording_mbid: None,
        duration_s,
    };
    if let Ok(found) = find(navi, &reference).await {
        for m in &found.matches {
            if matches!(m.how.kind, MatchKind::Mbid | MatchKind::Exact)
                || tracks_match_for_library(
                    artist,
                    title,
                    m.song.artist.as_deref().unwrap_or(""),
                    &m.song.title,
                )
            {
                return (true, Some(m.song.song_id.clone()));
            }
        }
    }

    // Fallback: Navidrome's `title` text filter requires every query word to match, so a
    // multi-artist/feat track misses a library entry tagged under a single/primary artist.
    let clean_title = strip_title_feat_for_search(title);
    let title_changed = clean_title != title.trim();
    for cand in artist_search_candidates(artist).into_iter().take(6) {
        if !title_changed && cand.eq_ignore_ascii_case(artist.trim()) {
            continue;
        }
        let query = format!("{cand} {clean_title}");
        if let Ok(songs) = navi.find_songs(&query, 0, 50).await {
            for song in songs {
                if tracks_match_for_library(artist, title, &song.artist, &song.title) {
                    return (true, Some(song.id));
                }
            }
        }
    }

    (false, None)
}

/// `GET /api/mornye/sources`
async fn get_sources(AuthSession(_ctx): AuthSession) -> impl IntoResponse {
    let Some(client) = mornye_client() else {
        return (StatusCode::OK, Json(MornyeSourcesResponse::default())).into_response();
    };
    Json(fetch_sources_with_client(&client).await).into_response()
}

async fn fetch_sources_with_client(client: &MornyeClient) -> MornyeSourcesResponse {
    match client.sources().await {
        Ok(api_sources) => {
            let search_providers = api_sources
                .search_providers
                .into_iter()
                .map(|p| MornyeProviderInfo {
                    name: if p.name.trim().is_empty() {
                        source_display_name(&p.id).to_string()
                    } else {
                        p.name
                    },
                    id: p.id,
                    enabled: p.enabled,
                })
                .collect();
            MornyeSourcesResponse {
                available: true,
                search_providers,
                download_sources: api_sources.download_sources,
            }
        }
        Err(err) => {
            warn!("Mornye /api/v1/sources unavailable: {err}");
            MornyeSourcesResponse::default()
        }
    }
}

fn parse_sources_csv(raw: Option<&str>) -> Vec<String> {
    let parsed: Vec<String> = raw
        .unwrap_or("")
        .split(',')
        .map(normalize_source_id)
        .filter(|s| !s.is_empty())
        .fold(Vec::new(), |mut acc, s| {
            if !acc.contains(&s) {
                acc.push(s);
            }
            acc
        });
    if parsed.is_empty() {
        vec![
            "spotify".to_string(),
            "apple_music".to_string(),
            "youtube_music".to_string(),
            "deezer".to_string(),
        ]
    } else {
        parsed
    }
}

/// `GET /api/mornye/search?q=<query>&sources=<csv>&limit=<n>`
async fn search(
    AuthSession(ctx): AuthSession,
    Query(params): Query<MornyeSearchQuery>,
) -> impl IntoResponse {
    let query = params.q.as_deref().unwrap_or("").trim().to_string();
    let sources = parse_sources_csv(params.sources.as_deref());
    let limit = params.limit.unwrap_or(15).clamp(1, 50);

    if query.is_empty() {
        return (
            StatusCode::OK,
            Json(MornyeSearchResponse {
                query,
                sources,
                ..Default::default()
            }),
        )
            .into_response();
    }

    let client = mornye_client();
    let navi = optional_navidrome(&ctx).await;
    match search_with_client(client.as_ref(), navi, &query, &sources, limit).await {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(err) => api_error(StatusCode::BAD_GATEWAY, err).into_response(),
    }
}

async fn search_with_client(
    client: Option<&MornyeClient>,
    navi: Option<Arc<NavidromeClient>>,
    query: &str,
    sources: &[String],
    limit: usize,
) -> Result<MornyeSearchResponse, String> {
    let mut tracks = Vec::new();
    let mut albums = Vec::new();
    let mut playlists = Vec::new();
    let mut provider_errors = BTreeMap::new();

    if let Some(client) = client {
        let mornye_sources: Vec<String> = sources
            .iter()
            .map(|s| to_mornye_provider_id(s).to_string())
            .collect();
        match client.search(query, &mornye_sources, limit).await {
            Ok(resp) => {
                for (k, v) in resp.provider_errors {
                    provider_errors.insert(normalize_source_id(&k), v);
                }
                for t in resp.tracks {
                    let artist = t.effective_artist();
                    let title = t.effective_title();
                    let album = t.effective_album();
                    let duration_s = t.effective_duration_s();
                    let cover_url = t.effective_cover_url();
                    let external_url = t.effective_external_url();
                    let source = t.effective_source(sources.first().map(String::as_str).unwrap_or("spotify"));
                    let id = if t.id.trim().is_empty() {
                        format!("{source}:{}", sanitize_filename(&format!("{artist}-{title}")))
                    } else {
                        t.id.clone()
                    };
                    tracks.push(MornyeSearchTrack {
                        id,
                        title,
                        artist,
                        album,
                        duration_ms: t.duration_ms,
                        duration_s,
                        cover_url,
                        external_url,
                        isrc: t.isrc,
                        source,
                        in_library: false,
                    });
                }
                for a in resp.albums {
                    let artist = a.effective_artist();
                    let title = a.effective_title();
                    let cover_url = a.effective_cover_url();
                    let external_url = a.effective_external_url();
                    let source = a.effective_source("spotify");
                    let id = if a.id.trim().is_empty() {
                        format!("{source}:alb:{}", sanitize_filename(&format!("{artist}-{title}")))
                    } else {
                        a.id.clone()
                    };
                    albums.push(MornyeSearchAlbum {
                        id,
                        title,
                        artist,
                        release_date: a.release_date,
                        cover_url,
                        external_url,
                        source,
                        in_library: false,
                    });
                }
                for p in resp.playlists {
                    let title = p.effective_title();
                    let external_url = p.effective_external_url();
                    let source = p.effective_source("spotify");
                    playlists.push(MornyeSearchPlaylist {
                        id: p.id,
                        title,
                        owner: p.owner,
                        track_count: p.track_count,
                        cover_url: p.cover_url,
                        external_url,
                        source,
                    });
                }
            }
            Err(err) => {
                provider_errors.insert("mornye".to_string(), err.to_string());
            }
        }
    } else if sources.iter().any(|s| s == "deezer") {
        // Fallback to Soulbeet's native Deezer catalog when MORNYE_URL is not configured
        // and the caller selected Deezer.
        if let Ok(unified) = crate::core::metadata::search_unified(
            query,
            Some(shared::metadata::CatalogProvider::Deezer),
            limit,
        )
        .await
        {
            for t in unified.tracks {
                tracks.push(MornyeSearchTrack {
                    id: t.id,
                    title: t.title,
                    artist: t.artist,
                    album: t.album_title,
                    duration_ms: t.duration_secs.map(|s| u64::from(s) * 1000),
                    duration_s: t.duration_secs,
                    cover_url: t.cover_url,
                    external_url: None,
                    isrc: None,
                    source: "deezer".to_string(),
                    in_library: false,
                });
            }
            for a in unified.albums {
                albums.push(MornyeSearchAlbum {
                    id: a.id,
                    title: a.title,
                    artist: a.artist,
                    release_date: a.release_date,
                    cover_url: a.cover_url,
                    external_url: None,
                    source: "deezer".to_string(),
                    in_library: false,
                });
            }
        }
    } else {
        provider_errors.insert(
            "mornye".to_string(),
            "MORNYE_URL is not configured on this server".to_string(),
        );
    }

    if let Some(navi) = navi {
        let track_refs: Vec<(usize, String, String, Option<String>, Option<u32>)> = tracks
            .iter()
            .enumerate()
            .map(|(idx, t)| {
                (
                    idx,
                    t.artist.clone(),
                    t.title.clone(),
                    t.album.clone(),
                    t.duration_s,
                )
            })
            .collect();
        let checked_tracks: Vec<(usize, bool)> =
            futures::stream::iter(track_refs.into_iter().map(
                |(idx, artist, title, album, duration_s)| {
                    let navi = navi.clone();
                    async move {
                        let (in_lib, _) = check_track_in_library(
                            Some(&navi),
                            &artist,
                            &title,
                            album.as_deref(),
                            duration_s,
                        )
                        .await;
                        (idx, in_lib)
                    }
                },
            ))
            .buffer_unordered(LIBRARY_CHECK_CONCURRENCY)
            .collect()
            .await;
        for (idx, in_lib) in checked_tracks {
            if let Some(t) = tracks.get_mut(idx) {
                t.in_library = in_lib;
            }
        }
    }

    Ok(MornyeSearchResponse {
        query: query.to_string(),
        sources: sources.to_vec(),
        tracks,
        albums,
        playlists,
        provider_errors,
    })
}

/// `POST /api/mornye/resolve`
async fn resolve(
    AuthSession(ctx): AuthSession,
    Json(req): Json<MornyeResolveRequest>,
) -> impl IntoResponse {
    let url = req.url.trim().to_string();
    if url.is_empty() {
        return api_error(StatusCode::BAD_REQUEST, "URL cannot be empty").into_response();
    }
    let client = mornye_client();
    let navi = optional_navidrome(&ctx).await;

    match resolve_with_client(client.as_ref(), navi, &url).await {
        Ok(resolved) => (StatusCode::OK, Json(resolved)).into_response(),
        Err((status, msg)) => api_error(status, msg).into_response(),
    }
}

async fn resolve_with_client(
    client: Option<&MornyeClient>,
    navi: Option<Arc<NavidromeClient>>,
    url: &str,
) -> Result<MornyeResolveResponse, (StatusCode, String)> {
    let (title, kind, source, cover_url, raw_tracks): (
        String,
        String,
        String,
        Option<String>,
        Vec<MornyeApiTrack>,
    ) = if let Some(client) = client {
        match client.resolve(url).await {
            Ok(res) => {
                let source = res
                    .effective_source()
                    .unwrap_or_else(|| infer_source_from_url(url));
                let kind = res.effective_kind();
                let title = res.effective_title();
                (title, kind, source, res.cover_url, res.tracks)
            }
            Err(err) => {
                // Fallback to built-in pure-Rust playlist resolver for Spotify/YTM/Deezer/ListenBrainz
                // when Mornye fails to resolve a playlist URL.
                match resolve_playlist_url(url).await {
                    Ok(ext) => {
                        let source = normalize_source_id(ext.platform.display_name());
                        let tracks = ext
                            .tracks
                            .into_iter()
                            .enumerate()
                            .map(|(i, t)| MornyeApiTrack {
                                id: format!("fallback-{i}"),
                                title: t.title,
                                artists: t.artist,
                                album: t.album,
                                duration_s: t.duration_s,
                                ..Default::default()
                            })
                            .collect();
                        (ext.title, "playlist".to_string(), source, None, tracks)
                    }
                    Err(_) => return Err((StatusCode::BAD_GATEWAY, err.to_string())),
                }
            }
        }
    } else {
        match resolve_playlist_url(url).await {
            Ok(ext) => {
                let source = normalize_source_id(ext.platform.display_name());
                let tracks = ext
                    .tracks
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| MornyeApiTrack {
                        id: format!("fallback-{i}"),
                        title: t.title,
                        artists: t.artist,
                        album: t.album,
                        duration_s: t.duration_s,
                        ..Default::default()
                    })
                    .collect();
                (ext.title, "playlist".to_string(), source, None, tracks)
            }
            Err(err) => return Err((StatusCode::BAD_REQUEST, err.to_string())),
        }
    };

    let track_count = raw_tracks.len();
    let mut enriched: Vec<(usize, MornyeResolvedTrack)> =
        futures::stream::iter(raw_tracks.into_iter().enumerate().map(|(index, t)| {
            let navi = navi.clone();
            let fallback_cover = cover_url.clone();
            async move {
                let artist = t.effective_artist();
                let title = t.effective_title();
                let album = t.effective_album();
                let duration_s = t.effective_duration_s();
                let cover_url = t.effective_cover_url();
                let external_url = t.effective_external_url();
                let (in_library, matched_song_id) = check_track_in_library(
                    navi.as_ref(),
                    &artist,
                    &title,
                    album.as_deref(),
                    duration_s,
                )
                .await;
                (
                    index,
                    MornyeResolvedTrack {
                        index,
                        title,
                        artist,
                        album,
                        duration_ms: t.duration_ms,
                        duration_s,
                        track_number: t.track_number,
                        disc_number: t.disc_number,
                        cover_url: cover_url.or(fallback_cover),
                        external_url,
                        isrc: t.isrc,
                        in_library,
                        matched_song_id,
                    },
                )
            }
        }))
        .buffer_unordered(LIBRARY_CHECK_CONCURRENCY)
        .collect()
        .await;

    enriched.sort_by_key(|(idx, _)| *idx);
    let tracks: Vec<MornyeResolvedTrack> = enriched.into_iter().map(|(_, t)| t).collect();

    Ok(MornyeResolveResponse {
        title: if title.trim().is_empty() {
            "Resolved Tracks".to_string()
        } else {
            title
        },
        kind,
        source,
        cover_url,
        track_count,
        tracks,
    })
}

fn infer_source_from_url(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if lower.contains("spotify") {
        "spotify".to_string()
    } else if lower.contains("apple.com") {
        "apple_music".to_string()
    } else if lower.contains("youtube.com") || lower.contains("youtu.be") {
        "youtube_music".to_string()
    } else if lower.contains("tidal.com") {
        "tidal".to_string()
    } else if lower.contains("qobuz.com") {
        "qobuz".to_string()
    } else if lower.contains("deezer.com") {
        "deezer".to_string()
    } else {
        "mornye".to_string()
    }
}

/// `POST /api/mornye/acquire-batch` -> returns `202 Accepted` `{ job_id, queued_count }` immediately.
async fn acquire_batch(
    AuthSession(ctx): AuthSession,
    Json(req): Json<MornyeAcquireBatchRequest>,
) -> impl IntoResponse {
    if let Err(msg) = validate_acquire_batch_request(&req) {
        return api_error(StatusCode::BAD_REQUEST, msg).into_response();
    }

    let folder = match for_user_in(&DB, &ctx.user_id).await {
        Ok(f) => f,
        Err(failure) => {
            return api_error(StatusCode::CONFLICT, failure.message).into_response();
        }
    };

    let queued_count = req
        .tracks
        .iter()
        .filter(|t| !(req.skip_in_library && t.in_library))
        .count();

    let job_id = uuid::Uuid::new_v4().to_string();
    let job_id_bg = job_id.clone();

    tokio::spawn(async move {
        run_acquire_batch(ctx, folder, job_id_bg, req).await;
    });

    (
        StatusCode::ACCEPTED,
        Json(MornyeAcquireBatchResponse {
            job_id,
            queued_count,
        }),
    )
        .into_response()
}

fn make_batch_row(
    batch_id: &str,
    batch_label: &str,
    backend_name: &str,
    idx: usize,
    track: &MornyeAcquireTrack,
    state: DownloadState,
) -> DownloadProgress {
    let mut row = DownloadProgress::queued(
        format!("{batch_id}:{idx}"),
        backend_name.to_string(),
        format!("{} - {}", track.artist.trim(), track.title.trim()),
        0,
    );
    row.state = state;
    row.backend = Some(backend_name.to_string());
    row.batch_id = Some(batch_id.to_string());
    row.batch_label = Some(batch_label.to_string());
    row
}

async fn run_acquire_batch(
    ctx: UserCtx,
    folder: Folder,
    batch_id: String,
    req: MornyeAcquireBatchRequest,
) {
    let batch_label = req
        .playlist_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if req.tracks.len() == 1 {
                format!("{} - {}", req.tracks[0].artist, req.tracks[0].title)
            } else {
                format!("Mornye Batch ({} tracks)", req.tracks.len())
            }
        });

    let backend_tag = match req.backend {
        MornyeAcquireBackend::Auto => "mornye",
        MornyeAcquireBackend::Mornye => "mornye",
        MornyeAcquireBackend::YoutubeMusic => "youtube_music",
        MornyeAcquireBackend::Slskd => "slskd",
    };

    // Emit initial Queued rows immediately so Transfers shows the entire batch right away.
    let initial_rows: Vec<DownloadProgress> = req
        .tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let state = if req.skip_in_library && track.in_library {
                DownloadState::ImportSkipped
            } else {
                DownloadState::Queued
            };
            let mut row = make_batch_row(&batch_id, &batch_label, backend_tag, idx, track, state);
            if req.skip_in_library && track.in_library {
                row.skip = Some(SkipKind::AlreadyInLibrary);
            }
            row
        })
        .collect();
    emit_mornye_progress(&ctx.id(), initial_rows).await;

    let navi = optional_navidrome(&ctx).await;
    let folder_target = PathBuf::from(&folder.path);
    if let Err(err) = tokio::fs::create_dir_all(&folder_target).await {
        warn!("Could not prepare library target {}: {err}", folder.path);
    }

    let destination = batch_folder(&batch_label, &batch_id);
    let client = mornye_client();
    let mornye_dl_path = CONFIG.mornye().and_then(|c| c.download_path.clone());
    let download_path = CONFIG.download_path().clone();

    let results: Vec<(usize, Option<String>)> = futures::stream::iter(
        req.tracks.iter().cloned().enumerate().map(|(idx, track)| {
            let ctx = ctx.clone();
            let folder = folder.clone();
            let batch_id = batch_id.clone();
            let batch_label = batch_label.clone();
            let destination = destination.clone();
            let download_path = download_path.clone();
            let mornye_dl_path = mornye_dl_path.clone();
            let folder_target = folder_target.clone();
            let client = client.clone();
            let navi = navi.clone();
            let backend = req.backend;
            let quality = req.quality;
            let skip_in_library = req.skip_in_library;

            async move {
                let row_id = format!("{batch_id}:{idx}");
                if is_track_cancelled(ctx.id().as_str(), &row_id) {
                    return (idx, None);
                }

                // Check Navidrome first if we need to skip owned tracks or collect song IDs for a playlist.
                let (in_lib, existing_song_id) = check_track_in_library(
                    navi.as_ref(),
                    &track.artist,
                    &track.title,
                    track.album.as_deref(),
                    track.duration_s,
                )
                .await;

                if is_track_cancelled(ctx.id().as_str(), &row_id) {
                    return (idx, existing_song_id);
                }

                if skip_in_library && (track.in_library || in_lib) {
                    let mut row = make_batch_row(
                        &batch_id,
                        &batch_label,
                        backend_tag,
                        idx,
                        &track,
                        DownloadState::ImportSkipped,
                    );
                    row.skip = Some(SkipKind::AlreadyInLibrary);
                    emit_mornye_progress(&ctx.id(), vec![row]).await;
                    return (idx, existing_song_id);
                }

                let mut row = make_batch_row(
                    &batch_id,
                    &batch_label,
                    backend_tag,
                    idx,
                    &track,
                    DownloadState::InProgress,
                );
                emit_mornye_progress(&ctx.id(), vec![row.clone()]).await;

                let mornye_services: Vec<String> = match backend {
                    MornyeAcquireBackend::YoutubeMusic => vec!["youtube_music".to_string()],
                    MornyeAcquireBackend::Mornye if quality == MornyeAcquireQuality::Lossless => {
                        vec![
                            "tidal".to_string(),
                            "qobuz".to_string(),
                            "deezer".to_string(),
                            "apple_music".to_string(),
                        ]
                    }
                    _ => DEFAULT_AUTO_SERVICES.iter().map(|s| (*s).to_string()).collect(),
                };
                let mornye_quality = match backend {
                    MornyeAcquireBackend::YoutubeMusic => "BEST",
                    _ => quality.as_mornye_quality(),
                };

                let mornye_attempt: Result<PathBuf, Failure> = match (backend, client.as_ref()) {
                    (MornyeAcquireBackend::Slskd, _) => Err(Failure::new(
                        FailureCode::BackendNotConfigured,
                        Stage::Enqueue,
                        RetryAdvice::OtherSource,
                        "Direct Soulseek mode selected",
                    )),
                    (_, None) => Err(Failure::new(
                        FailureCode::BackendNotConfigured,
                        Stage::Enqueue,
                        RetryAdvice::OtherSource,
                        "MORNYE_URL is not configured",
                    )),
                    (_, Some(client)) => {
                        acquire_via_mornye(
                            client,
                            &download_path,
                            mornye_dl_path.as_deref(),
                            &destination,
                            &track,
                            &mornye_services,
                            mornye_quality,
                            &ctx,
                            &mut row,
                        )
                        .await
                    }
                };

                match mornye_attempt {
                    Ok(landed_path) => {
                        if is_track_cancelled(ctx.id().as_str(), &row_id) {
                            let _ = tokio::fs::remove_file(&landed_path).await;
                            return (idx, existing_song_id);
                        }
                        // Hand off through Soulbeet's existing BeetsImporter -> /music/<user> pipeline.
                        let mut import_row = row.clone();
                        import_row.state = DownloadState::Importing;
                        import_row.local_path = Some(landed_path.to_string_lossy().to_string());
                        emit_mornye_progress(&ctx.id(), vec![import_row.clone()]).await;

                        let job = ImportJob {
                            sources: vec![landed_path.clone()],
                            files: vec![landed_path],
                            target: folder_target.clone(),
                            mode: ImportMode::Singleton,
                            owner: Some(JobOwner {
                                user_id: ctx.id(),
                                rows: vec![import_row.clone()],
                            }),
                            snapshot_target: false,
                            cleanup_root: Some(download_path.clone()),
                            choice: DriverChoice::AsIs,
                            choices: None,
                            duplicates: Duplicates::Guarded {
                                actor: ctx.id(),
                                origin: Origin::Ui,
                            },
                            last_run: None,
                            lock_retries: 0,
                            placement: ImportPlacement::Default,
                        };
                        let outcome = IMPORT_QUEUE.submit(job).await.wait().await;
                        match outcome.result.outcome {
                            ImportOutcome::Imported { .. } | ImportOutcome::Skipped(_) => {
                                let mut done_row = import_row;
                                done_row.state = DownloadState::Imported;
                                done_row.percent = 100.0;
                                emit_mornye_progress(&ctx.id(), vec![done_row]).await;
                            }
                            ImportOutcome::Failed { message, .. }
                            | ImportOutcome::LookupFailed { message, .. }
                            | ImportOutcome::Refused { issue: message } => {
                                let mut failed_row = import_row;
                                failed_row.state = DownloadState::Failed(message);
                                emit_mornye_progress(&ctx.id(), vec![failed_row]).await;
                            }
                            ImportOutcome::TimedOut { .. } => {
                                let mut failed_row = import_row;
                                failed_row.state = DownloadState::Failed("Beets import timed out".into());
                                emit_mornye_progress(&ctx.id(), vec![failed_row]).await;
                            }
                        }
                        return (idx, existing_song_id);
                    }
                    Err(mornye_err) => {
                        if is_track_cancelled(ctx.id().as_str(), &row_id) {
                            return (idx, existing_song_id);
                        }
                        let allow_slskd_fallback = matches!(
                            backend,
                            MornyeAcquireBackend::Auto | MornyeAcquireBackend::Slskd
                        );
                        if !allow_slskd_fallback {
                            let failed_row = row.failed_with(mornye_err);
                            emit_mornye_progress(&ctx.id(), vec![failed_row]).await;
                            return (idx, existing_song_id);
                        }

                        info!(
                            "Mornye unavailable/failed for {} - {} ({}), falling back to slskd",
                            track.artist, track.title, mornye_err.message
                        );
                        match acquire_via_slskd(
                            &ctx,
                            &folder,
                            &batch_id,
                            &batch_label,
                            &track,
                        )
                        .await
                        {
                            Ok(()) => {
                                // Handed off to ledger-tracked slskd acquisition; drop the Mornye placeholder row.
                                remove_transfer_row(ctx.id().as_str(), &row_id);
                            }
                            Err(slskd_err) => {
                                let failed_row = row.failed_with(slskd_err);
                                emit_mornye_progress(&ctx.id(), vec![failed_row]).await;
                            }
                        }
                    }
                }

                (idx, existing_song_id)
            }
        }),
    )
    .buffer_unordered(BATCH_TRACK_CONCURRENCY)
    .collect()
    .await;

    // Trigger Navidrome scan once imports finish so new tracks appear in the user's library.
    if let Some(ref navi) = navi {
        let _ = start_scan_for(&DB, &ServerNavidrome, &SCAN_ROLES, &ctx.id(), navi).await;
    }

    if req.create_playlist {
        if let Some(playlist_name) = req
            .playlist_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            finalize_batch_playlist(&ctx, navi.as_ref(), playlist_name, &req.tracks, &results).await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn acquire_via_mornye(
    client: &MornyeClient,
    download_path: &std::path::Path,
    mornye_download_path: Option<&std::path::Path>,
    destination: &str,
    track: &MornyeAcquireTrack,
    services: &[String],
    quality: &str,
    ctx: &UserCtx,
    row: &mut DownloadProgress,
) -> Result<PathBuf, Failure> {
    let source_url = match track
        .external_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(u) => u.to_string(),
        None => {
            let query = format!("{} {}", track.artist.trim(), track.title.trim());
            let search = client
                .search(
                    &query,
                    &[
                        "spotify".to_string(),
                        "apple_music".to_string(),
                        "deezer".to_string(),
                        "youtube_music".to_string(),
                    ],
                    5,
                )
                .await
                .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;
            search
                .tracks
                .into_iter()
                .find_map(|t| t.effective_external_url())
                .ok_or_else(|| {
                    Failure::new(
                        FailureCode::SearchNoResults,
                        Stage::SourceSearch,
                        RetryAdvice::OtherSource,
                        format!("No Mornye match found for {} - {}", track.artist, track.title),
                    )
                })?
        }
    };

    let track_job_uuid = uuid::Uuid::new_v4().simple().to_string();
    let (local_staging, remote_output_dir) =
        staging_dirs(download_path, mornye_download_path, &track_job_uuid).map_err(|e| {
            Failure::new(
                FailureCode::BackendNotConfigured,
                Stage::Enqueue,
                RetryAdvice::OtherSource,
                format!("Failed to create Mornye staging folder: {e}"),
            )
        })?;

    let start_req = MornyeStartDownloadRequest {
        url: source_url,
        quality: quality.to_string(),
        services: services.to_vec(),
        output_dir: remote_output_dir.to_string_lossy().to_string(),
    };
    let started = match client.start_download(&start_req).await {
        Ok(job) => job,
        Err(err) => {
            let _ = tokio::fs::remove_dir_all(&local_staging).await;
            return Err(err.failure(Stage::Enqueue, err.to_string()));
        }
    };
    let mornye_id = started.id;
    let deadline = tokio::time::Instant::now() + MORNYE_POLL_TIMEOUT;
    let mut poll_errors = 0u32;

    loop {
        if is_track_cancelled(ctx.id().as_str(), &row.id) {
            let _ = client.cancel_download(&mornye_id).await;
            let _ = tokio::fs::remove_dir_all(&local_staging).await;
            return Err(Failure::new(
                FailureCode::TransferAborted,
                Stage::Transfer,
                RetryAdvice::NotRetryable,
                "Cancelled by user",
            ));
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = client.cancel_download(&mornye_id).await;
            let _ = tokio::fs::remove_dir_all(&local_staging).await;
            return Err(Failure::new(
                FailureCode::TransferTimedOut,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "Mornye download timed out",
            ));
        }
        tokio::time::sleep(MORNYE_POLL_INTERVAL).await;

        if is_track_cancelled(ctx.id().as_str(), &row.id) {
            let _ = client.cancel_download(&mornye_id).await;
            let _ = tokio::fs::remove_dir_all(&local_staging).await;
            return Err(Failure::new(
                FailureCode::TransferAborted,
                Stage::Transfer,
                RetryAdvice::NotRetryable,
                "Cancelled by user",
            ));
        }

        let job = match client.get_download(&mornye_id).await {
            Ok(j) => {
                poll_errors = 0;
                j
            }
            Err(err) => {
                poll_errors += 1;
                if poll_errors >= 5 {
                    let _ = tokio::fs::remove_dir_all(&local_staging).await;
                    return Err(err.failure(Stage::Transfer, err.to_string()));
                }
                continue;
            }
        };

        if job.is_failed() || job.is_cancelled() {
            let _ = tokio::fs::remove_dir_all(&local_staging).await;
            let msg = job
                .error
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Mornye download failed".to_string());
            return Err(Failure::new(
                FailureCode::TransferAborted,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                msg,
            ));
        }

        if let Some(total) = job.total_bytes {
            row.size = total;
        }
        if let Some(dl) = job.downloaded_bytes {
            row.transferred = dl;
        }
        if let Some(pct) = job.effective_progress_percent() {
            row.percent = pct.clamp(0.0, 99.0);
        }
        emit_mornye_progress(&ctx.id(), vec![row.clone()]).await;

        if job.is_done() {
            break;
        }
    }

    let mut files = Vec::new();
    for attempt in 0..4 {
        if let Ok(found) = discover_audio_files(&local_staging) {
            if !found.is_empty() {
                files = found;
                break;
            }
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    let Some(audio_path) = files.into_iter().next() else {
        let _ = tokio::fs::remove_dir_all(&local_staging).await;
        return Err(Failure::new(
            FailureCode::FileNotFoundAfterDownload,
            Stage::FileLookup,
            RetryAdvice::OtherSource,
            "Mornye completed without producing an audio file",
        ));
    };

    let expected_s = track.duration_s;
    let verify_path = audio_path.clone();
    let verified = tokio::task::spawn_blocking(move || {
        verify_downloaded_audio(&verify_path, VerifyPolicy::Standard, expected_s)
    })
    .await
    .map_err(|e| {
        Failure::new(
            FailureCode::AudioCorrupt,
            Stage::Verify,
            RetryAdvice::OtherSource,
            format!("Verification panicked: {e}"),
        )
    })?;
    if let Err(failure) = verified {
        let _ = tokio::fs::remove_dir_all(&local_staging).await;
        return Err(failure);
    }

    let wanted = WantedTags {
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone().unwrap_or_default(),
        album_artist: track.artist.clone(),
        ..Default::default()
    };
    let ext = audio_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "flac".to_string());
    let base_name = sanitize_filename(&format!("{} - {}", track.artist, track.title));
    let remote_basename = format!("{base_name}.{ext}");
    let dl_path_owned = download_path.to_path_buf();
    let dest_owned = destination.to_string();
    let tag_path = audio_path.clone();

    let landed = tokio::task::spawn_blocking(move || {
        fill_missing_tags(&tag_path, &wanted);
        land(&tag_path, &dl_path_owned, &dest_owned, &remote_basename)
    })
    .await
    .map_err(|e| std::io::Error::other(e.to_string()))
    .and_then(|r| r)
    .map_err(|e| {
        Failure::new(
            FailureCode::FileNotFoundAfterDownload,
            Stage::FileLookup,
            RetryAdvice::OtherSource,
            format!("Failed to land Mornye audio file: {e}"),
        )
    });

    let _ = tokio::fs::remove_dir_all(&local_staging).await;
    landed
}

async fn acquire_via_slskd(
    ctx: &UserCtx,
    folder: &Folder,
    batch_id: &str,
    batch_label: &str,
    track: &MornyeAcquireTrack,
) -> Result<(), Failure> {
    let backend = download_backend(Some(shared::slskd::BACKEND_ID))
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;

    let wanted = Track {
        id: String::new(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album_id: None,
        album_title: track.album.clone(),
        release_date: None,
        duration: track.duration_s.map(|s| format!("{:02}:{:02}", s / 60, s % 60)),
        mbid: None,
        release_mbid: None,
    };
    let spec = shared::download::SearchSpec::of(None, vec![wanted]);
    let search_id = backend
        .start_search(&spec)
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;

    let mut groups: Vec<DownloadableGroup> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        if tokio::time::Instant::now() >= deadline {
            let _ = backend.stop_search(&search_id).await;
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        match backend.poll_search(&search_id).await {
            Ok(res) => {
                if !res.groups.is_empty() {
                    groups = res.groups;
                }
                if res.state != SearchState::InProgress {
                    break;
                }
            }
            Err(e) => return Err(e.failure(Stage::SourceSearch, e.to_string())),
        }
    }

    groups.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let Some(picked) = groups.first().cloned() else {
        return Err(Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            format!("No Soulseek results for {} - {}", track.artist, track.title),
        ));
    };
    let rest: Vec<DownloadableGroup> = groups.into_iter().skip(1).collect();
    let target = prepare_target(folder).await?;
    let lossy = settings::get(ctx).await?.lossy_fallback;
    let items: Vec<(u32, DownloadableItem)> = numbered(picked.items);
    let mut expected_durations = std::collections::HashMap::new();
    if let Some(secs) = track.duration_s {
        for (slot, _) in &items {
            expected_durations.insert(*slot, secs);
        }
    }
    let fresh = NewBatch {
        batch_id: batch_id.to_string(),
        label: batch_label.to_string(),
        backend: shared::slskd::BACKEND_ID.to_string(),
        target,
        import_mode: ImportMode::Singleton,
        duplicates: DuplicateRule::Guarded,
        verify_policy: VerifyPolicy::Standard,
    };
    let acquisition = Acquisition {
        job: uuid::Uuid::new_v4().to_string(),
        items,
        alternates: rest,
        max_sources: MAX_SOURCES_PER_TRACK,
    };
    enqueue_and_watch_with_policy(
        &LEDGER,
        ctx,
        backend,
        fresh,
        acquisition,
        expected_durations,
        lossy,
    )
    .await?;
    Ok(())
}

/// Filters `incoming_ids` to song IDs not already in `existing_ids`, deduplicating
/// `incoming_ids` while preserving order.
fn filter_new_playlist_song_ids(existing_ids: &[String], incoming_ids: &[String]) -> Vec<String> {
    let mut seen: HashSet<&str> = existing_ids.iter().map(String::as_str).collect();
    let mut to_add = Vec::new();
    for sid in incoming_ids {
        if seen.insert(sid.as_str()) {
            to_add.push(sid.clone());
        }
    }
    to_add
}

async fn finalize_batch_playlist(
    ctx: &UserCtx,
    navi: Option<&Arc<NavidromeClient>>,
    playlist_name: &str,
    tracks: &[MornyeAcquireTrack],
    initial_matches: &[(usize, Option<String>)],
) {
    let navi = match navi {
        Some(n) => n.clone(),
        None => match navidrome_for(&ServerNavidrome, ctx, Stage::Playlist).await {
            Ok(n) => n,
            Err(err) => {
                warn!("Cannot create Navidrome playlist '{playlist_name}': {}", err.message);
                return;
            }
        },
    };

    let mut by_idx: BTreeMap<usize, Option<String>> = initial_matches.iter().cloned().collect();
    // Wait briefly for Navidrome to finish indexing newly imported tracks, then resolve remaining song IDs.
    for attempt in 0..4 {
        let missing: Vec<usize> = (0..tracks.len())
            .filter(|i| by_idx.get(i).and_then(|s| s.as_ref()).is_none())
            .collect();
        if missing.is_empty() {
            break;
        }
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        for i in missing {
            let t = &tracks[i];
            let (_, sid) = check_track_in_library(
                Some(&navi),
                &t.artist,
                &t.title,
                t.album.as_deref(),
                t.duration_s,
            )
            .await;
            if sid.is_some() {
                by_idx.insert(i, sid);
            }
        }
    }

    let raw_song_ids: Vec<String> = (0..tracks.len())
        .filter_map(|i| by_idx.get(&i).and_then(|s| s.as_ref()).cloned())
        .collect();
    let song_ids = filter_new_playlist_song_ids(&[], &raw_song_ids);
    if song_ids.is_empty() {
        info!(
            "Playlist '{playlist_name}' has no indexed Navidrome tracks yet after batch completion"
        );
        return;
    }

    match playlists::list(&navi, ctx).await {
        Ok(existing) => {
            if let Some(found) = existing
                .into_iter()
                .find(|p| p.owned && p.name.trim().eq_ignore_ascii_case(playlist_name))
            {
                let existing_ids = match playlists::get(&navi, ctx, &found.playlist_id).await {
                    Ok((_, entries)) => entries
                        .into_iter()
                        .map(|e| e.song.song_id)
                        .collect::<Vec<_>>(),
                    Err(err) => {
                        warn!(
                            "Could not read existing tracks of Navidrome playlist '{playlist_name}': {}",
                            err.message
                        );
                        return;
                    }
                };
                let to_add = filter_new_playlist_song_ids(&existing_ids, &song_ids);
                if to_add.is_empty() {
                    info!(
                        "Navidrome playlist '{playlist_name}' already contains all {} batch track(s)",
                        song_ids.len()
                    );
                    return;
                }
                if let Err(err) =
                    playlists::add_tracks(&navi, ctx, &found.playlist_id, &to_add, None).await
                {
                    warn!("Failed to append tracks to Navidrome playlist '{playlist_name}': {err:?}");
                }
                return;
            }
        }
        Err(err) => {
            warn!("Could not list existing Navidrome playlists: {}", err.message);
        }
    }

    let new = NewPlaylist {
        name: playlist_name.to_string(),
        comment: Some("Imported via Mornye".to_string()),
        public: None,
        song_ids,
        allow_duplicate_name: true,
    };
    if let Err(err) = playlists::create(&navi, ctx, &new).await {
        warn!("Failed to create Navidrome playlist '{playlist_name}': {err:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Method, Request};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use tower::ServiceExt;

    fn spawn_mock_mornye(
        handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).is_err() {
                        return;
                    }
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                            break;
                        }
                    }
                    let (status, body) = handler(method, target);
                    let reason = StatusCode::from_u16(status)
                        .ok()
                        .and_then(|s| s.canonical_reason())
                        .unwrap_or("OK");
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = reader.get_mut().write_all(resp.as_bytes());
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn sources_search_and_resolve_with_mock_mornye() {
        let url = spawn_mock_mornye(|method, target| {
            if method == "GET" && target == "/api/v1/sources" {
                (
                    200,
                    serde_json::json!({
                        "search_providers": ["spotify", "apple-music", "ytmusic-spotiflac", "deezer"],
                        "download_sources": ["tidal", "qobuz", "deezer", "apple_music", "youtube_music"]
                    })
                    .to_string(),
                )
            } else if method == "GET" && target.starts_with("/api/v1/search") {
                (
                    200,
                    serde_json::json!({
                        "tracks": [
                            {
                                "id": "t-1",
                                "title": "Instant Crush",
                                "artists": ["Daft Punk", "Julian Casablancas"],
                                "album": "Random Access Memories",
                                "duration_ms": 337000,
                                "cover_url": "https://example.com/ram.jpg",
                                "external_url": "https://open.spotify.com/track/ic",
                                "provider": "spotify"
                            }
                        ],
                        "albums": [],
                        "playlists": []
                    })
                    .to_string(),
                )
            } else if method == "POST" && target == "/api/v1/resolve" {
                (
                    200,
                    serde_json::json!({
                        "title": "Synth Classics",
                        "kind": "playlist",
                        "source": "apple-music",
                        "cover_url": "https://example.com/cover.jpg",
                        "tracks": [
                            {
                                "id": "am-1",
                                "title": "Midnight City",
                                "artists": ["M83"],
                                "album": "Hurry Up, We're Dreaming",
                                "duration_ms": 243000,
                                "external_url": "https://music.apple.com/us/album/mc"
                            }
                        ]
                    })
                    .to_string(),
                )
            } else {
                (404, "{}".to_string())
            }
        });

        let client = MornyeClient::new(&url, Some("test-tok".into())).unwrap();

        let srcs = fetch_sources_with_client(&client).await;
        assert!(srcs.available);
        assert_eq!(srcs.search_providers.len(), 4);
        assert_eq!(srcs.search_providers[2].id, "youtube_music");

        let searched = search_with_client(
            Some(&client),
            None,
            "instant crush",
            &["spotify".into(), "apple_music".into()],
            10,
        )
        .await
        .unwrap();
        assert_eq!(searched.tracks.len(), 1);
        assert_eq!(searched.tracks[0].source, "spotify");
        assert!(!searched.tracks[0].in_library);

        let resolved = resolve_with_client(
            Some(&client),
            None,
            "https://music.apple.com/us/playlist/synth-classics/pl.123",
        )
        .await
        .unwrap();
        assert_eq!(resolved.title, "Synth Classics");
        assert_eq!(resolved.source, "apple_music");
        assert_eq!(resolved.kind, "playlist");
        assert_eq!(resolved.track_count, 1);
        assert_eq!(resolved.tracks[0].artist, "M83");
    }

    #[tokio::test]
    async fn mornye_router_requires_auth_and_validates_requests() {
        let app = router();

        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/mornye/sources")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let unauth_batch = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/mornye/acquire-batch")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_batch.status(), StatusCode::UNAUTHORIZED);
        let _ = to_bytes(unauth_batch.into_body(), 1024).await.unwrap();
    }

    fn sample_mornye_row(id: &str, item: &str, state: DownloadState) -> DownloadProgress {
        let mut row = DownloadProgress::queued(id.to_string(), "mornye".to_string(), item.to_string(), 100);
        row.state = state;
        row.backend = Some("mornye".to_string());
        row.batch_id = Some("batch-1".to_string());
        row.batch_label = Some("Test Album".to_string());
        row
    }

    #[test]
    fn active_transfer_rows_isolates_users_and_preserves_updates() {
        let alice = "mornye-test-alice-1";
        let bob = "mornye-test-bob-1";
        clear_finished_for_user(alice);
        clear_finished_for_user(bob);

        let queued = sample_mornye_row("b1:0", "Artist - Track 1", DownloadState::Queued);
        let downloading = sample_mornye_row("b1:1", "Artist - Track 2", DownloadState::InProgress);
        let imported = sample_mornye_row("b1:2", "Artist - Track 3", DownloadState::Imported);
        upsert_transfer_rows(alice, &[queued, downloading, imported]);

        let mut updated_dl = sample_mornye_row("b1:1", "Artist - Track 2", DownloadState::InProgress);
        updated_dl.percent = 55.0;
        upsert_transfer_rows(alice, &[updated_dl]);

        let alice_rows = active_transfer_rows_for_user(alice);
        assert_eq!(alice_rows.len(), 3);
        assert_eq!(alice_rows[0].id, "b1:0");
        assert_eq!(alice_rows[0].state, DownloadState::Queued);
        assert_eq!(alice_rows[1].id, "b1:1");
        assert_eq!(alice_rows[1].percent, 55.0);
        assert_eq!(alice_rows[2].id, "b1:2");
        assert_eq!(alice_rows[2].state, DownloadState::Imported);

        assert!(active_transfer_rows_for_user(bob).is_empty());

        // Clean up global store for this test user.
        for id in ["b1:0", "b1:1", "b1:2"] {
            remove_transfer_row(alice, id);
        }
    }

    #[test]
    fn clear_finished_for_user_removes_terminal_and_keeps_active_rows() {
        let user = "mornye-test-clear-1";
        let rows = vec![
            sample_mornye_row("c1:0", "Track Queued", DownloadState::Queued),
            sample_mornye_row("c1:1", "Track Downloading", DownloadState::InProgress),
            sample_mornye_row("c1:2", "Track Importing", DownloadState::Importing),
            sample_mornye_row("c1:3", "Track Imported", DownloadState::Imported),
            sample_mornye_row("c1:4", "Track Completed", DownloadState::Completed),
            sample_mornye_row("c1:5", "Track Failed", DownloadState::Failed("err".into())),
            sample_mornye_row("c1:6", "Track Cancelled", DownloadState::Cancelled),
        ];
        upsert_transfer_rows(user, &rows);

        clear_finished_for_user(user);

        let remaining = active_transfer_rows_for_user(user);
        let ids: Vec<&str> = remaining.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["c1:0", "c1:1", "c1:2"]);

        for id in ["c1:0", "c1:1", "c1:2"] {
            remove_transfer_row(user, id);
        }
    }

    #[test]
    fn cancel_track_marks_active_row_cancelled_and_rejects_terminal() {
        let user = "mornye-test-cancel-1";
        let rows = vec![
            sample_mornye_row("x1:0", "Track Running", DownloadState::InProgress),
            sample_mornye_row("x1:1", "Track Done", DownloadState::Imported),
        ];
        upsert_transfer_rows(user, &rows);

        assert!(cancel_track_for_user(user, "x1:0"));
        assert!(!cancel_track_for_user(user, "x1:1"));
        assert!(!cancel_track_for_user(user, "missing"));

        // A stale progress update must not un-cancel a cancelled track.
        upsert_transfer_rows(
            user,
            &[sample_mornye_row("x1:0", "Track Running", DownloadState::InProgress)],
        );

        let after = active_transfer_rows_for_user(user);
        assert_eq!(after[0].state, DownloadState::Cancelled);
        assert_eq!(after[1].state, DownloadState::Imported);

        for id in ["x1:0", "x1:1"] {
            remove_transfer_row(user, id);
        }
    }

    #[test]
    fn active_transfer_rows_prunes_expired_terminal_rows() {
        let mut store = MornyeTransferStore::default();
        let user = "mornye-test-ttl";
        let t0 = Instant::now();
        upsert_transfer_rows_at(
            &mut store,
            user,
            &[
                sample_mornye_row("t1:0", "Active", DownloadState::InProgress),
                sample_mornye_row("t1:1", "Old Done", DownloadState::Imported),
            ],
            t0,
        );

        let after_61m = t0 + Duration::from_secs(61 * 60);
        let kept = active_transfer_rows_at(&mut store, user, after_61m);
        let ids: Vec<&str> = kept.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["t1:0"]);
    }

    #[test]
    fn playlist_append_deduplicates_existing_and_incoming_song_ids() {
        let existing = vec!["s1".to_string(), "s2".to_string()];
        let incoming = vec![
            "s2".to_string(),
            "s3".to_string(),
            "s3".to_string(),
            "s4".to_string(),
            "s1".to_string(),
            "s4".to_string(),
        ];
        assert_eq!(
            filter_new_playlist_song_ids(&existing, &incoming),
            vec!["s3".to_string(), "s4".to_string()]
        );

        let all_present = vec!["s2".to_string(), "s1".to_string(), "s2".to_string()];
        assert!(filter_new_playlist_song_ids(&existing, &all_present).is_empty());
    }

    #[tokio::test]
    async fn finalize_batch_playlist_skips_existing_and_duplicate_tracks_via_navidrome_stub() {
        use crate::core::test_ctx;
        use crate::test_navidrome::{
            native_playlist, native_songs, playlist_body, playlist_rows, playlists_body,
            NavidromeStub, ADVENT, AWAY, HOLY, SILENT,
        };

        let navi = NavidromeStub::start();
        let ctx = test_ctx("alice");

        // Existing "Meet Mandy" playlist already contains HOLY and SILENT.
        navi.answer(
            "/rest/getPlaylists",
            &[
                &playlists_body(&[(ADVENT, "Meet Mandy", "alice", false)]),
                &playlists_body(&[(ADVENT, "Meet Mandy", "alice", false)]),
            ],
        );
        navi.answer(
            "/rest/getPlaylist",
            &[
                // 1st run: read existing tracks before append + read inside add_tracks + readback
                &playlist_body(ADVENT, "Meet Mandy", "alice", false, "", &[HOLY, SILENT]),
                &playlist_body(ADVENT, "Meet Mandy", "alice", false, "", &[HOLY, SILENT]),
                &playlist_body(
                    ADVENT,
                    "Meet Mandy",
                    "alice",
                    false,
                    "",
                    &[HOLY, SILENT, AWAY],
                ),
                // 2nd run: all 3 tracks already present -> no updatePlaylist call
                &playlist_body(
                    ADVENT,
                    "Meet Mandy",
                    "alice",
                    false,
                    "",
                    &[HOLY, SILENT, AWAY],
                ),
            ],
        );
        navi.answer(
            &format!("/api/playlist/{ADVENT}"),
            &[&native_playlist(ADVENT, "Meet Mandy", 2, false, None)],
        );
        navi.answer(
            &format!("/api/playlist/{ADVENT}/tracks"),
            &[
                &playlist_rows(&[(1, HOLY.0, HOLY.1, false), (2, SILENT.0, SILENT.1, false)]),
                &playlist_rows(&[(1, HOLY.0, HOLY.1, false), (2, SILENT.0, SILENT.1, false)]),
                &playlist_rows(&[
                    (1, HOLY.0, HOLY.1, false),
                    (2, SILENT.0, SILENT.1, false),
                    (3, AWAY.0, AWAY.1, false),
                ]),
                &playlist_rows(&[
                    (1, HOLY.0, HOLY.1, false),
                    (2, SILENT.0, SILENT.1, false),
                    (3, AWAY.0, AWAY.1, false),
                ]),
            ],
        );
        navi.answer("/api/song", &[&native_songs(&[(AWAY.0, false)])]);

        let mk_track = |title: &str| MornyeAcquireTrack {
            title: title.to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_s: None,
            external_url: None,
            isrc: None,
            in_library: false,
        };
        let batch_tracks = vec![
            mk_track(HOLY.1),
            mk_track(SILENT.1),
            mk_track(AWAY.1),
            mk_track(AWAY.1),
        ];
        let initial_matches = vec![
            (0, Some(HOLY.0.to_string())),
            (1, Some(SILENT.0.to_string())),
            (2, Some(AWAY.0.to_string())),
            (3, Some(AWAY.0.to_string())),
        ];

        // 1st finalize appends ONLY AWAY.0 (skipping HOLY.0, SILENT.0, and duplicate AWAY.0).
        finalize_batch_playlist(
            &ctx,
            Some(&navi.client()),
            "Meet Mandy",
            &batch_tracks,
            &initial_matches,
        )
        .await;

        let updates_after_first = navi.posted("/rest/updatePlaylist");
        assert_eq!(updates_after_first.len(), 1);
        assert!(updates_after_first[0].contains(&format!("songIdToAdd={}", AWAY.0)));
        assert!(!updates_after_first[0].contains(HOLY.0));
        assert!(!updates_after_first[0].contains(SILENT.0));

        // 2nd finalize sees all tracks already present and does NOT call updatePlaylist again.
        finalize_batch_playlist(
            &ctx,
            Some(&navi.client()),
            "Meet Mandy",
            &batch_tracks,
            &initial_matches,
        )
        .await;
        let updates_after_second = navi.posted("/rest/updatePlaylist");
        assert_eq!(updates_after_second.len(), 1);
    }

    #[test]
    fn library_match_handles_multi_artist_and_feat_without_confusing_versions() {
        // Multi-artist / feat. variants match when normalized title matches.
        assert!(tracks_match_for_library(
            "Mersiv, ALLEYCVT & Seeka",
            "Dawn",
            "ALLEYCVT",
            "Dawn",
        ));
        assert!(tracks_match_for_library(
            "ALLEYCVT",
            "Dawn",
            "Mersiv, ALLEYCVT & Seeka",
            "Dawn",
        ));
        assert!(tracks_match_for_library(
            "Artist A, Artist B",
            "Signal",
            "Artist A",
            "Signal",
        ));
        assert!(tracks_match_for_library(
            "Kelly Rowland feat. Lil Wayne",
            "Motivation",
            "Kelly Rowland",
            "Motivation",
        ));
        assert!(tracks_match_for_library(
            "Kelly Rowland",
            "Motivation (feat. Lil Wayne)",
            "Kelly Rowland ft. Lil Wayne",
            "Motivation",
        ));
        assert!(tracks_match_for_library(
            "Artist A",
            "Crave You (Dubstep Remix) [Explicit]",
            "Artist A feat. Guest",
            "Crave You (Dubstep Remix)",
        ));

        // Remix / Edit / Live qualifiers must NOT be confused.
        assert!(!tracks_match_for_library(
            "Flight Facilities",
            "Crave You (Dubstep Remix)",
            "Flight Facilities",
            "Crave You (Radio Edit)",
        ));
        assert!(!tracks_match_for_library(
            "Flight Facilities",
            "Crave You (Radio Edit)",
            "Flight Facilities",
            "Crave You",
        ));
        assert!(!tracks_match_for_library(
            "Flight Facilities",
            "Crave You (Live at Sydney)",
            "Flight Facilities",
            "Crave You",
        ));
        assert!(!tracks_match_for_library(
            "Mersiv",
            "Dawn",
            "ALLEYCVT",
            "Dawn",
        ));
    }

    #[tokio::test]
    async fn check_track_in_library_matches_multi_artist_collab_and_rejects_different_mixes() {
        use crate::test_navidrome::{native_song, NavidromeStub};

        let navi = NavidromeStub::start();
        let alleycvt_dawn = native_song("song-dawn", "ALLEYCVT", "Dawn", 212.0, None);
        let radio_edit = native_song(
            "song-crave-edit",
            "Flight Facilities",
            "Crave You (Radio Edit)",
            195.0,
            None,
        );

        // Full multi-artist query misses in Navidrome, fallback per-artist query finds ALLEYCVT - Dawn.
        navi.answer_when("/api/song", "title=ALLEYCVT+Dawn", 200, &format!("[{alleycvt_dawn}]"));
        navi.answer_when(
            "/api/song",
            "Crave+You",
            200,
            &format!("[{radio_edit}]"),
        );
        navi.answer("/api/song", &["[]"]);

        let client = navi.client();
        let (in_lib, sid) = check_track_in_library(
            Some(&client),
            "Mersiv, ALLEYCVT & Seeka",
            "Dawn",
            None,
            Some(212),
        )
        .await;
        assert!(in_lib);
        assert_eq!(sid.as_deref(), Some("song-dawn"));

        let (mix_in_lib, mix_sid) = check_track_in_library(
            Some(&client),
            "Flight Facilities",
            "Crave You (Dubstep Remix)",
            None,
            Some(240),
        )
        .await;
        assert!(!mix_in_lib);
        assert_eq!(mix_sid, None);
    }
}
