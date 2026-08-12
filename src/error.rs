use localsend::http::client::ClientError;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    Input(String),
    #[error("{0}")]
    Target(String),
    #[error("{0}")]
    Ambiguous(String),
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Authentication(String),
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Integrity(String),
    #[error("transfer cancelled")]
    Cancelled,
    #[error("{0}")]
    Partial(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl AppError {
    pub fn input(message: impl Into<String>) -> Self {
        Self::Input(message.into())
    }

    pub fn target(message: impl Into<String>) -> Self {
        Self::Target(message.into())
    }

    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Input(_) => 2,
            Self::Target(_) | Self::Ambiguous(_) => 3,
            Self::Rejected(_) => 4,
            Self::Authentication(_) => 5,
            Self::Network(_) => 6,
            Self::Integrity(_) => 7,
            Self::Cancelled | Self::Partial(_) => 8,
            Self::Internal(_) => 1,
        }
    }

    pub fn from_client(error: ClientError) -> Self {
        match error {
            ClientError::StatusCode(error) => {
                let detail = error
                    .message
                    .map(|message| format!(": {message}"))
                    .unwrap_or_default();
                match error.status {
                    401 => Self::Authentication(format!("PIN required or invalid{detail}")),
                    403 => Self::Rejected(format!("transfer declined{detail}")),
                    409 => Self::Rejected(format!("receiver is busy{detail}")),
                    429 => Self::Rejected(format!("receiver rate limit reached{detail}")),
                    422 => Self::Integrity(format!("receiver rejected file integrity{detail}")),
                    status => Self::Network(format!("peer returned HTTP {status}{detail}")),
                }
            }
            ClientError::Cancelled => Self::Cancelled,
            other => Self::Network(other.to_string()),
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self::Internal(error.into())
    }
}
