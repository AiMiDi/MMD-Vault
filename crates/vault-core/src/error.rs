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

    #[error("HEAD_MOVED: expected head {expected_head_id:?}, actual head {actual_head_id:?}")]
    HeadMoved {
        expected_head_id: Option<String>,
        actual_head_id: Option<String>,
    },

    #[error("PROTECTED_REF: {0}")]
    ProtectedRef(String),

    #[error("MERGE_CONFLICT: {count} unresolved conflict(s)")]
    MergeConflict {
        count: usize,
        details: Vec<String>,
    },

    #[error("PATH_COLLISION: {}", collisions.join(", "))]
    PathCollision { collisions: Vec<String> },

    #[error("MISSING_DEPENDENCY: {}", missing.join(", "))]
    MissingDependency { missing: Vec<String> },

    #[error("CORRUPT_CHUNK: {hash} ({reason})")]
    CorruptChunk { hash: String, reason: String },

    #[error("UNSUPPORTED_FORMAT: {0}")]
    UnsupportedFormat(String),

    #[error("WORKSPACE_READ_ONLY: {0}")]
    WorkspaceReadOnly(String),

    #[error("WORKSPACE_OVERLAP: {0}")]
    WorkspaceOverlap(String),

    #[error("RELEASE_BLOCKED: {}", reasons.join("; "))]
    ReleaseBlocked { reasons: Vec<String> },

    #[error("PROTECTED_VERSION: {}", details.join("; "))]
    ProtectedVersion { details: Vec<String> },
}
