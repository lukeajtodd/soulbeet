//! Persistence models for `playback_feedback`, `user_playback_sessions`, and `user_play_history`.

use std::collections::{HashMap, HashSet};

use shared::client::{
    FeedbackSignal, PlayHistoryEntry, PlaybackQueueTrack, PlaybackSessionPayload,
    RecordPlayHistoryRequest,
};
use shared::recommendation::{canonical_track_parts, discovery_name};
use sqlx::SqlitePool;

/// Cumulative negative feedback weight at or above which an artist is excluded from
/// recommendations, contextual mixes, and Seed Radio.
pub const ARTIST_SUPPRESSION_THRESHOLD: f64 = 1.5;

/// Cumulative negative feedback weight at or above which remaining queued tracks by the artist
/// are pruned from the live playback queue.
pub const ARTIST_QUEUE_PRUNE_THRESHOLD: f64 = 1.0;

/// Cumulative negative feedback weight at or above which remaining queued tracks matching the
/// genre are pruned from the live playback queue.
pub const GENRE_QUEUE_PRUNE_THRESHOLD: f64 = 2.0;

/// Window (in days) for aggregating recent negative feedback signals.
pub const FEEDBACK_WINDOW_DAYS: i64 = 90;

/// Maximum play history rows retained per user.
pub const PLAY_HISTORY_MAX_ROWS: i64 = 200;

/// Consecutive plays of the same `song_id` within this window (ms) are collapsed on read.
pub const PLAY_HISTORY_DEDUP_WINDOW_MS: i64 = 60_000;

pub(crate) fn normalize_genre_key(raw: &str) -> String {
    discovery_name(&raw.replace(['-', '_'], " "))
}

pub(crate) fn split_genre_keys(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_genre_key)
        .filter(|k| !k.is_empty())
        .collect()
}

pub(crate) fn normalize_artist_key(artist: &str) -> String {
    canonical_track_parts(artist, "").0
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlaybackFeedbackRow {
    pub id: i64,
    pub user_id: String,
    pub song_id: Option<String>,
    pub artist_key: String,
    pub track_key: String,
    pub genre: Option<String>,
    pub signal: String,
    pub weight: f64,
    pub created_at: String,
}

impl PlaybackFeedbackRow {
    pub async fn record_in(
        db: &SqlitePool,
        user_id: &str,
        song_id: Option<&str>,
        artist: &str,
        track: &str,
        genre: Option<&str>,
        signal: FeedbackSignal,
    ) -> Result<(), String> {
        let (artist_key, track_key) = canonical_track_parts(artist, track);
        let genre_norm = genre
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let song_id_norm = song_id.map(str::trim).filter(|s| !s.is_empty());

        sqlx::query(
            "INSERT INTO playback_feedback \
                (user_id, song_id, artist_key, track_key, genre, signal, weight) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(user_id)
        .bind(song_id_norm)
        .bind(&artist_key)
        .bind(&track_key)
        .bind(genre_norm.as_deref())
        .bind(signal.as_str())
        .bind(signal.default_weight())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Records a `'drop'` signal unless an identical `(user_id, artist_key, track_key, 'drop')`
    /// row was already written within the last 10 seconds (avoids double-counting when a client
    /// calls both `/api/curation/drop` and `/api/playback/feedback`).
    pub async fn record_drop_deduped_in(
        db: &SqlitePool,
        user_id: &str,
        song_id: Option<&str>,
        artist: &str,
        track: &str,
        genre: Option<&str>,
    ) -> Result<(), String> {
        let (artist_key, track_key) = canonical_track_parts(artist, track);
        let recent: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM playback_feedback \
             WHERE user_id = ? AND artist_key = ? AND track_key = ? AND signal = 'drop' \
               AND datetime(created_at) >= datetime('now', '-10 seconds') \
             LIMIT 1",
        )
        .bind(user_id)
        .bind(&artist_key)
        .bind(&track_key)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;

        if recent.is_some() {
            return Ok(());
        }
        Self::record_in(db, user_id, song_id, artist, track, genre, FeedbackSignal::Drop).await
    }
}

/// Aggregated per-artist and per-genre negative feedback weights from the last 90 days.
#[derive(Debug, Clone, Default)]
pub struct NegativeFeedbackPenalties {
    pub artist_weights: HashMap<String, f64>,
    pub genre_weights: HashMap<String, f64>,
}

impl NegativeFeedbackPenalties {
    pub async fn load_in(db: &SqlitePool, user_id: &str) -> Result<Self, String> {
        let rows: Vec<(String, Option<String>, f64)> = sqlx::query_as(
            "SELECT artist_key, genre, weight FROM playback_feedback \
             WHERE user_id = ? AND datetime(created_at) >= datetime('now', ?)",
        )
        .bind(user_id)
        .bind(format!("-{FEEDBACK_WINDOW_DAYS} days"))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

        let mut penalties = Self::default();
        for (artist_key, genre, weight) in rows {
            if weight <= 0.0 {
                continue;
            }
            let a_key = artist_key.trim().to_ascii_lowercase();
            if !a_key.is_empty() {
                *penalties.artist_weights.entry(a_key).or_insert(0.0) += weight;
            }
            if let Some(raw_genre) = genre {
                for g_key in split_genre_keys(&raw_genre) {
                    *penalties.genre_weights.entry(g_key).or_insert(0.0) += weight;
                }
            }
        }
        Ok(penalties)
    }

    pub fn is_empty(&self) -> bool {
        self.artist_weights.is_empty() && self.genre_weights.is_empty()
    }

    pub fn artist_weight(&self, artist: &str) -> f64 {
        if self.artist_weights.is_empty() {
            return 0.0;
        }
        let key = normalize_artist_key(artist);
        self.artist_weights.get(&key).copied().unwrap_or(0.0)
    }

    pub fn is_artist_suppressed(&self, artist: &str) -> bool {
        self.artist_weight(artist) >= ARTIST_SUPPRESSION_THRESHOLD
    }

    pub fn is_artist_heavily_penalized(&self, artist: &str) -> bool {
        self.artist_weight(artist) >= ARTIST_QUEUE_PRUNE_THRESHOLD
    }

    pub fn max_genre_weight<'a>(&self, genres: impl IntoIterator<Item = &'a str>) -> f64 {
        if self.genre_weights.is_empty() {
            return 0.0;
        }
        let mut max_w = 0.0_f64;
        for raw in genres {
            for key in split_genre_keys(raw) {
                if let Some(&w) = self.genre_weights.get(&key) {
                    max_w = max_w.max(w);
                }
            }
        }
        max_w
    }

    pub fn is_genre_heavily_penalized_tags<'a>(
        &self,
        genres: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        self.max_genre_weight(genres) >= GENRE_QUEUE_PRUNE_THRESHOLD
    }

    pub fn artist_penalty_factor(&self, artist: &str) -> f64 {
        let w = self.artist_weight(artist);
        if w <= 0.0 {
            1.0
        } else if w >= ARTIST_SUPPRESSION_THRESHOLD {
            0.0
        } else {
            (1.0 - (w / ARTIST_SUPPRESSION_THRESHOLD) * 0.65).max(0.25)
        }
    }

    pub fn genre_penalty_factor<'a>(&self, genres: impl IntoIterator<Item = &'a str>) -> f64 {
        let w = self.max_genre_weight(genres);
        if w <= 0.0 {
            1.0
        } else {
            (1.0 / (1.0 + w * 0.25)).max(0.35)
        }
    }

    pub fn score_multiplier(&self, artist: &str, genre: Option<&str>) -> f64 {
        self.score_multiplier_tags(artist, genre.into_iter())
    }

    pub fn score_multiplier_tags<'a>(
        &self,
        artist: &str,
        genres: impl IntoIterator<Item = &'a str>,
    ) -> f64 {
        if self.is_empty() {
            return 1.0;
        }
        self.artist_penalty_factor(artist) * self.genre_penalty_factor(genres)
    }

    /// Coarse penalty tier for deterministic sorting (`0` = unpenalized, `1` = mild, `2` = heavy).
    pub fn penalty_tier_tags<'a>(
        &self,
        artist: &str,
        genres: impl IntoIterator<Item = &'a str>,
    ) -> u8 {
        if self.is_empty() {
            return 0;
        }
        let m = self.score_multiplier_tags(artist, genres);
        if m >= 0.99 {
            0
        } else if m >= 0.70 {
            1
        } else {
            2
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlaybackSessionRow {
    pub user_id: String,
    pub queue_json: String,
    pub current_index: i64,
    pub position_ms: i64,
    pub is_playing: i64,
    pub source_label: Option<String>,
    pub device_name: Option<String>,
    pub updated_at: i64,
}

impl PlaybackSessionRow {
    pub fn into_payload(self) -> PlaybackSessionPayload {
        let queue: Vec<PlaybackQueueTrack> =
            serde_json::from_str(&self.queue_json).unwrap_or_default();
        let current_index = if queue.is_empty() {
            0
        } else {
            (self.current_index.max(0) as usize).min(queue.len() - 1)
        };
        PlaybackSessionPayload {
            queue,
            current_index,
            position_ms: self.position_ms.max(0) as u64,
            is_playing: self.is_playing != 0,
            source_label: self.source_label,
            device_name: self.device_name,
            updated_at: self.updated_at,
        }
    }

    pub async fn get_in(
        db: &SqlitePool,
        user_id: &str,
    ) -> Result<Option<PlaybackSessionPayload>, String> {
        let row = sqlx::query_as::<_, Self>(
            "SELECT * FROM user_playback_sessions WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(row.map(Self::into_payload))
    }

    /// Upserts the playback session unless an existing session has a strictly newer `updated_at`
    /// and `force` is `false`. Returns `(ignored, active_session)`.
    pub async fn upsert_in(
        db: &SqlitePool,
        user_id: &str,
        payload: &PlaybackSessionPayload,
        force: bool,
    ) -> Result<(bool, PlaybackSessionPayload), String> {
        let queue_json = serde_json::to_string(&payload.queue).map_err(|e| e.to_string())?;
        let clamped_index = if payload.queue.is_empty() {
            0
        } else {
            payload.current_index.min(payload.queue.len() - 1)
        };
        let force_flag = i64::from(force);

        let res = sqlx::query(
            "INSERT INTO user_playback_sessions \
                (user_id, queue_json, current_index, position_ms, is_playing, source_label, device_name, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(user_id) DO UPDATE SET \
                queue_json = excluded.queue_json, \
                current_index = excluded.current_index, \
                position_ms = excluded.position_ms, \
                is_playing = excluded.is_playing, \
                source_label = excluded.source_label, \
                device_name = excluded.device_name, \
                updated_at = excluded.updated_at \
             WHERE ? = 1 OR excluded.updated_at >= user_playback_sessions.updated_at",
        )
        .bind(user_id)
        .bind(&queue_json)
        .bind(clamped_index as i64)
        .bind(payload.position_ms.min(i64::MAX as u64) as i64)
        .bind(i64::from(payload.is_playing))
        .bind(payload.source_label.as_deref())
        .bind(payload.device_name.as_deref())
        .bind(payload.updated_at)
        .bind(force_flag)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

        if res.rows_affected() == 0 {
            if let Some(existing) = Self::get_in(db, user_id).await? {
                return Ok((true, existing));
            }
        }

        let mut saved = payload.clone();
        saved.current_index = clamped_index;
        Ok((false, saved))
    }

    /// Removes any queued tracks whose `id` is in `remove_ids` from the user's playback
    /// session, adjusting `current_index` and bumping `updated_at` if anything changed.
    pub async fn remove_song_ids_in(
        db: &SqlitePool,
        user_id: &str,
        remove_ids: &HashSet<String>,
    ) -> Result<Option<PlaybackSessionPayload>, String> {
        if remove_ids.is_empty() {
            return Self::get_in(db, user_id).await;
        }

        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        let Some(row) = sqlx::query_as::<_, Self>(
            "SELECT * FROM user_playback_sessions WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };

        let row_updated_at = row.updated_at;
        let PlaybackSessionPayload {
            queue,
            current_index: old_index,
            position_ms,
            is_playing,
            source_label,
            device_name,
            updated_at,
        } = row.into_payload();

        if queue.is_empty() {
            return Ok(Some(PlaybackSessionPayload {
                queue,
                current_index: old_index,
                position_ms,
                is_playing,
                source_label,
                device_name,
                updated_at,
            }));
        }

        let mut removed_before: usize = 0;
        let mut removed_any = false;
        let mut filtered = Vec::with_capacity(queue.len());

        for (idx, track) in queue.into_iter().enumerate() {
            if remove_ids.contains(&track.id) {
                removed_any = true;
                if idx < old_index {
                    removed_before += 1;
                }
            } else {
                filtered.push(track);
            }
        }

        if !removed_any {
            return Ok(Some(PlaybackSessionPayload {
                queue: filtered,
                current_index: old_index,
                position_ms,
                is_playing,
                source_label,
                device_name,
                updated_at,
            }));
        }

        let new_index = if filtered.is_empty() {
            0
        } else {
            old_index
                .saturating_sub(removed_before)
                .min(filtered.len() - 1)
        };
        let next_updated_at = chrono::Utc::now()
            .timestamp_millis()
            .max(row_updated_at.saturating_add(1));
        let queue_json = serde_json::to_string(&filtered).map_err(|e| e.to_string())?;

        sqlx::query(
            "UPDATE user_playback_sessions \
             SET queue_json = ?, current_index = ?, updated_at = ? \
             WHERE user_id = ?",
        )
        .bind(&queue_json)
        .bind(new_index as i64)
        .bind(next_updated_at)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        tx.commit().await.map_err(|e| e.to_string())?;

        Ok(Some(PlaybackSessionPayload {
            queue: filtered,
            current_index: new_index,
            position_ms,
            is_playing,
            source_label,
            device_name,
            updated_at: next_updated_at,
        }))
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlayHistoryRow {
    pub id: i64,
    pub user_id: String,
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: Option<String>,
    pub cover_art: Option<String>,
    pub duration: i64,
    pub played_at: i64,
}

impl From<PlayHistoryRow> for PlayHistoryEntry {
    fn from(row: PlayHistoryRow) -> Self {
        Self {
            id: row.id,
            song_id: row.song_id,
            title: row.title,
            artist: row.artist,
            album: row.album,
            album_id: row.album_id,
            cover_art: row.cover_art,
            duration: row.duration.max(0) as u32,
            played_at: row.played_at,
        }
    }
}

impl PlayHistoryRow {
    /// Lists recent play history entries, deduping consecutive identical `song_id` plays within 60s.
    pub async fn list_in(
        db: &SqlitePool,
        user_id: &str,
        limit: usize,
    ) -> Result<Vec<PlayHistoryEntry>, String> {
        let clamped_limit = limit.clamp(1, PLAY_HISTORY_MAX_ROWS as usize);
        let fetch_limit = (clamped_limit * 2).min(PLAY_HISTORY_MAX_ROWS as usize) as i64;
        let rows = sqlx::query_as::<_, Self>(
            "SELECT * FROM user_play_history \
             WHERE user_id = ? \
             ORDER BY played_at DESC, id DESC \
             LIMIT ?",
        )
        .bind(user_id)
        .bind(fetch_limit)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

        let mut entries: Vec<PlayHistoryEntry> = Vec::with_capacity(clamped_limit);
        for row in rows {
            if let Some(prev) = entries.last() {
                if prev.song_id == row.song_id
                    && (prev.played_at - row.played_at).abs() <= PLAY_HISTORY_DEDUP_WINDOW_MS
                {
                    continue;
                }
            }
            entries.push(row.into());
            if entries.len() >= clamped_limit {
                break;
            }
        }
        Ok(entries)
    }

    /// Appends a played track and prunes older rows beyond the latest 200 per user.
    pub async fn append_and_prune_in(
        db: &SqlitePool,
        user_id: &str,
        req: &RecordPlayHistoryRequest,
        played_at_ms: i64,
    ) -> Result<PlayHistoryEntry, String> {
        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        let row = sqlx::query_as::<_, Self>(
            "INSERT INTO user_play_history \
                (user_id, song_id, title, artist, album, album_id, cover_art, duration, played_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
             RETURNING *",
        )
        .bind(user_id)
        .bind(req.song_id.trim())
        .bind(req.title.trim())
        .bind(req.artist.trim())
        .bind(req.album.trim())
        .bind(req.album_id.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .bind(req.cover_art.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .bind(i64::from(req.duration))
        .bind(played_at_ms)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        sqlx::query(
            "DELETE FROM user_play_history \
             WHERE user_id = ? \
               AND id NOT IN ( \
                   SELECT id FROM user_play_history \
                   WHERE user_id = ? \
                   ORDER BY played_at DESC, id DESC \
                   LIMIT ? \
               )",
        )
        .bind(user_id)
        .bind(user_id)
        .bind(PLAY_HISTORY_MAX_ROWS)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        tx.commit().await.map_err(|e| e.to_string())?;
        Ok(row.into())
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::core::folder_of;
    use crate::db::test_db;

    fn queue_track(id: &str) -> PlaybackQueueTrack {
        PlaybackQueueTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            album: "Album".into(),
            album_id: Some("al-1".into()),
            cover_art: Some("al-1".into()),
            duration: 200,
            genre: Some("Electronic".into()),
            rating: None,
            starred: false,
        }
    }

    fn session_payload(ids: &[&str], current_index: usize, updated_at: i64) -> PlaybackSessionPayload {
        PlaybackSessionPayload {
            queue: ids.iter().map(|id| queue_track(id)).collect(),
            current_index,
            position_ms: 12_345,
            is_playing: true,
            source_label: Some("Mix".into()),
            device_name: Some("Web".into()),
            updated_at,
        }
    }

    #[tokio::test]
    async fn remove_song_ids_in_adjusts_index_and_handles_empty_queues() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;

        let remove_a = HashSet::from(["t1".to_string()]);
        assert!(
            PlaybackSessionRow::remove_song_ids_in(&db, "alice", &remove_a)
                .await
                .unwrap()
                .is_none()
        );

        // Removing items before, at, and after current_index.
        PlaybackSessionRow::upsert_in(&db, "alice", &session_payload(&["t1", "t2", "t3", "t4"], 2, 1000), true)
            .await
            .unwrap();

        // Remove t1 (before index 2) -> index shifts from 2 to 1 (still t3).
        let after_before = PlaybackSessionRow::remove_song_ids_in(&db, "alice", &HashSet::from(["t1".into()]))
            .await
            .unwrap()
            .unwrap();
        let ids: Vec<&str> = after_before.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t2", "t3", "t4"]);
        assert_eq!(after_before.current_index, 1);
        assert!(after_before.updated_at > 1000);

        // Remove non-matching id -> no-op, updated_at unchanged.
        let unchanged = PlaybackSessionRow::remove_song_ids_in(&db, "alice", &HashSet::from(["missing".into()]))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.updated_at, after_before.updated_at);
        assert_eq!(unchanged.current_index, 1);

        // Remove t3 (at index 1) and t4 (after index 1) -> clamps to 0 (t2).
        let after_at_and_after = PlaybackSessionRow::remove_song_ids_in(
            &db,
            "alice",
            &HashSet::from(["t3".into(), "t4".into()]),
        )
        .await
        .unwrap()
        .unwrap();
        let ids: Vec<&str> = after_at_and_after.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t2"]);
        assert_eq!(after_at_and_after.current_index, 0);
        assert!(after_at_and_after.updated_at > after_before.updated_at);

        // Remove final track -> empty queue, current_index = 0.
        let emptied = PlaybackSessionRow::remove_song_ids_in(&db, "alice", &HashSet::from(["t2".into()]))
            .await
            .unwrap()
            .unwrap();
        assert!(emptied.queue.is_empty());
        assert_eq!(emptied.current_index, 0);
        assert!(emptied.updated_at > after_at_and_after.updated_at);

        // Subsequent call on empty queue is a no-op (updated_at unchanged).
        let still_empty = PlaybackSessionRow::remove_song_ids_in(&db, "alice", &HashSet::from(["t2".into()]))
            .await
            .unwrap()
            .unwrap();
        assert!(still_empty.queue.is_empty());
        assert_eq!(still_empty.current_index, 0);
        assert_eq!(still_empty.updated_at, emptied.updated_at);
    }
}
