//! Error type shared by all backend modules.

use api_types::CommandError;
use thiserror::Error;

/// Errors produced while managing applications.
#[derive(Debug, Error)]
pub enum Error {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid desktop entry: {0}")]
    Desktop(String),
    #[error("invalid bundle: {0}")]
    InvalidBundle(String),
    #[error("unsupported archive format")]
    UnsupportedFormat,
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("download failed: {0}")]
    Download(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("toml error: {0}")]
    Toml(String),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("directory walk error: {0}")]
    Walkdir(#[from] walkdir::Error),
    #[error("xdg directory error: {0}")]
    Xdg(#[from] xdg::BaseDirectoriesError),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io",
            Self::Desktop(_) => "desktop",
            Self::InvalidBundle(_) => "invalidBundle",
            Self::UnsupportedFormat => "unsupportedFormat",
            Self::ChecksumMismatch { .. } => "checksumMismatch",
            Self::Download(_) => "download",
            Self::NotFound(_) => "notFound",
            Self::Json(_) | Self::Toml(_) => "config",
            Self::Zip(_) => "archive",
            Self::Walkdir(_) => "io",
            Self::Xdg(_) => "xdg",
            Self::Other(_) => "other",
        }
    }

    /// Helper for ad-hoc errors with a formatted message.
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }
}

impl From<Error> for CommandError {
    fn from(error: Error) -> Self {
        Self {
            code: error.code().into(),
            message: error.to_string().into(),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Download(error.to_string())
    }
}

impl From<toml::de::Error> for Error {
    fn from(error: toml::de::Error) -> Self {
        Self::Toml(error.to_string())
    }
}

impl From<toml::ser::Error> for Error {
    fn from(error: toml::ser::Error) -> Self {
        Self::Toml(error.to_string())
    }
}
