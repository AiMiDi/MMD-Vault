pub mod classifier;
pub mod error;
pub mod fastcdc;
pub mod pipeline;
pub mod vmd_chunker;
pub mod zstd_frames;

pub use classifier::{
    classify_file, has_vmd_magic, has_zstd_magic, ChunkCodec, ChunkStrategy, ChunkingConfig,
    DEFAULT_G3_VMD_MIN_SIZE, DEFAULT_MAX_CHUNK_SIZE, DEFAULT_MIN_CHUNK_SIZE,
    DEFAULT_SMALL_FILE_THRESHOLD, DEFAULT_TARGET_CHUNK_SIZE, DEFAULT_ZSTD_LEVEL,
};
pub use error::{ChunkError, Result};
pub use fastcdc::FastCdcChunker;
pub use pipeline::{
    chunk_bytes, chunk_file, decode_chunk, decode_chunk_payload, encode_raw_chunk,
    reconstruct_bytes, reconstruct_range, stream_chunk_file, stream_reconstruct,
    verify_layout_invariants, ChunkRef, ChunkedFileResult, EncodedChunk, StreamedChunkSummary,
};
pub use vmd_chunker::{split_vmd_sections, VmdByteRange, VmdSectionKind};
pub use zstd_frames::{
    scan_zstd_frames_reader, split_zstd_frames, ZstdFileSegment, ZstdSegment, ZstdSegmentKind,
};
