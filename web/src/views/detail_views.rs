//! Dedicated URL detail routes for Navidrome entities:
//! - `/playlist/:id` (`PlaylistDetailPage`) with full CRUD & track reordering
//! - `/album/:id` (`AlbumDetailPage`)
//! - `/artist/:id` (`ArtistDetailPage`)
//! - `/track/:id` (`TrackDetailPage`)

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::metadata::{AlbumEdition, CatalogAlbumDetail};
use shared::recommendation::SeedRadioType;
use ui::{
    format_duration, friendly_error, resolve_playlist_mix_sleeve_slug, use_player,
    web_cover_art_url, ArtFallbackKind, ConfirmModal, CoverImage, IconArrowRight, IconChevronLeft,
    IconCloudCheck, IconCopy, IconDisc3, IconDownload, IconHeart, IconLibrary, IconListMusic,
    IconListPlus, IconLoader, IconMoreHorizontal, IconMusic, IconPencil, IconPlay, IconRadio,
    IconSearch, IconShare2, IconShuffle, IconTrash2, IconUser, IconX, PlayerTrack,
    PlaylistArtwork, SelectOption, ShareModalTarget, StudioSelect, TrackRow, TrackRowState,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_detail_with_links, fetch_album_tracks, fetch_artist_detail,
    fetch_playlist_detail_with_links, fetch_song_detail, SubsonicAlbumSummary,
    SubsonicArtistSummary, SubsonicPlaylistSummary, SubsonicSongDetail, SubsonicTrackLinks,
};
use crate::views::search::AlbumEditionsPickerModal;
use crate::web_player::use_studio;
use crate::Route;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DetailTrackSort {
    #[default]
    Default,
    TitleAz,
    ArtistAz,
    Duration,
}

impl DetailTrackSort {
    const ALL: [Self; 4] = [
        Self::Default,
        Self::TitleAz,
        Self::ArtistAz,
        Self::Duration,
    ];

    fn as_key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::TitleAz => "title",
            Self::ArtistAz => "artist",
            Self::Duration => "duration",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "title" => Self::TitleAz,
            "artist" => Self::ArtistAz,
            "duration" => Self::Duration,
            _ => Self::Default,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::TitleAz => "Title A–Z",
            Self::ArtistAz => "Artist A–Z",
            Self::Duration => "Duration",
        }
    }

    fn select_options() -> Vec<SelectOption> {
        Self::ALL
            .iter()
            .map(|sort| SelectOption::new(sort.as_key(), sort.label()))
            .collect()
    }
}

fn sort_detail_tracks(tracks: &[PlayerTrack], sort: DetailTrackSort) -> Vec<PlayerTrack> {
    let mut out = tracks.to_vec();
    match sort {
        DetailTrackSort::Default => {}
        DetailTrackSort::TitleAz => out.sort_by(|a, b| {
            a.title
                .to_ascii_lowercase()
                .cmp(&b.title.to_ascii_lowercase())
                .then_with(|| a.artist.to_ascii_lowercase().cmp(&b.artist.to_ascii_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        }),
        DetailTrackSort::ArtistAz => out.sort_by(|a, b| {
            a.artist
                .to_ascii_lowercase()
                .cmp(&b.artist.to_ascii_lowercase())
                .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        }),
        DetailTrackSort::Duration => out.sort_by(|a, b| {
            a.duration_secs
                .unwrap_or(u32::MAX)
                .cmp(&b.duration_secs.unwrap_or(u32::MAX))
                .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        }),
    }
    out
}

#[cfg(target_arch = "wasm32")]
fn shuffle_tracks(tracks: &mut [PlayerTrack]) {
    let len = tracks.len();
    for i in (1..len).rev() {
        let j = (js_sys::Math::random() * ((i + 1) as f64)).floor() as usize;
        tracks.swap(i, j.min(i));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn shuffle_tracks(tracks: &mut [PlayerTrack]) {
    let len = tracks.len();
    if len <= 1 {
        return;
    }
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
        ^ (len as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    if state == 0 {
        state = 0x9e37_79b9_7f4a_7c15;
    }
    for i in (1..len).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        tracks.swap(i, j);
    }
}

#[component]
fn DetailTrackSortBar(
    title: &'static str,
    count: usize,
    sort: DetailTrackSort,
    on_change: EventHandler<DetailTrackSort>,
) -> Element {
    rsx! {
        div { class: "flex flex-wrap items-center justify-between gap-3",
            div { class: "flex items-center gap-2",
                h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                    "{title}"
                }
                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                    "{count}"
                }
            }
            div { class: "flex items-center gap-2",
                span { class: "tabular-nums-mono text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                    "Sort"
                }
                StudioSelect {
                    value: sort.as_key().to_string(),
                    options: DetailTrackSort::select_options(),
                    aria_label: format!("Sort {title}"),
                    class: "w-36 sm:w-44 shrink-0".to_string(),
                    on_change: move |val: String| on_change.call(DetailTrackSort::from_key(&val)),
                }
            }
        }
    }
}

#[component]
fn OfflineSaveButton(
    tracks: Vec<PlayerTrack>,
    #[props(default)] album_id: Option<String>,
    offline_only: bool,
) -> Element {
    let studio = use_studio();
    let playable: Vec<PlayerTrack> = tracks
        .into_iter()
        .filter(|t| !t.id.trim().is_empty())
        .collect();
    let all_cached = !playable.is_empty() && playable.iter().all(|t| studio.is_track_cached(&t.id));
    let is_caching_any = playable.iter().any(|t| studio.is_caching_track(&t.id));
    let progress = studio.offline_cache_progress();

    let label = if is_caching_any {
        if let Some((done, total)) = progress {
            format!("Saving {done}/{total}...")
        } else {
            "Saving...".to_string()
        }
    } else if all_cached {
        "Saved Offline".to_string()
    } else {
        "Save Offline".to_string()
    };

    let disabled = playable.is_empty() || is_caching_any || (offline_only && !all_cached);
    let btn_class = if all_cached {
        "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text hover:brightness-110 text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer"
    } else {
        "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer"
    };
    let tooltip = if all_cached {
        "Saved for offline playback — click to remove from offline cache"
    } else {
        "Save tracks locally in your browser for offline playback"
    };

    rsx! {
        button {
            r#type: "button",
            disabled,
            title: "{tooltip}",
            class: "{btn_class}",
            onclick: move |_| {
                if all_cached {
                    let ids: Vec<String> = playable.iter().map(|t| t.id.clone()).collect();
                    studio.remove_tracks_offline(ids);
                } else if let Some(aid) = album_id.clone() {
                    studio.cache_tracks_offline_with_album(playable.clone(), Some(aid));
                } else {
                    studio.cache_tracks_offline(playable.clone());
                }
            },
            if is_caching_any {
                IconLoader { size: 14, class: "animate-spin".to_string() }
            } else if all_cached {
                IconCloudCheck { size: 14 }
            } else {
                IconDownload { size: 14 }
            }
            span { "{label}" }
        }
    }
}

/// History-aware Back pill for detail views: navigates back through browser history when
/// the user arrived from another in-app view, and falls back to `fallback_route`
/// (defaulting to `Route::LibraryPage`) when opened via a direct deep link.
#[component]
pub(crate) fn DetailBackPill(
    #[props(default)] fallback_route: Option<Route>,
    #[props(default)] fallback_label: Option<&'static str>,
) -> Element {
    let nav = use_navigator();
    let back_history = try_use_context::<super::studio_shell::StudioBackHistory>();
    let has_in_app_back = back_history.is_some_and(|h| h.0.read().len() > 1);
    let fallback_label = fallback_label.unwrap_or("Library");
    let label = if has_in_app_back { "Back" } else { fallback_label };
    let aria = if has_in_app_back {
        "Go back".to_string()
    } else {
        format!("Back to {fallback_label}")
    };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{aria}",
            class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] sm:min-h-[36px] py-1.5 px-3.5 sm:px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[13px] sm:text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            onclick: move |_| {
                if has_in_app_back {
                    nav.go_back();
                } else {
                    nav.push(fallback_route.clone().unwrap_or(Route::LibraryPage {}));
                }
            },
            IconChevronLeft { size: 15 }
            span { "{label}" }
        }
    }
}

/// Full Playlist Detail view (`/playlist/:id`) with Play, Shuffle, Rename/Edit, Duplicate,
/// Delete (for static user playlists), and per-track Move Up / Move Down / Remove / Add to playlist.
#[component]
pub fn PlaylistDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    if *target_id.peek() != id {
        target_id.set(id.clone());
    }

    let mut summary = use_signal(|| None::<SubsonicPlaylistSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut track_links = use_signal(HashMap::<String, SubsonicTrackLinks>::new);
    let mut sort_mode = use_signal(|| DetailTrackSort::Default);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut menu_open = use_signal(|| false);
    let mut confirm_delete_open = use_signal(|| false);
    let mut busy_mutation = use_signal(|| false);
    let mut req_id = use_signal(|| 0u64);
    let mut reload_tick = use_signal(|| 0u64);
    let mut last_loaded_id = use_signal(String::new);

    use_effect(move || {
        let pid = target_id();
        let _tick = reload_tick();
        let route_changed = *last_loaded_id.peek() != pid;
        if route_changed {
            last_loaded_id.set(pid.clone());
            summary.set(None);
            tracks.set(Vec::new());
            track_links.set(HashMap::new());
            sort_mode.set(DetailTrackSort::Default);
            error.set(None);
            menu_open.set(false);
            confirm_delete_open.set(false);
            busy_mutation.set(false);
        }
        let boot = studio.bootstrap.read().clone();
        let Some(boot) = boot else {
            loading.set(true);
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            summary.set(None);
            tracks.set(Vec::new());
            track_links.set(HashMap::new());
            error.set(Some(
                "Connect Navidrome in Settings to view playlists.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        loading.set(true);
        error.set(None);
        spawn(async move {
            match fetch_playlist_detail_with_links(&info, &pid).await {
                Ok(Some((mut pl, list, links))) => {
                    if *req_id.peek() == next_req {
                        let mixes = studio.contextual_mixes.peek().clone();
                        pl.category = ui::classify_playlist_category(
                            &pl.id,
                            Some(&pl.comment),
                            pl.is_smart,
                            &mixes,
                        );
                        studio.sync_playlist_count(&pid, list.len() as u32);
                        summary.set(Some(pl));
                        tracks.set(list);
                        track_links.set(links);
                        loading.set(false);
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        summary.set(None);
                        tracks.set(Vec::new());
                        error.set(Some("Playlist not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        error.set(Some(e));
                        loading.set(false);
                    }
                }
            }
        });
    });

    // Reload metadata whenever global playlist edits finish (e.g. Rename modal closed).
    // Intentionally excludes `song_count` so optimistic track removals do not trigger a mid-flight reload.
    let mut prev_playlist_sig = use_signal(|| {
        let meta = studio
            .playlists
            .peek()
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p.name.clone(), p.comment.clone(), p.public));
        (id.clone(), meta)
    });
    {
        let current_meta = studio
            .playlists
            .read()
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p.name.clone(), p.comment.clone(), p.public));
        let (prev_id, prev_meta) = prev_playlist_sig.peek().clone();
        if prev_id != id {
            prev_playlist_sig.set((id.clone(), current_meta));
        } else if current_meta.is_some() && current_meta != prev_meta {
            prev_playlist_sig.set((id.clone(), current_meta));
            reload_tick += 1;
        }
    }

    let handle_delete = move |_| {
        if busy_mutation() {
            return;
        }
        busy_mutation.set(true);
        let pid = target_id.peek().clone();
        spawn(async move {
            match auth.call(api::delete_playlist(pid.clone())).await {
                Ok(()) => {
                    confirm_delete_open.set(false);
                    studio.playlists.write().retain(|p| p.id != pid);
                    studio.refresh_playlists();
                    studio.show_toast("Playlist deleted");
                    nav.push(Route::LibraryPage {});
                }
                Err(err) => {
                    studio.show_toast(format!("Could not delete playlist: {}", friendly_error(&err)));
                }
            }
            busy_mutation.set(false);
        });
    };

    let offline_only = player.offline_only();
    let in_jam = studio.jam_room.read().is_some();
    let deleted_songs = studio.deleted_song_ids.read().clone();

    let raw_display_tracks: Vec<PlayerTrack> = tracks
        .read()
        .iter()
        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();
    let current_sort = sort_mode();
    let display_tracks = sort_detail_tracks(&raw_display_tracks, current_sort);
    let links_snapshot = track_links.read().clone();

    rsx! {
        div { class: "space-y-4 sm:space-y-6",
            div { class: "flex items-center justify-between gap-2",
                DetailBackPill {}
            }

            if loading() && summary.read().is_none() {
                div { class: "py-16 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                    IconLoader { size: 16, class: "animate-spin text-beet-leaf-text".to_string() }
                    span { "Loading playlist..." }
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load playlist"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(pl) = summary.read().clone() {
                {
                    let is_static_editable = !pl.is_smart && !pl.category.is_soulbeet_mix();
                    let total_secs: u32 = if pl.duration > 0 {
                        pl.duration
                    } else {
                        display_tracks.iter().filter_map(|t| t.duration_secs).sum()
                    };
                    let tracks_for_play = display_tracks.clone();
                    let tracks_for_shuffle = display_tracks.clone();
                    let pl_for_edit = pl.clone();
                    let pl_for_dup = pl.clone();
                    let dup_song_ids: Vec<String> = display_tracks
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|sid| !sid.is_empty())
                        .collect();

                    let mixes_snapshot = studio.contextual_mixes.read().clone();
                    let matched_slug = mixes_snapshot
                        .iter()
                        .find(|m| m.navidrome_playlist_id.as_deref() == Some(pl.id.as_str()))
                        .map(|m| m.slug.as_str());
                    let mix_slug = resolve_playlist_mix_sleeve_slug(
                        matched_slug,
                        &pl.name,
                        Some(&pl.comment),
                    );
                    let pl_cover_url = pl.cover_art_url(400);

                    rsx! {
                        // Playlist Header
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-4 sm:gap-5",
                            div { class: "w-24 h-24 sm:w-36 sm:h-36 rounded-[12px] overflow-hidden border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                PlaylistArtwork {
                                    mix_slug,
                                    cover_art_url: pl_cover_url,
                                    alt: pl.name.clone(),
                                    svg_id_prefix: format!("detail-pl-{}", pl.id),
                                    icon_size: 42,
                                }
                            }

                            div { class: "w-full sm:flex-1 min-w-0 space-y-2.5",
                                div { class: "flex flex-wrap items-center gap-2",
                                    span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                        if let Some(tag) = pl.category.badge_label() {
                                            "{tag} PLAYLIST"
                                        } else {
                                            "PLAYLIST"
                                        }
                                    }
                                    if pl.public {
                                        span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25 text-beet-leaf-text",
                                            "PUBLIC"
                                        }
                                    }
                                }

                                h1 { class: "text-2xl sm:text-[30px] font-bold tracking-[-0.025em] leading-[1.15] text-beet-text-primary break-words",
                                    "{pl.name}"
                                }

                                if !pl.comment.trim().is_empty() {
                                    p { class: "text-[13px] text-beet-text-secondary max-w-2xl",
                                        "{pl.comment}"
                                    }
                                }

                                {
                                    let track_word = if display_tracks.len() == 1 {
                                        "TRACK"
                                    } else {
                                        "TRACKS"
                                    };
                                    rsx! {
                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            "{display_tracks.len()} {track_word}"
                                            if total_secs > 0 {
                                                " · {format_duration(total_secs)}"
                                            }
                                        }
                                    }
                                }

                                // Action Row: Play All, Shuffle All, Save Offline, Start Radio, `...` menu
                                div { class: "flex flex-wrap items-center gap-2 sm:gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-4 sm:px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] sm:text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play.is_empty() {
                                                player.play_queue(tracks_for_play.clone(), 0);
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "Play All" }
                                    }

                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                let mut shuffled = tracks_for_shuffle.clone();
                                                shuffle_tracks(&mut shuffled);
                                                if !player.snapshot().shuffle {
                                                    player.toggle_shuffle();
                                                }
                                                player.play_queue(shuffled, 0);
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "Shuffle All" }
                                    }

                                    OfflineSaveButton {
                                        tracks: display_tracks.clone(),
                                        offline_only,
                                    }

                                    {
                                        let radio_pl_id = pl.id.clone();
                                        let radio_pl_label = pl.name.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                disabled: offline_only,
                                                title: "Start radio from this playlist",
                                                class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                onclick: move |_| {
                                                    studio.start_entity_radio(
                                                        SeedRadioType::Playlist,
                                                        radio_pl_id.clone(),
                                                        radio_pl_label.clone(),
                                                        player,
                                                    );
                                                },
                                                IconRadio { size: 14 }
                                                span { "Start Radio" }
                                            }
                                        }
                                    }

                                    // Overflow Menu (`Rename / Edit`, `Duplicate`, `Delete Playlist`)
                                    div {
                                        class: "relative",
                                        onkeydown: move |evt: KeyboardEvent| {
                                            if matches!(evt.key(), Key::Escape) && menu_open() {
                                                evt.prevent_default();
                                                menu_open.set(false);
                                            }
                                        },
                                        button {
                                            r#type: "button",
                                            aria_haspopup: "menu",
                                            aria_expanded: if menu_open() { "true" } else { "false" },
                                            aria_label: "Playlist actions",
                                            title: "Playlist actions",
                                            class: "min-w-[40px] min-h-[40px] w-[40px] h-[40px] rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                            onclick: move |_| menu_open.toggle(),
                                            IconMoreHorizontal { size: 18 }
                                        }

                                        if menu_open() {
                                            div {
                                                class: "fixed inset-0 z-40",
                                                aria_hidden: "true",
                                                onclick: move |_| menu_open.set(false),
                                            }
                                            div {
                                                role: "menu",
                                                aria_label: "Playlist options",
                                                class: "absolute right-0 top-full mt-2 z-50 w-52 max-w-[calc(100vw-2rem)] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-1.5 space-y-0.5",
                                                if is_static_editable {
                                                    button {
                                                        r#type: "button",
                                                        role: "menuitem",
                                                        class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                        onclick: move |_| {
                                                            menu_open.set(false);
                                                            studio.open_edit_playlist(
                                                                pl_for_edit.id.clone(),
                                                                pl_for_edit.name.clone(),
                                                                pl_for_edit.comment.clone(),
                                                                pl_for_edit.public,
                                                            );
                                                        },
                                                        IconPencil { size: 14, class: "text-beet-text-secondary".to_string() }
                                                        span { "Rename / Edit" }
                                                    }
                                                }
                                                button {
                                                    r#type: "button",
                                                    role: "menuitem",
                                                    disabled: busy_mutation(),
                                                    class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                    onclick: move |_| {
                                                        menu_open.set(false);
                                                        if busy_mutation() {
                                                            return;
                                                        }
                                                        busy_mutation.set(true);
                                                        let copy_name = format!("{} (Copy)", pl_for_dup.name);
                                                        let copy_comment = (!pl_for_dup.comment.is_empty()).then(|| pl_for_dup.comment.clone());
                                                        let ids = dup_song_ids.clone();
                                                        spawn(async move {
                                                            match auth
                                                                .call(api::create_playlist(
                                                                    copy_name,
                                                                    copy_comment,
                                                                    Some(false),
                                                                    Some(ids),
                                                                ))
                                                                .await
                                                            {
                                                                Ok(created) => {
                                                                    studio.refresh_playlists();
                                                                    studio.show_toast(format!("Duplicated as \"{}\"", created.name));
                                                                    nav.push(Route::PlaylistDetailPage { id: created.id });
                                                                }
                                                                Err(err) => {
                                                                    studio.show_toast(format!("Duplicate failed: {}", friendly_error(&err)));
                                                                }
                                                            }
                                                            busy_mutation.set(false);
                                                        });
                                                    },
                                                    IconCopy { size: 14, class: "text-beet-text-secondary".to_string() }
                                                    span { "Duplicate" }
                                                }
                                                if is_static_editable {
                                                    div { class: "my-1 border-t border-beet-border-subtle" }
                                                    button {
                                                        r#type: "button",
                                                        role: "menuitem",
                                                        class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                                                        onclick: move |_| {
                                                            menu_open.set(false);
                                                            confirm_delete_open.set(true);
                                                        },
                                                        IconTrash2 { size: 14 }
                                                        span { "Delete Playlist" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Tracklist
                        if display_tracks.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "This playlist has no tracks yet. Use the ... menu on any track to add songs here."
                            }
                        } else {
                            div { class: "space-y-3",
                                DetailTrackSortBar {
                                    title: "Tracks",
                                    count: display_tracks.len(),
                                    sort: current_sort,
                                    on_change: move |next| sort_mode.set(next),
                                }
                                div { class: "space-y-1", role: "list", aria_label: "Playlist tracks",
                                    for (idx, track) in display_tracks.iter().enumerate() {
                                        {
                                            let all = display_tracks.clone();
                                            let total_len = display_tracks.len();
                                            let t_next = track.clone();
                                            let t_queue = track.clone();
                                            let t_pl = track.clone();
                                            let t_star = track.clone();
                                            let t_rate = track.clone();
                                            let t_share = track.clone();
                                            let t_inspect = track.clone();
                                            let t_drop = track.clone();
                                            let t_jam = track.clone();
                                            let links = links_snapshot.get(&track.id).cloned().unwrap_or_default();
                                            let link_artist_id = links.artist_id;
                                            let link_album_id = links.album_id;
                                            let on_drop_library = (!offline_only).then(|| {
                                                EventHandler::new(move |()| {
                                                    studio.drop_track(auth, player, t_drop.clone());
                                                })
                                            });
                                            let pid_up = pl.id.clone();
                                            let pid_down = pl.id.clone();
                                            let pid_rm = pl.id.clone();
                                            let rm_song_id = track.id.clone();
                                            let rm_title = track.title.clone();

                                            let is_cached = track.is_offline_cached || studio.is_track_cached(&track.id);
                                            let row_state = if offline_only && !is_cached {
                                                TrackRowState::OfflineUnavailable
                                            } else {
                                                TrackRowState::Owned {
                                                    is_offline_cached: is_cached,
                                                    starred: track.starred,
                                                    rating: track.rating,
                                                }
                                            };

                                            let can_reorder = is_static_editable && current_sort == DetailTrackSort::Default;
                                            let on_move_up = (can_reorder && idx > 0).then(|| {
                                                EventHandler::new(move |()| {
                                                    if *busy_mutation.peek() {
                                                        return;
                                                    }
                                                    let mut next_list = tracks.peek().clone();
                                                    if idx > 0 && idx < next_list.len() {
                                                        busy_mutation.set(true);
                                                        next_list.swap(idx, idx - 1);
                                                        let ids: Vec<String> = next_list.iter().map(|t| t.id.clone()).collect();
                                                        tracks.set(next_list);
                                                        let pid = pid_up.clone();
                                                        spawn(async move {
                                                            if let Err(err) = auth.call(api::set_playlist_tracks(pid.clone(), ids)).await {
                                                                studio.show_toast(format!("Reorder failed: {}", friendly_error(&err)));
                                                                if *target_id.peek() == pid {
                                                                    reload_tick += 1;
                                                                }
                                                            }
                                                            if *target_id.peek() == pid {
                                                                busy_mutation.set(false);
                                                            }
                                                        });
                                                    }
                                                })
                                            });

                                            let on_move_down = (can_reorder && idx + 1 < total_len).then(|| {
                                                EventHandler::new(move |()| {
                                                    if *busy_mutation.peek() {
                                                        return;
                                                    }
                                                    let mut next_list = tracks.peek().clone();
                                                    if idx + 1 < next_list.len() {
                                                        busy_mutation.set(true);
                                                        next_list.swap(idx, idx + 1);
                                                        let ids: Vec<String> = next_list.iter().map(|t| t.id.clone()).collect();
                                                        tracks.set(next_list);
                                                        let pid = pid_down.clone();
                                                        spawn(async move {
                                                            if let Err(err) = auth.call(api::set_playlist_tracks(pid.clone(), ids)).await {
                                                                studio.show_toast(format!("Reorder failed: {}", friendly_error(&err)));
                                                                if *target_id.peek() == pid {
                                                                    reload_tick += 1;
                                                                }
                                                            }
                                                            if *target_id.peek() == pid {
                                                                busy_mutation.set(false);
                                                            }
                                                        });
                                                    }
                                                })
                                            });

                                            let on_remove_from_playlist = is_static_editable.then(|| {
                                                EventHandler::new(move |()| {
                                                    if *busy_mutation.peek() {
                                                        return;
                                                    }
                                                    let sid = rm_song_id.clone();
                                                    let title = rm_title.clone();
                                                    let pid = pid_rm.clone();
                                                    let mut next_list = tracks.peek().clone();
                                                    let remove_pos = if current_sort == DetailTrackSort::Default
                                                        && next_list.get(idx).is_some_and(|t| t.id == sid)
                                                    {
                                                        Some(idx)
                                                    } else {
                                                        next_list.iter().position(|t| t.id == sid)
                                                    };
                                                    if let Some(pos) = remove_pos {
                                                        busy_mutation.set(true);
                                                        next_list.remove(pos);
                                                        let remaining_count = next_list.len() as u32;
                                                        tracks.set(next_list);
                                                        spawn(async move {
                                                            match auth.call(api::remove_playlist_tracks(pid.clone(), vec![sid])).await {
                                                                Ok(updated) => {
                                                                    studio.sync_playlist_count(&pid, updated.song_count.min(remaining_count));
                                                                    studio.refresh_playlists();
                                                                    studio.show_toast(format!("Removed \"{title}\" from playlist"));
                                                                }
                                                                Err(err) => {
                                                                    studio.show_toast(format!("Remove failed: {}", friendly_error(&err)));
                                                                    if *target_id.peek() == pid {
                                                                        reload_tick += 1;
                                                                    }
                                                                }
                                                            }
                                                            if *target_id.peek() == pid {
                                                                busy_mutation.set(false);
                                                            }
                                                        });
                                                    }
                                                })
                                            });

                                            rsx! {
                                                TrackRow {
                                                    key: "pl-det-{idx}-{track.id}",
                                                    track_number: Some((idx + 1) as u32),
                                                    title: track.title.clone(),
                                                    artist: track.artist.clone(),
                                                    album: track.album.clone(),
                                                    cover_art_url: track.cover_art_url.clone(),
                                                    duration_secs: track.duration_secs,
                                                    codec_badge: track.codec_badge.clone(),
                                                    is_playing: player.is_track_playing(&track.id),
                                                    state: row_state,
                                                    on_play: move |_| player.play_queue(all.clone(), idx),
                                                    on_play_next: move |_| {
                                                        player.enqueue_next(t_next.clone());
                                                        studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                                    },
                                                    on_add_to_queue: move |_| {
                                                        player.enqueue_last(t_queue.clone());
                                                        studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                                    },
                                                    on_add_to_playlist: move |_| {
                                                        studio.open_add_to_playlist(
                                                            t_pl.title.clone(),
                                                            vec![t_pl.id.clone()],
                                                        );
                                                    },
                                                    on_add_to_jam: in_jam.then(|| EventHandler::new(move |_| studio.jam_queue_track(t_jam.clone()))),
                                                    on_artist_click: move |artist| {
                                                        if let Some(ref aid) = link_artist_id {
                                                            nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_artist(nav, artist);
                                                        }
                                                    },
                                                    on_album_click: move |album| {
                                                        if let Some(ref aid) = link_album_id {
                                                            nav.push(Route::AlbumDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_album(nav, album);
                                                        }
                                                    },
                                                    on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                    on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                    on_share: move |_| studio.open_share_track(&t_share),
                                                    on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                    on_drop: on_drop_library,
                                                    on_move_up,
                                                    on_move_down,
                                                    on_remove_from_playlist,
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if confirm_delete_open() {
                            ConfirmModal {
                                message: format!("Delete playlist \"{}\"? Your library files will not be deleted.", pl.name),
                                confirm_label: "Delete Playlist".to_string(),
                                danger: true,
                                on_confirm: handle_delete,
                                on_cancel: move |_| confirm_delete_open.set(false),
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Dedicated Album Detail route (`/album/:id`).
#[component]
pub fn AlbumDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    if *target_id.peek() != id {
        target_id.set(id.clone());
    }

    let mut album = use_signal(|| None::<SubsonicAlbumSummary>);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut track_links = use_signal(HashMap::<String, SubsonicTrackLinks>::new);
    let mut sort_mode = use_signal(|| DetailTrackSort::Default);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut art_failed = use_signal(|| false);
    let mut album_menu_open = use_signal(|| false);
    let mut req_id = use_signal(|| 0u64);

    // Release-group Editions Picker & switched-edition tracklist preview
    let mut editions_open = use_signal(|| false);
    let mut editions_loading = use_signal(|| false);
    let mut editions_list = use_signal(Vec::<AlbumEdition>::new);
    let mut editions_error = use_signal(|| None::<String>);
    let mut editions_req_id = use_signal(|| 0u64);
    let mut editions_loaded_for = use_signal(|| None::<String>);

    let mut active_edition = use_signal(|| None::<AlbumEdition>);
    let mut edition_detail = use_signal(|| None::<CatalogAlbumDetail>);
    let mut edition_detail_loading = use_signal(|| false);
    let mut edition_detail_error = use_signal(|| None::<String>);
    let mut edition_detail_req_id = use_signal(|| 0u64);
    let mut edition_downloading = use_signal(|| false);

    use_effect(move || {
        let aid = target_id();
        album.set(None);
        tracks.set(Vec::new());
        track_links.set(HashMap::new());
        sort_mode.set(DetailTrackSort::Default);
        error.set(None);
        art_failed.set(false);
        album_menu_open.set(false);
        editions_open.set(false);
        editions_loading.set(false);
        editions_list.set(Vec::new());
        editions_error.set(None);
        editions_loaded_for.set(None);
        active_edition.set(None);
        edition_detail.set(None);
        edition_detail_loading.set(false);
        edition_detail_error.set(None);
        edition_downloading.set(false);
        let next_ed = editions_req_id.peek().wrapping_add(1);
        editions_req_id.set(next_ed);
        let next_ed_det = edition_detail_req_id.peek().wrapping_add(1);
        edition_detail_req_id.set(next_ed_det);
        if player.offline_only() {
            let matching: Vec<_> = studio
                .offline_cached_tracks()
                .into_iter()
                .filter(|entry| crate::offline_cache::offline_album_id_for_entry(entry) == aid)
                .collect();
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            if let Some(first) = matching.first() {
                let first_track = first.to_player_track();
                let summary = SubsonicAlbumSummary {
                    id: aid.clone(),
                    name: first
                        .album
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "Saved Offline".to_string()),
                    artist: first.artist.clone(),
                    song_count: matching.len() as u32,
                    year: None,
                    cover_art_url: first_track.cover_art_url.clone(),
                };
                let list: Vec<PlayerTrack> = matching
                    .iter()
                    .map(crate::offline_cache::CachedTrackEntry::to_player_track)
                    .collect();
                album.set(Some(summary));
                tracks.set(list);
                error.set(None);
            } else {
                error.set(Some(
                    "Offline Only mode is active and this album has no cached tracks.".to_string(),
                ));
            }
            loading.set(false);
            return;
        }
        let boot = studio.bootstrap.read().clone();
        let Some(boot) = boot else {
            loading.set(true);
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            error.set(Some(
                "Connect Navidrome in Settings to view albums.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        loading.set(true);
        spawn(async move {
            match fetch_album_detail_with_links(&info, &aid).await {
                Ok(Some((alb, list, links))) => {
                    if *req_id.peek() == next_req {
                        album.set(Some(alb));
                        tracks.set(list);
                        track_links.set(links);
                        loading.set(false);
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        error.set(Some("Album not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        error.set(Some(e));
                        loading.set(false);
                    }
                }
            }
        });
    });

    let open_editions = use_callback(
        move |(ed_alb_id, ed_alb_artist, ed_alb_title): (String, String, String)| {
            editions_open.set(true);
            if editions_loaded_for.peek().as_deref() == Some(ed_alb_id.as_str()) {
                return;
            }
            let next_req = editions_req_id.peek().wrapping_add(1);
            editions_req_id.set(next_req);
            editions_loading.set(true);
            editions_error.set(None);
            spawn(async move {
                let res = auth
                    .call(api::find_album_editions(api::AlbumEditionsQuery {
                        id: None,
                        artist: Some(ed_alb_artist),
                        title: Some(ed_alb_title),
                    }))
                    .await;
                if *editions_req_id.peek() != next_req {
                    return;
                }
                match res {
                    Ok(list) => {
                        editions_loaded_for.set(Some(ed_alb_id));
                        editions_list.set(list);
                        editions_error.set(None);
                    }
                    Err(err) => {
                        editions_error.set(Some(friendly_error(&err)));
                    }
                }
                editions_loading.set(false);
            });
        },
    );

    use_effect(move || {
        let current_album = target_id();
        let deleted = studio.deleted_album_ids.read();
        if deleted.iter().any(|d| d == &current_album) {
            nav.replace(Route::LibraryPage {});
        }
    });

    let offline_only = player.offline_only();
    let in_jam = studio.jam_room.read().is_some();
    let deleted_songs = studio.deleted_song_ids.read().clone();
    let raw_display_tracks: Vec<PlayerTrack> = tracks
        .read()
        .iter()
        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();
    let current_sort = sort_mode();
    let display_tracks = sort_detail_tracks(&raw_display_tracks, current_sort);
    let links_snapshot = track_links.read().clone();

    rsx! {
        div { class: "space-y-4 sm:space-y-6",
            DetailBackPill {}

            if loading() && album.read().is_none() {
                div { class: "py-16 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                    IconLoader { size: 16, class: "animate-spin text-beet-leaf-text".to_string() }
                    span { "Loading album..." }
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load album"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(alb) = album.read().clone() {
                {
                    let total_secs: u32 = display_tracks.iter().filter_map(|t| t.duration_secs).sum();
                    let tracks_for_play = display_tracks.clone();
                    let tracks_for_shuffle = display_tracks.clone();
                    let tracks_for_queue = display_tracks.clone();
                    let alb_name = alb.name.clone();
                    let alb_name_share = alb.name.clone();
                    let alb_id_share = alb.id.clone();
                    let alb_id_delete = alb.id.clone();
                    let alb_name_delete = alb.name.clone();
                    let alb_artist = alb.artist.clone();
                    let alb_artist_share = alb.artist.clone();
                    let alb_artist_delete = alb.artist.clone();
                    let alb_track_count = display_tracks.len();
                    let alb_ids: Vec<String> = display_tracks
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|sid| !sid.is_empty())
                        .collect();

                    rsx! {
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-4 sm:gap-5",
                            div { class: "w-28 h-28 sm:w-40 sm:h-40 rounded-[12px] overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                if let Some(url) = alb.cover_art_url.as_deref().filter(|_| !art_failed()) {
                                    img {
                                        src: "{url}",
                                        alt: "Cover for {alb.name}",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconDisc3 { size: 42, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "w-full sm:flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "ALBUM"
                                }
                                h1 { class: "text-2xl sm:text-[30px] font-bold tracking-[-0.025em] leading-[1.15] text-beet-text-primary break-words",
                                    "{alb.name}"
                                }
                                div { class: "flex flex-wrap items-center gap-2 text-[14px] text-beet-text-secondary",
                                    button {
                                        r#type: "button",
                                        class: "font-semibold text-beet-text-primary hover:text-beet-leaf-text hover:underline cursor-pointer",
                                        onclick: move |_| studio.navigate_to_artist(nav, alb_artist.clone()),
                                        "{alb.artist}"
                                    }
                                    if let Some(yr) = alb.year {
                                        span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "· {yr}" }
                                    }
                                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                        if display_tracks.len() == 1 {
                                            "· 1 TRACK"
                                        } else {
                                            "· {display_tracks.len()} TRACKS"
                                        }
                                    }
                                    if total_secs > 0 {
                                        span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary",
                                            "· {format_duration(total_secs)}"
                                        }
                                    }
                                }

                                div { class: "flex flex-wrap items-center gap-2 sm:gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-4 sm:px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] sm:text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play.is_empty() {
                                                player.play_queue(tracks_for_play.clone(), 0);
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "Play All" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                let mut shuffled = tracks_for_shuffle.clone();
                                                shuffle_tracks(&mut shuffled);
                                                if !player.snapshot().shuffle {
                                                    player.toggle_shuffle();
                                                }
                                                player.play_queue(shuffled, 0);
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "Shuffle All" }
                                    }
                                    OfflineSaveButton {
                                        tracks: display_tracks.clone(),
                                        album_id: Some(alb.id.clone()),
                                        offline_only,
                                    }
                                    {
                                        let radio_alb_id = alb.id.clone();
                                        let radio_alb_label = alb.name.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                disabled: offline_only,
                                                title: "Start radio from this album",
                                                class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                onclick: move |_| {
                                                    studio.start_entity_radio(
                                                        SeedRadioType::Album,
                                                        radio_alb_id.clone(),
                                                        radio_alb_label.clone(),
                                                        player,
                                                    );
                                                },
                                                IconRadio { size: 14 }
                                                span { "Start Radio" }
                                            }
                                        }
                                    }
                                    {
                                        let ed_alb_id = alb.id.clone();
                                        let ed_alb_artist = alb.artist.clone();
                                        let ed_alb_title = alb.name.clone();
                                        let ed_alb_id_menu = alb.id.clone();
                                        let ed_alb_artist_menu = alb.artist.clone();
                                        let ed_alb_title_menu = alb.name.clone();
                                        let ed_count = editions_list.read().len();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                disabled: offline_only,
                                                class: "hidden sm:inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-accent-surface hover:bg-beet-accent-surface/80 border border-beet-accent/35 hover:border-beet-accent/60 text-beet-accent-text text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                aria_label: "Browse album editions",
                                                title: "Browse pressings and switch edition",
                                                onclick: move |_| {
                                                    open_editions.call((
                                                        ed_alb_id.clone(),
                                                        ed_alb_artist.clone(),
                                                        ed_alb_title.clone(),
                                                    ));
                                                },
                                                IconDisc3 { size: 14 }
                                                span { "Editions" }
                                                if ed_count > 0 {
                                                    span { class: "tabular-nums-mono text-[10px] opacity-85",
                                                        "{ed_count}"
                                                    }
                                                }
                                            }

                                            // Overflow Menu (`Add to Queue`, `Add to Playlist`, `Share Album`, mobile `Editions`)
                                            div {
                                                class: "relative",
                                                onkeydown: move |evt: KeyboardEvent| {
                                                    if matches!(evt.key(), Key::Escape) && album_menu_open() {
                                                        evt.prevent_default();
                                                        album_menu_open.set(false);
                                                    }
                                                },
                                                button {
                                                    r#type: "button",
                                                    aria_haspopup: "menu",
                                                    aria_expanded: if album_menu_open() { "true" } else { "false" },
                                                    aria_label: "Album actions",
                                                    title: "Album actions",
                                                    class: "min-w-[40px] min-h-[40px] w-[40px] h-[40px] rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                                    onclick: move |_| album_menu_open.toggle(),
                                                    IconMoreHorizontal { size: 18 }
                                                }

                                                if album_menu_open() {
                                                    div {
                                                        class: "fixed inset-0 z-40",
                                                        aria_hidden: "true",
                                                        onclick: move |_| album_menu_open.set(false),
                                                    }
                                                    div {
                                                        role: "menu",
                                                        aria_label: "Album options",
                                                        class: "absolute right-0 top-full mt-2 z-50 w-52 max-w-[calc(100vw-2rem)] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-1.5 space-y-0.5",
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                for t in tracks_for_queue.iter() {
                                                                    player.enqueue_last(t.clone());
                                                                }
                                                                studio.show_toast(format!("Added {} tracks to queue", tracks_for_queue.len()));
                                                            },
                                                            IconListMusic { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Add to Queue" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: alb_ids.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.open_add_to_playlist(alb_name.clone(), alb_ids.clone());
                                                            },
                                                            IconListPlus { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Add to Playlist" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.open_share_modal(ShareModalTarget::Album {
                                                                    album_id: alb_id_share.clone(),
                                                                    title: alb_name_share.clone(),
                                                                    artist: alb_artist_share.clone(),
                                                                    track_count: alb_track_count,
                                                                });
                                                            },
                                                            IconShare2 { size: 14, class: "text-beet-text-secondary".to_string() }
                                                            span { "Share Album" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: offline_only,
                                                            class: "sm:hidden w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-accent-text hover:bg-beet-surface-highest text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                open_editions.call((
                                                                    ed_alb_id_menu.clone(),
                                                                    ed_alb_artist_menu.clone(),
                                                                    ed_alb_title_menu.clone(),
                                                                ));
                                                            },
                                                            IconDisc3 { size: 14 }
                                                            span { class: "flex-1", "Editions" }
                                                            if ed_count > 0 {
                                                                span { class: "tabular-nums-mono text-[10px] opacity-85",
                                                                    "{ed_count}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "my-1 border-t border-beet-border-subtle" }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: offline_only || display_tracks.is_empty(),
                                                            class: "w-full flex items-center gap-2.5 px-3 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                            onclick: move |_| {
                                                                album_menu_open.set(false);
                                                                studio.drop_album(
                                                                    auth,
                                                                    alb_id_delete.clone(),
                                                                    alb_name_delete.clone(),
                                                                    alb_artist_delete.clone(),
                                                                );
                                                            },
                                                            IconTrash2 { size: 14 }
                                                            span { "Delete Album" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Switched Edition Tracklist Panel (when user picks an alternate pressing)
                        if let Some(sel_ed) = active_edition.read().clone() {
                            section { class: "rounded-[16px] bg-beet-surface-low border border-beet-accent/35 p-4 sm:p-5 space-y-4",
                                div { class: "flex flex-wrap items-start justify-between gap-3 border-b border-beet-border-subtle pb-3.5",
                                    div { class: "min-w-0 space-y-1",
                                        div { class: "flex flex-wrap items-center gap-2",
                                            span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text",
                                                "SELECTED EDITION"
                                            }
                                            if let Some(ref yr) = sel_ed.year {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-secondary", "{yr}" }
                                            }
                                            if let Some(ref country) = sel_ed.country {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary", "· {country}" }
                                            }
                                            if let Some(ref fmt) = sel_ed.format {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary", "· {fmt}" }
                                            }
                                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                "· {sel_ed.track_count} tracks"
                                            }
                                        }
                                        h2 { class: "text-[17px] font-semibold text-beet-text-primary break-words",
                                            "{sel_ed.title}"
                                        }
                                        if let Some(ref disambig) = sel_ed.disambiguation {
                                            p { class: "text-[12px] text-beet-accent-text",
                                                "{disambig}"
                                            }
                                        }
                                    }
                                    div { class: "flex items-center gap-2 shrink-0",
                                        if let Some(det) = edition_detail.read().clone() {
                                            {
                                                let det_dl = det.clone();
                                                let busy = edition_downloading();
                                                rsx! {
                                                    button {
                                                        r#type: "button",
                                                        disabled: busy,
                                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[36px] py-1.5 px-4 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-50 transition-[filter] cursor-pointer",
                                                        onclick: move |_| {
                                                            if *edition_downloading.peek() {
                                                                return;
                                                            }
                                                            edition_downloading.set(true);
                                                            let album_model = det_dl.album.to_album();
                                                            let track_models: Vec<_> = det_dl
                                                                .tracks
                                                                .iter()
                                                                .map(|t| t.to_track())
                                                                .collect();
                                                            let title_toast = album_model.title.clone();
                                                            spawn(async move {
                                                                let query = DownloadQuery::new(track_models).album(album_model);
                                                                match auth.call(api::auto_download(api::AutoDownloadRequest { query })).await {
                                                                    Ok(api::AutoDownloadResult::Accepted { .. }) => {
                                                                        studio.show_toast(format!("Queued download for \"{title_toast}\""));
                                                                        studio.downloads_drawer_open.set(true);
                                                                    }
                                                                    Ok(api::AutoDownloadResult::Error(f)) => {
                                                                        studio.show_toast(format!("Download failed: {}", f.message));
                                                                    }
                                                                    Err(err) => {
                                                                        studio.show_toast(format!("Download failed: {}", friendly_error(&err)));
                                                                    }
                                                                }
                                                                edition_downloading.set(false);
                                                            });
                                                        },
                                                        if busy {
                                                            IconLoader { size: 13, class: "animate-spin".to_string() }
                                                        } else {
                                                            IconDownload { size: 13 }
                                                        }
                                                        span { "Download Edition" }
                                                    }
                                                }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1 min-h-[36px] py-1.5 px-3 rounded-full bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle text-[12px] text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                            onclick: move |_| {
                                                active_edition.set(None);
                                                edition_detail.set(None);
                                                edition_detail_error.set(None);
                                            },
                                            IconX { size: 13 }
                                            span { "Close" }
                                        }
                                    }
                                }

                                if edition_detail_loading() {
                                    div { class: "py-6 flex items-center justify-center gap-2 text-beet-text-tertiary text-[12px]",
                                        IconLoader { size: 15, class: "animate-spin text-beet-leaf-text".to_string() }
                                        span { "Loading edition tracklist..." }
                                    }
                                } else if let Some(ref err) = edition_detail_error() {
                                    p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text",
                                        "{err}"
                                    }
                                } else if let Some(det) = edition_detail.read().clone() {
                                    if det.tracks.is_empty() {
                                        p { class: "text-[12px] text-beet-text-tertiary py-3 text-center",
                                            "No audio tracks listed for this edition."
                                        }
                                    } else {
                                        ul { class: "list-none p-0 space-y-1",
                                            for (idx, trk) in det.tracks.iter().enumerate() {
                                                li {
                                                    key: "ed-trk-{trk.id}-{idx}",
                                                    class: "flex items-center justify-between gap-3 px-2.5 py-1.5 rounded-[8px] bg-beet-surface/60 text-[13px]",
                                                    div { class: "flex items-center gap-2.5 min-w-0",
                                                        span { class: "w-5 text-right tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                            "{idx + 1}"
                                                        }
                                                        span { class: "text-beet-text-primary truncate", "{trk.title}" }
                                                    }
                                                    if let Some(ref dur) = trk.duration {
                                                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                            "{dur}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if editions_open() {
                            AlbumEditionsPickerModal {
                                album_title: alb.name.clone(),
                                album_artist: alb.artist.clone(),
                                active_edition_id: active_edition.read().as_ref().map(|e| e.id.clone()),
                                editions: editions_list.read().clone(),
                                loading: editions_loading(),
                                error: editions_error(),
                                on_select: move |edition: AlbumEdition| {
                                    editions_open.set(false);
                                    let edition_id = edition.id.clone();
                                    active_edition.set(Some(edition));
                                    edition_detail.set(None);
                                    edition_detail_error.set(None);
                                    edition_detail_loading.set(true);
                                    let next_req = edition_detail_req_id.peek().wrapping_add(1);
                                    edition_detail_req_id.set(next_req);
                                    spawn(async move {
                                        let res = auth
                                            .call(api::find_catalog_album(api::AlbumQuery { id: edition_id }))
                                            .await;
                                        if *edition_detail_req_id.peek() != next_req {
                                            return;
                                        }
                                        match res {
                                            Ok(det) => {
                                                edition_detail.set(Some(det));
                                                edition_detail_error.set(None);
                                            }
                                            Err(err) => {
                                                edition_detail_error.set(Some(friendly_error(&err)));
                                            }
                                        }
                                        edition_detail_loading.set(false);
                                    });
                                },
                                on_close: move |_| editions_open.set(false),
                            }
                        }

                        if !display_tracks.is_empty() {
                            div { class: "space-y-3",
                                DetailTrackSortBar {
                                    title: "Tracks",
                                    count: display_tracks.len(),
                                    sort: current_sort,
                                    on_change: move |next| sort_mode.set(next),
                                }
                                div { class: "space-y-1", role: "list", aria_label: "Album tracks",
                                    for (idx, track) in display_tracks.iter().enumerate() {
                                        {
                                            let all = display_tracks.clone();
                                            let t_next = track.clone();
                                            let t_queue = track.clone();
                                            let t_pl = track.clone();
                                            let t_star = track.clone();
                                            let t_rate = track.clone();
                                            let t_share = track.clone();
                                            let t_inspect = track.clone();
                                            let t_drop = track.clone();
                                            let t_jam = track.clone();
                                            let links = links_snapshot.get(&track.id).cloned().unwrap_or_default();
                                            let link_artist_id = links.artist_id;
                                            let link_album_id = links.album_id.unwrap_or_else(|| alb.id.clone());
                                            let on_drop_library = (!offline_only).then(|| {
                                                EventHandler::new(move |()| {
                                                    studio.drop_track(auth, player, t_drop.clone());
                                                })
                                            });
                                            let is_cached = track.is_offline_cached || studio.is_track_cached(&track.id);
                                            let row_state = if offline_only && !is_cached {
                                                TrackRowState::OfflineUnavailable
                                            } else {
                                                TrackRowState::Owned {
                                                    is_offline_cached: is_cached,
                                                    starred: track.starred,
                                                    rating: track.rating,
                                                }
                                            };
                                            rsx! {
                                                TrackRow {
                                                    key: "alb-det-{idx}-{track.id}",
                                                    track_number: Some((idx + 1) as u32),
                                                    title: track.title.clone(),
                                                    artist: track.artist.clone(),
                                                    album: track.album.clone(),
                                                    cover_art_url: track.cover_art_url.clone(),
                                                    duration_secs: track.duration_secs,
                                                    codec_badge: track.codec_badge.clone(),
                                                    is_playing: player.is_track_playing(&track.id),
                                                    state: row_state,
                                                    on_play: move |_| player.play_queue(all.clone(), idx),
                                                    on_play_next: move |_| {
                                                        player.enqueue_next(t_next.clone());
                                                        studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                                    },
                                                    on_add_to_queue: move |_| {
                                                        player.enqueue_last(t_queue.clone());
                                                        studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                                    },
                                                    on_add_to_playlist: move |_| {
                                                        studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                                    },
                                                    on_add_to_jam: in_jam.then(|| EventHandler::new(move |_| studio.jam_queue_track(t_jam.clone()))),
                                                    on_artist_click: move |artist| {
                                                        if let Some(ref aid) = link_artist_id {
                                                            nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_artist(nav, artist);
                                                        }
                                                    },
                                                    on_album_click: move |_| {
                                                        nav.push(Route::AlbumDetailPage { id: link_album_id.clone() });
                                                    },
                                                    on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                    on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                    on_share: move |_| studio.open_share_track(&t_share),
                                                    on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                    on_drop: on_drop_library,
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

/// Dedicated Artist Detail route (`/artist/:id`).
#[component]
pub fn ArtistDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    if *target_id.peek() != id {
        target_id.set(id.clone());
    }

    let mut artist = use_signal(|| None::<SubsonicArtistSummary>);
    let mut albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let mut tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut track_links = use_signal(HashMap::<String, SubsonicTrackLinks>::new);
    let mut tracks_loading = use_signal(|| false);
    let mut sort_mode = use_signal(|| DetailTrackSort::Default);
    let mut loading = use_signal(|| true);
    let mut art_failed = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut req_id = use_signal(|| 0u64);
    let mut open_album_menu = use_signal(|| None::<String>);

    use_effect(move || {
        let artist_id = target_id();
        artist.set(None);
        albums.set(Vec::new());
        tracks.set(Vec::new());
        track_links.set(HashMap::new());
        tracks_loading.set(false);
        sort_mode.set(DetailTrackSort::Default);
        error.set(None);
        art_failed.set(false);
        let boot = studio.bootstrap.read().clone();
        let Some(boot) = boot else {
            loading.set(true);
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            error.set(Some(
                "Connect Navidrome in Settings to view artists.".to_string(),
            ));
            loading.set(false);
            return;
        };
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        loading.set(true);
        spawn(async move {
            match fetch_artist_detail(&info, &artist_id).await {
                Ok(Some((art, list))) => {
                    if *req_id.peek() != next_req {
                        return;
                    }
                    let fallback_artist_id = art.id.clone();
                    let album_ids: Vec<String> = list.iter().map(|a| a.id.clone()).collect();
                    artist.set(Some(art));
                    albums.set(list);
                    loading.set(false);
                    if album_ids.is_empty() {
                        tracks_loading.set(false);
                        return;
                    }
                    tracks_loading.set(true);
                    let album_results = futures::future::join_all(
                        album_ids
                            .iter()
                            .map(|aid| fetch_album_detail_with_links(&info, aid)),
                    )
                    .await;
                    if *req_id.peek() != next_req {
                        return;
                    }
                    let mut collected = Vec::new();
                    let mut seen_ids = HashSet::new();
                    let mut links_map = HashMap::new();
                    for (alb_id, res) in album_ids.into_iter().zip(album_results) {
                        if let Ok(Some((_, alb_tracks, alb_links))) = res {
                            for trk in alb_tracks {
                                if seen_ids.insert(trk.id.clone()) {
                                    let mut links = alb_links
                                        .get(&trk.id)
                                        .cloned()
                                        .unwrap_or_default();
                                    if links.album_id.is_none() {
                                        links.album_id = Some(alb_id.clone());
                                    }
                                    if links.artist_id.is_none() {
                                        links.artist_id = Some(fallback_artist_id.clone());
                                    }
                                    links_map.insert(trk.id.clone(), links);
                                    collected.push(trk);
                                }
                            }
                        }
                    }
                    tracks.set(collected);
                    track_links.set(links_map);
                    tracks_loading.set(false);
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        error.set(Some("Artist not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        error.set(Some(e));
                        loading.set(false);
                    }
                }
            }
        });
    });

    let play_album = use_callback(move |(album_id, album_name): (String, String)| {
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_album_tracks(&info, &album_id).await {
                Ok(mut list) if !list.is_empty() => {
                    for t in &mut list {
                        studio.apply_curation_overrides(t);
                    }
                    player.play_queue(list, 0);
                }
                _ => {
                    studio.show_toast(format!("No playable tracks found in {album_name}"));
                }
            }
        });
    });

    rsx! {
        div { class: "space-y-4 sm:space-y-6",
            DetailBackPill {}

            if loading() && artist.read().is_none() {
                div { class: "py-16 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                    IconLoader { size: 16, class: "animate-spin text-beet-leaf-text".to_string() }
                    span { "Loading artist..." }
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-2",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load artist"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                }
            } else if let Some(art) = artist.read().clone() {
                {
                    let art_id_radio = art.id.clone();
                    let art_name_radio = art.name.clone();
                    let art_name_search = art.name.clone();
                    let offline_only = player.offline_only();
                    let in_jam = studio.jam_room.read().is_some();
                    let deleted_albums = studio.deleted_album_ids.read().clone();
                    let deleted_songs = studio.deleted_song_ids.read().clone();
                    let alb_list: Vec<SubsonicAlbumSummary> = albums
                        .read()
                        .iter()
                        .filter(|a| !deleted_albums.iter().any(|d| d == &a.id))
                        .cloned()
                        .collect();
                    let raw_display_tracks: Vec<PlayerTrack> = tracks
                        .read()
                        .iter()
                        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
                        .cloned()
                        .map(|mut t| {
                            studio.apply_curation_overrides(&mut t);
                            t
                        })
                        .collect();
                    let current_sort = sort_mode();
                    let display_tracks = sort_detail_tracks(&raw_display_tracks, current_sort);
                    let links_snapshot = track_links.read().clone();
                    let tracks_for_play = display_tracks.clone();
                    let tracks_for_shuffle = display_tracks.clone();

                    rsx! {
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-6 flex flex-col sm:flex-row items-start sm:items-center gap-4 sm:gap-5",
                            div { class: "w-24 h-24 sm:w-32 sm:h-32 rounded-full overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                if let Some(url) = art.cover_art_url.as_deref().filter(|_| !art_failed()) {
                                    img {
                                        src: "{url}",
                                        alt: "{art.name}",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconUser { size: 38, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "w-full sm:flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "ARTIST"
                                }
                                h1 { class: "text-2xl sm:text-[32px] font-bold tracking-[-0.025em] leading-[1.12] text-beet-text-primary break-words",
                                    "{art.name}"
                                }
                                p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    if alb_list.len() == 1 {
                                        "1 ALBUM IN LIBRARY"
                                    } else {
                                        "{alb_list.len()} ALBUMS IN LIBRARY"
                                    }
                                }

                                div { class: "flex flex-wrap items-center gap-2 sm:gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-4 sm:px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] sm:text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play.is_empty() {
                                                player.play_queue(tracks_for_play.clone(), 0);
                                            }
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span { "Play All" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: display_tracks.is_empty(),
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_shuffle.is_empty() {
                                                let mut shuffled = tracks_for_shuffle.clone();
                                                shuffle_tracks(&mut shuffled);
                                                if !player.snapshot().shuffle {
                                                    player.toggle_shuffle();
                                                }
                                                player.play_queue(shuffled, 0);
                                            }
                                        },
                                        IconShuffle { size: 14 }
                                        span { "Shuffle All" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: offline_only,
                                        title: "Start radio from this artist",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            studio.start_entity_radio(
                                                SeedRadioType::Artist,
                                                art_id_radio.clone(),
                                                art_name_radio.clone(),
                                                player,
                                            );
                                        },
                                        IconRadio { size: 14 }
                                        span { "Start Radio" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            studio.search_query_override.set(Some(art_name_search.clone()));
                                            nav.push(Route::SearchPage {});
                                        },
                                        IconSearch { size: 14 }
                                        span { "Search Catalog" }
                                    }
                                }
                            }
                        }

                        if alb_list.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "No albums found in your library for this artist."
                            }
                        } else {
                            section { class: "space-y-3",
                                h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                    "Albums"
                                }
                                div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3 sm:gap-4",
                                    for alb in alb_list {
                                        {
                                            let aid_open = alb.id.clone();
                                            let aid_key = alb.id.clone();
                                            let aid_play = alb.id.clone();
                                            let aname_play = alb.name.clone();
                                            let aid_menu_btn = alb.id.clone();
                                            let aid_menu_play = alb.id.clone();
                                            let aname_menu_play = alb.name.clone();
                                            let aid_del = alb.id.clone();
                                            let aname_del = alb.name.clone();
                                            let aartist_del = alb.artist.clone();
                                            let is_menu_open = open_album_menu.read().as_deref() == Some(alb.id.as_str());
                                            let track_word = if alb.song_count == 1 { "track" } else { "tracks" };
                                            rsx! {
                                                div {
                                                    key: "art-alb-{alb.id}",
                                                    role: "button",
                                                    tabindex: "0",
                                                    class: "group relative rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default p-2.5 sm:p-3 text-left transition-colors cursor-pointer space-y-2 sm:space-y-2.5",
                                                    onclick: move |_| {
                                                        nav.push(Route::AlbumDetailPage { id: aid_open.clone() });
                                                    },
                                                    onkeydown: move |evt: KeyboardEvent| {
                                                        if matches!(evt.key(), Key::Escape) && is_menu_open {
                                                            evt.prevent_default();
                                                            open_album_menu.set(None);
                                                            return;
                                                        }
                                                        if matches!(evt.key(), Key::Enter) || matches!(evt.key(), Key::Character(ref s) if s == " ") {
                                                            evt.prevent_default();
                                                            nav.push(Route::AlbumDetailPage { id: aid_key.clone() });
                                                        }
                                                    },
                                                    div { class: "aspect-square rounded-[8px] overflow-hidden bg-beet-surface-low flex items-center justify-center relative",
                                                        CoverImage {
                                                            src: alb.cover_art_url.clone(),
                                                            alt: alb.name.clone(),
                                                            kind: ArtFallbackKind::Album,
                                                            icon_size: 28,
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            aria_label: format!("Play {}", alb.name),
                                                            title: format!("Play {}", alb.name),
                                                            class: "hidden [@media(hover:hover)]:md:flex absolute bottom-2 right-2 min-w-[36px] min-h-[36px] w-[36px] h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shadow-lg cursor-pointer",
                                                            onclick: move |evt: MouseEvent| {
                                                                evt.stop_propagation();
                                                                play_album.call((aid_play.clone(), aname_play.clone()));
                                                            },
                                                            onkeydown: move |evt: KeyboardEvent| {
                                                                if matches!(evt.key(), Key::Enter) || matches!(evt.key(), Key::Character(ref s) if s == " ") {
                                                                    evt.stop_propagation();
                                                                }
                                                            },
                                                            IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                                        }
                                                    }
                                                    div { class: "flex items-start justify-between gap-1.5",
                                                        div { class: "min-w-0 flex-1",
                                                            p { class: "text-[14px] font-semibold text-beet-text-primary truncate", "{alb.name}" }
                                                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate",
                                                                if let Some(yr) = alb.year {
                                                                    "{yr} · {alb.song_count} {track_word}"
                                                                } else {
                                                                    "{alb.song_count} {track_word}"
                                                                }
                                                            }
                                                        }
                                                        div { class: "relative shrink-0",
                                                            button {
                                                                r#type: "button",
                                                                aria_haspopup: "menu",
                                                                aria_expanded: if is_menu_open { "true" } else { "false" },
                                                                aria_label: format!("Actions for {}", alb.name),
                                                                title: format!("Actions for {}", alb.name),
                                                                class: "min-w-[32px] min-h-[32px] w-[32px] h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                                                onclick: move |evt: MouseEvent| {
                                                                    evt.stop_propagation();
                                                                    if open_album_menu.peek().as_deref() == Some(aid_menu_btn.as_str()) {
                                                                        open_album_menu.set(None);
                                                                    } else {
                                                                        open_album_menu.set(Some(aid_menu_btn.clone()));
                                                                    }
                                                                },
                                                                onkeydown: move |evt: KeyboardEvent| {
                                                                    if matches!(evt.key(), Key::Enter) || matches!(evt.key(), Key::Character(ref s) if s == " ") {
                                                                        evt.stop_propagation();
                                                                    }
                                                                },
                                                                IconMoreHorizontal { size: 16 }
                                                            }
                                                            if is_menu_open {
                                                                div {
                                                                    class: "fixed inset-0 z-40",
                                                                    aria_hidden: "true",
                                                                    onclick: move |evt: MouseEvent| {
                                                                        evt.stop_propagation();
                                                                        open_album_menu.set(None);
                                                                    },
                                                                }
                                                                div {
                                                                    role: "menu",
                                                                    aria_label: format!("Options for {}", alb.name),
                                                                    class: "absolute right-0 top-full mt-1 z-50 w-44 max-w-[calc(100vw-2rem)] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-1.5 space-y-0.5",
                                                                    onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                                    onkeydown: move |evt: KeyboardEvent| {
                                                                        if matches!(evt.key(), Key::Enter)
                                                                            || matches!(evt.key(), Key::Character(ref s) if s == " ")
                                                                        {
                                                                            evt.stop_propagation();
                                                                        }
                                                                    },
                                                                    button {
                                                                        r#type: "button",
                                                                        role: "menuitem",
                                                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                                        onclick: move |_| {
                                                                            open_album_menu.set(None);
                                                                            play_album.call((aid_menu_play.clone(), aname_menu_play.clone()));
                                                                        },
                                                                        IconPlay { size: 14, class: "text-beet-text-secondary".to_string() }
                                                                        span { "Play Album" }
                                                                    }
                                                                    div { class: "my-1 border-t border-beet-border-subtle" }
                                                                    button {
                                                                        r#type: "button",
                                                                        role: "menuitem",
                                                                        disabled: offline_only,
                                                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-[38px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                                        onclick: move |_| {
                                                                            open_album_menu.set(None);
                                                                            studio.drop_album(
                                                                                auth,
                                                                                aid_del.clone(),
                                                                                aname_del.clone(),
                                                                                aartist_del.clone(),
                                                                            );
                                                                        },
                                                                        IconTrash2 { size: 14 }
                                                                        span { "Delete Album" }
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

                        if tracks_loading() && display_tracks.is_empty() {
                            div { class: "py-6 flex items-center justify-center gap-2 text-beet-text-tertiary text-[13px]",
                                IconLoader { size: 15, class: "animate-spin text-beet-leaf-text".to_string() }
                                span { "Loading tracks..." }
                            }
                        } else if !display_tracks.is_empty() {
                            section { class: "space-y-3",
                                DetailTrackSortBar {
                                    title: "Tracks",
                                    count: display_tracks.len(),
                                    sort: current_sort,
                                    on_change: move |next| sort_mode.set(next),
                                }
                                div { class: "space-y-1", role: "list", aria_label: "Artist tracks",
                                    for (idx, track) in display_tracks.iter().enumerate() {
                                        {
                                            let all = display_tracks.clone();
                                            let t_next = track.clone();
                                            let t_queue = track.clone();
                                            let t_pl = track.clone();
                                            let t_star = track.clone();
                                            let t_rate = track.clone();
                                            let t_share = track.clone();
                                            let t_inspect = track.clone();
                                            let t_drop = track.clone();
                                            let t_jam = track.clone();
                                            let links = links_snapshot.get(&track.id).cloned().unwrap_or_default();
                                            let link_artist_id = links.artist_id.unwrap_or_else(|| art.id.clone());
                                            let link_album_id = links.album_id;
                                            let artist_name_page = art.name.clone();
                                            let on_drop_library = (!offline_only).then(|| {
                                                EventHandler::new(move |()| {
                                                    studio.drop_track(auth, player, t_drop.clone());
                                                })
                                            });
                                            let is_cached = track.is_offline_cached || studio.is_track_cached(&track.id);
                                            let row_state = if offline_only && !is_cached {
                                                TrackRowState::OfflineUnavailable
                                            } else {
                                                TrackRowState::Owned {
                                                    is_offline_cached: is_cached,
                                                    starred: track.starred,
                                                    rating: track.rating,
                                                }
                                            };
                                            rsx! {
                                                TrackRow {
                                                    key: "art-det-{idx}-{track.id}",
                                                    track_number: Some((idx + 1) as u32),
                                                    title: track.title.clone(),
                                                    artist: track.artist.clone(),
                                                    album: track.album.clone(),
                                                    cover_art_url: track.cover_art_url.clone(),
                                                    duration_secs: track.duration_secs,
                                                    codec_badge: track.codec_badge.clone(),
                                                    is_playing: player.is_track_playing(&track.id),
                                                    state: row_state,
                                                    on_play: move |_| player.play_queue(all.clone(), idx),
                                                    on_play_next: move |_| {
                                                        player.enqueue_next(t_next.clone());
                                                        studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                                    },
                                                    on_add_to_queue: move |_| {
                                                        player.enqueue_last(t_queue.clone());
                                                        studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                                    },
                                                    on_add_to_playlist: move |_| {
                                                        studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                                    },
                                                    on_add_to_jam: in_jam.then(|| EventHandler::new(move |_| studio.jam_queue_track(t_jam.clone()))),
                                                    on_artist_click: move |artist: String| {
                                                        if artist.eq_ignore_ascii_case(&artist_name_page) {
                                                            nav.push(Route::ArtistDetailPage { id: link_artist_id.clone() });
                                                        } else {
                                                            studio.navigate_to_artist(nav, artist);
                                                        }
                                                    },
                                                    on_album_click: move |album: String| {
                                                        if let Some(ref aid) = link_album_id {
                                                            nav.push(Route::AlbumDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_album(nav, album);
                                                        }
                                                    },
                                                    on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                    on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                    on_share: move |_| studio.open_share_track(&t_share),
                                                    on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                    on_drop: on_drop_library,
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

/// Dedicated Track Detail route (`/track/:id`).
#[component]
pub fn TrackDetailPage(id: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_id = use_signal(|| id.clone());
    if *target_id.peek() != id {
        target_id.set(id.clone());
    }

    let mut song_detail = use_signal(|| None::<SubsonicSongDetail>);
    let mut album_summary = use_signal(|| None::<SubsonicAlbumSummary>);
    let mut album_tracks = use_signal(Vec::<PlayerTrack>::new);
    let mut album_track_links = use_signal(HashMap::<String, SubsonicTrackLinks>::new);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut art_failed = use_signal(|| false);
    let mut req_id = use_signal(|| 0u64);

    use_effect(move || {
        let sid = target_id();
        song_detail.set(None);
        album_summary.set(None);
        album_tracks.set(Vec::new());
        album_track_links.set(HashMap::new());
        error.set(None);
        art_failed.set(false);

        if player.offline_only() {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            let cached = studio.offline_cached_tracks();
            if let Some(entry) = cached.iter().find(|e| e.id == sid) {
                let mut track = entry.to_player_track();
                studio.apply_curation_overrides(&mut track);
                let cover_id = entry
                    .cover_art
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&entry.id);
                let hero_cover_art_url = (!cover_id.trim().is_empty())
                    .then(|| web_cover_art_url(cover_id, 400));
                let album_key = crate::offline_cache::offline_album_id_for_entry(entry);
                let sibling_tracks: Vec<PlayerTrack> = cached
                    .iter()
                    .filter(|other| crate::offline_cache::offline_album_id_for_entry(other) == album_key)
                    .map(crate::offline_cache::CachedTrackEntry::to_player_track)
                    .collect();
                let links = SubsonicTrackLinks {
                    album_id: entry.album_id.clone(),
                    artist_id: None,
                };
                song_detail.set(Some(SubsonicSongDetail {
                    track,
                    links,
                    suffix: None,
                    bit_rate: None,
                    bit_depth: None,
                    sampling_rate: None,
                    year: None,
                    play_count: None,
                    track_number: None,
                    hero_cover_art_url,
                }));
                if !sibling_tracks.is_empty() {
                    album_tracks.set(sibling_tracks);
                }
                error.set(None);
            } else {
                error.set(Some(
                    "Offline Only mode is active and this track is not cached.".to_string(),
                ));
            }
            loading.set(false);
            return;
        }

        let boot = studio.bootstrap.read().clone();
        let Some(boot) = boot else {
            loading.set(true);
            return;
        };
        let Some(info) = boot.navidrome else {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            error.set(Some(
                "Connect Navidrome in Settings to view tracks.".to_string(),
            ));
            loading.set(false);
            return;
        };

        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        loading.set(true);
        spawn(async move {
            match fetch_song_detail(&info, &sid).await {
                Ok(Some(detail)) => {
                    if *req_id.peek() != next_req {
                        return;
                    }
                    let maybe_album_id = detail.links.album_id.clone();
                    song_detail.set(Some(detail));
                    loading.set(false);

                    if let Some(aid) = maybe_album_id {
                        if let Ok(Some((alb, list, links))) =
                            fetch_album_detail_with_links(&info, &aid).await
                        {
                            if *req_id.peek() == next_req {
                                album_summary.set(Some(alb));
                                album_tracks.set(list);
                                album_track_links.set(links);
                            }
                        }
                    }
                }
                Ok(None) => {
                    if *req_id.peek() == next_req {
                        error.set(Some("Track not found.".to_string()));
                        loading.set(false);
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_req {
                        let msg = if e.contains("Navidrome error 70:") {
                            "Track not found.".to_string()
                        } else {
                            e
                        };
                        error.set(Some(msg));
                        loading.set(false);
                    }
                }
            }
        });
    });

    use_effect(move || {
        let current_song = target_id();
        let deleted = studio.deleted_song_ids.read();
        if deleted.iter().any(|d| d == &current_song) {
            nav.replace(Route::LibraryPage {});
        }
    });

    let offline_only = player.offline_only();
    let in_jam = studio.jam_room.read().is_some();
    let deleted_songs = studio.deleted_song_ids.read().clone();
    let current_track_id = target_id();
    let display_album_tracks: Vec<PlayerTrack> = album_tracks
        .read()
        .iter()
        .filter(|t| !deleted_songs.iter().any(|d| d == &t.id))
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();
    let links_snapshot = album_track_links.read().clone();
    let alb_summary_snap = album_summary.read().clone();

    rsx! {
        div { class: "space-y-4 sm:space-y-6",
            DetailBackPill {}

            if loading() && song_detail.read().is_none() {
                div { class: "py-16 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                    IconLoader { size: 16, class: "animate-spin text-beet-leaf-text".to_string() }
                    span { "Loading track..." }
                }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-4",
                    div { class: "space-y-1.5",
                        p { class: "text-[15px] font-semibold text-beet-text-primary",
                            "Could not load track"
                        }
                        p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center justify-center gap-1.5 min-h-[38px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                        onclick: move |_| {
                            nav.push(Route::LibraryPage {});
                        },
                        IconLibrary { size: 14 }
                        span { "Back to Library" }
                    }
                }
            } else if let Some(detail) = song_detail.read().clone() {
                {
                    let mut track = detail.track.clone();
                    studio.apply_curation_overrides(&mut track);
                    let is_starred = track.starred;
                    let is_track_playing = player.is_track_playing(&track.id);
                    let hero_art = detail
                        .hero_cover_art_url
                        .as_deref()
                        .or(track.cover_art_url.as_deref())
                        .filter(|_| !art_failed());

                    let artist_name = track.artist.clone();
                    let artist_name_btn = track.artist.clone();
                    let artist_id = detail.links.artist_id.clone();
                    let artist_id_btn = detail.links.artist_id.clone();

                    let album_name = track
                        .album
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| alb_summary_snap.as_ref().map(|a| a.name.clone()));
                    let album_id = detail
                        .links
                        .album_id
                        .clone()
                        .or_else(|| alb_summary_snap.as_ref().map(|a| a.id.clone()));

                    let format_pill = detail
                        .suffix
                        .clone()
                        .or_else(|| track.codec_badge.clone());
                    let year_pill = detail
                        .year
                        .or_else(|| alb_summary_snap.as_ref().and_then(|a| a.year))
                        .filter(|&y| y > 0);
                    let bitrate_pill = detail.bit_rate.filter(|&b| b > 0);
                    let duration_pill = track.duration_secs.filter(|&d| d > 0);
                    let play_count_pill = detail.play_count;

                    let track_for_play = track.clone();
                    let track_for_next = track.clone();
                    let track_for_queue = track.clone();
                    let track_for_star = track.clone();

                    let album_id_for_link = album_id.clone();
                    let album_name_for_link = album_name.clone();
                    let album_id_for_btn = album_id.clone();
                    let album_name_for_btn = album_name.clone();
                    let album_id_for_section = album_id.clone();

                    rsx! {
                        section { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-6 flex flex-col sm:flex-row items-start sm:items-end gap-4 sm:gap-5",
                            div { class: "w-32 h-32 sm:w-44 sm:h-44 rounded-[12px] overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center shrink-0 shadow-xl",
                                if let Some(url) = hero_art {
                                    img {
                                        src: "{url}",
                                        alt: "Cover for {track.title}",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| art_failed.set(true),
                                    }
                                } else {
                                    IconMusic { size: 42, class: "text-beet-text-disabled".to_string() }
                                }
                            }

                            div { class: "w-full sm:flex-1 min-w-0 space-y-2.5",
                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary",
                                    "TRACK"
                                }
                                h1 { class: "text-2xl sm:text-[30px] font-bold tracking-[-0.025em] leading-[1.15] text-beet-text-primary break-words",
                                    "{track.title}"
                                }
                                div { class: "flex flex-wrap items-center gap-x-2 gap-y-1 text-[14px] text-beet-text-secondary",
                                    button {
                                        r#type: "button",
                                        class: "font-semibold text-beet-text-primary hover:text-beet-leaf-text hover:underline cursor-pointer text-left",
                                        onclick: move |_| {
                                            if let Some(ref aid) = artist_id {
                                                nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                            } else {
                                                studio.navigate_to_artist(nav, artist_name.clone());
                                            }
                                        },
                                        "{track.artist}"
                                    }
                                    if let Some(ref alb_title) = album_name {
                                        span { class: "text-beet-text-tertiary", "·" }
                                        button {
                                            r#type: "button",
                                            class: "text-beet-text-secondary hover:text-beet-leaf-text hover:underline cursor-pointer text-left",
                                            onclick: move |_| {
                                                if let Some(ref aid) = album_id_for_link {
                                                    nav.push(Route::AlbumDetailPage { id: aid.clone() });
                                                } else if let Some(ref name) = album_name_for_link {
                                                    studio.navigate_to_album(nav, name.clone());
                                                }
                                            },
                                            "{alb_title}"
                                        }
                                    }
                                }

                                // Metadata pills (duration, format/suffix, bitrate, year, play count)
                                if duration_pill.is_some()
                                    || format_pill.is_some()
                                    || bitrate_pill.is_some()
                                    || year_pill.is_some()
                                    || play_count_pill.is_some()
                                {
                                    div { class: "flex flex-wrap items-center gap-1.5 pt-0.5",
                                        if let Some(secs) = duration_pill {
                                            span { class: "tabular-nums-mono text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary",
                                                "{format_duration(secs)}"
                                            }
                                        }
                                        if let Some(ref fmt) = format_pill {
                                            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wide px-2.5 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary",
                                                "{fmt}"
                                            }
                                        }
                                        if let Some(br) = bitrate_pill {
                                            span { class: "tabular-nums-mono text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary",
                                                "{br} kbps"
                                            }
                                        }
                                        if let Some(yr) = year_pill {
                                            span { class: "tabular-nums-mono text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary",
                                                "{yr}"
                                            }
                                        }
                                        if let Some(pc) = play_count_pill {
                                            span { class: "tabular-nums-mono text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary",
                                                if pc == 1 {
                                                    "1 play"
                                                } else {
                                                    "{pc} plays"
                                                }
                                            }
                                        }
                                    }
                                }

                                // Action buttons
                                div { class: "flex flex-wrap items-center gap-2 sm:gap-2.5 pt-1",
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-4 sm:px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[13px] sm:text-[14px] font-semibold hover:brightness-105 transition-[color,background-color,border-color,filter] cursor-pointer",
                                        onclick: move |_| {
                                            player.play_track(track_for_play.clone());
                                        },
                                        IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                        span {
                                            if is_track_playing {
                                                "Play Again"
                                            } else {
                                                "Play"
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            let title = track_for_next.title.clone();
                                            player.enqueue_next(track_for_next.clone());
                                            studio.show_toast(format!("Playing \"{title}\" next"));
                                        },
                                        IconListPlus { size: 14 }
                                        span { "Play Next" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            let title = track_for_queue.title.clone();
                                            player.enqueue_last(track_for_queue.clone());
                                            studio.show_toast(format!("Added \"{title}\" to queue"));
                                        },
                                        IconListMusic { size: 14 }
                                        span { "Add to Queue" }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: offline_only,
                                        aria_pressed: if is_starred { "true" } else { "false" },
                                        class: if is_starred {
                                            "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-accent-surface border border-beet-accent/40 text-beet-accent-text hover:brightness-110 text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer"
                                        } else {
                                            "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer"
                                        },
                                        onclick: move |_| {
                                            studio.star_track(auth, player, track_for_star.clone(), !is_starred);
                                        },
                                        IconHeart { size: 14, filled: is_starred }
                                        span {
                                            if is_starred {
                                                "Favourited"
                                            } else {
                                                "Favourite"
                                            }
                                        }
                                    }
                                    if album_id_for_btn.is_some() || album_name_for_btn.is_some() {
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                            onclick: move |_| {
                                                if let Some(ref aid) = album_id_for_btn {
                                                    nav.push(Route::AlbumDetailPage { id: aid.clone() });
                                                } else if let Some(ref name) = album_name_for_btn {
                                                    studio.navigate_to_album(nav, name.clone());
                                                }
                                            },
                                            IconDisc3 { size: 14 }
                                            span { "Go to Album" }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-3.5 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors cursor-pointer",
                                        onclick: move |_| {
                                            if let Some(ref aid) = artist_id_btn {
                                                nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                            } else {
                                                studio.navigate_to_artist(nav, artist_name_btn.clone());
                                            }
                                        },
                                        IconUser { size: 14 }
                                        span { "Go to Artist" }
                                    }
                                }
                            }
                        }

                        if !display_album_tracks.is_empty() {
                            div { class: "space-y-3",
                                div { class: "flex flex-wrap items-center justify-between gap-3",
                                    div { class: "flex items-center gap-2",
                                        h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                            "More from this album"
                                        }
                                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            "{display_album_tracks.len()}"
                                        }
                                    }
                                    if let Some(ref aid) = album_id_for_section {
                                        {
                                            let view_aid = aid.clone();
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-secondary hover:text-beet-leaf-text transition-colors cursor-pointer",
                                                    onclick: move |_| {
                                                        nav.push(Route::AlbumDetailPage { id: view_aid.clone() });
                                                    },
                                                    span { "View Album" }
                                                    IconArrowRight { size: 13 }
                                                }
                                            }
                                        }
                                    }
                                }

                                div { class: "space-y-1", role: "list", aria_label: "More from this album",
                                    for (idx, alb_track) in display_album_tracks.iter().enumerate() {
                                        {
                                            let all = display_album_tracks.clone();
                                            let is_current = alb_track.id == current_track_id;
                                            let is_playing = player.is_track_playing(&alb_track.id);
                                            let row_highlight = if is_current {
                                                if is_playing {
                                                    "ring-1 ring-beet-leaf-solid/40".to_string()
                                                } else {
                                                    "!bg-beet-accent-surface/35 !border-beet-accent/45 ring-1 ring-beet-accent/25".to_string()
                                                }
                                            } else {
                                                String::new()
                                            };
                                            let t_next = alb_track.clone();
                                            let t_queue = alb_track.clone();
                                            let t_pl = alb_track.clone();
                                            let t_star = alb_track.clone();
                                            let t_rate = alb_track.clone();
                                            let t_share = alb_track.clone();
                                            let t_inspect = alb_track.clone();
                                            let t_drop = alb_track.clone();
                                            let t_jam = alb_track.clone();
                                            let links = links_snapshot.get(&alb_track.id).cloned().unwrap_or_default();
                                            let link_artist_id = links.artist_id;
                                            let link_album_id = links
                                                .album_id
                                                .or_else(|| album_id_for_section.clone());
                                            let on_drop_library = (!offline_only).then(|| {
                                                EventHandler::new(move |()| {
                                                    studio.drop_track(auth, player, t_drop.clone());
                                                })
                                            });
                                            let is_cached = alb_track.is_offline_cached
                                                || studio.is_track_cached(&alb_track.id);
                                            let row_state = if offline_only && !is_cached {
                                                TrackRowState::OfflineUnavailable
                                            } else {
                                                TrackRowState::Owned {
                                                    is_offline_cached: is_cached,
                                                    starred: alb_track.starred,
                                                    rating: alb_track.rating,
                                                }
                                            };
                                            rsx! {
                                                TrackRow {
                                                    key: "trk-det-alb-{idx}-{alb_track.id}",
                                                    track_number: Some((idx + 1) as u32),
                                                    title: alb_track.title.clone(),
                                                    artist: alb_track.artist.clone(),
                                                    album: alb_track.album.clone(),
                                                    cover_art_url: alb_track.cover_art_url.clone(),
                                                    duration_secs: alb_track.duration_secs,
                                                    codec_badge: alb_track.codec_badge.clone(),
                                                    is_playing,
                                                    state: row_state,
                                                    class: row_highlight,
                                                    on_play: move |_| player.play_queue(all.clone(), idx),
                                                    on_play_next: move |_| {
                                                        player.enqueue_next(t_next.clone());
                                                        studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                                    },
                                                    on_add_to_queue: move |_| {
                                                        player.enqueue_last(t_queue.clone());
                                                        studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                                    },
                                                    on_add_to_playlist: move |_| {
                                                        studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                                    },
                                                    on_add_to_jam: in_jam.then(|| EventHandler::new(move |_| studio.jam_queue_track(t_jam.clone()))),
                                                    on_artist_click: move |artist| {
                                                        if let Some(ref aid) = link_artist_id {
                                                            nav.push(Route::ArtistDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_artist(nav, artist);
                                                        }
                                                    },
                                                    on_album_click: move |album| {
                                                        if let Some(ref aid) = link_album_id {
                                                            nav.push(Route::AlbumDetailPage { id: aid.clone() });
                                                        } else {
                                                            studio.navigate_to_album(nav, album);
                                                        }
                                                    },
                                                    on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                    on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                    on_share: move |_| studio.open_share_track(&t_share),
                                                    on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                                    on_drop: on_drop_library,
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

    fn sample_track(id: &str, title: &str, artist: &str, duration_secs: Option<u32>) -> PlayerTrack {
        PlayerTrack {
            id: id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: Some("Album".to_string()),
            cover_art_url: None,
            cover_art_id: None,
            duration_secs,
            is_discovery: false,
            discovery_track_id: None,
            days_remaining: None,
            starred: false,
            rating: 0,
            codec_badge: None,
            is_offline_cached: false,
            reason_label: None,
        }
    }

    #[test]
    fn detail_track_sort_orders_cleanly() {
        let tracks = vec![
            sample_track("t1", "Zebra", "Bravo", Some(240)),
            sample_track("t2", "alpha", "Charlie", Some(120)),
            sample_track("t3", "Middle", "alpha", None),
        ];

        let default_ids: Vec<_> = sort_detail_tracks(&tracks, DetailTrackSort::Default)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(default_ids, vec!["t1", "t2", "t3"]);

        let title_ids: Vec<_> = sort_detail_tracks(&tracks, DetailTrackSort::TitleAz)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(title_ids, vec!["t2", "t3", "t1"]);

        let artist_ids: Vec<_> = sort_detail_tracks(&tracks, DetailTrackSort::ArtistAz)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(artist_ids, vec!["t3", "t1", "t2"]);

        let dur_ids: Vec<_> = sort_detail_tracks(&tracks, DetailTrackSort::Duration)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(dur_ids, vec!["t2", "t1", "t3"]);
    }

    #[test]
    fn shuffle_tracks_preserves_all_items() {
        let mut tracks = vec![
            sample_track("1", "One", "A", Some(100)),
            sample_track("2", "Two", "B", Some(200)),
            sample_track("3", "Three", "C", Some(300)),
        ];
        shuffle_tracks(&mut tracks);
        let mut ids: Vec<_> = tracks.into_iter().map(|t| t.id).collect();
        ids.sort();
        assert_eq!(ids, vec!["1", "2", "3"]);
    }
}
