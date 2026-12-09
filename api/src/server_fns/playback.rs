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
    FeedbackSignal, GetPlayHistoryResponse, GetPlaybackSessionResponse, PlayHistoryEntry,
    PlaybackFeedbackRequest, PlaybackFeedbackResponse, PlaybackQueueTrack, PlaybackSessionPayload,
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
pub(crate) async fn get_playback_session_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<GetPlaybackSessionResponse, (StatusCode, String)> {
    let session = PlaybackSessionRow::get_in(db, user_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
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
}
