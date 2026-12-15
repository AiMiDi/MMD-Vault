use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, ChunkError>;

#[derive(Debug, Error)]
pub enum ChunkError {
    #[error("I/O error at {path}: {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid Zstd frame stream at offset {offset}: {reason}")]
    InvalidZstdFrame { offset: usize, reason: String },

    #[error("Invalid VMD binary layout at offset {offset}: {reason}")]
    InvalidVmdLayout { offset: usize, reason: String },

    #[error("Invalid chunk layout: {0}")]
    InvalidLayout(String),

    #[error("Reconstruction integrity mismatch: expected {expected}, actual {actual}")]
    IntegrityMismatch { expected: String, actual: String },

    #[error("Chunk compression/decompression error: {0}")]
    Codec(String),
}

impl ChunkError {
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::IoPath {
            path: path.into(),
            source,
        }
    }
}
