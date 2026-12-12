//! Concrete Web HTML5 `<audio>` player host, Soulbeet Connect WebSocket client,
//! Acquire & Play live handoff manager, OpenSubsonic scrobble tracker, and unified
//! curation/discovery state context.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(feature = "web")]
use std::cell::{Cell, RefCell};

#[cfg(feature = "web")]
use dioxus::logger::tracing::{debug, info};
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use futures::channel::mpsc::UnboundedSender;
use serde::{Deserialize, Serialize};
#[cfg(feature = "web")]
use shared::client::ConnectCommand;
#[cfg(feature = "web")]
use shared::client::{
    GetPlaybackSessionResponse, PlaybackFeedbackRequest, PlaybackFeedbackResponse,
    PutPlaybackSessionRequest, PutPlaybackSessionResponse, RecordPlayHistoryRequest,
    RecordPlayHistoryResponse,
};
use shared::client::{
    AlbumDeleteGuardPreview, ClientBootstrap, ConnectClientMessage, ConnectDevice,
    ContinueQueueRequest, CurationAction, DeleteGuardPreview, DropAlbumRequest, DropTrackRequest,
    FeedbackSignal, KeepTrackRequest, NavidromeSessionInfo, PlaybackQueueTrack,
    PlaybackSessionPayload, PlaybackSnapshot, RateTrackRequest, StarTrackRequest, TrackLyrics,
};
#[cfg(feature = "web")]
use shared::client::ContinueQueueResponse;
#[cfg(any(feature = "web", test))]
use shared::download::{AcquireAndPlayEvent, AcquireAndPlayStage};
use shared::download::{
    AcquireAndPlayInitialStatus, AcquireAndPlayRequest, ArchivalUpgradeJob, DownloadProgress,
    DownloadableGroup,
};
use shared::jam::{
    JamClientMessage, JamPlaybackAction, JamRoomSnapshot, JamSummary,
};
use shared::navidrome::DiscoveryTrack;
use shared::recommendation::{
    ContextualMixSummary, ContextualMixTrack, CultureSteering, SeedRadioRequest, SeedRadioType,
    SteerSeasonalPackRequest, UserCultureProfile,
};
use ui::{
    classify_album_guard_mode, classify_guard_mode, discovery_days_remaining,
    format_candidate_reason, friendly_error, web_cover_art_url, AcquireStageBadge,
    AlbumGuardModalMode, Auth, AutoDownloadSignal, ConnectHubStatus, DrawerTab, GuardModalMode,
    PendingDropItem, PendingDropQueue, PlaybackStatus, PlayerCommand, PlayerContext,
    PlayerProvider, PlayerState, PlayerTrack, RepeatMode, ShareModalTarget,
};

/// Counts Acquire & Play requests currently requiring user attention
/// (`NeedsManualChoice` or `Failed`).
pub(crate) fn count_acquire_needs_attention<'a>(
    acquire_states: impl IntoIterator<Item = &'a AcquireTrackState>,
) -> usize {
    acquire_states
        .into_iter()
        .filter(|s| {
            matches!(
                s.badge,
                AcquireStageBadge::NeedsManualChoice { .. } | AcquireStageBadge::Failed { .. }
            )
        })
        .count()
}

/// Counts total items needing attention across downloads and Acquire & Play requests.
#[cfg(test)]
pub(crate) fn count_total_needs_attention(
    downloads: &HashMap<String, DownloadProgress>,
    acquire_states: &HashMap<String, AcquireTrackState>,
) -> usize {
    ui::downloads_needs_attention_count(downloads)
        + count_acquire_needs_attention(acquire_states.values())
}

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_playlists, fetch_recent_albums, fetch_starred_tracks, SubsonicAlbumSummary,
    SubsonicPlaylistSummary,
};

#[cfg(feature = "web")]
use shared::client::ConnectServerEvent;
#[cfg(feature = "web")]
use shared::download::DownloadEvent;

/// In-flight or terminal state for an `Acquire & Play` request.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquireTrackState {
    pub request_id: String,
    pub job_id: Option<String>,
    pub recording_mbid: Option<String>,
    pub catalog_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub badge: AcquireStageBadge,
    pub manual_choice: Option<(String, Vec<DownloadableGroup>)>,
}

/// Active manual source picker modal opened from `AcquireAndPlayStage::NeedsManualChoice`.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualChoiceModalState {
    pub recording_mbid: Option<String>,
    pub catalog_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub search_id: String,
    pub groups: Vec<DownloadableGroup>,
}

/// Active Multi-Listener Delete Guard confirmation modal state.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardModalState {
    pub track: PlayerTrack,
    pub preview: DeleteGuardPreview,
    pub busy: bool,
}

/// Loading placeholder while `curation_album_guard_preview` evaluates an album's tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumGuardLoading {
    pub album_id: String,
    pub album_name: String,
    pub artist: String,
}

/// Active Album Multi-Listener Delete Guard confirmation modal state.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumGuardModalState {
    pub preview: AlbumDeleteGuardPreview,
    pub busy: bool,
}

/// Active playlist management modal state (Create, Edit, or Add Tracks).
#[derive(Debug, Clone, PartialEq)]
pub enum PlaylistModalState {
    Create {
        initial_name: String,
        initial_song_ids: Vec<String>,
    },
    Edit {
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    },
    AddTracks {
        item_label: String,
        song_ids: Vec<String>,
    },
}

/// Builds all non-empty deduplicated triage guard keys for a track (`discovery_track_id` and `song_id`)
/// so concurrent actions from different UI surfaces (triage card vs player bar) share the same guard.
fn triage_guard_keys(disc_id: Option<&str>, song_id: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(did) = disc_id.filter(|s| !s.is_empty()) {
        keys.push(did.to_string());
    }
    if !song_id.is_empty() && !keys.iter().any(|k| k == song_id) {
        keys.push(song_id.to_string());
    }
    keys
}

/// Normalized lookup key for mapping `Acquire & Play` events back to search/catalog rows.
/// Prefers the MusicBrainz recording MBID when present, then a catalog track ID (for providers
/// like Deezer where `mbid` is `None`), and finally normalized `artist::title` so distinct
/// recordings sharing the same `(artist, title)` never collide.
pub fn acquire_key(
    recording_mbid: Option<&str>,
    catalog_id: Option<&str>,
    artist: &str,
    title: &str,
) -> String {
    if let Some(mbid) = recording_mbid.map(str::trim).filter(|m| !m.is_empty()) {
        return format!("mbid:{}", mbid.to_ascii_lowercase());
    }
    if let Some(cid) = catalog_id.map(str::trim).filter(|id| !id.is_empty()) {
        return format!("id:{}", cid.to_ascii_lowercase());
    }
    format!(
        "{}::{}",
        artist.trim().to_lowercase(),
        title.trim().to_lowercase()
    )
}

/// Deterministic per-play OpenSubsonic scrobble state tracker.
///
/// Enforces Last.fm / OpenSubsonic scrobble rules:
/// - Suppresses BOTH `submission=false` (now playing) and `submission=true` (scrobble)
///   while previewing a discovery track (`is_discovery == true`).
/// - Sends `submission=false` (now playing) at most ONCE per track play.
/// - Accumulates monotonic playback deltas (`0.0 < dt <= 2.0`, ignoring seek jumps).
/// - Sends `submission=true` at most ONCE when `duration >= 30.0` and
///   `accumulated >= min(duration * 0.5, 240.0)`.
#[cfg(any(feature = "web", test))]
#[derive(Debug, Clone, Default)]
pub struct ScrobbleTracker {
    song_id: String,
    is_discovery: bool,
    last_time_secs: Option<f64>,
    accumulated_secs: f64,
    now_playing_sent: bool,
    scrobbled: bool,
}

#[cfg(any(feature = "web", test))]
impl ScrobbleTracker {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn reset(&mut self, song_id: String) {
        self.reset_with_discovery(song_id, false);
    }

    pub fn reset_with_discovery(&mut self, song_id: String, is_discovery: bool) {
        self.song_id = song_id;
        self.is_discovery = is_discovery;
        self.last_time_secs = None;
        self.accumulated_secs = 0.0;
        self.now_playing_sent = false;
        self.scrobbled = false;
    }

    /// Marks the active song as a discovery preview (e.g. when pending discovery IDs
    /// hydrate after reload) so no further now-playing or scrobble event fires.
    pub fn mark_discovery_if_matching(&mut self, song_id: &str) {
        if !song_id.is_empty() && self.song_id == song_id {
            self.is_discovery = true;
        }
    }

    /// Returns `Some(song_id)` the first time playback starts for this track play.
    /// Always returns `None` for discovery preview tracks.
    pub fn on_playing(&mut self) -> Option<String> {
        if self.is_discovery || self.now_playing_sent || self.song_id.is_empty() {
            return None;
        }
        self.now_playing_sent = true;
        Some(self.song_id.clone())
    }

    /// Advances monotonic listen duration on `timeupdate`. Returns `Some(song_id)` once the
    /// scrobble threshold (`duration >= 30s` and `accumulated >= min(duration / 2, 240s)`) is met.
    /// Always returns `None` for discovery preview tracks without accumulating listen time.
    pub fn on_timeupdate(&mut self, current_time: f64, duration: f64) -> Option<String> {
        if self.is_discovery
            || self.song_id.is_empty()
            || !current_time.is_finite()
            || current_time < 0.0
        {
            return None;
        }
        if let Some(prev) = self.last_time_secs {
            let dt = current_time - prev;
            if dt > 0.0 && dt <= 2.0 {
                self.accumulated_secs += dt;
            }
        }
        self.last_time_secs = Some(current_time);

        if self.scrobbled || !duration.is_finite() || duration < 30.0 {
            return None;
        }
        let threshold = (duration * 0.5).min(240.0);
        if self.accumulated_secs >= threshold {
            self.scrobbled = true;
            Some(self.song_id.clone())
        } else {
            None
        }
    }
}

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_PREFS_STORAGE_KEY: &str = "soulbeet.web_player.prefs.v1";
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_SESSION_STORAGE_KEY: &str = "soulbeet.web_player.session.v1";

#[cfg(feature = "web")]
const SESSION_TIMEUPDATE_SAVE_INTERVAL_MS: f64 = 2_000.0;
#[cfg(feature = "web")]
const SESSION_SERVER_SYNC_INTERVAL_MS: f64 = 15_000.0;
#[cfg(feature = "web")]
const SESSION_SERVER_DEBOUNCE_MS: u32 = 800;

#[cfg(feature = "web")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionSyncMode {
    LocalOnly,
    Debounced,
    ThrottledPlayback,
}

#[cfg(feature = "web")]
fn is_browser_online() -> bool {
    web_sys::window().is_none_or(|w| w.navigator().on_line())
}

fn default_pref_volume() -> f32 {
    1.0
}

fn default_pref_repeat() -> String {
    "off".to_string()
}

fn default_true() -> bool {
    true
}

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn repeat_mode_to_storage_str(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "off",
        RepeatMode::All => "all",
        RepeatMode::One => "one",
    }
}

pub fn repeat_mode_from_storage_str(raw: &str) -> RepeatMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => RepeatMode::All,
        "one" => RepeatMode::One,
        _ => RepeatMode::Off,
    }
}

fn sanitize_volume(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn sanitize_position(pos: f64, dur: f64) -> f64 {
    if !pos.is_finite() || pos < 0.0 {
        return 0.0;
    }
    if dur.is_finite() && dur > 0.0 {
        pos.clamp(0.0, dur)
    } else {
        pos
    }
}

/// Persistent web player preferences stored in `localStorage` (`soulbeet.web_player.prefs.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWebPrefs {
    #[serde(default = "default_pref_volume")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default = "default_pref_repeat")]
    pub repeat: String,
    #[serde(default)]
    pub offline_only: bool,
    #[serde(default = "default_true")]
    pub auto_continue: bool,
}

impl Default for PersistedWebPrefs {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            shuffle: false,
            repeat: "off".to_string(),
            offline_only: false,
            auto_continue: true,
        }
    }
}

impl PersistedWebPrefs {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_state(state: &PlayerState) -> Self {
        Self::from_state_with_auto_continue(state, true)
    }

    #[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
    pub fn from_state_with_auto_continue(state: &PlayerState, auto_continue: bool) -> Self {
        Self {
            volume: sanitize_volume(state.volume),
            muted: state.muted,
            shuffle: state.shuffle,
            repeat: repeat_mode_to_storage_str(state.repeat).to_string(),
            offline_only: state.offline_only,
            auto_continue,
        }
    }

    pub fn sanitized_volume(&self) -> f32 {
        sanitize_volume(self.volume)
    }

    pub fn repeat_mode(&self) -> RepeatMode {
        repeat_mode_from_storage_str(&self.repeat)
    }
}

/// Compact serializable track representation for `localStorage` reload persistence.
/// Omits ephemeral or credentialed URLs and re-derives `cover_art_url` from `cover_art_id`
/// (or `id`) on restore so artwork loads reliably after reload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedPlayerTrack {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<u32>,
    #[serde(default)]
    pub is_discovery: bool,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    #[serde(default)]
    pub days_remaining: Option<u32>,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub rating: u8,
    #[serde(default)]
    pub codec_badge: Option<String>,
    #[serde(default)]
    pub is_offline_cached: bool,
    #[serde(default)]
    pub reason_label: Option<String>,
}

impl From<&PlayerTrack> for PersistedPlayerTrack {
    fn from(t: &PlayerTrack) -> Self {
        Self {
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            cover_art_id: t.cover_art_id.clone(),
            duration_secs: t.duration_secs,
            is_discovery: t.is_discovery,
            discovery_track_id: t.discovery_track_id.clone(),
            days_remaining: t.days_remaining,
            starred: t.starred,
            rating: t.rating.min(5),
            codec_badge: t.codec_badge.clone(),
            is_offline_cached: t.is_offline_cached,
            reason_label: t.reason_label.clone(),
        }
    }
}

impl PersistedPlayerTrack {
    pub fn into_player_track(self) -> PlayerTrack {
        let cover_art_url = self
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.id.trim().is_empty()).then_some(self.id.as_str()))
            .map(|cid| web_cover_art_url(cid, 256));
        PlayerTrack {
            id: self.id,
            title: self.title,
            artist: self.artist,
            album: self.album,
            cover_art_url,
            cover_art_id: self.cover_art_id,
            duration_secs: self.duration_secs,
            is_discovery: self.is_discovery,
            discovery_track_id: self.discovery_track_id,
            days_remaining: self.days_remaining,
            starred: self.starred,
            rating: self.rating.min(5),
            codec_badge: self.codec_badge,
            is_offline_cached: self.is_offline_cached,
            reason_label: self.reason_label,
        }
    }
}

/// Persistent web playback session stored in `localStorage` (`soulbeet.web_player.session.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWebSession {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub queue: Vec<PersistedPlayerTrack>,
    #[serde(default)]
    pub queue_index: Option<usize>,
    #[serde(default)]
    pub position_secs: f64,
    #[serde(default)]
    pub was_playing: bool,
    #[serde(default)]
    pub saved_at_ms: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl PersistedWebSession {
    pub fn effective_updated_at(&self) -> i64 {
        if self.updated_at > 0 {
            self.updated_at
        } else {
            self.saved_at_ms
        }
    }
}

/// Converts a `ui::PlayerTrack` into a compact `PlaybackQueueTrack` for server session sync.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn player_track_to_queue_track(t: &PlayerTrack) -> PlaybackQueueTrack {
    PlaybackQueueTrack {
        id: t.id.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone().unwrap_or_default(),
        album_id: None,
        cover_art: t
            .cover_art_id
            .clone()
            .or_else(|| (!t.id.trim().is_empty()).then(|| t.id.clone())),
        duration: t.duration_secs.unwrap_or(0),
        genre: None,
        rating: (t.rating > 0).then_some(t.rating.min(5)),
        starred: t.starred,
    }
}

/// Converts a server `PlaybackQueueTrack` into a `ui::PlayerTrack`, deriving `cover_art_url`
/// cleanly from `cover_art`, `album_id`, or `id`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn playback_queue_track_to_player_track(t: PlaybackQueueTrack) -> PlayerTrack {
    let cover_art_id = t
        .cover_art
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            t.album_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| (!t.id.trim().is_empty()).then(|| t.id.clone()));
    let cover_art_url = cover_art_id
        .as_deref()
        .map(|cid| web_cover_art_url(cid, 256));
    let album = (!t.album.trim().is_empty()).then_some(t.album);
    PlayerTrack {
        id: t.id,
        title: t.title,
        artist: t.artist,
        album,
        cover_art_url,
        cover_art_id,
        duration_secs: (t.duration > 0).then_some(t.duration),
        starred: t.starred,
        rating: t.rating.unwrap_or(0).min(5),
        ..Default::default()
    }
}

/// Returns `true` when the server session should replace/hydrate the local player queue.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn should_hydrate_server_session(
    server: Option<&PlaybackSessionPayload>,
    local_updated_at: i64,
    local_queue_empty: bool,
) -> bool {
    let Some(srv) = server else {
        return false;
    };
    !srv.queue.is_empty() && (local_queue_empty || srv.updated_at > local_updated_at)
}

/// Returns `true` when skipping to Next qualifies as a negative quick-skip signal
/// (`1.0s <= current_time < 20.0s` on a track at least `30s` long).
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn is_quick_skip(current_time_secs: f64, duration_secs: f64) -> bool {
    current_time_secs.is_finite()
        && duration_secs.is_finite()
        && (1.0..20.0).contains(&current_time_secs)
        && duration_secs >= 30.0
}

/// Builds a `ContinueQueueRequest` when auto-continue preconditions hold:
/// `auto_continue` is enabled, online, `RepeatMode::Off`, queue is non-empty,
/// and remaining tracks after `current_index` is `<= 1` (or `allow_any_remaining` is set
/// because `TrackEnded` paused at the end of a shuffled queue).
/// Returns `(tail_key, request)`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn build_continue_queue_request(
    state: &PlayerState,
    auto_continue: bool,
    allow_any_remaining: bool,
) -> Option<(String, ContinueQueueRequest)> {
    if !auto_continue
        || state.offline_only
        || state.repeat != RepeatMode::Off
        || state.queue.is_empty()
    {
        return None;
    }
    let cur_idx = state.queue_index.filter(|&i| i < state.queue.len())?;
    let remaining = state.queue.len().saturating_sub(cur_idx + 1);
    if !allow_any_remaining && remaining > 1 {
        return None;
    }

    let mut recent_song_ids: Vec<String> = state.queue[..=cur_idx]
        .iter()
        .map(|t| t.id.trim())
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    if recent_song_ids.is_empty() {
        return None;
    }
    if recent_song_ids.len() > 10 {
        let excess = recent_song_ids.len() - 10;
        recent_song_ids.drain(..excess);
    }

    let mut seen_exclude = HashSet::new();
    let exclude_song_ids: Vec<String> = state
        .queue
        .iter()
        .map(|t| t.id.trim())
        .filter(|id| !id.is_empty() && seen_exclude.insert(*id))
        .map(str::to_string)
        .collect();

    let tail_id = state
        .queue
        .last()
        .map(|t| t.id.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("none");
    let tail_key = format!("{}:{tail_id}", state.queue.len());

    Some((
        tail_key,
        ContinueQueueRequest {
            recent_song_ids,
            exclude_song_ids: Some(exclude_song_ids),
            limit: Some(12),
        },
    ))
}

/// Appends deduplicated auto-continue tracks to the end of `state.queue`.
/// Returns the number of tracks appended.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn append_auto_continue_tracks(
    state: &mut PlayerState,
    new_tracks: Vec<PlayerTrack>,
) -> usize {
    if state.queue.is_empty() || new_tracks.is_empty() {
        return 0;
    }
    let mut existing_ids: HashSet<String> = state
        .queue
        .iter()
        .map(|t| t.id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    let mut appended = 0;
    for pt in new_tracks {
        let trimmed_id = pt.id.trim();
        if trimmed_id.is_empty() || !existing_ids.insert(trimmed_id.to_string()) {
            continue;
        }
        let len = state.queue.len();
        state.insert_track_at(len, pt);
        appended += 1;
    }
    appended
}

/// Prunes any tracks in `queue[current_index + 1..]` matching `remove_song_ids` (never
/// disturbing `queue[..=current_index]`) and appends deduplicated `replacements`.
/// Returns `true` if `state.queue` was modified.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn apply_playback_feedback_refinement(
    state: &mut PlayerState,
    remove_song_ids: &[String],
    replacements: Vec<PlayerTrack>,
) -> bool {
    let Some(cur_idx) = state.queue_index.filter(|&i| i < state.queue.len()) else {
        return false;
    };
    let mut changed = false;

    let remove_set: HashSet<&str> = remove_song_ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if !remove_set.is_empty() {
        let to_remove: Vec<usize> = ((cur_idx + 1)..state.queue.len())
            .filter(|&idx| {
                let id = state.queue[idx].id.as_str();
                !id.is_empty() && remove_set.contains(id)
            })
            .collect();
        for idx in to_remove.into_iter().rev() {
            let (mut dummy_pos, mut dummy_dur) = (0.0, 0.0);
            state.remove_queue_index_public(idx, &mut dummy_pos, &mut dummy_dur);
            changed = true;
        }
    }

    if !replacements.is_empty() {
        let mut existing_ids: HashSet<String> = state
            .queue
            .iter()
            .map(|t| t.id.clone())
            .filter(|id| !id.trim().is_empty())
            .collect();
        for pt in replacements {
            if !pt.id.trim().is_empty() && existing_ids.insert(pt.id.clone()) {
                let len = state.queue.len();
                state.insert_track_at(len, pt);
                changed = true;
            }
        }
    }

    changed
}

/// Returns `true` only when `session.user_id` is non-empty and matches `current_user_id`.
pub fn persisted_session_matches_user(
    session: &PersistedWebSession,
    current_user_id: Option<&str>,
) -> bool {
    let Some(uid) = current_user_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    !session.user_id.trim().is_empty() && session.user_id == uid
}

/// Pending reload restore awaiting OpenSubsonic credentials from `GET /api/client/bootstrap`.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingRestore {
    pub track_id: String,
    pub position_secs: f64,
    pub autoplay: bool,
}

/// Takes and clears any queued reload-restore payload, dropping the `RefCell`
/// borrow before the caller runs (prevents Rust 2021 `if let` temporary
/// lifetime panics when downstream code re-borrows `pending_restore`).
#[cfg(any(feature = "web", test))]
fn take_pending_restore(
    cell: &std::cell::RefCell<Option<PendingRestore>>,
) -> Option<PendingRestore> {
    cell.borrow_mut().take()
}

/// Returns `true` when another Soulbeet Connect device (not this browser tab) is currently
/// the active playback device, preventing reload persistence from saving `was_playing = true`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn is_remote_connect_device_active(
    devices: &[ConnectDevice],
    local_device_id: &str,
) -> bool {
    if local_device_id.is_empty() {
        return false;
    }
    devices
        .iter()
        .any(|d| d.is_active && d.device_id != local_device_id)
}

/// Builds a serializable per-tab session snapshot from live player state.
/// Returns `None` when `user_id` is empty or the queue / current track is empty so storage is cleared.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn build_persisted_web_session(
    user_id: &str,
    state: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    remote_connect_active: bool,
    pending_restore_autoplay: bool,
    now_ms: i64,
) -> Option<PersistedWebSession> {
    let uid = user_id.trim();
    if uid.is_empty() || state.queue.is_empty() || state.current_track.is_none() {
        return None;
    }
    let queue_index = state
        .queue_index
        .filter(|&i| i < state.queue.len())
        .or(Some(0));
    let was_playing = if remote_connect_active {
        false
    } else {
        state.status.is_active() || pending_restore_autoplay
    };
    Some(PersistedWebSession {
        user_id: uid.to_string(),
        queue: state.queue.iter().map(PersistedPlayerTrack::from).collect(),
        queue_index,
        position_secs: sanitize_position(position_secs, duration_secs),
        was_playing,
        saved_at_ms: now_ms,
        updated_at: now_ms,
    })
}

/// Hydrates initial `(PlayerState, position_secs, duration_secs, Option<PendingRestore>)`
/// synchronously from persisted preferences and per-tab session before Connect pushes its
/// initial snapshot. Rejects sessions whose `user_id` is empty or does not match `current_user_id`.
pub fn hydrate_initial_player_state(
    prefs: Option<PersistedWebPrefs>,
    session: Option<PersistedWebSession>,
    current_user_id: Option<&str>,
) -> (PlayerState, f64, f64, Option<PendingRestore>) {
    let mut state = PlayerState::default();
    if let Some(p) = prefs {
        state.volume = p.sanitized_volume();
        state.muted = p.muted;
        state.shuffle = p.shuffle;
        state.repeat = p.repeat_mode();
        state.offline_only = p.offline_only;
    }

    let Some(sess) = session
        .filter(|s| persisted_session_matches_user(s, current_user_id) && !s.queue.is_empty())
    else {
        return (state, 0.0, 0.0, None);
    };

    let tracks: Vec<PlayerTrack> = sess
        .queue
        .into_iter()
        .map(PersistedPlayerTrack::into_player_track)
        .collect();
    let idx = sess
        .queue_index
        .filter(|&i| i < tracks.len())
        .unwrap_or(0);
    let current = tracks[idx].clone();
    let dur = current.duration_secs.map(f64::from).unwrap_or(0.0);
    let pos = sanitize_position(sess.position_secs, dur);
    let has_playable_id = !current.id.trim().is_empty();
    let wants_autoplay = sess.was_playing && has_playable_id;
    let initial_status = if wants_autoplay {
        PlaybackStatus::Loading
    } else {
        PlaybackStatus::Paused
    };

    state.hydrate_restored_session(tracks, idx, initial_status);

    let pending_restore = has_playable_id.then_some(PendingRestore {
        track_id: current.id,
        position_secs: pos,
        autoplay: wants_autoplay,
    });

    (state, pos, dur, pending_restore)
}

fn load_web_prefs() -> Option<PersistedWebPrefs> {
    #[cfg(feature = "web")]
    {
        let raw = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(WEB_PLAYER_PREFS_STORAGE_KEY).ok().flatten())?;
        serde_json::from_str::<PersistedWebPrefs>(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

#[cfg(feature = "web")]
fn save_web_prefs(state: &PlayerState, auto_continue: bool) {
    let prefs = PersistedWebPrefs::from_state_with_auto_continue(state, auto_continue);
    if let (Some(storage), Ok(json)) = (
        web_sys::window().and_then(|w| w.local_storage().ok().flatten()),
        serde_json::to_string(&prefs),
    ) {
        let _ = storage.set_item(WEB_PLAYER_PREFS_STORAGE_KEY, &json);
    }
}

fn load_web_session() -> Option<PersistedWebSession> {
    #[cfg(feature = "web")]
    {
        let raw = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(WEB_PLAYER_SESSION_STORAGE_KEY).ok().flatten())?;
        serde_json::from_str::<PersistedWebSession>(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

#[cfg(feature = "web")]
fn save_web_session(session: Option<&PersistedWebSession>) {
    let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
        return;
    };
    match session {
        Some(sess) => {
            if let Ok(json) = serde_json::to_string(sess) {
                let _ = storage.set_item(WEB_PLAYER_SESSION_STORAGE_KEY, &json);
            }
        }
        None => {
            let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
        }
    }
}

/// Clears the persisted web playback session from `localStorage`.
/// Called on logout or session expiry so another user signing into the browser
/// never inherits the previous user's queue.
pub fn clear_persisted_web_session() {
    #[cfg(feature = "web")]
    {
        if let Some(window) = web_sys::window() {
            if let Some(storage) = window.local_storage().ok().flatten() {
                let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
            }
            if let Some(storage) = window.session_storage().ok().flatten() {
                let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
            }
        }
    }
}

/// Persists the current player session with `was_playing = false` (used when handing off
/// playback to another Soulbeet Connect device so reloading will not duplicate local audio).
pub fn persist_web_session_paused(player: PlayerContext, user_id: Option<&str>) {
    #[cfg(feature = "web")]
    {
        let state = player.state_signal().peek().clone();
        let pos = *player.position_signal().peek();
        let dur = *player.duration_signal().peek();
        let now_ms = js_sys::Date::now() as i64;
        let built = build_persisted_web_session(
            user_id.unwrap_or_default(),
            &state,
            pos,
            dur,
            true,
            false,
            now_ms,
        );
        save_web_session(built.as_ref());
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (player, user_id);
    }
}

/// Reactive per-session star/rating/discovery overrides synced across visible track rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackCurationOverride {
    pub starred: Option<bool>,
    pub rating: Option<u8>,
    pub is_discovery: Option<bool>,
}

/// Shared reactive Studio state & actions provided to every view inside the authenticated shell.
#[derive(Clone, Copy)]
pub struct WebStudioContext {
    pub bootstrap: Signal<Option<ClientBootstrap>>,
    pub connect_devices: Signal<Vec<ConnectDevice>>,
    pub connect_status: Signal<ConnectHubStatus>,
    pub local_device_id: Signal<String>,
    pub connect_outbound: Signal<Option<UnboundedSender<ConnectClientMessage>>>,
    pub downloads: Signal<HashMap<String, DownloadProgress>>,
    pub downloads_drawer_open: Signal<bool>,
    pub downloads_toggle_ref: Signal<Option<Rc<MountedData>>>,
    pub outdated: Signal<bool>,
    pub acquire_states: Signal<HashMap<String, AcquireTrackState>>,
    pub manual_choice_modal: Signal<Option<ManualChoiceModalState>>,
    pub pending_drops: Signal<PendingDropQueue>,
    pub in_flight_triage: Signal<HashSet<String>>,
    pub optimistic_kept: Signal<HashSet<String>>,
    pub guard_modal: Signal<Option<GuardModalState>>,
    pub guard_modal_loading: Signal<Option<PlayerTrack>>,
    pub album_guard_modal: Signal<Option<AlbumGuardModalState>>,
    pub album_guard_modal_loading: Signal<Option<AlbumGuardLoading>>,
    pub deleted_song_ids: Signal<Vec<String>>,
    pub deleted_album_ids: Signal<Vec<String>>,
    pub playlist_modal: Signal<Option<PlaylistModalState>>,
    pub dropped_queue_backup: Signal<Option<(String, usize, PlayerTrack)>>,
    pub share_modal: Signal<Option<ShareModalTarget>>,
    pub inspected_track: Signal<Option<PlayerTrack>>,
    pub drawer_tab: Signal<Option<DrawerTab>>,
    pub cmdk_open: Signal<bool>,
    pub toast_notice: Signal<Option<String>>,
    pub toast_gen: Signal<u64>,
    pub playlists: Signal<Vec<SubsonicPlaylistSummary>>,
    pub playlists_refresh_tick: Signal<u64>,
    pub selected_playlist_id: Signal<Option<String>>,
    pub recent_albums: Signal<Vec<SubsonicAlbumSummary>>,
    pub starred_tracks: Signal<Vec<PlayerTrack>>,
    pub triage_tracks: Signal<Vec<DiscoveryTrack>>,
    /// Derived O(1) lookup of pending discovery `song_id -> (discovery_track_id, days_remaining)`
    /// so playback and scrobble suppression work even when Navidrome `ReportRealPath` is disabled.
    pub pending_discovery_songs: Signal<HashMap<String, (String, Option<u32>)>>,
    pub discovery_lifetimes: Signal<HashMap<String, u32>>,
    pub contextual_mixes: Signal<Vec<ContextualMixSummary>>,
    pub contextual_mixes_gen: Signal<u64>,
    pub contextual_mixes_refresh_tick: Signal<u64>,
    pub mix_refresh_tick: Signal<u64>,
    pub committed_drops: Signal<Vec<(u64, String, Option<String>)>>,
    pub culture_profile: Signal<UserCultureProfile>,
    pub curation_overrides: Signal<HashMap<String, TrackCurationOverride>>,
    pub lyrics: Signal<Vec<TrackLyrics>>,
    pub lyrics_song_id: Signal<Option<String>>,
    pub lyrics_loading: Signal<bool>,
    pub lyrics_fetched: Signal<bool>,
    pub lyrics_req_id: Signal<u64>,
    pub lyrics_error: Signal<Option<String>>,
    pub inspector_guard_preview: Signal<Option<DeleteGuardPreview>>,
    pub inspector_guard_loading: Signal<bool>,
    pub guard_preview_req_id: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub transfer_gen: Signal<u64>,
    pub search_query_override: Signal<Option<String>>,
    pub archival_upgrades: Signal<Vec<ArchivalUpgradeJob>>,
    pub library_import_event: Signal<Option<shared::library_import::LibraryImportEvent>>,
    pub live_weather_location: Signal<bool>,
    pub current_user_id: Signal<Option<String>>,
    pub current_username: Signal<Option<String>>,
    pub active_jams: Signal<Vec<JamSummary>>,
    pub jam_room: Signal<Option<JamRoomSnapshot>>,
    pub jam_listening_locally: Signal<bool>,
    pub jam_modal_open: Signal<bool>,
    pub jam_status_error: Signal<Option<String>>,
    pub jam_gen: Signal<Arc<AtomicU64>>,
    pub jam_outbound_tx: Signal<Option<UnboundedSender<JamClientMessage>>>,
    pub jam_clock_offset_ms: Signal<Arc<AtomicI64>>,
    pub jam_playback_active: Signal<bool>,
    pub jam_loaded_key: Signal<Arc<Mutex<Option<(String, String, String)>>>>,
    #[cfg(feature = "web")]
    pub(crate) jam_audio_slot: Signal<Rc<RefCell<Rc<Option<WebAudioEngine>>>>>,
    pub offline_cached_map: Signal<HashMap<String, crate::offline_cache::CachedTrackEntry>>,
    pub offline_caching_progress: Signal<Option<(usize, usize)>>,
    pub offline_caching_ids: Signal<HashSet<String>>,
    pub offline_op_gen: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub player_state: Signal<PlayerState>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub position_secs: Signal<f64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub duration_secs: Signal<f64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) session_sync_gen: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) last_server_session_push_ms: Signal<f64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) session_sync_ready: Signal<bool>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) min_session_updated_at: Signal<i64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) startup_user_interacted: Signal<bool>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) suppress_next_quick_skip: Signal<bool>,
    pub(crate) auth: Auth,
    pub auto_continue: Signal<bool>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) auto_continue_in_flight: Signal<Option<String>>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) auto_continue_req_id: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) auto_continue_play_on_ready: Signal<bool>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub(crate) player_dispatcher: CopyValue<Option<Callback<PlayerCommand>>>,
}

pub fn use_studio() -> WebStudioContext {
    use_context::<WebStudioContext>()
}

/// Returns `true` when a `DiscoveryTrack` belongs to a seasonal pack (which uses a
/// seasonal window rather than a per-track rolling expiry countdown).
pub(crate) fn is_seasonal_discovery_track(dt: &DiscoveryTrack) -> bool {
    dt.pack_slug
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || dt.profile.starts_with("Seasonal:")
}

/// Computes remaining days for a `DiscoveryTrack`, returning `None` for seasonal pack
/// tracks and delegating to `discovery_days_remaining` for rolling discovery profiles.
pub(crate) fn discovery_track_days_remaining(
    dt: &DiscoveryTrack,
    lifetimes: &HashMap<String, u32>,
) -> Option<u32> {
    if is_seasonal_discovery_track(dt) {
        return None;
    }
    let lifetime = lifetimes.get(&dt.profile).copied().unwrap_or(14);
    discovery_days_remaining(&dt.created_at, lifetime)
}

/// Returns `true` when `track` is optimistically hidden by the 5s pending-drop queue
/// (matching either its `song_id` or its `discovery_track_id`), using the same key
/// matching semantics as `visible_triage_tracks`.
pub(crate) fn is_player_track_hidden_by_pending_drop(
    pending: &PendingDropQueue,
    track: &PlayerTrack,
) -> bool {
    (!track.id.is_empty() && pending.is_hidden(&track.id))
        || track
            .discovery_track_id
            .as_deref()
            .filter(|d| !d.is_empty())
            .is_some_and(|did| pending.is_hidden(did))
}

impl WebStudioContext {
    #[cfg(feature = "web")]
    pub(crate) fn build_put_session_request(
        &self,
        live_pos_secs: Option<f64>,
    ) -> Option<PutPlaybackSessionRequest> {
        let state = self.player_state.peek().clone();
        let dur = *self.duration_secs.peek();
        let pos = live_pos_secs.unwrap_or_else(|| *self.position_secs.peek());
        let remote_active = is_remote_connect_device_active(
            &self.connect_devices.peek(),
            &self.local_device_id.peek(),
        );
        let now_ms = js_sys::Date::now() as i64;
        let min_ts = *self.min_session_updated_at.peek();
        let updated_at = if min_ts > 0 {
            now_ms.max(min_ts.saturating_add(1))
        } else {
            now_ms
        };
        Some(PutPlaybackSessionRequest {
            queue: state.queue.iter().map(player_track_to_queue_track).collect(),
            current_index: state.queue_index.unwrap_or(0),
            position_ms: (sanitize_position(pos, dur) * 1000.0).round() as u64,
            is_playing: !remote_active && state.status.is_active(),
            source_label: None,
            device_name: Some("Web".to_string()),
            updated_at: Some(updated_at),
            force: false,
        })
    }

    #[cfg(feature = "web")]
    pub(crate) fn save_local_session_now(&self, auth: Auth) {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let state = self.player_state.peek().clone();
        let pos = *self.position_secs.peek();
        let dur = *self.duration_secs.peek();
        let remote_active = is_remote_connect_device_active(
            &self.connect_devices.peek(),
            &self.local_device_id.peek(),
        );
        let now_ms = js_sys::Date::now() as i64;
        let built = build_persisted_web_session(
            &user_id,
            &state,
            pos,
            dur,
            remote_active,
            false,
            now_ms,
        );
        save_web_session(built.as_ref());
    }

    #[cfg(feature = "web")]
    pub(crate) fn schedule_server_session_sync(
        &self,
        auth: Auth,
        live_pos_secs: Option<f64>,
        immediate: bool,
    ) {
        if !*self.session_sync_ready.peek()
            || !auth.is_logged_in()
            || auth.peek_user_id().is_none()
            || self.player_state.peek().offline_only
            || !is_browser_online()
        {
            return;
        }

        let mut gen_sig = self.session_sync_gen;
        let next_gen = gen_sig.peek().wrapping_add(1);
        gen_sig.set(next_gen);

        let mut studio = *self;
        if immediate {
            let Some(req) = studio.build_put_session_request(live_pos_secs) else {
                return;
            };
            studio
                .last_server_session_push_ms
                .set(js_sys::Date::now());
            spawn(async move {
                if let Ok(body) = serde_json::to_string(&req) {
                    let _ = crate::mornye_web::fetch_json::<PutPlaybackSessionResponse>(
                        "PUT",
                        "/api/playback/session",
                        Some(body),
                        5_000,
                    )
                    .await;
                }
            });
        } else {
            spawn(async move {
                ui::sleep_ms(SESSION_SERVER_DEBOUNCE_MS).await;
                if *studio.session_sync_gen.peek() != next_gen
                    || !*studio.session_sync_ready.peek()
                    || !auth.is_logged_in()
                    || auth.peek_user_id().is_none()
                    || studio.player_state.peek().offline_only
                    || !is_browser_online()
                {
                    return;
                }
                let Some(req) = studio.build_put_session_request(None) else {
                    return;
                };
                studio
                    .last_server_session_push_ms
                    .set(js_sys::Date::now());
                if let Ok(body) = serde_json::to_string(&req) {
                    let _ = crate::mornye_web::fetch_json::<PutPlaybackSessionResponse>(
                        "PUT",
                        "/api/playback/session",
                        Some(body),
                        5_000,
                    )
                    .await;
                }
            });
        }
    }

    /// Submits a negative playback feedback signal (`Drop`, `QuickSkip`, or `LowRating`) and
    /// applies live queue refinement (pruning `queue[current_index + 1..]` and appending fresh
    /// replacements without disturbing the currently playing track).
    pub fn submit_playback_feedback(
        &self,
        auth: Auth,
        track: &PlayerTrack,
        signal: FeedbackSignal,
    ) {
        #[cfg(feature = "web")]
        {
            if !auth.is_logged_in()
                || self.player_state.peek().offline_only
                || !is_browser_online()
            {
                return;
            }
            if track.artist.trim().is_empty() || track.title.trim().is_empty() {
                return;
            }

            let my_transfer_gen = *self.transfer_gen.peek();
            let remaining_queue_ids = {
                let st = self.player_state.peek();
                st.queue_index.and_then(|cur_idx| {
                    let ids: Vec<String> = st
                        .queue
                        .get(cur_idx + 1..)
                        .unwrap_or(&[])
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|id| !id.trim().is_empty())
                        .collect();
                    (!ids.is_empty()).then_some(ids)
                })
            };

            let req = PlaybackFeedbackRequest {
                song_id: (!track.id.trim().is_empty()).then(|| track.id.clone()),
                artist: track.artist.clone(),
                track: track.title.clone(),
                genre: None,
                signal,
                remaining_queue_ids,
            };

            let mut studio = *self;
            spawn(async move {
                let Ok(body) = serde_json::to_string(&req) else {
                    return;
                };
                let Ok(resp) = crate::mornye_web::fetch_json::<PlaybackFeedbackResponse>(
                    "POST",
                    "/api/playback/feedback",
                    Some(body),
                    8_000,
                )
                .await
                else {
                    return;
                };
                if resp.remove_song_ids.is_empty() && resp.replacement_tracks.is_empty() {
                    return;
                }
                if *studio.transfer_gen.peek() != my_transfer_gen {
                    return;
                }

                let replacements: Vec<PlayerTrack> = resp
                    .replacement_tracks
                    .into_iter()
                    .map(|qt| {
                        let mut pt = playback_queue_track_to_player_track(qt);
                        studio.normalize_pending_discovery_track(&mut pt);
                        studio.apply_curation_overrides(&mut pt);
                        pt
                    })
                    .collect();

                let changed = apply_playback_feedback_refinement(
                    &mut studio.player_state.write(),
                    &resp.remove_song_ids,
                    replacements,
                );
                if changed {
                    let next = studio.transfer_gen.peek().wrapping_add(1);
                    studio.transfer_gen.set(next);
                    studio.save_local_session_now(auth);
                    studio.schedule_server_session_sync(auth, None, false);
                }
            });
        }
        #[cfg(not(feature = "web"))]
        {
            let _ = (auth, track, signal);
        }
    }

    pub fn auto_continue_enabled(&self) -> bool {
        *self.auto_continue.read()
    }

    pub fn set_auto_continue(&mut self, enabled: bool) {
        self.auto_continue.set(enabled);
        #[cfg(feature = "web")]
        save_web_prefs(&self.player_state.peek(), enabled);
    }

    pub fn maybe_auto_continue(&self, auth: Auth, play_on_ready: bool) {
        #[cfg(feature = "web")]
        {
            if !auth.is_logged_in() || !is_browser_online() {
                return;
            }
            let jam_guest_listening_locally = self
                .jam_room
                .peek()
                .as_ref()
                .is_some_and(|r| !self.is_jam_host_for(r))
                && *self.jam_listening_locally.peek();
            if jam_guest_listening_locally {
                return;
            }

            let auto_continue_on = *self.auto_continue.peek();
            let st_snap = self.player_state.peek().clone();
            let Some((tail_key, req)) =
                build_continue_queue_request(&st_snap, auto_continue_on, play_on_ready)
            else {
                return;
            };

            let mut studio = *self;
            if play_on_ready {
                studio.auto_continue_play_on_ready.set(true);
            }

            if studio.auto_continue_in_flight.peek().as_deref() == Some(tail_key.as_str()) {
                return;
            }

            let my_transfer_gen = *studio.transfer_gen.peek();
            let my_req_id = studio.auto_continue_req_id.peek().wrapping_add(1);
            studio.auto_continue_req_id.set(my_req_id);
            studio.auto_continue_in_flight.set(Some(tail_key));

            spawn(async move {
                let result = match serde_json::to_string(&req) {
                    Ok(body) => {
                        crate::mornye_web::fetch_json::<ContinueQueueResponse>(
                            "POST",
                            "/api/radio/continue",
                            Some(body),
                            10_000,
                        )
                        .await
                    }
                    Err(e) => Err(e.to_string()),
                };

                let is_latest_req = *studio.auto_continue_req_id.peek() == my_req_id;
                if is_latest_req {
                    studio.auto_continue_in_flight.set(None);
                }

                let Ok(resp) = result else {
                    if is_latest_req {
                        studio.auto_continue_play_on_ready.set(false);
                    }
                    return;
                };
                if !is_latest_req || *studio.transfer_gen.peek() != my_transfer_gen {
                    return;
                }
                let should_play = *studio.auto_continue_play_on_ready.peek();
                studio.auto_continue_play_on_ready.set(false);

                if !resp.ok || resp.tracks.is_empty() {
                    return;
                }
                let cur_state = studio.player_state.peek().clone();
                if !*studio.auto_continue.peek()
                    || cur_state.offline_only
                    || cur_state.repeat != RepeatMode::Off
                {
                    return;
                }

                let new_tracks: Vec<PlayerTrack> = resp
                    .tracks
                    .into_iter()
                    .map(|qt| {
                        let mut pt = playback_queue_track_to_player_track(qt);
                        studio.normalize_pending_discovery_track(&mut pt);
                        studio.apply_curation_overrides(&mut pt);
                        pt
                    })
                    .collect();

                let appended =
                    append_auto_continue_tracks(&mut studio.player_state.write(), new_tracks);
                if appended == 0 {
                    return;
                }

                let next_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(next_gen);
                studio.save_local_session_now(auth);
                studio.schedule_server_session_sync(auth, None, false);

                if should_play && studio.player_state.peek().status == PlaybackStatus::Paused {
                    if let Some(dispatcher) = *studio.player_dispatcher.read() {
                        dispatcher.call(PlayerCommand::TrackEnded);
                    }
                }
            });
        }
        #[cfg(not(feature = "web"))]
        {
            let _ = (auth, play_on_ready);
        }
    }

    pub fn navidrome_info(&self) -> Option<NavidromeSessionInfo> {
        self.bootstrap
            .read()
            .as_ref()
            .and_then(|b| b.navidrome.clone())
    }

    pub fn open_share_modal(&mut self, target: ShareModalTarget) {
        self.share_modal.set(Some(target));
    }

    pub fn open_share_track(&mut self, track: &PlayerTrack) {
        if track.id.is_empty() || track.is_discovery {
            return;
        }
        self.open_share_modal(ShareModalTarget::Track {
            song_id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
        });
    }

    pub fn set_live_weather_location(&self, enabled: bool) {
        let mut sig = self.live_weather_location;
        sig.set(enabled);
        #[cfg(target_arch = "wasm32")]
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if enabled {
                let _ = storage.set_item(LIVE_WEATHER_LOCATION_KEY, "1");
            } else {
                let _ = storage.remove_item(LIVE_WEATHER_LOCATION_KEY);
            }
        }
    }

    pub fn next_contextual_mixes_gen(&self) -> u64 {
        let mut gen_sig = self.contextual_mixes_gen;
        let next = (*gen_sig.peek()).wrapping_add(1);
        gen_sig.set(next);
        next
    }

    pub fn apply_contextual_mixes_if_current(
        &self,
        gen: u64,
        mixes: Vec<ContextualMixSummary>,
    ) -> bool {
        if *self.contextual_mixes_gen.peek() != gen {
            return false;
        }
        let mut sig = self.contextual_mixes;
        sig.set(mixes);
        let mut this = *self;
        this.reclassify_playlists();
        true
    }

    pub fn has_active_acquisitions(&self) -> bool {
        self.acquire_states
            .read()
            .values()
            .any(|s| s.badge.is_in_flight())
    }

    pub fn active_transfers_count(&self) -> usize {
        let dl_count = self
            .downloads
            .read()
            .values()
            .filter(|d| d.in_flight())
            .count();
        let acq_count = self
            .acquire_states
            .read()
            .values()
            .filter(|s| s.badge.is_in_flight())
            .count();
        dl_count + acq_count
    }

    /// Count of Acquire & Play requests currently awaiting user action
    /// (`NeedsManualChoice` or `Failed`).
    pub fn acquire_needs_attention_count(&self) -> usize {
        count_acquire_needs_attention(self.acquire_states.read().values())
    }

    /// Count of grouped downloads and Acquire & Play requests currently awaiting user
    /// action (`ImportSkipped` excluding `AlreadyInLibrary`, `Failed`, `NeedsManualChoice`,
    /// or failed Acquire & Play requests).
    pub fn needs_attention_count(&self) -> usize {
        let dl_count = ui::downloads_needs_attention_count(&self.downloads.read());
        dl_count + self.acquire_needs_attention_count()
    }

    /// Pending discovery tracks excluding any items optimistically hidden in the 5s Undo queue
    /// or optimistically kept while awaiting server confirmation.
    pub fn visible_triage_tracks(&self) -> Vec<DiscoveryTrack> {
        let pending = self.pending_drops.read();
        let kept = self.optimistic_kept.read();
        self.triage_tracks
            .read()
            .iter()
            .filter(|t| {
                !pending.is_hidden(&t.id)
                    && !kept.contains(&t.id)
                    && t.song_id
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .is_none_or(|sid| !pending.is_hidden(sid) && !kept.contains(sid))
            })
            .cloned()
            .collect()
    }

    /// Returns `true` when `song_id` belongs to a currently pending discovery track (not
    /// overridden to promoted/owned in this session), even when Navidrome `ReportRealPath` is off.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn is_pending_discovery_song(&self, song_id: &str) -> bool {
        if song_id.is_empty() {
            return false;
        }
        if let Some(Some(explicit)) = self
            .curation_overrides
            .peek()
            .get(song_id)
            .map(|ov| ov.is_discovery)
        {
            return explicit;
        }
        self.pending_discovery_songs.peek().contains_key(song_id)
    }

    /// Non-subscribing normalization for playback commands (`PlayTrack`, `PlayQueue`, etc.)
    /// so pending discovery tracks played from Playlists, Albums, or Search carry `is_discovery = true`
    /// even if Navidrome `ReportRealPath` is disabled.
    pub fn normalize_pending_discovery_track(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        if let Some(ov) = self.curation_overrides.peek().get(&track.id).copied() {
            if let Some(is_disc) = ov.is_discovery {
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
                return;
            }
        }
        if let Some((disc_id, days_rem)) = self.pending_discovery_songs.peek().get(&track.id) {
            track.is_discovery = true;
            if track.discovery_track_id.is_none() {
                track.discovery_track_id = Some(disc_id.clone());
            }
            track.days_remaining = *days_rem;
        }
    }

    /// Applies reactive star/rating/discovery overrides from this session onto a track before rendering.
    pub fn apply_curation_overrides(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        let mut explicit_is_discovery = None;
        if let Some(ov) = self.curation_overrides.read().get(&track.id).copied() {
            if let Some(s) = ov.starred {
                track.starred = s;
            }
            if let Some(r) = ov.rating {
                track.rating = r.min(5);
            }
            if let Some(is_disc) = ov.is_discovery {
                explicit_is_discovery = Some(is_disc);
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
            }
        }
        if explicit_is_discovery.is_none() {
            if let Some((disc_id, days_rem)) = self.pending_discovery_songs.read().get(&track.id) {
                track.is_discovery = true;
                if track.discovery_track_id.is_none() {
                    track.discovery_track_id = Some(disc_id.clone());
                }
                track.days_remaining = *days_rem;
            }
        }
        track.is_offline_cached = self.is_track_cached(&track.id);
    }

    pub fn is_track_cached(&self, track_id: &str) -> bool {
        !track_id.trim().is_empty() && self.offline_cached_map.read().contains_key(track_id)
    }

    pub fn offline_cached_count(&self) -> usize {
        self.offline_cached_map.read().len()
    }

    pub fn offline_cache_bytes(&self) -> u64 {
        self.offline_cached_map
            .read()
            .values()
            .map(|e| e.size_bytes)
            .sum()
    }

    pub fn offline_cache_size_label(&self) -> String {
        crate::offline_cache::format_byte_size(self.offline_cache_bytes())
    }

    pub fn offline_cached_tracks(&self) -> Vec<crate::offline_cache::CachedTrackEntry> {
        let mut entries: Vec<_> = self.offline_cached_map.read().values().cloned().collect();
        entries.sort_by(|a, b| {
            b.cached_at
                .cmp(&a.cached_at)
                .then_with(|| a.title.cmp(&b.title))
        });
        entries
    }

    pub fn offline_cache_progress(&self) -> Option<(usize, usize)> {
        *self.offline_caching_progress.read()
    }

    pub fn is_caching_track(&self, track_id: &str) -> bool {
        !track_id.is_empty() && self.offline_caching_ids.read().contains(track_id)
    }

    pub fn cache_tracks_offline(&self, tracks: Vec<PlayerTrack>) {
        self.cache_tracks_offline_with_album(tracks, None);
    }

    pub fn cache_tracks_offline_with_album(
        &self,
        tracks: Vec<PlayerTrack>,
        album_id: Option<String>,
    ) {
        let Some(nav) = self.navidrome_info() else {
            let mut studio = *self;
            studio.show_toast("Connect Navidrome in Settings to download tracks offline.");
            return;
        };

        let cached_snapshot = self.offline_cached_map.peek().clone();
        let active_snapshot = self.offline_caching_ids.peek().clone();
        let mut seen = HashSet::new();
        let mut queue: Vec<PlayerTrack> = Vec::new();
        let mut had_playable = false;
        for track in tracks {
            if track.id.trim().is_empty() {
                continue;
            }
            had_playable = true;
            if cached_snapshot.contains_key(&track.id)
                || active_snapshot.contains(&track.id)
                || !seen.insert(track.id.clone())
            {
                continue;
            }
            queue.push(track);
        }

        if queue.is_empty() {
            if had_playable {
                let mut studio = *self;
                studio.show_toast("All tracks are already saved offline.");
            }
            return;
        }

        let mut studio = *self;
        let total = queue.len();
        let op_gen = *studio.offline_op_gen.peek();
        {
            let mut active = studio.offline_caching_ids.write();
            for t in &queue {
                active.insert(t.id.clone());
            }
        }
        studio.offline_caching_progress.set(Some((0, total)));

        spawn(async move {
            let mut saved = 0usize;
            let mut failed = 0usize;
            let mut last_err: Option<String> = None;

            for (idx, track) in queue.into_iter().enumerate() {
                if *studio.offline_op_gen.peek() != op_gen {
                    studio.offline_caching_ids.write().remove(&track.id);
                    return;
                }
                let meta =
                    crate::offline_cache::CachedTrackMeta::from_player_track(&track, album_id.clone());
                let stream_url = ui::subsonic_stream_url(&nav, &track.id);
                match crate::offline_cache::cache_track(&meta, &stream_url).await {
                    Ok(_) => {
                        if *studio.offline_op_gen.peek() != op_gen {
                            let _ = crate::offline_cache::remove_cached_track(&track.id).await;
                            return;
                        }
                        let map: HashMap<String, crate::offline_cache::CachedTrackEntry> =
                            crate::offline_cache::load_offline_index()
                                .into_iter()
                                .map(|e| (e.id.clone(), e))
                                .collect();
                        studio.offline_cached_map.set(map);
                        saved += 1;
                    }
                    Err(err) => {
                        failed += 1;
                        last_err = Some(err);
                    }
                }
                studio.offline_caching_ids.write().remove(&track.id);
                if *studio.offline_op_gen.peek() == op_gen {
                    studio.offline_caching_progress.set(Some((idx + 1, total)));
                }
            }

            if *studio.offline_op_gen.peek() == op_gen {
                studio.offline_caching_progress.set(None);
                if failed == 0 {
                    studio.show_toast(if saved == 1 {
                        "Saved 1 track offline".to_string()
                    } else {
                        format!("Saved {saved} tracks offline")
                    });
                } else if saved > 0 {
                    studio.show_toast(format!(
                        "Saved {saved} of {total} tracks offline ({failed} failed)"
                    ));
                } else if let Some(err) = last_err {
                    studio.show_toast(format!("Offline download failed: {err}"));
                }
            }
        });
    }

    pub fn remove_tracks_offline(&self, track_ids: Vec<String>) {
        let ids: Vec<String> = track_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty())
            .collect();
        if ids.is_empty() {
            return;
        }
        let mut studio = *self;
        let op_gen = *studio.offline_op_gen.peek();
        spawn(async move {
            let mut removed = 0usize;
            for id in ids {
                if *studio.offline_op_gen.peek() != op_gen {
                    return;
                }
                if crate::offline_cache::remove_cached_track(&id).await.is_ok() {
                    studio.offline_cached_map.write().remove(&id);
                    removed += 1;
                }
            }
            if removed > 0 {
                studio.show_toast(if removed == 1 {
                    "Removed 1 track from offline storage".to_string()
                } else {
                    format!("Removed {removed} tracks from offline storage")
                });
            }
        });
    }

    pub fn clear_all_offline_cache(&self) {
        let mut studio = *self;
        let next_gen = studio.offline_op_gen.peek().wrapping_add(1);
        studio.offline_op_gen.set(next_gen);
        studio.offline_caching_ids.write().clear();
        studio.offline_caching_progress.set(None);
        studio.offline_cached_map.write().clear();
        spawn(async move {
            match crate::offline_cache::clear_offline_cache().await {
                Ok(()) => studio.show_toast("Cleared offline music cache"),
                Err(err) => studio.show_toast(format!("Could not clear offline cache: {err}")),
            }
        });
    }

    fn record_curation_override(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
    ) {
        self.record_curation_override_with_discovery(song_id, starred, rating, None);
    }

    fn record_curation_override_with_discovery(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
        is_discovery: Option<bool>,
    ) {
        if song_id.is_empty() {
            return;
        }
        let mut map = self.curation_overrides.write();
        let entry = map.entry(song_id.to_string()).or_default();
        if let Some(s) = starred {
            entry.starred = Some(s);
        }
        if let Some(r) = rating {
            entry.rating = Some(r.min(5));
        }
        if let Some(disc) = is_discovery {
            entry.is_discovery = Some(disc);
        }
        drop(map);

        // Keep `inspected_track` synchronized immediately
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            if !t.id.is_empty() && t.id == song_id {
                if let Some(s) = starred {
                    t.starred = s;
                }
                if let Some(r) = rating {
                    t.rating = r.min(5);
                }
                if let Some(disc) = is_discovery {
                    t.is_discovery = disc;
                    if !disc {
                        t.days_remaining = None;
                    }
                }
            }
        }
    }

    fn finalize_inspected_promoted_discovery(
        &mut self,
        effective_id: &str,
        orig_song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            let matches = (!effective_id.is_empty() && t.id == effective_id)
                || (!orig_song_id.is_empty() && t.id == orig_song_id)
                || discovery_track_id
                    .filter(|d| !d.is_empty())
                    .is_some_and(|did| t.discovery_track_id.as_deref() == Some(did));
            if matches {
                t.is_discovery = false;
                t.discovery_track_id = None;
                t.days_remaining = None;
            }
        }
    }

    fn set_triage_rating(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
        rating: u8,
    ) {
        let clamped = rating.min(5);
        let stored = (clamped > 0).then_some(clamped);
        let mut triage = self.triage_tracks.write();
        for dt in triage.iter_mut() {
            let match_song = !song_id.is_empty() && dt.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| dt.id == did);
            if match_song || match_disc {
                dt.rating = stored;
            }
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        let next_gen = self.toast_gen.peek().wrapping_add(1);
        self.toast_gen.set(next_gen);
        self.toast_notice.set(Some(text));
    }

    pub fn dismiss_toast(&mut self) {
        self.toast_notice.set(None);
    }

    pub fn dismiss_acquire_state(&mut self, key: &str) {
        self.acquire_states.write().remove(key);
    }

    pub fn open_create_playlist(
        &mut self,
        initial_name: impl Into<String>,
        initial_song_ids: Vec<String>,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Create {
            initial_name: initial_name.into(),
            initial_song_ids,
        }));
    }

    pub fn open_edit_playlist(
        &mut self,
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Edit {
            playlist_id,
            initial_name,
            initial_comment,
            initial_public,
        }));
    }

    pub fn open_add_to_playlist(
        &mut self,
        item_label: impl Into<String>,
        song_ids: Vec<String>,
    ) {
        let clean_ids: Vec<String> = song_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty())
            .collect();
        if clean_ids.is_empty() {
            self.show_toast("This track is not in Navidrome yet.");
            return;
        }
        self.playlist_modal
            .set(Some(PlaylistModalState::AddTracks {
                item_label: item_label.into(),
                song_ids: clean_ids,
            }));
    }

    pub fn static_playlist_targets(&self) -> Vec<ui::PlaylistTargetOption> {
        self.playlists
            .read()
            .iter()
            .filter(|pl| !pl.is_smart && !pl.category.is_soulbeet_mix())
            .map(|pl| ui::PlaylistTargetOption {
                id: pl.id.clone(),
                name: pl.name.clone(),
                song_count: pl.song_count,
            })
            .collect()
    }

    /// Triggers a root-scoped playlist list refresh in `StudioShell` so navigating away
    /// immediately after a mutation never cancels the in-flight refresh.
    pub fn refresh_playlists(&mut self) {
        let next = self.playlists_refresh_tick.peek().wrapping_add(1);
        self.playlists_refresh_tick.set(next);
    }

    /// Triggers a root-scoped contextual mixes refresh in `StudioShell` so navigating away
    /// immediately after toggling settings never cancels the in-flight fetch.
    pub fn refresh_contextual_mixes(&mut self) {
        let next = self.contextual_mixes_refresh_tick.peek().wrapping_add(1);
        self.contextual_mixes_refresh_tick.set(next);
    }

    /// Records a committed drop so active mix detail views prune the dropped track
    /// immediately without flicker, silently refetch the mix (and auto-refilled tracks),
    /// and update root-scoped contextual mix summaries.
    pub fn notify_mix_drop_committed(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let next = self.mix_refresh_tick.peek().wrapping_add(1);
        {
            let mut log = self.committed_drops.write();
            log.push((
                next,
                song_id.to_string(),
                discovery_track_id.map(str::to_string),
            ));
            if log.len() > 16 {
                let excess = log.len() - 16;
                log.drain(0..excess);
            }
        }
        self.mix_refresh_tick.set(next);
        self.refresh_contextual_mixes();
    }

    /// Resolves an artist name in Navidrome and opens `/artist/:id`, falling back to Search.
    pub fn navigate_to_artist(&mut self, nav: dioxus::router::Navigator, artist_name: String) {
        let trimmed = artist_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            self.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
            return;
        };
        let mut studio = *self;
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(artist) = hits
                    .artists
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.artists.first())
                {
                    nav.push(crate::Route::ArtistDetailPage {
                        id: artist.id.clone(),
                    });
                    return;
                }
            }
            studio.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
        });
    }

    /// Resolves an album name in Navidrome and opens `/album/:id`, falling back to Search.
    pub fn navigate_to_album(&mut self, nav: dioxus::router::Navigator, album_name: String) {
        let trimmed = album_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            self.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
            return;
        };
        let mut studio = *self;
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(album) = hits
                    .albums
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.albums.first())
                {
                    nav.push(crate::Route::AlbumDetailPage {
                        id: album.id.clone(),
                    });
                    return;
                }
            }
            studio.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
        });
    }

    pub fn send_connect(&self, msg: ConnectClientMessage) {
        if let Some(tx) = self.connect_outbound.peek().as_ref() {
            let _ = tx.unbounded_send(msg);
        }
    }

    pub fn toggle_drawer(&mut self, tab: DrawerTab) {
        let current = *self.drawer_tab.peek();
        if current == Some(tab) {
            self.drawer_tab.set(None);
        } else {
            self.drawer_tab.set(Some(tab));
        }
    }

    pub fn inspect_track(&mut self, auth: Auth, mut track: PlayerTrack) {
        self.apply_curation_overrides(&mut track);
        let song_id = track.id.clone();
        self.inspected_track.set(Some(track));
        self.drawer_tab.set(Some(DrawerTab::Inspector));
        if !song_id.is_empty() {
            self.fetch_guard_preview(auth, song_id);
        }
    }

    pub fn track_from_discovery(&self, dt: &DiscoveryTrack) -> PlayerTrack {
        let days_remaining = discovery_track_days_remaining(dt, &self.discovery_lifetimes.read());
        let nav = self.navidrome_info();
        let song_id = dt.song_id.clone().unwrap_or_default();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !song_id.is_empty())
            .map(|_| web_cover_art_url(&song_id, 256));
        let reason_label = dt
            .reason
            .as_deref()
            .map(format_candidate_reason)
            .or_else(|| Some(format!("{} discovery", dt.profile)));
        let mut track = PlayerTrack {
            id: song_id.clone(),
            title: dt.title.clone(),
            artist: dt.artist.clone(),
            album: (!dt.album.is_empty()).then(|| dt.album.clone()),
            cover_art_url,
            cover_art_id: (!song_id.is_empty()).then_some(song_id),
            duration_secs: None,
            is_discovery: true,
            discovery_track_id: Some(dt.id.clone()),
            days_remaining,
            starred: false,
            rating: dt.rating.unwrap_or(0).min(5),
            codec_badge: None,
            is_offline_cached: false,
            reason_label,
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    /// Maps all currently visible pending discovery tracks with a playable Navidrome song ID
    /// into a continuous triage playback queue.
    pub fn triage_queue_tracks(&self, visible: &[DiscoveryTrack]) -> Vec<PlayerTrack> {
        visible
            .iter()
            .map(|dt| self.track_from_discovery(dt))
            .filter(|t| !t.id.is_empty())
            .collect()
    }

    /// Enqueues the full pending triage list starting at `selected` (or toggles play/pause when
    /// `selected` is already active inside the triage queue so pausing/resuming never restarts).
    pub fn play_or_toggle_triage(
        &self,
        player: PlayerContext,
        visible: &[DiscoveryTrack],
        selected: &PlayerTrack,
        allow_toggle_pause: bool,
    ) {
        if selected.id.is_empty() {
            player.play_track(selected.clone());
            return;
        }
        let queue = self.triage_queue_tracks(visible);
        if allow_toggle_pause {
            if player.is_track_playing(&selected.id) {
                player.toggle_play_pause();
                return;
            }
            let is_paused_in_triage_queue = {
                let st_sig = player.state_signal();
                let st = st_sig.read();
                st.current_track
                    .as_ref()
                    .is_some_and(|t| t.id == selected.id)
                    && st.queue_index.is_some_and(|idx| {
                        let upcoming = st.queue.get(idx..).unwrap_or(&[]);
                        let all_upcoming_in_triage = !upcoming.is_empty()
                            && upcoming
                                .iter()
                                .all(|q| queue.iter().any(|tq| tq.id == q.id));
                        all_upcoming_in_triage && (st.queue.len() > 1 || queue.len() <= 1)
                    })
            };
            if is_paused_in_triage_queue {
                player.toggle_play_pause();
                return;
            }
        }
        if let Some(start_index) = queue.iter().position(|t| t.id == selected.id) {
            player.play_queue(queue, start_index);
        } else {
            player.play_track(selected.clone());
        }
    }

    pub fn track_from_contextual(&self, ct: &ContextualMixTrack) -> PlayerTrack {
        let nav = self.navidrome_info();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !ct.song_id.is_empty())
            .map(|_| web_cover_art_url(&ct.song_id, 256));
        let mut track = PlayerTrack {
            id: ct.song_id.clone(),
            title: ct.title.clone(),
            artist: ct.artist.clone(),
            album: ct.album.clone(),
            cover_art_url,
            cover_art_id: (!ct.song_id.is_empty()).then(|| ct.song_id.clone()),
            duration_secs: ct.duration_s,
            is_discovery: !ct.owned || ct.discovery_track_id.is_some(),
            discovery_track_id: ct.discovery_track_id.clone(),
            days_remaining: None,
            starred: ct.starred,
            rating: ct.rating.unwrap_or(0).min(5),
            codec_badge: None,
            is_offline_cached: false,
            reason_label: ct.reason.as_ref().map(format_candidate_reason),
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    pub fn sync_playlist_count(&mut self, playlist_id: &str, count: u32) {
        if playlist_id.is_empty() {
            return;
        }
        let mut list = self.playlists.write();
        if let Some(pl) = list.iter_mut().find(|p| p.id == playlist_id) {
            pl.song_count = count;
        }
    }

    pub fn reclassify_playlists(&mut self) {
        let mixes = self.contextual_mixes.peek().clone();
        let mut list = self.playlists.write();
        for pl in list.iter_mut() {
            pl.category = ui::classify_playlist_category(
                &pl.id,
                Some(&pl.comment),
                pl.is_smart,
                &mixes,
            );
        }
    }

    pub fn fetch_lyrics_for(&mut self, auth: Auth, track: PlayerTrack) {
        let next_req = self.lyrics_req_id.peek().wrapping_add(1);
        self.lyrics_req_id.set(next_req);
        if track.id.is_empty() {
            self.lyrics.set(Vec::new());
            self.lyrics_song_id.set(None);
            self.lyrics_loading.set(false);
            self.lyrics_fetched.set(false);
            self.lyrics_error.set(None);
            return;
        }
        let song_id = track.id.clone();
        let artist = Some(track.artist.clone());
        let title = Some(track.title.clone());
        self.lyrics.set(Vec::new());
        self.lyrics_song_id.set(Some(song_id.clone()));
        self.lyrics_loading.set(true);
        self.lyrics_fetched.set(false);
        self.lyrics_error.set(None);

        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_track_lyrics(song_id.clone(), artist, title))
                .await
            {
                Ok(entries) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics.set(entries);
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
                Err(e) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics_error.set(Some(friendly_error(&e)));
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
            }
        });
    }

    pub fn fetch_guard_preview(&mut self, auth: Auth, song_id: String) {
        if song_id.is_empty() {
            return;
        }
        let next_req = self.guard_preview_req_id.peek().wrapping_add(1);
        self.guard_preview_req_id.set(next_req);
        self.inspector_guard_loading.set(true);
        let mut studio = *self;
        spawn(async move {
            let result = auth.call(api::curation_guard_preview(song_id)).await;
            if *studio.guard_preview_req_id.peek() != next_req {
                return;
            }
            match result {
                Ok(preview) => {
                    studio.inspector_guard_preview.set(Some(preview));
                }
                Err(e) => {
                    warn!("Guard preview failed: {e}");
                }
            }
            studio.inspector_guard_loading.set(false);
        });
    }

    pub fn keep_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        let mut studio = *self;
        let title = track.title.clone();
        let disc_id = track.discovery_track_id.clone();
        let orig_song_id = track.id.clone();
        let prev_is_discovery = track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &orig_song_id);

        // Synchronous dual-key in-flight guard blocks rapid double-clicks across surfaces
        if guard_keys
            .iter()
            .any(|k| self.in_flight_triage.peek().contains(k))
        {
            return;
        }
        if !guard_keys.is_empty() {
            let mut in_flight = self.in_flight_triage.write();
            for key in &guard_keys {
                in_flight.insert(key.clone());
            }
        }
        {
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        // Immediate optimistic UI update (0ms card removal; never stamps fake star ratings!)
        // Preserve `discovery_track_id` until server confirmation so rollback can always match.
        if !orig_song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &orig_song_id,
                None,
                None,
                true,
            );
            self.record_curation_override_with_discovery(
                &orig_song_id,
                None,
                None,
                Some(false),
            );
        }
        if let Some(ref did) = disc_id {
            if !did.is_empty() && *did != orig_song_id {
                player
                    .state_signal()
                    .write()
                    .apply_curation_update(did, None, None, true);
            }
        }
        {
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        let req = KeepTrackRequest {
            song_id: orig_song_id.clone(),
            discovery_track_id: disc_id.clone(),
            target_folder_id: None,
        };

        spawn(async move {
            match auth.call(api::curation_keep(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else if !orig_song_id.is_empty() {
                        orig_song_id.clone()
                    } else {
                        disc_id.clone().unwrap_or_default()
                    };
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            None,
                            None,
                            true,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            None,
                            None,
                            Some(false),
                        );
                    }
                    {
                        let mut st = player.state_signal();
                        let mut w = st.write();
                        w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                        if !orig_song_id.is_empty() && orig_song_id != effective_id {
                            w.finalize_promoted_discovery(&orig_song_id, disc_id.as_deref());
                        }
                    }
                    studio.finalize_inspected_promoted_discovery(
                        &effective_id,
                        &orig_song_id,
                        disc_id.as_deref(),
                    );
                    studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                        kept.remove(&effective_id);
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if res.archival_upgrade_queued {
                        studio.show_toast(format!(
                            "Kept \"{title}\" in library · archival FLAC upgrade queued"
                        ));
                    } else {
                        studio.show_toast(format!("Kept \"{title}\" in permanent library"));
                    }
                }
                Err(e) => {
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if prev_is_discovery {
                        if !orig_song_id.is_empty() {
                            studio.record_curation_override_with_discovery(
                                &orig_song_id,
                                None,
                                None,
                                Some(true),
                            );
                        }
                        player.state_signal().write().restore_discovery_state(
                            &orig_song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    studio.show_toast(format!("Keep failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn star_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let title = track.title.clone();
        let track_for_list = track.clone();
        let is_disc_promote = starred && track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &song_id);

        if is_disc_promote {
            if guard_keys
                .iter()
                .any(|k| self.in_flight_triage.peek().contains(k))
            {
                return;
            }
            if !guard_keys.is_empty() {
                let mut in_flight = self.in_flight_triage.write();
                for key in &guard_keys {
                    in_flight.insert(key.clone());
                }
            }
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        let req = StarTrackRequest {
            song_id: song_id.clone(),
            starred,
            discovery_track_id: disc_id.clone(),
        };

        // Optimistic UI update across player + visible TrackRows + triage deck (never stamps fake stars!)
        // Preserve `discovery_track_id` until server confirmation so error rollback always matches.
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                Some(starred),
                None,
                is_disc_promote,
            );
            studio.record_curation_override_with_discovery(
                &song_id,
                Some(starred),
                None,
                is_disc_promote.then_some(false),
            );
        }
        if is_disc_promote {
            if let Some(ref did) = disc_id {
                if !did.is_empty() && *did != song_id {
                    player.state_signal().write().apply_curation_update(
                        did,
                        Some(starred),
                        None,
                        true,
                    );
                }
            }
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.starred = starred;
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_star(req)).await {
                Ok(res) => {
                    let final_starred = res.starred.unwrap_or(starred);
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let promoted = res.promoted_discovery || is_disc_promote;
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted.then_some(false),
                        );
                        studio.sync_starred_list(
                            &track_for_list,
                            &effective_id,
                            final_starred,
                            None,
                        );
                    }
                    if promoted {
                        {
                            let mut st = player.state_signal();
                            let mut w = st.write();
                            w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                            if !song_id.is_empty() && song_id != effective_id {
                                w.finalize_promoted_discovery(&song_id, disc_id.as_deref());
                            }
                        }
                        studio.finalize_inspected_promoted_discovery(
                            &effective_id,
                            &song_id,
                            disc_id.as_deref(),
                        );
                        studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                        studio.show_toast(format!(
                            "Favorited & kept \"{title}\" in permanent library"
                        ));
                    }
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                            kept.remove(&effective_id);
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                    }
                }
                Err(e) => {
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                        if song_id.is_empty() {
                            if let Some(ref did) = disc_id {
                                if !did.is_empty() {
                                    player.state_signal().write().apply_curation_update(
                                        did,
                                        Some(!starred),
                                        None,
                                        false,
                                    );
                                }
                            }
                        }
                        player.state_signal().write().restore_discovery_state(
                            &song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.starred = !starred;
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            Some(!starred),
                            None,
                            false,
                        );
                        studio.record_curation_override_with_discovery(
                            &song_id,
                            Some(!starred),
                            None,
                            is_disc_promote.then_some(true),
                        );
                    }
                    studio.show_toast(format!("Star failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn rate_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        rating: u8,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let prev_rating = track.rating;
        let clamped_rating = rating.min(5);
        let req = RateTrackRequest {
            song_id: song_id.clone(),
            rating: clamped_rating,
            discovery_track_id: disc_id.clone(),
        };

        // Pure 1-5 star rating everywhere (never promotes or drops discovery tracks!)
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                None,
                Some(clamped_rating),
                false,
            );
            studio.record_curation_override(&song_id, None, Some(clamped_rating));
        } else if let Some(ref did) = disc_id {
            if !did.is_empty() {
                player.state_signal().write().apply_curation_update(
                    did,
                    None,
                    Some(clamped_rating),
                    false,
                );
            }
        }
        studio.set_triage_rating(&song_id, disc_id.as_deref(), clamped_rating);
        {
            let mut stars = studio.starred_tracks.write();
            if let Some(slot) = stars
                .iter_mut()
                .find(|t| !song_id.is_empty() && t.id == song_id)
            {
                slot.rating = clamped_rating;
            }
        }
        {
            let mut inspected = studio.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.rating = clamped_rating;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_rate(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let final_rating = res.rating.unwrap_or(clamped_rating).min(5);
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                            false,
                        );
                        studio.record_curation_override(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                        );
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == effective_id) {
                            slot.rating = final_rating;
                            if let Some(s) = res.starred {
                                slot.starred = s;
                            }
                        }
                    }
                    studio.set_triage_rating(&effective_id, disc_id.as_deref(), final_rating);
                    if (1..=2).contains(&final_rating) {
                        studio.submit_playback_feedback(auth, &track, FeedbackSignal::LowRating);
                    }
                }
                Err(e) => {
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            None,
                            Some(prev_rating),
                            false,
                        );
                        studio.record_curation_override(&song_id, None, Some(prev_rating));
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == song_id) {
                            slot.rating = prev_rating;
                        }
                    } else if let Some(ref did) = disc_id {
                        if !did.is_empty() {
                            player.state_signal().write().apply_curation_update(
                                did,
                                None,
                                Some(prev_rating),
                                false,
                            );
                        }
                    }
                    studio.set_triage_rating(&song_id, disc_id.as_deref(), prev_rating);
                    {
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.rating = prev_rating;
                            }
                        }
                    }
                    studio.show_toast(format!("Rating failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    fn sync_starred_list(
        &mut self,
        track: &PlayerTrack,
        effective_id: &str,
        starred: bool,
        rating: Option<u8>,
    ) {
        if effective_id.is_empty() {
            return;
        }
        let mut list = self.starred_tracks.write();
        if starred {
            if let Some(existing) = list.iter_mut().find(|t| t.id == effective_id) {
                existing.starred = true;
                if let Some(r) = rating {
                    existing.rating = r.min(5);
                }
            } else {
                let mut added = track.clone();
                added.id = effective_id.to_string();
                added.starred = true;
                added.is_discovery = false;
                added.discovery_track_id = None;
                if let Some(r) = rating {
                    added.rating = r.min(5);
                }
                list.insert(0, added);
            }
        } else {
            list.retain(|t| t.id != effective_id);
        }
    }

    fn prune_triage_entry(&mut self, song_id: &str, discovery_track_id: Option<&str>) {
        self.triage_tracks.write().retain(|t| {
            let match_song = !song_id.is_empty() && t.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| t.id == did);
            !(match_song || match_disc)
        });
    }

    /// Context-aware drop/remove:
    /// - Pending Discovery: captures queue position for Undo, skips immediately if playing,
    ///   hides optimistically, and shows 5s Undo snackbar.
    /// - Permanent Library: opens loading modal immediately while `curation_guard_preview` resolves.
    pub fn drop_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        if track.is_discovery {
            let prior_idx = if !track.id.is_empty() {
                player
                    .state_signal()
                    .peek()
                    .queue
                    .iter()
                    .position(|t| t.id == track.id)
            } else {
                None
            };
            if !track.id.is_empty() {
                player.remove_track_from_queue(&track.id);
            }
            let displaced = self.pending_drops.write().stage_drop(
                track.id.clone(),
                track.discovery_track_id.clone(),
                track.title.clone(),
                track.artist.clone(),
            );
            if let Some(idx) = prior_idx {
                if let Some(active_key) = self
                    .pending_drops
                    .peek()
                    .active()
                    .map(|item| item.key.clone())
                {
                    self.dropped_queue_backup
                        .set(Some((active_key, idx, track.clone())));
                }
            } else {
                self.dropped_queue_backup.set(None);
            }
            if let Some(prev) = displaced {
                self.commit_pending_drop(auth, prev);
            }
            return;
        }

        if track.id.is_empty() {
            return;
        }
        let mut studio = *self;
        let song_id = track.id.clone();
        studio.guard_modal.set(None);
        studio.guard_modal_loading.set(Some(track.clone()));
        spawn(async move {
            match auth.call(api::curation_guard_preview(song_id)).await {
                Ok(preview) => {
                    // Respect user cancelling the loading modal before preview returned.
                    if studio
                        .guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|t| t.id == track.id)
                    {
                        studio.guard_modal_loading.set(None);
                        studio.guard_modal.set(Some(GuardModalState {
                            track,
                            preview,
                            busy: false,
                        }));
                    }
                }
                Err(e) => {
                    if studio
                        .guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|t| t.id == track.id)
                    {
                        studio.guard_modal_loading.set(None);
                    }
                    studio.show_toast(format!("Guard check failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn undo_pending_drop(&mut self, player: PlayerContext) {
        let restored = self.pending_drops.write().undo_active();
        if let Some(restored) = restored {
            if let Some((backup_key, idx, track)) = self.dropped_queue_backup.write().take() {
                if backup_key == restored.key {
                    player.insert_track_at(idx, track);
                }
            }
            self.show_toast(format!("Restored \"{}\"", restored.title));
        }
    }

    /// Commits the active pending drop ONLY if its toast key matches `key`, preventing a
    /// stale timer from committing a subsequent drop.
    pub fn dismiss_and_commit_active_drop(&mut self, auth: Auth, key: String) {
        let item = self.pending_drops.write().commit_active_if_key(&key);
        if let Some(item) = item {
            self.commit_pending_drop(auth, item);
        }
    }

    /// Awaits any staged pending-discovery drop right before sign-out so the user's drop
    /// is never silently discarded when their session ends.
    pub async fn flush_pending_drops_now(&mut self, auth: Auth) {
        let item = self.pending_drops.write().drain_active();
        if let Some(item) = item {
            let req = DropTrackRequest {
                song_id: item.song_id.clone(),
                discovery_track_id: item.discovery_track_id.clone(),
                confirm_delete: false,
                reason: None,
            };
            let _ = auth.call(api::curation_drop(req)).await;
            self.pending_drops.write().finish_committed(&item);
        }
    }

    pub fn commit_pending_drop(&mut self, auth: Auth, item: PendingDropItem) {
        let mut studio = *self;
        let req = DropTrackRequest {
            song_id: item.song_id.clone(),
            discovery_track_id: item.discovery_track_id.clone(),
            confirm_delete: false,
            reason: None,
        };
        spawn(async move {
            match auth.call(api::curation_drop(req)).await {
                Ok(_) => {
                    studio.prune_triage_entry(&item.song_id, item.discovery_track_id.as_deref());
                    studio.notify_mix_drop_committed(
                        &item.song_id,
                        item.discovery_track_id.as_deref(),
                    );
                    studio.pending_drops.write().finish_committed(&item);
                    let dropped_track = PlayerTrack {
                        id: item.song_id.clone(),
                        title: item.title.clone(),
                        artist: item.artist.clone(),
                        is_discovery: true,
                        discovery_track_id: item.discovery_track_id.clone(),
                        ..Default::default()
                    };
                    studio.submit_playback_feedback(auth, &dropped_track, FeedbackSignal::Drop);
                }
                Err(e) => {
                    studio.pending_drops.write().restore_failed(&item);
                    studio.show_toast(format!(
                        "Could not drop \"{}\": {}",
                        item.title,
                        friendly_error(&e)
                    ));
                }
            }
        });
    }

    /// Executes the Multi-Listener Delete Guard modal confirmation cleanly per mode:
    /// - `ListenerProtected`: directly calls `curation_star(false)` + `curation_rate(1)` so
    ///   Navidrome persists the unstar+1★ AND there is zero TOCTOU disk-deletion hazard.
    /// - `PermanentDelete`: calls `curation_drop(confirm_delete: true)` and handles
    ///   `ConfirmationRequired` / `DeletedFromLibrary` / `ProtectedAndUnstarred`.
    /// - `PendingDiscovery`: calls `curation_drop(confirm_delete: false)` and prunes triage.
    /// - `HardBlocked`: closes cleanly with zero mutation.
    pub fn confirm_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let Some(current_modal) = self.guard_modal.peek().clone() else {
            return;
        };
        if current_modal.busy {
            return;
        }

        let mode = classify_guard_mode(&current_modal.preview);
        if mode == GuardModalMode::HardBlocked {
            self.guard_modal.set(None);
            return;
        }

        if let Some(m) = self.guard_modal.write().as_mut() {
            m.busy = true;
        }

        let mut studio = *self;
        let track = current_modal.track;

        spawn(async move {
            match mode {
                GuardModalMode::ListenerProtected => {
                    let unstar = auth
                        .call(api::curation_star(StarTrackRequest {
                            song_id: track.id.clone(),
                            starred: false,
                            discovery_track_id: None,
                        }))
                        .await;
                    let rate_down = auth
                        .call(api::curation_rate(RateTrackRequest {
                            song_id: track.id.clone(),
                            rating: 1,
                            discovery_track_id: None,
                        }))
                        .await;
                    match (unstar, rate_down) {
                        (Ok(_), Ok(_)) => {
                            studio.guard_modal.set(None);
                            if !track.id.is_empty() {
                                player.state_signal().write().apply_curation_update(
                                    &track.id,
                                    Some(false),
                                    Some(1),
                                    false,
                                );
                                studio.record_curation_override(&track.id, Some(false), Some(1));
                                studio.starred_tracks.write().retain(|t| t.id != track.id);
                                if player.is_track_current(&track.id) {
                                    studio.suppress_next_quick_skip.set(true);
                                    player.next();
                                }
                            }
                            studio.notify_mix_drop_committed(
                                &track.id,
                                track.discovery_track_id.as_deref(),
                            );
                            studio.submit_playback_feedback(auth, &track, FeedbackSignal::Drop);
                            studio.show_toast(
                                "File kept for other listeners: unstarred & hidden from your mixes",
                            );
                        }
                        (Err(e), _) | (_, Err(e)) => {
                            if let Some(m) = studio.guard_modal.write().as_mut() {
                                m.busy = false;
                            }
                            studio.show_toast(format!(
                                "Could not hide track: {}",
                                friendly_error(&e)
                            ));
                        }
                    }
                }
                GuardModalMode::PermanentDelete | GuardModalMode::PendingDiscovery => {
                    let req = DropTrackRequest {
                        song_id: track.id.clone(),
                        discovery_track_id: track.discovery_track_id.clone(),
                        confirm_delete: mode == GuardModalMode::PermanentDelete,
                        reason: None,
                    };
                    match auth.call(api::curation_drop(req)).await {
                        Ok(res) => match res.action {
                            CurationAction::ConfirmationRequired => {
                                if let Some(m) = studio.guard_modal.write().as_mut() {
                                    m.busy = false;
                                    if let Some(updated_preview) = res.guard_preview {
                                        m.preview = updated_preview;
                                    }
                                }
                                studio.show_toast(res.message);
                            }
                            CurationAction::DroppedDiscovery => {
                                studio.guard_modal.set(None);
                                studio.prune_triage_entry(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                if !track.id.is_empty() {
                                    studio.mark_song_deleted(&track.id);
                                    player.remove_track_from_queue(&track.id);
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.submit_playback_feedback(auth, &track, FeedbackSignal::Drop);
                                studio.show_toast(res.message);
                            }
                            CurationAction::DeletedFromLibrary => {
                                studio.guard_modal.set(None);
                                if !track.id.is_empty() {
                                    studio.mark_song_deleted(&track.id);
                                    studio.starred_tracks.write().retain(|t| t.id != track.id);
                                    player.remove_track_from_queue(&track.id);
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.submit_playback_feedback(auth, &track, FeedbackSignal::Drop);
                                studio.show_toast(res.message);
                            }
                            CurationAction::ProtectedAndUnstarred => {
                                studio.guard_modal.set(None);
                                if !track.id.is_empty() {
                                    player.state_signal().write().apply_curation_update(
                                        &track.id,
                                        Some(false),
                                        Some(1),
                                        false,
                                    );
                                    studio.record_curation_override(
                                        &track.id,
                                        Some(false),
                                        Some(1),
                                    );
                                    studio.starred_tracks.write().retain(|t| t.id != track.id);
                                    if player.is_track_current(&track.id) {
                                        studio.suppress_next_quick_skip.set(true);
                                        player.next();
                                    }
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.submit_playback_feedback(auth, &track, FeedbackSignal::Drop);
                                studio.show_toast(res.message);
                            }
                            _ => {
                                studio.guard_modal.set(None);
                                studio.show_toast(res.message);
                            }
                        },
                        Err(e) => {
                            if let Some(m) = studio.guard_modal.write().as_mut() {
                                m.busy = false;
                            }
                            studio.show_toast(format!("Action failed: {}", friendly_error(&e)));
                        }
                    }
                }
                GuardModalMode::HardBlocked => {
                    studio.guard_modal.set(None);
                }
            }
        });
    }

    pub fn mark_song_deleted(&mut self, song_id: &str) {
        if song_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_song_ids.write();
        if !ids.iter().any(|existing| existing == song_id) {
            ids.push(song_id.to_string());
            if ids.len() > 256 {
                let excess = ids.len() - 256;
                ids.drain(0..excess);
            }
        }
    }

    pub fn mark_album_deleted(&mut self, album_id: &str) {
        if album_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_album_ids.write();
        if !ids.iter().any(|existing| existing == album_id) {
            ids.push(album_id.to_string());
            if ids.len() > 128 {
                let excess = ids.len() - 128;
                ids.drain(0..excess);
            }
        }
        drop(ids);
        self.recent_albums.write().retain(|a| a.id != album_id);
    }

    /// Evaluates Soulbeet's Multi-Listener Delete Guard across every track in `album_id` and opens
    /// the global `AlbumDeleteGuardModal` for confirmation.
    pub fn drop_album(
        &mut self,
        auth: Auth,
        album_id: String,
        album_name: String,
        artist: String,
    ) {
        if album_id.trim().is_empty() {
            return;
        }
        let mut studio = *self;
        let loading_id = album_id.clone();
        studio.album_guard_modal.set(None);
        studio.album_guard_modal_loading.set(Some(AlbumGuardLoading {
            album_id: album_id.clone(),
            album_name,
            artist,
        }));
        spawn(async move {
            match auth.call(api::curation_album_guard_preview(album_id)).await {
                Ok(preview) => {
                    if studio
                        .album_guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|l| l.album_id == loading_id)
                    {
                        studio.album_guard_modal_loading.set(None);
                        studio.album_guard_modal.set(Some(AlbumGuardModalState {
                            preview,
                            busy: false,
                        }));
                    }
                }
                Err(e) => {
                    if studio
                        .album_guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|l| l.album_id == loading_id)
                    {
                        studio.album_guard_modal_loading.set(None);
                        studio.show_toast(format!("Guard check failed: {}", friendly_error(&e)));
                    }
                }
            }
        });
    }

    /// Executes the confirmed action from `AlbumDeleteGuardModal`.
    pub fn confirm_album_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let Some(current_modal) = self.album_guard_modal.peek().clone() else {
            return;
        };
        if current_modal.busy {
            return;
        }
        let mode = classify_album_guard_mode(&current_modal.preview);
        if mode == AlbumGuardModalMode::HardBlocked {
            self.album_guard_modal.set(None);
            return;
        }

        if let Some(m) = self.album_guard_modal.write().as_mut() {
            m.busy = true;
        }

        let mut studio = *self;
        let album_id = current_modal.preview.album_id.clone();
        let protect_only = mode == AlbumGuardModalMode::ProtectAll;
        spawn(async move {
            let req = DropAlbumRequest {
                album_id: album_id.clone(),
                confirm_delete: true,
                protect_only,
                reason: None,
            };
            match auth.call(api::curation_drop_album(req)).await {
                Ok(res) => {
                    studio.album_guard_modal.set(None);
                    for sid in &res.deleted_song_ids {
                        studio.mark_song_deleted(sid);
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        player.remove_track_from_queue(sid);
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    for sid in &res.protected_song_ids {
                        player.state_signal().write().apply_curation_update(
                            sid,
                            Some(false),
                            Some(1),
                            false,
                        );
                        studio.record_curation_override(sid, Some(false), Some(1));
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        if player.is_track_current(sid) {
                            studio.suppress_next_quick_skip.set(true);
                            player.next();
                        }
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    if res.protected_tracks == 0
                        && res.blocked_tracks == 0
                        && (res.deleted_tracks > 0 || res.dropped_discovery_tracks > 0)
                    {
                        studio.mark_album_deleted(&res.album_id);
                    }
                    studio.show_toast(res.message);
                }
                Err(e) => {
                    if let Some(m) = studio.album_guard_modal.write().as_mut() {
                        m.busy = false;
                    }
                    studio.show_toast(format!("Album deletion failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn start_radio(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        let req = SeedRadioRequest {
            seed_song_id: (!track.id.is_empty()).then(|| track.id.clone()),
            seed_artist: Some(track.artist.clone()),
            seed_track: Some(track.title.clone()),
            seed_artist_mbid: None,
            seed_type: Some(SeedRadioType::Track),
            seed_id: (!track.id.is_empty()).then(|| track.id.clone()),
            limit: Some(25),
            ..Default::default()
        };
        self.execute_seed_radio(auth, player, req, track.artist);
    }

    pub fn start_entity_radio(
        &mut self,
        seed_type: SeedRadioType,
        seed_id: String,
        seed_label: String,
        player: PlayerContext,
    ) {
        let seed_artist = match seed_type {
            SeedRadioType::Artist => Some(seed_label.clone()),
            _ => None,
        };
        let req = SeedRadioRequest {
            seed_type: Some(seed_type),
            seed_id: (!seed_id.trim().is_empty()).then_some(seed_id),
            seed_artist,
            limit: Some(25),
            ..Default::default()
        };
        self.execute_seed_radio(self.auth, player, req, seed_label);
    }

    fn execute_seed_radio(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        req: SeedRadioRequest,
        seed_display: String,
    ) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: Seed Radio requires a network connection.");
            return;
        }
        let mut studio = *self;
        studio.show_toast(format!("Building radio from {seed_display}…"));
        spawn(async move {
            match auth.call(api::start_seed_radio(req)).await {
                Ok(res) => {
                    let nav = studio.navidrome_info();
                    let tracks: Vec<PlayerTrack> = res
                        .owned_tracks
                        .into_iter()
                        .map(|t| {
                            let cover = nav
                                .as_ref()
                                .map(|_| web_cover_art_url(&t.song_id, 256));
                            let mut pt = PlayerTrack {
                                id: t.song_id.clone(),
                                title: t.title,
                                artist: t.artist,
                                album: t.album,
                                cover_art_url: cover,
                                cover_art_id: Some(t.song_id),
                                duration_secs: t.duration,
                                starred: t.starred,
                                rating: t.rating.unwrap_or(0).min(5),
                                reason_label: Some(format_candidate_reason(&t.reason)),
                                ..Default::default()
                            };
                            studio.apply_curation_overrides(&mut pt);
                            pt
                        })
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast("No matching library tracks found for radio seed.");
                    } else {
                        let count = tracks.len();
                        player.play_queue(tracks, 0);
                        studio.show_toast(format!(
                            "Started {} radio ({count} tracks)",
                            res.seed_label
                        ));
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Radio failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn play_contextual_mix(&mut self, auth: Auth, player: PlayerContext, slug: String) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: contextual mixes require a network connection.");
            return;
        }
        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_contextual_mix_playlist(slug.clone(), Some(false)))
                .await
            {
                Ok(pl) => {
                    {
                        let mut mixes = studio.contextual_mixes.write();
                        if let Some(slot) = mixes.iter_mut().find(|m| m.slug == slug) {
                            *slot = pl.summary.clone();
                        }
                    }
                    let pending_drops = studio.pending_drops.peek().clone();
                    let tracks: Vec<PlayerTrack> = pl
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_contextual(t))
                        .filter(|t| !is_player_track_hidden_by_pending_drop(&pending_drops, t))
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast(
                            "No ready tracks in this mix yet. Generate Discovery or add library tracks.",
                        );
                    } else {
                        let title = ui::format_mix_title(&pl.summary);
                        let count = tracks.len();
                        player.play_queue(tracks, 0);
                        studio.show_toast(format!("Playing {title} ({count} tracks)"));
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Could not load mix: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn steer_seasonal_mix(&mut self, auth: Auth, slug: String, steering: CultureSteering) {
        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::steer_seasonal_pack(SteerSeasonalPackRequest {
                    slug: slug.clone(),
                    steering,
                }))
                .await
            {
                Ok(updated) => {
                    let mut mixes = studio.contextual_mixes.write();
                    if let Some(slot) = mixes.iter_mut().find(|m| m.slug == slug) {
                        *slot = updated;
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Steering failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn trigger_acquire_and_play(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        req: AcquireAndPlayRequest,
        catalog_id: Option<String>,
    ) {
        if player.offline_only() {
            self.show_toast("Disable Offline Only mode to acquire catalog tracks.");
            return;
        }
        let mut studio = *self;
        let recording_mbid = req.recording_mbid.clone();
        let catalog_id = catalog_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        let key = acquire_key(
            recording_mbid.as_deref(),
            catalog_id.as_deref(),
            &req.artist,
            &req.title,
        );
        let artist = req.artist.clone();
        let title = req.title.clone();
        let album = req.album.clone();
        let duration_s = req.duration_s;

        studio.acquire_states.write().insert(
            key.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: recording_mbid.clone(),
                catalog_id: catalog_id.clone(),
                artist: artist.clone(),
                title: title.clone(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        spawn(async move {
            match auth.call(api::acquire_and_play(req)).await {
                Ok(resp) => match resp.status {
                    AcquireAndPlayInitialStatus::AlreadyOwned {
                        navidrome_song_id,
                        codec,
                        ..
                    } => {
                        studio.acquire_states.write().remove(&key);
                        let cover = studio
                            .navidrome_info()
                            .map(|_| web_cover_art_url(&navidrome_song_id, 256));
                        let mut pt = PlayerTrack {
                            id: navidrome_song_id.clone(),
                            title: title.clone(),
                            artist: artist.clone(),
                            album,
                            cover_art_url: cover,
                            cover_art_id: Some(navidrome_song_id),
                            duration_secs: duration_s,
                            codec_badge: codec,
                            ..Default::default()
                        };
                        studio.apply_curation_overrides(&mut pt);
                        player.play_track(pt);
                    }
                    AcquireAndPlayInitialStatus::Started { job_id, .. } => {
                        if let Some(slot) = studio.acquire_states.write().get_mut(&key) {
                            slot.request_id = resp.request_id;
                            slot.job_id = Some(job_id);
                        }
                    }
                },
                Err(e) => {
                    studio.acquire_states.write().insert(
                        key,
                        AcquireTrackState {
                            request_id: String::new(),
                            job_id: None,
                            recording_mbid,
                            catalog_id,
                            artist,
                            title,
                            badge: AcquireStageBadge::Failed {
                                message: Some(friendly_error(&e)),
                            },
                            manual_choice: None,
                        },
                    );
                }
            }
        });
    }

    pub fn is_jam_host_for(&self, room: &JamRoomSnapshot) -> bool {
        let uid = self
            .current_user_id
            .peek()
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.bootstrap
                    .peek()
                    .as_ref()
                    .map(|b| b.user_id.clone())
                    .filter(|s| !s.trim().is_empty())
            });
        let uname = self
            .current_username
            .peek()
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.bootstrap
                    .peek()
                    .as_ref()
                    .map(|b| b.username.clone())
                    .filter(|s| !s.trim().is_empty())
            });
        crate::jam::is_user_jam_host(room, uid.as_deref(), uname.as_deref())
    }

    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn is_jam_host_peek(&self) -> bool {
        self.jam_room
            .peek()
            .as_ref()
            .is_some_and(|room| self.is_jam_host_for(room))
    }

    pub fn send_jam_msg(&self, msg: JamClientMessage) {
        if let Some(tx) = self.jam_outbound_tx.peek().as_ref() {
            if let Err(err) = tx.unbounded_send(msg) {
                warn!("Failed to queue Jam WS message: {err}");
            }
        }
    }

    pub fn build_jam_host_state_sync_msg(
        &self,
        player_state: Signal<PlayerState>,
        position_secs: Signal<f64>,
    ) -> Option<JamClientMessage> {
        let room = self.jam_room.peek().clone()?;
        if !self.is_jam_host_for(&room) || !*self.jam_playback_active.peek() {
            return None;
        }
        let st = player_state.peek().clone();
        let current_index = st.queue_index.unwrap_or(0);
        let is_playing = st.status.is_active();
        let pos_ms = {
            #[cfg(feature = "web")]
            {
                self.jam_actual_audio_pos_ms(position_secs)
            }
            #[cfg(not(feature = "web"))]
            {
                (*position_secs.peek() * 1000.0).max(0.0) as u64
            }
        };
        Some(JamClientMessage::HostStateSync {
            current_index,
            is_playing,
            position_ms: pos_ms,
        })
    }

    pub fn push_jam_host_state_sync_signals(
        &self,
        player_state: Signal<PlayerState>,
        position_secs: Signal<f64>,
    ) {
        if let Some(msg) = self.build_jam_host_state_sync_msg(player_state, position_secs) {
            self.send_jam_msg(msg);
        }
    }

    #[allow(dead_code)]
    pub fn push_jam_host_state_sync(&self, player: PlayerContext) {
        self.push_jam_host_state_sync_signals(player.state_signal(), player.position_signal());
    }

    #[cfg(feature = "web")]
    pub(crate) fn resolve_and_mark_jam_stream_override(&self, song_id: &str) -> Option<String> {
        if !*self.jam_playback_active.peek() || !self.is_jam_host_peek() {
            return None;
        }
        let room = self.jam_room.peek().clone()?;
        let item = room
            .queue
            .iter()
            .find(|q| q.song_id == song_id)
            .cloned()?;
        if let Ok(mut guard) = self.jam_loaded_key.peek().lock() {
            *guard = Some((room.room_id.clone(), item.id.clone(), item.song_id.clone()));
        }
        Some(crate::jam::jam_stream_url(&room.room_id, &item.song_id))
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_load_audio(
        &self,
        mut player_state: Signal<PlayerState>,
        song_id: &str,
        stream_url: &str,
        is_discovery: bool,
        start_paused: bool,
        start_position_secs: Option<f64>,
    ) {
        let slot = self.jam_audio_slot.peek().borrow().clone();
        let Some(engine) = slot.as_ref() else {
            return;
        };

        let next_gen = engine.load_gen.get().wrapping_add(1);
        engine.load_gen.set(next_gen);
        engine.pending_restore_autoplay_gen.set(None);
        let _ = take_pending_restore(&engine.pending_restore);
        engine
            .pending_seek_secs
            .set(start_position_secs.filter(|s| s.is_finite() && *s > 0.0));
        *engine.loaded_track_id.borrow_mut() = Some(song_id.to_string());
        engine
            .scrobble
            .borrow_mut()
            .reset_with_discovery(song_id.to_string(), is_discovery);

        let st_snap = player_state.peek().clone();
        revoke_active_blob_url(&engine.active_blob_url);
        engine.audio.set_src(stream_url);
        engine.audio.set_volume(f64::from(sanitize_volume(st_snap.volume)));
        engine.audio.set_muted(st_snap.muted);

        if start_paused {
            let _ = engine.audio.pause();
            return;
        }

        if let Ok(promise) = engine.audio.play() {
            let gen_ref = Rc::clone(&engine.load_gen);
            spawn(async move {
                if wasm_bindgen_futures::JsFuture::from(promise).await.is_err()
                    && gen_ref.get() == next_gen
                    && player_state.peek().status.is_active()
                {
                    let mut w = player_state.write();
                    w.status = PlaybackStatus::Paused;
                    w.autoplay_blocked = true;
                }
            });
        }
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_play_audio(&self, mut player_state: Signal<PlayerState>) {
        let slot = self.jam_audio_slot.peek().borrow().clone();
        let Some(engine) = slot.as_ref() else {
            return;
        };
        let expected_gen = engine.load_gen.get();
        let gen_ref = Rc::clone(&engine.load_gen);
        if let Ok(promise) = engine.audio.play() {
            spawn(async move {
                if wasm_bindgen_futures::JsFuture::from(promise).await.is_err()
                    && gen_ref.get() == expected_gen
                    && player_state.peek().status.is_active()
                {
                    let mut w = player_state.write();
                    w.status = PlaybackStatus::Paused;
                    w.autoplay_blocked = true;
                }
            });
        }
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_pause_audio(&self) {
        let slot = self.jam_audio_slot.peek().borrow().clone();
        if let Some(engine) = slot.as_ref() {
            let _ = engine.audio.pause();
        }
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_stop_audio(&self) {
        let slot = self.jam_audio_slot.peek().borrow().clone();
        if let Some(engine) = slot.as_ref() {
            clear_web_audio(engine);
        }
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_seek_audio(&self, target_secs: f64) {
        if !target_secs.is_finite() {
            return;
        }
        let clamped = target_secs.max(0.0);
        let slot = self.jam_audio_slot.peek().borrow().clone();
        if let Some(engine) = slot.as_ref() {
            if engine.audio.ready_state() >= 1 {
                engine.pending_seek_secs.set(None);
                engine.audio.set_current_time(clamped);
            } else {
                engine.pending_seek_secs.set(Some(clamped));
            }
        }
    }

    #[cfg(feature = "web")]
    pub(crate) fn jam_actual_audio_pos_ms(&self, position_secs: Signal<f64>) -> u64 {
        let slot = self.jam_audio_slot.peek().borrow().clone();
        if let Some(engine) = slot.as_ref() {
            if engine.audio.ready_state() >= 1 && engine.audio.current_time().is_finite() {
                return (engine.audio.current_time().max(0.0) * 1000.0) as u64;
            }
        }
        (*position_secs.peek() * 1000.0).max(0.0) as u64
    }

    /// Prompts the browser's native AirPlay (`webkitShowPlaybackTargetPicker`) or
    /// W3C Remote Playback (`audio.remote.prompt()`) output picker for the active `<audio>` element.
    pub fn prompt_cast(&mut self) {
        #[cfg(feature = "web")]
        {
            use wasm_bindgen::{JsCast, JsValue};

            let slot = self.jam_audio_slot.peek().borrow().clone();
            let Some(engine) = slot.as_ref() else {
                self.show_toast("Audio player is not ready yet.");
                return;
            };

            let audio = engine.audio.clone();
            enable_remote_playback(&audio);

            let has_audio = engine.loaded_track_id.borrow().is_some()
                || !audio.current_src().is_empty()
                || !audio.src().is_empty();
            if !has_audio {
                self.show_toast("Play a track first to cast or AirPlay.");
                return;
            }

            // Safari / iPadOS / iOS AirPlay picker
            if let Ok(picker_val) = js_sys::Reflect::get(
                audio.as_ref(),
                &JsValue::from_str("webkitShowPlaybackTargetPicker"),
            ) {
                if let Some(picker_fn) = picker_val.dyn_ref::<js_sys::Function>() {
                    if let Err(err) = picker_fn.call0(audio.as_ref()) {
                        if let Some(msg) = cast_error_toast_message(&err) {
                            self.show_toast(msg);
                        }
                    }
                    return;
                }
            }

            // Chrome / Edge / Android / Helium W3C Remote Playback API
            if let Ok(remote_val) =
                js_sys::Reflect::get(audio.as_ref(), &JsValue::from_str("remote"))
            {
                if remote_val.is_object() && !remote_val.is_null() {
                    if let Ok(prompt_val) =
                        js_sys::Reflect::get(&remote_val, &JsValue::from_str("prompt"))
                    {
                        if let Some(prompt_fn) = prompt_val.dyn_ref::<js_sys::Function>() {
                            match prompt_fn.call0(&remote_val) {
                                Ok(ret) => {
                                    if let Ok(promise) = ret.dyn_into::<js_sys::Promise>() {
                                        let mut studio_ref = *self;
                                        spawn(async move {
                                            if let Err(err) =
                                                wasm_bindgen_futures::JsFuture::from(promise).await
                                            {
                                                if let Some(msg) = cast_error_toast_message(&err) {
                                                    studio_ref.show_toast(msg);
                                                }
                                            }
                                        });
                                    }
                                }
                                Err(err) => {
                                    if let Some(msg) = cast_error_toast_message(&err) {
                                        self.show_toast(msg);
                                    }
                                }
                            }
                            return;
                        }
                    }
                }
            }

            self.show_toast("Cast / AirPlay is not supported in this browser.");
        }
    }

    pub fn clear_jam_session(&mut self) {
        self.jam_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.jam_outbound_tx.set(None);
        self.jam_room.set(None);
        self.jam_listening_locally.set(false);
        self.jam_playback_active.set(false);
        self.jam_status_error.set(None);
        self.jam_clock_offset_ms.peek().store(0, Ordering::Relaxed);
        if let Ok(mut guard) = self.jam_loaded_key.peek().lock() {
            *guard = None;
        }
    }

    pub fn refresh_active_jams(&mut self, auth: Auth) {
        let mut studio = *self;
        spawn(async move {
            match auth.call(api::list_active_jams()).await {
                Ok(list) => {
                    studio.active_jams.set(list);
                }
                Err(err) => {
                    studio.jam_status_error.set(Some(friendly_error(&err)));
                }
            }
        });
    }

    pub fn open_jam_modal(&mut self, auth: Auth) {
        self.jam_modal_open.set(true);
        self.jam_status_error.set(None);
        self.refresh_active_jams(auth);
    }

    pub fn start_jam(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        is_public: bool,
        guests_can_control: bool,
    ) {
        if player.offline_only() {
            self.jam_status_error
                .set(Some("Disable Offline Only mode to start a Jam.".into()));
            return;
        }
        let mut studio = *self;
        studio.jam_status_error.set(None);

        spawn(async move {
            match auth
                .call(api::create_jam(Some(is_public), Some(guests_can_control)))
                .await
            {
                Ok(snapshot) => {
                    let room_id = snapshot.room_id.clone();
                    let code = snapshot.code.clone();
                    studio.jam_listening_locally.set(false);
                    studio.jam_playback_active.set(false);
                    studio.jam_room.set(Some(snapshot));
                    studio.show_toast(format!("Started Jam ({code})"));
                    crate::jam::start_jam_ws(studio, player, room_id);
                }
                Err(err) => {
                    studio.jam_status_error.set(Some(friendly_error(&err)));
                }
            }
        });
    }

    pub fn join_jam_room(&mut self, auth: Auth, player: PlayerContext, code: String) {
        if player.offline_only() {
            self.jam_status_error
                .set(Some("Disable Offline Only mode to join a Jam.".into()));
            return;
        }
        let clean = code.trim().to_string();
        if clean.is_empty() {
            self.jam_status_error
                .set(Some("Enter a Jam code or room ID.".into()));
            return;
        }
        let mut studio = *self;
        studio.jam_status_error.set(None);

        spawn(async move {
            match auth.call(api::join_jam(clean)).await {
                Ok(snapshot) => {
                    let room_id = snapshot.room_id.clone();
                    let room_code = snapshot.code.clone();
                    let is_host = studio.is_jam_host_for(&snapshot);
                    studio.jam_listening_locally.set(false);
                    studio.jam_playback_active.set(false);
                    if !is_host && player.is_playing() {
                        #[cfg(feature = "web")]
                        studio.jam_pause_audio();
                        player.state_signal().write().status = PlaybackStatus::Paused;
                    }
                    studio.jam_room.set(Some(snapshot));
                    studio.show_toast(format!("Joined Jam ({room_code})"));
                    crate::jam::start_jam_ws(studio, player, room_id);
                }
                Err(err) => {
                    studio.jam_status_error.set(Some(friendly_error(&err)));
                }
            }
        });
    }

    pub fn leave_jam_room(&mut self, auth: Auth, player: PlayerContext) {
        let Some(room) = self.jam_room.peek().clone() else {
            self.clear_jam_session();
            return;
        };
        let was_audio_jam =
            *self.jam_listening_locally.peek() || *self.jam_playback_active.peek();
        self.clear_jam_session();
        if was_audio_jam {
            #[cfg(feature = "web")]
            self.jam_pause_audio();
            if player.status().is_active() {
                player.state_signal().write().status = PlaybackStatus::Paused;
            }
        }
        let mut studio = *self;
        spawn(async move {
            let _ = auth.call(api::leave_jam(room.room_id)).await;
            studio.show_toast("Left Jam");
            studio.refresh_active_jams(auth);
        });
    }

    pub fn end_jam_room(&mut self, auth: Auth, player: PlayerContext) {
        let Some(room) = self.jam_room.peek().clone() else {
            self.clear_jam_session();
            return;
        };
        let was_audio_jam =
            *self.jam_listening_locally.peek() || *self.jam_playback_active.peek();
        let mut studio = *self;
        spawn(async move {
            match auth.call(api::end_jam(room.room_id)).await {
                Ok(()) => {
                    studio.clear_jam_session();
                    if was_audio_jam {
                        #[cfg(feature = "web")]
                        studio.jam_pause_audio();
                        if player.status().is_active() {
                            player.state_signal().write().status = PlaybackStatus::Paused;
                        }
                    }
                    studio.show_toast("Ended Jam");
                    studio.refresh_active_jams(auth);
                }
                Err(err) => {
                    studio.jam_status_error.set(Some(friendly_error(&err)));
                }
            }
        });
    }

    pub fn jam_queue_track(&mut self, track: PlayerTrack) {
        if self.jam_room.peek().is_none() {
            self.show_toast("Join or start a Jam first.");
            return;
        }
        if track.id.trim().is_empty() {
            self.show_toast("This track is not in a playable library yet.");
            return;
        }
        let item = crate::jam::player_track_to_jam_input(&track);
        self.send_jam_msg(JamClientMessage::QueueAdd { item });
        self.show_toast(format!("Queued \"{}\" in Jam", track.title));
    }

    pub fn jam_remove_item(&mut self, item_id: String) {
        self.send_jam_msg(JamClientMessage::QueueRemove { item_id });
    }

    pub fn jam_set_listening_locally_signals(
        &mut self,
        mut player_state: Signal<PlayerState>,
        position_secs: Signal<f64>,
        duration_secs: Signal<f64>,
        enabled: bool,
    ) {
        self.jam_listening_locally.set(enabled);
        self.send_jam_msg(JamClientMessage::SetListeningLocally { enabled });
        let room_opt = self.jam_room.peek().clone();
        if let Some(room) = room_opt {
            let is_host = self.is_jam_host_for(&room);
            if !is_host {
                if enabled {
                    crate::jam::sync_guest_listen_together_signals(
                        self,
                        player_state,
                        position_secs,
                        duration_secs,
                        &room,
                    );
                } else {
                    if let Ok(mut guard) = self.jam_loaded_key.peek().lock() {
                        *guard = None;
                    }
                    #[cfg(feature = "web")]
                    self.jam_pause_audio();
                    let mut w = player_state.write();
                    w.status = PlaybackStatus::Paused;
                    w.autoplay_blocked = false;
                }
            }
        }
    }

    pub fn jam_set_listening_locally(&mut self, player: PlayerContext, enabled: bool) {
        self.jam_set_listening_locally_signals(
            player.state_signal(),
            player.position_signal(),
            player.duration_signal(),
            enabled,
        );
    }

    pub fn jam_set_guests_can_control(&mut self, enabled: bool) {
        self.send_jam_msg(JamClientMessage::SetGuestsCanControl { enabled });
    }

    pub fn jam_jump_to(&mut self, player: PlayerContext, index: usize) {
        let Some(room) = self.jam_room.peek().clone() else {
            return;
        };
        if index >= room.queue.len() {
            return;
        }
        if self.is_jam_host_for(&room) {
            self.jam_playback_active.set(true);
            crate::jam::load_jam_track_into_player(self, player, &room, index, false, None);
            self.send_jam_msg(JamClientMessage::HostStateSync {
                current_index: index,
                is_playing: true,
                position_ms: 0,
            });
        } else {
            self.send_jam_msg(JamClientMessage::PlaybackControl {
                action: JamPlaybackAction::JumpTo { index },
            });
        }
    }

    pub fn jam_playback_control(&mut self, player: PlayerContext, action: JamPlaybackAction) {
        let Some(room) = self.jam_room.peek().clone() else {
            return;
        };
        if self.is_jam_host_for(&room) {
            if !*self.jam_playback_active.peek() {
                if matches!(action, JamPlaybackAction::Play | JamPlaybackAction::TogglePlay)
                    && !room.queue.is_empty()
                {
                    let idx = room.playback.current_index.min(room.queue.len() - 1);
                    self.jam_jump_to(player, idx);
                }
                return;
            }
            match action {
                JamPlaybackAction::Play => {
                    if !player.is_playing() {
                        player.toggle_play_pause();
                    }
                }
                JamPlaybackAction::Pause => {
                    if player.is_playing() {
                        player.toggle_play_pause();
                    }
                }
                JamPlaybackAction::TogglePlay => {
                    player.toggle_play_pause();
                }
                JamPlaybackAction::Next => {
                    player.next();
                }
                JamPlaybackAction::Previous => {
                    player.previous();
                }
                JamPlaybackAction::Seek { position_ms } => {
                    player.seek(position_ms as f64 / 1000.0);
                }
                JamPlaybackAction::JumpTo { index } => {
                    self.jam_jump_to(player, index);
                }
            }
        } else {
            self.send_jam_msg(JamClientMessage::PlaybackControl { action });
        }
    }
}

/// Resolves the `acquire_states` map key and preserved metadata for an incoming WS
/// `AcquireAndPlayEvent`:
/// 1. Matches by `ev.request_id` (primary post-response correlation).
/// 2. Falls back to direct `acquire_key(recording_mbid, None, artist, title)` match.
/// 3. Falls back to the unique pending (`request_id.is_empty()` and in-flight) entry
///    without an MBID whose normalized `(artist, title)` matches, covering WS events
///    that race ahead of the HTTP `Started` response for `catalog_id`-keyed tracks.
#[cfg(any(feature = "web", test))]
fn resolve_acquire_event_key(
    states: &HashMap<String, AcquireTrackState>,
    ev: &AcquireAndPlayEvent,
) -> (String, Option<String>, Option<String>, Option<String>) {
    if !ev.request_id.is_empty() {
        if let Some((k, s)) = states.iter().find(|(_, s)| s.request_id == ev.request_id) {
            return (
                k.clone(),
                s.job_id.clone(),
                s.recording_mbid.clone(),
                s.catalog_id.clone(),
            );
        }
    }

    let direct_key = acquire_key(ev.recording_mbid.as_deref(), None, &ev.artist, &ev.title);
    if let Some(existing) = states.get(&direct_key) {
        return (
            direct_key,
            existing.job_id.clone(),
            existing.recording_mbid.clone(),
            existing.catalog_id.clone(),
        );
    }

    let ev_artist = ev.artist.trim().to_lowercase();
    let ev_title = ev.title.trim().to_lowercase();
    let mut in_flight_matches = states.iter().filter(|(_, s)| {
        s.request_id.is_empty()
            && s.badge.is_in_flight()
            && s.recording_mbid
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .is_none()
            && s.artist.trim().to_lowercase() == ev_artist
            && s.title.trim().to_lowercase() == ev_title
    });
    if let (Some((k, s)), None) = (in_flight_matches.next(), in_flight_matches.next()) {
        return (
            k.clone(),
            s.job_id.clone(),
            s.recording_mbid.clone(),
            s.catalog_id.clone(),
        );
    }

    (direct_key, None, None, None)
}

/// Applies an incoming `DownloadEvent::AcquireAndPlay` to `studio.acquire_states`
/// and auto-starts playback once `Ready { navidrome_song_id: Some(id), already_owned: false }`
/// arrives (already-owned tracks already started playback with full metadata via HTTP response).
#[cfg(feature = "web")]
pub fn handle_acquire_event(
    mut studio: WebStudioContext,
    player: PlayerContext,
    ev: AcquireAndPlayEvent,
) {
    let (key, existing_job_id, existing_mbid, existing_catalog_id) = {
        let states = studio.acquire_states.read();
        resolve_acquire_event_key(&states, &ev)
    };
    let recording_mbid = ev
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or(existing_mbid);
    match ev.stage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            codec,
            already_owned,
            ..
        } => {
            studio.acquire_states.write().remove(&key);
            if already_owned {
                return;
            }
            if let Some(song_id) = navidrome_song_id {
                let cover = studio
                    .navidrome_info()
                    .map(|_| web_cover_art_url(&song_id, 256));
                let mut pt = PlayerTrack {
                    id: song_id.clone(),
                    title: ev.title.clone(),
                    artist: ev.artist.clone(),
                    cover_art_url: cover,
                    cover_art_id: Some(song_id),
                    codec_badge: codec,
                    ..Default::default()
                };
                studio.apply_curation_overrides(&mut pt);
                player.play_track(pt);
                studio.show_toast(format!("Ready: playing \"{}\"", ev.title));
            } else {
                studio.show_toast(format!("Acquired \"{}\"", ev.title));
            }
        }
        AcquireAndPlayStage::NeedsManualChoice {
            search_id,
            results,
            best_score,
            threshold,
        } => {
            let badge = AcquireStageBadge::NeedsManualChoice {
                message: Some(format!(
                    "Best match {:.0}% below {:.0}%: pick a source",
                    best_score * 100.0,
                    threshold * 100.0
                )),
            };
            studio.acquire_states.write().insert(
                key,
                AcquireTrackState {
                    request_id: ev.request_id,
                    job_id: existing_job_id,
                    recording_mbid,
                    catalog_id: existing_catalog_id,
                    artist: ev.artist,
                    title: ev.title,
                    badge,
                    manual_choice: Some((search_id, results)),
                },
            );
        }
        other => {
            if let Some(badge) = AcquireStageBadge::from_stage(&other) {
                studio.acquire_states.write().insert(
                    key,
                    AcquireTrackState {
                        request_id: ev.request_id,
                        job_id: existing_job_id,
                        recording_mbid,
                        catalog_id: existing_catalog_id,
                        artist: ev.artist,
                        title: ev.title,
                        badge,
                        manual_choice: None,
                    },
                );
            }
        }
    }
}

/// Builds a `PlaybackSnapshot` from current player signals for `WS /api/ws/connect`.
pub fn build_connect_snapshot(player: PlayerContext) -> PlaybackSnapshot {
    let s = player.state_signal().peek().clone();
    let pos_ms = (*player.position_signal().peek() * 1000.0).max(0.0) as u64;
    let dur_ms = (*player.duration_signal().peek() * 1000.0).max(0.0) as u64;
    PlaybackSnapshot {
        song_id: s.current_track.as_ref().map(|t| t.id.clone()),
        title: s.current_track.as_ref().map(|t| t.title.clone()),
        artist: s.current_track.as_ref().map(|t| t.artist.clone()),
        album: s.current_track.as_ref().and_then(|t| t.album.clone()),
        cover_art_id: s
            .current_track
            .as_ref()
            .and_then(|t| t.cover_art_id.clone()),
        is_playing: s.status.is_playing(),
        position_ms: pos_ms,
        duration_ms: dur_ms,
        queue_song_ids: s.queue.iter().map(|t| t.id.clone()).collect(),
        queue_index: s.queue_index.unwrap_or(0),
        volume: s.volume,
        is_pending_discovery: s.current_track.as_ref().is_some_and(|t| t.is_discovery),
        updated_at_unix: chrono::Utc::now().timestamp(),
    }
}

#[cfg(feature = "web")]
type AudioEventListener = (
    &'static str,
    wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
);

/// Persistent HTML5 `<audio>` engine handle (browser-only).
/// Removes EVERY registered DOM event listener (both `<audio>` and `window` lifecycle hooks)
/// BEFORE calling `pause()` / `set_src("")` in `Drop` so unmounting on sign-out can never
/// fire a callback into a dropped WASM closure.
#[cfg(feature = "web")]
pub(crate) struct WebAudioEngine {
    audio: web_sys::HtmlAudioElement,
    load_gen: Rc<Cell<u64>>,
    loaded_track_id: Rc<RefCell<Option<String>>>,
    pending_seek_secs: Rc<Cell<Option<f64>>>,
    pending_transfer_seek: Rc<Cell<Option<f64>>>,
    pending_restore: Rc<RefCell<Option<PendingRestore>>>,
    pending_restore_autoplay_gen: Rc<Cell<Option<u64>>>,
    last_session_save_ms: Rc<Cell<f64>>,
    scrobble: Rc<RefCell<ScrobbleTracker>>,
    active_blob_url: Rc<RefCell<Option<String>>>,
    listeners: Vec<AudioEventListener>,
    window_listeners: Vec<AudioEventListener>,
}

#[cfg(feature = "web")]
fn revoke_active_blob_url(slot: &RefCell<Option<String>>) {
    if let Some(prev) = slot.borrow_mut().take() {
        crate::offline_cache::revoke_blob_url(&prev);
    }
}

#[cfg(feature = "web")]
impl Drop for WebAudioEngine {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        if let Some(window) = web_sys::window() {
            for (name, cb) in &self.window_listeners {
                let _ = window
                    .remove_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
            }
        }
        // Detach all audio listeners before pause()/set_src("") so no dropped closures run.
        for (name, cb) in &self.listeners {
            let _ = self
                .audio
                .remove_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
        }
        let _ = self.audio.pause();
        self.audio.set_src("");
        revoke_active_blob_url(&self.active_blob_url);
    }
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn persist_engine_session_now(
    auth: Auth,
    audio: &web_sys::HtmlAudioElement,
    loaded_track_id: &RefCell<Option<String>>,
    pending_seek_secs: &Cell<Option<f64>>,
    pending_restore: &RefCell<Option<PendingRestore>>,
    pending_restore_autoplay_gen: &Cell<Option<u64>>,
    load_gen: &Cell<u64>,
    last_session_save_ms: &Cell<f64>,
    player_state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    studio: &WebStudioContext,
    sync_mode: SessionSyncMode,
) {
    let user_id = auth.peek_user_id().unwrap_or_default();
    let state = player_state.peek().clone();
    let cur_id = state.current_track.as_ref().map(|t| t.id.as_str());
    let live_pos = if let Some(pending) = pending_seek_secs.get() {
        pending
    } else if let Some(ref restore) = *pending_restore.borrow() {
        restore.position_secs
    } else if loaded_track_id.borrow().as_deref() == cur_id
        && audio.ready_state() >= 1
        && audio.current_time().is_finite()
    {
        audio.current_time().max(0.0)
    } else {
        *position_secs.peek()
    };
    let dur = *duration_secs.peek();
    let remote_active = is_remote_connect_device_active(
        &studio.connect_devices.peek(),
        &studio.local_device_id.peek(),
    );
    let restore_wants_autoplay = pending_restore
        .borrow()
        .as_ref()
        .is_some_and(|r| r.autoplay)
        || pending_restore_autoplay_gen.get() == Some(load_gen.get());
    let now_f64 = js_sys::Date::now();
    let built = build_persisted_web_session(
        &user_id,
        &state,
        live_pos,
        dur,
        remote_active,
        restore_wants_autoplay,
        now_f64 as i64,
    );
    save_web_session(built.as_ref());
    last_session_save_ms.set(now_f64);

    match sync_mode {
        SessionSyncMode::LocalOnly => {}
        SessionSyncMode::Debounced => {
            studio.schedule_server_session_sync(auth, Some(live_pos), false);
        }
        SessionSyncMode::ThrottledPlayback => {
            if now_f64 - *studio.last_server_session_push_ms.peek()
                >= SESSION_SERVER_SYNC_INTERVAL_MS
            {
                studio.schedule_server_session_sync(auth, Some(live_pos), true);
            }
        }
    }
}

#[cfg(feature = "web")]
fn persist_from_engine(
    auth: Auth,
    engine: &WebAudioEngine,
    player_state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    studio: &WebStudioContext,
    sync_mode: SessionSyncMode,
) {
    persist_engine_session_now(
        auth,
        &engine.audio,
        &engine.loaded_track_id,
        &engine.pending_seek_secs,
        &engine.pending_restore,
        &engine.pending_restore_autoplay_gen,
        &engine.load_gen,
        &engine.last_session_save_ms,
        player_state,
        position_secs,
        duration_secs,
        studio,
        sync_mode,
    );
}

#[cfg(feature = "web")]
struct EndedListenerGuard {
    audio: web_sys::HtmlAudioElement,
    cb: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

#[cfg(feature = "web")]
impl Drop for EndedListenerGuard {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        let _ = self
            .audio
            .remove_event_listener_with_callback("ended", self.cb.as_ref().unchecked_ref());
    }
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
const EMBED_PLAYER_STATE_EVENT_TYPE: &str = "soulbeet-embed-player-state";
#[cfg(target_arch = "wasm32")]
const EMBED_PLAYER_CMD_EVENT_TYPE: &str = "soulbeet-embed-player-cmd";
#[cfg(target_arch = "wasm32")]
const EMBED_PLAYER_READY_EVENT_TYPE: &str = "soulbeet-embed-ready";
#[cfg(target_arch = "wasm32")]
const EMBED_TIMEUPDATE_INTERVAL_MS: f64 = 1_000.0;

#[cfg(feature = "web")]
fn enable_remote_playback(audio: &web_sys::HtmlAudioElement) {
    let _ = audio.set_attribute("x-webkit-airplay", "allow");
    let _ = js_sys::Reflect::set(
        audio.as_ref(),
        &wasm_bindgen::JsValue::from_str("disableRemotePlayback"),
        &wasm_bindgen::JsValue::FALSE,
    );
}

#[cfg(feature = "web")]
fn cast_error_toast_message(err: &wasm_bindgen::JsValue) -> Option<&'static str> {
    let err_name = js_sys::Reflect::get(err, &wasm_bindgen::JsValue::from_str("name"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    match err_name.as_str() {
        "AbortError" => None,
        "NotFoundError" => Some("No Cast or remote playback devices found."),
        "InvalidStateError" => Some("Start playing audio before casting."),
        "NotSupportedError" => Some("Remote playback is not supported in this browser."),
        "NotAllowedError" => Some("Use the Cast button inside the player to open the device picker."),
        _ => Some("Could not open Cast / AirPlay device picker."),
    }
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EmbedPlayerCmd {
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    Cast,
    PlayTrack,
    Seek,
    Favorite,
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn parse_embed_player_cmd(raw: &str) -> Option<EmbedPlayerCmd> {
    match raw.trim() {
        "toggle" => Some(EmbedPlayerCmd::Toggle),
        "play" => Some(EmbedPlayerCmd::Play),
        "pause" => Some(EmbedPlayerCmd::Pause),
        "next" => Some(EmbedPlayerCmd::Next),
        "prev" => Some(EmbedPlayerCmd::Prev),
        "cast" => Some(EmbedPlayerCmd::Cast),
        "play-track" => Some(EmbedPlayerCmd::PlayTrack),
        "seek" => Some(EmbedPlayerCmd::Seek),
        "favorite" | "toggle-favorite" => Some(EmbedPlayerCmd::Favorite),
        _ => None,
    }
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn effective_track_starred(
    track: &PlayerTrack,
    overrides: &HashMap<String, TrackCurationOverride>,
    starred_tracks: &[PlayerTrack],
) -> bool {
    if !track.id.is_empty() {
        if let Some(ov) = overrides.get(&track.id).and_then(|o| o.starred) {
            return ov;
        }
        if starred_tracks.iter().any(|t| t.id == track.id) {
            return true;
        }
    }
    track.starred
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn resolve_embed_seek_secs(
    position_secs: Option<f64>,
    ratio: Option<f64>,
    duration_secs: f64,
) -> Option<f64> {
    if let Some(secs) = position_secs.filter(|s| s.is_finite()) {
        return Some(secs.max(0.0));
    }
    if let Some(val) = ratio.filter(|v| v.is_finite()) {
        if duration_secs.is_finite() && duration_secs > 0.0 {
            return Some(val.clamp(0.0, 1.0) * duration_secs);
        }
    }
    None
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct EmbedPlayerStatePayload {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub active: bool,
    pub playing: bool,
    pub track_id: String,
    pub starred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_secs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

impl EmbedPlayerStatePayload {
    #[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
    pub fn inactive() -> Self {
        Self {
            kind: EMBED_PLAYER_STATE_EVENT_TYPE,
            active: false,
            playing: false,
            track_id: String::new(),
            starred: false,
            title: None,
            artist: None,
            album: None,
            cover_url: None,
            position_secs: None,
            duration_secs: None,
        }
    }
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn resolve_embed_cover_url(
    track: &PlayerTrack,
    origin: Option<&str>,
) -> Option<String> {
    let raw = track
        .cover_art_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            track
                .cover_art_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| (!track.id.trim().is_empty()).then_some(track.id.trim()))
                .map(|cid| web_cover_art_url(cid, 256))
        })?;

    if raw.starts_with("https://")
        || raw.starts_with("http://")
        || raw.starts_with("data:")
        || raw.starts_with("blob:")
        || raw.starts_with("//")
    {
        return Some(raw);
    }

    if let Some(orig) = origin
        .map(str::trim)
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty() && *s != "null")
    {
        if raw.starts_with('/') {
            return Some(format!("{orig}{raw}"));
        }
        return Some(format!("{orig}/{raw}"));
    }

    Some(raw)
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn build_embed_player_state_payload(
    state: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    origin: Option<&str>,
    starred_override: Option<bool>,
) -> EmbedPlayerStatePayload {
    let Some(track) = state.current_track.as_ref() else {
        return EmbedPlayerStatePayload::inactive();
    };
    let pos = if position_secs.is_finite() {
        position_secs.max(0.0)
    } else {
        0.0
    };
    let dur = if duration_secs.is_finite() && duration_secs > 0.0 {
        duration_secs
    } else {
        track.duration_secs.map(f64::from).unwrap_or(0.0)
    };
    EmbedPlayerStatePayload {
        kind: EMBED_PLAYER_STATE_EVENT_TYPE,
        active: true,
        playing: state.status.is_playing(),
        track_id: track.id.clone(),
        starred: starred_override.unwrap_or(track.starred),
        title: Some(track.title.clone()),
        artist: Some(track.artist.clone()),
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        cover_url: resolve_embed_cover_url(track, origin),
        position_secs: Some(pos),
        duration_secs: Some(dur.max(0.0)),
    }
}

#[cfg(target_arch = "wasm32")]
fn embed_parent_window() -> Option<web_sys::Window> {
    let window = web_sys::window()?;
    let parent = window.parent().ok().flatten()?;
    if js_sys::Object::is(parent.as_ref(), window.as_ref()) {
        return None;
    }
    Some(parent)
}

#[cfg(target_arch = "wasm32")]
fn embed_window_origin() -> Option<String> {
    web_sys::window().and_then(|w| w.location().origin().ok())
}

#[cfg(target_arch = "wasm32")]
fn embed_js_string(obj: &wasm_bindgen::JsValue, key: &str) -> Option<String> {
    js_sys::Reflect::get(obj, &wasm_bindgen::JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_string())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(target_arch = "wasm32")]
fn embed_js_f64(obj: &wasm_bindgen::JsValue, key: &str) -> Option<f64> {
    js_sys::Reflect::get(obj, &wasm_bindgen::JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_f64())
        .filter(|n| n.is_finite())
}

#[cfg(target_arch = "wasm32")]
fn post_embed_ready() {
    let Some(parent) = embed_parent_window() else {
        return;
    };
    let obj = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &obj,
        &wasm_bindgen::JsValue::from_str("type"),
        &wasm_bindgen::JsValue::from_str(EMBED_PLAYER_READY_EVENT_TYPE),
    );
    let _ = parent.post_message(obj.as_ref(), "*");
}

#[cfg(target_arch = "wasm32")]
fn post_embed_player_state(payload: &EmbedPlayerStatePayload) {
    let Some(parent) = embed_parent_window() else {
        return;
    };
    let Ok(json) = serde_json::to_string(payload) else {
        return;
    };
    let Ok(js_payload) = js_sys::JSON::parse(&json) else {
        return;
    };
    let _ = parent.post_message(&js_payload, "*");
}

#[cfg(target_arch = "wasm32")]
fn broadcast_embed_player_state(
    state: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    starred_override: Option<bool>,
    last_broadcast_ms: &std::cell::Cell<f64>,
) {
    if embed_parent_window().is_none() {
        return;
    }
    let payload = build_embed_player_state_payload(
        state,
        position_secs,
        duration_secs,
        embed_window_origin().as_deref(),
        starred_override,
    );
    post_embed_player_state(&payload);
    last_broadcast_ms.set(js_sys::Date::now());
}

#[cfg(target_arch = "wasm32")]
struct EmbedBridgeGuard {
    cb: Option<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>,
}

#[cfg(target_arch = "wasm32")]
impl Drop for EmbedBridgeGuard {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        if let Some(cb) = self.cb.take() {
            if let Some(window) = web_sys::window() {
                let _ = window
                    .remove_event_listener_with_callback("message", cb.as_ref().unchecked_ref());
            }
        }
        post_embed_player_state(&EmbedPlayerStatePayload::inactive());
    }
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn format_document_title(track: Option<&PlayerTrack>, playing: bool) -> String {
    if !playing {
        return "Soulbeet".to_string();
    }
    let Some(track) = track else {
        return "Soulbeet".to_string();
    };
    let title = track.title.trim();
    let artist = track.artist.trim();
    if title.is_empty() {
        return "Soulbeet".to_string();
    }
    if artist.is_empty() {
        format!("{title} · Soulbeet")
    } else {
        format!("{title} — {artist} · Soulbeet")
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct MediaSessionSnapshot {
    active: bool,
    playing: bool,
    track_id: String,
    title: String,
    artist: String,
    album: String,
    cover_url: Option<String>,
}

#[cfg(target_arch = "wasm32")]
fn build_media_session_snapshot(state: &PlayerState, origin: Option<&str>) -> MediaSessionSnapshot {
    let Some(track) = state.current_track.as_ref() else {
        return MediaSessionSnapshot::default();
    };
    MediaSessionSnapshot {
        active: true,
        playing: state.status.is_playing(),
        track_id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.as_deref().map(str::trim).unwrap_or("").to_string(),
        cover_url: resolve_embed_cover_url(track, origin),
    }
}

#[cfg(target_arch = "wasm32")]
fn apply_browser_media_session(state: &PlayerState, snapshot: &MediaSessionSnapshot) {
    use wasm_bindgen::{JsCast, JsValue};

    let Some(window) = web_sys::window() else {
        return;
    };
    let doc_title = format_document_title(state.current_track.as_ref(), snapshot.playing);
    if let Some(doc) = window.document() {
        doc.set_title(&doc_title);
    }

    let navigator = window.navigator();
    let Ok(media_session) =
        js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("mediaSession"))
    else {
        return;
    };
    if media_session.is_undefined() || media_session.is_null() {
        return;
    }

    if !snapshot.active {
        let _ = js_sys::Reflect::set(
            &media_session,
            &JsValue::from_str("metadata"),
            &JsValue::NULL,
        );
        let _ = js_sys::Reflect::set(
            &media_session,
            &JsValue::from_str("playbackState"),
            &JsValue::from_str("none"),
        );
        return;
    }

    if let Ok(ctor_val) = js_sys::Reflect::get(&window, &JsValue::from_str("MediaMetadata")) {
        if let Some(ctor_fn) = ctor_val.dyn_ref::<js_sys::Function>() {
            let init = js_sys::Object::new();
            let _ = js_sys::Reflect::set(
                &init,
                &JsValue::from_str("title"),
                &JsValue::from_str(&snapshot.title),
            );
            let _ = js_sys::Reflect::set(
                &init,
                &JsValue::from_str("artist"),
                &JsValue::from_str(&snapshot.artist),
            );
            let _ = js_sys::Reflect::set(
                &init,
                &JsValue::from_str("album"),
                &JsValue::from_str(&snapshot.album),
            );
            let artwork = js_sys::Array::new();
            if let Some(ref cover) = snapshot.cover_url {
                let entry = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &entry,
                    &JsValue::from_str("src"),
                    &JsValue::from_str(cover),
                );
                let _ = js_sys::Reflect::set(
                    &entry,
                    &JsValue::from_str("sizes"),
                    &JsValue::from_str("512x512"),
                );
                let _ = js_sys::Reflect::set(
                    &entry,
                    &JsValue::from_str("type"),
                    &JsValue::from_str("image/jpeg"),
                );
                artwork.push(&entry);
            }
            let _ = js_sys::Reflect::set(&init, &JsValue::from_str("artwork"), &artwork);
            if let Ok(meta) = js_sys::Reflect::construct(ctor_fn, &js_sys::Array::of1(&init)) {
                let _ = js_sys::Reflect::set(
                    &media_session,
                    &JsValue::from_str("metadata"),
                    &meta,
                );
            }
        }
    }

    let playback_state = if snapshot.playing { "playing" } else { "paused" };
    let _ = js_sys::Reflect::set(
        &media_session,
        &JsValue::from_str("playbackState"),
        &JsValue::from_str(playback_state),
    );
}

#[cfg(target_arch = "wasm32")]
fn sync_browser_media_session(
    state: &PlayerState,
    last_snapshot: &std::cell::RefCell<Option<MediaSessionSnapshot>>,
) {
    let next = build_media_session_snapshot(state, embed_window_origin().as_deref());
    {
        let prev = last_snapshot.borrow();
        if prev.as_ref() == Some(&next) {
            return;
        }
    }
    apply_browser_media_session(state, &next);
    *last_snapshot.borrow_mut() = Some(next);
}

#[cfg(target_arch = "wasm32")]
struct MediaSessionGuard {
    actions: Vec<&'static str>,
    _no_arg_cbs: Vec<wasm_bindgen::closure::Closure<dyn FnMut()>>,
    _seek_cb: Option<wasm_bindgen::closure::Closure<dyn FnMut(wasm_bindgen::JsValue)>>,
}

#[cfg(target_arch = "wasm32")]
impl Drop for MediaSessionGuard {
    fn drop(&mut self) {
        use wasm_bindgen::{JsCast, JsValue};
        let Some(window) = web_sys::window() else {
            return;
        };
        if let Some(doc) = window.document() {
            doc.set_title("Soulbeet");
        }
        let navigator = window.navigator();
        let Ok(media_session) =
            js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("mediaSession"))
        else {
            return;
        };
        if media_session.is_undefined() || media_session.is_null() {
            return;
        }
        if let Ok(set_fn_val) =
            js_sys::Reflect::get(&media_session, &JsValue::from_str("setActionHandler"))
        {
            if let Some(set_fn) = set_fn_val.dyn_ref::<js_sys::Function>() {
                for action in &self.actions {
                    let _ = set_fn.call2(&media_session, &JsValue::from_str(action), &JsValue::NULL);
                }
            }
        }
        let _ = js_sys::Reflect::set(
            &media_session,
            &JsValue::from_str("metadata"),
            &JsValue::NULL,
        );
        let _ = js_sys::Reflect::set(
            &media_session,
            &JsValue::from_str("playbackState"),
            &JsValue::from_str("none"),
        );
    }
}

/// Host provider mounting `PlayerContext`, `WebStudioContext`, HTML5 `<audio>`,
/// `WS /api/downloads/updates`, `WS /api/ws/connect`, and initial bootstrap/discovery data.
#[component]
pub fn WebStudioProvider(children: Element) -> Element {
    let auth = use_auth();

    // Hydrate persisted preferences and playback session from localStorage
    // synchronously BEFORE Connect pushes its initial snapshot so other devices never see the
    // queue vanish across a page reload. Reject and clear any session owned by a different user.
    let initial_hydrated = use_hook(|| {
        let prefs = load_web_prefs();
        let initial_auto_continue = prefs.as_ref().map_or(true, |p| p.auto_continue);
        let current_uid = auth.peek_user_id();
        let session = match load_web_session() {
            Some(sess) if persisted_session_matches_user(&sess, current_uid.as_deref()) => {
                Some(sess)
            }
            Some(_) => {
                clear_persisted_web_session();
                None
            }
            None => None,
        };
        let local_updated_at = session
            .as_ref()
            .map_or(0, PersistedWebSession::effective_updated_at);
        let hydrated = hydrate_initial_player_state(prefs, session, current_uid.as_deref());
        Rc::new(std::cell::RefCell::new(Some((
            hydrated,
            local_updated_at,
            initial_auto_continue,
        ))))
    });
    let mut init_taken = initial_hydrated.borrow_mut().take();
    #[cfg(feature = "web")]
    let local_session_updated_at = init_taken.as_ref().map(|b| b.1).unwrap_or(0);
    let initial_auto_continue = init_taken.as_ref().map(|b| b.2).unwrap_or(true);
    let mut player_state = use_signal(|| {
        init_taken
            .as_mut()
            .map(|b| std::mem::take(&mut b.0 .0))
            .unwrap_or_default()
    });
    let mut position_secs = use_signal(|| init_taken.as_ref().map(|b| b.0 .1).unwrap_or(0.0));
    let mut duration_secs = use_signal(|| init_taken.as_ref().map(|b| b.0 .2).unwrap_or(0.0));
    #[cfg(feature = "web")]
    let initial_pending_restore = init_taken.and_then(|b| b.0 .3);

    let bootstrap = use_signal(|| None::<ClientBootstrap>);
    let connect_devices = use_signal(Vec::<ConnectDevice>::new);
    let connect_status = use_signal(|| ConnectHubStatus::Connecting);
    let local_device_id = use_signal(load_or_create_device_id);
    let connect_outbound = use_signal(|| None::<UnboundedSender<ConnectClientMessage>>);
    let downloads = use_signal::<HashMap<String, DownloadProgress>>(HashMap::new);
    let downloads_drawer_open = use_signal(|| false);
    let downloads_toggle_ref = use_signal(|| None::<Rc<MountedData>>);
    let outdated = use_signal(|| false);
    let acquire_states = use_signal::<HashMap<String, AcquireTrackState>>(HashMap::new);
    let manual_choice_modal = use_signal(|| None::<ManualChoiceModalState>);
    let pending_drops = use_signal(PendingDropQueue::new);
    let in_flight_triage = use_signal(HashSet::<String>::new);
    let optimistic_kept = use_signal(HashSet::<String>::new);
    let guard_modal = use_signal(|| None::<GuardModalState>);
    let guard_modal_loading = use_signal(|| None::<PlayerTrack>);
    let album_guard_modal = use_signal(|| None::<AlbumGuardModalState>);
    let album_guard_modal_loading = use_signal(|| None::<AlbumGuardLoading>);
    let deleted_song_ids = use_signal(Vec::<String>::new);
    let deleted_album_ids = use_signal(Vec::<String>::new);
    let playlist_modal = use_signal(|| None::<PlaylistModalState>);
    let dropped_queue_backup = use_signal(|| None::<(String, usize, PlayerTrack)>);
    let share_modal = use_signal(|| None::<ShareModalTarget>);
    let inspected_track = use_signal(|| None::<PlayerTrack>);
    let drawer_tab = use_signal(|| None::<DrawerTab>);
    let cmdk_open = use_signal(|| false);
    let toast_notice = use_signal(|| None::<String>);
    let toast_gen = use_signal(|| 0u64);
    let playlists = use_signal(Vec::<SubsonicPlaylistSummary>::new);
    let playlists_refresh_tick = use_signal(|| 0u64);
    let selected_playlist_id = use_signal(|| None::<String>);
    let recent_albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let starred_tracks = use_signal(Vec::<PlayerTrack>::new);
    let triage_tracks = use_signal(Vec::<DiscoveryTrack>::new);
    let mut pending_discovery_songs =
        use_signal::<HashMap<String, (String, Option<u32>)>>(HashMap::new);
    let discovery_lifetimes = use_signal::<HashMap<String, u32>>(HashMap::new);
    let contextual_mixes = use_signal(Vec::<ContextualMixSummary>::new);
    let contextual_mixes_gen = use_signal(|| 0u64);
    let contextual_mixes_refresh_tick = use_signal(|| 0u64);
    let mix_refresh_tick = use_signal(|| 0u64);
    let committed_drops = use_signal(Vec::<(u64, String, Option<String>)>::new);
    let culture_profile = use_signal(UserCultureProfile::default);
    let curation_overrides = use_signal::<HashMap<String, TrackCurationOverride>>(HashMap::new);
    let lyrics = use_signal(Vec::<TrackLyrics>::new);
    let lyrics_song_id = use_signal(|| None::<String>);
    let lyrics_loading = use_signal(|| false);
    let lyrics_fetched = use_signal(|| false);
    let lyrics_req_id = use_signal(|| 0u64);
    let lyrics_error = use_signal(|| None::<String>);
    let mut seek_revision = use_signal(|| 0u64);
    let inspector_guard_preview = use_signal(|| None::<DeleteGuardPreview>);
    let inspector_guard_loading = use_signal(|| false);
    let guard_preview_req_id = use_signal(|| 0u64);
    let mut transfer_gen = use_signal(|| 0u64);
    let search_query_override = use_signal(|| None::<String>);
    let archival_upgrades = use_signal(Vec::<ArchivalUpgradeJob>::new);
    let library_import_event =
        use_signal(|| None::<shared::library_import::LibraryImportEvent>);
    let live_weather_location = use_signal(load_live_weather_location);
    let mut current_user_id = use_signal(|| auth.peek_user_id());
    let mut current_username = use_signal(|| None::<String>);
    use_effect(move || {
        let uid = auth.user_id();
        let uname = auth.username();
        if *current_user_id.peek() != uid {
            current_user_id.set(uid);
        }
        if *current_username.peek() != uname {
            current_username.set(uname);
        }
    });
    let active_jams = use_signal(Vec::<JamSummary>::new);
    let jam_room = use_signal(|| None::<JamRoomSnapshot>);
    let jam_listening_locally = use_signal(|| false);
    let jam_modal_open = use_signal(|| false);
    let jam_status_error = use_signal(|| None::<String>);
    let jam_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let jam_outbound_tx = use_signal(|| None::<UnboundedSender<JamClientMessage>>);
    let jam_clock_offset_ms = use_signal(|| Arc::new(AtomicI64::new(0)));
    let jam_playback_active = use_signal(|| false);
    let jam_loaded_key = use_signal(|| Arc::new(Mutex::new(None::<(String, String, String)>)));
    #[cfg(feature = "web")]
    let jam_audio_slot = use_signal(|| Rc::new(RefCell::new(Rc::new(None::<WebAudioEngine>))));
    let offline_cached_map = use_signal(|| {
        crate::offline_cache::load_offline_index()
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect::<HashMap<String, crate::offline_cache::CachedTrackEntry>>()
    });
    let offline_caching_progress = use_signal(|| None::<(usize, usize)>);
    let offline_caching_ids = use_signal(HashSet::<String>::new);
    let offline_op_gen = use_signal(|| 0u64);
    let session_sync_gen = use_signal(|| 0u64);
    let last_server_session_push_ms = use_signal(|| 0.0f64);
    let session_sync_ready = use_signal(|| false);
    let min_session_updated_at = use_signal(|| 0i64);
    let startup_user_interacted = use_signal(|| false);
    let suppress_next_quick_skip = use_signal(|| false);
    let auto_continue = use_signal(|| initial_auto_continue);
    let auto_continue_in_flight = use_signal(|| None::<String>);
    let auto_continue_req_id = use_signal(|| 0u64);
    let auto_continue_play_on_ready = use_signal(|| false);
    let player_dispatcher = use_hook(|| CopyValue::new(None::<Callback<PlayerCommand>>));

    #[allow(unused_mut)]
    let mut auto_download_signal = use_signal(|| None::<shared::download::AutoDownloadEvent>);
    use_context_provider(|| AutoDownloadSignal(auto_download_signal));

    let studio = use_context_provider(|| WebStudioContext {
        bootstrap,
        connect_devices,
        connect_status,
        local_device_id,
        connect_outbound,
        downloads,
        downloads_drawer_open,
        downloads_toggle_ref,
        outdated,
        acquire_states,
        manual_choice_modal,
        pending_drops,
        in_flight_triage,
        optimistic_kept,
        guard_modal,
        guard_modal_loading,
        album_guard_modal,
        album_guard_modal_loading,
        deleted_song_ids,
        deleted_album_ids,
        playlist_modal,
        dropped_queue_backup,
        share_modal,
        inspected_track,
        drawer_tab,
        cmdk_open,
        toast_notice,
        toast_gen,
        playlists,
        playlists_refresh_tick,
        selected_playlist_id,
        recent_albums,
        starred_tracks,
        triage_tracks,
        pending_discovery_songs,
        discovery_lifetimes,
        contextual_mixes,
        contextual_mixes_gen,
        contextual_mixes_refresh_tick,
        mix_refresh_tick,
        committed_drops,
        culture_profile,
        curation_overrides,
        lyrics,
        lyrics_song_id,
        lyrics_loading,
        lyrics_fetched,
        lyrics_req_id,
        lyrics_error,
        inspector_guard_preview,
        inspector_guard_loading,
        guard_preview_req_id,
        transfer_gen,
        search_query_override,
        archival_upgrades,
        library_import_event,
        live_weather_location,
        current_user_id,
        current_username,
        active_jams,
        jam_room,
        jam_listening_locally,
        jam_modal_open,
        jam_status_error,
        jam_gen,
        jam_outbound_tx,
        jam_clock_offset_ms,
        jam_playback_active,
        jam_loaded_key,
        #[cfg(feature = "web")]
        jam_audio_slot,
        offline_cached_map,
        offline_caching_progress,
        offline_caching_ids,
        offline_op_gen,
        player_state,
        position_secs,
        duration_secs,
        session_sync_gen,
        last_server_session_push_ms,
        session_sync_ready,
        min_session_updated_at,
        startup_user_interacted,
        suppress_next_quick_skip,
        auth,
        auto_continue,
        auto_continue_in_flight,
        auto_continue_req_id,
        auto_continue_play_on_ready,
        player_dispatcher,
    });

    #[cfg(target_arch = "wasm32")]
    let last_embed_broadcast_ms = use_hook(|| Rc::new(std::cell::Cell::new(0.0f64)));

    // Browser HTML5 <audio> engine
    #[cfg(feature = "web")]
    let audio_handle: Rc<Option<WebAudioEngine>> = use_hook({
        #[cfg(target_arch = "wasm32")]
        let last_embed_broadcast_ms = Rc::clone(&last_embed_broadcast_ms);
        move || {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        let Ok(audio) = web_sys::HtmlAudioElement::new() else {
            return Rc::new(None);
        };
        audio.set_preload("auto");
        enable_remote_playback(&audio);
        {
            let init_st = player_state.peek();
            audio.set_volume(f64::from(sanitize_volume(init_st.volume)));
            audio.set_muted(init_st.muted);
        }

        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();
        let load_gen = Rc::new(Cell::new(0u64));
        let loaded_track_id = Rc::new(RefCell::new(None::<String>));
        let pending_seek_secs = Rc::new(Cell::new(None::<f64>));
        let pending_transfer_seek = Rc::new(Cell::new(None::<f64>));
        let pending_restore = Rc::new(RefCell::new(initial_pending_restore));
        let pending_restore_autoplay_gen = Rc::new(Cell::new(None::<u64>));
        let last_session_save_ms = Rc::new(Cell::new(0.0f64));
        let history_recorded_load_gen = Rc::new(Cell::new(None::<u64>));
        let scrobble = Rc::new(RefCell::new(ScrobbleTracker::default()));
        let active_blob_url = Rc::new(RefCell::new(None::<String>));
        let mut listeners: Vec<AudioEventListener> = Vec::new();
        let mut window_listeners: Vec<AudioEventListener> = Vec::new();

        // timeupdate -> isolated progress signals + monotonic scrobble submission + throttled session save
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            #[cfg(target_arch = "wasm32")]
            let last_embed_ref = Rc::clone(&last_embed_broadcast_ms);
            let scrobble_ref = Rc::clone(&scrobble);
            let rt = Rc::clone(&runtime);
            let boot_sig = bootstrap;
            let state_sig = player_state;
            let mut pos_sig = position_secs;
            let mut dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || pending_seek_ref.get().is_some() {
                    return;
                }
                let ct = audio_ref.current_time();
                let dur = audio_ref.duration();
                let scrobble_song_id = scrobble_ref.borrow_mut().on_timeupdate(ct, dur);

                let (suppressed_song, nav_for_scrobble) = rt.in_scope(scope_id, || {
                    if ct.is_finite() {
                        pos_sig.set(ct.max(0.0));
                    }
                    if dur.is_finite() && dur > 0.0 {
                        dur_sig.set(dur);
                    }

                    #[cfg(target_arch = "wasm32")]
                    {
                        let now_ms = js_sys::Date::now();
                        if now_ms - last_embed_ref.get() >= EMBED_TIMEUPDATE_INTERVAL_MS {
                            let st = state_sig.peek();
                            let pos = *pos_sig.peek();
                            let d = *dur_sig.peek();
                            let starred = st.current_track.as_ref().map(|t| {
                                effective_track_starred(
                                    t,
                                    &studio_ref.curation_overrides.peek(),
                                    &studio_ref.starred_tracks.peek(),
                                )
                            });
                            broadcast_embed_player_state(&st, pos, d, starred, &last_embed_ref);
                        }
                    }

                    let now_ms = js_sys::Date::now();
                    if now_ms - last_save_ref.get() >= SESSION_TIMEUPDATE_SAVE_INTERVAL_MS {
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            &studio_ref,
                            SessionSyncMode::ThrottledPlayback,
                        );
                    }

                    let active_is_discovery = state_sig
                        .peek()
                        .current_track
                        .as_ref()
                        .is_some_and(|t| t.is_discovery);
                    let suppressed = scrobble_song_id.as_ref().and_then(|sid| {
                        (active_is_discovery || studio_ref.is_pending_discovery_song(sid))
                            .then(|| sid.clone())
                    });
                    if suppressed.is_some() {
                        (suppressed, None)
                    } else {
                        let nav = scrobble_song_id.as_ref().and_then(|_| {
                            boot_sig.peek().as_ref().and_then(|b| b.navidrome.clone())
                        });
                        (None, nav)
                    }
                });

                if let Some(suppressed_id) = suppressed_song {
                    scrobble_ref
                        .borrow_mut()
                        .mark_discovery_if_matching(&suppressed_id);
                } else if let (Some(song_id), Some(nav)) = (scrobble_song_id, nav_for_scrobble) {
                    wasm_bindgen_futures::spawn_local(async move {
                        crate::navidrome_web::send_scrobble(&nav, &song_id, true).await;
                    });
                }
            });
            let _ = audio
                .add_event_listener_with_callback("timeupdate", cb.as_ref().unchecked_ref());
            listeners.push(("timeupdate", cb));
        }

        // loadedmetadata -> accurate duration + deferred seek + reload auto-resume
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            #[cfg(target_arch = "wasm32")]
            let last_embed_ref = Rc::clone(&last_embed_broadcast_ms);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let mut pos_sig = position_secs;
            let mut dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                let dur = audio_ref.duration();
                let applied_seek = pending_seek.take().map(|target_secs| {
                    let clamped = if dur.is_finite() && dur > 0.0 {
                        target_secs.clamp(0.0, dur)
                    } else {
                        target_secs.max(0.0)
                    };
                    audio_ref.set_current_time(clamped);
                    clamped
                });
                let cur_gen = load_gen_ref.get();
                let should_auto_resume = pending_autoplay_ref.get() == Some(cur_gen);
                if should_auto_resume {
                    pending_autoplay_ref.set(None);
                }

                rt.in_scope(scope_id, || {
                    if dur.is_finite() && dur > 0.0 {
                        dur_sig.set(dur);
                    }
                    if let Some(clamped) = applied_seek {
                        pos_sig.set(clamped);
                    }

                    #[cfg(target_arch = "wasm32")]
                    {
                        let st = state_sig.peek();
                        let pos = *pos_sig.peek();
                        let d = *dur_sig.peek();
                        let starred = st.current_track.as_ref().map(|t| {
                            effective_track_starred(
                                t,
                                &studio_ref.curation_overrides.peek(),
                                &studio_ref.starred_tracks.peek(),
                            )
                        });
                        broadcast_embed_player_state(&st, pos, d, starred, &last_embed_ref);
                    }

                    if should_auto_resume {
                        let remote_active = is_remote_connect_device_active(
                            &studio_ref.connect_devices.peek(),
                            &studio_ref.local_device_id.peek(),
                        );
                        if remote_active {
                            if state_sig.peek().status == PlaybackStatus::Loading {
                                state_sig.write().status = PlaybackStatus::Paused;
                            }
                            persist_engine_session_now(
                                auth,
                                &audio_ref,
                                &loaded_ref,
                                &pending_seek,
                                &pending_restore_ref,
                                &pending_autoplay_ref,
                                &load_gen_ref,
                                &last_save_ref,
                                state_sig,
                                pos_sig,
                                dur_sig,
                                &studio_ref,
                                SessionSyncMode::LocalOnly,
                            );
                        } else {
                            match audio_ref.play() {
                                Ok(promise) => {
                                    let mut st = state_sig;
                                    let gen_check = Rc::clone(&load_gen_ref);
                                    let audio_for_err = audio_ref.clone();
                                    let loaded_for_err = Rc::clone(&loaded_ref);
                                    let seek_for_err = Rc::clone(&pending_seek);
                                    let restore_for_err = Rc::clone(&pending_restore_ref);
                                    let autoplay_for_err = Rc::clone(&pending_autoplay_ref);
                                    let save_for_err = Rc::clone(&last_save_ref);
                                    spawn(async move {
                                        if wasm_bindgen_futures::JsFuture::from(promise)
                                            .await
                                            .is_err()
                                            && gen_check.get() == cur_gen
                                            && st.peek().status.is_active()
                                        {
                                            {
                                                let mut w = st.write();
                                                w.status = PlaybackStatus::Paused;
                                                w.autoplay_blocked = true;
                                            }
                                            persist_engine_session_now(
                                                auth,
                                                &audio_for_err,
                                                &loaded_for_err,
                                                &seek_for_err,
                                                &restore_for_err,
                                                &autoplay_for_err,
                                                &gen_check,
                                                &save_for_err,
                                                st,
                                                pos_sig,
                                                dur_sig,
                                                &studio_ref,
                                                SessionSyncMode::Debounced,
                                            );
                                        }
                                    });
                                }
                                Err(_) => {
                                    {
                                        let mut w = state_sig.write();
                                        w.status = PlaybackStatus::Paused;
                                        w.autoplay_blocked = true;
                                    }
                                    persist_engine_session_now(
                                        auth,
                                        &audio_ref,
                                        &loaded_ref,
                                        &pending_seek,
                                        &pending_restore_ref,
                                        &pending_autoplay_ref,
                                        &load_gen_ref,
                                        &last_save_ref,
                                        state_sig,
                                        pos_sig,
                                        dur_sig,
                                        &studio_ref,
                                        SessionSyncMode::Debounced,
                                    );
                                }
                            }
                        }
                    }
                });
            });
            let _ = audio
                .add_event_listener_with_callback("loadedmetadata", cb.as_ref().unchecked_ref());
            listeners.push(("loadedmetadata", cb));
        }

        // playing -> mark Playing, clear autoplay_blocked, persist session, record play history,
        // and send OpenSubsonic now-playing scrobble ONCE per play (suppressed for discovery previews)
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let history_gen_ref = Rc::clone(&history_recorded_load_gen);
            let scrobble_ref = Rc::clone(&scrobble);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let pos_sig = position_secs;
            let dur_sig = duration_secs;
            let boot_sig = bootstrap;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                // Release RefMut immediately before touching any Dioxus signal or async task.
                let now_playing_song_id = scrobble_ref.borrow_mut().on_playing();
                let cur_load_gen = load_gen_ref.get();
                let should_record_history = history_gen_ref.get() != Some(cur_load_gen);

                let (suppressed_song, nav_for_scrobble, history_req) = rt.in_scope(scope_id, || {
                    {
                        let mut w = state_sig.write();
                        w.status = PlaybackStatus::Playing;
                        w.autoplay_blocked = false;
                    }
                    if *studio_ref.jam_playback_active.peek() && studio_ref.is_jam_host_peek() {
                        let current_index = state_sig.peek().queue_index.unwrap_or(0);
                        let pos_ms = if audio_ref.ready_state() >= 1
                            && audio_ref.current_time().is_finite()
                        {
                            (audio_ref.current_time().max(0.0) * 1000.0) as u64
                        } else {
                            (*pos_sig.peek() * 1000.0).max(0.0) as u64
                        };
                        studio_ref.send_jam_msg(JamClientMessage::HostStateSync {
                            current_index,
                            is_playing: true,
                            position_ms: pos_ms,
                        });
                    }
                    persist_engine_session_now(
                        auth,
                        &audio_ref,
                        &loaded_ref,
                        &pending_seek_ref,
                        &pending_restore_ref,
                        &pending_autoplay_ref,
                        &load_gen_ref,
                        &last_save_ref,
                        state_sig,
                        pos_sig,
                        dur_sig,
                        &studio_ref,
                        SessionSyncMode::Debounced,
                    );

                    let history_req = if should_record_history
                        && auth.is_logged_in()
                        && !state_sig.peek().offline_only
                        && is_browser_online()
                    {
                        state_sig
                            .peek()
                            .current_track
                            .as_ref()
                            .filter(|t| !t.id.trim().is_empty())
                            .map(|track| RecordPlayHistoryRequest {
                                song_id: track.id.clone(),
                                title: track.title.clone(),
                                artist: track.artist.clone(),
                                album: track.album.clone().unwrap_or_default(),
                                album_id: None,
                                cover_art: track
                                    .cover_art_id
                                    .clone()
                                    .or_else(|| Some(track.id.clone())),
                                duration: track.duration_secs.unwrap_or(0),
                                played_at: Some(js_sys::Date::now() as i64),
                            })
                    } else {
                        None
                    };
                    if history_req.is_some() {
                        history_gen_ref.set(Some(cur_load_gen));
                    }

                    let active_is_discovery = state_sig
                        .peek()
                        .current_track
                        .as_ref()
                        .is_some_and(|t| t.is_discovery);
                    let suppressed = now_playing_song_id.as_ref().and_then(|sid| {
                        (active_is_discovery || studio_ref.is_pending_discovery_song(sid))
                            .then(|| sid.clone())
                    });
                    if suppressed.is_some() {
                        (suppressed, None, history_req)
                    } else {
                        let nav = now_playing_song_id.as_ref().and_then(|_| {
                            boot_sig.peek().as_ref().and_then(|b| b.navidrome.clone())
                        });
                        (None, nav, history_req)
                    }
                });

                if let Some(req) = history_req {
                    wasm_bindgen_futures::spawn_local(async move {
                        if let Ok(body) = serde_json::to_string(&req) {
                            let _ = crate::mornye_web::fetch_json::<RecordPlayHistoryResponse>(
                                "POST",
                                "/api/playback/history",
                                Some(body),
                                5_000,
                            )
                            .await;
                        }
                    });
                }

                if let Some(suppressed_id) = suppressed_song {
                    scrobble_ref
                        .borrow_mut()
                        .mark_discovery_if_matching(&suppressed_id);
                } else if let (Some(song_id), Some(nav)) = (now_playing_song_id, nav_for_scrobble) {
                    wasm_bindgen_futures::spawn_local(async move {
                        crate::navidrome_web::send_scrobble(&nav, &song_id, false).await;
                    });
                }
            });
            let _ =
                audio.add_event_listener_with_callback("playing", cb.as_ref().unchecked_ref());
            listeners.push(("playing", cb));
        }

        // waiting -> Buffering
        {
            let loaded_ref = Rc::clone(&loaded_track_id);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                rt.in_scope(scope_id, || {
                    if state_sig.peek().status.is_active() {
                        state_sig.write().status = PlaybackStatus::Buffering;
                    }
                });
            });
            let _ =
                audio.add_event_listener_with_callback("waiting", cb.as_ref().unchecked_ref());
            listeners.push(("waiting", cb));
        }

        // pause -> Paused (if not already ended/cleared) + persist session immediately
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let pos_sig = position_secs;
            let dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || audio_ref.ended() {
                    return;
                }
                rt.in_scope(scope_id, || {
                    if state_sig.peek().status == PlaybackStatus::Playing {
                        state_sig.write().status = PlaybackStatus::Paused;
                        if *studio_ref.jam_playback_active.peek() && studio_ref.is_jam_host_peek() {
                            let current_index = state_sig.peek().queue_index.unwrap_or(0);
                            let pos_ms = if audio_ref.ready_state() >= 1
                                && audio_ref.current_time().is_finite()
                            {
                                (audio_ref.current_time().max(0.0) * 1000.0) as u64
                            } else {
                                (*pos_sig.peek() * 1000.0).max(0.0) as u64
                            };
                            studio_ref.send_jam_msg(JamClientMessage::HostStateSync {
                                current_index,
                                is_playing: false,
                                position_ms: pos_ms,
                            });
                        }
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            &studio_ref,
                            SessionSyncMode::Debounced,
                        );
                    }
                });
            });
            let _ = audio.add_event_listener_with_callback("pause", cb.as_ref().unchecked_ref());
            listeners.push(("pause", cb));
        }

        // error -> PlaybackStatus::Error (only for actively loaded track)
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || audio_ref.src().is_empty() {
                    return;
                }
                pending_autoplay_ref.set(None);
                pending_seek_ref.set(None);
                let msg = match audio_ref.error().map(|e| e.code()) {
                    Some(2) => "Network error while streaming track".to_string(),
                    Some(3) => "Audio decoding error".to_string(),
                    Some(4) => "Unsupported audio source or unreachable Navidrome".to_string(),
                    _ => "Playback error".to_string(),
                };
                rt.in_scope(scope_id, || {
                    let mut w = state_sig.write();
                    w.status = PlaybackStatus::Error(msg);
                    w.autoplay_blocked = false;
                });
            });
            let _ = audio.add_event_listener_with_callback("error", cb.as_ref().unchecked_ref());
            listeners.push(("error", cb));
        }

        // Synchronous page lifecycle persistence (`pagehide` and `beforeunload`)
        if let Some(window) = web_sys::window() {
            for event_name in ["pagehide", "beforeunload"] {
                let audio_ref = audio.clone();
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_seek_ref = Rc::clone(&pending_seek_secs);
                let pending_restore_ref = Rc::clone(&pending_restore);
                let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
                let load_gen_ref = Rc::clone(&load_gen);
                let last_save_ref = Rc::clone(&last_session_save_ms);
                let rt = Rc::clone(&runtime);
                let state_sig = player_state;
                let pos_sig = position_secs;
                let dur_sig = duration_secs;
                let studio_ref = studio;
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    rt.in_scope(scope_id, || {
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            &studio_ref,
                            SessionSyncMode::LocalOnly,
                        );
                    });
                });
                let _ = window.add_event_listener_with_callback(
                    event_name,
                    cb.as_ref().unchecked_ref(),
                );
                window_listeners.push((event_name, cb));
            }
        }

        Rc::new(Some(WebAudioEngine {
            audio,
            load_gen,
            loaded_track_id,
            pending_seek_secs,
            pending_transfer_seek,
            pending_restore,
            pending_restore_autoplay_gen,
            last_session_save_ms,
            scrobble,
            active_blob_url,
            listeners,
            window_listeners,
        }))
        }
    });

    #[cfg(feature = "web")]
    {
        let audio_for_slot = Rc::clone(&audio_handle);
        use_hook(move || {
            *jam_audio_slot.peek().borrow_mut() = audio_for_slot;
        });
    }

    // Keep O(1) pending discovery lookup map synchronized with `triage_tracks`, `optimistic_kept`,
    // and `discovery_lifetimes`, and normalize any matching tracks already in `player_state` or
    // loaded in `WebAudioEngine` (covers Navidrome setups where `ReportRealPath` is disabled).
    #[cfg(feature = "web")]
    let audio_for_triage_sync = Rc::clone(&audio_handle);
    use_effect(move || {
        let triage = triage_tracks.read();
        let kept = optimistic_kept.read();
        let lifetimes = discovery_lifetimes.read();
        let mut next_map: HashMap<String, (String, Option<u32>)> = HashMap::new();
        for dt in triage.iter() {
            if let Some(sid) = dt.song_id.as_deref().filter(|s| !s.is_empty()) {
                if !kept.contains(&dt.id) && !kept.contains(sid) {
                    let days = discovery_track_days_remaining(dt, &lifetimes);
                    next_map.insert(sid.to_string(), (dt.id.clone(), days));
                }
            }
        }
        drop(triage);
        drop(kept);
        drop(lifetimes);

        if *pending_discovery_songs.peek() != next_map {
            pending_discovery_songs.set(next_map.clone());
        }

        if next_map.is_empty() {
            return;
        }

        let overrides = curation_overrides.peek();
        let is_overridden_non_discovery = |sid: &str| {
            overrides.get(sid).and_then(|ov| ov.is_discovery) == Some(false)
        };
        let track_needs_norm = |t: &PlayerTrack| {
            !t.id.is_empty()
                && !is_overridden_non_discovery(&t.id)
                && next_map.get(&t.id).is_some_and(|(_, days)| {
                    !t.is_discovery
                        || t.discovery_track_id.is_none()
                        || t.days_remaining != *days
                })
        };
        let needs_update = {
            let st = player_state.peek();
            st.current_track.as_ref().is_some_and(track_needs_norm)
                || st.queue.iter().any(track_needs_norm)
        };
        if needs_update {
            let mut st = player_state.write();
            let normalize_one = |t: &mut PlayerTrack| {
                if t.id.is_empty() || is_overridden_non_discovery(&t.id) {
                    return;
                }
                if let Some((disc_id, days)) = next_map.get(&t.id) {
                    t.is_discovery = true;
                    if t.discovery_track_id.is_none() {
                        t.discovery_track_id = Some(disc_id.clone());
                    }
                    t.days_remaining = *days;
                }
            };
            if let Some(ref mut cur) = st.current_track {
                normalize_one(cur);
            }
            for item in &mut st.queue {
                normalize_one(item);
            }
        }

        #[cfg(feature = "web")]
        if let Some(engine) = audio_for_triage_sync.as_ref() {
            if let Some(loaded_id) = engine.loaded_track_id.borrow().clone() {
                if !is_overridden_non_discovery(&loaded_id) && next_map.contains_key(&loaded_id) {
                    engine
                        .scrobble
                        .borrow_mut()
                        .mark_discovery_if_matching(&loaded_id);
                }
            }
            if needs_update {
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    &studio,
                    SessionSyncMode::LocalOnly,
                );
            }
        }
    });

    // Command dispatcher driving PlayerState + HTML5 <audio>
    #[cfg(feature = "web")]
    let audio_for_cmd = Rc::clone(&audio_handle);
    let dispatcher = use_callback(move |mut cmd: PlayerCommand| {
        let mut studio_cmd = studio;
        // Intercept transport controls while participating in an active Soulbeet Jam.
        let jam_room_snap = studio_cmd.jam_room.peek().clone();
        if let Some(room) = jam_room_snap {
            let is_host = studio_cmd.is_jam_host_for(&room);
            let listening_locally = *studio_cmd.jam_listening_locally.peek();
            if !is_host {
                match &cmd {
                    PlayerCommand::TogglePlayPause => {
                        if listening_locally
                            && player_state.peek().autoplay_blocked
                            && room.playback.is_playing
                        {
                            player_state.write().autoplay_blocked = false;
                            crate::jam::sync_guest_listen_together_signals(
                                &studio_cmd,
                                player_state,
                                position_secs,
                                duration_secs,
                                &room,
                            );
                            return;
                        }
                        if room.guests_can_control {
                            studio_cmd.send_jam_msg(JamClientMessage::PlaybackControl {
                                action: JamPlaybackAction::TogglePlay,
                            });
                        } else {
                            studio_cmd
                                .show_toast("Host has restricted Jam playback controls.");
                        }
                        return;
                    }
                    PlayerCommand::Next => {
                        if room.guests_can_control {
                            studio_cmd.send_jam_msg(JamClientMessage::PlaybackControl {
                                action: JamPlaybackAction::Next,
                            });
                        } else {
                            studio_cmd
                                .show_toast("Host has restricted Jam playback controls.");
                        }
                        return;
                    }
                    PlayerCommand::Previous => {
                        if room.guests_can_control {
                            studio_cmd.send_jam_msg(JamClientMessage::PlaybackControl {
                                action: JamPlaybackAction::Previous,
                            });
                        } else {
                            studio_cmd
                                .show_toast("Host has restricted Jam playback controls.");
                        }
                        return;
                    }
                    PlayerCommand::Seek(secs) => {
                        if room.guests_can_control {
                            let pos_ms = (*secs * 1000.0).max(0.0) as u64;
                            studio_cmd.send_jam_msg(JamClientMessage::PlaybackControl {
                                action: JamPlaybackAction::Seek { position_ms: pos_ms },
                            });
                        } else {
                            studio_cmd
                                .show_toast("Host has restricted Jam playback controls.");
                        }
                        return;
                    }
                    PlayerCommand::TrackEnded if listening_locally => {
                        // In Listen Together mode, wait for Host's next PlaybackUpdated rather
                        // than advancing independently.
                        #[cfg(feature = "web")]
                        studio_cmd.jam_pause_audio();
                        player_state.write().status = PlaybackStatus::Paused;
                        return;
                    }
                    PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
                        if listening_locally =>
                    {
                        studio_cmd.jam_set_listening_locally_signals(
                            player_state,
                            position_secs,
                            duration_secs,
                            false,
                        );
                    }
                    _ => {}
                }
            } else if matches!(
                cmd,
                PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
            ) {
                studio_cmd.jam_playback_active.set(false);
                if let Ok(mut guard) = studio_cmd.jam_loaded_key.peek().lock() {
                    *guard = None;
                }
            }
        }

        // Normalize incoming tracks against pending discovery IDs (handles ReportRealPath=false).
        match &mut cmd {
            PlayerCommand::PlayTrack(t)
            | PlayerCommand::EnqueueNext(t)
            | PlayerCommand::EnqueueLast(t) => {
                studio.normalize_pending_discovery_track(t);
            }
            PlayerCommand::PlayQueue { tracks, .. } | PlayerCommand::LoadQueue { tracks, .. } => {
                for t in tracks.iter_mut() {
                    studio.normalize_pending_discovery_track(t);
                }
            }
            _ => {}
        }

        if matches!(
            cmd,
            PlayerCommand::PlayTrack(_)
                | PlayerCommand::PlayQueue { .. }
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::TogglePlayPause
                | PlayerCommand::Next
                | PlayerCommand::Previous
                | PlayerCommand::Seek(_)
                | PlayerCommand::ClearQueue
                | PlayerCommand::RemoveFromQueue(_)
                | PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::RemoveTrackFromQueue(_)
                | PlayerCommand::EnqueueNext(_)
                | PlayerCommand::EnqueueLast(_)
        ) {
            studio_cmd.startup_user_interacted.set(true);
        }

        #[cfg(feature = "web")]
        let (prev_track_id, prev_queue_index, prev_track_for_skip, prev_time_for_skip) = {
            let st = player_state.peek();
            let prev_track = if matches!(cmd, PlayerCommand::Next) {
                st.current_track.clone()
            } else {
                None
            };
            let prev_time = if prev_track.is_some() {
                if let Some(engine) = audio_for_cmd.as_ref() {
                    let prev_id = prev_track.as_ref().map(|t| t.id.as_str());
                    if engine.loaded_track_id.borrow().as_deref() == prev_id
                        && engine.audio.ready_state() >= 1
                        && engine.audio.current_time().is_finite()
                    {
                        engine.audio.current_time().max(0.0)
                    } else {
                        *position_secs.peek()
                    }
                } else {
                    *position_secs.peek()
                }
            } else {
                0.0
            };
            (
                st.current_track.as_ref().map(|t| t.id.clone()),
                st.queue_index,
                prev_track,
                prev_time,
            )
        };

        let mut pos = *position_secs.peek();
        let mut dur = *duration_secs.peek();
        let (prev_pos, prev_dur) = (pos, dur);

        player_state
            .write()
            .apply_local_command(&cmd, &mut pos, &mut dur);

        #[cfg(feature = "web")]
        if matches!(cmd, PlayerCommand::Next) {
            let suppressed = *studio_cmd.suppress_next_quick_skip.peek();
            if suppressed {
                studio_cmd.suppress_next_quick_skip.set(false);
            } else if let Some(skipped_track) = prev_track_for_skip {
                let effective_dur = skipped_track
                    .duration_secs
                    .map(f64::from)
                    .filter(|&d| d > 0.0)
                    .unwrap_or(prev_dur);
                if is_quick_skip(prev_time_for_skip, effective_dur) {
                    studio_cmd.submit_playback_feedback(
                        auth,
                        &skipped_track,
                        FeedbackSignal::QuickSkip,
                    );
                }
            }
        }

        if (pos - prev_pos).abs() > f64::EPSILON {
            position_secs.set(pos);
        }
        if (dur - prev_dur).abs() > f64::EPSILON {
            duration_secs.set(dur);
        }
        if matches!(cmd, PlayerCommand::Seek(_)) {
            let next = seek_revision.peek().wrapping_add(1);
            seek_revision.set(next);
        }
        if matches!(
            cmd,
            PlayerCommand::PlayTrack(_)
                | PlayerCommand::PlayQueue { .. }
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::ClearQueue
                | PlayerCommand::RemoveFromQueue(_)
                | PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::RemoveTrackFromQueue(_)
                | PlayerCommand::EnqueueNext(_)
                | PlayerCommand::EnqueueLast(_)
        ) {
            let next = transfer_gen.peek().wrapping_add(1);
            transfer_gen.set(next);
        }

        #[cfg(feature = "web")]
        if let Some(engine) = audio_for_cmd.as_ref() {
            let audio = &engine.audio;
            let next_state = player_state.peek().clone();
            let next_track_id = next_state.current_track.as_ref().map(|t| t.id.clone());
            let active_slot_removed = matches!(
                &cmd,
                PlayerCommand::RemoveFromQueue(idx) if prev_queue_index == Some(*idx)
            ) || matches!(
                &cmd,
                PlayerCommand::RemoveTrackFromQueue(id)
                    if !id.is_empty() && prev_track_id.as_deref() == Some(id.as_str())
            );
            let track_changed = next_track_id != prev_track_id
                || active_slot_removed
                || matches!(
                    cmd,
                    PlayerCommand::PlayTrack(_)
                        | PlayerCommand::PlayQueue { .. }
                        | PlayerCommand::LoadQueue { .. }
                        | PlayerCommand::TrackEnded
                );

            // Persist user preferences immediately when changed.
            if matches!(
                cmd,
                PlayerCommand::SetVolume(_)
                    | PlayerCommand::ToggleMute
                    | PlayerCommand::ToggleShuffle
                    | PlayerCommand::CycleRepeat
                    | PlayerCommand::SetOfflineOnly(_)
            ) {
                save_web_prefs(&next_state, *studio_cmd.auto_continue.peek());
            }

            // If the user toggles play/pause on the restored track before bootstrap returns
            // Subsonic credentials, update `pending_restore.autoplay` instead of failing with a
            // missing-Navidrome error.
            let waiting_for_bootstrap_restore = matches!(cmd, PlayerCommand::TogglePlayPause)
                && bootstrap.peek().is_none()
                && engine
                    .pending_restore
                    .borrow()
                    .as_ref()
                    .is_some_and(|r| Some(r.track_id.as_str()) == next_track_id.as_deref());

            if waiting_for_bootstrap_restore {
                let wants_play = next_state.status.is_active();
                if let Some(ref mut restore) = *engine.pending_restore.borrow_mut() {
                    restore.autoplay = wants_play;
                }
                if !wants_play {
                    engine.pending_restore_autoplay_gen.set(None);
                    let _ = audio.pause();
                } else if player_state.peek().status == PlaybackStatus::Playing {
                    player_state.write().status = PlaybackStatus::Loading;
                }
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    &studio,
                    SessionSyncMode::Debounced,
                );
                return;
            }

            // Cancel any pending reload restore on user playback transitions so manual actions
            // are never overwritten when bootstrap or loadedmetadata completes.
            if matches!(
                cmd,
                PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
                    | PlayerCommand::TogglePlayPause
                    | PlayerCommand::Next
                    | PlayerCommand::TrackEnded
                    | PlayerCommand::Previous
                    | PlayerCommand::ClearQueue
            ) || (active_slot_removed
                && matches!(
                    cmd,
                    PlayerCommand::RemoveFromQueue(_) | PlayerCommand::RemoveTrackFromQueue(_)
                ))
            {
                let had_pending_restore = take_pending_restore(&engine.pending_restore).is_some();
                let had_restore_autoplay = engine.pending_restore_autoplay_gen.take().is_some();
                if !matches!(cmd, PlayerCommand::TogglePlayPause)
                    && (had_pending_restore || had_restore_autoplay)
                {
                    engine.pending_seek_secs.set(None);
                }
            }

            match &cmd {
                PlayerCommand::SetVolume(_) | PlayerCommand::ToggleMute => {
                    audio.set_volume(f64::from(next_state.volume));
                    audio.set_muted(next_state.muted);
                }
                PlayerCommand::Seek(secs) => {
                    if secs.is_finite() {
                        if let Some(ref mut restore) = *engine.pending_restore.borrow_mut() {
                            restore.position_secs = pos;
                        }
                        if audio.ready_state() >= 1 {
                            engine.pending_seek_secs.set(None);
                            audio.set_current_time(pos);
                        } else {
                            engine.pending_seek_secs.set(Some(pos));
                        }
                    }
                }
                PlayerCommand::ClearQueue => {
                    clear_web_audio(engine);
                }
                PlayerCommand::MoveQueueItem { .. } => {}
                PlayerCommand::LoadQueue { autoplay, .. } => {
                    let initial_seek = engine.pending_transfer_seek.take();
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if let Some(track) = next_state.current_track.as_ref() {
                        let is_disc = track.is_discovery
                            || studio.is_pending_discovery_song(&track.id);
                        start_web_audio_track(
                            engine,
                            track,
                            is_disc,
                            bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                            &studio,
                            &mut player_state,
                            *autoplay,
                            initial_seek,
                            None,
                        );
                    }
                }
                PlayerCommand::TogglePlayPause => {
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if next_state.status == PlaybackStatus::Paused {
                        // Pause cleanly without resetting `audio.src` (also handles Loading/Buffering -> Paused).
                        let _ = audio.pause();
                    } else if next_state.status == PlaybackStatus::Playing {
                        let loaded_matches = engine
                            .loaded_track_id
                            .borrow()
                            .as_deref()
                            .is_some_and(|id| Some(id) == next_track_id.as_deref());
                        if !loaded_matches {
                            if let Some(track) = next_state.current_track.as_ref() {
                                let is_disc = track.is_discovery
                                    || studio.is_pending_discovery_song(&track.id);
                                let jam_url = studio.resolve_and_mark_jam_stream_override(&track.id);
                                start_web_audio_track(
                                    engine,
                                    track,
                                    is_disc,
                                    bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                    &studio,
                                    &mut player_state,
                                    true,
                                    (pos > 0.0).then_some(pos),
                                    jam_url.as_deref(),
                                );
                            }
                        } else {
                            if audio.ready_state() >= 1 {
                                if let Some(target) = engine.pending_seek_secs.take() {
                                    let d = audio.duration();
                                    let clamped = if d.is_finite() && d > 0.0 {
                                        target.clamp(0.0, d)
                                    } else {
                                        target.max(0.0)
                                    };
                                    audio.set_current_time(clamped);
                                }
                            }
                            let expected_gen = engine.load_gen.get();
                            let gen_ref = Rc::clone(&engine.load_gen);
                            if let Ok(promise) = audio.play() {
                                let mut st = player_state;
                                spawn(async move {
                                    if wasm_bindgen_futures::JsFuture::from(promise).await.is_err()
                                        && gen_ref.get() == expected_gen
                                        && st.peek().status == PlaybackStatus::Playing
                                    {
                                        st.write().status = PlaybackStatus::Paused;
                                    }
                                });
                            }
                        }
                    } else if next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_state.current_track.as_ref() {
                            let is_disc = track.is_discovery
                                || studio.is_pending_discovery_song(&track.id);
                            let jam_url = studio.resolve_and_mark_jam_stream_override(&track.id);
                            start_web_audio_track(
                                engine,
                                track,
                                is_disc,
                                bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                &studio,
                                &mut player_state,
                                true,
                                (pos > 0.0).then_some(pos),
                                jam_url.as_deref(),
                            );
                        }
                    }
                }
                _ => {
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if track_changed && next_state.status == PlaybackStatus::Paused {
                        // Track changed while Paused (e.g. removed active track while paused):
                        // clear stale audio source so resuming later loads the new track cleanly.
                        clear_web_audio(engine);
                    } else if track_changed && next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_state.current_track.as_ref() {
                            let is_disc = track.is_discovery
                                || studio.is_pending_discovery_song(&track.id);
                            let jam_url = studio.resolve_and_mark_jam_stream_override(&track.id);
                            start_web_audio_track(
                                engine,
                                track,
                                is_disc,
                                bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                &studio,
                                &mut player_state,
                                true,
                                None,
                                jam_url.as_deref(),
                            );
                        }
                    } else if matches!(cmd, PlayerCommand::Previous) && !track_changed {
                        engine.pending_seek_secs.set(None);
                        if audio.ready_state() >= 1 {
                            audio.set_current_time(pos);
                        }
                    } else if next_state.status == PlaybackStatus::Paused {
                        if matches!(cmd, PlayerCommand::Next | PlayerCommand::TrackEnded) {
                            engine.pending_seek_secs.set(None);
                        }
                        let _ = audio.pause();
                    }
                }
            }

            if matches!(
                cmd,
                PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
                    | PlayerCommand::TogglePlayPause
                    | PlayerCommand::Next
                    | PlayerCommand::TrackEnded
                    | PlayerCommand::Previous
                    | PlayerCommand::Seek(_)
                    | PlayerCommand::EnqueueNext(_)
                    | PlayerCommand::EnqueueLast(_)
                    | PlayerCommand::RemoveFromQueue(_)
                    | PlayerCommand::MoveQueueItem { .. }
                    | PlayerCommand::RemoveTrackFromQueue(_)
                    | PlayerCommand::ClearQueue
            ) {
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    &studio,
                    SessionSyncMode::Debounced,
                );
            }

            if *studio_cmd.jam_playback_active.peek()
                && studio_cmd.is_jam_host_peek()
                && matches!(
                    cmd,
                    PlayerCommand::TogglePlayPause
                        | PlayerCommand::Next
                        | PlayerCommand::Previous
                        | PlayerCommand::TrackEnded
                        | PlayerCommand::Seek(_)
                )
            {
                studio_cmd.push_jam_host_state_sync_signals(player_state, position_secs);
            }

            let ended_at_queue_tail = matches!(cmd, PlayerCommand::TrackEnded)
                && next_state.status == PlaybackStatus::Paused
                && next_state.repeat == RepeatMode::Off
                && !next_state.queue.is_empty();
            if ended_at_queue_tail {
                studio_cmd.maybe_auto_continue(auth, true);
            } else {
                if matches!(
                    cmd,
                    PlayerCommand::PlayTrack(_)
                        | PlayerCommand::PlayQueue { .. }
                        | PlayerCommand::LoadQueue { .. }
                        | PlayerCommand::ClearQueue
                        | PlayerCommand::TogglePlayPause
                        | PlayerCommand::Next
                        | PlayerCommand::Previous
                        | PlayerCommand::Seek(_)
                ) {
                    studio_cmd.auto_continue_play_on_ready.set(false);
                }
                let should_check_auto_continue = matches!(
                    cmd,
                    PlayerCommand::PlayTrack(_)
                        | PlayerCommand::PlayQueue { .. }
                        | PlayerCommand::LoadQueue { .. }
                        | PlayerCommand::Next
                        | PlayerCommand::Previous
                        | PlayerCommand::TrackEnded
                        | PlayerCommand::RemoveFromQueue(_)
                        | PlayerCommand::RemoveTrackFromQueue(_)
                        | PlayerCommand::CycleRepeat
                        | PlayerCommand::SetOfflineOnly(false)
                ) || (matches!(cmd, PlayerCommand::TogglePlayPause)
                    && next_state.status.is_active());
                if should_check_auto_continue {
                    studio_cmd.maybe_auto_continue(auth, false);
                }
            }
        }
    });

    {
        let mut studio_for_disp = studio;
        use_hook(move || {
            studio_for_disp.player_dispatcher.set(Some(dispatcher));
        });
    }

    // Attach `ended` listener with explicit Drop guard and active Dioxus Runtime scope.
    #[cfg(feature = "web")]
    {
        let audio_for_ended = Rc::clone(&audio_handle);
        let _ended_guard = use_hook(move || {
            use wasm_bindgen::closure::Closure;
            use wasm_bindgen::JsCast;
            let engine = audio_for_ended.as_ref().as_ref()?;
            let runtime = dioxus::core::Runtime::current();
            let scope_id = dioxus::core::current_scope_id();
            let loaded_ref = Rc::clone(&engine.loaded_track_id);
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                runtime.in_scope(scope_id, || {
                    dispatcher.call(PlayerCommand::TrackEnded);
                });
            });
            let _ = engine
                .audio
                .add_event_listener_with_callback("ended", cb.as_ref().unchecked_ref());
            Some(Rc::new(EndedListenerGuard {
                audio: engine.audio.clone(),
                cb,
            }))
        });
    }

    let player_ctx = PlayerContext::new(player_state, position_secs, duration_secs, dispatcher);

    // Embedded iframe player bridge: listen for parent transport commands and broadcast playback state.
    #[cfg(target_arch = "wasm32")]
    let last_embed_for_bridge = Rc::clone(&last_embed_broadcast_ms);
    #[cfg(target_arch = "wasm32")]
    let _embed_bridge_guard = use_hook(move || {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;
        if embed_parent_window().is_none() {
            return Rc::new(EmbedBridgeGuard { cb: None });
        }
        let Some(window) = web_sys::window() else {
            return Rc::new(EmbedBridgeGuard { cb: None });
        };
        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();
        let last_embed_for_bridge = Rc::clone(&last_embed_for_bridge);
        let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
            let Ok(data) =
                js_sys::Reflect::get(ev.as_ref(), &wasm_bindgen::JsValue::from_str("data"))
            else {
                return;
            };
            if !data.is_object() || data.is_null() {
                return;
            }
            let Ok(msg_type) =
                js_sys::Reflect::get(&data, &wasm_bindgen::JsValue::from_str("type"))
            else {
                return;
            };
            if msg_type.as_string().as_deref() != Some(EMBED_PLAYER_CMD_EVENT_TYPE) {
                return;
            }
            let Ok(cmd_val) =
                js_sys::Reflect::get(&data, &wasm_bindgen::JsValue::from_str("cmd"))
            else {
                return;
            };
            let Some(cmd_str) = cmd_val.as_string() else {
                return;
            };
            let Some(embed_cmd) = parse_embed_player_cmd(&cmd_str) else {
                return;
            };
            let mut studio_for_embed = studio;
            runtime.in_scope(scope_id, || match embed_cmd {
                EmbedPlayerCmd::Toggle => dispatcher.call(PlayerCommand::TogglePlayPause),
                EmbedPlayerCmd::Play => {
                    if !player_state.peek().status.is_active() {
                        dispatcher.call(PlayerCommand::TogglePlayPause);
                    }
                }
                EmbedPlayerCmd::Pause => {
                    if player_state.peek().status.is_active() {
                        dispatcher.call(PlayerCommand::TogglePlayPause);
                    }
                }
                EmbedPlayerCmd::Next => dispatcher.call(PlayerCommand::Next),
                EmbedPlayerCmd::Prev => dispatcher.call(PlayerCommand::Previous),
                EmbedPlayerCmd::Cast => studio_for_embed.prompt_cast(),
                EmbedPlayerCmd::PlayTrack => {
                    let Some(track_id) = embed_js_string(&data, "trackId") else {
                        return;
                    };
                    let is_same_track = player_state
                        .peek()
                        .current_track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id);
                    if is_same_track {
                        dispatcher.call(PlayerCommand::TogglePlayPause);
                        return;
                    }
                    let track_duration_secs = embed_js_f64(&data, "durationSecs")
                        .filter(|&d| d > 0.0)
                        .map(|d| d.round().min(u32::MAX as f64) as u32);
                    let mut track = PlayerTrack {
                        id: track_id.clone(),
                        title: embed_js_string(&data, "title").unwrap_or_default(),
                        artist: embed_js_string(&data, "artist").unwrap_or_default(),
                        album: embed_js_string(&data, "album"),
                        cover_art_url: Some(web_cover_art_url(&track_id, 256)),
                        cover_art_id: Some(track_id.clone()),
                        duration_secs: track_duration_secs,
                        starred: studio_for_embed
                            .starred_tracks
                            .peek()
                            .iter()
                            .any(|t| t.id == track_id),
                        ..Default::default()
                    };
                    studio_for_embed.apply_curation_overrides(&mut track);
                    player_ctx.play_track(track);
                }
                EmbedPlayerCmd::Seek => {
                    let pos_arg = embed_js_f64(&data, "positionSecs");
                    let ratio_arg = embed_js_f64(&data, "value");
                    let effective_dur = {
                        let d = *duration_secs.peek();
                        if d.is_finite() && d > 0.0 {
                            d
                        } else {
                            player_state
                                .peek()
                                .current_track
                                .as_ref()
                                .and_then(|t| t.duration_secs)
                                .map(f64::from)
                                .unwrap_or(0.0)
                        }
                    };
                    if let Some(target_secs) =
                        resolve_embed_seek_secs(pos_arg, ratio_arg, effective_dur)
                    {
                        dispatcher.call(PlayerCommand::Seek(target_secs));
                        let st = player_state.peek();
                        let pos = *position_secs.peek();
                        let dur = *duration_secs.peek();
                        let starred = st.current_track.as_ref().map(|t| {
                            effective_track_starred(
                                t,
                                &studio_for_embed.curation_overrides.peek(),
                                &studio_for_embed.starred_tracks.peek(),
                            )
                        });
                        broadcast_embed_player_state(
                            &st,
                            pos,
                            dur,
                            starred,
                            &last_embed_for_bridge,
                        );
                    }
                }
                EmbedPlayerCmd::Favorite => {
                    if let Some(track) = player_state.peek().current_track.clone() {
                        let is_starred = effective_track_starred(
                            &track,
                            &studio_for_embed.curation_overrides.peek(),
                            &studio_for_embed.starred_tracks.peek(),
                        );
                        studio_for_embed.star_track(auth, player_ctx, track, !is_starred);
                    }
                }
            });
        });
        let _ = window.add_event_listener_with_callback("message", cb.as_ref().unchecked_ref());
        post_embed_ready();
        Rc::new(EmbedBridgeGuard { cb: Some(cb) })
    });

    #[cfg(target_arch = "wasm32")]
    let last_media_session_snapshot =
        use_hook(|| Rc::new(std::cell::RefCell::new(None::<MediaSessionSnapshot>)));

    // Register OS / Bluetooth MediaSession transport action handlers directly in this audio context.
    #[cfg(target_arch = "wasm32")]
    let _media_session_guard = use_hook(move || {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::{JsCast, JsValue};

        let mut actions = Vec::new();
        let mut no_arg_cbs = Vec::new();
        let mut seek_cb = None;

        let Some(window) = web_sys::window() else {
            return Rc::new(MediaSessionGuard {
                actions,
                _no_arg_cbs: no_arg_cbs,
                _seek_cb: seek_cb,
            });
        };
        let navigator = window.navigator();
        let Ok(media_session) =
            js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("mediaSession"))
        else {
            return Rc::new(MediaSessionGuard {
                actions,
                _no_arg_cbs: no_arg_cbs,
                _seek_cb: seek_cb,
            });
        };
        if media_session.is_undefined() || media_session.is_null() {
            return Rc::new(MediaSessionGuard {
                actions,
                _no_arg_cbs: no_arg_cbs,
                _seek_cb: seek_cb,
            });
        }
        let Ok(set_fn_val) =
            js_sys::Reflect::get(&media_session, &JsValue::from_str("setActionHandler"))
        else {
            return Rc::new(MediaSessionGuard {
                actions,
                _no_arg_cbs: no_arg_cbs,
                _seek_cb: seek_cb,
            });
        };
        let Some(set_fn) = set_fn_val.dyn_ref::<js_sys::Function>() else {
            return Rc::new(MediaSessionGuard {
                actions,
                _no_arg_cbs: no_arg_cbs,
                _seek_cb: seek_cb,
            });
        };

        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();

        let register_no_arg = |action: &'static str,
                               cb: Closure<dyn FnMut()>,
                               actions: &mut Vec<&'static str>,
                               cbs: &mut Vec<Closure<dyn FnMut()>>| {
            if set_fn
                .call2(
                    &media_session,
                    &JsValue::from_str(action),
                    cb.as_ref().unchecked_ref(),
                )
                .is_ok()
            {
                actions.push(action);
                cbs.push(cb);
            }
        };

        {
            let rt = Rc::clone(&runtime);
            let cb = Closure::<dyn FnMut()>::new(move || {
                rt.in_scope(scope_id, || {
                    if !player_state.peek().status.is_active() {
                        dispatcher.call(PlayerCommand::TogglePlayPause);
                    }
                });
            });
            register_no_arg("play", cb, &mut actions, &mut no_arg_cbs);
        }
        {
            let rt = Rc::clone(&runtime);
            let cb = Closure::<dyn FnMut()>::new(move || {
                rt.in_scope(scope_id, || {
                    if player_state.peek().status.is_active() {
                        dispatcher.call(PlayerCommand::TogglePlayPause);
                    }
                });
            });
            register_no_arg("pause", cb, &mut actions, &mut no_arg_cbs);
        }
        {
            let rt = Rc::clone(&runtime);
            let cb = Closure::<dyn FnMut()>::new(move || {
                rt.in_scope(scope_id, || {
                    dispatcher.call(PlayerCommand::Previous);
                });
            });
            register_no_arg("previoustrack", cb, &mut actions, &mut no_arg_cbs);
        }
        {
            let rt = Rc::clone(&runtime);
            let cb = Closure::<dyn FnMut()>::new(move || {
                rt.in_scope(scope_id, || {
                    dispatcher.call(PlayerCommand::Next);
                });
            });
            register_no_arg("nexttrack", cb, &mut actions, &mut no_arg_cbs);
        }
        {
            let rt = Rc::clone(&runtime);
            let cb = Closure::<dyn FnMut(JsValue)>::new(move |details: JsValue| {
                if !details.is_object() || details.is_null() {
                    return;
                }
                if let Ok(seek_val) = js_sys::Reflect::get(&details, &JsValue::from_str("seekTime"))
                {
                    if let Some(secs) = seek_val.as_f64() {
                        if secs.is_finite() && secs >= 0.0 {
                            rt.in_scope(scope_id, || {
                                dispatcher.call(PlayerCommand::Seek(secs));
                            });
                        }
                    }
                }
            });
            if set_fn
                .call2(
                    &media_session,
                    &JsValue::from_str("seekto"),
                    cb.as_ref().unchecked_ref(),
                )
                .is_ok()
            {
                actions.push("seekto");
                seek_cb = Some(cb);
            }
        }

        Rc::new(MediaSessionGuard {
            actions,
            _no_arg_cbs: no_arg_cbs,
            _seek_cb: seek_cb,
        })
    });

    #[cfg(target_arch = "wasm32")]
    {
        let last_embed_for_effect = Rc::clone(&last_embed_broadcast_ms);
        let last_media_for_effect = Rc::clone(&last_media_session_snapshot);
        use_effect(move || {
            let state = player_state.read();
            let overrides = studio.curation_overrides.read();
            let starred_list = studio.starred_tracks.read();
            let pos = *position_secs.peek();
            let dur = *duration_secs.peek();
            let starred = state
                .current_track
                .as_ref()
                .map(|t| effective_track_starred(t, &overrides, &starred_list));
            broadcast_embed_player_state(&state, pos, dur, starred, &last_embed_for_effect);
            sync_browser_media_session(&state, &last_media_for_effect);
        });
    }

    // Fetch bootstrap + initial Discovery 2.0 & Navidrome library data on mount
    #[cfg(feature = "web")]
    let audio_for_bootstrap = Rc::clone(&audio_handle);
    use_future(move || {
        let mut studio = studio;
        #[cfg(feature = "web")]
        let audio_for_bootstrap = Rc::clone(&audio_for_bootstrap);
        async move {
            // Start pending discovery triage fetch immediately in parallel with bootstrap so
            // `pending_discovery_songs` populates as fast as possible (suppressing scrobbles
            // and enabling discovery controls even on Navidrome setups with ReportRealPath=false)
            // without waiting on slow Navidrome browse calls.
            let mut studio_triage = studio;
            let auth_triage = auth;
            spawn(async move {
                if let Ok(triage) = auth_triage.call(api::list_triage_queue()).await {
                    studio_triage.triage_tracks.set(triage);
                }
            });

            // 1. Bootstrap (OpenSubsonic coordinates + capabilities)
            let nav_for_restore = match auth.call(api::get_client_bootstrap()).await {
                Ok(boot) => {
                    let nav_opt = boot.navidrome.clone();
                    studio.bootstrap.set(Some(boot));
                    nav_opt
                }
                Err(_) => None,
            };

            // Check server-side playback session after auth/Navidrome hydration; if non-empty
            // and newer than local (or local queue is empty), hydrate paused so user can hit Play.
            #[cfg(feature = "web")]
            if let Some(engine) = audio_for_bootstrap.as_ref() {
                let local_restore = take_pending_restore(&engine.pending_restore);
                let mut restore_to_run = local_restore;

                if auth.is_logged_in()
                    && !player_state.peek().offline_only
                    && is_browser_online()
                    && !*studio.startup_user_interacted.peek()
                {
                    if let Ok(resp) = crate::mornye_web::fetch_json::<GetPlaybackSessionResponse>(
                        "GET",
                        "/api/playback/session",
                        None,
                        5_000,
                    )
                    .await
                    {
                        let local_queue_empty = player_state.peek().queue.is_empty();
                        if !*studio.startup_user_interacted.peek()
                            && should_hydrate_server_session(
                                resp.session.as_ref(),
                                local_session_updated_at,
                                local_queue_empty,
                            )
                        {
                            if let Some(srv) = resp.session {
                                let tracks: Vec<PlayerTrack> = srv
                                    .queue
                                    .into_iter()
                                    .map(|qt| {
                                        let mut pt = playback_queue_track_to_player_track(qt);
                                        studio.normalize_pending_discovery_track(&mut pt);
                                        studio.apply_curation_overrides(&mut pt);
                                        pt
                                    })
                                    .collect();
                                if !tracks.is_empty() {
                                    let idx = srv.current_index.min(tracks.len() - 1);
                                    let dur = tracks[idx]
                                        .duration_secs
                                        .map(f64::from)
                                        .unwrap_or(0.0);
                                    let pos = sanitize_position(
                                        (srv.position_ms as f64) / 1000.0,
                                        dur,
                                    );
                                    let current_id = tracks[idx].id.clone();

                                    player_state.write().hydrate_restored_session(
                                        tracks,
                                        idx,
                                        PlaybackStatus::Paused,
                                    );
                                    position_secs.set(pos);
                                    duration_secs.set(dur);
                                    studio.min_session_updated_at.set(srv.updated_at);

                                    if let Some(uid) = auth.peek_user_id() {
                                        let st_snap = player_state.peek().clone();
                                        let persisted = build_persisted_web_session(
                                            &uid,
                                            &st_snap,
                                            pos,
                                            dur,
                                            true,
                                            false,
                                            srv.updated_at,
                                        );
                                        save_web_session(persisted.as_ref());
                                    }

                                    restore_to_run = (!current_id.trim().is_empty()).then_some(
                                        PendingRestore {
                                            track_id: current_id,
                                            position_secs: pos,
                                            autoplay: false,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }

                studio.session_sync_ready.set(true);

                if let Some(restore) = restore_to_run {
                    let mut st_sig = player_state;
                    start_web_audio_restore(
                        auth,
                        engine,
                        restore,
                        nav_for_restore.as_ref(),
                        &studio,
                        &mut st_sig,
                        position_secs,
                        duration_secs,
                    );
                }
            }

            if let Some(nav) = nav_for_restore {
                let (pl_res, alb_res, star_res) = futures::future::join3(
                    fetch_playlists(&nav),
                    fetch_recent_albums(&nav, 12),
                    fetch_starred_tracks(&nav),
                )
                .await;
                let mut nav_err: Option<String> = None;
                match pl_res {
                    Ok(pls) => studio.playlists.set(pls),
                    Err(e) => {
                        warn!("Navidrome getPlaylists failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                match alb_res {
                    Ok(albs) => studio.recent_albums.set(albs),
                    Err(e) => {
                        warn!("Navidrome getAlbumList2 failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                match star_res {
                    Ok(stars) => studio.starred_tracks.set(stars),
                    Err(e) => {
                        warn!("Navidrome getStarred2 failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                if let Some(err) = nav_err {
                    studio.show_toast(format!("Navidrome browse warning: {err}"));
                }
            }

            // 2. Discovery 2.0 parallel bootstrap (spawn contextual mixes independently so slow
            // browser geolocation never blocks triage, culture, archival upgrades, or config).
            #[cfg_attr(not(feature = "web"), allow(unused_mut))]
            let mut studio_mix = studio;
            let auth_mix = auth;
            spawn(async move {
                let gen = studio_mix.next_contextual_mixes_gen();
                let live_location = *studio_mix.live_weather_location.peek();
                let (mix_res, perm_denied) =
                    fetch_contextual_mixes_with_context(&auth_mix, live_location).await;
                if perm_denied {
                    studio_mix.set_live_weather_location(false);
                }
                if let Ok(mixes) = mix_res {
                    if studio_mix.apply_contextual_mixes_if_current(gen, mixes) {
                        // If user has > 25 playlists, also resolve live counts for any matched
                        // contextual mix playlists that weren't resolved during initial `fetch_playlists`.
                        #[cfg(feature = "web")]
                        if studio_mix.playlists.peek().len() > 25 {
                            if let Some(nav) = studio_mix.navidrome_info() {
                                let mix_ids: Vec<String> = studio_mix
                                    .playlists
                                    .peek()
                                    .iter()
                                    .filter(|p| p.category.is_soulbeet_mix() && !p.is_smart)
                                    .map(|p| p.id.clone())
                                    .collect();
                                if !mix_ids.is_empty() {
                                    use futures::stream::{self, StreamExt};
                                    let resolved: Vec<(String, Option<u32>)> =
                                        stream::iter(mix_ids.into_iter().map(|pid| {
                                            let nav = nav.clone();
                                            async move {
                                                let cnt =
                                                    crate::navidrome_web::fetch_playlist_live_count(
                                                        &nav, &pid,
                                                    )
                                                    .await;
                                                (pid, cnt)
                                            }
                                        }))
                                        .buffer_unordered(6)
                                        .collect()
                                        .await;
                                    for (pid, cnt) in resolved {
                                        if let Some(count) = cnt {
                                            studio_mix.sync_playlist_count(&pid, count);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            });

            let (culture_res, archival_res, cfg_res) = futures::future::join3(
                auth.call(api::get_culture_profile()),
                auth.call(api::list_archival_upgrades()),
                auth.call(api::get_discovery_config()),
            )
            .await;
            if let Ok(profile) = culture_res {
                studio.culture_profile.set(profile);
            }
            if let Ok(upgrades) = archival_res {
                studio.archival_upgrades.set(upgrades);
            }
            if let Ok(cfg) = cfg_res {
                studio.discovery_lifetimes.set(cfg.lifetime_days);
            }
        }
    });

    // Clear stale lyrics immediately on track change (even when Lyrics tab is closed),
    // and auto-fetch when the Lyrics tab is open.
    use_effect(move || {
        let mut studio = studio;
        let tab = (studio.drawer_tab)();
        let current = player_ctx.current_track();
        let current_id = current
            .as_ref()
            .filter(|t| !t.id.is_empty())
            .map(|t| t.id.clone());

        if *studio.lyrics_song_id.peek() != current_id {
            let next_req = studio.lyrics_req_id.peek().wrapping_add(1);
            studio.lyrics_req_id.set(next_req);
            studio.lyrics.set(Vec::new());
            studio.lyrics_error.set(None);
            studio.lyrics_loading.set(false);
            studio.lyrics_fetched.set(false);
            studio.lyrics_song_id.set(None);
        }

        if tab == Some(DrawerTab::Lyrics) {
            if let Some(track) = current {
                if !track.id.is_empty()
                    && studio.lyrics_song_id.peek().as_deref() != Some(track.id.as_str())
                {
                    studio.fetch_lyrics_for(auth, track);
                }
            }
        }
    });

    // Push state snapshots to Soulbeet Connect ONLY when track, play/pause status, or seek changes
    // (memoized so unrelated `PlayerState` updates such as volume/mute/curation/keepalive never
    // emit redundant `UpdateState` frames).
    let mut last_pushed_connect_key =
        use_signal(|| None::<(Option<String>, PlaybackStatus, u64)>);
    use_effect(move || {
        let track_id = player_ctx.current_track().map(|t| t.id);
        let status = player_ctx.status();
        let seek_rev = seek_revision();
        let next_key = (track_id, status, seek_rev);
        if last_pushed_connect_key.peek().as_ref() == Some(&next_key) {
            return;
        }
        last_pushed_connect_key.set(Some(next_key));
        let snap = build_connect_snapshot(player_ctx);
        studio.send_connect(ConnectClientMessage::UpdateState { snapshot: snap });
    });

    // Download & Acquire-and-Play WebSocket (`/api/downloads/updates`)
    #[cfg(feature = "web")]
    {
        let mut dl_sig = downloads;
        let mut outdated_sig = outdated;
        let mut lib_import_sig = library_import_event;
        let mut completed_import_toasts = use_signal(HashSet::<String>::new);
        crate::websocket::use_resilient_websocket(
            || {
                api::download_updates_ws(
                    Some(true),
                    Some(true),
                    dioxus::fullstack::WebSocketOptions::new(),
                )
            },
            move |event: DownloadEvent| {
                if *outdated_sig.peek() {
                    return;
                }
                match event {
                    DownloadEvent::Progress(data) => {
                        let mut map = dl_sig.write();
                        for file in data {
                            if let Some(ref bid) = file.batch_id {
                                let placeholder_id = format!("retry:{bid}");
                                map.retain(|_, v| v.id != placeholder_id);
                            }
                            map.insert(file.item.clone(), file);
                        }
                    }
                    DownloadEvent::Snapshot(rows) => {
                        shared::download::apply_snapshot(&mut dl_sig.write(), rows);
                    }
                    DownloadEvent::Replaced {
                        previous_item,
                        entry,
                    } => {
                        let mut map = dl_sig.write();
                        map.remove(&previous_item);
                        map.insert(entry.item.clone(), *entry);
                    }
                    DownloadEvent::AutoDownload(auto_event) => {
                        match &auto_event {
                            shared::download::AutoDownloadEvent::PickedSource {
                                batch_id,
                                source,
                                ..
                            } => {
                                let placeholder_id = format!("retry:{batch_id}");
                                let mut map = dl_sig.write();
                                if let Some(row) = map.values_mut().find(|r| r.id == placeholder_id)
                                {
                                    row.source = source.clone();
                                }
                            }
                            shared::download::AutoDownloadEvent::FallbackToManual {
                                batch_id,
                                reason,
                                ..
                            } => {
                                let placeholder_id = format!("retry:{batch_id}");
                                let mut map = dl_sig.write();
                                if let Some(row) = map.values_mut().find(|r| r.id == placeholder_id)
                                {
                                    let msg = match reason {
                                        shared::download::ManualReason::NoConfidentMatch => {
                                            "No confident match found — try another source or tweak the title".to_string()
                                        }
                                        shared::download::ManualReason::LossyOnly { backend } => {
                                            format!(
                                                "Only lossy results on {} — enable Allow lossy fallback or pick {} directly",
                                                shared::backends::name(backend),
                                                shared::backends::name(backend)
                                            )
                                        }
                                        shared::download::ManualReason::IncompleteAlbum { found, expected } => {
                                            format!("Only found {found}/{expected} tracks — try another source")
                                        }
                                    };
                                    row.state = shared::download::DownloadState::Failed(msg.clone());
                                    row.error = Some(msg);
                                }
                            }
                            shared::download::AutoDownloadEvent::Failed { batch_id, failure } => {
                                let placeholder_id = format!("retry:{batch_id}");
                                let mut map = dl_sig.write();
                                if let Some(row) = map.values_mut().find(|r| r.id == placeholder_id)
                                {
                                    row.state = shared::download::DownloadState::Failed(
                                        failure.message.clone(),
                                    );
                                    row.error = Some(failure.message.clone());
                                    row.failure = Some(failure.clone());
                                }
                            }
                            _ => {}
                        }
                        auto_download_signal.set(Some(auto_event));
                    }
                    DownloadEvent::AcquireAndPlay(acquire_event) => {
                        handle_acquire_event(studio, player_ctx, acquire_event);
                    }
                    DownloadEvent::LibraryImport(import_event) => {
                        let ev = (*import_event).clone();
                        let should_toast = ev.batch.status
                            == shared::library_import::LibraryImportBatchStatus::Completed
                            && completed_import_toasts.write().insert(ev.batch.id.clone());
                        lib_import_sig.set(Some(ev.clone()));
                        if should_toast {
                            let mut s = studio;
                            let msg = if ev.batch.needs_decision_units > 0 {
                                format!(
                                    "Library import finished: {} imported, {} need attention.",
                                    ev.batch.imported_units, ev.batch.needs_decision_units
                                )
                            } else {
                                format!(
                                    "Library import finished: {} imported.",
                                    ev.batch.imported_units
                                )
                            };
                            s.show_toast(msg);
                        }
                    }
                    DownloadEvent::Build(server_build) => {
                        if !api::build_id::is_current(&server_build) {
                            outdated_sig.set(true);
                        }
                    }
                }
            },
        );
    }

    // Soulbeet Connect bidirectional WebSocket (`/api/ws/connect`)
    #[cfg(feature = "web")]
    {
        let audio_for_connect = Rc::clone(&audio_handle);
        use_future(move || {
            let mut studio = studio;
            let audio_for_connect = Rc::clone(&audio_for_connect);
            async move {
                use futures::StreamExt;
                let device_id = studio.local_device_id.peek().clone();
                let device_name = "Web Studio".to_string();
                let mut retry_count = 0u32;

                loop {
                    // Query parameters register this device on upgrade (no duplicate Register frame).
                    let conn = api::connect_ws(
                        Some(device_id.clone()),
                        Some(device_name.clone()),
                        Some("web".to_string()),
                        dioxus::fullstack::WebSocketOptions::new(),
                    )
                    .await;

                    match conn {
                        Ok(socket) => {
                            debug!("Opening Soulbeet Connect WS as {device_id}");
                            let (tx, rx) =
                                futures::channel::mpsc::unbounded::<ConnectClientMessage>();
                            studio.connect_outbound.set(Some(tx));

                            // Immediately publish our current snapshot on connect / reconnect.
                            // If this fails, fall through to cleanup + exponential backoff (never spin).
                            let initial_snap = build_connect_snapshot(player_ctx);
                            if socket
                                .send(ConnectClientMessage::UpdateState {
                                    snapshot: initial_snap,
                                })
                                .await
                                .is_ok()
                            {
                                // Persistent intervals live OUTSIDE the loop so incoming frames
                                // never starve heartbeats or active playback position sync.
                                let mut heartbeat =
                                    gloo_timers::future::IntervalStream::new(25_000).fuse();
                                let mut position_sync =
                                    gloo_timers::future::IntervalStream::new(5_000).fuse();
                                let mut rx = rx.fuse();
                                let mut confirmed_exchange = false;

                                loop {
                                    let recv_fut = socket.recv();
                                    futures::pin_mut!(recv_fut);

                                    futures::select! {
                                        _ = heartbeat.select_next_some() => {
                                            if socket.send(ConnectClientMessage::Heartbeat).await.is_err() {
                                                break;
                                            }
                                        }
                                        _ = position_sync.select_next_some() => {
                                            if player_ctx.is_playing() {
                                                let snap = build_connect_snapshot(player_ctx);
                                                if socket
                                                    .send(ConnectClientMessage::UpdateState { snapshot: snap })
                                                    .await
                                                    .is_err()
                                                {
                                                    break;
                                                }
                                            }
                                        }
                                        outgoing = rx.next() => {
                                            if let Some(msg) = outgoing {
                                                if socket.send(msg).await.is_err() {
                                                    break;
                                                }
                                            } else {
                                                break;
                                            }
                                        }
                                        incoming = futures::FutureExt::fuse(recv_fut) => {
                                            match incoming {
                                                Ok(event) => {
                                                    if !confirmed_exchange {
                                                        confirmed_exchange = true;
                                                        retry_count = 0;
                                                        info!("Connected to Soulbeet Connect WS as {device_id}");
                                                        if *studio.connect_status.peek() != ConnectHubStatus::Connected {
                                                            studio.connect_status.set(ConnectHubStatus::Connected);
                                                        }
                                                    }
                                                    match event {
                                                        ConnectServerEvent::DeviceList { devices, .. } => {
                                                            let active_name = devices
                                                                .iter()
                                                                .find(|d| d.is_active)
                                                                .map(|d| d.name.clone());
                                                            if player_ctx.state_signal().peek().active_device_name != active_name {
                                                                player_ctx.state_signal().write().active_device_name = active_name;
                                                            }
                                                            let remote_active = is_remote_connect_device_active(
                                                                &devices,
                                                                &studio.local_device_id.peek(),
                                                            );
                                                            if !connect_devices_visibly_equal(&studio.connect_devices.peek(), &devices) {
                                                                studio.connect_devices.set(devices);
                                                            }
                                                            if remote_active {
                                                                if let Some(engine) = audio_for_connect.as_ref() {
                                                                    if let Some(ref mut r) = *engine.pending_restore.borrow_mut() {
                                                                        r.autoplay = false;
                                                                    }
                                                                    engine.pending_restore_autoplay_gen.set(None);
                                                                    if player_ctx.state_signal().peek().status == PlaybackStatus::Loading {
                                                                        player_ctx.state_signal().write().status = PlaybackStatus::Paused;
                                                                    }
                                                                    persist_from_engine(
                                                                        auth,
                                                                        engine,
                                                                        player_state,
                                                                        position_secs,
                                                                        duration_secs,
                                                                        &studio,
                                                                        SessionSyncMode::LocalOnly,
                                                                    );
                                                                }
                                                            }
                                                        }
                                                        ConnectServerEvent::PlaybackUpdated { device_id: dev, snapshot } => {
                                                            let mut list = studio.connect_devices.write();
                                                            if let Some(item) = list.iter_mut().find(|d| d.device_id == dev) {
                                                                item.snapshot = Some(snapshot);
                                                            }
                                                        }
                                                        ConnectServerEvent::Command { command, .. } => {
                                                            apply_remote_connect_command(
                                                                studio,
                                                                player_ctx,
                                                                Rc::clone(&audio_for_connect),
                                                                command,
                                                            );
                                                        }
                                                    }
                                                }
                                                Err(e) => {
                                                    warn!("Connect WS closed: {e:?}");
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            studio.connect_outbound.set(None);
                            if !studio.connect_devices.peek().is_empty() {
                                studio.connect_devices.set(Vec::new());
                            }
                            if player_ctx.state_signal().peek().active_device_name.is_some() {
                                player_ctx.state_signal().write().active_device_name = None;
                            }
                        }
                        Err(e) => {
                            warn!("Connect WS failed: {e:?}");
                            studio.connect_outbound.set(None);
                            if !studio.connect_devices.peek().is_empty() {
                                studio.connect_devices.set(Vec::new());
                            }
                            if player_ctx.state_signal().peek().active_device_name.is_some() {
                                player_ctx.state_signal().write().active_device_name = None;
                            }
                        }
                    }

                    retry_count = retry_count.saturating_add(1);
                    let next_status = connect_status_after_disconnect(retry_count);
                    if *studio.connect_status.peek() != next_status {
                        studio.connect_status.set(next_status);
                    }
                    let delay = (1_500u32
                        .saturating_mul(2u32.saturating_pow(retry_count.min(4))))
                    .min(30_000);
                    gloo_timers::future::TimeoutFuture::new(delay).await;
                }
            }
        });
    }

    rsx! {
        PlayerProvider {
            state: player_state,
            position_secs,
            duration_secs,
            on_command: dispatcher,
            {children}
        }
    }
}

#[cfg(feature = "web")]
fn clear_web_audio(engine: &WebAudioEngine) {
    engine.load_gen.set(engine.load_gen.get().wrapping_add(1));
    *engine.loaded_track_id.borrow_mut() = None;
    engine.pending_seek_secs.set(None);
    engine.pending_transfer_seek.set(None);
    engine.pending_restore_autoplay_gen.set(None);
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(String::new(), false);
    let _ = engine.audio.pause();
    engine.audio.set_src("");
    revoke_active_blob_url(&engine.active_blob_url);
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn start_web_audio_restore(
    auth: Auth,
    engine: &WebAudioEngine,
    restore: PendingRestore,
    nav: Option<&NavidromeSessionInfo>,
    studio: &WebStudioContext,
    player_state: &mut Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
) {
    let state_snap = player_state.peek().clone();
    let Some(track) = state_snap
        .current_track
        .as_ref()
        .filter(|t| t.id == restore.track_id)
    else {
        return;
    };
    let is_cached = studio.is_track_cached(&track.id);
    if (state_snap.offline_only && !is_cached) || (!is_cached && nav.is_none()) {
        engine.pending_seek_secs.set(None);
        if state_snap.status == PlaybackStatus::Loading {
            player_state.write().status = PlaybackStatus::Paused;
        }
        return;
    }

    let remote_active = is_remote_connect_device_active(
        &studio.connect_devices.peek(),
        &studio.local_device_id.peek(),
    );
    let should_autoplay = restore.autoplay && !remote_active;
    let is_disc = track.is_discovery || studio.is_pending_discovery_song(&track.id);

    if is_cached {
        clear_web_audio(engine);
        let next_gen = engine.load_gen.get().wrapping_add(1);
        engine.load_gen.set(next_gen);
        engine
            .pending_seek_secs
            .set((restore.position_secs > 0.0).then_some(restore.position_secs));
        engine
            .pending_restore_autoplay_gen
            .set(should_autoplay.then_some(next_gen));

        let track_id = track.id.clone();
        let fallback_url = (!state_snap.offline_only)
            .then(|| nav.map(|info| ui::subsonic_stream_url(info, &track_id)))
            .flatten();
        let audio_ref = engine.audio.clone();
        let gen_ref = Rc::clone(&engine.load_gen);
        let loaded_ref = Rc::clone(&engine.loaded_track_id);
        let pending_seek_ref = Rc::clone(&engine.pending_seek_secs);
        let pending_restore_ref = Rc::clone(&engine.pending_restore);
        let pending_autoplay_ref = Rc::clone(&engine.pending_restore_autoplay_gen);
        let last_save_ref = Rc::clone(&engine.last_session_save_ms);
        let scrobble_ref = Rc::clone(&engine.scrobble);
        let blob_ref = Rc::clone(&engine.active_blob_url);
        let mut st_sig = *player_state;
        let studio_ref = *studio;

        spawn(async move {
            let blob_opt = crate::offline_cache::get_cached_audio_blob_url(&track_id).await;
            if gen_ref.get() != next_gen {
                if let Some(b) = blob_opt {
                    crate::offline_cache::revoke_blob_url(&b);
                }
                return;
            }
            let src_url = if let Some(blob_url) = blob_opt {
                revoke_active_blob_url(&blob_ref);
                *blob_ref.borrow_mut() = Some(blob_url.clone());
                blob_url
            } else if let Some(url) = fallback_url {
                revoke_active_blob_url(&blob_ref);
                url
            } else {
                pending_seek_ref.set(None);
                pending_autoplay_ref.set(None);
                if st_sig.peek().status == PlaybackStatus::Loading {
                    st_sig.write().status = PlaybackStatus::Paused;
                }
                return;
            };

            *loaded_ref.borrow_mut() = Some(track_id.clone());
            scrobble_ref
                .borrow_mut()
                .reset_with_discovery(track_id, is_disc);
            let cur_snap = st_sig.peek().clone();
            audio_ref.set_src(&src_url);
            audio_ref.set_volume(f64::from(cur_snap.volume));
            audio_ref.set_muted(cur_snap.muted);

            if !should_autoplay {
                let _ = audio_ref.pause();
                if st_sig.peek().status == PlaybackStatus::Loading {
                    st_sig.write().status = PlaybackStatus::Paused;
                }
                persist_engine_session_now(
                    auth,
                    &audio_ref,
                    &loaded_ref,
                    &pending_seek_ref,
                    &pending_restore_ref,
                    &pending_autoplay_ref,
                    &gen_ref,
                    &last_save_ref,
                    st_sig,
                    position_secs,
                    duration_secs,
                    &studio_ref,
                    SessionSyncMode::LocalOnly,
                );
            }
        });
        return;
    }

    let Some(info) = nav else {
        return;
    };
    let next_gen = engine.load_gen.get().wrapping_add(1);
    engine.load_gen.set(next_gen);
    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    engine
        .pending_seek_secs
        .set((restore.position_secs > 0.0).then_some(restore.position_secs));
    engine
        .pending_restore_autoplay_gen
        .set(should_autoplay.then_some(next_gen));
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(track.id.clone(), is_disc);

    let url = ui::subsonic_stream_url(info, &track.id);
    revoke_active_blob_url(&engine.active_blob_url);
    engine.audio.set_src(&url);
    engine.audio.set_volume(f64::from(state_snap.volume));
    engine.audio.set_muted(state_snap.muted);

    if !should_autoplay {
        let _ = engine.audio.pause();
        if player_state.peek().status == PlaybackStatus::Loading {
            player_state.write().status = PlaybackStatus::Paused;
        }
        persist_from_engine(
            auth,
            engine,
            *player_state,
            position_secs,
            duration_secs,
            studio,
            SessionSyncMode::LocalOnly,
        );
    }
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn start_web_audio_track(
    engine: &WebAudioEngine,
    track: &PlayerTrack,
    is_discovery: bool,
    nav: Option<&NavidromeSessionInfo>,
    studio: &WebStudioContext,
    player_state: &mut Signal<PlayerState>,
    autoplay: bool,
    initial_seek_secs: Option<f64>,
    jam_stream_override: Option<&str>,
) {
    let state_snap = player_state.peek().clone();
    if track.id.is_empty() {
        clear_web_audio(engine);
        player_state.write().status =
            PlaybackStatus::Error("Track is not indexed in Navidrome yet.".to_string());
        return;
    }

    let is_cached = studio.is_track_cached(&track.id);
    if jam_stream_override.is_none() && state_snap.offline_only && !is_cached {
        clear_web_audio(engine);
        player_state.write().status = PlaybackStatus::Error(
            "Offline Only mode is active: this track is not cached offline.".to_string(),
        );
        return;
    }

    if jam_stream_override.is_none() && is_cached {
        clear_web_audio(engine);
        let next_gen = engine.load_gen.get().wrapping_add(1);
        engine.load_gen.set(next_gen);
        engine
            .pending_seek_secs
            .set(initial_seek_secs.filter(|s| s.is_finite() && *s > 0.0));

        let track_id = track.id.clone();
        let fallback_url = (!state_snap.offline_only)
            .then(|| nav.map(|info| ui::subsonic_stream_url(info, &track_id)))
            .flatten();
        let audio_ref = engine.audio.clone();
        let gen_ref = Rc::clone(&engine.load_gen);
        let loaded_ref = Rc::clone(&engine.loaded_track_id);
        let scrobble_ref = Rc::clone(&engine.scrobble);
        let blob_ref = Rc::clone(&engine.active_blob_url);
        let mut st_sig = *player_state;

        spawn(async move {
            let blob_opt = crate::offline_cache::get_cached_audio_blob_url(&track_id).await;
            if gen_ref.get() != next_gen {
                if let Some(b) = blob_opt {
                    crate::offline_cache::revoke_blob_url(&b);
                }
                return;
            }
            let src_url = if let Some(blob_url) = blob_opt {
                revoke_active_blob_url(&blob_ref);
                *blob_ref.borrow_mut() = Some(blob_url.clone());
                blob_url
            } else if let Some(url) = fallback_url {
                revoke_active_blob_url(&blob_ref);
                url
            } else {
                st_sig.write().status = PlaybackStatus::Error(
                    "Offline cached audio is missing. Try re-saving this track.".to_string(),
                );
                return;
            };

            *loaded_ref.borrow_mut() = Some(track_id.clone());
            scrobble_ref
                .borrow_mut()
                .reset_with_discovery(track_id, is_discovery);

            let cur_snap = st_sig.peek().clone();
            audio_ref.set_src(&src_url);
            audio_ref.set_volume(f64::from(cur_snap.volume));
            audio_ref.set_muted(cur_snap.muted);

            let wants_play = autoplay && cur_snap.status != PlaybackStatus::Paused;
            if !wants_play {
                let _ = audio_ref.pause();
                if st_sig.peek().status == PlaybackStatus::Loading {
                    st_sig.write().status = PlaybackStatus::Paused;
                }
                return;
            }

            if let Ok(promise) = audio_ref.play() {
                if wasm_bindgen_futures::JsFuture::from(promise).await.is_err()
                    && gen_ref.get() == next_gen
                    && matches!(
                        st_sig.peek().status,
                        PlaybackStatus::Loading | PlaybackStatus::Playing
                    )
                {
                    st_sig.write().status = PlaybackStatus::Paused;
                }
            }
        });
        return;
    }

    let url = if let Some(jurl) = jam_stream_override {
        jurl.to_string()
    } else if let Some(info) = nav {
        ui::subsonic_stream_url(info, &track.id)
    } else {
        clear_web_audio(engine);
        player_state.write().status =
            PlaybackStatus::Error("Connect Navidrome in Settings to stream audio.".to_string());
        return;
    };

    let next_gen = engine.load_gen.get().wrapping_add(1);
    engine.load_gen.set(next_gen);
    engine.pending_restore_autoplay_gen.set(None);
    engine
        .pending_seek_secs
        .set(initial_seek_secs.filter(|s| s.is_finite() && *s > 0.0));
    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(track.id.clone(), is_discovery);

    revoke_active_blob_url(&engine.active_blob_url);
    engine.audio.set_src(&url);
    engine.audio.set_volume(f64::from(state_snap.volume));
    engine.audio.set_muted(state_snap.muted);

    if !autoplay {
        let _ = engine.audio.pause();
        player_state.write().status = PlaybackStatus::Paused;
        return;
    }

    if let Ok(promise) = engine.audio.play() {
        let mut st = *player_state;
        let gen_ref = Rc::clone(&engine.load_gen);
        spawn(async move {
            if wasm_bindgen_futures::JsFuture::from(promise).await.is_err()
                && gen_ref.get() == next_gen
                && matches!(
                    st.peek().status,
                    PlaybackStatus::Loading | PlaybackStatus::Playing
                )
            {
                st.write().status = PlaybackStatus::Paused;
            }
        });
    }
}

/// Maps the post-disconnect retry count to the UI hub status: a single retry
/// (including the first drop of an established connection) keeps the status in
/// `Connecting`, while two or more consecutive failed handshakes surface
/// `Unavailable` so reverse-proxy misconfigurations are visible in the popup.
#[cfg(any(feature = "web", test))]
fn connect_status_after_disconnect(retry_count: u32) -> ConnectHubStatus {
    if retry_count >= 2 {
        ConnectHubStatus::Unavailable
    } else {
        ConnectHubStatus::Connecting
    }
}

/// Compares two Connect device slices ignoring volatile keepalive timestamps (`last_seen_unix`
/// and snapshot `updated_at_unix`) so periodic 25s heartbeats do not cause redundant re-renders.
#[cfg(any(feature = "web", test))]
fn connect_devices_visibly_equal(a: &[ConnectDevice], b: &[ConnectDevice]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.device_id == y.device_id
                && x.name == y.name
                && x.platform == y.platform
                && x.is_active == y.is_active
                && snapshots_visibly_equal(x.snapshot.as_ref(), y.snapshot.as_ref())
        })
}

#[cfg(any(feature = "web", test))]
fn snapshots_visibly_equal(a: Option<&PlaybackSnapshot>, b: Option<&PlaybackSnapshot>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.song_id == y.song_id
                && x.title == y.title
                && x.artist == y.artist
                && x.album == y.album
                && x.cover_art_id == y.cover_art_id
                && x.is_playing == y.is_playing
                && x.position_ms == y.position_ms
                && x.duration_ms == y.duration_ms
                && x.queue_song_ids == y.queue_song_ids
                && x.queue_index == y.queue_index
                && x.volume.to_bits() == y.volume.to_bits()
                && x.is_pending_discovery == y.is_pending_discovery
        }
        _ => false,
    }
}

#[cfg(feature = "web")]
fn apply_remote_connect_command(
    mut studio: WebStudioContext,
    player: PlayerContext,
    engine: Rc<Option<WebAudioEngine>>,
    command: ConnectCommand,
) {
    match command {
        ConnectCommand::Play => {
            if !player.is_playing() {
                player.toggle_play_pause();
            }
        }
        ConnectCommand::Pause => {
            if player.is_playing() {
                player.toggle_play_pause();
            }
        }
        ConnectCommand::TogglePlay => player.toggle_play_pause(),
        ConnectCommand::Next => player.next(),
        ConnectCommand::Previous => player.previous(),
        ConnectCommand::Seek { position_ms } => player.seek((position_ms as f64) / 1000.0),
        ConnectCommand::SetVolume { volume } => player.set_volume(volume),
        ConnectCommand::TransferPlayback { snapshot, .. } => {
            use futures::stream::{self, StreamExt};
            let target_secs = (snapshot.position_ms as f64) / 1000.0;
            let queue_ids = snapshot.queue_song_ids;
            let requested_index = snapshot.queue_index;
            let should_play = snapshot.is_playing;

            if let Some(song_id) = snapshot.song_id {
                let nav_opt = studio.navidrome_info();
                let cover = nav_opt
                    .as_ref()
                    .map(|_| web_cover_art_url(&song_id, 256));
                let mut pt = PlayerTrack {
                    id: song_id.clone(),
                    title: snapshot
                        .title
                        .unwrap_or_else(|| "Transferred Track".to_string()),
                    artist: snapshot
                        .artist
                        .unwrap_or_else(|| "Unknown Artist".to_string()),
                    album: snapshot.album,
                    cover_art_url: cover,
                    cover_art_id: snapshot.cover_art_id.or_else(|| Some(song_id.clone())),
                    duration_secs: Some((snapshot.duration_ms / 1000) as u32),
                    is_discovery: snapshot.is_pending_discovery,
                    ..Default::default()
                };
                studio.apply_curation_overrides(&mut pt);
                if let Some(eng) = engine.as_ref() {
                    eng.pending_transfer_seek
                        .set((target_secs > 0.0).then_some(target_secs));
                }
                // Respect paused handoff natively via `autoplay: should_play` (never triggers audio.play when false).
                player.play_track_with_autoplay(pt.clone(), should_play);
                if target_secs > 0.0 {
                    player.seek(target_secs);
                }

                // Capture monotonic transfer generation AFTER `play_track_with_autoplay` bumped it so
                // any newer queue command invalidates this async hydration task.
                let my_gen = *studio.transfer_gen.peek();

                // Hydrate the full transferred queue with bounded concurrency without interrupting playback.
                if queue_ids.len() > 1 {
                    if let Some(nav) = nav_opt {
                        let active_song_id = song_id.clone();
                        let active_track = pt;
                        spawn(async move {
                            let mut indexed: Vec<(usize, PlayerTrack)> = stream::iter(
                                queue_ids.into_iter().take(50).enumerate().map(|(pos, sid)| {
                                    let nav = nav.clone();
                                    let active_id = active_song_id.clone();
                                    let active_pt = active_track.clone();
                                    async move {
                                        if sid == active_id {
                                            return Some((pos, active_pt));
                                        }
                                        match crate::navidrome_web::fetch_song(&nav, &sid).await {
                                            Ok(Some(mut t)) => {
                                                studio.apply_curation_overrides(&mut t);
                                                Some((pos, t))
                                            }
                                            _ => None,
                                        }
                                    }
                                }),
                            )
                            .buffer_unordered(6)
                            .collect::<Vec<_>>()
                            .await
                            .into_iter()
                            .flatten()
                            .collect();
                            indexed.sort_by_key(|(pos, _)| *pos);
                            let tracks: Vec<PlayerTrack> =
                                indexed.into_iter().map(|(_, t)| t).collect();

                            if *studio.transfer_gen.peek() != my_gen {
                                return;
                            }
                            if tracks.len() > 1 {
                                let mut state_sig = player.state_signal();
                                let mut state = state_sig.write();
                                if state.current_track.as_ref().map(|t| t.id.as_str())
                                    == Some(active_song_id.as_str())
                                {
                                    let resolved_idx = tracks
                                        .get(requested_index)
                                        .filter(|t| t.id == active_song_id)
                                        .map(|_| requested_index)
                                        .or_else(|| {
                                            tracks.iter().position(|t| t.id == active_song_id)
                                        })
                                        .unwrap_or(0);
                                    state.queue = tracks;
                                    state.queue_index = Some(resolved_idx);
                                }
                            }
                        });
                    }
                }
            } else if !queue_ids.is_empty() {
                if let Some(nav) = studio.navidrome_info() {
                    let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                    studio.transfer_gen.set(my_gen);
                    let engine_for_spawn = Rc::clone(&engine);
                    spawn(async move {
                        let mut indexed: Vec<(usize, PlayerTrack)> = stream::iter(
                            queue_ids.into_iter().take(50).enumerate().map(|(pos, sid)| {
                                let nav = nav.clone();
                                async move {
                                    match crate::navidrome_web::fetch_song(&nav, &sid).await {
                                        Ok(Some(mut t)) => {
                                            studio.apply_curation_overrides(&mut t);
                                            Some((pos, t))
                                        }
                                        _ => None,
                                    }
                                }
                            }),
                        )
                        .buffer_unordered(6)
                        .collect::<Vec<_>>()
                        .await
                        .into_iter()
                        .flatten()
                        .collect();
                        indexed.sort_by_key(|(pos, _)| *pos);
                        let tracks: Vec<PlayerTrack> =
                            indexed.into_iter().map(|(_, t)| t).collect();

                        if tracks.is_empty() || *studio.transfer_gen.peek() != my_gen {
                            return;
                        }
                        let idx = requested_index.min(tracks.len() - 1);
                        if let Some(eng) = engine_for_spawn.as_ref() {
                            eng.pending_transfer_seek
                                .set((target_secs > 0.0).then_some(target_secs));
                        }
                        player.play_queue_with_autoplay(tracks, idx, should_play);
                        if target_secs > 0.0 {
                            player.seek(target_secs);
                        }
                    });
                }
            }
        }
        ConnectCommand::LoadQueue {
            song_ids,
            start_index,
            start_position_ms,
            autoplay,
        } => {
            use futures::stream::{self, StreamExt};
            if song_ids.is_empty() {
                return;
            }
            let Some(nav) = studio.navidrome_info() else {
                return;
            };
            let my_gen = studio.transfer_gen.peek().wrapping_add(1);
            studio.transfer_gen.set(my_gen);
            let target_secs = (start_position_ms as f64) / 1000.0;
            let engine_for_spawn = Rc::clone(&engine);
            spawn(async move {
                let mut indexed: Vec<(usize, PlayerTrack)> = stream::iter(
                    song_ids.into_iter().take(50).enumerate().map(|(pos, sid)| {
                        let nav = nav.clone();
                        async move {
                            match crate::navidrome_web::fetch_song(&nav, &sid).await {
                                Ok(Some(mut t)) => {
                                    studio.apply_curation_overrides(&mut t);
                                    Some((pos, t))
                                }
                                _ => None,
                            }
                        }
                    }),
                )
                .buffer_unordered(6)
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .flatten()
                .collect();
                indexed.sort_by_key(|(pos, _)| *pos);
                let tracks: Vec<PlayerTrack> = indexed.into_iter().map(|(_, t)| t).collect();
                if tracks.is_empty() || *studio.transfer_gen.peek() != my_gen {
                    return;
                }
                if let Some(eng) = engine_for_spawn.as_ref() {
                    eng.pending_transfer_seek
                        .set((target_secs > 0.0).then_some(target_secs));
                }
                player.play_queue_with_autoplay(tracks, start_index, autoplay);
                if target_secs > 0.0 {
                    player.seek(target_secs);
                }
            });
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn js_day_to_iso_weekday(js_day: u32) -> u8 {
    if js_day == 0 {
        7
    } else {
        js_day as u8
    }
}

/// Returns the browser's current local hour (`0..=23`) on WASM, or `None` on non-WASM targets.
pub fn local_browser_hour() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_sys::Date::new_0().get_hours() as u8)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// Returns the browser's current local ISO weekday (`1` = Monday .. `7` = Sunday) on WASM,
/// or `None` on non-WASM targets.
pub fn local_browser_weekday() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_day_to_iso_weekday(js_sys::Date::new_0().get_day()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(target_arch = "wasm32")]
const LIVE_WEATHER_LOCATION_KEY: &str = "soulbeet_live_weather_location";

fn load_live_weather_location() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LIVE_WEATHER_LOCATION_KEY).ok().flatten())
            .is_some_and(|v| v == "1")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Rounds a coordinate to `0.1` degrees (~11 km city-scale accuracy) and normalizes `-0.0` to `0.0`.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn round_coord_tenth(v: f64) -> f64 {
    let rounded = (v * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Validates raw browser coordinates (rejecting NaN, Infinity, out-of-range, and Null Island
/// `(0.0, 0.0)`) and rounds them to `0.1` degrees before network transmission.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn sanitize_browser_coords(lat: f64, lon: f64) -> Option<(f64, f64)> {
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
        || (lat == 0.0 && lon == 0.0)
    {
        return None;
    }
    Some((round_coord_tenth(lat), round_coord_tenth(lon)))
}

/// Result of a coarse browser geolocation request.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum BrowserGeoResult {
    Coords(f64, f64),
    PermissionDenied,
    Unavailable,
}

/// Requests coarse (`0.1` degree) browser coordinates via `navigator.geolocation`.
///
/// Closure lifetimes are retained in a self-releasing `Rc<RefCell<...>>` holder until the browser
/// actually invokes either callback (then dropped on the next microtask via `spawn_local`), so a
/// timeout or cancelled future while the user reads the permission prompt NEVER causes a
/// `wasm-bindgen` dropped-closure JS exception.
pub async fn fetch_browser_coarse_coords(interactive_prompt: bool) -> BrowserGeoResult {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        type GeoClosures = (
            Closure<dyn FnMut(web_sys::Position)>,
            Closure<dyn FnMut(web_sys::PositionError)>,
        );

        let Some(window) = web_sys::window() else {
            return BrowserGeoResult::Unavailable;
        };
        let Ok(geolocation) = window.navigator().geolocation() else {
            return BrowserGeoResult::Unavailable;
        };
        let options = web_sys::PositionOptions::new();
        options.set_enable_high_accuracy(false);
        options.set_maximum_age(600_000);
        let geo_timeout_ms: u32 = if interactive_prompt { 10_000 } else { 2_500 };
        options.set_timeout(geo_timeout_ms);

        let (tx, rx) = futures::channel::oneshot::channel::<BrowserGeoResult>();
        let tx_cell = Rc::new(std::cell::RefCell::new(Some(tx)));
        let closures_holder: Rc<std::cell::RefCell<Option<GeoClosures>>> =
            Rc::new(std::cell::RefCell::new(None));

        let tx_ok = Rc::clone(&tx_cell);
        let holder_ok = Rc::clone(&closures_holder);
        let on_success =
            Closure::<dyn FnMut(web_sys::Position)>::new(move |pos: web_sys::Position| {
                let coords = pos.coords();
                let res = match sanitize_browser_coords(coords.latitude(), coords.longitude()) {
                    Some((lat, lon)) => BrowserGeoResult::Coords(lat, lon),
                    None => BrowserGeoResult::Unavailable,
                };
                if let Some(sender) = tx_ok.borrow_mut().take() {
                    let _ = sender.send(res);
                }
                if let Some(taken) = holder_ok.borrow_mut().take() {
                    wasm_bindgen_futures::spawn_local(async move {
                        drop(taken);
                    });
                }
            });

        let tx_err = Rc::clone(&tx_cell);
        let holder_err = Rc::clone(&closures_holder);
        let on_error =
            Closure::<dyn FnMut(web_sys::PositionError)>::new(move |err: web_sys::PositionError| {
                let res = if err.code() == web_sys::PositionError::PERMISSION_DENIED {
                    BrowserGeoResult::PermissionDenied
                } else {
                    BrowserGeoResult::Unavailable
                };
                if let Some(sender) = tx_err.borrow_mut().take() {
                    let _ = sender.send(res);
                }
                if let Some(taken) = holder_err.borrow_mut().take() {
                    wasm_bindgen_futures::spawn_local(async move {
                        drop(taken);
                    });
                }
            });

        let call_res = geolocation.get_current_position_with_error_callback_and_options(
            on_success.as_ref().unchecked_ref(),
            Some(on_error.as_ref().unchecked_ref()),
            &options,
        );
        if call_res.is_err() {
            return BrowserGeoResult::Unavailable;
        }
        // Keep closures alive until the browser invokes either callback.
        *closures_holder.borrow_mut() = Some((on_success, on_error));

        let wait_ms: u32 = if interactive_prompt { 30_000 } else { 2_500 };
        let timeout = gloo_timers::future::TimeoutFuture::new(wait_ms);
        futures::pin_mut!(rx);
        futures::pin_mut!(timeout);
        match futures::future::select(rx, timeout).await {
            futures::future::Either::Left((Ok(res), _)) => res,
            _ => BrowserGeoResult::Unavailable,
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = interactive_prompt;
        BrowserGeoResult::Unavailable
    }
}

/// Fetches active contextual mixes with the browser's local clock and optional coarse location
/// when the user has opted into live weather location.
/// Returns `(result, permission_was_denied)` so callers can automatically clear the persisted
/// live-location preference if the user revoked browser geolocation permission.
pub async fn fetch_contextual_mixes_with_context(
    auth: &Auth,
    live_location: bool,
) -> (Result<Vec<ContextualMixSummary>, ServerFnError>, bool) {
    let local_hour = local_browser_hour();
    let local_weekday = local_browser_weekday();
    let (lat, lon, perm_denied) = if live_location {
        match fetch_browser_coarse_coords(false).await {
            BrowserGeoResult::Coords(la, lo) => (Some(la), Some(lo), false),
            BrowserGeoResult::PermissionDenied => (None, None, true),
            BrowserGeoResult::Unavailable => (None, None, false),
        }
    } else {
        (None, None, false)
    };
    let res = auth
        .call(api::list_active_contextual_mixes(
            local_hour,
            local_weekday,
            lat,
            lon,
        ))
        .await;
    (res, perm_denied)
}

fn load_or_create_device_id() -> String {
    #[cfg(feature = "web")]
    {
        // Use per-tab sessionStorage so opening/closing a second browser tab never
        // collides with or unregisters the active tab's Connect device ID.
        if let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
            if let Ok(Some(existing)) = storage.get_item("soulbeet.connect.device_id") {
                if !existing.trim().is_empty() {
                    return existing;
                }
            }
            let generated = format!("web-{}", js_sys::Math::random().to_bits());
            let _ = storage.set_item("soulbeet.connect.device_id", &generated);
            return generated;
        }
        // Private browsing or blocked storage: still generate a unique per-tab ID.
        format!("web-{}", js_sys::Math::random().to_bits())
    }
    #[cfg(not(feature = "web"))]
    {
        "web-studio".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrobble_tracker_sends_now_playing_once_and_ignores_seek_jumps() {
        let mut tracker = ScrobbleTracker::default();
        tracker.reset("song-42".into());

        // Now-playing fires exactly once per track play
        assert_eq!(tracker.on_playing().as_deref(), Some("song-42"));
        assert_eq!(tracker.on_playing(), None);

        // Short tracks (< 30s) never scrobble
        for sec in 0..25 {
            assert_eq!(tracker.on_timeupdate(f64::from(sec), 25.0), None);
        }

        // Seeking straight to 95s on a 100s track does NOT count as 95s listened
        tracker.reset("song-99".into());
        assert_eq!(tracker.on_timeupdate(0.0, 100.0), None);
        assert_eq!(tracker.on_timeupdate(95.0, 100.0), None);
        assert_eq!(tracker.on_timeupdate(96.0, 100.0), None);

        // Listening monotonically past 50% (50s of 100s) triggers scrobble exactly once
        tracker.reset("song-100".into());
        let mut triggered = 0;
        for step in 0..=60 {
            if tracker.on_timeupdate(f64::from(step), 100.0).is_some() {
                triggered += 1;
            }
        }
        assert_eq!(triggered, 1);

        // Long tracks (> 480s) cap scrobble threshold at 240s
        tracker.reset("song-long".into());
        let mut scrobble_at = None;
        for step in 0..=300 {
            if tracker.on_timeupdate(f64::from(step), 600.0).is_some() {
                scrobble_at = Some(step);
            }
        }
        assert_eq!(scrobble_at, Some(240));
    }

    #[test]
    fn connect_device_visible_equality_ignores_keepalive_timestamps() {
        let base = ConnectDevice {
            device_id: "d1".into(),
            name: "Web Studio".into(),
            platform: shared::client::DevicePlatform::Web,
            is_active: true,
            last_seen_unix: 100,
            snapshot: Some(PlaybackSnapshot {
                song_id: Some("s1".into()),
                title: Some("Song".into()),
                artist: Some("Artist".into()),
                album: None,
                cover_art_id: None,
                is_playing: true,
                position_ms: 10_000,
                duration_ms: 180_000,
                queue_song_ids: vec!["s1".into()],
                queue_index: 0,
                volume: 1.0,
                is_pending_discovery: false,
                updated_at_unix: 100,
            }),
        };
        let mut heartbeat_update = base.clone();
        heartbeat_update.last_seen_unix = 125;
        if let Some(ref mut snap) = heartbeat_update.snapshot {
            snap.updated_at_unix = 125;
        }
        assert!(connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[heartbeat_update]
        ));

        let mut active_changed = base.clone();
        active_changed.is_active = false;
        assert!(!connect_devices_visibly_equal(&[base], &[active_changed]));
    }

    #[test]
    fn connect_status_marks_hub_unavailable_after_repeated_failures() {
        assert_eq!(connect_status_after_disconnect(0), ConnectHubStatus::Connecting);
        assert_eq!(connect_status_after_disconnect(1), ConnectHubStatus::Connecting);
        assert_eq!(connect_status_after_disconnect(2), ConnectHubStatus::Unavailable);
        assert_eq!(connect_status_after_disconnect(5), ConnectHubStatus::Unavailable);
    }

    #[test]
    fn js_day_to_iso_weekday_maps_sunday_to_seven_and_mon_to_sat_directly() {
        assert_eq!(js_day_to_iso_weekday(0), 7);
        assert_eq!(js_day_to_iso_weekday(1), 1);
        assert_eq!(js_day_to_iso_weekday(2), 2);
        assert_eq!(js_day_to_iso_weekday(3), 3);
        assert_eq!(js_day_to_iso_weekday(4), 4);
        assert_eq!(js_day_to_iso_weekday(5), 5);
        assert_eq!(js_day_to_iso_weekday(6), 6);
    }

    #[test]
    fn round_coord_tenth_rounds_to_nearest_tenth_degree() {
        assert!((round_coord_tenth(48.8582) - 48.9).abs() < 1e-9);
        assert!((round_coord_tenth(2.3387) - 2.3).abs() < 1e-9);
        assert!((round_coord_tenth(-33.8688) - (-33.9)).abs() < 1e-9);
        assert!((round_coord_tenth(0.04) - 0.0).abs() < 1e-9);
        assert!((round_coord_tenth(45.75) - 45.8).abs() < 1e-9);
        assert!(!round_coord_tenth(-0.04).is_sign_negative());
        assert!(!round_coord_tenth(-0.0).is_sign_negative());
        assert_eq!(sanitize_browser_coords(0.0, 0.0), None);
        assert_eq!(sanitize_browser_coords(f64::NAN, 2.3), None);
        assert_eq!(sanitize_browser_coords(91.0, 2.3), None);
        assert_eq!(sanitize_browser_coords(45.75, 4.84), Some((45.8, 4.8)));
    }

    #[test]
    fn acquire_key_distinguishes_same_title_recordings_by_mbid() {
        let studio_rec = acquire_key(
            Some("11111111-1111-1111-1111-111111111111"),
            None,
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        let live_rec = acquire_key(
            Some("22222222-2222-2222-2222-222222222222"),
            None,
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        assert_ne!(studio_rec, live_rec);
        assert_eq!(studio_rec, "mbid:11111111-1111-1111-1111-111111111111");

        // Blank or missing MBID and catalog_id falls back to normalized artist::title
        assert_eq!(
            acquire_key(
                Some("  "),
                Some("   "),
                " Blue Öyster Cult ",
                " (Don't Fear) The Reaper "
            ),
            acquire_key(None, None, "blue öyster cult", "(don't fear) the reaper")
        );
    }

    #[test]
    fn acquire_key_distinguishes_deezer_tracks_without_mbid_and_correlates_ws_events() {
        let edition_a = acquire_key(
            None,
            Some("deezer:track:111"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        let edition_b = acquire_key(
            None,
            Some("deezer:track:222"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        assert_ne!(edition_a, edition_b);
        assert_eq!(edition_a, "id:deezer:track:111");
        assert_eq!(edition_b, "id:deezer:track:222");

        // Pre-response WS event (before HTTP returns request_id) correlates to the unique in-flight entry
        let mut states = HashMap::new();
        states.insert(
            edition_a.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: None,
                catalog_id: Some("deezer:track:111".to_string()),
                artist: "Blue Öyster Cult".to_string(),
                title: "(Don't Fear) The Reaper".to_string(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        let early_ws = AcquireAndPlayEvent {
            request_id: "req-111".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Acquiring {
                backend_id: "slskd".to_string(),
                backend_name: "Soulseek".to_string(),
                source: None,
                quality: None,
            },
        };
        let (matched_key, _, _, matched_cid) = resolve_acquire_event_key(&states, &early_ws);
        assert_eq!(matched_key, edition_a);
        assert_eq!(matched_cid.as_deref(), Some("deezer:track:111"));

        // Once request_id is recorded on edition_a and edition_b starts in parallel,
        // both correlate independently without colliding.
        states.get_mut(&edition_a).unwrap().request_id = "req-111".to_string();
        states.get_mut(&edition_a).unwrap().job_id = Some("job-111".to_string());
        states.insert(
            edition_b.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: None,
                catalog_id: Some("deezer:track:222".to_string()),
                artist: "Blue Öyster Cult".to_string(),
                title: "(Don't Fear) The Reaper".to_string(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        let post_ws_a = AcquireAndPlayEvent {
            request_id: "req-111".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Importing,
        };
        let (key_a, job_a, _, cid_a) = resolve_acquire_event_key(&states, &post_ws_a);
        assert_eq!(key_a, edition_a);
        assert_eq!(job_a.as_deref(), Some("job-111"));
        assert_eq!(cid_a.as_deref(), Some("deezer:track:111"));

        let early_ws_b = AcquireAndPlayEvent {
            request_id: "req-222".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Indexing,
        };
        let (key_b, job_b, _, cid_b) = resolve_acquire_event_key(&states, &early_ws_b);
        assert_eq!(key_b, edition_b);
        assert_eq!(job_b, None);
        assert_eq!(cid_b.as_deref(), Some("deezer:track:222"));
    }

    #[test]
    fn scrobble_tracker_suppresses_discovery_and_resets_cleanly_on_track_transition() {
        let mut tracker = ScrobbleTracker::default();

        // Discovery preview suppresses both now-playing and full scrobble
        tracker.reset_with_discovery("disc-1".into(), true);
        assert_eq!(tracker.on_playing(), None);
        for step in 0..=120 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 120.0), None);
        }

        // Transitioning to a normal library track starts fresh with zero bleed-over
        tracker.reset_with_discovery("lib-1".into(), false);
        assert_eq!(tracker.on_playing().as_deref(), Some("lib-1"));
        assert_eq!(tracker.on_playing(), None);
        let mut scrobbled = None;
        for step in 0..=70 {
            if let Some(id) = tracker.on_timeupdate(f64::from(step), 120.0) {
                assert!(scrobbled.is_none(), "must scrobble only once");
                scrobbled = Some((step, id));
            }
        }
        assert_eq!(scrobbled, Some((60, "lib-1".to_string())));

        // Transitioning back to discovery immediately suppresses both signals
        tracker.reset_with_discovery("disc-2".into(), true);
        assert_eq!(tracker.on_playing(), None);
        for step in 0..=100 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }

        // Late discovery identification mid-play stops any pending scrobble
        tracker.reset_with_discovery("late-disc".into(), false);
        for step in 0..=40 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }
        tracker.mark_discovery_if_matching("late-disc");
        for step in 41..=100 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }
    }

    #[test]
    fn persisted_web_prefs_roundtrip_and_sanitizes_volume_and_repeat() {
        assert_eq!(WEB_PLAYER_PREFS_STORAGE_KEY, "soulbeet.web_player.prefs.v1");
        assert_eq!(
            WEB_PLAYER_SESSION_STORAGE_KEY,
            "soulbeet.web_player.session.v1"
        );
        let mut st = PlayerState::default();
        st.volume = 0.65;
        st.muted = true;
        st.shuffle = true;
        st.repeat = RepeatMode::One;

        let prefs = PersistedWebPrefs::from_state(&st);
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains("\"repeat\":\"one\""));

        let decoded: PersistedWebPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.sanitized_volume(), 0.65);
        assert!(decoded.muted);
        assert!(decoded.shuffle);
        assert_eq!(decoded.repeat_mode(), RepeatMode::One);

        // Out-of-range volume and unknown repeat values sanitize cleanly
        let edge: PersistedWebPrefs = serde_json::from_str(
            r#"{"volume": 4.2, "muted": false, "shuffle": false, "repeat": "bogus"}"#,
        )
        .unwrap();
        assert_eq!(edge.sanitized_volume(), 1.0);
        assert_eq!(edge.repeat_mode(), RepeatMode::Off);

        let negative = PersistedWebPrefs {
            volume: -0.5,
            muted: false,
            shuffle: false,
            repeat: "ALL".into(),
            offline_only: false,
            auto_continue: false,
        };
        assert_eq!(negative.sanitized_volume(), 0.0);
        assert_eq!(negative.repeat_mode(), RepeatMode::All);
        assert!(!negative.auto_continue);
        assert!(edge.auto_continue);

        let nan_vol = PersistedWebPrefs {
            volume: f32::NAN,
            ..Default::default()
        };
        assert_eq!(nan_vol.sanitized_volume(), 1.0);
    }

    #[test]
    fn persisted_web_session_roundtrip_rederives_cover_art_and_hydrates_state() {
        let track_a = PlayerTrack {
            id: "song-a".into(),
            title: "Nightcall".into(),
            artist: "Kavinsky".into(),
            album: Some("OutRun".into()),
            cover_art_url: Some("https://ephemeral-creds.example/old".into()),
            cover_art_id: Some("al-99".into()),
            duration_secs: Some(258),
            is_discovery: false,
            starred: true,
            rating: 5,
            codec_badge: Some("FLAC 16/44.1".into()),
            ..Default::default()
        };
        let track_b = PlayerTrack {
            id: "song-b".into(),
            title: "Staged Cut".into(),
            artist: "New Act".into(),
            album: None,
            cover_art_url: None,
            cover_art_id: None,
            duration_secs: Some(200),
            is_discovery: true,
            discovery_track_id: Some("dt-7".into()),
            days_remaining: Some(11),
            reason_label: Some("Fresh Picks".into()),
            ..Default::default()
        };

        let mut st = PlayerState::default();
        st.volume = 0.72;
        st.shuffle = true;
        st.repeat = RepeatMode::All;
        st.hydrate_restored_session(
            vec![track_a.clone(), track_b.clone()],
            1,
            PlaybackStatus::Playing,
        );

        let session = build_persisted_web_session(
            "user-a",
            &st,
            84.5,
            200.0,
            false,
            false,
            1_700_000_000_000,
        )
        .expect("non-empty queue should produce a session");
        assert_eq!(session.user_id, "user-a");
        let json = serde_json::to_string(&session).unwrap();
        // Ephemeral cover_art_url must never be serialized
        assert!(!json.contains("ephemeral-creds.example"));

        let decoded: PersistedWebSession = serde_json::from_str(&json).unwrap();
        let prefs = PersistedWebPrefs::from_state(&st);
        let (hydrated, pos, dur, pending) =
            hydrate_initial_player_state(Some(prefs), Some(decoded), Some("user-a"));

        assert_eq!(hydrated.volume, 0.72);
        assert!(hydrated.shuffle);
        assert_eq!(hydrated.repeat, RepeatMode::All);
        assert_eq!(hydrated.queue.len(), 2);
        assert_eq!(hydrated.queue_index, Some(1));
        assert_eq!(hydrated.status, PlaybackStatus::Loading);
        assert!(!hydrated.autoplay_blocked);
        assert_eq!(pos, 84.5);
        assert_eq!(dur, 200.0);

        // Cover art URL is re-derived cleanly from cover_art_id (and falls back to id)
        assert_eq!(
            hydrated.queue[0].cover_art_url.as_deref(),
            Some("/api/cover-art/al-99?size=256")
        );
        assert_eq!(
            hydrated.queue[1].cover_art_url.as_deref(),
            Some("/api/cover-art/song-b?size=256")
        );
        let cur = hydrated.current_track.as_ref().unwrap();
        assert_eq!(cur.id, "song-b");
        assert!(cur.is_discovery);
        assert_eq!(cur.discovery_track_id.as_deref(), Some("dt-7"));
        assert_eq!(cur.days_remaining, Some(11));

        assert_eq!(
            pending,
            Some(PendingRestore {
                track_id: "song-b".into(),
                position_secs: 84.5,
                autoplay: true,
            })
        );
    }

    #[test]
    fn persisted_web_session_rejects_mismatched_or_missing_user_id() {
        let mut st = PlayerState::default();
        st.volume = 0.55;
        st.hydrate_restored_session(
            vec![PlayerTrack {
                id: "secret-song".into(),
                title: "Private Track".into(),
                artist: "User A Artist".into(),
                duration_secs: Some(190),
                ..Default::default()
            }],
            0,
            PlaybackStatus::Playing,
        );

        // Empty user_id cannot produce a persisted session
        assert_eq!(
            build_persisted_web_session("", &st, 30.0, 190.0, false, false, 123),
            None
        );
        assert_eq!(
            build_persisted_web_session("   ", &st, 30.0, 190.0, false, false, 123),
            None
        );

        let user_a_session =
            build_persisted_web_session("user-a", &st, 30.0, 190.0, false, false, 123).unwrap();
        let prefs = PersistedWebPrefs::from_state(&st);

        // Matching user hydrates cleanly
        assert!(persisted_session_matches_user(
            &user_a_session,
            Some("user-a")
        ));
        let (ok_state, ok_pos, _, ok_pending) = hydrate_initial_player_state(
            Some(prefs.clone()),
            Some(user_a_session.clone()),
            Some("user-a"),
        );
        assert_eq!(ok_state.queue.len(), 1);
        assert_eq!(ok_pos, 30.0);
        assert!(ok_pending.is_some());

        // Different user in the same tab is rejected (prefs still apply, queue/restore discarded)
        assert!(!persisted_session_matches_user(
            &user_a_session,
            Some("user-b")
        ));
        let (rejected_state, rej_pos, rej_dur, rej_pending) = hydrate_initial_player_state(
            Some(prefs.clone()),
            Some(user_a_session.clone()),
            Some("user-b"),
        );
        assert_eq!(rejected_state.volume, 0.55);
        assert!(rejected_state.queue.is_empty());
        assert!(rejected_state.current_track.is_none());
        assert_eq!(rejected_state.status, PlaybackStatus::Idle);
        assert_eq!(rej_pos, 0.0);
        assert_eq!(rej_dur, 0.0);
        assert!(rej_pending.is_none());

        // Missing/empty current user or legacy session with empty user_id is rejected
        assert!(!persisted_session_matches_user(&user_a_session, None));
        assert!(!persisted_session_matches_user(&user_a_session, Some("")));
        let mut legacy_session = user_a_session;
        legacy_session.user_id.clear();
        assert!(!persisted_session_matches_user(
            &legacy_session,
            Some("user-a")
        ));
        let (legacy_state, _, _, legacy_pending) =
            hydrate_initial_player_state(Some(prefs), Some(legacy_session), Some("user-a"));
        assert!(legacy_state.queue.is_empty());
        assert!(legacy_pending.is_none());
    }

    #[test]
    fn remote_connect_active_prevents_persisting_was_playing_and_empty_queue_clears() {
        let local_dev = ConnectDevice {
            device_id: "web-1".into(),
            name: "Web Studio".into(),
            platform: shared::client::DevicePlatform::Web,
            is_active: false,
            last_seen_unix: 100,
            snapshot: None,
        };
        let remote_dev = ConnectDevice {
            device_id: "android-1".into(),
            name: "Phone".into(),
            platform: shared::client::DevicePlatform::Android,
            is_active: true,
            last_seen_unix: 100,
            snapshot: None,
        };

        assert!(is_remote_connect_device_active(
            &[local_dev.clone(), remote_dev.clone()],
            "web-1"
        ));
        assert!(!is_remote_connect_device_active(&[local_dev], "web-1"));
        assert!(!is_remote_connect_device_active(
            &[remote_dev],
            "android-1"
        ));

        // Empty queue returns None (clears sessionStorage)
        let empty = PlayerState::default();
        assert_eq!(
            build_persisted_web_session("user-a", &empty, 0.0, 0.0, false, false, 123),
            None
        );

        // Active remote Connect device forces was_playing = false
        let mut playing_state = PlayerState::default();
        playing_state.hydrate_restored_session(
            vec![PlayerTrack {
                id: "s1".into(),
                title: "Song".into(),
                artist: "Artist".into(),
                duration_secs: Some(180),
                ..Default::default()
            }],
            0,
            PlaybackStatus::Playing,
        );
        let remote_session =
            build_persisted_web_session("user-a", &playing_state, 42.0, 180.0, true, true, 123)
                .unwrap();
        assert!(!remote_session.was_playing);
        assert_eq!(remote_session.position_secs, 42.0);

        // Hydrating a paused session keeps status Paused and pending.autoplay = false
        let (hydrated, pos, _, pending) =
            hydrate_initial_player_state(None, Some(remote_session), Some("user-a"));
        assert_eq!(hydrated.status, PlaybackStatus::Paused);
        assert_eq!(pos, 42.0);
        assert_eq!(
            pending,
            Some(PendingRestore {
                track_id: "s1".into(),
                position_secs: 42.0,
                autoplay: false,
            })
        );
    }

    #[test]
    fn needs_attention_counts_skipped_failed_and_manual_choice() {
        use shared::download::{DownloadState, SkipKind};
        let mut downloads = HashMap::new();
        // 2 skipped rows sharing 1 album batch count as 1 album needing attention
        let mut a1 = DownloadProgress::queued("1".into(), "p".into(), "A/01.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped)
            .with_batch("batch-a".into(), "Album A".into());
        a1.retryable = true;
        let mut a2 = DownloadProgress::queued("2".into(), "p".into(), "A/02.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped)
            .with_batch("batch-a".into(), "Album A".into());
        a2.retryable = true;
        // Already-in-library skip does NOT need attention
        let mut already =
            DownloadProgress::queued("2b".into(), "p".into(), "Lib/01.flac".into(), 1)
                .with_state(DownloadState::ImportSkipped);
        already.skip = Some(SkipKind::AlreadyInLibrary);
        // 1 standalone failed track counts as 1
        let f1 = DownloadProgress::queued("3".into(), "p".into(), "Solo/01.flac".into(), 1)
            .with_state(DownloadState::Failed("offline".into()));
        // 1 active + 1 imported do not need attention
        let ok = DownloadProgress::queued("4".into(), "p".into(), "Done/01.flac".into(), 1)
            .with_state(DownloadState::Imported);
        for d in [a1, a2, already, f1, ok] {
            downloads.insert(d.item.clone(), d);
        }
        assert_eq!(ui::downloads_needs_attention_count(&downloads), 2);

        let mut acquires = HashMap::new();
        acquires.insert(
            "acq-manual".into(),
            AcquireTrackState {
                request_id: "r1".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 1".into(),
                badge: AcquireStageBadge::NeedsManualChoice { message: None },
                manual_choice: None,
            },
        );
        acquires.insert(
            "acq-failed".into(),
            AcquireTrackState {
                request_id: "r2".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 2".into(),
                badge: AcquireStageBadge::Failed {
                    message: Some("No sources".into()),
                },
                manual_choice: None,
            },
        );
        acquires.insert(
            "acq-importing".into(),
            AcquireTrackState {
                request_id: "r3".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 3".into(),
                badge: AcquireStageBadge::Importing,
                manual_choice: None,
            },
        );
        assert_eq!(count_acquire_needs_attention(acquires.values()), 2);
        assert_eq!(count_total_needs_attention(&downloads, &acquires), 4);
    }

    #[test]
    fn take_pending_restore_releases_borrow_before_if_let_body() {
        let cell = std::cell::RefCell::new(Some(PendingRestore {
            track_id: "track-paused-1".into(),
            position_secs: 42.5,
            autoplay: false,
        }));

        let mut restored_id = None;
        if let Some(restore) = take_pending_restore(&cell) {
            // Downstream `persist_from_engine` calls `pending_restore.borrow()` while
            // handling a paused restore; this must never panic with `BorrowError`.
            assert!(cell.borrow().is_none());
            restored_id = Some(restore.track_id);
        }

        assert_eq!(restored_id.as_deref(), Some("track-paused-1"));
        assert!(take_pending_restore(&cell).is_none());
    }

    #[test]
    fn seasonal_discovery_tracks_have_no_per_track_countdown_while_rolling_profiles_keep_it() {
        let now_iso = chrono::Utc::now().to_rfc3339();
        let mut lifetimes = HashMap::new();
        lifetimes.insert("Conservative".to_string(), 21);
        lifetimes.insert("Balanced".to_string(), 14);
        lifetimes.insert("Adventurous".to_string(), 10);

        let make_dt = |id: &str, profile: &str, pack_slug: Option<&str>| DiscoveryTrack {
            id: id.to_string(),
            song_id: Some(format!("song-{id}")),
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            path: "/music/Discovery/track.flac".to_string(),
            folder_id: "folder-1".to_string(),
            profile: profile.to_string(),
            rating: None,
            status: shared::navidrome::DiscoveryStatus::Pending,
            created_at: now_iso.clone(),
            exclude_from_core_taste: pack_slug.is_some(),
            reason: None,
            culture_bucket: None,
            pack_slug: pack_slug.map(str::to_string),
        };

        let seasonal_by_slug = make_dt("s1", "Seasonal:winter_holiday", Some("winter_holiday"));
        let seasonal_by_slug_only = make_dt("s2", "CustomPack", Some("summer"));
        let seasonal_by_profile_only = make_dt("s3", "Seasonal:halloween", None);
        let rolling_balanced = make_dt("r1", "Balanced", None);
        let rolling_conservative = make_dt("r2", "Conservative", Some("  "));
        let rolling_default = make_dt("r3", "UnknownRolling", None);

        assert!(is_seasonal_discovery_track(&seasonal_by_slug));
        assert!(is_seasonal_discovery_track(&seasonal_by_slug_only));
        assert!(is_seasonal_discovery_track(&seasonal_by_profile_only));
        assert!(!is_seasonal_discovery_track(&rolling_balanced));
        assert!(!is_seasonal_discovery_track(&rolling_conservative));

        assert_eq!(discovery_track_days_remaining(&seasonal_by_slug, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&seasonal_by_slug_only, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&seasonal_by_profile_only, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&rolling_balanced, &lifetimes), Some(14));
        assert_eq!(discovery_track_days_remaining(&rolling_conservative, &lifetimes), Some(21));
        assert_eq!(discovery_track_days_remaining(&rolling_default, &lifetimes), Some(14));
    }

    #[test]
    fn player_track_pending_drop_predicate_hides_and_restores_by_song_or_discovery_id() {
        let mut queue = PendingDropQueue::new();
        let track = PlayerTrack {
            id: "song-99".into(),
            title: "Winter Song".into(),
            artist: "Festive Act".into(),
            is_discovery: true,
            discovery_track_id: Some("dt-99".into()),
            ..Default::default()
        };
        let disc_only = PlayerTrack {
            id: String::new(),
            discovery_track_id: Some("dt-99".into()),
            ..track.clone()
        };
        let unrelated = PlayerTrack {
            id: "song-100".into(),
            discovery_track_id: Some("dt-100".into()),
            ..track.clone()
        };

        assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
        queue.stage_drop(
            track.id.clone(),
            track.discovery_track_id.clone(),
            track.title.clone(),
            track.artist.clone(),
        );
        assert!(is_player_track_hidden_by_pending_drop(&queue, &track));
        assert!(is_player_track_hidden_by_pending_drop(&queue, &disc_only));
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &unrelated));

        assert!(queue.undo_active().is_some());
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &disc_only));
    }

    #[test]
    fn persisted_web_session_deserializes_without_updated_at_and_falls_back_to_saved_at_ms() {
        let legacy_json = r#"{
            "user_id": "alice",
            "queue": [],
            "queue_index": null,
            "position_secs": 12.5,
            "was_playing": false,
            "saved_at_ms": 1700000123456
        }"#;
        let decoded: PersistedWebSession = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(decoded.updated_at, 0);
        assert_eq!(decoded.effective_updated_at(), 1_700_000_123_456);

        let modern = PersistedWebSession {
            updated_at: 1_700_000_999_999,
            ..decoded
        };
        assert_eq!(modern.effective_updated_at(), 1_700_000_999_999);
    }

    #[test]
    fn playback_queue_track_conversions_roundtrip_core_fields() {
        let pt = PlayerTrack {
            id: "s-1".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            album: Some("Hurry Up, We're Dreaming".into()),
            cover_art_id: Some("al-42".into()),
            duration_secs: Some(243),
            rating: 4,
            starred: true,
            ..Default::default()
        };
        let qt = player_track_to_queue_track(&pt);
        assert_eq!(qt.id, "s-1");
        assert_eq!(qt.album, "Hurry Up, We're Dreaming");
        assert_eq!(qt.cover_art.as_deref(), Some("al-42"));
        assert_eq!(qt.duration, 243);
        assert_eq!(qt.rating, Some(4));
        assert!(qt.starred);

        let back = playback_queue_track_to_player_track(qt);
        assert_eq!(back.id, "s-1");
        assert_eq!(back.title, "Midnight City");
        assert_eq!(back.artist, "M83");
        assert_eq!(back.album.as_deref(), Some("Hurry Up, We're Dreaming"));
        assert_eq!(back.cover_art_id.as_deref(), Some("al-42"));
        assert_eq!(
            back.cover_art_url.as_deref(),
            Some("/api/cover-art/al-42?size=256")
        );
        assert_eq!(back.duration_secs, Some(243));
        assert_eq!(back.rating, 4);
        assert!(back.starred);
    }

    #[test]
    fn should_hydrate_server_session_respects_non_empty_and_recency() {
        let track = PlaybackQueueTrack {
            id: "s-1".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            album_id: None,
            cover_art: None,
            duration: 180,
            genre: None,
            rating: None,
            starred: false,
        };
        let empty_srv = PlaybackSessionPayload {
            queue: Vec::new(),
            current_index: 0,
            position_ms: 0,
            is_playing: false,
            source_label: None,
            device_name: None,
            updated_at: 9_999,
        };
        assert!(!should_hydrate_server_session(None, 0, true));
        assert!(!should_hydrate_server_session(Some(&empty_srv), 0, true));

        let srv = PlaybackSessionPayload {
            queue: vec![track],
            current_index: 0,
            position_ms: 45_000,
            is_playing: true,
            source_label: None,
            device_name: Some("Desktop".into()),
            updated_at: 2_000,
        };
        assert!(should_hydrate_server_session(Some(&srv), 5_000, true));
        assert!(should_hydrate_server_session(Some(&srv), 1_000, false));
        assert!(!should_hydrate_server_session(Some(&srv), 2_000, false));
        assert!(!should_hydrate_server_session(Some(&srv), 3_000, false));
    }

    #[test]
    fn is_quick_skip_checks_time_and_duration_bounds() {
        assert!(!is_quick_skip(0.5, 180.0));
        assert!(is_quick_skip(1.0, 30.0));
        assert!(is_quick_skip(19.9, 180.0));
        assert!(!is_quick_skip(20.0, 180.0));
        assert!(!is_quick_skip(5.0, 29.9));
        assert!(!is_quick_skip(f64::NAN, 180.0));
    }

    #[test]
    fn apply_playback_feedback_refinement_preserves_history_and_current_and_dedupes() {
        let mk = |id: &str| PlayerTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            duration_secs: Some(200),
            ..Default::default()
        };
        let mut st = PlayerState::default();
        st.shuffle = true;
        st.hydrate_restored_session(
            vec![mk("t0"), mk("t1"), mk("t2"), mk("t3"), mk("t4")],
            1,
            PlaybackStatus::Playing,
        );

        // Even if remove_song_ids mentions t0 (played) or t1 (current), neither may be removed.
        // Only t2 and t4 (after current_index = 1) should be pruned; duplicates t1/t3 skipped.
        let changed = apply_playback_feedback_refinement(
            &mut st,
            &["t0".into(), "t1".into(), "t2".into(), "t4".into()],
            vec![mk("t1"), mk("t3"), mk("t5"), mk("t5"), mk("t6")],
        );
        assert!(changed);
        let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t0", "t1", "t3", "t5", "t6"]);
        assert_eq!(st.queue_index, Some(1));
        assert_eq!(st.current_track.as_ref().map(|t| t.id.as_str()), Some("t1"));
    }

    #[test]
    fn build_continue_queue_request_respects_preconditions_and_slices_recent_ids() {
        let mk = |id: &str| PlayerTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            duration_secs: Some(180),
            ..Default::default()
        };
        let mut st = PlayerState::default();
        let tracks: Vec<PlayerTrack> = (0..13).map(|i| mk(&format!("s{i}"))).collect();
        st.hydrate_restored_session(tracks, 10, PlaybackStatus::Playing);

        // Remaining = 2 -> should not trigger when allow_any_remaining is false
        assert!(build_continue_queue_request(&st, true, false).is_none());

        // Advance to penultimate track (index 11, remaining = 1)
        st.queue_index = Some(11);
        assert!(build_continue_queue_request(&st, false, false).is_none());

        st.repeat = RepeatMode::One;
        assert!(build_continue_queue_request(&st, true, false).is_none());
        st.repeat = RepeatMode::All;
        assert!(build_continue_queue_request(&st, true, false).is_none());
        st.repeat = RepeatMode::Off;

        st.offline_only = true;
        assert!(build_continue_queue_request(&st, true, false).is_none());
        st.offline_only = false;

        let (tail_key, req) = build_continue_queue_request(&st, true, false).unwrap();
        assert_eq!(tail_key, "13:s12");
        assert_eq!(req.limit, Some(12));
        // Last up to 10 track IDs up to and including index 11: s2..=s11
        assert_eq!(
            req.recent_song_ids,
            vec!["s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11"]
        );
        // All 13 IDs in queue excluded
        assert_eq!(req.exclude_song_ids.as_ref().map(|v| v.len()), Some(13));
    }

    #[test]
    fn append_auto_continue_tracks_deduplicates_and_preserves_order() {
        let mk = |id: &str| PlayerTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            duration_secs: Some(180),
            ..Default::default()
        };
        let mut st = PlayerState::default();
        st.hydrate_restored_session(vec![mk("s1"), mk("s2")], 1, PlaybackStatus::Paused);

        let appended = append_auto_continue_tracks(
            &mut st,
            vec![mk("s2"), mk("s3"), mk(""), mk("s4"), mk("s3")],
        );
        assert_eq!(appended, 2);
        let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["s1", "s2", "s3", "s4"]);
        assert_eq!(st.queue_index, Some(1));
    }

    #[test]
    fn embed_player_payload_serializes_active_and_inactive_states() {
        let empty = PlayerState::default();
        let inactive = build_embed_player_state_payload(
            &empty,
            12.0,
            180.0,
            Some("https://music.example.test"),
            None,
        );
        let inactive_json: serde_json::Value =
            serde_json::to_value(&inactive).expect("serialize inactive payload");
        assert_eq!(
            inactive_json,
            serde_json::json!({
                "type": "soulbeet-embed-player-state",
                "active": false,
                "playing": false,
                "track_id": "",
                "starred": false,
            })
        );

        let track = PlayerTrack {
            id: "song-42".into(),
            title: "Midnight Signal".into(),
            artist: "Test Artist".into(),
            album: Some("Night Drive".into()),
            cover_art_id: Some("al-9".into()),
            duration_secs: Some(215),
            starred: true,
            ..Default::default()
        };
        let mut active_state = PlayerState::default();
        active_state.hydrate_restored_session(vec![track], 0, PlaybackStatus::Playing);

        let active = build_embed_player_state_payload(
            &active_state,
            42.5,
            215.0,
            Some("https://music.example.test/"),
            None,
        );
        let active_json: serde_json::Value =
            serde_json::to_value(&active).expect("serialize active payload");
        assert_eq!(
            active_json,
            serde_json::json!({
                "type": "soulbeet-embed-player-state",
                "active": true,
                "playing": true,
                "track_id": "song-42",
                "starred": true,
                "title": "Midnight Signal",
                "artist": "Test Artist",
                "album": "Night Drive",
                "cover_url": "https://music.example.test/api/cover-art/al-9?size=256",
                "position_secs": 42.5,
                "duration_secs": 215.0,
            })
        );

        let overridden = build_embed_player_state_payload(
            &active_state,
            42.5,
            215.0,
            Some("https://music.example.test/"),
            Some(false),
        );
        assert!(!overridden.starred);

        assert_eq!(parse_embed_player_cmd("toggle"), Some(EmbedPlayerCmd::Toggle));
        assert_eq!(parse_embed_player_cmd("play"), Some(EmbedPlayerCmd::Play));
        assert_eq!(parse_embed_player_cmd("pause"), Some(EmbedPlayerCmd::Pause));
        assert_eq!(parse_embed_player_cmd("next"), Some(EmbedPlayerCmd::Next));
        assert_eq!(parse_embed_player_cmd("prev"), Some(EmbedPlayerCmd::Prev));
        assert_eq!(parse_embed_player_cmd("cast"), Some(EmbedPlayerCmd::Cast));
        assert_eq!(
            parse_embed_player_cmd("play-track"),
            Some(EmbedPlayerCmd::PlayTrack)
        );
        assert_eq!(parse_embed_player_cmd("seek"), Some(EmbedPlayerCmd::Seek));
        assert_eq!(
            parse_embed_player_cmd("favorite"),
            Some(EmbedPlayerCmd::Favorite)
        );
        assert_eq!(
            parse_embed_player_cmd("toggle-favorite"),
            Some(EmbedPlayerCmd::Favorite)
        );
        assert_eq!(parse_embed_player_cmd("unknown"), None);

        assert_eq!(
            resolve_embed_seek_secs(Some(42.5), Some(0.1), 200.0),
            Some(42.5)
        );
        assert_eq!(resolve_embed_seek_secs(Some(-5.0), None, 200.0), Some(0.0));
        assert_eq!(resolve_embed_seek_secs(None, Some(0.5), 200.0), Some(100.0));
        assert_eq!(resolve_embed_seek_secs(None, Some(1.5), 200.0), Some(200.0));
        assert_eq!(resolve_embed_seek_secs(None, Some(0.5), 0.0), None);
        assert_eq!(resolve_embed_seek_secs(None, None, 200.0), None);

        let unstarred_track = PlayerTrack {
            id: "song-99".into(),
            ..Default::default()
        };
        let starred_list = vec![unstarred_track.clone()];
        let empty_overrides = HashMap::new();
        assert!(effective_track_starred(
            &unstarred_track,
            &empty_overrides,
            &starred_list
        ));
        let mut unstar_overrides = HashMap::new();
        unstar_overrides.insert(
            "song-99".to_string(),
            TrackCurationOverride {
                starred: Some(false),
                ..Default::default()
            },
        );
        assert!(!effective_track_starred(
            &unstarred_track,
            &unstar_overrides,
            &starred_list
        ));

        assert_eq!(
            format_document_title(active_state.current_track.as_ref(), true),
            "Midnight Signal — Test Artist · Soulbeet"
        );
        assert_eq!(
            format_document_title(active_state.current_track.as_ref(), false),
            "Soulbeet"
        );
        assert_eq!(format_document_title(None, true), "Soulbeet");
    }
}
