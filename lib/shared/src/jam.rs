use serde::{Deserialize, Serialize};

/// Role of a participant inside a Soulbeet Jam room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JamRole {
    Host,
    Guest,
}

/// Participant in an active Jam room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamMember {
    pub user_id: String,
    pub username: String,
    pub role: JamRole,
    pub listening_locally: bool,
}

/// Client-supplied metadata when adding a track to a Jam queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamQueueItemInput {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_secs: Option<u32>,
    #[serde(default)]
    pub cover_art_url: Option<String>,
}

/// Track entry in a Jam room's shared queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamQueueItem {
    pub id: String,
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_secs: Option<u32>,
    #[serde(default)]
    pub cover_art_url: Option<String>,
    pub added_by_user_id: String,
    pub added_by_username: String,
}

/// Authoritative playback position and state for a Jam room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct JamPlaybackState {
    pub current_index: usize,
    pub is_playing: bool,
    pub position_ms: u64,
    pub server_time_ms: i64,
}

/// Summary of an active public household Jam room for discovery lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamSummary {
    pub room_id: String,
    pub code: String,
    pub host_username: String,
    pub member_count: usize,
    #[serde(default)]
    pub current_track_title: Option<String>,
    #[serde(default)]
    pub current_track_artist: Option<String>,
    pub is_public: bool,
}

/// Full authoritative snapshot of a Jam room sent on join/connect and state sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamRoomSnapshot {
    pub room_id: String,
    pub code: String,
    pub host_user_id: String,
    pub is_public: bool,
    pub guests_can_control: bool,
    pub members: Vec<JamMember>,
    pub queue: Vec<JamQueueItem>,
    pub playback: JamPlaybackState,
}

/// Playback actions initiated by the host or (when enabled) a guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JamPlaybackAction {
    Play,
    Pause,
    TogglePlay,
    Next,
    Previous,
    Seek { position_ms: u64 },
    JumpTo { index: usize },
}

/// Messages sent from a client over `WS /api/ws/jam/{room_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JamClientMessage {
    Ping {
        client_ts_ms: i64,
    },
    QueueAdd {
        item: JamQueueItemInput,
    },
    QueueRemove {
        item_id: String,
    },
    QueueReorder {
        from_index: usize,
        to_index: usize,
    },
    PlaybackControl {
        action: JamPlaybackAction,
    },
    HostStateSync {
        current_index: usize,
        is_playing: bool,
        position_ms: u64,
    },
    SetListeningLocally {
        enabled: bool,
    },
    SetGuestsCanControl {
        enabled: bool,
    },
}

/// Events sent from the server to Jam participants over `WS /api/ws/jam/{room_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JamServerEvent {
    Pong {
        client_ts_ms: i64,
        server_ts_ms: i64,
    },
    RoomSnapshot(JamRoomSnapshot),
    MemberJoined(JamMember),
    MemberLeft {
        user_id: String,
    },
    QueueUpdated {
        queue: Vec<JamQueueItem>,
    },
    PlaybackUpdated(JamPlaybackState),
    RoomClosed {
        reason: String,
    },
    Error {
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jam_messages_and_events_roundtrip_json() {
        let client_msgs = vec![
            JamClientMessage::Ping {
                client_ts_ms: 1_732_560_000_000,
            },
            JamClientMessage::QueueAdd {
                item: JamQueueItemInput {
                    song_id: "song-1".into(),
                    title: "Track".into(),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    duration_secs: Some(215),
                    cover_art_url: Some("/api/cover-art/al-1".into()),
                },
            },
            JamClientMessage::QueueRemove {
                item_id: "item-1".into(),
            },
            JamClientMessage::QueueReorder {
                from_index: 1,
                to_index: 0,
            },
            JamClientMessage::PlaybackControl {
                action: JamPlaybackAction::Seek { position_ms: 42_000 },
            },
            JamClientMessage::HostStateSync {
                current_index: 0,
                is_playing: true,
                position_ms: 12_345,
            },
            JamClientMessage::SetListeningLocally { enabled: true },
            JamClientMessage::SetGuestsCanControl { enabled: false },
        ];

        for msg in client_msgs {
            let json = serde_json::to_string(&msg).unwrap();
            let decoded: JamClientMessage = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, msg);
        }

        let snapshot = JamRoomSnapshot {
            room_id: "room-1".into(),
            code: "ABC234".into(),
            host_user_id: "u1".into(),
            is_public: true,
            guests_can_control: true,
            members: vec![JamMember {
                user_id: "u1".into(),
                username: "todd".into(),
                role: JamRole::Host,
                listening_locally: true,
            }],
            queue: vec![JamQueueItem {
                id: "q1".into(),
                song_id: "s1".into(),
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_secs: Some(180),
                cover_art_url: None,
                added_by_user_id: "u1".into(),
                added_by_username: "todd".into(),
            }],
            playback: JamPlaybackState {
                current_index: 0,
                is_playing: true,
                position_ms: 5000,
                server_time_ms: 1_732_560_000_000,
            },
        };

        let events = vec![
            JamServerEvent::Pong {
                client_ts_ms: 100,
                server_ts_ms: 200,
            },
            JamServerEvent::RoomSnapshot(snapshot.clone()),
            JamServerEvent::MemberJoined(snapshot.members[0].clone()),
            JamServerEvent::MemberLeft {
                user_id: "u2".into(),
            },
            JamServerEvent::QueueUpdated {
                queue: snapshot.queue.clone(),
            },
            JamServerEvent::PlaybackUpdated(snapshot.playback.clone()),
            JamServerEvent::RoomClosed {
                reason: "Host ended".into(),
            },
            JamServerEvent::Error {
                message: "Forbidden".into(),
            },
        ];

        for ev in events {
            let json = serde_json::to_string(&ev).unwrap();
            let decoded: JamServerEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, ev);
        }
    }
}
