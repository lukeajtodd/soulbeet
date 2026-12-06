use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Backend registry ID for the Mornye sidecar downloader.
pub const BACKEND_ID: &str = "mornye";

/// Source label for Mornye-backed downloads.
pub const SOURCE: &str = "mornye";

/// Default service preference order for `auto` downloads.
pub const DEFAULT_AUTO_SERVICES: &[&str] = &[
    "tidal",
    "qobuz",
    "deezer",
    "apple_music",
    "youtube_music",
];

/// Maximum tracks accepted in a single `POST /api/mornye/acquire-batch` request.
pub const MAX_BATCH_TRACKS: usize = 500;

/// Metadata search provider exposed by `GET /api/mornye/sources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeProviderInfo {
    /// Canonical provider id (`"spotify"`, `"apple_music"`, `"youtube_music"`, `"deezer"`).
    pub id: String,
    /// Human-readable label (`"Spotify"`, `"Apple Music"`, `"YT Music"`, `"Deezer"`).
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// Response for `GET /api/mornye/sources`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeSourcesResponse {
    /// True when `MORNYE_URL` is configured and the sidecar is reachable.
    pub available: bool,
    #[serde(default)]
    pub search_providers: Vec<MornyeProviderInfo>,
    #[serde(default)]
    pub download_sources: Vec<String>,
}

/// Normalized track returned by `GET /api/mornye/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeSearchTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    /// Normalized source id (`"spotify"`, `"apple_music"`, `"youtube_music"`, `"deezer"`, etc.).
    pub source: String,
    #[serde(default)]
    pub in_library: bool,
}

/// Normalized album returned by `GET /api/mornye/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeSearchAlbum {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    pub source: String,
    #[serde(default)]
    pub in_library: bool,
}

/// Normalized playlist returned by `GET /api/mornye/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeSearchPlaylist {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    pub source: String,
}

/// Response for `GET /api/mornye/search?q=<query>&sources=<csv>&limit=<n>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeSearchResponse {
    pub query: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub tracks: Vec<MornyeSearchTrack>,
    #[serde(default)]
    pub albums: Vec<MornyeSearchAlbum>,
    #[serde(default)]
    pub playlists: Vec<MornyeSearchPlaylist>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_errors: BTreeMap<String, String>,
}

/// Request body for `POST /api/mornye/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeResolveRequest {
    pub url: String,
}

/// One track returned in `POST /api/mornye/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeResolvedTrack {
    pub index: usize,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default)]
    pub in_library: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_song_id: Option<String>,
}

/// Response for `POST /api/mornye/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeResolveResponse {
    pub title: String,
    /// `"track"`, `"album"`, `"playlist"`, or `"artist"`.
    pub kind: String,
    /// `"spotify"`, `"apple_music"`, `"youtube_music"`, `"deezer"`, `"tidal"`, `"qobuz"`, etc.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub track_count: usize,
    pub tracks: Vec<MornyeResolvedTrack>,
}

/// Download backend selection for `POST /api/mornye/acquire-batch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MornyeAcquireBackend {
    /// Mornye Lossless Auto with automatic `slskd` fallback.
    #[default]
    Auto,
    /// Mornye direct (without `slskd` fallback).
    Mornye,
    /// YouTube Music via Mornye (`["youtube_music"]`, falling back to yt-dlp if enabled).
    YoutubeMusic,
    /// Soulseek (`slskd`) direct.
    Slskd,
}

/// Audio quality preference for `POST /api/mornye/acquire-batch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MornyeAcquireQuality {
    /// FLAC Lossless when available.
    #[default]
    Lossless,
    /// Best available audio (including Opus/M4A/MP3-320 via YouTube Music).
    Best,
}

impl MornyeAcquireQuality {
    pub fn as_mornye_quality(self) -> &'static str {
        match self {
            Self::Lossless => "LOSSLESS",
            Self::Best => "BEST",
        }
    }
}

/// One track in `POST /api/mornye/acquire-batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeAcquireTrack {
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default)]
    pub in_library: bool,
}

/// Request body for `POST /api/mornye/acquire-batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeAcquireBatchRequest {
    pub tracks: Vec<MornyeAcquireTrack>,
    #[serde(default)]
    pub backend: MornyeAcquireBackend,
    #[serde(default)]
    pub quality: MornyeAcquireQuality,
    #[serde(default)]
    pub create_playlist: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_name: Option<String>,
    #[serde(default)]
    pub skip_in_library: bool,
}

/// Response (`202 Accepted`) for `POST /api/mornye/acquire-batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MornyeAcquireBatchResponse {
    pub job_id: String,
    pub queued_count: usize,
}

/// Normalizes a Mornye extension/provider name into Soulbeet's canonical source ID.
pub fn normalize_source_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "spotify" | "spotify-web" | "spotify_web" => "spotify".to_string(),
        "apple" | "apple-music" | "apple_music" => "apple_music".to_string(),
        "youtube" | "youtube-music" | "youtube_music" | "ytmusic" | "yt_music"
        | "ytmusic-spotiflac" => "youtube_music".to_string(),
        "deezer" | "deezer-web" => "deezer".to_string(),
        "tidal" | "tidal-web" | "tidal_web" => "tidal".to_string(),
        "qobuz" | "qobuz-web" | "qobuz_web" => "qobuz".to_string(),
        "listenbrainz" => "listenbrainz".to_string(),
        "musicbrainz" => "musicbrainz".to_string(),
        other => other.replace('-', "_"),
    }
}

/// Maps Soulbeet's canonical source ID to the Mornye `/api/v1/search` provider name.
pub fn to_mornye_provider_id(normalized: &str) -> &str {
    match normalized.trim().to_ascii_lowercase().as_str() {
        "spotify" | "spotify-web" => "spotify",
        "apple" | "apple-music" | "apple_music" => "apple_music",
        "youtube" | "youtube-music" | "youtube_music" | "ytmusic" | "yt_music"
        | "ytmusic-spotiflac" => "youtube_music",
        "deezer" => "deezer",
        "tidal" | "tidal-web" => "tidal",
        "qobuz" | "qobuz-web" => "qobuz",
        _ => normalized.trim(),
    }
}

/// Human-friendly badge label for a canonical or raw source identifier.
pub fn source_display_name(source: &str) -> &str {
    match source.trim().to_ascii_lowercase().as_str() {
        "spotify" | "spotify-web" => "Spotify",
        "apple_music" | "apple-music" | "apple" => "Apple Music",
        "youtube_music" | "youtube-music" | "ytmusic-spotiflac" | "yt_music" | "youtube" => {
            "YT Music"
        }
        "deezer" => "Deezer",
        "tidal" | "tidal-web" => "Tidal",
        "qobuz" | "qobuz-web" => "Qobuz",
        "listenbrainz" => "ListenBrainz",
        "musicbrainz" => "MusicBrainz",
        _ => source.trim(),
    }
}

/// Returns true when `input` looks like a supported streaming/catalog music URL or Spotify URI.
pub fn looks_like_music_url(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("spotify:") {
        return lower.len() > "spotify:".len();
    }
    let Some(after_scheme) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let host_and_port = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_and_port
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    matches!(
        host,
        "open.spotify.com"
            | "spotify.com"
            | "www.spotify.com"
            | "spotify.link"
            | "music.apple.com"
            | "itunes.apple.com"
            | "music.youtube.com"
            | "youtu.be"
            | "tidal.com"
            | "listen.tidal.com"
            | "www.tidal.com"
            | "deezer.com"
            | "www.deezer.com"
            | "deezer.page.link"
            | "link.deezer.com"
            | "qobuz.com"
            | "www.qobuz.com"
            | "open.qobuz.com"
            | "play.qobuz.com"
            | "listenbrainz.org"
    ) || (matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com")
        && (after_scheme.contains("/playlist")
            || after_scheme.contains("list=")
            || after_scheme.contains("/watch")))
}

/// Validates a `MornyeAcquireBatchRequest` before spawning the background acquisition task.
pub fn validate_acquire_batch_request(req: &MornyeAcquireBatchRequest) -> Result<(), String> {
    if req.tracks.is_empty() {
        return Err("Select at least one track to download.".to_string());
    }
    if req.tracks.len() > MAX_BATCH_TRACKS {
        return Err(format!(
            "Batches are capped at {MAX_BATCH_TRACKS} tracks per request."
        ));
    }
    for (idx, track) in req.tracks.iter().enumerate() {
        if track.title.trim().is_empty() || track.artist.trim().is_empty() {
            return Err(format!(
                "Track {} must include both an artist and a title.",
                idx + 1
            ));
        }
    }
    if req.create_playlist {
        let name = req.playlist_name.as_deref().map(str::trim).unwrap_or("");
        if name.is_empty() {
            return Err("Playlist name is required when Create Playlist is enabled.".to_string());
        }
        if name.chars().count() > 255 {
            return Err("Playlist name must be 255 characters or fewer.".to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_music_urls_and_rejects_plain_queries() {
        for url in [
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            "https://music.apple.com/us/album/random-access-memories/617154241",
            "https://music.youtube.com/playlist?list=OLAK5uy_n1234",
            "https://www.youtube.com/playlist?list=PL123456",
            "https://tidal.com/browse/album/12345678",
            "https://listen.tidal.com/playlist/abc-def",
            "https://www.deezer.com/en/album/302127",
            "https://play.qobuz.com/album/0060253743123",
        ] {
            assert!(looks_like_music_url(url), "expected URL match for {url}");
        }

        for non_url in [
            "",
            "   ",
            "daft punk",
            "https://open.spotify.com/playlist/abc def",
            "https://example.com/music/album",
            "spotify.com/album/123",
            "https://youtube.com/channel/UC123",
        ] {
            assert!(
                !looks_like_music_url(non_url),
                "did not expect URL match for {non_url:?}"
            );
        }
    }

    #[test]
    fn normalizes_provider_ids_and_display_names() {
        assert_eq!(normalize_source_id("ytmusic-spotiflac"), "youtube_music");
        assert_eq!(normalize_source_id("apple-music"), "apple_music");
        assert_eq!(normalize_source_id("spotify-web"), "spotify");
        assert_eq!(normalize_source_id("tidal-web"), "tidal");
        assert_eq!(normalize_source_id("qobuz-web"), "qobuz");

        assert_eq!(to_mornye_provider_id("youtube_music"), "youtube_music");
        assert_eq!(to_mornye_provider_id("apple_music"), "apple_music");
        assert_eq!(to_mornye_provider_id("spotify"), "spotify");

        assert_eq!(source_display_name("spotify"), "Spotify");
        assert_eq!(source_display_name("apple_music"), "Apple Music");
        assert_eq!(source_display_name("youtube_music"), "YT Music");
        assert_eq!(source_display_name("deezer"), "Deezer");
    }

    #[test]
    fn validates_acquire_batch_requests() {
        let valid = MornyeAcquireBatchRequest {
            tracks: vec![MornyeAcquireTrack {
                title: "Get Lucky".into(),
                artist: "Daft Punk".into(),
                album: Some("Random Access Memories".into()),
                duration_s: Some(369),
                external_url: Some("https://open.spotify.com/track/123".into()),
                isrc: None,
                in_library: false,
            }],
            backend: MornyeAcquireBackend::Auto,
            quality: MornyeAcquireQuality::Lossless,
            create_playlist: true,
            playlist_name: Some("RAM Picks".into()),
            skip_in_library: true,
        };
        assert!(validate_acquire_batch_request(&valid).is_ok());

        let empty = MornyeAcquireBatchRequest {
            tracks: vec![],
            ..valid.clone()
        };
        assert!(validate_acquire_batch_request(&empty).is_err());

        let missing_playlist_name = MornyeAcquireBatchRequest {
            create_playlist: true,
            playlist_name: Some("   ".into()),
            ..valid.clone()
        };
        assert!(validate_acquire_batch_request(&missing_playlist_name).is_err());

        let missing_artist = MornyeAcquireBatchRequest {
            tracks: vec![MornyeAcquireTrack {
                artist: " ".into(),
                ..valid.tracks[0].clone()
            }],
            ..valid
        };
        assert!(validate_acquire_batch_request(&missing_artist).is_err());
    }
}
