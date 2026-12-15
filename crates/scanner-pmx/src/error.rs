use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, ScannerPmxError>;

#[derive(Debug, Error)]
pub enum ScannerPmxError {
    #[error("I/O error at {path}: {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid PMX file: {0}")]
    InvalidPmx(String),

    #[error("Unexpected EOF while parsing PMX at offset {offset} (needed {needed} bytes, remaining {remaining})")]
    UnexpectedEof {
        offset: usize,
        needed: usize,
        remaining: usize,
    },

    #[error("Unsupported PMX feature: {0}")]
    UnsupportedPmx(String),

    #[error("Unsupported format (cannot safely write/assemble without data loss): {0}")]
    UnsupportedFormat(String),

    #[error("Invalid WAV audio file: {0}")]
    InvalidWav(String),

    #[error("PMX assembly error: {0}")]
    Assembly(String),

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("Launch error: {0}")]
    Launch(String),

    #[error("Packaging error: {0}")]
    Package(String),

    #[error("Path not found: {0}")]
    NotFound(PathBuf),
}

impl ScannerPmxError {
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::IoPath {
            path: path.into(),
            source,
        }
    }
}
