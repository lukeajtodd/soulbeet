//! The Mornye download backend & catalog client.
//!
//! Talks to the Mornye-Python sidecar (`MORNYE_URL`, authenticated with Bearer `MORNYE_WEB_TOKEN`)
//! for multi-provider search, URL resolution, and lossless / best-audio downloads staged under
//! `DOWNLOAD_PATH/mornye-<job_id>`, verified with `verify_downloaded_audio`, tagged when needed,
//! and landed via `partial::land` into Soulbeet's batch directory for `beets` import and Navidrome
//! indexing.

pub mod client;
pub mod error;

pub use client::{
    MornyeApiAlbum, MornyeApiPlaylist, MornyeApiProvider, MornyeApiResolveResponse,
    MornyeApiSearchResponse, MornyeApiSources, MornyeApiTrack, MornyeClient, MornyeDownloadJob,
    MornyeStartDownloadRequest,
};
pub use error::MornyeError;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use shared::download::{
    format_score, sanitize_filename, DownloadProgress, DownloadState, DownloadableGroup,
    DownloadableItem, EnqueueStatus, FileFacts, QueuedDownload, SearchResult, SearchSpec,
    SearchState, SearchStats, SourcePresence,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::mornye::{BACKEND_ID, DEFAULT_AUTO_SERVICES};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::backend_error::BackendResult;
use crate::matching::score::MIN_SCORE_THRESHOLD;
use crate::matching::text::{score_artist, title_scores, CleanedText};
use crate::partial::land;
use crate::tags::{read_tags, write_tags, WantedTags};
use crate::traits::DownloadBackend;
use crate::verify::{verify_downloaded_audio, VerifyPolicy};

/// Supported audio file extensions discovered in Mornye staging directories.
pub const AUDIO_EXTENSIONS: &[&str] = &["flac", "mp3", "m4a", "opus", "ogg", "wav", "alac"];

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const POLL_TIMEOUT: Duration = Duration::from_secs(180);
const HEALTH_CACHE_OK: Duration = Duration::from_secs(60);
const HEALTH_CACHE_ERR: Duration = Duration::from_secs(15);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Metadata attached to `DownloadableItem::backend_data` for Mornye downloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MornyeDownloadMeta {
    pub url: String,
    #[serde(default)]
    pub quality: Option<String>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default)]
    pub source: Option<String>,
}

/// Settings used to construct the Mornye download engine.
#[derive(Debug, Clone)]
pub struct EngineSettings {
    pub download_path: PathBuf,
    pub mornye_download_path: Option<PathBuf>,
    pub instance: String,
    pub url: String,
    pub token: Option<String>,
}

impl EngineSettings {
    pub fn mornye_base_dir(&self) -> &Path {
        self.mornye_download_path
            .as_deref()
            .unwrap_or(&self.download_path)
    }
}

/// Returns `true` when `path` has a supported audio extension.
pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.as_str()))
}

/// Recursively discovers audio files in `dir` up to depth 3, sorted deterministically.
pub fn discover_audio_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    collect_audio_files(dir, 0, &mut found)?;
    found.sort();
    Ok(found)
}

fn collect_audio_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if depth > 3 || !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_audio_files(&path, depth + 1, out)?;
        } else if file_type.is_file() && is_supported_audio_file(&path) {
            out.push(path);
        }
    }
    Ok(())
}

/// Generates a unique Mornye staging folder name (`mornye-<job_id>`) and returns both
/// `(local_dir, mornye_container_dir)`.
pub fn staging_dirs(
    local_download_path: &Path,
    mornye_download_path: Option<&Path>,
    job_id: &str,
) -> io::Result<(PathBuf, PathBuf)> {
    let safe_id: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let folder = format!("mornye-{safe_id}");
    let local_dir = local_download_path.join(&folder);
    std::fs::create_dir_all(&local_dir)?;
    let remote_dir = mornye_download_path
        .unwrap_or(local_download_path)
        .join(&folder);
    Ok((local_dir, remote_dir))
}

/// Fills missing embedded tags on a staged file using `WantedTags` while preserving
/// existing embedded tags when already present.
pub fn fill_missing_tags(file: &Path, wanted: &WantedTags) {
    let existing = read_tags(file).ok();
    let needs_write = match &existing {
        Some(tags) => {
            tags.title.as_deref().is_none_or(|s| s.trim().is_empty())
                || tags.artist.as_deref().is_none_or(|s| s.trim().is_empty())
        }
        None => true,
    };
    if !needs_write {
        return;
    }
    let merged = match existing {
        Some(ex) => WantedTags {
            title: ex
                .title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| wanted.title.clone()),
            artist: ex
                .artist
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| wanted.artist.clone()),
            album: ex
                .album
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| wanted.album.clone()),
            album_artist: ex
                .album_artist
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| wanted.album_artist.clone()),
            track_no: ex.track_no.or(wanted.track_no),
            track_total: ex.track_total.or(wanted.track_total),
            disc_no: ex.disc_no.or(wanted.disc_no),
            disc_total: ex.disc_total.or(wanted.disc_total),
            date: ex.date.or_else(|| wanted.date.clone()),
            musicbrainz: wanted.musicbrainz.clone(),
            comment: wanted.comment.clone(),
        },
        None => wanted.clone(),
    };
    if let Err(err) = write_tags(file, &merged) {
        warn!("Could not write missing tags to {}: {err}", file.display());
    }
}

struct SearchRun {
    state: SearchState,
    groups: Vec<DownloadableGroup>,
    stats: SearchStats,
    task: Option<JoinHandle<()>>,
}

struct TransferEntry {
    progress: DownloadProgress,
    mornye_job_id: Option<String>,
    staging_dir: PathBuf,
    cancelled: bool,
    task: Option<JoinHandle<()>>,
}

struct CachedHealth {
    checked_at: Instant,
    result: Result<(), Failure>,
}

pub struct Engine {
    client: MornyeClient,
    settings: EngineSettings,
    searches: Arc<Mutex<HashMap<String, SearchRun>>>,
    transfers: Arc<Mutex<HashMap<String, TransferEntry>>>,
    health_cache: Mutex<Option<CachedHealth>>,
    health_probe: tokio::sync::Mutex<()>,
    halted: Mutex<bool>,
}

impl Engine {
    pub fn new(settings: EngineSettings) -> Result<Arc<Self>, MornyeError> {
        let client = MornyeClient::new(&settings.url, settings.token.clone())?;
        Ok(Arc::new(Self {
            client,
            settings,
            searches: Arc::new(Mutex::new(HashMap::new())),
            transfers: Arc::new(Mutex::new(HashMap::new())),
            health_cache: Mutex::new(None),
            health_probe: tokio::sync::Mutex::new(()),
            halted: Mutex::new(false),
        }))
    }

    pub fn client(&self) -> &MornyeClient {
        &self.client
    }

    pub async fn stop(&self) {
        *self.halted.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let search_tasks: Vec<JoinHandle<()>> = {
            let mut map = self.searches.lock().unwrap_or_else(|e| e.into_inner());
            map.values_mut().filter_map(|r| r.task.take()).collect()
        };
        for task in search_tasks {
            task.abort();
        }
        let unfinished: Vec<(Option<String>, PathBuf, Option<JoinHandle<()>>)> = {
            let mut map = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
            let mut list = Vec::new();
            let finished_ids: Vec<String> = map
                .iter()
                .filter(|(_, e)| {
                    !matches!(
                        e.progress.state,
                        DownloadState::Completed
                            | DownloadState::Imported
                            | DownloadState::Failed(_)
                            | DownloadState::Cancelled
                    )
                })
                .map(|(k, _)| k.clone())
                .collect();
            for id in finished_ids {
                if let Some(mut entry) = map.remove(&id) {
                    entry.cancelled = true;
                    list.push((
                        entry.mornye_job_id.clone(),
                        entry.staging_dir.clone(),
                        entry.task.take(),
                    ));
                }
            }
            list
        };
        for (mornye_id, staging_dir, task) in unfinished {
            if let Some(t) = task {
                t.abort();
            }
            if let Some(mid) = mornye_id {
                let _ = self.client.cancel_download(&mid).await;
            }
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        }
    }

    fn is_halted(&self) -> bool {
        *self.halted.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct EngineCell(tokio::sync::Mutex<Option<Arc<Engine>>>);

pub static ENGINE: EngineCell = EngineCell::new();

impl Default for EngineCell {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineCell {
    pub const fn new() -> Self {
        Self(tokio::sync::Mutex::const_new(None))
    }

    pub async fn get_or_start(&self, settings: EngineSettings) -> Result<Arc<Engine>, MornyeError> {
        let mut guard = self.0.lock().await;
        if let Some(existing) = guard.as_ref() {
            if !existing.is_halted()
                && existing.settings.url == settings.url
                && existing.settings.token == settings.token
            {
                return Ok(existing.clone());
            }
        }
        let engine = Engine::new(settings)?;
        *guard = Some(engine.clone());
        Ok(engine)
    }

    pub async fn stop(&self) {
        let engine = self.0.lock().await.take();
        if let Some(e) = engine {
            e.stop().await;
        }
    }
}

#[derive(Clone)]
pub struct MornyeBackend {
    engine: Arc<Engine>,
}

impl MornyeBackend {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }

    fn item_filename_base(item: &DownloadableItem) -> String {
        let last = item.id.rsplit(['/', '\\']).next().unwrap_or(&item.id);
        let stem = match last.rfind('.') {
            Some(dot) if dot > 0 => &last[..dot],
            _ => last,
        };
        let sanitized = sanitize_filename(stem);
        if sanitized.is_empty() {
            sanitize_filename(&format!("{} - {}", item.artist, item.title))
        } else {
            sanitized
        }
    }
}

fn default_search_sources() -> Vec<String> {
    vec![
        "spotify".to_string(),
        "apple_music".to_string(),
        "deezer".to_string(),
        "youtube_music".to_string(),
    ]
}

fn build_search_query_text(spec: &SearchSpec) -> String {
    if let Some(ref text) = spec.text {
        let t = text.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(track) = spec.tracks.first() {
        return format!("{} {}", track.artist.trim(), track.title.trim())
            .trim()
            .to_string();
    }
    if let Some(album) = &spec.album {
        return format!("{} {}", album.artist.trim(), album.title.trim())
            .trim()
            .to_string();
    }
    String::new()
}

fn is_url_like(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("https://") || t.starts_with("http://") || t.starts_with("spotify:")
}

fn build_downloadable_item(
    track: &MornyeApiTrack,
    wanted_artist: &str,
    wanted_title: &str,
    match_score: f64,
    services_override: Option<Vec<String>>,
    quality_override: Option<String>,
) -> Option<DownloadableItem> {
    let ext_url = track
        .effective_external_url()
        .or_else(|| is_url_like(&track.id).then(|| track.id.trim().to_string()))?;

    let source = track.effective_source("spotify");
    let is_ytm = source == "youtube_music";
    let default_ext = if is_ytm { "opus" } else { "flac" };
    let quality = if is_ytm {
        "Opus (YT Music)".to_string()
    } else {
        "FLAC (Mornye)".to_string()
    };
    let quality_score = if is_ytm {
        format_score("opus", Some(130))
    } else {
        0.99
    };
    let artist = {
        let a = track.effective_artist();
        if a.is_empty() {
            wanted_artist.to_string()
        } else {
            a
        }
    };
    let title = {
        let t = track.effective_title();
        if t.is_empty() {
            wanted_title.to_string()
        } else {
            t
        }
    };
    let album = track.effective_album().unwrap_or_default();
    let item_uuid = uuid::Uuid::new_v4().simple().to_string();
    let base_name = sanitize_filename(&format!("{artist} - {title}"));
    let item_id = format!("mornye/{item_uuid}/{base_name}.{default_ext}");

    let services = services_override.unwrap_or_else(|| {
        if is_ytm {
            vec!["youtube_music".to_string()]
        } else {
            DEFAULT_AUTO_SERVICES
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        }
    });

    let meta = MornyeDownloadMeta {
        url: ext_url.to_string(),
        quality: quality_override,
        services,
        source: Some(source.clone()),
    };

    let mut facts = FileFacts {
        extension: Some(default_ext.to_string()),
        bitrate_kbps: if is_ytm { Some(130) } else { None },
        ..Default::default()
    };
    if let Some(ref isrc) = track.isrc {
        facts
            .backend_facts
            .insert("isrc".to_string(), serde_json::Value::String(isrc.clone()));
    }
    facts
        .backend_facts
        .insert("mornye_source".to_string(), serde_json::Value::String(source.clone()));

    Some(DownloadableItem {
        id: item_id,
        backend: BACKEND_ID.to_string(),
        source: format!("mornye:{source}"),
        title,
        artist,
        album,
        size: None,
        duration: track.effective_duration_s(),
        quality,
        quality_score,
        backend_data: serde_json::to_string(&meta).ok(),
        match_score,
        below_floor: match_score < MIN_SCORE_THRESHOLD,
        facts,
    })
}

fn score_mornye_track(wanted_artist: &str, wanted_title: &str, cand: &MornyeApiTrack) -> f64 {
    let cand_title_owned = cand.effective_title();
    let cand_title = cand_title_owned.trim();
    if cand_title.is_empty() {
        return 0.0;
    }
    let clean_wanted_title = CleanedText::new(wanted_title);
    let clean_cand_title = CleanedText::new(cand_title);
    let t_score = title_scores(&clean_cand_title, &[clean_wanted_title])
        .into_iter()
        .next()
        .unwrap_or(0.0);

    let cand_artist = cand.effective_artist();
    let a_score = if wanted_artist.trim().is_empty() || cand_artist.trim().is_empty() {
        0.8
    } else {
        let cand_clean = CleanedText::new(&cand_artist);
        let target_clean = CleanedText::new(wanted_artist);
        score_artist(&[cand_clean.clone()], &cand_clean, &target_clean).0
    };
    (t_score * 0.65) + (a_score * 0.35)
}

async fn run_mornye_search(client: MornyeClient, spec: SearchSpec) -> (Vec<DownloadableGroup>, SearchStats) {
    let query_text = build_search_query_text(&spec);
    let mut stats = SearchStats {
        query_text: query_text.clone(),
        ..Default::default()
    };
    if query_text.is_empty() {
        return (Vec::new(), stats);
    }

    // If a single track already carries a direct streaming URL as its `id`, build the
    // candidate immediately without incurring another search round-trip.
    if spec.tracks.len() == 1 && is_url_like(&spec.tracks[0].id) {
        let t = &spec.tracks[0];
        let api_track = MornyeApiTrack {
            id: t.id.clone(),
            title: t.title.clone(),
            artists: t.artist.clone(),
            album: t.album_title.clone(),
            duration_s: t.duration_secs(),
            external_url: Some(t.id.clone()),
            provider: Some("spotify".to_string()),
            ..Default::default()
        };
        if let Some(item) = build_downloadable_item(&api_track, &t.artist, &t.title, 0.98, None, None) {
            let group = DownloadableGroup {
                group_id: format!("mornye-direct-{}", uuid::Uuid::new_v4().simple()),
                source: item.source.clone(),
                title: t.album_title.clone().unwrap_or_default(),
                artist: Some(item.artist.clone()),
                item_count: 1,
                expected_count: Some(1),
                total_size: item.size.unwrap_or(0),
                quality: item.quality.clone(),
                score: 0.98,
                items: vec![item],
            };
            stats.response_count = 1;
            stats.file_count = 1;
            return (vec![group], stats);
        }
    }

    let sources = default_search_sources();
    let resp = match tokio::time::timeout(SEARCH_TIMEOUT, client.search(&query_text, &sources, 10)).await {
        Ok(Ok(r)) => r,
        Ok(Err(err)) => {
            stats.unanswered_note = Some(err.to_string());
            return (Vec::new(), stats);
        }
        Err(_) => {
            stats.unanswered_note = Some("Mornye search timed out".to_string());
            return (Vec::new(), stats);
        }
    };

    stats.response_count = u32::try_from(resp.tracks.len()).unwrap_or(u32::MAX);

    let (wanted_artist, wanted_title) = if let Some(t) = spec.tracks.first() {
        (t.artist.as_str(), t.title.as_str())
    } else if let Some(a) = &spec.album {
        (a.artist.as_str(), a.title.as_str())
    } else {
        ("", query_text.as_str())
    };

    let mut groups = Vec::new();
    for track in &resp.tracks {
        stats.file_count = stats.file_count.saturating_add(1);
        let match_score = score_mornye_track(wanted_artist, wanted_title, track);
        if match_score < MIN_SCORE_THRESHOLD && !spec.keep_below_floor {
            stats.below_floor = stats.below_floor.saturating_add(1);
            continue;
        }
        if let Some(item) =
            build_downloadable_item(track, wanted_artist, wanted_title, match_score, None, None)
        {
            let combined_score = (match_score * 0.70) + (item.quality_score * 0.30);
            groups.push(DownloadableGroup {
                group_id: format!("mornye-{}", uuid::Uuid::new_v4().simple()),
                source: item.source.clone(),
                title: if spec.album.is_some() {
                    item.album.clone()
                } else {
                    String::new()
                },
                artist: Some(item.artist.clone()),
                item_count: 1,
                expected_count: Some(1),
                total_size: item.size.unwrap_or(0),
                quality: item.quality.clone(),
                score: combined_score,
                items: vec![item],
            });
        }
    }

    groups.sort_by(|a, b| {
        let diff = (b.score - a.score).abs();
        if diff < 1e-4 {
            let b_q = b.items.first().map_or(0.0, |i| i.quality_score);
            let a_q = a.items.first().map_or(0.0, |i| i.quality_score);
            b_q.partial_cmp(&a_q).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        }
    });

    (groups, stats)
}

#[async_trait]
impl DownloadBackend for MornyeBackend {
    fn id(&self) -> &'static str {
        BACKEND_ID
    }

    fn name(&self) -> &'static str {
        "Mornye"
    }

    async fn start_search(&self, spec: &SearchSpec) -> BackendResult<String> {
        if self.engine.is_halted() {
            return Err(MornyeError::TurnedOff.into());
        }
        let search_id = uuid::Uuid::new_v4().to_string();
        let query_text = build_search_query_text(spec);
        {
            let mut map = self.engine.searches.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(
                search_id.clone(),
                SearchRun {
                    state: SearchState::InProgress,
                    groups: Vec::new(),
                    stats: SearchStats {
                        query_text,
                        ..Default::default()
                    },
                    task: None,
                },
            );
        }

        let client = self.engine.client.clone();
        let spec_owned = spec.clone();
        let searches = Arc::clone(&self.engine.searches);
        let sid = search_id.clone();
        let handle = tokio::spawn(async move {
            let (groups, stats) = run_mornye_search(client, spec_owned).await;
            let mut map = searches.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(run) = map.get_mut(&sid) {
                run.groups = groups;
                run.stats = stats;
                run.state = SearchState::Completed;
                run.task = None;
            }
        });
        if let Some(run) = self
            .engine
            .searches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&search_id)
        {
            run.task = Some(handle);
        }

        Ok(search_id)
    }

    async fn poll_search(&self, search_id: &str) -> BackendResult<SearchResult> {
        let map = self.engine.searches.lock().unwrap_or_else(|e| e.into_inner());
        let run = map.get(search_id).ok_or_else(|| MornyeError::UnknownSearch {
            search_id: search_id.to_string(),
        })?;
        Ok(SearchResult {
            search_id: search_id.to_string(),
            state: run.state.clone(),
            groups: run.groups.clone(),
            has_more: run.state == SearchState::InProgress,
            stats: run.stats.clone(),
        })
    }

    async fn stop_search(&self, search_id: &str) -> BackendResult<()> {
        let task = {
            let mut map = self.engine.searches.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(run) = map.get_mut(search_id) {
                if run.state == SearchState::InProgress {
                    run.state = SearchState::TimedOut;
                }
                run.task.take()
            } else {
                None
            }
        };
        if let Some(handle) = task {
            handle.abort();
        }
        Ok(())
    }

    fn new_request(&self) -> String {
        uuid::Uuid::new_v4().to_string()
    }

    async fn download(
        &self,
        items: Vec<DownloadableItem>,
        destination: &str,
        request: &str,
        _owner: &str,
    ) -> BackendResult<Vec<QueuedDownload>> {
        if self.engine.is_halted() {
            return Err(MornyeError::TurnedOff.into());
        }

        let mut queued = Vec::with_capacity(items.len());
        for item in items {
            let meta: MornyeDownloadMeta = match item
                .backend_data
                .as_deref()
                .and_then(|raw| serde_json::from_str::<MornyeDownloadMeta>(raw).ok())
            {
                Some(m) => m,
                None if is_url_like(&item.id) => MornyeDownloadMeta {
                    url: item.id.clone(),
                    quality: None,
                    services: DEFAULT_AUTO_SERVICES.iter().map(|s| (*s).to_string()).collect(),
                    source: None,
                },
                None => {
                    queued.push(QueuedDownload {
                        id: uuid::Uuid::new_v4().to_string(),
                        source: item.source.clone(),
                        item: item.id.clone(),
                        size: item.size.unwrap_or(0),
                        status: EnqueueStatus::Failed(Failure::new(
                            FailureCode::InvalidInput,
                            Stage::Enqueue,
                            RetryAdvice::OtherSource,
                            "Mornye download item is missing source URL metadata",
                        )),
                    });
                    continue;
                }
            };

            let transfer_id = uuid::Uuid::new_v4().to_string();
            let (local_staging, remote_output_dir) = match staging_dirs(
                &self.engine.settings.download_path,
                self.engine.settings.mornye_download_path.as_deref(),
                &transfer_id,
            ) {
                Ok(dirs) => dirs,
                Err(err) => {
                    let failure = MornyeError::Storage {
                        path: self.engine.settings.download_path.clone(),
                        error: Arc::new(err),
                    }
                    .failure(Stage::Enqueue, "Could not create Mornye staging folder");
                    queued.push(QueuedDownload {
                        id: transfer_id,
                        source: item.source.clone(),
                        item: item.id.clone(),
                        size: item.size.unwrap_or(0),
                        status: EnqueueStatus::Failed(failure),
                    });
                    continue;
                }
            };

            let req = MornyeStartDownloadRequest {
                url: meta.url.clone(),
                quality: meta.quality.unwrap_or_else(|| "LOSSLESS".to_string()),
                services: if meta.services.is_empty() {
                    DEFAULT_AUTO_SERVICES.iter().map(|s| (*s).to_string()).collect()
                } else {
                    meta.services
                },
                output_dir: remote_output_dir.to_string_lossy().to_string(),
            };

            let started = match self.engine.client.start_download(&req).await {
                Ok(job) => job,
                Err(err) => {
                    let _ = tokio::fs::remove_dir_all(&local_staging).await;
                    let failure = err.failure(Stage::Enqueue, err.to_string());
                    queued.push(QueuedDownload {
                        id: transfer_id,
                        source: item.source.clone(),
                        item: item.id.clone(),
                        size: item.size.unwrap_or(0),
                        status: EnqueueStatus::Failed(failure),
                    });
                    continue;
                }
            };

            let mut progress = DownloadProgress::queued(
                transfer_id.clone(),
                item.source.clone(),
                item.id.clone(),
                item.size.unwrap_or(0),
            );
            progress.backend = Some(BACKEND_ID.to_string());
            progress.request = Some(request.to_string());

            let mornye_job_id = if started.id.trim().is_empty() {
                transfer_id.clone()
            } else {
                started.id.clone()
            };

            {
                let mut map = self.engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
                map.insert(
                    transfer_id.clone(),
                    TransferEntry {
                        progress,
                        mornye_job_id: Some(mornye_job_id.clone()),
                        staging_dir: local_staging.clone(),
                        cancelled: false,
                        task: None,
                    },
                );
            }

            let engine = Arc::clone(&self.engine);
            let tid = transfer_id.clone();
            let dest = destination.to_string();
            let item_clone = item.clone();
            let handle = tokio::spawn(async move {
                poll_and_land_transfer(
                    engine,
                    tid,
                    mornye_job_id,
                    local_staging,
                    dest,
                    item_clone,
                )
                .await;
            });

            if let Some(entry) = self
                .engine
                .transfers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&transfer_id)
            {
                entry.task = Some(handle);
            }

            queued.push(QueuedDownload {
                id: transfer_id,
                source: item.source,
                item: item.id,
                size: item.size.unwrap_or(0),
                status: EnqueueStatus::Enqueued,
            });
        }

        Ok(queued)
    }

    async fn get_downloads_for(&self, sources: &[String]) -> BackendResult<Vec<DownloadProgress>> {
        let wanted: HashSet<&str> = sources.iter().map(String::as_str).collect();
        let map = self.engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
        let rows = map
            .values()
            .filter(|e| wanted.is_empty() || wanted.contains(e.progress.source.as_str()))
            .map(|e| e.progress.clone())
            .collect();
        Ok(rows)
    }

    async fn get_download(
        &self,
        source: &str,
        id: &str,
    ) -> BackendResult<Option<DownloadProgress>> {
        let map = self.engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
        Ok(map
            .get(id)
            .filter(|e| e.progress.source == source)
            .map(|e| e.progress.clone()))
    }

    async fn cancel_download(
        &self,
        _source: &str,
        download_id: &str,
        remove: bool,
    ) -> BackendResult<()> {
        let (mornye_id, staging_dir, task) = {
            let mut map = self.engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
            if remove {
                if let Some(mut entry) = map.remove(download_id) {
                    entry.cancelled = true;
                    (entry.mornye_job_id, Some(entry.staging_dir), entry.task.take())
                } else {
                    (None, None, None)
                }
            } else if let Some(entry) = map.get_mut(download_id) {
                entry.cancelled = true;
                entry.progress.state = DownloadState::Cancelled;
                (
                    entry.mornye_job_id.clone(),
                    Some(entry.staging_dir.clone()),
                    entry.task.take(),
                )
            } else {
                (None, None, None)
            }
        };
        if let Some(handle) = task {
            handle.abort();
        }
        if let Some(mid) = mornye_id {
            let _ = self.engine.client.cancel_download(&mid).await;
        }
        if let Some(dir) = staging_dir {
            let _ = tokio::fs::remove_dir_all(&dir).await;
        }
        Ok(())
    }

    async fn queue_position(&self, _source: &str, id: &str) -> BackendResult<Option<u32>> {
        let map = self.engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
        Ok(map.get(id).and_then(|e| {
            matches!(
                e.progress.state,
                DownloadState::Queued | DownloadState::InProgress
            )
            .then_some(0)
        }))
    }

    async fn source_status(&self, _source: &str) -> BackendResult<SourcePresence> {
        Ok(SourcePresence::Online)
    }

    async fn health_check(&self) -> Result<(), Failure> {
        if self.engine.is_halted() {
            return Err(MornyeError::TurnedOff.failure(Stage::SourceSearch, "Mornye is turned off"));
        }
        if let Some(cached) = self
            .engine
            .health_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let ttl = if cached.result.is_ok() {
                HEALTH_CACHE_OK
            } else {
                HEALTH_CACHE_ERR
            };
            if cached.checked_at.elapsed() < ttl {
                return cached.result.clone();
            }
        }

        let _probe_guard = self.engine.health_probe.lock().await;
        if let Some(cached) = self
            .engine
            .health_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let ttl = if cached.result.is_ok() {
                HEALTH_CACHE_OK
            } else {
                HEALTH_CACHE_ERR
            };
            if cached.checked_at.elapsed() < ttl {
                return cached.result.clone();
            }
        }

        let res = match self.engine.client.healthz().await {
            Ok(()) => match self.engine.client.sources().await {
                Ok(_) => Ok(()),
                Err(err) => Err(err.failure(Stage::SourceSearch, err.to_string())),
            },
            Err(err) => Err(err.failure(Stage::SourceSearch, err.to_string())),
        };
        *self
            .engine
            .health_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(CachedHealth {
            checked_at: Instant::now(),
            result: res.clone(),
        });
        res
    }
}

async fn poll_and_land_transfer(
    engine: Arc<Engine>,
    transfer_id: String,
    mornye_job_id: String,
    staging_dir: PathBuf,
    destination: String,
    item: DownloadableItem,
) {
    let deadline = Instant::now() + POLL_TIMEOUT;
    let mut consecutive_poll_errors = 0u32;

    loop {
        if engine.is_halted() {
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
            return;
        }
        let cancelled = {
            let map = engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
            map.get(&transfer_id).is_none_or(|e| e.cancelled)
        };
        if cancelled {
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
            return;
        }

        if Instant::now() >= deadline {
            fail_transfer(
                &engine,
                &transfer_id,
                &staging_dir,
                MornyeError::TransferFailed("Mornye download timed out".into())
                    .failure(Stage::Transfer, "Mornye download timed out"),
            )
            .await;
            return;
        }

        tokio::time::sleep(POLL_INTERVAL).await;

        let job = match engine.client.get_download(&mornye_job_id).await {
            Ok(j) => {
                consecutive_poll_errors = 0;
                j
            }
            Err(err) => {
                consecutive_poll_errors += 1;
                if consecutive_poll_errors >= 5 {
                    fail_transfer(
                        &engine,
                        &transfer_id,
                        &staging_dir,
                        err.failure(Stage::Transfer, err.to_string()),
                    )
                    .await;
                    return;
                }
                continue;
            }
        };

        if job.is_cancelled() {
            {
                let mut map = engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = map.get_mut(&transfer_id) {
                    entry.progress.state = DownloadState::Cancelled;
                }
            }
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
            return;
        }

        if job.is_failed() {
            let msg = job
                .error
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Mornye download failed".to_string());
            fail_transfer(
                &engine,
                &transfer_id,
                &staging_dir,
                MornyeError::TransferFailed(msg.clone()).failure(Stage::Transfer, msg),
            )
            .await;
            return;
        }

        if job.is_done() {
            break;
        }

        // Update in-progress metrics
        let mut map = engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&transfer_id) {
            entry.progress.state = DownloadState::InProgress;
            if let Some(total) = job.total_bytes {
                entry.progress.size = total;
            }
            if let Some(dl) = job.downloaded_bytes {
                entry.progress.transferred = dl;
            }
            if let Some(pct) = job.effective_progress_percent() {
                entry.progress.percent = pct.clamp(0.0, 99.0);
            }
        }
    }

    // Discover landed file(s) inside staging_dir (brief retry for container volume sync).
    let mut audio_files = Vec::new();
    for attempt in 0..4 {
        if let Ok(found) = discover_audio_files(&staging_dir) {
            if !found.is_empty() {
                audio_files = found;
                break;
            }
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    let Some(audio_path) = audio_files.into_iter().next() else {
        fail_transfer(
            &engine,
            &transfer_id,
            &staging_dir,
            MornyeError::TransferFailed("Mornye completed but produced no audio file".into())
                .failure(Stage::FileLookup, "Mornye produced no audio file"),
        )
        .await;
        return;
    };

    let expected_duration = item.duration;
    let verify_path = audio_path.clone();
    let verified = tokio::task::spawn_blocking(move || {
        verify_downloaded_audio(&verify_path, VerifyPolicy::Standard, expected_duration)
    })
    .await
    .map_err(|e| {
        Failure::new(
            FailureCode::AudioCorrupt,
            Stage::Verify,
            RetryAdvice::OtherSource,
            format!("Verification task failed: {e}"),
        )
    });

    match verified {
        Ok(Ok(_)) => {}
        Ok(Err(failure)) | Err(failure) => {
            fail_transfer(&engine, &transfer_id, &staging_dir, failure).await;
            return;
        }
    }

    let wanted_tags = WantedTags {
        title: item.title.clone(),
        artist: item.artist.clone(),
        album: item.album.clone(),
        album_artist: item.artist.clone(),
        ..Default::default()
    };

    let actual_ext = audio_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "flac".to_string());
    let stem = MornyeBackend::item_filename_base(&item);
    let remote_basename = format!("{stem}.{actual_ext}");
    let download_path = engine.settings.download_path.clone();
    let tag_path = audio_path.clone();
    let dest = destination.clone();

    let landed = tokio::task::spawn_blocking(move || {
        fill_missing_tags(&tag_path, &wanted_tags);
        land(&tag_path, &download_path, &dest, &remote_basename)
    })
    .await
    .map_err(|e| io::Error::other(e.to_string()))
    .and_then(|r| r);

    let _ = tokio::fs::remove_dir_all(&staging_dir).await;

    match landed {
        Ok(landed_path) => {
            let size = std::fs::metadata(&landed_path).map(|m| m.len()).unwrap_or(0);
            let mut map = engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = map.get_mut(&transfer_id) {
                entry.progress.size = size;
                entry.progress.transferred = size;
                entry.progress.percent = 100.0;
                entry.progress.state = DownloadState::Completed;
                entry.progress.local_path = Some(landed_path.to_string_lossy().to_string());
            }
            info!(
                "Mornye landed {} into {}",
                item.title,
                landed_path.display()
            );
        }
        Err(err) => {
            let failure = MornyeError::Storage {
                path: engine.settings.download_path.clone(),
                error: Arc::new(err),
            }
            .failure(Stage::FileLookup, "Failed to land Mornye download");
            fail_transfer(&engine, &transfer_id, &staging_dir, failure).await;
        }
    }
}

async fn fail_transfer(
    engine: &Engine,
    transfer_id: &str,
    staging_dir: &Path,
    failure: Failure,
) {
    let _ = tokio::fs::remove_dir_all(staging_dir).await;
    let mut map = engine.transfers.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = map.get_mut(transfer_id) {
        entry.progress = entry.progress.clone().failed_with(failure);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{serve_fn, Reply};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn discovers_supported_audio_files_and_ignores_non_audio() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("01 - Track.flac"), b"flac").unwrap();
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/02 - Track.opus"), b"opus").unwrap();
        std::fs::write(dir.path().join("cover.jpg"), b"jpg").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"txt").unwrap();

        let found = discover_audio_files(dir.path()).unwrap();
        let names: Vec<String> = found
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        assert_eq!(names, vec!["01 - Track.flac", "02 - Track.opus"]);
    }

    #[tokio::test]
    async fn mornye_backend_search_health_and_failure_fallback_status() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&calls);
        let (url, seen) = serve_fn(move |req| {
            calls_clone.fetch_add(1, Ordering::SeqCst);
            if req.target == "/healthz" {
                Reply {
                    status: 200,
                    body: r#"{"status":"ok"}"#.into(),
                }
            } else if req.target == "/api/v1/sources" {
                Reply {
                    status: 200,
                    body: r#"{"search_providers":["spotify","apple-music"]}"#.into(),
                }
            } else if req.target.starts_with("/api/v1/search") {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "tracks": [{
                            "id": "sp1",
                            "title": "Digital Love",
                            "artists": ["Daft Punk"],
                            "album": "Discovery",
                            "duration_ms": 301000,
                            "external_url": "https://open.spotify.com/track/digital-love",
                            "provider": "spotify"
                        }],
                        "albums": []
                    })
                    .to_string(),
                }
            } else if req.target == "/api/v1/downloads" && req.method == "POST" {
                Reply {
                    status: 202,
                    body: r#"{"id":"mornye-job-1","status":"queued"}"#.into(),
                }
            } else if req.target == "/api/v1/downloads/mornye-job-1" {
                Reply {
                    status: 200,
                    body: r#"{"id":"mornye-job-1","status":"failed","error":"429 rate limited"}"#
                        .into(),
                }
            } else {
                Reply {
                    status: 404,
                    body: r#"{"detail":"not found"}"#.into(),
                }
            }
        });

        let temp = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineSettings {
            download_path: temp.path().to_path_buf(),
            mornye_download_path: None,
            instance: "test-inst".into(),
            url,
            token: Some("tok-1".into()),
        })
        .unwrap();
        let backend = MornyeBackend::new(engine);

        backend.health_check().await.unwrap();

        let spec = SearchSpec::of(
            None,
            vec![shared::metadata::Track {
                id: "t1".into(),
                title: "Digital Love".into(),
                artist: "Daft Punk".into(),
                album_id: None,
                album_title: Some("Discovery".into()),
                release_date: None,
                duration: Some("05:01".into()),
                mbid: None,
                release_mbid: None,
            }],
        );
        let sid = backend.start_search(&spec).await.unwrap();
        let mut res = backend.poll_search(&sid).await.unwrap();
        for _ in 0..20 {
            if res.state != SearchState::InProgress {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            res = backend.poll_search(&sid).await.unwrap();
        }
        assert_eq!(res.state, SearchState::Completed);
        assert_eq!(res.groups.len(), 1);
        let item = res.groups[0].items[0].clone();
        assert_eq!(item.backend, BACKEND_ID);
        assert_eq!(item.source, "mornye:spotify");

        let req_id = backend.new_request();
        let queued = backend
            .download(vec![item.clone()], "batch-1", &req_id, "user-1")
            .await
            .unwrap();
        assert_eq!(queued.len(), 1);
        assert!(matches!(queued[0].status, EnqueueStatus::Enqueued));

        // Wait for polling task to observe the "failed" state and map RetryAdvice::OtherSource
        let mut final_row = None;
        for _ in 0..40 {
            if let Some(row) = backend.get_download(&item.source, &queued[0].id).await.unwrap() {
                if matches!(row.state, DownloadState::Failed(_)) {
                    final_row = Some(row);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let failed = final_row.expect("transfer should reach Failed state");
        assert_eq!(
            failed.failure.as_ref().map(|f| f.retry),
            Some(RetryAdvice::OtherSource)
        );
        assert!(!seen.lock().unwrap().is_empty());
    }
}
