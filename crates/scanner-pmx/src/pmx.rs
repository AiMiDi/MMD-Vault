use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ScannerPmxError};

const PMX_MAGIC: &[u8; 4] = b"PMX ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PmxEncoding {
    Utf16Le,
    Utf8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxHeader {
    pub version: f32,
    pub encoding: PmxEncoding,
    pub additional_vec4_count: u8,
    pub vertex_index_size: u8,
    pub texture_index_size: u8,
    pub material_index_size: u8,
    pub bone_index_size: u8,
    pub morph_index_size: u8,
    pub rigid_body_index_size: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxModelInfo {
    pub name_jp: String,
    pub name_en: String,
    pub comment_jp: String,
    pub comment_en: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PmxWeightType {
    Bdef1,
    Bdef2,
    Bdef4,
    Sdef,
    Qdef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxWeight {
    pub weight_type: PmxWeightType,
    pub bones: [i32; 4],
    pub weights: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdef_c: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdef_r0: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdef_r1: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub weight: PmxWeight,
    pub edge_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxMaterial {
    pub name_jp: String,
    pub name_en: String,
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub specular_strength: f32,
    pub ambient: [f32; 3],
    pub draw_flags: u8,
    pub edge_color: [f32; 4],
    pub edge_scale: f32,
    pub texture_index: i32,
    pub sphere_texture_index: i32,
    pub sphere_mode: u8,
    pub toon_is_internal: bool,
    pub toon_index: i32,
    pub memo: String,
    pub face_index_count: i32,
    pub face_count: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxBone {
    pub name_jp: String,
    pub name_en: String,
    pub position: [f32; 3],
    pub parent_index: i32,
    pub layer: i32,
    pub flags: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PmxMorphType {
    Group,
    Vertex,
    Bone,
    Uv,
    UvExt1,
    UvExt2,
    UvExt3,
    UvExt4,
    Material,
    Flip,
    Impulse,
    Unknown(u8),
}

impl PmxMorphType {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Group,
            1 => Self::Vertex,
            2 => Self::Bone,
            3 => Self::Uv,
            4 => Self::UvExt1,
            5 => Self::UvExt2,
            6 => Self::UvExt3,
            7 => Self::UvExt4,
            8 => Self::Material,
            9 => Self::Flip,
            10 => Self::Impulse,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxMorph {
    pub name_jp: String,
    pub name_en: String,
    pub panel: u8,
    pub morph_type: PmxMorphType,
    pub offset_count: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PmxRigidBodyShape {
    Sphere,
    Box,
    Capsule,
    Unknown(u8),
}

impl PmxRigidBodyShape {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Sphere,
            1 => Self::Box,
            2 => Self::Capsule,
            other => Self::Unknown(other),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Sphere => "Sphere".to_string(),
            Self::Box => "Box".to_string(),
            Self::Capsule => "Capsule".to_string(),
            Self::Unknown(v) => format!("Unknown({v})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PmxPhysicsMode {
    FollowBone,
    Dynamic,
    PhysicsPlusBone,
    Unknown(u8),
}

impl PmxPhysicsMode {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::FollowBone,
            1 => Self::Dynamic,
            2 => Self::PhysicsPlusBone,
            other => Self::Unknown(other),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::FollowBone => "FollowBone".to_string(),
            Self::Dynamic => "Dynamic".to_string(),
            Self::PhysicsPlusBone => "PhysicsPlusBone".to_string(),
            Self::Unknown(v) => format!("Unknown({v})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxRigidBody {
    pub name_jp: String,
    pub name_en: String,
    pub bone_index: i32,
    pub group: u8,
    pub collision_mask: u16,
    pub shape: PmxRigidBodyShape,
    pub size: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub mass: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub restitution: f32,
    pub friction: f32,
    pub physics_mode: PmxPhysicsMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxJoint {
    pub name_jp: String,
    pub name_en: String,
    pub joint_type: u8,
    pub rigid_body_a: i32,
    pub rigid_body_b: i32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub limit_move_min: [f32; 3],
    pub limit_move_max: [f32; 3],
    pub limit_rot_min: [f32; 3],
    pub limit_rot_max: [f32; 3],
    pub spring_move: [f32; 3],
    pub spring_rot: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxDocument {
    pub header: PmxHeader,
    pub model_info: PmxModelInfo,
    pub vertices: Vec<PmxVertex>,
    pub face_index_count: usize,
    pub face_count: usize,
    pub textures: Vec<String>,
    pub materials: Vec<PmxMaterial>,
    pub bones: Vec<PmxBone>,
    pub morphs: Vec<PmxMorph>,
    pub display_frame_count: usize,
    pub rigid_bodies: Vec<PmxRigidBody>,
    pub joints: Vec<PmxJoint>,
    pub soft_body_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxQuickStats {
    pub vertex_count: usize,
    pub face_count: usize,
    pub material_count: usize,
    pub bone_count: usize,
    pub morph_count: usize,
    pub rigid_body_count: usize,
    pub joint_count: usize,
    pub texture_count: usize,
    pub model_name: String,
    pub pmx_version: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffMetric {
    pub before: usize,
    pub after: usize,
    pub delta: i64,
}

impl DiffMetric {
    pub fn new(before: usize, after: usize) -> Self {
        Self {
            before,
            after,
            delta: (after as i64) - (before as i64),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamFieldChange {
    pub field: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RigidBodyParamDiff {
    pub name: String,
    pub changes: Vec<ParamFieldChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxDiffReport {
    pub from_name: String,
    pub to_name: String,
    pub vertices: DiffMetric,
    pub faces: DiffMetric,
    pub materials: DiffMetric,
    pub bones: DiffMetric,
    pub morphs: DiffMetric,
    pub rigid_bodies: DiffMetric,
    pub joints: DiffMetric,
    pub textures: DiffMetric,
    pub modified_weight_vertices: usize,
    pub added_textures: Vec<String>,
    pub removed_textures: Vec<String>,
    pub modified_textures: Vec<String>,
    pub added_materials: Vec<String>,
    pub removed_materials: Vec<String>,
    pub added_bones: Vec<String>,
    pub removed_bones: Vec<String>,
    pub added_morphs: Vec<String>,
    pub removed_morphs: Vec<String>,
    pub added_rigid_bodies: Vec<String>,
    pub removed_rigid_bodies: Vec<String>,
    pub modified_rigid_body_params: Vec<RigidBodyParamDiff>,
    pub added_joints: Vec<String>,
    pub removed_joints: Vec<String>,
}

impl PmxDocument {
    pub fn quick_stats(&self) -> PmxQuickStats {
        let model_name = display_name(&self.model_info.name_jp, &self.model_info.name_en);
        PmxQuickStats {
            vertex_count: self.vertices.len(),
            face_count: self.face_count,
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

    /// Returns unique, normalized relative texture paths referenced by this PMX file
    /// (Windows backslashes converted to POSIX `/`, leading `./` stripped).
    pub fn referenced_textures(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(self.textures.len());
        for raw in &self.textures {
            let norm = normalize_pmx_rel_path(raw);
            if norm.is_empty() {
                continue;
            }
            let key = norm.to_lowercase();
            if seen.insert(key) {
                out.push(norm);
            }
        }
        out
    }

    /// Returns only textures explicitly indexed by at least one material (diffuse, sphere, or non-internal toon).
    pub fn material_referenced_textures(&self) -> Vec<String> {
        let mut used_indices = Vec::new();
        for mat in &self.materials {
            if mat.texture_index >= 0 {
                used_indices.push(mat.texture_index as usize);
            }
            if mat.sphere_texture_index >= 0 && mat.sphere_mode != 0 {
                used_indices.push(mat.sphere_texture_index as usize);
            }
            if !mat.toon_is_internal && mat.toon_index >= 0 {
                used_indices.push(mat.toon_index as usize);
            }
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for idx in used_indices {
            if let Some(raw) = self.textures.get(idx) {
                let norm = normalize_pmx_rel_path(raw);
                if !norm.is_empty() && seen.insert(norm.to_lowercase()) {
                    out.push(norm);
                }
            }
        }
        out
    }
}

/// Normalize a PMX relative texture path to clean POSIX separators without leading `./`.
pub fn normalize_pmx_rel_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return String::new();
    }
    let replaced = trimmed.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for segment in replaced.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                parts.push("..");
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxSummary {
    pub stats: PmxQuickStats,
    pub referenced_textures: Vec<String>,
}

pub fn parse_pmx_summary_file(path: &Path) -> Result<PmxSummary> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_pmx_summary_bytes(&data)
}

/// Fast single-pass PMX summary parser that skips allocating vertex/material/bone/rigid-body
/// detail structs while accurately counting all sections and extracting referenced texture paths.
pub fn parse_pmx_summary_bytes(data: &[u8]) -> Result<PmxSummary> {
    let mut reader = PmxReader::new(data);

    let magic = reader.read_bytes(4)?;
    if magic != PMX_MAGIC {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid PMX magic bytes: {:?}",
            magic
        )));
    }
    let version = reader.read_f32()?;
    if (version - 2.0).abs() > 0.01 && (version - 2.1).abs() > 0.01 {
        return Err(ScannerPmxError::UnsupportedPmx(format!(
            "Unsupported PMX version {version:.2} (expected 2.0 or 2.1)"
        )));
    }
    let globals_count = reader.read_u8()? as usize;
    if globals_count < 8 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "PMX globals count must be >= 8, got {globals_count}"
        )));
    }
    let globals = reader.read_bytes(globals_count)?;
    let encoding = match globals[0] {
        0 => PmxEncoding::Utf16Le,
        1 => PmxEncoding::Utf8,
        other => {
            return Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid PMX text encoding byte: {other}"
            )))
        }
    };
    let additional_vec4_count = globals[1];
    let vertex_index_size = validate_index_size("vertex", globals[2])?;
    let texture_index_size = validate_index_size("texture", globals[3])?;
    let material_index_size = validate_index_size("material", globals[4])?;
    let bone_index_size = validate_index_size("bone", globals[5])?;
    let morph_index_size = validate_index_size("morph", globals[6])?;
    let rigid_body_index_size = validate_index_size("rigid_body", globals[7])?;

    let name_jp = reader.read_text(encoding)?;
    let name_en = reader.read_text(encoding)?;
    reader.skip_text()?; // comment_jp
    reader.skip_text()?; // comment_en

    // Skip vertices without allocating
    let vertex_count = reader.read_non_negative_count("vertices")?;
    let fixed_vertex_prefix = 32 + (additional_vec4_count as usize) * 16; // pos(12)+norm(12)+uv(8)+extra
    let bsz = bone_index_size as usize;
    for _ in 0..vertex_count {
        reader.skip(fixed_vertex_prefix)?;
        let wt = reader.read_u8()?;
        let weight_tail = match wt {
            0 => bsz + 4,             // BDEF1 + edge_scale
            1 => bsz * 2 + 4 + 4,     // BDEF2 + edge_scale
            2 | 4 => bsz * 4 + 16 + 4, // BDEF4/QDEF + edge_scale
            3 => bsz * 2 + 4 + 36 + 4, // SDEF + edge_scale
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown vertex weight deform type {other} at offset {}",
                    reader.offset
                )));
            }
        };
        reader.skip(weight_tail)?;
    }

    // Faces
    let face_index_count = reader.read_non_negative_count("faces")?;
    let face_bytes = face_index_count
        .checked_mul(vertex_index_size as usize)
        .ok_or_else(|| ScannerPmxError::InvalidPmx("Face index byte count overflow".to_string()))?;
    reader.skip(face_bytes)?;
    let face_count = face_index_count / 3;

    // Textures
    let texture_count = reader.read_non_negative_count("textures")?;
    let mut seen_tex = HashSet::new();
    let mut referenced_textures = Vec::with_capacity(texture_count.min(1024));
    for _ in 0..texture_count {
        let raw = reader.read_text(encoding)?;
        let norm = normalize_pmx_rel_path(&raw);
        if !norm.is_empty() && seen_tex.insert(norm.to_lowercase()) {
            referenced_textures.push(norm);
        }
    }

    // Materials
    let material_count = reader.read_non_negative_count("materials")?;
    let tsz = texture_index_size as usize;
    // diffuse(16)+specular(12)+spec_str(4)+ambient(12)+flags(1)+edge_color(16)+edge_scale(4) = 65
    let mat_fixed_before_tex = 65 + tsz * 2 + 1;
    for _ in 0..material_count {
        reader.skip_text()?; // name_jp
        reader.skip_text()?; // name_en
        reader.skip(mat_fixed_before_tex)?;
        let toon_flag = reader.read_u8()?;
        match toon_flag {
            0 => reader.skip(tsz)?,
            1 => reader.skip(1)?,
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Invalid material toon flag {other} at offset {}",
                    reader.offset
                )));
            }
        }
        reader.skip_text()?; // memo
        reader.skip(4)?; // face_index_count
    }

    // Bones
    let bone_count = reader.read_non_negative_count("bones")?;
    for _ in 0..bone_count {
        reader.skip_text()?; // name_jp
        reader.skip_text()?; // name_en
        reader.skip(12 + bsz + 4)?; // pos + parent + layer
        let flags = reader.read_u16()?;
        if (flags & 0x0001) != 0 {
            reader.skip(bsz)?;
        } else {
            reader.skip(12)?;
        }
        if (flags & (0x0100 | 0x0200)) != 0 {
            reader.skip(bsz + 4)?;
        }
        if (flags & 0x0400) != 0 {
            reader.skip(12)?;
        }
        if (flags & 0x0800) != 0 {
            reader.skip(24)?;
        }
        if (flags & 0x2000) != 0 {
            reader.skip(4)?;
        }
        if (flags & 0x0020) != 0 {
            reader.skip(bsz + 8)?; // target + loops + limit
            let link_count = reader.read_non_negative_count("bone IK links")?;
            for _ in 0..link_count {
                reader.skip(bsz)?;
                let has_limits = reader.read_u8()?;
                if has_limits != 0 {
                    reader.skip(24)?;
                }
            }
        }
    }

    // Morphs
    let morph_count = reader.read_non_negative_count("morphs")?;
    for _ in 0..morph_count {
        reader.skip_text()?; // name_jp
        reader.skip_text()?; // name_en
        reader.skip(1)?; // panel
        let morph_type_raw = reader.read_u8()?;
        let offset_count = reader.read_non_negative_count("morph offsets")?;
        let entry_size: usize = match morph_type_raw {
            0 | 9 => (morph_index_size as usize) + 4,
            1 => (vertex_index_size as usize) + 12,
            2 => bsz + 28,
            3..=7 => (vertex_index_size as usize) + 16,
            8 => (material_index_size as usize) + 1 + 112,
            10 => (rigid_body_index_size as usize) + 1 + 24,
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown morph type {other} at offset {}",
                    reader.offset
                )));
            }
        };
        let total_skip = offset_count
            .checked_mul(entry_size)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("Morph offset byte count overflow".to_string()))?;
        reader.skip(total_skip)?;
    }

    // Display frames
    let display_frame_count = reader.read_non_negative_count("display frames")?;
    for _ in 0..display_frame_count {
        reader.skip_text()?;
        reader.skip_text()?;
        reader.skip(1)?;
        let elem_count = reader.read_non_negative_count("display frame elements")?;
        for _ in 0..elem_count {
            let elem_type = reader.read_u8()?;
            match elem_type {
                0 => reader.skip(bsz)?,
                1 => reader.skip(morph_index_size as usize)?,
                other => {
                    return Err(ScannerPmxError::InvalidPmx(format!(
                        "Unknown display frame element type {other} at offset {}",
                        reader.offset
                    )));
                }
            }
        }
    }

    // Rigid bodies
    let rigid_body_count = reader.read_non_negative_count("rigid bodies")?;
    // bone_index + group(1)+mask(2)+shape(1)+size(12)+pos(12)+rot(12)+mass..friction(20)+mode(1) = bsz + 61
    let rb_payload = bsz + 61;
    for _ in 0..rigid_body_count {
        reader.skip_text()?;
        reader.skip_text()?;
        reader.skip(rb_payload)?;
    }

    // Joints
    let joint_count = reader.read_non_negative_count("joints")?;
    let joint_payload = 1 + (rigid_body_index_size as usize) * 2 + 96; // type + rbA + rbB + 8*vec3
    for _ in 0..joint_count {
        reader.skip_text()?;
        reader.skip_text()?;
        reader.skip(joint_payload)?;
    }

    Ok(PmxSummary {
        stats: PmxQuickStats {
            vertex_count,
            face_count,
            material_count,
            bone_count,
            morph_count,
            rigid_body_count,
            joint_count,
            texture_count,
            model_name: display_name(&name_jp, &name_en),
            pmx_version: version,
        },
        referenced_textures,
    })
}

pub fn parse_pmx_file(path: &Path) -> Result<PmxDocument> {
    let data = fs::read(path).map_err(|e| ScannerPmxError::io_path(path, e))?;
    parse_pmx_bytes(&data)
}

pub fn parse_pmx_bytes(data: &[u8]) -> Result<PmxDocument> {
    let mut reader = PmxReader::new(data);

    // 1. Header
    let magic = reader.read_bytes(4)?;
    if magic != PMX_MAGIC {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid PMX magic bytes: {:?}",
            magic
        )));
    }

    let version = reader.read_f32()?;
    if (version - 2.0).abs() > 0.01 && (version - 2.1).abs() > 0.01 {
        return Err(ScannerPmxError::UnsupportedPmx(format!(
            "Unsupported PMX version {version:.2} (expected 2.0 or 2.1)"
        )));
    }

    let globals_count = reader.read_u8()? as usize;
    if globals_count < 8 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "PMX globals count must be >= 8, got {globals_count}"
        )));
    }
    let globals = reader.read_bytes(globals_count)?;

    let encoding = match globals[0] {
        0 => PmxEncoding::Utf16Le,
        1 => PmxEncoding::Utf8,
        other => {
            return Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid PMX text encoding byte: {other}"
            )))
        }
    };
    let additional_vec4_count = globals[1];
    if additional_vec4_count > 4 {
        return Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid additional vec4 count: {additional_vec4_count}"
        )));
    }
    let vertex_index_size = validate_index_size("vertex", globals[2])?;
    let texture_index_size = validate_index_size("texture", globals[3])?;
    let material_index_size = validate_index_size("material", globals[4])?;
    let bone_index_size = validate_index_size("bone", globals[5])?;
    let morph_index_size = validate_index_size("morph", globals[6])?;
    let rigid_body_index_size = validate_index_size("rigid_body", globals[7])?;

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

    // 2. Model Info
    let model_info = PmxModelInfo {
        name_jp: reader.read_text(encoding)?,
        name_en: reader.read_text(encoding)?,
        comment_jp: reader.read_text(encoding)?,
        comment_en: reader.read_text(encoding)?,
    };

    // 3. Vertices
    let vertex_count = reader.read_non_negative_count("vertices")?;
    let mut vertices = Vec::with_capacity(vertex_count.min(250_000));
    let extra_vec4_bytes = (additional_vec4_count as usize) * 16;

    for _ in 0..vertex_count {
        let position = reader.read_vec3()?;
        let normal = reader.read_vec3()?;
        let uv = reader.read_vec2()?;
        if extra_vec4_bytes > 0 {
            reader.skip(extra_vec4_bytes)?;
        }
        let weight_type_byte = reader.read_u8()?;
        let weight = match weight_type_byte {
            0 => {
                // BDEF1
                let b0 = reader.read_signed_index(bone_index_size)?;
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
                // BDEF2
                let b0 = reader.read_signed_index(bone_index_size)?;
                let b1 = reader.read_signed_index(bone_index_size)?;
                let w0 = reader.read_f32()?;
                PmxWeight {
                    weight_type: PmxWeightType::Bdef2,
                    bones: [b0, b1, -1, -1],
                    weights: [w0, 1.0 - w0, 0.0, 0.0],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            2 => {
                // BDEF4
                let b0 = reader.read_signed_index(bone_index_size)?;
                let b1 = reader.read_signed_index(bone_index_size)?;
                let b2 = reader.read_signed_index(bone_index_size)?;
                let b3 = reader.read_signed_index(bone_index_size)?;
                let w0 = reader.read_f32()?;
                let w1 = reader.read_f32()?;
                let w2 = reader.read_f32()?;
                let w3 = reader.read_f32()?;
                PmxWeight {
                    weight_type: PmxWeightType::Bdef4,
                    bones: [b0, b1, b2, b3],
                    weights: [w0, w1, w2, w3],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            3 => {
                // SDEF
                let b0 = reader.read_signed_index(bone_index_size)?;
                let b1 = reader.read_signed_index(bone_index_size)?;
                let w0 = reader.read_f32()?;
                let c = reader.read_vec3()?;
                let r0 = reader.read_vec3()?;
                let r1 = reader.read_vec3()?;
                PmxWeight {
                    weight_type: PmxWeightType::Sdef,
                    bones: [b0, b1, -1, -1],
                    weights: [w0, 1.0 - w0, 0.0, 0.0],
                    sdef_c: Some(c),
                    sdef_r0: Some(r0),
                    sdef_r1: Some(r1),
                }
            }
            4 => {
                // QDEF (PMX 2.1)
                let b0 = reader.read_signed_index(bone_index_size)?;
                let b1 = reader.read_signed_index(bone_index_size)?;
                let b2 = reader.read_signed_index(bone_index_size)?;
                let b3 = reader.read_signed_index(bone_index_size)?;
                let w0 = reader.read_f32()?;
                let w1 = reader.read_f32()?;
                let w2 = reader.read_f32()?;
                let w3 = reader.read_f32()?;
                PmxWeight {
                    weight_type: PmxWeightType::Qdef,
                    bones: [b0, b1, b2, b3],
                    weights: [w0, w1, w2, w3],
                    sdef_c: None,
                    sdef_r0: None,
                    sdef_r1: None,
                }
            }
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown vertex weight deform type {other} at offset {}",
                    reader.offset
                )));
            }
        };
        let edge_scale = reader.read_f32()?;
        vertices.push(PmxVertex {
            position,
            normal,
            uv,
            weight,
            edge_scale,
        });
    }

    // 4. Faces (Surfaces)
    let face_index_count = reader.read_non_negative_count("faces")?;
    let face_bytes = face_index_count
        .checked_mul(vertex_index_size as usize)
        .ok_or_else(|| ScannerPmxError::InvalidPmx("Face index byte count overflow".to_string()))?;
    reader.skip(face_bytes)?;
    let face_count = face_index_count / 3;

    // 5. Textures
    let texture_count = reader.read_non_negative_count("textures")?;
    let mut textures = Vec::with_capacity(texture_count.min(4096));
    for _ in 0..texture_count {
        textures.push(reader.read_text(encoding)?);
    }

    // 6. Materials
    let material_count = reader.read_non_negative_count("materials")?;
    let mut materials = Vec::with_capacity(material_count.min(4096));
    for _ in 0..material_count {
        let name_jp = reader.read_text(encoding)?;
        let name_en = reader.read_text(encoding)?;
        let diffuse = reader.read_vec4()?;
        let specular = reader.read_vec3()?;
        let specular_strength = reader.read_f32()?;
        let ambient = reader.read_vec3()?;
        let draw_flags = reader.read_u8()?;
        let edge_color = reader.read_vec4()?;
        let edge_scale = reader.read_f32()?;
        let texture_index = reader.read_signed_index(texture_index_size)?;
        let sphere_texture_index = reader.read_signed_index(texture_index_size)?;
        let sphere_mode = reader.read_u8()?;
        let toon_flag = reader.read_u8()?;
        let (toon_is_internal, toon_index) = match toon_flag {
            0 => (false, reader.read_signed_index(texture_index_size)?),
            1 => (true, reader.read_u8()? as i32),
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Invalid material toon flag {other} at offset {}",
                    reader.offset
                )));
            }
        };
        let memo = reader.read_text(encoding)?;
        let mat_face_index_count = reader.read_i32()?;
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
            face_index_count: mat_face_index_count,
            face_count: mat_face_index_count / 3,
        });
    }

    // 7. Bones
    let bone_count = reader.read_non_negative_count("bones")?;
    let mut bones = Vec::with_capacity(bone_count.min(8192));
    for _ in 0..bone_count {
        let name_jp = reader.read_text(encoding)?;
        let name_en = reader.read_text(encoding)?;
        let position = reader.read_vec3()?;
        let parent_index = reader.read_signed_index(bone_index_size)?;
        let layer = reader.read_i32()?;
        let flags = reader.read_u16()?;

        // Tail position
        if (flags & 0x0001) != 0 {
            let _tail_bone = reader.read_signed_index(bone_index_size)?;
        } else {
            reader.skip(12)?; // [f32; 3]
        }

        // Inherit rotation (0x0100) or inherit translation (0x0200)
        if (flags & (0x0100 | 0x0200)) != 0 {
            let _inherit_parent = reader.read_signed_index(bone_index_size)?;
            let _inherit_weight = reader.read_f32()?;
        }

        // Fixed axis (0x0400)
        if (flags & 0x0400) != 0 {
            reader.skip(12)?; // [f32; 3]
        }

        // Local coordinate (0x0800)
        if (flags & 0x0800) != 0 {
            reader.skip(24)?; // x_vec [f32; 3] + z_vec [f32; 3]
        }

        // External parent deform (0x2000)
        if (flags & 0x2000) != 0 {
            let _ext_key = reader.read_i32()?;
        }

        // IK (0x0020)
        if (flags & 0x0020) != 0 {
            let _ik_target = reader.read_signed_index(bone_index_size)?;
            let _ik_loops = reader.read_i32()?;
            let _ik_limit_rad = reader.read_f32()?;
            let link_count = reader.read_non_negative_count("bone IK links")?;
            for _ in 0..link_count {
                let _link_bone = reader.read_signed_index(bone_index_size)?;
                let has_limits = reader.read_u8()?;
                if has_limits != 0 {
                    reader.skip(24)?; // min [f32; 3] + max [f32; 3]
                }
            }
        }

        bones.push(PmxBone {
            name_jp,
            name_en,
            position,
            parent_index,
            layer,
            flags,
        });
    }

    // 8. Morphs
    let morph_count = reader.read_non_negative_count("morphs")?;
    let mut morphs = Vec::with_capacity(morph_count.min(4096));
    for _ in 0..morph_count {
        let name_jp = reader.read_text(encoding)?;
        let name_en = reader.read_text(encoding)?;
        let panel = reader.read_u8()?;
        let morph_type_raw = reader.read_u8()?;
        let morph_type = PmxMorphType::from_u8(morph_type_raw);
        let offset_count = reader.read_non_negative_count("morph offsets")?;

        let entry_size: usize = match morph_type_raw {
            0 => (morph_index_size as usize) + 4,              // Group
            1 => (vertex_index_size as usize) + 12,            // Vertex
            2 => (bone_index_size as usize) + 28,              // Bone (vec3 + quat4)
            3 | 4 | 5 | 6 | 7 => (vertex_index_size as usize) + 16, // UV / Ext UV 1..4
            8 => (material_index_size as usize) + 1 + 112,     // Material
            9 => (morph_index_size as usize) + 4,              // Flip (PMX 2.1)
            10 => (rigid_body_index_size as usize) + 1 + 24,   // Impulse (PMX 2.1)
            other => {
                return Err(ScannerPmxError::InvalidPmx(format!(
                    "Unknown morph type {other} at offset {}",
                    reader.offset
                )));
            }
        };
        let total_skip = offset_count
            .checked_mul(entry_size)
            .ok_or_else(|| ScannerPmxError::InvalidPmx("Morph offset byte count overflow".to_string()))?;
        reader.skip(total_skip)?;

        morphs.push(PmxMorph {
            name_jp,
            name_en,
            panel,
            morph_type,
            offset_count: offset_count as i32,
        });
    }

    // 9. Display Frames
    let display_frame_count = reader.read_non_negative_count("display frames")?;
    for _ in 0..display_frame_count {
        let _name_jp = reader.read_text(encoding)?;
        let _name_en = reader.read_text(encoding)?;
        let _special = reader.read_u8()?;
        let element_count = reader.read_non_negative_count("display frame elements")?;
        for _ in 0..element_count {
            let elem_type = reader.read_u8()?;
            match elem_type {
                0 => reader.skip(bone_index_size as usize)?,
                1 => reader.skip(morph_index_size as usize)?,
                other => {
                    return Err(ScannerPmxError::InvalidPmx(format!(
                        "Unknown display frame element type {other} at offset {}",
                        reader.offset
                    )));
                }
            }
        }
    }

    // 10. Rigid Bodies
    let rigid_body_count = reader.read_non_negative_count("rigid bodies")?;
    let mut rigid_bodies = Vec::with_capacity(rigid_body_count.min(4096));
    for _ in 0..rigid_body_count {
        let name_jp = reader.read_text(encoding)?;
        let name_en = reader.read_text(encoding)?;
        let bone_index = reader.read_signed_index(bone_index_size)?;
        let group = reader.read_u8()?;
        let collision_mask = reader.read_u16()?;
        let shape = PmxRigidBodyShape::from_u8(reader.read_u8()?);
        let size = reader.read_vec3()?;
        let position = reader.read_vec3()?;
        let rotation = reader.read_vec3()?;
        let mass = reader.read_f32()?;
        let linear_damping = reader.read_f32()?;
        let angular_damping = reader.read_f32()?;
        let restitution = reader.read_f32()?;
        let friction = reader.read_f32()?;
        let physics_mode = PmxPhysicsMode::from_u8(reader.read_u8()?);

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

    // 11. Joints
    let joint_count = reader.read_non_negative_count("joints")?;
    let mut joints = Vec::with_capacity(joint_count.min(4096));
    for _ in 0..joint_count {
        let name_jp = reader.read_text(encoding)?;
        let name_en = reader.read_text(encoding)?;
        let joint_type = reader.read_u8()?;
        let rigid_body_a = reader.read_signed_index(rigid_body_index_size)?;
        let rigid_body_b = reader.read_signed_index(rigid_body_index_size)?;
        let position = reader.read_vec3()?;
        let rotation = reader.read_vec3()?;
        let limit_move_min = reader.read_vec3()?;
        let limit_move_max = reader.read_vec3()?;
        let limit_rot_min = reader.read_vec3()?;
        let limit_rot_max = reader.read_vec3()?;
        let spring_move = reader.read_vec3()?;
        let spring_rot = reader.read_vec3()?;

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

    // 12. Optional PMX 2.1 Soft Bodies count
    let soft_body_count = if version >= 2.09 && reader.remaining() >= 4 {
        reader.read_non_negative_count("soft bodies").unwrap_or(0)
    } else {
        0
    };

    Ok(PmxDocument {
        header,
        model_info,
        vertices,
        face_index_count,
        face_count,
        textures,
        materials,
        bones,
        morphs,
        display_frame_count,
        rigid_bodies,
        joints,
        soft_body_count,
    })
}

/// Compare two PMX documents without external texture content hashes.
pub fn diff_pmx(
    from: &PmxDocument,
    to: &PmxDocument,
    from_name: &str,
    to_name: &str,
) -> PmxDiffReport {
    diff_pmx_with_texture_hashes(from, to, from_name, to_name, None, None)
}

/// Compare two PMX documents, optionally supplying texture content hashes
/// (e.g. normalized relative texture path -> BLAKE3 hash) to detect modified textures.
pub fn diff_pmx_with_texture_hashes(
    from: &PmxDocument,
    to: &PmxDocument,
    from_name: &str,
    to_name: &str,
    from_tex_hashes: Option<&HashMap<String, String>>,
    to_tex_hashes: Option<&HashMap<String, String>>,
) -> PmxDiffReport {
    let from_tex = from.referenced_textures();
    let to_tex = to.referenced_textures();

    let (added_textures, removed_textures, common_textures) = diff_string_lists_ci(&from_tex, &to_tex);

    let mut modified_textures = Vec::new();
    if let (Some(fh), Some(th)) = (from_tex_hashes, to_tex_hashes) {
        let fh_ci = build_ci_hash_map(fh);
        let th_ci = build_ci_hash_map(th);
        for tex in &common_textures {
            let key = tex.to_lowercase();
            if let (Some(h1), Some(h2)) = (fh_ci.get(&key), th_ci.get(&key)) {
                if h1 != h2 {
                    modified_textures.push(tex.clone());
                }
            }
        }
    }

    let from_mat_names: Vec<String> = from
        .materials
        .iter()
        .map(|m| display_name(&m.name_jp, &m.name_en))
        .collect();
    let to_mat_names: Vec<String> = to
        .materials
        .iter()
        .map(|m| display_name(&m.name_jp, &m.name_en))
        .collect();
    let (added_materials, removed_materials) = diff_multiset_names(&from_mat_names, &to_mat_names);

    let from_bone_names: Vec<String> = from
        .bones
        .iter()
        .map(|b| display_name(&b.name_jp, &b.name_en))
        .collect();
    let to_bone_names: Vec<String> = to
        .bones
        .iter()
        .map(|b| display_name(&b.name_jp, &b.name_en))
        .collect();
    let (added_bones, removed_bones) = diff_multiset_names(&from_bone_names, &to_bone_names);

    let from_morph_names: Vec<String> = from
        .morphs
        .iter()
        .map(|m| display_name(&m.name_jp, &m.name_en))
        .collect();
    let to_morph_names: Vec<String> = to
        .morphs
        .iter()
        .map(|m| display_name(&m.name_jp, &m.name_en))
        .collect();
    let (added_morphs, removed_morphs) = diff_multiset_names(&from_morph_names, &to_morph_names);

    let from_rb_names: Vec<String> = from
        .rigid_bodies
        .iter()
        .map(|r| display_name(&r.name_jp, &r.name_en))
        .collect();
    let to_rb_names: Vec<String> = to
        .rigid_bodies
        .iter()
        .map(|r| display_name(&r.name_jp, &r.name_en))
        .collect();
    let (added_rigid_bodies, removed_rigid_bodies) =
        diff_multiset_names(&from_rb_names, &to_rb_names);

    let modified_rigid_body_params = diff_rigid_body_params(&from.rigid_bodies, &to.rigid_bodies);

    let from_joint_names: Vec<String> = from
        .joints
        .iter()
        .map(|j| display_name(&j.name_jp, &j.name_en))
        .collect();
    let to_joint_names: Vec<String> = to
        .joints
        .iter()
        .map(|j| display_name(&j.name_jp, &j.name_en))
        .collect();
    let (added_joints, removed_joints) = diff_multiset_names(&from_joint_names, &to_joint_names);

    let modified_weight_vertices = count_modified_weight_vertices(from, to);

    PmxDiffReport {
        from_name: from_name.to_string(),
        to_name: to_name.to_string(),
        vertices: DiffMetric::new(from.vertices.len(), to.vertices.len()),
        faces: DiffMetric::new(from.face_count, to.face_count),
        materials: DiffMetric::new(from.materials.len(), to.materials.len()),
        bones: DiffMetric::new(from.bones.len(), to.bones.len()),
        morphs: DiffMetric::new(from.morphs.len(), to.morphs.len()),
        rigid_bodies: DiffMetric::new(from.rigid_bodies.len(), to.rigid_bodies.len()),
        joints: DiffMetric::new(from.joints.len(), to.joints.len()),
        textures: DiffMetric::new(from_tex.len(), to_tex.len()),
        modified_weight_vertices,
        added_textures,
        removed_textures,
        modified_textures,
        added_materials,
        removed_materials,
        added_bones,
        removed_bones,
        added_morphs,
        removed_morphs,
        added_rigid_bodies,
        removed_rigid_bodies,
        modified_rigid_body_params,
        added_joints,
        removed_joints,
    }
}

fn build_ci_hash_map(map: &HashMap<String, String>) -> HashMap<String, String> {
    let mut out = HashMap::with_capacity(map.len());
    for (k, v) in map {
        let norm = normalize_pmx_rel_path(k).to_lowercase();
        out.insert(norm, v.clone());
    }
    out
}

fn display_name(jp: &str, en: &str) -> String {
    let j = jp.trim();
    if !j.is_empty() {
        j.to_string()
    } else {
        en.trim().to_string()
    }
}

fn diff_string_lists_ci(from: &[String], to: &[String]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let from_keys: HashSet<String> = from.iter().map(|s| s.to_lowercase()).collect();
    let to_keys: HashSet<String> = to.iter().map(|s| s.to_lowercase()).collect();

    let mut added = Vec::new();
    let mut common = Vec::new();
    for item in to {
        let k = item.to_lowercase();
        if from_keys.contains(&k) {
            common.push(item.clone());
        } else {
            added.push(item.clone());
        }
    }

    let mut removed = Vec::new();
    for item in from {
        let k = item.to_lowercase();
        if !to_keys.contains(&k) {
            removed.push(item.clone());
        }
    }

    (added, removed, common)
}

fn diff_multiset_names(from: &[String], to: &[String]) -> (Vec<String>, Vec<String>) {
    let mut from_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut to_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for n in from {
        *from_counts.entry(n.as_str()).or_insert(0) += 1;
    }
    for n in to {
        *to_counts.entry(n.as_str()).or_insert(0) += 1;
    }

    let mut added = Vec::new();
    let mut removed = Vec::new();

    for (&name, &tc) in &to_counts {
        let fc = from_counts.get(name).copied().unwrap_or(0);
        if tc > fc {
            for _ in 0..(tc - fc) {
                added.push(name.to_string());
            }
        }
    }
    for (&name, &fc) in &from_counts {
        let tc = to_counts.get(name).copied().unwrap_or(0);
        if fc > tc {
            for _ in 0..(fc - tc) {
                removed.push(name.to_string());
            }
        }
    }

    (added, removed)
}

fn disambiguate_rigid_bodies(rbs: &[PmxRigidBody]) -> Vec<(String, &PmxRigidBody)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(rbs.len());
    for rb in rbs {
        let base = display_name(&rb.name_jp, &rb.name_en);
        let entry = counts.entry(base.clone()).or_insert(0);
        *entry += 1;
        let key = if *entry == 1 {
            base
        } else {
            format!("{}#{}", base, *entry)
        };
        out.push((key, rb));
    }
    out
}

fn diff_rigid_body_params(from: &[PmxRigidBody], to: &[PmxRigidBody]) -> Vec<RigidBodyParamDiff> {
    let from_map: HashMap<String, &PmxRigidBody> =
        disambiguate_rigid_bodies(from).into_iter().collect();
    let to_list = disambiguate_rigid_bodies(to);

    let mut diffs = Vec::new();
    for (name, to_rb) in to_list {
        let Some(from_rb) = from_map.get(&name) else {
            continue;
        };
        let mut changes = Vec::new();

        check_f32_change(&mut changes, "mass", from_rb.mass, to_rb.mass);
        check_f32_change(
            &mut changes,
            "linearDamping",
            from_rb.linear_damping,
            to_rb.linear_damping,
        );
        check_f32_change(
            &mut changes,
            "angularDamping",
            from_rb.angular_damping,
            to_rb.angular_damping,
        );
        check_f32_change(
            &mut changes,
            "restitution",
            from_rb.restitution,
            to_rb.restitution,
        );
        check_f32_change(&mut changes, "friction", from_rb.friction, to_rb.friction);

        if from_rb.shape != to_rb.shape {
            changes.push(ParamFieldChange {
                field: "shape".to_string(),
                before: from_rb.shape.label(),
                after: to_rb.shape.label(),
            });
        }
        if from_rb.group != to_rb.group {
            changes.push(ParamFieldChange {
                field: "group".to_string(),
                before: from_rb.group.to_string(),
                after: to_rb.group.to_string(),
            });
        }
        if from_rb.collision_mask != to_rb.collision_mask {
            changes.push(ParamFieldChange {
                field: "collisionMask".to_string(),
                before: format!("0x{:04X}", from_rb.collision_mask),
                after: format!("0x{:04X}", to_rb.collision_mask),
            });
        }
        if from_rb.physics_mode != to_rb.physics_mode {
            changes.push(ParamFieldChange {
                field: "physicsMode".to_string(),
                before: from_rb.physics_mode.label(),
                after: to_rb.physics_mode.label(),
            });
        }
        if !vec3_approx_eq(from_rb.size, to_rb.size, 1e-4) {
            changes.push(ParamFieldChange {
                field: "size".to_string(),
                before: format!(
                    "[{:.4}, {:.4}, {:.4}]",
                    from_rb.size[0], from_rb.size[1], from_rb.size[2]
                ),
                after: format!(
                    "[{:.4}, {:.4}, {:.4}]",
                    to_rb.size[0], to_rb.size[1], to_rb.size[2]
                ),
            });
        }

        if !changes.is_empty() {
            diffs.push(RigidBodyParamDiff { name, changes });
        }
    }
    diffs
}

fn check_f32_change(changes: &mut Vec<ParamFieldChange>, field: &str, before: f32, after: f32) {
    if (before - after).abs() > 1e-4 {
        changes.push(ParamFieldChange {
            field: field.to_string(),
            before: format!("{before:.4}"),
            after: format!("{after:.4}"),
        });
    }
}

fn vec3_approx_eq(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
    (a[0] - b[0]).abs() <= eps && (a[1] - b[1]).abs() <= eps && (a[2] - b[2]).abs() <= eps
}

/// Counts vertices whose bone weight bindings changed when matched by index.
/// Resolves bone indices to bone names so bone reordering does not produce false positives.
fn count_modified_weight_vertices(from: &PmxDocument, to: &PmxDocument) -> usize {
    let shared_len = from.vertices.len().min(to.vertices.len());
    if shared_len == 0 {
        return 0;
    }

    // Build compact bone-name IDs across both documents so comparisons use u32 IDs (zero allocation per vertex).
    let mut name_to_id: HashMap<String, u32> = HashMap::new();
    let mut next_id: u32 = 1;

    let mut map_bones = |bones: &[PmxBone]| -> Vec<u32> {
        bones
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let mut name = display_name(&b.name_jp, &b.name_en);
                if name.is_empty() {
                    name = format!("__bone_{i}");
                }
                *name_to_id.entry(name).or_insert_with(|| {
                    let id = next_id;
                    next_id += 1;
                    id
                })
            })
            .collect()
    };

    let from_bone_ids = map_bones(&from.bones);
    let to_bone_ids = map_bones(&to.bones);

    let mut modified = 0usize;
    for i in 0..shared_len {
        let w1 = &from.vertices[i].weight;
        let w2 = &to.vertices[i].weight;
        if !weights_equivalent(w1, &from_bone_ids, w2, &to_bone_ids) {
            modified += 1;
        }
    }
    modified
}

fn canonicalize_weight(w: &PmxWeight, bone_ids: &[u32]) -> ([(u32, f32); 4], usize) {
    let mut pairs = [(0u32, 0.0f32); 4];
    let mut len = 0usize;

    let slots = match w.weight_type {
        PmxWeightType::Bdef1 => 1,
        PmxWeightType::Bdef2 | PmxWeightType::Sdef => 2,
        PmxWeightType::Bdef4 | PmxWeightType::Qdef => 4,
    };

    for s in 0..slots {
        let weight = w.weights[s];
        let bone_idx = w.bones[s];
        if bone_idx < 0 || weight.abs() <= 1e-5 {
            continue;
        }
        let bid = bone_ids
            .get(bone_idx as usize)
            .copied()
            .unwrap_or(u32::MAX - (bone_idx as u32).min(1_000_000));

        // Merge duplicate bone entries if present
        let mut merged = false;
        for item in &mut pairs[..len] {
            if item.0 == bid {
                item.1 += weight;
                merged = true;
                break;
            }
        }
        if !merged {
            pairs[len] = (bid, weight);
            len += 1;
        }
    }

    // Insertion sort up to 4 elements by bone ID
    for i in 1..len {
        let mut j = i;
        while j > 0 && pairs[j - 1].0 > pairs[j].0 {
            pairs.swap(j - 1, j);
            j -= 1;
        }
    }

    (pairs, len)
}

fn weights_equivalent(
    w1: &PmxWeight,
    b1: &[u32],
    w2: &PmxWeight,
    b2: &[u32],
) -> bool {
    if w1.weight_type != w2.weight_type {
        return false;
    }
    let (p1, len1) = canonicalize_weight(w1, b1);
    let (p2, len2) = canonicalize_weight(w2, b2);
    if len1 != len2 {
        return false;
    }
    for i in 0..len1 {
        if p1[i].0 != p2[i].0 || (p1[i].1 - p2[i].1).abs() > 1e-4 {
            return false;
        }
    }
    if w1.weight_type == PmxWeightType::Sdef {
        match (
            (w1.sdef_c, w1.sdef_r0, w1.sdef_r1),
            (w2.sdef_c, w2.sdef_r0, w2.sdef_r1),
        ) {
            ((Some(c1), Some(r01), Some(r11)), (Some(c2), Some(r02), Some(r12))) => {
                if !vec3_approx_eq(c1, c2, 1e-4)
                    || !vec3_approx_eq(r01, r02, 1e-4)
                    || !vec3_approx_eq(r11, r12, 1e-4)
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn validate_index_size(kind: &str, size: u8) -> Result<u8> {
    match size {
        1 | 2 | 4 => Ok(size),
        other => Err(ScannerPmxError::InvalidPmx(format!(
            "Invalid PMX {kind} index size: {other} (expected 1, 2, or 4)"
        ))),
    }
}

struct PmxReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> PmxReader<'a> {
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
        let slice = &self.data[self.offset..self.offset + len];
        self.offset += len;
        Ok(slice)
    }

    fn skip(&mut self, len: usize) -> Result<()> {
        let rem = self.remaining();
        if len > rem {
            return Err(ScannerPmxError::UnexpectedEof {
                offset: self.offset,
                needed: len,
                remaining: rem,
            });
        }
        self.offset += len;
        Ok(())
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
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

    fn read_signed_index(&mut self, size: u8) -> Result<i32> {
        match size {
            1 => Ok(self.read_i8()? as i32),
            2 => Ok(self.read_i16()? as i32),
            4 => self.read_i32(),
            other => Err(ScannerPmxError::InvalidPmx(format!(
                "Invalid signed index size {other}"
            ))),
        }
    }

    fn read_non_negative_count(&mut self, label: &str) -> Result<usize> {
        let v = self.read_i32()?;
        if v < 0 {
            return Err(ScannerPmxError::InvalidPmx(format!(
                "Negative PMX count for {label}: {v} at offset {}",
                self.offset
            )));
        }
        Ok(v as usize)
    }

    fn skip_text(&mut self) -> Result<()> {
        let byte_len = self.read_non_negative_count("text length")?;
        self.skip(byte_len)
    }

    fn read_text(&mut self, encoding: PmxEncoding) -> Result<String> {
        let byte_len = self.read_non_negative_count("text length")?;
        let raw = self.read_bytes(byte_len)?;
        match encoding {
            PmxEncoding::Utf8 => Ok(String::from_utf8_lossy(raw).into_owned()),
            PmxEncoding::Utf16Le => {
                let mut units = Vec::with_capacity(raw.len() / 2);
                for chunk in raw.chunks_exact(2) {
                    units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
                }
                Ok(String::from_utf16_lossy(&units))
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_helpers {
    pub struct SyntheticPmxBuilder {
        buf: Vec<u8>,
        utf8: bool,
    }

    impl SyntheticPmxBuilder {
        pub fn new(version: f32, utf8: bool, extra_vec4: u8) -> Self {
            let mut buf = Vec::new();
            buf.extend_from_slice(b"PMX ");
            buf.extend_from_slice(&version.to_le_bytes());
            buf.push(8); // globals count
            buf.push(if utf8 { 1 } else { 0 });
            buf.push(extra_vec4);
            buf.push(2); // vertex index size: 2 bytes
            buf.push(1); // texture index size: 1 byte
            buf.push(1); // material index size: 1 byte
            buf.push(2); // bone index size: 2 bytes
            buf.push(1); // morph index size: 1 byte
            buf.push(1); // rigid body index size: 1 byte
            Self { buf, utf8 }
        }

        pub fn write_text(&mut self, s: &str) {
            if self.utf8 {
                let bytes = s.as_bytes();
                self.buf.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
                self.buf.extend_from_slice(bytes);
            } else {
                let units: Vec<u16> = s.encode_utf16().collect();
                let byte_len = (units.len() * 2) as i32;
                self.buf.extend_from_slice(&byte_len.to_le_bytes());
                for u in units {
                    self.buf.extend_from_slice(&u.to_le_bytes());
                }
            }
        }

        pub fn write_i32(&mut self, v: i32) {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }

        pub fn write_u16(&mut self, v: u16) {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }

        pub fn write_i16(&mut self, v: i16) {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }

        pub fn write_u8(&mut self, v: u8) {
            self.buf.push(v);
        }

        pub fn write_i8(&mut self, v: i8) {
            self.buf.push(v as u8);
        }

        pub fn write_f32(&mut self, v: f32) {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }

        pub fn write_vec3(&mut self, v: [f32; 3]) {
            for x in v {
                self.write_f32(x);
            }
        }

        pub fn write_vec4(&mut self, v: [f32; 4]) {
            for x in v {
                self.write_f32(x);
            }
        }

        pub fn build(self) -> Vec<u8> {
            self.buf
        }
    }

    pub fn build_sample_pmx(
        utf8: bool,
        model_name: &str,
        textures: &[&str],
        bone_names: &[&str],
        v0_weight: (i16, i16, f32),
        rb_mass: f32,
        rb_damping: f32,
        extra_rb: bool,
    ) -> Vec<u8> {
        let mut b = SyntheticPmxBuilder::new(2.0, utf8, 1);

        // Model info
        b.write_text(model_name);
        b.write_text("TestModelEN");
        b.write_text("测试备注");
        b.write_text("Test comment");

        // 3 Vertices (BDEF2, BDEF1, SDEF)
        b.write_i32(3);
        // v0: BDEF2
        b.write_vec3([0.0, 1.0, 0.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(0.0);
        b.write_f32(0.0);
        b.write_vec4([0.0, 0.0, 0.0, 0.0]); // additional vec4
        b.write_u8(1); // BDEF2
        b.write_i16(v0_weight.0);
        b.write_i16(v0_weight.1);
        b.write_f32(v0_weight.2);
        b.write_f32(1.0); // edge scale

        // v1: BDEF1
        b.write_vec3([1.0, 0.0, 0.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(1.0);
        b.write_f32(0.0);
        b.write_vec4([0.0, 0.0, 0.0, 0.0]);
        b.write_u8(0); // BDEF1
        b.write_i16(0);
        b.write_f32(1.0);

        // v2: SDEF
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(0.5);
        b.write_f32(1.0);
        b.write_vec4([0.0, 0.0, 0.0, 0.0]);
        b.write_u8(3); // SDEF
        b.write_i16(0);
        b.write_i16(1);
        b.write_f32(0.5);
        b.write_vec3([0.1, 0.2, 0.3]);
        b.write_vec3([0.0, 0.0, 0.0]);
        b.write_vec3([1.0, 1.0, 1.0]);
        b.write_f32(1.0);

        // Faces: 1 triangle (3 indices, 2 bytes each)
        b.write_i32(3);
        b.write_u16(0);
        b.write_u16(1);
        b.write_u16(2);

        // Textures
        b.write_i32(textures.len() as i32);
        for t in textures {
            b.write_text(t);
        }

        // Materials: 1 material
        b.write_i32(1);
        b.write_text("体");
        b.write_text("Body");
        b.write_vec4([1.0, 1.0, 1.0, 1.0]);
        b.write_vec3([0.2, 0.2, 0.2]);
        b.write_f32(5.0);
        b.write_vec3([0.5, 0.5, 0.5]);
        b.write_u8(0x0F);
        b.write_vec4([0.0, 0.0, 0.0, 1.0]);
        b.write_f32(1.0);
        b.write_i8(if textures.is_empty() { -1 } else { 0 }); // diffuse tex
        b.write_i8(-1); // sphere tex
        b.write_u8(0); // sphere mode
        b.write_u8(1); // internal toon
        b.write_u8(0); // toon01
        b.write_text("body memo");
        b.write_i32(3); // 3 face indices

        // Bones
        b.write_i32(bone_names.len() as i32);
        for (idx, name) in bone_names.iter().enumerate() {
            b.write_text(name);
            b.write_text(&format!("Bone{idx}"));
            b.write_vec3([0.0, idx as f32, 0.0]);
            b.write_i16(if idx == 0 { -1 } else { (idx - 1) as i16 });
            b.write_i32(0); // layer
            b.write_u16(0x001E); // rotatable|translatable|visible|enabled, tail offset
            b.write_vec3([0.0, 1.0, 0.0]); // tail offset
        }

        // Morphs: 1 vertex morph
        b.write_i32(1);
        b.write_text("まばたき");
        b.write_text("Blink");
        b.write_u8(2); // eye panel
        b.write_u8(1); // vertex morph
        b.write_i32(1); // 1 offset
        b.write_u16(0); // vertex index 0
        b.write_vec3([0.0, -0.05, 0.0]);

        // Display frames: 1 frame with 1 bone & 1 morph
        b.write_i32(1);
        b.write_text("Root");
        b.write_text("Root");
        b.write_u8(1);
        b.write_i32(2);
        b.write_u8(0); // bone
        b.write_i16(0);
        b.write_u8(1); // morph
        b.write_i8(0);

        // Rigid Bodies
        let rb_count = if extra_rb { 2 } else { 1 };
        b.write_i32(rb_count);
        // RB 0
        b.write_text("スカート前1");
        b.write_text("SkirtF1");
        b.write_i16(0); // bone
        b.write_u8(2); // group
        b.write_u16(0xFFFD); // collision mask
        b.write_u8(2); // capsule
        b.write_vec3([0.5, 1.2, 0.0]);
        b.write_vec3([0.0, 5.0, 0.0]);
        b.write_vec3([0.0, 0.0, 0.0]);
        b.write_f32(rb_mass);
        b.write_f32(rb_damping);
        b.write_f32(0.95);
        b.write_f32(0.0);
        b.write_f32(0.5);
        b.write_u8(1); // Dynamic

        if extra_rb {
            b.write_text("スカート前2");
            b.write_text("SkirtF2");
            b.write_i16(1);
            b.write_u8(2);
            b.write_u16(0xFFFD);
            b.write_u8(0); // sphere
            b.write_vec3([0.4, 0.0, 0.0]);
            b.write_vec3([0.0, 4.0, 0.0]);
            b.write_vec3([0.0, 0.0, 0.0]);
            b.write_f32(1.0);
            b.write_f32(0.9);
            b.write_f32(0.9);
            b.write_f32(0.0);
            b.write_f32(0.5);
            b.write_u8(1);
        }

        // Joints: 1 joint if extra_rb else 0
        if extra_rb {
            b.write_i32(1);
            b.write_text("J_スカート1");
            b.write_text("J_Skirt1");
            b.write_u8(0);
            b.write_i8(0);
            b.write_i8(1);
            b.write_vec3([0.0, 4.5, 0.0]);
            b.write_vec3([0.0, 0.0, 0.0]);
            b.write_vec3([0.0, 0.0, 0.0]);
            b.write_vec3([0.0, 0.0, 0.0]);
            b.write_vec3([-0.5, -0.5, -0.5]);
            b.write_vec3([0.5, 0.5, 0.5]);
            b.write_vec3([0.0, 0.0, 0.0]);
            b.write_vec3([10.0, 10.0, 10.0]);
        } else {
            b.write_i32(0);
        }

        b.build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::test_helpers::build_sample_pmx;

    #[test]
    fn parse_synthetic_utf16le_and_utf8_pmx() {
        for utf8 in [false, true] {
            let bytes = build_sample_pmx(
                utf8,
                "安克雷奇_睡衣",
                &[r"tex\Body_Base.png", "./tex\\Face.PNG", r"tex\Body_Base.png"],
                &["センター", "上半身"],
                (0, 1, 0.7),
                1.0,
                0.85,
                true,
            );
            let doc = parse_pmx_bytes(&bytes).expect("should parse valid synthetic PMX");
            let stats = doc.quick_stats();
            assert_eq!(stats.vertex_count, 3);
            assert_eq!(stats.face_count, 1);
            assert_eq!(stats.material_count, 1);
            assert_eq!(stats.bone_count, 2);
            assert_eq!(stats.morph_count, 1);
            assert_eq!(stats.rigid_body_count, 2);
            assert_eq!(stats.joint_count, 1);
            assert_eq!(stats.texture_count, 3);
            assert_eq!(stats.model_name, "安克雷奇_睡衣");

            // Deduplicated & normalized referenced textures
            let refs = doc.referenced_textures();
            assert_eq!(refs, vec!["tex/Body_Base.png", "tex/Face.PNG"]);
        }
    }

    #[test]
    fn diff_pmx_detects_weights_bones_rigid_body_params_and_texture_hashes() {
        let a_bytes = build_sample_pmx(
            false,
            "ModelA",
            &[r"tex\Body.png", r"tex\Old.png"],
            &["センター", "上半身"],
            (0, 1, 0.7),
            1.0,
            0.85,
            false,
        );
        let b_bytes = build_sample_pmx(
            false,
            "ModelB",
            &["tex/Body.png", "tex/New.png"],
            &["センター", "上半身", "スカート_01"],
            (0, 1, 0.4), // weight changed on v0!
            1.5,         // mass changed!
            0.95,        // linearDamping changed!
            true,        // added rigid body + joint!
        );

        let doc_a = parse_pmx_bytes(&a_bytes).unwrap();
        let doc_b = parse_pmx_bytes(&b_bytes).unwrap();

        let mut hashes_a = HashMap::new();
        hashes_a.insert(r"tex\Body.png".to_string(), "hash_v1".to_string());
        let mut hashes_b = HashMap::new();
        hashes_b.insert("tex/Body.png".to_string(), "hash_v2".to_string());

        let diff = diff_pmx_with_texture_hashes(
            &doc_a,
            &doc_b,
            "v1.0",
            "v1.1",
            Some(&hashes_a),
            Some(&hashes_b),
        );

        assert_eq!(diff.vertices.delta, 0);
        assert_eq!(diff.bones.delta, 1);
        assert_eq!(diff.added_bones, vec!["スカート_01"]);
        assert!(diff.removed_bones.is_empty());
        assert_eq!(diff.rigid_bodies.delta, 1);
        assert_eq!(diff.added_rigid_bodies, vec!["スカート前2"]);
        assert_eq!(diff.joints.delta, 1);
        assert_eq!(diff.modified_weight_vertices, 1);
        assert_eq!(diff.added_textures, vec!["tex/New.png"]);
        assert_eq!(diff.removed_textures, vec!["tex/Old.png"]);
        assert_eq!(diff.modified_textures, vec!["tex/Body.png"]);
        assert_eq!(diff.modified_rigid_body_params.len(), 1);
        assert_eq!(diff.modified_rigid_body_params[0].name, "スカート前1");
        let fields: Vec<&str> = diff.modified_rigid_body_params[0]
            .changes
            .iter()
            .map(|c| c.field.as_str())
            .collect();
        assert!(fields.contains(&"mass"));
        assert!(fields.contains(&"linearDamping"));
    }

    #[test]
    fn weight_diff_is_invariant_to_bone_reordering() {
        let a_bytes = build_sample_pmx(
            true,
            "ReorderA",
            &[],
            &["センター", "上半身"],
            (0, 1, 0.6),
            1.0,
            0.9,
            false,
        );
        // Insert a brand-new root bone at index 0, shifting センター -> 1 and 上半身 -> 2
        let mut b = test_helpers::SyntheticPmxBuilder::new(2.0, true, 0);
        b.write_text("ReorderB");
        b.write_text("ReorderB");
        b.write_text("");
        b.write_text("");
        b.write_i32(3);
        // v0: BDEF2 bound to same bone names ("センター"=1, "上半身"=2) with same weight 0.6
        b.write_vec3([0.0, 1.0, 0.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(0.0);
        b.write_f32(0.0);
        b.write_u8(1); // BDEF2
        b.write_i16(1);
        b.write_i16(2);
        b.write_f32(0.6);
        b.write_f32(1.0);
        // v1: BDEF1 bound to "センター"=1
        b.write_vec3([1.0, 0.0, 0.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(1.0);
        b.write_f32(0.0);
        b.write_u8(0);
        b.write_i16(1);
        b.write_f32(1.0);
        // v2: SDEF bound to "センター"=1, "上半身"=2
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_vec3([0.0, 0.0, 1.0]);
        b.write_f32(0.5);
        b.write_f32(1.0);
        b.write_u8(3);
        b.write_i16(1);
        b.write_i16(2);
        b.write_f32(0.5);
        b.write_vec3([0.1, 0.2, 0.3]);
        b.write_vec3([0.0, 0.0, 0.0]);
        b.write_vec3([1.0, 1.0, 1.0]);
        b.write_f32(1.0);

        b.write_i32(0); // faces
        b.write_i32(0); // textures
        b.write_i32(0); // materials
        // Bones: new bone inserted at 0
        b.write_i32(3);
        for (idx, name) in ["全ての親", "センター", "上半身"].iter().enumerate() {
            b.write_text(name);
            b.write_text("");
            b.write_vec3([0.0, idx as f32, 0.0]);
            b.write_i16(if idx == 0 { -1 } else { (idx - 1) as i16 });
            b.write_i32(0);
            b.write_u16(0x001E);
            b.write_vec3([0.0, 1.0, 0.0]);
        }
        b.write_i32(0); // morphs
        b.write_i32(0); // display frames
        b.write_i32(0); // rigid bodies
        b.write_i32(0); // joints

        let doc_a = parse_pmx_bytes(&a_bytes).unwrap();
        let doc_b = parse_pmx_bytes(&b.build()).unwrap();
        let diff = diff_pmx(&doc_a, &doc_b, "A", "B");
        assert_eq!(diff.added_bones, vec!["全ての親"]);
        assert_eq!(diff.modified_weight_vertices, 0);
    }

    #[test]
    fn parse_pmx_21_qdef_ik_bone_and_flip_impulse_morphs() {
        let mut b = test_helpers::SyntheticPmxBuilder::new(2.1, true, 0);
        b.write_text("PMX21_Test");
        b.write_text("PMX21_Test");
        b.write_text("c");
        b.write_text("c");

        // 1 QDEF vertex
        b.write_i32(1);
        b.write_vec3([0.0, 0.0, 0.0]);
        b.write_vec3([0.0, 1.0, 0.0]);
        b.write_f32(0.0);
        b.write_f32(0.0);
        b.write_u8(4); // QDEF
        b.write_i16(0);
        b.write_i16(1);
        b.write_i16(-1);
        b.write_i16(-1);
        b.write_f32(0.75);
        b.write_f32(0.25);
        b.write_f32(0.0);
        b.write_f32(0.0);
        b.write_f32(1.0);

        b.write_i32(0); // faces
        b.write_i32(0); // textures
        b.write_i32(0); // materials

        // 2 Bones: bone 1 exercises ALL flag branches (indexed tail + inherit + fixed axis + local coord + ext parent + IK with limits)
        b.write_i32(2);
        // bone 0
        b.write_text("Root");
        b.write_text("Root");
        b.write_vec3([0.0, 0.0, 0.0]);
        b.write_i16(-1);
        b.write_i32(0);
        b.write_u16(0x001E);
        b.write_vec3([0.0, 1.0, 0.0]);
        // bone 1 (all optional payloads!)
        b.write_text("左足IK");
        b.write_text("LeftLegIK");
        b.write_vec3([0.5, 0.0, 0.0]);
        b.write_i16(0);
        b.write_i32(1);
        b.write_u16(0x0001 | 0x0020 | 0x0100 | 0x0400 | 0x0800 | 0x2000);
        b.write_i16(0); // indexed tail
        b.write_i16(0); // inherit parent
        b.write_f32(0.5); // inherit weight
        b.write_vec3([0.0, 1.0, 0.0]); // fixed axis
        b.write_vec3([1.0, 0.0, 0.0]); // local x
        b.write_vec3([0.0, 0.0, 1.0]); // local z
        b.write_i32(99); // ext parent key
        b.write_i16(0); // IK target
        b.write_i32(40); // IK loops
        b.write_f32(2.0); // IK limit rad
        b.write_i32(1); // 1 IK link
        b.write_i16(0); // link bone
        b.write_u8(1); // has limits
        b.write_vec3([-3.14, 0.0, 0.0]);
        b.write_vec3([-0.01, 0.0, 0.0]);

        // 2 Morphs: Flip (9) + Impulse (10)
        b.write_i32(2);
        b.write_text("FlipMorph");
        b.write_text("FlipMorph");
        b.write_u8(4);
        b.write_u8(9); // Flip
        b.write_i32(1);
        b.write_i8(0);
        b.write_f32(1.0);

        b.write_text("ImpulseMorph");
        b.write_text("ImpulseMorph");
        b.write_u8(4);
        b.write_u8(10); // Impulse
        b.write_i32(1);
        b.write_i8(0);
        b.write_u8(1);
        b.write_vec3([0.0, 1.0, 0.0]);
        b.write_vec3([0.0, 0.0, 0.0]);

        b.write_i32(0); // display frames
        b.write_i32(0); // rigid bodies
        b.write_i32(0); // joints
        b.write_i32(0); // PMX 2.1 soft bodies

        let bytes = b.build();
        let doc = parse_pmx_bytes(&bytes).expect("should parse PMX 2.1");
        let summary = parse_pmx_summary_bytes(&bytes).expect("should summarize PMX 2.1");
        assert_eq!(doc.quick_stats(), summary.stats);
        assert_eq!(doc.vertices[0].weight.weight_type, PmxWeightType::Qdef);
        assert_eq!(doc.bones.len(), 2);
        assert_eq!(doc.morphs[0].morph_type, PmxMorphType::Flip);
        assert_eq!(doc.morphs[1].morph_type, PmxMorphType::Impulse);
    }

    #[test]
    fn read_only_integration_parse_real_pmx_in_workspace() {
        let root = Path::new(r"f:\blender");
        if !root.exists() {
            return;
        }
        // Find first real .pmx file (skipping model-manager and temp dirs)
        let mut found = None;
        for entry in walkdir::WalkDir::new(root)
            .max_depth(4)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("pmx"))
                    .unwrap_or(false)
            {
                found = Some(p.to_path_buf());
                break;
            }
        }
        if let Some(pmx_path) = found {
            let doc = parse_pmx_file(&pmx_path)
                .unwrap_or_else(|e| panic!("Failed to parse real PMX {}: {e}", pmx_path.display()));
            let summary = parse_pmx_summary_file(&pmx_path).unwrap_or_else(|e| {
                panic!(
                    "Failed to parse real PMX summary {}: {e}",
                    pmx_path.display()
                )
            });
            let stats = doc.quick_stats();
            assert_eq!(stats, summary.stats);
            assert_eq!(doc.referenced_textures(), summary.referenced_textures);
            assert!(
                stats.vertex_count > 0 && stats.bone_count > 0,
                "Expected non-empty real PMX stats for {}: {:?}",
                pmx_path.display(),
                stats
            );
        }

        // Also explicitly verify a 4-byte vertex index (>65,535 verts) PMX and real-world diff if present
        let high_vert_pmx =
            Path::new(r"f:\blender\安克雷奇_正式版1\01_PMX\04_Sleep\AC_Sleep_v1.pmx");
        if high_vert_pmx.is_file() {
            let doc = parse_pmx_file(high_vert_pmx)
                .expect("should parse >65k vertex 4-byte-index PMX");
            let summary = parse_pmx_summary_file(high_vert_pmx)
                .expect("should summarize >65k vertex PMX");
            assert_eq!(doc.quick_stats(), summary.stats);
            assert_eq!(doc.header.vertex_index_size, 4);
            assert!(doc.vertices.len() > 65_535);
        }

        let body_v1 = Path::new(r"f:\blender\00_安克雷奇_高模\01_素体_带原头\Anchorage_Body.pmx");
        let body_v8 =
            Path::new(r"f:\blender\00_安克雷奇_高模\01_素体_带原头\Anchorage_Body_v8.pmx");
        if body_v1.is_file() && body_v8.is_file() {
            let d1 = parse_pmx_file(body_v1).expect("parse Anchorage_Body.pmx");
            let d8 = parse_pmx_file(body_v8).expect("parse Anchorage_Body_v8.pmx");
            let report = diff_pmx(&d1, &d8, "Anchorage_Body", "Anchorage_Body_v8");
            assert_eq!(report.vertices.before, d1.vertices.len());
            assert_eq!(report.vertices.after, d8.vertices.len());
            assert_eq!(report.bones.before, d1.bones.len());
            assert_eq!(report.bones.after, d8.bones.len());
        }
    }
}
