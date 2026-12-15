use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MIN_CHUNK_SIZE: usize = 128 * 1024;
pub const DEFAULT_TARGET_CHUNK_SIZE: usize = 512 * 1024;
pub const DEFAULT_MAX_CHUNK_SIZE: usize = 2 * 1024 * 1024;
pub const DEFAULT_SMALL_FILE_THRESHOLD: u64 = 1024 * 1024;
pub const DEFAULT_ZSTD_LEVEL: i32 = 3;
pub const DEFAULT_G3_VMD_MIN_SIZE: u64 = 4096;

pub const ZSTD_FRAME_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChunkCodec {
    None,
    Zstd,
}

impl ChunkCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Zstd => "zstd",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChunkStrategy {
    /// RFC 8878 Zstd frame-boundary splitter (stores compressed frames verbatim with codec `none`).
    ZstdFrameSplitter,
    /// Deterministic Gear-hash FastCDC (128 KiB / 512 KiB / 2 MiB) + per-chunk conditional Zstd level 3.
    FastCdcZstd,
    /// Whole-file raw storage (no recompression, e.g. PNG/JPG/WebP/MP3/FLAC/ZIP/MP4).
    WholeFileRaw,
    /// Whole-file conditional Zstd level 3 (falls back to raw if compressed >= raw).
    WholeFileZstd,
    /// G3 experimental VMD format-aware contiguous byte-range splitter + conditional Zstd.
    VmdFormatAware,
}

impl ChunkStrategy {
    pub fn algorithm_id(self) -> &'static str {
        match self {
            Self::ZstdFrameSplitter => "zstd-frame-v1",
            Self::FastCdcZstd => "fastcdc-gear-128k-512k-2m-zstd3-v1",
            Self::WholeFileRaw => "whole-raw-v1",
            Self::WholeFileZstd => "whole-zstd3-v1",
            Self::VmdFormatAware => "g3-vmd-sections-zstd3-v1",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkingConfig {
    pub min_chunk_size: usize,
    pub target_chunk_size: usize,
    pub max_chunk_size: usize,
    pub small_file_threshold: u64,
    pub zstd_level: i32,
    /// Explicit opt-in flag for G3 experimental VMD format-aware byte-range splitting.
    pub enable_g3_vmd_splitter: bool,
    /// Minimum VMD file size before applying G3 section splitting (avoids overhead on tiny VMDs).
    pub g3_vmd_min_size: u64,
}

impl Default for ChunkingConfig {
    fn default() -> Self {
        Self {
            min_chunk_size: DEFAULT_MIN_CHUNK_SIZE,
            target_chunk_size: DEFAULT_TARGET_CHUNK_SIZE,
            max_chunk_size: DEFAULT_MAX_CHUNK_SIZE,
            small_file_threshold: DEFAULT_SMALL_FILE_THRESHOLD,
            zstd_level: DEFAULT_ZSTD_LEVEL,
            enable_g3_vmd_splitter: false,
            g3_vmd_min_size: DEFAULT_G3_VMD_MIN_SIZE,
        }
    }
}

/// Returns true if the leading bytes start with a Zstandard standard frame or skippable frame magic.
pub fn has_zstd_magic(head: &[u8]) -> bool {
    if head.len() < 4 {
        return false;
    }
    if head[0..4] == ZSTD_FRAME_MAGIC {
        return true;
    }
    let magic = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    (0x184D_2A50..=0x184D_2A5F).contains(&magic)
}

/// Returns true if the leading bytes match the MikuMikuDance VMD v1 or v2 file header.
pub fn has_vmd_magic(head: &[u8]) -> bool {
    head.starts_with(b"Vocaloid Motion Data 0002")
        || head.starts_with(b"Vocaloid Motion Data file")
}

/// Classifies a file into its M3/M3G chunking & compression strategy based on extension,
/// leading magic bytes, file size, and configuration (§4.2).
pub fn classify_file(
    path: &Path,
    head_bytes: &[u8],
    file_size: u64,
    config: &ChunkingConfig,
) -> ChunkStrategy {
    if file_size == 0 {
        return ChunkStrategy::WholeFileRaw;
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        // Blender projects & SavePoints snapshots
        "blend" | "blend_snapshot" => {
            if has_zstd_magic(head_bytes) {
                ChunkStrategy::ZstdFrameSplitter
            } else if head_bytes.starts_with(&[0x1F, 0x8B]) {
                // Legacy gzip-compressed .blend: already compressed stream, don't double-compress
                ChunkStrategy::WholeFileRaw
            } else {
                // Uncompressed .blend -> FastCDC + conditional Zstd 3
                ChunkStrategy::FastCdcZstd
            }
        }

        // Large structured binary models / layered artwork -> FastCDC + conditional Zstd 3
        "pmx" | "pmd" | "psd" | "psb" => ChunkStrategy::FastCdcZstd,

        // Already-compressed raster images, audio, video, and archives -> WholeFileRaw (no recompression)
        "png" | "jpg" | "jpeg" | "webp" | "mp3" | "flac" | "ogg" | "opus" | "aac" | "m4a"
        | "zip" | "7z" | "rar" | "gz" | "bz2" | "xz" | "zst" | "mp4" | "mkv" | "mov" | "avi"
        | "webm" => ChunkStrategy::WholeFileRaw,

        // VMD motions: optional G3 format-aware splitter behind explicit flag; otherwise small->WholeFileZstd, large->FastCDC
        "vmd" => {
            if config.enable_g3_vmd_splitter
                && file_size >= config.g3_vmd_min_size
                && has_vmd_magic(head_bytes)
            {
                ChunkStrategy::VmdFormatAware
            } else if file_size < config.small_file_threshold {
                ChunkStrategy::WholeFileZstd
            } else {
                ChunkStrategy::FastCdcZstd
            }
        }

        // Uncompressed/lightly-compressed textures, poses, text, WAV, meshes
        "bmp" | "tga" | "vpd" | "txt" | "wav" | "json" | "csv" | "md" | "xml" | "obj" | "fbx"
        | "mtl" | "fx" | "fxsub" | "spa" | "sph" | "dds" => {
            if file_size < config.small_file_threshold {
                ChunkStrategy::WholeFileZstd
            } else {
                ChunkStrategy::FastCdcZstd
            }
        }

        // Marvelous Designer packages & unknown files: probe magic bytes
        "zprj" | "zpac" => {
            if head_bytes.starts_with(b"PK\x03\x04") {
                ChunkStrategy::WholeFileRaw
            } else if file_size < config.small_file_threshold {
                ChunkStrategy::WholeFileZstd
            } else {
                ChunkStrategy::FastCdcZstd
            }
        }

        _ => {
            if has_zstd_magic(head_bytes) {
                ChunkStrategy::ZstdFrameSplitter
            } else if head_bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                || head_bytes.starts_with(&[0xFF, 0xD8, 0xFF])
                || head_bytes.starts_with(b"PK\x03\x04")
                || head_bytes.starts_with(b"7z\xBC\xAF\x27\x1C")
            {
                ChunkStrategy::WholeFileRaw
            } else if file_size < config.small_file_threshold {
                ChunkStrategy::WholeFileZstd
            } else {
                ChunkStrategy::FastCdcZstd
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_formats_according_to_section_4_2() {
        let cfg = ChunkingConfig::default();

        assert_eq!(
            classify_file(Path::new("a.blend"), &ZSTD_FRAME_MAGIC, 50_000_000, &cfg),
            ChunkStrategy::ZstdFrameSplitter
        );
        assert_eq!(
            classify_file(
                Path::new("snapshot.blend_snapshot"),
                &ZSTD_FRAME_MAGIC,
                10_000_000,
                &cfg
            ),
            ChunkStrategy::ZstdFrameSplitter
        );
        assert_eq!(
            classify_file(Path::new("raw.blend"), b"BLENDER17-01v0503", 50_000_000, &cfg),
            ChunkStrategy::FastCdcZstd
        );
        assert_eq!(
            classify_file(Path::new("model.pmx"), b"PMX ", 30_000_000, &cfg),
            ChunkStrategy::FastCdcZstd
        );
        assert_eq!(
            classify_file(Path::new("art.psd"), b"8BPS", 20_000_000, &cfg),
            ChunkStrategy::FastCdcZstd
        );

        for ext in [
            "png", "jpg", "jpeg", "webp", "mp3", "flac", "zip", "7z", "rar", "mp4", "mkv",
        ] {
            let name = format!("asset.{ext}");
            assert_eq!(
                classify_file(Path::new(&name), b"abcd", 2_000_000, &cfg),
                ChunkStrategy::WholeFileRaw,
                "expected WholeFileRaw for .{ext}"
            );
        }

        // Small (<1 MiB) vs large (>=1 MiB) compressible formats
        for ext in ["bmp", "tga", "vmd", "vpd", "txt", "wav"] {
            let name = format!("asset.{ext}");
            assert_eq!(
                classify_file(Path::new(&name), b"Vocaloid Motion Data 0002", 200_000, &cfg),
                ChunkStrategy::WholeFileZstd,
                "expected WholeFileZstd for small .{ext}"
            );
            assert_eq!(
                classify_file(Path::new(&name), b"Vocaloid Motion Data 0002", 2_000_000, &cfg),
                ChunkStrategy::FastCdcZstd,
                "expected FastCdcZstd for large .{ext}"
            );
        }

        // G3 VMD splitter opt-in flag
        let mut g3_cfg = cfg.clone();
        g3_cfg.enable_g3_vmd_splitter = true;
        assert_eq!(
            classify_file(
                Path::new("Hair_Test.vmd"),
                b"Vocaloid Motion Data 0002\0\0\0\0\0",
                99_974,
                &g3_cfg
            ),
            ChunkStrategy::VmdFormatAware
        );
    }
}
