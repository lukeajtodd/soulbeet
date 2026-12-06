//! Desktop Mornye client helpers & 4-step Search / Paste-a-Link / Download Options UI.

use std::collections::HashSet;
use std::time::Duration;

use client_core::models::SoulbeetAuth;
use dioxus::prelude::*;
use serde::Deserialize;
use shared::mornye::{
    source_display_name, validate_acquire_batch_request, MornyeAcquireBackend,
    MornyeAcquireBatchRequest, MornyeAcquireBatchResponse, MornyeAcquireQuality,
    MornyeAcquireTrack, MornyeResolveRequest, MornyeResolveResponse, MornyeSearchResponse,
    MornyeSourcesResponse,
};
use ui::{IconCheck, IconDownload, IconLoader, IconMusic, IconX, Modal};

pub const DEFAULT_PROVIDER_CHIPS: &[(&str, &str)] = &[
    ("spotify", "Spotify"),
    ("apple_music", "Apple Music"),
    ("youtube_music", "YT Music"),
    ("deezer", "Deezer"),
];

const MORNYE_SOURCES_TIMEOUT: Duration = Duration::from_secs(8);
const MORNYE_SEARCH_TIMEOUT: Duration = Duration::from_secs(15);
const MORNYE_RESOLVE_TIMEOUT: Duration = Duration::from_secs(25);
const MORNYE_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(15);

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
        error: Option<String>,
        detail: Option<String>,
        message: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_str::<ServerMsg>(trimmed) {
        if let Some(msg) = parsed.error.or(parsed.detail).or(parsed.message) {
            if !msg.trim().is_empty() {
                return msg;
            }
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<!doctype") || lower.starts_with("<html") {
        return format!("HTTP {status}");
    }
    format!("HTTP {status}: {trimmed}")
}

/// Builds `{base}/api/mornye/search?q=<q>&sources=<csv>&limit=<n>` with proper query encoding.
pub fn build_mornye_search_url(
    base: &str,
    query: &str,
    sources: &[String],
    limit: usize,
) -> Result<String, String> {
    let clean_base = base.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("Soulbeet server URL is not configured.".to_string());
    }
    let mut url = url::Url::parse(&format!("{clean_base}/api/mornye/search"))
        .map_err(|e| format!("Invalid Soulbeet base URL: {e}"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("q", query);
        pairs.append_pair("sources", &sources.join(","));
        pairs.append_pair("limit", &limit.to_string());
    }
    Ok(url.into())
}

/// `GET {base}/api/mornye/sources`
pub async fn fetch_mornye_sources(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<MornyeSourcesResponse, String> {
    let clean_base = base.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("Soulbeet server URL is not configured.".to_string());
    }
    let url = format!("{clean_base}/api/mornye/sources");
    let resp = attach_auth(client.get(&url).timeout(MORNYE_SOURCES_TIMEOUT), auth)
        .send()
        .await
        .map_err(|e| format!("Could not load Mornye sources: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<MornyeSourcesResponse>()
        .await
        .map_err(|e| format!("Invalid Mornye sources response: {e}"))
}

/// `GET {base}/api/mornye/search?q=<q>&sources=<csv>&limit=<n>`
pub async fn fetch_mornye_search(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    query: &str,
    sources: &[String],
    limit: usize,
) -> Result<MornyeSearchResponse, String> {
    let url = build_mornye_search_url(base, query, sources, limit)?;
    let resp = attach_auth(client.get(&url).timeout(MORNYE_SEARCH_TIMEOUT), auth)
        .send()
        .await
        .map_err(|e| format!("Mornye search failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<MornyeSearchResponse>()
        .await
        .map_err(|e| format!("Invalid Mornye search response: {e}"))
}

/// `POST {base}/api/mornye/resolve`
pub async fn resolve_mornye_url(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    target_url: &str,
) -> Result<MornyeResolveResponse, String> {
    let clean_base = base.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("Soulbeet server URL is not configured.".to_string());
    }
    let url = format!("{clean_base}/api/mornye/resolve");
    let body = MornyeResolveRequest {
        url: target_url.trim().to_string(),
    };
    let resp = attach_auth(
        client
            .post(&url)
            .timeout(MORNYE_RESOLVE_TIMEOUT)
            .json(&body),
        auth,
    )
    .send()
    .await
    .map_err(|e| format!("Could not resolve link: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<MornyeResolveResponse>()
        .await
        .map_err(|e| format!("Invalid resolve response: {e}"))
}

/// `POST {base}/api/mornye/acquire-batch`
pub async fn acquire_mornye_batch(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    req: &MornyeAcquireBatchRequest,
) -> Result<MornyeAcquireBatchResponse, String> {
    validate_acquire_batch_request(req)?;
    let clean_base = base.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("Soulbeet server URL is not configured.".to_string());
    }
    let url = format!("{clean_base}/api/mornye/acquire-batch");
    let resp = attach_auth(
        client
            .post(&url)
            .timeout(MORNYE_ACQUIRE_TIMEOUT)
            .json(req),
        auth,
    )
    .send()
    .await
    .map_err(|e| format!("Batch queue request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(extract_http_error(resp).await);
    }
    resp.json::<MornyeAcquireBatchResponse>()
        .await
        .map_err(|e| format!("Invalid acquire-batch response: {e}"))
}

/// Returns enabled provider chips from `/api/mornye/sources`, falling back to defaults.
pub fn resolve_provider_chips(sources: Option<&MornyeSourcesResponse>) -> Vec<(String, String)> {
    let from_api: Vec<(String, String)> = sources
        .map(|s| {
            s.search_providers
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    let label = if p.name.trim().is_empty() {
                        source_display_name(&p.id).to_string()
                    } else {
                        p.name.clone()
                    };
                    (p.id.clone(), label)
                })
                .collect()
        })
        .unwrap_or_default();

    if from_api.is_empty() {
        DEFAULT_PROVIDER_CHIPS
            .iter()
            .map(|(id, name)| ((*id).to_string(), (*name).to_string()))
            .collect()
    } else {
        from_api
    }
}

/// Picks initial active providers from saved preferences or enabled server defaults.
pub fn initial_selected_providers(
    saved: Option<&[String]>,
    sources: &MornyeSourcesResponse,
) -> Vec<String> {
    let available_ids: Vec<String> = resolve_provider_chips(Some(sources))
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    if let Some(prev) = saved {
        let filtered: Vec<String> = prev
            .iter()
            .filter(|id| available_ids.iter().any(|a| a == *id))
            .cloned()
            .collect();
        return filtered;
    }
    available_ids
}

/// Toggles a provider ID inside the selected provider list while preserving chip order.
pub fn toggle_provider_selection(current: &[String], provider_id: &str) -> Vec<String> {
    let mut next = current.to_vec();
    if let Some(pos) = next.iter().position(|x| x == provider_id) {
        next.remove(pos);
    } else {
        next.push(provider_id.to_string());
    }
    next
}

/// Inline CSS colors for compact source badges (independent of Tailwind JIT purge state).
pub fn source_badge_style(source: &str) -> &'static str {
    match source.trim().to_ascii_lowercase().as_str() {
        "spotify" | "spotify-web" => {
            "background-color: rgba(16, 185, 129, 0.16); border-color: rgba(16, 185, 129, 0.38); color: #6ee7b7;"
        }
        "apple_music" | "apple-music" | "apple" => {
            "background-color: rgba(244, 63, 94, 0.16); border-color: rgba(244, 63, 94, 0.38); color: #fda4af;"
        }
        "youtube_music" | "youtube-music" | "ytmusic-spotiflac" | "yt_music" | "youtube" => {
            "background-color: rgba(245, 158, 11, 0.16); border-color: rgba(245, 158, 11, 0.38); color: #fcd34d;"
        }
        "deezer" => {
            "background-color: rgba(139, 92, 246, 0.16); border-color: rgba(139, 92, 246, 0.38); color: #c4b5fd;"
        }
        "tidal" | "tidal-web" => {
            "background-color: rgba(6, 182, 212, 0.16); border-color: rgba(6, 182, 212, 0.38); color: #67e8f9;"
        }
        "qobuz" | "qobuz-web" => {
            "background-color: rgba(14, 165, 233, 0.16); border-color: rgba(14, 165, 233, 0.38); color: #7dd3fc;"
        }
        _ => "background-color: var(--beet-surface-high); border-color: var(--beet-border-subtle); color: var(--beet-text-secondary);",
    }
}

#[component]
pub fn SourceBadge(source: String) -> Element {
    let label = source_display_name(&source);
    let badge_style = source_badge_style(&source);
    rsx! {
        span {
            class: "inline-flex items-center shrink-0 px-1.5 py-0.5 rounded-[6px] border tabular-nums-mono text-[10px] font-medium tracking-wide",
            style: "{badge_style}",
            "{label}"
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MornyeDownloadOptionsState {
    pub title: String,
    pub tracks: Vec<MornyeAcquireTrack>,
    pub default_create_playlist: bool,
    pub suggested_playlist_name: String,
}

#[component]
pub fn MornyeDownloadOptionsModal(
    state: MornyeDownloadOptionsState,
    submitting: bool,
    error: Option<String>,
    on_close: EventHandler<()>,
    on_submit: EventHandler<MornyeAcquireBatchRequest>,
) -> Element {
    let mut backend = use_signal(|| MornyeAcquireBackend::Auto);
    let mut quality = use_signal(|| MornyeAcquireQuality::Lossless);
    let mut create_playlist = use_signal(|| state.default_create_playlist);
    let mut playlist_name = use_signal(|| state.suggested_playlist_name.clone());
    let mut skip_in_library = use_signal(|| true);

    let total_count = state.tracks.len();
    let owned_count = state.tracks.iter().filter(|t| t.in_library).count();
    let effective_count = if skip_in_library() {
        total_count.saturating_sub(owned_count)
    } else {
        total_count
    };

    let footer = rsx! {
        div { class: "flex items-center justify-end gap-2 w-full",
            button {
                r#type: "button",
                disabled: submitting,
                class: "h-9 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-subtle text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-50 cursor-pointer",
                onclick: move |_| on_close.call(()),
                "Cancel"
            }
            button {
                r#type: "button",
                disabled: submitting || (effective_count == 0 && !create_playlist()),
                class: "inline-flex items-center gap-2 h-9 px-4 rounded-[10px] bg-beet-leaf-solid hover:bg-beet-leaf-solid/90 text-[13px] font-semibold text-beet-leaf-ink disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer",
                onclick: move |_| {
                    let pl_name = if create_playlist() {
                        let trimmed = playlist_name.peek().trim().to_string();
                        if trimmed.is_empty() {
                            Some(state.suggested_playlist_name.clone())
                        } else {
                            Some(trimmed)
                        }
                    } else {
                        None
                    };
                    on_submit.call(MornyeAcquireBatchRequest {
                        tracks: state.tracks.clone(),
                        backend: backend(),
                        quality: quality(),
                        create_playlist: create_playlist(),
                        playlist_name: pl_name,
                        skip_in_library: skip_in_library(),
                    });
                },
                if submitting {
                    IconLoader { size: 14, class: "animate-spin".to_string() }
                    span { "Queueing..." }
                } else {
                    IconDownload { size: 14 }
                    span {
                        if effective_count == 1 {
                            "Queue 1 Track"
                        } else {
                            "Queue {effective_count} Tracks"
                        }
                    }
                }
            }
        }
    };

    rsx! {
        Modal {
            on_close: move |_| {
                if !submitting {
                    on_close.call(());
                }
            },
            header: rsx! {
                div { class: "min-w-0",
                    h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                        "Download Options"
                    }
                    p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                        "{state.title} · {total_count} track(s)"
                    }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                // Download From
                div { class: "space-y-2",
                    label { class: "block text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "Download From"
                    }
                    div { class: "grid grid-cols-1 sm:grid-cols-3 gap-2",
                        for (choice, label, subtitle) in [
                            (MornyeAcquireBackend::Auto, "Mornye Lossless Auto", "Lossless + Soulseek fallback"),
                            (MornyeAcquireBackend::YoutubeMusic, "YouTube Music", "Opus / M4A fast stream"),
                            (MornyeAcquireBackend::Slskd, "Soulseek", "P2P network direct"),
                        ] {
                            {
                                let active = backend() == choice;
                                let cls = if active {
                                    "bg-beet-leaf-surface border-beet-leaf-solid text-beet-text-primary"
                                } else {
                                    "bg-beet-surface-low border-beet-border-subtle text-beet-text-secondary hover:border-beet-border-default hover:text-beet-text-primary"
                                };
                                rsx! {
                                    button {
                                        key: "{label}",
                                        r#type: "button",
                                        disabled: submitting,
                                        class: "p-3 rounded-[10px] border text-left transition-colors cursor-pointer {cls}",
                                        onclick: move |_| {
                                            backend.set(choice);
                                            if choice == MornyeAcquireBackend::YoutubeMusic {
                                                quality.set(MornyeAcquireQuality::Best);
                                            }
                                        },
                                        div { class: "text-[13px] font-semibold leading-tight", "{label}" }
                                        div { class: "text-[11px] text-beet-text-tertiary mt-1", "{subtitle}" }
                                    }
                                }
                            }
                        }
                    }
                }

                // Select Quality
                div { class: "space-y-2",
                    label { class: "block text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "Select Quality"
                    }
                    div { class: "grid grid-cols-2 gap-2",
                        for (q_choice, q_label, q_sub) in [
                            (MornyeAcquireQuality::Lossless, "FLAC Lossless", "16-bit / 24-bit FLAC"),
                            (MornyeAcquireQuality::Best, "Best Audio (Opus/M4A)", "Highest lossy / stream"),
                        ] {
                            {
                                let active = quality() == q_choice;
                                let ytm_disabled = backend() == MornyeAcquireBackend::YoutubeMusic
                                    && q_choice == MornyeAcquireQuality::Lossless;
                                let cls = if ytm_disabled {
                                    "bg-beet-sunken border-beet-border-subtle text-beet-text-disabled opacity-50 cursor-not-allowed"
                                } else if active {
                                    "bg-beet-accent-surface border-beet-accent/50 text-beet-accent-text cursor-pointer"
                                } else {
                                    "bg-beet-surface-low border-beet-border-subtle text-beet-text-secondary hover:border-beet-border-default hover:text-beet-text-primary cursor-pointer"
                                };
                                rsx! {
                                    button {
                                        key: "{q_label}",
                                        r#type: "button",
                                        disabled: submitting || ytm_disabled,
                                        class: "p-3 rounded-[10px] border text-left transition-colors {cls}",
                                        onclick: move |_| quality.set(q_choice),
                                        div { class: "text-[13px] font-semibold leading-tight", "{q_label}" }
                                        div { class: "text-[11px] opacity-80 mt-1", "{q_sub}" }
                                    }
                                }
                            }
                        }
                    }
                }

                // Skip Already in Library toggle (default ON)
                label { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle cursor-pointer",
                    div {
                        div { class: "text-[13px] font-medium text-beet-text-primary",
                            "Skip Already in Library"
                        }
                        div { class: "text-[11px] text-beet-text-tertiary",
                            if owned_count > 0 {
                                "{owned_count} of {total_count} already in your library"
                            } else {
                                "Automatically skip tracks already in your library"
                            }
                        }
                    }
                    input {
                        r#type: "checkbox",
                        checked: skip_in_library(),
                        disabled: submitting,
                        class: "w-4 h-4 cursor-pointer",
                        style: "accent-color: #00e58d;",
                        onchange: move |evt| skip_in_library.set(evt.checked()),
                    }
                }

                // Create Playlist in Library toggle
                div { class: "p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle space-y-2.5",
                    label { class: "flex items-center justify-between gap-3 cursor-pointer",
                        div {
                            div { class: "text-[13px] font-medium text-beet-text-primary",
                                "Create Playlist in Library"
                            }
                            div { class: "text-[11px] text-beet-text-tertiary",
                                "Creates or updates a Navidrome playlist after import"
                            }
                        }
                        input {
                            r#type: "checkbox",
                            checked: create_playlist(),
                            disabled: submitting,
                            class: "w-4 h-4 cursor-pointer",
                            style: "accent-color: #00e58d;",
                            onchange: move |evt| create_playlist.set(evt.checked()),
                        }
                    }
                    if create_playlist() {
                        input {
                            r#type: "text",
                            value: "{playlist_name}",
                            placeholder: "Playlist name",
                            disabled: submitting,
                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:outline-none focus:border-beet-leaf-solid",
                            oninput: move |evt| playlist_name.set(evt.value()),
                        }
                    }
                }

                if let Some(ref err) = error {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }
            }
        }
    }
}

#[component]
pub fn MornyeResolvePreviewCard(
    preview: MornyeResolveResponse,
    on_close: EventHandler<()>,
    on_open_options: EventHandler<MornyeDownloadOptionsState>,
) -> Element {
    let mut selected = use_signal(|| (0..preview.tracks.len()).collect::<HashSet<usize>>());
    let mut cover_failed = use_signal(|| false);

    let total = preview.tracks.len();
    let in_lib_count = preview.tracks.iter().filter(|t| t.in_library).count();
    let missing_count = total.saturating_sub(in_lib_count);
    let selected_count = selected.read().len();

    let to_acquire_track = |t: &shared::mornye::MornyeResolvedTrack| MornyeAcquireTrack {
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        duration_s: t.duration_s,
        external_url: t.external_url.clone(),
        isrc: t.isrc.clone(),
        in_library: t.in_library,
    };

    let all_tracks: Vec<MornyeAcquireTrack> = preview.tracks.iter().map(to_acquire_track).collect();
    let default_playlist = preview.kind.eq_ignore_ascii_case("playlist");

    rsx! {
        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-default p-4 sm:p-5 space-y-4",
            // Header with artwork + metadata + Download All
            div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-4 border-b border-beet-border-subtle pb-4",
                div { class: "flex items-center gap-3.5 min-w-0",
                    div { class: "w-16 h-16 sm:w-20 sm:h-20 shrink-0 rounded-[10px] bg-beet-surface border border-beet-border-subtle overflow-hidden flex items-center justify-center",
                        if let Some(ref cover) = preview.cover_url.as_ref().filter(|_| !cover_failed()) {
                            img {
                                src: "{cover}",
                                alt: "{preview.title}",
                                class: "w-full h-full object-cover",
                                onerror: move |_| cover_failed.set(true),
                            }
                        } else {
                            IconMusic { size: 26, class: "text-beet-text-disabled".to_string() }
                        }
                    }
                    div { class: "min-w-0 space-y-1",
                        div { class: "flex flex-wrap items-center gap-2",
                            SourceBadge { source: preview.source.clone() }
                            span { class: "px-1.5 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[10px] uppercase tracking-wider text-beet-text-tertiary",
                                "{preview.kind}"
                            }
                        }
                        h2 { class: "text-[17px] sm:text-[19px] font-semibold text-beet-text-primary truncate",
                            "{preview.title}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary tabular-nums-mono",
                            "{preview.track_count} tracks · {in_lib_count} in library · {missing_count} missing"
                        }
                    }
                }

                div { class: "flex flex-wrap items-center gap-2 shrink-0",
                    button {
                        r#type: "button",
                        disabled: all_tracks.is_empty(),
                        class: "inline-flex items-center gap-2 h-10 px-4 rounded-full bg-beet-leaf-solid hover:bg-beet-leaf-solid/90 text-[13px] font-semibold text-beet-leaf-ink shadow-sm transition-colors disabled:opacity-50 cursor-pointer",
                        onclick: {
                            let all_tracks = all_tracks.clone();
                            let title = preview.title.clone();
                            move |_| {
                                on_open_options.call(MornyeDownloadOptionsState {
                                    title: title.clone(),
                                    tracks: all_tracks.clone(),
                                    default_create_playlist: default_playlist,
                                    suggested_playlist_name: title.clone(),
                                });
                            }
                        },
                        IconDownload { size: 15 }
                        span { "Download All ({total})" }
                    }
                    if selected_count > 0 && selected_count < total {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-1.5 h-10 px-3.5 rounded-full bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-default text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer",
                            onclick: {
                                let preview_tracks = preview.tracks.clone();
                                let title = preview.title.clone();
                                move |_| {
                                    let sel = selected.peek();
                                    let chosen: Vec<MornyeAcquireTrack> = preview_tracks
                                        .iter()
                                        .enumerate()
                                        .filter(|(i, _)| sel.contains(i))
                                        .map(|(_, t)| MornyeAcquireTrack {
                                            title: t.title.clone(),
                                            artist: t.artist.clone(),
                                            album: t.album.clone(),
                                            duration_s: t.duration_s,
                                            external_url: t.external_url.clone(),
                                            isrc: t.isrc.clone(),
                                            in_library: t.in_library,
                                        })
                                        .collect();
                                    if !chosen.is_empty() {
                                        on_open_options.call(MornyeDownloadOptionsState {
                                            title: title.clone(),
                                            tracks: chosen,
                                            default_create_playlist: default_playlist,
                                            suggested_playlist_name: title.clone(),
                                        });
                                    }
                                }
                            },
                            "Download Selected ({selected_count})"
                        }
                    }
                    button {
                        r#type: "button",
                        aria_label: "Close link preview",
                        class: "w-9 h-9 inline-flex items-center justify-center rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        IconX { size: 15 }
                    }
                }
            }

            // Selection toolbar
            if total > 1 {
                div { class: "flex flex-wrap items-center justify-between gap-2 text-[12px] text-beet-text-secondary",
                    div { class: "flex items-center gap-3",
                        button {
                            r#type: "button",
                            class: "hover:text-beet-text-primary underline decoration-dotted underline-offset-4 cursor-pointer",
                            onclick: move |_| selected.set((0..total).collect()),
                            "Select all"
                        }
                        if missing_count > 0 && missing_count < total {
                            button {
                                r#type: "button",
                                class: "hover:text-beet-text-primary underline decoration-dotted underline-offset-4 cursor-pointer",
                                onclick: {
                                    let tracks = preview.tracks.clone();
                                    move |_| {
                                        let set: HashSet<usize> = tracks
                                            .iter()
                                            .enumerate()
                                            .filter(|(_, t)| !t.in_library)
                                            .map(|(i, _)| i)
                                            .collect();
                                        selected.set(set);
                                    }
                                },
                                "Select missing ({missing_count})"
                            }
                        }
                        button {
                            r#type: "button",
                            class: "hover:text-beet-text-primary underline decoration-dotted underline-offset-4 cursor-pointer",
                            onclick: move |_| selected.write().clear(),
                            "Clear"
                        }
                    }
                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                        "{selected_count} selected"
                    }
                }
            }

            // Scrollable tracklist
            div { class: "max-h-[420px] overflow-y-auto divide-y divide-beet-border-subtle/50 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                for (idx, track) in preview.tracks.iter().enumerate() {
                    {
                        let checked = selected.read().contains(&idx);
                        let dur = track.duration_s.map(|s| format!("{}:{:02}", s / 60, s % 60));
                        let single_track = to_acquire_track(track);
                        let single_title = track.title.clone();
                        rsx! {
                            div {
                                key: "resolved-{idx}",
                                class: "flex items-center gap-3 px-3 py-2.5 hover:bg-beet-surface-low transition-colors",
                                input {
                                    r#type: "checkbox",
                                    checked,
                                    class: "w-4 h-4 shrink-0 cursor-pointer",
                                    style: "accent-color: #00e58d;",
                                    onchange: move |evt| {
                                        let mut set = selected.write();
                                        if evt.checked() {
                                            set.insert(idx);
                                        } else {
                                            set.remove(&idx);
                                        }
                                    },
                                }
                                span { class: "w-6 text-right tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                    "{idx + 1}"
                                }
                                div { class: "flex-1 min-w-0",
                                    div { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                        "{track.title}"
                                    }
                                    div { class: "text-[12px] text-beet-text-secondary truncate",
                                        "{track.artist}"
                                        if let Some(ref alb) = track.album {
                                            span { class: "text-beet-text-tertiary", " · {alb}" }
                                        }
                                    }
                                }
                                if let Some(d) = dur {
                                    span { class: "hidden sm:inline tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                        "{d}"
                                    }
                                }
                                if track.in_library {
                                    span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf/30 text-[10px] font-medium text-beet-leaf-text shrink-0",
                                        IconCheck { size: 10 }
                                        span { "In Library" }
                                    }
                                } else {
                                    span { class: "hidden sm:inline-flex px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[10px] text-beet-text-tertiary shrink-0",
                                        "Missing"
                                    }
                                }
                                button {
                                    r#type: "button",
                                    title: "Acquire track",
                                    aria_label: "Acquire {track.title}",
                                    class: "inline-flex items-center gap-1 h-7 px-2.5 rounded-full bg-beet-surface-high hover:bg-beet-leaf-surface border border-beet-border-subtle hover:border-beet-leaf/40 text-[11px] font-medium text-beet-text-primary transition-colors cursor-pointer shrink-0",
                                    onclick: move |_| {
                                        on_open_options.call(MornyeDownloadOptionsState {
                                            title: single_title.clone(),
                                            tracks: vec![single_track.clone()],
                                            default_create_playlist: false,
                                            suggested_playlist_name: single_title.clone(),
                                        });
                                    },
                                    IconDownload { size: 12 }
                                    span { class: "hidden sm:inline", "Acquire" }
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
    use shared::mornye::{looks_like_music_url, MornyeProviderInfo};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let mut header_end = None;
        let mut content_len = 0usize;

        loop {
            let n = stream.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);

            if header_end.is_none() {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&buf[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                }
            }

            if let Some(end) = header_end {
                if buf.len() >= end + content_len {
                    break;
                }
            }
        }

        String::from_utf8_lossy(&buf).into_owned()
    }

    async fn write_http_response(
        stream: &mut tokio::net::TcpStream,
        status: &str,
        body: &str,
    ) {
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(resp.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn fetch_mornye_sources_sends_bearer_auth_and_parses_providers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            let lower = req.to_ascii_lowercase();
            assert!(req.starts_with("GET /api/mornye/sources "));
            assert!(lower.contains("authorization: bearer jwt-test-123"));

            let body = serde_json::json!({
                "available": true,
                "search_providers": [
                    { "id": "spotify", "name": "Spotify", "enabled": true },
                    { "id": "apple_music", "name": "Apple Music", "enabled": true },
                    { "id": "deezer", "name": "Deezer", "enabled": false }
                ],
                "download_sources": ["tidal", "qobuz"]
            })
            .to_string();
            write_http_response(&mut stream, "200 OK", &body).await;
        });

        let client = reqwest::Client::new();
        let auth = SoulbeetAuth::Bearer("jwt-test-123".to_string());
        let res = fetch_mornye_sources(&client, &format!("http://{addr}/"), Some(&auth))
            .await
            .expect("sources");
        assert!(res.available);
        assert_eq!(res.search_providers.len(), 3);
        assert_eq!(res.download_sources, vec!["tidal", "qobuz"]);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn fetch_mornye_search_encodes_query_and_parses_results() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            let first_line = req.lines().next().unwrap_or("");
            assert!(first_line.starts_with("GET /api/mornye/search?"));
            assert!(first_line.contains("q=Daft+Punk+%26+Co"));
            assert!(first_line.contains("sources=spotify%2Cyoutube_music"));
            assert!(first_line.contains("limit=15"));
            assert!(req.to_ascii_lowercase().contains("authorization: bearer tok-search"));

            let body = serde_json::json!({
                "query": "Daft Punk & Co",
                "sources": ["spotify", "youtube_music"],
                "tracks": [{
                    "id": "sp:1",
                    "title": "Digital Love",
                    "artist": "Daft Punk",
                    "album": "Discovery",
                    "duration_s": 298,
                    "source": "spotify",
                    "in_library": true
                }],
                "albums": [{
                    "id": "ytm:alb1",
                    "title": "Discovery",
                    "artist": "Daft Punk",
                    "external_url": "https://music.youtube.com/playlist?list=OLAK5uy_example",
                    "source": "youtube_music",
                    "in_library": false
                }],
                "playlists": [],
                "provider_errors": { "deezer": "timeout" }
            })
            .to_string();
            write_http_response(&mut stream, "200 OK", &body).await;
        });

        let client = reqwest::Client::new();
        let auth = SoulbeetAuth::Bearer("tok-search".to_string());
        let sources = vec!["spotify".to_string(), "youtube_music".to_string()];
        let res = fetch_mornye_search(
            &client,
            &format!("http://{addr}"),
            Some(&auth),
            "Daft Punk & Co",
            &sources,
            15,
        )
        .await
        .expect("search");
        assert_eq!(res.tracks.len(), 1);
        assert!(res.tracks[0].in_library);
        assert_eq!(res.albums.len(), 1);
        assert_eq!(
            res.provider_errors.get("deezer").map(String::as_str),
            Some("timeout")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn resolve_mornye_url_posts_url_and_parses_preview() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            assert!(req.starts_with("POST /api/mornye/resolve "));
            assert!(req.to_ascii_lowercase().contains("authorization: bearer tok-res"));
            let (_, body_raw) = req.split_once("\r\n\r\n").unwrap();
            let parsed: MornyeResolveRequest = serde_json::from_str(body_raw).unwrap();
            assert_eq!(
                parsed.url,
                "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M"
            );

            let resp_body = serde_json::json!({
                "title": "Today's Top Hits",
                "kind": "playlist",
                "source": "spotify",
                "cover_url": "https://cdn.example.com/cover.jpg",
                "track_count": 2,
                "tracks": [
                    { "index": 0, "title": "Song A", "artist": "Artist A", "in_library": true },
                    { "index": 1, "title": "Song B", "artist": "Artist B", "in_library": false }
                ]
            })
            .to_string();
            write_http_response(&mut stream, "200 OK", &resp_body).await;
        });

        let client = reqwest::Client::new();
        let auth = SoulbeetAuth::Bearer("tok-res".to_string());
        let resolved = resolve_mornye_url(
            &client,
            &format!("http://{addr}"),
            Some(&auth),
            " https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M ",
        )
        .await
        .expect("resolve");
        assert_eq!(resolved.kind, "playlist");
        assert_eq!(resolved.track_count, 2);
        assert!(resolved.tracks[0].in_library);
        assert!(!resolved.tracks[1].in_library);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn acquire_mornye_batch_posts_request_handles_202_and_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // 1. 202 Accepted response
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            assert!(req.starts_with("POST /api/mornye/acquire-batch "));
            let (_, body_raw) = req.split_once("\r\n\r\n").unwrap();
            let parsed: MornyeAcquireBatchRequest = serde_json::from_str(body_raw).unwrap();
            assert_eq!(parsed.backend, MornyeAcquireBackend::YoutubeMusic);
            assert_eq!(parsed.quality, MornyeAcquireQuality::Best);
            assert!(parsed.create_playlist);
            assert_eq!(parsed.playlist_name.as_deref(), Some("Roadtrip"));
            assert!(parsed.skip_in_library);

            write_http_response(
                &mut stream,
                "202 Accepted",
                r#"{"job_id":"job-42","queued_count":3}"#,
            )
            .await;

            // 2. 400 error response extraction
            let (mut stream2, _) = listener.accept().await.unwrap();
            let _req2 = read_http_request(&mut stream2).await;
            write_http_response(
                &mut stream2,
                "400 Bad Request",
                r#"{"error":"Mornye sidecar offline"}"#,
            )
            .await;
        });

        let client = reqwest::Client::new();
        let auth = SoulbeetAuth::Bearer("tok-acq".to_string());
        let payload = MornyeAcquireBatchRequest {
            tracks: vec![MornyeAcquireTrack {
                title: "Track One".into(),
                artist: "Artist One".into(),
                album: Some("Album One".into()),
                duration_s: Some(210),
                external_url: Some("https://music.example.com/track/1".into()),
                isrc: None,
                in_library: false,
            }],
            backend: MornyeAcquireBackend::YoutubeMusic,
            quality: MornyeAcquireQuality::Best,
            create_playlist: true,
            playlist_name: Some("Roadtrip".into()),
            skip_in_library: true,
        };

        let ok = acquire_mornye_batch(&client, &format!("http://{addr}"), Some(&auth), &payload)
            .await
            .expect("202 response");
        assert_eq!(ok.job_id, "job-42");
        assert_eq!(ok.queued_count, 3);

        let err = acquire_mornye_batch(&client, &format!("http://{addr}"), Some(&auth), &payload)
            .await
            .expect_err("400 error");
        assert_eq!(err, "Mornye sidecar offline");
        server.await.unwrap();
    }

    #[test]
    fn provider_chip_and_url_helpers_work_cleanly() {
        let sources = MornyeSourcesResponse {
            available: true,
            search_providers: vec![
                MornyeProviderInfo {
                    id: "spotify".into(),
                    name: "Spotify".into(),
                    enabled: true,
                },
                MornyeProviderInfo {
                    id: "youtube_music".into(),
                    name: "YT Music".into(),
                    enabled: true,
                },
                MornyeProviderInfo {
                    id: "deezer".into(),
                    name: "Deezer".into(),
                    enabled: false,
                },
            ],
            download_sources: vec![],
        };

        let chips = resolve_provider_chips(Some(&sources));
        assert_eq!(
            chips,
            vec![
                ("spotify".to_string(), "Spotify".to_string()),
                ("youtube_music".to_string(), "YT Music".to_string()),
            ]
        );

        let initial_default = initial_selected_providers(None, &sources);
        assert_eq!(initial_default, vec!["spotify", "youtube_music"]);

        let saved = vec!["youtube_music".to_string(), "deezer".to_string()];
        let restored = initial_selected_providers(Some(&saved), &sources);
        assert_eq!(restored, vec!["youtube_music"]);

        let toggled_off = toggle_provider_selection(&initial_default, "spotify");
        assert_eq!(toggled_off, vec!["youtube_music"]);
        let toggled_on = toggle_provider_selection(&toggled_off, "spotify");
        assert_eq!(toggled_on, vec!["youtube_music", "spotify"]);

        assert!(looks_like_music_url(
            "https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy"
        ));
        assert!(looks_like_music_url(
            "https://music.apple.com/us/album/example/123456"
        ));
        assert!(!looks_like_music_url("https://example.com/not-a-provider"));
        assert!(!looks_like_music_url("boards of canada"));

        assert_eq!(source_display_name("spotify"), "Spotify");
        assert_eq!(source_display_name("apple_music"), "Apple Music");
        assert_eq!(source_display_name("youtube_music"), "YT Music");
        assert_eq!(source_display_name("deezer"), "Deezer");
        assert!(source_badge_style("spotify").contains("16, 185, 129"));
        assert!(source_badge_style("apple_music").contains("244, 63, 94"));
        assert!(source_badge_style("youtube_music").contains("245, 158, 11"));
        assert!(source_badge_style("deezer").contains("139, 92, 246"));
    }
}
