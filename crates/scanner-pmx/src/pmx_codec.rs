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

#[derive(Debug, Clone)]
pub struct PmxAssemblyInput {
    pub label: String,
    pub doc: FullPmxDocument,
    /// Optional normalized relative texture path -> BLAKE3 hash for collision detection.
    pub texture_hashes: HashMap<String, String>,
    /// Optional base material indices to exclude when merging this addon (e.g. replacing a base slot).
    pub strip_base_materials: Vec<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxAssemblyOptions {
    /// When false (default), same-path different-content texture collisions return an error.
    /// When true, colliding addon textures are rewritten to `parts/<label>/<orig>` and logged in `texture_rewrites`.
    pub allow_texture_rewrite: bool,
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
}

#[derive(Debug, Clone)]
pub struct PmxAssemblyResult {
    pub pmx_bytes: Vec<u8>,
    pub pmx_blake3: String,
    pub stats: PmxQuickStats,
    pub referenced_textures: Vec<String>,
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

/// L2 Standalone PMX Part Extractor: extracts the selected material indices into a self-contained,
/// validated `.pmx` with tightly remapped vertices, faces, textures, bones (with transitive parents/IK),
/// morphs, display frames, rigid bodies, and joints, guaranteeing 0 orphan vertices and 0 OOB indices.
pub fn extract_pmx_part(
    doc: &FullPmxDocument,
    material_indices: &[usize],
    part_name: &str,
) -> Result<PmxPartExtractResult> {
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
    let mut new_vertices: Vec<FullPmxVertex> = Vec::new();
    let mut new_indices: Vec<u32> = Vec::new();
    let mut old_to_new_mat: HashMap<usize, i32> = HashMap::new();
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
                new_vertices.push(doc.vertices[old_v as usize].clone());
                id
            });
            new_indices.push(nv);
            mat_face_idx_count += 1;
        }

        let mut mat = doc.materials[mi].clone();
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
    let mut new_bones: Vec<FullPmxBone> = Vec::with_capacity(needed_bones.len());
    for old_bi in &needed_bones {
        old_to_new_bone.insert(*old_bi as i32, new_bones.len() as i32);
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

    for v in &mut new_vertices {
        let slots = weight_slot_count(v.weight.weight_type);
        for s in 0..slots {
            if v.weight.bones[s] >= 0 {
                let mapped = remap_bone(v.weight.bones[s]);
                v.weight.bones[s] = if mapped >= 0 { mapped } else { 0 };
            }
        }
    }

    // 3. Retain rigid bodies bound to retained bones + joints connecting two retained rigid bodies
    let mut old_to_new_rb: HashMap<i32, i32> = HashMap::new();
    let mut new_rigid_bodies: Vec<PmxRigidBody> = Vec::new();
    for (old_ri, rb) in doc.rigid_bodies.iter().enumerate() {
        if rb.bone_index >= 0 && old_to_new_bone.contains_key(&rb.bone_index) {
            let mut cloned = rb.clone();
            cloned.bone_index = remap_bone(cloned.bone_index);
            old_to_new_rb.insert(old_ri as i32, new_rigid_bodies.len() as i32);
            new_rigid_bodies.push(cloned);
        }
    }

    let mut new_joints: Vec<PmxJoint> = Vec::new();
    for j in &doc.joints {
        if let (Some(&na), Some(&nb)) = (
            old_to_new_rb.get(&j.rigid_body_a),
            old_to_new_rb.get(&j.rigid_body_b),
        ) {
            let mut cloned = j.clone();
            cloned.rigid_body_a = na;
            cloned.rigid_body_b = nb;
            new_joints.push(cloned);
        }
    }

    // 4. Filter & remap morphs (first non-group morphs, then group/flip morphs referencing retained morphs)
    let mut old_to_new_morph: HashMap<i32, i32> = HashMap::new();
    let mut new_morphs: Vec<FullPmxMorph> = Vec::new();
    let mut deferred_group_morphs: Vec<(usize, &FullPmxMorph)> = Vec::new();

    for (old_mi, mo) in doc.morphs.iter().enumerate() {
        let mapped_offsets = match &mo.offsets {
            FullPmxMorphOffsets::Vertex(list) => {
                let filtered: Vec<VertexMorphOffset> = list
                    .iter()
                    .filter_map(|o| {
                        old_to_new_vert.get(&o.vertex_index).map(|&nv| VertexMorphOffset {
                            vertex_index: nv,
                            translation: o.translation,
                        })
                    })
                    .collect();
                if filtered.is_empty() {
                    None
                } else {
                    Some(FullPmxMorphOffsets::Vertex(filtered))
                }
            }
            FullPmxMorphOffsets::Uv(list) => {
                let filtered: Vec<UvMorphOffset> = list
                    .iter()
                    .filter_map(|o| {
                        old_to_new_vert.get(&o.vertex_index).map(|&nv| UvMorphOffset {
                            vertex_index: nv,
                            floats: o.floats,
                        })
                    })
                    .collect();
                if filtered.is_empty() {
                    None
                } else {
                    Some(FullPmxMorphOffsets::Uv(filtered))
                }
            }
            FullPmxMorphOffsets::Bone(list) => {
                let filtered: Vec<BoneMorphOffset> = list
                    .iter()
                    .filter_map(|o| {
                        old_to_new_bone.get(&o.bone_index).map(|&nb| BoneMorphOffset {
                            bone_index: nb,
                            translation: o.translation,
                            rotation: o.rotation,
                        })
                    })
                    .collect();
                if filtered.is_empty() {
                    None
                } else {
                    Some(FullPmxMorphOffsets::Bone(filtered))
                }
            }
            FullPmxMorphOffsets::Material(list) => {
                let filtered: Vec<MaterialMorphOffset> = list
                    .iter()
                    .filter_map(|o| {
                        if o.material_index == -1 {
                            Some(o.clone())
                        } else {
                            old_to_new_mat.get(&(o.material_index as usize)).map(|&nm| {
                                let mut c = o.clone();
                                c.material_index = nm;
                                c
                            })
                        }
                    })
                    .collect();
                if filtered.is_empty() {
                    None
                } else {
                    Some(FullPmxMorphOffsets::Material(filtered))
                }
            }
            FullPmxMorphOffsets::Impulse(list) => {
                let filtered: Vec<ImpulseMorphOffset> = list
                    .iter()
                    .filter_map(|o| {
                        old_to_new_rb.get(&o.rigid_body_index).map(|&nr| ImpulseMorphOffset {
                            rigid_body_index: nr,
                            is_local: o.is_local,
                            velocity: o.velocity,
                            torque: o.torque,
                        })
                    })
                    .collect();
                if filtered.is_empty() {
                    None
                } else {
                    Some(FullPmxMorphOffsets::Impulse(filtered))
                }
            }
            FullPmxMorphOffsets::Group(_) | FullPmxMorphOffsets::Flip(_) => {
                deferred_group_morphs.push((old_mi, mo));
                None
            }
        };

        if let Some(offsets) = mapped_offsets {
            old_to_new_morph.insert(old_mi as i32, new_morphs.len() as i32);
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
        let filtered: Vec<GroupMorphOffset> = list
            .iter()
            .filter_map(|o| {
                old_to_new_morph.get(&o.morph_index).map(|&nm| GroupMorphOffset {
                    morph_index: nm,
                    weight: o.weight,
                })
            })
            .collect();
        if !filtered.is_empty() {
            old_to_new_morph.insert(old_mi as i32, new_morphs.len() as i32);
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

    Ok(PmxPartExtractResult {
        pmx_bytes,
        pmx_blake3,
        stats,
        referenced_textures,
        report,
    })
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

/// L3 PMX Assembler: merges a base body PMX with one or more locked addon PMX parts,
/// performing bone-name union/remapping, texture merging & collision checking/rewriting,
/// morph/rigid-body/joint remapping, full index/geometry verification, and lossless re-parse check.
pub fn assemble_pmx_parts_with_options(
    base_body: &FullPmxDocument,
    base_texture_hashes: &HashMap<String, String>,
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

    let base_integrity = verify_full_pmx(base_body);
    let mut warnings = Vec::new();
    let mut texture_collisions: Vec<TextureCollision> = Vec::new();
    let mut texture_rewrites: Vec<TexturePathRewrite> = Vec::new();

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

    let mut merged_indices: Vec<u32> = Vec::new();
    let mut merged_materials: Vec<PmxMaterial> = Vec::new();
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
        let a = &addon.doc;
        let addon_hashes_ci = build_ci_map(&addon.texture_hashes);

        // 1. Texture table merge + collision detection / optional rewrite
        let mut addon_tex_map: Vec<i32> = vec![-1; a.textures.len()];
        for (ti, raw_t) in a.textures.iter().enumerate() {
            let norm = normalize_pmx_rel_path(raw_t);
            let key = norm.to_lowercase();
            let addon_hash = addon_hashes_ci.get(&key).cloned();

            if let Some((existing_idx, existing_src, existing_hash)) = tex_registry.get(&key).cloned()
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
                    if options.allow_texture_rewrite {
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
                    tex_registry.insert(key, (new_idx, addon.label.clone(), addon_hash));
                }
                addon_tex_map[ti] = new_idx;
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
            for &vi in slice {
                merged_indices.push(vert_base + vi);
            }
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
                merged_frames.push(FullPmxDisplayFrame {
                    name_jp: format!("{}_{}", addon.label, df.name_jp),
                    name_en: format!("{}_{}", addon.label, df.name_en),
                    special_flag: 0,
                    elements,
                });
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
        model_info: PmxModelInfo {
            name_jp: output_name.to_string(),
            name_en: output_name.to_string(),
            comment_jp: format!(
                "Assembled L3 PMX '{}' from base '{}' + {} part(s)",
                output_name,
                display_name(&base_body.model_info.name_jp, &base_body.model_info.name_en),
                addons.len()
            ),
            comment_en: format!("Assembled L3 PMX '{output_name}'"),
        },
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
    };

    Ok(PmxAssemblyResult {
        pmx_bytes,
        pmx_blake3,
        stats,
        referenced_textures,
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
        };

        // Default strict mode rejects PATH_COLLISION
        let err = assemble_pmx_parts_with_options(
            &base,
            &base_hashes,
            &[addon.clone()],
            "MergedStrict",
            &PmxAssemblyOptions {
                allow_texture_rewrite: false,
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
}
