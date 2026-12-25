use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ScannerPmxError};
use crate::pmx::{
    normalize_pmx_rel_path, PmxEncoding, PmxHeader, PmxJoint, PmxMaterial, PmxModelInfo,
    PmxMorphType, PmxPhysicsMode, PmxQuickStats, PmxRigidBody, PmxRigidBodyShape, PmxWeight,
    PmxWeightType,
};

const PMX_MAGIC: &[u8; 4] = b"PMX ";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullPmxVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub additional_vec4s: Vec<[f32; 4]>,
    pub weight: PmxWeight,
    pub edge_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxIkLink {
    pub bone_index: i32,
    pub has_limits: u8,
    pub limit_min: Option<[f32; 3]>,
    pub limit_max: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxBoneIk {
    pub target_index: i32,
    pub loop_count: i32,
    pub limit_radian: f32,
    pub links: Vec<PmxIkLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullPmxBone {
    pub name_jp: String,
    pub name_en: String,
    pub position: [f32; 3],
    pub parent_index: i32,
    pub layer: i32,
    pub flags: u16,
    pub tail_bone_index: Option<i32>,
    pub tail_offset: Option<[f32; 3]>,
    pub inherit_parent_index: Option<i32>,
    pub inherit_weight: Option<f32>,
    pub fixed_axis: Option<[f32; 3]>,
    pub local_x: Option<[f32; 3]>,
    pub local_z: Option<[f32; 3]>,
    pub external_parent_key: Option<i32>,
    pub ik: Option<PmxBoneIk>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMorphOffset {
    pub morph_index: i32,
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VertexMorphOffset {
    pub vertex_index: u32,
    pub translation: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoneMorphOffset {
    pub bone_index: i32,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UvMorphOffset {
    pub vertex_index: u32,
    pub floats: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialMorphOffset {
    pub material_index: i32,
    pub calc_mode: u8,
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub specular_strength: f32,
    pub ambient: [f32; 3],
    pub edge_color: [f32; 4],
    pub edge_size: f32,
    pub texture_tint: [f32; 4],
    pub env_tint: [f32; 4],
    pub toon_tint: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpulseMorphOffset {
    pub rigid_body_index: i32,
    pub is_local: u8,
    pub velocity: [f32; 3],
    pub torque: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FullPmxMorphOffsets {
    Group(Vec<GroupMorphOffset>),
    Vertex(Vec<VertexMorphOffset>),
    Bone(Vec<BoneMorphOffset>),
    Uv(Vec<UvMorphOffset>),
    Material(Vec<MaterialMorphOffset>),
    Flip(Vec<GroupMorphOffset>),
    Impulse(Vec<ImpulseMorphOffset>),
}

impl FullPmxMorphOffsets {
    pub fn len(&self) -> usize {
        match self {
            Self::Group(v) | Self::Flip(v) => v.len(),
            Self::Vertex(v) => v.len(),
            Self::Bone(v) => v.len(),
            Self::Uv(v) => v.len(),
            Self::Material(v) => v.len(),
            Self::Impulse(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullPmxMorph {
    pub name_jp: String,
    pub name_en: String,
    pub panel: u8,
    pub morph_type: PmxMorphType,
    pub offsets: FullPmxMorphOffsets,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayFrameElement {
    pub is_morph: bool,
    pub index: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullPmxDisplayFrame {
    pub name_jp: String,
    pub name_en: String,
    pub special_flag: u8,
    pub elements: Vec<DisplayFrameElement>,
}

/// Lossless full-fidelity PMX 2.0/2.1 document representation preserving every section
/// (including exact triangle face indices, additional vec4s, full bone flags/IK, morph offsets,
/// display frames, rigid bodies, and joints) and explicitly recording unsupported softbody/trailing data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullPmxDocument {
    pub header: PmxHeader,
    pub extra_globals: Vec<u8>,
    pub model_info: PmxModelInfo,
    pub vertices: Vec<FullPmxVertex>,
    pub indices: Vec<u32>,
    pub textures: Vec<String>,
    pub materials: Vec<PmxMaterial>,
    pub bones: Vec<FullPmxBone>,
    pub morphs: Vec<FullPmxMorph>,
    pub display_frames: Vec<FullPmxDisplayFrame>,
    pub rigid_bodies: Vec<PmxRigidBody>,
    pub joints: Vec<PmxJoint>,
    pub soft_body_count: usize,
    pub has_soft_body_section: bool,
    pub trailing_bytes_len: usize,
}

impl FullPmxDocument {
    pub fn quick_stats(&self) -> PmxQuickStats {
        let model_name = display_name(&self.model_info.name_jp, &self.model_info.name_en);
        PmxQuickStats {
            vertex_count: self.vertices.len(),
            face_count: self.indices.len() / 3,
            material_count: self.materials.len(),
            bone_count: self.bones.len(),
            morph_count: self.morphs.len(),
            rigid_body_count: self.rigid_bodies.len(),
            joint_count: self.joints.len(),
            texture_count: self.textures.len(),
            model_name,
            pmx_version: self.header.version,
        }
    }

    pub fn referenced_textures(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(self.textures.len());
        for raw in &self.textures {
            let norm = normalize_pmx_rel_path(raw);
            if !norm.is_empty() && seen.insert(norm.to_lowercase()) {
                out.push(norm);
            }
        }
        out
    }

    /// Computes `[start_index, end_index)` slices inside `self.indices` for every material.
    pub fn material_index_ranges(&self) -> Vec<(usize, usize)> {
        let mut ranges = Vec::with_capacity(self.materials.len());
        let mut cursor = 0usize;
        for mat in &self.materials {
            let cnt = mat.face_index_count.max(0) as usize;
            let end = cursor.saturating_add(cnt).min(self.indices.len());
            ranges.push((cursor.min(self.indices.len()), end));
            cursor = end;
        }
        ranges
    }

    /// Checks whether this document contains soft bodies or unknown trailing/extension bytes
    /// that cannot be safely written or assembled without data loss.
    pub fn ensure_writable(&self, context: &str) -> Result<()> {
        if !self.extra_globals.is_empty() {
            return Err(ScannerPmxError::UnsupportedFormat(format!(
                "{context}: PMX has {} unknown extra header global bytes",
                self.extra_globals.len()
            )));
        }
        if self.soft_body_count > 0 {
            return Err(ScannerPmxError::UnsupportedFormat(format!(
                "{context}: PMX 2.1 contains {} soft bodies; refusing to write/assemble to prevent data loss",
                self.soft_body_count
            )));
        }
        if self.trailing_bytes_len > 0 {
            return Err(ScannerPmxError::UnsupportedFormat(format!(
                "{context}: PMX contains {} unknown trailing bytes after standard sections; refusing to write/assemble to prevent data loss",
                self.trailing_bytes_len
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxIntegrityReport {
    pub valid: bool,
    pub vertex_count: usize,
    pub face_count: usize,
    pub orphan_vertex_count: usize,
    pub zero_area_face_count: usize,
    pub material_face_sum_matches: bool,
    pub out_of_bounds_errors: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartExtractionReport {
    pub part_name: String,
    pub selected_material_indices: Vec<usize>,
    pub selected_material_names: Vec<String>,
    pub source_stats: PmxQuickStats,
    pub extracted_stats: PmxQuickStats,
    pub retained_bones: usize,
    pub retained_morphs: usize,
    pub retained_rigid_bodies: usize,
    pub retained_joints: usize,
    pub referenced_textures: Vec<String>,
    pub integrity: PmxIntegrityReport,
    pub round_trip_verified: bool,
}

#[derive(Debug, Clone)]
pub struct PmxPartExtractResult {
    pub pmx_bytes: Vec<u8>,
    pub pmx_blake3: String,
    pub stats: PmxQuickStats,
    pub referenced_textures: Vec<String>,
    pub report: PartExtractionReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextureCollision {
    pub path: String,
    pub existing_source: String,
    pub existing_hash: String,
    pub colliding_source: String,
    pub colliding_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TexturePathRewrite {
    pub source_label: String,
    pub original_path: String,
    pub rewritten_path: String,
    pub blake3_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxSidecarFileRef {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxMorphHeaderEntry {
    pub index: usize,
    pub name_jp: String,
    pub name_en: String,
    pub panel: u8,
    pub morph_type: PmxMorphType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxPartExactMapping {
    pub part_pmx_blake3: String,
    pub vertex_old_indices: Vec<u32>,
    pub material_old_indices: Vec<usize>,
    pub material_orig_tex_indices: Vec<[i32; 3]>,
    pub bone_old_indices: Vec<i32>,
    pub morph_old_indices: Vec<i32>,
    pub morph_offset_ordinals: BTreeMap<usize, Vec<usize>>,
    pub rigid_body_old_indices: Vec<i32>,
    pub joint_old_indices: Vec<i32>,
    /// Original vertex bone slots for any vertex where a 0-weight bone index was dropped during extraction.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vertex_orig_bones: BTreeMap<u32, [i32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxExactRestoreManifest {
    pub schema_version: u32,
    pub source_commit_id: String,
    pub source_file_id: String,
    pub source_rel_path: String,
    pub source_pmx_blake3: String,
    pub header: PmxHeader,
    pub extra_globals: Vec<u8>,
    pub has_soft_body_section: bool,
    pub model_info: PmxModelInfo,
    pub textures: Vec<String>,
    pub unreferenced_files: Vec<PmxSidecarFileRef>,
    pub vertex_count: usize,
    pub index_count: usize,
    pub material_count: usize,
    pub bone_count: usize,
    pub morph_count: usize,
    pub display_frame_count: usize,
    pub rigid_body_count: usize,
    pub joint_count: usize,
    pub display_frames: Vec<FullPmxDisplayFrame>,
    pub morph_headers: Vec<PmxMorphHeaderEntry>,
    pub part_mapping: PmxPartExactMapping,
    #[serde(default)]
    pub orphan_vertices: Vec<(u32, FullPmxVertex)>,
    #[serde(default)]
    pub unassigned_bones: Vec<(usize, FullPmxBone)>,
    #[serde(default)]
    pub unassigned_morphs: Vec<(usize, FullPmxMorph)>,
    #[serde(default)]
    pub unassigned_rigid_bodies: Vec<(usize, PmxRigidBody)>,
    #[serde(default)]
    pub unassigned_joints: Vec<(usize, PmxJoint)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxExactRestoreSourceContext {
    pub source_commit_id: String,
    pub source_file_id: String,
    pub source_rel_path: String,
    pub source_pmx_blake3: String,
    #[serde(default)]
    pub unreferenced_files: Vec<PmxSidecarFileRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmxAssemblyMode {
    #[default]
    FreeCompose,
    ExactRestore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmxTexturePolicy {
    PreserveAliases,
    Dedup,
    #[default]
    RewriteOnCollision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PmxDisplayFramePolicy {
    #[default]
    MergeByName,
    Prefix,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxModelInfoOverride {
    #[serde(default = "default_true_bool")]
    pub preserve_from_base: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_jp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_jp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_en: Option<String>,
}

impl Default for PmxModelInfoOverride {
    fn default() -> Self {
        Self {
            preserve_from_base: true,
            name_jp: None,
            name_en: None,
            comment_jp: None,
            comment_en: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PmxExactRestorePartInput {
    pub label: String,
    pub part_pmx_bytes: Vec<u8>,
    pub manifest: PmxExactRestoreManifest,
}

#[derive(Debug, Clone)]
pub struct PmxAssemblyInput {
    pub label: String,
    pub doc: FullPmxDocument,
    /// Optional normalized relative texture path -> BLAKE3 hash for collision detection.
    pub texture_hashes: HashMap<String, String>,
    /// Optional base material indices to exclude when merging this addon (e.g. replacing a base slot).
    pub strip_base_materials: Vec<usize>,
    /// Optional slot key (e.g. `"hair"`, `"outfit"`, `"ears"`) used for `"slot:<key>"` matching in `material_draw_order`.
    pub slot_key: Option<String>,
    /// Optional raw PMX bytes BLAKE3 hash of this part for `exact_restore` integrity checks.
    pub part_pmx_blake3: Option<String>,
    /// Optional exact-restore manifest captured when this part was split from a source PMX.
    pub exact_restore_manifest: Option<PmxExactRestoreManifest>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxAssemblyOptions {
    /// Legacy convenience flag; used when `texture_policy` is `None`.
    /// When `false` (default), same-path different-content texture collisions return `PATH_COLLISION`.
    /// When `true`, colliding addon textures are rewritten to `parts/<label>/<orig>`.
    #[serde(default)]
    pub allow_texture_rewrite: bool,
    #[serde(default)]
    pub mode: PmxAssemblyMode,
    #[serde(default)]
    pub strict_exact_restore: bool,
    #[serde(default)]
    pub material_draw_order: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_info: Option<PmxModelInfoOverride>,
    /// Optional explicit texture policy; when `None`, falls back to `allow_texture_rewrite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_policy: Option<PmxTexturePolicy>,
    #[serde(default)]
    pub display_frame_policy: PmxDisplayFramePolicy,
    #[serde(default)]
    pub extra_asset_paths: Vec<String>,
    /// Optional slot key label for the base PMX when matching `"slot:<key>"` in `material_draw_order`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_slot_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyVerificationReport {
    pub ok: bool,
    pub output_name: String,
    pub base_stats: PmxQuickStats,
    pub merged_stats: PmxQuickStats,
    pub merged_addon_labels: Vec<String>,
    pub shared_bones_mapped: usize,
    pub added_bones: usize,
    pub new_orphan_vertices: usize,
    pub new_zero_area_faces: usize,
    pub texture_collisions: Vec<TextureCollision>,
    pub texture_rewrites: Vec<TexturePathRewrite>,
    pub integrity: PmxIntegrityReport,
    pub round_trip_verified: bool,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub exact_restore_attempted: bool,
    #[serde(default)]
    pub exact_restore_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_blake3: Option<String>,
    #[serde(default)]
    pub fallback_to_free_compose: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    #[serde(default)]
    pub preserved_extra_assets: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PmxAssemblyResult {
    pub pmx_bytes: Vec<u8>,
    pub pmx_blake3: String,
    pub stats: PmxQuickStats,
    pub referenced_textures: Vec<String>,
    pub extra_asset_paths: Vec<String>,
    pub verification: AssemblyVerificationReport,
}

/// Parses a PMX 2.0/2.1 file into a lossless `FullPmxDocument` strictly read-only.
pub fn parse_full_pmx_file(path: &Path) -> Result<FullPmxDocument> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_full_pmx_bytes(&data)
}

/// Parses PMX 2.0/2.1 binary bytes into a lossless `FullPmxDocument`.
pub fn parse_full_pmx_bytes(data: &[u8]) -> Result<FullPmxDocument> {
    let mut r = FullReader::new(data);

    let magic = r.read_bytes(4)?;
    if magic != PMX_MAGIC {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid PMX magic bytes: {:?}",
            magic
        )));
    }
    let version = r.read_f32()?;
    if (version - 2.0).abs() > 0.01 && (version - 2.1).abs() > 0.01 {
        return Err(ScannerPmxError::UnsupportedPmx(format!(
            "Unsupported PMX version {version:.2}"
        )));
    }
    let globals_count = r.read_u8()? as usize;
    if globals_count < 8 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "PMX globals count must be >= 8, got {globals_count}"
        )));
    }
    let globals = r.read_bytes(globals_count)?;
    let extra_globals = if globals_count > 8 {
        globals[8..].to_vec()
    } else {
        Vec::new()
    };

    let encoding = match globals[0] {
        0 => PmxEncoding::Utf16Le,
        1 => PmxEncoding::Utf8,
        other => {
            return Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid PMX encoding byte {other}"
            )))
        }
    };
    let additional_vec4_count = globals[1];
    if additional_vec4_count > 4 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid additional vec4 count {additional_vec4_count}"
        )));
    }
    let vertex_index_size = validate_idx_size("vertex", globals[2])?;
    let texture_index_size = validate_idx_size("texture", globals[3])?;
    let material_index_size = validate_idx_size("material", globals[4])?;
    let bone_index_size = validate_idx_size("bone", globals[5])?;
    let morph_index_size = validate_idx_size("morph", globals[6])?;
    let rigid_body_index_size = validate_idx_size("rigid_body", globals[7])?;

    let header = PmxHeader {
        version,
        encoding,
        additional_vec4_count,
        vertex_index_size,
        texture_index_size,
        material_index_size,
        bone_index_size,
        morph_index_size,
        rigid_body_index_size,
    };

    let model_info = PmxModelInfo {
        name_jp: r.read_text(encoding)?,
        name_en: r.read_text(encoding)?,
        comment_jp: r.read_text(encoding)?,
        comment_en: r.read_text(encoding)?,
    };

    // Vertices
    let vertex_count = r.read_count("vertices")?;
    let mut vertices = Vec::with_capacity(vertex_count.min(350_000));
    for _ in 0..vertex_count {
        let position = r.read_vec3()?;
        let normal = r.read_vec3()?;
        let uv = r.read_vec2()?;
        let mut additional_vec4s = Vec::with_capacity(additional_vec4_count as usize);
        for _ in 0..additional_vec4_count {
            additional_vec4s.push(r.read_vec4()?);
        }
        let wt = r.read_u8()?;
        let weight = match wt {
            0 => {
                let b0 = r.read_signed_idx(bone_index_size)?;
                PmxWeight {
                    weight_type: PmxWeightType::Bdef1,
                    bones: [b0, -1, -1, -1],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            1 => {
                let b0 = r.read_signed_idx(bone_index_size)?;
                let b1 = r.read_signed_idx(bone_index_size)?;
                let w0 = r.read_f32()?;
                PmxWeight {
                    weight_type: PmxWeightType::Bdef2,
                    bones: [b0, b1, -1, -1],
                    weights: [w0, 1.0 - w0, 0.0, 0.0],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            2 | 4 => {
                let b0 = r.read_signed_idx(bone_index_size)?;
                let b1 = r.read_signed_idx(bone_index_size)?;
                let b2 = r.read_signed_idx(bone_index_size)?;
                let b3 = r.read_signed_idx(bone_index_size)?;
                let w0 = r.read_f32()?;
                let w1 = r.read_f32()?;
                let w2 = r.read_f32()?;
                let w3 = r.read_f32()?;
                PmxWeight {
                    weight_type: if wt == 2 {
                        PmxWeightType::Bdef4
                    } else {
                        PmxWeightType::Qdef
                    },
                    bones: [b0, b1, b2, b3],
                    weights: [w0, w1, w2, w3],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            3 => {
                let b0 = r.read_signed_idx(bone_index_size)?;
                let b1 = r.read_signed_idx(bone_index_size)?;
                let w0 = r.read_f32()?;
                let c = r.read_vec3()?;
                let r0 = r.read_vec3()?;
                let r1 = r.read_vec3()?;
                PmxWeight {
                    weight_type: PmxWeightType::Sdef,
                    bones: [b0, b1, -1, -1],
                    weights: [w0, 1.0 - w0, 0.0, 0.0],
                    sdef_c: Some(c),
                    sdef_r0: Some(r0),
                    sdef_r1: Some(r1),
                }
            }
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown vertex weight type {other} at offset {}",
                    r.offset
                )))
            }
        };
        let edge_scale = r.read_f32()?;
        vertices.push(FullPmxVertex {
            position,
            normal,
            uv,
            additional_vec4s,
            weight,
            edge_scale,
        });
    }

    // Faces (exact vertex indices)
    let face_index_count = r.read_count("faces")?;
    let mut indices = Vec::with_capacity(face_index_count.min(2_000_000));
    for _ in 0..face_index_count {
        indices.push(r.read_vertex_idx(vertex_index_size)?);
    }

    // Textures
    let texture_count = r.read_count("textures")?;
    let mut textures = Vec::with_capacity(texture_count.min(4096));
    for _ in 0..texture_count {
        textures.push(r.read_text(encoding)?);
    }

    // Materials
    let material_count = r.read_count("materials")?;
    let mut materials = Vec::with_capacity(material_count.min(4096));
    for _ in 0..material_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let diffuse = r.read_vec4()?;
        let specular = r.read_vec3()?;
        let specular_strength = r.read_f32()?;
        let ambient = r.read_vec3()?;
        let draw_flags = r.read_u8()?;
        let edge_color = r.read_vec4()?;
        let edge_scale = r.read_f32()?;
        let texture_index = r.read_signed_idx(texture_index_size)?;
        let sphere_texture_index = r.read_signed_idx(texture_index_size)?;
        let sphere_mode = r.read_u8()?;
        let toon_flag = r.read_u8()?;
        let (toon_is_internal, toon_index) = match toon_flag {
            0 => (false, r.read_signed_idx(texture_index_size)?),
            1 => (true, r.read_u8()? as i32),
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Invalid toon flag {other} at offset {}",
                    r.offset
                )))
            }
        };
        let memo = r.read_text(encoding)?;
        let face_index_count = r.read_i32()?;
        materials.push(PmxMaterial {
            name_jp,
            name_en,
            diffuse,
            specular,
            specular_strength,
            ambient,
            draw_flags,
            edge_color,
            edge_scale,
            texture_index,
            sphere_texture_index,
            sphere_mode,
            toon_is_internal,
            toon_index,
            memo,
            face_index_count,
            face_count: face_index_count / 3,
        });
    }

    // Bones (full lossless payload!)
    let bone_count = r.read_count("bones")?;
    let mut bones = Vec::with_capacity(bone_count.min(8192));
    for _ in 0..bone_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let position = r.read_vec3()?;
        let parent_index = r.read_signed_idx(bone_index_size)?;
        let layer = r.read_i32()?;
        let flags = r.read_u16()?;

        let (tail_bone_index, tail_offset) = if (flags & 0x0001) != 0 {
            (Some(r.read_signed_idx(bone_index_size)?), None)
        } else {
            (None, Some(r.read_vec3()?))
        };

        let (inherit_parent_index, inherit_weight) = if (flags & (0x0100 | 0x0200)) != 0 {
            (Some(r.read_signed_idx(bone_index_size)?), Some(r.read_f32()?))
        } else {
            (None, None)
        };

        let fixed_axis = if (flags & 0x0400) != 0 {
            Some(r.read_vec3()?)
        } else {
            None
        };

        let (local_x, local_z) = if (flags & 0x0800) != 0 {
            (Some(r.read_vec3()?), Some(r.read_vec3()?))
        } else {
            (None, None)
        };

        let external_parent_key = if (flags & 0x2000) != 0 {
            Some(r.read_i32()?)
        } else {
            None
        };

        let ik = if (flags & 0x0020) != 0 {
            let target_index = r.read_signed_idx(bone_index_size)?;
            let loop_count = r.read_i32()?;
            let limit_radian = r.read_f32()?;
            let link_count = r.read_count("IK links")?;
            let mut links = Vec::with_capacity(link_count);
            for _ in 0..link_count {
                let link_bone = r.read_signed_idx(bone_index_size)?;
                let has_limits = r.read_u8()?;
                let (limit_min, limit_max) = if has_limits != 0 {
                    (Some(r.read_vec3()?), Some(r.read_vec3()?))
                } else {
                    (None, None)
                };
                links.push(PmxIkLink {
                    bone_index: link_bone,
                    has_limits,
                    limit_min,
                    limit_max,
                });
            }
            Some(PmxBoneIk {
                target_index,
                loop_count,
                limit_radian,
                links,
            })
        } else {
            None
        };

        bones.push(FullPmxBone {
            name_jp,
            name_en,
            position,
            parent_index,
            layer,
            flags,
            tail_bone_index,
            tail_offset,
            inherit_parent_index,
            inherit_weight,
            fixed_axis,
            local_x,
            local_z,
            external_parent_key,
            ik,
        });
    }

    // Morphs (full lossless offsets!)
    let morph_count = r.read_count("morphs")?;
    let mut morphs = Vec::with_capacity(morph_count.min(4096));
    for _ in 0..morph_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let panel = r.read_u8()?;
        let mt_raw = r.read_u8()?;
        let morph_type = morph_type_from_u8(mt_raw);
        let offset_count = r.read_count("morph offsets")?;

        let offsets = match mt_raw {
            0 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(GroupMorphOffset {
                        morph_index: r.read_signed_idx(morph_index_size)?,
                        weight: r.read_f32()?,
                    });
                }
                FullPmxMorphOffsets::Group(v)
            }
            1 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(VertexMorphOffset {
                        vertex_index: r.read_vertex_idx(vertex_index_size)?,
                        translation: r.read_vec3()?,
                    });
                }
                FullPmxMorphOffsets::Vertex(v)
            }
            2 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(BoneMorphOffset {
                        bone_index: r.read_signed_idx(bone_index_size)?,
                        translation: r.read_vec3()?,
                        rotation: r.read_vec4()?,
                    });
                }
                FullPmxMorphOffsets::Bone(v)
            }
            3..=7 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(UvMorphOffset {
                        vertex_index: r.read_vertex_idx(vertex_index_size)?,
                        floats: r.read_vec4()?,
                    });
                }
                FullPmxMorphOffsets::Uv(v)
            }
            8 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(MaterialMorphOffset {
                        material_index: r.read_signed_idx(material_index_size)?,
                        calc_mode: r.read_u8()?,
                        diffuse: r.read_vec4()?,
                        specular: r.read_vec3()?,
                        specular_strength: r.read_f32()?,
                        ambient: r.read_vec3()?,
                        edge_color: r.read_vec4()?,
                        edge_size: r.read_f32()?,
                        texture_tint: r.read_vec4()?,
                        env_tint: r.read_vec4()?,
                        toon_tint: r.read_vec4()?,
                    });
                }
                FullPmxMorphOffsets::Material(v)
            }
            9 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(GroupMorphOffset {
                        morph_index: r.read_signed_idx(morph_index_size)?,
                        weight: r.read_f32()?,
                    });
                }
                FullPmxMorphOffsets::Flip(v)
            }
            10 => {
                let mut v = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    v.push(ImpulseMorphOffset {
                        rigid_body_index: r.read_signed_idx(rigid_body_index_size)?,
                        is_local: r.read_u8()?,
                        velocity: r.read_vec3()?,
                        torque: r.read_vec3()?,
                    });
                }
                FullPmxMorphOffsets::Impulse(v)
            }
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown morph type {other} at offset {}",
                    r.offset
                )))
            }
        };

        morphs.push(FullPmxMorph {
            name_jp,
            name_en,
            panel,
            morph_type,
            offsets,
        });
    }

    // Display frames
    let frame_count = r.read_count("display frames")?;
    let mut display_frames = Vec::with_capacity(frame_count);
    for _ in 0..frame_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let special_flag = r.read_u8()?;
        let elem_count = r.read_count("display frame elements")?;
        let mut elements = Vec::with_capacity(elem_count);
        for _ in 0..elem_count {
            let et = r.read_u8()?;
            match et {
                0 => elements.push(DisplayFrameElement {
                    is_morph: false,
                    index: r.read_signed_idx(bone_index_size)?,
                }),
                1 => elements.push(DisplayFrameElement {
                    is_morph: true,
                    index: r.read_signed_idx(morph_index_size)?,
                }),
                other => {
                    return Err(ScannerPmxError::InvalidPmx(format!(
                        "Unknown display frame element type {other}"
                    )))
                }
            }
        }
        display_frames.push(FullPmxDisplayFrame {
            name_jp,
            name_en,
            special_flag,
            elements,
        });
    }

    // Rigid bodies
    let rb_count = r.read_count("rigid bodies")?;
    let mut rigid_bodies = Vec::with_capacity(rb_count);
    for _ in 0..rb_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let bone_index = r.read_signed_idx(bone_index_size)?;
        let group = r.read_u8()?;
        let collision_mask = r.read_u16()?;
        let shape = rb_shape_from_u8(r.read_u8()?);
        let size = r.read_vec3()?;
        let position = r.read_vec3()?;
        let rotation = r.read_vec3()?;
        let mass = r.read_f32()?;
        let linear_damping = r.read_f32()?;
        let angular_damping = r.read_f32()?;
        let restitution = r.read_f32()?;
        let friction = r.read_f32()?;
        let physics_mode = physics_mode_from_u8(r.read_u8()?);
        rigid_bodies.push(PmxRigidBody {
            name_jp,
            name_en,
            bone_index,
            group,
            collision_mask,
            shape,
            size,
            position,
            rotation,
            mass,
            linear_damping,
            angular_damping,
            restitution,
            friction,
            physics_mode,
        });
    }

    // Joints
    let joint_count = r.read_count("joints")?;
    let mut joints = Vec::with_capacity(joint_count);
    for _ in 0..joint_count {
        let name_jp = r.read_text(encoding)?;
        let name_en = r.read_text(encoding)?;
        let joint_type = r.read_u8()?;
        let rigid_body_a = r.read_signed_idx(rigid_body_index_size)?;
        let rigid_body_b = r.read_signed_idx(rigid_body_index_size)?;
        let position = r.read_vec3()?;
        let rotation = r.read_vec3()?;
        let limit_move_min = r.read_vec3()?;
        let limit_move_max = r.read_vec3()?;
        let limit_rot_min = r.read_vec3()?;
        let limit_rot_max = r.read_vec3()?;
        let spring_move = r.read_vec3()?;
        let spring_rot = r.read_vec3()?;
        joints.push(PmxJoint {
            name_jp,
            name_en,
            joint_type,
            rigid_body_a,
            rigid_body_b,
            position,
            rotation,
            limit_move_min,
            limit_move_max,
            limit_rot_min,
            limit_rot_max,
            spring_move,
            spring_rot,
        });
    }

    // Soft bodies (PMX 2.1) & unknown trailing bytes detection
    let mut soft_body_count = 0usize;
    let mut has_soft_body_section = false;
    if version >= 2.09 && r.remaining() >= 4 {
        has_soft_body_section = true;
        soft_body_count = r.read_count("soft bodies")?;
    }
    let trailing_bytes_len = r.remaining();

    Ok(FullPmxDocument {
        header,
        extra_globals,
        model_info,
        vertices,
        indices,
        textures,
        materials,
        bones,
        morphs,
        display_frames,
        rigid_bodies,
        joints,
        soft_body_count,
        has_soft_body_section,
        trailing_bytes_len,
    })
}

/// Serializes a `FullPmxDocument` to PMX 2.0/2.1 binary bytes, automatically widening index widths
/// if counts grew, and refusing to drop soft bodies or unknown trailing/extension bytes.
pub fn write_full_pmx_bytes(doc: &FullPmxDocument) -> Result<Vec<u8>> {
    doc.ensure_writable("write_full_pmx_bytes")?;

    let v_idx_sz = required_vertex_idx_size(doc.vertices.len()).max(doc.header.vertex_index_size);
    let t_idx_sz = required_signed_idx_size(doc.textures.len()).max(doc.header.texture_index_size);
    let m_idx_sz = required_signed_idx_size(doc.materials.len()).max(doc.header.material_index_size);
    let b_idx_sz = required_signed_idx_size(doc.bones.len()).max(doc.header.bone_index_size);
    let mo_idx_sz = required_signed_idx_size(doc.morphs.len()).max(doc.header.morph_index_size);
    let rb_idx_sz =
        required_signed_idx_size(doc.rigid_bodies.len()).max(doc.header.rigid_body_index_size);

    let enc = doc.header.encoding;
    let mut w = FullWriter::with_capacity(doc.vertices.len() * 48 + doc.indices.len() * v_idx_sz as usize + 65_536);

    // Header
    w.write_bytes(PMX_MAGIC);
    w.write_f32(doc.header.version);
    w.write_u8(8);
    w.write_u8(match enc {
        PmxEncoding::Utf16Le => 0,
        PmxEncoding::Utf8 => 1,
    });
    w.write_u8(doc.header.additional_vec4_count);
    w.write_u8(v_idx_sz);
    w.write_u8(t_idx_sz);
    w.write_u8(m_idx_sz);
    w.write_u8(b_idx_sz);
    w.write_u8(mo_idx_sz);
    w.write_u8(rb_idx_sz);

    // Model info
    w.write_text(enc, &doc.model_info.name_jp);
    w.write_text(enc, &doc.model_info.name_en);
    w.write_text(enc, &doc.model_info.comment_jp);
    w.write_text(enc, &doc.model_info.comment_en);

    // Vertices
    w.write_i32(doc.vertices.len() as i32);
    let extra_v4 = doc.header.additional_vec4_count as usize;
    for v in &doc.vertices {
        w.write_vec3(v.position);
        w.write_vec3(v.normal);
        w.write_vec2(v.uv);
        for i in 0..extra_v4 {
            let vec4 = v.additional_vec4s.get(i).copied().unwrap_or([0.0; 4]);
            w.write_vec4(vec4);
        }
        match v.weight.weight_type {
            PmxWeightType::Bdef1 => {
                w.write_u8(0);
                w.write_signed_idx(b_idx_sz, v.weight.bones[0])?;
            }
            PmxWeightType::Bdef2 => {
                w.write_u8(1);
                w.write_signed_idx(b_idx_sz, v.weight.bones[0])?;
                w.write_signed_idx(b_idx_sz, v.weight.bones[1])?;
                w.write_f32(v.weight.weights[0]);
            }
            PmxWeightType::Bdef4 => {
                w.write_u8(2);
                for b in v.weight.bones {
                    w.write_signed_idx(b_idx_sz, b)?;
                }
                for wt in v.weight.weights {
                    w.write_f32(wt);
                }
            }
            PmxWeightType::Sdef => {
                w.write_u8(3);
                w.write_signed_idx(b_idx_sz, v.weight.bones[0])?;
                w.write_signed_idx(b_idx_sz, v.weight.bones[1])?;
                w.write_f32(v.weight.weights[0]);
                w.write_vec3(v.weight.sdef_c.unwrap_or([0.0; 3]));
                w.write_vec3(v.weight.sdef_r0.unwrap_or([0.0; 3]));
                w.write_vec3(v.weight.sdef_r1.unwrap_or([0.0; 3]));
            }
            PmxWeightType::Qdef => {
                w.write_u8(4);
                for b in v.weight.bones {
                    w.write_signed_idx(b_idx_sz, b)?;
                }
                for wt in v.weight.weights {
                    w.write_f32(wt);
                }
            }
        }
        w.write_f32(v.edge_scale);
    }

    // Faces
    w.write_i32(doc.indices.len() as i32);
    for &vi in &doc.indices {
        w.write_vertex_idx(v_idx_sz, vi)?;
    }

    // Textures
    w.write_i32(doc.textures.len() as i32);
    for t in &doc.textures {
        w.write_text(enc, t);
    }

    // Materials
    w.write_i32(doc.materials.len() as i32);
    for m in &doc.materials {
        w.write_text(enc, &m.name_jp);
        w.write_text(enc, &m.name_en);
        w.write_vec4(m.diffuse);
        w.write_vec3(m.specular);
        w.write_f32(m.specular_strength);
        w.write_vec3(m.ambient);
        w.write_u8(m.draw_flags);
        w.write_vec4(m.edge_color);
        w.write_f32(m.edge_scale);
        w.write_signed_idx(t_idx_sz, m.texture_index)?;
        w.write_signed_idx(t_idx_sz, m.sphere_texture_index)?;
        w.write_u8(m.sphere_mode);
        if m.toon_is_internal {
            w.write_u8(1);
            w.write_u8(m.toon_index.clamp(0, 255) as u8);
        } else {
            w.write_u8(0);
            w.write_signed_idx(t_idx_sz, m.toon_index)?;
        }
        w.write_text(enc, &m.memo);
        w.write_i32(m.face_index_count);
    }

    // Bones
    w.write_i32(doc.bones.len() as i32);
    for b in &doc.bones {
        w.write_text(enc, &b.name_jp);
        w.write_text(enc, &b.name_en);
        w.write_vec3(b.position);
        w.write_signed_idx(b_idx_sz, b.parent_index)?;
        w.write_i32(b.layer);
        w.write_u16(b.flags);

        if (b.flags & 0x0001) != 0 {
            w.write_signed_idx(b_idx_sz, b.tail_bone_index.unwrap_or(-1))?;
        } else {
            w.write_vec3(b.tail_offset.unwrap_or([0.0; 3]));
        }
        if (b.flags & (0x0100 | 0x0200)) != 0 {
            w.write_signed_idx(b_idx_sz, b.inherit_parent_index.unwrap_or(-1))?;
            w.write_f32(b.inherit_weight.unwrap_or(0.0));
        }
        if (b.flags & 0x0400) != 0 {
            w.write_vec3(b.fixed_axis.unwrap_or([0.0, 1.0, 0.0]));
        }
        if (b.flags & 0x0800) != 0 {
            w.write_vec3(b.local_x.unwrap_or([1.0, 0.0, 0.0]));
            w.write_vec3(b.local_z.unwrap_or([0.0, 0.0, 1.0]));
        }
        if (b.flags & 0x2000) != 0 {
            w.write_i32(b.external_parent_key.unwrap_or(0));
        }
        if (b.flags & 0x0020) != 0 {
            let ik = b.ik.as_ref().ok_or_else(|| {
                ScannerPmxError::InvalidPmx(format!(
                    "Bone '{}' has IK flag 0x0020 without IK payload",
                    b.name_jp
                ))
            })?;
            w.write_signed_idx(b_idx_sz, ik.target_index)?;
            w.write_i32(ik.loop_count);
            w.write_f32(ik.limit_radian);
            w.write_i32(ik.links.len() as i32);
            for link in &ik.links {
                w.write_signed_idx(b_idx_sz, link.bone_index)?;
                w.write_u8(link.has_limits);
                if link.has_limits != 0 {
                    w.write_vec3(link.limit_min.unwrap_or([0.0; 3]));
                    w.write_vec3(link.limit_max.unwrap_or([0.0; 3]));
                }
            }
        }
    }

    // Morphs
    w.write_i32(doc.morphs.len() as i32);
    for mo in &doc.morphs {
        w.write_text(enc, &mo.name_jp);
        w.write_text(enc, &mo.name_en);
        w.write_u8(mo.panel);
        w.write_u8(morph_type_to_u8(mo.morph_type));
        w.write_i32(mo.offsets.len() as i32);
        match &mo.offsets {
            FullPmxMorphOffsets::Group(list) | FullPmxMorphOffsets::Flip(list) => {
                for o in list {
                    w.write_signed_idx(mo_idx_sz, o.morph_index)?;
                    w.write_f32(o.weight);
                }
            }
            FullPmxMorphOffsets::Vertex(list) => {
                for o in list {
                    w.write_vertex_idx(v_idx_sz, o.vertex_index)?;
                    w.write_vec3(o.translation);
                }
            }
            FullPmxMorphOffsets::Bone(list) => {
                for o in list {
                    w.write_signed_idx(b_idx_sz, o.bone_index)?;
                    w.write_vec3(o.translation);
                    w.write_vec4(o.rotation);
                }
            }
            FullPmxMorphOffsets::Uv(list) => {
                for o in list {
                    w.write_vertex_idx(v_idx_sz, o.vertex_index)?;
                    w.write_vec4(o.floats);
                }
            }
            FullPmxMorphOffsets::Material(list) => {
                for o in list {
                    w.write_signed_idx(m_idx_sz, o.material_index)?;
                    w.write_u8(o.calc_mode);
                    w.write_vec4(o.diffuse);
                    w.write_vec3(o.specular);
                    w.write_f32(o.specular_strength);
                    w.write_vec3(o.ambient);
                    w.write_vec4(o.edge_color);
                    w.write_f32(o.edge_size);
                    w.write_vec4(o.texture_tint);
                    w.write_vec4(o.env_tint);
                    w.write_vec4(o.toon_tint);
                }
            }
            FullPmxMorphOffsets::Impulse(list) => {
                for o in list {
                    w.write_signed_idx(rb_idx_sz, o.rigid_body_index)?;
                    w.write_u8(o.is_local);
                    w.write_vec3(o.velocity);
                    w.write_vec3(o.torque);
                }
            }
        }
    }

    // Display frames
    w.write_i32(doc.display_frames.len() as i32);
    for df in &doc.display_frames {
        w.write_text(enc, &df.name_jp);
        w.write_text(enc, &df.name_en);
        w.write_u8(df.special_flag);
        w.write_i32(df.elements.len() as i32);
        for el in &df.elements {
            if el.is_morph {
                w.write_u8(1);
                w.write_signed_idx(mo_idx_sz, el.index)?;
            } else {
                w.write_u8(0);
                w.write_signed_idx(b_idx_sz, el.index)?;
            }
        }
    }

    // Rigid bodies
    w.write_i32(doc.rigid_bodies.len() as i32);
    for rb in &doc.rigid_bodies {
        w.write_text(enc, &rb.name_jp);
        w.write_text(enc, &rb.name_en);
        w.write_signed_idx(b_idx_sz, rb.bone_index)?;
        w.write_u8(rb.group);
        w.write_u16(rb.collision_mask);
        w.write_u8(rb_shape_to_u8(rb.shape));
        w.write_vec3(rb.size);
        w.write_vec3(rb.position);
        w.write_vec3(rb.rotation);
        w.write_f32(rb.mass);
        w.write_f32(rb.linear_damping);
        w.write_f32(rb.angular_damping);
        w.write_f32(rb.restitution);
        w.write_f32(rb.friction);
        w.write_u8(physics_mode_to_u8(rb.physics_mode));
    }

    // Joints
    w.write_i32(doc.joints.len() as i32);
    for j in &doc.joints {
        w.write_text(enc, &j.name_jp);
        w.write_text(enc, &j.name_en);
        w.write_u8(j.joint_type);
        w.write_signed_idx(rb_idx_sz, j.rigid_body_a)?;
        w.write_signed_idx(rb_idx_sz, j.rigid_body_b)?;
        w.write_vec3(j.position);
        w.write_vec3(j.rotation);
        w.write_vec3(j.limit_move_min);
        w.write_vec3(j.limit_move_max);
        w.write_vec3(j.limit_rot_min);
        w.write_vec3(j.limit_rot_max);
        w.write_vec3(j.spring_move);
        w.write_vec3(j.spring_rot);
    }

    if doc.header.version >= 2.09 && doc.has_soft_body_section {
        w.write_i32(0); // 0 soft bodies
    }

    Ok(w.buf)
}

/// Validates index bounds, orphan vertices, zero-area faces, and material face sum on a `FullPmxDocument`.
pub fn verify_full_pmx(doc: &FullPmxDocument) -> PmxIntegrityReport {
    let v_len = doc.vertices.len();
    let t_len = doc.textures.len() as i32;
    let m_len = doc.materials.len() as i32;
    let b_len = doc.bones.len() as i32;
    let mo_len = doc.morphs.len() as i32;
    let rb_len = doc.rigid_bodies.len() as i32;

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if doc.indices.len() % 3 != 0 {
        errors.push(format!(
            "Face index count {} is not divisible by 3",
            doc.indices.len()
        ));
    }

    let mat_sum: i64 = doc.materials.iter().map(|m| m.face_index_count as i64).sum();
    let material_face_sum_matches = mat_sum == doc.indices.len() as i64;
    if !material_face_sum_matches {
        errors.push(format!(
            "Material face index sum ({mat_sum}) != total indices ({})",
            doc.indices.len()
        ));
    }

    let mut used_vert = vec![false; v_len];
    let mut oob_faces = 0usize;
    let mut zero_area_face_count = 0usize;

    for tri in doc.indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= v_len || b >= v_len || c >= v_len {
            oob_faces += 1;
            continue;
        }
        used_vert[a] = true;
        used_vert[b] = true;
        used_vert[c] = true;

        if a == b || b == c || a == c {
            zero_area_face_count += 1;
        } else {
            let pa = doc.vertices[a].position;
            let pb = doc.vertices[b].position;
            let pc = doc.vertices[c].position;
            let ab = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let ac = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
            let cx = ab[1] * ac[2] - ab[2] * ac[1];
            let cy = ab[2] * ac[0] - ab[0] * ac[2];
            let cz = ab[0] * ac[1] - ab[1] * ac[0];
            if cx * cx + cy * cy + cz * cz < 1e-18 {
                zero_area_face_count += 1;
            }
        }
    }
    if oob_faces > 0 {
        errors.push(format!("{oob_faces} face(s) reference out-of-bounds vertex indices"));
    }

    let orphan_vertex_count = used_vert.iter().filter(|&&u| !u).count();

    // Check vertex bone weight indices
    let mut oob_weight_bones = 0usize;
    for v in &doc.vertices {
        let slots = weight_slot_count(v.weight.weight_type);
        for s in 0..slots {
            let bi = v.weight.bones[s];
            if bi >= b_len || bi < -1 {
                oob_weight_bones += 1;
            }
        }
    }
    if oob_weight_bones > 0 {
        errors.push(format!("{oob_weight_bones} vertex weight(s) reference out-of-bounds bone indices"));
    }

    // Check material texture indices
    for (mi, m) in doc.materials.iter().enumerate() {
        if m.texture_index >= t_len || m.texture_index < -1 {
            errors.push(format!("Material #{mi} diffuse texture index {} out of bounds", m.texture_index));
        }
        if m.sphere_texture_index >= t_len || m.sphere_texture_index < -1 {
            errors.push(format!("Material #{mi} sphere texture index {} out of bounds", m.sphere_texture_index));
        }
        if !m.toon_is_internal && (m.toon_index >= t_len || m.toon_index < -1) {
            errors.push(format!("Material #{mi} toon texture index {} out of bounds", m.toon_index));
        }
    }

    // Check bone hierarchy/IK indices
    for (bi, b) in doc.bones.iter().enumerate() {
        if b.parent_index >= b_len || b.parent_index < -1 {
            errors.push(format!("Bone #{bi} parent index {} out of bounds", b.parent_index));
        }
        if let Some(ti) = b.tail_bone_index {
            if ti >= b_len || ti < -1 {
                errors.push(format!("Bone #{bi} tail index {ti} out of bounds"));
            }
        }
        if let Some(ii) = b.inherit_parent_index {
            if ii >= b_len || ii < -1 {
                errors.push(format!("Bone #{bi} inherit parent index {ii} out of bounds"));
            }
        }
        if let Some(ik) = &b.ik {
            if ik.target_index >= b_len || ik.target_index < -1 {
                errors.push(format!("Bone #{bi} IK target {} out of bounds", ik.target_index));
            }
            for link in &ik.links {
                if link.bone_index >= b_len || link.bone_index < -1 {
                    errors.push(format!("Bone #{bi} IK link {} out of bounds", link.bone_index));
                }
            }
        }
    }

    // Check morph indices
    for (mi, mo) in doc.morphs.iter().enumerate() {
        match &mo.offsets {
            FullPmxMorphOffsets::Group(list) | FullPmxMorphOffsets::Flip(list) => {
                if list.iter().any(|o| o.morph_index < 0 || o.morph_index >= mo_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds group/flip target"));
                }
            }
            FullPmxMorphOffsets::Vertex(list) => {
                if list.iter().any(|o| o.vertex_index as usize >= v_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds vertex index"));
                }
            }
            FullPmxMorphOffsets::Bone(list) => {
                if list.iter().any(|o| o.bone_index < 0 || o.bone_index >= b_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds bone index"));
                }
            }
            FullPmxMorphOffsets::Uv(list) => {
                if list.iter().any(|o| o.vertex_index as usize >= v_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds UV vertex index"));
                }
            }
            FullPmxMorphOffsets::Material(list) => {
                if list.iter().any(|o| o.material_index < -1 || o.material_index >= m_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds material index"));
                }
            }
            FullPmxMorphOffsets::Impulse(list) => {
                if list.iter().any(|o| o.rigid_body_index < 0 || o.rigid_body_index >= rb_len) {
                    errors.push(format!("Morph #{mi} has out-of-bounds rigid body index"));
                }
            }
        }
    }

    // Check rigid bodies & joints
    for (ri, rb) in doc.rigid_bodies.iter().enumerate() {
        if rb.bone_index >= b_len || rb.bone_index < -1 {
            errors.push(format!("RigidBody #{ri} bone index {} out of bounds", rb.bone_index));
        }
    }
    for (ji, j) in doc.joints.iter().enumerate() {
        if j.rigid_body_a < -1 || j.rigid_body_a >= rb_len || j.rigid_body_b < -1 || j.rigid_body_b >= rb_len {
            errors.push(format!(
                "Joint #{ji} rigid body pair ({}, {}) out of bounds",
                j.rigid_body_a, j.rigid_body_b
            ));
        }
    }

    if orphan_vertex_count > 0 {
        warnings.push(format!("{orphan_vertex_count} orphan vertices not referenced by any face"));
    }
    if zero_area_face_count > 0 {
        warnings.push(format!("{zero_area_face_count} degenerate/zero-area triangles detected"));
    }

    PmxIntegrityReport {
        valid: errors.is_empty(),
        vertex_count: v_len,
        face_count: doc.indices.len() / 3,
        orphan_vertex_count,
        zero_area_face_count,
        material_face_sum_matches,
        out_of_bounds_errors: errors,
        warnings,
    }
}

/// Convenience helper: parses bytes and runs `extract_pmx_part`.
pub fn extract_pmx_part_from_bytes(
    pmx_bytes: &[u8],
    material_indices: &[usize],
    part_name: &str,
) -> Result<PmxPartExtractResult> {
    let doc = parse_full_pmx_bytes(pmx_bytes)?;
    extract_pmx_part(&doc, material_indices, part_name)
}

/// Convenience helper: parses bytes and runs `extract_pmx_part_with_manifest`,
/// automatically hashing `pmx_bytes` when `source_ctx.source_pmx_blake3` is empty.
pub fn extract_pmx_part_from_bytes_with_manifest(
    pmx_bytes: &[u8],
    material_indices: &[usize],
    part_name: &str,
    source_ctx: &PmxExactRestoreSourceContext,
) -> Result<(PmxPartExtractResult, PmxExactRestoreManifest)> {
    let doc = parse_full_pmx_bytes(pmx_bytes)?;
    let mut ctx = source_ctx.clone();
    if ctx.source_pmx_blake3.is_empty() {
        ctx.source_pmx_blake3 = blake3::hash(pmx_bytes).to_hex().to_string();
    }
    extract_pmx_part_with_manifest(&doc, material_indices, part_name, &ctx)
}

/// L2 Standalone PMX Part Extractor: extracts the selected material indices into a self-contained,
/// validated `.pmx` with tightly remapped vertices, faces, textures, bones (with transitive parents/IK),
/// morphs, display frames, rigid bodies, and joints, guaranteeing 0 orphan vertices and 0 OOB indices.
pub fn extract_pmx_part(
    doc: &FullPmxDocument,
    material_indices: &[usize],
    part_name: &str,
) -> Result<PmxPartExtractResult> {
    let (res, _manifest) = extract_pmx_part_inner(doc, material_indices, part_name, None)?;
    Ok(res)
}

/// L2 Standalone PMX Part Extractor with lossless `PmxExactRestoreManifest` capture for
/// byte-for-byte identical same-source restoration via `assemble_pmx_parts_exact_restore` or
/// `PmxAssemblyMode::ExactRestore`.
pub fn extract_pmx_part_with_manifest(
    doc: &FullPmxDocument,
    material_indices: &[usize],
    part_name: &str,
    source_ctx: &PmxExactRestoreSourceContext,
) -> Result<(PmxPartExtractResult, PmxExactRestoreManifest)> {
    let (res, manifest) =
        extract_pmx_part_inner(doc, material_indices, part_name, Some(source_ctx))?;
    Ok((
        res,
        manifest.expect("manifest must be returned when source_ctx is provided"),
    ))
}

fn extract_pmx_part_inner(
    doc: &FullPmxDocument,
    material_indices: &[usize],
    part_name: &str,
    source_ctx: Option<&PmxExactRestoreSourceContext>,
) -> Result<(PmxPartExtractResult, Option<PmxExactRestoreManifest>)> {
    doc.ensure_writable("extract_pmx_part")?;

    let selected: Vec<usize> = {
        let set: BTreeSet<usize> = material_indices.iter().copied().collect();
        set.into_iter().collect()
    };
    if selected.is_empty() {
        return Err(ScannerPmxError::Assembly(
            "extract_pmx_part requires at least one material index".to_string(),
        ));
    }
    for &mi in &selected {
        if mi >= doc.materials.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "Material index {mi} out of bounds (material count = {})",
                doc.materials.len()
            )));
        }
    }

    let mat_ranges = doc.material_index_ranges();

    // 1. Gather vertices & faces from selected materials -> guarantees ZERO orphan vertices!
    let mut old_to_new_vert: HashMap<u32, u32> = HashMap::new();
    let mut vertex_old_indices: Vec<u32> = Vec::new();
    let mut new_vertices: Vec<FullPmxVertex> = Vec::new();
    let mut new_indices: Vec<u32> = Vec::new();
    let mut old_to_new_mat: HashMap<usize, i32> = HashMap::new();
    let mut material_old_indices: Vec<usize> = Vec::with_capacity(selected.len());
    let mut material_orig_tex_indices: Vec<[i32; 3]> = Vec::with_capacity(selected.len());
    let mut selected_material_names = Vec::with_capacity(selected.len());

    // Track used textures
    let mut old_to_new_tex: HashMap<i32, i32> = HashMap::new();
    let mut new_textures: Vec<String> = Vec::new();
    let mut map_tex = |old_idx: i32| -> i32 {
        if old_idx < 0 || (old_idx as usize) >= doc.textures.len() {
            return -1;
        }
        if let Some(&ni) = old_to_new_tex.get(&old_idx) {
            return ni;
        }
        let ni = new_textures.len() as i32;
        new_textures.push(doc.textures[old_idx as usize].clone());
        old_to_new_tex.insert(old_idx, ni);
        ni
    };

    let mut new_materials: Vec<PmxMaterial> = Vec::with_capacity(selected.len());

    for &mi in &selected {
        let (start, end) = mat_ranges[mi];
        let mut mat_face_idx_count = 0i32;
        for &old_v in &doc.indices[start..end] {
            if (old_v as usize) >= doc.vertices.len() {
                continue;
            }
            let nv = *old_to_new_vert.entry(old_v).or_insert_with(|| {
                let id = new_vertices.len() as u32;
                vertex_old_indices.push(old_v);
                new_vertices.push(doc.vertices[old_v as usize].clone());
                id
            });
            new_indices.push(nv);
            mat_face_idx_count += 1;
        }

        let orig_mat = &doc.materials[mi];
        material_orig_tex_indices.push([
            orig_mat.texture_index,
            orig_mat.sphere_texture_index,
            orig_mat.toon_index,
        ]);
        material_old_indices.push(mi);

        let mut mat = orig_mat.clone();
        mat.texture_index = map_tex(mat.texture_index);
        mat.sphere_texture_index = map_tex(mat.sphere_texture_index);
        if !mat.toon_is_internal {
            mat.toon_index = map_tex(mat.toon_index);
        }
        mat.face_index_count = mat_face_idx_count;
        mat.face_count = mat_face_idx_count / 3;
        selected_material_names.push(display_name(&mat.name_jp, &mat.name_en));

        old_to_new_mat.insert(mi, new_materials.len() as i32);
        new_materials.push(mat);
    }

    if new_vertices.is_empty() || new_indices.is_empty() {
        return Err(ScannerPmxError::Assembly(format!(
            "Selected materials {:?} contain 0 vertices/faces",
            selected
        )));
    }

    // 2. Collect all bones referenced by extracted vertices + transitive hierarchy/IK dependencies
    let mut needed_bones: BTreeSet<usize> = BTreeSet::new();
    let mut bone_queue: Vec<usize> = Vec::new();
    let enqueue_bone = |bi: i32, set: &mut BTreeSet<usize>, q: &mut Vec<usize>| {
        if bi >= 0 && (bi as usize) < doc.bones.len() && set.insert(bi as usize) {
            q.push(bi as usize);
        }
    };

    // Always retain root bone 0 if present so PMX skeleton has a valid root
    if !doc.bones.is_empty() {
        enqueue_bone(0, &mut needed_bones, &mut bone_queue);
    }
    for v in &new_vertices {
        let slots = weight_slot_count(v.weight.weight_type);
        for s in 0..slots {
            if v.weight.weights[s].abs() > 0.0 || slots == 1 {
                enqueue_bone(v.weight.bones[s], &mut needed_bones, &mut bone_queue);
            }
        }
    }

    while let Some(bi) = bone_queue.pop() {
        let b = &doc.bones[bi];
        enqueue_bone(b.parent_index, &mut needed_bones, &mut bone_queue);
        if let Some(ti) = b.tail_bone_index {
            enqueue_bone(ti, &mut needed_bones, &mut bone_queue);
        }
        if let Some(ii) = b.inherit_parent_index {
            enqueue_bone(ii, &mut needed_bones, &mut bone_queue);
        }
        if let Some(ik) = &b.ik {
            enqueue_bone(ik.target_index, &mut needed_bones, &mut bone_queue);
            for link in &ik.links {
                enqueue_bone(link.bone_index, &mut needed_bones, &mut bone_queue);
            }
        }
    }

    let mut old_to_new_bone: HashMap<i32, i32> = HashMap::new();
    let mut bone_old_indices: Vec<i32> = Vec::with_capacity(needed_bones.len());
    let mut new_bones: Vec<FullPmxBone> = Vec::with_capacity(needed_bones.len());
    for old_bi in &needed_bones {
        old_to_new_bone.insert(*old_bi as i32, new_bones.len() as i32);
        bone_old_indices.push(*old_bi as i32);
        new_bones.push(doc.bones[*old_bi].clone());
    }
    let remap_bone = |old: i32| -> i32 {
        if old < 0 {
            -1
        } else {
            old_to_new_bone.get(&old).copied().unwrap_or(-1)
        }
    };

    for b in &mut new_bones {
        b.parent_index = remap_bone(b.parent_index);
        if let Some(ti) = b.tail_bone_index {
            b.tail_bone_index = Some(remap_bone(ti));
        }
        if let Some(ii) = b.inherit_parent_index {
            b.inherit_parent_index = Some(remap_bone(ii));
        }
        if let Some(ik) = &mut b.ik {
            ik.target_index = remap_bone(ik.target_index);
            for link in &mut ik.links {
                link.bone_index = remap_bone(link.bone_index);
            }
        }
    }

    let mut vertex_orig_bones: BTreeMap<u32, [i32; 4]> = BTreeMap::new();
    for (part_vi, v) in new_vertices.iter_mut().enumerate() {
        let slots = weight_slot_count(v.weight.weight_type);
        let orig_bones = v.weight.bones;
        let mut lost_zero_weight_bone = false;
        for s in 0..slots {
            if v.weight.bones[s] >= 0 {
                let mapped = remap_bone(v.weight.bones[s]);
                if mapped >= 0 {
                    v.weight.bones[s] = mapped;
                } else {
                    lost_zero_weight_bone = true;
                    v.weight.bones[s] = 0;
                }
            }
        }
        if lost_zero_weight_bone && source_ctx.is_some() {
            vertex_orig_bones.insert(vertex_old_indices[part_vi], orig_bones);
        }
    }

    // 3. Retain rigid bodies bound to retained bones + joints connecting two retained rigid bodies
    let mut old_to_new_rb: HashMap<i32, i32> = HashMap::new();
    let mut rigid_body_old_indices: Vec<i32> = Vec::new();
    let mut retained_rb_set: HashSet<usize> = HashSet::new();
    let mut new_rigid_bodies: Vec<PmxRigidBody> = Vec::new();
    for (old_ri, rb) in doc.rigid_bodies.iter().enumerate() {
        if rb.bone_index >= 0 && old_to_new_bone.contains_key(&rb.bone_index) {
            let mut cloned = rb.clone();
            cloned.bone_index = remap_bone(cloned.bone_index);
            old_to_new_rb.insert(old_ri as i32, new_rigid_bodies.len() as i32);
            rigid_body_old_indices.push(old_ri as i32);
            retained_rb_set.insert(old_ri);
            new_rigid_bodies.push(cloned);
        }
    }

    let mut joint_old_indices: Vec<i32> = Vec::new();
    let mut retained_joint_set: HashSet<usize> = HashSet::new();
    let mut new_joints: Vec<PmxJoint> = Vec::new();
    for (old_ji, j) in doc.joints.iter().enumerate() {
        if let (Some(&na), Some(&nb)) = (
            old_to_new_rb.get(&j.rigid_body_a),
            old_to_new_rb.get(&j.rigid_body_b),
        ) {
            let mut cloned = j.clone();
            cloned.rigid_body_a = na;
            cloned.rigid_body_b = nb;
            joint_old_indices.push(old_ji as i32);
            retained_joint_set.insert(old_ji);
            new_joints.push(cloned);
        }
    }

    // 4. Filter & remap morphs (first non-group morphs, then group/flip morphs referencing retained morphs)
    let mut old_to_new_morph: HashMap<i32, i32> = HashMap::new();
    let mut morph_old_indices: Vec<i32> = Vec::new();
    let mut morph_offset_ordinals: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut new_morphs: Vec<FullPmxMorph> = Vec::new();
    let mut deferred_group_morphs: Vec<(usize, &FullPmxMorph)> = Vec::new();

    for (old_mi, mo) in doc.morphs.iter().enumerate() {
        let mapped_offsets: Option<(FullPmxMorphOffsets, Vec<usize>)> = match &mo.offsets {
            FullPmxMorphOffsets::Vertex(list) => {
                let mut filtered = Vec::new();
                let mut ords = Vec::new();
                for (ord, o) in list.iter().enumerate() {
                    if let Some(&nv) = old_to_new_vert.get(&o.vertex_index) {
                        filtered.push(VertexMorphOffset {
                            vertex_index: nv,
                            translation: o.translation,
                        });
                        ords.push(ord);
                    }
                }
                (!filtered.is_empty()).then_some((FullPmxMorphOffsets::Vertex(filtered), ords))
            }
            FullPmxMorphOffsets::Uv(list) => {
                let mut filtered = Vec::new();
                let mut ords = Vec::new();
                for (ord, o) in list.iter().enumerate() {
                    if let Some(&nv) = old_to_new_vert.get(&o.vertex_index) {
                        filtered.push(UvMorphOffset {
                            vertex_index: nv,
                            floats: o.floats,
                        });
                        ords.push(ord);
                    }
                }
                (!filtered.is_empty()).then_some((FullPmxMorphOffsets::Uv(filtered), ords))
            }
            FullPmxMorphOffsets::Bone(list) => {
                let mut filtered = Vec::new();
                let mut ords = Vec::new();
                for (ord, o) in list.iter().enumerate() {
                    if let Some(&nb) = old_to_new_bone.get(&o.bone_index) {
                        filtered.push(BoneMorphOffset {
                            bone_index: nb,
                            translation: o.translation,
                            rotation: o.rotation,
                        });
                        ords.push(ord);
                    }
                }
                (!filtered.is_empty()).then_some((FullPmxMorphOffsets::Bone(filtered), ords))
            }
            FullPmxMorphOffsets::Material(list) => {
                let mut filtered = Vec::new();
                let mut ords = Vec::new();
                for (ord, o) in list.iter().enumerate() {
                    if o.material_index == -1 {
                        filtered.push(o.clone());
                        ords.push(ord);
                    } else if let Some(&nm) = old_to_new_mat.get(&(o.material_index as usize)) {
                        let mut c = o.clone();
                        c.material_index = nm;
                        filtered.push(c);
                        ords.push(ord);
                    }
                }
                (!filtered.is_empty()).then_some((FullPmxMorphOffsets::Material(filtered), ords))
            }
            FullPmxMorphOffsets::Impulse(list) => {
                let mut filtered = Vec::new();
                let mut ords = Vec::new();
                for (ord, o) in list.iter().enumerate() {
                    if let Some(&nr) = old_to_new_rb.get(&o.rigid_body_index) {
                        filtered.push(ImpulseMorphOffset {
                            rigid_body_index: nr,
                            is_local: o.is_local,
                            velocity: o.velocity,
                            torque: o.torque,
                        });
                        ords.push(ord);
                    }
                }
                (!filtered.is_empty()).then_some((FullPmxMorphOffsets::Impulse(filtered), ords))
            }
            FullPmxMorphOffsets::Group(_) | FullPmxMorphOffsets::Flip(_) => {
                deferred_group_morphs.push((old_mi, mo));
                None
            }
        };

        if let Some((offsets, ords)) = mapped_offsets {
            let new_idx = new_morphs.len();
            old_to_new_morph.insert(old_mi as i32, new_idx as i32);
            morph_old_indices.push(old_mi as i32);
            if source_ctx.is_some() {
                morph_offset_ordinals.insert(new_idx, ords);
            }
            new_morphs.push(FullPmxMorph {
                name_jp: mo.name_jp.clone(),
                name_en: mo.name_en.clone(),
                panel: mo.panel,
                morph_type: mo.morph_type,
                offsets,
            });
        }
    }

    for (old_mi, mo) in deferred_group_morphs {
        let (is_flip, list) = match &mo.offsets {
            FullPmxMorphOffsets::Group(l) => (false, l),
            FullPmxMorphOffsets::Flip(l) => (true, l),
            _ => continue,
        };
        let mut filtered = Vec::new();
        let mut ords = Vec::new();
        for (ord, o) in list.iter().enumerate() {
            if let Some(&nm) = old_to_new_morph.get(&o.morph_index) {
                filtered.push(GroupMorphOffset {
                    morph_index: nm,
                    weight: o.weight,
                });
                ords.push(ord);
            }
        }
        if !filtered.is_empty() {
            let new_idx = new_morphs.len();
            old_to_new_morph.insert(old_mi as i32, new_idx as i32);
            morph_old_indices.push(old_mi as i32);
            if source_ctx.is_some() {
                morph_offset_ordinals.insert(new_idx, ords);
            }
            new_morphs.push(FullPmxMorph {
                name_jp: mo.name_jp.clone(),
                name_en: mo.name_en.clone(),
                panel: mo.panel,
                morph_type: mo.morph_type,
                offsets: if is_flip {
                    FullPmxMorphOffsets::Flip(filtered)
                } else {
                    FullPmxMorphOffsets::Group(filtered)
                },
            });
        }
    }

    // 5. Remap display frames
    let mut new_frames: Vec<FullPmxDisplayFrame> = Vec::new();
    for df in &doc.display_frames {
        let elements: Vec<DisplayFrameElement> = df
            .elements
            .iter()
            .filter_map(|el| {
                if el.is_morph {
                    old_to_new_morph
                        .get(&el.index)
                        .map(|&nm| DisplayFrameElement {
                            is_morph: true,
                            index: nm,
                        })
                } else {
                    old_to_new_bone
                        .get(&el.index)
                        .map(|&nb| DisplayFrameElement {
                            is_morph: false,
                            index: nb,
                        })
                }
            })
            .collect();
        if df.special_flag != 0 || !elements.is_empty() {
            new_frames.push(FullPmxDisplayFrame {
                name_jp: df.name_jp.clone(),
                name_en: df.name_en.clone(),
                special_flag: df.special_flag,
                elements,
            });
        }
    }

    let extracted_doc = FullPmxDocument {
        header: PmxHeader {
            version: doc.header.version,
            encoding: doc.header.encoding,
            additional_vec4_count: doc.header.additional_vec4_count,
            vertex_index_size: required_vertex_idx_size(new_vertices.len()),
            texture_index_size: required_signed_idx_size(new_textures.len()),
            material_index_size: required_signed_idx_size(new_materials.len()),
            bone_index_size: required_signed_idx_size(new_bones.len()),
            morph_index_size: required_signed_idx_size(new_morphs.len()),
            rigid_body_index_size: required_signed_idx_size(new_rigid_bodies.len()),
        },
        extra_globals: Vec::new(),
        model_info: PmxModelInfo {
            name_jp: part_name.to_string(),
            name_en: part_name.to_string(),
            comment_jp: format!(
                "Extracted L2 part '{}' from '{}'",
                part_name,
                display_name(&doc.model_info.name_jp, &doc.model_info.name_en)
            ),
            comment_en: format!("Extracted L2 part '{part_name}'"),
        },
        vertices: new_vertices,
        indices: new_indices,
        textures: new_textures,
        materials: new_materials,
        bones: new_bones,
        morphs: new_morphs,
        display_frames: new_frames,
        rigid_bodies: new_rigid_bodies,
        joints: new_joints,
        soft_body_count: 0,
        has_soft_body_section: doc.has_soft_body_section,
        trailing_bytes_len: 0,
    };

    let integrity = verify_full_pmx(&extracted_doc);
    if !integrity.valid || integrity.orphan_vertex_count != 0 {
        return Err(ScannerPmxError::Assembly(format!(
            "Extracted PMX failed integrity validation (orphans={}, errors={:?})",
            integrity.orphan_vertex_count, integrity.out_of_bounds_errors
        )));
    }

    let pmx_bytes = write_full_pmx_bytes(&extracted_doc)?;
    let reparsed = parse_full_pmx_bytes(&pmx_bytes)?;
    let round_trip_verified = reparsed.quick_stats() == extracted_doc.quick_stats();
    if !round_trip_verified {
        return Err(ScannerPmxError::Assembly(
            "Extracted PMX round-trip verification failed".to_string(),
        ));
    }

    let pmx_blake3 = blake3::hash(&pmx_bytes).to_hex().to_string();
    let stats = extracted_doc.quick_stats();
    let referenced_textures = extracted_doc.referenced_textures();

    let report = PartExtractionReport {
        part_name: part_name.to_string(),
        selected_material_indices: selected,
        selected_material_names,
        source_stats: doc.quick_stats(),
        extracted_stats: stats.clone(),
        retained_bones: extracted_doc.bones.len(),
        retained_morphs: extracted_doc.morphs.len(),
        retained_rigid_bodies: extracted_doc.rigid_bodies.len(),
        retained_joints: extracted_doc.joints.len(),
        referenced_textures: referenced_textures.clone(),
        integrity,
        round_trip_verified,
    };

    let manifest = if let Some(ctx) = source_ctx {
        let source_pmx_blake3 = if !ctx.source_pmx_blake3.is_empty() {
            ctx.source_pmx_blake3.clone()
        } else {
            let full_bytes = write_full_pmx_bytes(doc)?;
            blake3::hash(&full_bytes).to_hex().to_string()
        };

        // Compute global source coverage sets so orphan/unassigned elements are preserved losslessly.
        let mut globally_used_verts = vec![false; doc.vertices.len()];
        for &(s, e) in &mat_ranges {
            for &vi in &doc.indices[s..e] {
                if (vi as usize) < globally_used_verts.len() {
                    globally_used_verts[vi as usize] = true;
                }
            }
        }
        let orphan_vertices: Vec<(u32, FullPmxVertex)> = doc
            .vertices
            .iter()
            .enumerate()
            .filter(|(vi, _)| !globally_used_verts[*vi])
            .map(|(vi, v)| (vi as u32, v.clone()))
            .collect();

        let mut globally_owned_bones: BTreeSet<usize> = BTreeSet::new();
        let mut g_queue: Vec<usize> = Vec::new();
        if !doc.bones.is_empty() {
            enqueue_bone(0, &mut globally_owned_bones, &mut g_queue);
        }
        for (vi, &used) in globally_used_verts.iter().enumerate() {
            if !used {
                continue;
            }
            let v = &doc.vertices[vi];
            let slots = weight_slot_count(v.weight.weight_type);
            for s in 0..slots {
                if v.weight.weights[s].abs() > 0.0 || slots == 1 {
                    enqueue_bone(v.weight.bones[s], &mut globally_owned_bones, &mut g_queue);
                }
            }
        }
        while let Some(bi) = g_queue.pop() {
            let b = &doc.bones[bi];
            enqueue_bone(b.parent_index, &mut globally_owned_bones, &mut g_queue);
            if let Some(ti) = b.tail_bone_index {
                enqueue_bone(ti, &mut globally_owned_bones, &mut g_queue);
            }
            if let Some(ii) = b.inherit_parent_index {
                enqueue_bone(ii, &mut globally_owned_bones, &mut g_queue);
            }
            if let Some(ik) = &b.ik {
                enqueue_bone(ik.target_index, &mut globally_owned_bones, &mut g_queue);
                for link in &ik.links {
                    enqueue_bone(link.bone_index, &mut globally_owned_bones, &mut g_queue);
                }
            }
        }
        let unassigned_bones: Vec<(usize, FullPmxBone)> = doc
            .bones
            .iter()
            .enumerate()
            .filter(|(bi, _)| !globally_owned_bones.contains(bi))
            .map(|(bi, b)| (bi, b.clone()))
            .collect();

        let mut globally_owned_rbs: BTreeSet<usize> = BTreeSet::new();
        let mut unassigned_rigid_bodies: Vec<(usize, PmxRigidBody)> = Vec::new();
        for (ri, rb) in doc.rigid_bodies.iter().enumerate() {
            if rb.bone_index >= 0 && globally_owned_bones.contains(&(rb.bone_index as usize)) {
                globally_owned_rbs.insert(ri);
            } else {
                unassigned_rigid_bodies.push((ri, rb.clone()));
            }
        }

        // Preserve both truly unassigned joints AND cross-part boundary joints touching this part.
        let unassigned_joints: Vec<(usize, PmxJoint)> = doc
            .joints
            .iter()
            .enumerate()
            .filter(|(ji, j)| {
                if retained_joint_set.contains(ji) {
                    return false;
                }
                let a_in_part = j.rigid_body_a >= 0
                    && retained_rb_set.contains(&(j.rigid_body_a as usize));
                let b_in_part = j.rigid_body_b >= 0
                    && retained_rb_set.contains(&(j.rigid_body_b as usize));
                let a_unassigned = j.rigid_body_a < 0
                    || !globally_owned_rbs.contains(&(j.rigid_body_a as usize));
                let b_unassigned = j.rigid_body_b < 0
                    || !globally_owned_rbs.contains(&(j.rigid_body_b as usize));
                a_in_part || b_in_part || a_unassigned || b_unassigned
            })
            .map(|(ji, j)| (ji, j.clone()))
            .collect();

        // Preserve empty morphs, morphs touching orphan/unassigned elements, and nested group/flip morphs.
        let mut unassigned_morph_indices: BTreeSet<usize> = BTreeSet::new();
        for (mi, mo) in doc.morphs.iter().enumerate() {
            let needs_full = match &mo.offsets {
                FullPmxMorphOffsets::Vertex(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            (o.vertex_index as usize) >= globally_used_verts.len()
                                || !globally_used_verts[o.vertex_index as usize]
                        })
                }
                FullPmxMorphOffsets::Uv(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            (o.vertex_index as usize) >= globally_used_verts.len()
                                || !globally_used_verts[o.vertex_index as usize]
                        })
                }
                FullPmxMorphOffsets::Bone(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            o.bone_index < 0
                                || !globally_owned_bones.contains(&(o.bone_index as usize))
                        })
                }
                FullPmxMorphOffsets::Material(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            o.material_index < -1
                                || o.material_index >= doc.materials.len() as i32
                        })
                }
                FullPmxMorphOffsets::Impulse(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            o.rigid_body_index < 0
                                || !globally_owned_rbs.contains(&(o.rigid_body_index as usize))
                        })
                }
                FullPmxMorphOffsets::Group(list) | FullPmxMorphOffsets::Flip(list) => {
                    list.is_empty()
                        || list.iter().any(|o| {
                            o.morph_index < 0
                                || o.morph_index >= doc.morphs.len() as i32
                                || matches!(
                                    doc.morphs[o.morph_index as usize].offsets,
                                    FullPmxMorphOffsets::Group(_) | FullPmxMorphOffsets::Flip(_)
                                )
                        })
                }
            };
            if needs_full {
                unassigned_morph_indices.insert(mi);
            }
        }
        loop {
            let mut added = false;
            for (mi, mo) in doc.morphs.iter().enumerate() {
                if unassigned_morph_indices.contains(&mi) {
                    continue;
                }
                if let FullPmxMorphOffsets::Group(list) | FullPmxMorphOffsets::Flip(list) =
                    &mo.offsets
                {
                    if list.iter().any(|o| {
                        o.morph_index >= 0
                            && unassigned_morph_indices.contains(&(o.morph_index as usize))
                    }) {
                        unassigned_morph_indices.insert(mi);
                        added = true;
                    }
                }
            }
            if !added {
                break;
            }
        }
        let unassigned_morphs: Vec<(usize, FullPmxMorph)> = unassigned_morph_indices
            .into_iter()
            .map(|mi| (mi, doc.morphs[mi].clone()))
            .collect();

        let morph_headers: Vec<PmxMorphHeaderEntry> = doc
            .morphs
            .iter()
            .enumerate()
            .map(|(index, mo)| PmxMorphHeaderEntry {
                index,
                name_jp: mo.name_jp.clone(),
                name_en: mo.name_en.clone(),
                panel: mo.panel,
                morph_type: mo.morph_type,
            })
            .collect();

        Some(PmxExactRestoreManifest {
            schema_version: 1,
            source_commit_id: ctx.source_commit_id.clone(),
            source_file_id: ctx.source_file_id.clone(),
            source_rel_path: ctx.source_rel_path.clone(),
            source_pmx_blake3,
            header: doc.header.clone(),
            extra_globals: doc.extra_globals.clone(),
            has_soft_body_section: doc.has_soft_body_section,
            model_info: doc.model_info.clone(),
            textures: doc.textures.clone(),
            unreferenced_files: ctx.unreferenced_files.clone(),
            vertex_count: doc.vertices.len(),
            index_count: doc.indices.len(),
            material_count: doc.materials.len(),
            bone_count: doc.bones.len(),
            morph_count: doc.morphs.len(),
            display_frame_count: doc.display_frames.len(),
            rigid_body_count: doc.rigid_bodies.len(),
            joint_count: doc.joints.len(),
            display_frames: doc.display_frames.clone(),
            morph_headers,
            part_mapping: PmxPartExactMapping {
                part_pmx_blake3: pmx_blake3.clone(),
                vertex_old_indices,
                material_old_indices,
                material_orig_tex_indices,
                bone_old_indices,
                morph_old_indices,
                morph_offset_ordinals,
                rigid_body_old_indices,
                joint_old_indices,
                vertex_orig_bones,
            },
            orphan_vertices,
            unassigned_bones,
            unassigned_morphs,
            unassigned_rigid_bodies,
            unassigned_joints,
        })
    } else {
        None
    };

    Ok((
        PmxPartExtractResult {
            pmx_bytes,
            pmx_blake3,
            stats,
            referenced_textures,
            report,
        },
        manifest,
    ))
}

/// L3 PMX Assembler with default strict collision checking (`allow_texture_rewrite = false`).
pub fn assemble_pmx_parts(
    base_body: &FullPmxDocument,
    addons: &[PmxAssemblyInput],
    output_name: &str,
) -> Result<PmxAssemblyResult> {
    assemble_pmx_parts_with_options(
        base_body,
        &HashMap::new(),
        addons,
        output_name,
        &PmxAssemblyOptions::default(),
    )
}

/// Lossless same-source PMX restoration from raw split part bytes and their `PmxExactRestoreManifest`s.
/// Guarantees byte-for-byte identical output (verified by BLAKE3) or returns `EXACT_RESTORE_MISMATCH`.
pub fn assemble_pmx_parts_exact_restore(
    parts: &[PmxExactRestorePartInput],
    output_name: &str,
) -> Result<PmxAssemblyResult> {
    if parts.is_empty() {
        return Err(ScannerPmxError::Assembly(
            "EXACT_RESTORE_MISMATCH: no parts supplied for exact restore".to_string(),
        ));
    }

    let first_manifest = &parts[0].manifest;
    let source_blake3 = first_manifest.source_pmx_blake3.clone();
    let source_commit_id = first_manifest.source_commit_id.clone();

    if source_blake3.is_empty() {
        return Err(ScannerPmxError::Assembly(
            "EXACT_RESTORE_MISMATCH: manifest is missing source_pmx_blake3".to_string(),
        ));
    }

    // 1. Validate compatibility across all participating parts
    let mut parsed_parts: Vec<(&PmxExactRestorePartInput, FullPmxDocument)> =
        Vec::with_capacity(parts.len());
    let mut covered_materials = vec![false; first_manifest.material_count];
    let mut merged_addon_labels = Vec::with_capacity(parts.len());
    let mut extra_assets_set: BTreeSet<String> = BTreeSet::new();

    for part in parts {
        let m = &part.manifest;
        merged_addon_labels.push(part.label.clone());

        if m.source_commit_id != source_commit_id || m.source_pmx_blake3 != source_blake3 {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' comes from a different source PMX (expected {source_commit_id}/{source_blake3}, got {}/{})",
                part.label, m.source_commit_id, m.source_pmx_blake3
            )));
        }
        if m.header != first_manifest.header
            || m.material_count != first_manifest.material_count
            || m.vertex_count != first_manifest.vertex_count
            || m.bone_count != first_manifest.bone_count
            || m.morph_count != first_manifest.morph_count
            || m.rigid_body_count != first_manifest.rigid_body_count
            || m.joint_count != first_manifest.joint_count
        {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' manifest dimensions diverge from primary manifest",
                part.label
            )));
        }

        let actual_hash = blake3::hash(&part.part_pmx_bytes).to_hex().to_string();
        if actual_hash != m.part_mapping.part_pmx_blake3 {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' PMX bytes were modified after split (expected {}, got {})",
                part.label, m.part_mapping.part_pmx_blake3, actual_hash
            )));
        }

        for &src_mi in &m.part_mapping.material_old_indices {
            if src_mi >= first_manifest.material_count {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: part '{}' references out-of-range source material #{src_mi}",
                    part.label
                )));
            }
            if covered_materials[src_mi] {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: duplicate ownership of source material #{src_mi} (part '{}')",
                    part.label
                )));
            }
            covered_materials[src_mi] = true;
        }

        for f in &m.unreferenced_files {
            let norm = normalize_pmx_rel_path(&f.rel_path);
            if !norm.is_empty() {
                extra_assets_set.insert(norm);
            }
        }

        let doc = parse_full_pmx_bytes(&part.part_pmx_bytes)?;
        doc.ensure_writable(&format!("assemble_pmx_parts_exact_restore ('{}')", part.label))?;
        parsed_parts.push((part, doc));
    }

    if let Some((missing_mi, _)) = covered_materials.iter().enumerate().find(|(_, &c)| !c) {
        return Err(ScannerPmxError::Assembly(format!(
            "EXACT_RESTORE_MISMATCH: missing part covering source material #{missing_mi} (of {})",
            first_manifest.material_count
        )));
    }
    if first_manifest.morph_headers.len() != first_manifest.morph_count {
        return Err(ScannerPmxError::Assembly(format!(
            "EXACT_RESTORE_MISMATCH: morph_headers len ({}) != morph_count ({})",
            first_manifest.morph_headers.len(),
            first_manifest.morph_count
        )));
    }

    // 2. Allocate exact-sized tables and seed orphan/unassigned elements
    let mut vertex_slots: Vec<Option<FullPmxVertex>> = vec![None; first_manifest.vertex_count];
    let mut mat_slots: Vec<Option<PmxMaterial>> = vec![None; first_manifest.material_count];
    let mut mat_face_slices: Vec<Option<Vec<u32>>> = vec![None; first_manifest.material_count];
    let mut bone_slots: Vec<Option<FullPmxBone>> = vec![None; first_manifest.bone_count];
    let mut rb_slots: Vec<Option<PmxRigidBody>> = vec![None; first_manifest.rigid_body_count];
    let mut joint_slots: Vec<Option<PmxJoint>> = vec![None; first_manifest.joint_count];

    enum MorphAccumulator {
        Group(BTreeMap<usize, GroupMorphOffset>),
        Vertex(BTreeMap<usize, VertexMorphOffset>),
        Bone(BTreeMap<usize, BoneMorphOffset>),
        Uv(BTreeMap<usize, UvMorphOffset>),
        Material(BTreeMap<usize, MaterialMorphOffset>),
        Flip(BTreeMap<usize, GroupMorphOffset>),
        Impulse(BTreeMap<usize, ImpulseMorphOffset>),
        Unassigned(FullPmxMorphOffsets),
    }

    let mut morph_accs: Vec<Option<MorphAccumulator>> =
        (0..first_manifest.morph_count).map(|_| None).collect();

    // Seed orphans / unassigned elements from all participating manifests (dedup by slot index)
    for (part, _) in &parsed_parts {
        let m = &part.manifest;
        for (vi, v) in &m.orphan_vertices {
            if let Some(slot) = vertex_slots.get_mut(*vi as usize) {
                if slot.is_none() {
                    *slot = Some(v.clone());
                }
            }
        }
        for (bi, b) in &m.unassigned_bones {
            if let Some(slot) = bone_slots.get_mut(*bi) {
                if slot.is_none() {
                    *slot = Some(b.clone());
                }
            }
        }
        for (ri, rb) in &m.unassigned_rigid_bodies {
            if let Some(slot) = rb_slots.get_mut(*ri) {
                if slot.is_none() {
                    *slot = Some(rb.clone());
                }
            }
        }
        for (mi, mo) in &m.unassigned_morphs {
            if let Some(slot) = morph_accs.get_mut(*mi) {
                if slot.is_none() {
                    *slot = Some(MorphAccumulator::Unassigned(mo.offsets.clone()));
                }
            }
        }
    }

    // 3. Scatter each part's vertices, materials, face slices, bones, rigid bodies, joints, morphs
    for (part, doc) in &parsed_parts {
        let map = &part.manifest.part_mapping;

        if doc.vertices.len() != map.vertex_old_indices.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' vertex_old_indices len mismatch",
                part.label
            )));
        }
        if doc.materials.len() != map.material_old_indices.len()
            || doc.materials.len() != map.material_orig_tex_indices.len()
        {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' material mapping len mismatch",
                part.label
            )));
        }
        if doc.bones.len() != map.bone_old_indices.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' bone_old_indices len mismatch",
                part.label
            )));
        }
        if doc.rigid_bodies.len() != map.rigid_body_old_indices.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' rigid_body_old_indices len mismatch",
                part.label
            )));
        }
        if doc.joints.len() != map.joint_old_indices.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' joint_old_indices len mismatch",
                part.label
            )));
        }
        if doc.morphs.len() != map.morph_old_indices.len() {
            return Err(ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: part '{}' morph_old_indices len mismatch",
                part.label
            )));
        }

        let map_bone = |part_bi: i32| -> i32 {
            if part_bi < 0 {
                -1
            } else {
                map.bone_old_indices
                    .get(part_bi as usize)
                    .copied()
                    .unwrap_or(-1)
            }
        };
        let map_rb = |part_ri: i32| -> i32 {
            if part_ri < 0 {
                -1
            } else {
                map.rigid_body_old_indices
                    .get(part_ri as usize)
                    .copied()
                    .unwrap_or(-1)
            }
        };
        let map_morph = |part_mo: i32| -> i32 {
            if part_mo < 0 {
                -1
            } else {
                map.morph_old_indices
                    .get(part_mo as usize)
                    .copied()
                    .unwrap_or(-1)
            }
        };

        // Vertices
        for (part_vi, v) in doc.vertices.iter().enumerate() {
            let src_vi = map.vertex_old_indices[part_vi];
            let slot = vertex_slots.get_mut(src_vi as usize).ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: vertex index {src_vi} out of range in part '{}'",
                    part.label
                ))
            })?;
            if slot.is_none() {
                let mut restored = v.clone();
                if let Some(orig_bones) = map.vertex_orig_bones.get(&src_vi) {
                    restored.weight.bones = *orig_bones;
                } else {
                    let slots = weight_slot_count(restored.weight.weight_type);
                    for s in 0..slots {
                        if restored.weight.bones[s] >= 0 {
                            restored.weight.bones[s] = map_bone(restored.weight.bones[s]);
                        }
                    }
                }
                *slot = Some(restored);
            }
        }

        // Materials & face slices
        let ranges = doc.material_index_ranges();
        for (part_mi, mat) in doc.materials.iter().enumerate() {
            let src_mi = map.material_old_indices[part_mi];
            let orig_tex = map.material_orig_tex_indices[part_mi];
            let mut restored_mat = mat.clone();
            restored_mat.texture_index = orig_tex[0];
            restored_mat.sphere_texture_index = orig_tex[1];
            restored_mat.toon_index = orig_tex[2];
            mat_slots[src_mi] = Some(restored_mat);

            let (s, e) = ranges[part_mi];
            let mut src_slice = Vec::with_capacity(e.saturating_sub(s));
            for &part_vi in &doc.indices[s..e] {
                let src_vi = *map.vertex_old_indices.get(part_vi as usize).ok_or_else(|| {
                    ScannerPmxError::Assembly(format!(
                        "EXACT_RESTORE_MISMATCH: face vertex {part_vi} out of range in part '{}'",
                        part.label
                    ))
                })?;
                src_slice.push(src_vi);
            }
            mat_face_slices[src_mi] = Some(src_slice);
        }

        // Bones
        for (part_bi, b) in doc.bones.iter().enumerate() {
            let src_bi = map.bone_old_indices[part_bi];
            if src_bi < 0 || (src_bi as usize) >= bone_slots.len() {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: bone index {src_bi} out of range in part '{}'",
                    part.label
                )));
            }
            if bone_slots[src_bi as usize].is_none() {
                let mut restored = b.clone();
                restored.parent_index = map_bone(restored.parent_index);
                if let Some(ti) = restored.tail_bone_index {
                    restored.tail_bone_index = Some(map_bone(ti));
                }
                if let Some(ii) = restored.inherit_parent_index {
                    restored.inherit_parent_index = Some(map_bone(ii));
                }
                if let Some(ik) = &mut restored.ik {
                    ik.target_index = map_bone(ik.target_index);
                    for link in &mut ik.links {
                        link.bone_index = map_bone(link.bone_index);
                    }
                }
                bone_slots[src_bi as usize] = Some(restored);
            }
        }

        // Rigid bodies
        for (part_ri, rb) in doc.rigid_bodies.iter().enumerate() {
            let src_ri = map.rigid_body_old_indices[part_ri];
            if src_ri < 0 || (src_ri as usize) >= rb_slots.len() {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: rigid body index {src_ri} out of range in part '{}'",
                    part.label
                )));
            }
            if rb_slots[src_ri as usize].is_none() {
                let mut restored = rb.clone();
                restored.bone_index = map_bone(restored.bone_index);
                rb_slots[src_ri as usize] = Some(restored);
            }
        }

        // Joints
        for (part_ji, j) in doc.joints.iter().enumerate() {
            let src_ji = map.joint_old_indices[part_ji];
            if src_ji < 0 || (src_ji as usize) >= joint_slots.len() {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: joint index {src_ji} out of range in part '{}'",
                    part.label
                )));
            }
            if joint_slots[src_ji as usize].is_none() {
                let mut restored = j.clone();
                restored.rigid_body_a = map_rb(restored.rigid_body_a);
                restored.rigid_body_b = map_rb(restored.rigid_body_b);
                joint_slots[src_ji as usize] = Some(restored);
            }
        }

        // Morphs (scatter offsets by original ordinals!)
        for (part_mo, mo) in doc.morphs.iter().enumerate() {
            let src_mo = map.morph_old_indices[part_mo];
            if src_mo < 0 || (src_mo as usize) >= morph_accs.len() {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: morph index {src_mo} out of range in part '{}'",
                    part.label
                )));
            }
            if matches!(morph_accs[src_mo as usize], Some(MorphAccumulator::Unassigned(_))) {
                continue;
            }
            let ords = map.morph_offset_ordinals.get(&part_mo).ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing morph_offset_ordinals for morph #{part_mo} in part '{}'",
                    part.label
                ))
            })?;
            if ords.len() != mo.offsets.len() {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: morph #{part_mo} ordinal len ({}) != offsets len ({}) in part '{}'",
                    ords.len(),
                    mo.offsets.len(),
                    part.label
                )));
            }

            let acc = &mut morph_accs[src_mo as usize];
            match &mo.offsets {
                FullPmxMorphOffsets::Group(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Group(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Group(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Group(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (group)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        target.entry(ord).or_insert_with(|| GroupMorphOffset {
                            morph_index: map_morph(o.morph_index),
                            weight: o.weight,
                        });
                    }
                }
                FullPmxMorphOffsets::Flip(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Flip(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Flip(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Flip(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (flip)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        target.entry(ord).or_insert_with(|| GroupMorphOffset {
                            morph_index: map_morph(o.morph_index),
                            weight: o.weight,
                        });
                    }
                }
                FullPmxMorphOffsets::Vertex(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Vertex(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Vertex(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Vertex(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (vertex)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        let src_vi = *map
                            .vertex_old_indices
                            .get(o.vertex_index as usize)
                            .ok_or_else(|| {
                                ScannerPmxError::Assembly(format!(
                                    "EXACT_RESTORE_MISMATCH: morph vertex {} out of range in part '{}'",
                                    o.vertex_index, part.label
                                ))
                            })?;
                        target.entry(ord).or_insert_with(|| VertexMorphOffset {
                            vertex_index: src_vi,
                            translation: o.translation,
                        });
                    }
                }
                FullPmxMorphOffsets::Bone(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Bone(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Bone(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Bone(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (bone)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        target.entry(ord).or_insert_with(|| BoneMorphOffset {
                            bone_index: map_bone(o.bone_index),
                            translation: o.translation,
                            rotation: o.rotation,
                        });
                    }
                }
                FullPmxMorphOffsets::Uv(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Uv(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Uv(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Uv(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (uv)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        let src_vi = *map
                            .vertex_old_indices
                            .get(o.vertex_index as usize)
                            .ok_or_else(|| {
                                ScannerPmxError::Assembly(format!(
                                    "EXACT_RESTORE_MISMATCH: UV morph vertex {} out of range in part '{}'",
                                    o.vertex_index, part.label
                                ))
                            })?;
                        target.entry(ord).or_insert_with(|| UvMorphOffset {
                            vertex_index: src_vi,
                            floats: o.floats,
                        });
                    }
                }
                FullPmxMorphOffsets::Material(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Material(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Material(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Material(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (material)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        let mut c = o.clone();
                        if c.material_index >= 0 {
                            c.material_index = *map
                                .material_old_indices
                                .get(c.material_index as usize)
                                .ok_or_else(|| {
                                    ScannerPmxError::Assembly(format!(
                                        "EXACT_RESTORE_MISMATCH: material morph idx {} out of range",
                                        c.material_index
                                    ))
                                })? as i32;
                        }
                        target.entry(ord).or_insert(c);
                    }
                }
                FullPmxMorphOffsets::Impulse(list) => {
                    let target = match acc {
                        Some(MorphAccumulator::Impulse(m)) => m,
                        None => {
                            *acc = Some(MorphAccumulator::Impulse(BTreeMap::new()));
                            match acc.as_mut().unwrap() {
                                MorphAccumulator::Impulse(m) => m,
                                _ => unreachable!(),
                            }
                        }
                        _ => {
                            return Err(ScannerPmxError::Assembly(format!(
                                "EXACT_RESTORE_MISMATCH: morph #{src_mo} type mismatch (impulse)"
                            )))
                        }
                    };
                    for (&ord, o) in ords.iter().zip(list.iter()) {
                        target.entry(ord).or_insert_with(|| ImpulseMorphOffset {
                            rigid_body_index: map_rb(o.rigid_body_index),
                            is_local: o.is_local,
                            velocity: o.velocity,
                            torque: o.torque,
                        });
                    }
                }
            }
        }
    }

    // Fill cross-part & unassigned joints after scattering all retained joints
    for (part, _) in &parsed_parts {
        for (ji, j) in &part.manifest.unassigned_joints {
            if let Some(slot) = joint_slots.get_mut(*ji) {
                if slot.is_none() {
                    *slot = Some(j.clone());
                }
            }
        }
    }

    // 4. Finalize dense arrays, verifying zero gaps
    let vertices: Vec<FullPmxVertex> = vertex_slots
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            v.ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source vertex #{i}"
                ))
            })
        })
        .collect::<Result<_>>()?;

    let materials: Vec<PmxMaterial> = mat_slots
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            m.ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source material #{i}"
                ))
            })
        })
        .collect::<Result<_>>()?;

    let mut indices: Vec<u32> = Vec::with_capacity(first_manifest.index_count);
    for (i, slice_opt) in mat_face_slices.into_iter().enumerate() {
        let slice = slice_opt.ok_or_else(|| {
            ScannerPmxError::Assembly(format!(
                "EXACT_RESTORE_MISMATCH: missing face slice for source material #{i}"
            ))
        })?;
        indices.extend(slice);
    }

    let bones: Vec<FullPmxBone> = bone_slots
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            b.ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source bone #{i}"
                ))
            })
        })
        .collect::<Result<_>>()?;

    let rigid_bodies: Vec<PmxRigidBody> = rb_slots
        .into_iter()
        .enumerate()
        .map(|(i, rb)| {
            rb.ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source rigid body #{i}"
                ))
            })
        })
        .collect::<Result<_>>()?;

    let joints: Vec<PmxJoint> = joint_slots
        .into_iter()
        .enumerate()
        .map(|(i, j)| {
            j.ok_or_else(|| {
                ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source joint #{i}"
                ))
            })
        })
        .collect::<Result<_>>()?;

    fn check_contiguous<T>(map: BTreeMap<usize, T>, morph_idx: usize) -> Result<Vec<T>> {
        let mut out = Vec::with_capacity(map.len());
        for (expected, (actual, val)) in map.into_iter().enumerate() {
            if expected != actual {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: morph #{morph_idx} offset ordinal gap (expected {expected}, got {actual})"
                )));
            }
            out.push(val);
        }
        Ok(out)
    }

    let mut morphs: Vec<FullPmxMorph> = Vec::with_capacity(first_manifest.morph_count);
    for (idx, (hdr, acc_opt)) in first_manifest
        .morph_headers
        .iter()
        .zip(morph_accs.into_iter())
        .enumerate()
    {
        let offsets = match acc_opt {
            Some(MorphAccumulator::Unassigned(o)) => o,
            Some(MorphAccumulator::Group(m)) => {
                FullPmxMorphOffsets::Group(check_contiguous(m, idx)?)
            }
            Some(MorphAccumulator::Flip(m)) => {
                FullPmxMorphOffsets::Flip(check_contiguous(m, idx)?)
            }
            Some(MorphAccumulator::Vertex(m)) => {
                FullPmxMorphOffsets::Vertex(check_contiguous(m, idx)?)
            }
            Some(MorphAccumulator::Bone(m)) => {
                FullPmxMorphOffsets::Bone(check_contiguous(m, idx)?)
            }
            Some(MorphAccumulator::Uv(m)) => FullPmxMorphOffsets::Uv(check_contiguous(m, idx)?),
            Some(MorphAccumulator::Material(m)) => {
                FullPmxMorphOffsets::Material(check_contiguous(m, idx)?)
            }
            Some(MorphAccumulator::Impulse(m)) => {
                FullPmxMorphOffsets::Impulse(check_contiguous(m, idx)?)
            }
            None => {
                return Err(ScannerPmxError::Assembly(format!(
                    "EXACT_RESTORE_MISMATCH: missing source morph #{idx} ('{}')",
                    hdr.name_jp
                )))
            }
        };
        morphs.push(FullPmxMorph {
            name_jp: hdr.name_jp.clone(),
            name_en: hdr.name_en.clone(),
            panel: hdr.panel,
            morph_type: hdr.morph_type,
            offsets,
        });
    }

    let restored_doc = FullPmxDocument {
        header: first_manifest.header.clone(),
        extra_globals: first_manifest.extra_globals.clone(),
        model_info: first_manifest.model_info.clone(),
        vertices,
        indices,
        textures: first_manifest.textures.clone(),
        materials,
        bones,
        morphs,
        display_frames: first_manifest.display_frames.clone(),
        rigid_bodies,
        joints,
        soft_body_count: 0,
        has_soft_body_section: first_manifest.has_soft_body_section,
        trailing_bytes_len: 0,
    };

    let integrity = verify_full_pmx(&restored_doc);
    let pmx_bytes = write_full_pmx_bytes(&restored_doc)?;
    let output_blake3 = blake3::hash(&pmx_bytes).to_hex().to_string();

    if output_blake3 != source_blake3 {
        return Err(ScannerPmxError::Assembly(format!(
            "EXACT_RESTORE_MISMATCH: output BLAKE3 ({output_blake3}) != source BLAKE3 ({source_blake3})"
        )));
    }

    let reparsed = parse_full_pmx_bytes(&pmx_bytes)?;
    let round_trip_verified = reparsed.quick_stats() == restored_doc.quick_stats();
    if !round_trip_verified {
        return Err(ScannerPmxError::Assembly(
            "EXACT_RESTORE_MISMATCH: restored PMX failed round-trip re-parse verification"
                .to_string(),
        ));
    }

    let stats = restored_doc.quick_stats();
    let referenced_textures = restored_doc.referenced_textures();
    let extra_asset_paths: Vec<String> = extra_assets_set.into_iter().collect();

    let verification = AssemblyVerificationReport {
        ok: integrity.valid && round_trip_verified && output_blake3 == source_blake3,
        output_name: output_name.to_string(),
        base_stats: stats.clone(),
        merged_stats: stats.clone(),
        merged_addon_labels,
        shared_bones_mapped: 0,
        added_bones: 0,
        new_orphan_vertices: 0,
        new_zero_area_faces: 0,
        texture_collisions: Vec::new(),
        texture_rewrites: Vec::new(),
        integrity,
        round_trip_verified,
        warnings: Vec::new(),
        exact_restore_attempted: true,
        exact_restore_verified: true,
        source_blake3: Some(source_blake3),
        output_blake3: Some(output_blake3.clone()),
        fallback_to_free_compose: false,
        fallback_reason: None,
        preserved_extra_assets: extra_asset_paths.clone(),
    };

    Ok(PmxAssemblyResult {
        pmx_bytes,
        pmx_blake3: output_blake3,
        stats,
        referenced_textures,
        extra_asset_paths,
        verification,
    })
}

/// L3 PMX Assembler supporting both `ExactRestore` (when manifests are attached to `base_manifest`
/// and every `PmxAssemblyInput`) and declarative `FreeCompose` recipe controls.
pub fn assemble_pmx_parts_with_options(
    base_body: &FullPmxDocument,
    base_texture_hashes: &HashMap<String, String>,
    addons: &[PmxAssemblyInput],
    output_name: &str,
    options: &PmxAssemblyOptions,
) -> Result<PmxAssemblyResult> {
    assemble_pmx_parts_with_options_and_manifests(
        base_body,
        base_texture_hashes,
        None,
        None,
        addons,
        output_name,
        options,
    )
}

/// Full-featured L3 PMX Assembler allowing an optional base `PmxExactRestoreManifest` and base raw
/// PMX BLAKE3 hash for `PmxAssemblyMode::ExactRestore` verification.
pub fn assemble_pmx_parts_with_options_and_manifests(
    base_body: &FullPmxDocument,
    base_texture_hashes: &HashMap<String, String>,
    base_manifest: Option<&PmxExactRestoreManifest>,
    base_pmx_blake3: Option<&str>,
    addons: &[PmxAssemblyInput],
    output_name: &str,
    options: &PmxAssemblyOptions,
) -> Result<PmxAssemblyResult> {
    base_body.ensure_writable("assemble_pmx_parts (base)")?;
    for addon in addons {
        addon
            .doc
            .ensure_writable(&format!("assemble_pmx_parts (addon '{}')", addon.label))?;
    }

    let mut exact_restore_attempted = false;
    let mut exact_restore_source_blake3: Option<String> = None;
    let mut fallback_reason: Option<String> = None;

    if options.mode == PmxAssemblyMode::ExactRestore {
        exact_restore_attempted = true;
        let attempt = try_exact_restore_from_docs(
            base_body,
            base_manifest,
            base_pmx_blake3,
            addons,
            output_name,
            options,
        );
        match attempt {
            Ok(mut res) => {
                // Append any explicitly requested extra_asset_paths
                if !options.extra_asset_paths.is_empty() {
                    let mut set: BTreeSet<String> =
                        res.extra_asset_paths.iter().cloned().collect();
                    for p in &options.extra_asset_paths {
                        let norm = normalize_pmx_rel_path(p);
                        if !norm.is_empty() {
                            set.insert(norm);
                        }
                    }
                    res.extra_asset_paths = set.into_iter().collect();
                    res.verification.preserved_extra_assets = res.extra_asset_paths.clone();
                }
                return Ok(res);
            }
            Err((reason, src_hash)) => {
                exact_restore_source_blake3 = src_hash;
                if options.strict_exact_restore {
                    return Err(ScannerPmxError::Assembly(format!(
                        "EXACT_RESTORE_MISMATCH: {reason}"
                    )));
                }
                fallback_reason = Some(reason);
            }
        }
    }

    let mut result = assemble_pmx_free_compose(
        base_body,
        base_texture_hashes,
        addons,
        output_name,
        options,
    )?;

    if exact_restore_attempted {
        if let Some(reason) = fallback_reason {
            result
                .verification
                .warnings
                .push(format!("EXACT_RESTORE_FALLBACK: {reason}"));
            result.verification.fallback_to_free_compose = true;
            result.verification.fallback_reason = Some(reason);
        }
        result.verification.exact_restore_attempted = true;
        result.verification.exact_restore_verified = false;
        result.verification.source_blake3 = exact_restore_source_blake3;
        result.verification.output_blake3 = Some(result.pmx_blake3.clone());
    }

    Ok(result)
}

fn try_exact_restore_from_docs(
    base_body: &FullPmxDocument,
    base_manifest: Option<&PmxExactRestoreManifest>,
    base_pmx_blake3: Option<&str>,
    addons: &[PmxAssemblyInput],
    output_name: &str,
    options: &PmxAssemblyOptions,
) -> std::result::Result<PmxAssemblyResult, (String, Option<String>)> {
    let base_m = base_manifest
        .ok_or_else(|| ("missing exact restore manifest for base slot".to_string(), None))?;
    let src_hash = Some(base_m.source_pmx_blake3.clone());

    if addons.iter().any(|a| !a.strip_base_materials.is_empty()) {
        return Err((
            "strip_base_materials is active; cannot perform lossless exact restore".to_string(),
            src_hash,
        ));
    }

    let base_bytes = write_full_pmx_bytes(base_body)
        .map_err(|e| (format!("failed to serialize base PMX: {e}"), src_hash.clone()))?;
    if let Some(expected_base_hash) = base_pmx_blake3 {
        let actual_base_hash = blake3::hash(&base_bytes).to_hex().to_string();
        if actual_base_hash != expected_base_hash {
            return Err((
                format!(
                    "base PMX hash mismatch (expected {expected_base_hash}, got {actual_base_hash})"
                ),
                src_hash,
            ));
        }
    }

    let mut inputs = Vec::with_capacity(1 + addons.len());
    inputs.push(PmxExactRestorePartInput {
        label: options
            .base_slot_key
            .clone()
            .unwrap_or_else(|| "base".to_string()),
        part_pmx_bytes: base_bytes,
        manifest: base_m.clone(),
    });

    for addon in addons {
        let am = addon.exact_restore_manifest.as_ref().ok_or_else(|| {
            (
                format!("missing exact restore manifest for addon '{}'", addon.label),
                src_hash.clone(),
            )
        })?;
        let addon_bytes = write_full_pmx_bytes(&addon.doc).map_err(|e| {
            (
                format!("failed to serialize addon '{}': {e}", addon.label),
                src_hash.clone(),
            )
        })?;
        if let Some(expected_addon_hash) = addon.part_pmx_blake3.as_deref() {
            let actual_addon_hash = blake3::hash(&addon_bytes).to_hex().to_string();
            if actual_addon_hash != expected_addon_hash {
                return Err((
                    format!(
                        "addon '{}' PMX hash mismatch (expected {expected_addon_hash}, got {actual_addon_hash})",
                        addon.label
                    ),
                    src_hash,
                ));
            }
        }
        inputs.push(PmxExactRestorePartInput {
            label: addon.label.clone(),
            part_pmx_bytes: addon_bytes,
            manifest: am.clone(),
        });
    }

    assemble_pmx_parts_exact_restore(&inputs, output_name).map_err(|e| {
        let msg = e.to_string();
        let clean = msg
            .strip_prefix("EXACT_RESTORE_MISMATCH: ")
            .unwrap_or(&msg)
            .to_string();
        (clean, src_hash)
    })
}

fn assemble_pmx_free_compose(
    base_body: &FullPmxDocument,
    base_texture_hashes: &HashMap<String, String>,
    addons: &[PmxAssemblyInput],
    output_name: &str,
    options: &PmxAssemblyOptions,
) -> Result<PmxAssemblyResult> {
    let base_integrity = verify_full_pmx(base_body);
    let mut warnings = Vec::new();
    let mut texture_collisions: Vec<TextureCollision> = Vec::new();
    let mut texture_rewrites: Vec<TexturePathRewrite> = Vec::new();

    let tex_policy = options.texture_policy.unwrap_or(if options.allow_texture_rewrite {
        PmxTexturePolicy::RewriteOnCollision
    } else {
        PmxTexturePolicy::Dedup
    });

    // Determine unified additional vec4 count & encoding
    let max_vec4 = addons
        .iter()
        .map(|a| a.doc.header.additional_vec4_count)
        .fold(base_body.header.additional_vec4_count, u8::max);
    let version = addons
        .iter()
        .map(|a| a.doc.header.version)
        .fold(base_body.header.version, f32::max);

    // Optional base material stripping requested by addons
    let strip_set: HashSet<usize> = addons
        .iter()
        .flat_map(|a| a.strip_base_materials.iter().copied())
        .collect();

    // Initialize merged state from base_body (keeping all base bones/morphs/RBs/joints intact!)
    let mut merged_vertices: Vec<FullPmxVertex> = base_body
        .vertices
        .iter()
        .cloned()
        .map(|mut v| {
            v.additional_vec4s.resize(max_vec4 as usize, [0.0; 4]);
            v
        })
        .collect();

    let base_slot_label = options
        .base_slot_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("body")
        .to_string();

    let mut merged_indices: Vec<u32> = Vec::new();
    let mut merged_materials: Vec<PmxMaterial> = Vec::new();
    let mut material_owner_slots: Vec<String> = Vec::new();
    let mut material_face_slices: Vec<Vec<u32>> = Vec::new();
    let mut base_mat_remap: HashMap<i32, i32> = HashMap::new();
    let base_ranges = base_body.material_index_ranges();
    for (mi, mat) in base_body.materials.iter().enumerate() {
        if strip_set.contains(&mi) {
            continue;
        }
        let (s, e) = base_ranges[mi];
        let mut cloned = mat.clone();
        let slice = &base_body.indices[s..e];
        merged_indices.extend_from_slice(slice);
        material_face_slices.push(slice.to_vec());
        material_owner_slots.push(base_slot_label.clone());
        cloned.face_index_count = slice.len() as i32;
        cloned.face_count = (slice.len() / 3) as i32;
        base_mat_remap.insert(mi as i32, merged_materials.len() as i32);
        merged_materials.push(cloned);
    }

    // Unified texture table: normalized_lower -> (index, source_label, optional_hash)
    let mut merged_textures: Vec<String> = base_body.textures.clone();
    let mut tex_registry: HashMap<String, (i32, String, Option<String>)> = HashMap::new();
    let base_hashes_ci = build_ci_map(base_texture_hashes);
    for (ti, raw_t) in merged_textures.iter().enumerate() {
        let norm = normalize_pmx_rel_path(raw_t).to_lowercase();
        if !norm.is_empty() {
            let h = base_hashes_ci.get(&norm).cloned();
            tex_registry
                .entry(norm)
                .or_insert((ti as i32, "base".to_string(), h));
        }
    }

    // Unified bone table keyed by canonical bone name
    let mut merged_bones: Vec<FullPmxBone> = base_body.bones.clone();
    let mut bone_name_to_idx: HashMap<String, i32> = HashMap::new();
    for (bi, b) in merged_bones.iter().enumerate() {
        let name = display_name(&b.name_jp, &b.name_en);
        if !name.is_empty() {
            bone_name_to_idx.entry(name).or_insert(bi as i32);
        }
    }

    let mut merged_morphs: Vec<FullPmxMorph> = base_body
        .morphs
        .iter()
        .cloned()
        .map(|mut mo| {
            if let FullPmxMorphOffsets::Material(ref mut list) = mo.offsets {
                list.retain_mut(|o| {
                    if o.material_index == -1 {
                        true
                    } else if let Some(&nm) = base_mat_remap.get(&o.material_index) {
                        o.material_index = nm;
                        true
                    } else {
                        false
                    }
                });
            }
            mo
        })
        .collect();
    let mut morph_key_to_idx: HashMap<(String, u8), usize> = HashMap::new();
    for (mi, mo) in merged_morphs.iter().enumerate() {
        let key = (
            display_name(&mo.name_jp, &mo.name_en),
            morph_type_to_u8(mo.morph_type),
        );
        if !key.0.is_empty() {
            morph_key_to_idx.entry(key).or_insert(mi);
        }
    }

    let mut merged_frames: Vec<FullPmxDisplayFrame> = base_body.display_frames.clone();
    let mut merged_rbs: Vec<PmxRigidBody> = base_body.rigid_bodies.clone();
    let mut static_rb_keys: HashMap<(String, i32), i32> = HashMap::new();
    for (ri, rb) in merged_rbs.iter().enumerate() {
        if rb.physics_mode == PmxPhysicsMode::FollowBone {
            static_rb_keys
                .entry((display_name(&rb.name_jp, &rb.name_en), rb.bone_index))
                .or_insert(ri as i32);
        }
    }
    let mut merged_joints: Vec<PmxJoint> = base_body.joints.clone();

    let mut shared_bones_mapped = 0usize;
    let mut added_bones = 0usize;
    let mut merged_addon_labels = Vec::with_capacity(addons.len());

    // Merge each addon in order
    for addon in addons {
        merged_addon_labels.push(addon.label.clone());
        let addon_slot = addon
            .slot_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| addon.label.clone());
        let a = &addon.doc;
        let addon_hashes_ci = build_ci_map(&addon.texture_hashes);

        // 1. Texture table merge honoring `tex_policy`
        let mut addon_tex_map: Vec<i32> = vec![-1; a.textures.len()];
        for (ti, raw_t) in a.textures.iter().enumerate() {
            let norm = normalize_pmx_rel_path(raw_t);
            let key = norm.to_lowercase();
            let addon_hash = addon_hashes_ci.get(&key).cloned();

            match tex_policy {
                PmxTexturePolicy::PreserveAliases => {
                    if let Some((_existing_idx, _existing_src, existing_hash)) =
                        tex_registry.get(&key).cloned()
                    {
                        let collides = match (&existing_hash, &addon_hash) {
                            (Some(h1), Some(h2)) => h1 != h2,
                            _ => false,
                        };
                        if collides {
                            let h2 = addon_hash.unwrap_or_default();
                            let safe_label = sanitize_slug(&addon.label);
                            let rewritten = format!("parts/{safe_label}/{norm}");
                            let new_idx = merged_textures.len() as i32;
                            merged_textures.push(rewritten.clone());
                            tex_registry.insert(
                                rewritten.to_lowercase(),
                                (new_idx, addon.label.clone(), Some(h2.clone())),
                            );
                            texture_rewrites.push(TexturePathRewrite {
                                source_label: addon.label.clone(),
                                original_path: norm,
                                rewritten_path: rewritten,
                                blake3_hash: h2,
                            });
                            addon_tex_map[ti] = new_idx;
                        } else {
                            // Append without collapsing duplicate aliases!
                            let new_idx = merged_textures.len() as i32;
                            merged_textures.push(raw_t.clone());
                            addon_tex_map[ti] = new_idx;
                        }
                    } else {
                        let new_idx = merged_textures.len() as i32;
                        merged_textures.push(raw_t.clone());
                        if !key.is_empty() {
                            tex_registry
                                .insert(key, (new_idx, addon.label.clone(), addon_hash));
                        }
                        addon_tex_map[ti] = new_idx;
                    }
                }
                PmxTexturePolicy::Dedup | PmxTexturePolicy::RewriteOnCollision => {
                    if let Some((existing_idx, existing_src, existing_hash)) =
                        tex_registry.get(&key).cloned()
                    {
                        let collides = match (&existing_hash, &addon_hash) {
                            (Some(h1), Some(h2)) => h1 != h2,
                            _ => false,
                        };
                        if !collides {
                            addon_tex_map[ti] = existing_idx;
                        } else {
                            let h1 = existing_hash.unwrap_or_default();
                            let h2 = addon_hash.unwrap_or_default();
                            if tex_policy == PmxTexturePolicy::RewriteOnCollision {
                                let safe_label = sanitize_slug(&addon.label);
                                let rewritten = format!("parts/{safe_label}/{norm}");
                                let new_idx = merged_textures.len() as i32;
                                merged_textures.push(rewritten.clone());
                                tex_registry.insert(
                                    rewritten.to_lowercase(),
                                    (new_idx, addon.label.clone(), Some(h2.clone())),
                                );
                                texture_rewrites.push(TexturePathRewrite {
                                    source_label: addon.label.clone(),
                                    original_path: norm,
                                    rewritten_path: rewritten,
                                    blake3_hash: h2,
                                });
                                addon_tex_map[ti] = new_idx;
                            } else {
                                texture_collisions.push(TextureCollision {
                                    path: norm,
                                    existing_source: existing_src,
                                    existing_hash: h1,
                                    colliding_source: addon.label.clone(),
                                    colliding_hash: h2,
                                });
                                addon_tex_map[ti] = existing_idx;
                            }
                        }
                    } else {
                        let new_idx = merged_textures.len() as i32;
                        merged_textures.push(raw_t.clone());
                        if !key.is_empty() {
                            tex_registry
                                .insert(key, (new_idx, addon.label.clone(), addon_hash));
                        }
                        addon_tex_map[ti] = new_idx;
                    }
                }
            }
        }

        // 2. Bone-name union & index remapping (two-pass so forward parent/tail/IK references resolve cleanly!)
        let mut addon_bone_map: Vec<i32> = vec![-1; a.bones.len()];
        let mut new_bone_pairs: Vec<(usize, usize)> = Vec::new(); // (addon_idx, merged_idx)
        for (bi, b) in a.bones.iter().enumerate() {
            let name = display_name(&b.name_jp, &b.name_en);
            if !name.is_empty() {
                if let Some(&existing_bi) = bone_name_to_idx.get(&name) {
                    addon_bone_map[bi] = existing_bi;
                    shared_bones_mapped += 1;
                    continue;
                }
            }
            let new_bi = merged_bones.len();
            addon_bone_map[bi] = new_bi as i32;
            if !name.is_empty() {
                bone_name_to_idx.insert(name, new_bi as i32);
            }
            merged_bones.push(b.clone());
            new_bone_pairs.push((bi, new_bi));
            added_bones += 1;
        }

        let map_addon_bone = |old: i32| -> i32 {
            if old < 0 {
                -1
            } else {
                addon_bone_map.get(old as usize).copied().unwrap_or(-1)
            }
        };

        for &(_, merged_bi) in &new_bone_pairs {
            let b = &mut merged_bones[merged_bi];
            b.parent_index = map_addon_bone(b.parent_index);
            if b.parent_index < 0 && merged_bi > 0 {
                // Attach orphan addon root cleanly under base root bone 0
                b.parent_index = 0;
                warnings.push(format!(
                    "Addon '{}' bone '{}' had no parent; attached under base root bone 0",
                    addon.label,
                    display_name(&b.name_jp, &b.name_en)
                ));
            }
            if let Some(ti) = b.tail_bone_index {
                b.tail_bone_index = Some(map_addon_bone(ti));
            }
            if let Some(ii) = b.inherit_parent_index {
                b.inherit_parent_index = Some(map_addon_bone(ii));
            }
            if let Some(ik) = &mut b.ik {
                ik.target_index = map_addon_bone(ik.target_index);
                for link in &mut ik.links {
                    link.bone_index = map_addon_bone(link.bone_index);
                }
            }
        }

        // 3. Append vertices with remapped bone weights
        let vert_base = merged_vertices.len() as u32;
        for v in &a.vertices {
            let mut cloned = v.clone();
            cloned.additional_vec4s.resize(max_vec4 as usize, [0.0; 4]);
            let slots = weight_slot_count(cloned.weight.weight_type);
            for s in 0..slots {
                if cloned.weight.bones[s] >= 0 {
                    let mb = map_addon_bone(cloned.weight.bones[s]);
                    cloned.weight.bones[s] = if mb >= 0 { mb } else { 0 };
                }
            }
            merged_vertices.push(cloned);
        }

        // 4. Append faces & materials with remapped texture indices
        let mat_base = merged_materials.len() as i32;
        let addon_ranges = a.material_index_ranges();
        for (mi, mat) in a.materials.iter().enumerate() {
            let (s, e) = addon_ranges[mi];
            let slice = &a.indices[s..e];
            let mut remapped_slice = Vec::with_capacity(slice.len());
            for &vi in slice {
                let rv = vert_base + vi;
                merged_indices.push(rv);
                remapped_slice.push(rv);
            }
            material_face_slices.push(remapped_slice);
            material_owner_slots.push(addon_slot.clone());
            let mut cloned = mat.clone();
            cloned.texture_index = remap_vec_idx(&addon_tex_map, cloned.texture_index);
            cloned.sphere_texture_index = remap_vec_idx(&addon_tex_map, cloned.sphere_texture_index);
            if !cloned.toon_is_internal {
                cloned.toon_index = remap_vec_idx(&addon_tex_map, cloned.toon_index);
            }
            cloned.face_index_count = slice.len() as i32;
            cloned.face_count = (slice.len() / 3) as i32;
            merged_materials.push(cloned);
        }

        // 5. Merge rigid bodies & joints (deduplicate identical static FollowBone colliders; keep all dynamic RBs!)
        let mut addon_rb_map: Vec<i32> = vec![-1; a.rigid_bodies.len()];
        for (ri, rb) in a.rigid_bodies.iter().enumerate() {
            let mapped_bone = map_addon_bone(rb.bone_index);
            if rb.physics_mode == PmxPhysicsMode::FollowBone {
                let key = (display_name(&rb.name_jp, &rb.name_en), mapped_bone);
                if let Some(&existing_ri) = static_rb_keys.get(&key) {
                    addon_rb_map[ri] = existing_ri;
                    continue;
                }
                let new_ri = merged_rbs.len() as i32;
                static_rb_keys.insert(key, new_ri);
                let mut cloned = rb.clone();
                cloned.bone_index = mapped_bone;
                merged_rbs.push(cloned);
                addon_rb_map[ri] = new_ri;
            } else {
                let new_ri = merged_rbs.len() as i32;
                let mut cloned = rb.clone();
                cloned.bone_index = mapped_bone;
                merged_rbs.push(cloned);
                addon_rb_map[ri] = new_ri;
            }
        }

        for j in &a.joints {
            let na = remap_vec_idx(&addon_rb_map, j.rigid_body_a);
            let nb = remap_vec_idx(&addon_rb_map, j.rigid_body_b);
            if na >= 0 && nb >= 0 {
                let mut cloned = j.clone();
                cloned.rigid_body_a = na;
                cloned.rigid_body_b = nb;
                merged_joints.push(cloned);
            }
        }

        // 6. Merge morphs (combine matching Vertex/UV/Material morphs by name+type so sliders drive body+cloth together)
        let mut addon_morph_map: Vec<i32> = vec![-1; a.morphs.len()];
        let mut deferred_group: Vec<(usize, &FullPmxMorph)> = Vec::new();

        for (mi, mo) in a.morphs.iter().enumerate() {
            let remapped_offsets = match &mo.offsets {
                FullPmxMorphOffsets::Vertex(list) => FullPmxMorphOffsets::Vertex(
                    list.iter()
                        .map(|o| VertexMorphOffset {
                            vertex_index: vert_base + o.vertex_index,
                            translation: o.translation,
                        })
                        .collect(),
                ),
                FullPmxMorphOffsets::Uv(list) => FullPmxMorphOffsets::Uv(
                    list.iter()
                        .map(|o| UvMorphOffset {
                            vertex_index: vert_base + o.vertex_index,
                            floats: o.floats,
                        })
                        .collect(),
                ),
                FullPmxMorphOffsets::Bone(list) => FullPmxMorphOffsets::Bone(
                    list.iter()
                        .filter_map(|o| {
                            let nb = map_addon_bone(o.bone_index);
                            (nb >= 0).then_some(BoneMorphOffset {
                                bone_index: nb,
                                translation: o.translation,
                                rotation: o.rotation,
                            })
                        })
                        .collect(),
                ),
                FullPmxMorphOffsets::Material(list) => FullPmxMorphOffsets::Material(
                    list.iter()
                        .map(|o| {
                            let mut c = o.clone();
                            if c.material_index >= 0 {
                                c.material_index += mat_base;
                            }
                            c
                        })
                        .collect(),
                ),
                FullPmxMorphOffsets::Impulse(list) => FullPmxMorphOffsets::Impulse(
                    list.iter()
                        .filter_map(|o| {
                            let nr = remap_vec_idx(&addon_rb_map, o.rigid_body_index);
                            (nr >= 0).then_some(ImpulseMorphOffset {
                                rigid_body_index: nr,
                                is_local: o.is_local,
                                velocity: o.velocity,
                                torque: o.torque,
                            })
                        })
                        .collect(),
                ),
                FullPmxMorphOffsets::Group(_) | FullPmxMorphOffsets::Flip(_) => {
                    deferred_group.push((mi, mo));
                    continue;
                }
            };

            let key = (
                display_name(&mo.name_jp, &mo.name_en),
                morph_type_to_u8(mo.morph_type),
            );
            if !key.0.is_empty() {
                if let Some(&existing_mi) = morph_key_to_idx.get(&key) {
                    merge_morph_offsets(&mut merged_morphs[existing_mi].offsets, remapped_offsets);
                    addon_morph_map[mi] = existing_mi as i32;
                    continue;
                }
            }
            let new_mi = merged_morphs.len();
            if !key.0.is_empty() {
                morph_key_to_idx.insert(key, new_mi);
            }
            merged_morphs.push(FullPmxMorph {
                name_jp: mo.name_jp.clone(),
                name_en: mo.name_en.clone(),
                panel: mo.panel,
                morph_type: mo.morph_type,
                offsets: remapped_offsets,
            });
            addon_morph_map[mi] = new_mi as i32;
        }

        for (mi, mo) in deferred_group {
            let (is_flip, list) = match &mo.offsets {
                FullPmxMorphOffsets::Group(l) => (false, l),
                FullPmxMorphOffsets::Flip(l) => (true, l),
                _ => continue,
            };
            let remapped: Vec<GroupMorphOffset> = list
                .iter()
                .filter_map(|o| {
                    let nm = remap_vec_idx(&addon_morph_map, o.morph_index);
                    (nm >= 0).then_some(GroupMorphOffset {
                        morph_index: nm,
                        weight: o.weight,
                    })
                })
                .collect();
            if remapped.is_empty() {
                continue;
            }
            let key = (
                display_name(&mo.name_jp, &mo.name_en),
                morph_type_to_u8(mo.morph_type),
            );
            if !key.0.is_empty() && morph_key_to_idx.contains_key(&key) {
                addon_morph_map[mi] = morph_key_to_idx[&key] as i32;
                continue;
            }
            let new_mi = merged_morphs.len();
            if !key.0.is_empty() {
                morph_key_to_idx.insert(key, new_mi);
            }
            merged_morphs.push(FullPmxMorph {
                name_jp: mo.name_jp.clone(),
                name_en: mo.name_en.clone(),
                panel: mo.panel,
                morph_type: mo.morph_type,
                offsets: if is_flip {
                    FullPmxMorphOffsets::Flip(remapped)
                } else {
                    FullPmxMorphOffsets::Group(remapped)
                },
            });
            addon_morph_map[mi] = new_mi as i32;
        }

        // 7. Append non-special addon display frames with newly added bones/morphs
        for df in &a.display_frames {
            if df.special_flag != 0 {
                continue;
            }
            let elements: Vec<DisplayFrameElement> = df
                .elements
                .iter()
                .filter_map(|el| {
                    if el.is_morph {
                        let nm = remap_vec_idx(&addon_morph_map, el.index);
                        (nm >= 0).then_some(DisplayFrameElement {
                            is_morph: true,
                            index: nm,
                        })
                    } else {
                        let nb = map_addon_bone(el.index);
                        (nb >= 0).then_some(DisplayFrameElement {
                            is_morph: false,
                            index: nb,
                        })
                    }
                })
                .collect();
            if !elements.is_empty() {
                match options.display_frame_policy {
                    PmxDisplayFramePolicy::MergeByName => {
                        let jp_key = df.name_jp.trim().to_lowercase();
                        let en_key = df.name_en.trim().to_lowercase();
                        if let Some(existing) = merged_frames.iter_mut().find(|ef| {
                            ef.special_flag == 0
                                && ((!jp_key.is_empty()
                                    && ef.name_jp.trim().to_lowercase() == jp_key)
                                    || (!en_key.is_empty()
                                        && ef.name_en.trim().to_lowercase() == en_key))
                        }) {
                            for el in elements {
                                if !existing.elements.contains(&el) {
                                    existing.elements.push(el);
                                }
                            }
                        } else {
                            merged_frames.push(FullPmxDisplayFrame {
                                name_jp: df.name_jp.clone(),
                                name_en: df.name_en.clone(),
                                special_flag: 0,
                                elements,
                            });
                        }
                    }
                    PmxDisplayFramePolicy::Prefix => {
                        merged_frames.push(FullPmxDisplayFrame {
                            name_jp: format!("{}_{}", addon.label, df.name_jp),
                            name_en: format!("{}_{}", addon.label, df.name_en),
                            special_flag: 0,
                            elements,
                        });
                    }
                }
            }
        }
    }

    // Apply optional custom `material_draw_order` (reordering materials, face slices, and MaterialMorphOffsets)
    if !options.material_draw_order.is_empty() && merged_materials.len() > 1 {
        let count = merged_materials.len();
        let mut placed = vec![false; count];
        let mut order: Vec<usize> = Vec::with_capacity(count);

        for raw_pat in &options.material_draw_order {
            let pat = raw_pat.trim();
            if pat.is_empty() {
                continue;
            }
            if let Some(slot_pat) = pat
                .strip_prefix("slot:")
                .or_else(|| pat.strip_prefix("SLOT:"))
            {
                let target_slot = slot_pat.trim().to_lowercase();
                for mi in 0..count {
                    if !placed[mi] && material_owner_slots[mi].to_lowercase() == target_slot {
                        placed[mi] = true;
                        order.push(mi);
                    }
                }
            } else {
                let target_name = pat.to_lowercase();
                for mi in 0..count {
                    if placed[mi] {
                        continue;
                    }
                    let mat = &merged_materials[mi];
                    if mat.name_jp.trim().to_lowercase() == target_name
                        || mat.name_en.trim().to_lowercase() == target_name
                    {
                        placed[mi] = true;
                        order.push(mi);
                    }
                }
            }
        }
        for mi in 0..count {
            if !placed[mi] {
                order.push(mi);
            }
        }

        let mut old_to_new_mat = vec![-1i32; count];
        let mut reordered_mats = Vec::with_capacity(count);
        let mut reordered_indices = Vec::with_capacity(merged_indices.len());
        for (new_mi, &old_mi) in order.iter().enumerate() {
            old_to_new_mat[old_mi] = new_mi as i32;
            reordered_mats.push(merged_materials[old_mi].clone());
            reordered_indices.extend_from_slice(&material_face_slices[old_mi]);
        }
        merged_materials = reordered_mats;
        merged_indices = reordered_indices;

        for mo in &mut merged_morphs {
            if let FullPmxMorphOffsets::Material(ref mut list) = mo.offsets {
                for o in list.iter_mut() {
                    if o.material_index >= 0 && (o.material_index as usize) < count {
                        o.material_index = old_to_new_mat[o.material_index as usize];
                    }
                }
            }
        }
    }

    // Reject if texture collisions were detected and rewriting was not enabled
    if !texture_collisions.is_empty() {
        let paths: Vec<&str> = texture_collisions.iter().map(|c| c.path.as_str()).collect();
        return Err(ScannerPmxError::Assembly(format!(
            "PATH_COLLISION: same-path different-content texture collision(s): {:?}",
            paths
        )));
    }

    let model_info = match &options.model_info {
        Some(ov) if !ov.preserve_from_base => PmxModelInfo {
            name_jp: ov.name_jp.clone().unwrap_or_else(|| output_name.to_string()),
            name_en: ov.name_en.clone().unwrap_or_else(|| output_name.to_string()),
            comment_jp: ov.comment_jp.clone().unwrap_or_else(|| {
                format!(
                    "Assembled L3 PMX '{}' from base '{}' + {} part(s)",
                    output_name,
                    display_name(&base_body.model_info.name_jp, &base_body.model_info.name_en),
                    addons.len()
                )
            }),
            comment_en: ov
                .comment_en
                .clone()
                .unwrap_or_else(|| format!("Assembled L3 PMX '{output_name}'")),
        },
        Some(ov) => PmxModelInfo {
            name_jp: ov
                .name_jp
                .clone()
                .unwrap_or_else(|| base_body.model_info.name_jp.clone()),
            name_en: ov
                .name_en
                .clone()
                .unwrap_or_else(|| base_body.model_info.name_en.clone()),
            comment_jp: ov
                .comment_jp
                .clone()
                .unwrap_or_else(|| base_body.model_info.comment_jp.clone()),
            comment_en: ov
                .comment_en
                .clone()
                .unwrap_or_else(|| base_body.model_info.comment_en.clone()),
        },
        None => base_body.model_info.clone(),
    };

    let merged_doc = FullPmxDocument {
        header: PmxHeader {
            version,
            encoding: base_body.header.encoding,
            additional_vec4_count: max_vec4,
            vertex_index_size: required_vertex_idx_size(merged_vertices.len()),
            texture_index_size: required_signed_idx_size(merged_textures.len()),
            material_index_size: required_signed_idx_size(merged_materials.len()),
            bone_index_size: required_signed_idx_size(merged_bones.len()),
            morph_index_size: required_signed_idx_size(merged_morphs.len()),
            rigid_body_index_size: required_signed_idx_size(merged_rbs.len()),
        },
        extra_globals: Vec::new(),
        model_info,
        vertices: merged_vertices,
        indices: merged_indices,
        textures: merged_textures,
        materials: merged_materials,
        bones: merged_bones,
        morphs: merged_morphs,
        display_frames: merged_frames,
        rigid_bodies: merged_rbs,
        joints: merged_joints,
        soft_body_count: 0,
        has_soft_body_section: base_body.has_soft_body_section,
        trailing_bytes_len: 0,
    };

    let integrity = verify_full_pmx(&merged_doc);
    let addon_orphans: usize = addons
        .iter()
        .map(|a| verify_full_pmx(&a.doc).orphan_vertex_count)
        .sum();
    let addon_zero_area: usize = addons
        .iter()
        .map(|a| verify_full_pmx(&a.doc).zero_area_face_count)
        .sum();
    let new_orphan_vertices = integrity
        .orphan_vertex_count
        .saturating_sub(base_integrity.orphan_vertex_count + addon_orphans);
    let new_zero_area_faces = integrity
        .zero_area_face_count
        .saturating_sub(base_integrity.zero_area_face_count + addon_zero_area);

    if !integrity.valid {
        return Err(ScannerPmxError::Assembly(format!(
            "Assembled PMX failed integrity validation: {:?}",
            integrity.out_of_bounds_errors
        )));
    }

    let pmx_bytes = write_full_pmx_bytes(&merged_doc)?;
    let reparsed = parse_full_pmx_bytes(&pmx_bytes)?;
    let round_trip_verified = reparsed.quick_stats() == merged_doc.quick_stats();
    if !round_trip_verified {
        return Err(ScannerPmxError::Assembly(
            "Assembled PMX failed round-trip re-parse verification".to_string(),
        ));
    }

    let pmx_blake3 = blake3::hash(&pmx_bytes).to_hex().to_string();
    let stats = merged_doc.quick_stats();
    let referenced_textures = merged_doc.referenced_textures();

    let mut extra_set: BTreeSet<String> = BTreeSet::new();
    for p in &options.extra_asset_paths {
        let norm = normalize_pmx_rel_path(p);
        if !norm.is_empty() {
            extra_set.insert(norm);
        }
    }
    let extra_asset_paths: Vec<String> = extra_set.into_iter().collect();

    let verification = AssemblyVerificationReport {
        ok: integrity.valid && round_trip_verified,
        output_name: output_name.to_string(),
        base_stats: base_body.quick_stats(),
        merged_stats: stats.clone(),
        merged_addon_labels,
        shared_bones_mapped,
        added_bones,
        new_orphan_vertices,
        new_zero_area_faces,
        texture_collisions,
        texture_rewrites,
        integrity,
        round_trip_verified,
        warnings,
        exact_restore_attempted: false,
        exact_restore_verified: false,
        source_blake3: None,
        output_blake3: Some(pmx_blake3.clone()),
        fallback_to_free_compose: false,
        fallback_reason: None,
        preserved_extra_assets: extra_asset_paths.clone(),
    };

    Ok(PmxAssemblyResult {
        pmx_bytes,
        pmx_blake3,
        stats,
        referenced_textures,
        extra_asset_paths,
        verification,
    })
}

fn merge_morph_offsets(target: &mut FullPmxMorphOffsets, incoming: FullPmxMorphOffsets) {
    match (target, incoming) {
        (FullPmxMorphOffsets::Vertex(a), FullPmxMorphOffsets::Vertex(b)) => a.extend(b),
        (FullPmxMorphOffsets::Uv(a), FullPmxMorphOffsets::Uv(b)) => a.extend(b),
        (FullPmxMorphOffsets::Material(a), FullPmxMorphOffsets::Material(b)) => a.extend(b),
        (FullPmxMorphOffsets::Impulse(a), FullPmxMorphOffsets::Impulse(b)) => a.extend(b),
        _ => {}
    }
}

fn build_ci_map(m: &HashMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in m {
        let norm = normalize_pmx_rel_path(k).to_lowercase();
        if !norm.is_empty() {
            out.insert(norm, v.clone());
        }
    }
    out
}

fn remap_vec_idx(map: &[i32], old: i32) -> i32 {
    if old < 0 {
        -1
    } else {
        map.get(old as usize).copied().unwrap_or(-1)
    }
}

fn sanitize_slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.trim().chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "part".to_string()
    } else {
        out
    }
}

fn display_name(jp: &str, en: &str) -> String {
    let j = jp.trim();
    if !j.is_empty() {
        j.to_string()
    } else {
        en.trim().to_string()
    }
}

fn weight_slot_count(wt: PmxWeightType) -> usize {
    match wt {
        PmxWeightType::Bdef1 => 1,
        PmxWeightType::Bdef2 | PmxWeightType::Sdef => 2,
        PmxWeightType::Bdef4 | PmxWeightType::Qdef => 4,
    }
}

fn required_vertex_idx_size(count: usize) -> u8 {
    if count <= u8::MAX as usize {
        1
    } else if count <= u16::MAX as usize {
        2
    } else {
        4
    }
}

fn required_signed_idx_size(count: usize) -> u8 {
    if count <= i8::MAX as usize {
        1
    } else if count <= i16::MAX as usize {
        2
    } else {
        4
    }
}

fn validate_idx_size(kind: &str, sz: u8) -> Result<u8> {
    match sz {
        1 | 2 | 4 => Ok(sz),
        other => Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid PMX {kind} index size {other}"
        ))),
    }
}

fn morph_type_from_u8(v: u8) -> PmxMorphType {
    match v {
        0 => PmxMorphType::Group,
        1 => PmxMorphType::Vertex,
        2 => PmxMorphType::Bone,
        3 => PmxMorphType::Uv,
        4 => PmxMorphType::UvExt1,
        5 => PmxMorphType::UvExt2,
        6 => PmxMorphType::UvExt3,
        7 => PmxMorphType::UvExt4,
        8 => PmxMorphType::Material,
        9 => PmxMorphType::Flip,
        10 => PmxMorphType::Impulse,
        other => PmxMorphType::Unknown(other),
    }
}

fn morph_type_to_u8(t: PmxMorphType) -> u8 {
    match t {
        PmxMorphType::Group => 0,
        PmxMorphType::Vertex => 1,
        PmxMorphType::Bone => 2,
        PmxMorphType::Uv => 3,
        PmxMorphType::UvExt1 => 4,
        PmxMorphType::UvExt2 => 5,
        PmxMorphType::UvExt3 => 6,
        PmxMorphType::UvExt4 => 7,
        PmxMorphType::Material => 8,
        PmxMorphType::Flip => 9,
        PmxMorphType::Impulse => 10,
        PmxMorphType::Unknown(v) => v,
    }
}

fn rb_shape_from_u8(v: u8) -> PmxRigidBodyShape {
    match v {
        0 => PmxRigidBodyShape::Sphere,
        1 => PmxRigidBodyShape::Box,
        2 => PmxRigidBodyShape::Capsule,
        other => PmxRigidBodyShape::Unknown(other),
    }
}

fn rb_shape_to_u8(s: PmxRigidBodyShape) -> u8 {
    match s {
        PmxRigidBodyShape::Sphere => 0,
        PmxRigidBodyShape::Box => 1,
        PmxRigidBodyShape::Capsule => 2,
        PmxRigidBodyShape::Unknown(v) => v,
    }
}

fn physics_mode_from_u8(v: u8) -> PmxPhysicsMode {
    match v {
        0 => PmxPhysicsMode::FollowBone,
        1 => PmxPhysicsMode::Dynamic,
        2 => PmxPhysicsMode::PhysicsPlusBone,
        other => PmxPhysicsMode::Unknown(other),
    }
}

fn physics_mode_to_u8(m: PmxPhysicsMode) -> u8 {
    match m {
        PmxPhysicsMode::FollowBone => 0,
        PmxPhysicsMode::Dynamic => 1,
        PmxPhysicsMode::PhysicsPlusBone => 2,
        PmxPhysicsMode::Unknown(v) => v,
    }
}

struct FullReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> FullReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let rem = self.remaining();
        if len > rem {
            return Err(ScannerPmxError::UnexpectedEof {
                offset: self.offset,
                needed: len,
                remaining: rem,
            });
        }
        let s = &self.data[self.offset..self.offset + len];
        self.offset += len;
        Ok(s)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_vec2(&mut self) -> Result<[f32; 2]> {
        Ok([self.read_f32()?, self.read_f32()?])
    }

    fn read_vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    fn read_vec4(&mut self) -> Result<[f32; 4]> {
        Ok([
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
            self.read_f32()?,
        ])
    }

    fn read_count(&mut self, label: &str) -> Result<usize> {
        let v = self.read_i32()?;
        if v < 0 {
            return Err(ScannerPmxError::InvalidPmx(format!(
                "Negative PMX count for {label}: {v}"
            )));
        }
        Ok(v as usize)
    }

    fn read_signed_idx(&mut self, sz: u8) -> Result<i32> {
        match sz {
            1 => Ok((self.read_u8()? as i8) as i32),
            2 => Ok(self.read_i16()? as i32),
            4 => self.read_i32(),
            other => Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid signed index size {other}"
            ))),
        }
    }

    fn read_vertex_idx(&mut self, sz: u8) -> Result<u32> {
        match sz {
            1 => Ok(self.read_u8()? as u32),
            2 => Ok(self.read_u16()? as u32),
            4 => {
                let v = self.read_i32()?;
                if v < 0 {
                    return Err(ScannerPmxError::InvalidPmx(format!(
                        "Negative 4-byte vertex index {v}"
                    )));
                }
                Ok(v as u32)
            }
            other => Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid vertex index size {other}"
            ))),
        }
    }

    fn read_text(&mut self, enc: PmxEncoding) -> Result<String> {
        let len = self.read_count("text")?;
        let raw = self.read_bytes(len)?;
        match enc {
            PmxEncoding::Utf8 => Ok(String::from_utf8_lossy(raw).into_owned()),
            PmxEncoding::Utf16Le => {
                let mut u = Vec::with_capacity(raw.len() / 2);
                for c in raw.chunks_exact(2) {
                    u.push(u16::from_le_bytes([c[0], c[1]]));
                }
                Ok(String::from_utf16_lossy(&u))
            }
        }
    }
}

struct FullWriter {
    buf: Vec<u8>,
}

impl FullWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    fn write_bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_vec2(&mut self, v: [f32; 2]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
    }

    fn write_vec3(&mut self, v: [f32; 3]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
        self.write_f32(v[2]);
    }

    fn write_vec4(&mut self, v: [f32; 4]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
        self.write_f32(v[2]);
        self.write_f32(v[3]);
    }

    fn write_signed_idx(&mut self, sz: u8, val: i32) -> Result<()> {
        match sz {
            1 => {
                if val < i8::MIN as i32 || val > i8::MAX as i32 {
                    return Err(ScannerPmxError::Assembly(format!(
                        "Signed index {val} out of i8 range"
                    )));
                }
                self.write_u8((val as i8) as u8);
            }
            2 => {
                if val < i16::MIN as i32 || val > i16::MAX as i32 {
                    return Err(ScannerPmxError::Assembly(format!(
                        "Signed index {val} out of i16 range"
                    )));
                }
                self.write_i16(val as i16);
            }
            4 => self.write_i32(val),
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Invalid signed index size {other}"
                )))
            }
        }
        Ok(())
    }

    fn write_vertex_idx(&mut self, sz: u8, val: u32) -> Result<()> {
        match sz {
            1 => {
                if val > u8::MAX as u32 {
                    return Err(ScannerPmxError::Assembly(format!(
                        "Vertex index {val} out of u8 range"
                    )));
                }
                self.write_u8(val as u8);
            }
            2 => {
                if val > u16::MAX as u32 {
                    return Err(ScannerPmxError::Assembly(format!(
                        "Vertex index {val} out of u16 range"
                    )));
                }
                self.write_u16(val as u16);
            }
            4 => self.write_i32(val as i32),
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Invalid vertex index size {other}"
                )))
            }
        }
        Ok(())
    }

    fn write_text(&mut self, enc: PmxEncoding, s: &str) {
        match enc {
            PmxEncoding::Utf8 => {
                let bytes = s.as_bytes();
                self.write_i32(bytes.len() as i32);
                self.write_bytes(bytes);
            }
            PmxEncoding::Utf16Le => {
                let units: Vec<u16> = s.encode_utf16().collect();
                self.write_i32((units.len() * 2) as i32);
                for u in units {
                    self.write_u16(u);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pmx::test_helpers::build_sample_pmx;

    #[test]
    fn lossless_round_trip_and_unsupported_format_refusal() {
        let bytes = build_sample_pmx(
            false,
            "RoundTripTest",
            &[r"tex\Body.png"],
            &["センター", "上半身"],
            (0, 1, 0.6),
            1.2,
            0.85,
            true,
        );
        let doc = parse_full_pmx_bytes(&bytes).unwrap();
        let rewritten = write_full_pmx_bytes(&doc).unwrap();
        assert_eq!(rewritten, bytes, "Synthetic PMX must round-trip byte-for-byte!");

        // Append trailing unknown bytes -> write_full_pmx_bytes must return UnsupportedFormat!
        let mut with_trailing = bytes.clone();
        with_trailing.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        let doc_trailing = parse_full_pmx_bytes(&with_trailing).unwrap();
        assert_eq!(doc_trailing.trailing_bytes_len, 4);
        let err = write_full_pmx_bytes(&doc_trailing).unwrap_err();
        assert!(matches!(err, ScannerPmxError::UnsupportedFormat(_)));

        // Synthetic PMX 2.1 with soft_body_count = 1 -> must return UnsupportedFormat!
        let mut sb_doc = doc.clone();
        sb_doc.header.version = 2.1;
        sb_doc.soft_body_count = 1;
        let err_sb = write_full_pmx_bytes(&sb_doc).unwrap_err();
        assert!(matches!(err_sb, ScannerPmxError::UnsupportedFormat(_)));
    }

    #[test]
    fn texture_collision_blocked_by_default_and_rewritten_when_allowed() {
        let a_bytes = build_sample_pmx(
            false,
            "Base",
            &[r"tex\shared.png"],
            &["センター", "上半身"],
            (0, 1, 0.5),
            1.0,
            0.9,
            false,
        );
        let b_bytes = build_sample_pmx(
            false,
            "Addon",
            &["tex/shared.png"],
            &["センター", "上半身", "髪1"],
            (0, 1, 0.5),
            1.0,
            0.9,
            true,
        );

        let base = parse_full_pmx_bytes(&a_bytes).unwrap();
        let addon_doc = parse_full_pmx_bytes(&b_bytes).unwrap();

        let mut base_hashes = HashMap::new();
        base_hashes.insert("tex/shared.png".to_string(), "hash_base_111".to_string());
        let mut addon_hashes = HashMap::new();
        addon_hashes.insert("tex/shared.png".to_string(), "hash_addon_222".to_string());

        let addon = PmxAssemblyInput {
            label: "HairAddon".to_string(),
            doc: addon_doc,
            texture_hashes: addon_hashes,
            strip_base_materials: Vec::new(),
            slot_key: Some("hair".to_string()),
            part_pmx_blake3: None,
            exact_restore_manifest: None,
        };

        // Default strict mode rejects PATH_COLLISION
        let err = assemble_pmx_parts_with_options(
            &base,
            &base_hashes,
            &[addon.clone()],
            "MergedStrict",
            &PmxAssemblyOptions {
                allow_texture_rewrite: false,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("PATH_COLLISION"));

        // Explicit rewrite mode succeeds & logs rewrite audit entry
        let ok = assemble_pmx_parts_with_options(
            &base,
            &base_hashes,
            &[addon],
            "MergedRewritten",
            &PmxAssemblyOptions {
                allow_texture_rewrite: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(ok.verification.ok);
        assert_eq!(ok.verification.shared_bones_mapped, 2);
        assert_eq!(ok.verification.added_bones, 1);
        assert_eq!(ok.verification.texture_rewrites.len(), 1);
        assert_eq!(
            ok.verification.texture_rewrites[0].rewritten_path,
            "parts/HairAddon/tex/shared.png"
        );
        assert_eq!(ok.stats.vertex_count, 6);
        assert_eq!(ok.stats.bone_count, 3);
    }

    #[test]
    fn real_workspace_lossless_roundtrip_l2_extract_and_l3_assemble() {
        let body_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\01_Body\Anchorage_Body_v1.pmx");
        let sleep_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\04_Sleep\AC_Sleep_v1.pmx");
        if !body_path.is_file() || !sleep_path.is_file() {
            return;
        }

        // 1. Byte-for-byte lossless round-trip on real Anchorage_Body_v1.pmx!
        let orig_body_bytes = fs::read(body_path).unwrap();
        let body_doc = parse_full_pmx_bytes(&orig_body_bytes).unwrap();
        let rewritten_body = write_full_pmx_bytes(&body_doc).unwrap();
        assert_eq!(
            blake3::hash(&rewritten_body),
            blake3::hash(&orig_body_bytes),
            "Anchorage_Body_v1.pmx must round-trip BYTE-FOR-BYTE identically!"
        );

        // 2. Byte-for-byte lossless round-trip on >65k-vert 4-byte-index AC_Sleep_v1.pmx!
        let orig_sleep_bytes = fs::read(sleep_path).unwrap();
        let sleep_doc = parse_full_pmx_bytes(&orig_sleep_bytes).unwrap();
        let rewritten_sleep = write_full_pmx_bytes(&sleep_doc).unwrap();
        assert_eq!(
            blake3::hash(&rewritten_sleep),
            blake3::hash(&orig_sleep_bytes),
            "AC_Sleep_v1.pmx (>290k verts) must round-trip BYTE-FOR-BYTE identically!"
        );

        // 3. L2 Extract last 2 materials from AC_Sleep_v1.pmx (e.g. clothing/accessory subset) + re-parse!
        let last_idx = sleep_doc.materials.len() - 1;
        let extracted = extract_pmx_part(
            &sleep_doc,
            &[last_idx.saturating_sub(1), last_idx],
            "Sleep_Part_Extract",
        )
        .unwrap();
        assert!(extracted.report.round_trip_verified);
        assert!(extracted.report.integrity.valid);
        assert_eq!(extracted.report.integrity.orphan_vertex_count, 0);
        assert!(extracted.stats.vertex_count > 0 && extracted.stats.face_count > 0);
        let extracted_doc = parse_full_pmx_bytes(&extracted.pmx_bytes).unwrap();

        // 4. L3 Assemble real Anchorage_Body_v1 + extracted part -> validate + re-parse!
        let assembled = assemble_pmx_parts(
            &body_doc,
            &[PmxAssemblyInput {
                label: "SleepPart".to_string(),
                doc: extracted_doc,
                texture_hashes: HashMap::new(),
                strip_base_materials: Vec::new(),
                slot_key: Some("outfit".to_string()),
                part_pmx_blake3: None,
                exact_restore_manifest: None,
            }],
            "Anchorage_Assembled_Test",
        )
        .unwrap();
        assert!(assembled.verification.ok);
        assert!(assembled.verification.round_trip_verified);
        assert!(assembled.verification.integrity.valid);
        assert_eq!(assembled.verification.new_orphan_vertices, 0);
        assert_eq!(assembled.verification.new_zero_area_faces, 0);
        assert_eq!(
            assembled.stats.vertex_count,
            body_doc.vertices.len() + extracted.stats.vertex_count
        );
        assert!(assembled.verification.shared_bones_mapped > 0);
    }

    fn build_complex_synthetic_doc() -> FullPmxDocument {
        // Contains: duplicate texture aliases, unreferenced texture, custom index widths,
        // orphan vertex, 0-weight bone index, cross-part joint, unassigned bone/RB,
        // split vertex morph, material morph, nested group morph, non-special display frames.
        let make_vert = |pos: [f32; 3], wt: PmxWeight| FullPmxVertex {
            position: pos,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            additional_vec4s: vec![[1.0, 2.0, 3.0, 4.0]],
            weight: wt,
            edge_scale: 1.0,
        };
        let bdef1 = |b: i32| PmxWeight {
            weight_type: PmxWeightType::Bdef1,
            bones: [b, -1, -1, -1],
            weights: [1.0, 0.0, 0.0, 0.0],
            sdef_c: None,
            sdef_r0: None,
            sdef_r1: None,
        };
        let bdef2_zero_second = |b0: i32, b1: i32| PmxWeight {
            weight_type: PmxWeightType::Bdef2,
            bones: [b0, b1, -1, -1],
            weights: [1.0, 0.0, 0.0, 0.0],
            sdef_c: None,
            sdef_r0: None,
            sdef_r1: None,
        };
        let make_bone = |name: &str, parent: i32| FullPmxBone {
            name_jp: name.to_string(),
            name_en: name.to_string(),
            position: [0.0, 0.0, 0.0],
            parent_index: parent,
            layer: 0,
            flags: 0x001E,
            tail_bone_index: None,
            tail_offset: Some([0.0, 1.0, 0.0]),
            inherit_parent_index: None,
            inherit_weight: None,
            fixed_axis: None,
            local_x: None,
            local_z: None,
            external_parent_key: None,
            ik: None,
        };
        let make_mat = |name: &str, tex_idx: i32, face_idx_count: i32| PmxMaterial {
            name_jp: name.to_string(),
            name_en: name.to_string(),
            diffuse: [1.0, 1.0, 1.0, 1.0],
            specular: [0.1, 0.1, 0.1],
            specular_strength: 5.0,
            ambient: [0.5, 0.5, 0.5],
            draw_flags: 0x0F,
            edge_color: [0.0, 0.0, 0.0, 1.0],
            edge_scale: 1.0,
            texture_index: tex_idx,
            sphere_texture_index: -1,
            sphere_mode: 0,
            toon_is_internal: true,
            toon_index: 0,
            memo: format!("memo_{name}"),
            face_index_count: face_idx_count,
            face_count: face_idx_count / 3,
        };
        let make_rb = |name: &str, bone_idx: i32| PmxRigidBody {
            name_jp: name.to_string(),
            name_en: name.to_string(),
            bone_index: bone_idx,
            group: 1,
            collision_mask: 0xFFFF,
            shape: PmxRigidBodyShape::Sphere,
            size: [0.2, 0.2, 0.2],
            position: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            mass: 1.0,
            linear_damping: 0.5,
            angular_damping: 0.5,
            restitution: 0.0,
            friction: 0.5,
            physics_mode: PmxPhysicsMode::Dynamic,
        };

        FullPmxDocument {
            header: PmxHeader {
                version: 2.0,
                encoding: PmxEncoding::Utf8,
                additional_vec4_count: 1,
                vertex_index_size: 2, // intentionally wider than needed to verify preservation!
                texture_index_size: 2,
                material_index_size: 2,
                bone_index_size: 2,
                morph_index_size: 2,
                rigid_body_index_size: 2,
            },
            extra_globals: Vec::new(),
            model_info: PmxModelInfo {
                name_jp: "原版モデル".to_string(),
                name_en: "OriginalModel".to_string(),
                comment_jp: "完全復元テスト".to_string(),
                comment_en: "Exact restore test".to_string(),
            },
            vertices: vec![
                // Part A (mat 0): verts 0, 1, 2 (v0 has 0-weight bone 3!)
                make_vert([0.0, 0.0, 0.0], bdef2_zero_second(1, 3)),
                make_vert([1.0, 0.0, 0.0], bdef1(1)),
                make_vert([0.0, 1.0, 0.0], bdef1(1)),
                // Orphan vertex 3 (unused by any face!)
                make_vert([9.0, 9.0, 9.0], bdef1(0)),
                // Part B (mat 1): verts 4, 5, 6
                make_vert([2.0, 0.0, 0.0], bdef1(2)),
                make_vert([3.0, 0.0, 0.0], bdef1(2)),
                make_vert([2.0, 1.0, 0.0], bdef1(2)),
            ],
            indices: vec![0, 1, 2, 4, 5, 6],
            textures: vec![
                r"tex\alias.png".to_string(),     // 0
                r"tex\alias.png".to_string(),     // 1 duplicate alias used by mat 1!
                r"tex\hair_flow.png".to_string(), // 2 unreferenced texture!
            ],
            materials: vec![
                make_mat("BodyMat", 0, 3),
                make_mat("HairMat", 1, 3),
            ],
            bones: vec![
                make_bone("Root", -1),         // 0
                make_bone("BodyBone", 0),      // 1
                make_bone("HairBone", 0),      // 2
                make_bone("UnusedHelper", 0),  // 3 (unassigned except 0-weight ref!)
            ],
            morphs: vec![
                // 0: vertex morph spanning BOTH Part A (v0) and Part B (v5)
                FullPmxMorph {
                    name_jp: "SplitMorph".to_string(),
                    name_en: "SplitMorph".to_string(),
                    panel: 1,
                    morph_type: PmxMorphType::Vertex,
                    offsets: FullPmxMorphOffsets::Vertex(vec![
                        VertexMorphOffset {
                            vertex_index: 5,
                            translation: [0.0, 0.1, 0.0],
                        },
                        VertexMorphOffset {
                            vertex_index: 0,
                            translation: [0.0, 0.2, 0.0],
                        },
                    ]),
                },
                // 1: material morph targeting mat 0 and mat 1
                FullPmxMorph {
                    name_jp: "MatFade".to_string(),
                    name_en: "MatFade".to_string(),
                    panel: 4,
                    morph_type: PmxMorphType::Material,
                    offsets: FullPmxMorphOffsets::Material(vec![
                        MaterialMorphOffset {
                            material_index: 0,
                            calc_mode: 0,
                            diffuse: [1.0, 1.0, 1.0, 0.5],
                            specular: [0.0; 3],
                            specular_strength: 0.0,
                            ambient: [0.0; 3],
                            edge_color: [0.0; 4],
                            edge_size: 0.0,
                            texture_tint: [1.0; 4],
                            env_tint: [1.0; 4],
                            toon_tint: [1.0; 4],
                        },
                        MaterialMorphOffset {
                            material_index: 1,
                            calc_mode: 1,
                            diffuse: [0.0, 0.0, 0.0, 0.2],
                            specular: [0.0; 3],
                            specular_strength: 0.0,
                            ambient: [0.0; 3],
                            edge_color: [0.0; 4],
                            edge_size: 0.0,
                            texture_tint: [1.0; 4],
                            env_tint: [1.0; 4],
                            toon_tint: [1.0; 4],
                        },
                    ]),
                },
                // 2: group morph referencing 0 and 1
                FullPmxMorph {
                    name_jp: "Combo".to_string(),
                    name_en: "Combo".to_string(),
                    panel: 4,
                    morph_type: PmxMorphType::Group,
                    offsets: FullPmxMorphOffsets::Group(vec![
                        GroupMorphOffset {
                            morph_index: 0,
                            weight: 0.5,
                        },
                        GroupMorphOffset {
                            morph_index: 1,
                            weight: 0.8,
                        },
                    ]),
                },
            ],
            display_frames: vec![
                FullPmxDisplayFrame {
                    name_jp: "Root".to_string(),
                    name_en: "Root".to_string(),
                    special_flag: 1,
                    elements: vec![DisplayFrameElement {
                        is_morph: false,
                        index: 0,
                    }],
                },
                FullPmxDisplayFrame {
                    name_jp: "Custom".to_string(),
                    name_en: "Custom".to_string(),
                    special_flag: 0,
                    elements: vec![
                        DisplayFrameElement {
                            is_morph: false,
                            index: 1,
                        },
                        DisplayFrameElement {
                            is_morph: false,
                            index: 2,
                        },
                    ],
                },
            ],
            rigid_bodies: vec![
                make_rb("RB_Body", 1),
                make_rb("RB_Hair", 2),
                make_rb("RB_Unused", 3),
            ],
            joints: vec![
                // Cross-part joint connecting RB_Body (Part A) and RB_Hair (Part B)!
                PmxJoint {
                    name_jp: "CrossJoint".to_string(),
                    name_en: "CrossJoint".to_string(),
                    joint_type: 0,
                    rigid_body_a: 0,
                    rigid_body_b: 1,
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    limit_move_min: [0.0; 3],
                    limit_move_max: [0.0; 3],
                    limit_rot_min: [0.0; 3],
                    limit_rot_max: [0.0; 3],
                    spring_move: [0.0; 3],
                    spring_rot: [0.0; 3],
                },
            ],
            soft_body_count: 0,
            has_soft_body_section: false,
            trailing_bytes_len: 0,
        }
    }

    #[test]
    fn exact_restore_round_trip_matches_source_blake3_byte_for_byte() {
        let src_doc = build_complex_synthetic_doc();
        let src_bytes = write_full_pmx_bytes(&src_doc).unwrap();
        let src_blake3 = blake3::hash(&src_bytes).to_hex().to_string();

        let ctx = PmxExactRestoreSourceContext {
            source_commit_id: "commit_src_1".to_string(),
            source_file_id: "file_src_1".to_string(),
            source_rel_path: "model.pmx".to_string(),
            source_pmx_blake3: src_blake3.clone(),
            unreferenced_files: vec![PmxSidecarFileRef {
                rel_path: "tex/hair_flow.png".to_string(),
                blake3_hash: "hash_hair_flow".to_string(),
                raw_size: 42,
            }],
        };

        let (part_a, manifest_a) =
            extract_pmx_part_from_bytes_with_manifest(&src_bytes, &[0], "Body", &ctx).unwrap();
        let (part_b, manifest_b) =
            extract_pmx_part_from_bytes_with_manifest(&src_bytes, &[1], "Hair", &ctx).unwrap();

        // Direct exact restore helper
        let restored = assemble_pmx_parts_exact_restore(
            &[
                PmxExactRestorePartInput {
                    label: "body".to_string(),
                    part_pmx_bytes: part_a.pmx_bytes.clone(),
                    manifest: manifest_a.clone(),
                },
                PmxExactRestorePartInput {
                    label: "hair".to_string(),
                    part_pmx_bytes: part_b.pmx_bytes.clone(),
                    manifest: manifest_b.clone(),
                },
            ],
            "IgnoredOutputName",
        )
        .unwrap();

        assert_eq!(restored.pmx_bytes, src_bytes, "Restored PMX must be byte-for-byte identical!");
        assert_eq!(restored.pmx_blake3, src_blake3);
        assert!(restored.verification.exact_restore_attempted);
        assert!(restored.verification.exact_restore_verified);
        assert!(!restored.verification.fallback_to_free_compose);
        assert_eq!(restored.verification.source_blake3.as_deref(), Some(src_blake3.as_str()));
        assert_eq!(restored.verification.output_blake3.as_deref(), Some(src_blake3.as_str()));
        assert_eq!(restored.extra_asset_paths, vec!["tex/hair_flow.png".to_string()]);

        // Via assemble_pmx_parts_with_options_and_manifests in ExactRestore mode
        let doc_a = parse_full_pmx_bytes(&part_a.pmx_bytes).unwrap();
        let doc_b = parse_full_pmx_bytes(&part_b.pmx_bytes).unwrap();
        let via_opts = assemble_pmx_parts_with_options_and_manifests(
            &doc_a,
            &HashMap::new(),
            Some(&manifest_a),
            Some(&part_a.pmx_blake3),
            &[PmxAssemblyInput {
                label: "hair".to_string(),
                doc: doc_b.clone(),
                texture_hashes: HashMap::new(),
                strip_base_materials: Vec::new(),
                slot_key: Some("hair".to_string()),
                part_pmx_blake3: Some(part_b.pmx_blake3.clone()),
                exact_restore_manifest: Some(manifest_b.clone()),
            }],
            "IgnoredOutputName",
            &PmxAssemblyOptions {
                mode: PmxAssemblyMode::ExactRestore,
                strict_exact_restore: true,
                base_slot_key: Some("body".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(via_opts.pmx_blake3, src_blake3);
        assert!(via_opts.verification.exact_restore_verified);
    }

    #[test]
    fn exact_restore_diverged_slot_falls_back_or_errors_when_strict() {
        let src_doc = build_complex_synthetic_doc();
        let src_bytes = write_full_pmx_bytes(&src_doc).unwrap();
        let ctx = PmxExactRestoreSourceContext {
            source_commit_id: "c1".to_string(),
            source_file_id: "f1".to_string(),
            source_rel_path: "model.pmx".to_string(),
            source_pmx_blake3: String::new(),
            unreferenced_files: Vec::new(),
        };

        let (part_a, manifest_a) =
            extract_pmx_part_from_bytes_with_manifest(&src_bytes, &[0], "Body", &ctx).unwrap();
        let (part_b, manifest_b) =
            extract_pmx_part_from_bytes_with_manifest(&src_bytes, &[1], "Hair", &ctx).unwrap();

        let doc_a = parse_full_pmx_bytes(&part_a.pmx_bytes).unwrap();
        let mut modified_doc_b = parse_full_pmx_bytes(&part_b.pmx_bytes).unwrap();
        modified_doc_b.materials[0].edge_scale = 2.5; // diverges from manifest hash!

        let addon_diverged = PmxAssemblyInput {
            label: "hair".to_string(),
            doc: modified_doc_b,
            texture_hashes: HashMap::new(),
            strip_base_materials: Vec::new(),
            slot_key: Some("hair".to_string()),
            part_pmx_blake3: None, // forces hash check against serialized doc
            exact_restore_manifest: Some(manifest_b),
        };

        // Strict mode returns explicit EXACT_RESTORE_MISMATCH error
        let err = assemble_pmx_parts_with_options_and_manifests(
            &doc_a,
            &HashMap::new(),
            Some(&manifest_a),
            Some(&part_a.pmx_blake3),
            &[addon_diverged.clone()],
            "StrictFail",
            &PmxAssemblyOptions {
                mode: PmxAssemblyMode::ExactRestore,
                strict_exact_restore: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("EXACT_RESTORE_MISMATCH"));

        // Non-strict mode falls back cleanly to FreeCompose with warning
        let fallback = assemble_pmx_parts_with_options_and_manifests(
            &doc_a,
            &HashMap::new(),
            Some(&manifest_a),
            Some(&part_a.pmx_blake3),
            &[addon_diverged],
            "FallbackOk",
            &PmxAssemblyOptions {
                mode: PmxAssemblyMode::ExactRestore,
                strict_exact_restore: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(fallback.verification.ok);
        assert!(fallback.verification.exact_restore_attempted);
        assert!(!fallback.verification.exact_restore_verified);
        assert!(fallback.verification.fallback_to_free_compose);
        assert!(fallback.verification.fallback_reason.is_some());
        assert!(fallback
            .verification
            .warnings
            .iter()
            .any(|w| w.starts_with("EXACT_RESTORE_FALLBACK:")));
    }

    #[test]
    fn free_compose_honors_draw_order_model_info_aliases_frames_and_extras() {
        let mut base = build_complex_synthetic_doc();
        // Keep only BodyMat + duplicate alias texture table
        base.indices = vec![0, 1, 2];
        base.materials.truncate(1);
        base.textures = vec![
            r"tex\alias.png".to_string(),
            r"tex\alias.png".to_string(),
        ];
        base.rigid_bodies.truncate(1);
        base.joints.clear();
        base.morphs.retain(|m| m.morph_type == PmxMorphType::Material);
        if let FullPmxMorphOffsets::Material(ref mut list) = base.morphs[0].offsets {
            list.retain(|o| o.material_index == 0);
        }

        let mut addon_doc = build_complex_synthetic_doc();
        addon_doc.indices = vec![4, 5, 6];
        addon_doc.materials = vec![addon_doc.materials[1].clone()];
        addon_doc.materials[0].texture_index = 1;
        addon_doc.textures = vec![
            r"tex\hair_a.png".to_string(),
            r"tex\hair_a.png".to_string(),
        ];
        addon_doc.rigid_bodies.clear();
        addon_doc.joints.clear();
        addon_doc.morphs.retain(|m| m.morph_type == PmxMorphType::Material);
        if let FullPmxMorphOffsets::Material(ref mut list) = addon_doc.morphs[0].offsets {
            list.retain(|o| o.material_index == 1);
            list[0].material_index = 0;
        }

        let result = assemble_pmx_parts_with_options(
            &base,
            &HashMap::new(),
            &[PmxAssemblyInput {
                label: "hair_addon".to_string(),
                doc: addon_doc,
                texture_hashes: HashMap::new(),
                strip_base_materials: Vec::new(),
                slot_key: Some("hair".to_string()),
                part_pmx_blake3: None,
                exact_restore_manifest: None,
            }],
            "SyntheticNameShouldNotOverwrite",
            &PmxAssemblyOptions {
                mode: PmxAssemblyMode::FreeCompose,
                base_slot_key: Some("body".to_string()),
                material_draw_order: vec!["slot:hair".to_string(), "BodyMat".to_string()],
                model_info: Some(PmxModelInfoOverride {
                    preserve_from_base: true,
                    comment_en: Some("Overridden EN comment".to_string()),
                    ..Default::default()
                }),
                texture_policy: Some(PmxTexturePolicy::PreserveAliases),
                display_frame_policy: PmxDisplayFramePolicy::MergeByName,
                extra_asset_paths: vec![r"tex\hair_flow.png".to_string()],
                ..Default::default()
            },
        )
        .unwrap();

        let parsed = parse_full_pmx_bytes(&result.pmx_bytes).unwrap();
        // 1. Custom draw order placed HairMat BEFORE BodyMat and remapped material morph indices!
        assert_eq!(parsed.materials[0].name_jp, "HairMat");
        assert_eq!(parsed.materials[1].name_jp, "BodyMat");
        match &parsed.morphs[0].offsets {
            FullPmxMorphOffsets::Material(list) => {
                assert_eq!(list.len(), 2);
                assert_eq!(list[0].material_index, 1, "BodyMat moved to index 1");
                assert_eq!(list[1].material_index, 0, "HairMat moved to index 0");
            }
            _ => panic!("expected material morph"),
        }
        // 2. model_info preserved from base with only comment_en overridden
        assert_eq!(parsed.model_info.name_jp, "原版モデル");
        assert_eq!(parsed.model_info.name_en, "OriginalModel");
        assert_eq!(parsed.model_info.comment_jp, "完全復元テスト");
        assert_eq!(parsed.model_info.comment_en, "Overridden EN comment");
        // 3. PreserveAliases kept ALL 4 texture table entries (2 base + 2 addon)!
        assert_eq!(parsed.textures.len(), 4);
        // 4. Display frames merged by name instead of prefixed!
        let custom_frames: Vec<_> = parsed
            .display_frames
            .iter()
            .filter(|f| f.special_flag == 0)
            .collect();
        assert_eq!(custom_frames.len(), 1);
        assert_eq!(custom_frames[0].name_jp, "Custom");
        // 5. Extra unreferenced asset path preserved!
        assert_eq!(result.extra_asset_paths, vec!["tex/hair_flow.png".to_string()]);
        assert_eq!(
            result.verification.preserved_extra_assets,
            vec!["tex/hair_flow.png".to_string()]
        );
    }

    #[test]
    fn real_workspace_split_exact_restore_round_trip() {
        let body_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\01_Body\Anchorage_Body_v1.pmx");
        if !body_path.is_file() {
            return;
        }
        let orig_bytes = fs::read(body_path).unwrap();
        let orig_blake3 = blake3::hash(&orig_bytes).to_hex().to_string();
        let doc = parse_full_pmx_bytes(&orig_bytes).unwrap();
        if doc.materials.len() < 2 {
            return;
        }
        let mid = doc.materials.len() / 2;
        let mats_a: Vec<usize> = (0..mid).collect();
        let mats_b: Vec<usize> = (mid..doc.materials.len()).collect();
        let ctx = PmxExactRestoreSourceContext {
            source_commit_id: "real_commit".to_string(),
            source_file_id: "real_file".to_string(),
            source_rel_path: "Anchorage_Body_v1.pmx".to_string(),
            source_pmx_blake3: orig_blake3.clone(),
            unreferenced_files: Vec::new(),
        };

        let (part_a, manifest_a) =
            extract_pmx_part_from_bytes_with_manifest(&orig_bytes, &mats_a, "PartA", &ctx).unwrap();
        let (part_b, manifest_b) =
            extract_pmx_part_from_bytes_with_manifest(&orig_bytes, &mats_b, "PartB", &ctx).unwrap();

        let restored = assemble_pmx_parts_exact_restore(
            &[
                PmxExactRestorePartInput {
                    label: "part_a".to_string(),
                    part_pmx_bytes: part_a.pmx_bytes,
                    manifest: manifest_a,
                },
                PmxExactRestorePartInput {
                    label: "part_b".to_string(),
                    part_pmx_bytes: part_b.pmx_bytes,
                    manifest: manifest_b,
                },
            ],
            "Anchorage_Body_Restored",
        )
        .unwrap();

        assert_eq!(restored.pmx_blake3, orig_blake3);
        assert!(restored.verification.exact_restore_verified);
        assert_eq!(restored.pmx_bytes.len(), orig_bytes.len());
    }
}
