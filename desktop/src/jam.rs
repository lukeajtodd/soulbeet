//! Desktop Soulbeet Jams client: HTTP lifecycle helpers, WebSocket supervisor
//! (`WS /api/ws/jam/{room_id}`), RTT clock-offset estimation, and Host / Party / Listen Together
//! `libmpv` synchronization.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::Utc;
use client_core::models::{AudioQualityProfile, LocalTrack, PlaybackSource, SoulbeetAuth};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use shared::jam::{
    JamClientMessage, JamPlaybackState, JamQueueItem, JamQueueItemInput, JamRole,
    JamRoomSnapshot, JamServerEvent, JamSummary,
};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use ui::{percent_encode_param, PlaybackStatus, PlayerContext, PlayerTrack};

use crate::audio_mpv::{MpvCommand, MpvPlaybackSource};
use crate::desktop_state::{
    desktop_cover_art_url, load_cached_track_ids, load_pending_discovery_map,
    local_track_to_player_track, DesktopConfig, DesktopStudio,
};

const JAM_DIAL_TIMEOUT: Duration = Duration::from_secs(10);
const JAM_PING_INTERVAL: Duration = Duration::from_secs(10);
const JAM_WS_WRITE_TIMEOUT: Duration = Duration::from_secs(15);
const JAM_READ_TIMEOUT: Duration = Duration::from_secs(60);
const JAM_DRIFT_TOLERANCE_MS: i64 = 750;
const JAM_HOST_REMOTE_SYNC_TOLERANCE_MS: i64 = 1200;

type JamWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug)]
pub enum JamDialError {
    Fatal { status: u16, message: String },
    Transient(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JamEventOutcome {
    Pong { client_ts_ms: i64, server_ts_ms: i64 },
    RoomUpdated,
    QueueUpdated,
    PlaybackUpdated,
    RoomClosed(String),
    Error(String),
}

/// Builds the authenticated stream proxy URL for any track in an active Jam room.
pub fn jam_stream_url(base: &str, room_id: &str, song_id: &str) -> String {
    format!(
        "{}/api/jam/{}/stream/{}",
        base.trim_end_matches('/'),
        percent_encode_param(room_id),
        percent_encode_param(song_id),
    )
}

/// Converts an HTTP(S) Soulbeet base URL to `ws(s)://.../api/ws/jam/{room_id}`.
pub fn jam_ws_url(base: &str, room_id: &str) -> Result<String, String> {
    let trimmed = base.trim().trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("wss://") || trimmed.starts_with("ws://") {
        trimmed.to_string()
    } else {
        return Err(format!("Unsupported Soulbeet base URL scheme: {base}"));
    };
    Ok(format!(
        "{ws_base}/api/ws/jam/{}",
        percent_encode_param(room_id)
    ))
}

fn attach_auth(
    mut req: reqwest::RequestBuilder,
    auth: Option<&SoulbeetAuth>,
) -> reqwest::RequestBuilder {
    if let Some(a) = auth {
        let (k, v) = a.header_name_and_value();
        req = req.header(k, v);
    }
    req
}

async fn extract_http_error(resp: reqwest::Response) -> String {
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return format!("HTTP {status}");
    }
    #[derive(Deserialize)]
    struct ServerMsg {
        message: Option<String>,
        error: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_str::<ServerMsg>(trimmed) {
        if let Some(msg) = parsed.message.or(parsed.error) {
            if !msg.trim().is_empty() {
                return msg;
            }
        }
    }
    format!("HTTP {status}: {trimmed}")
}

/// `GET {base}/api/jam/active` — lists active public household Jam rooms.
pub async fn list_active_jams(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<Vec<JamSummary>, String> {
    let url = format!("{}/api/jam/active", base.trim_end_matches('/'));
    let resp = attach_auth(client.get(&url), auth)
        .send()
        .await
        .map_err(|e| format!("Could not load active Jams: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<Vec<JamSummary>>()
        .await
        .map_err(|e| format!("Invalid active Jams response: {e}"))
}

/// `POST {base}/api/jam` — creates a new Jam room with the caller as Host.
pub async fn create_jam(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    is_public: bool,
    guests_can_control: bool,
) -> Result<JamRoomSnapshot, String> {
    let url = format!("{}/api/jam", base.trim_end_matches('/'));
    let resp = attach_auth(
        client.post(&url).json(&serde_json::json!({
            "is_public": is_public,
            "guests_can_control": guests_can_control,
        })),
        auth,
    )
    .send()
    .await
    .map_err(|e| format!("Could not create Jam: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<JamRoomSnapshot>()
        .await
        .map_err(|e| format!("Invalid create Jam response: {e}"))
}

/// `POST {base}/api/jam/{code}/join` — joins a Jam room by 6-char code or `room_id`.
pub async fn join_jam(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    code: &str,
) -> Result<JamRoomSnapshot, String> {
    let clean = code.trim();
    if clean.is_empty() {
        return Err("Enter a Jam code or room ID.".to_string());
    }
    let url = format!(
        "{}/api/jam/{}/join",
        base.trim_end_matches('/'),
        percent_encode_param(clean)
    );
    let resp = attach_auth(client.post(&url).json(&serde_json::json!({})), auth)
        .send()
        .await
        .map_err(|e| format!("Could not join Jam: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<JamRoomSnapshot>()
        .await
        .map_err(|e| format!("Invalid join Jam response: {e}"))
}

/// `POST {base}/api/jam/{room_id}/leave` — leaves an active Jam room.
pub async fn leave_jam(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    room_id: &str,
) -> Result<(), String> {
    let url = format!(
        "{}/api/jam/{}/leave",
        base.trim_end_matches('/'),
        percent_encode_param(room_id)
    );
    let resp = attach_auth(client.post(&url).json(&serde_json::json!({})), auth)
        .send()
        .await
        .map_err(|e| format!("Could not leave Jam: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    Ok(())
}

/// `POST {base}/api/jam/{room_id}/end` — ends an active Jam room (host only).
pub async fn end_jam(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    room_id: &str,
) -> Result<(), String> {
    let url = format!(
        "{}/api/jam/{}/end",
        base.trim_end_matches('/'),
        percent_encode_param(room_id)
    );
    let resp = attach_auth(client.post(&url).json(&serde_json::json!({})), auth)
        .send()
        .await
        .map_err(|e| format!("Could not end Jam: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    Ok(())
}

/// Computes `(rtt_ms, sample_offset_ms)` from a `Ping` / `Pong` exchange where
/// `server_time ≈ local_time + offset_ms`.
pub fn compute_clock_offset_sample(
    client_ts_ms: i64,
    server_ts_ms: i64,
    recv_ts_ms: i64,
) -> (i64, i64) {
    let rtt_ms = (recv_ts_ms - client_ts_ms).max(0);
    let midpoint_client_ms = client_ts_ms.saturating_add(rtt_ms / 2);
    let sample_offset_ms = server_ts_ms.saturating_sub(midpoint_client_ms);
    (rtt_ms, sample_offset_ms)
}

/// Smooths `server_offset_ms`, preferring lower-RTT samples to reject network spikes.
pub fn smooth_clock_offset(
    prev_offset: i64,
    best_rtt: &mut i64,
    rtt_ms: i64,
    sample_offset_ms: i64,
) -> i64 {
    if *best_rtt == i64::MAX || rtt_ms <= best_rtt.saturating_add(20) {
        *best_rtt = (*best_rtt).min(rtt_ms);
        if prev_offset == 0 {
            sample_offset_ms
        } else {
            (prev_offset + sample_offset_ms) / 2
        }
    } else if rtt_ms <= best_rtt.saturating_mul(3) {
        prev_offset + (sample_offset_ms - prev_offset) / 4
    } else {
        prev_offset
    }
}

/// Computes authoritative Jam playback target position in milliseconds:
/// `position_ms + (now_ms + server_offset_ms - server_time_ms)` when `is_playing`.
pub fn compute_jam_target_pos_ms(
    playback: &JamPlaybackState,
    now_ms: i64,
    server_offset_ms: i64,
    duration_secs: Option<u32>,
) -> u64 {
    let raw = if playback.is_playing {
        let estimated_server_now = now_ms.saturating_add(server_offset_ms);
        let elapsed_ms = estimated_server_now
            .saturating_sub(playback.server_time_ms)
            .max(0) as u64;
        playback.position_ms.saturating_add(elapsed_ms)
    } else {
        playback.position_ms
    };
    match duration_secs.filter(|&d| d > 0) {
        Some(secs) => raw.min(u64::from(secs) * 1000),
        None => raw,
    }
}

/// Returns true only when `|actual - target| > 750ms` to avoid micro-seeking stutter.
pub fn should_soft_seek(actual_pos_ms: u64, target_pos_ms: u64) -> bool {
    let diff = (actual_pos_ms as i64).saturating_sub(target_pos_ms as i64);
    diff.abs() > JAM_DRIFT_TOLERANCE_MS
}

/// Converts a [`JamQueueItem`] into a [`PlayerTrack`] for UI display and playback.
pub fn jam_item_to_player_track(
    item: &JamQueueItem,
    base: Option<&str>,
    room_id: Option<&str>,
) -> PlayerTrack {
    let cover_art_url = item.cover_art_url.as_ref().and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            Some(trimmed.to_string())
        } else if let Some(b) = base.map(str::trim).filter(|b| !b.is_empty()) {
            let path = trimmed.trim_start_matches('/');
            Some(format!("{}/{path}", b.trim_end_matches('/')))
        } else {
            desktop_cover_art_url(Some(&item.song_id))
        }
    });

    PlayerTrack {
        id: item.song_id.clone(),
        title: item.title.clone(),
        artist: item.artist.clone(),
        album: (!item.album.trim().is_empty()).then(|| item.album.clone()),
        cover_art_url: cover_art_url.or_else(|| desktop_cover_art_url(Some(&item.song_id))),
        cover_art_id: Some(item.song_id.clone()),
        duration_secs: item.duration_secs,
        reason_label: room_id.map(|_| format!("Added by {}", item.added_by_username)),
        ..Default::default()
    }
}

/// Converts a [`PlayerTrack`] into a [`JamQueueItemInput`].
pub fn player_track_to_jam_input(track: &PlayerTrack) -> JamQueueItemInput {
    JamQueueItemInput {
        song_id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone().unwrap_or_default(),
        duration_secs: track.duration_secs,
        cover_art_url: track
            .cover_art_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .map(|id| format!("/api/cover-art/{}", percent_encode_param(id))),
    }
}

/// Applies a [`JamServerEvent`] to an in-memory `Option<JamRoomSnapshot>`.
pub fn apply_jam_server_event(
    room_slot: &mut Option<JamRoomSnapshot>,
    event: JamServerEvent,
) -> JamEventOutcome {
    match event {
        JamServerEvent::Pong {
            client_ts_ms,
            server_ts_ms,
        } => JamEventOutcome::Pong {
            client_ts_ms,
            server_ts_ms,
        },
        JamServerEvent::RoomSnapshot(snapshot) => {
            *room_slot = Some(snapshot);
            JamEventOutcome::RoomUpdated
        }
        JamServerEvent::MemberJoined(member) => {
            if let Some(room) = room_slot.as_mut() {
                if let Some(existing) = room
                    .members
                    .iter_mut()
                    .find(|m| m.user_id == member.user_id)
                {
                    *existing = member;
                } else {
                    room.members.push(member);
                }
            }
            JamEventOutcome::RoomUpdated
        }
        JamServerEvent::MemberLeft { user_id } => {
            if let Some(room) = room_slot.as_mut() {
                room.members.retain(|m| m.user_id != user_id);
            }
            JamEventOutcome::RoomUpdated
        }
        JamServerEvent::QueueUpdated { queue } => {
            if let Some(room) = room_slot.as_mut() {
                room.queue = queue;
            }
            JamEventOutcome::QueueUpdated
        }
        JamServerEvent::PlaybackUpdated(playback) => {
            if let Some(room) = room_slot.as_mut() {
                room.playback = playback;
            }
            JamEventOutcome::PlaybackUpdated
        }
        JamServerEvent::RoomClosed { reason } => {
            *room_slot = None;
            JamEventOutcome::RoomClosed(reason)
        }
        JamServerEvent::Error { message } => JamEventOutcome::Error(message),
    }
}

/// Returns true when the current user is the Host of `room`.
pub fn is_user_jam_host(
    room: &JamRoomSnapshot,
    user_id: Option<&str>,
    username: Option<&str>,
) -> bool {
    if let Some(uid) = user_id.map(str::trim).filter(|s| !s.is_empty()) {
        return room.host_user_id == uid;
    }
    if let Some(uname) = username.map(str::trim).filter(|s| !s.is_empty()) {
        return room
            .members
            .iter()
            .any(|m| m.role == JamRole::Host && m.username.eq_ignore_ascii_case(uname));
    }
    false
}

async fn dial_jam_ws(
    ws_url: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<JamWsStream, JamDialError> {
    let mut request = ws_url
        .into_client_request()
        .map_err(|e| JamDialError::Transient(e.to_string()))?;

    if let Some(a) = auth {
        let (name, val) = a.header_name_and_value();
        let header_name = HeaderName::from_static(name);
        let header_val = HeaderValue::from_str(&val)
            .map_err(|e| JamDialError::Transient(format!("Invalid auth header: {e}")))?;
        request.headers_mut().insert(header_name, header_val);
    }

    let (ws_stream, _) = tokio::time::timeout(
        JAM_DIAL_TIMEOUT,
        tokio_tungstenite::connect_async(request),
    )
    .await
    .map_err(|_| JamDialError::Transient("Jam WebSocket handshake timed out".to_string()))?
    .map_err(|e| match e {
        WsError::Http(resp) => {
            let status = resp.status().as_u16();
            let body = resp
                .into_body()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let message = if body.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {}", body.trim())
            };
            if matches!(status, 401 | 403 | 404) {
                JamDialError::Fatal { status, message }
            } else {
                JamDialError::Transient(message)
            }
        }
        other => JamDialError::Transient(other.to_string()),
    })?;

    Ok(ws_stream)
}

/// Builds a `Vec<PlayerTrack>` representing `room.queue`, enriching tracks from local SQLite when
/// available and preserving attribution labels.
pub async fn resolve_jam_player_queue(
    core_opt: Option<&SoulbeetCore>,
    base: Option<&str>,
    room: &JamRoomSnapshot,
) -> Vec<PlayerTrack> {
    let mut by_id: HashMap<String, LocalTrack> = HashMap::new();
    let mut cached = Default::default();
    let mut disc = Default::default();

    if let Some(core) = core_opt {
        let ids: Vec<String> = room.queue.iter().map(|q| q.song_id.clone()).collect();
        if let Ok(rows) = client_core::db::get_tracks_by_ids(core.pool(), &ids).await {
            by_id = rows.into_iter().map(|t| (t.id.clone(), t)).collect();
        }
        cached = load_cached_track_ids(core).await;
        disc = load_pending_discovery_map(core).await;
    }

    room.queue
        .iter()
        .map(|item| {
            if let Some(local) = by_id.get(&item.song_id) {
                let mut pt = local_track_to_player_track(local, &cached, &disc);
                if pt.reason_label.is_none() {
                    pt.reason_label = Some(format!("Added by {}", item.added_by_username));
                }
                pt
            } else {
                jam_item_to_player_track(item, base, Some(&room.room_id))
            }
        })
        .collect()
}

/// Resolves an `MpvPlaybackSource` for a Jam track: uses local cache / Navidrome when the track
/// exists in the caller's own library, or `{base}/api/jam/{room_id}/stream/{song_id}` for
/// cross-library tracks or guest Listen Together mode.
pub async fn resolve_jam_mpv_source(
    core_opt: Option<&SoulbeetCore>,
    cfg: &DesktopConfig,
    room_id: &str,
    item: &JamQueueItem,
    prefer_room_proxy: bool,
) -> Result<MpvPlaybackSource, String> {
    if !prefer_room_proxy {
        if let Some(core) = core_opt {
            if let Ok(Some(_)) = core.get_track(&item.song_id).await {
                if let Ok(source) = core
                    .resolve_playback_source(&item.song_id, &AudioQualityProfile::LosslessFlac)
                    .await
                {
                    return Ok(match source {
                        PlaybackSource::LocalFile { path, .. } => {
                            MpvPlaybackSource::LocalFile { path }
                        }
                        PlaybackSource::RemoteStream { url, .. } => {
                            MpvPlaybackSource::StreamUrl {
                                url,
                                headers: Vec::new(),
                            }
                        }
                    });
                }
            }
        }
    }

    let base = cfg
        .soulbeet_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Connect a Soulbeet server to stream Jam tracks.".to_string())?;
    let url = jam_stream_url(base, room_id, &item.song_id);
    let headers = cfg
        .soulbeet_auth()
        .map(|a| {
            let (k, v) = a.header_name_and_value();
            vec![(k.to_string(), v)]
        })
        .unwrap_or_default();
    Ok(MpvPlaybackSource::StreamUrl { url, headers })
}

/// Loads a specific Jam queue index into `mpv` and updates `PlayerContext`.
pub async fn load_jam_track_into_player(
    studio: DesktopStudio,
    mut player: PlayerContext,
    room: &JamRoomSnapshot,
    index: usize,
    start_paused: bool,
    start_position_secs: Option<f64>,
    prefer_room_proxy: bool,
) {
    let Some(item) = room.queue.get(index).cloned() else {
        studio.load_gen.peek().fetch_add(1, Ordering::SeqCst);
        studio.send_mpv(MpvCommand::Stop);
        return;
    };

    let my_load_gen = studio.load_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
    let load_gen_arc = studio.load_gen.peek().clone();
    let cfg = studio.config.peek().clone();
    let core_opt = studio.core.peek().clone();
    let queue = resolve_jam_player_queue(
        core_opt.as_deref(),
        cfg.soulbeet_base_url.as_deref(),
        room,
    )
    .await;

    if load_gen_arc.load(Ordering::SeqCst) != my_load_gen {
        return;
    }

    let current = queue.get(index).cloned();
    let dur = current
        .as_ref()
        .and_then(|t| t.duration_secs)
        .map(f64::from)
        .unwrap_or(0.0);
    let init_pos = start_position_secs.unwrap_or(0.0).max(0.0);

    {
        let mut st = player.state_signal();
        let mut w = st.write();
        w.queue = queue;
        w.queue_index = Some(index);
        w.current_track = current;
        w.status = if start_paused {
            PlaybackStatus::Paused
        } else {
            PlaybackStatus::Loading
        };
    }
    player.set_progress(init_pos, dur);
    studio.push_mini_snapshot(player);

    match resolve_jam_mpv_source(
        core_opt.as_deref(),
        &cfg,
        &room.room_id,
        &item,
        prefer_room_proxy,
    )
    .await
    {
        Ok(source) => {
            if load_gen_arc.load(Ordering::SeqCst) != my_load_gen {
                return;
            }
            if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
                *guard = Some((room.room_id.clone(), item.id.clone(), item.song_id.clone()));
            }
            studio.send_mpv(MpvCommand::LoadTrack {
                source,
                start_paused,
                start_position_secs,
            });
        }
        Err(err) => {
            tracing::warn!("Could not resolve Jam stream source: {err}");
            player.state_signal().write().status = PlaybackStatus::Error(err);
            studio.push_mini_snapshot(player);
        }
    }
}

/// Synchronizes a Guest in **Listen Together** mode (`listening_locally == true`) with the
/// authoritative `JamRoomSnapshot`, soft-seeking `mpv` only when `|actual - target| > 750ms`.
pub async fn sync_guest_listen_together(
    studio: DesktopStudio,
    mut player: PlayerContext,
    room: &JamRoomSnapshot,
) {
    let pb = &room.playback;
    let Some(item) = room.queue.get(pb.current_index).cloned() else {
        if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
            *guard = None;
        }
        studio.send_mpv(MpvCommand::Pause);
        if player.status().is_active() {
            player.state_signal().write().status = PlaybackStatus::Paused;
            studio.push_mini_snapshot(player);
        }
        return;
    };

    let offset_ms = studio.jam_clock_offset_ms.peek().load(Ordering::Relaxed);
    let now_ms = Utc::now().timestamp_millis();
    let target_pos_ms = compute_jam_target_pos_ms(pb, now_ms, offset_ms, item.duration_secs);
    let target_key = (room.room_id.clone(), item.id.clone(), item.song_id.clone());
    let already_loaded = studio
        .jam_loaded_key
        .peek()
        .lock()
        .ok()
        .is_some_and(|g| g.as_ref() == Some(&target_key));

    if !already_loaded {
        let start_pos = (target_pos_ms > 500).then_some(target_pos_ms as f64 / 1000.0);
        load_jam_track_into_player(studio, player, room, pb.current_index, !pb.is_playing, start_pos, true)
            .await;
        return;
    }

    // Same track already loaded: keep queue metadata fresh, sync play/pause, and soft-seek if drift > 750ms.
    let is_active = player.status().is_active();
    if pb.is_playing && !is_active {
        studio.send_mpv(MpvCommand::Play);
        player.state_signal().write().status = PlaybackStatus::Playing;
        studio.push_mini_snapshot(player);
    } else if !pb.is_playing && is_active {
        studio.send_mpv(MpvCommand::Pause);
        player.state_signal().write().status = PlaybackStatus::Paused;
        studio.push_mini_snapshot(player);
    }

    let actual_pos_ms = (*player.position_signal().peek() * 1000.0).max(0.0) as u64;
    if should_soft_seek(actual_pos_ms, target_pos_ms) {
        let target_secs = target_pos_ms as f64 / 1000.0;
        studio.send_mpv(MpvCommand::Seek(target_secs));
        let dur = *player.duration_signal().peek();
        player.set_progress(target_secs, dur);
        studio.push_mini_snapshot(player);
    }
}

/// Applies an authoritative `PlaybackUpdated` or `RoomSnapshot` on the **Host** only when the
/// incoming state meaningfully differs from the Host's current `mpv` playback (e.g. when a guest
/// with `guests_can_control` sent `PlaybackControl`), preventing HostStateSync echo loops.
async fn apply_remote_playback_on_host(
    mut studio: DesktopStudio,
    mut player: PlayerContext,
    room: &JamRoomSnapshot,
) {
    let pb = &room.playback;
    if room.queue.is_empty() {
        if *studio.jam_playback_active.peek() {
            studio.send_mpv(MpvCommand::Stop);
            player.state_signal().write().status = PlaybackStatus::Idle;
            studio.push_mini_snapshot(player);
        }
        return;
    }

    let Some(item) = room.queue.get(pb.current_index) else {
        return;
    };

    let offset_ms = studio.jam_clock_offset_ms.peek().load(Ordering::Relaxed);
    let target_pos_ms =
        compute_jam_target_pos_ms(pb, Utc::now().timestamp_millis(), offset_ms, item.duration_secs);
    let target_key = (room.room_id.clone(), item.id.clone(), item.song_id.clone());
    let loaded_same = studio
        .jam_loaded_key
        .peek()
        .lock()
        .ok()
        .is_some_and(|g| g.as_ref() == Some(&target_key));
    let jam_active = *studio.jam_playback_active.peek();
    let local_idx = player.queue_index();

    if !jam_active {
        if pb.is_playing {
            studio.jam_playback_active.set(true);
            let start_pos = (target_pos_ms > 500).then_some(target_pos_ms as f64 / 1000.0);
            load_jam_track_into_player(
                studio,
                player,
                room,
                pb.current_index,
                false,
                start_pos,
                false,
            )
            .await;
        }
        return;
    }

    if local_idx != Some(pb.current_index) || !loaded_same {
        let start_pos = (target_pos_ms > 500).then_some(target_pos_ms as f64 / 1000.0);
        load_jam_track_into_player(
            studio,
            player,
            room,
            pb.current_index,
            !pb.is_playing,
            start_pos,
            false,
        )
        .await;
        return;
    }

    let local_playing = player.status().is_active();
    if pb.is_playing != local_playing {
        if pb.is_playing {
            studio.send_mpv(MpvCommand::Play);
            player.state_signal().write().status = PlaybackStatus::Playing;
        } else {
            studio.send_mpv(MpvCommand::Pause);
            player.state_signal().write().status = PlaybackStatus::Paused;
        }
        studio.push_mini_snapshot(player);
    }

    let actual_pos_ms = (*player.position_signal().peek() * 1000.0).max(0.0) as i64;
    if (actual_pos_ms - target_pos_ms as i64).abs() > JAM_HOST_REMOTE_SYNC_TOLERANCE_MS {
        let target_secs = target_pos_ms as f64 / 1000.0;
        studio.send_mpv(MpvCommand::Seek(target_secs));
        let dur = *player.duration_signal().peek();
        player.set_progress(target_secs, dur);
        studio.push_mini_snapshot(player);
    }
}

/// Spawns the supervised WebSocket loop for `WS /api/ws/jam/{room_id}` with RTT Ping/Pong
/// clock-offset calibration, reconnect backoff, and reactive `DesktopStudio` updates.
pub fn start_jam_ws(mut studio: DesktopStudio, player: PlayerContext, room_id: String) {
    let my_gen = studio.jam_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
    let gen_arc = studio.jam_gen.peek().clone();
    let offset_arc = studio.jam_clock_offset_ms.peek().clone();
    offset_arc.store(0, Ordering::Relaxed);
    studio.jam_status_error.set(None);

    let cfg = studio.config.peek().clone();
    let Some(base) = cfg
        .soulbeet_base_url
        .clone()
        .filter(|u| !u.trim().is_empty())
    else {
        studio
            .jam_status_error
            .set(Some("Soulbeet server URL not configured.".to_string()));
        return;
    };
    let ws_url = match jam_ws_url(&base, &room_id) {
        Ok(u) => u,
        Err(err) => {
            studio.jam_status_error.set(Some(err));
            return;
        }
    };
    let auth = cfg.soulbeet_auth();

    spawn(async move {
        let mut backoff_secs = 1u64;
        let mut best_rtt = i64::MAX;

        loop {
            if gen_arc.load(Ordering::SeqCst) != my_gen
                || studio.config.peek().offline_only
                || studio.config.peek().soulbeet_base_url.is_none()
            {
                break;
            }

            let ws_stream = match dial_jam_ws(&ws_url, auth.as_ref()).await {
                Ok(s) => {
                    backoff_secs = 1;
                    studio.jam_status_error.set(None);
                    s
                }
                Err(JamDialError::Fatal { status, message }) => {
                    tracing::warn!("Jam WS rejected ({status}): {message}");
                    if gen_arc.load(Ordering::SeqCst) == my_gen {
                        studio.jam_room.set(None);
                        studio.jam_outbound_tx.set(None);
                        studio.jam_listening_locally.set(false);
                        studio.jam_playback_active.set(false);
                        studio.jam_status_error.set(Some(message.clone()));
                        studio
                            .status_toast
                            .set(Some(format!("Disconnected from Jam: {message}")));
                    }
                    break;
                }
                Err(JamDialError::Transient(err)) => {
                    tracing::debug!("Jam WS dial failed: {err}; retrying in {backoff_secs}s");
                    studio
                        .jam_status_error
                        .set(Some(format!("Reconnecting to Jam… ({err})")));
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(15);
                    continue;
                }
            };

            let (mut ws_sink, mut ws_source) = ws_stream.split();
            let (out_tx, mut out_rx) = mpsc::unbounded_channel::<JamClientMessage>();
            studio.jam_outbound_tx.set(Some(out_tx.clone()));

            // Trigger an immediate clock-offset Ping on connect.
            let _ = out_tx.send(JamClientMessage::Ping {
                client_ts_ms: Utc::now().timestamp_millis(),
            });
            if *studio.jam_listening_locally.peek() {
                let _ = out_tx.send(JamClientMessage::SetListeningLocally { enabled: true });
            }

            let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
            let mut writer_shutdown_rx = shutdown_rx.clone();
            let writer_shutdown_tx = shutdown_tx.clone();
            let writer_handle = tokio::spawn(async move {
                loop {
                    let msg = tokio::select! {
                        _ = writer_shutdown_rx.changed() => break,
                        next = out_rx.recv() => match next {
                            Some(m) => m,
                            None => break,
                        }
                    };
                    let Ok(json) = serde_json::to_string(&msg) else {
                        continue;
                    };
                    let res = tokio::select! {
                        _ = writer_shutdown_rx.changed() => break,
                        r = tokio::time::timeout(JAM_WS_WRITE_TIMEOUT, ws_sink.send(Message::Text(json.into()))) => r,
                    };
                    if !matches!(res, Ok(Ok(()))) {
                        break;
                    }
                }
                let _ = writer_shutdown_tx.send(true);
            });

            let mut ping_ticker = tokio::time::interval(JAM_PING_INTERVAL);
            ping_ticker.tick().await;

            let mut room_closed = false;

            loop {
                if gen_arc.load(Ordering::SeqCst) != my_gen
                    || studio.config.peek().offline_only
                    || studio.config.peek().soulbeet_base_url.is_none()
                {
                    break;
                }

                tokio::select! {
                    _ = shutdown_rx.changed() => break,
                    _ = ping_ticker.tick() => {
                        let _ = out_tx.send(JamClientMessage::Ping {
                            client_ts_ms: Utc::now().timestamp_millis(),
                        });
                    }
                    frame = tokio::time::timeout(JAM_READ_TIMEOUT, ws_source.next()) => {
                        let msg = match frame {
                            Ok(Some(Ok(m))) => m,
                            Ok(Some(Err(err))) => {
                                tracing::debug!("Jam WS read error: {err}");
                                break;
                            }
                            Ok(None) | Err(_) => break,
                        };

                        let event = match msg {
                            Message::Text(txt) => serde_json::from_str::<JamServerEvent>(&txt).ok(),
                            Message::Binary(bytes) => serde_json::from_slice::<JamServerEvent>(&bytes).ok(),
                            Message::Close(_) => break,
                            Message::Ping(_) | Message::Pong(_) => None,
                            _ => None,
                        };
                        let Some(ev) = event else {
                            continue;
                        };

                        let outcome = {
                            let mut room_guard = studio.jam_room.write();
                            apply_jam_server_event(&mut room_guard, ev)
                        };

                        match outcome {
                            JamEventOutcome::Pong { client_ts_ms, server_ts_ms } => {
                                let recv_ts_ms = Utc::now().timestamp_millis();
                                let (rtt_ms, sample) = compute_clock_offset_sample(
                                    client_ts_ms,
                                    server_ts_ms,
                                    recv_ts_ms,
                                );
                                let prev = offset_arc.load(Ordering::Relaxed);
                                let next_offset = smooth_clock_offset(prev, &mut best_rtt, rtt_ms, sample);
                                offset_arc.store(next_offset, Ordering::Relaxed);

                                let room_opt = studio.jam_room.peek().clone();
                                if let Some(room) = room_opt {
                                    let is_host = studio.is_jam_host_for(&room);
                                    let listening = *studio.jam_listening_locally.peek();
                                    if !is_host && listening {
                                        sync_guest_listen_together(studio, player, &room).await;
                                    }
                                }
                            }
                            JamEventOutcome::RoomUpdated => {
                                let room_opt = studio.jam_room.peek().clone();
                                if let Some(room) = room_opt {
                                    let is_host = studio.is_jam_host_for(&room);
                                    let listening = *studio.jam_listening_locally.peek();
                                    if is_host {
                                        apply_remote_playback_on_host(studio, player, &room).await;
                                    } else if listening {
                                        sync_guest_listen_together(studio, player, &room).await;
                                    } else if player.is_playing() {
                                        studio.send_mpv(MpvCommand::Pause);
                                        player.state_signal().write().status = PlaybackStatus::Paused;
                                        studio.push_mini_snapshot(player);
                                    }
                                }
                            }
                            JamEventOutcome::QueueUpdated => {
                                let room_opt = studio.jam_room.peek().clone();
                                if let Some(room) = room_opt {
                                    let is_host = studio.is_jam_host_for(&room);
                                    let host_active = *studio.jam_playback_active.peek();
                                    let listening = *studio.jam_listening_locally.peek();
                                    if is_host && host_active {
                                        let cfg_now = studio.config.peek().clone();
                                        let core_now = studio.core.peek().clone();
                                        let next_q = resolve_jam_player_queue(
                                            core_now.as_deref(),
                                            cfg_now.soulbeet_base_url.as_deref(),
                                            &room,
                                        )
                                        .await;
                                        let idx = room.playback.current_index.min(next_q.len().saturating_sub(1));
                                        let mut st = player.state_signal();
                                        let mut w = st.write();
                                        w.queue = next_q;
                                        if !w.queue.is_empty() {
                                            w.queue_index = Some(idx);
                                            w.current_track = w.queue.get(idx).cloned();
                                        } else {
                                            w.queue_index = None;
                                            w.current_track = None;
                                        }
                                        drop(w);
                                        studio.push_mini_snapshot(player);
                                    } else if !is_host && listening {
                                        sync_guest_listen_together(studio, player, &room).await;
                                    }
                                }
                            }
                            JamEventOutcome::PlaybackUpdated => {
                                let room_opt = studio.jam_room.peek().clone();
                                if let Some(room) = room_opt {
                                    let is_host = studio.is_jam_host_for(&room);
                                    let listening = *studio.jam_listening_locally.peek();
                                    if is_host {
                                        apply_remote_playback_on_host(studio, player, &room).await;
                                    } else if listening {
                                        sync_guest_listen_together(studio, player, &room).await;
                                    } else if player.is_playing() {
                                        studio.send_mpv(MpvCommand::Pause);
                                        player.state_signal().write().status = PlaybackStatus::Paused;
                                        studio.push_mini_snapshot(player);
                                    }
                                }
                            }
                            JamEventOutcome::RoomClosed(reason) => {
                                room_closed = true;
                                studio.jam_outbound_tx.set(None);
                                studio.jam_listening_locally.set(false);
                                studio.jam_playback_active.set(false);
                                if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
                                    *guard = None;
                                }
                                studio.status_toast.set(Some(format!("Jam ended: {reason}")));
                                break;
                            }
                            JamEventOutcome::Error(message) => {
                                studio.jam_status_error.set(Some(message.clone()));
                                studio.status_toast.set(Some(message));
                            }
                        }
                    }
                }
            }

            let _ = shutdown_tx.send(true);
            writer_handle.abort();
            if gen_arc.load(Ordering::SeqCst) == my_gen {
                studio.jam_outbound_tx.set(None);
            }

            if room_closed || gen_arc.load(Ordering::SeqCst) != my_gen {
                break;
            }

            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(15);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::jam::JamMember;

    fn sample_room() -> JamRoomSnapshot {
        JamRoomSnapshot {
            room_id: "room-1".into(),
            code: "ABC234".into(),
            host_user_id: "u1".into(),
            is_public: true,
            guests_can_control: true,
            members: vec![JamMember {
                user_id: "u1".into(),
                username: "todd".into(),
                role: JamRole::Host,
                listening_locally: false,
            }],
            queue: vec![JamQueueItem {
                id: "q1".into(),
                song_id: "s1".into(),
                title: "Track One".into(),
                artist: "Artist One".into(),
                album: "Album One".into(),
                duration_secs: Some(180),
                cover_art_url: Some("/api/cover-art/s1".into()),
                added_by_user_id: "u1".into(),
                added_by_username: "todd".into(),
            }],
            playback: JamPlaybackState {
                current_index: 0,
                is_playing: true,
                position_ms: 10_000,
                server_time_ms: 1_000_000,
            },
        }
    }

    #[test]
    fn jam_urls_format_properly() {
        assert_eq!(
            jam_stream_url("https://music.example.com/", "room-1", "song 1"),
            "https://music.example.com/api/jam/room-1/stream/song%201"
        );
        assert_eq!(
            jam_ws_url("https://music.example.com/", "room-1").unwrap(),
            "wss://music.example.com/api/ws/jam/room-1"
        );
        assert_eq!(
            jam_ws_url("http://localhost:8080", "room-1").unwrap(),
            "ws://localhost:8080/api/ws/jam/room-1"
        );
    }

    #[test]
    fn rtt_clock_offset_and_target_pos_calculation() {
        // Client sends at t=1000, receives at t=1100 (RTT=100, midpoint=1050).
        // Server timestamp is 2050 -> server is +1000ms ahead of client clock.
        let (rtt, offset) = compute_clock_offset_sample(1000, 2050, 1100);
        assert_eq!(rtt, 100);
        assert_eq!(offset, 1000);

        let mut best_rtt = i64::MAX;
        let smoothed = smooth_clock_offset(0, &mut best_rtt, rtt, offset);
        assert_eq!(smoothed, 1000);
        assert_eq!(best_rtt, 100);

        // Playback started at server_time=1_000_000 at position_ms=10_000.
        // Client now=1_004_000 with offset=+1000 => estimated server now = 1_005_000 => elapsed=5000 => target=15_000ms.
        let pb = JamPlaybackState {
            current_index: 0,
            is_playing: true,
            position_ms: 10_000,
            server_time_ms: 1_000_000,
        };
        assert_eq!(
            compute_jam_target_pos_ms(&pb, 1_004_000, 1000, Some(180)),
            15_000
        );

        // Paused playback does not advance with elapsed time.
        let paused = JamPlaybackState {
            is_playing: false,
            ..pb
        };
        assert_eq!(
            compute_jam_target_pos_ms(&paused, 1_004_000, 1000, Some(180)),
            10_000
        );
    }

    #[test]
    fn soft_seek_respects_750ms_drift_threshold() {
        assert!(!should_soft_seek(10_000, 10_750));
        assert!(!should_soft_seek(10_750, 10_000));
        assert!(should_soft_seek(10_000, 10_751));
        assert!(should_soft_seek(10_751, 10_000));
    }

    #[test]
    fn apply_jam_server_event_updates_room_state_cleanly() {
        let mut slot: Option<JamRoomSnapshot> = None;
        assert_eq!(
            apply_jam_server_event(&mut slot, JamServerEvent::RoomSnapshot(sample_room())),
            JamEventOutcome::RoomUpdated
        );
        assert_eq!(slot.as_ref().unwrap().members.len(), 1);

        assert_eq!(
            apply_jam_server_event(
                &mut slot,
                JamServerEvent::MemberJoined(JamMember {
                    user_id: "u2".into(),
                    username: "eva".into(),
                    role: JamRole::Guest,
                    listening_locally: true,
                })
            ),
            JamEventOutcome::RoomUpdated
        );
        assert_eq!(slot.as_ref().unwrap().members.len(), 2);

        assert_eq!(
            apply_jam_server_event(
                &mut slot,
                JamServerEvent::MemberLeft {
                    user_id: "u2".into()
                }
            ),
            JamEventOutcome::RoomUpdated
        );
        assert_eq!(slot.as_ref().unwrap().members.len(), 1);

        assert_eq!(
            apply_jam_server_event(
                &mut slot,
                JamServerEvent::RoomClosed {
                    reason: "Host ended".into()
                }
            ),
            JamEventOutcome::RoomClosed("Host ended".into())
        );
        assert!(slot.is_none());
    }
}
