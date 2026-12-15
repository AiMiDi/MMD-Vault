use std::path::PathBuf;
use thiserror::Error;

pub type VaultResult<T> = Result<T, VaultError>;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Blob missing from CAS: {hash} (expected at {path})")]
    BlobMissing { hash: String, path: PathBuf },

    #[error("Blob integrity mismatch for {hash}: actual hash {actual}")]
    IntegrityMismatch { hash: String, actual: String },

    #[error("Path security violation: {0}")]
    PathViolation(String),

    #[error("Conflict: {0}")]
    Conflict(String),
}
