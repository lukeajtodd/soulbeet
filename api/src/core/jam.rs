//! Collaborative multi-user listening rooms ("Soulbeet Jams").
//!
//! `JamHub` manages ephemeral in-memory listening rooms (`JAM_HUB`), 6-character unambiguous
//! join codes, shared bounded queues with per-item attribution (`added_by_user_id`),
//! host/guest permissions, authoritative playback state, and live `broadcast` event fanout.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Once};
use std::time::Duration;

use shared::jam::{
    JamClientMessage, JamMember, JamPlaybackAction, JamPlaybackState, JamQueueItem,
    JamQueueItemInput, JamRole, JamRoomSnapshot, JamServerEvent, JamSummary,
};
use tokio::sync::{broadcast, RwLock};
use tracing::{debug, info};

use crate::auth::UserId;

pub const MAX_QUEUE_ITEMS: usize = 200;
const MAX_MEMBERS_PER_ROOM: usize = 64;
const MAX_STRING_CHARS: usize = 256;
const CODE_LEN: usize = 6;
/// Excludes visually ambiguous characters (`0/O`, `1/I/L`).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

pub const IDLE_ROOM_TIMEOUT_MS: i64 = 30 * 60 * 1000;
const IDLE_PRUNE_INTERVAL: Duration = Duration::from_secs(60);

/// Global Jam hub shared across HTTP, WebSocket, and stream proxy handlers.
pub static JAM_HUB: LazyLock<JamHub> = LazyLock::new(JamHub::new);

static PRUNE_STARTED: Once = Once::new();

/// Spawns the periodic background task that closes Jam rooms left idle without an active host.
pub fn start_prune_task() {
    PRUNE_STARTED.call_once(|| {
        tokio::spawn(async {
            let mut interval = tokio::time::interval(IDLE_PRUNE_INTERVAL);
            loop {
                interval.tick().await;
                let closed = JAM_HUB.prune_idle(IDLE_ROOM_TIMEOUT_MS).await;
                if closed > 0 {
                    info!("Pruned {closed} idle Jam room(s)");
                }
            }
        });
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JamError {
    RoomNotFound,
    NotMember,
    Forbidden(String),
    RoomFull,
    QueueFull,
    QueueItemNotFound,
    InvalidInput(String),
}

impl std::fmt::Display for JamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RoomNotFound => f.write_str("Jam room not found"),
            Self::NotMember => f.write_str("You are not a member of this Jam room"),
            Self::Forbidden(msg) => f.write_str(msg),
            Self::RoomFull => f.write_str("Jam room is full"),
            Self::QueueFull => write!(f, "Jam queue is full (max {MAX_QUEUE_ITEMS} tracks)"),
            Self::QueueItemNotFound => f.write_str("Queue item not found"),
            Self::InvalidInput(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for JamError {}

#[derive(Debug, Clone)]
pub(crate) enum JamEnvelope {
    Broadcast(JamServerEvent),
    Targeted {
        user_id: String,
        conn_id: Option<u64>,
        event: JamServerEvent,
    },
    DisconnectUser {
        user_id: String,
    },
}

fn cap_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

fn generate_join_code(existing: &HashMap<String, String>) -> String {
    loop {
        let mut code = String::with_capacity(CODE_LEN);
        for _ in 0..CODE_LEN {
            let idx = (rand::random::<u32>() as usize) % CODE_ALPHABET.len();
            code.push(CODE_ALPHABET[idx] as char);
        }
        if !existing.contains_key(&code) {
            return code;
        }
    }
}

struct JamRoomState {
    room_id: String,
    code: String,
    host_user_id: String,
    is_public: bool,
    guests_can_control: bool,
    members: Vec<JamMember>,
    queue: Vec<JamQueueItem>,
    playback: JamPlaybackState,
    sender: broadcast::Sender<JamEnvelope>,
    ws_conns: HashMap<String, HashSet<u64>>,
    created_at_ms: i64,
    last_activity_ms: i64,
    host_last_seen_ms: i64,
}

impl JamRoomState {
    fn snapshot(&self) -> JamRoomSnapshot {
        JamRoomSnapshot {
            room_id: self.room_id.clone(),
            code: self.code.clone(),
            host_user_id: self.host_user_id.clone(),
            is_public: self.is_public,
            guests_can_control: self.guests_can_control,
            members: self.members.clone(),
            queue: self.queue.clone(),
            playback: self.playback.clone(),
        }
    }

    fn summary(&self) -> JamSummary {
        let host_username = self
            .members
            .iter()
            .find(|m| m.user_id == self.host_user_id)
            .map(|m| m.username.clone())
            .unwrap_or_default();
        let current = self.queue.get(self.playback.current_index);
        JamSummary {
            room_id: self.room_id.clone(),
            code: self.code.clone(),
            host_username,
            member_count: self.members.len(),
            current_track_title: current.map(|t| t.title.clone()),
            current_track_artist: current.map(|t| t.artist.clone()),
            is_public: self.is_public,
        }
    }

    fn member(&self, user_id: &str) -> Option<&JamMember> {
        self.members.iter().find(|m| m.user_id == user_id)
    }

    fn member_mut(&mut self, user_id: &str) -> Option<&mut JamMember> {
        self.members.iter_mut().find(|m| m.user_id == user_id)
    }

    fn is_host(&self, user_id: &str) -> bool {
        self.host_user_id == user_id
    }

    fn total_ws_conns(&self) -> usize {
        self.ws_conns.values().map(HashSet::len).sum()
    }

    fn host_ws_conns(&self) -> usize {
        self.ws_conns
            .get(&self.host_user_id)
            .map_or(0, HashSet::len)
    }

    fn touch(&mut self, user_id: &str, now_ms: i64) {
        self.last_activity_ms = now_ms;
        if self.is_host(user_id) {
            self.host_last_seen_ms = now_ms;
        }
    }

    fn broadcast(&self, event: JamServerEvent) {
        let _ = self.sender.send(JamEnvelope::Broadcast(event));
    }

    fn send_to_conn(&self, user_id: &str, conn_id: u64, event: JamServerEvent) {
        let _ = self.sender.send(JamEnvelope::Targeted {
            user_id: user_id.to_string(),
            conn_id: Some(conn_id),
            event,
        });
    }

    fn disconnect_user(&self, user_id: &str) {
        let _ = self.sender.send(JamEnvelope::DisconnectUser {
            user_id: user_id.to_string(),
        });
    }
}

#[derive(Default)]
struct JamHubInner {
    rooms: HashMap<String, JamRoomState>,
    code_to_room_id: HashMap<String, String>,
}

pub struct JamHub {
    inner: RwLock<JamHubInner>,
    next_conn_id: AtomicU64,
}

impl Default for JamHub {
    fn default() -> Self {
        Self::new()
    }
}

impl JamHub {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(JamHubInner::default()),
            next_conn_id: AtomicU64::new(1),
        }
    }

    fn now_ms() -> i64 {
        chrono::Utc::now().timestamp_millis()
    }

    /// Creates a new Jam room with the caller as `Host` and returns its initial snapshot.
    pub async fn create_room(
        &self,
        host_user_id: &UserId,
        host_username: &str,
        is_public: bool,
        guests_can_control: bool,
    ) -> JamRoomSnapshot {
        let now_ms = Self::now_ms();
        let room_id = uuid::Uuid::new_v4().to_string();
        let username = {
            let capped = cap_chars(host_username, MAX_STRING_CHARS);
            if capped.is_empty() {
                host_user_id.as_str().to_string()
            } else {
                capped
            }
        };

        let mut inner = self.inner.write().await;
        let code = generate_join_code(&inner.code_to_room_id);
        let (sender, _) = broadcast::channel(128);

        let host = JamMember {
            user_id: host_user_id.as_str().to_string(),
            username,
            role: JamRole::Host,
            listening_locally: false,
        };

        let room = JamRoomState {
            room_id: room_id.clone(),
            code: code.clone(),
            host_user_id: host_user_id.as_str().to_string(),
            is_public,
            guests_can_control,
            members: vec![host],
            queue: Vec::new(),
            playback: JamPlaybackState {
                current_index: 0,
                is_playing: false,
                position_ms: 0,
                server_time_ms: now_ms,
            },
            sender,
            ws_conns: HashMap::new(),
            created_at_ms: now_ms,
            last_activity_ms: now_ms,
            host_last_seen_ms: now_ms,
        };

        let snapshot = room.snapshot();
        inner.code_to_room_id.insert(code, room_id.clone());
        inner.rooms.insert(room_id, room);
        snapshot
    }

    /// Lists active public household Jam rooms.
    pub async fn list_active_public(&self) -> Vec<JamSummary> {
        let inner = self.inner.read().await;
        let mut list: Vec<(i64, JamSummary)> = inner
            .rooms
            .values()
            .filter(|room| room.is_public)
            .map(|room| (room.created_at_ms, room.summary()))
            .collect();
        list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.room_id.cmp(&b.1.room_id)));
        list.into_iter().map(|(_, summary)| summary).collect()
    }

    /// Joins an active room by either its 6-character join code (case-insensitive) or `room_id`.
    /// Idempotent if the user is already a member.
    pub async fn join_room(
        &self,
        code_or_room_id: &str,
        user_id: &UserId,
        username: &str,
    ) -> Result<JamRoomSnapshot, JamError> {
        let key = code_or_room_id.trim();
        if key.is_empty() {
            return Err(JamError::RoomNotFound);
        }

        let now_ms = Self::now_ms();
        let clean_username = {
            let capped = cap_chars(username, MAX_STRING_CHARS);
            if capped.is_empty() {
                user_id.as_str().to_string()
            } else {
                capped
            }
        };

        let mut inner = self.inner.write().await;
        let room_id = if inner.rooms.contains_key(key) {
            key.to_string()
        } else {
            let upper = key.to_ascii_uppercase();
            inner
                .code_to_room_id
                .get(&upper)
                .cloned()
                .ok_or(JamError::RoomNotFound)?
        };

        let room = inner
            .rooms
            .get_mut(&room_id)
            .ok_or(JamError::RoomNotFound)?;
        room.touch(user_id.as_str(), now_ms);

        if let Some(existing) = room.member_mut(user_id.as_str()) {
            existing.username = clean_username;
            return Ok(room.snapshot());
        }

        if room.members.len() >= MAX_MEMBERS_PER_ROOM {
            return Err(JamError::RoomFull);
        }

        let member = JamMember {
            user_id: user_id.as_str().to_string(),
            username: clean_username,
            role: JamRole::Guest,
            listening_locally: false,
        };
        room.members.push(member.clone());
        room.broadcast(JamServerEvent::MemberJoined(member));

        Ok(room.snapshot())
    }

    /// Removes `user_id` from `room_id`.
    /// If the host leaves and other members remain, transfers host role to the earliest-joined
    /// remaining member and broadcasts an updated `RoomSnapshot`. If no members remain, closes
    /// and removes the room.
    pub async fn leave_room(&self, room_id: &str, user_id: &UserId) -> Result<(), JamError> {
        let now_ms = Self::now_ms();
        let mut inner = self.inner.write().await;
        let room = inner
            .rooms
            .get_mut(room_id)
            .ok_or(JamError::RoomNotFound)?;

        let Some(pos) = room
            .members
            .iter()
            .position(|m| m.user_id == user_id.as_str())
        else {
            return Err(JamError::NotMember);
        };

        let was_host = room.is_host(user_id.as_str());
        room.members.remove(pos);
        room.ws_conns.remove(user_id.as_str());
        room.disconnect_user(user_id.as_str());
        room.last_activity_ms = now_ms;

        if room.members.is_empty() {
            room.broadcast(JamServerEvent::RoomClosed {
                reason: "Host left and room is empty".to_string(),
            });
            let code = room.code.clone();
            inner.rooms.remove(room_id);
            inner.code_to_room_id.remove(&code);
            return Ok(());
        }

        room.broadcast(JamServerEvent::MemberLeft {
            user_id: user_id.as_str().to_string(),
        });

        if was_host {
            let new_host_id = room.members[0].user_id.clone();
            room.members[0].role = JamRole::Host;
            room.host_user_id = new_host_id;
            room.host_last_seen_ms = now_ms;
            room.broadcast(JamServerEvent::RoomSnapshot(room.snapshot()));
        }

        Ok(())
    }

    /// Ends `room_id` immediately (host only), broadcasting `RoomClosed` to all connected clients.
    pub async fn end_room(&self, room_id: &str, user_id: &UserId) -> Result<(), JamError> {
        let mut inner = self.inner.write().await;
        let room = inner.rooms.get(room_id).ok_or(JamError::RoomNotFound)?;
        if !room.is_host(user_id.as_str()) {
            return Err(JamError::Forbidden(
                "Only the host can end this Jam".to_string(),
            ));
        }

        let code = room.code.clone();
        room.broadcast(JamServerEvent::RoomClosed {
            reason: "Host ended the Jam".to_string(),
        });
        inner.rooms.remove(room_id);
        inner.code_to_room_id.remove(&code);
        Ok(())
    }

    /// Checks whether `user_id` is currently a member of `room_id`.
    pub async fn check_member(&self, room_id: &str, user_id: &UserId) -> Result<(), JamError> {
        let inner = self.inner.read().await;
        let room = inner.rooms.get(room_id).ok_or(JamError::RoomNotFound)?;
        if room.member(user_id.as_str()).is_none() {
            return Err(JamError::NotMember);
        }
        Ok(())
    }

    /// Registers a live WebSocket connection for an existing room member and returns
    /// `(conn_id, initial_snapshot, broadcast_rx)`.
    pub(crate) async fn attach_ws(
        &self,
        room_id: &str,
        user_id: &UserId,
    ) -> Result<(u64, JamRoomSnapshot, broadcast::Receiver<JamEnvelope>), JamError> {
        let now_ms = Self::now_ms();
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let mut inner = self.inner.write().await;
        let room = inner
            .rooms
            .get_mut(room_id)
            .ok_or(JamError::RoomNotFound)?;
        if room.member(user_id.as_str()).is_none() {
            return Err(JamError::NotMember);
        }

        room.touch(user_id.as_str(), now_ms);
        room.ws_conns
            .entry(user_id.as_str().to_string())
            .or_default()
            .insert(conn_id);
        let snapshot = room.snapshot();
        let rx = room.sender.subscribe();
        Ok((conn_id, snapshot, rx))
    }

    /// Detaches a WebSocket connection on socket close without removing room membership
    /// (allowing page refreshes and mobile network reconnects).
    pub(crate) async fn detach_ws(&self, room_id: &str, user_id: &UserId, conn_id: u64) {
        let now_ms = Self::now_ms();
        let mut inner = self.inner.write().await;
        let Some(room) = inner.rooms.get_mut(room_id) else {
            return;
        };
        if let Some(conns) = room.ws_conns.get_mut(user_id.as_str()) {
            conns.remove(&conn_id);
            if conns.is_empty() {
                room.ws_conns.remove(user_id.as_str());
            }
        }
        if room.is_host(user_id.as_str()) {
            room.host_last_seen_ms = now_ms;
        }
    }

    /// Refreshes keepalive timestamps and returns the current `JamRoomSnapshot` if `user_id`
    /// is still a member of `room_id`.
    pub async fn keepalive_snapshot(
        &self,
        room_id: &str,
        user_id: &UserId,
    ) -> Option<JamRoomSnapshot> {
        let now_ms = Self::now_ms();
        let mut inner = self.inner.write().await;
        let room = inner.rooms.get_mut(room_id)?;
        room.member(user_id.as_str())?;
        if room.is_host(user_id.as_str()) {
            room.host_last_seen_ms = now_ms;
        }
        Some(room.snapshot())
    }

    /// Returns the current `JamRoomSnapshot` if `user_id` is a member of `room_id`.
    pub async fn room_snapshot(&self, room_id: &str, user_id: &UserId) -> Option<JamRoomSnapshot> {
        let inner = self.inner.read().await;
        let room = inner.rooms.get(room_id)?;
        room.member(user_id.as_str())?;
        Some(room.snapshot())
    }

    /// Processes a `JamClientMessage` from `user_id` on `conn_id` inside `room_id`.
    pub async fn handle_message(
        &self,
        room_id: &str,
        user_id: &UserId,
        conn_id: u64,
        msg: JamClientMessage,
    ) -> Result<(), JamError> {
        let now_ms = Self::now_ms();
        let mut inner = self.inner.write().await;
        let room = inner
            .rooms
            .get_mut(room_id)
            .ok_or(JamError::RoomNotFound)?;
        let Some(member) = room.member(user_id.as_str()).cloned() else {
            return Err(JamError::NotMember);
        };
        room.touch(user_id.as_str(), now_ms);

        match msg {
            JamClientMessage::Ping { client_ts_ms } => {
                room.send_to_conn(
                    user_id.as_str(),
                    conn_id,
                    JamServerEvent::Pong {
                        client_ts_ms,
                        server_ts_ms: now_ms,
                    },
                );
                Ok(())
            }
            JamClientMessage::QueueAdd { item } => Self::apply_queue_add(room, &member, item),
            JamClientMessage::QueueRemove { item_id } => {
                Self::apply_queue_remove(room, &member, &item_id, now_ms)
            }
            JamClientMessage::QueueReorder {
                from_index,
                to_index,
            } => Self::apply_queue_reorder(room, &member, from_index, to_index, now_ms),
            JamClientMessage::PlaybackControl { action } => {
                Self::apply_playback_control(room, &member, action, now_ms)
            }
            JamClientMessage::HostStateSync {
                current_index,
                is_playing,
                position_ms,
            } => Self::apply_host_state_sync(
                room,
                &member,
                current_index,
                is_playing,
                position_ms,
                now_ms,
            ),
            JamClientMessage::SetListeningLocally { enabled } => {
                if let Some(m) = room.member_mut(user_id.as_str()) {
                    m.listening_locally = enabled;
                }
                room.broadcast(JamServerEvent::RoomSnapshot(room.snapshot()));
                Ok(())
            }
            JamClientMessage::SetGuestsCanControl { enabled } => {
                if member.role != JamRole::Host {
                    return Err(JamError::Forbidden(
                        "Only the host can change guest playback permissions".to_string(),
                    ));
                }
                room.guests_can_control = enabled;
                room.broadcast(JamServerEvent::RoomSnapshot(room.snapshot()));
                Ok(())
            }
        }
    }

    fn apply_queue_add(
        room: &mut JamRoomState,
        member: &JamMember,
        input: JamQueueItemInput,
    ) -> Result<(), JamError> {
        if room.queue.len() >= MAX_QUEUE_ITEMS {
            return Err(JamError::QueueFull);
        }
        let song_id = cap_chars(&input.song_id, MAX_STRING_CHARS);
        let title = cap_chars(&input.title, MAX_STRING_CHARS);
        if song_id.is_empty() || title.is_empty() {
            return Err(JamError::InvalidInput(
                "Track song_id and title cannot be empty".to_string(),
            ));
        }

        let item = JamQueueItem {
            id: uuid::Uuid::new_v4().to_string(),
            song_id,
            title,
            artist: cap_chars(&input.artist, MAX_STRING_CHARS),
            album: cap_chars(&input.album, MAX_STRING_CHARS),
            duration_secs: input.duration_secs,
            cover_art_url: input
                .cover_art_url
                .map(|u| cap_chars(&u, 512))
                .filter(|u| !u.is_empty()),
            added_by_user_id: member.user_id.clone(),
            added_by_username: member.username.clone(),
        };

        room.queue.push(item);
        room.broadcast(JamServerEvent::QueueUpdated {
            queue: room.queue.clone(),
        });
        Ok(())
    }

    fn apply_queue_remove(
        room: &mut JamRoomState,
        member: &JamMember,
        item_id: &str,
        now_ms: i64,
    ) -> Result<(), JamError> {
        let Some(idx) = room.queue.iter().position(|item| item.id == item_id) else {
            return Err(JamError::QueueItemNotFound);
        };

        let can_remove =
            member.role == JamRole::Host || room.queue[idx].added_by_user_id == member.user_id;
        if !can_remove {
            return Err(JamError::Forbidden(
                "Guests can only remove tracks they added".to_string(),
            ));
        }

        room.queue.remove(idx);

        let mut playback_changed = false;
        if room.queue.is_empty() {
            if room.playback.current_index != 0
                || room.playback.is_playing
                || room.playback.position_ms != 0
            {
                room.playback.current_index = 0;
                room.playback.is_playing = false;
                room.playback.position_ms = 0;
                room.playback.server_time_ms = now_ms;
                playback_changed = true;
            }
        } else if idx < room.playback.current_index {
            room.playback.current_index -= 1;
            room.playback.server_time_ms = now_ms;
            playback_changed = true;
        } else if idx == room.playback.current_index {
            if room.playback.current_index >= room.queue.len() {
                room.playback.current_index = room.queue.len() - 1;
            }
            room.playback.position_ms = 0;
            room.playback.server_time_ms = now_ms;
            playback_changed = true;
        }

        room.broadcast(JamServerEvent::QueueUpdated {
            queue: room.queue.clone(),
        });
        if playback_changed {
            room.broadcast(JamServerEvent::PlaybackUpdated(room.playback.clone()));
        }
        Ok(())
    }

    fn apply_queue_reorder(
        room: &mut JamRoomState,
        member: &JamMember,
        from_index: usize,
        to_index: usize,
        now_ms: i64,
    ) -> Result<(), JamError> {
        if member.role != JamRole::Host {
            return Err(JamError::Forbidden(
                "Only the host can reorder the Jam queue".to_string(),
            ));
        }
        if from_index >= room.queue.len() || to_index >= room.queue.len() {
            return Err(JamError::InvalidInput(
                "Queue reorder index out of bounds".to_string(),
            ));
        }
        if from_index == to_index {
            return Ok(());
        }

        let item = room.queue.remove(from_index);
        room.queue.insert(to_index, item);

        let cur = room.playback.current_index;
        let new_cur = if cur == from_index {
            to_index
        } else if from_index < cur && cur <= to_index {
            cur - 1
        } else if to_index <= cur && cur < from_index {
            cur + 1
        } else {
            cur
        };

        let playback_changed = new_cur != cur;
        if playback_changed {
            room.playback.current_index = new_cur;
            room.playback.server_time_ms = now_ms;
        }

        room.broadcast(JamServerEvent::QueueUpdated {
            queue: room.queue.clone(),
        });
        if playback_changed {
            room.broadcast(JamServerEvent::PlaybackUpdated(room.playback.clone()));
        }
        Ok(())
    }

    fn apply_playback_control(
        room: &mut JamRoomState,
        member: &JamMember,
        action: JamPlaybackAction,
        now_ms: i64,
    ) -> Result<(), JamError> {
        if member.role != JamRole::Host && !room.guests_can_control {
            return Err(JamError::Forbidden(
                "Host has restricted playback controls".to_string(),
            ));
        }

        let effective_pos = if room.playback.is_playing {
            let elapsed = (now_ms - room.playback.server_time_ms).max(0) as u64;
            room.playback.position_ms.saturating_add(elapsed)
        } else {
            room.playback.position_ms
        };

        match action {
            JamPlaybackAction::Play => {
                if room.queue.is_empty() {
                    return Err(JamError::InvalidInput("Queue is empty".to_string()));
                }
                if room.playback.current_index >= room.queue.len() {
                    room.playback.current_index = 0;
                }
                room.playback.is_playing = true;
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::Pause => {
                room.playback.position_ms = effective_pos;
                room.playback.is_playing = false;
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::TogglePlay => {
                if room.playback.is_playing {
                    room.playback.position_ms = effective_pos;
                    room.playback.is_playing = false;
                } else {
                    if room.queue.is_empty() {
                        return Err(JamError::InvalidInput("Queue is empty".to_string()));
                    }
                    if room.playback.current_index >= room.queue.len() {
                        room.playback.current_index = 0;
                    }
                    room.playback.is_playing = true;
                }
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::Next => {
                if room.queue.is_empty() {
                    room.playback.current_index = 0;
                    room.playback.is_playing = false;
                    room.playback.position_ms = 0;
                } else if room.playback.current_index + 1 < room.queue.len() {
                    room.playback.current_index += 1;
                    room.playback.position_ms = 0;
                } else {
                    room.playback.is_playing = false;
                    room.playback.position_ms = 0;
                }
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::Previous => {
                if room.queue.is_empty() {
                    room.playback.current_index = 0;
                    room.playback.is_playing = false;
                    room.playback.position_ms = 0;
                } else if effective_pos > 3_000 || room.playback.current_index == 0 {
                    room.playback.position_ms = 0;
                } else {
                    room.playback.current_index -= 1;
                    room.playback.position_ms = 0;
                }
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::Seek { position_ms } => {
                room.playback.position_ms = position_ms;
                room.playback.server_time_ms = now_ms;
            }
            JamPlaybackAction::JumpTo { index } => {
                if index >= room.queue.len() {
                    return Err(JamError::InvalidInput(
                        "Queue index out of bounds".to_string(),
                    ));
                }
                room.playback.current_index = index;
                room.playback.position_ms = 0;
                room.playback.server_time_ms = now_ms;
            }
        }

        room.broadcast(JamServerEvent::PlaybackUpdated(room.playback.clone()));
        Ok(())
    }

    fn apply_host_state_sync(
        room: &mut JamRoomState,
        member: &JamMember,
        current_index: usize,
        is_playing: bool,
        position_ms: u64,
        now_ms: i64,
    ) -> Result<(), JamError> {
        if member.role != JamRole::Host {
            return Err(JamError::Forbidden(
                "Only the host can publish HostStateSync".to_string(),
            ));
        }

        if room.queue.is_empty() {
            room.playback = JamPlaybackState {
                current_index: 0,
                is_playing: false,
                position_ms: 0,
                server_time_ms: now_ms,
            };
        } else {
            let clamped_index = current_index.min(room.queue.len() - 1);
            room.playback = JamPlaybackState {
                current_index: clamped_index,
                is_playing,
                position_ms,
                server_time_ms: now_ms,
            };
        }

        room.broadcast(JamServerEvent::PlaybackUpdated(room.playback.clone()));
        Ok(())
    }

    /// Resolves ordered credential owner candidates for streaming `song_id` inside `room_id`:
    /// 1. `added_by_user_id` of the queued track matching `song_id` (preferring the current track)
    /// 2. `host_user_id`
    /// 3. `caller`
    ///
    /// Rejects non-members (`JamError::NotMember`) and missing rooms (`JamError::RoomNotFound`).
    pub async fn stream_candidates(
        &self,
        room_id: &str,
        caller: &UserId,
        song_id: &str,
    ) -> Result<Vec<UserId>, JamError> {
        let now_ms = Self::now_ms();
        let mut inner = self.inner.write().await;
        let room = inner
            .rooms
            .get_mut(room_id)
            .ok_or(JamError::RoomNotFound)?;
        if room.member(caller.as_str()).is_none() {
            return Err(JamError::NotMember);
        }
        room.touch(caller.as_str(), now_ms);

        let owner_id = room
            .queue
            .get(room.playback.current_index)
            .filter(|item| item.song_id == song_id)
            .or_else(|| room.queue.iter().find(|item| item.song_id == song_id))
            .map(|item| item.added_by_user_id.clone());

        let mut candidates: Vec<UserId> = Vec::with_capacity(3);
        let mut push_unique = |id: &str| {
            if !id.is_empty() && !candidates.iter().any(|c| c.as_str() == id) {
                candidates.push(UserId::new(id));
            }
        };

        if let Some(ref owner) = owner_id {
            push_unique(owner);
        }
        push_unique(&room.host_user_id);
        push_unique(caller.as_str());

        Ok(candidates)
    }

    /// Closes and removes rooms that have had no active connections or no active host beyond
    /// `max_idle_ms`. Returns the number of rooms closed.
    pub async fn prune_idle(&self, max_idle_ms: i64) -> usize {
        self.prune_idle_at(Self::now_ms(), max_idle_ms).await
    }

    pub(crate) async fn prune_idle_at(&self, now_ms: i64, max_idle_ms: i64) -> usize {
        let mut inner = self.inner.write().await;
        let stale_ids: Vec<(String, String)> = inner
            .rooms
            .iter()
            .filter(|(_, room)| {
                let no_ws_idle = room.total_ws_conns() == 0
                    && now_ms.saturating_sub(room.last_activity_ms) >= max_idle_ms;
                let no_host_idle = room.host_ws_conns() == 0
                    && now_ms.saturating_sub(room.host_last_seen_ms) >= max_idle_ms;
                no_ws_idle || no_host_idle
            })
            .map(|(id, room)| (id.clone(), room.code.clone()))
            .collect();

        let count = stale_ids.len();
        for (room_id, code) in stale_ids {
            if let Some(room) = inner.rooms.remove(&room_id) {
                debug!("Closing idle Jam room {} ({})", room_id, code);
                room.broadcast(JamServerEvent::RoomClosed {
                    reason: "Jam closed due to inactivity".to_string(),
                });
            }
            inner.code_to_room_id.remove(&code);
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid(id: &str) -> UserId {
        UserId::new(id)
    }

    fn track(song_id: &str, title: &str) -> JamQueueItemInput {
        JamQueueItemInput {
            song_id: song_id.to_string(),
            title: title.to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            duration_secs: Some(200),
            cover_art_url: None,
        }
    }

    fn drain_broadcasts(rx: &mut broadcast::Receiver<JamEnvelope>) -> Vec<JamServerEvent> {
        let mut events = Vec::new();
        while let Ok(env) = rx.try_recv() {
            if let JamEnvelope::Broadcast(ev) = env {
                events.push(ev);
            }
        }
        events
    }

    #[tokio::test]
    async fn room_lifecycle_code_lookup_and_public_listing() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let guest = uid("u-eva");

        let created = hub.create_room(&host, "todd", true, true).await;
        assert_eq!(created.code.len(), 6);
        assert!(created
            .code
            .bytes()
            .all(|b| CODE_ALPHABET.contains(&b)));
        assert_eq!(created.host_user_id, "u-todd");
        assert!(created.is_public);
        assert!(created.guests_can_control);
        assert_eq!(created.members.len(), 1);
        assert_eq!(created.members[0].role, JamRole::Host);

        // Private room should not appear in public active list.
        let priv_host = uid("u-luke");
        let priv_room = hub.create_room(&priv_host, "luke", false, false).await;
        let active = hub.list_active_public().await;
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].room_id, created.room_id);
        assert_eq!(active[0].code, created.code);
        assert_eq!(active[0].host_username, "todd");

        // Join by lowercase code works.
        let joined = hub
            .join_room(&created.code.to_lowercase(), &guest, "eva")
            .await
            .unwrap();
        assert_eq!(joined.room_id, created.room_id);
        assert_eq!(joined.members.len(), 2);
        assert_eq!(joined.members[1].role, JamRole::Guest);

        // Re-joining same room is idempotent.
        let rejoined = hub
            .join_room(&created.room_id, &guest, "eva")
            .await
            .unwrap();
        assert_eq!(rejoined.members.len(), 2);

        // Guest cannot end room; host can.
        assert!(matches!(
            hub.end_room(&created.room_id, &guest).await,
            Err(JamError::Forbidden(_))
        ));
        hub.end_room(&created.room_id, &host).await.unwrap();
        assert!(matches!(
            hub.join_room(&created.code, &guest, "eva").await,
            Err(JamError::RoomNotFound)
        ));

        // Leave private room when empty closes it.
        hub.leave_room(&priv_room.room_id, &priv_host).await.unwrap();
        assert!(matches!(
            hub.check_member(&priv_room.room_id, &priv_host).await,
            Err(JamError::RoomNotFound)
        ));
    }

    #[tokio::test]
    async fn host_leave_transfers_host_to_remaining_guest() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let guest1 = uid("u-eva");
        let guest2 = uid("u-john");

        let room = hub.create_room(&host, "todd", true, true).await;
        hub.join_room(&room.code, &guest1, "eva").await.unwrap();
        hub.join_room(&room.code, &guest2, "john").await.unwrap();

        let (_conn, _snap, mut rx) = hub.attach_ws(&room.room_id, &guest1).await.unwrap();
        hub.leave_room(&room.room_id, &host).await.unwrap();

        let events = drain_broadcasts(&mut rx);
        assert!(events.iter().any(|e| matches!(
            e,
            JamServerEvent::MemberLeft { user_id } if user_id == "u-todd"
        )));
        let updated = hub.room_snapshot(&room.room_id, &guest1).await.unwrap();
        assert_eq!(updated.host_user_id, "u-eva");
        assert_eq!(updated.members[0].role, JamRole::Host);
        assert_eq!(updated.members[1].role, JamRole::Guest);
    }

    #[tokio::test]
    async fn host_vs_guest_permissions_and_queue_operations() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let eva = uid("u-eva");
        let john = uid("u-john");

        let room = hub.create_room(&host, "todd", true, false).await;
        hub.join_room(&room.code, &eva, "eva").await.unwrap();
        hub.join_room(&room.code, &john, "john").await.unwrap();

        let (host_conn, _, mut host_rx) = hub.attach_ws(&room.room_id, &host).await.unwrap();
        let (eva_conn, _, _) = hub.attach_ws(&room.room_id, &eva).await.unwrap();
        let (john_conn, _, _) = hub.attach_ws(&room.room_id, &john).await.unwrap();

        // Guests can always add tracks.
        hub.handle_message(
            &room.room_id,
            &eva,
            eva_conn,
            JamClientMessage::QueueAdd {
                item: track("song-eva", "Eva Song"),
            },
        )
        .await
        .unwrap();
        hub.handle_message(
            &room.room_id,
            &john,
            john_conn,
            JamClientMessage::QueueAdd {
                item: track("song-john", "John Song"),
            },
        )
        .await
        .unwrap();
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::QueueAdd {
                item: track("song-host", "Host Song"),
            },
        )
        .await
        .unwrap();

        let snap = hub.room_snapshot(&room.room_id, &host).await.unwrap();
        assert_eq!(snap.queue.len(), 3);
        let eva_item_id = snap.queue[0].id.clone();
        let john_item_id = snap.queue[1].id.clone();

        // Guest cannot remove another user's track, but can remove their own.
        assert!(matches!(
            hub.handle_message(
                &room.room_id,
                &eva,
                eva_conn,
                JamClientMessage::QueueRemove {
                    item_id: john_item_id.clone()
                }
            )
            .await,
            Err(JamError::Forbidden(_))
        ));

        // Guest cannot reorder queue; host can, and current_index follows the playing track.
        assert!(matches!(
            hub.handle_message(
                &room.room_id,
                &eva,
                eva_conn,
                JamClientMessage::QueueReorder {
                    from_index: 2,
                    to_index: 0
                }
            )
            .await,
            Err(JamError::Forbidden(_))
        ));

        // Playback starts on index 0 (Eva Song), then host moves index 0 -> index 2.
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::HostStateSync {
                current_index: 0,
                is_playing: true,
                position_ms: 1500,
            },
        )
        .await
        .unwrap();
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::QueueReorder {
                from_index: 0,
                to_index: 2,
            },
        )
        .await
        .unwrap();
        let snap = hub.room_snapshot(&room.room_id, &host).await.unwrap();
        assert_eq!(snap.queue[2].id, eva_item_id);
        assert_eq!(snap.playback.current_index, 2);

        // Guest cannot run playback controls when guests_can_control = false.
        assert!(matches!(
            hub.handle_message(
                &room.room_id,
                &eva,
                eva_conn,
                JamClientMessage::PlaybackControl {
                    action: JamPlaybackAction::Pause
                }
            )
            .await,
            Err(JamError::Forbidden(_))
        ));

        // Guest cannot toggle SetGuestsCanControl or send HostStateSync.
        assert!(matches!(
            hub.handle_message(
                &room.room_id,
                &eva,
                eva_conn,
                JamClientMessage::SetGuestsCanControl { enabled: true }
            )
            .await,
            Err(JamError::Forbidden(_))
        ));
        assert!(matches!(
            hub.handle_message(
                &room.room_id,
                &eva,
                eva_conn,
                JamClientMessage::HostStateSync {
                    current_index: 0,
                    is_playing: false,
                    position_ms: 0
                }
            )
            .await,
            Err(JamError::Forbidden(_))
        ));

        // Host enables guests_can_control -> guest can now pause.
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::SetGuestsCanControl { enabled: true },
        )
        .await
        .unwrap();
        hub.handle_message(
            &room.room_id,
            &eva,
            eva_conn,
            JamClientMessage::PlaybackControl {
                action: JamPlaybackAction::Pause,
            },
        )
        .await
        .unwrap();
        let snap = hub.room_snapshot(&room.room_id, &host).await.unwrap();
        assert!(!snap.playback.is_playing);

        // Eva removes her own track (currently playing at index 2 -> index clamps to 1).
        hub.handle_message(
            &room.room_id,
            &eva,
            eva_conn,
            JamClientMessage::QueueRemove {
                item_id: eva_item_id,
            },
        )
        .await
        .unwrap();
        let snap = hub.room_snapshot(&room.room_id, &host).await.unwrap();
        assert_eq!(snap.queue.len(), 2);
        assert_eq!(snap.playback.current_index, 1);

        // Host can remove John's track.
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::QueueRemove {
                item_id: john_item_id,
            },
        )
        .await
        .unwrap();
        let snap = hub.room_snapshot(&room.room_id, &host).await.unwrap();
        assert_eq!(snap.queue.len(), 1);
        assert_eq!(snap.queue[0].song_id, "song-host");

        // Ping sends targeted Pong only to that connection.
        hub.handle_message(
            &room.room_id,
            &host,
            host_conn,
            JamClientMessage::Ping { client_ts_ms: 4242 },
        )
        .await
        .unwrap();
        let mut saw_pong = false;
        while let Ok(env) = host_rx.try_recv() {
            if let JamEnvelope::Targeted {
                user_id,
                conn_id,
                event:
                    JamServerEvent::Pong {
                        client_ts_ms: 4242, ..
                    },
            } = env
            {
                assert_eq!(user_id, "u-todd");
                assert_eq!(conn_id, Some(host_conn));
                saw_pong = true;
            }
        }
        assert!(saw_pong);
    }

    #[tokio::test]
    async fn queue_is_bounded_at_200_items() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let room = hub.create_room(&host, "todd", true, true).await;
        let (conn, _, _) = hub.attach_ws(&room.room_id, &host).await.unwrap();

        for i in 0..MAX_QUEUE_ITEMS {
            hub.handle_message(
                &room.room_id,
                &host,
                conn,
                JamClientMessage::QueueAdd {
                    item: track(&format!("song-{i}"), &format!("Title {i}")),
                },
            )
            .await
            .unwrap();
        }

        let err = hub
            .handle_message(
                &room.room_id,
                &host,
                conn,
                JamClientMessage::QueueAdd {
                    item: track("song-overflow", "Too Many"),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(err, JamError::QueueFull);
    }

    #[tokio::test]
    async fn stream_candidates_follow_owner_then_host_then_caller() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let eva = uid("u-eva");
        let john = uid("u-john");
        let outsider = uid("u-outsider");

        let room = hub.create_room(&host, "todd", true, true).await;
        hub.join_room(&room.code, &eva, "eva").await.unwrap();
        hub.join_room(&room.code, &john, "john").await.unwrap();
        let (eva_conn, _, _) = hub.attach_ws(&room.room_id, &eva).await.unwrap();
        hub.handle_message(
            &room.room_id,
            &eva,
            eva_conn,
            JamClientMessage::QueueAdd {
                item: track("eva-song-1", "Eva Track"),
            },
        )
        .await
        .unwrap();

        let candidates = hub
            .stream_candidates(&room.room_id, &john, "eva-song-1")
            .await
            .unwrap();
        assert_eq!(candidates, vec![eva.clone(), host.clone(), john.clone()]);

        // Unlisted song falls back to host then caller.
        let fallback = hub
            .stream_candidates(&room.room_id, &john, "other-song")
            .await
            .unwrap();
        assert_eq!(fallback, vec![host, john]);

        // Outsider is rejected.
        assert_eq!(
            hub.stream_candidates(&room.room_id, &outsider, "eva-song-1")
                .await
                .unwrap_err(),
            JamError::NotMember
        );
    }

    #[tokio::test]
    async fn idle_rooms_prune_after_timeout_and_broadcast_room_closed() {
        let hub = JamHub::new();
        let host = uid("u-todd");
        let guest = uid("u-eva");
        let room = hub.create_room(&host, "todd", true, true).await;
        hub.join_room(&room.code, &guest, "eva").await.unwrap();

        // Guest connects WS, host never connects WS.
        let (_guest_conn, _, mut guest_rx) = hub.attach_ws(&room.room_id, &guest).await.unwrap();

        // Not yet stale.
        let now = JamHub::now_ms();
        assert_eq!(hub.prune_idle_at(now, IDLE_ROOM_TIMEOUT_MS).await, 0);

        // Past idle timeout with no host WS -> room closes and broadcasts RoomClosed.
        let closed = hub
            .prune_idle_at(now + IDLE_ROOM_TIMEOUT_MS + 1000, IDLE_ROOM_TIMEOUT_MS)
            .await;
        assert_eq!(closed, 1);

        let events = drain_broadcasts(&mut guest_rx);
        assert!(events
            .iter()
            .any(|e| matches!(e, JamServerEvent::RoomClosed { .. })));
        assert!(hub.list_active_public().await.is_empty());
    }
}
