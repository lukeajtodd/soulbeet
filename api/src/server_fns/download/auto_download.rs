use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use shared::download::DownloadQuery;
use shared::failure::Failure;
use shared::metadata::Album;
#[cfg(feature = "server")]
use shared::metadata::Track;

#[cfg(feature = "server")]
use crate::core::folders;
#[cfg(feature = "server")]
use crate::AuthSession;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoDownloadRequest {
    pub query: DownloadQuery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadCatalogAlbumRequest {
    pub album: Album,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetryDownloadRequest {
    /// Original failed item key so stale terminal state can be cleaned up on retry.
    #[serde(default)]
    pub failed_item: String,
    /// Track title to search for.
    pub title: String,
    /// Artist name to search for (optional).
    #[serde(default)]
    pub artist: String,
    /// Album title to narrow matching (optional).
    #[serde(default)]
    pub album: Option<String>,
    /// Specific backend id to target (e.g. "mornye", "ytdlp", "slskd"), or None for Auto.
    #[serde(default)]
    pub backend: Option<String>,
    /// When `backend` is None (Auto), optionally exclude the backend that just failed.
    #[serde(default)]
    pub exclude_backend: Option<String>,
    /// Opt-in to allow lossy fallback (e.g. YouTube Music) for this retry.
    #[serde(default)]
    pub allow_lossy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AutoDownloadResult {
    /// Pipeline spawned, all further results delivered via WebSocket AutoDownloadEvent
    Accepted { batch_id: String },
    /// Error before pipeline could start (no backends, bad input, etc.)
    Error(Failure),
}

#[post("/api/auto-download", auth: AuthSession)]
pub async fn auto_download(req: AutoDownloadRequest) -> Result<AutoDownloadResult, ServerFnError> {
    let folder = match folders::for_user(&auth.0.user_id).await {
        Ok(f) => f,
        Err(failure) => return Ok(AutoDownloadResult::Error(failure)),
    };
    Ok(
        match crate::core::acquire::auto_download(&auth.0, folder, req.query).await {
            Ok(batch_id) => AutoDownloadResult::Accepted { batch_id },
            Err(failure) => AutoDownloadResult::Error(failure),
        },
    )
}

#[post("/api/downloads/retry", auth: AuthSession)]
pub async fn retry_failed_download(
    req: RetryDownloadRequest,
) -> Result<AutoDownloadResult, ServerFnError> {
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Ok(AutoDownloadResult::Error(Failure::new(
            shared::failure::FailureCode::InvalidInput,
            shared::failure::Stage::Input,
            shared::failure::RetryAdvice::NotRetryable,
            "Enter a track title to retry the download.",
        )));
    }
    let folder = match folders::for_user(&auth.0.user_id).await {
        Ok(f) => f,
        Err(failure) => return Ok(AutoDownloadResult::Error(failure)),
    };
    let artist = req.artist.trim().to_string();
    let album_title = req
        .album
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let track = Track {
        id: format!("retry:{}", uuid::Uuid::new_v4()),
        title,
        artist,
        album_id: None,
        album_title,
        release_date: None,
        duration: None,
        mbid: None,
        release_mbid: None,
    };
    let mut query = DownloadQuery::new(vec![track]);
    let only_backend = req
        .backend
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    if let Some(ref b) = only_backend {
        query = query.backend(b.clone());
    }
    let exclude_backend = req
        .exclude_backend
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    match crate::core::acquire::auto_download_with_options(
        &auth.0,
        folder,
        query,
        only_backend,
        exclude_backend,
        req.allow_lossy,
    )
    .await
    {
        Ok(batch_id) => {
            if !req.failed_item.trim().is_empty() {
                let user_id = auth.0.id();
                let items = vec![req.failed_item.clone()];
                crate::import_queue::forget_terminal_retries(&user_id, &items);
                crate::mornye::clear_finished_items_for_user(user_id.as_str(), &items);
            }
            Ok(AutoDownloadResult::Accepted { batch_id })
        }
        Err(failure) => Ok(AutoDownloadResult::Error(failure)),
    }
}

#[post("/api/download/album", auth: AuthSession)]
pub async fn download_catalog_album(
    req: DownloadCatalogAlbumRequest,
) -> Result<AutoDownloadResult, ServerFnError> {
    let folder = match folders::for_user(&auth.0.user_id).await {
        Ok(f) => f,
        Err(failure) => return Ok(AutoDownloadResult::Error(failure)),
    };
    let query = DownloadQuery::new(vec![]).album(req.album);
    Ok(
        match crate::core::acquire::auto_download(&auth.0, folder, query).await {
            Ok(batch_id) => AutoDownloadResult::Accepted { batch_id },
            Err(failure) => AutoDownloadResult::Error(failure),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_catalog_album_request_deserializes() {
        let req: DownloadCatalogAlbumRequest = serde_json::from_value(serde_json::json!({
            "album": {
                "id": "deezer:album:1408080",
                "title": "Discovery",
                "artist": "Daft Punk",
                "release_date": "2001-03-12"
            }
        }))
        .unwrap();
        assert_eq!(req.album.id, "deezer:album:1408080");
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn album_download_folder_resolves_user_single_folder() {
        use shared::failure::{FailureCode, Stage};

        let db = crate::db::test_db::migrated().await;

        // No folder configured -> FolderRequired error
        let err = folders::for_user_in(&db, "alice").await.unwrap_err();
        assert_eq!(
            (err.code, err.stage),
            (FailureCode::FolderRequired, Stage::Input)
        );

        let alice_f1 = crate::core::folder_of(&db, "alice").await;
        let resolved = folders::for_user_in(&db, "alice").await.unwrap();
        assert_eq!(resolved.id, alice_f1);
    }
}
