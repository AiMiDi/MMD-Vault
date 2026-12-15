use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::error::{ChunkError, Result};
use crate::fastcdc::FastCdcChunker;

const VMD_MAGIC_LEN: usize = 30;
const VMD_BONE_RECORD_SIZE: usize = 111;
const VMD_MORPH_RECORD_SIZE: usize = 23;
const VMD_CAMERA_RECORD_SIZE: usize = 61;
const VMD_LIGHT_RECORD_SIZE: usize = 28;
const VMD_SHADOW_RECORD_SIZE: usize = 9;
const VMD_IK_ENTRY_SIZE: usize = 21;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VmdSectionKind {
    Header,
    Bones,
    Morphs,
    Camera,
    Light,
    SelfShadow,
    ShowIk,
    Trailing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmdByteRange {
    pub kind: VmdSectionKind,
    pub range: Range<usize>,
    pub record_count: u32,
}

/// G3 experimental VMD format-aware contiguous byte-range parser.
/// Splits a valid VMD v1/v2 binary buffer into exact, contiguous, non-overlapping byte ranges
/// covering `0..data.len()` (header+target model name, bone track, morph track, camera track,
/// light track, self-shadow track, show/IK track, and any unknown trailing bytes).
///
/// Large track sections exceeding `sub_chunker.max_size` are sub-split via deterministic FastCDC
/// so chunk sizes stay bounded.
///
/// Returns `Err` on any malformed magic or out-of-bounds record count so the pipeline falls back
/// cleanly to generic chunking with zero dropped bytes.
pub fn split_vmd_sections(data: &[u8], sub_chunker: Option<&FastCdcChunker>) -> Result<Vec<VmdByteRange>> {
    if data.len() < 40 {
        return Err(ChunkError::InvalidVmdLayout {
            offset: 0,
            reason: format!("File too short for VMD header ({} bytes)", data.len()),
        });
    }

    let header_len = if data.starts_with(b"Vocaloid Motion Data 0002") {
        VMD_MAGIC_LEN + 20 // 50 bytes
    } else if data.starts_with(b"Vocaloid Motion Data file") {
        VMD_MAGIC_LEN + 10 // 40 bytes
    } else {
        return Err(ChunkError::InvalidVmdLayout {
            offset: 0,
            reason: "Invalid VMD header magic".to_string(),
        });
    };

    if data.len() < header_len {
        return Err(ChunkError::InvalidVmdLayout {
            offset: 0,
            reason: format!(
                "Truncated VMD header: needed {header_len} bytes, got {}",
                data.len()
            ),
        });
    }

    let mut sections: Vec<VmdByteRange> = Vec::with_capacity(8);
    sections.push(VmdByteRange {
        kind: VmdSectionKind::Header,
        range: 0..header_len,
        record_count: 1,
    });

    let mut offset = header_len;

    // Fixed-record-size tracks in exact VMD spec order
    let fixed_tracks: [(VmdSectionKind, usize); 5] = [
        (VmdSectionKind::Bones, VMD_BONE_RECORD_SIZE),
        (VmdSectionKind::Morphs, VMD_MORPH_RECORD_SIZE),
        (VmdSectionKind::Camera, VMD_CAMERA_RECORD_SIZE),
        (VmdSectionKind::Light, VMD_LIGHT_RECORD_SIZE),
        (VmdSectionKind::SelfShadow, VMD_SHADOW_RECORD_SIZE),
    ];

    for (kind, rec_size) in fixed_tracks {
        if offset == data.len() {
            break;
        }
        if offset + 4 > data.len() {
            return Err(ChunkError::InvalidVmdLayout {
                offset,
                reason: format!("Truncated record count for {kind:?}"),
            });
        }
        let sec_start = offset;
        let count = read_u32_le(data, offset);
        offset += 4;

        let payload_bytes = (count as usize)
            .checked_mul(rec_size)
            .ok_or_else(|| ChunkError::InvalidVmdLayout {
                offset: sec_start,
                reason: format!("Byte length overflow in {kind:?} ({count} * {rec_size})"),
            })?;
        let sec_end = offset
            .checked_add(payload_bytes)
            .ok_or_else(|| ChunkError::InvalidVmdLayout {
                offset: sec_start,
                reason: format!("Offset overflow in {kind:?}"),
            })?;
        if sec_end > data.len() {
            return Err(ChunkError::InvalidVmdLayout {
                offset: sec_start,
                reason: format!(
                    "Section {kind:?} exceeds EOF: count={count}, end={sec_end}, len={}",
                    data.len()
                ),
            });
        }
        offset = sec_end;
        sections.push(VmdByteRange {
            kind,
            range: sec_start..sec_end,
            record_count: count,
        });
    }

    // Section 6: Variable-length Show / IK track
    if offset < data.len() {
        if offset + 4 > data.len() {
            // Preserve leftover bytes only if we already finished all 5 fixed tracks cleanly?
            // No: less than 4 bytes where Show/IK count is expected is malformed -> error & fallback.
            return Err(ChunkError::InvalidVmdLayout {
                offset,
                reason: "Truncated Show/IK section count".to_string(),
            });
        }
        let sec_start = offset;
        let count = read_u32_le(data, offset);
        offset += 4;

        for idx in 0..count {
            if offset + 9 > data.len() {
                return Err(ChunkError::InvalidVmdLayout {
                    offset,
                    reason: format!("Truncated Show/IK record #{idx}"),
                });
            }
            // frame (4) + show (1) + ik_count (4)
            let ik_count = read_u32_le(data, offset + 5);
            offset += 9;
            let ik_bytes = (ik_count as usize)
                .checked_mul(VMD_IK_ENTRY_SIZE)
                .ok_or_else(|| ChunkError::InvalidVmdLayout {
                    offset,
                    reason: format!("Overflow in Show/IK entries ({ik_count})"),
                })?;
            let next = offset
                .checked_add(ik_bytes)
                .ok_or_else(|| ChunkError::InvalidVmdLayout {
                    offset,
                    reason: "Offset overflow in Show/IK entries".to_string(),
                })?;
            if next > data.len() {
                return Err(ChunkError::InvalidVmdLayout {
                    offset,
                    reason: format!(
                        "Show/IK entries exceed EOF: end={next}, len={}",
                        data.len()
                    ),
                });
            }
            offset = next;
        }

        sections.push(VmdByteRange {
            kind: VmdSectionKind::ShowIk,
            range: sec_start..offset,
            record_count: count,
        });
    }

    // Section 7: Any unknown trailing bytes preserved verbatim
    if offset < data.len() {
        sections.push(VmdByteRange {
            kind: VmdSectionKind::Trailing,
            range: offset..data.len(),
            record_count: 0,
        });
    }

    // Coalesce consecutive empty 4-byte zero-count sections into a single compact chunk so we
    // don't emit five tiny 4-byte chunks for empty tracks, while keeping Header and non-empty
    // tracks cleanly isolated (so Hair_Test.vmd shares 100% of its bone + trailing bytes!).
    let mut coalesced: Vec<VmdByteRange> = Vec::with_capacity(sections.len());
    for sec in sections {
        let is_empty_track = sec.kind != VmdSectionKind::Header
            && sec.kind != VmdSectionKind::Trailing
            && sec.record_count == 0;

        if is_empty_track {
            if let Some(prev) = coalesced.last_mut() {
                let prev_is_empty_track = prev.kind != VmdSectionKind::Header
                    && prev.kind != VmdSectionKind::Trailing
                    && prev.record_count == 0;
                if prev_is_empty_track && prev.range.end == sec.range.start {
                    prev.range.end = sec.range.end;
                    continue;
                }
            }
        }
        coalesced.push(sec);
    }

    // Sub-split any giant track section (> max_size) using deterministic FastCDC
    let mut final_ranges: Vec<VmdByteRange> = Vec::with_capacity(coalesced.len());
    for sec in coalesced {
        if let Some(cdc) = sub_chunker {
            let sec_len = sec.range.end - sec.range.start;
            if sec_len > cdc.max_size {
                let base = sec.range.start;
                for sub in cdc.split_slice(&data[sec.range.clone()]) {
                    final_ranges.push(VmdByteRange {
                        kind: sec.kind,
                        range: (base + sub.start)..(base + sub.end),
                        record_count: sec.record_count,
                    });
                }
                continue;
            }
        }
        final_ranges.push(sec);
    }

    // Strict contiguity & full-coverage invariant check: 0..data.len() with zero gaps or overlaps
    verify_contiguous_ranges(&final_ranges, data.len())?;

    Ok(final_ranges)
}

fn verify_contiguous_ranges(ranges: &[VmdByteRange], total_len: usize) -> Result<()> {
    let mut cursor = 0usize;
    for seg in ranges {
        if seg.range.start != cursor || seg.range.end <= seg.range.start || seg.range.end > total_len
        {
            return Err(ChunkError::InvalidLayout(format!(
                "Non-contiguous VMD range {:?} (expected start {cursor}, total {total_len})",
                seg.range
            )));
        }
        cursor = seg.range.end;
    }
    if cursor != total_len {
        return Err(ChunkError::InvalidLayout(format!(
            "VMD ranges ended at {cursor}, expected {total_len}"
        )));
    }
    Ok(())
}

fn read_u32_le(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}
