//! First-run / server connection setup view for Soulbeet Desktop.
//!
//! Supports both standard Username + Password sign-in (`POST /api/auth/login`) AND
//! direct Token / OpenSubsonic Navidrome setup, verifying credentials live before
//! writing `config.json` (with `0o600` permissions on Unix).

use std::sync::Arc;

use client_core::models::NavidromeCredentials;
use dioxus::prelude::*;
use tokio::sync::Notify;
use ui::{
    use_player, IconCheck, IconLoader, IconMusic, IconShieldCheck, IconX, Logo, SelectOption,
    StudioSelect,
};

use crate::desktop_state::{
    login_with_password, normalize_auth_token, use_desktop_studio, verify_desktop_config,
    DesktopAuthKind,
};
use crate::oidc::{fetch_auth_options, sign_in_with_oidc};

const DEFAULT_SOULBEET_URL: &str = match option_env!("DEFAULT_SERVER_URL") {
    Some(url) => url,
    None => "",
};
const DEFAULT_SSO_PROVIDER: &str = "Pocket ID";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupMode {
    PasswordLogin,
    TokenOrNavidrome,
}

#[component]
pub fn SetupView() -> Element {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let initial = studio.config.read().clone();
    let init_sb_url = initial
        .soulbeet_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_SOULBEET_URL.trim().to_string());
    let init_auth_tok = initial.auth_token.clone().unwrap_or_default();
    let init_auth_kind = initial.auth_kind;
    let init_nav_url = initial
        .navidrome
        .as_ref()
        .map(|n| n.base_url.clone())
        .unwrap_or_default();
    let init_nav_user = initial
        .navidrome
        .as_ref()
        .map(|n| n.username.clone())
        .unwrap_or_default();
    let init_nav_token = initial
        .navidrome
        .as_ref()
        .map(|n| n.subsonic_token.clone())
        .unwrap_or_default();
    let init_nav_salt = initial
        .navidrome
        .as_ref()
        .map(|n| n.subsonic_salt.clone())
        .unwrap_or_default();

    let mut mode = use_signal(|| SetupMode::PasswordLogin);
    let mut soulbeet_url = use_signal(move || init_sb_url);
    let mut login_username = use_signal(String::new);
    let mut login_password = use_signal(String::new);
    let mut auth_token = use_signal(move || init_auth_tok);
    let mut auth_kind = use_signal(move || init_auth_kind);
    let mut nav_url = use_signal(move || init_nav_url);
    let mut nav_user = use_signal(move || init_nav_user);
    let mut nav_token = use_signal(move || init_nav_token);
    let mut nav_salt = use_signal(move || init_nav_salt);
    let mut verifying = use_signal(|| false);
    let mut oidc_waiting = use_signal(|| false);
    let mut oidc_cancel = use_signal(|| None::<Arc<Notify>>);
    let mut form_error = use_signal(|| None::<String>);

    use_drop(move || {
        if let Some(notify) = oidc_cancel.peek().as_ref() {
            notify.notify_waiters();
        }
    });

    let auth_options_res = use_resource(move || {
        let url = soulbeet_url().trim().trim_end_matches('/').to_string();
        async move {
            if url.is_empty() {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            fetch_auth_options(&url).await.ok()
        }
    });

    let sso_provider_label: Option<String> = match &*auth_options_res.read() {
        Some(Some(opts)) => opts
            .sso_provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        Some(None) | None => Some(DEFAULT_SSO_PROVIDER.to_string()),
    };
    let busy = verifying() || oidc_waiting();

    let core_err = studio.core_error.read().clone();

    rsx! {
        div { class: "h-screen w-screen bg-beet-canvas text-beet-text-primary flex items-start justify-center p-6 overflow-y-auto studio-scrollbar",
            div { class: "w-full max-w-xl my-auto rounded-[16px] bg-beet-surface border border-beet-border-default p-6 sm:p-8 space-y-6",
                // Header
                div { class: "flex items-center gap-3.5",
                    Logo { size: 48 }
                    div {
                        h1 { class: "text-[24px] font-bold tracking-[-0.02em] text-beet-text-primary leading-tight",
                            "Soulbeet Desktop Studio"
                        }
                        p { class: "text-[13px] text-beet-text-secondary mt-0.5",
                            "Offline-first native music player with instant local library browsing."
                        }
                    }
                }

                // Mode Switcher
                div { class: "inline-flex items-center gap-1 p-1 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                    button {
                        r#type: "button",
                        disabled: busy,
                        class: if mode() == SetupMode::PasswordLogin {
                            "h-8 px-3.5 rounded-[7px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[13px] font-semibold cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
                        } else {
                            "h-8 px-3.5 rounded-[7px] border border-transparent text-beet-text-secondary hover:text-beet-text-primary text-[13px] font-medium cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
                        },
                        onclick: move |_| {
                            form_error.set(None);
                            mode.set(SetupMode::PasswordLogin);
                        },
                        "Sign In"
                    }
                    button {
                        r#type: "button",
                        disabled: busy,
                        class: if mode() == SetupMode::TokenOrNavidrome {
                            "h-8 px-3.5 rounded-[7px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[13px] font-semibold cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
                        } else {
                            "h-8 px-3.5 rounded-[7px] border border-transparent text-beet-text-secondary hover:text-beet-text-primary text-[13px] font-medium cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
                        },
                        onclick: move |_| {
                            form_error.set(None);
                            mode.set(SetupMode::TokenOrNavidrome);
                        },
                        "Token / Direct Navidrome"
                    }
                }

                if let Some(err) = form_error().or(core_err) {
                    div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] text-beet-crimson-text",
                        "{err}"
                    }
                }

                // Soulbeet Server URL (shared across tabs)
                div { class: "space-y-2.5",
                    label { class: "block space-y-1",
                        span { class: "text-[12px] text-beet-text-secondary", "Soulbeet Server URL" }
                        input {
                            r#type: "url",
                            value: "{soulbeet_url}",
                            placeholder: "https://soulbeet.example.com",
                            class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                            oninput: move |evt| soulbeet_url.set(evt.value()),
                        }
                    }

                    if mode() == SetupMode::PasswordLogin {
                        if let Some(provider_name) = sso_provider_label.clone() {
                            div { class: "pt-1 space-y-2.5",
                                button {
                                    r#type: "button",
                                    disabled: busy || soulbeet_url().trim().is_empty(),
                                    class: "w-full inline-flex items-center justify-center gap-2.5 h-11 px-5 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]",
                                    onclick: move |_| {
                                        if verifying() || oidc_waiting() {
                                            return;
                                        }
                                        let sb_url = soulbeet_url().trim().trim_end_matches('/').to_string();
                                        if sb_url.is_empty() {
                                            form_error.set(Some("Enter your Soulbeet server URL first.".to_string()));
                                            return;
                                        }
                                        let notify = Arc::new(Notify::new());
                                        oidc_cancel.set(Some(notify.clone()));
                                        form_error.set(None);
                                        oidc_waiting.set(true);

                                        spawn(async move {
                                            let res = sign_in_with_oidc(&sb_url, Some(notify)).await;
                                            match res {
                                                Ok(exchange) => {
                                                    match studio
                                                        .sign_in_with_bearer_token(&sb_url, &exchange.token, player)
                                                        .await
                                                    {
                                                        Ok(()) => {
                                                            oidc_waiting.set(false);
                                                            oidc_cancel.set(None);
                                                        }
                                                        Err(err) => {
                                                            form_error.set(Some(err));
                                                            oidc_waiting.set(false);
                                                            oidc_cancel.set(None);
                                                        }
                                                    }
                                                }
                                                Err(err) => {
                                                    form_error.set(Some(err));
                                                    oidc_waiting.set(false);
                                                    oidc_cancel.set(None);
                                                }
                                            }
                                        });
                                    },
                                    if oidc_waiting() {
                                        IconLoader { size: 16 }
                                        span { "Waiting for browser sign-in…" }
                                    } else {
                                        IconShieldCheck { size: 17 }
                                        span { "Sign in with {provider_name}" }
                                    }
                                }

                                if oidc_waiting() {
                                    div { class: "flex items-center justify-between gap-3 px-3 py-2 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[12px] text-beet-text-secondary",
                                        span { "Complete sign-in in your browser tab. Waiting for callback…" }
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center gap-1 px-2 py-1 rounded-[6px] text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                            onclick: move |_| {
                                                if let Some(notify) = oidc_cancel.peek().as_ref() {
                                                    notify.notify_waiters();
                                                }
                                            },
                                            IconX { size: 13 }
                                            span { "Cancel" }
                                        }
                                    }
                                }

                                div { class: "flex items-center gap-3 py-1",
                                    div { class: "flex-1 h-px bg-beet-border-subtle" }
                                    span { class: "text-[11px] uppercase tracking-wider text-beet-text-tertiary",
                                        "or sign in with password"
                                    }
                                    div { class: "flex-1 h-px bg-beet-border-subtle" }
                                }
                            }
                        }

                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2.5",
                            label { class: "block space-y-1",
                                span { class: "text-[12px] text-beet-text-secondary", "Username" }
                                input {
                                    r#type: "text",
                                    value: "{login_username}",
                                    placeholder: "alice",
                                    autocomplete: "username",
                                    class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                    oninput: move |evt| login_username.set(evt.value()),
                                }
                            }
                            label { class: "block space-y-1",
                                span { class: "text-[12px] text-beet-text-secondary", "Password" }
                                input {
                                    r#type: "password",
                                    value: "{login_password}",
                                    placeholder: "••••••••",
                                    autocomplete: "current-password",
                                    class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                    oninput: move |evt| login_password.set(evt.value()),
                                }
                            }
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "Signs in via /api/auth/login and automatically bootstraps scoped Navidrome OpenSubsonic credentials."
                        }
                    } else {
                        div { class: "grid grid-cols-1 sm:grid-cols-3 gap-2.5",
                            label { class: "sm:col-span-2 block space-y-1",
                                span { class: "text-[12px] text-beet-text-secondary", "Auth Token / Session Cookie" }
                                input {
                                    r#type: "password",
                                    value: "{auth_token}",
                                    placeholder: "Bearer token or auth_token cookie value",
                                    class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                    oninput: move |evt| auth_token.set(evt.value()),
                                }
                            }
                            div { class: "space-y-1",
                                label {
                                    r#for: "desktop-setup-auth-kind",
                                    class: "block text-[12px] text-beet-text-secondary",
                                    "Auth Header"
                                }
                                StudioSelect {
                                    id: "desktop-setup-auth-kind",
                                    name: "auth_kind",
                                    aria_label: "Auth Header",
                                    value: match auth_kind() {
                                        DesktopAuthKind::Bearer => "bearer",
                                        DesktopAuthKind::SessionCookie => "cookie",
                                    },
                                    options: vec![
                                        SelectOption::new("bearer", "Bearer"),
                                        SelectOption::new("cookie", "Session Cookie"),
                                    ],
                                    on_change: move |val: String| {
                                        auth_kind.set(if val == "cookie" {
                                            DesktopAuthKind::SessionCookie
                                        } else {
                                            DesktopAuthKind::Bearer
                                        });
                                    },
                                }
                            }
                        }

                        // Direct Navidrome OpenSubsonic Section
                        div { class: "pt-4 border-t border-beet-border-subtle space-y-3",
                            div { class: "flex items-center justify-between",
                                h2 { class: "text-[13px] font-semibold text-beet-text-primary",
                                    "Navidrome OpenSubsonic (Optional Direct Override)"
                                }
                                span { class: "tabular-nums-mono text-[10px] uppercase tracking-wider text-beet-text-tertiary",
                                    "Direct Stream & Sync"
                                }
                            }

                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2.5",
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "Navidrome URL" }
                                    input {
                                        r#type: "url",
                                        value: "{nav_url}",
                                        placeholder: "https://navidrome.example.com",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                        oninput: move |evt| nav_url.set(evt.value()),
                                    }
                                }
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "Username" }
                                    input {
                                        r#type: "text",
                                        value: "{nav_user}",
                                        placeholder: "listener",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                        oninput: move |evt| nav_user.set(evt.value()),
                                    }
                                }
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "Subsonic Token (md5)" }
                                    input {
                                        r#type: "password",
                                        value: "{nav_token}",
                                        placeholder: "Subsonic t= token",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                        oninput: move |evt| nav_token.set(evt.value()),
                                    }
                                }
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "Subsonic Salt" }
                                    input {
                                        r#type: "text",
                                        value: "{nav_salt}",
                                        placeholder: "Subsonic s= salt",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                        oninput: move |evt| nav_salt.set(evt.value()),
                                    }
                                }
                            }
                        }
                    }
                }

                // Actions
                div { class: "flex items-center justify-between gap-3 pt-2",
                    div { class: "flex items-center gap-2 text-[12px] text-beet-text-tertiary",
                        IconMusic { size: 15, class: "text-beet-leaf-text".to_string() }
                        span { "Gapless libmpv · ReplayGain · 0600 Config" }
                    }
                    button {
                        r#type: "button",
                        disabled: busy,
                        class: "inline-flex items-center gap-2 h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]",
                        onclick: move |_| {
                            if verifying() || oidc_waiting() {
                                return;
                            }
                            let current_mode = mode();
                            let sb_url = soulbeet_url().trim().trim_end_matches('/').to_string();
                            let uname = login_username().trim().to_string();
                            let pass = login_password();
                            let raw_tok = auth_token();
                            let akind = auth_kind();
                            let nu = nav_url().trim().trim_end_matches('/').to_string();
                            let nuser = nav_user().trim().to_string();
                            let ntok = nav_token().trim().to_string();
                            let nsalt = nav_salt().trim().to_string();
                            let base_cfg = studio.config.peek().clone();

                            form_error.set(None);
                            verifying.set(true);

                            spawn(async move {
                                let mut next = base_cfg;
                                if current_mode == SetupMode::PasswordLogin {
                                    if sb_url.is_empty() || uname.is_empty() || pass.is_empty() {
                                        form_error.set(Some(
                                            "Enter your Soulbeet URL, username, and password."
                                                .to_string(),
                                        ));
                                        verifying.set(false);
                                        return;
                                    }
                                    match login_with_password(&sb_url, &uname, &pass).await {
                                        Ok(res) => {
                                            if res.password_change_required {
                                                form_error.set(Some(
                                                    "This account still uses the default password. Change it in the Soulbeet web UI first, then sign in here."
                                                        .to_string(),
                                                ));
                                                verifying.set(false);
                                                return;
                                            }
                                            next.soulbeet_base_url = Some(sb_url);
                                            next.auth_kind = DesktopAuthKind::SessionCookie;
                                            next.auth_token = Some(res.session_cookie);
                                            next.navidrome = None;
                                        }
                                        Err(err) => {
                                            form_error.set(Some(err));
                                            verifying.set(false);
                                            return;
                                        }
                                    }
                                } else {
                                    let normalized_tok = normalize_auth_token(&raw_tok, akind);
                                    next.soulbeet_base_url =
                                        (!sb_url.is_empty()).then_some(sb_url);
                                    next.auth_token =
                                        (!normalized_tok.is_empty()).then_some(normalized_tok);
                                    next.auth_kind = akind;
                                    next.navidrome = if !nu.is_empty() && !nuser.is_empty() {
                                        Some(NavidromeCredentials {
                                            base_url: nu,
                                            username: nuser,
                                            subsonic_salt: nsalt,
                                            subsonic_token: ntok,
                                            api_version: "1.16.1".to_string(),
                                            client_name: "Soulbeet".to_string(),
                                        })
                                    } else {
                                        None
                                    };
                                }

                                if !next.is_configured() {
                                    form_error.set(Some(
                                        "Enter a Soulbeet URL + credentials, or direct Navidrome credentials."
                                            .to_string(),
                                    ));
                                    verifying.set(false);
                                    return;
                                }

                                // Verify credentials live before persisting config & entering Studio.
                                match verify_desktop_config(&next).await {
                                    Ok(boot) => {
                                        verifying.set(false);
                                        studio.connect_with_config(next, boot, player);
                                    }
                                    Err(err) => {
                                        form_error.set(Some(err));
                                        verifying.set(false);
                                    }
                                }
                            });
                        },
                        if verifying() {
                            IconLoader { size: 16 }
                            span { "Verifying…" }
                        } else {
                            IconCheck { size: 16 }
                            span { "Connect & Sync Library" }
                        }
                    }
                }
            }
        }
    }
}
