//! Web UI helpers & components for Mornye multi-provider search, source badges,
//! paste-a-link preview, and Download Options batch acquisition.

use std::collections::HashSet;

use dioxus::prelude::*;
use shared::mornye::{
    source_display_name, MornyeAcquireBackend, MornyeAcquireBatchRequest,
    MornyeAcquireBatchResponse, MornyeAcquireQuality, MornyeAcquireTrack, MornyeResolveResponse,
    MornyeSearchResponse, MornyeSourcesResponse,
};
use ui::{IconCheck, IconDownload, IconLoader, IconMusic, IconX};

#[cfg(feature = "web")]
const MORNYE_PROVIDERS_STORAGE_KEY: &str = "soulbeet.mornye.providers.v1";

pub const DEFAULT_PROVIDER_CHIPS: &[(&str, &str)] = &[
    ("spotify", "Spotify"),
    ("apple_music", "Apple Music"),
    ("youtube_music", "YT Music"),
    ("deezer", "Deezer"),
];

pub fn load_saved_providers() -> Option<Vec<String>> {
    #[cfg(feature = "web")]
    {
        let storage = web_sys::window().and_then(|w| w.local_storage().ok().flatten())?;
        let raw = storage.get_item(MORNYE_PROVIDERS_STORAGE_KEY).ok().flatten()?;
        serde_json::from_str::<Vec<String>>(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

pub fn save_providers(providers: &[String]) {
    #[cfg(feature = "web")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if let Ok(json) = serde_json::to_string(providers) {
                let _ = storage.set_item(MORNYE_PROVIDERS_STORAGE_KEY, &json);
            }
        }
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = providers;
    }
}

/// Provider-tinted Tailwind classes for compact source badges.
pub fn source_badge_classes(source: &str) -> &'static str {
    match source.trim().to_ascii_lowercase().as_str() {
        "spotify" | "spotify-web" => {
            "bg-emerald-500/15 border-emerald-500/35 text-emerald-300"
        }
        "apple_music" | "apple-music" | "apple" => {
            "bg-rose-500/15 border-rose-500/35 text-rose-300"
        }
        "youtube_music" | "youtube-music" | "ytmusic-spotiflac" | "yt_music" | "youtube" => {
            "bg-amber-500/15 border-amber-500/35 text-amber-300"
        }
        "deezer" => "bg-violet-500/15 border-violet-500/35 text-violet-300",
        "tidal" | "tidal-web" => "bg-cyan-500/15 border-cyan-500/35 text-cyan-300",
        "qobuz" | "qobuz-web" => "bg-sky-500/15 border-sky-500/35 text-sky-300",
        _ => "bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary",
    }
}

#[component]
pub fn SourceBadge(source: String) -> Element {
    let label = source_display_name(&source);
    let cls = source_badge_classes(&source);
    rsx! {
        span {
            class: "inline-flex items-center shrink-0 px-1.5 py-0.5 rounded-[6px] border tabular-nums-mono text-[10px] font-medium tracking-wide {cls}",
            "{label}"
        }
    }
}

#[cfg(feature = "web")]
pub(crate) async fn fetch_json<T: serde::de::DeserializeOwned>(
    method: &str,
    path: &str,
    body: Option<String>,
    timeout_ms: u32,
) -> Result<T, String> {
    use futures::future::{select, Either};
    use futures::pin_mut;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;
    let controller = web_sys::AbortController::new().ok();
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    if let Some(ref ctrl) = controller {
        let signal = ctrl.signal();
        init.set_signal(Some(&signal));
    }
    if let Some(json_body) = body {
        let headers = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &headers,
            &wasm_bindgen::JsValue::from_str("Content-Type"),
            &wasm_bindgen::JsValue::from_str("application/json"),
        );
        init.set_headers(&headers.into());
        init.set_body(&wasm_bindgen::JsValue::from_str(&json_body));
    }

    let fetch_fut = JsFuture::from(window.fetch_with_str_and_init(path, &init));
    let timeout_fut = ui::sleep_ms(timeout_ms);
    pin_mut!(fetch_fut);
    pin_mut!(timeout_fut);

    let resp_val = match select(fetch_fut, timeout_fut).await {
        Either::Left((res, _)) => res.map_err(|_| "Network request failed".to_string())?,
        Either::Right((_, _)) => {
            if let Some(ref ctrl) = controller {
                ctrl.abort();
            }
            return Err("Request timed out".to_string());
        }
    };

    let resp: web_sys::Response = resp_val
        .dyn_into()
        .map_err(|_| "Unexpected fetch response".to_string())?;
    let status = resp.status();
    let text_promise = resp
        .text()
        .map_err(|_| "Could not read response body".to_string())?;
    let text_val = JsFuture::from(text_promise)
        .await
        .map_err(|_| "Failed reading response text".to_string())?;
    let text = text_val.as_string().unwrap_or_default();

    if !resp.ok() {
        if let Ok(err_json) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(msg) = err_json
                .get("error")
                .or_else(|| err_json.get("detail"))
                .and_then(|v| v.as_str())
            {
                return Err(msg.to_string());
            }
        }
        return Err(format!("HTTP {status}"));
    }

    serde_json::from_str::<T>(&text).map_err(|e| format!("Invalid server response: {e}"))
}

#[cfg(feature = "web")]
fn encode_query_component(raw: &str) -> String {
    js_sys::encode_uri_component(raw)
        .as_string()
        .unwrap_or_else(|| raw.to_string())
}

pub async fn fetch_mornye_sources() -> Result<MornyeSourcesResponse, String> {
    #[cfg(feature = "web")]
    {
        fetch_json("GET", "/api/mornye/sources", None, 8_000).await
    }
    #[cfg(not(feature = "web"))]
    {
        Ok(MornyeSourcesResponse::default())
    }
}

pub async fn fetch_mornye_search(
    query: &str,
    sources: &[String],
    limit: usize,
) -> Result<MornyeSearchResponse, String> {
    #[cfg(feature = "web")]
    {
        let q = encode_query_component(query);
        let s = encode_query_component(&sources.join(","));
        let path = format!("/api/mornye/search?q={q}&sources={s}&limit={limit}");
        fetch_json("GET", &path, None, 15_000).await
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (query, sources, limit);
        Ok(MornyeSearchResponse::default())
    }
}

pub async fn resolve_mornye_url(url: &str) -> Result<MornyeResolveResponse, String> {
    #[cfg(feature = "web")]
    {
        let body = serde_json::json!({ "url": url }).to_string();
        fetch_json("POST", "/api/mornye/resolve", Some(body), 25_000).await
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = url;
        Err("Not available outside browser".to_string())
    }
}

pub async fn acquire_mornye_batch(
    req: &MornyeAcquireBatchRequest,
) -> Result<MornyeAcquireBatchResponse, String> {
    #[cfg(feature = "web")]
    {
        let body = serde_json::to_string(req).map_err(|e| e.to_string())?;
        fetch_json("POST", "/api/mornye/acquire-batch", Some(body), 15_000).await
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = req;
        Err("Not available outside browser".to_string())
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
    let owned_count = state.tracks.iter().filter(|t| t.in_library).count();
    let mut skip_in_library = use_signal(|| owned_count > 0 && state.tracks.len() > 1);

    let total_count = state.tracks.len();
    let effective_count = if skip_in_library() {
        total_count.saturating_sub(owned_count)
    } else {
        total_count
    };

    rsx! {
        div {
            class: "fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-end sm:items-center justify-center p-0 sm:p-4",
            role: "dialog",
            aria_modal: "true",
            aria_label: "Download Options",
            onclick: move |_| {
                if !submitting {
                    on_close.call(());
                }
            },
            div {
                class: "w-full sm:max-w-lg rounded-t-[20px] sm:rounded-[16px] bg-beet-surface border border-beet-border-default shadow-2xl p-5 space-y-5 max-h-[90dvh] overflow-y-auto",
                onclick: move |evt| evt.stop_propagation(),

                // Header
                div { class: "flex items-start justify-between gap-3",
                    div { class: "min-w-0",
                        h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                            "Download Options"
                        }
                        p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                            "{state.title} · {total_count} track(s)"
                        }
                    }
                    button {
                        r#type: "button",
                        aria_label: "Close download options",
                        disabled: submitting,
                        class: "w-8 h-8 inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        IconX { size: 16 }
                    }
                }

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

                // Skip owned toggle (when applicable)
                if owned_count > 0 {
                    label { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle cursor-pointer",
                        div {
                            div { class: "text-[13px] font-medium text-beet-text-primary",
                                "Skip tracks already in library"
                            }
                            div { class: "text-[11px] text-beet-text-tertiary",
                                "{owned_count} of {total_count} already in your Navidrome library"
                            }
                        }
                        input {
                            r#type: "checkbox",
                            checked: skip_in_library(),
                            disabled: submitting,
                            class: "w-4 h-4 accent-emerald-500 cursor-pointer",
                            onchange: move |evt| skip_in_library.set(evt.checked()),
                        }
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
                            class: "w-4 h-4 accent-emerald-500 cursor-pointer",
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
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                        "{err}"
                    }
                }

                // Footer actions
                div { class: "flex items-center justify-end gap-2 pt-1",
                    button {
                        r#type: "button",
                        disabled: submitting,
                        class: "h-9 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-subtle text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "Cancel"
                    }
                    button {
                        r#type: "button",
                        disabled: submitting || (effective_count == 0 && !create_playlist()),
                        class: "inline-flex items-center gap-2 h-9 px-4 rounded-[10px] bg-beet-leaf-solid hover:bg-beet-leaf-solid/90 text-[13px] font-semibold text-white disabled:opacity-50 cursor-pointer",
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
            }
        }
    }
}

/// Normalized key matching a Mornye track across search, preview, and active transfers.
pub fn mornye_track_key(title: &str, artist: &str) -> String {
    format!(
        "{}|{}",
        title.trim().to_ascii_lowercase(),
        artist.trim().to_ascii_lowercase()
    )
}

#[component]
pub fn MornyeResolvePreviewCard(
    preview: MornyeResolveResponse,
    on_close: EventHandler<()>,
    on_open_options: EventHandler<MornyeDownloadOptionsState>,
    #[props(default)] queued_keys: HashSet<String>,
) -> Element {
    let mut selected = use_signal(|| {
        (0..preview.tracks.len()).collect::<HashSet<usize>>()
    });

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
                        if let Some(ref cover) = preview.cover_url {
                            img {
                                src: "{cover}",
                                alt: "{preview.title}",
                                class: "w-full h-full object-cover",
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
                        class: "inline-flex items-center gap-2 h-10 px-4 rounded-full bg-beet-leaf-solid hover:bg-beet-leaf-solid/90 text-[13px] font-semibold text-white shadow-sm transition-colors cursor-pointer",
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
                                    class: "w-4 h-4 shrink-0 accent-emerald-500 cursor-pointer",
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
                                {
                                    let track_key = mornye_track_key(&track.title, &track.artist);
                                    let is_queued = queued_keys.contains(&track_key);
                                    if is_queued {
                                        rsx! {
                                            span {
                                                class: "inline-flex items-center gap-1 h-7 px-2.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-[11px] font-medium text-beet-leaf-text shrink-0",
                                                title: "Queued in Transfers",
                                                IconCheck { size: 11 }
                                                span { class: "hidden sm:inline", "Queued" }
                                            }
                                        }
                                    } else {
                                        rsx! {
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_badges_have_distinct_provider_styling() {
        assert!(source_badge_classes("spotify").contains("emerald"));
        assert!(source_badge_classes("apple_music").contains("rose"));
        assert!(source_badge_classes("youtube_music").contains("amber"));
        assert!(source_badge_classes("deezer").contains("violet"));
        assert!(source_badge_classes("tidal").contains("cyan"));
        assert!(source_badge_classes("qobuz").contains("sky"));
    }
}
