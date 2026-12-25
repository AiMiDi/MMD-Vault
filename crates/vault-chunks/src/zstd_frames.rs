use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::classifier::ZSTD_FRAME_MAGIC;
use crate::error::{ChunkError, Result};

const SKIPPABLE_MAGIC_MIN: u32 = 0x184D_2A50;
const SKIPPABLE_MAGIC_MAX: u32 = 0x184D_2A5F;
/// RFC 8878 §3.1.1.2.4: Maximum compressed/raw/RLE block size is 128 KiB.
const MAX_ZSTD_BLOCK_SIZE: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZstdSegmentKind {
    StandardFrame,
    SkippableFrame,
    TrailingBytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZstdSegment {
    pub range: Range<usize>,
    pub kind: ZstdSegmentKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZstdFileSegment {
    pub start: u64,
    pub end: u64,
    pub kind: ZstdSegmentKind,
}

/// Parses an RFC 8878 Zstandard stream into exact contiguous frame boundaries
/// (standard frames + skippable frames `0x184D2A50..=0x184D2A5F` + optional trailing bytes).
///
/// NEVER performs naive magic-byte scanning; parses every frame header descriptor,
/// window descriptor, dictionary ID, frame content size, every block header & wire size
/// (including 1-byte RLE blocks), and optional 4-byte XXH64 content checksum.
///
/// Returns `Err` on any malformed frame header, reserved bit/block type, or truncated payload,
/// allowing callers to fall back cleanly to FastCDC over `0..data.len()`.
pub fn split_zstd_frames(data: &[u8]) -> Result<Vec<ZstdSegment>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }

    let mut segments = Vec::new();
    let mut offset = 0usize;

    while offset < data.len() {
        let rem = data.len() - offset;
        if rem < 4 {
            if segments.is_empty() {
                return Err(ChunkError::InvalidZstdFrame {
                    offset,
                    reason: format!("Input too short for Zstd magic ({rem} bytes)"),
                });
            }
            // Benign small trailing bytes after >= 1 valid Zstd frames
            segments.push(ZstdSegment {
                range: offset..data.len(),
                kind: ZstdSegmentKind::TrailingBytes,
            });
            offset = data.len();
            break;
        }

        let magic_bytes = &data[offset..offset + 4];
        let magic_u32 = u32::from_le_bytes([
            magic_bytes[0],
            magic_bytes[1],
            magic_bytes[2],
            magic_bytes[3],
        ]);

        if magic_bytes == ZSTD_FRAME_MAGIC {
            let end = parse_standard_frame(data, offset)?;
            segments.push(ZstdSegment {
                range: offset..end,
                kind: ZstdSegmentKind::StandardFrame,
            });
            offset = end;
        } else if (SKIPPABLE_MAGIC_MIN..=SKIPPABLE_MAGIC_MAX).contains(&magic_u32) {
            let end = parse_skippable_frame(data, offset)?;
            segments.push(ZstdSegment {
                range: offset..end,
                kind: ZstdSegmentKind::SkippableFrame,
            });
            offset = end;
        } else if segments.is_empty() {
            return Err(ChunkError::InvalidZstdFrame {
                offset,
                reason: format!("Unknown Zstd magic 0x{magic_u32:08X} at start of stream"),
            });
        } else {
            // Non-Zstd trailing bytes appended after valid Zstd frames.
            // Preserve them verbatim so 0..len has zero dropped bytes!
            segments.push(ZstdSegment {
                range: offset..data.len(),
                kind: ZstdSegmentKind::TrailingBytes,
            });
            offset = data.len();
            break;
        }
    }

    debug_assert_eq!(offset, data.len());
    Ok(segments)
}

fn parse_skippable_frame(data: &[u8], start: usize) -> Result<usize> {
    if start + 8 > data.len() {
        return Err(ChunkError::InvalidZstdFrame {
            offset: start,
            reason: "Truncated skippable frame header".to_string(),
        });
    }
    let frame_size = u32::from_le_bytes([
        data[start + 4],
        data[start + 5],
        data[start + 6],
        data[start + 7],
    ]) as usize;

    let end = start
        .checked_add(8)
        .and_then(|v| v.checked_add(frame_size))
        .ok_or_else(|| ChunkError::InvalidZstdFrame {
            offset: start,
            reason: "Skippable frame size overflow".to_string(),
        })?;

    if end > data.len() {
        return Err(ChunkError::InvalidZstdFrame {
            offset: start,
            reason: format!(
                "Truncated skippable frame: needed end {end}, total len {}",
                data.len()
            ),
        });
    }
    Ok(end)
}

fn parse_standard_frame(data: &[u8], start: usize) -> Result<usize> {
    let mut pos = start + 4; // skip 4-byte magic
    if pos >= data.len() {
        return Err(ChunkError::InvalidZstdFrame {
            offset: pos,
            reason: "Truncated Frame_Header_Descriptor".to_string(),
        });
    }

    let fhd = data[pos];
    pos += 1;

    // RFC 8878 §3.1.1.1.1: Bit 3 (0x08) is Reserved and MUST be 0.
    if (fhd & 0x08) != 0 {
        return Err(ChunkError::InvalidZstdFrame {
            offset: pos - 1,
            reason: format!("Reserved bit set in Frame_Header_Descriptor (0x{fhd:02X})"),
        });
    }

    let fcs_flag = (fhd >> 6) & 0x03;
    let single_segment = ((fhd >> 5) & 0x01) != 0;
    let has_checksum = ((fhd >> 2) & 0x01) != 0;
    let did_flag = fhd & 0x03;

    // Window_Descriptor (present iff !single_segment)
    if !single_segment {
        if pos >= data.len() {
            return Err(ChunkError::InvalidZstdFrame {
                offset: pos,
                reason: "Truncated Window_Descriptor".to_string(),
            });
        }
        pos += 1;
    }

    // Dictionary_ID field size
    let did_size: usize = match did_flag {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 4,
        _ => unreachable!(),
    };
    pos = advance_checked(pos, did_size, data.len(), "Dictionary_ID")?;

    // Frame_Content_Size field size
    let fcs_size: usize = match fcs_flag {
        0 => {
            if single_segment {
                1
            } else {
                0
            }
        }
        1 => 2,
        2 => 4,
        3 => 8,
        _ => unreachable!(),
    };
    pos = advance_checked(pos, fcs_size, data.len(), "Frame_Content_Size")?;

    // Data Blocks loop until Last_Block == 1
    loop {
        if pos + 3 > data.len() {
            return Err(ChunkError::InvalidZstdFrame {
                offset: pos,
                reason: "Truncated 3-byte Block_Header".to_string(),
            });
        }
        let hdr = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], 0]);
        pos += 3;

        let last_block = (hdr & 0x01) != 0;
        let block_type = (hdr >> 1) & 0x03;
        let block_size = (hdr >> 3) as usize;

        if block_size > MAX_ZSTD_BLOCK_SIZE {
            return Err(ChunkError::InvalidZstdFrame {
                offset: pos - 3,
                reason: format!(
                    "Block_Size {block_size} exceeds RFC 8878 maximum {MAX_ZSTD_BLOCK_SIZE}"
                ),
            });
        }

        let wire_payload_size = match block_type {
            0 => block_size, // Raw_Block
            1 => 1,          // RLE_Block: wire size is ALWAYS 1 byte!
            2 => block_size, // Compressed_Block
            3 => {
                return Err(ChunkError::InvalidZstdFrame {
                    offset: pos - 3,
                    reason: "Invalid Reserved Block_Type (3)".to_string(),
                });
            }
            _ => unreachable!(),
        };

        pos = advance_checked(pos, wire_payload_size, data.len(), "Block_Content")?;

        if last_block {
            break;
        }
    }

    // Optional 4-byte Content_Checksum
    if has_checksum {
        pos = advance_checked(pos, 4, data.len(), "Content_Checksum")?;
    }

    Ok(pos)
}

fn advance_checked(pos: usize, delta: usize, total_len: usize, field: &str) -> Result<usize> {
    let next = pos.checked_add(delta).ok_or_else(|| ChunkError::InvalidZstdFrame {
        offset: pos,
        reason: format!("Offset overflow reading {field}"),
    })?;
    if next > total_len {
        return Err(ChunkError::InvalidZstdFrame {
            offset: pos,
            reason: format!(
                "Truncated {field}: needed {delta} bytes at offset {pos}, total len {total_len}"
            ),
        });
    }
    Ok(next)
}

/// Scans an RFC 8878 Zstandard stream from any `Read + Seek` source using only tiny header reads
/// and `seek()` jumps (O(frames) metadata, ~0 payload RAM even for multi-hundred-MB `.blend` files).
pub fn scan_zstd_frames_reader<R: Read + Seek>(
    reader: &mut R,
    total_len: u64,
) -> Result<Vec<ZstdFileSegment>> {
    if total_len == 0 {
        return Ok(Vec::new());
    }
    reader.seek(SeekFrom::Start(0))?;

    let mut segments = Vec::new();
    let mut offset: u64 = 0;
    let mut hdr4 = [0u8; 4];

    while offset < total_len {
        let rem = total_len - offset;
        if rem < 4 {
            if segments.is_empty() {
                return Err(ChunkError::InvalidZstdFrame {
                    offset: offset as usize,
                    reason: format!("Input too short for Zstd magic ({rem} bytes)"),
                });
            }
            segments.push(ZstdFileSegment {
                start: offset,
                end: total_len,
                kind: ZstdSegmentKind::TrailingBytes,
            });
            offset = total_len;
            break;
        }

        reader.read_exact(&mut hdr4)?;
        let magic_u32 = u32::from_le_bytes(hdr4);

        if hdr4 == ZSTD_FRAME_MAGIC {
            let end = parse_standard_frame_reader(reader, offset, total_len)?;
            segments.push(ZstdFileSegment {
                start: offset,
                end,
                kind: ZstdSegmentKind::StandardFrame,
            });
            offset = end;
        } else if (SKIPPABLE_MAGIC_MIN..=SKIPPABLE_MAGIC_MAX).contains(&magic_u32) {
            if offset + 8 > total_len {
                return Err(ChunkError::InvalidZstdFrame {
                    offset: offset as usize,
                    reason: "Truncated skippable frame header".to_string(),
                });
            }
            let mut size_buf = [0u8; 4];
            reader.read_exact(&mut size_buf)?;
            let frame_size = u32::from_le_bytes(size_buf) as u64;
            let end = offset
                .checked_add(8)
                .and_then(|v| v.checked_add(frame_size))
                .ok_or_else(|| ChunkError::InvalidZstdFrame {
                    offset: offset as usize,
                    reason: "Skippable frame size overflow".to_string(),
                })?;
            if end > total_len {
                return Err(ChunkError::InvalidZstdFrame {
                    offset: offset as usize,
                    reason: format!(
                        "Truncated skippable frame: needed end {end}, total len {total_len}"
                    ),
                });
            }
            reader.seek(SeekFrom::Start(end))?;
            segments.push(ZstdFileSegment {
                start: offset,
                end,
                kind: ZstdSegmentKind::SkippableFrame,
            });
            offset = end;
        } else if segments.is_empty() {
            return Err(ChunkError::InvalidZstdFrame {
                offset: offset as usize,
                reason: format!("Unknown Zstd magic 0x{magic_u32:08X} at start of stream"),
            });
        } else {
            segments.push(ZstdFileSegment {
                start: offset,
                end: total_len,
                kind: ZstdSegmentKind::TrailingBytes,
            });
            offset = total_len;
            break;
        }
    }

    debug_assert_eq!(offset, total_len);
    Ok(segments)
}

fn advance_checked_u64(pos: u64, delta: u64, total_len: u64, field: &str) -> Result<u64> {
    let next = pos.checked_add(delta).ok_or_else(|| ChunkError::InvalidZstdFrame {
        offset: pos as usize,
        reason: format!("Offset overflow reading {field}"),
    })?;
    if next > total_len {
        return Err(ChunkError::InvalidZstdFrame {
            offset: pos as usize,
            reason: format!(
                "Truncated {field}: needed {delta} bytes at offset {pos}, total len {total_len}"
            ),
        });
    }
    Ok(next)
}

fn parse_standard_frame_reader<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    total_len: u64,
) -> Result<u64> {
    let mut pos = start + 4; // magic already consumed
    if pos >= total_len {
        return Err(ChunkError::InvalidZstdFrame {
            offset: pos as usize,
            reason: "Truncated Frame_Header_Descriptor".to_string(),
        });
    }
    let mut fhd_buf = [0u8; 1];
    reader.read_exact(&mut fhd_buf)?;
    let fhd = fhd_buf[0];
    pos += 1;

    if (fhd & 0x08) != 0 {
        return Err(ChunkError::InvalidZstdFrame {
            offset: (pos - 1) as usize,
            reason: format!("Reserved bit set in Frame_Header_Descriptor (0x{fhd:02X})"),
        });
    }

    let fcs_flag = (fhd >> 6) & 0x03;
    let single_segment = ((fhd >> 5) & 0x01) != 0;
    let has_checksum = ((fhd >> 2) & 0x01) != 0;
    let did_flag = fhd & 0x03;

    let mut skip_header_bytes: u64 = 0;
    if !single_segment {
        skip_header_bytes += 1;
    }
    skip_header_bytes += match did_flag {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 4,
        _ => unreachable!(),
    };
    skip_header_bytes += match fcs_flag {
        0 => {
            if single_segment {
                1
            } else {
                0
            }
        }
        1 => 2,
        2 => 4,
        3 => 8,
        _ => unreachable!(),
    };
    pos = advance_checked_u64(pos, skip_header_bytes, total_len, "Frame_Header")?;
    if skip_header_bytes > 0 {
        reader.seek(SeekFrom::Start(pos))?;
    }

    let mut block_hdr = [0u8; 3];
    loop {
        if pos + 3 > total_len {
            return Err(ChunkError::InvalidZstdFrame {
                offset: pos as usize,
                reason: "Truncated 3-byte Block_Header".to_string(),
            });
        }
        reader.read_exact(&mut block_hdr)?;
        let hdr = u32::from_le_bytes([block_hdr[0], block_hdr[1], block_hdr[2], 0]);
        pos += 3;

        let last_block = (hdr & 0x01) != 0;
        let block_type = (hdr >> 1) & 0x03;
        let block_size = (hdr >> 3) as usize;

        if block_size > MAX_ZSTD_BLOCK_SIZE {
            return Err(ChunkError::InvalidZstdFrame {
                offset: (pos - 3) as usize,
                reason: format!(
                    "Block_Size {block_size} exceeds RFC 8878 maximum {MAX_ZSTD_BLOCK_SIZE}"
                ),
            });
        }

        let wire_payload_size: u64 = match block_type {
            0 => block_size as u64,
            1 => 1,
            2 => block_size as u64,
            3 => {
                return Err(ChunkError::InvalidZstdFrame {
                    offset: (pos - 3) as usize,
                    reason: "Invalid Reserved Block_Type (3)".to_string(),
                });
            }
            _ => unreachable!(),
        };

        pos = advance_checked_u64(pos, wire_payload_size, total_len, "Block_Content")?;
        reader.seek(SeekFrom::Start(pos))?;

        if last_block {
            break;
        }
    }

    if has_checksum {
        pos = advance_checked_u64(pos, 4, total_len, "Content_Checksum")?;
        reader.seek(SeekFrom::Start(pos))?;
    }

    Ok(pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multi_frame_zstd_with_rle_skippable_and_trailing_bytes() {
        // Frame 0: real compressed Zstd frame with checksum enabled
        let mut enc0 = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc0.include_checksum(true).unwrap();
        std::io::Write::write_all(&mut enc0, b"Hello Blender Frame 0! ".repeat(500).as_slice())
            .unwrap();
        let f0 = enc0.finish().unwrap();

        // Frame 1: RLE-heavy data (all 'A's -> zstd emits RLE_Block!)
        let f1 = zstd::bulk::compress(&vec![b'A'; 65_536], 3).unwrap();

        // Frame 2: real skippable frame (like Blender's seekable index frame 0x184D2A5E)
        let mut skip = Vec::new();
        skip.extend_from_slice(&0x184D_2A5Eu32.to_le_bytes());
        let payload = b"BLENDER_SEEK_TABLE_PAYLOAD";
        skip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        skip.extend_from_slice(payload);

        // Trailing non-Zstd bytes
        let trailing = b"TRAILING_FOOTER_1234";

        let mut combined = Vec::new();
        combined.extend_from_slice(&f0);
        combined.extend_from_slice(&f1);
        combined.extend_from_slice(&skip);
        combined.extend_from_slice(trailing);

        let segs = split_zstd_frames(&combined).unwrap();
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].kind, ZstdSegmentKind::StandardFrame);
        assert_eq!(&combined[segs[0].range.clone()], f0.as_slice());
        assert_eq!(segs[1].kind, ZstdSegmentKind::StandardFrame);
        assert_eq!(&combined[segs[1].range.clone()], f1.as_slice());
        assert_eq!(segs[2].kind, ZstdSegmentKind::SkippableFrame);
        assert_eq!(&combined[segs[2].range.clone()], skip.as_slice());
        assert_eq!(segs[3].kind, ZstdSegmentKind::TrailingBytes);
        assert_eq!(&combined[segs[3].range.clone()], trailing.as_slice());
    }

    #[test]
    fn rejects_corrupt_or_truncated_zstd_frames() {
        let mut f0 = zstd::bulk::compress(&b"Test data ".repeat(200), 3).unwrap();
        // Truncate last 5 bytes
        f0.truncate(f0.len() - 5);
        assert!(split_zstd_frames(&f0).is_err());

        // Set reserved bit in FHD
        let mut bad_fhd = zstd::bulk::compress(b"Hello world", 3).unwrap();
        bad_fhd[4] |= 0x08;
        assert!(split_zstd_frames(&bad_fhd).is_err());
    }
}
