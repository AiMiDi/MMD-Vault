use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{CompressionKind, FileLayoutRecord, LayoutKind};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;

const IO_BUF_SIZE: usize = 64 * 1024;
const VERIFY_IO_BUF_SIZE: usize = 128 * 1024;
/// Upper bound for reusing a single bulk-decompression scratch buffer per worker thread
/// so peak RAM stays strictly bounded even inside 512 MiB ARM64 NAS containers.
const MAX_BULK_CHUNK_BYTES: u64 = 16 * 1024 * 1024;

/// Reusable per-worker verification buffers + Zstd decompression context.
/// Eliminates per-chunk `ZSTD_DCtx` creation and repeated heap allocations on ARM64 NAS.
pub struct VerifyScratch {
    io_buf: Vec<u8>,
    compressed_buf: Vec<u8>,
    chunk_buf: Vec<u8>,
    zstd_decompressor: Option<zstd::bulk::Decompressor<'static>>,
}

impl Default for VerifyScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl VerifyScratch {
    pub fn new() -> Self {
        Self {
            io_buf: vec![0u8; VERIFY_IO_BUF_SIZE],
            compressed_buf: Vec::new(),
            chunk_buf: Vec::new(),
            zstd_decompressor: zstd::bulk::Decompressor::new().ok(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedChunkSlice {
    pub ordinal: u32,
    pub offset: u64,
    pub raw_size: u64,
    pub chunk_hash: String,
    pub path: PathBuf,
    pub codec: CompressionKind,
}

#[derive(Debug, Clone)]
enum ArchivedBackend {
    WholeBlob {
        blob_path: PathBuf,
        compression: CompressionKind,
    },
    Chunked {
        chunks: Vec<ResolvedChunkSlice>,
    },
}

#[derive(Debug, Clone)]
pub struct ArchivedFileHandle {
    pub file_hash: String,
    pub raw_size: u64,
    pub layout_kind: LayoutKind,
    backend: ArchivedBackend,
}

impl ArchivedFileHandle {
    /// Constructs a lock-free handle for an already-located whole blob on disk (no DB needed).
    pub fn from_whole_blob(
        file_hash: String,
        raw_size: u64,
        blob_path: PathBuf,
        compression: CompressionKind,
    ) -> Self {
        Self {
            file_hash: file_hash.trim().to_ascii_lowercase(),
            raw_size,
            layout_kind: LayoutKind::WholeBlob,
            backend: ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            },
        }
    }

    /// Constructs a lock-free handle for an already-located sequence of chunks on disk (no DB needed).
    pub fn from_resolved_chunks(
        file_hash: String,
        raw_size: u64,
        chunks: Vec<ResolvedChunkSlice>,
    ) -> Self {
        Self {
            file_hash: file_hash.trim().to_ascii_lowercase(),
            raw_size,
            layout_kind: LayoutKind::Chunked,
            backend: ArchivedBackend::Chunked { chunks },
        }
    }

    /// Reads the entire archived file into memory from CAS (completely independent of workspace disk).
    pub fn read_all(&self) -> VaultResult<Vec<u8>> {
        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                let file = File::open(blob_path)?;
                let mut out = Vec::with_capacity(self.raw_size.min(64 * 1024 * 1024) as usize);
                match compression {
                    CompressionKind::Zstd => {
                        let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                            IO_BUF_SIZE,
                            file,
                        ))?;
                        dec.read_to_end(&mut out)?;
                    }
                    CompressionKind::None => {
                        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                        reader.read_to_end(&mut out)?;
                    }
                }
                Ok(out)
            }
            ArchivedBackend::Chunked { chunks } => {
                let mut out = Vec::with_capacity(self.raw_size.min(64 * 1024 * 1024) as usize);
                for chunk in chunks {
                    let bytes = read_and_verify_chunk_slice(chunk)?;
                    out.extend_from_slice(&bytes);
                }
                Ok(out)
            }
        }
    }

    /// Reads an exact inclusive byte range `[start, end_inclusive]` from the archived file.
    /// For `Chunked` files, reads ONLY the chunks overlapping `[start, end_inclusive]`!
    pub fn read_range(&self, start: u64, end_inclusive: u64) -> VaultResult<Vec<u8>> {
        if self.raw_size == 0 {
            return Ok(Vec::new());
        }
        if start > end_inclusive || end_inclusive >= self.raw_size {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid byte range {start}-{end_inclusive} for size {}",
                self.raw_size
            )));
        }
        let wanted = (end_inclusive - start + 1) as usize;

        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => match compression {
                CompressionKind::None => {
                    use std::io::{Seek, SeekFrom};
                    let mut file = File::open(blob_path)?;
                    file.seek(SeekFrom::Start(start))?;
                    let mut buf = vec![0u8; wanted];
                    file.read_exact(&mut buf)?;
                    Ok(buf)
                }
                CompressionKind::Zstd => {
                    let file = File::open(blob_path)?;
                    let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                        IO_BUF_SIZE,
                        file,
                    ))?;
                    skip_exact_bytes(&mut dec, start)?;
                    let mut buf = vec![0u8; wanted];
                    dec.read_exact(&mut buf)?;
                    Ok(buf)
                }
            },
            ArchivedBackend::Chunked { chunks } => {
                let mut out = Vec::with_capacity(wanted);
                let req_end_excl = end_inclusive + 1;
                for chunk in chunks {
                    let chunk_start = chunk.offset;
                    let chunk_end_excl = chunk.offset + chunk.raw_size;
                    if chunk_end_excl <= start {
                        continue;
                    }
                    if chunk_start >= req_end_excl {
                        break;
                    }
                    let bytes = read_and_verify_chunk_slice(chunk)?;
                    let slice_start = start.saturating_sub(chunk_start) as usize;
                    let slice_end = (req_end_excl.min(chunk_end_excl) - chunk_start) as usize;
                    out.extend_from_slice(&bytes[slice_start..slice_end]);
                }
                if out.len() != wanted {
                    return Err(VaultError::CorruptChunk {
                        hash: self.file_hash.clone(),
                        reason: format!(
                            "Chunked range {start}-{end_inclusive} yielded {} bytes, expected {wanted}",
                            out.len()
                        ),
                    });
                }
                Ok(out)
            }
        }
    }

    /// Streams the full archived file to `writer` while computing and verifying its BLAKE3 hash.
    /// Returns `(bytes_written, blake3_hex)`.
    pub fn stream_to_writer<W: Write>(&self, writer: &mut W) -> VaultResult<(u64, String)> {
        let mut hasher = blake3::Hasher::new();
        let mut total: u64 = 0;

        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                let file = File::open(blob_path)?;
                let mut buf = [0u8; IO_BUF_SIZE];
                match compression {
                    CompressionKind::Zstd => {
                        let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                            IO_BUF_SIZE,
                            file,
                        ))?;
                        loop {
                            let n = dec.read(&mut buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&buf[..n]);
                            writer.write_all(&buf[..n])?;
                            total += n as u64;
                        }
                    }
                    CompressionKind::None => {
                        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                        loop {
                            let n = reader.read(&mut buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&buf[..n]);
                            writer.write_all(&buf[..n])?;
                            total += n as u64;
                        }
                    }
                }
            }
            ArchivedBackend::Chunked { chunks } => {
                for chunk in chunks {
                    let bytes = read_and_verify_chunk_slice(chunk)?;
                    hasher.update(&bytes);
                    writer.write_all(&bytes)?;
                    total += bytes.len() as u64;
                }
            }
        }

        let actual = hasher.finalize().to_hex().to_string();
        if actual != self.file_hash {
            return Err(VaultError::IntegrityMismatch {
                hash: self.file_hash.clone(),
                actual,
            });
        }
        Ok((total, actual))
    }

    /// High-performance single-pass disk verification tailored for low-RAM ARM64 NAS hosts:
    /// - Reuses the caller's `VerifyScratch` (128 KiB I/O buffer + reusable `ZSTD_DCtx` + chunk buffer).
    /// - Computes the full reconstructed file BLAKE3 in a **single** pass (eliminates 2x hashing on
    ///   chunked files; only runs per-chunk BLAKE3 diagnostics when the file hash actually mismatches).
    /// - Returns `(verified_raw_bytes, actual_blake3_hex)` strictly computed from on-disk CAS bytes.
    pub fn verify_with_scratch(&self, scratch: &mut VerifyScratch) -> VaultResult<(u64, String)> {
        let mut hasher = blake3::Hasher::new();
        let mut total: u64 = 0;

        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                let file = File::open(blob_path).map_err(|err| {
                    if err.kind() == io::ErrorKind::NotFound {
                        VaultError::BlobMissing {
                            hash: self.file_hash.clone(),
                            path: blob_path.clone(),
                        }
                    } else {
                        VaultError::Io(err)
                    }
                })?;
                match compression {
                    CompressionKind::Zstd => {
                        let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                            VERIFY_IO_BUF_SIZE,
                            file,
                        ))?;
                        loop {
                            let n = dec.read(&mut scratch.io_buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&scratch.io_buf[..n]);
                            total += n as u64;
                        }
                    }
                    CompressionKind::None => {
                        let mut reader = BufReader::with_capacity(VERIFY_IO_BUF_SIZE, file);
                        loop {
                            let n = reader.read(&mut scratch.io_buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&scratch.io_buf[..n]);
                            total += n as u64;
                        }
                    }
                }
            }
            ArchivedBackend::Chunked { chunks } => {
                for chunk in chunks {
                    let written = stream_chunk_into_hasher(chunk, &mut hasher, scratch)?;
                    if written != chunk.raw_size {
                        return Err(VaultError::CorruptChunk {
                            hash: chunk.chunk_hash.clone(),
                            reason: format!(
                                "Decoded chunk size {written} != expected {}",
                                chunk.raw_size
                            ),
                        });
                    }
                    total += written;
                }
            }
        }

        let actual = hasher.finalize().to_hex().to_string();
        if total != self.raw_size {
            return Err(VaultError::CorruptChunk {
                hash: self.file_hash.clone(),
                reason: format!("Decoded file size {total} != expected {}", self.raw_size),
            });
        }
        if actual != self.file_hash {
            // Diagnostic fallback on mismatch: pinpoint the exact corrupted chunk if chunked.
            if let ArchivedBackend::Chunked { chunks } = &self.backend {
                for chunk in chunks {
                    if let Err(err) = read_and_verify_chunk_slice(chunk) {
                        return Err(err);
                    }
                }
            }
            return Err(VaultError::IntegrityMismatch {
                hash: self.file_hash.clone(),
                actual,
            });
        }
        Ok((total, actual))
    }

    /// Fast metadata-only liveness check on disk (verifies every blob/chunk file exists and raw
    /// uncompressed sizes match, without decompressing or recomputing BLAKE3).
    pub fn quick_check_on_disk(&self) -> VaultResult<u64> {
        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                let meta = fs::metadata(blob_path).map_err(|err| {
                    if err.kind() == io::ErrorKind::NotFound {
                        VaultError::BlobMissing {
                            hash: self.file_hash.clone(),
                            path: blob_path.clone(),
                        }
                    } else {
                        VaultError::Io(err)
                    }
                })?;
                if !meta.is_file() {
                    return Err(VaultError::BlobMissing {
                        hash: self.file_hash.clone(),
                        path: blob_path.clone(),
                    });
                }
                if *compression == CompressionKind::None && meta.len() != self.raw_size {
                    return Err(VaultError::CorruptChunk {
                        hash: self.file_hash.clone(),
                        reason: format!(
                            "Raw blob size {} != expected {}",
                            meta.len(),
                            self.raw_size
                        ),
                    });
                }
                if *compression == CompressionKind::Zstd && self.raw_size > 0 && meta.len() == 0 {
                    return Err(VaultError::CorruptChunk {
                        hash: self.file_hash.clone(),
                        reason: "Compressed blob file is empty (0 bytes)".to_string(),
                    });
                }
                Ok(self.raw_size)
            }
            ArchivedBackend::Chunked { chunks } => {
                let mut total = 0u64;
                for chunk in chunks {
                    let meta = fs::metadata(&chunk.path).map_err(|_| VaultError::BlobMissing {
                        hash: chunk.chunk_hash.clone(),
                        path: chunk.path.clone(),
                    })?;
                    if !meta.is_file() {
                        return Err(VaultError::BlobMissing {
                            hash: chunk.chunk_hash.clone(),
                            path: chunk.path.clone(),
                        });
                    }
                    if chunk.codec == CompressionKind::None && meta.len() != chunk.raw_size {
                        return Err(VaultError::CorruptChunk {
                            hash: chunk.chunk_hash.clone(),
                            reason: format!(
                                "Raw chunk size {} != expected {}",
                                meta.len(),
                                chunk.raw_size
                            ),
                        });
                    }
                    if chunk.codec == CompressionKind::Zstd && chunk.raw_size > 0 && meta.len() == 0
                    {
                        return Err(VaultError::CorruptChunk {
                            hash: chunk.chunk_hash.clone(),
                            reason: "Compressed chunk file is empty (0 bytes)".to_string(),
                        });
                    }
                    total += chunk.raw_size;
                }
                if total != self.raw_size {
                    return Err(VaultError::CorruptChunk {
                        hash: self.file_hash.clone(),
                        reason: format!("Chunk layout size {total} != expected {}", self.raw_size),
                    });
                }
                Ok(total)
            }
        }
    }

    /// Opens a bounded-memory `std::io::Read` stream over the archived file (supports both WholeBlob and Chunked).
    pub fn open_stream_reader(&self) -> VaultResult<ArchivedStreamReader> {
        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                let file = File::open(blob_path)?;
                let buf = BufReader::with_capacity(IO_BUF_SIZE, file);
                match compression {
                    CompressionKind::None => Ok(ArchivedStreamReader::RawFile(buf)),
                    CompressionKind::Zstd => {
                        let dec = zstd::stream::read::Decoder::with_buffer(buf)?;
                        Ok(ArchivedStreamReader::ZstdFile(Box::new(dec)))
                    }
                }
            }
            ArchivedBackend::Chunked { chunks } => Ok(ArchivedStreamReader::Chunked {
                chunks: chunks.clone(),
                next_index: 0,
                current_buf: Vec::new(),
                current_pos: 0,
            }),
        }
    }

    /// Opens a bounded-memory `std::io::Read + Send + 'static` stream over the exact inclusive
    /// byte range `[start, end_inclusive]` of the archived file (supports both WholeBlob and Chunked).
    /// Eliminates large `vec![0u8; wanted]` allocations on open-ended HTTP `Range: bytes=0-` requests.
    pub fn open_range_reader(
        &self,
        start: u64,
        end_inclusive: u64,
    ) -> VaultResult<ArchivedRangeReader> {
        if self.raw_size == 0 {
            return Ok(ArchivedRangeReader::Empty);
        }
        if start > end_inclusive || end_inclusive >= self.raw_size {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid byte range {start}-{end_inclusive} for size {}",
                self.raw_size
            )));
        }
        let wanted = end_inclusive - start + 1;
        let req_end_excl = end_inclusive + 1;

        match &self.backend {
            ArchivedBackend::WholeBlob {
                blob_path,
                compression,
            } => {
                use std::io::{Seek, SeekFrom};
                let mut file = File::open(blob_path)?;
                match compression {
                    CompressionKind::None => {
                        file.seek(SeekFrom::Start(start))?;
                        let reader = BufReader::with_capacity(IO_BUF_SIZE, file).take(wanted);
                        Ok(ArchivedRangeReader::RawFile(reader))
                    }
                    CompressionKind::Zstd => {
                        let buf = BufReader::with_capacity(IO_BUF_SIZE, file);
                        let mut dec = zstd::stream::read::Decoder::with_buffer(buf)?;
                        skip_exact_bytes(&mut dec, start)?;
                        Ok(ArchivedRangeReader::ZstdFile(Box::new(dec.take(wanted))))
                    }
                }
            }
            ArchivedBackend::Chunked { chunks } => {
                let overlapping: Vec<ResolvedChunkSlice> = chunks
                    .iter()
                    .filter(|c| c.offset + c.raw_size > start && c.offset < req_end_excl)
                    .cloned()
                    .collect();
                Ok(ArchivedRangeReader::Chunked {
                    chunks: overlapping,
                    next_index: 0,
                    current_buf: Vec::new(),
                    current_pos: 0,
                    current_end: 0,
                    range_start: start,
                    range_end_excl: req_end_excl,
                })
            }
        }
    }
}

/// Bounded-memory streaming `Read + Send + 'static` implementation over an inclusive byte range
/// `[start, end_inclusive]` of any archived CAS layout (WholeBlob or Chunked).
pub enum ArchivedRangeReader {
    Empty,
    RawFile(io::Take<BufReader<File>>),
    ZstdFile(Box<io::Take<zstd::stream::read::Decoder<'static, BufReader<File>>>>),
    Chunked {
        chunks: Vec<ResolvedChunkSlice>,
        next_index: usize,
        current_buf: Vec<u8>,
        current_pos: usize,
        current_end: usize,
        range_start: u64,
        range_end_excl: u64,
    },
}

impl Read for ArchivedRangeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        match self {
            ArchivedRangeReader::Empty => Ok(0),
            ArchivedRangeReader::RawFile(r) => r.read(out),
            ArchivedRangeReader::ZstdFile(dec) => dec.read(out),
            ArchivedRangeReader::Chunked {
                chunks,
                next_index,
                current_buf,
                current_pos,
                current_end,
                range_start,
                range_end_excl,
            } => {
                while *current_pos >= *current_end {
                    if *next_index >= chunks.len() {
                        return Ok(0);
                    }
                    let slice = &chunks[*next_index];
                    *next_index += 1;
                    let bytes = read_and_verify_chunk_slice(slice)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                    let chunk_start = slice.offset;
                    let chunk_end_excl = slice.offset + slice.raw_size;
                    *current_pos = range_start.saturating_sub(chunk_start) as usize;
                    *current_end = ((*range_end_excl).min(chunk_end_excl) - chunk_start) as usize;
                    *current_buf = bytes;
                }
                let avail = *current_end - *current_pos;
                let to_copy = avail.min(out.len());
                out[..to_copy].copy_from_slice(&current_buf[*current_pos..*current_pos + to_copy]);
                *current_pos += to_copy;
                Ok(to_copy)
            }
        }
    }
}

/// Bounded-memory streaming `Read` implementation over any archived CAS layout (WholeBlob or Chunked).
pub enum ArchivedStreamReader {
    RawFile(BufReader<File>),
    ZstdFile(Box<zstd::stream::read::Decoder<'static, BufReader<File>>>),
    Chunked {
        chunks: Vec<ResolvedChunkSlice>,
        next_index: usize,
        current_buf: Vec<u8>,
        current_pos: usize,
    },
}

impl Read for ArchivedStreamReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            ArchivedStreamReader::RawFile(r) => r.read(out),
            ArchivedStreamReader::ZstdFile(dec) => dec.read(out),
            ArchivedStreamReader::Chunked {
                chunks,
                next_index,
                current_buf,
                current_pos,
            } => {
                while *current_pos >= current_buf.len() {
                    if *next_index >= chunks.len() {
                        return Ok(0);
                    }
                    let slice = &chunks[*next_index];
                    *next_index += 1;
                    let bytes = read_and_verify_chunk_slice(slice)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                    *current_buf = bytes;
                    *current_pos = 0;
                }
                let avail = current_buf.len() - *current_pos;
                let to_copy = avail.min(out.len());
                out[..to_copy].copy_from_slice(&current_buf[*current_pos..*current_pos + to_copy]);
                *current_pos += to_copy;
                Ok(to_copy)
            }
        }
    }
}

/// Resolves and opens an archived file strictly from CAS using `file_layouts` (M3 isolation boundary).
/// Never falls back to mutable workspace files on disk.
pub fn open_archived_file(
    db: &VaultDb,
    cas: &CasStore,
    file_hash: &str,
) -> VaultResult<ArchivedFileHandle> {
    let hash_lower = file_hash.trim().to_ascii_lowercase();
    let layout: Option<FileLayoutRecord> = db.get_file_layout(&hash_lower)?;

    if let Some(l) = layout {
        match l.layout_kind {
            LayoutKind::WholeBlob => {
                let blob_hash = l
                    .legacy_blob_hash
                    .as_deref()
                    .unwrap_or(&l.file_hash)
                    .to_string();
                let (blob_path, compression) = resolve_blob_on_disk(db, cas, &blob_hash)?;
                return Ok(ArchivedFileHandle {
                    file_hash: hash_lower,
                    raw_size: l.raw_size,
                    layout_kind: LayoutKind::WholeBlob,
                    backend: ArchivedBackend::WholeBlob {
                        blob_path,
                        compression,
                    },
                });
            }
            LayoutKind::Chunked => {
                let chunk_refs = db.list_file_chunks(&hash_lower)?;
                let mut resolved = Vec::with_capacity(chunk_refs.len());
                let mut expected_offset: u64 = 0;
                for cr in chunk_refs {
                    if cr.offset != expected_offset {
                        return Err(VaultError::CorruptChunk {
                            hash: cr.chunk_hash,
                            reason: format!(
                                "Non-contiguous chunk offset {} (expected {expected_offset}) in file {hash_lower}",
                                cr.offset
                            ),
                        });
                    }
                    let (path, codec) = resolve_chunk_on_disk(db, cas, &cr.chunk_hash)?;
                    resolved.push(ResolvedChunkSlice {
                        ordinal: cr.ordinal,
                        offset: cr.offset,
                        raw_size: cr.raw_size,
                        chunk_hash: cr.chunk_hash,
                        path,
                        codec,
                    });
                    expected_offset += cr.raw_size;
                }
                if expected_offset != l.raw_size {
                    return Err(VaultError::CorruptChunk {
                        hash: hash_lower.clone(),
                        reason: format!(
                            "Chunk layout total size {expected_offset} != file raw_size {}",
                            l.raw_size
                        ),
                    });
                }
                return Ok(ArchivedFileHandle {
                    file_hash: hash_lower,
                    raw_size: l.raw_size,
                    layout_kind: LayoutKind::Chunked,
                    backend: ArchivedBackend::Chunked { chunks: resolved },
                });
            }
        }
    }

    // Legacy fallback if file_layouts row was absent but blob exists in CAS
    let (blob_path, compression) = resolve_blob_on_disk(db, cas, &hash_lower)?;
    let raw_size = if let Some(b) = db.get_blob(&hash_lower)? {
        b.raw_size
    } else {
        cas.read_blob_bytes(&hash_lower, Some(compression))?.len() as u64
    };
    Ok(ArchivedFileHandle {
        file_hash: hash_lower,
        raw_size,
        layout_kind: LayoutKind::WholeBlob,
        backend: ArchivedBackend::WholeBlob {
            blob_path,
            compression,
        },
    })
}

/// Checks whether an archived file is physically readable from CAS (independent of workspace disk).
pub fn is_archived_file_available(db: &VaultDb, cas: &CasStore, file_hash: &str) -> bool {
    open_archived_file(db, cas, file_hash).is_ok()
}

fn stream_chunk_into_hasher(
    slice: &ResolvedChunkSlice,
    hasher: &mut blake3::Hasher,
    scratch: &mut VerifyScratch,
) -> VaultResult<u64> {
    let mut file = File::open(&slice.path).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            VaultError::BlobMissing {
                hash: slice.chunk_hash.clone(),
                path: slice.path.clone(),
            }
        } else {
            VaultError::Io(err)
        }
    })?;

    match slice.codec {
        CompressionKind::None => {
            let mut written: u64 = 0;
            loop {
                let n = file.read(&mut scratch.io_buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&scratch.io_buf[..n]);
                written += n as u64;
            }
            Ok(written)
        }
        CompressionKind::Zstd => {
            // Fast path: reuse worker's ZSTD_DCtx & chunk_buf for standard chunks (<= 16 MiB)
            if slice.raw_size <= MAX_BULK_CHUNK_BYTES {
                if let Some(ref mut decomp) = scratch.zstd_decompressor {
                    scratch.compressed_buf.clear();
                    file.read_to_end(&mut scratch.compressed_buf)?;
                    let expected_len = slice.raw_size as usize;
                    if scratch.chunk_buf.len() < expected_len {
                        scratch.chunk_buf.resize(expected_len, 0);
                    }
                    if let Ok(decoded_len) = decomp.decompress_to_buffer(
                        &scratch.compressed_buf,
                        &mut scratch.chunk_buf[..expected_len],
                    ) {
                        if decoded_len == expected_len {
                            hasher.update(&scratch.chunk_buf[..decoded_len]);
                            return Ok(decoded_len as u64);
                        }
                    }
                    // Multi-frame Zstd or size mismatch: fall back to streaming decoder over in-memory bytes
                    let mut dec = zstd::stream::read::Decoder::new(&scratch.compressed_buf[..])?;
                    let mut written: u64 = 0;
                    loop {
                        let n = dec.read(&mut scratch.io_buf)?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&scratch.io_buf[..n]);
                        written += n as u64;
                    }
                    return Ok(written);
                }
            }

            // Large chunk fallback: bounded-RAM streaming decoder
            let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                VERIFY_IO_BUF_SIZE,
                file,
            ))?;
            let mut written: u64 = 0;
            loop {
                let n = dec.read(&mut scratch.io_buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&scratch.io_buf[..n]);
                written += n as u64;
            }
            Ok(written)
        }
    }
}

fn read_and_verify_chunk_slice(slice: &ResolvedChunkSlice) -> VaultResult<Vec<u8>> {
    let file = File::open(&slice.path)?;
    let mut out = Vec::with_capacity(slice.raw_size as usize);
    match slice.codec {
        CompressionKind::Zstd => {
            let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, file))?;
            dec.read_to_end(&mut out)?;
        }
        CompressionKind::None => {
            let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
            reader.read_to_end(&mut out)?;
        }
    }
    if out.len() as u64 != slice.raw_size {
        return Err(VaultError::CorruptChunk {
            hash: slice.chunk_hash.clone(),
            reason: format!("Decoded size {} != expected {}", out.len(), slice.raw_size),
        });
    }
    let actual = blake3::hash(&out).to_hex().to_string();
    if actual != slice.chunk_hash {
        return Err(VaultError::CorruptChunk {
            hash: slice.chunk_hash.clone(),
            reason: format!("Chunk BLAKE3 mismatch: actual {actual}"),
        });
    }
    Ok(out)
}

fn resolve_chunk_on_disk(
    db: &VaultDb,
    cas: &CasStore,
    chunk_hash: &str,
) -> VaultResult<(PathBuf, CompressionKind)> {
    if let Some(chunk) = db.get_chunk(chunk_hash)? {
        let p = cas.chunk_path(chunk_hash, chunk.codec)?;
        if p.is_file() {
            return Ok((p, chunk.codec));
        }
    }
    if let Some((p, codec, _)) = cas.locate_existing_chunk(chunk_hash)? {
        return Ok((p, codec));
    }
    Err(VaultError::CorruptChunk {
        hash: chunk_hash.to_string(),
        reason: "Missing chunk file on disk".to_string(),
    })
}

fn resolve_blob_on_disk(
    db: &VaultDb,
    cas: &CasStore,
    blob_hash: &str,
) -> VaultResult<(PathBuf, CompressionKind)> {
    if let Some(blob) = db.get_blob(blob_hash)? {
        let p = cas.blob_path(blob_hash, blob.compression)?;
        if p.is_file() {
            return Ok((p, blob.compression));
        }
    }
    if let Some((p, comp, _)) = cas.locate_existing_blob(blob_hash)? {
        return Ok((p, comp));
    }
    let expected = cas.blob_path(blob_hash, CompressionKind::Zstd)?;
    Err(VaultError::BlobMissing {
        hash: blob_hash.to_string(),
        path: expected,
    })
}

fn skip_exact_bytes<R: Read>(reader: &mut R, mut to_skip: u64) -> VaultResult<()> {
    let mut scratch = [0u8; IO_BUF_SIZE];
    while to_skip > 0 {
        let want = (to_skip as usize).min(scratch.len());
        let n = reader.read(&mut scratch[..want])?;
        if n == 0 {
            return Err(VaultError::InvalidArgument(
                "Unexpected EOF while seeking in compressed blob".to_string(),
            ));
        }
        to_skip -= n as u64;
    }
    Ok(())
}
