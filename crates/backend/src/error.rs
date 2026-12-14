//! Error type shared by all backend modules.

use core::result;
use std::io;

use api_types::CommandError;
use thiserror::Error;

pub type Result<T> = result::Result<T, Error>;

/// Errors produced while managing applications.
#[derive(Debug, Error)]
pub enum Error {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid desktop entry: {0}")]
    Desktop(Box<str>),
    #[error("invalid bundle: {0}")]
    InvalidBundle(Box<str>),
    #[error("unsupported archive format")]
    UnsupportedFormat,
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        expected: Box<str>,
        actual: Box<str>,
    },
    #[error("download failed: {0}")]
    Download(#[from] DownloadError),
    #[error("not found: {0}")]
    NotFound(Box<str>),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("toml error: {0}")]
    Toml(#[from] TomlError),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("directory walk error: {0}")]
    Walkdir(#[from] walkdir::Error),
    #[error("xdg directory error: {0}")]
    Xdg(#[from] xdg::BaseDirectoriesError),
    #[error("background task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("{0}")]
    Other(Box<str>),
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error(transparent)]
    Request(#[from] reqwest::Error),
    #[error(transparent)]
    Persist(#[from] tempfile::PersistError),
    #[error("{0}")]
    Other(Box<str>),
}

#[derive(Debug, thiserror::Error)]
pub enum TomlError {
    #[error(transparent)]
    TomlDe(#[from] toml::de::Error),
    #[error(transparent)]
    TomlSer(#[from] toml::ser::Error),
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
            Self::Task(_) | Self::Other(_) => "other",
        }
    }

    /// Helper for ad-hoc errors with a formatted message.
    pub fn msg(message: impl Into<Box<str>>) -> Self {
        Self::Other(message.into())
    }

    #[inline]
    pub fn download(message: impl Into<Box<str>>) -> Self {
        Self::Download(DownloadError::msg(message))
    }
}

impl DownloadError {
    /// Helper for ad-hoc errors with a formatted message.
    pub fn msg(message: impl Into<Box<str>>) -> Self {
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
        Self::Download(error.into())
    }
}

impl From<toml::de::Error> for Error {
    fn from(error: toml::de::Error) -> Self {
        Self::Toml(error.into())
    }
}

impl From<toml::ser::Error> for Error {
    fn from(error: toml::ser::Error) -> Self {
        Self::Toml(error.into())
    }
}
