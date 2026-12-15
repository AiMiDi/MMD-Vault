#![cfg(feature = "native-libmmd")]

use std::ffi::{CStr, CString};
use std::io::Write;
use std::os::raw::{c_char, c_int};
use std::ptr;

use serde::Deserialize;

use crate::encoding::{decode_hex, inspect_sjis_field};
use crate::types::{
    BridgeError, Capabilities, PmdAnalysis, PmxAnalysis, PmxBoneEntry, PmxMaterialSummary,
    PmxMorphEntry, Result, VmdAnalysis, VmdTrackNameEntry, VpdAnalysis, SCHEMA_VERSION,
};

const MMD_BRIDGE_OK: c_int = 0;
const MMD_BRIDGE_INVALID_ARG: c_int = 1;
const MMD_BRIDGE_PARSE_ERROR: c_int = 2;
const MMD_BRIDGE_IO_ERROR: c_int = 3;
const MMD_BRIDGE_OOM: c_int = 4;

extern "C" {
    fn mmd_bridge_analyze_pmx(
        data: *const u8,
        size: usize,
        out_json: *mut *mut c_char,
        out_len: *mut usize,
        out_error: *mut *mut c_char,
    ) -> c_int;

    fn mmd_bridge_analyze_vmd(
        data: *const u8,
        size: usize,
        out_json: *mut *mut c_char,
        out_len: *mut usize,
        out_error: *mut *mut c_char,
    ) -> c_int;

    fn mmd_bridge_analyze_pmd_file(
        utf8_path: *const c_char,
        out_json: *mut *mut c_char,
        out_len: *mut usize,
        out_error: *mut *mut c_char,
    ) -> c_int;

    fn mmd_bridge_analyze_vpd_file(
        utf8_path: *const c_char,
        out_json: *mut *mut c_char,
        out_len: *mut usize,
        out_error: *mut *mut c_char,
    ) -> c_int;

    fn mmd_bridge_free_string(ptr: *mut c_char);
}

struct OwnedCString(*mut c_char);

impl Drop for OwnedCString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                mmd_bridge_free_string(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

pub fn capabilities() -> Capabilities {
    let lib_hash = env!("LIBMMD_LIB_HASH");
    Capabilities {
        available: true,
        backend: "libmmd-cpp".to_string(),
        parser_build_id: env!("LIBMMD_PARSER_BUILD_ID").to_string(),
        schema_version: SCHEMA_VERSION,
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        supports_pmx: true,
        supports_vmd: true,
        supports_pmd: true,
        supports_vpd: true,
        lib_hash: if lib_hash.is_empty() {
            None
        } else {
            Some(lib_hash.to_string())
        },
    }
}

fn call_bridge_json<F>(format: &str, f: F) -> Result<String>
where
    F: FnOnce(*mut *mut c_char, *mut usize, *mut *mut c_char) -> c_int,
{
    let mut json_ptr: *mut c_char = ptr::null_mut();
    let mut json_len: usize = 0;
    let mut err_ptr: *mut c_char = ptr::null_mut();

    let status = f(&mut json_ptr, &mut json_len, &mut err_ptr);
    let _json_guard = OwnedCString(json_ptr);
    let _err_guard = OwnedCString(err_ptr);

    if status == MMD_BRIDGE_OK {
        if json_ptr.is_null() {
            return Err(BridgeError::Internal(format!(
                "libMMD bridge returned OK for {format} with null JSON pointer"
            )));
        }
        let slice = unsafe { std::slice::from_raw_parts(json_ptr as *const u8, json_len) };
        let s = std::str::from_utf8(slice)
            .map_err(|e| BridgeError::Internal(format!("invalid UTF-8 from C++ shim: {e}")))?;
        return Ok(s.to_string());
    }

    let err_msg = if !err_ptr.is_null() {
        unsafe { CStr::from_ptr(err_ptr) }
            .to_string_lossy()
            .into_owned()
    } else {
        format!("libMMD bridge failed with status code {status}")
    };

    match status {
        MMD_BRIDGE_INVALID_ARG => Err(BridgeError::TruncatedInput(err_msg)),
        MMD_BRIDGE_PARSE_ERROR => Err(BridgeError::ParseError {
            format: format.to_string(),
            message: err_msg,
        }),
        MMD_BRIDGE_IO_ERROR => Err(BridgeError::Io(std::io::Error::other(err_msg))),
        MMD_BRIDGE_OOM => Err(BridgeError::NativeException(err_msg)),
        _ => Err(BridgeError::NativeException(err_msg)),
    }
}

/// Pre-flight PMX header validation to reject obviously corrupt or truncated buffers quickly.
fn validate_pmx_preflight(data: &[u8]) -> Result<()> {
    if data.len() < 17 {
        return Err(BridgeError::TruncatedInput(format!(
            "PMX buffer too short ({} bytes, minimum header is 17 bytes)",
            data.len()
        )));
    }
    if &data[0..4] != b"PMX " {
        return Err(BridgeError::ParseError {
            format: "pmx".to_string(),
            message: "Invalid PMX magic bytes (expected 'PMX ')".to_string(),
        });
    }
    let version = f32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    if !version.is_finite() || version < 2.0 || version > 2.2 {
        return Err(BridgeError::ParseError {
            format: "pmx".to_string(),
            message: format!("Unsupported PMX version: {version}"),
        });
    }
    let globals_len = data[8] as usize;
    if globals_len < 8 || 9 + globals_len > data.len() {
        return Err(BridgeError::TruncatedInput(format!(
            "PMX globals header truncated or invalid (globals_len={globals_len}, size={})",
            data.len()
        )));
    }
    let encoding = data[9];
    if encoding > 1 {
        return Err(BridgeError::ParseError {
            format: "pmx".to_string(),
            message: format!("Invalid PMX text encoding flag: {encoding}"),
        });
    }
    for &idx_size in &data[11..17] {
        if !matches!(idx_size, 1 | 2 | 4) {
            return Err(BridgeError::ParseError {
                format: "pmx".to_string(),
                message: format!("Invalid PMX index byte width: {idx_size}"),
            });
        }
    }
    Ok(())
}

/// Pre-flight VMD section bounds validation so malicious/corrupt counts never trigger huge allocations in C++.
fn validate_vmd_preflight(data: &[u8]) -> Result<()> {
    if data.len() < 50 {
        return Err(BridgeError::TruncatedInput(format!(
            "VMD buffer too short ({} bytes, minimum header is 50 bytes)",
            data.len()
        )));
    }
    let header_slice = &data[0..30];
    let header_len = header_slice.iter().position(|&b| b == 0).unwrap_or(30);
    let header_str = std::str::from_utf8(&header_slice[..header_len]).unwrap_or("");
    if header_str != "Vocaloid Motion Data 0002" && header_str != "Vocaloid Motion Data" {
        return Err(BridgeError::ParseError {
            format: "vmd".to_string(),
            message: format!("Invalid VMD magic header: '{header_str}'"),
        });
    }

    let mut pos = 50usize;
    let fixed_sections: &[(&str, usize)] = &[
        ("bone", 111),
        ("morph", 23),
        ("camera", 61),
        ("light", 28),
        ("shadow", 9),
    ];

    for &(section_name, record_size) in fixed_sections {
        if pos == data.len() {
            return Ok(());
        }
        if pos + 4 > data.len() {
            return Err(BridgeError::TruncatedInput(format!(
                "VMD truncated before {section_name} count at offset {pos}"
            )));
        }
        let count = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
        pos += 4;
        let needed = count.checked_mul(record_size).ok_or_else(|| {
            BridgeError::TruncatedInput(format!(
                "VMD {section_name} count overflow ({count})"
            ))
        })?;
        let end = pos.checked_add(needed).ok_or_else(|| {
            BridgeError::TruncatedInput(format!("VMD {section_name} section offset overflow"))
        })?;
        if end > data.len() {
            return Err(BridgeError::TruncatedInput(format!(
                "VMD {section_name} section truncated: count={count} requires {needed} bytes from offset {pos}, but file is {} bytes",
                data.len()
            )));
        }
        pos = end;
    }

    // Optional IK / show section
    if pos < data.len() {
        if pos + 4 > data.len() {
            return Err(BridgeError::TruncatedInput(format!(
                "VMD truncated before IK count at offset {pos}"
            )));
        }
        let ik_count = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
        pos += 4;
        for idx in 0..ik_count {
            if pos + 9 > data.len() {
                return Err(BridgeError::TruncatedInput(format!(
                    "VMD IK record #{idx} truncated at offset {pos}"
                )));
            }
            pos += 5; // frame (4) + show (1)
            let info_count =
                u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
                    as usize;
            pos += 4;
            let needed = info_count.checked_mul(21).ok_or_else(|| {
                BridgeError::TruncatedInput(format!(
                    "VMD IK info count overflow ({info_count})"
                ))
            })?;
            let end = pos.checked_add(needed).ok_or_else(|| {
                BridgeError::TruncatedInput("VMD IK section offset overflow".to_string())
            })?;
            if end > data.len() {
                return Err(BridgeError::TruncatedInput(format!(
                    "VMD IK record #{idx} truncated: info_count={info_count} exceeds remaining bytes"
                )));
            }
            pos = end;
        }
    }

    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPmxBone {
    index: usize,
    name_jp: String,
    name_en: String,
    raw_bytes_hex: String,
    parent_index: i32,
    deform_depth: i32,
    flags: u16,
    is_ik: bool,
    ik_link_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPmxMorph {
    index: usize,
    name_jp: String,
    name_en: String,
    raw_bytes_hex: String,
    panel: u8,
    morph_type: String,
    element_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPmxResponse {
    version: f32,
    encoding: String,
    model_name_jp: String,
    model_name_en: String,
    comment: String,
    comment_en: String,
    vertex_count: usize,
    face_count: usize,
    material_count: usize,
    texture_paths: Vec<String>,
    materials: Vec<PmxMaterialSummary>,
    bone_count: usize,
    ik_count: usize,
    bones: Vec<RawPmxBone>,
    morph_count: usize,
    morphs: Vec<RawPmxMorph>,
    display_frame_count: usize,
    rigid_body_count: usize,
    joint_count: usize,
    soft_body_count: usize,
    #[serde(default)]
    libmmd_logs: Vec<String>,
}

pub fn analyze_pmx_bytes(data: &[u8]) -> Result<(PmxAnalysis, Vec<String>)> {
    validate_pmx_preflight(data)?;
    let raw_json = call_bridge_json("pmx", |out_json, out_len, out_err| unsafe {
        mmd_bridge_analyze_pmx(data.as_ptr(), data.len(), out_json, out_len, out_err)
    })?;

    let raw: RawPmxResponse = serde_json::from_str(&raw_json)
        .map_err(|e| BridgeError::Internal(format!("Failed to parse C++ PMX JSON: {e}")))?;

    let mut warnings = raw.libmmd_logs;
    let mut decode_warnings = Vec::new();

    let mut bones = Vec::with_capacity(raw.bones.len());
    let mut bone_names = Vec::with_capacity(raw.bones.len());
    for b in raw.bones {
        let mut bw = Vec::new();
        let raw_bytes = decode_hex(&b.raw_bytes_hex);
        if std::str::from_utf8(&raw_bytes).is_err() {
            let msg = format!(
                "bone[{}] '{}' contains invalid UTF-8 bytes ({})",
                b.index, b.name_jp, b.raw_bytes_hex
            );
            bw.push(msg.clone());
            decode_warnings.push(msg);
        }
        bone_names.push(b.name_jp.clone());
        bones.push(PmxBoneEntry {
            index: b.index,
            name_jp: b.name_jp,
            name_en: b.name_en,
            raw_bytes_hex: b.raw_bytes_hex,
            parent_index: b.parent_index,
            deform_depth: b.deform_depth,
            flags: b.flags,
            is_ik: b.is_ik,
            ik_link_count: b.ik_link_count,
            decode_warnings: bw,
        });
    }

    let mut morphs = Vec::with_capacity(raw.morphs.len());
    let mut morph_names = Vec::with_capacity(raw.morphs.len());
    let mut morph_types = Vec::with_capacity(raw.morphs.len());
    for m in raw.morphs {
        let mut mw = Vec::new();
        let raw_bytes = decode_hex(&m.raw_bytes_hex);
        if std::str::from_utf8(&raw_bytes).is_err() {
            let msg = format!(
                "morph[{}] '{}' contains invalid UTF-8 bytes ({})",
                m.index, m.name_jp, m.raw_bytes_hex
            );
            mw.push(msg.clone());
            decode_warnings.push(msg);
        }
        morph_names.push(m.name_jp.clone());
        morph_types.push(m.morph_type.clone());
        morphs.push(PmxMorphEntry {
            index: m.index,
            name_jp: m.name_jp,
            name_en: m.name_en,
            raw_bytes_hex: m.raw_bytes_hex,
            panel: m.panel,
            morph_type: m.morph_type,
            element_count: m.element_count,
            decode_warnings: mw,
        });
    }

    warnings.extend(decode_warnings.iter().cloned());

    let analysis = PmxAnalysis {
        version: raw.version,
        encoding: raw.encoding,
        model_name_jp: raw.model_name_jp,
        model_name_en: raw.model_name_en,
        comment: raw.comment,
        comment_en: raw.comment_en,
        vertex_count: raw.vertex_count,
        face_count: raw.face_count,
        material_count: raw.material_count,
        texture_paths: raw.texture_paths,
        materials: raw.materials,
        bone_count: raw.bone_count,
        bone_names,
        bones,
        ik_count: raw.ik_count,
        morph_count: raw.morph_count,
        morph_names,
        morph_types,
        morphs,
        display_frame_count: raw.display_frame_count,
        rigid_body_count: raw.rigid_body_count,
        joint_count: raw.joint_count,
        soft_body_count: raw.soft_body_count,
        decode_warnings,
    };

    Ok((analysis, warnings))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVmdTrack {
    name: String,
    raw_bytes_hex: String,
    raw_byte_len: usize,
    keyframe_count: usize,
    frame_min: u32,
    frame_max: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVmdIkTrack {
    name: String,
    raw_bytes_hex: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVmdResponse {
    header_text: String,
    version: String,
    target_model_name: String,
    target_model_name_raw_hex: String,
    frame_min: Option<u32>,
    frame_max: Option<u32>,
    bone_keyframe_count: usize,
    morph_keyframe_count: usize,
    camera_keyframe_count: usize,
    light_keyframe_count: usize,
    shadow_keyframe_count: usize,
    ik_keyframe_count: usize,
    bone_tracks: Vec<RawVmdTrack>,
    morph_tracks: Vec<RawVmdTrack>,
    ik_tracks: Vec<RawVmdIkTrack>,
    #[serde(default)]
    libmmd_logs: Vec<String>,
}

pub fn analyze_vmd_bytes(data: &[u8]) -> Result<(VmdAnalysis, Vec<String>)> {
    validate_vmd_preflight(data)?;
    let raw_json = call_bridge_json("vmd", |out_json, out_len, out_err| unsafe {
        mmd_bridge_analyze_vmd(data.as_ptr(), data.len(), out_json, out_len, out_err)
    })?;

    let raw: RawVmdResponse = serde_json::from_str(&raw_json)
        .map_err(|e| BridgeError::Internal(format!("Failed to parse C++ VMD JSON: {e}")))?;

    let mut warnings = raw.libmmd_logs;
    let mut decode_warnings = Vec::new();

    let target_raw = decode_hex(&raw.target_model_name_raw_hex);
    let (target_model_name, target_warns) = inspect_sjis_field(
        "targetModelName",
        &raw.target_model_name,
        &target_raw,
        Some(20),
    );
    decode_warnings.extend(target_warns);

    let mut bone_tracks = Vec::with_capacity(raw.bone_tracks.len());
    let mut unique_bone_names = Vec::with_capacity(raw.bone_tracks.len());
    for t in raw.bone_tracks {
        let raw_bytes = decode_hex(&t.raw_bytes_hex);
        let (name, tw) = inspect_sjis_field("boneTrack", &t.name, &raw_bytes, Some(15));
        decode_warnings.extend(tw.iter().cloned());
        unique_bone_names.push(name.clone());
        bone_tracks.push(VmdTrackNameEntry {
            name,
            raw_bytes_hex: t.raw_bytes_hex,
            raw_byte_len: t.raw_byte_len,
            keyframe_count: t.keyframe_count,
            frame_min: t.frame_min,
            frame_max: t.frame_max,
            may_be_sjis_truncated: t.raw_byte_len >= 15,
            decode_warnings: tw,
        });
    }

    let mut morph_tracks = Vec::with_capacity(raw.morph_tracks.len());
    let mut unique_morph_names = Vec::with_capacity(raw.morph_tracks.len());
    for t in raw.morph_tracks {
        let raw_bytes = decode_hex(&t.raw_bytes_hex);
        let (name, tw) = inspect_sjis_field("morphTrack", &t.name, &raw_bytes, Some(15));
        decode_warnings.extend(tw.iter().cloned());
        unique_morph_names.push(name.clone());
        morph_tracks.push(VmdTrackNameEntry {
            name,
            raw_bytes_hex: t.raw_bytes_hex,
            raw_byte_len: t.raw_byte_len,
            keyframe_count: t.keyframe_count,
            frame_min: t.frame_min,
            frame_max: t.frame_max,
            may_be_sjis_truncated: t.raw_byte_len >= 15,
            decode_warnings: tw,
        });
    }

    let mut unique_ik_names = Vec::with_capacity(raw.ik_tracks.len());
    for ik in raw.ik_tracks {
        let raw_bytes = decode_hex(&ik.raw_bytes_hex);
        let (name, tw) = inspect_sjis_field("ikTrack", &ik.name, &raw_bytes, Some(20));
        decode_warnings.extend(tw);
        unique_ik_names.push(name);
    }

    let has_model_tracks = raw.bone_keyframe_count > 0
        || raw.morph_keyframe_count > 0
        || raw.ik_keyframe_count > 0;
    let has_camera_or_scene_tracks = raw.camera_keyframe_count > 0
        || raw.light_keyframe_count > 0
        || raw.shadow_keyframe_count > 0;
    let is_camera_only = !has_model_tracks
        && (has_camera_or_scene_tracks || target_model_name == "カメラ・照明");

    warnings.extend(decode_warnings.iter().cloned());

    let analysis = VmdAnalysis {
        version: raw.version,
        header_text: raw.header_text,
        target_model_name,
        target_model_name_raw_hex: raw.target_model_name_raw_hex,
        is_camera_only,
        is_pose: false,
        frame_min: raw.frame_min,
        frame_max: raw.frame_max,
        bone_keyframe_count: raw.bone_keyframe_count,
        morph_keyframe_count: raw.morph_keyframe_count,
        camera_keyframe_count: raw.camera_keyframe_count,
        light_keyframe_count: raw.light_keyframe_count,
        shadow_keyframe_count: raw.shadow_keyframe_count,
        ik_keyframe_count: raw.ik_keyframe_count,
        unique_bone_names,
        unique_morph_names,
        unique_ik_names,
        bone_tracks,
        morph_tracks,
        decode_warnings,
    };

    Ok((analysis, warnings))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPmdResponse {
    version: f32,
    model_name_jp: String,
    model_name_raw_hex: String,
    model_name_en: String,
    comment: String,
    vertex_count: usize,
    face_count: usize,
    material_count: usize,
    texture_paths: Vec<String>,
    bone_count: usize,
    bone_names: Vec<String>,
    ik_count: usize,
    morph_count: usize,
    morph_names: Vec<String>,
    morph_types: Vec<String>,
    rigid_body_count: usize,
    joint_count: usize,
    #[serde(default)]
    libmmd_logs: Vec<String>,
}

pub fn analyze_pmd_bytes(data: &[u8]) -> Result<(PmdAnalysis, Vec<String>)> {
    if data.len() < 283 || &data[0..3] != b"Pmd" {
        return Err(BridgeError::ParseError {
            format: "pmd".to_string(),
            message: "Invalid or truncated PMD header (expected 'Pmd' magic and >= 283 bytes)"
                .to_string(),
        });
    }
    let mut tmp = tempfile::Builder::new().suffix(".pmd").tempfile()?;
    tmp.write_all(data)?;
    tmp.flush()?;
    let temp_path = tmp.into_temp_path();
    let path_str = temp_path
        .to_str()
        .ok_or_else(|| BridgeError::Internal("Temp PMD path is not valid UTF-8".to_string()))?;
    let c_path = CString::new(path_str)
        .map_err(|e| BridgeError::Internal(format!("Invalid C path: {e}")))?;

    let raw_json = call_bridge_json("pmd", |out_json, out_len, out_err| unsafe {
        mmd_bridge_analyze_pmd_file(c_path.as_ptr(), out_json, out_len, out_err)
    })?;

    let raw: RawPmdResponse = serde_json::from_str(&raw_json)
        .map_err(|e| BridgeError::Internal(format!("Failed to parse C++ PMD JSON: {e}")))?;

    let warnings = raw.libmmd_logs;
    let analysis = PmdAnalysis {
        version: raw.version,
        model_name_jp: raw.model_name_jp,
        model_name_raw_hex: raw.model_name_raw_hex,
        model_name_en: raw.model_name_en,
        comment: raw.comment,
        vertex_count: raw.vertex_count,
        face_count: raw.face_count,
        material_count: raw.material_count,
        texture_paths: raw.texture_paths,
        bone_count: raw.bone_count,
        bone_names: raw.bone_names,
        ik_count: raw.ik_count,
        morph_count: raw.morph_count,
        morph_names: raw.morph_names,
        morph_types: raw.morph_types,
        rigid_body_count: raw.rigid_body_count,
        joint_count: raw.joint_count,
        decode_warnings: Vec::new(),
    };
    Ok((analysis, warnings))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVpdResponse {
    is_pose: bool,
    bone_count: usize,
    morph_count: usize,
    bone_names: Vec<String>,
    morph_names: Vec<String>,
    #[serde(default)]
    libmmd_logs: Vec<String>,
}

pub fn analyze_vpd_bytes(data: &[u8]) -> Result<(VpdAnalysis, Vec<String>)> {
    if !data.starts_with(b"Vocaloid Pose Data file") {
        return Err(BridgeError::ParseError {
            format: "vpd".to_string(),
            message: "Invalid VPD header (expected 'Vocaloid Pose Data file')".to_string(),
        });
    }
    let mut tmp = tempfile::Builder::new().suffix(".vpd").tempfile()?;
    tmp.write_all(data)?;
    tmp.flush()?;
    let temp_path = tmp.into_temp_path();
    let path_str = temp_path
        .to_str()
        .ok_or_else(|| BridgeError::Internal("Temp VPD path is not valid UTF-8".to_string()))?;
    let c_path = CString::new(path_str)
        .map_err(|e| BridgeError::Internal(format!("Invalid C path: {e}")))?;

    let raw_json = call_bridge_json("vpd", |out_json, out_len, out_err| unsafe {
        mmd_bridge_analyze_vpd_file(c_path.as_ptr(), out_json, out_len, out_err)
    })?;

    let raw: RawVpdResponse = serde_json::from_str(&raw_json)
        .map_err(|e| BridgeError::Internal(format!("Failed to parse C++ VPD JSON: {e}")))?;

    let warnings = raw.libmmd_logs;
    let analysis = VpdAnalysis {
        is_pose: raw.is_pose,
        bone_count: raw.bone_count,
        morph_count: raw.morph_count,
        bone_names: raw.bone_names,
        morph_names: raw.morph_names,
        decode_warnings: Vec::new(),
    };
    Ok((analysis, warnings))
}
