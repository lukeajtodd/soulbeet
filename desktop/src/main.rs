#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Soulbeet Desktop Studio: native offline-first Linux & Windows music player.
//!
//! Combines `dioxus-desktop`, in-process `client-core` (local SQLite mirror + FTS5 + offline
//! LRU cache + mutation outbox + Connect WS), native `libmpv` (gapless + ReplayGain + live
//! audio telemetry), `souvlaki` (Linux MPRIS2 / Windows SMTC), and the floating `360×110px`
//! always-on-top Mini-Player window.

mod assets;
mod audio_mpv;
mod desktop_state;
mod jam;
mod media_controls;
mod mini_player;
mod mornye;
mod oidc;
mod updater;
mod views;

use std::collections::HashSet;

use client_core::{ShareTrackEntry, ShareTracksRequest, ShareTracksResponse};
use dioxus::prelude::*;
use dioxus_desktop::{Config, LogicalSize, WindowBuilder};
use shared::jam::{JamPlaybackAction, JamRole};
use tracing_subscriber::EnvFilter;
use ui::{
    classify_local_playlist_category, use_player, CommandPalette, DrawerTab, IconCheck, IconCopy,
    IconDisc3, IconDownload, IconListMusic, IconLoader, IconMusic, IconPause, IconPlay, IconPlus,
    IconRadio, IconRefreshCw, IconShare2, IconSkipBack, IconSkipForward, IconUser,
    IconX, Modal, MultiListenerGuardModal, PaletteCategory, PaletteCommand, PlayerTrack,
    ShareModalTarget, StudioMobileNav, StudioNavSection, StudioPlayerBar, StudioRightDrawer,
    StudioSidebar, StudioTopBar, UndoSnackbar,
};

use crate::assets::StudioAssets;
use crate::audio_mpv::ensure_c_numeric_locale;
use crate::desktop_state::{
    encode_desktop_route, fail_closed_guard_preview, use_desktop_studio, DesktopStudioProvider,
};
use crate::views::{
    ActivityView, DiscoverView, HomeView, LibraryView, SearchView, SettingsView, SetupView,
};

fn main() {
    ensure_c_numeric_locale();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("desktop=info,client_core=info,warn"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let window_icon = dioxus_desktop::tao::window::Icon::from_rgba(
        include_bytes!("../assets/window-icon-32x32.rgba").to_vec(),
        32,
        32,
    )
    .ok();

    let cfg = Config::new()
        .with_menu(None)
        .with_window(
            WindowBuilder::new()
                .with_title("Soulbeet Studio")
                .with_window_icon(window_icon)
                .with_inner_size(LogicalSize::new(1360.0, 860.0))
                .with_min_inner_size(LogicalSize::new(960.0, 640.0)),
        )
        .with_background_color((15, 5, 24, 255));

    dioxus::LaunchBuilder::desktop().with_cfg(cfg).launch(App);
}

#[component]
fn App() -> Element {
    rsx! {
        StudioAssets {}
        DesktopStudioProvider {
            DesktopRoot {}
        }
    }
}

/// Top-level gate component: strictly obeys Dioxus 0.7 Rules of Hooks by isolating all Studio
/// hooks inside [`DesktopShell`] rather than after an early return.
#[component]
fn DesktopRoot() -> Element {
    let studio = use_desktop_studio();
    let is_configured = studio.config.read().is_configured();

    if !is_configured {
        rsx! { SetupView {} }
    } else {
        rsx! { DesktopShell {} }
    }
}

#[component]
fn DesktopShell() -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let cfg = studio.config.read().clone();

    let active_section = (studio.active_section)();
    let active_drawer = (studio.active_drawer)();
    let offline_only = player.offline_only();
    let sync_st = studio.sync_status.read().clone();
    let transfers_snap = studio.transfers_snapshot.read().clone();
    let total_active_badge =
        sync_st.pending_outbox_count + transfers_snap.active_count as usize;
    let needs_attention_badge = transfers_snap.needs_attention_count as usize;
    let sidebar_playlists = studio.sidebar_playlists();
    let connect_devices = studio.connect_devices.read().clone();
    let mini_open = (studio.mini_player_open)();
    let pending_drop_active = studio.pending_drops.read().active().cloned();
    let status_toast = studio.status_toast.read().clone();
    let guard_modal_track = studio.guard_modal_track.read().clone();
    let guard_preview = studio.guard_preview.read().clone();
    let guard_loading = (studio.guard_loading)();
    let inspected_track = studio.inspected_track.read().clone();
    let lyrics = studio.lyrics.read().clone();
    let lyrics_loading = (studio.lyrics_loading)();
    let lyrics_error = studio.lyrics_error.read().clone();
    let available_update = studio.available_update.read().clone();
    let update_dismissed = (studio.update_dismissed)();
    let update_installing = (studio.update_installing)();
    let update_error = studio.update_error.read().clone();
    let jam_room_snap = studio.jam_room.read().clone();
    let jam_member_count = jam_room_snap.as_ref().map(|r| r.members.len());
    let in_jam = jam_room_snap.is_some();
    let mut save_queue_ids = use_signal(|| None::<Vec<String>>);

    // Persist the active desktop route whenever navigation changes (DesktopShell only mounts once authenticated).
    use_effect(move || {
        let section = (studio.active_section)();
        let pid = studio.selected_playlist_id.read().clone();
        let aid = studio.selected_album_id.read().clone();
        let arid = studio.selected_artist_id.read().clone();
        let route = encode_desktop_route(section, pid.as_deref(), aid.as_deref(), arid.as_deref());
        studio.set_last_route(route);
    });

    let palette_commands = build_palette_commands(offline_only, mini_open, cfg.replaygain);

    // Clean up window keyboard listener when DesktopShell unmounts (e.g. on Disconnect).
    use_drop(move || {
        document::eval(
            r#"
            if (window.__soulbeetKeyHandler) {
                window.removeEventListener("keydown", window.__soulbeetKeyHandler);
                window.__soulbeetKeyHandler = null;
            }
            "#,
        );
    });

    // Global desktop keyboard shortcut bridge: always replaces any prior listener cleanly so
    // shortcuts continue working across Disconnect -> Reconnect transitions.
    use_future(move || {
        let mut st = studio;
        async move {
            let mut eval = document::eval(
                r#"
                if (window.__soulbeetKeyHandler) {
                    window.removeEventListener("keydown", window.__soulbeetKeyHandler);
                }
                window.__soulbeetKeyHandler = (evt) => {
                    if (evt.defaultPrevented) return;
                    const active = document.activeElement;
                    const tag = active ? active.tagName : "BODY";
                    const role = active ? active.getAttribute("role") : null;
                    const lowerRole = role ? role.toLowerCase() : "";
                    const editable = !!(active && active.isContentEditable);
                    const dialogOpen = !!document.querySelector('dialog[open], [role="dialog"]:not([inert])');
                    const ctrlOrMeta = !!(evt.ctrlKey || evt.metaKey);
                    const key = evt.key || "";

                    const handled = (ctrlOrMeta && key.toLowerCase() === "k")
                        || key === "Escape"
                        || (!ctrlOrMeta && !evt.altKey && (
                            key === " " || key === "ArrowLeft" || key === "ArrowRight"
                            || "sSpPxXlLqQiIrRmM12345".includes(key)
                        ));
                    if (!handled) return;

                    const upperTag = (tag || "").toUpperCase();
                    const isEscape = key === "Escape";
                    const isCmdK = ctrlOrMeta && key.toLowerCase() === "k";
                    if (!isEscape && !isCmdK) {
                        if (
                            dialogOpen
                            || editable
                            || upperTag === "INPUT"
                            || upperTag === "TEXTAREA"
                            || upperTag === "SELECT"
                            || lowerRole === "combobox"
                            || lowerRole === "listbox"
                            || lowerRole === "option"
                        ) {
                            return;
                        }
                        if (key === " " && (upperTag === "BUTTON" || upperTag === "A" || lowerRole === "button")) {
                            return;
                        }
                    }

                    if (key === " " || key === "ArrowLeft" || key === "ArrowRight" || isCmdK) {
                        evt.preventDefault();
                    }
                    dioxus.send({
                        key,
                        ctrl: ctrlOrMeta,
                        shift: !!evt.shiftKey,
                        alt: !!evt.altKey,
                        tag,
                        role,
                        editable,
                        dialog_open: dialogOpen,
                    });
                };
                window.addEventListener("keydown", window.__soulbeetKeyHandler);
                "#,
            );

            while let Ok(val) = eval.recv::<serde_json::Value>().await {
                let key = val.get("key").and_then(|v| v.as_str()).unwrap_or("");
                let ctrl = val.get("ctrl").and_then(|v| v.as_bool()).unwrap_or(false);
                let shift = val.get("shift").and_then(|v| v.as_bool()).unwrap_or(false);
                let alt = val.get("alt").and_then(|v| v.as_bool()).unwrap_or(false);
                let tag = val.get("tag").and_then(|v| v.as_str()).unwrap_or("BODY");
                let role = val.get("role").and_then(|v| v.as_str());
                let editable = val.get("editable").and_then(|v| v.as_bool()).unwrap_or(false);
                let dialog_open = val
                    .get("dialog_open")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let cmdk_open = *st.cmdk_open.peek();

                if ui::should_ignore_shortcut_target(
                    tag,
                    role,
                    editable,
                    dialog_open,
                    cmdk_open,
                    key,
                    ctrl,
                ) {
                    continue;
                }

                if ctrl && key.eq_ignore_ascii_case("k") {
                    st.cmdk_open.toggle();
                    continue;
                }
                if key == "Escape" {
                    if *st.cmdk_open.peek() {
                        st.cmdk_open.set(false);
                    } else if st.share_modal.peek().is_some() {
                        if !*st.share_submitting.peek() {
                            st.share_modal.set(None);
                        }
                    } else if *st.jam_modal_open.peek() {
                        st.jam_modal_open.set(false);
                    } else if st.guard_modal_track.peek().is_some() {
                        st.guard_modal_track.set(None);
                    } else if !dialog_open && st.active_drawer.peek().is_some() {
                        st.active_drawer.set(None);
                    }
                    continue;
                }
                if ctrl || alt {
                    continue;
                }

                match key {
                    " " => player.toggle_play_pause(),
                    "ArrowLeft" => {
                        if shift {
                            player.previous();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek((cur - 5.0).max(0.0));
                        }
                    }
                    "ArrowRight" => {
                        if shift {
                            player.next();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek(cur + 5.0);
                        }
                    }
                    "m" | "M" => player.toggle_mute(),
                    "l" | "L" => st.toggle_drawer(DrawerTab::Lyrics),
                    "q" | "Q" => st.toggle_drawer(DrawerTab::Queue),
                    "i" | "I" => st.toggle_drawer(DrawerTab::Inspector),
                    "s" | "S" => {
                        if let Some(track) = player.state_signal().peek().current_track.clone() {
                            let next = !track.starred;
                            st.star_track(player, track, next);
                        }
                    }
                    "p" | "P" => {
                        if let Some(track) = player.state_signal().peek().current_track.clone() {
                            if track.is_discovery {
                                st.keep_track(player, track);
                            }
                        }
                    }
                    "x" | "X" => {
                        if let Some(track) = player.state_signal().peek().current_track.clone() {
                            st.drop_track(player, track);
                        }
                    }
                    "r" | "R" => {
                        if let Some(track) = player.state_signal().peek().current_track.clone() {
                            st.start_local_radio(player, track);
                        }
                    }
                    "1" | "2" | "3" | "4" | "5" => {
                        if let (Some(track), Ok(rating)) = (
                            player.state_signal().peek().current_track.clone(),
                            key.parse::<u8>(),
                        ) {
                            st.rate_track(player, track, rating);
                        }
                    }
                    _ => {}
                }
            }
        }
    });

    rsx! {
        div {
            "data-oled": if cfg.oled_mode { "true" } else { "false" },
            class: "h-screen w-screen bg-beet-canvas text-beet-text-primary flex flex-col overflow-hidden",

            if let Some(update) = available_update.filter(|_| !update_dismissed) {
                div { class: "shrink-0 px-4 py-2 bg-beet-accent-surface border-b border-beet-accent/35 flex items-center justify-between gap-3",
                    div { class: "flex items-center gap-2 min-w-0",
                        IconDownload { size: 15, class: "text-beet-accent-text shrink-0".to_string() }
                        span { class: "text-[12px] font-medium text-beet-text-primary shrink-0",
                            "Update available ({update.version})"
                        }
                        if let Some(err) = update_error {
                            span { class: "text-[12px] text-beet-crimson-text truncate",
                                "— {err}"
                            }
                        }
                    }
                    div { class: "flex items-center gap-2 shrink-0",
                        button {
                            r#type: "button",
                            disabled: update_installing,
                            class: "h-7 px-3 rounded-full bg-beet-accent-solid text-white text-[12px] font-semibold hover:opacity-90 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer transition-opacity",
                            onclick: move |_| studio.install_available_update(),
                            if update_installing { "Downloading…" } else { "Install & Restart" }
                        }
                        button {
                            r#type: "button",
                            disabled: update_installing,
                            aria_label: "Dismiss update banner",
                            class: "w-7 h-7 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer text-[15px] leading-none",
                            onclick: move |_| studio.dismiss_update_banner(),
                            "×"
                        }
                    }
                }
            }

            // Main 3-Pane Studio Area
            div { class: "flex-1 flex min-h-0 overflow-hidden",
                // Left 240px Sidebar Rail
                StudioSidebar {
                    active: active_section,
                    on_navigate: move |sec| studio.active_section.set(sec),
                    offline_only,
                    on_toggle_offline: move |next| player.set_offline_only(next),
                    show_offline_toggle: true,
                    active_transfers_count: total_active_badge,
                    needs_attention_count: needs_attention_badge,
                    playlists: sidebar_playlists,
                    on_select_playlist: move |pid| {
                        studio.open_playlist_detail(pid);
                    },
                    username: Some(cfg.device_name.clone()),
                    on_logout: move |_| studio.disconnect_server(player),
                }

                // Center Stage (Sticky Top Bar + Scrolling View)
                div { class: "flex-1 flex flex-col min-w-0 min-h-0 overflow-hidden",
                    StudioTopBar {
                        active: active_section,
                        offline_only,
                        on_toggle_offline: move |next| player.set_offline_only(next),
                        show_offline_toggle: true,
                        hide_search_bar: active_section == StudioNavSection::Search,
                        on_open_palette: move |_| studio.cmdk_open.set(true),
                        on_open_downloads: move |_| studio.active_section.set(StudioNavSection::Activity),
                        on_logout: Some(EventHandler::new(move |_| studio.disconnect_server(player))),
                        active_transfers_count: total_active_badge,
                        needs_attention_count: needs_attention_badge,
                        culture_badge: Some(format!("RG {}", cfg.replaygain.label().to_uppercase())),
                        on_open_jam: Some(EventHandler::new(move |_| studio.open_jam_modal())),
                        jam_member_count,
                    }

                    main { class: "flex-1 overflow-y-auto studio-scrollbar",
                        match active_section {
                            StudioNavSection::Home => rsx! { HomeView {} },
                            StudioNavSection::Discover => rsx! { DiscoverView {} },
                            StudioNavSection::Search => rsx! { SearchView {} },
                            StudioNavSection::Library => rsx! { LibraryView {} },
                            StudioNavSection::Activity => rsx! { ActivityView {} },
                            StudioNavSection::Settings => rsx! { SettingsView {} },
                        }
                    }
                }

                // Collapsible 320px Right Contextual Drawer (Queue / Lyrics / Inspector)
                StudioRightDrawer {
                    active_tab: active_drawer,
                    on_select_tab: move |tab| studio.active_drawer.set(Some(tab)),
                    on_close: move |_| studio.active_drawer.set(None),
                    inspected_track,
                    lyrics,
                    lyrics_loading,
                    lyrics_error,
                    on_fetch_lyrics: move |_| {
                        if let Some(track) = player.current_track() {
                            studio.fetch_lyrics(track.id, Some(track.artist), Some(track.title));
                        }
                    },
                    guard_preview: guard_preview.clone(),
                    guard_loading,
                    on_refresh_guard: move |song_id| studio.audit_delete_guard(song_id),
                    on_open_guard_modal: move |track: ui::PlayerTrack| {
                        let id = track.id.clone();
                        studio.guard_preview.set(Some(fail_closed_guard_preview(
                            id.clone(),
                            "Inspecting household listener protection…".into(),
                        )));
                        studio.guard_modal_track.set(Some(track));
                        studio.audit_delete_guard(id);
                    },
                    on_keep: move |track| studio.keep_track(player, track),
                    on_drop: move |track| studio.drop_track(player, track),
                    on_rate: move |(track, rating)| studio.rate_track(player, track, rating),
                    on_start_radio: move |track| studio.start_local_radio(player, track),
                    on_share: move |track| studio.open_share_track(&track),
                    on_artist_click: Some(EventHandler::new(move |artist: String| {
                        studio.open_artist_by_name(artist);
                    })),
                    on_album_click: Some(EventHandler::new(move |album: String| {
                        studio.open_album_by_name(album);
                    })),
                    on_save_queue_as_playlist: Some(EventHandler::new(move |_| {
                        let ids: Vec<String> = player
                            .snapshot()
                            .queue
                            .into_iter()
                            .map(|t| t.id)
                            .filter(|id| !id.trim().is_empty())
                            .collect();
                        if ids.is_empty() {
                            studio
                                .status_toast
                                .set(Some("No playable library tracks in queue to save.".into()));
                        } else {
                            save_queue_ids.set(Some(ids));
                        }
                    })),
                }
            }

            // Persistent 84px Studio Bottom Player Bar (+ Desktop Mini-Player Pop-Out)
            StudioPlayerBar {
                active_drawer_tab: active_drawer,
                on_toggle_drawer: move |tab| studio.toggle_drawer(tab),
                on_inspect_current: Some(EventHandler::new(move |_| {
                    let showing_current_inspector = *studio.active_drawer.peek()
                        == Some(DrawerTab::Inspector)
                        && studio.inspected_track.peek().is_none();
                    if showing_current_inspector {
                        studio.active_drawer.set(None);
                    } else {
                        studio.inspected_track.set(None);
                        studio.active_drawer.set(Some(DrawerTab::Inspector));
                        if let Some(cur) = player.current_track() {
                            if !cur.id.is_empty() {
                                studio.audit_delete_guard(cur.id);
                            }
                        }
                    }
                })),
                on_artist_click: Some(EventHandler::new(move |artist: String| {
                    studio.open_artist_by_name(artist);
                })),
                on_album_click: Some(EventHandler::new(move |album: String| {
                    studio.open_album_by_name(album);
                })),
                connect_devices,
                connect_status: (studio.connect_status)(),
                local_device_id: cfg.device_id.clone(),
                acquiring_in_flight: sync_st.syncing,
                on_keep: move |track| studio.keep_track(player, track),
                on_drop: move |track| studio.drop_track(player, track),
                on_star: move |(track, starred)| studio.star_track(player, track, starred),
                on_rate: move |(track, rating)| studio.rate_track(player, track, rating),
                on_start_radio: move |track| studio.start_local_radio(player, track),
                on_share: move |track| studio.open_share_track(&track),
                on_add_to_jam: if in_jam {
                    Some(EventHandler::new(move |track| studio.jam_queue_track(track)))
                } else {
                    None
                },
                on_claim_active_device: Some(EventHandler::new(move |_| studio.claim_connect_active())),
                on_transfer_to_device: Some(EventHandler::new(move |dev_id| {
                    studio.transfer_playback_to(player, dev_id);
                })),
                mini_player_open: mini_open,
                on_toggle_mini_player: Some(EventHandler::new(move |_| {
                    studio.toggle_mini_player(player);
                })),
            }

            // Compact Mobile Navigation on narrow windows (< 1024px, below Player Bar)
            StudioMobileNav {
                active: active_section,
                on_navigate: move |sec| studio.active_section.set(sec),
            }

            // Floating 5-second Undo Snackbar for Pending Discovery Drops (or brief status toast)
            if let Some(pending) = pending_drop_active {
                {
                    let key_id = pending.key.clone();
                    let msg = pending.snackbar_message();
                    rsx! {
                        div { class: "fixed bottom-[152px] lg:bottom-24 left-1/2 -translate-x-1/2 z-50 px-4 w-full max-w-md",
                            UndoSnackbar {
                                message: msg,
                                duration_ms: 5000,
                                key_id: Some(key_id.clone()),
                                on_undo: move |_| studio.undo_active_drop(),
                                on_dismiss: move |_| studio.expire_active_drop(key_id.clone(), player),
                            }
                        }
                    }
                }
            } else if let Some(msg) = status_toast {
                div { class: "fixed bottom-[152px] lg:bottom-24 left-1/2 -translate-x-1/2 z-50 px-4 w-full max-w-md",
                    UndoSnackbar {
                        message: msg,
                        action_label: "OK".to_string(),
                        duration_ms: 3500,
                        on_undo: move |_| studio.status_toast.set(None),
                        on_dismiss: move |_| studio.status_toast.set(None),
                    }
                }
            }

            // Shared Add-to-Playlist Picker Modal
            if let Some(track) = studio.add_to_playlist_track.read().clone() {
                AddToPlaylistModal {
                    track,
                    on_close: move |_| studio.add_to_playlist_track.set(None),
                }
            }

            // Track / Album Sharing Modal
            if let Some(target) = studio.share_modal.read().clone() {
                {
                    let modal_key = share_modal_target_key(&target);
                    rsx! {
                        DesktopShareModal {
                            key: "{modal_key}",
                            target,
                            on_close: move |_| {
                                if !*studio.share_submitting.peek() {
                                    studio.share_modal.set(None);
                                }
                            },
                        }
                    }
                }
            }

            // Save Queue as Playlist Modal
            if let Some(ids) = save_queue_ids.read().clone() {
                SaveQueuePlaylistModal {
                    song_ids: ids,
                    on_close: move |_| save_queue_ids.set(None),
                }
            }

            // Soulbeet Jams Collaborative Listening Modal
            if (studio.jam_modal_open)() {
                DesktopJamModal {
                    on_close: move |_| studio.jam_modal_open.set(false),
                }
            }

            // Multi-Listener Delete Guard Sheet for permanent library removals (FAIL-CLOSED while loading/error!)
            if let Some(track) = guard_modal_track {
                {
                    let track_confirm = track.clone();
                    let preview = guard_preview
                        .filter(|p| p.song_id == track.id)
                        .unwrap_or_else(|| {
                            fail_closed_guard_preview(
                                track.id.clone(),
                                "Verifying household listener protection…".into(),
                            )
                        });
                    let preview_confirm = preview.clone();
                    rsx! {
                        MultiListenerGuardModal {
                            preview,
                            track_title: track.title.clone(),
                            track_artist: Some(track.artist.clone()),
                            busy: guard_loading,
                            on_confirm: move |_| {
                                studio.confirm_library_remove(
                                    player,
                                    track_confirm.clone(),
                                    preview_confirm.clone(),
                                );
                            },
                            on_cancel: move |_| studio.guard_modal_track.set(None),
                        }
                    }
                }
            }

            // Accessible Ctrl+K Command Palette
            CommandPalette {
                is_open: (studio.cmdk_open)(),
                commands: palette_commands,
                on_select: move |cmd_id: String| {
                    match cmd_id.as_str() {
                        "nav.home" => studio.active_section.set(StudioNavSection::Home),
                        "nav.discover" => studio.active_section.set(StudioNavSection::Discover),
                        "nav.search" => studio.active_section.set(StudioNavSection::Search),
                        "nav.library" => studio.active_section.set(StudioNavSection::Library),
                        "nav.activity" => studio.active_section.set(StudioNavSection::Activity),
                        "nav.settings" => studio.active_section.set(StudioNavSection::Settings),
                        "play.toggle" => player.toggle_play_pause(),
                        "play.next" => player.next(),
                        "play.prev" => player.previous(),
                        "play.mute" => player.toggle_mute(),
                        "play.mini" => studio.toggle_mini_player(player),
                        "play.replaygain" => {
                            let next = studio.config.peek().replaygain.cycle();
                            studio.set_replaygain(next);
                        }
                        "mode.offline" => player.toggle_offline_only(),
                        "sync.now" => studio.sync_now(false),
                        "drawer.queue" => studio.toggle_drawer(DrawerTab::Queue),
                        "drawer.lyrics" => studio.toggle_drawer(DrawerTab::Lyrics),
                        "drawer.inspector" => studio.toggle_drawer(DrawerTab::Inspector),
                        "jam.open" => studio.open_jam_modal(),
                        _ => {}
                    }
                },
                on_search_query: Some(EventHandler::new(move |q: String| {
                    studio.search_seed_query.set(q);
                    studio.active_section.set(StudioNavSection::Search);
                })),
                on_close: move |_| studio.cmdk_open.set(false),
            }
        }
    }
}

fn build_palette_commands(
    offline_only: bool,
    mini_open: bool,
    rg: audio_mpv::ReplayGainMode,
) -> Vec<PaletteCommand> {
    vec![
        PaletteCommand {
            id: "nav.home".into(),
            label: "Go to Home".into(),
            subtitle: Some("Recent albums & starred favorites".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["jump".into(), "start".into()],
        },
        PaletteCommand {
            id: "nav.discover".into(),
            label: "Go to Discover & Triage".into(),
            subtitle: Some("Pending discovery queue & seasonal packs".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["radar".into(), "seasonal".into(), "triage".into()],
        },
        PaletteCommand {
            id: "nav.search".into(),
            label: "Go to Search".into(),
            subtitle: Some("0ms local SQLite FTS5 & MusicBrainz".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["find".into(), "catalog".into()],
        },
        PaletteCommand {
            id: "nav.library".into(),
            label: "Go to Library & Offline Cache".into(),
            subtitle: Some("Playlists, albums, and offline pinning".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["cache".into(), "pin".into()],
        },
        PaletteCommand {
            id: "nav.activity".into(),
            label: "Go to Activity & Outbox".into(),
            subtitle: Some("Offline mutation outbox & Connect status".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["outbox".into(), "sync".into()],
        },
        PaletteCommand {
            id: "nav.settings".into(),
            label: "Go to Settings".into(),
            subtitle: Some("libmpv ReplayGain, OLED mode & server config".into()),
            category: PaletteCategory::Navigation,
            shortcut: None,
            keywords: vec!["audio".into(), "mpv".into(), "oled".into()],
        },
        PaletteCommand {
            id: "play.toggle".into(),
            label: "Play / Pause".into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Space".into()),
            keywords: vec!["resume".into()],
        },
        PaletteCommand {
            id: "play.next".into(),
            label: "Next Track".into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+→".into()),
            keywords: vec!["skip".into()],
        },
        PaletteCommand {
            id: "play.prev".into(),
            label: "Previous Track".into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Shift+←".into()),
            keywords: vec!["back".into()],
        },
        PaletteCommand {
            id: "play.mini".into(),
            label: if mini_open {
                "Close Floating Mini-Player".into()
            } else {
                "Switch to Floating Mini-Player (360×110)".into()
            },
            subtitle: Some("Always-on-top compact desktop player".into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["pip".into(), "float".into(), "compact".into()],
        },
        PaletteCommand {
            id: "play.replaygain".into(),
            label: format!("Cycle ReplayGain (Current: {})", rg.label()),
            subtitle: Some("Track → Album → Off".into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["loudness".into(), "mpv".into()],
        },
        PaletteCommand {
            id: "mode.offline".into(),
            label: if offline_only {
                "Disable Offline Only Mode".into()
            } else {
                "Enable Offline Only Mode".into()
            },
            subtitle: Some("Play strictly from local cached audio".into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["airplane".into(), "cache".into()],
        },
        PaletteCommand {
            id: "sync.now".into(),
            label: "Sync Library & Flush Outbox".into(),
            subtitle: Some("Delta sync Navidrome & Soulbeet discovery".into()),
            category: PaletteCategory::Curation,
            shortcut: None,
            keywords: vec!["refresh".into(), "delta".into()],
        },
        PaletteCommand {
            id: "drawer.queue".into(),
            label: "Toggle Up Next Queue".into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("Q".into()),
            keywords: vec![],
        },
        PaletteCommand {
            id: "drawer.lyrics".into(),
            label: "Toggle Synced Lyrics".into(),
            subtitle: None,
            category: PaletteCategory::Playback,
            shortcut: Some("L".into()),
            keywords: vec![],
        },
        PaletteCommand {
            id: "drawer.inspector".into(),
            label: "Toggle Track Inspector".into(),
            subtitle: Some("libmpv signal chain & multi-listener guard".into()),
            category: PaletteCategory::Curation,
            shortcut: Some("I".into()),
            keywords: vec!["codec".into(), "flac".into()],
        },
        PaletteCommand {
            id: "jam.open".into(),
            label: "Open Soulbeet Jam".into(),
            subtitle: Some("Start or join a collaborative listening room".into()),
            category: PaletteCategory::Playback,
            shortcut: None,
            keywords: vec!["jam".into(), "listen".into(), "party".into(), "together".into()],
        },
    ]
}

#[component]
fn DesktopJamModal(on_close: EventHandler<()>) -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let room_opt = studio.jam_room.read().clone();
    let active_jams = studio.active_jams.read().clone();
    let jam_err = studio.jam_status_error.read().clone();
    let listening_locally = (studio.jam_listening_locally)();
    let my_user_id = studio.current_user_id();
    let my_username = studio.current_username();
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
                if !has_server {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] text-beet-crimson-text",
                        "Connect a Soulbeet server in Settings to use Soulbeet Jams."
                    }
                } else if offline_only {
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
                        let is_host = crate::jam::is_user_jam_host(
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
                                                studio.status_toast.set(Some(format!("Copied Jam code {}", code_for_copy)));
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
                                            onclick: move |_| studio.leave_jam_room(),
                                            "Leave Jam"
                                        }
                                        if is_host {
                                            button {
                                                r#type: "button",
                                                class: "h-8 px-3 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] font-semibold text-beet-crimson-text hover:brightness-110 cursor-pointer transition-colors",
                                                onclick: move |_| studio.end_jam_room(),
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
                                    disabled: !has_server || offline_only,
                                    class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer shrink-0",
                                    onclick: move |_| {
                                        studio.start_jam(player, create_public(), create_guests_control());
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
                                    disabled: !has_server || offline_only,
                                    class: "flex-1 h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                                    oninput: move |evt| join_code.set(evt.value().to_ascii_uppercase()),
                                }
                                button {
                                    r#type: "button",
                                    disabled: !has_server || offline_only || join_code().trim().is_empty(),
                                    class: "h-9 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[12px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer shrink-0",
                                    onclick: move |_| {
                                        studio.join_jam_room(player, join_code());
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
                                    disabled: !has_server || offline_only,
                                    class: "inline-flex items-center gap-1 text-[11px] text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 cursor-pointer",
                                    onclick: move |_| studio.refresh_active_jams(),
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
                                                        disabled: !has_server || offline_only,
                                                        class: "h-8 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 cursor-pointer shrink-0",
                                                        onclick: move |_| studio.join_jam_room(player, code_join.clone()),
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

#[component]
fn AddToPlaylistModal(track: PlayerTrack, on_close: EventHandler<()>) -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio
        .config
        .read()
        .soulbeet_base_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let mut filter_text = use_signal(String::new);
    let mut new_name = use_signal(String::new);
    let mutating = (studio.playlist_mutating)();
    let can_edit = !offline_only && has_server && !mutating;

    let editable_playlists: Vec<_> = studio
        .playlists
        .read()
        .iter()
        .filter(|item| {
            let cat = classify_local_playlist_category(
                &item.playlist.kind,
                item.playlist.comment.as_deref(),
                item.playlist.is_smart,
            );
            !item.playlist.is_smart && !cat.is_soulbeet_mix()
        })
        .cloned()
        .collect();

    let query = filter_text().trim().to_ascii_lowercase();
    let filtered_playlists: Vec<_> = if query.is_empty() {
        editable_playlists.clone()
    } else {
        editable_playlists
            .iter()
            .filter(|p| p.playlist.name.to_ascii_lowercase().contains(&query))
            .cloned()
            .collect()
    };

    let track_id_create = track.id.clone();

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-base font-semibold text-beet-text-primary truncate",
                        "Add to Playlist"
                    }
                    p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                        "{track.title} · {track.artist}"
                    }
                }
            },
            div { class: "space-y-4",
                if !has_server {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] text-beet-crimson-text",
                        "Connect a Soulbeet server in Settings to edit playlists."
                    }
                } else if offline_only {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary",
                        "Disable Offline Only mode to add tracks to playlists."
                    }
                }

                // Quick create new playlist with this track
                div { class: "space-y-2",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "Quick Create"
                    }
                    div { class: "flex items-center gap-2",
                        input {
                            r#type: "text",
                            value: "{new_name}",
                            placeholder: "New playlist name...",
                            disabled: !can_edit,
                            class: "flex-1 h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                            oninput: move |evt| new_name.set(evt.value()),
                        }
                        button {
                            r#type: "button",
                            disabled: !can_edit || new_name().trim().is_empty(),
                            class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer shrink-0",
                            onclick: move |_| {
                                let name = new_name().trim().to_string();
                                if !name.is_empty() {
                                    studio.create_playlist(
                                        name,
                                        None,
                                        Some(false),
                                        Some(vec![track_id_create.clone()]),
                                        false,
                                        Some(on_close),
                                    );
                                }
                            },
                            IconPlus { size: 13 }
                            span { if mutating { "Saving..." } else { "Create & Add" } }
                        }
                    }
                }

                // Existing editable playlists
                div { class: "space-y-2",
                    div { class: "flex items-center justify-between gap-2",
                        p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            "Your Playlists ({editable_playlists.len()})"
                        }
                    }

                    if editable_playlists.len() > 5 {
                        input {
                            r#type: "text",
                            value: "{filter_text}",
                            placeholder: "Filter playlists...",
                            class: "w-full h-8 px-3 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-[12px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                            oninput: move |evt| filter_text.set(evt.value()),
                        }
                    }

                    if filtered_playlists.is_empty() {
                        p { class: "text-[12px] text-beet-text-tertiary py-3 text-center",
                            if editable_playlists.is_empty() {
                                "No editable playlists yet. Create one above."
                            } else {
                                "No playlists match your filter."
                            }
                        }
                    } else {
                        div { class: "space-y-1.5 max-h-64 overflow-y-auto studio-scrollbar",
                            for item in filtered_playlists.iter() {
                                {
                                    let pid = item.playlist.id.clone();
                                    let pname = item.playlist.name.clone();
                                    let tid = track.id.clone();
                                    rsx! {
                                        button {
                                            key: "pick-pl-{item.playlist.id}",
                                            r#type: "button",
                                            disabled: !can_edit,
                                            class: "w-full flex items-center justify-between gap-3 px-3 py-2 rounded-[10px] bg-beet-surface border border-beet-border-subtle hover:border-beet-leaf-solid/40 hover:bg-beet-surface-high text-left disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors",
                                            onclick: move |_| {
                                                studio.add_tracks_to_playlist(
                                                    pid.clone(),
                                                    pname.clone(),
                                                    vec![tid.clone()],
                                                    Some(on_close),
                                                );
                                            },
                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                IconListMusic { size: 14, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                span { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                    "{item.playlist.name}"
                                                }
                                            }
                                            span { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary shrink-0",
                                                if item.playlist.song_count == 1 {
                                                    "1 TRACK"
                                                } else {
                                                    "{item.playlist.song_count} TRACKS"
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

#[component]
fn SaveQueuePlaylistModal(song_ids: Vec<String>, on_close: EventHandler<()>) -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio
        .config
        .read()
        .soulbeet_base_url
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty());
    let mut name = use_signal(|| "Queue Playlist".to_string());
    let mut is_public = use_signal(|| false);
    let mutating = (studio.playlist_mutating)();
    let can_submit = !offline_only && has_server && !mutating && !name().trim().is_empty();
    let track_count = song_ids.len();
    let track_word = if track_count == 1 { "track" } else { "tracks" };

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-base font-semibold text-beet-text-primary",
                        "Save Queue as Playlist"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "{track_count} {track_word} in queue"
                    }
                }
            },
            div { class: "space-y-4",
                if !has_server {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[12px] text-beet-crimson-text",
                        "Connect a Soulbeet server in Settings to save playlists."
                    }
                } else if offline_only {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary",
                        "Disable Offline Only mode to save playlists."
                    }
                }

                label { class: "block space-y-1.5",
                    span { class: "text-[12px] text-beet-text-secondary", "Playlist Name" }
                    input {
                        r#type: "text",
                        value: "{name}",
                        placeholder: "Queue Playlist",
                        disabled: mutating,
                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-50",
                        oninput: move |evt| name.set(evt.value()),
                    }
                }

                label { class: "inline-flex items-center gap-2.5 text-[13px] text-beet-text-secondary cursor-pointer",
                    input {
                        r#type: "checkbox",
                        checked: is_public(),
                        disabled: mutating,
                        class: "accent-beet-leaf-solid cursor-pointer",
                        onchange: move |evt| is_public.set(evt.checked()),
                    }
                    span { "Public playlist (visible to other household listeners)" }
                }

                div { class: "flex justify-end gap-2.5 pt-2",
                    button {
                        r#type: "button",
                        class: "px-4 py-2 text-sm font-medium rounded-[10px] bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "Cancel"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_submit,
                        class: "px-4 py-2 text-sm font-semibold rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none transition-[filter] cursor-pointer",
                        onclick: move |_| {
                            let trimmed = name().trim().to_string();
                            if !trimmed.is_empty() {
                                studio.create_playlist(
                                    trimmed,
                                    None,
                                    Some(is_public()),
                                    Some(song_ids.clone()),
                                    false,
                                    Some(on_close),
                                );
                            }
                        },
                        if mutating { "Saving..." } else { "Save Playlist" }
                    }
                }
            }
        }
    }
}

/// Formats a single share entry into a human-friendly outcome message.
pub(crate) fn format_share_entry_summary(entry: &ShareTrackEntry) -> String {
    match entry.status.as_str() {
        "shared" => {
            let mode_detail = match entry.link_mode.as_deref() {
                Some("hardlink") => "hardlink, 0 B used",
                Some("reflink") => "reflink, 0 B used",
                Some("copy") => "copy",
                Some(other) => other,
                None => "linked",
            };
            format!("Shared with {} ({mode_detail})", entry.recipient_username)
        }
        "would_share" => format!("Would share with {}", entry.recipient_username),
        "already_in_library" => format!("Already in {}'s library", entry.recipient_username),
        _ => {
            let reason = entry
                .error
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Could not share track");
            format!("{}: {reason}", entry.recipient_username)
        }
    }
}

/// Aggregated per-recipient summary when sharing multiple tracks (e.g. a whole album).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecipientBatchSummary {
    pub username: String,
    pub shared: usize,
    pub already_in_library: usize,
    pub failed: usize,
    pub link_modes: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub(crate) fn summarize_by_recipient(entries: &[ShareTrackEntry]) -> Vec<RecipientBatchSummary> {
    let mut out: Vec<RecipientBatchSummary> = Vec::new();
    for entry in entries {
        let bucket = match out
            .iter_mut()
            .find(|b| b.username == entry.recipient_username)
        {
            Some(existing) => existing,
            None => {
                out.push(RecipientBatchSummary {
                    username: entry.recipient_username.clone(),
                    shared: 0,
                    already_in_library: 0,
                    failed: 0,
                    link_modes: Vec::new(),
                    errors: Vec::new(),
                    warnings: Vec::new(),
                });
                out.last_mut().expect("just pushed")
            }
        };
        match entry.status.as_str() {
            "shared" | "would_share" => {
                bucket.shared += 1;
                if let Some(ref mode) = entry.link_mode {
                    if !bucket.link_modes.iter().any(|m| m == mode) {
                        bucket.link_modes.push(mode.clone());
                    }
                }
            }
            "already_in_library" => bucket.already_in_library += 1,
            _ => {
                bucket.failed += 1;
                if let Some(ref err) = entry.error {
                    let msg = format!("{}: {err}", entry.title);
                    if !bucket.errors.iter().any(|e| e == &msg) {
                        bucket.errors.push(msg);
                    }
                }
            }
        }
        for w in &entry.warnings {
            if !bucket.warnings.iter().any(|existing| existing == w) {
                bucket.warnings.push(w.clone());
            }
        }
    }
    out
}

pub(crate) fn format_recipient_batch_line(summary: &RecipientBatchSummary) -> String {
    let mut parts = Vec::new();
    if summary.shared > 0 {
        let mode_label = match summary.link_modes.as_slice() {
            [only] if only == "hardlink" => " (hardlink, 0 B used)".to_string(),
            [only] if only == "reflink" => " (reflink, 0 B used)".to_string(),
            [only] if only == "copy" => " (copy)".to_string(),
            [] => String::new(),
            modes => format!(" ({})", modes.join(", ")),
        };
        let noun = if summary.shared == 1 {
            "track"
        } else {
            "tracks"
        };
        parts.push(format!("{} {noun} shared{mode_label}", summary.shared));
    }
    if summary.already_in_library > 0 {
        parts.push(format!("{} already in library", summary.already_in_library));
    }
    if summary.failed > 0 {
        parts.push(format!("{} failed", summary.failed));
    }
    if parts.is_empty() {
        format!("{}: no changes", summary.username)
    } else {
        format!("{}: {}", summary.username, parts.join(", "))
    }
}

pub(crate) fn format_share_toast_message(resp: &ShareTracksResponse) -> String {
    let shared_noun = if resp.shared_count == 1 {
        "track"
    } else {
        "tracks"
    };
    if resp.shared_count > 0 && resp.failed_count == 0 {
        if resp.already_in_library_count > 0 {
            format!(
                "Shared {} {shared_noun} ({} already in library).",
                resp.shared_count, resp.already_in_library_count
            )
        } else {
            format!("Shared {} {shared_noun}.", resp.shared_count)
        }
    } else if resp.shared_count > 0 && resp.failed_count > 0 {
        format!(
            "Shared {} {shared_noun}, {} failed.",
            resp.shared_count, resp.failed_count
        )
    } else if resp.already_in_library_count > 0 && resp.failed_count == 0 {
        if resp.already_in_library_count == 1 {
            "Track is already in recipient's library.".to_string()
        } else {
            format!(
                "{} tracks already in recipients' libraries.",
                resp.already_in_library_count
            )
        }
    } else if resp.failed_count > 0 {
        let failed_noun = if resp.failed_count == 1 {
            "track"
        } else {
            "tracks"
        };
        format!("Share failed for {} {failed_noun}.", resp.failed_count)
    } else {
        "Share completed with no changes.".to_string()
    }
}

pub(crate) fn share_modal_target_key(target: &ShareModalTarget) -> String {
    match target {
        ShareModalTarget::Track { song_id, .. } => format!("track-{song_id}"),
        ShareModalTarget::Album { album_id, .. } => format!("album-{album_id}"),
    }
}

pub(crate) fn intersect_selected_recipients(
    selected: &HashSet<String>,
    available_ids: &[String],
) -> Vec<String> {
    let mut ids: Vec<String> = available_ids
        .iter()
        .filter(|id| selected.contains(*id))
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

#[component]
fn DesktopShareModal(target: ShareModalTarget, on_close: EventHandler<()>) -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();

    let (query_song_id, query_album_id) = match &target {
        ShareModalTarget::Track { song_id, .. } => (Some(song_id.clone()), None),
        ShareModalTarget::Album { album_id, .. } => (None, Some(album_id.clone())),
    };

    let mut recipients_res = use_resource(move || {
        let _core = studio.core.read().clone();
        let offline = player.offline_only();
        let has_srv = studio.has_soulbeet_server();
        let song_id = query_song_id.clone();
        let album_id = query_album_id.clone();
        async move {
            if !has_srv {
                return Err(
                    "Connect a Soulbeet server in Settings to share music.".to_string(),
                );
            }
            if offline {
                return Err("Disable Offline Only mode to share music.".to_string());
            }
            studio.list_share_recipients(song_id, album_id).await
        }
    });

    let mut selected_ids = use_signal(HashSet::<String>::new);
    let mut sharing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut response = use_signal(|| None::<ShareTracksResponse>);

    // Ensure studio.share_submitting is always cleared if the modal unmounts.
    use_drop(move || {
        studio.share_submitting.set(false);
    });

    // Prune any selected recipient IDs that no longer exist or already own all tracks.
    use_effect(move || match &*recipients_res.read() {
        Some(Ok(recipients)) => {
            let valid_ids: HashSet<String> = recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect();
            let has_stale = selected_ids.peek().iter().any(|id| !valid_ids.contains(id));
            if has_stale {
                selected_ids.write().retain(|id| valid_ids.contains(id));
            }
        }
        Some(Err(_)) if !selected_ids.peek().is_empty() => {
            selected_ids.write().clear();
        }
        _ => {}
    });

    let target_for_submit = target.clone();
    let is_album = matches!(target, ShareModalTarget::Album { .. });

    let (heading, subtitle) = match &target {
        ShareModalTarget::Track {
            title,
            artist,
            album,
            ..
        } => {
            let sub = match album.as_deref().filter(|a| !a.trim().is_empty()) {
                Some(alb) => format!("{artist} · {alb}"),
                None => artist.clone(),
            };
            (title.clone(), sub)
        }
        ShareModalTarget::Album {
            title,
            artist,
            track_count,
            ..
        } => {
            let noun = if *track_count == 1 { "track" } else { "tracks" };
            (title.clone(), format!("{artist} · {track_count} {noun}"))
        }
    };

    let available_recipient_ids: Vec<String> = match &*recipients_res.read() {
        Some(Ok(recipients)) => recipients
            .iter()
            .filter(|r| !r.already_has_all())
            .map(|r| r.user_id.clone())
            .collect(),
        _ => Vec::new(),
    };
    let selected_count =
        intersect_selected_recipients(&selected_ids.read(), &available_recipient_ids).len();
    let can_share =
        selected_count > 0 && !sharing() && response.read().is_none() && has_server && !offline_only;

    let run_share = move |_| {
        let current_available: Vec<String> = match &*recipients_res.peek() {
            Some(Ok(recipients)) => recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect(),
            _ => Vec::new(),
        };
        let recipient_user_ids =
            intersect_selected_recipients(&selected_ids.peek(), &current_available);
        if recipient_user_ids.is_empty() || *sharing.peek() {
            return;
        }
        let request = match target_for_submit.clone() {
            ShareModalTarget::Track { song_id, .. } => ShareTracksRequest {
                song_ids: vec![song_id],
                album_id: None,
                recipient_user_ids,
                dry_run: false,
            },
            ShareModalTarget::Album { album_id, .. } => ShareTracksRequest {
                song_ids: Vec::new(),
                album_id: Some(album_id),
                recipient_user_ids,
                dry_run: false,
            },
        };
        sharing.set(true);
        studio.share_submitting.set(true);
        error.set(None);
        spawn(async move {
            match studio.share_tracks(request).await {
                Ok(resp) => {
                    studio.show_notice(format_share_toast_message(&resp));
                    response.set(Some(resp));
                }
                Err(msg) => error.set(Some(msg)),
            }
            sharing.set(false);
            studio.share_submitting.set(false);
        });
    };

    let footer = if response.read().is_some() {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: "h-9 px-4 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold cursor-pointer hover:brightness-105 transition-[filter]",
                    onclick: move |_| on_close.call(()),
                    "Done"
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    disabled: sharing(),
                    class: "h-9 px-3.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle text-[13px] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                    onclick: move |_| {
                        if !*sharing.peek() {
                            on_close.call(());
                        }
                    },
                    "Cancel"
                }
                button {
                    r#type: "button",
                    disabled: !can_share,
                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[filter,opacity] cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                    onclick: run_share,
                    if sharing() {
                        IconLoader { size: 14 }
                        span { "Sharing..." }
                    } else {
                        IconShare2 { size: 14 }
                        if selected_count > 1 {
                            span { "Share with {selected_count} users" }
                        } else {
                            span { "Share" }
                        }
                    }
                }
            }
        }
    };

    rsx! {
        Modal {
            on_close: move |_| {
                if !*sharing.peek() {
                    on_close.call(());
                }
            },
            header: rsx! {
                div { class: "space-y-0.5",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary flex items-center gap-2",
                        IconShare2 { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { if is_album { "Share Album" } else { "Share Track" } }
                    }
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "Links directly into recipients' personal libraries with zero duplicate storage."
                    }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                // Target summary card
                div { class: "flex items-center gap-3 p-3 rounded-[10px] bg-beet-surface border border-beet-border-subtle",
                    div { class: "w-10 h-10 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center shrink-0 text-beet-leaf-text",
                        if is_album {
                            IconDisc3 { size: 18 }
                        } else {
                            IconMusic { size: 18 }
                        }
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                            "{heading}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary truncate",
                            "{subtitle}"
                        }
                    }
                }

                if let Some(err) = error() {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }

                // Result view or recipient selector
                if let Some(resp) = response.read().clone() {
                    div { class: "space-y-3",
                        div { class: "flex flex-wrap items-center gap-2",
                            if resp.shared_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                                    IconCheck { size: 12 }
                                    "{resp.shared_count} shared"
                                }
                            }
                            if resp.already_in_library_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[11px] font-medium tabular-nums-mono",
                                    "{resp.already_in_library_count} already in library"
                                }
                            }
                            if resp.failed_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text text-[11px] font-medium tabular-nums-mono",
                                    "{resp.failed_count} failed"
                                }
                            }
                        }

                        if !is_album {
                            div { class: "space-y-1.5",
                                for entry in resp.entries.iter() {
                                    {
                                        let line = format_share_entry_summary(entry);
                                        let row_cls = match entry.status.as_str() {
                                            "shared" => "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text",
                                            "already_in_library" => "bg-beet-surface border-beet-border-subtle text-beet-text-secondary",
                                            _ => "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text",
                                        };
                                        rsx! {
                                            div {
                                                key: "res-{entry.recipient_user_id}-{entry.song_id}",
                                                class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                p { class: "font-medium", "{line}" }
                                                for w in entry.warnings.iter() {
                                                    p { class: "text-[11px] text-beet-gold", "{w}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            {
                                let summaries = summarize_by_recipient(&resp.entries);
                                rsx! {
                                    div { class: "space-y-1.5 max-h-60 overflow-y-auto studio-scrollbar pr-1",
                                        for summary in summaries.iter() {
                                            {
                                                let line = format_recipient_batch_line(summary);
                                                let row_cls = if summary.failed > 0 && summary.shared == 0 {
                                                    "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text"
                                                } else if summary.shared > 0 {
                                                    "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text"
                                                } else {
                                                    "bg-beet-surface border-beet-border-subtle text-beet-text-secondary"
                                                };
                                                rsx! {
                                                    div {
                                                        key: "sum-{summary.username}",
                                                        class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                        p { class: "font-medium", "{line}" }
                                                        for err_line in summary.errors.iter() {
                                                            p { class: "text-[11px] text-beet-crimson-text", "{err_line}" }
                                                        }
                                                        for w in summary.warnings.iter() {
                                                            p { class: "text-[11px] text-beet-gold", "{w}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(scan) = resp.scan_status.as_deref() {
                            p { class: "text-[11px] text-beet-text-tertiary tabular-nums-mono",
                                "Navidrome scan: {scan}"
                            }
                        }
                    }
                } else {
                    match &*recipients_res.read() {
                        None => rsx! {
                            div { class: "py-6 flex items-center justify-center gap-2 text-[13px] text-beet-text-tertiary",
                                IconLoader { size: 15 }
                                span { "Loading recipients..." }
                            }
                        },
                        Some(Err(err_msg)) => rsx! {
                            div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3.5 text-[12px] text-beet-crimson-text space-y-2",
                                p { "{err_msg}" }
                                if has_server && !offline_only {
                                    button {
                                        r#type: "button",
                                        class: "h-7 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-primary text-[11px] cursor-pointer",
                                        onclick: move |_| recipients_res.restart(),
                                        "Retry"
                                    }
                                }
                            }
                        },
                        Some(Ok(recipients)) if recipients.is_empty() => rsx! {
                            div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-5 text-center space-y-1.5",
                                p { class: "text-[13px] font-medium text-beet-text-primary",
                                    "No recipients available"
                                }
                                p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                    "No other household users currently have a music library configured with Track Sharing enabled. Other users can enable it in Settings."
                                }
                            }
                        },
                        Some(Ok(recipients)) => {
                            let shareable_ids: Vec<String> = recipients
                                .iter()
                                .filter(|r| !r.already_has_all())
                                .map(|r| r.user_id.clone())
                                .collect();
                            let all_selected = !shareable_ids.is_empty()
                                && shareable_ids.iter().all(|id| selected_ids.read().contains(id));
                            let everyone_has_it = shareable_ids.is_empty();
                            rsx! {
                                div { class: "space-y-2.5",
                                    div { class: "flex items-center justify-between text-[12px]",
                                        span { class: "font-medium text-beet-text-secondary",
                                            "Share with"
                                        }
                                        if shareable_ids.len() > 1 {
                                            button {
                                                r#type: "button",
                                                disabled: sharing(),
                                                class: "text-beet-accent-text hover:underline cursor-pointer text-[11px] disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none",
                                                onclick: move |_| {
                                                    if *sharing.peek() {
                                                        return;
                                                    }
                                                    if all_selected {
                                                        selected_ids.write().clear();
                                                    } else {
                                                        selected_ids.set(shareable_ids.iter().cloned().collect());
                                                    }
                                                },
                                                if all_selected { "Clear all" } else { "Select all" }
                                            }
                                        }
                                    }

                                    div { class: "space-y-1.5 max-h-56 overflow-y-auto studio-scrollbar pr-1",
                                        for recip in recipients.iter() {
                                            {
                                                let uid = recip.user_id.clone();
                                                let already_has = recip.already_has_all();
                                                let partial_label = if recip.has_partial() {
                                                    recip
                                                        .owned_track_count
                                                        .zip(recip.total_track_count)
                                                        .map(|(o, t)| format!("Has {o} of {t}"))
                                                } else {
                                                    None
                                                };
                                                if already_has {
                                                    rsx! {
                                                        div {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[10px] border bg-beet-surface/60 border-beet-border-subtle text-beet-text-tertiary opacity-75 cursor-default",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[11px] font-medium text-beet-text-secondary shrink-0",
                                                                "Already in library"
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    let is_checked = selected_ids.read().contains(&uid);
                                                    let row_cls = if is_checked {
                                                        "bg-beet-leaf-surface/50 border-beet-leaf-solid/40 text-beet-text-primary"
                                                    } else {
                                                        "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary"
                                                    };
                                                    rsx! {
                                                        label {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[10px] border transition-colors cursor-pointer {row_cls}",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                input {
                                                                    r#type: "checkbox",
                                                                    class: "rounded accent-beet-leaf-solid cursor-pointer shrink-0",
                                                                    checked: is_checked,
                                                                    disabled: sharing(),
                                                                    onchange: move |_| {
                                                                        let mut set = selected_ids.write();
                                                                        if set.contains(&uid) {
                                                                            set.remove(&uid);
                                                                        } else {
                                                                            set.insert(uid.clone());
                                                                        }
                                                                    },
                                                                }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            div { class: "flex items-center gap-2 shrink-0",
                                                                if let Some(partial) = partial_label {
                                                                    span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-gold/10 border border-beet-gold/30 text-[11px] font-medium text-beet-gold tabular-nums-mono",
                                                                        "{partial}"
                                                                    }
                                                                }
                                                                if is_checked {
                                                                    IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if everyone_has_it {
                                        p { class: "text-[12px] text-beet-text-tertiary",
                                            if is_album {
                                                "Everyone already has all tracks of this album in their library."
                                            } else {
                                                "Everyone already has this track in their library."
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
mod share_modal_tests {
    use super::*;

    fn sample_entry(
        recipient: &str,
        status: &str,
        link_mode: Option<&str>,
        error: Option<&str>,
    ) -> ShareTrackEntry {
        ShareTrackEntry {
            song_id: "s1".into(),
            title: "Song One".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            recipient_user_id: format!("u-{recipient}"),
            recipient_username: recipient.into(),
            status: status.into(),
            link_mode: link_mode.map(str::to_string),
            target_path: None,
            target_song_id: None,
            error: error.map(str::to_string),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn formats_single_share_outcomes_clearly() {
        assert_eq!(
            format_share_entry_summary(&sample_entry("bob", "shared", Some("hardlink"), None)),
            "Shared with bob (hardlink, 0 B used)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry("eva", "shared", Some("reflink"), None)),
            "Shared with eva (reflink, 0 B used)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry("frank", "shared", Some("copy"), None)),
            "Shared with frank (copy)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "carol",
                "already_in_library",
                None,
                None
            )),
            "Already in carol's library"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "dave",
                "failed",
                None,
                Some("Recipient disabled sharing")
            )),
            "dave: Recipient disabled sharing"
        );
    }

    #[test]
    fn aggregates_album_share_entries_per_recipient() {
        let mut warn_entry = sample_entry("bob", "shared", Some("hardlink"), None);
        warn_entry.warnings.push("Scan delayed".into());
        let entries = vec![
            warn_entry,
            sample_entry("bob", "shared", Some("hardlink"), None),
            sample_entry("bob", "already_in_library", None, None),
            sample_entry("carol", "failed", None, Some("Disk full")),
        ];
        let sums = summarize_by_recipient(&entries);
        assert_eq!(sums.len(), 2);
        assert_eq!(
            format_recipient_batch_line(&sums[0]),
            "bob: 2 tracks shared (hardlink, 0 B used), 1 already in library"
        );
        assert_eq!(sums[0].warnings, vec!["Scan delayed".to_string()]);
        assert_eq!(format_recipient_batch_line(&sums[1]), "carol: 1 failed");
        assert_eq!(sums[1].errors, vec!["Song One: Disk full".to_string()]);
    }

    #[test]
    fn formats_share_toast_messages_for_all_outcomes() {
        let shared_only = ShareTracksResponse {
            batch_id: "b1".into(),
            dry_run: false,
            shared_count: 3,
            already_in_library_count: 0,
            failed_count: 0,
            scan_status: None,
            entries: Vec::new(),
        };
        assert_eq!(format_share_toast_message(&shared_only), "Shared 3 tracks.");

        let mixed = ShareTracksResponse {
            shared_count: 1,
            already_in_library_count: 2,
            ..shared_only.clone()
        };
        assert_eq!(
            format_share_toast_message(&mixed),
            "Shared 1 track (2 already in library)."
        );

        let already = ShareTracksResponse {
            shared_count: 0,
            already_in_library_count: 1,
            failed_count: 0,
            ..shared_only.clone()
        };
        assert_eq!(
            format_share_toast_message(&already),
            "Track is already in recipient's library."
        );

        let failed = ShareTracksResponse {
            shared_count: 0,
            already_in_library_count: 0,
            failed_count: 2,
            ..shared_only
        };
        assert_eq!(
            format_share_toast_message(&failed),
            "Share failed for 2 tracks."
        );
    }

    #[test]
    fn derives_distinct_modal_keys_and_intersects_selected_recipients() {
        let track_target = ShareModalTarget::Track {
            song_id: "s-42".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
        };
        let album_target = ShareModalTarget::Album {
            album_id: "a-99".into(),
            title: "Album".into(),
            artist: "Artist".into(),
            track_count: 8,
        };
        assert_eq!(share_modal_target_key(&track_target), "track-s-42");
        assert_eq!(share_modal_target_key(&album_target), "album-a-99");

        let selected: HashSet<String> = ["u-bob", "u-stale", "u-alice"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let available = vec!["u-bob".to_string(), "u-carol".to_string()];
        assert_eq!(
            intersect_selected_recipients(&selected, &available),
            vec!["u-bob".to_string()]
        );
    }
}
