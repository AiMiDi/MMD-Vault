use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;

pub const COMPATIBILITY_DISCLAIMER: &str = "Name coverage check only. Pose, proportions, IK, bone hierarchy, physics simulation, and mesh clipping are NOT verified and require independent validation.";

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("libMMD native backend is unavailable in this build ({0})")]
    BackendUnavailable(String),

    #[error("unsupported or unrecognized MMD format: {0}")]
    UnsupportedFormat(String),

    #[error("BLAKE3 hash mismatch: expected {expected}, actual {actual}")]
    HashMismatch { expected: String, actual: String },

    #[error("truncated or out-of-bounds MMD input: {0}")]
    TruncatedInput(String),

    #[error("failed to parse {format}: {message}")]
    ParseError { format: String, message: String },

    #[error("native libMMD OOM or exception: {0}")]
    NativeException(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("internal serialization error: {0}")]
    Internal(String),
}

impl BridgeError {
    pub fn error_code(&self) -> &'static str {
        match self {
            BridgeError::BackendUnavailable(_) => "BACKEND_UNAVAILABLE",
            BridgeError::UnsupportedFormat(_) => "UNSUPPORTED_FORMAT",
            BridgeError::HashMismatch { .. } => "HASH_MISMATCH",
            BridgeError::TruncatedInput(_) => "TRUNCATED_FILE",
            BridgeError::ParseError { .. } => "PARSE_ERROR",
            BridgeError::NativeException(_) => "NATIVE_EXCEPTION",
            BridgeError::Io(_) => "IO_ERROR",
            BridgeError::Internal(_) => "INTERNAL_ERROR",
        }
    }
}

pub type Result<T> = std::result::Result<T, BridgeError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MmdFormat {
    Pmx,
    Vmd,
    Pmd,
    Vpd,
}

impl MmdFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            MmdFormat::Pmx => "pmx",
            MmdFormat::Vmd => "vmd",
            MmdFormat::Pmd => "pmd",
            MmdFormat::Vpd => "vpd",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pmx" => Some(MmdFormat::Pmx),
            "vmd" => Some(MmdFormat::Vmd),
            "pmd" => Some(MmdFormat::Pmd),
            "vpd" => Some(MmdFormat::Vpd),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub available: bool,
    pub backend: String,
    pub parser_build_id: String,
    pub schema_version: u32,
    pub arch: String,
    pub os: String,
    pub supports_pmx: bool,
    pub supports_vmd: bool,
    pub supports_pmd: bool,
    pub supports_vpd: bool,
    pub lib_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxMaterialSummary {
    pub index: usize,
    pub name_jp: String,
    pub name_en: String,
    pub face_count: usize,
    pub texture_index: i32,
    pub sphere_texture_index: i32,
    pub toon_mode: u8,
    pub toon_texture_index: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxBoneEntry {
    pub index: usize,
    pub name_jp: String,
    pub name_en: String,
    pub raw_bytes_hex: String,
    pub parent_index: i32,
    pub deform_depth: i32,
    pub flags: u16,
    pub is_ik: bool,
    pub ik_link_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxMorphEntry {
    pub index: usize,
    pub name_jp: String,
    pub name_en: String,
    pub raw_bytes_hex: String,
    pub panel: u8,
    pub morph_type: String,
    pub element_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxAnalysis {
    pub version: f32,
    pub encoding: String,
    pub model_name_jp: String,
    pub model_name_en: String,
    pub comment: String,
    pub comment_en: String,
    pub vertex_count: usize,
    pub face_count: usize,
    pub material_count: usize,
    pub texture_paths: Vec<String>,
    pub materials: Vec<PmxMaterialSummary>,
    pub bone_count: usize,
    pub bone_names: Vec<String>,
    pub bones: Vec<PmxBoneEntry>,
    pub ik_count: usize,
    pub morph_count: usize,
    pub morph_names: Vec<String>,
    pub morph_types: Vec<String>,
    pub morphs: Vec<PmxMorphEntry>,
    pub display_frame_count: usize,
    pub rigid_body_count: usize,
    pub joint_count: usize,
    pub soft_body_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmdTrackNameEntry {
    pub name: String,
    pub raw_bytes_hex: String,
    pub raw_byte_len: usize,
    pub keyframe_count: usize,
    pub frame_min: u32,
    pub frame_max: u32,
    pub may_be_sjis_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmdAnalysis {
    pub version: String,
    pub header_text: String,
    pub target_model_name: String,
    pub target_model_name_raw_hex: String,
    pub is_camera_only: bool,
    pub is_pose: bool,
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
    pub unique_ik_names: Vec<String>,
    pub bone_tracks: Vec<VmdTrackNameEntry>,
    pub morph_tracks: Vec<VmdTrackNameEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmdAnalysis {
    pub version: f32,
    pub model_name_jp: String,
    pub model_name_raw_hex: String,
    pub model_name_en: String,
    pub comment: String,
    pub vertex_count: usize,
    pub face_count: usize,
    pub material_count: usize,
    pub texture_paths: Vec<String>,
    pub bone_count: usize,
    pub bone_names: Vec<String>,
    pub ik_count: usize,
    pub morph_count: usize,
    pub morph_names: Vec<String>,
    pub morph_types: Vec<String>,
    pub rigid_body_count: usize,
    pub joint_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VpdAnalysis {
    pub is_pose: bool,
    pub bone_count: usize,
    pub morph_count: usize,
    pub bone_names: Vec<String>,
    pub morph_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decode_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AnalysisSummary {
    Pmx(PmxAnalysis),
    Vmd(VmdAnalysis),
    Pmd(PmdAnalysis),
    Vpd(VpdAnalysis),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisOutput {
    pub status: String,
    pub format: MmdFormat,
    pub file_hash: String,
    pub file_size: usize,
    pub parser_build_id: String,
    pub backend: String,
    pub schema_version: u32,
    pub generated_at: String,
    pub warnings: Vec<String>,
    pub summary: AnalysisSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExactMatchEntry {
    pub vmd_name: String,
    pub pmx_name: String,
    pub pmx_index: usize,
    pub keyframe_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AliasCandidateEntry {
    pub vmd_name: String,
    pub pmx_name: String,
    pub pmx_index: usize,
    pub match_reason: String,
    pub keyframe_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SjisTruncationWarning {
    pub track_kind: String, // "bone" | "morph"
    pub vmd_name: String,
    pub vmd_raw_bytes_hex: String,
    pub candidate_pmx_names: Vec<String>,
    pub candidate_pmx_indices: Vec<usize>,
    pub keyframe_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateNameAmbiguity {
    pub track_kind: String, // "bone" | "morph"
    pub name: String,
    pub pmx_indices: Vec<usize>,
    pub keyframe_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingTrackEntry {
    pub name: String,
    pub raw_bytes_hex: String,
    pub keyframe_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityReport {
    pub not_applicable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason: Option<String>,
    pub pmx_model_name: String,
    pub vmd_target_model_name: String,
    pub total_vmd_unique_bones: usize,
    pub total_vmd_unique_morphs: usize,
    pub vmd_bone_keyframe_count: usize,
    pub vmd_morph_keyframe_count: usize,
    pub exact_bone_matches: Vec<ExactMatchEntry>,
    pub exact_morph_matches: Vec<ExactMatchEntry>,
    pub alias_bone_candidates: Vec<AliasCandidateEntry>,
    pub alias_morph_candidates: Vec<AliasCandidateEntry>,
    pub sjis_truncation_warnings: Vec<SjisTruncationWarning>,
    pub duplicate_bone_ambiguities: Vec<DuplicateNameAmbiguity>,
    pub duplicate_morph_ambiguities: Vec<DuplicateNameAmbiguity>,
    pub missing_bones: Vec<MissingTrackEntry>,
    pub missing_morphs: Vec<MissingTrackEntry>,
    pub bone_exact_coverage: f64,
    pub bone_candidate_coverage: f64,
    pub morph_exact_coverage: f64,
    pub morph_candidate_coverage: f64,
    pub physics_verified: bool,
    pub disclaimer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyBaselineDiff {
    pub baseline_file_hash: String,
    pub baseline_model_name: String,
    pub vertex_delta: i64,
    pub face_delta: i64,
    pub material_delta: i64,
    pub texture_delta: i64,
    pub bone_delta: i64,
    pub ik_delta: i64,
    pub morph_delta: i64,
    pub display_frame_delta: i64,
    pub rigid_body_delta: i64,
    pub joint_delta: i64,
    pub soft_body_delta: i64,
    pub added_bones: Vec<String>,
    pub removed_bones: Vec<String>,
    pub added_morphs: Vec<String>,
    pub removed_morphs: Vec<String>,
    pub added_textures: Vec<String>,
    pub removed_textures: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyVerificationReport {
    pub ok: bool,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_hash: Option<String>,
    pub parser_build_id: String,
    pub backend: String,
    pub schema_version: u32,
    pub generated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmx_summary: Option<PmxAnalysis>,
    pub missing_textures: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_diff: Option<AssemblyBaselineDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motion_compat: Option<CompatibilityReport>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub physics_verified: bool,
    pub disclaimer: String,
}
