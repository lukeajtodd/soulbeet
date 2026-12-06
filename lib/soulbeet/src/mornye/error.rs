use crate::backend_error::{BackendFault, PeerAsk};
use shared::failure::{
    Failure, FailureCode, RetryAdvice, Service, Stage, UserAction, UserActionCode,
};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(thiserror::Error, Debug, Clone)]
pub enum MornyeError {
    #[error("{0}")]
    NotConfigured(&'static str),

    #[error("Invalid Mornye URL: {0}")]
    InvalidUrl(String),

    #[error("Mornye HTTP error{}: {message}", status.map(|s| format!(" ({s})")).unwrap_or_default())]
    Http { status: Option<u16>, message: String },

    #[error("Mornye rate-limited: {message}")]
    RateLimited {
        retry_after: Option<u64>,
        message: String,
    },

    #[error("Unreadable response from Mornye: {0}")]
    Unreadable(String),

    #[error("Search {search_id} is not known to the Mornye backend")]
    UnknownSearch { search_id: String },

    #[error("Mornye was turned off")]
    TurnedOff,

    #[error("Cannot keep staged Mornye files under {}: {error}", path.display())]
    Storage {
        path: PathBuf,
        error: Arc<io::Error>,
    },

    #[error("{0}")]
    TransferFailed(String),
}

pub(crate) fn is_disk_full(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOSPC) | Some(libc::EDQUOT))
}

impl MornyeError {
    pub fn failure(&self, stage: Stage, message: impl Into<String>) -> Failure {
        use FailureCode::*;
        use RetryAdvice::*;

        let (code, retry) = match self {
            MornyeError::NotConfigured(_) | MornyeError::InvalidUrl(_) | MornyeError::TurnedOff => {
                (BackendNotConfigured, NeedsUser)
            }
            MornyeError::RateLimited { .. } if stage == Stage::SourceSearch => {
                (SearchRateLimited, SameSourceLater)
            }
            MornyeError::RateLimited { .. } => (RateLimited, OtherSource),
            MornyeError::Http {
                status: Some(401 | 403),
                ..
            } => (BackendNotConfigured, NeedsUser),
            MornyeError::Http { .. } => (BackendUnreachable, OtherSource),
            MornyeError::Unreadable(_) => (BackendResponseUnreadable, OtherSource),
            MornyeError::UnknownSearch { .. } => (SearchLost, SameSourceLater),
            MornyeError::Storage { error, .. } if is_disk_full(error) => {
                (DownloadDiskFull, NeedsUser)
            }
            MornyeError::Storage { .. } => (BackendNotConfigured, NeedsUser),
            MornyeError::TransferFailed(_) => (TransferAborted, OtherSource),
        };

        let message = message.into();
        let mut failure = Failure::new(code, stage, retry, message.clone());

        failure = match self {
            MornyeError::Http { status, .. } => {
                failure.with_cause(Service::Mornye, status.map(i32::from), self.to_string())
            }
            MornyeError::RateLimited { retry_after, .. } => {
                if let Some(secs) = retry_after.and_then(|s| u32::try_from(s).ok()) {
                    failure = failure.with_retry_after(secs);
                }
                failure.with_cause(Service::Mornye, Some(429), self.to_string())
            }
            MornyeError::Unreadable(raw) => {
                failure.with_cause(Service::Mornye, None, raw.clone())
            }
            MornyeError::TransferFailed(raw) => {
                failure.with_cause(Service::Mornye, None, raw.clone())
            }
            MornyeError::Storage { error, .. } => {
                failure.with_cause(Service::Filesystem, None, error.to_string())
            }
            other => failure.with_cause(Service::Soulful, None, other.to_string()),
        };

        match self {
            MornyeError::TurnedOff | MornyeError::NotConfigured(_) => {
                failure.with_user_action(UserAction::new(
                    UserActionCode::ConfigureBackend,
                    "Configure MORNYE_URL and turn on Mornye",
                    "Settings > Config > Connections",
                ))
            }
            MornyeError::Http {
                status: Some(401 | 403),
                ..
            } => failure.with_user_action(UserAction::new(
                UserActionCode::ConfigureBackend,
                "Check MORNYE_WEB_TOKEN matches the Mornye sidecar",
                "Environment configuration",
            )),
            MornyeError::Storage { error, .. } if is_disk_full(error) => {
                failure.with_user_action(UserAction::new(
                    UserActionCode::FreeDiskSpace,
                    format!("Free disk space: {message}"),
                    "The disk that holds DOWNLOAD_PATH",
                ))
            }
            MornyeError::Storage { path, .. } => {
                failure.with_user_action(UserAction::fix_download_path(path))
            }
            _ => failure,
        }
    }
}

impl BackendFault for MornyeError {
    fn failure(&self, stage: Stage, message: String) -> Failure {
        MornyeError::failure(self, stage, message)
    }

    fn ask_failure(&self, ask: PeerAsk, stage: Stage) -> Failure {
        let msg = match ask {
            PeerAsk::QueuePosition => "Mornye could not report the download queue position",
            PeerAsk::Presence => "Mornye could not report source availability",
        };
        MornyeError::failure(self, stage, msg)
    }

    fn answer_unreadable(&self) -> bool {
        matches!(self, MornyeError::Unreadable(_))
    }
}
