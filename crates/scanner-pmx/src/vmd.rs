use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use encoding_rs::SHIFT_JIS;
use serde::{Deserialize, Serialize};

use crate::error::{Result, ScannerPmxError};

const VMD_MAGIC_LEN: usize = 30;
const VMD_BONE_NAME_LEN: usize = 15;
const VMD_MORPH_NAME_LEN: usize = 15;
const VMD_IK_NAME_LEN: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmdTrackNameInfo {
    pub name: String,
    pub raw_hex: String,
    pub raw_byte_len: usize,
    pub keyframe_count: usize,
    pub frame_min: Option<u32>,
    pub frame_max: Option<u32>,
    pub had_decode_error: bool,
    pub may_be_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmdAnalysis {
    pub version: String,
    pub target_model_name: String,
    pub target_model_raw_hex: String,
    pub is_pose: bool,
    pub is_camera_only: bool,
    pub frame_min: Option<u32>,
    pub frame_max: Option<u32>,
    pub bone_keyframe_count: usize,
    pub morph_keyframe_count: usize,
    pub camera_keyframe_count: usize,
    pub light_keyframe_count: usize,
    pub shadow_keyframe_count: usize,
    pub ik_keyframe_count: usize,
    pub unique_bone_names: Vec<String>,
    pub unique_morph_names: Vec<String>,
    pub unique_ik_bone_names: Vec<String>,
    pub bone_tracks: Vec<VmdTrackNameInfo>,
    pub morph_tracks: Vec<VmdTrackNameInfo>,
    pub trailing_bytes: usize,
    pub warnings: Vec<String>,
}

/// Auto-detects VMD (v1/v2 binary) or VPD (pose text) from file contents / extension and parses read-only.
pub fn parse_motion_file(path: &Path) -> Result<VmdAnalysis> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    let hint = path.extension().and_then(|s| s.to_str());
    parse_motion_bytes(&data, hint)
}

/// Auto-detects VMD vs VPD from bytes (with optional extension hint like `"vmd"` or `"vpd"`).
pub fn parse_motion_bytes(data: &[u8], ext_hint: Option<&str>) -> Result<VmdAnalysis> {
    if data.starts_with(b"Vocaloid Motion Data 0002")
        || data.starts_with(b"Vocaloid Motion Data file")
    {
        return parse_vmd_bytes(data);
    }
    if data.starts_with(b"Vocaloid Pose Data file")
        || data.starts_with(b"\xEF\xBB\xBFVocaloid Pose Data file")
        || ext_hint
            .map(|e| e.eq_ignore_ascii_case("vpd"))
            .unwrap_or(false)
    {
        return parse_vpd_bytes(data);
    }
    parse_vmd_bytes(data)
}

/// Parses a binary VMD v1 or v2 file strictly read-only.
pub fn parse_vmd_file(path: &Path) -> Result<VmdAnalysis> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_vmd_bytes(&data)
}

/// Parses a binary VMD v1 or v2 byte buffer in pure Rust.
pub fn parse_vmd_bytes(data: &[u8]) -> Result<VmdAnalysis> {
    if data.len() < 40 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid VMD: input too short ({} bytes)",
            data.len()
        )));
    }

    let (version, name_len) = if data.starts_with(b"Vocaloid Motion Data 0002") {
        ("VMD v2".to_string(), 20usize)
    } else if data.starts_with(b"Vocaloid Motion Data file") {
        ("VMD v1".to_string(), 10usize)
    } else {
        return Err(ScannerPmxError::InvalidPmx(
            "Invalid VMD header magic (expected Vocaloid Motion Data 0002 or file)".to_string(),
        ));
    };

    let header_len = VMD_MAGIC_LEN + name_len;
    if data.len() < header_len {
        return Err(ScannerPmxError::UnexpectedEof {
            offset: VMD_MAGIC_LEN,
            needed: name_len,
            remaining: data.len().saturating_sub(VMD_MAGIC_LEN),
        });
    }

    let mut warnings = Vec::new();
    let (target_model_name, target_raw, target_err) =
        decode_shift_jis_nul(&data[VMD_MAGIC_LEN..header_len]);
    let target_model_raw_hex = bytes_to_hex(&target_raw);
    if target_err {
        warnings.push(format!(
            "Shift-JIS decode warning in VMD target model name (raw=0x{target_model_raw_hex})"
        ));
    }

    let mut offset = header_len;
    let mut global_min: Option<u32> = None;
    let mut global_max: Option<u32> = None;

    // 1. Bone keyframes (111 bytes/record)
    let mut bone_keyframe_count = 0usize;
    let mut bone_map: BTreeMap<Vec<u8>, TrackAccum> = BTreeMap::new();
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD bone keyframe count")? as usize;
        let needed = count
            .checked_mul(111)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD bone section overflow".to_string()))?;
        ensure_bytes(data, offset, needed, "VMD bone keyframes")?;
        bone_keyframe_count = count;
        for _ in 0..count {
            let rec = &data[offset..offset + 111];
            offset += 111;
            let raw_name = extract_nul_terminated(&rec[..VMD_BONE_NAME_LEN]);
            let frame = u32::from_le_bytes([rec[15], rec[16], rec[17], rec[18]]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
            bone_map
                .entry(raw_name.to_vec())
                .or_insert_with(|| TrackAccum::new(raw_name, VMD_BONE_NAME_LEN))
                .push_frame(frame);
        }
    }

    // 2. Morph (skin/face) keyframes (23 bytes/record)
    let mut morph_keyframe_count = 0usize;
    let mut morph_map: BTreeMap<Vec<u8>, TrackAccum> = BTreeMap::new();
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD morph keyframe count")? as usize;
        let needed = count
            .checked_mul(23)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD morph section overflow".to_string()))?;
        ensure_bytes(data, offset, needed, "VMD morph keyframes")?;
        morph_keyframe_count = count;
        for _ in 0..count {
            let rec = &data[offset..offset + 23];
            offset += 23;
            let raw_name = extract_nul_terminated(&rec[..VMD_MORPH_NAME_LEN]);
            let frame = u32::from_le_bytes([rec[15], rec[16], rec[17], rec[18]]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
            morph_map
                .entry(raw_name.to_vec())
                .or_insert_with(|| TrackAccum::new(raw_name, VMD_MORPH_NAME_LEN))
                .push_frame(frame);
        }
    }

    // 3. Camera keyframes (61 bytes/record)
    let mut camera_keyframe_count = 0usize;
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD camera keyframe count")? as usize;
        let needed = count
            .checked_mul(61)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD camera section overflow".to_string()))?;
        ensure_bytes(data, offset, needed, "VMD camera keyframes")?;
        camera_keyframe_count = count;
        for _ in 0..count {
            let rec = &data[offset..offset + 61];
            offset += 61;
            let frame = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
        }
    }

    // 4. Light keyframes (28 bytes/record)
    let mut light_keyframe_count = 0usize;
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD light keyframe count")? as usize;
        let needed = count
            .checked_mul(28)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD light section overflow".to_string()))?;
        ensure_bytes(data, offset, needed, "VMD light keyframes")?;
        light_keyframe_count = count;
        for _ in 0..count {
            let rec = &data[offset..offset + 28];
            offset += 28;
            let frame = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
        }
    }

    // 5. Self-shadow keyframes (9 bytes/record)
    let mut shadow_keyframe_count = 0usize;
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD shadow keyframe count")? as usize;
        let needed = count
            .checked_mul(9)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD shadow section overflow".to_string()))?;
        ensure_bytes(data, offset, needed, "VMD shadow keyframes")?;
        shadow_keyframe_count = count;
        for _ in 0..count {
            let rec = &data[offset..offset + 9];
            offset += 9;
            let frame = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
        }
    }

    // 6. Show / IK keyframes (variable length: 9 + ik_count * 21)
    let mut ik_keyframe_count = 0usize;
    let mut ik_name_set: BTreeMap<String, ()> = BTreeMap::new();
    if offset < data.len() {
        let count = read_u32_checked(data, &mut offset, "VMD Show/IK keyframe count")? as usize;
        ik_keyframe_count = count;
        for _ in 0..count {
            ensure_bytes(data, offset, 9, "VMD Show/IK header")?;
            let frame = u32::from_le_bytes([
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3],
            ]);
            update_frame_bounds(&mut global_min, &mut global_max, frame);
            let ik_count = u32::from_le_bytes([
                data[offset + 5],
                data[offset + 6],
                data[offset + 7],
                data[offset + 8],
            ]) as usize;
            offset += 9;

            let needed = ik_count
                .checked_mul(21)
                .ok_or_else(|| ScannerPmxError::InvalidPmx("VMD Show/IK entry overflow".to_string()))?;
            ensure_bytes(data, offset, needed, "VMD Show/IK entries")?;
            for _ in 0..ik_count {
                let (ik_name, ik_raw, ik_err) =
                    decode_shift_jis_nul(&data[offset..offset + VMD_IK_NAME_LEN]);
                offset += 21;
                if ik_err {
                    warnings.push(format!(
                        "Shift-JIS decode warning in IK bone name '{}' (raw=0x{})",
                        ik_name,
                        bytes_to_hex(&ik_raw)
                    ));
                }
                if !ik_name.is_empty() {
                    ik_name_set.insert(ik_name, ());
                }
            }
        }
    }

    let trailing_bytes = data.len().saturating_sub(offset);
    if trailing_bytes > 0 {
        warnings.push(format!(
            "VMD contains {trailing_bytes} unknown trailing byte(s) after Show/IK section"
        ));
    }

    let mut bone_tracks: Vec<VmdTrackNameInfo> = bone_map
        .into_values()
        .map(|acc| acc.finish(&mut warnings, "bone"))
        .collect();
    bone_tracks.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.raw_hex.cmp(&b.raw_hex)));

    let mut morph_tracks: Vec<VmdTrackNameInfo> = morph_map
        .into_values()
        .map(|acc| acc.finish(&mut warnings, "morph"))
        .collect();
    morph_tracks.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.raw_hex.cmp(&b.raw_hex)));

    let unique_bone_names = dedup_sorted_names(&bone_tracks);
    let unique_morph_names = dedup_sorted_names(&morph_tracks);
    let unique_ik_bone_names: Vec<String> = ik_name_set.into_keys().collect();

    let has_model_tracks =
        bone_keyframe_count > 0 || morph_keyframe_count > 0 || ik_keyframe_count > 0;
    let has_scene_tracks =
        camera_keyframe_count > 0 || light_keyframe_count > 0 || shadow_keyframe_count > 0;
    let is_camera_only = !has_model_tracks
        && (has_scene_tracks || target_model_name.contains("カメラ"));

    Ok(VmdAnalysis {
        version,
        target_model_name,
        target_model_raw_hex,
        is_pose: false,
        is_camera_only,
        frame_min: global_min,
        frame_max: global_max,
        bone_keyframe_count,
        morph_keyframe_count,
        camera_keyframe_count,
        light_keyframe_count,
        shadow_keyframe_count,
        ik_keyframe_count,
        unique_bone_names,
        unique_morph_names,
        unique_ik_bone_names,
        bone_tracks,
        morph_tracks,
        trailing_bytes,
        warnings,
    })
}

/// Parses a Vocaloid Pose Data (`.vpd`) text file strictly read-only.
pub fn parse_vpd_file(path: &Path) -> Result<VmdAnalysis> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_vpd_bytes(&data)
}

/// Parses Vocaloid Pose Data (`.vpd`) text bytes (Shift-JIS or UTF-8) into a `VmdAnalysis` with `is_pose = true`.
pub fn parse_vpd_bytes(data: &[u8]) -> Result<VmdAnalysis> {
    let mut warnings = Vec::new();
    let text = if let Some(stripped) = data.strip_prefix(b"\xEF\xBB\xBF") {
        String::from_utf8_lossy(stripped).into_owned()
    } else if let Ok(utf8) = std::str::from_utf8(data) {
        utf8.to_string()
    } else {
        let (decoded, _, had_err) = SHIFT_JIS.decode(data);
        if had_err {
            warnings.push("Shift-JIS decode warning while reading VPD pose file".to_string());
        }
        decoded.into_owned()
    };

    let mut lines = text
        .lines()
        .map(|l| strip_vpd_comment(l).trim())
        .filter(|l| !l.is_empty());

    let Some(header) = lines.next() else {
        return Err(ScannerPmxError::InvalidPmx("Empty VPD pose file".to_string()));
    };
    if !header.starts_with("Vocaloid Pose Data file") {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid VPD header: {header}"
        )));
    }

    let mut target_model_name = String::new();
    let mut bone_names: Vec<String> = Vec::new();
    let mut morph_names: Vec<String> = Vec::new();

    for line in lines {
        if target_model_name.is_empty() && line.ends_with(';') && !line.contains('{') {
            let trimmed = line.trim_end_matches(';').trim();
            // Skip if it's purely numeric (bone count line when model name was blank)
            if !trimmed.chars().all(|c| c.is_ascii_digit()) {
                target_model_name = trimmed
                    .trim_end_matches(".osm")
                    .trim_end_matches(".OSM")
                    .to_string();
                continue;
            }
        }
        if let Some(brace_pos) = line.find('{') {
            let prefix = line[..brace_pos].trim();
            let rest = line[brace_pos + 1..].trim();
            let name = rest.trim_end_matches('}').trim();
            if prefix.starts_with("Bone") && !name.is_empty() {
                bone_names.push(name.to_string());
            } else if prefix.starts_with("Morph") && !name.is_empty() {
                morph_names.push(name.to_string());
            }
        }
    }

    let bone_tracks = build_vpd_tracks(&bone_names);
    let morph_tracks = build_vpd_tracks(&morph_names);
    let unique_bone_names = dedup_sorted_names(&bone_tracks);
    let unique_morph_names = dedup_sorted_names(&morph_tracks);

    let (enc_target, _, _) = SHIFT_JIS.encode(&target_model_name);
    let target_model_raw_hex = bytes_to_hex(&enc_target);

    Ok(VmdAnalysis {
        version: "VPD".to_string(),
        target_model_name,
        target_model_raw_hex,
        is_pose: true,
        is_camera_only: false,
        frame_min: Some(0),
        frame_max: Some(0),
        bone_keyframe_count: bone_names.len(),
        morph_keyframe_count: morph_names.len(),
        camera_keyframe_count: 0,
        light_keyframe_count: 0,
        shadow_keyframe_count: 0,
        ik_keyframe_count: 0,
        unique_bone_names,
        unique_morph_names,
        unique_ik_bone_names: Vec::new(),
        bone_tracks,
        morph_tracks,
        trailing_bytes: 0,
        warnings,
    })
}

fn strip_vpd_comment(line: &str) -> &str {
    match line.find("//") {
        Some(idx) => &line[..idx],
        None => line,
    }
}

fn build_vpd_tracks(names: &[String]) -> Vec<VmdTrackNameInfo> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for n in names {
        *counts.entry(n.as_str()).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .map(|(name, cnt)| {
            let (raw, _, _) = SHIFT_JIS.encode(name);
            VmdTrackNameInfo {
                name: name.to_string(),
                raw_hex: bytes_to_hex(&raw),
                raw_byte_len: raw.len(),
                keyframe_count: cnt,
                frame_min: Some(0),
                frame_max: Some(0),
                had_decode_error: false,
                may_be_truncated: false,
            }
        })
        .collect()
}

struct TrackAccum {
    raw: Vec<u8>,
    slot_len: usize,
    count: usize,
    frame_min: Option<u32>,
    frame_max: Option<u32>,
}

impl TrackAccum {
    fn new(raw: &[u8], slot_len: usize) -> Self {
        Self {
            raw: raw.to_vec(),
            slot_len,
            count: 0,
            frame_min: None,
            frame_max: None,
        }
    }

    fn push_frame(&mut self, frame: u32) {
        self.count += 1;
        update_frame_bounds(&mut self.frame_min, &mut self.frame_max, frame);
    }

    fn finish(self, warnings: &mut Vec<String>, kind: &str) -> VmdTrackNameInfo {
        let (cow, had_err) = SHIFT_JIS.decode_without_bom_handling(&self.raw);
        let name = cow.into_owned();
        let raw_hex = bytes_to_hex(&self.raw);
        let may_be_truncated = self.raw.len() >= self.slot_len;

        if had_err {
            warnings.push(format!(
                "Shift-JIS decode warning in {kind} track '{}' (raw=0x{raw_hex}, {} bytes)",
                name,
                self.raw.len()
            ));
        } else if may_be_truncated {
            warnings.push(format!(
                "Potential 15-byte Shift-JIS truncation in {kind} track '{}' (raw=0x{raw_hex})",
                name
            ));
        }

        VmdTrackNameInfo {
            name,
            raw_hex,
            raw_byte_len: self.raw.len(),
            keyframe_count: self.count,
            frame_min: self.frame_min,
            frame_max: self.frame_max,
            had_decode_error: had_err,
            may_be_truncated,
        }
    }
}

fn dedup_sorted_names(tracks: &[VmdTrackNameInfo]) -> Vec<String> {
    let mut names: Vec<String> = tracks.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names.dedup();
    names
}

fn extract_nul_terminated(field: &[u8]) -> &[u8] {
    match field.iter().position(|&b| b == 0) {
        Some(pos) => &field[..pos],
        None => field,
    }
}

pub(crate) fn decode_shift_jis_nul(field: &[u8]) -> (String, Vec<u8>, bool) {
    let raw = extract_nul_terminated(field);
    let (decoded, had_err) = SHIFT_JIS.decode_without_bom_handling(raw);
    (decoded.into_owned(), raw.to_vec(), had_err)
}

pub(crate) fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub(crate) fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        let byte = u8::from_str_radix(&hex[i..i + 2], 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

fn update_frame_bounds(min: &mut Option<u32>, max: &mut Option<u32>, frame: u32) {
    *min = Some(match *min {
        Some(cur) => cur.min(frame),
        None => frame,
    });
    *max = Some(match *max {
        Some(cur) => cur.max(frame),
        None => frame,
    });
}

fn read_u32_checked(data: &[u8], offset: &mut usize, _label: &str) -> Result<u32> {
    ensure_bytes(data, *offset, 4, _label)?;
    let v = u32::from_le_bytes([
        data[*offset],
        data[*offset + 1],
        data[*offset + 2],
        data[*offset + 3],
    ]);
    *offset += 4;
    Ok(v)
}

fn ensure_bytes(data: &[u8], offset: usize, needed: usize, _label: &str) -> Result<()> {
    let rem = data.len().saturating_sub(offset);
    if needed > rem {
        return Err(ScannerPmxError::UnexpectedEof {
            offset,
            needed,
            remaining: rem,
        });
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use encoding_rs::SHIFT_JIS;

    pub fn build_synthetic_vmd_v2(
        target_name: &str,
        bones: &[(&str, u32)],
        morphs: &[(&str, u32)],
        camera_frames: &[u32],
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut magic = [0u8; 30];
        let m = b"Vocaloid Motion Data 0002";
        magic[..m.len()].copy_from_slice(m);
        buf.extend_from_slice(&magic);

        let mut target = [0u8; 20];
        let (enc_t, _, _) = SHIFT_JIS.encode(target_name);
        let tlen = enc_t.len().min(20);
        target[..tlen].copy_from_slice(&enc_t[..tlen]);
        buf.extend_from_slice(&target);

        // Bones
        buf.extend_from_slice(&(bones.len() as u32).to_le_bytes());
        for &(name, frame) in bones {
            let mut rec = [0u8; 111];
            let (enc, _, _) = SHIFT_JIS.encode(name);
            let nlen = enc.len().min(15);
            rec[..nlen].copy_from_slice(&enc[..nlen]);
            rec[15..19].copy_from_slice(&frame.to_le_bytes());
            buf.extend_from_slice(&rec);
        }

        // Morphs
        buf.extend_from_slice(&(morphs.len() as u32).to_le_bytes());
        for &(name, frame) in morphs {
            let mut rec = [0u8; 23];
            let (enc, _, _) = SHIFT_JIS.encode(name);
            let nlen = enc.len().min(15);
            rec[..nlen].copy_from_slice(&enc[..nlen]);
            rec[15..19].copy_from_slice(&frame.to_le_bytes());
            rec[19..23].copy_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&rec);
        }

        // Camera
        buf.extend_from_slice(&(camera_frames.len() as u32).to_le_bytes());
        for &frame in camera_frames {
            let mut rec = [0u8; 61];
            rec[0..4].copy_from_slice(&frame.to_le_bytes());
            buf.extend_from_slice(&rec);
        }

        // Empty light, shadow, show/ik
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::test_helpers::build_synthetic_vmd_v2;

    #[test]
    fn parses_synthetic_vmd_motion_camera_and_vpd_pose() {
        let vmd_bytes = build_synthetic_vmd_v2(
            "安克雷奇",
            &[("センター", 0), ("センター", 30), ("上半身", 15)],
            &[("まばたき", 10), ("あ", 20)],
            &[],
        );
        let analysis = parse_vmd_bytes(&vmd_bytes).unwrap();
        assert_eq!(analysis.version, "VMD v2");
        assert!(!analysis.is_pose);
        assert!(!analysis.is_camera_only);
        assert_eq!(analysis.bone_keyframe_count, 3);
        assert_eq!(analysis.morph_keyframe_count, 2);
        assert_eq!(analysis.frame_min, Some(0));
        assert_eq!(analysis.frame_max, Some(30));
        assert_eq!(analysis.unique_bone_names, vec!["センター", "上半身"]);
        assert_eq!(analysis.unique_morph_names, vec!["あ", "まばたき"]);

        let cam_bytes = build_synthetic_vmd_v2("カメラ・照明", &[], &[], &[0, 60, 120]);
        let cam = parse_vmd_bytes(&cam_bytes).unwrap();
        assert!(cam.is_camera_only);
        assert_eq!(cam.camera_keyframe_count, 3);
        assert_eq!(cam.frame_max, Some(120));

        let vpd_text = "Vocaloid Pose Data file\r\n\r\nAnchorage.osm;\r\n2;\r\n\r\nBone0{センター\r\n  0.0,0.0,0.0;\r\n  0.0,0.0,0.0,1.0;\r\n}\r\nBone1{左腕\r\n  0.0,0.0,0.0;\r\n  0.0,0.0,0.0,1.0;\r\n}\r\n";
        let (sjis, _, _) = SHIFT_JIS.encode(vpd_text);
        let pose = parse_vpd_bytes(&sjis).unwrap();
        assert!(pose.is_pose);
        assert!(!pose.is_camera_only);
        assert_eq!(pose.target_model_name, "Anchorage");
        assert_eq!(pose.unique_bone_names, vec!["センター", "左腕"]);
    }

    #[test]
    fn rejects_malformed_and_truncated_vmd_and_parses_real_vpd_files() {
        assert!(parse_vmd_bytes(b"short").is_err());
        assert!(parse_vmd_bytes(&[0u8; 64]).is_err());

        // Truncated bone section claiming 100 keyframes
        let mut trunc = build_synthetic_vmd_v2("Bad", &[("センター", 0)], &[], &[]);
        trunc[50..54].copy_from_slice(&100u32.to_le_bytes());
        assert!(parse_vmd_bytes(&trunc).is_err());

        // Real VPD poses under 04_Sleep/check (read-only)
        let vpd_dir = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\04_Sleep\check");
        if vpd_dir.is_dir() {
            let mut count = 0usize;
            for entry in fs::read_dir(vpd_dir).unwrap().flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("vpd"))
                    .unwrap_or(false)
                {
                    let parsed = parse_motion_file(&p)
                        .unwrap_or_else(|e| panic!("Failed to parse VPD {}: {e}", p.display()));
                    assert!(parsed.is_pose);
                    assert!(!parsed.unique_bone_names.is_empty());
                    count += 1;
                }
            }
            assert!(count >= 1, "Expected at least one .vpd file in 04_Sleep/check");
        }
    }
}
