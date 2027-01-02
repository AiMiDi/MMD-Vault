use crate::error::{VaultError, VaultResult};
use crate::models::CompressionKind;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const IO_BUF_SIZE: usize = 64 * 1024;
const DEFAULT_ZSTD_LEVEL: i32 = 3;
/// Hard ceiling when verifying pre-compressed Zstd payloads without a known `expected_raw_size`.
/// High enough for multi-GB `.blend` blobs while bounding crafted zstd-bomb streams.
const MAX_UNBOUNDED_ZSTD_VERIFY_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB

const ALREADY_COMPRESSED_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "zip", "7z", "rar", "gz", "zst", "bz2", "xz", "mp4", "mkv",
    "avi", "webm", "ogg", "mp3", "flac", "aac",
];

#[derive(Debug, Clone)]
pub struct StoredBlobInfo {
    pub blake3_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub compression: CompressionKind,
    pub deduplicated: bool,
}

#[derive(Debug, Clone)]
pub struct StoredChunkInfo {
    pub chunk_hash: String,
    pub raw_size: u64,
    pub stored_size: u64,
    pub codec: CompressionKind,
    pub deduplicated: bool,
}

#[derive(Debug, Clone)]
pub struct CasStore {
    vault_root: PathBuf,
    zstd_level: i32,
}

impl CasStore {
    pub fn new(vault_root: impl Into<PathBuf>) -> VaultResult<Self> {
        let vault_root = vault_root.into();
        let store = Self {
            vault_root,
            zstd_level: DEFAULT_ZSTD_LEVEL,
        };
        store.ensure_layout()?;
        Ok(store)
    }

    pub fn with_zstd_level(mut self, level: i32) -> Self {
        self.zstd_level = level;
        self
    }

    pub fn vault_root(&self) -> &Path {
        &self.vault_root
    }

    pub fn objects_dir(&self) -> PathBuf {
        self.vault_root.join("objects")
    }

    pub fn chunks_dir(&self) -> PathBuf {
        self.vault_root.join("chunks")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.vault_root.join("staging")
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.vault_root.join("exports")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.vault_root.join("cache")
    }

    pub fn thumbnails_dir(&self) -> PathBuf {
        self.cache_dir().join("thumbnails")
    }

    pub fn db_path(&self) -> PathBuf {
        self.vault_root.join("vault.db")
    }

    pub fn ensure_layout(&self) -> VaultResult<()> {
        fs::create_dir_all(self.objects_dir())?;
        fs::create_dir_all(self.chunks_dir())?;
        fs::create_dir_all(self.thumbnails_dir())?;
        Ok(())
    }

    /// Computes sharded chunk directory `<vault_root>/chunks/<h[0..2]>/<h[2..4]>`.
    pub fn chunk_shard_dir(&self, hash: &str) -> VaultResult<PathBuf> {
        validate_hash(hash)?;
        Ok(self.chunks_dir().join(&hash[0..2]).join(&hash[2..4]))
    }

    /// Computes exact chunk path `<vault_root>/chunks/<h[0..2]>/<h[2..4]>/<hash>.(zst|raw)`.
    pub fn chunk_path(&self, hash: &str, codec: CompressionKind) -> VaultResult<PathBuf> {
        let dir = self.chunk_shard_dir(hash)?;
        Ok(dir.join(format!("{}.{}", hash, codec.file_ext())))
    }

    /// Finds an existing chunk on disk (checking `.zst` then `.raw`), returning `(path, codec, stored_size)`.
    pub fn locate_existing_chunk(
        &self,
        hash: &str,
    ) -> VaultResult<Option<(PathBuf, CompressionKind, u64)>> {
        for codec in [CompressionKind::Zstd, CompressionKind::None] {
            let path = self.chunk_path(hash, codec)?;
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() {
                    return Ok(Some((path, codec, meta.len())));
                }
            }
        }
        Ok(None)
    }

    /// Stores a chunk's raw bytes into `<vault_root>/chunks/` with optional conditional Zstd level 3.
    /// `try_compress = false` stores the bytes verbatim (used for already-compressed Zstd `.blend` frames).
    pub fn put_chunk(&self, raw_data: &[u8], try_compress: bool) -> VaultResult<StoredChunkInfo> {
        let hash = blake3::hash(raw_data).to_hex().to_string();
        self.put_chunk_with_hash(&hash, raw_data, try_compress)
    }

    /// Verifies BLAKE3(raw_data) == expected_hash before atomically writing chunk to disk.
    pub fn put_chunk_verified(
        &self,
        expected_hash: &str,
        raw_data: &[u8],
        try_compress: bool,
    ) -> VaultResult<StoredChunkInfo> {
        let expected_lower = expected_hash.trim().to_ascii_lowercase();
        validate_hash(&expected_lower)?;
        let actual_hash = blake3::hash(raw_data).to_hex().to_string();
        if actual_hash != expected_lower {
            return Err(VaultError::CorruptChunk {
                hash: expected_lower,
                reason: format!("BLAKE3 mismatch: actual {actual_hash}"),
            });
        }
        self.put_chunk_with_hash(&actual_hash, raw_data, try_compress)
    }

    fn put_chunk_with_hash(
        &self,
        hash: &str,
        raw_data: &[u8],
        try_compress: bool,
    ) -> VaultResult<StoredChunkInfo> {
        let raw_size = raw_data.len() as u64;
        if let Some((_path, codec, stored_size)) = self.locate_existing_chunk(hash)? {
            return Ok(StoredChunkInfo {
                chunk_hash: hash.to_string(),
                raw_size,
                stored_size,
                codec,
                deduplicated: true,
            });
        }

        let shard_dir = self.chunk_shard_dir(hash)?;
        fs::create_dir_all(&shard_dir)?;

        if try_compress && raw_size > 0 && !looks_already_compressed(raw_data) {
            let compressed = zstd::bulk::compress(raw_data, self.zstd_level)?;
            if (compressed.len() as u64) < raw_size {
                let tmp = shard_dir.join(format!(".tmp-chunk-{}-{}.zst", hash, Uuid::new_v4()));
                write_bytes_and_sync(&tmp, &compressed)?;
                let final_path = self.chunk_path(hash, CompressionKind::Zstd)?;
                atomic_commit_temp(&tmp, &final_path)?;
                return Ok(StoredChunkInfo {
                    chunk_hash: hash.to_string(),
                    raw_size,
                    stored_size: compressed.len() as u64,
                    codec: CompressionKind::Zstd,
                    deduplicated: false,
                });
            }
        }

        let tmp = shard_dir.join(format!(".tmp-chunk-{}-{}.raw", hash, Uuid::new_v4()));
        write_bytes_and_sync(&tmp, raw_data)?;
        let final_path = self.chunk_path(hash, CompressionKind::None)?;
        atomic_commit_temp(&tmp, &final_path)?;
        Ok(StoredChunkInfo {
            chunk_hash: hash.to_string(),
            raw_size,
            stored_size: raw_size,
            codec: CompressionKind::None,
            deduplicated: false,
        })
    }

    /// Verifies pre-compressed Zstd chunk bytes by streaming-decompressing into BLAKE3 (bounded RAM,
    /// ZERO re-compression CPU!), checks `expected_hash` & optional `expected_raw_size`, and atomically
    /// writes the verified `.zst` bytes directly into `<vault_root>/chunks/`.
    pub fn put_chunk_precompressed_zstd_verified(
        &self,
        expected_hash: &str,
        zstd_bytes: &[u8],
        expected_raw_size: Option<u64>,
    ) -> VaultResult<StoredChunkInfo> {
        self.put_chunk_precompressed_zstd_verified_capped(
            expected_hash,
            zstd_bytes,
            expected_raw_size,
            None,
        )
    }

    /// Same as `put_chunk_precompressed_zstd_verified`, plus an optional streaming decompression
    /// upper bound (`max_raw_bytes`) enforced mid-loop alongside `expected_raw_size`.
    pub fn put_chunk_precompressed_zstd_verified_capped(
        &self,
        expected_hash: &str,
        zstd_bytes: &[u8],
        expected_raw_size: Option<u64>,
        max_raw_bytes: Option<u64>,
    ) -> VaultResult<StoredChunkInfo> {
        let expected_lower = expected_hash.trim().to_ascii_lowercase();
        validate_hash(&expected_lower)?;
        let raw_size = verify_zstd_stream_blake3(
            zstd_bytes,
            &expected_lower,
            expected_raw_size,
            max_raw_bytes,
            true,
        )?;

        if let Some((_path, codec, stored_size)) = self.locate_existing_chunk(&expected_lower)? {
            return Ok(StoredChunkInfo {
                chunk_hash: expected_lower,
                raw_size,
                stored_size,
                codec,
                deduplicated: true,
            });
        }

        let shard_dir = self.chunk_shard_dir(&expected_lower)?;
        fs::create_dir_all(&shard_dir)?;
        let tmp = shard_dir.join(format!(
            ".tmp-chunk-{}-{}.zst",
            expected_lower,
            Uuid::new_v4()
        ));
        write_bytes_and_sync(&tmp, zstd_bytes)?;
        let final_path = self.chunk_path(&expected_lower, CompressionKind::Zstd)?;
        atomic_commit_temp(&tmp, &final_path)?;

        Ok(StoredChunkInfo {
            chunk_hash: expected_lower,
            raw_size,
            stored_size: zstd_bytes.len() as u64,
            codec: CompressionKind::Zstd,
            deduplicated: false,
        })
    }

    /// Reads the raw on-disk bytes (`.zst` or `.raw`) for a chunk without decompressing, so senders
    /// can transmit already-compressed `.zst` bytes with `X-Vault-Codec: zstd`.
    pub fn read_raw_chunk_on_disk(&self, hash: &str) -> VaultResult<Option<(Vec<u8>, CompressionKind)>> {
        let hash_lower = hash.trim().to_ascii_lowercase();
        if let Some((path, codec, _)) = self.locate_existing_chunk(&hash_lower)? {
            let bytes = fs::read(&path)?;
            Ok(Some((bytes, codec)))
        } else {
            Ok(None)
        }
    }

    /// Reads and decodes a chunk from `<vault_root>/chunks/`, verifying its raw BLAKE3 digest.
    pub fn read_chunk_bytes_verified(
        &self,
        hash: &str,
        codec: Option<CompressionKind>,
    ) -> VaultResult<Vec<u8>> {
        let hash_lower = hash.trim().to_ascii_lowercase();
        let (path, resolved_codec) = if let Some(c) = codec {
            let p = self.chunk_path(&hash_lower, c)?;
            if p.is_file() {
                (p, c)
            } else {
                return Err(VaultError::CorruptChunk {
                    hash: hash_lower,
                    reason: format!("Chunk file missing at {}", p.display()),
                });
            }
        } else if let Some((p, c, _)) = self.locate_existing_chunk(&hash_lower)? {
            (p, c)
        } else {
            return Err(VaultError::CorruptChunk {
                hash: hash_lower.clone(),
                reason: "Chunk file missing from CAS".to_string(),
            });
        };

        let file = File::open(&path)?;
        let mut out = Vec::new();
        match resolved_codec {
            CompressionKind::Zstd => {
                let mut decoder =
                    zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, file))?;
                decoder.read_to_end(&mut out)?;
            }
            CompressionKind::None => {
                let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                reader.read_to_end(&mut out)?;
            }
        }
        let actual = blake3::hash(&out).to_hex().to_string();
        if actual != hash_lower {
            return Err(VaultError::CorruptChunk {
                hash: hash_lower,
                reason: format!("Chunk integrity mismatch: actual {actual}"),
            });
        }
        Ok(out)
    }

    /// Removes a chunk file from disk if present, returning bytes freed and pruning empty shard dirs.
    pub fn remove_chunk_file(&self, hash: &str) -> VaultResult<u64> {
        let mut freed = 0u64;
        for codec in [CompressionKind::Zstd, CompressionKind::None] {
            let path = self.chunk_path(hash, codec)?;
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() {
                    if fs::remove_file(&path).is_ok() {
                        freed += meta.len();
                    }
                }
            }
        }
        if let Ok(shard_dir) = self.chunk_shard_dir(hash) {
            prune_empty_shard_dirs(&shard_dir, &self.chunks_dir());
        }
        Ok(freed)
    }

    /// Computes sharded directory `<vault_root>/objects/<h[0..2]>/<h[2..4]>`.
    pub fn shard_dir(&self, hash: &str) -> VaultResult<PathBuf> {
        validate_hash(hash)?;
        Ok(self.objects_dir().join(&hash[0..2]).join(&hash[2..4]))
    }

    /// Computes exact blob path `<vault_root>/objects/<h[0..2]>/<h[2..4]>/<hash>.(zst|raw)`.
    pub fn blob_path(&self, hash: &str, compression: CompressionKind) -> VaultResult<PathBuf> {
        let dir = self.shard_dir(hash)?;
        Ok(dir.join(format!("{}.{}", hash, compression.file_ext())))
    }

    /// Finds an existing blob on disk (checking `.zst` then `.raw`), returning `(path, compression, stored_size)`.
    pub fn locate_existing_blob(&self, hash: &str) -> VaultResult<Option<(PathBuf, CompressionKind, u64)>> {
        for comp in [CompressionKind::Zstd, CompressionKind::None] {
            let path = self.blob_path(hash, comp)?;
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() {
                    return Ok(Some((path, comp, meta.len())));
                }
            }
        }
        Ok(None)
    }

    /// Computes hex-encoded BLAKE3 digest of an in-memory byte slice.
    pub fn hash_bytes(data: &[u8]) -> String {
        blake3::hash(data).to_hex().to_string()
    }

    /// Streaming BLAKE3 hash of a file on disk without loading it into RAM.
    pub fn hash_file(path: &Path) -> VaultResult<(String, u64)> {
        let file = File::open(path)?;
        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
        let mut hasher = blake3::Hasher::new();
        let mut buf = [0u8; IO_BUF_SIZE];
        let mut total = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            total += n as u64;
        }
        Ok((hasher.finalize().to_hex().to_string(), total))
    }

    /// Determines whether a file extension should skip zstd compression.
    pub fn should_skip_compression(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| ALREADY_COMPRESSED_EXTS.contains(&e.to_ascii_lowercase().as_str()))
            .unwrap_or(false)
    }

    /// Stores a file from disk into CAS using streaming BLAKE3 + conditional Zstd compression
    /// and atomic temp-file-and-rename.
    pub fn put_file(&self, source_path: &Path) -> VaultResult<StoredBlobInfo> {
        let (hash, raw_size) = Self::hash_file(source_path)?;

        // Exact deduplication check: if blob already exists in CAS, skip compression & write!
        if let Some((_existing_path, comp, stored_size)) = self.locate_existing_blob(&hash)? {
            return Ok(StoredBlobInfo {
                blake3_hash: hash,
                raw_size,
                stored_size,
                compression: comp,
                deduplicated: true,
            });
        }

        let shard_dir = self.shard_dir(&hash)?;
        fs::create_dir_all(&shard_dir)?;

        let skip_zstd = raw_size == 0 || Self::should_skip_compression(source_path);
        if skip_zstd {
            let final_path = self.blob_path(&hash, CompressionKind::None)?;
            let stored_size = self.write_raw_atomic(source_path, &shard_dir, &final_path)?;
            return Ok(StoredBlobInfo {
                blake3_hash: hash,
                raw_size,
                stored_size,
                compression: CompressionKind::None,
                deduplicated: false,
            });
        }

        // Try zstd streaming compression to a temp file in the same shard dir.
        let tmp_zst = shard_dir.join(format!(".tmp-{}-{}.zst", hash, Uuid::new_v4()));
        let compressed_size = match self.compress_to_temp(source_path, &tmp_zst) {
            Ok(size) => size,
            Err(err) => {
                let _ = fs::remove_file(&tmp_zst);
                return Err(err);
            }
        };

        // Only keep compressed blob if it is strictly smaller than raw!
        if compressed_size < raw_size {
            let final_path = self.blob_path(&hash, CompressionKind::Zstd)?;
            atomic_commit_temp(&tmp_zst, &final_path)?;
            Ok(StoredBlobInfo {
                blake3_hash: hash,
                raw_size,
                stored_size: compressed_size,
                compression: CompressionKind::Zstd,
                deduplicated: false,
            })
        } else {
            let _ = fs::remove_file(&tmp_zst);
            let final_path = self.blob_path(&hash, CompressionKind::None)?;
            let stored_size = self.write_raw_atomic(source_path, &shard_dir, &final_path)?;
            Ok(StoredBlobInfo {
                blake3_hash: hash,
                raw_size,
                stored_size,
                compression: CompressionKind::None,
                deduplicated: false,
            })
        }
    }

    /// Stores raw bytes directly into CAS (useful for tests or synthetic blobs).
    pub fn put_bytes(&self, data: &[u8], file_name_hint: Option<&str>) -> VaultResult<StoredBlobInfo> {
        let hash = blake3::hash(data).to_hex().to_string();
        let raw_size = data.len() as u64;

        if let Some((_path, comp, stored_size)) = self.locate_existing_blob(&hash)? {
            return Ok(StoredBlobInfo {
                blake3_hash: hash,
                raw_size,
                stored_size,
                compression: comp,
                deduplicated: true,
            });
        }

        let shard_dir = self.shard_dir(&hash)?;
        fs::create_dir_all(&shard_dir)?;

        let skip_zstd = raw_size == 0
            || file_name_hint
                .map(|name| Self::should_skip_compression(Path::new(name)))
                .unwrap_or(false);

        if !skip_zstd {
            let compressed = zstd::bulk::compress(data, self.zstd_level)?;
            if (compressed.len() as u64) < raw_size {
                let tmp = shard_dir.join(format!(".tmp-{}-{}.zst", hash, Uuid::new_v4()));
                write_bytes_and_sync(&tmp, &compressed)?;
                let final_path = self.blob_path(&hash, CompressionKind::Zstd)?;
                atomic_commit_temp(&tmp, &final_path)?;
                return Ok(StoredBlobInfo {
                    blake3_hash: hash,
                    raw_size,
                    stored_size: compressed.len() as u64,
                    compression: CompressionKind::Zstd,
                    deduplicated: false,
                });
            }
        }

        let tmp = shard_dir.join(format!(".tmp-{}-{}.raw", hash, Uuid::new_v4()));
        write_bytes_and_sync(&tmp, data)?;
        let final_path = self.blob_path(&hash, CompressionKind::None)?;
        atomic_commit_temp(&tmp, &final_path)?;
        Ok(StoredBlobInfo {
            blake3_hash: hash,
            raw_size,
            stored_size: raw_size,
            compression: CompressionKind::None,
            deduplicated: false,
        })
    }

    /// Stores raw bytes into CAS after verifying their BLAKE3 digest equals `expected_hash`.
    /// Sniffs already-compressed magic headers (PNG/JPEG/WebP/ZIP/Zstd/Gzip) to avoid wasted CPU.
    pub fn put_bytes_verified(&self, expected_hash: &str, data: &[u8]) -> VaultResult<StoredBlobInfo> {
        let expected_lower = expected_hash.trim().to_ascii_lowercase();
        validate_hash(&expected_lower)?;
        let actual_hash = blake3::hash(data).to_hex().to_string();
        if actual_hash != expected_lower {
            return Err(VaultError::IntegrityMismatch {
                hash: expected_lower,
                actual: actual_hash,
            });
        }
        let raw_size = data.len() as u64;

        if let Some((_path, comp, stored_size)) = self.locate_existing_blob(&actual_hash)? {
            return Ok(StoredBlobInfo {
                blake3_hash: actual_hash,
                raw_size,
                stored_size,
                compression: comp,
                deduplicated: true,
            });
        }

        let shard_dir = self.shard_dir(&actual_hash)?;
        fs::create_dir_all(&shard_dir)?;

        let skip_zstd = raw_size == 0 || looks_already_compressed(data);
        if !skip_zstd {
            let compressed = zstd::bulk::compress(data, self.zstd_level)?;
            if (compressed.len() as u64) < raw_size {
                let tmp = shard_dir.join(format!(".tmp-{}-{}.zst", actual_hash, Uuid::new_v4()));
                write_bytes_and_sync(&tmp, &compressed)?;
                let final_path = self.blob_path(&actual_hash, CompressionKind::Zstd)?;
                atomic_commit_temp(&tmp, &final_path)?;
                return Ok(StoredBlobInfo {
                    blake3_hash: actual_hash,
                    raw_size,
                    stored_size: compressed.len() as u64,
                    compression: CompressionKind::Zstd,
                    deduplicated: false,
                });
            }
        }

        let tmp = shard_dir.join(format!(".tmp-{}-{}.raw", actual_hash, Uuid::new_v4()));
        write_bytes_and_sync(&tmp, data)?;
        let final_path = self.blob_path(&actual_hash, CompressionKind::None)?;
        atomic_commit_temp(&tmp, &final_path)?;
        Ok(StoredBlobInfo {
            blake3_hash: actual_hash,
            raw_size,
            stored_size: raw_size,
            compression: CompressionKind::None,
            deduplicated: false,
        })
    }

    /// Verifies pre-compressed Zstd blob bytes by streaming-decompressing into BLAKE3 (bounded RAM,
    /// ZERO re-compression CPU!), checks `expected_hash` & optional `expected_raw_size`, and atomically
    /// writes the verified `.zst` bytes directly into `<vault_root>/objects/`.
    pub fn put_blob_precompressed_zstd_verified(
        &self,
        expected_hash: &str,
        zstd_bytes: &[u8],
        expected_raw_size: Option<u64>,
    ) -> VaultResult<StoredBlobInfo> {
        let expected_lower = expected_hash.trim().to_ascii_lowercase();
        validate_hash(&expected_lower)?;
        let raw_size =
            verify_zstd_stream_blake3(zstd_bytes, &expected_lower, expected_raw_size, None, false)?;

        if let Some((_path, comp, stored_size)) = self.locate_existing_blob(&expected_lower)? {
            return Ok(StoredBlobInfo {
                blake3_hash: expected_lower,
                raw_size,
                stored_size,
                compression: comp,
                deduplicated: true,
            });
        }

        let shard_dir = self.shard_dir(&expected_lower)?;
        fs::create_dir_all(&shard_dir)?;
        let tmp = shard_dir.join(format!(".tmp-{}-{}.zst", expected_lower, Uuid::new_v4()));
        write_bytes_and_sync(&tmp, zstd_bytes)?;
        let final_path = self.blob_path(&expected_lower, CompressionKind::Zstd)?;
        atomic_commit_temp(&tmp, &final_path)?;

        Ok(StoredBlobInfo {
            blake3_hash: expected_lower,
            raw_size,
            stored_size: zstd_bytes.len() as u64,
            compression: CompressionKind::Zstd,
            deduplicated: false,
        })
    }

    /// Verifies a staged temp file on disk and stores it into CAS using streaming I/O (bounded 64 KiB
    /// buffer, NEVER `zstd::bulk::compress` or `fs::read` on whole blobs!).
    /// - If `precompressed_zstd == true`: validates Zstd magic, stream-decompresses into BLAKE3,
    ///   checks `expected_hash` & optional `expected_raw_size`, deduplicates, and copies into `.zst`.
    /// - If `precompressed_zstd == false`: streams raw file into BLAKE3 while sniffing the leading
    ///   magic bytes, checks `expected_hash` & optional `expected_raw_size`, deduplicates, and either
    ///   stores raw or stream-compresses with Zstd level `self.zstd_level` (keeping whichever is smaller).
    /// Leaves `source_path` untouched so callers control temp-file cleanup.
    pub fn put_blob_file_verified(
        &self,
        expected_hash: &str,
        source_path: &Path,
        precompressed_zstd: bool,
        expected_raw_size: Option<u64>,
    ) -> VaultResult<StoredBlobInfo> {
        self.put_blob_file_verified_capped(
            expected_hash,
            source_path,
            precompressed_zstd,
            expected_raw_size,
            None,
        )
    }

    /// Same as `put_blob_file_verified`, plus an optional streaming decompression upper bound
    /// (`max_raw_bytes`) enforced mid-loop alongside `expected_raw_size`. Falls back to
    /// `MAX_UNBOUNDED_ZSTD_VERIFY_BYTES` only when both `expected_raw_size` and `max_raw_bytes`
    /// are `None`.
    pub fn put_blob_file_verified_capped(
        &self,
        expected_hash: &str,
        source_path: &Path,
        precompressed_zstd: bool,
        expected_raw_size: Option<u64>,
        max_raw_bytes: Option<u64>,
    ) -> VaultResult<StoredBlobInfo> {
        let expected_lower = expected_hash.trim().to_ascii_lowercase();
        validate_hash(&expected_lower)?;

        if precompressed_zstd {
            let raw_size = verify_zstd_file_blake3(
                source_path,
                &expected_lower,
                expected_raw_size,
                max_raw_bytes,
                false,
            )?;

            if let Some((_path, comp, stored_size)) = self.locate_existing_blob(&expected_lower)? {
                return Ok(StoredBlobInfo {
                    blake3_hash: expected_lower,
                    raw_size,
                    stored_size,
                    compression: comp,
                    deduplicated: true,
                });
            }

            let shard_dir = self.shard_dir(&expected_lower)?;
            fs::create_dir_all(&shard_dir)?;
            let final_path = self.blob_path(&expected_lower, CompressionKind::Zstd)?;
            let stored_size = self.write_raw_atomic(source_path, &shard_dir, &final_path)?;
            return Ok(StoredBlobInfo {
                blake3_hash: expected_lower,
                raw_size,
                stored_size,
                compression: CompressionKind::Zstd,
                deduplicated: false,
            });
        }

        // Single streaming pass over raw temp file: compute BLAKE3, raw_size, and sniff magic header.
        let (actual_hash, raw_size, head_len, head_bytes) = hash_file_with_head(source_path)?;
        if let Some(exp_len) = expected_raw_size {
            if raw_size != exp_len {
                return Err(VaultError::InvalidArgument(format!(
                    "Raw blob size mismatch: expected {exp_len}, got {raw_size}"
                )));
            }
        }
        if actual_hash != expected_lower {
            return Err(VaultError::IntegrityMismatch {
                hash: expected_lower,
                actual: actual_hash,
            });
        }

        if let Some((_path, comp, stored_size)) = self.locate_existing_blob(&actual_hash)? {
            return Ok(StoredBlobInfo {
                blake3_hash: actual_hash,
                raw_size,
                stored_size,
                compression: comp,
                deduplicated: true,
            });
        }

        let shard_dir = self.shard_dir(&actual_hash)?;
        fs::create_dir_all(&shard_dir)?;

        let skip_zstd = raw_size == 0 || looks_already_compressed(&head_bytes[..head_len]);
        if !skip_zstd {
            let tmp_zst = shard_dir.join(format!(".tmp-{}-{}.zst", actual_hash, Uuid::new_v4()));
            let compressed_size = match self.compress_to_temp(source_path, &tmp_zst) {
                Ok(size) => size,
                Err(err) => {
                    let _ = fs::remove_file(&tmp_zst);
                    return Err(err);
                }
            };
            if compressed_size < raw_size {
                let final_path = self.blob_path(&actual_hash, CompressionKind::Zstd)?;
                atomic_commit_temp(&tmp_zst, &final_path)?;
                return Ok(StoredBlobInfo {
                    blake3_hash: actual_hash,
                    raw_size,
                    stored_size: compressed_size,
                    compression: CompressionKind::Zstd,
                    deduplicated: false,
                });
            }
            let _ = fs::remove_file(&tmp_zst);
        }

        let final_path = self.blob_path(&actual_hash, CompressionKind::None)?;
        let stored_size = self.write_raw_atomic(source_path, &shard_dir, &final_path)?;
        Ok(StoredBlobInfo {
            blake3_hash: actual_hash,
            raw_size,
            stored_size,
            compression: CompressionKind::None,
            deduplicated: false,
        })
    }

    /// Reads the raw on-disk bytes (`.zst` or `.raw`) for a whole blob without decompressing.
    pub fn read_raw_blob_on_disk(&self, hash: &str) -> VaultResult<Option<(Vec<u8>, CompressionKind)>> {
        let hash_lower = hash.trim().to_ascii_lowercase();
        if let Some((path, comp, _)) = self.locate_existing_blob(&hash_lower)? {
            let bytes = fs::read(&path)?;
            Ok(Some((bytes, comp)))
        } else {
            Ok(None)
        }
    }

    /// Reads and decompresses a blob into memory (e.g. for PMX binary diffing or texture preview serving).
    pub fn read_blob_bytes(&self, hash: &str, compression: Option<CompressionKind>) -> VaultResult<Vec<u8>> {
        let (path, comp) = self.resolve_blob_location(hash, compression)?;
        let file = File::open(&path)?;
        let mut out = Vec::new();
        match comp {
            CompressionKind::Zstd => {
                let mut decoder = zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, file))?;
                decoder.read_to_end(&mut out)?;
            }
            CompressionKind::None => {
                let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                reader.read_to_end(&mut out)?;
            }
        }
        Ok(out)
    }

    /// Streams a blob out of CAS to `dest_path`, verifying BLAKE3 integrity on the fly,
    /// using atomic temp-file-and-rename so destination files are never left partially written.
    pub fn extract_blob_to_file(
        &self,
        hash: &str,
        compression: Option<CompressionKind>,
        dest_path: &Path,
    ) -> VaultResult<u64> {
        let (src_path, comp) = self.resolve_blob_location(hash, compression)?;
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let parent = dest_path.parent().unwrap_or_else(|| Path::new("."));
        let tmp_dest = parent.join(format!(
            ".restore-tmp-{}-{}",
            Uuid::new_v4(),
            dest_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
        ));

        let write_result = (|| -> VaultResult<(String, u64)> {
            let src_file = File::open(&src_path)?;
            let mut out_file = BufWriter::with_capacity(IO_BUF_SIZE, File::create(&tmp_dest)?);
            let mut hasher = blake3::Hasher::new();
            let mut buf = [0u8; IO_BUF_SIZE];
            let mut total = 0u64;

            match comp {
                CompressionKind::Zstd => {
                    let mut decoder =
                        zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, src_file))?;
                    loop {
                        let n = decoder.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&buf[..n]);
                        out_file.write_all(&buf[..n])?;
                        total += n as u64;
                    }
                }
                CompressionKind::None => {
                    let mut reader = BufReader::with_capacity(IO_BUF_SIZE, src_file);
                    loop {
                        let n = reader.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&buf[..n]);
                        out_file.write_all(&buf[..n])?;
                        total += n as u64;
                    }
                }
            }

            out_file.flush()?;
            out_file.get_ref().sync_all()?;
            Ok((hasher.finalize().to_hex().to_string(), total))
        })();

        match write_result {
            Ok((actual_hash, total_bytes)) => {
                if actual_hash != hash {
                    let _ = fs::remove_file(&tmp_dest);
                    return Err(VaultError::IntegrityMismatch {
                        hash: hash.to_string(),
                        actual: actual_hash,
                    });
                }
                replace_file_atomic(&tmp_dest, dest_path)?;
                Ok(total_bytes)
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_dest);
                Err(err)
            }
        }
    }

    /// Re-hashes a blob on disk (streaming through zstd decoder if compressed) to verify integrity.
    pub fn verify_blob(&self, hash: &str, compression: CompressionKind) -> VaultResult<u64> {
        let path = self.blob_path(hash, compression)?;
        if !path.exists() {
            return Err(VaultError::BlobMissing {
                hash: hash.to_string(),
                path,
            });
        }
        let file = File::open(&path)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = [0u8; IO_BUF_SIZE];
        let mut total = 0u64;

        match compression {
            CompressionKind::Zstd => {
                let mut decoder =
                    zstd::stream::read::Decoder::new(BufReader::with_capacity(IO_BUF_SIZE, file))?;
                loop {
                    let n = decoder.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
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
                    total += n as u64;
                }
            }
        }

        let actual = hasher.finalize().to_hex().to_string();
        if actual != hash {
            return Err(VaultError::IntegrityMismatch {
                hash: hash.to_string(),
                actual,
            });
        }
        Ok(total)
    }

    /// Removes a blob file from disk (used by garbage collection).
    pub fn delete_blob_file(&self, hash: &str, compression: CompressionKind) -> VaultResult<bool> {
        let path = self.blob_path(hash, compression)?;
        if path.exists() {
            fs::remove_file(&path)?;
            if let Ok(shard_dir) = self.shard_dir(hash) {
                prune_empty_shard_dirs(&shard_dir, &self.objects_dir());
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Removes any `.zst` and/or `.raw` blob files for `hash` on disk, returning actual bytes freed
    /// and pruning now-empty shard subdirectories.
    pub fn remove_blob_files(&self, hash: &str) -> VaultResult<u64> {
        let mut freed = 0u64;
        for comp in [CompressionKind::Zstd, CompressionKind::None] {
            let path = self.blob_path(hash, comp)?;
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() {
                    if fs::remove_file(&path).is_ok() {
                        freed += meta.len();
                    }
                }
            }
        }
        if let Ok(shard_dir) = self.shard_dir(hash) {
            prune_empty_shard_dirs(&shard_dir, &self.objects_dir());
        }
        Ok(freed)
    }

    fn resolve_blob_location(
        &self,
        hash: &str,
        compression: Option<CompressionKind>,
    ) -> VaultResult<(PathBuf, CompressionKind)> {
        if let Some(comp) = compression {
            let path = self.blob_path(hash, comp)?;
            if path.exists() {
                return Ok((path, comp));
            }
            return Err(VaultError::BlobMissing {
                hash: hash.to_string(),
                path,
            });
        }
        if let Some((path, comp, _)) = self.locate_existing_blob(hash)? {
            Ok((path, comp))
        } else {
            let expected = self.blob_path(hash, CompressionKind::Zstd)?;
            Err(VaultError::BlobMissing {
                hash: hash.to_string(),
                path: expected,
            })
        }
    }

    fn compress_to_temp(&self, source_path: &Path, tmp_path: &Path) -> VaultResult<u64> {
        let src = File::open(source_path)?;
        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, src);
        let dst = File::create(tmp_path)?;
        let mut encoder = zstd::stream::write::Encoder::new(dst, self.zstd_level)?;
        io::copy(&mut reader, &mut encoder)?;
        let dst_file = encoder.finish()?;
        dst_file.sync_all()?;
        Ok(fs::metadata(tmp_path)?.len())
    }

    fn write_raw_atomic(
        &self,
        source_path: &Path,
        shard_dir: &Path,
        final_path: &Path,
    ) -> VaultResult<u64> {
        let tmp = shard_dir.join(format!(".tmp-{}.raw", Uuid::new_v4()));
        let res = (|| -> VaultResult<u64> {
            let src = File::open(source_path)?;
            let mut reader = BufReader::with_capacity(IO_BUF_SIZE, src);
            let dst = File::create(&tmp)?;
            let mut writer = BufWriter::with_capacity(IO_BUF_SIZE, dst);
            let copied = io::copy(&mut reader, &mut writer)?;
            writer.flush()?;
            writer.get_ref().sync_all()?;
            Ok(copied)
        })();
        match res {
            Ok(copied) => {
                atomic_commit_temp(&tmp, final_path)?;
                Ok(copied)
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(err)
            }
        }
    }
}

fn looks_already_compressed(data: &[u8]) -> bool {
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return true;
    }
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return true;
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return true;
    }
    if data.len() >= 4 && (&data[0..4] == b"PK\x03\x04" || &data[0..4] == b"\x28\xB5\x2F\xFD") {
        return true;
    }
    if data.len() >= 2 && &data[0..2] == b"\x1F\x8B" {
        return true;
    }
    false
}

fn prune_empty_shard_dirs(shard_dir: &Path, stop_root: &Path) {
    let mut cur = shard_dir.to_path_buf();
    for _ in 0..2 {
        if cur == stop_root || !cur.starts_with(stop_root) {
            break;
        }
        if fs::remove_dir(&cur).is_err() {
            break;
        }
        match cur.parent() {
            Some(p) => cur = p.to_path_buf(),
            None => break,
        }
    }
}

fn validate_hash(hash: &str) -> VaultResult<()> {
    if hash.len() < 4 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid BLAKE3 hash: {hash}"
        )));
    }
    Ok(())
}

fn write_bytes_and_sync(path: &Path, data: &[u8]) -> VaultResult<()> {
    let mut file = File::create(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

/// Atomically moves `tmp_path` to `final_path` for content-addressed blobs.
/// If `final_path` already exists (e.g. concurrent identical write), cleans up `tmp_path` and succeeds.
fn atomic_commit_temp(tmp_path: &Path, final_path: &Path) -> VaultResult<()> {
    if final_path.exists() {
        let _ = fs::remove_file(tmp_path);
        return Ok(());
    }
    match fs::rename(tmp_path, final_path) {
        Ok(()) => Ok(()),
        Err(err) => {
            if final_path.exists() {
                let _ = fs::remove_file(tmp_path);
                Ok(())
            } else {
                let _ = fs::remove_file(tmp_path);
                Err(VaultError::Io(err))
            }
        }
    }
}

/// Replaces `dest_path` with `tmp_path` safely on Windows (where `rename` fails if destination exists).
fn replace_file_atomic(tmp_path: &Path, dest_path: &Path) -> VaultResult<()> {
    if dest_path.exists() {
        // Move old file out of the way briefly so we can roll back if rename fails
        let backup_tmp = dest_path.with_extension(format!("old-{}", Uuid::new_v4()));
        fs::rename(dest_path, &backup_tmp)?;
        match fs::rename(tmp_path, dest_path) {
            Ok(()) => {
                let _ = fs::remove_file(&backup_tmp);
                Ok(())
            }
            Err(err) => {
                let _ = fs::rename(&backup_tmp, dest_path);
                let _ = fs::remove_file(tmp_path);
                Err(VaultError::Io(err))
            }
        }
    } else {
        fs::rename(tmp_path, dest_path)?;
        Ok(())
    }
}

/// Stream-decompresses pre-compressed Zstd bytes into a BLAKE3 hasher (bounded 64 KiB buffer)
/// and verifies both raw size (if provided) and exact BLAKE3 match against `expected_lower`.
fn verify_zstd_stream_blake3(
    zstd_bytes: &[u8],
    expected_lower: &str,
    expected_raw_size: Option<u64>,
    max_raw_bytes: Option<u64>,
    as_chunk: bool,
) -> VaultResult<u64> {
    if zstd_bytes.len() < 4 || &zstd_bytes[0..4] != b"\x28\xB5\x2F\xFD" {
        let msg = "Invalid Zstd frame magic header for X-Vault-Codec: zstd payload".to_string();
        return Err(if as_chunk {
            VaultError::CorruptChunk {
                hash: expected_lower.to_string(),
                reason: msg,
            }
        } else {
            VaultError::InvalidArgument(msg)
        });
    }
    verify_zstd_reader_blake3(
        io::Cursor::new(zstd_bytes),
        expected_lower,
        expected_raw_size,
        max_raw_bytes,
        as_chunk,
    )
}

fn verify_zstd_file_blake3(
    path: &Path,
    expected_lower: &str,
    expected_raw_size: Option<u64>,
    max_raw_bytes: Option<u64>,
    as_chunk: bool,
) -> VaultResult<u64> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    let n = file.read(&mut magic)?;
    if n < 4 || &magic != b"\x28\xB5\x2F\xFD" {
        let msg = "Invalid Zstd frame magic header for X-Vault-Codec: zstd payload".to_string();
        return Err(if as_chunk {
            VaultError::CorruptChunk {
                hash: expected_lower.to_string(),
                reason: msg,
            }
        } else {
            VaultError::InvalidArgument(msg)
        });
    }
    let chained = io::Cursor::new(magic).chain(BufReader::with_capacity(IO_BUF_SIZE, file));
    verify_zstd_reader_blake3(chained, expected_lower, expected_raw_size, max_raw_bytes, as_chunk)
}

fn compute_effective_zstd_max_raw(
    expected_raw_size: Option<u64>,
    max_raw_bytes: Option<u64>,
) -> u64 {
    [expected_raw_size, max_raw_bytes]
        .into_iter()
        .flatten()
        .reduce(u64::min)
        .unwrap_or(MAX_UNBOUNDED_ZSTD_VERIFY_BYTES)
}

fn verify_zstd_reader_blake3<R: Read>(
    reader: R,
    expected_lower: &str,
    expected_raw_size: Option<u64>,
    max_raw_bytes: Option<u64>,
    as_chunk: bool,
) -> VaultResult<u64> {
    let mut decoder = zstd::stream::read::Decoder::new(reader).map_err(|e| {
        let msg = format!("Failed to initialize Zstd decoder: {e}");
        if as_chunk {
            VaultError::CorruptChunk {
                hash: expected_lower.to_string(),
                reason: msg,
            }
        } else {
            VaultError::InvalidArgument(msg)
        }
    })?;

    let effective_max_raw = compute_effective_zstd_max_raw(expected_raw_size, max_raw_bytes);
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; IO_BUF_SIZE];
    let mut raw_size: u64 = 0;

    loop {
        let n = decoder.read(&mut buf).map_err(|e| {
            let msg = format!("Corrupted Zstd payload stream: {e}");
            if as_chunk {
                VaultError::CorruptChunk {
                    hash: expected_lower.to_string(),
                    reason: msg,
                }
            } else {
                VaultError::InvalidArgument(msg)
            }
        })?;
        if n == 0 {
            break;
        }
        raw_size = raw_size.saturating_add(n as u64);
        if raw_size > effective_max_raw {
            return Err(if as_chunk {
                VaultError::CorruptChunk {
                    hash: expected_lower.to_string(),
                    reason: format!(
                        "Zstd decompressed size exceeded limit ({effective_max_raw} bytes) before EOF"
                    ),
                }
            } else {
                VaultError::IntegrityMismatch {
                    hash: expected_lower.to_string(),
                    actual: format!("decompressed-size-exceeded>{effective_max_raw}"),
                }
            });
        }
        hasher.update(&buf[..n]);
    }

    if let Some(exp_len) = expected_raw_size {
        if raw_size != exp_len {
            let msg = format!("Decompressed raw size mismatch: expected {exp_len}, got {raw_size}");
            return Err(if as_chunk {
                VaultError::CorruptChunk {
                    hash: expected_lower.to_string(),
                    reason: msg,
                }
            } else {
                VaultError::InvalidArgument(msg)
            });
        }
    }

    let actual_hash = hasher.finalize().to_hex().to_string();
    if actual_hash != expected_lower {
        return Err(if as_chunk {
            VaultError::CorruptChunk {
                hash: expected_lower.to_string(),
                reason: format!("BLAKE3 mismatch after Zstd decode: actual {actual_hash}"),
            }
        } else {
            VaultError::IntegrityMismatch {
                hash: expected_lower.to_string(),
                actual: actual_hash,
            }
        });
    }

    Ok(raw_size)
}

fn hash_file_with_head(path: &Path) -> VaultResult<(String, u64, usize, [u8; 16])> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; IO_BUF_SIZE];
    let mut total = 0u64;
    let mut head = [0u8; 16];
    let mut head_len = 0usize;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if head_len < head.len() {
            let take = (head.len() - head_len).min(n);
            head[head_len..head_len + take].copy_from_slice(&buf[..take]);
            head_len += take;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hasher.finalize().to_hex().to_string(), total, head_len, head))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    struct CountingReader<R> {
        inner: R,
        bytes_read: usize,
    }

    impl<R: Read> Read for CountingReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.bytes_read += n;
            Ok(n)
        }
    }

    #[test]
    fn verify_zstd_aborts_mid_loop_when_exceeding_expected_raw_size() {
        let tmp = TempDir::new().unwrap();
        let cas = CasStore::new(tmp.path().join("vault")).unwrap();

        // 16 MiB repetitive payload compresses tiny as a zstd stream
        let big_zeros = vec![0u8; 16 * 1024 * 1024];
        let zst_bytes = zstd::stream::encode_all(io::Cursor::new(&big_zeros), 1).unwrap();
        let big_hash = CasStore::hash_bytes(&big_zeros);
        let fake_small_hash = CasStore::hash_bytes(&big_zeros[..1024]);

        // Mid-loop abort on `expected_raw_size = Some(1024)` via `put_blob_precompressed_zstd_verified`
        let err = cas
            .put_blob_precompressed_zstd_verified(&fake_small_hash, &zst_bytes, Some(1024))
            .unwrap_err();
        match err {
            VaultError::IntegrityMismatch { hash, actual } => {
                assert_eq!(hash, fake_small_hash);
                assert_eq!(actual, "decompressed-size-exceeded>1024");
            }
            other => panic!("expected IntegrityMismatch, got {other:?}"),
        }
        assert!(cas.locate_existing_blob(&fake_small_hash).unwrap().is_none());

        // Mid-loop abort via `put_blob_file_verified`
        let tmp_zst = tmp.path().join("bomb.zst");
        fs::write(&tmp_zst, &zst_bytes).unwrap();
        let err_file = cas
            .put_blob_file_verified(&fake_small_hash, &tmp_zst, true, Some(1024))
            .unwrap_err();
        assert!(matches!(
            err_file,
            VaultError::IntegrityMismatch { ref actual, .. } if actual == "decompressed-size-exceeded>1024"
        ));

        // Prove the reader stops well before EOF on a multi-frame stream larger than zstd's buffer
        let mut multi_frame = Vec::new();
        let mut rng_state: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..8 {
            let mut frame_raw = vec![0u8; 64 * 1024];
            for b in &mut frame_raw {
                rng_state ^= rng_state << 13;
                rng_state ^= rng_state >> 7;
                rng_state ^= rng_state << 17;
                *b = (rng_state & 0xFF) as u8;
            }
            let frame_zst = zstd::stream::encode_all(io::Cursor::new(&frame_raw), 1).unwrap();
            multi_frame.extend_from_slice(&frame_zst);
        }
        let small_limit = 64u64;
        let mut counting = CountingReader {
            inner: io::Cursor::new(&multi_frame),
            bytes_read: 0,
        };
        let err_stream = verify_zstd_reader_blake3(
            &mut counting,
            &fake_small_hash,
            Some(small_limit),
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(
            err_stream,
            VaultError::IntegrityMismatch { ref actual, .. } if actual == "decompressed-size-exceeded>64"
        ));
        assert!(
            counting.bytes_read > 0 && counting.bytes_read < multi_frame.len(),
            "expected early stop before draining {} bytes, read {}",
            multi_frame.len(),
            counting.bytes_read
        );

        // `max_raw_bytes` also bounds calls when `expected_raw_size` is None
        let err_cap = cas
            .put_blob_file_verified_capped(&big_hash, &tmp_zst, true, None, Some(2048))
            .unwrap_err();
        assert!(matches!(
            err_cap,
            VaultError::IntegrityMismatch { ref actual, .. } if actual == "decompressed-size-exceeded>2048"
        ));

        // Exact `expected_raw_size = Some(0)` rejects a 1-byte zstd stream and accepts empty zstd
        let empty_hash = CasStore::hash_bytes(b"");
        let one_byte_zst = zstd::stream::encode_all(io::Cursor::new(b"x"), 1).unwrap();
        let err_zero = cas
            .put_blob_precompressed_zstd_verified(&empty_hash, &one_byte_zst, Some(0))
            .unwrap_err();
        assert!(matches!(
            err_zero,
            VaultError::IntegrityMismatch { ref actual, .. } if actual == "decompressed-size-exceeded>0"
        ));
        let empty_zst = zstd::stream::encode_all(io::Cursor::new(b""), 1).unwrap();
        let ok_empty = cas
            .put_blob_precompressed_zstd_verified(&empty_hash, &empty_zst, Some(0))
            .unwrap();
        assert_eq!(ok_empty.raw_size, 0);

        // Chunk mode reports CorruptChunk on mid-loop overflow
        let err_chunk = verify_zstd_reader_blake3(
            io::Cursor::new(&zst_bytes),
            &fake_small_hash,
            Some(1024),
            None,
            true,
        )
        .unwrap_err();
        assert!(matches!(
            err_chunk,
            VaultError::CorruptChunk { ref reason, .. } if reason.contains("exceeded limit (1024 bytes)")
        ));

        // Valid payload with matching `expected_raw_size` succeeds cleanly
        let ok_bytes = b"valid zstd payload ".repeat(64);
        let ok_hash = CasStore::hash_bytes(&ok_bytes);
        let ok_zst = zstd::stream::encode_all(io::Cursor::new(&ok_bytes), 1).unwrap();
        let info = cas
            .put_blob_precompressed_zstd_verified(&ok_hash, &ok_zst, Some(ok_bytes.len() as u64))
            .unwrap();
        assert_eq!(info.blake3_hash, ok_hash);
        assert_eq!(info.raw_size, ok_bytes.len() as u64);
        assert_eq!(info.compression, CompressionKind::Zstd);
        assert!(cas.locate_existing_blob(&big_hash).unwrap().is_none());
        assert_eq!(MAX_UNBOUNDED_ZSTD_VERIFY_BYTES, 4 * 1024 * 1024 * 1024);
    }

    #[test]
    fn zstd_effective_max_raw_respects_explicit_gt_4gib_and_defaults_unbounded() {
        let five_gib: u64 = 5 * 1024 * 1024 * 1024;
        let six_gib: u64 = 6 * 1024 * 1024 * 1024;
        let one_gib: u64 = 1024 * 1024 * 1024;

        // Explicit sizes above 4 GiB must NOT be clamped down to MAX_UNBOUNDED_ZSTD_VERIFY_BYTES.
        assert_eq!(compute_effective_zstd_max_raw(Some(five_gib), None), five_gib);
        assert_eq!(compute_effective_zstd_max_raw(None, Some(five_gib)), five_gib);
        assert_eq!(
            compute_effective_zstd_max_raw(Some(five_gib), Some(six_gib)),
            five_gib
        );
        assert_eq!(
            compute_effective_zstd_max_raw(Some(five_gib), Some(one_gib)),
            one_gib
        );
        // Only fall back to 4 GiB when both explicit bounds are None.
        assert_eq!(
            compute_effective_zstd_max_raw(None, None),
            MAX_UNBOUNDED_ZSTD_VERIFY_BYTES
        );

        // Verify end-to-end through verify_zstd_reader_blake3 that expected_raw_size = 5 GiB
        // reports the exact 5 GiB expectation rather than clamping to 4 GiB.
        let sample = b"hello >4GiB bound";
        let sample_zst = zstd::stream::encode_all(io::Cursor::new(sample), 1).unwrap();
        let sample_hash = CasStore::hash_bytes(sample);
        let err = verify_zstd_reader_blake3(
            io::Cursor::new(&sample_zst),
            &sample_hash,
            Some(five_gib),
            None,
            false,
        )
        .unwrap_err();
        match err {
            VaultError::InvalidArgument(msg) => {
                assert!(
                    msg.contains(&format!("expected {five_gib}")),
                    "expected 5 GiB mismatch message, got: {msg}"
                );
            }
            other => panic!("expected InvalidArgument raw size mismatch, got {other:?}"),
        }

        // And with explicit expected_raw_size = 5 GiB plus tighter max_raw_bytes = 8,
        // mid-loop abort still triggers at 8 bytes.
        let err_capped = verify_zstd_reader_blake3(
            io::Cursor::new(&sample_zst),
            &sample_hash,
            Some(five_gib),
            Some(8),
            false,
        )
        .unwrap_err();
        assert!(matches!(
            err_capped,
            VaultError::IntegrityMismatch { ref actual, .. } if actual == "decompressed-size-exceeded>8"
        ));
    }
}
