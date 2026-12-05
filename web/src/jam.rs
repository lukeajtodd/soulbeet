//! Web Soulbeet Jams client: server-fn lifecycle helpers, WebSocket supervisor
//! (`WS /api/ws/jam/{room_id}`), RTT clock-offset estimation, Host / Party / Listen Together
//! HTML5 `<audio>` synchronization, and the `WebJamModal` dialog.

#[cfg(feature = "web")]
use std::sync::atomic::Ordering;

#[cfg(feature = "web")]
use chrono::Utc;
use dioxus::prelude::*;
#[cfg(feature = "web")]
use shared::jam::JamClientMessage;
#[cfg(any(feature = "web", test))]
use shared::jam::{JamPlaybackState, JamQueueItem, JamServerEvent};
use shared::jam::{JamPlaybackAction, JamQueueItemInput, JamRole, JamRoomSnapshot};
#[cfg(feature = "web")]
use ui::PlaybackStatus;
#[cfg(any(feature = "web", test))]
use ui::web_cover_art_url;
use ui::{
    percent_encode_param, use_player, IconCheck, IconCopy, IconMusic, IconPause, IconPlay,
    IconPlus, IconRadio, IconRefreshCw, IconSkipBack, IconSkipForward, IconUser, IconX, Modal,
    PlayerContext, PlayerState, PlayerTrack,
};

use crate::auth::use_auth;
use crate::web_player::{use_studio, WebStudioContext};

#[cfg(feature = "web")]
pub const JAM_PING_INTERVAL_MS: u32 = 10_000;
#[cfg(feature = "web")]
pub const JAM_HOST_SYNC_INTERVAL_MS: u32 = 5_000;
#[cfg(any(feature = "web", test))]
pub const JAM_DRIFT_TOLERANCE_MS: i64 = 750;
#[cfg(feature = "web")]
pub const JAM_HOST_REMOTE_SYNC_TOLERANCE_MS: i64 = 1200;

#[cfg(any(feature = "web", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JamEventOutcome {
    Pong { client_ts_ms: i64, server_ts_ms: i64 },
    RoomUpdated,
    QueueUpdated,
    PlaybackUpdated,
    RoomClosed(String),
    Error(String),
}

/// Returns the current UTC timestamp in milliseconds (works on both WASM and native).
#[cfg(feature = "web")]
pub fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

/// Builds the same-origin authenticated stream proxy URL for any track in an active Jam room.
#[cfg(any(feature = "web", test))]
pub fn jam_stream_url(room_id: &str, song_id: &str) -> String {
    format!(
        "/api/jam/{}/stream/{}",
        percent_encode_param(room_id),
        percent_encode_param(song_id),
    )
}

/// Computes `(rtt_ms, sample_offset_ms)` from a `Ping` / `Pong` exchange where
/// `server_time ≈ local_time + offset_ms`.
#[cfg(any(feature = "web", test))]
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
#[cfg(any(feature = "web", test))]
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
#[cfg(any(feature = "web", test))]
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
#[cfg(any(feature = "web", test))]
pub fn should_soft_seek(actual_pos_ms: u64, target_pos_ms: u64) -> bool {
    let diff = (actual_pos_ms as i64).saturating_sub(target_pos_ms as i64);
    diff.abs() > JAM_DRIFT_TOLERANCE_MS
}

/// Converts a [`JamQueueItem`] into a [`PlayerTrack`] for UI display and playback.
#[cfg(any(feature = "web", test))]
pub fn jam_item_to_player_track(item: &JamQueueItem, room_id: Option<&str>) -> PlayerTrack {
    let cover_art_url = item
        .cover_art_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with('/') {
                raw.to_string()
            } else {
                format!("/{raw}")
            }
        })
        .or_else(|| {
            (!item.song_id.trim().is_empty()).then(|| web_cover_art_url(&item.song_id, 256))
        });

    PlayerTrack {
        id: item.song_id.clone(),
        title: item.title.clone(),
        artist: item.artist.clone(),
        album: (!item.album.trim().is_empty()).then(|| item.album.clone()),
        cover_art_url,
        cover_art_id: Some(item.song_id.clone()),
        duration_secs: item.duration_secs,
        reason_label: room_id.map(|_| format!("Added by {}", item.added_by_username)),
        ..Default::default()
    }
}

/// Converts a [`PlayerTrack`] into a [`JamQueueItemInput`].
pub fn player_track_to_jam_input(track: &PlayerTrack) -> JamQueueItemInput {
    let cover_id = track
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .or_else(|| (!track.id.trim().is_empty()).then_some(track.id.as_str()));

    JamQueueItemInput {
        song_id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone().unwrap_or_default(),
        duration_secs: track.duration_secs,
        cover_art_url: cover_id.map(|id| format!("/api/cover-art/{}", percent_encode_param(id))),
    }
}

/// Builds a `Vec<PlayerTrack>` representing `room.queue` with session curation overrides applied.
#[cfg(feature = "web")]
pub fn jam_room_to_player_queue(
    studio: &WebStudioContext,
    room: &JamRoomSnapshot,
) -> Vec<PlayerTrack> {
    room.queue
        .iter()
        .map(|item| {
            let mut pt = jam_item_to_player_track(item, Some(&room.room_id));
            studio.apply_curation_overrides(&mut pt);
            pt
        })
        .collect()
}

/// Applies a [`JamServerEvent`] to an in-memory `Option<JamRoomSnapshot>`.
#[cfg(any(feature = "web", test))]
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

/// Loads a specific Jam queue index into the browser `<audio>` element via `/api/jam/{room_id}/stream/{song_id}`.
///
/// Runs synchronously up to `audio.play()` so browser user-gesture autoplay permissions are preserved
/// when triggered from a click/toggle handler.
#[cfg(feature = "web")]
pub fn load_jam_track_into_player_signals(
    studio: &WebStudioContext,
    mut player_state: Signal<PlayerState>,
    mut position_secs: Signal<f64>,
    mut duration_secs: Signal<f64>,
    room: &JamRoomSnapshot,
    index: usize,
    start_paused: bool,
    start_position_secs: Option<f64>,
) {
    let Some(item) = room.queue.get(index).cloned() else {
        if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
            *guard = None;
        }
        studio.jam_stop_audio();
        return;
    };

    let queue = jam_room_to_player_queue(studio, room);
    let current = queue.get(index).cloned();
    let dur = current
        .as_ref()
        .and_then(|t| t.duration_secs)
        .map(f64::from)
        .unwrap_or(0.0);
    let init_pos = start_position_secs.unwrap_or(0.0).max(0.0);
    let init_status = if start_paused {
        PlaybackStatus::Paused
    } else {
        PlaybackStatus::Loading
    };

    player_state
        .write()
        .hydrate_restored_session(queue, index, init_status);
    position_secs.set(init_pos);
    duration_secs.set(dur);

    let stream_url = jam_stream_url(&room.room_id, &item.song_id);
    let is_disc = studio.is_pending_discovery_song(&item.song_id);
    if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
        *guard = Some((room.room_id.clone(), item.id.clone(), item.song_id.clone()));
    }
    studio.jam_load_audio(
        player_state,
        &item.song_id,
        &stream_url,
        is_disc,
        start_paused,
        start_position_secs,
    );
}

#[cfg(not(feature = "web"))]
#[allow(clippy::too_many_arguments)]
pub fn load_jam_track_into_player_signals(
    _studio: &WebStudioContext,
    _player_state: Signal<PlayerState>,
    _position_secs: Signal<f64>,
    _duration_secs: Signal<f64>,
    _room: &JamRoomSnapshot,
    _index: usize,
    _start_paused: bool,
    _start_position_secs: Option<f64>,
) {
}

pub fn load_jam_track_into_player(
    studio: &WebStudioContext,
    player: PlayerContext,
    room: &JamRoomSnapshot,
    index: usize,
    start_paused: bool,
    start_position_secs: Option<f64>,
) {
    load_jam_track_into_player_signals(
        studio,
        player.state_signal(),
        player.position_signal(),
        player.duration_signal(),
        room,
        index,
        start_paused,
        start_position_secs,
    );
}

/// Synchronizes a Guest in **Listen Together** mode (`listening_locally == true`) with the
/// authoritative `JamRoomSnapshot`, soft-seeking `<audio>` only when `|actual - target| > 750ms`.
#[cfg(feature = "web")]
pub fn sync_guest_listen_together_signals(
    studio: &WebStudioContext,
    mut player_state: Signal<PlayerState>,
    mut position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    room: &JamRoomSnapshot,
) {
    let pb = &room.playback;
    let Some(item) = room.queue.get(pb.current_index).cloned() else {
        if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
            *guard = None;
        }
        studio.jam_pause_audio();
        if player_state.peek().status.is_active() {
            player_state.write().status = PlaybackStatus::Paused;
        }
        return;
    };

    let offset_ms = studio.jam_clock_offset_ms.peek().load(Ordering::Relaxed);
    let target_pos_ms =
        compute_jam_target_pos_ms(pb, now_millis(), offset_ms, item.duration_secs);
    let target_key = (room.room_id.clone(), item.id.clone(), item.song_id.clone());
    let already_loaded = studio
        .jam_loaded_key
        .peek()
        .lock()
        .ok()
        .is_some_and(|g| g.as_ref() == Some(&target_key));

    if !already_loaded {
        let start_pos = (target_pos_ms > 500).then_some(target_pos_ms as f64 / 1000.0);
        load_jam_track_into_player_signals(
            studio,
            player_state,
            position_secs,
            duration_secs,
            room,
            pb.current_index,
            !pb.is_playing,
            start_pos,
        );
        return;
    }

    // Keep queue metadata fresh without interrupting the currently playing track.
    let next_queue = jam_room_to_player_queue(studio, room);
    {
        let mut w = player_state.write();
        if w.queue.len() != next_queue.len()
            || w.queue
                .iter()
                .zip(next_queue.iter())
                .any(|(a, b)| a.id != b.id || a.reason_label != b.reason_label)
        {
            w.queue = next_queue;
            w.queue_index = Some(pb.current_index);
            w.current_track = w.queue.get(pb.current_index).cloned();
        }
    }

    let (is_active, autoplay_blocked) = {
        let st = player_state.peek();
        (st.status.is_active(), st.autoplay_blocked)
    };
    if pb.is_playing && !is_active && !autoplay_blocked {
        player_state.write().status = PlaybackStatus::Loading;
        studio.jam_play_audio(player_state);
    } else if !pb.is_playing && (is_active || autoplay_blocked) {
        studio.jam_pause_audio();
        let mut w = player_state.write();
        w.status = PlaybackStatus::Paused;
        w.autoplay_blocked = false;
    }

    let actual_pos_ms = studio.jam_actual_audio_pos_ms(position_secs);
    if should_soft_seek(actual_pos_ms, target_pos_ms) {
        let target_secs = target_pos_ms as f64 / 1000.0;
        studio.jam_seek_audio(target_secs);
        position_secs.set(target_secs);
    }
}

#[cfg(not(feature = "web"))]
pub fn sync_guest_listen_together_signals(
    _studio: &WebStudioContext,
    _player_state: Signal<PlayerState>,
    _position_secs: Signal<f64>,
    _duration_secs: Signal<f64>,
    _room: &JamRoomSnapshot,
) {
}

#[cfg(feature = "web")]
pub fn sync_guest_listen_together(
    studio: &WebStudioContext,
    player: PlayerContext,
    room: &JamRoomSnapshot,
) {
    sync_guest_listen_together_signals(
        studio,
        player.state_signal(),
        player.position_signal(),
        player.duration_signal(),
        room,
    );
}

/// Applies an authoritative `PlaybackUpdated` or `RoomSnapshot` on the **Host** only when the
/// incoming state meaningfully differs from the Host's current `<audio>` playback (e.g. when a
/// guest with `guests_can_control` sent `PlaybackControl`), preventing `HostStateSync` echo loops.
#[cfg(feature = "web")]
fn apply_remote_playback_on_host(
    mut studio: WebStudioContext,
    player: PlayerContext,
    room: &JamRoomSnapshot,
) {
    let pb = &room.playback;
    if room.queue.is_empty() {
        if *studio.jam_playback_active.peek() {
            studio.jam_stop_audio();
            player.state_signal().write().status = PlaybackStatus::Idle;
        }
        return;
    }

    let Some(item) = room.queue.get(pb.current_index) else {
        return;
    };

    let offset_ms = studio.jam_clock_offset_ms.peek().load(Ordering::Relaxed);
    let target_pos_ms =
        compute_jam_target_pos_ms(pb, now_millis(), offset_ms, item.duration_secs);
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
            load_jam_track_into_player(&studio, player, room, pb.current_index, false, start_pos);
        }
        return;
    }

    if local_idx != Some(pb.current_index) || !loaded_same {
        let start_pos = (target_pos_ms > 500).then_some(target_pos_ms as f64 / 1000.0);
        load_jam_track_into_player(
            &studio,
            player,
            room,
            pb.current_index,
            !pb.is_playing,
            start_pos,
        );
        return;
    }

    let local_active = player.status().is_active();
    if pb.is_playing != local_active {
        if pb.is_playing {
            player.state_signal().write().status = PlaybackStatus::Loading;
            studio.jam_play_audio(player.state_signal());
        } else {
            studio.jam_pause_audio();
            player.state_signal().write().status = PlaybackStatus::Paused;
        }
    }

    let actual_pos_ms = studio.jam_actual_audio_pos_ms(player.position_signal()) as i64;
    if (actual_pos_ms - target_pos_ms as i64).abs() > JAM_HOST_REMOTE_SYNC_TOLERANCE_MS {
        let target_secs = target_pos_ms as f64 / 1000.0;
        studio.jam_seek_audio(target_secs);
        let dur = *player.duration_signal().peek();
        let mut p = player;
        p.set_progress(target_secs, dur);
    }
}

#[cfg(feature = "web")]
fn is_fatal_jam_ws_error(err: &ServerFnError) -> bool {
    match err {
        ServerFnError::ServerError { code, .. } => matches!(*code, 401 | 403 | 404),
        other => {
            let msg = other.to_string().to_ascii_lowercase();
            msg.contains("403")
                || msg.contains("404")
                || msg.contains("401")
                || msg.contains("not a member")
                || msg.contains("not found")
        }
    }
}

/// Spawns the supervised WebSocket loop for `WS /api/ws/jam/{room_id}` with RTT `Ping`/`Pong`
/// clock-offset calibration, Host periodic sync, reconnect backoff, and reactive `WebStudioContext` updates.
#[cfg(feature = "web")]
pub fn start_jam_ws(mut studio: WebStudioContext, player: PlayerContext, room_id: String) {
    let my_gen = studio.jam_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
    let gen_arc = studio.jam_gen.peek().clone();
    let offset_arc = studio.jam_clock_offset_ms.peek().clone();
    offset_arc.store(0, Ordering::Relaxed);
    studio.jam_status_error.set(None);

    spawn(async move {
        use futures::{FutureExt, StreamExt};
        let mut backoff_ms = 1_000u32;
        let mut best_rtt = i64::MAX;

        loop {
            if gen_arc.load(Ordering::SeqCst) != my_gen {
                break;
            }

            let conn = api::jam_ws(
                room_id.clone(),
                dioxus::fullstack::WebSocketOptions::new(),
            )
            .await;

            let socket = match conn {
                Ok(s) => s,
                Err(err) => {
                    if is_fatal_jam_ws_error(&err) {
                        if gen_arc.load(Ordering::SeqCst) == my_gen {
                            let msg = ui::friendly_error(&err);
                            studio.jam_room.set(None);
                            studio.jam_outbound_tx.set(None);
                            studio.jam_listening_locally.set(false);
                            studio.jam_playback_active.set(false);
                            if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
                                *guard = None;
                            }
                            studio.jam_status_error.set(Some(msg.clone()));
                            studio.show_toast(format!("Disconnected from Jam: {msg}"));
                        }
                        break;
                    }
                    studio.jam_status_error.set(Some(format!(
                        "Reconnecting to Jam… ({})",
                        ui::friendly_error(&err)
                    )));
                    ui::sleep_ms(backoff_ms).await;
                    backoff_ms = (backoff_ms * 2).min(15_000);
                    continue;
                }
            };

            let (out_tx, out_rx) = futures::channel::mpsc::unbounded::<JamClientMessage>();
            studio.jam_outbound_tx.set(Some(out_tx.clone()));

            // Trigger an immediate clock-offset Ping on connect.
            if socket
                .send(JamClientMessage::Ping {
                    client_ts_ms: now_millis(),
                })
                .await
                .is_err()
            {
                if gen_arc.load(Ordering::SeqCst) == my_gen {
                    studio.jam_outbound_tx.set(None);
                }
                ui::sleep_ms(backoff_ms).await;
                backoff_ms = (backoff_ms * 2).min(15_000);
                continue;
            }
            if *studio.jam_listening_locally.peek() {
                let _ = out_tx.unbounded_send(JamClientMessage::SetListeningLocally {
                    enabled: true,
                });
            }

            let mut ping_ticker =
                gloo_timers::future::IntervalStream::new(JAM_PING_INTERVAL_MS).fuse();
            let mut host_sync_ticker =
                gloo_timers::future::IntervalStream::new(JAM_HOST_SYNC_INTERVAL_MS).fuse();
            let mut out_rx = out_rx.fuse();
            let mut confirmed = false;
            let mut room_closed = false;

            loop {
                if gen_arc.load(Ordering::SeqCst) != my_gen {
                    break;
                }

                let recv_fut = socket.recv();
                futures::pin_mut!(recv_fut);

                futures::select! {
                    _ = ping_ticker.select_next_some() => {
                        if socket
                            .send(JamClientMessage::Ping {
                                client_ts_ms: now_millis(),
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ = host_sync_ticker.select_next_some() => {
                        if *studio.jam_playback_active.peek()
                            && studio.is_jam_host_peek()
                            && player.is_playing()
                        {
                            if let Some(msg) = studio.build_jam_host_state_sync_msg(
                                player.state_signal(),
                                player.position_signal(),
                            ) {
                                if socket.send(msg).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    outgoing = out_rx.next() => {
                        if let Some(msg) = outgoing {
                            if socket.send(msg).await.is_err() {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    incoming = recv_fut.fuse() => {
                        match incoming {
                            Ok(ev) => {
                                if !confirmed {
                                    confirmed = true;
                                    backoff_ms = 1_000;
                                    studio.jam_status_error.set(None);
                                }

                                let outcome = {
                                    let mut room_guard = studio.jam_room.write();
                                    apply_jam_server_event(&mut room_guard, ev)
                                };

                                match outcome {
                                    JamEventOutcome::Pong {
                                        client_ts_ms,
                                        server_ts_ms,
                                    } => {
                                        let recv_ts_ms = now_millis();
                                        let (rtt_ms, sample) = compute_clock_offset_sample(
                                            client_ts_ms,
                                            server_ts_ms,
                                            recv_ts_ms,
                                        );
                                        let prev = offset_arc.load(Ordering::Relaxed);
                                        let next_offset = smooth_clock_offset(
                                            prev,
                                            &mut best_rtt,
                                            rtt_ms,
                                            sample,
                                        );
                                        offset_arc.store(next_offset, Ordering::Relaxed);

                                        if let Some(room) = studio.jam_room.peek().clone() {
                                            let is_host = studio.is_jam_host_for(&room);
                                            if !is_host && *studio.jam_listening_locally.peek() {
                                                sync_guest_listen_together(&studio, player, &room);
                                            }
                                        }
                                    }
                                    JamEventOutcome::RoomUpdated => {
                                        if let Some(room) = studio.jam_room.peek().clone() {
                                            let is_host = studio.is_jam_host_for(&room);
                                            if is_host {
                                                apply_remote_playback_on_host(studio, player, &room);
                                            } else if *studio.jam_listening_locally.peek() {
                                                sync_guest_listen_together(&studio, player, &room);
                                            } else if player.is_playing() {
                                                studio.jam_pause_audio();
                                                player.state_signal().write().status =
                                                    PlaybackStatus::Paused;
                                            }
                                        }
                                    }
                                    JamEventOutcome::QueueUpdated => {
                                        if let Some(room) = studio.jam_room.peek().clone() {
                                            let is_host = studio.is_jam_host_for(&room);
                                            if is_host && *studio.jam_playback_active.peek() {
                                                let next_q = jam_room_to_player_queue(&studio, &room);
                                                let idx = room
                                                    .playback
                                                    .current_index
                                                    .min(next_q.len().saturating_sub(1));
                                                let mut st = player.state_signal();
                                                let mut w = st.write();
                                                w.queue = next_q;
                                                if !w.queue.is_empty() {
                                                    w.queue_index = Some(idx);
                                                    w.current_track = w.queue.get(idx).cloned();
                                                } else {
                                                    w.queue_index = None;
                                                    w.current_track = None;
                                                    w.status = PlaybackStatus::Idle;
                                                    drop(w);
                                                    studio.jam_stop_audio();
                                                }
                                            } else if !is_host
                                                && *studio.jam_listening_locally.peek()
                                            {
                                                sync_guest_listen_together(&studio, player, &room);
                                            }
                                        }
                                    }
                                    JamEventOutcome::PlaybackUpdated => {
                                        if let Some(room) = studio.jam_room.peek().clone() {
                                            let is_host = studio.is_jam_host_for(&room);
                                            if is_host {
                                                apply_remote_playback_on_host(studio, player, &room);
                                            } else if *studio.jam_listening_locally.peek() {
                                                sync_guest_listen_together(&studio, player, &room);
                                            } else if player.is_playing() {
                                                studio.jam_pause_audio();
                                                player.state_signal().write().status =
                                                    PlaybackStatus::Paused;
                                            }
                                        }
                                    }
                                    JamEventOutcome::RoomClosed(reason) => {
                                        room_closed = true;
                                        let was_audio_jam = *studio.jam_listening_locally.peek()
                                            || *studio.jam_playback_active.peek();
                                        studio.jam_outbound_tx.set(None);
                                        studio.jam_listening_locally.set(false);
                                        studio.jam_playback_active.set(false);
                                        if let Ok(mut guard) = studio.jam_loaded_key.peek().lock() {
                                            *guard = None;
                                        }
                                        if was_audio_jam {
                                            studio.jam_pause_audio();
                                            if player.status().is_active() {
                                                player.state_signal().write().status =
                                                    PlaybackStatus::Paused;
                                            }
                                        }
                                        studio.show_toast(format!("Jam ended: {reason}"));
                                        break;
                                    }
                                    JamEventOutcome::Error(message) => {
                                        studio.jam_status_error.set(Some(message.clone()));
                                        studio.show_toast(message);
                                    }
                                }
                            }
                            Err(err) => {
                                dioxus::logger::tracing::warn!("Jam WS closed: {err:?}");
                                break;
                            }
                        }
                    }
                }
            }

            if gen_arc.load(Ordering::SeqCst) == my_gen {
                studio.jam_outbound_tx.set(None);
            }

            if room_closed || gen_arc.load(Ordering::SeqCst) != my_gen {
                break;
            }

            if !confirmed {
                studio
                    .jam_status_error
                    .set(Some("Reconnecting to Jam…".to_string()));
            }
            ui::sleep_ms(backoff_ms).await;
            backoff_ms = (backoff_ms * 2).min(15_000);
        }
    });
}

#[cfg(not(feature = "web"))]
pub fn start_jam_ws(_studio: WebStudioContext, _player: PlayerContext, _room_id: String) {}

/// Collaborative Soulbeet Jams modal dialog (parity with `DesktopJamModal`).
#[component]
pub fn WebJamModal(on_close: EventHandler<()>) -> Element {
    let auth = use_auth();
    let mut studio = use_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let room_opt = studio.jam_room.read().clone();
    let active_jams = studio.active_jams.read().clone();
    let jam_err = studio.jam_status_error.read().clone();
    let listening_locally = (studio.jam_listening_locally)();
    let my_user_id = auth.user_id();
    let my_username = auth.username();
    let current_track = player.current_track();

    let mut join_code = use_signal(String::new);
    let mut create_public = use_signal(|| true);
    let mut create_guests_control = use_signal(|| true);
    let mut copied_code = use_signal(|| false);

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div { class: "flex items-center justify-between gap-3",
                    div { class: "min-w-0",
                        h2 { class: "text-[16px] font-semibold text-beet-text-primary flex items-center gap-2",
                            IconRadio { size: 16, class: "text-beet-leaf-text shrink-0".to_string() }
                            if let Some(ref r) = room_opt {
                                span { "Soulbeet Jam" }
                                span { class: "w-2 h-2 rounded-full bg-beet-leaf-solid animate-pulse shrink-0" }
                                span { class: "text-[12px] font-normal text-beet-text-tertiary",
                                    "({r.members.len()} in room)"
                                }
                            } else {
                                span { "Soulbeet Jams" }
                            }
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            if room_opt.is_some() {
                                "Queue tracks together and listen on the speaker or synced on your own device."
                            } else {
                                "Start a collaborative listening session or join an active household Jam."
                            }
                        }
                    }
                }
            },
            div { class: "space-y-4",
                if offline_only {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary",
                        "Disable Offline Only mode to join or host a Jam."
                    }
                }

                if let Some(err) = jam_err {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }

                if let Some(room) = room_opt {
                    {
                        let is_host = is_user_jam_host(
                            &room,
                            my_user_id.as_deref(),
                            my_username.as_deref(),
                        );
                        let can_control = is_host || room.guests_can_control;
                        let code_for_copy = room.code.clone();
                        let cur_idx = room.playback.current_index;
                        let is_playing = room.playback.is_playing;

                        rsx! {
                            // Room Code + Permissions Header
                            div { class: "p-3 rounded-[10px] bg-beet-surface border border-beet-border-subtle space-y-3",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    div { class: "flex items-center gap-2",
                                        span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                            "Room Code"
                                        }
                                        button {
                                            r#type: "button",
                                            title: "Copy room code",
                                            class: "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text tabular-nums-mono text-[12px] font-semibold hover:brightness-110 cursor-pointer",
                                            onclick: move |_| {
                                                if let Ok(json_code) = serde_json::to_string(&code_for_copy) {
                                                    document::eval(&format!(
                                                        "if (navigator.clipboard) {{ navigator.clipboard.writeText({json_code}); }}"
                                                    ));
                                                }
                                                copied_code.set(true);
                                                studio.show_toast(format!("Copied Jam code {}", code_for_copy));
                                            },
                                            span { "{room.code}" }
                                            if copied_code() {
                                                IconCheck { size: 12 }
                                            } else {
                                                IconCopy { size: 12 }
                                            }
                                        }
                                        span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] text-beet-text-secondary",
                                            if is_host { "Host" } else { "Guest" }
                                        }
                                    }

                                    div { class: "flex items-center gap-2",
                                        button {
                                            r#type: "button",
                                            class: "h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                            onclick: move |_| studio.leave_jam_room(auth, player),
                                            "Leave Jam"
                                        }
                                        if is_host {
                                            button {
                                                r#type: "button",
                                                class: "h-8 px-3 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] font-semibold text-beet-crimson-text hover:brightness-110 cursor-pointer transition-colors",
                                                onclick: move |_| studio.end_jam_room(auth, player),
                                                "End Jam"
                                            }
                                        }
                                    }
                                }

                                // Mode / Permission Toggles
                                div { class: "flex flex-wrap items-center gap-4 pt-1 border-t border-beet-border-subtle",
                                    if !is_host {
                                        label { class: "inline-flex items-center gap-2 text-[12px] text-beet-text-secondary cursor-pointer",
                                            input {
                                                r#type: "checkbox",
                                                checked: listening_locally,
                                                class: "accent-beet-leaf-solid cursor-pointer",
                                                onchange: move |evt| {
                                                    studio.jam_set_listening_locally(player, evt.checked());
                                                },
                                            }
                                            span { "Listen on this device (synced)" }
                                        }
                                    }
                                    if is_host {
                                        label { class: "inline-flex items-center gap-2 text-[12px] text-beet-text-secondary cursor-pointer",
                                            input {
                                                r#type: "checkbox",
                                                checked: room.guests_can_control,
                                                class: "accent-beet-leaf-solid cursor-pointer",
                                                onchange: move |evt| {
                                                    studio.jam_set_guests_can_control(evt.checked());
                                                },
                                            }
                                            span { "Guests can control playback" }
                                        }
                                    } else if !room.guests_can_control {
                                        span { class: "text-[11px] text-beet-text-tertiary",
                                            "Queue-only mode (host controls playback)"
                                        }
                                    }
                                }
                            }

                            // Members
                            div { class: "space-y-1.5",
                                p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                    "Listeners ({room.members.len()})"
                                }
                                div { class: "flex flex-wrap gap-1.5",
                                    for member in room.members.iter() {
                                        div {
                                            key: "jam-mem-{member.user_id}",
                                            class: "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle text-[12px] text-beet-text-primary",
                                            IconUser { size: 12, class: "text-beet-text-tertiary shrink-0".to_string() }
                                            span { "{member.username}" }
                                            if member.role == JamRole::Host {
                                                span { class: "text-[10px] font-semibold text-beet-leaf-text", "HOST" }
                                            } else if member.listening_locally {
                                                span { class: "text-[10px] text-beet-accent-text", "SYNC" }
                                            }
                                        }
                                    }
                                }
                            }

                            // Quick Transport + Queue Current Track
                            div { class: "flex flex-wrap items-center justify-between gap-2",
                                if let Some(cur) = current_track.clone().filter(|t| !t.id.trim().is_empty()) {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 cursor-pointer transition-[filter]",
                                        onclick: move |_| studio.jam_queue_track(cur.clone()),
                                        IconPlus { size: 13 }
                                        span { "Queue current track" }
                                    }
                                } else {
                                    div {}
                                }

                                if can_control && !room.queue.is_empty() {
                                    div { class: "flex items-center gap-1.5",
                                        button {
                                            r#type: "button",
                                            title: "Previous track",
                                            class: "w-8 h-8 rounded-[8px] bg-beet-surface border border-beet-border-default inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                            onclick: move |_| studio.jam_playback_control(player, JamPlaybackAction::Previous),
                                            IconSkipBack { size: 14 }
                                        }
                                        button {
                                            r#type: "button",
                                            title: if is_playing { "Pause Jam" } else { "Play Jam" },
                                            class: "w-8 h-8 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink inline-flex items-center justify-center hover:brightness-105 cursor-pointer",
                                            onclick: move |_| studio.jam_playback_control(player, JamPlaybackAction::TogglePlay),
                                            if is_playing {
                                                IconPause { size: 14 }
                                            } else {
                                                IconPlay { size: 14 }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            title: "Next track",
                                            class: "w-8 h-8 rounded-[8px] bg-beet-surface border border-beet-border-default inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                            onclick: move |_| studio.jam_playback_control(player, JamPlaybackAction::Next),
                                            IconSkipForward { size: 14 }
                                        }
                                    }
                                }
                            }

                            // Shared Queue
                            div { class: "space-y-2",
                                p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                    "Shared Queue ({room.queue.len()})"
                                }
                                if room.queue.is_empty() {
                                    div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-4 text-center text-[12px] text-beet-text-tertiary",
                                        "Queue is empty. Use \"Queue current track\" or \"Add to Jam\" in any track menu."
                                    }
                                } else {
                                    div { class: "space-y-1.5 max-h-60 overflow-y-auto studio-scrollbar pr-1",
                                        for (idx, item) in room.queue.iter().enumerate() {
                                            {
                                                let is_current_item = idx == cur_idx;
                                                let can_remove = is_host
                                                    || my_user_id
                                                        .as_deref()
                                                        .is_some_and(|uid| uid == item.added_by_user_id);
                                                let item_id = item.id.clone();
                                                let row_cls = if is_current_item {
                                                    "bg-beet-leaf-surface/50 border-beet-leaf-solid/40"
                                                } else {
                                                    "bg-beet-surface border-beet-border-subtle hover:bg-beet-surface-high"
                                                };
                                                rsx! {
                                                    div {
                                                        key: "jam-q-{item.id}",
                                                        class: "flex items-center justify-between gap-2 px-3 py-2 rounded-[10px] border transition-colors {row_cls}",
                                                        button {
                                                            r#type: "button",
                                                            disabled: !can_control,
                                                            class: "flex-1 min-w-0 flex items-center gap-2.5 text-left cursor-pointer disabled:cursor-default",
                                                            onclick: move |_| {
                                                                if can_control {
                                                                    studio.jam_jump_to(player, idx);
                                                                }
                                                            },
                                                            div { class: "w-6 h-6 rounded-[6px] bg-beet-surface-high flex items-center justify-center shrink-0 text-beet-text-secondary",
                                                                if is_current_item && is_playing {
                                                                    IconPlay { size: 12, class: "text-beet-leaf-text".to_string() }
                                                                } else {
                                                                    IconMusic { size: 12 }
                                                                }
                                                            }
                                                            div { class: "min-w-0 flex-1",
                                                                p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                    "{item.title}"
                                                                }
                                                                p { class: "text-[11px] text-beet-text-secondary truncate",
                                                                    "{item.artist}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "flex items-center gap-2 shrink-0",
                                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[10px] text-beet-text-secondary",
                                                                "Added by {item.added_by_username}"
                                                            }
                                                            if can_remove {
                                                                button {
                                                                    r#type: "button",
                                                                    title: "Remove from Jam queue",
                                                                    aria_label: "Remove from Jam queue",
                                                                    class: "w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface cursor-pointer transition-colors",
                                                                    onclick: move |_| studio.jam_remove_item(item_id.clone()),
                                                                    IconX { size: 13 }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    // Not in a Jam: Start a Jam / Join by Code / Active Household Jams
                    div { class: "space-y-4",
                        div { class: "p-3.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle space-y-3",
                            div { class: "flex items-center justify-between gap-3",
                                div {
                                    p { class: "text-[13px] font-semibold text-beet-text-primary",
                                        "Start a Jam"
                                    }
                                    p { class: "text-[12px] text-beet-text-tertiary",
                                        "Host a shared room with a 6-character join code."
                                    }
                                }
                                button {
                                    r#type: "button",
                                    disabled: offline_only,
                                    class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer shrink-0",
                                    onclick: move |_| {
                                        studio.start_jam(auth, player, create_public(), create_guests_control());
                                    },
                                    IconRadio { size: 14 }
                                    span { "Start a Jam" }
                                }
                            }
                            div { class: "flex flex-wrap items-center gap-4 pt-1 border-t border-beet-border-subtle",
                                label { class: "inline-flex items-center gap-2 text-[12px] text-beet-text-secondary cursor-pointer",
                                    input {
                                        r#type: "checkbox",
                                        checked: create_public(),
                                        class: "accent-beet-leaf-solid cursor-pointer",
                                        onchange: move |evt| create_public.set(evt.checked()),
                                    }
                                    span { "Visible to household" }
                                }
                                label { class: "inline-flex items-center gap-2 text-[12px] text-beet-text-secondary cursor-pointer",
                                    input {
                                        r#type: "checkbox",
                                        checked: create_guests_control(),
                                        class: "accent-beet-leaf-solid cursor-pointer",
                                        onchange: move |evt| create_guests_control.set(evt.checked()),
                                    }
                                    span { "Guests can control playback" }
                                }
                            }
                        }

                        // Join by 6-char code
                        div { class: "space-y-1.5",
                            p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                "Join by Code"
                            }
                            div { class: "flex items-center gap-2",
                                input {
                                    r#type: "text",
                                    value: "{join_code}",
                                    placeholder: "Enter 6-char code (e.g. ABC234)",
                                    disabled: offline_only,
                                    class: "flex-1 h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                                    oninput: move |evt| join_code.set(evt.value().to_ascii_uppercase()),
                                    onkeydown: move |evt: KeyboardEvent| {
                                        if matches!(evt.key(), Key::Enter) && !offline_only && !join_code.peek().trim().is_empty() {
                                            evt.prevent_default();
                                            studio.join_jam_room(auth, player, join_code.peek().clone());
                                        }
                                    },
                                }
                                button {
                                    r#type: "button",
                                    disabled: offline_only || join_code().trim().is_empty(),
                                    class: "h-9 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[12px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer shrink-0",
                                    onclick: move |_| {
                                        studio.join_jam_room(auth, player, join_code());
                                    },
                                    "Join"
                                }
                            }
                        }

                        // Active Household Jams
                        div { class: "space-y-2",
                            div { class: "flex items-center justify-between gap-2",
                                p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                    "Active Household Jams ({active_jams.len()})"
                                }
                                button {
                                    r#type: "button",
                                    disabled: offline_only,
                                    class: "inline-flex items-center gap-1 text-[11px] text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 cursor-pointer",
                                    onclick: move |_| studio.refresh_active_jams(auth),
                                    IconRefreshCw { size: 12 }
                                    span { "Refresh" }
                                }
                            }

                            if active_jams.is_empty() {
                                div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-4 text-center text-[12px] text-beet-text-tertiary",
                                    "No public household Jams running right now."
                                }
                            } else {
                                div { class: "space-y-1.5 max-h-56 overflow-y-auto studio-scrollbar",
                                    for summary in active_jams.iter() {
                                        {
                                            let code_join = summary.code.clone();
                                            let now_playing_label = match (
                                                summary.current_track_title.as_deref(),
                                                summary.current_track_artist.as_deref(),
                                            ) {
                                                (Some(t), Some(a)) => format!("{t} · {a}"),
                                                (Some(t), None) => t.to_string(),
                                                _ => "Waiting for tracks".to_string(),
                                            };
                                            rsx! {
                                                div {
                                                    key: "active-jam-{summary.room_id}",
                                                    class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle",
                                                    div { class: "min-w-0 flex-1",
                                                        div { class: "flex items-center gap-2",
                                                            span { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                                "{summary.host_username}'s Jam"
                                                            }
                                                            span { class: "tabular-nums-mono text-[10px] px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high text-beet-text-secondary",
                                                                "{summary.code}"
                                                            }
                                                            span { class: "text-[11px] text-beet-text-tertiary",
                                                                "{summary.member_count} listening"
                                                            }
                                                        }
                                                        p { class: "text-[11px] text-beet-text-secondary truncate mt-0.5",
                                                            "{now_playing_label}"
                                                        }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        disabled: offline_only,
                                                        class: "h-8 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 cursor-pointer shrink-0",
                                                        onclick: move |_| studio.join_jam_room(auth, player, code_join.clone()),
                                                        "Join"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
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
    fn jam_stream_url_percent_encodes_ids() {
        assert_eq!(
            jam_stream_url("room-1", "song 1"),
            "/api/jam/room-1/stream/song%201"
        );
    }

    #[test]
    fn rtt_clock_offset_and_target_pos_calculation() {
        let (rtt, offset) = compute_clock_offset_sample(1000, 2050, 1100);
        assert_eq!(rtt, 100);
        assert_eq!(offset, 1000);

        let mut best_rtt = i64::MAX;
        let smoothed = smooth_clock_offset(0, &mut best_rtt, rtt, offset);
        assert_eq!(smoothed, 1000);
        assert_eq!(best_rtt, 100);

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

    #[test]
    fn host_detection_and_track_conversions_work() {
        let room = sample_room();
        assert!(is_user_jam_host(&room, Some("u1"), None));
        assert!(!is_user_jam_host(&room, Some("u2"), None));
        assert!(is_user_jam_host(&room, None, Some("TODD")));

        let pt = jam_item_to_player_track(&room.queue[0], Some(&room.room_id));
        assert_eq!(pt.id, "s1");
        assert_eq!(pt.cover_art_url.as_deref(), Some("/api/cover-art/s1"));
        assert_eq!(pt.reason_label.as_deref(), Some("Added by todd"));

        let input = player_track_to_jam_input(&pt);
        assert_eq!(input.song_id, "s1");
        assert_eq!(input.cover_art_url.as_deref(), Some("/api/cover-art/s1"));
    }
}

