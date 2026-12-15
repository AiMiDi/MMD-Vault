use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ScannerPmxError};

pub const DEFAULT_WAVEFORM_BINS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiffChunkInfo {
    pub id: String,
    pub offset: u64,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WavAnalysis {
    pub container: String,
    pub format_tag: u16,
    pub format_name: String,
    pub channels: u16,
    pub sample_rate: u32,
    pub byte_rate: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    /// Per-channel sample frame count.
    pub sample_count: u64,
    /// Exact integer duration in microseconds.
    pub duration_us: u64,
    pub data_bytes: u64,
    pub file_size: u64,
    pub blake3_hash: String,
    /// Inventory of all RIFF sub-chunks (including non-audio metadata chunks like `LIST`, `fact`, `cue `, `smpl`, `bext`, `JUNK`, `id3 `).
    pub riff_chunks: Vec<RiffChunkInfo>,
    /// Downsampled peak amplitude envelope (`0.0..=1.0`, default 128 bins) for waveform rendering.
    pub waveform_peaks: Vec<f32>,
    pub warnings: Vec<String>,
}

/// Parses a RIFF/WAVE `.wav` file strictly read-only.
pub fn parse_wav_file(path: &Path) -> Result<WavAnalysis> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_wav_bytes(&data)
}

/// Pure-Rust RIFF/WAVE binary parser supporting PCM (8/16/24/32-bit), IEEE Float (32/64-bit),
/// WAVE_FORMAT_EXTENSIBLE, and arbitrary non-audio RIFF sub-chunks.
pub fn parse_wav_bytes(data: &[u8]) -> Result<WavAnalysis> {
    parse_wav_bytes_with_bins(data, DEFAULT_WAVEFORM_BINS)
}

pub fn parse_wav_bytes_with_bins(data: &[u8], waveform_bins: usize) -> Result<WavAnalysis> {
    if data.len() < 12 {
        return Err(ScannerPmxError::InvalidWav(format!(
            "WAV file too short ({} bytes)",
            data.len()
        )));
    }
    if &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(ScannerPmxError::InvalidWav(
            "Invalid WAV header (expected RIFF....WAVE)".to_string(),
        ));
    }

    let blake3_hash = blake3::hash(data).to_hex().to_string();
    let mut warnings = Vec::new();
    let riff_declared = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    if riff_declared + 8 > data.len() {
        warnings.push(format!(
            "RIFF header declares {} bytes but file has {} bytes (possibly truncated)",
            riff_declared + 8,
            data.len()
        ));
    }

    let mut offset = 12usize;
    let mut riff_chunks: Vec<RiffChunkInfo> = Vec::new();

    let mut fmt_tag: Option<u16> = None;
    let mut sub_format_tag: Option<u16> = None;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut byte_rate: u32 = 0;
    let mut block_align: u16 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;
    let mut fact_samples: Option<u64> = None;

    while offset + 8 <= data.len() {
        let id_bytes = &data[offset..offset + 4];
        let id = String::from_utf8_lossy(id_bytes).into_owned();
        let chunk_size = u32::from_le_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]);
        let payload_start = offset + 8;
        let payload_end = payload_start
            .saturating_add(chunk_size as usize)
            .min(data.len());
        let payload = &data[payload_start..payload_end];

        riff_chunks.push(RiffChunkInfo {
            id: id.clone(),
            offset: offset as u64,
            size: chunk_size,
        });

        if payload_start + chunk_size as usize > data.len() {
            warnings.push(format!(
                "RIFF chunk '{id}' at offset {offset} truncated (declared {chunk_size} B, available {} B)",
                payload.len()
            ));
        }

        match id_bytes {
            b"fmt " => {
                if payload.len() < 16 {
                    return Err(ScannerPmxError::InvalidWav(format!(
                        "WAV 'fmt ' chunk too short ({} bytes)",
                        payload.len()
                    )));
                }
                let raw_tag = u16::from_le_bytes([payload[0], payload[1]]);
                fmt_tag = Some(raw_tag);
                channels = u16::from_le_bytes([payload[2], payload[3]]);
                sample_rate =
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                byte_rate =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                block_align = u16::from_le_bytes([payload[12], payload[13]]);
                bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);

                // WAVE_FORMAT_EXTENSIBLE (0xFFFE) embeds the actual sub-format tag at payload[24..26]
                if raw_tag == 0xFFFE && payload.len() >= 26 {
                    sub_format_tag = Some(u16::from_le_bytes([payload[24], payload[25]]));
                }
            }
            b"fact" => {
                if payload.len() >= 4 {
                    fact_samples = Some(u32::from_le_bytes([
                        payload[0], payload[1], payload[2], payload[3],
                    ]) as u64);
                }
            }
            b"data" => {
                data_slice = Some(payload);
            }
            _ => {}
        }

        // RIFF chunks are padded to 2-byte word boundaries
        let padded = (chunk_size as usize).saturating_add((chunk_size as usize) & 1);
        let next = payload_start.saturating_add(padded);
        if next <= offset {
            break;
        }
        offset = next;
    }

    let format_tag = fmt_tag.ok_or_else(|| {
        ScannerPmxError::InvalidWav("Missing required 'fmt ' chunk in WAV file".to_string())
    })?;
    let pcm_data = data_slice.ok_or_else(|| {
        ScannerPmxError::InvalidWav("Missing required 'data' chunk in WAV file".to_string())
    })?;

    if channels == 0 || sample_rate == 0 {
        return Err(ScannerPmxError::InvalidWav(format!(
            "Invalid WAV audio parameters: channels={channels}, sampleRate={sample_rate}"
        )));
    }

    let effective_block_align = if block_align > 0 {
        block_align
    } else {
        channels.saturating_mul((bits_per_sample / 8).max(1))
    };

    let data_bytes = pcm_data.len() as u64;
    let sample_count = if effective_block_align > 0 {
        data_bytes / effective_block_align as u64
    } else if let Some(fs) = fact_samples {
        fs
    } else {
        0
    };

    let duration_us = if sample_rate > 0 {
        ((sample_count as u128 * 1_000_000u128) / sample_rate as u128) as u64
    } else {
        0
    };

    let effective_fmt = sub_format_tag.unwrap_or(format_tag);
    let format_name = match format_tag {
        1 => "PCM".to_string(),
        3 => "IEEE_FLOAT".to_string(),
        6 => "ALAW".to_string(),
        7 => "MULAW".to_string(),
        0xFFFE => match sub_format_tag {
            Some(1) => "EXTENSIBLE_PCM".to_string(),
            Some(3) => "EXTENSIBLE_IEEE_FLOAT".to_string(),
            _ => "EXTENSIBLE".to_string(),
        },
        other => format!("FORMAT_0x{other:04X}"),
    };

    let waveform_peaks = compute_waveform_peaks(
        pcm_data,
        effective_fmt,
        channels,
        bits_per_sample,
        effective_block_align,
        sample_count,
        waveform_bins.max(1),
    );

    Ok(WavAnalysis {
        container: "RIFF/WAVE".to_string(),
        format_tag,
        format_name,
        channels,
        sample_rate,
        byte_rate,
        block_align: effective_block_align,
        bits_per_sample,
        sample_count,
        duration_us,
        data_bytes,
        file_size: data.len() as u64,
        blake3_hash,
        riff_chunks,
        waveform_peaks,
        warnings,
    })
}

fn compute_waveform_peaks(
    pcm: &[u8],
    effective_fmt: u16,
    channels: u16,
    bits_per_sample: u16,
    block_align: u16,
    sample_count: u64,
    bins: usize,
) -> Vec<f32> {
    if sample_count == 0 || block_align == 0 || channels == 0 {
        return vec![0.0; bins];
    }

    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let supported = (effective_fmt == 1 && matches!(bits_per_sample, 8 | 16 | 24 | 32))
        || (effective_fmt == 3 && matches!(bits_per_sample, 32 | 64));
    if !supported || bytes_per_sample == 0 {
        return vec![0.0; bins];
    }

    let mut peaks = vec![0.0f32; bins];
    let frame_bytes = block_align as usize;
    let total_frames = (pcm.len() / frame_bytes).min(sample_count as usize);
    if total_frames == 0 {
        return peaks;
    }

    // Stride inside huge WAVs so peak extraction stays <5ms even for 10-minute 96 kHz audio
    let max_samples_per_bin = 1024usize;
    for bin in 0..bins {
        let f_start = (bin as u64 * total_frames as u64 / bins as u64) as usize;
        let f_end = (((bin + 1) as u64 * total_frames as u64) / bins as u64) as usize;
        let f_end = f_end.max(f_start + 1).min(total_frames);
        let span = f_end - f_start;
        let step = (span / max_samples_per_bin).max(1);

        let mut max_amp = 0.0f32;
        let mut f = f_start;
        while f < f_end {
            let base = f * frame_bytes;
            for ch in 0..(channels as usize) {
                let pos = base + ch * bytes_per_sample;
                if pos + bytes_per_sample > pcm.len() {
                    break;
                }
                let amp = decode_sample_abs(&pcm[pos..pos + bytes_per_sample], effective_fmt, bits_per_sample);
                if amp > max_amp {
                    max_amp = amp;
                }
            }
            f += step;
        }
        peaks[bin] = (max_amp.clamp(0.0, 1.0) * 10000.0).round() / 10000.0;
    }
    peaks
}

fn decode_sample_abs(b: &[u8], fmt: u16, bits: u16) -> f32 {
    match (fmt, bits) {
        (1, 8) => ((b[0] as f32 - 128.0) / 128.0).abs(),
        (1, 16) => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).abs(),
        (1, 24) => {
            let sign = if (b[2] & 0x80) != 0 { 0xFF } else { 0x00 };
            let v = i32::from_le_bytes([b[0], b[1], b[2], sign]);
            (v as f32 / 8_388_608.0).abs()
        }
        (1, 32) => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0).abs() as f32,
        (3, 32) => {
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if v.is_finite() { v.abs() } else { 0.0 }
        }
        (3, 64) => {
            let v = f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            if v.is_finite() { v.abs() as f32 } else { 0.0 }
        }
        _ => 0.0,
    }
}

#[cfg(test)]
pub(crate) mod test_helpers {
    /// Builds a valid PCM 16-bit WAV buffer with optional trailing LIST/INFO metadata chunk.
    pub fn build_synthetic_wav(
        sample_rate: u32,
        channels: u16,
        duration_ms: u32,
        freq_hz: f32,
        include_list_chunk: bool,
    ) -> Vec<u8> {
        let sample_count = (sample_rate as u64 * duration_ms as u64 / 1000) as usize;
        let block_align = channels * 2;
        let byte_rate = sample_rate * block_align as u32;
        let data_bytes = (sample_count * block_align as usize) as u32;

        let mut body = Vec::new();
        // fmt chunk
        body.extend_from_slice(b"fmt ");
        body.extend_from_slice(&16u32.to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes()); // PCM
        body.extend_from_slice(&channels.to_le_bytes());
        body.extend_from_slice(&sample_rate.to_le_bytes());
        body.extend_from_slice(&byte_rate.to_le_bytes());
        body.extend_from_slice(&block_align.to_le_bytes());
        body.extend_from_slice(&16u16.to_le_bytes());

        // Optional non-audio LIST chunk
        if include_list_chunk {
            let info = b"INFOINAM\x06\x00Test!\x00";
            body.extend_from_slice(b"LIST");
            body.extend_from_slice(&(info.len() as u32).to_le_bytes());
            body.extend_from_slice(info);
        }

        // data chunk
        body.extend_from_slice(b"data");
        body.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..sample_count {
            let t = i as f32 / sample_rate as f32;
            let amp = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.5;
            let s = (amp * 32767.0) as i16;
            for _ in 0..channels {
                body.extend_from_slice(&s.to_le_bytes());
            }
        }

        let mut wav = Vec::with_capacity(12 + body.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(&body);
        wav
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::test_helpers::build_synthetic_wav;

    #[test]
    fn parses_pcm_wav_duration_riff_chunks_and_waveform_peaks() {
        let wav = build_synthetic_wav(44_100, 2, 2_000, 440.0, true);
        let info = parse_wav_bytes(&wav).unwrap();

        assert_eq!(info.container, "RIFF/WAVE");
        assert_eq!(info.format_tag, 1);
        assert_eq!(info.format_name, "PCM");
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.bits_per_sample, 16);
        assert_eq!(info.sample_count, 88_200);
        assert_eq!(info.duration_us, 2_000_000);
        assert_eq!(info.waveform_peaks.len(), DEFAULT_WAVEFORM_BINS);
        assert!(info.waveform_peaks.iter().all(|&p| (0.0..=1.0).contains(&p)));
        assert!(info.waveform_peaks.iter().any(|&p| p > 0.45 && p < 0.55));
        let chunk_ids: Vec<&str> = info.riff_chunks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(chunk_ids, vec!["fmt ", "LIST", "data"]);
        assert_eq!(info.blake3_hash, blake3::hash(&wav).to_hex().as_str());
    }

    #[test]
    fn rejects_non_wav_buffer() {
        assert!(parse_wav_bytes(b"NOT_A_WAV_FILE").is_err());
    }
}
