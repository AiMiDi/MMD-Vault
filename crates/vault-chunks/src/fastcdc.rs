use std::io::Read;
use std::ops::Range;

use crate::classifier::{
    DEFAULT_MAX_CHUNK_SIZE, DEFAULT_MIN_CHUNK_SIZE, DEFAULT_TARGET_CHUNK_SIZE,
};
use crate::error::Result;

/// Deterministic 256-entry 64-bit Gear hash table generated at compile time via SplitMix64
/// from a fixed seed (`0x4D56_4155_4C54_4344` = "MVAULTCD").
/// Guaranteed bit-identical across all CPUs, OSes, endiannesses, and Rust compiler versions.
const GEAR_TABLE: [u64; 256] = generate_gear_table();

const fn generate_gear_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut state: u64 = 0x4D56_4155_4C54_4344;
    let mut i = 0;
    while i < 256 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
}

/// Deterministic Gear-hash FastCDC (2016) with normalized chunking.
/// Produces identical chunk boundaries regardless of read buffer size, platform, or thread count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastCdcChunker {
    pub min_size: usize,
    pub target_size: usize,
    pub max_size: usize,
    mask_s: u64,
    mask_l: u64,
}

impl Default for FastCdcChunker {
    fn default() -> Self {
        Self::new(
            DEFAULT_MIN_CHUNK_SIZE,
            DEFAULT_TARGET_CHUNK_SIZE,
            DEFAULT_MAX_CHUNK_SIZE,
        )
    }
}

impl FastCdcChunker {
    /// Creates a new deterministic FastCDC chunker.
    /// Defaults to min=128 KiB, target=512 KiB, max=2 MiB.
    pub fn new(min_size: usize, target_size: usize, max_size: usize) -> Self {
        let min_size = min_size.max(64);
        let target_size = target_size.max(min_size);
        let max_size = max_size.max(target_size);

        let bits = log2_floor(target_size).clamp(6, 30);
        // Normalized chunking (NC = 1): tighter mask below target_size, looser mask above target_size.
        let bits_s = (bits + 1).min(32);
        let bits_l = bits.saturating_sub(1).max(4);

        // Top `k` bits of the 64-bit Gear fingerprint incorporate at least (64 - k + 1) bytes of sliding history.
        let mask_s = !0u64 << (64 - bits_s);
        let mask_l = !0u64 << (64 - bits_l);

        Self {
            min_size,
            target_size,
            max_size,
            mask_s,
            mask_l,
        }
    }

    /// Computes exact byte length of the next chunk within `slice`.
    pub fn next_cut(&self, slice: &[u8]) -> usize {
        let len = slice.len();
        if len <= self.min_size {
            return len;
        }

        let max_limit = len.min(self.max_size);
        let normal_limit = max_limit.min(self.target_size);
        let mut fp: u64 = 0;

        // Region 1: [min_size .. normal_limit) using tighter mask_s
        let mut i = self.min_size;
        while i < normal_limit {
            fp = (fp << 1).wrapping_add(GEAR_TABLE[slice[i] as usize]);
            if (fp & self.mask_s) == 0 {
                return i + 1;
            }
            i += 1;
        }

        // Region 2: [normal_limit .. max_limit) using looser mask_l
        while i < max_limit {
            fp = (fp << 1).wrapping_add(GEAR_TABLE[slice[i] as usize]);
            if (fp & self.mask_l) == 0 {
                return i + 1;
            }
            i += 1;
        }

        max_limit
    }

    /// Splits an in-memory byte slice into contiguous, non-overlapping chunk ranges covering `0..data.len()`.
    pub fn split_slice(&self, data: &[u8]) -> Vec<Range<usize>> {
        if data.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::with_capacity((data.len() / self.target_size).saturating_add(1));
        let mut offset = 0usize;
        while offset < data.len() {
            let cut = self.next_cut(&data[offset..]);
            ranges.push(offset..offset + cut);
            offset += cut;
        }
        ranges
    }

    /// Streaming FastCDC over any `Read` source using an explicit read step size `read_buf_size`.
    /// Guaranteed to emit the exact same chunk boundaries and contents as `split_slice`,
    /// regardless of `read_buf_size`.
    pub fn stream_chunks<R: Read, F>(&self, mut reader: R, read_buf_size: usize, mut on_chunk: F) -> Result<()>
    where
        F: FnMut(u64, &[u8]) -> Result<()>,
    {
        let step = read_buf_size.max(1);
        let mut window: Vec<u8> = Vec::with_capacity(self.max_size.saturating_add(step));
        let mut tmp = vec![0u8; step];
        let mut file_offset: u64 = 0;
        let mut eof = false;

        loop {
            while !eof && window.len() < self.max_size {
                let n = reader.read(&mut tmp)?;
                if n == 0 {
                    eof = true;
                    break;
                }
                window.extend_from_slice(&tmp[..n]);
            }

            if window.is_empty() {
                break;
            }

            // If we have at least max_size bytes OR reached EOF, next_cut is 100% finalized.
            let cut = self.next_cut(&window);
            on_chunk(file_offset, &window[..cut])?;
            file_offset += cut as u64;
            window.drain(..cut);
        }

        Ok(())
    }
}

fn log2_floor(n: usize) -> u32 {
    if n == 0 {
        0
    } else {
        (usize::BITS - 1) - n.leading_zeros()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn pseudo_random_bytes(len: usize, seed: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut s = seed;
        for _ in 0..len {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            out.push((s >> 33) as u8);
        }
        out
    }

    #[test]
    fn fastcdc_is_deterministic_across_arbitrary_read_buffer_sizes() {
        let data = pseudo_random_bytes(3 * 1024 * 1024 + 12_345, 0xCAFE_BABE);
        let chunker = FastCdcChunker::default();
        let expected_ranges = chunker.split_slice(&data);

        assert!(expected_ranges.len() >= 3);
        let mut covered = 0usize;
        for r in &expected_ranges {
            assert_eq!(r.start, covered);
            let len = r.end - r.start;
            assert!(len <= chunker.max_size);
            if r.end < data.len() {
                assert!(len >= chunker.min_size);
            }
            covered = r.end;
        }
        assert_eq!(covered, data.len());

        // Stream with tiny prime buffer, 4 KiB, 64 KiB, and 3 MiB buffers -> identical cuts!
        for buf_sz in [137usize, 4096, 65_536, 3_000_000] {
            let mut streamed_ranges = Vec::new();
            let mut rebuilt = Vec::with_capacity(data.len());
            chunker
                .stream_chunks(Cursor::new(&data), buf_sz, |off, bytes| {
                    let start = off as usize;
                    streamed_ranges.push(start..start + bytes.len());
                    rebuilt.extend_from_slice(bytes);
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                streamed_ranges, expected_ranges,
                "boundary mismatch for read buffer size {buf_sz}"
            );
            assert_eq!(rebuilt, data);
        }
    }

    #[test]
    fn fastcdc_preserves_shared_chunks_after_insertion_shift() {
        let original = pseudo_random_bytes(4 * 1024 * 1024, 0x1234_5678);
        let mut shifted = Vec::with_capacity(original.len() + 1024);
        shifted.extend_from_slice(&[0xAA; 1024]); // prepend 1 KiB shifting all offsets
        shifted.extend_from_slice(&original);

        let chunker = FastCdcChunker::default();
        let h1: std::collections::HashSet<_> = chunker
            .split_slice(&original)
            .into_iter()
            .map(|r| blake3::hash(&original[r]))
            .collect();
        let h2: std::collections::HashSet<_> = chunker
            .split_slice(&shifted)
            .into_iter()
            .map(|r| blake3::hash(&shifted[r]))
            .collect();

        let shared = h1.intersection(&h2).count();
        assert!(
            shared >= h1.len() / 2,
            "Expected majority of chunks to survive 1 KiB insertion shift (shared {shared} / {})",
            h1.len()
        );
    }
}
