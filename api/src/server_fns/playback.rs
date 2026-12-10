//! Authenticated REST endpoints for negative playback feedback with live queue refinement,
//! server-side cross-device playback session state, and play history sync.

#[cfg(feature = "server")]
use std::collections::{HashMap, HashSet};

#[cfg(feature = "server")]
use axum::{
    extract::Query,
    http::{header::CACHE_CONTROL, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
#[cfg(feature = "server")]
use rand::seq::SliceRandom;
#[cfg(feature = "server")]
use serde::Deserialize;
#[cfg(feature = "server")]
use shared::client::{
    ContinueQueueRequest, ContinueQueueResponse, FeedbackSignal, GetPlayHistoryResponse,
    GetPlaybackSessionResponse, PlayHistoryEntry, PlaybackFeedbackRequest,
    PlaybackFeedbackResponse, PlaybackQueueTrack, PlaybackSessionPayload,
    PutPlaybackSessionRequest, PutPlaybackSessionResponse, RecordPlayHistoryRequest,
    RecordPlayHistoryResponse,
};
#[cfg(feature = "server")]
use shared::recommendation::CandidateSet;
#[cfg(feature = "server")]
use soulbeet::navidrome::models::SubsonicSong;
#[cfg(feature = "server")]
use sqlx::SqlitePool;
#[cfg(feature = "server")]
use tracing::warn;

#[cfg(feature = "server")]
use crate::auth::UserCtx;
#[cfg(feature = "server")]
use crate::core::contextual::{
    fetch_library_snapshot_cached, is_staged_discovery_path, normalized_rating,
};
#[cfg(feature = "server")]
use crate::core::index::{NavidromeOf, ServerNavidrome};
#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use crate::models::contextual::DiscoveryRejectionRow;
#[cfg(feature = "server")]
use crate::models::playback::{
    normalize_artist_key, split_genre_keys, NegativeFeedbackPenalties, PlayHistoryRow,
    PlaybackFeedbackRow, PlaybackSessionRow,
};
#[cfg(feature = "server")]
use crate::server_fns::AuthSession;

#[cfg(feature = "server")]
const MAX_SESSION_QUEUE_LEN: usize = 2000;
#[cfg(feature = "server")]
const DEFAULT_HISTORY_LIMIT: usize = 50;

#[cfg(feature = "server")]
#[derive(Debug, Deserialize)]
pub struct PlayHistoryQuery {
    pub limit: Option<usize>,
}

#[cfg(feature = "server")]
fn now_unix_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(feature = "server")]
fn json_no_store<T: serde::Serialize>(status: StatusCode, body: &T) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[cfg(feature = "server")]
fn api_error(status: StatusCode, message: impl Into<String>) -> Response {
    json_no_store(
        status,
        &serde_json::json!({ "error": message.into() }),
    )
}

#[cfg(feature = "server")]
pub fn playback_router() -> Router {
    Router::new()
        .route("/api/playback/feedback", post(post_playback_feedback))
        .route(
            "/api/playback/session",
            get(get_playback_session).put(put_playback_session),
        )
        .route(
            "/api/playback/history",
            get(get_play_history).post(post_play_history),
        )
        .route("/api/radio/continue", post(post_continue_queue))
}

#[cfg(feature = "server")]
fn subsonic_to_queue_track(song: &SubsonicSong) -> PlaybackQueueTrack {
    PlaybackQueueTrack {
        id: song.id.clone(),
        title: song.title.clone(),
        artist: song.artist.clone().unwrap_or_default(),
        album: song.album.clone().unwrap_or_default(),
        album_id: song.album_id.clone(),
        cover_art: song.album_id.clone().or_else(|| Some(song.id.clone())),
        duration: song.duration.unwrap_or(0),
        genre: song.genre.clone(),
        rating: normalized_rating(song.user_rating),
        starred: song.starred.is_some(),
    }
}

#[cfg(feature = "server")]
pub(crate) async fn process_playback_feedback_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: &PlaybackFeedbackRequest,
) -> Result<PlaybackFeedbackResponse, (StatusCode, String)> {
    let artist = req.artist.trim();
    let track = req.track.trim();
    if artist.is_empty() || track.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "artist and track must not be empty".to_string(),
        ));
    }

    if req.signal == FeedbackSignal::Drop {
        PlaybackFeedbackRow::record_drop_deduped_in(
            db,
            &ctx.user_id,
            req.song_id.as_deref(),
            artist,
            track,
            req.genre.as_deref(),
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

        if let Err(e) = DiscoveryRejectionRow::record_in(
            db,
            &ctx.user_id,
            artist,
            track,
            None,
            "dropped",
        )
        .await
        {
            warn!("Failed to record discovery rejection on feedback drop: {e}");
        }
    } else {
        PlaybackFeedbackRow::record_in(
            db,
            &ctx.user_id,
            req.song_id.as_deref(),
            artist,
            track,
            req.genre.as_deref(),
            req.signal,
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }

    let Some(remaining_ids) = req.remaining_queue_ids.as_ref().filter(|v| !v.is_empty()) else {
        return Ok(PlaybackFeedbackResponse {
            ok: true,
            remove_song_ids: Vec::new(),
            replacement_tracks: Vec::new(),
        });
    };

    let Ok(navi) = navidrome.navidrome_of(&ctx.id()).await else {
        return Ok(PlaybackFeedbackResponse {
            ok: true,
            remove_song_ids: Vec::new(),
            replacement_tracks: Vec::new(),
        });
    };

    let all_songs = match fetch_library_snapshot_cached(&ctx.user_id, &navi).await {
        Ok(songs) => songs,
        Err(e) => {
            warn!(
                "Could not fetch Navidrome library during playback feedback for {}: {}",
                ctx.user_id, e
            );
            return Ok(PlaybackFeedbackResponse {
                ok: true,
                remove_song_ids: Vec::new(),
                replacement_tracks: Vec::new(),
            });
        }
    };

    let penalties = NegativeFeedbackPenalties::load_in(db, &ctx.user_id)
        .await
        .unwrap_or_default();
    let rejected_keys = DiscoveryRejectionRow::keys_for_user_in(db, &ctx.user_id)
        .await
        .unwrap_or_default();

    let song_by_id: HashMap<&str, &SubsonicSong> =
        all_songs.iter().map(|s| (s.id.as_str(), s)).collect();

    let mut remove_song_ids: Vec<String> = Vec::new();
    let mut seen_remove: HashSet<String> = HashSet::new();
    let mut preferred_genres: HashSet<String> = HashSet::new();
    let mut queued_ids: HashSet<String> = HashSet::new();
    if let Some(sid) = req.song_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        queued_ids.insert(sid.to_string());
    }

    for id in remaining_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        queued_ids.insert(trimmed.to_string());
        if let Some(song) = song_by_id.get(trimmed).copied() {
            let song_artist = song.artist.as_deref().unwrap_or("");
            let song_key = CandidateSet::key(song_artist, &song.title);
            let should_remove = rejected_keys.contains(&song_key)
                || matches!(normalized_rating(song.user_rating), Some(1..=2))
                || penalties.is_artist_heavily_penalized(song_artist)
                || penalties.is_genre_heavily_penalized_tags(song.all_genres());

            if should_remove {
                if seen_remove.insert(trimmed.to_string()) {
                    remove_song_ids.push(trimmed.to_string());
                }
            } else {
                for g in song.all_genres() {
                    for norm in split_genre_keys(g) {
                        preferred_genres.insert(norm);
                    }
                }
            }
        } else if req.signal == FeedbackSignal::Drop
            && req.song_id.as_deref().map(str::trim) == Some(trimmed)
            && seen_remove.insert(trimmed.to_string())
        {
            remove_song_ids.push(trimmed.to_string());
        }
    }

    if remove_song_ids.is_empty() {
        return Ok(PlaybackFeedbackResponse {
            ok: true,
            remove_song_ids,
            replacement_tracks: Vec::new(),
        });
    }

    if let Some(ref g) = req.genre {
        for norm in split_genre_keys(g) {
            if penalties.genre_weights.get(&norm).copied().unwrap_or(0.0)
                < crate::models::playback::GENRE_QUEUE_PRUNE_THRESHOLD
            {
                preferred_genres.insert(norm);
            }
        }
    }

    let trigger_artist_key = normalize_artist_key(artist);
    let wanted = remove_song_ids.len();

    let mut candidates: Vec<&SubsonicSong> = all_songs
        .iter()
        .filter(|song| {
            if song.path.as_deref().is_some_and(is_staged_discovery_path) {
                return false;
            }
            if matches!(normalized_rating(song.user_rating), Some(1..=2)) {
                return false;
            }
            if queued_ids.contains(&song.id) {
                return false;
            }
            let song_artist = song.artist.as_deref().unwrap_or("");
            if normalize_artist_key(song_artist) == trigger_artist_key {
                return false;
            }
            if penalties.is_artist_heavily_penalized(song_artist)
                || penalties.is_genre_heavily_penalized_tags(song.all_genres())
            {
                return false;
            }
            let key = CandidateSet::key(song_artist, &song.title);
            !rejected_keys.contains(&key)
        })
        .collect();

    candidates.shuffle(&mut rand::rng());
    candidates.sort_by_key(|song| {
        let song_artist = song.artist.as_deref().unwrap_or("");
        let p_tier = penalties.penalty_tier_tags(song_artist, song.all_genres());
        let genre_match = if preferred_genres.is_empty() {
            false
        } else {
            song.all_genres()
                .flat_map(split_genre_keys)
                .any(|g| preferred_genres.contains(&g))
        };
        (p_tier, !genre_match)
    });

    let mut replacement_tracks: Vec<PlaybackQueueTrack> = Vec::with_capacity(wanted);
    let mut used_artists: HashSet<String> = HashSet::new();
    for song in &candidates {
        if replacement_tracks.len() >= wanted {
            break;
        }
        let a_key = normalize_artist_key(song.artist.as_deref().unwrap_or(""));
        if !a_key.is_empty() && !used_artists.insert(a_key) {
            continue;
        }
        replacement_tracks.push(subsonic_to_queue_track(song));
    }

    // If artist diversity left slots unfilled, top up from remaining valid candidates.
    if replacement_tracks.len() < wanted {
        let chosen_ids: HashSet<String> =
            replacement_tracks.iter().map(|t| t.id.clone()).collect();
        for song in candidates {
            if replacement_tracks.len() >= wanted {
                break;
            }
            if !chosen_ids.contains(&song.id) {
                replacement_tracks.push(subsonic_to_queue_track(song));
            }
        }
    }

    Ok(PlaybackFeedbackResponse {
        ok: true,
        remove_song_ids,
        replacement_tracks,
    })
}

#[cfg(feature = "server")]
async fn post_playback_feedback(
    auth: AuthSession,
    Json(req): Json<PlaybackFeedbackRequest>,
) -> Response {
    match process_playback_feedback_in(&DB, &ServerNavidrome, &auth.0, &req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(feature = "server")]
async fn find_removed_discovery_ids_in(
    db: &SqlitePool,
    user_id: &str,
    queue: &[PlaybackQueueTrack],
) -> Result<HashSet<String>, String> {
    let mut seen = HashSet::new();
    let unique_ids: Vec<&str> = queue
        .iter()
        .map(|t| t.id.trim())
        .filter(|id| !id.is_empty() && seen.insert(*id))
        .collect();
    if unique_ids.is_empty() {
        return Ok(HashSet::new());
    }

    let ids_json = serde_json::to_string(&unique_ids).map_err(|e| e.to_string())?;
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT matched_id FROM ( \
            SELECT t.song_id AS matched_id \
            FROM discovery_tracks t \
            JOIN folders f ON f.id = t.folder_id \
            WHERE f.user_id = ? \
              AND t.status = 'Removed' \
              AND t.song_id IS NOT NULL \
              AND t.song_id IN (SELECT value FROM json_each(?)) \
              AND NOT EXISTS ( \
                  SELECT 1 FROM discovery_tracks d2 \
                  JOIN folders f2 ON f2.id = d2.folder_id \
                  WHERE f2.user_id = f.user_id \
                    AND d2.song_id = t.song_id \
                    AND d2.status IN ('Pending', 'Promoted') \
              ) \
            UNION ALL \
            SELECT t.id AS matched_id \
            FROM discovery_tracks t \
            JOIN folders f ON f.id = t.folder_id \
            WHERE f.user_id = ? \
              AND t.status = 'Removed' \
              AND t.id IN (SELECT value FROM json_each(?)) \
        )",
    )
    .bind(user_id)
    .bind(&ids_json)
    .bind(user_id)
    .bind(&ids_json)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(rows.into_iter().collect())
}

#[cfg(feature = "server")]
pub(crate) async fn get_playback_session_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<GetPlaybackSessionResponse, (StatusCode, String)> {
    let session = PlaybackSessionRow::get_in(db, user_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let session = match session {
        Some(session) if !session.queue.is_empty() => {
            let dead_ids = find_removed_discovery_ids_in(db, user_id, &session.queue)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
            if dead_ids.is_empty() {
                Some(session)
            } else {
                PlaybackSessionRow::remove_song_ids_in(db, user_id, &dead_ids)
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
            }
        }
        other => other,
    };
    Ok(GetPlaybackSessionResponse { session })
}

#[cfg(feature = "server")]
async fn get_playback_session(auth: AuthSession) -> Response {
    match get_playback_session_in(&DB, &auth.0.user_id).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(feature = "server")]
pub(crate) async fn put_playback_session_in(
    db: &SqlitePool,
    user_id: &str,
    req: PutPlaybackSessionRequest,
) -> Result<PutPlaybackSessionResponse, (StatusCode, String)> {
    if req.queue.len() > MAX_SESSION_QUEUE_LEN {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("queue exceeds maximum length of {MAX_SESSION_QUEUE_LEN}"),
        ));
    }
    let payload = PlaybackSessionPayload {
        queue: req.queue,
        current_index: req.current_index,
        position_ms: req.position_ms,
        is_playing: req.is_playing,
        source_label: req
            .source_label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        device_name: req
            .device_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        updated_at: req.updated_at.unwrap_or_else(now_unix_ms),
    };
    let (ignored, session) = PlaybackSessionRow::upsert_in(db, user_id, &payload, req.force)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(PutPlaybackSessionResponse {
        ok: true,
        ignored,
        session,
    })
}

#[cfg(feature = "server")]
async fn put_playback_session(
    auth: AuthSession,
    Json(req): Json<PutPlaybackSessionRequest>,
) -> Response {
    match put_playback_session_in(&DB, &auth.0.user_id, req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(feature = "server")]
pub(crate) async fn get_play_history_in(
    db: &SqlitePool,
    user_id: &str,
    limit: Option<usize>,
) -> Result<GetPlayHistoryResponse, (StatusCode, String)> {
    let entries: Vec<PlayHistoryEntry> =
        PlayHistoryRow::list_in(db, user_id, limit.unwrap_or(DEFAULT_HISTORY_LIMIT))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(GetPlayHistoryResponse { entries })
}

#[cfg(feature = "server")]
async fn get_play_history(auth: AuthSession, Query(query): Query<PlayHistoryQuery>) -> Response {
    match get_play_history_in(&DB, &auth.0.user_id, query.limit).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(feature = "server")]
pub(crate) async fn post_play_history_in(
    db: &SqlitePool,
    user_id: &str,
    req: &RecordPlayHistoryRequest,
) -> Result<RecordPlayHistoryResponse, (StatusCode, String)> {
    if req.song_id.trim().is_empty() || req.title.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "song_id and title must not be empty".to_string(),
        ));
    }
    let played_at = req.played_at.unwrap_or_else(now_unix_ms);
    let entry = PlayHistoryRow::append_and_prune_in(db, user_id, req, played_at)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(RecordPlayHistoryResponse { ok: true, entry })
}

#[cfg(feature = "server")]
async fn post_play_history(
    auth: AuthSession,
    Json(req): Json<RecordPlayHistoryRequest>,
) -> Response {
    match post_play_history_in(&DB, &auth.0.user_id, &req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(feature = "server")]
const CONTINUE_QUEUE_DEFAULT_LIMIT: usize = 12;
#[cfg(feature = "server")]
const CONTINUE_QUEUE_TAIL_WINDOW: usize = 10;
#[cfg(feature = "server")]
const CONTINUE_QUEUE_MAX_PER_ARTIST: usize = 2;

#[cfg(feature = "server")]
fn split_genre_entries(raw: &str) -> Vec<(String, String)> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|label| {
            let mut keys = split_genre_keys(label);
            keys.pop().map(|k| (k, label.to_string()))
        })
        .collect()
}

#[cfg(feature = "server")]
fn build_continue_seed_summary(
    genre_weights: &HashMap<String, (usize, String)>,
    artist_weights: &HashMap<String, (usize, String)>,
    target_year: Option<u32>,
) -> String {
    let mut genres: Vec<(usize, &str)> = genre_weights
        .values()
        .map(|(cnt, label)| (*cnt, label.as_str()))
        .collect();
    genres.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let top_genres: Vec<&str> = genres.into_iter().take(2).map(|(_, l)| l).collect();

    let mut artists: Vec<(usize, &str)> = artist_weights
        .values()
        .map(|(cnt, name)| (*cnt, name.as_str()))
        .collect();
    artists.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let top_artists: Vec<&str> = artists.into_iter().take(2).map(|(_, n)| n).collect();

    let mut parts: Vec<String> = Vec::new();
    if !top_genres.is_empty() {
        parts.push(top_genres.join(", "));
    }
    if !top_artists.is_empty() {
        parts.push(top_artists.join(", "));
    }
    if let Some(yr) = target_year {
        parts.push(format!("{}s", (yr / 10) * 10));
    }

    if parts.is_empty() {
        "Library favorites & unplayed picks".to_string()
    } else {
        format!("Based on {}", parts.join(" · "))
    }
}

#[cfg(feature = "server")]
pub(crate) async fn continue_queue_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: &ContinueQueueRequest,
) -> Result<ContinueQueueResponse, (StatusCode, String)> {
    let recent_ids: Vec<String> = req
        .recent_song_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if recent_ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "recent_song_ids must not be empty".to_string(),
        ));
    }

    let limit = req
        .limit
        .unwrap_or(CONTINUE_QUEUE_DEFAULT_LIMIT)
        .clamp(1, 30);

    let navi = navidrome.navidrome_of(&ctx.id()).await.map_err(|e| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("Navidrome unavailable: {e}"),
        )
    })?;

    let all_songs = fetch_library_snapshot_cached(&ctx.user_id, &navi)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                format!("Failed to fetch Navidrome library: {e}"),
            )
        })?;

    let song_by_id: HashMap<&str, &SubsonicSong> =
        all_songs.iter().map(|s| (s.id.as_str(), s)).collect();

    let mut excluded_ids: HashSet<String> = recent_ids.iter().cloned().collect();
    if let Some(ref extra) = req.exclude_song_ids {
        for id in extra {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                excluded_ids.insert(trimmed.to_string());
            }
        }
    }

    let tail_start = recent_ids.len().saturating_sub(CONTINUE_QUEUE_TAIL_WINDOW);
    let mut seed_songs: Vec<SubsonicSong> = Vec::new();
    for id in &recent_ids[tail_start..] {
        if let Some(song) = song_by_id.get(id.as_str()).copied() {
            seed_songs.push(song.clone());
        } else if let Ok(Some(song)) = navi.get_song(id).await {
            seed_songs.push(song);
        }
    }

    let mut excluded_keys: HashSet<String> = HashSet::new();
    for id in &excluded_ids {
        if let Some(song) = song_by_id.get(id.as_str()).copied() {
            excluded_keys.insert(CandidateSet::key(
                song.artist.as_deref().unwrap_or(""),
                &song.title,
            ));
        }
    }
    for song in &seed_songs {
        excluded_keys.insert(CandidateSet::key(
            song.artist.as_deref().unwrap_or(""),
            &song.title,
        ));
    }

    let mut artist_weights: HashMap<String, (usize, String)> = HashMap::new();
    let mut genre_weights: HashMap<String, (usize, String)> = HashMap::new();
    let mut seed_years: Vec<u32> = Vec::new();

    for song in &seed_songs {
        if let Some(raw_artist) = song.artist.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            let a_key = normalize_artist_key(raw_artist);
            if !a_key.is_empty() {
                let entry = artist_weights
                    .entry(a_key)
                    .or_insert_with(|| (0, raw_artist.to_string()));
                entry.0 += 1;
            }
        }
        for raw_genre in song.all_genres() {
            for (g_key, g_label) in split_genre_entries(raw_genre) {
                let entry = genre_weights.entry(g_key).or_insert((0, g_label));
                entry.0 += 1;
            }
        }
        if let Some(yr) = song.year.filter(|&y| (1900..=2100).contains(&y)) {
            seed_years.push(yr);
        }
    }

    let target_year = if seed_years.is_empty() {
        None
    } else {
        seed_years.sort_unstable();
        Some(seed_years[seed_years.len() / 2])
    };

    let penalties = NegativeFeedbackPenalties::load_in(db, &ctx.user_id)
        .await
        .unwrap_or_default();
    let rejected_keys = DiscoveryRejectionRow::keys_for_user_in(db, &ctx.user_id)
        .await
        .unwrap_or_default();

    let max_genre_w = genre_weights
        .values()
        .map(|(c, _)| *c)
        .max()
        .unwrap_or(1)
        .max(1) as f64;

    let mut rng = rand::rng();
    let mut scored: Vec<(f64, &SubsonicSong)> = Vec::new();
    for song in all_songs.iter() {
        if excluded_ids.contains(&song.id) {
            continue;
        }
        if song.path.as_deref().is_some_and(is_staged_discovery_path) {
            continue;
        }
        if matches!(normalized_rating(song.user_rating), Some(1..=2)) {
            continue;
        }
        let artist_name = song.artist.as_deref().unwrap_or("");
        if penalties.is_artist_suppressed(artist_name) {
            continue;
        }
        let key = CandidateSet::key(artist_name, &song.title);
        if excluded_keys.contains(&key) || rejected_keys.contains(&key) {
            continue;
        }

        let mut genre_score = 0.0_f64;
        let mut matched_genre_keys: HashSet<String> = HashSet::new();
        for raw_g in song.all_genres() {
            for g_key in split_genre_keys(raw_g) {
                if matched_genre_keys.insert(g_key.clone()) {
                    if let Some(&(cnt, _)) = genre_weights.get(&g_key) {
                        genre_score += 3.0 * (cnt as f64 / max_genre_w);
                    }
                }
            }
        }

        let a_key = normalize_artist_key(artist_name);
        let artist_score = if !a_key.is_empty() && artist_weights.contains_key(&a_key) {
            1.8
        } else {
            0.0
        };

        let era_score = match (target_year, song.year) {
            (Some(ty), Some(sy)) if (1900..=2100).contains(&sy) => {
                let diff = (sy as i32 - ty as i32).abs();
                if diff <= 3 {
                    1.2
                } else if diff <= 8 {
                    0.7
                } else if diff <= 15 {
                    0.2
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };

        let vibe_quality = if song.starred.is_some() { 0.8 } else { 0.0 }
            + match normalized_rating(song.user_rating) {
                Some(5) => 0.9,
                Some(4) => 0.5,
                Some(3) => 0.1,
                _ => 0.0,
            }
            + if song.play_count.unwrap_or(0) == 0 {
                0.35
            } else {
                0.0
            };

        let jitter: f64 = rand::Rng::random_range(&mut rng, 0.0..0.35);
        let total = (genre_score + artist_score + era_score + vibe_quality + jitter)
            * penalties.score_multiplier_tags(artist_name, song.all_genres());
        scored.push((total, song));
    }

    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut tracks: Vec<PlaybackQueueTrack> = Vec::with_capacity(limit);
    let mut chosen_ids: HashSet<String> = HashSet::new();
    let mut chosen_keys: HashSet<String> = HashSet::new();
    let mut artist_counts: HashMap<String, usize> = HashMap::new();

    for &(_, song) in &scored {
        if tracks.len() >= limit {
            break;
        }
        let artist_name = song.artist.as_deref().unwrap_or("");
        let a_key = normalize_artist_key(artist_name);
        if !a_key.is_empty()
            && artist_counts.get(&a_key).copied().unwrap_or(0) >= CONTINUE_QUEUE_MAX_PER_ARTIST
        {
            continue;
        }
        let t_key = CandidateSet::key(artist_name, &song.title);
        if !chosen_keys.insert(t_key) {
            continue;
        }
        if !a_key.is_empty() {
            *artist_counts.entry(a_key).or_insert(0) += 1;
        }
        chosen_ids.insert(song.id.clone());
        tracks.push(subsonic_to_queue_track(song));
    }

    // Small-library fallback: relax per-artist diversity cap if slots remain unfilled.
    if tracks.len() < limit {
        for &(_, song) in &scored {
            if tracks.len() >= limit {
                break;
            }
            if chosen_ids.contains(&song.id) {
                continue;
            }
            let artist_name = song.artist.as_deref().unwrap_or("");
            let t_key = CandidateSet::key(artist_name, &song.title);
            if !chosen_keys.insert(t_key) {
                continue;
            }
            chosen_ids.insert(song.id.clone());
            tracks.push(subsonic_to_queue_track(song));
        }
    }

    let seed_summary = build_continue_seed_summary(&genre_weights, &artist_weights, target_year);

    Ok(ContinueQueueResponse {
        ok: true,
        tracks,
        seed_summary,
    })
}

#[cfg(feature = "server")]
async fn post_continue_queue(
    auth: AuthSession,
    Json(req): Json<ContinueQueueRequest>,
) -> Response {
    match continue_queue_in(&DB, &ServerNavidrome, &auth.0, &req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err((status, msg)) => api_error(status, msg),
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    use crate::auth::UserId;
    use crate::core::{folder_of, test_ctx};
    use crate::db::test_db;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{subsonic_ok, NavidromeStub};

    struct StubNavidrome(std::sync::Arc<soulbeet::NavidromeClient>);

    #[async_trait]
    impl NavidromeOf for StubNavidrome {
        async fn navidrome_of(
            &self,
            _user: &UserId,
        ) -> Result<std::sync::Arc<soulbeet::NavidromeClient>, NavidromeLookupError> {
            Ok(self.0.clone())
        }
    }

    #[tokio::test]
    async fn feedback_prunes_queued_tracks_and_returns_fresh_replacements() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        let stub = NavidromeStub::start();
        let library_body = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"s-drop-1","title":"Bad Song 1","artist":"Skip Artist","album":"LP","genre":"Electronic","duration":180},
                {"id":"s-drop-2","title":"Bad Song 2","artist":"Skip Artist","album":"LP","genre":"Electronic","duration":190},
                {"id":"s-keep-1","title":"Keep Me","artist":"Good Artist","album":"LP","genre":"Electronic","duration":200,"userRating":5},
                {"id":"s-low-1","title":"Rated Low","artist":"Other Bad","album":"LP","genre":"Electronic","duration":210,"userRating":1},
                {"id":"s-rep-1","title":"Fresh Replacement 1","artist":"Fresh Act A","album":"LP","genre":"Electronic","duration":220,"userRating":4},
                {"id":"s-rep-2","title":"Fresh Replacement 2","artist":"Fresh Act B","album":"LP","genre":"Electronic","duration":230,"userRating":5},
                {"id":"s-disc","title":"Staged Track","artist":"Stage Act","album":"LP","genre":"Electronic","duration":240,"path":"alice/Discovery/Balanced/01.flac"}
            ]}"#,
        );
        stub.answer("/rest/search3", &[&library_body]);

        let resp = process_playback_feedback_in(
            &db,
            &StubNavidrome(stub.client()),
            &alice,
            &PlaybackFeedbackRequest {
                song_id: Some("s-drop-1".into()),
                artist: "Skip Artist".into(),
                track: "Bad Song 1".into(),
                genre: Some("Electronic".into()),
                signal: FeedbackSignal::Drop,
                remaining_queue_ids: Some(vec![
                    "s-drop-2".into(),
                    "s-keep-1".into(),
                    "s-low-1".into(),
                ]),
            },
        )
        .await
        .unwrap();

        assert!(resp.ok);
        // Both s-drop-2 (same dropped artist) and s-low-1 (1-star) are pruned.
        assert_eq!(resp.remove_song_ids, vec!["s-drop-2", "s-low-1"]);
        // Up to 2 fresh owned replacements returned, excluding already-queued, dropped, 1-star, and staged Discovery.
        assert_eq!(resp.replacement_tracks.len(), 2);
        let rep_ids: HashSet<&str> = resp
            .replacement_tracks
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert!(rep_ids.contains("s-rep-1"));
        assert!(rep_ids.contains("s-rep-2"));
        assert!(!rep_ids.contains("s-disc"));
        assert!(!rep_ids.contains("s-keep-1"));

        // Rejection and feedback persisted.
        let rej_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM discovery_rejections WHERE user_id = 'alice'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(rej_count, 1);
    }

    #[tokio::test]
    async fn session_upsert_ignores_stale_writes_unless_forced() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;

        assert!(get_playback_session_in(&db, "alice")
            .await
            .unwrap()
            .session
            .is_none());

        let track = |id: &str| PlaybackQueueTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            album: "Album".into(),
            album_id: Some("al-1".into()),
            cover_art: Some("al-1".into()),
            duration: 210,
            genre: Some("Rock".into()),
            rating: None,
            starred: false,
        };

        let first = put_playback_session_in(
            &db,
            "alice",
            PutPlaybackSessionRequest {
                queue: vec![track("s1"), track("s2")],
                current_index: 1,
                position_ms: 42_000,
                is_playing: true,
                source_label: Some("Drive Mix".into()),
                device_name: Some("Pixel".into()),
                updated_at: Some(2000),
                force: false,
            },
        )
        .await
        .unwrap();
        assert!(!first.ignored);
        assert_eq!(first.session.current_index, 1);
        assert_eq!(first.session.updated_at, 2000);

        // Older timestamp without force is ignored.
        let stale = put_playback_session_in(
            &db,
            "alice",
            PutPlaybackSessionRequest {
                queue: vec![track("s9")],
                current_index: 0,
                position_ms: 1000,
                is_playing: false,
                source_label: None,
                device_name: Some("Old Tab".into()),
                updated_at: Some(1500),
                force: false,
            },
        )
        .await
        .unwrap();
        assert!(stale.ignored);
        assert_eq!(stale.session.updated_at, 2000);
        assert_eq!(stale.session.queue[0].id, "s1");

        // Older timestamp WITH force=true overwrites.
        let forced = put_playback_session_in(
            &db,
            "alice",
            PutPlaybackSessionRequest {
                queue: vec![track("s9")],
                current_index: 0,
                position_ms: 5000,
                is_playing: false,
                source_label: Some("Forced".into()),
                device_name: Some("Desktop".into()),
                updated_at: Some(1500),
                force: true,
            },
        )
        .await
        .unwrap();
        assert!(!forced.ignored);
        assert_eq!(forced.session.updated_at, 1500);
        assert_eq!(forced.session.queue[0].id, "s9");
    }

    #[tokio::test]
    async fn get_playback_session_auto_scrubs_removed_discovery_tracks() {
        let db = test_db::migrated().await;
        let alice_folder = folder_of(&db, "alice").await;
        let bob_folder = folder_of(&db, "bob").await;

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, status) \
             VALUES \
                ('dt-dead', 'dead-song', 'Dead Cut', 'Artist A', 'Album', '/tmp/dead.flac', ?, 'Removed'), \
                ('dt-live', 'live-song', 'Live Cut', 'Artist B', 'Album', '/tmp/live.flac', ?, 'Pending'), \
                ('dt-bob', 'bob-dead', 'Bob Dead', 'Artist C', 'Album', '/tmp/bob.flac', ?, 'Removed')",
        )
        .bind(&alice_folder)
        .bind(&alice_folder)
        .bind(&bob_folder)
        .execute(&db)
        .await
        .unwrap();

        let track = |id: &str| PlaybackQueueTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            album: "Album".into(),
            album_id: Some("al-1".into()),
            cover_art: Some("al-1".into()),
            duration: 210,
            genre: Some("Rock".into()),
            rating: None,
            starred: false,
        };

        put_playback_session_in(
            &db,
            "alice",
            PutPlaybackSessionRequest {
                queue: vec![
                    track("dead-song"),
                    track("live-song"),
                    track("bob-dead"),
                    track("lib-song"),
                ],
                current_index: 2,
                position_ms: 15_000,
                is_playing: true,
                source_label: Some("Discovery Mix".into()),
                device_name: Some("Phone".into()),
                updated_at: Some(5000),
                force: true,
            },
        )
        .await
        .unwrap();

        let resp = get_playback_session_in(&db, "alice").await.unwrap();
        let cleaned = resp.session.expect("session should still exist");
        let ids: Vec<&str> = cleaned.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["live-song", "bob-dead", "lib-song"]);
        assert_eq!(cleaned.current_index, 1);
        assert!(cleaned.updated_at > 5000);

        // Verify the scrubbed queue was persisted back to SQLite.
        let persisted = PlaybackSessionRow::get_in(&db, "alice")
            .await
            .unwrap()
            .unwrap();
        let persisted_ids: Vec<&str> = persisted.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(persisted_ids, vec!["live-song", "bob-dead", "lib-song"]);
        assert_eq!(persisted.current_index, 1);
        assert_eq!(persisted.updated_at, cleaned.updated_at);
    }

    #[tokio::test]
    async fn play_history_dedupes_consecutive_within_60s_and_prunes_beyond_200() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;

        let base_ms = 1_700_000_000_000i64;
        // Two consecutive plays of s1 within 30s -> deduped on GET.
        post_play_history_in(
            &db,
            "alice",
            &RecordPlayHistoryRequest {
                song_id: "s1".into(),
                title: "Song 1".into(),
                artist: "Artist 1".into(),
                album: "Album".into(),
                album_id: None,
                cover_art: None,
                duration: 180,
                played_at: Some(base_ms),
            },
        )
        .await
        .unwrap();
        post_play_history_in(
            &db,
            "alice",
            &RecordPlayHistoryRequest {
                song_id: "s1".into(),
                title: "Song 1".into(),
                artist: "Artist 1".into(),
                album: "Album".into(),
                album_id: None,
                cover_art: None,
                duration: 180,
                played_at: Some(base_ms + 30_000),
            },
        )
        .await
        .unwrap();
        // Same song played 90s later -> kept as separate entry.
        post_play_history_in(
            &db,
            "alice",
            &RecordPlayHistoryRequest {
                song_id: "s1".into(),
                title: "Song 1".into(),
                artist: "Artist 1".into(),
                album: "Album".into(),
                album_id: None,
                cover_art: None,
                duration: 180,
                played_at: Some(base_ms + 120_000),
            },
        )
        .await
        .unwrap();

        let listed = get_play_history_in(&db, "alice", Some(50)).await.unwrap();
        assert_eq!(listed.entries.len(), 2);

        // Insert 205 more entries and verify DB table prunes to 200 rows.
        for i in 0..205 {
            post_play_history_in(
                &db,
                "alice",
                &RecordPlayHistoryRequest {
                    song_id: format!("bulk-{i}"),
                    title: format!("Title {i}"),
                    artist: "Bulk Artist".into(),
                    album: String::new(),
                    album_id: None,
                    cover_art: None,
                    duration: 150,
                    played_at: Some(base_ms + 200_000 + i * 1000),
                },
            )
            .await
            .unwrap();
        }
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM user_play_history WHERE user_id = 'alice'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(count, 200);
    }

    #[tokio::test]
    async fn playback_router_rejects_unauthenticated_requests() {
        let app = playback_router();
        for (method, uri) in [
            ("GET", "/api/playback/session"),
            ("PUT", "/api/playback/session"),
            ("GET", "/api/playback/history"),
            ("POST", "/api/playback/history"),
            ("POST", "/api/playback/feedback"),
            ("POST", "/api/radio/continue"),
        ] {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri} must require auth"
            );
        }
    }

    #[tokio::test]
    async fn continue_queue_matches_theme_deduplicates_and_excludes_negative_feedback() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        DiscoveryRejectionRow::record_in(
            &db,
            "alice",
            "Synth Peer",
            "Rejected Track",
            None,
            "dropped",
        )
        .await
        .unwrap();

        // Accumulate >= 1.5 penalty for "Suppressed Synth"
        for t in ["Skip 1", "Skip 2"] {
            PlaybackFeedbackRow::record_in(
                &db,
                "alice",
                None,
                "Suppressed Synth",
                t,
                Some("Synthwave"),
                FeedbackSignal::Drop,
            )
            .await
            .unwrap();
        }

        let stub = NavidromeStub::start();
        let library_body = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"q-1","title":"Night Drive","artist":"Neon Hero","album":"LP","genre":"Synthwave","year":2018,"duration":200},
                {"id":"q-2","title":"Grid Runner","artist":"Neon Hero","album":"LP","genre":"Synthwave","year":2019,"duration":210},
                {"id":"q-ex","title":"Already Queued","artist":"Synth Peer","album":"LP2","genre":"Synthwave","year":2018,"duration":205},
                {"id":"c-good-1","title":"Laser Horizon","artist":"Synth Peer","album":"LP2","genre":"Synthwave","year":2019,"duration":220,"userRating":5},
                {"id":"c-good-2","title":"Analog Sunset","artist":"Wave Rider","album":"LP3","genre":"Synthwave","year":2017,"duration":215,"starred":"2026-01-01T00:00:00Z"},
                {"id":"c-good-3","title":"Chrome Dawn","artist":"Chrome Cat","album":"LP4","genre":"Synthwave","year":2020,"duration":225},
                {"id":"c-cap-1","title":"Hero Track 1","artist":"Neon Hero","album":"LP5","genre":"Synthwave","year":2018,"duration":200,"userRating":5},
                {"id":"c-cap-2","title":"Hero Track 2","artist":"Neon Hero","album":"LP5","genre":"Synthwave","year":2018,"duration":200,"userRating":5},
                {"id":"c-cap-3","title":"Hero Track 3","artist":"Neon Hero","album":"LP5","genre":"Synthwave","year":2018,"duration":200,"userRating":5},
                {"id":"c-low","title":"One Star Cut","artist":"Synth Peer","album":"LP2","genre":"Synthwave","year":2018,"duration":180,"userRating":1},
                {"id":"c-rej","title":"Rejected Track","artist":"Synth Peer","album":"LP2","genre":"Synthwave","year":2018,"duration":180},
                {"id":"c-sup","title":"Suppressed Track","artist":"Suppressed Synth","album":"LP6","genre":"Synthwave","year":2018,"duration":190},
                {"id":"c-other","title":"Baroque Fugue","artist":"Bach Ensemble","album":"Strings","genre":"Classical","year":1975,"duration":300}
            ]}"#,
        );
        stub.answer("/rest/search3", &[&library_body]);

        let resp = continue_queue_in(
            &db,
            &StubNavidrome(stub.client()),
            &alice,
            &ContinueQueueRequest {
                recent_song_ids: vec!["q-1".into(), "q-2".into()],
                exclude_song_ids: Some(vec!["q-ex".into()]),
                limit: Some(5),
            },
        )
        .await
        .unwrap();

        assert!(resp.ok);
        assert_eq!(resp.tracks.len(), 5);
        assert!(
            resp.seed_summary.contains("Synthwave"),
            "unexpected summary: {}",
            resp.seed_summary
        );

        let ids: Vec<&str> = resp.tracks.iter().map(|t| t.id.as_str()).collect();
        assert!(!ids.contains(&"q-1"), "recent songs excluded");
        assert!(!ids.contains(&"q-2"), "recent songs excluded");
        assert!(!ids.contains(&"q-ex"), "exclude_song_ids excluded");
        assert!(!ids.contains(&"c-low"), "1-2 star track excluded");
        assert!(!ids.contains(&"c-rej"), "rejected track excluded");
        assert!(!ids.contains(&"c-sup"), "suppressed artist excluded");

        let hero_count = resp
            .tracks
            .iter()
            .filter(|t| t.artist == "Neon Hero")
            .count();
        assert!(
            hero_count <= 2,
            "artist diversity cap should limit Neon Hero to <=2, got {hero_count}"
        );
        assert!(ids.contains(&"c-good-1"));
        assert!(ids.contains(&"c-good-2"));
        assert!(ids.contains(&"c-good-3"));
    }

    #[tokio::test]
    async fn continue_queue_falls_back_gracefully_for_small_libraries_and_clamps_limit() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        let stub = NavidromeStub::start();
        let library_body = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"s-seed","title":"Seed","artist":"Artist A","album":"LP","genre":"Rock","duration":200},
                {"id":"s-1","title":"Unplayed Favorite","artist":"Artist B","album":"LP2","genre":"Jazz","duration":210,"userRating":5,"playCount":0},
                {"id":"s-2","title":"Artist B Cut 2","artist":"Artist B","album":"LP2","genre":"Jazz","duration":215},
                {"id":"s-3","title":"Artist B Cut 3","artist":"Artist B","album":"LP2","genre":"Jazz","duration":220}
            ]}"#,
        );
        stub.answer("/rest/search3", &[&library_body]);

        let resp = continue_queue_in(
            &db,
            &StubNavidrome(stub.client()),
            &alice,
            &ContinueQueueRequest {
                recent_song_ids: vec!["s-seed".into()],
                exclude_song_ids: None,
                limit: Some(99),
            },
        )
        .await
        .unwrap();

        assert!(resp.ok);
        // Relaxed diversity fallback returns all 3 remaining tracks even though all are Artist B.
        assert_eq!(resp.tracks.len(), 3);

        // Empty recent_song_ids is rejected with 400.
        let err = continue_queue_in(
            &db,
            &StubNavidrome(stub.client()),
            &alice,
            &ContinueQueueRequest::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
    }
}
