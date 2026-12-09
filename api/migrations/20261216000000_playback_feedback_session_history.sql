-- Negative playback feedback signals, per-user cross-device playback session state,
-- and server-side play history.

CREATE TABLE IF NOT EXISTS playback_feedback (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    song_id TEXT,
    artist_key TEXT NOT NULL,
    track_key TEXT NOT NULL,
    genre TEXT,
    signal TEXT NOT NULL,
    weight REAL NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_playback_feedback_user_artist
    ON playback_feedback(user_id, artist_key);
CREATE INDEX IF NOT EXISTS idx_playback_feedback_user_created
    ON playback_feedback(user_id, created_at);

CREATE TABLE IF NOT EXISTS user_playback_sessions (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    queue_json TEXT NOT NULL,
    current_index INTEGER NOT NULL DEFAULT 0,
    position_ms INTEGER NOT NULL DEFAULT 0,
    is_playing INTEGER NOT NULL DEFAULT 0,
    source_label TEXT,
    device_name TEXT,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS user_play_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    song_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL DEFAULT '',
    album_id TEXT,
    cover_art TEXT,
    duration INTEGER NOT NULL DEFAULT 0,
    played_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_user_play_history_user_played
    ON user_play_history(user_id, played_at DESC);
