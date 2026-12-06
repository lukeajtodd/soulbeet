use dioxus::fullstack::{WebSocketOptions, Websocket};
use dioxus::prelude::*;
use shared::jam::{JamClientMessage, JamRoomSnapshot, JamServerEvent, JamSummary};

#[cfg(feature = "server")]
use std::sync::{Arc, LazyLock};
#[cfg(feature = "server")]
use std::time::Duration;

#[cfg(feature = "server")]
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{
        header::{
            ACCEPT, ACCEPT_ENCODING, ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION,
            CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
            IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, LAST_MODIFIED, RANGE, VARY,
        },
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri,
    },
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
#[cfg(feature = "server")]
use dioxus::fullstack::WebsocketError;
#[cfg(feature = "server")]
use dioxus::logger::tracing::{info, warn};
#[cfg(feature = "server")]
use futures::TryStreamExt;
#[cfg(feature = "server")]
use tokio::sync::broadcast;
#[cfg(feature = "server")]
use tower_cookies::Cookies;

#[cfg(feature = "server")]
use crate::{
    core::{
        index::{NavidromeOf, ServerNavidrome},
        jam::{JamEnvelope, JamError, JamHub, JAM_HUB},
    },
    server_fns::{
        download::{origin_allowed_with_proxy, session_still_valid},
        forbidden_error,
        guard::{extract_session_token, load_session},
        refusal_error,
    },
    AuthSession,
};

#[cfg(feature = "server")]
const SESSION_RECHECK: Duration = Duration::from_secs(15);

/// Keepalive interval (< Nginx / Nginx Proxy Manager default 60s `proxy_read_timeout`).
#[cfg(feature = "server")]
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);

#[cfg(feature = "server")]
const MAX_ID_LEN: usize = 256;
#[cfg(feature = "server")]
const X_ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");
#[cfg(feature = "server")]
const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
#[cfg(feature = "server")]
const STREAM_CSP: HeaderValue = HeaderValue::from_static("default-src 'none'; sandbox");
#[cfg(feature = "server")]
const VARY_AUTH: HeaderValue = HeaderValue::from_static("Cookie, Authorization");

#[cfg(feature = "server")]
const FORWARDED_REQUEST_HEADERS: &[HeaderName] = &[
    RANGE,
    IF_RANGE,
    IF_NONE_MATCH,
    IF_MODIFIED_SINCE,
    ACCEPT,
];

#[cfg(feature = "server")]
const FORWARDED_RESPONSE_HEADERS: &[HeaderName] = &[
    CONTENT_TYPE,
    CONTENT_LENGTH,
    CONTENT_RANGE,
    ACCEPT_RANGES,
    ETAG,
    LAST_MODIFIED,
    CONTENT_DISPOSITION,
];

#[cfg(feature = "server")]
static JAM_STREAM_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("jam stream HTTP client")
});

#[cfg(feature = "server")]
fn jam_error(err: JamError) -> ServerFnError {
    match err {
        JamError::Forbidden(_) | JamError::NotMember => forbidden_error(err),
        JamError::RoomNotFound
        | JamError::RoomFull
        | JamError::QueueFull
        | JamError::QueueItemNotFound
        | JamError::InvalidInput(_) => refusal_error(err),
    }
}

/// Creates a new collaborative Jam room with the signed-in user as Host.
#[post("/api/jam", auth: AuthSession)]
pub async fn create_jam(
    is_public: Option<bool>,
    guests_can_control: Option<bool>,
) -> Result<JamRoomSnapshot, ServerFnError> {
    let user = auth.0.id();
    Ok(JAM_HUB
        .create_room(
            &user,
            &auth.0.username,
            is_public.unwrap_or(true),
            guests_can_control.unwrap_or(true),
        )
        .await)
}

/// Lists active public household Jam rooms.
#[get("/api/jam/active", _auth: AuthSession)]
pub async fn list_active_jams() -> Result<Vec<JamSummary>, ServerFnError> {
    Ok(JAM_HUB.list_active_public().await)
}

/// Joins an active Jam room by its 6-character code or `room_id`.
#[post("/api/jam/{code}/join", auth: AuthSession)]
pub async fn join_jam(code: String) -> Result<JamRoomSnapshot, ServerFnError> {
    let user = auth.0.id();
    JAM_HUB
        .join_room(&code, &user, &auth.0.username)
        .await
        .map_err(jam_error)
}

/// Leaves a Jam room (transferring host if other members remain, or closing if empty).
#[post("/api/jam/{room_id}/leave", auth: AuthSession)]
pub async fn leave_jam(room_id: String) -> Result<(), ServerFnError> {
    let user = auth.0.id();
    JAM_HUB
        .leave_room(&room_id, &user)
        .await
        .map_err(jam_error)
}

/// Ends a Jam room immediately (host only).
#[post("/api/jam/{room_id}/end", auth: AuthSession)]
pub async fn end_jam(room_id: String) -> Result<(), ServerFnError> {
    let user = auth.0.id();
    JAM_HUB.end_room(&room_id, &user).await.map_err(jam_error)
}

/// Collaborative Jam WebSocket (`WS /api/ws/jam/{room_id}`).
///
/// Requires the authenticated user to have created or joined `room_id` first.
/// Streams live `RoomSnapshot`, `MemberJoined`, `MemberLeft`, `QueueUpdated`,
/// `PlaybackUpdated`, `Pong`, `RoomClosed`, and `Error` events.
#[get("/api/ws/jam/{room_id}", auth: AuthSession, cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn jam_ws(
    room_id: String,
    options: WebSocketOptions,
) -> Result<Websocket<JamClientMessage, JamServerEvent>, ServerFnError> {
    let user = auth.0.id();

    let public_url = crate::config::CONFIG
        .public_url()
        .and_then(|p| p.as_ref().ok());
    let allowed = origin_allowed_with_proxy(
        &headers,
        &uri,
        public_url,
        crate::config::trust_proxy_headers(),
    )
    .map_err(|e| refusal_error(format!("Cannot tell this request's address: {e}")))?;
    if let Err(why) = allowed {
        warn!("Refused a Jam socket for user {user}: {why}");
        return Err(forbidden_error(
            "Jam WebSocket can only be opened from Soulbeet's own origin or a native client",
        ));
    }

    JAM_HUB
        .check_member(&room_id, &user)
        .await
        .map_err(jam_error)?;

    let token = extract_session_token(Some(&cookies), &headers);
    let user_for_upgrade = user.clone();
    let room_for_upgrade = room_id.clone();

    Ok(options
        .on_failed_upgrade(move |err| {
            warn!(
                "Jam WS upgrade failed for user {} (room {}): {}",
                user_for_upgrade, room_for_upgrade, err
            );
        })
        .on_upgrade(move |mut socket| async move {
            let (conn_id, initial_snapshot, mut rx) =
                match JAM_HUB.attach_ws(&room_id, &user).await {
                    Ok(attached) => attached,
                    Err(err) => {
                        let _ = socket
                            .send(JamServerEvent::RoomClosed {
                                reason: err.to_string(),
                            })
                            .await;
                        return;
                    }
                };

            info!(
                "Jam WS connected for user {} in room {} (conn {})",
                user, room_id, conn_id
            );

            if socket
                .send(JamServerEvent::RoomSnapshot(initial_snapshot))
                .await
                .is_err()
            {
                drop(rx);
                JAM_HUB.detach_ws(&room_id, &user, conn_id).await;
                return;
            }

            let mut recheck = tokio::time::interval_at(
                tokio::time::Instant::now() + SESSION_RECHECK,
                SESSION_RECHECK,
            );
            let mut keepalive = tokio::time::interval_at(
                tokio::time::Instant::now() + KEEPALIVE_INTERVAL,
                KEEPALIVE_INTERVAL,
            );

            loop {
                tokio::select! {
                    _ = recheck.tick() => {
                        let valid = session_still_valid(
                            token.as_deref(),
                            &crate::db::DB,
                            crate::secret_key::current(),
                            &user,
                        )
                        .await;
                        if !valid {
                            info!("Jam WS closed for user {}: session ended", user);
                            break;
                        }
                    }
                    _ = keepalive.tick() => {
                        match JAM_HUB.keepalive_snapshot(&room_id, &user).await {
                            Some(snapshot) => {
                                if socket.send(JamServerEvent::RoomSnapshot(snapshot)).await.is_err() {
                                    break;
                                }
                            }
                            None => {
                                let _ = socket
                                    .send(JamServerEvent::RoomClosed {
                                        reason: "Jam room ended".to_string(),
                                    })
                                    .await;
                                break;
                            }
                        }
                    }
                    received = rx.recv() => {
                        match received {
                            Ok(JamEnvelope::Broadcast(event)) => {
                                let is_closed = matches!(event, JamServerEvent::RoomClosed { .. });
                                let send_err = socket.send(event).await.is_err();
                                if is_closed && !send_err {
                                    // Give reverse proxies a brief window to flush the RoomClosed frame before TCP FIN.
                                    tokio::time::sleep(Duration::from_millis(150)).await;
                                }
                                if send_err || is_closed {
                                    break;
                                }
                            }
                            Ok(JamEnvelope::Targeted {
                                user_id,
                                conn_id: target_conn,
                                event,
                            }) => {
                                if user_id == user.as_str()
                                    && target_conn.is_none_or(|cid| cid == conn_id)
                                    && socket.send(event).await.is_err()
                                {
                                    break;
                                }
                            }
                            Ok(JamEnvelope::DisconnectUser { user_id }) => {
                                if user_id == user.as_str() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                warn!(
                                    "Jam WS for user {} in room {} lagged by {} events",
                                    user, room_id, skipped
                                );
                                match JAM_HUB.room_snapshot(&room_id, &user).await {
                                    Some(snapshot) => {
                                        if socket
                                            .send(JamServerEvent::RoomSnapshot(snapshot))
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                    None => {
                                        let _ = socket
                                            .send(JamServerEvent::RoomClosed {
                                                reason: "Jam room ended".to_string(),
                                            })
                                            .await;
                                        break;
                                    }
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    incoming = socket.recv() => {
                        match incoming {
                            Ok(msg) => {
                                if let Err(err) = JAM_HUB
                                    .handle_message(&room_id, &user, conn_id, msg)
                                    .await
                                {
                                    if matches!(err, JamError::RoomNotFound | JamError::NotMember) {
                                        let _ = socket
                                            .send(JamServerEvent::RoomClosed {
                                                reason: err.to_string(),
                                            })
                                            .await;
                                        break;
                                    }
                                    if socket
                                        .send(JamServerEvent::Error {
                                            message: err.to_string(),
                                        })
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            Err(
                                err @ (WebsocketError::Json(_)
                                | WebsocketError::Deserialization(_)
                                | WebsocketError::Cbor(_)),
                            ) => {
                                warn!(
                                    "Ignoring malformed Jam WS frame for user {} in room {}: {}",
                                    user, room_id, err
                                );
                                if socket
                                    .send(JamServerEvent::Error {
                                        message: "Malformed Jam message".to_string(),
                                    })
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }

            drop(rx);
            JAM_HUB.detach_ws(&room_id, &user, conn_id).await;
            info!(
                "Jam WS disconnected for user {} in room {} (conn {})",
                user, room_id, conn_id
            );
        }))
}

#[cfg(feature = "server")]
#[derive(Debug, serde::Deserialize, Default)]
pub struct JamStreamQuery {
    #[serde(rename = "maxBitRate")]
    pub max_bitrate: Option<u32>,
    pub format: Option<String>,
}

#[cfg(feature = "server")]
struct OptionalCookies(Option<Cookies>);

#[cfg(feature = "server")]
impl<S> axum::extract::FromRequestParts<S> for OptionalCookies
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.extensions.get::<Cookies>().cloned()))
    }
}

#[cfg(feature = "server")]
#[derive(Clone)]
enum SessionVerifier {
    Live,
    #[cfg(test)]
    Fixed {
        db: sqlx::SqlitePool,
        key: Arc<crate::secret_key::SecretKey>,
    },
}

#[cfg(feature = "server")]
impl SessionVerifier {
    async fn verify(&self, token: Option<&str>) -> Result<crate::auth::UserCtx, StatusCode> {
        match self {
            Self::Live => load_session(token, &crate::db::DB, crate::secret_key::current())
                .await
                .map_err(|(status, _)| status),
            #[cfg(test)]
            Self::Fixed { db, key } => load_session(token, db, key)
                .await
                .map_err(|(status, _)| status),
        }
    }
}

#[cfg(feature = "server")]
#[derive(Clone)]
struct JamStreamState {
    hub: &'static JamHub,
    navidrome: Arc<dyn NavidromeOf>,
    sessions: SessionVerifier,
}

#[cfg(feature = "server")]
impl JamStreamState {
    fn live() -> Self {
        Self {
            hub: &JAM_HUB,
            navidrome: Arc::new(ServerNavidrome),
            sessions: SessionVerifier::Live,
        }
    }
}

/// Builds the Axum router for `GET /api/jam/{room_id}/stream/{song_id}`.
#[cfg(feature = "server")]
pub fn jam_stream_router() -> Router {
    stream_router_with_state(JamStreamState::live())
}

#[cfg(feature = "server")]
fn stream_router_with_state(state: JamStreamState) -> Router {
    Router::new()
        .route("/api/jam/{room_id}/stream/{song_id}", get(stream_jam_track))
        .with_state(state)
}

#[cfg(feature = "server")]
fn validate_path_id(raw: &str) -> Option<&str> {
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f)
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains("..")
    {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ID_LEN {
        return None;
    }
    Some(trimmed)
}

#[cfg(feature = "server")]
fn error_response(status: StatusCode) -> Response {
    (
        status,
        [
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (VARY, VARY_AUTH),
        ],
    )
        .into_response()
}

#[cfg(feature = "server")]
fn is_subsonic_error_content_type(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase())
        .is_some_and(|ct| {
            matches!(
                ct.as_str(),
                "application/json" | "application/xml" | "text/xml" | "text/plain"
            )
        })
}

/// Room-scoped Subsonic audio stream proxy (`GET /api/jam/{room_id}/stream/{song_id}`).
///
/// Authenticates the caller via `AuthSession` (cookie or Bearer JWT), verifies they belong to
/// `room_id`, resolves the track owner's `NavidromeClient` (`added_by_user_id` -> `host_user_id`
/// -> caller), and streams audio bytes directly from Navidrome with `Range` and `Content-*`
/// headers preserved.
#[cfg(feature = "server")]
async fn stream_jam_track(
    State(state): State<JamStreamState>,
    cookies: OptionalCookies,
    method: Method,
    Path((room_id, song_id)): Path<(String, String)>,
    Query(query): Query<JamStreamQuery>,
    req_headers: HeaderMap,
) -> Response {
    let token = extract_session_token(cookies.0.as_ref(), &req_headers);
    let caller = match state.sessions.verify(token.as_deref()).await {
        Ok(ctx) => ctx,
        Err(status) => return error_response(status),
    };

    let Some(room_id) = validate_path_id(&room_id) else {
        return error_response(StatusCode::BAD_REQUEST);
    };
    let Some(song_id) = validate_path_id(&song_id) else {
        return error_response(StatusCode::BAD_REQUEST);
    };

    let upstream_method = match method {
        Method::GET => reqwest::Method::GET,
        Method::HEAD => reqwest::Method::HEAD,
        _ => return error_response(StatusCode::METHOD_NOT_ALLOWED),
    };

    let candidates = match state
        .hub
        .stream_candidates(room_id, &caller.id(), song_id)
        .await
    {
        Ok(c) => c,
        Err(JamError::RoomNotFound) => return error_response(StatusCode::NOT_FOUND),
        Err(JamError::NotMember | JamError::Forbidden(_)) => {
            return error_response(StatusCode::FORBIDDEN);
        }
        Err(_) => return error_response(StatusCode::BAD_REQUEST),
    };

    let mut chosen_resp: Option<reqwest::Response> = None;
    let mut last_error_status = StatusCode::NOT_FOUND;

    for (idx, candidate_id) in candidates.iter().enumerate() {
        let has_more = idx + 1 < candidates.len();
        let navidrome = match state.navidrome.navidrome_of(candidate_id).await {
            Ok(client) => client,
            Err(_) => {
                if !has_more && chosen_resp.is_none() {
                    last_error_status = StatusCode::BAD_GATEWAY;
                }
                continue;
            }
        };

        let Ok(stream_url) =
            navidrome.stream_url(song_id, query.max_bitrate, query.format.as_deref())
        else {
            last_error_status = StatusCode::BAD_REQUEST;
            continue;
        };

        let proxy_header = navidrome.proxy_auth_header();
        let mut upstream_req = JAM_STREAM_CLIENT
            .request(upstream_method.clone(), stream_url)
            .header(ACCEPT_ENCODING, "identity");

        for header_name in FORWARDED_REQUEST_HEADERS {
            if proxy_header
                .is_some_and(|(h, _)| header_name.as_str().eq_ignore_ascii_case(h))
            {
                continue;
            }
            if let Some(value) = req_headers.get(header_name) {
                upstream_req = upstream_req.header(header_name.clone(), value.clone());
            }
        }
        if let Some((header_name, username)) = proxy_header {
            upstream_req = upstream_req.header(header_name, username);
        }

        let upstream_resp = match upstream_req.send().await {
            Ok(resp) => resp,
            Err(err) => {
                let sanitized = err.without_url();
                last_error_status = if sanitized.is_timeout() {
                    StatusCode::GATEWAY_TIMEOUT
                } else {
                    StatusCode::BAD_GATEWAY
                };
                warn!(
                    room_id,
                    song_id,
                    candidate = candidate_id.as_str(),
                    "Jam stream upstream request failed: {sanitized}"
                );
                continue;
            }
        };

        let status = upstream_resp.status();
        let subsonic_err =
            status.is_success() && is_subsonic_error_content_type(upstream_resp.headers());

        if has_more
            && (status == reqwest::StatusCode::NOT_FOUND
                || status == reqwest::StatusCode::FORBIDDEN
                || subsonic_err)
        {
            continue;
        }

        if subsonic_err {
            last_error_status = StatusCode::NOT_FOUND;
            continue;
        }

        chosen_resp = Some(upstream_resp);
        break;
    }

    let Some(upstream_resp) = chosen_resp else {
        return error_response(last_error_status);
    };

    let status = upstream_resp.status();
    let mut builder = Response::builder().status(status);
    if let Some(headers) = builder.headers_mut() {
        for header_name in FORWARDED_RESPONSE_HEADERS {
            if let Some(value) = upstream_resp.headers().get(header_name) {
                headers.insert(header_name.clone(), value.clone());
            }
        }
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
        headers.insert(VARY, VARY_AUTH);
        headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        headers.insert(CONTENT_SECURITY_POLICY, STREAM_CSP);
        headers.insert(X_ACCEL_BUFFERING, HeaderValue::from_static("no"));
    }

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from_stream(
            upstream_resp
                .bytes_stream()
                .map_err(|err| std::io::Error::other(err.without_url())),
        )
    };

    builder
        .body(body)
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use axum::{
        body::to_bytes,
        extract::Query as AxumQuery,
        http::Request,
        routing::get as axum_get,
    };
    use shared::jam::JamQueueItemInput;
    use soulbeet::{NavidromeClient, NavidromeClientBuilder};
    use tower::ServiceExt;

    use crate::{auth::UserId, services::NavidromeLookupError};

    struct MockNavidromeMap {
        clients: HashMap<String, Arc<NavidromeClient>>,
    }

    #[async_trait]
    impl NavidromeOf for MockNavidromeMap {
        async fn navidrome_of(
            &self,
            user: &UserId,
        ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
            self.clients
                .get(user.as_str())
                .cloned()
                .ok_or(NavidromeLookupError::NotLinked)
        }
    }

    async fn start_mock_navidrome() -> (String, Arc<Mutex<Vec<(String, Option<String>)>>>) {
        let log = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let log_clone = log.clone();
        let audio: &'static [u8] = b"fLaC0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

        let app = Router::new().route(
            "/rest/stream",
            axum_get(
                move |headers: HeaderMap,
                      AxumQuery(params): AxumQuery<Vec<(String, String)>>| {
                    let log = log_clone.clone();
                    async move {
                        let user = params
                            .iter()
                            .find(|(k, _)| k == "u")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_default();
                        let song_id = params
                            .iter()
                            .find(|(k, _)| k == "id")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_default();
                        let range = headers
                            .get(RANGE)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        log.lock().unwrap().push((format!("{user}:{song_id}"), range.clone()));

                        // Simulate cross-library isolation: `eva-song` is only visible to `eva`.
                        if song_id == "eva-song" && user != "eva" {
                            return (
                                StatusCode::NOT_FOUND,
                                [(CONTENT_TYPE, "application/json")],
                                Body::from(r#"{"subsonic-response":{"status":"failed"}}"#),
                            )
                                .into_response();
                        }

                        if range.as_deref() == Some("bytes=0-3") {
                            return (
                                StatusCode::PARTIAL_CONTENT,
                                [
                                    (CONTENT_TYPE, "audio/flac"),
                                    (ACCEPT_RANGES, "bytes"),
                                    (CONTENT_LENGTH, "4"),
                                    (CONTENT_RANGE, "bytes 0-3/40"),
                                ],
                                Body::from(&audio[..4]),
                            )
                                .into_response();
                        }

                        (
                            StatusCode::OK,
                            [
                                (CONTENT_TYPE, "audio/flac"),
                                (ACCEPT_RANGES, "bytes"),
                                (CONTENT_LENGTH, "40"),
                            ],
                            Body::from(audio),
                        )
                            .into_response()
                    }
                },
            ),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), log)
    }

    #[tokio::test]
    async fn stream_proxy_enforces_auth_membership_range_and_owner_credentials() {
        let (base_url, upstream_log) = start_mock_navidrome().await;
        let db = crate::db::test_db::migrated().await;
        let todd = crate::models::user::User::create_in(&db, "todd", "pw")
            .await
            .unwrap();
        let eva = crate::models::user::User::create_in(&db, "eva", "pw")
            .await
            .unwrap();
        let outsider = crate::models::user::User::create_in(&db, "outsider", "pw")
            .await
            .unwrap();

        let key = Arc::new(crate::secret_key::SecretKey::new("k".repeat(32)));
        let todd_token = crate::auth::create_token(&key, &todd.id, todd.credentials_version).unwrap();
        let outsider_token =
            crate::auth::create_token(&key, &outsider.id, outsider.credentials_version).unwrap();

        // Leak a static hub for test isolation without touching global JAM_HUB.
        let hub: &'static JamHub = Box::leak(Box::new(JamHub::new()));
        let room = hub
            .create_room(&UserId::new(&todd.id), "todd", true, true)
            .await;
        hub.join_room(&room.code, &UserId::new(&eva.id), "eva")
            .await
            .unwrap();
        let (eva_conn, _, _) = hub
            .attach_ws(&room.room_id, &UserId::new(&eva.id))
            .await
            .unwrap();
        hub.handle_message(
            &room.room_id,
            &UserId::new(&eva.id),
            eva_conn,
            JamClientMessage::QueueAdd {
                item: JamQueueItemInput {
                    song_id: "eva-song".into(),
                    title: "Eva Exclusive".into(),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    duration_secs: Some(120),
                    cover_art_url: None,
                },
            },
        )
        .await
        .unwrap();

        let mut clients = HashMap::new();
        clients.insert(
            todd.id.clone(),
            Arc::new(
                NavidromeClientBuilder::new()
                    .base_url(&base_url)
                    .username("todd")
                    .password("pw")
                    .build()
                    .unwrap(),
            ),
        );
        clients.insert(
            eva.id.clone(),
            Arc::new(
                NavidromeClientBuilder::new()
                    .base_url(&base_url)
                    .username("eva")
                    .password("pw")
                    .build()
                    .unwrap(),
            ),
        );

        let app = stream_router_with_state(JamStreamState {
            hub,
            navidrome: Arc::new(MockNavidromeMap { clients }),
            sessions: SessionVerifier::Fixed { db, key },
        });

        let uri = format!("/api/jam/{}/stream/eva-song", room.room_id);

        // 1. Unauthenticated request -> 401.
        let r_unauth = app
            .clone()
            .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r_unauth.status(), StatusCode::UNAUTHORIZED);

        // 2. Non-member -> 403.
        let r_outsider = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header("authorization", format!("Bearer {outsider_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_outsider.status(), StatusCode::FORBIDDEN);

        // 3. Host (todd) streams eva's track with Range header -> uses eva's Navidrome creds & preserves 206 + headers.
        let r_range = app
            .clone()
            .oneshot(
                Request::get(&uri)
                    .header("authorization", format!("Bearer {todd_token}"))
                    .header(RANGE, "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_range.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r_range.headers()[CONTENT_TYPE], "audio/flac");
        assert_eq!(r_range.headers()[ACCEPT_RANGES], "bytes");
        assert_eq!(r_range.headers()[CONTENT_LENGTH], "4");
        assert_eq!(r_range.headers()[CONTENT_RANGE], "bytes 0-3/40");
        let body = to_bytes(r_range.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"fLaC");

        let log = upstream_log.lock().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].0, "eva:eva-song");
        assert_eq!(log[0].1.as_deref(), Some("bytes=0-3"));
    }
}
