use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::classifier::{classify_file, ChunkCodec, ChunkStrategy, ChunkingConfig};
use crate::error::{ChunkError, Result};
use crate::fastcdc::FastCdcChunker;
use crate::vmd_chunker::split_vmd_sections;
use crate::zstd_frames::{scan_zstd_frames_reader, split_zstd_frames, ZstdSegmentKind};

const STREAM_READ_BUF_SIZE: usize = 128 * 1024;

#[derive(Debug, Clone)]
pub struct StreamedChunkSummary {
    pub file_hash: String,
    pub raw_size: u64,
    pub strategy: ChunkStrategy,
    pub algorithm_id: String,
    pub fell_back_from: Option<ChunkStrategy>,
    pub refs: Vec<ChunkRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkRef {
    pub ordinal: u32,
    pub offset: u64,
    pub chunk_hash: String,
    pub raw_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedChunk {
    pub chunk_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub codec: ChunkCodec,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ChunkedFileResult {
    pub file_hash: String,
    pub raw_size: u64,
    pub strategy: ChunkStrategy,
    pub algorithm_id: String,
    pub fell_back_from: Option<ChunkStrategy>,
    pub refs: Vec<ChunkRef>,
    pub unique_chunks: Vec<EncodedChunk>,
}

impl ChunkedFileResult {
    /// Total stored payload bytes across unique chunks produced for this file.
    pub fn unique_stored_bytes(&self) -> u64 {
        self.unique_chunks.iter().map(|c| c.stored_size).sum()
    }

    /// Reconstructs the full raw file bytes from `unique_chunks` + `refs` and verifies BLAKE3.
    pub fn verify_and_reconstruct(&self) -> Result<Vec<u8>> {
        let map: HashMap<&str, &EncodedChunk> = self
            .unique_chunks
            .iter()
            .map(|c| (c.chunk_hash.as_str(), c))
            .collect();
        reconstruct_bytes(&self.refs, &self.file_hash, self.raw_size, |hash| {
            let chunk = map.get(hash).ok_or_else(|| {
                ChunkError::InvalidLayout(format!("Missing chunk {hash} in ChunkedFileResult"))
            })?;
            decode_chunk(chunk)
        })
    }
}

/// Reads `path` read-only and splits + encodes it according to the M3/M3G classifier & config.
pub fn chunk_file(path: &Path, config: &ChunkingConfig) -> Result<ChunkedFileResult> {
    let data = fs::read(path).map_err(|e| ChunkError::io_path(path, e))?;
    chunk_bytes(path, &data, config)
}

/// Streams `path` through the M3/M3G chunking pipeline in bounded memory (never retains the
/// whole file alongside all `EncodedChunk` payloads!).
/// Calls `on_unique_chunk(chunk_hash, raw_bytes, try_zstd, zstd_level)` ONCE per unique chunk hash
/// encountered during the pass so callers can deduplicate/persist and immediately drop payloads.
/// For `WholeFileRaw` / `WholeFileZstd`, returns immediately with empty `refs` (no payload read)
/// so the caller can stream the file straight into whole-blob CAS storage.
pub fn stream_chunk_file<F>(
    path: &Path,
    config: &ChunkingConfig,
    mut on_unique_chunk: F,
) -> Result<StreamedChunkSummary>
where
    F: FnMut(&str, &[u8], bool, i32) -> Result<()>,
{
    let raw_size = fs::metadata(path)
        .map_err(|e| ChunkError::io_path(path, e))?
        .len();
    if raw_size == 0 {
        return Ok(StreamedChunkSummary {
            file_hash: blake3::hash(&[]).to_hex().to_string(),
            raw_size: 0,
            strategy: ChunkStrategy::WholeFileRaw,
            algorithm_id: ChunkStrategy::WholeFileRaw.algorithm_id().to_string(),
            fell_back_from: None,
            refs: Vec::new(),
        });
    }

    let mut head_buf = [0u8; 64];
    let head_len = {
        let mut f = File::open(path).map_err(|e| ChunkError::io_path(path, e))?;
        f.read(&mut head_buf)
            .map_err(|e| ChunkError::io_path(path, e))?
    };
    let initial_strategy = classify_file(path, &head_buf[..head_len], raw_size, config);

    match initial_strategy {
        ChunkStrategy::WholeFileRaw | ChunkStrategy::WholeFileZstd => Ok(StreamedChunkSummary {
            file_hash: String::new(),
            raw_size,
            strategy: initial_strategy,
            algorithm_id: initial_strategy.algorithm_id().to_string(),
            fell_back_from: None,
            refs: Vec::new(),
        }),
        ChunkStrategy::FastCdcZstd => {
            stream_fastcdc_file(path, raw_size, config, None, &mut on_unique_chunk)
        }
        ChunkStrategy::ZstdFrameSplitter => {
            let mut file = File::open(path).map_err(|e| ChunkError::io_path(path, e))?;
            let scan_res = {
                let mut reader = BufReader::with_capacity(STREAM_READ_BUF_SIZE, &mut file);
                scan_zstd_frames_reader(&mut reader, raw_size)
            };
            match scan_res {
                Ok(segments) => {
                    let fastcdc = FastCdcChunker::new(
                        config.min_chunk_size,
                        config.target_chunk_size,
                        config.max_chunk_size,
                    );
                    let mut file_hasher = blake3::Hasher::new();
                    let mut refs = Vec::with_capacity(segments.len());
                    let mut seen: HashSet<String> = HashSet::with_capacity(segments.len());
                    let mut chunk_buf: Vec<u8> = Vec::new();
                    let mut ordinal: u32 = 0;

                    for seg in segments {
                        let seg_len = seg.end - seg.start;
                        file.seek(SeekFrom::Start(seg.start))
                            .map_err(|e| ChunkError::io_path(path, e))?;
                        if seg.kind == ZstdSegmentKind::TrailingBytes
                            && seg_len > fastcdc.max_size as u64
                        {
                            let limited = (&mut file).take(seg_len);
                            let base_offset = seg.start;
                            fastcdc.stream_chunks(
                                limited,
                                STREAM_READ_BUF_SIZE,
                                |local_off, slice| {
                                    file_hasher.update(slice);
                                    let chunk_hash = blake3::hash(slice).to_hex().to_string();
                                    refs.push(ChunkRef {
                                        ordinal,
                                        offset: base_offset + local_off,
                                        chunk_hash: chunk_hash.clone(),
                                        raw_size: slice.len() as u64,
                                    });
                                    ordinal += 1;
                                    if seen.insert(chunk_hash.clone()) {
                                        on_unique_chunk(
                                            &chunk_hash,
                                            slice,
                                            false,
                                            config.zstd_level,
                                        )?;
                                    }
                                    Ok(())
                                },
                            )?;
                        } else {
                            chunk_buf.clear();
                            chunk_buf.reserve(seg_len.min(16 * 1024 * 1024) as usize);
                            (&mut file)
                                .take(seg_len)
                                .read_to_end(&mut chunk_buf)
                                .map_err(|e| ChunkError::io_path(path, e))?;
                            if chunk_buf.len() as u64 != seg_len {
                                return Err(ChunkError::InvalidLayout(format!(
                                    "Short read at Zstd segment {}..{}: got {} bytes",
                                    seg.start,
                                    seg.end,
                                    chunk_buf.len()
                                )));
                            }
                            file_hasher.update(&chunk_buf);
                            let chunk_hash = blake3::hash(&chunk_buf).to_hex().to_string();
                            refs.push(ChunkRef {
                                ordinal,
                                offset: seg.start,
                                chunk_hash: chunk_hash.clone(),
                                raw_size: seg_len,
                            });
                            ordinal += 1;
                            if seen.insert(chunk_hash.clone()) {
                                on_unique_chunk(
                                    &chunk_hash,
                                    &chunk_buf,
                                    false,
                                    config.zstd_level,
                                )?;
                            }
                        }
                    }

                    verify_layout_invariants(&refs, raw_size)?;
                    Ok(StreamedChunkSummary {
                        file_hash: file_hasher.finalize().to_hex().to_string(),
                        raw_size,
                        strategy: ChunkStrategy::ZstdFrameSplitter,
                        algorithm_id: ChunkStrategy::ZstdFrameSplitter.algorithm_id().to_string(),
                        fell_back_from: None,
                        refs,
                    })
                }
                Err(_) => stream_fastcdc_file(
                    path,
                    raw_size,
                    config,
                    Some(ChunkStrategy::ZstdFrameSplitter),
                    &mut on_unique_chunk,
                ),
            }
        }
        ChunkStrategy::VmdFormatAware => {
            // Opt-in G3 experimental VMD splitter: compute ranges over buffer then stream-emit
            // chunks immediately via callback without retaining EncodedChunk payloads.
            let data = fs::read(path).map_err(|e| ChunkError::io_path(path, e))?;
            let file_hash = blake3::hash(&data).to_hex().to_string();
            let fastcdc = FastCdcChunker::new(
                config.min_chunk_size,
                config.target_chunk_size,
                config.max_chunk_size,
            );
            let (effective_strategy, fell_back_from, ranges, try_zstd) =
                match split_vmd_sections(&data, Some(&fastcdc)) {
                    Ok(sections) => {
                        let sec_ranges: Vec<Range<usize>> =
                            sections.into_iter().map(|s| s.range).collect();
                        let mut verify_hasher = blake3::Hasher::new();
                        let mut covered = 0usize;
                        let mut ok = true;
                        for r in &sec_ranges {
                            if r.start != covered || r.end <= r.start || r.end > data.len() {
                                ok = false;
                                break;
                            }
                            verify_hasher.update(&data[r.clone()]);
                            covered = r.end;
                        }
                        if ok
                            && covered == data.len()
                            && verify_hasher.finalize().to_hex().as_str() == file_hash
                        {
                            (ChunkStrategy::VmdFormatAware, None, sec_ranges, true)
                        } else {
                            fallback_generic_vmd(&data, raw_size, config, &fastcdc)
                        }
                    }
                    Err(_) => fallback_generic_vmd(&data, raw_size, config, &fastcdc),
                };

            let mut refs = Vec::with_capacity(ranges.len());
            let mut seen: HashSet<String> = HashSet::with_capacity(ranges.len());
            if matches!(
                effective_strategy,
                ChunkStrategy::WholeFileRaw | ChunkStrategy::WholeFileZstd
            ) {
                return Ok(StreamedChunkSummary {
                    file_hash,
                    raw_size,
                    strategy: effective_strategy,
                    algorithm_id: effective_strategy.algorithm_id().to_string(),
                    fell_back_from,
                    refs: Vec::new(),
                });
            }

            for (idx, range) in ranges.into_iter().enumerate() {
                let slice = &data[range.clone()];
                let chunk_hash = blake3::hash(slice).to_hex().to_string();
                refs.push(ChunkRef {
                    ordinal: idx as u32,
                    offset: range.start as u64,
                    chunk_hash: chunk_hash.clone(),
                    raw_size: slice.len() as u64,
                });
                if seen.insert(chunk_hash.clone()) {
                    on_unique_chunk(&chunk_hash, slice, try_zstd, config.zstd_level)?;
                }
            }
            verify_layout_invariants(&refs, raw_size)?;
            Ok(StreamedChunkSummary {
                file_hash,
                raw_size,
                strategy: effective_strategy,
                algorithm_id: effective_strategy.algorithm_id().to_string(),
                fell_back_from,
                refs,
            })
        }
    }
}

fn stream_fastcdc_file<F>(
    path: &Path,
    raw_size: u64,
    config: &ChunkingConfig,
    fell_back_from: Option<ChunkStrategy>,
    on_unique_chunk: &mut F,
) -> Result<StreamedChunkSummary>
where
    F: FnMut(&str, &[u8], bool, i32) -> Result<()>,
{
    let fastcdc = FastCdcChunker::new(
        config.min_chunk_size,
        config.target_chunk_size,
        config.max_chunk_size,
    );
    let file = File::open(path).map_err(|e| ChunkError::io_path(path, e))?;
    let mut file_hasher = blake3::Hasher::new();
    let mut refs = Vec::with_capacity((raw_size as usize / fastcdc.target_size).saturating_add(1));
    let mut seen: HashSet<String> = HashSet::new();
    let mut ordinal: u32 = 0;

    fastcdc.stream_chunks(file, STREAM_READ_BUF_SIZE, |offset, slice| {
        file_hasher.update(slice);
        let chunk_hash = blake3::hash(slice).to_hex().to_string();
        refs.push(ChunkRef {
            ordinal,
            offset,
            chunk_hash: chunk_hash.clone(),
            raw_size: slice.len() as u64,
        });
        ordinal += 1;
        if seen.insert(chunk_hash.clone()) {
            on_unique_chunk(&chunk_hash, slice, true, config.zstd_level)?;
        }
        Ok(())
    })?;

    verify_layout_invariants(&refs, raw_size)?;
    Ok(StreamedChunkSummary {
        file_hash: file_hasher.finalize().to_hex().to_string(),
        raw_size,
        strategy: ChunkStrategy::FastCdcZstd,
        algorithm_id: ChunkStrategy::FastCdcZstd.algorithm_id().to_string(),
        fell_back_from,
        refs,
    })
}

/// Splits and encodes an in-memory file buffer according to the M3/M3G format classifier & config.
/// Guarantees contiguous `0..data.len()` coverage with zero dropped bytes and full fallback safety.
pub fn chunk_bytes(
    path: &Path,
    data: &[u8],
    config: &ChunkingConfig,
) -> Result<ChunkedFileResult> {
    let file_hash = blake3::hash(data).to_hex().to_string();
    let raw_size = data.len() as u64;

    if data.is_empty() {
        return Ok(ChunkedFileResult {
            file_hash,
            raw_size: 0,
            strategy: ChunkStrategy::WholeFileRaw,
            algorithm_id: ChunkStrategy::WholeFileRaw.algorithm_id().to_string(),
            fell_back_from: None,
            refs: Vec::new(),
            unique_chunks: Vec::new(),
        });
    }

    let head = &data[..data.len().min(64)];
    let initial_strategy = classify_file(path, head, raw_size, config);
    let fastcdc = FastCdcChunker::new(
        config.min_chunk_size,
        config.target_chunk_size,
        config.max_chunk_size,
    );

    let (effective_strategy, fell_back_from, ranges, try_zstd): (
        ChunkStrategy,
        Option<ChunkStrategy>,
        Vec<Range<usize>>,
        bool,
    ) = match initial_strategy {
        ChunkStrategy::ZstdFrameSplitter => match split_zstd_frames(data) {
            Ok(segments) => {
                let mut out_ranges = Vec::with_capacity(segments.len());
                for seg in segments {
                    if seg.kind == ZstdSegmentKind::TrailingBytes
                        && (seg.range.end - seg.range.start) > fastcdc.max_size
                    {
                        let base = seg.range.start;
                        for sub in fastcdc.split_slice(&data[seg.range]) {
                            out_ranges.push((base + sub.start)..(base + sub.end));
                        }
                    } else {
                        out_ranges.push(seg.range);
                    }
                }
                (ChunkStrategy::ZstdFrameSplitter, None, out_ranges, false)
            }
            Err(_) => {
                // Corrupt or malformed Zstd frame -> cleanly fall back to FastCDC covering 0..len!
                let fb_ranges = fastcdc.split_slice(data);
                (
                    ChunkStrategy::FastCdcZstd,
                    Some(ChunkStrategy::ZstdFrameSplitter),
                    fb_ranges,
                    true,
                )
            }
        },

        ChunkStrategy::VmdFormatAware => match split_vmd_sections(data, Some(&fastcdc)) {
            Ok(sections) => {
                let sec_ranges: Vec<Range<usize>> = sections.into_iter().map(|s| s.range).collect();
                // Double-check byte-exact reconstruction BLAKE3 before accepting experimental G3 layout
                let mut verify_hasher = blake3::Hasher::new();
                let mut covered = 0usize;
                let mut ok = true;
                for r in &sec_ranges {
                    if r.start != covered || r.end <= r.start || r.end > data.len() {
                        ok = false;
                        break;
                    }
                    verify_hasher.update(&data[r.clone()]);
                    covered = r.end;
                }
                if ok
                    && covered == data.len()
                    && verify_hasher.finalize().to_hex().as_str() == file_hash
                {
                    (ChunkStrategy::VmdFormatAware, None, sec_ranges, true)
                } else {
                    fallback_generic_vmd(data, raw_size, config, &fastcdc)
                }
            }
            Err(_) => fallback_generic_vmd(data, raw_size, config, &fastcdc),
        },

        ChunkStrategy::FastCdcZstd => (
            ChunkStrategy::FastCdcZstd,
            None,
            fastcdc.split_slice(data),
            true,
        ),

        ChunkStrategy::WholeFileRaw => (
            ChunkStrategy::WholeFileRaw,
            None,
            vec![0..data.len()],
            false,
        ),

        ChunkStrategy::WholeFileZstd => (
            ChunkStrategy::WholeFileZstd,
            None,
            vec![0..data.len()],
            true,
        ),
    };

    let mut refs = Vec::with_capacity(ranges.len());
    let mut unique_chunks: Vec<EncodedChunk> = Vec::with_capacity(ranges.len());
    let mut seen_hashes: HashMap<String, usize> = HashMap::with_capacity(ranges.len());

    for (idx, range) in ranges.into_iter().enumerate() {
        let slice = &data[range.clone()];
        let chunk_hash = blake3::hash(slice).to_hex().to_string();
        let chunk_raw_size = slice.len() as u64;

        refs.push(ChunkRef {
            ordinal: idx as u32,
            offset: range.start as u64,
            chunk_hash: chunk_hash.clone(),
            raw_size: chunk_raw_size,
        });

        if !seen_hashes.contains_key(&chunk_hash) {
            let encoded = encode_raw_chunk(chunk_hash.clone(), slice, try_zstd, config.zstd_level)?;
            let pos = unique_chunks.len();
            unique_chunks.push(encoded);
            seen_hashes.insert(chunk_hash, pos);
        }
    }

    verify_layout_invariants(&refs, raw_size)?;

    Ok(ChunkedFileResult {
        file_hash,
        raw_size,
        strategy: effective_strategy,
        algorithm_id: effective_strategy.algorithm_id().to_string(),
        fell_back_from,
        refs,
        unique_chunks,
    })
}

fn fallback_generic_vmd(
    data: &[u8],
    raw_size: u64,
    config: &ChunkingConfig,
    fastcdc: &FastCdcChunker,
) -> (ChunkStrategy, Option<ChunkStrategy>, Vec<Range<usize>>, bool) {
    if raw_size < config.small_file_threshold {
        (
            ChunkStrategy::WholeFileZstd,
            Some(ChunkStrategy::VmdFormatAware),
            vec![0..data.len()],
            true,
        )
    } else {
        (
            ChunkStrategy::FastCdcZstd,
            Some(ChunkStrategy::VmdFormatAware),
            fastcdc.split_slice(data),
            true,
        )
    }
}

/// Encodes a single raw chunk using conditional Zstd (keeps raw when compressed >= raw or `!try_zstd`).
pub fn encode_raw_chunk(
    chunk_hash: String,
    raw_bytes: &[u8],
    try_zstd: bool,
    zstd_level: i32,
) -> Result<EncodedChunk> {
    let raw_size = raw_bytes.len() as u64;
    if try_zstd && raw_bytes.len() >= 64 {
        if let Ok(compressed) = zstd::bulk::compress(raw_bytes, zstd_level) {
            if (compressed.len() as u64) < raw_size {
                let stored_size = compressed.len() as u64;
                return Ok(EncodedChunk {
                    chunk_hash,
                    raw_size,
                    stored_size,
                    codec: ChunkCodec::Zstd,
                    payload: compressed,
                });
            }
        }
    }

    Ok(EncodedChunk {
        chunk_hash,
        raw_size,
        stored_size: raw_size,
        codec: ChunkCodec::None,
        payload: raw_bytes.to_vec(),
    })
}

/// Decodes and integrity-verifies an `EncodedChunk`.
pub fn decode_chunk(chunk: &EncodedChunk) -> Result<Vec<u8>> {
    decode_chunk_payload(
        &chunk.payload,
        chunk.codec,
        &chunk.chunk_hash,
        chunk.raw_size,
    )
}

/// Decodes a stored chunk payload (decompressed if `Zstd`) and verifies exact size and BLAKE3 hash.
pub fn decode_chunk_payload(
    payload: &[u8],
    codec: ChunkCodec,
    expected_hash: &str,
    expected_raw_size: u64,
) -> Result<Vec<u8>> {
    let raw = match codec {
        ChunkCodec::None => payload.to_vec(),
        ChunkCodec::Zstd => zstd::stream::decode_all(payload)
            .map_err(|e| ChunkError::Codec(format!("Failed to decompress Zstd chunk: {e}")))?,
    };
    if raw.len() as u64 != expected_raw_size {
        return Err(ChunkError::InvalidLayout(format!(
            "Decoded chunk size mismatch for {expected_hash}: expected {expected_raw_size}, got {}",
            raw.len()
        )));
    }
    let actual_hash = blake3::hash(&raw).to_hex().to_string();
    if actual_hash != expected_hash {
        return Err(ChunkError::IntegrityMismatch {
            expected: expected_hash.to_string(),
            actual: actual_hash,
        });
    }
    Ok(raw)
}

/// Validates that `refs` have sequential ordinals `0..n` and cover `0..expected_raw_size`
/// contiguously with zero gaps or overlaps (empty `refs` is valid iff `expected_raw_size == 0`).
pub fn verify_layout_invariants(refs: &[ChunkRef], expected_raw_size: u64) -> Result<()> {
    if expected_raw_size == 0 {
        if refs.is_empty() {
            return Ok(());
        }
        return Err(ChunkError::InvalidLayout(
            "Empty file (0 B) must have 0 chunk refs".to_string(),
        ));
    }

    let mut cursor = 0u64;
    for (idx, r) in refs.iter().enumerate() {
        if r.ordinal != idx as u32 {
            return Err(ChunkError::InvalidLayout(format!(
                "Non-sequential chunk ordinal at index {idx}: got {}",
                r.ordinal
            )));
        }
        if r.offset != cursor {
            return Err(ChunkError::InvalidLayout(format!(
                "Non-contiguous chunk offset at ordinal {}: expected {cursor}, got {}",
                r.ordinal, r.offset
            )));
        }
        if r.raw_size == 0 {
            return Err(ChunkError::InvalidLayout(format!(
                "Zero-length chunk at ordinal {}",
                r.ordinal
            )));
        }
        cursor = cursor
            .checked_add(r.raw_size)
            .ok_or_else(|| ChunkError::InvalidLayout("Chunk offset overflow".to_string()))?;
    }

    if cursor != expected_raw_size {
        return Err(ChunkError::InvalidLayout(format!(
            "Chunk layout covered {cursor} bytes, expected {expected_raw_size}"
        )));
    }
    Ok(())
}

/// Reconstructs the full raw file bytes from chunk refs using `fetch_raw_chunk(chunk_hash)`
/// and verifies both every chunk's size/hash and the full file BLAKE3 hash.
pub fn reconstruct_bytes<F>(
    refs: &[ChunkRef],
    expected_file_hash: &str,
    expected_raw_size: u64,
    mut fetch_raw_chunk: F,
) -> Result<Vec<u8>>
where
    F: FnMut(&str) -> Result<Vec<u8>>,
{
    verify_layout_invariants(refs, expected_raw_size)?;
    let mut out = Vec::with_capacity(expected_raw_size.min(64 * 1024 * 1024) as usize);
    let (_, actual) = stream_reconstruct(
        refs,
        expected_file_hash,
        expected_raw_size,
        &mut out,
        &mut fetch_raw_chunk,
    )?;
    debug_assert_eq!(actual, expected_file_hash);
    Ok(out)
}

/// Streams a chunked file to `writer` chunk-by-chunk (bounded memory) while verifying each chunk's
/// raw size & BLAKE3 hash and the full-file BLAKE3 hash. Returns `(bytes_written, blake3_hex)`.
pub fn stream_reconstruct<W, F>(
    refs: &[ChunkRef],
    expected_file_hash: &str,
    expected_raw_size: u64,
    writer: &mut W,
    mut fetch_raw_chunk: F,
) -> Result<(u64, String)>
where
    W: Write,
    F: FnMut(&str) -> Result<Vec<u8>>,
{
    verify_layout_invariants(refs, expected_raw_size)?;

    let mut file_hasher = blake3::Hasher::new();
    let mut written = 0u64;

    for r in refs {
        let raw = fetch_raw_chunk(&r.chunk_hash)?;
        if raw.len() as u64 != r.raw_size {
            return Err(ChunkError::InvalidLayout(format!(
                "Chunk {} raw size mismatch: expected {}, got {}",
                r.chunk_hash,
                r.raw_size,
                raw.len()
            )));
        }
        let actual_chunk_hash = blake3::hash(&raw).to_hex().to_string();
        if actual_chunk_hash != r.chunk_hash {
            return Err(ChunkError::IntegrityMismatch {
                expected: r.chunk_hash.clone(),
                actual: actual_chunk_hash,
            });
        }
        file_hasher.update(&raw);
        writer.write_all(&raw)?;
        written += raw.len() as u64;
    }

    let actual_file_hash = file_hasher.finalize().to_hex().to_string();
    if actual_file_hash != expected_file_hash {
        return Err(ChunkError::IntegrityMismatch {
            expected: expected_file_hash.to_string(),
            actual: actual_file_hash,
        });
    }
    Ok((written, actual_file_hash))
}

/// Reads an exact inclusive byte range `[start, end_inclusive]` across chunk boundaries.
/// Fetches ONLY the chunks intersecting `[start, end_inclusive]` and verifies each fetched chunk's BLAKE3.
pub fn reconstruct_range<F>(
    refs: &[ChunkRef],
    total_raw_size: u64,
    start: u64,
    end_inclusive: u64,
    mut fetch_raw_chunk: F,
) -> Result<Vec<u8>>
where
    F: FnMut(&str) -> Result<Vec<u8>>,
{
    verify_layout_invariants(refs, total_raw_size)?;
    if total_raw_size == 0 {
        return Ok(Vec::new());
    }
    if start > end_inclusive || end_inclusive >= total_raw_size {
        return Err(ChunkError::InvalidLayout(format!(
            "Invalid byte range {start}..={end_inclusive} for size {total_raw_size}"
        )));
    }

    let wanted = (end_inclusive - start + 1) as usize;
    let mut out = Vec::with_capacity(wanted);

    for r in refs {
        let chunk_start = r.offset;
        let chunk_end_excl = r.offset + r.raw_size;
        if chunk_end_excl <= start {
            continue;
        }
        if chunk_start > end_inclusive {
            break;
        }

        let raw = fetch_raw_chunk(&r.chunk_hash)?;
        if raw.len() as u64 != r.raw_size {
            return Err(ChunkError::InvalidLayout(format!(
                "Chunk {} raw size mismatch: expected {}, got {}",
                r.chunk_hash,
                r.raw_size,
                raw.len()
            )));
        }
        let actual_chunk_hash = blake3::hash(&raw).to_hex().to_string();
        if actual_chunk_hash != r.chunk_hash {
            return Err(ChunkError::IntegrityMismatch {
                expected: r.chunk_hash.clone(),
                actual: actual_chunk_hash,
            });
        }

        let local_start = start.saturating_sub(chunk_start) as usize;
        let local_end_excl = ((end_inclusive + 1).min(chunk_end_excl) - chunk_start) as usize;
        out.extend_from_slice(&raw[local_start..local_end_excl]);
    }

    if out.len() != wanted {
        return Err(ChunkError::InvalidLayout(format!(
            "Range reconstruction produced {} bytes, expected {wanted}",
            out.len()
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_synthetic_vmd(target_name: &[u8; 20], bone_frames: u32, extra_trailing: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut magic = [0u8; 30];
        let m = b"Vocaloid Motion Data 0002";
        magic[..m.len()].copy_from_slice(m);
        buf.extend_from_slice(&magic);
        buf.extend_from_slice(target_name);
        // Bone keyframes
        buf.extend_from_slice(&bone_frames.to_le_bytes());
        for i in 0..bone_frames {
            let mut rec = [0u8; 111];
            rec[0..4].copy_from_slice(b"Bone");
            rec[15..19].copy_from_slice(&i.to_le_bytes());
            buf.extend_from_slice(&rec);
        }
        // Empty morph, camera, light, shadow, show/ik counts
        for _ in 0..5 {
            buf.extend_from_slice(&0u32.to_le_bytes());
        }
        buf.extend_from_slice(extra_trailing);
        buf
    }

    #[test]
    fn handles_empty_file_zero_bytes() {
        let cfg = ChunkingConfig::default();
        let res = chunk_bytes(Path::new("empty.pmx"), &[], &cfg).unwrap();
        assert_eq!(res.raw_size, 0);
        assert!(res.refs.is_empty());
        assert!(res.unique_chunks.is_empty());
        assert_eq!(res.file_hash, blake3::hash(&[]).to_hex().as_str());
        assert_eq!(res.verify_and_reconstruct().unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn deduplicates_repeated_identical_chunks_within_one_file_and_across_paths() {
        let cfg = ChunkingConfig::default();
        // Two identical Zstd frames concatenated into one .blend file
        let frame = zstd::bulk::compress(&b"Repeated Blender Block!".repeat(2000), 3).unwrap();
        let mut data = Vec::new();
        data.extend_from_slice(&frame);
        data.extend_from_slice(&frame);
        data.extend_from_slice(&frame);

        let res_a = chunk_bytes(Path::new("charA/model.blend"), &data, &cfg).unwrap();
        let res_b = chunk_bytes(Path::new("charB/sub/other.blend"), &data, &cfg).unwrap();

        assert_eq!(res_a.strategy, ChunkStrategy::ZstdFrameSplitter);
        assert_eq!(res_a.refs.len(), 3);
        assert_eq!(res_a.unique_chunks.len(), 1);
        assert_eq!(res_a.unique_chunks[0].codec, ChunkCodec::None);
        assert_eq!(res_a.file_hash, res_b.file_hash);
        assert_eq!(res_a.refs, res_b.refs);
        assert_eq!(res_a.verify_and_reconstruct().unwrap(), data);
    }

    #[test]
    fn multi_frame_blend_with_trailing_and_corrupt_zstd_fallback() {
        let cfg = ChunkingConfig::default();

        // 1. Valid multi-frame + skippable + trailing bytes -> ZstdFrameSplitter preserves all bytes
        let f0 = zstd::bulk::compress(&b"FrameZero".repeat(4000), 3).unwrap();
        let f1 = zstd::bulk::compress(&b"FrameOne!".repeat(4000), 3).unwrap();
        let mut skip = Vec::new();
        skip.extend_from_slice(&0x184D_2A5Eu32.to_le_bytes());
        skip.extend_from_slice(&8u32.to_le_bytes());
        skip.extend_from_slice(b"SEEKIDX!");
        let trailing = b"EXTRA_TAIL";

        let mut valid_blend = Vec::new();
        valid_blend.extend_from_slice(&f0);
        valid_blend.extend_from_slice(&f1);
        valid_blend.extend_from_slice(&skip);
        valid_blend.extend_from_slice(trailing);

        let res_valid = chunk_bytes(Path::new("scene.blend"), &valid_blend, &cfg).unwrap();
        assert_eq!(res_valid.strategy, ChunkStrategy::ZstdFrameSplitter);
        assert_eq!(res_valid.fell_back_from, None);
        assert_eq!(res_valid.refs.len(), 4);
        assert_eq!(res_valid.verify_and_reconstruct().unwrap(), valid_blend);

        // 2. Corrupt Zstd frame (truncate inside frame 1) -> falls back cleanly to FastCDC covering 0..len
        let mut corrupt_blend = Vec::new();
        corrupt_blend.extend_from_slice(&f0);
        corrupt_blend.extend_from_slice(&f1[..f1.len() - 7]);
        let res_corrupt = chunk_bytes(Path::new("corrupt.blend"), &corrupt_blend, &cfg).unwrap();
        assert_eq!(res_corrupt.strategy, ChunkStrategy::FastCdcZstd);
        assert_eq!(res_corrupt.fell_back_from, Some(ChunkStrategy::ZstdFrameSplitter));
        assert_eq!(res_corrupt.verify_and_reconstruct().unwrap(), corrupt_blend);
    }

    #[test]
    fn uncompressed_blend_pmx_png_and_range_reads_across_chunk_boundaries() {
        let cfg = ChunkingConfig::default();

        // Uncompressed .blend (~1.2 MiB deterministic pseudo-random + repetitive regions)
        let mut raw_blend = b"BLENDER17-01v0503".to_vec();
        let mut s: u64 = 0x9988_7766_5544_3322;
        while raw_blend.len() < 1_300_000 {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            raw_blend.push((s >> 33) as u8);
        }
        let bl_res = chunk_bytes(Path::new("uncompressed.blend"), &raw_blend, &cfg).unwrap();
        assert_eq!(bl_res.strategy, ChunkStrategy::FastCdcZstd);
        assert!(bl_res.refs.len() >= 2);
        assert_eq!(bl_res.verify_and_reconstruct().unwrap(), raw_blend);

        // Cross-chunk Range read spanning boundary between chunk 0 and chunk 1
        let boundary = bl_res.refs[1].offset;
        let map: HashMap<&str, &EncodedChunk> = bl_res
            .unique_chunks
            .iter()
            .map(|c| (c.chunk_hash.as_str(), c))
            .collect();
        let r_start = boundary - 123;
        let r_end = boundary + 456;
        let ranged = reconstruct_range(&bl_res.refs, bl_res.raw_size, r_start, r_end, |h| {
            decode_chunk(map[h])
        })
        .unwrap();
        assert_eq!(ranged, raw_blend[r_start as usize..=r_end as usize]);

        // Compressed PNG -> WholeFileRaw, codec None
        let fake_png = b"\x89PNG\r\n\x1a\n".repeat(500);
        let png_res = chunk_bytes(Path::new("tex/body.png"), &fake_png, &cfg).unwrap();
        assert_eq!(png_res.strategy, ChunkStrategy::WholeFileRaw);
        assert_eq!(png_res.unique_chunks.len(), 1);
        assert_eq!(png_res.unique_chunks[0].codec, ChunkCodec::None);
        assert_eq!(png_res.verify_and_reconstruct().unwrap(), fake_png);
    }

    #[test]
    fn g3_vmd_shares_body_across_different_target_headers_and_falls_back_on_malformed() {
        let mut cfg = ChunkingConfig::default();
        cfg.enable_g3_vmd_splitter = true;
        cfg.g3_vmd_min_size = 0;

        let vmd_a = make_synthetic_vmd(b"Model_Sleepwear_0001", 120, b"TAIL!");
        let vmd_b = make_synthetic_vmd(b"Model_RacingCar_0002", 120, b"TAIL!");

        let res_a = chunk_bytes(Path::new("a/Hair_Test.vmd"), &vmd_a, &cfg).unwrap();
        let res_b = chunk_bytes(Path::new("b/Hair_Test.vmd"), &vmd_b, &cfg).unwrap();

        assert_eq!(res_a.strategy, ChunkStrategy::VmdFormatAware);
        assert_eq!(res_b.strategy, ChunkStrategy::VmdFormatAware);
        assert_ne!(res_a.file_hash, res_b.file_hash);
        // Header (chunk 0) differs, bone section (chunk 1) & trailing counts & tail are 100% IDENTICAL!
        assert_ne!(res_a.refs[0].chunk_hash, res_b.refs[0].chunk_hash);
        assert_eq!(res_a.refs[1].chunk_hash, res_b.refs[1].chunk_hash);
        assert_eq!(res_a.verify_and_reconstruct().unwrap(), vmd_a);
        assert_eq!(res_b.verify_and_reconstruct().unwrap(), vmd_b);

        // Malformed VMD (bone count claims 99999 frames beyond EOF) -> clean fallback!
        let mut bad = vmd_a[..60].to_vec();
        bad[50..54].copy_from_slice(&99_999u32.to_le_bytes());
        let res_bad = chunk_bytes(Path::new("bad.vmd"), &bad, &cfg).unwrap();
        assert_eq!(res_bad.fell_back_from, Some(ChunkStrategy::VmdFormatAware));
        assert_eq!(res_bad.strategy, ChunkStrategy::WholeFileZstd);
        assert_eq!(res_bad.verify_and_reconstruct().unwrap(), bad);
    }

    #[test]
    fn real_workspace_g3_hair_test_shared_and_toon_camera_counterexample() {
        let hair_sleep = PathBuf::from(r"F:\blender\纳西莫夫睡衣_PMX\演示\Hair_Test.vmd");
        let hair_race = PathBuf::from(r"F:\blender\纳西莫夫赛车服_PMX\演示\Hair_Test.vmd");
        if !hair_sleep.is_file() || !hair_race.is_file() {
            return;
        }

        let mut cfg = ChunkingConfig::default();
        cfg.enable_g3_vmd_splitter = true;

        let res_s = chunk_file(&hair_sleep, &cfg).unwrap();
        let res_r = chunk_file(&hair_race, &cfg).unwrap();

        assert_eq!(res_s.strategy, ChunkStrategy::VmdFormatAware);
        assert_eq!(res_r.strategy, ChunkStrategy::VmdFormatAware);
        assert_ne!(res_s.file_hash, res_r.file_hash);
        // Offset 0..50 differs (bytes 42..47), offset 50..end is 100% shared!
        assert_eq!(res_s.refs[0].raw_size, 50);
        assert_ne!(res_s.refs[0].chunk_hash, res_r.refs[0].chunk_hash);
        assert_eq!(res_s.refs[1].chunk_hash, res_r.refs[1].chunk_hash);
        let shared_bytes: u64 = res_s
            .refs
            .iter()
            .zip(res_r.refs.iter())
            .filter(|(a, b)| a.chunk_hash == b.chunk_hash)
            .map(|(a, _)| a.raw_size)
            .sum();
        assert_eq!(shared_bytes, res_s.raw_size - 50);

        // Byte-exact reconstruction verification against original files on disk
        assert_eq!(res_s.verify_and_reconstruct().unwrap(), fs::read(&hair_sleep).unwrap());
        assert_eq!(res_r.verify_and_reconstruct().unwrap(), fs::read(&hair_race).unwrap());

        // Counterexample: Toon_Camera.vmd (same name, same length, different camera track content)
        let cam_sleep = PathBuf::from(r"F:\blender\纳西莫夫睡衣_PMX\演示\Toon_Camera.vmd");
        let cam_race = PathBuf::from(r"F:\blender\纳西莫夫赛车服_PMX\演示\Toon_Camera.vmd");
        if cam_sleep.is_file() && cam_race.is_file() {
            let mut cam_cfg = cfg.clone();
            cam_cfg.g3_vmd_min_size = 0; // force G3 even for tiny ~1 KB camera file
            let cs = chunk_file(&cam_sleep, &cam_cfg).unwrap();
            let cr = chunk_file(&cam_race, &cam_cfg).unwrap();
            assert_eq!(cs.raw_size, cr.raw_size);
            assert_ne!(cs.file_hash, cr.file_hash);
            assert_eq!(cs.verify_and_reconstruct().unwrap(), fs::read(&cam_sleep).unwrap());
            assert_eq!(cr.verify_and_reconstruct().unwrap(), fs::read(&cam_race).unwrap());
        }
    }

    #[test]
    fn stream_chunk_file_matches_chunk_file_for_zstd_and_fastcdc_and_fallback() {
        let cfg = ChunkingConfig::default();
        let tmp_dir = std::env::temp_dir().join(format!("mv-stream-chunk-test-{}", std::process::id()));
        fs::create_dir_all(&tmp_dir).unwrap();

        // 1. Multi-frame Zstd .blend with duplicate frame + skippable + trailing
        let f0 = zstd::bulk::compress(&b"BlendFrameA".repeat(4000), 3).unwrap();
        let f1 = zstd::bulk::compress(&b"BlendFrameB".repeat(4000), 3).unwrap();
        let mut skip = Vec::new();
        skip.extend_from_slice(&0x184D_2A5Eu32.to_le_bytes());
        skip.extend_from_slice(&8u32.to_le_bytes());
        skip.extend_from_slice(b"SEEKIDX!");
        let mut blend = Vec::new();
        blend.extend_from_slice(&f0);
        blend.extend_from_slice(&f1);
        blend.extend_from_slice(&f0);
        blend.extend_from_slice(&skip);
        blend.extend_from_slice(b"TAIL_BYTES");
        let blend_path = tmp_dir.join("multi.blend");
        fs::write(&blend_path, &blend).unwrap();

        let ref_blend = chunk_file(&blend_path, &cfg).unwrap();
        let mut emitted: HashMap<String, Vec<u8>> = HashMap::new();
        let st_blend = stream_chunk_file(&blend_path, &cfg, |h, raw, try_zstd, lvl| {
            let ec = encode_raw_chunk(h.to_string(), raw, try_zstd, lvl)?;
            emitted.insert(h.to_string(), decode_chunk(&ec)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(st_blend.strategy, ref_blend.strategy);
        assert_eq!(st_blend.file_hash, ref_blend.file_hash);
        assert_eq!(st_blend.raw_size, ref_blend.raw_size);
        assert_eq!(st_blend.refs, ref_blend.refs);
        assert_eq!(emitted.len(), ref_blend.unique_chunks.len());
        let rebuilt = reconstruct_bytes(&st_blend.refs, &st_blend.file_hash, st_blend.raw_size, |h| {
            Ok(emitted[h].clone())
        })
        .unwrap();
        assert_eq!(rebuilt, blend);

        // 2. Corrupt Zstd .blend falls back cleanly to FastCDC
        let mut bad_blend = Vec::new();
        bad_blend.extend_from_slice(&f0);
        bad_blend.extend_from_slice(&f1[..f1.len() - 5]);
        let bad_path = tmp_dir.join("corrupt.blend");
        fs::write(&bad_path, &bad_blend).unwrap();
        let ref_bad = chunk_file(&bad_path, &cfg).unwrap();
        let mut emitted_bad: HashMap<String, Vec<u8>> = HashMap::new();
        let st_bad = stream_chunk_file(&bad_path, &cfg, |h, raw, try_zstd, lvl| {
            let ec = encode_raw_chunk(h.to_string(), raw, try_zstd, lvl)?;
            emitted_bad.insert(h.to_string(), decode_chunk(&ec)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(st_bad.strategy, ChunkStrategy::FastCdcZstd);
        assert_eq!(st_bad.fell_back_from, Some(ChunkStrategy::ZstdFrameSplitter));
        assert_eq!(st_bad.file_hash, ref_bad.file_hash);
        assert_eq!(st_bad.refs, ref_bad.refs);

        // 3. Large uncompressed .pmx (~1.3 MiB) FastCDC streaming
        let mut pmx = b"PMX ".to_vec();
        let mut s: u64 = 0x1234_5678_9ABC_DEF0;
        while pmx.len() < 1_300_000 {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            pmx.push((s >> 33) as u8);
        }
        let pmx_path = tmp_dir.join("large.pmx");
        fs::write(&pmx_path, &pmx).unwrap();
        let ref_pmx = chunk_file(&pmx_path, &cfg).unwrap();
        let mut emitted_pmx: HashMap<String, Vec<u8>> = HashMap::new();
        let st_pmx = stream_chunk_file(&pmx_path, &cfg, |h, raw, try_zstd, lvl| {
            let ec = encode_raw_chunk(h.to_string(), raw, try_zstd, lvl)?;
            emitted_pmx.insert(h.to_string(), decode_chunk(&ec)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(st_pmx.strategy, ChunkStrategy::FastCdcZstd);
        assert_eq!(st_pmx.file_hash, ref_pmx.file_hash);
        assert_eq!(st_pmx.refs, ref_pmx.refs);
        let rebuilt_pmx =
            reconstruct_bytes(&st_pmx.refs, &st_pmx.file_hash, st_pmx.raw_size, |h| {
                Ok(emitted_pmx[h].clone())
            })
            .unwrap();
        assert_eq!(rebuilt_pmx, pmx);

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
