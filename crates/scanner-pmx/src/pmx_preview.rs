use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::pmx::{normalize_pmx_rel_path, PmxPhysicsMode, PmxRigidBodyShape, PmxWeight, PmxWeightType};
use crate::pmx_codec::{parse_full_pmx_bytes, parse_full_pmx_file, FullPmxDocument};

pub const PREVIEW_3D_DISCLAIMER: &str =
    "WebGL 3D preview approximates MMD textures, Toon, SPA/SPH sphere maps, and edge outlines; advanced MME shaders, drivers, and dynamic physics require independent verification in MMD/PmxEditor.";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewMeshOptions {
    pub include_skeleton: bool,
    pub include_rigid_bodies: bool,
}

impl Default for PreviewMeshOptions {
    fn default() -> Self {
        Self {
            include_skeleton: true,
            include_rigid_bodies: true,
        }
    }
}

/// Material & geometry slice for a single PMX material submesh.
///
/// Coordinate system note: `PmxPreviewPayload` outputs raw PMX DirectX Left-Handed coordinates
/// (`-Z` front, clockwise triangle winding) untouched across positions, normals, indices,
/// skeleton bone segments, and rigid bodies so downstream Three.js renderers can apply one
/// single consistent LH -> RH conversion (`z = -z`, `nz = -nz`, swap winding `(i0, i2, i1)`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSubmesh {
    pub material_index: usize,
    pub name: String,
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub specular_power: f32,
    pub ambient: [f32; 3],
    /// Material draw flag bit 4 (`0x10`): whether MMD edge outline is enabled.
    pub edge_enabled: bool,
    pub edge_color: [f32; 4],
    pub edge_scale: f32,
    /// Material draw flag bit 0 (`0x01`): double-sided rendering (no back-face culling).
    pub double_sided: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sphere_texture_path: Option<String>,
    /// `0 = none`, `1 = multiply (.sph)`, `2 = add (.spa)`, `3 = sub-texture`.
    pub sphere_mode: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toon_texture_path: Option<String>,
    /// `true` when PMX material `toon_flag == 1` (built-in shared `toon01.bmp..toon10.bmp`).
    pub is_shared_toon: bool,
    /// Shared toon index (`0..=9`) when `is_shared_toon == true`, otherwise `-1`.
    pub shared_toon_index: i32,
    pub indices: Vec<u32>,
    pub face_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBoneSegment {
    pub bone_index: usize,
    pub name: String,
    pub parent_index: i32,
    pub start: [f32; 3],
    pub end: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRigidBody {
    pub index: usize,
    pub name: String,
    pub bone_index: i32,
    pub group: u8,
    pub shape: String,
    pub size: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub physics_mode: String,
}

/// Three.js-ready 3D preview payload extracted directly from a PMX 2.0/2.1 document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxPreviewPayload {
    pub model_name: String,
    pub vertex_count: usize,
    pub face_count: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub bounds_center: [f32; 3],
    pub bounds_radius: f32,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub submeshes: Vec<PreviewSubmesh>,
    pub skeleton: Vec<PreviewBoneSegment>,
    pub rigid_bodies: Vec<PreviewRigidBody>,
    pub disclaimer: String,
}

/// Per-vertex difference heatmap between two PMX documents.
/// Strictly checks vertex count AND triangle index topology first; when mismatched,
/// returns `topologyMatched = false` with an explicit `reason` and empty `mask`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VertexDiffMask {
    pub topology_matched: bool,
    pub vertex_count_from: usize,
    pub vertex_count_to: usize,
    pub face_count_from: usize,
    pub face_count_to: usize,
    pub coverage_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub unchanged_count: usize,
    pub weight_changed_count: usize,
    pub position_changed_count: usize,
    /// Per-vertex intensity code: `0 = unchanged`, `1 = weight_changed`, `2 = position_changed`.
    pub mask: Vec<u8>,
}

pub fn extract_pmx_preview_file(
    path: &Path,
    options: &PreviewMeshOptions,
) -> Result<PmxPreviewPayload> {
    let doc = parse_full_pmx_file(path)?;
    Ok(extract_pmx_preview_mesh(&doc, options))
}

pub fn extract_pmx_preview_bytes(
    data: &[u8],
    options: &PreviewMeshOptions,
) -> Result<PmxPreviewPayload> {
    let doc = parse_full_pmx_bytes(data)?;
    Ok(extract_pmx_preview_mesh(&doc, options))
}

/// Extracts Three.js-ready flat buffers (positions, normals, UVs), full MMD material submeshes,
/// skeleton bone lines, and rigid body collider transforms from a `FullPmxDocument`.
///
/// All spatial coordinates (`positions`, `normals`, triangle `indices`, `skeleton` endpoints,
/// `rigid_bodies` positions/rotations) are emitted in raw PMX Left-Handed DirectX space (`-Z` front,
/// clockwise winding) without partial flipping, so consumers can perform a single unified LH->RH
/// conversion across geometry, skeleton, and colliders.
pub fn extract_pmx_preview_mesh(
    doc: &FullPmxDocument,
    options: &PreviewMeshOptions,
) -> PmxPreviewPayload {
    let v_count = doc.vertices.len();
    let mut positions = Vec::with_capacity(v_count * 3);
    let mut normals = Vec::with_capacity(v_count * 3);
    let mut uvs = Vec::with_capacity(v_count * 2);

    let mut bmin = [f32::INFINITY; 3];
    let mut bmax = [f32::NEG_INFINITY; 3];

    for v in &doc.vertices {
        for axis in 0..3 {
            let p = v.position[axis];
            if p.is_finite() {
                if p < bmin[axis] {
                    bmin[axis] = p;
                }
                if p > bmax[axis] {
                    bmax[axis] = p;
                }
            }
        }
        positions.extend_from_slice(&v.position);
        normals.extend_from_slice(&v.normal);
        uvs.extend_from_slice(&v.uv);
    }

    if !bmin[0].is_finite() {
        bmin = [0.0; 3];
        bmax = [0.0; 3];
    }
    let bounds_center = [
        0.5 * (bmin[0] + bmax[0]),
        0.5 * (bmin[1] + bmax[1]),
        0.5 * (bmin[2] + bmax[2]),
    ];
    let dx = bmax[0] - bmin[0];
    let dy = bmax[1] - bmin[1];
    let dz = bmax[2] - bmin[2];
    let bounds_radius = 0.5 * (dx * dx + dy * dy + dz * dz).sqrt();

    let resolve_tex = |idx: i32| -> Option<String> {
        if idx >= 0 {
            doc.textures
                .get(idx as usize)
                .map(|raw| normalize_pmx_rel_path(raw))
                .filter(|p| !p.is_empty())
        } else {
            None
        }
    };

    let mat_ranges = doc.material_index_ranges();
    let mut submeshes = Vec::with_capacity(doc.materials.len());
    for (mi, mat) in doc.materials.iter().enumerate() {
        let (s, e) = mat_ranges[mi];
        let indices = doc.indices[s..e].to_vec();
        let face_count = indices.len() / 3;
        let texture_path = resolve_tex(mat.texture_index);
        let sphere_texture_path = resolve_tex(mat.sphere_texture_index);
        let (toon_texture_path, shared_toon_index) = if mat.toon_is_internal {
            (None, mat.toon_index)
        } else {
            (resolve_tex(mat.toon_index), -1)
        };
        submeshes.push(PreviewSubmesh {
            material_index: mi,
            name: display_name(&mat.name_jp, &mat.name_en),
            diffuse: mat.diffuse,
            specular: mat.specular,
            specular_power: mat.specular_strength,
            ambient: mat.ambient,
            edge_enabled: (mat.draw_flags & 0x10) != 0,
            edge_color: mat.edge_color,
            edge_scale: mat.edge_scale,
            double_sided: (mat.draw_flags & 0x01) != 0,
            texture_path,
            sphere_texture_path,
            sphere_mode: mat.sphere_mode,
            toon_texture_path,
            is_shared_toon: mat.toon_is_internal,
            shared_toon_index,
            indices,
            face_count,
        });
    }

    let skeleton = if options.include_skeleton {
        let mut segs = Vec::with_capacity(doc.bones.len());
        for (bi, b) in doc.bones.iter().enumerate() {
            let name = display_name(&b.name_jp, &b.name_en);
            if b.parent_index >= 0 {
                if let Some(parent) = doc.bones.get(b.parent_index as usize) {
                    segs.push(PreviewBoneSegment {
                        bone_index: bi,
                        name,
                        parent_index: b.parent_index,
                        start: parent.position,
                        end: b.position,
                    });
                    continue;
                }
            }
            // Root bone: draw from bone position to its tail bone/offset if non-zero
            let end = if let Some(ti) = b.tail_bone_index {
                doc.bones
                    .get(ti as usize)
                    .map(|tb| tb.position)
                    .unwrap_or(b.position)
            } else if let Some(off) = b.tail_offset {
                [
                    b.position[0] + off[0],
                    b.position[1] + off[1],
                    b.position[2] + off[2],
                ]
            } else {
                b.position
            };
            segs.push(PreviewBoneSegment {
                bone_index: bi,
                name,
                parent_index: b.parent_index,
                start: b.position,
                end,
            });
        }
        segs
    } else {
        Vec::new()
    };

    let rigid_bodies = if options.include_rigid_bodies {
        doc.rigid_bodies
            .iter()
            .enumerate()
            .map(|(ri, rb)| PreviewRigidBody {
                index: ri,
                name: display_name(&rb.name_jp, &rb.name_en),
                bone_index: rb.bone_index,
                group: rb.group,
                shape: match rb.shape {
                    PmxRigidBodyShape::Sphere => "sphere".to_string(),
                    PmxRigidBodyShape::Box => "box".to_string(),
                    PmxRigidBodyShape::Capsule => "capsule".to_string(),
                    PmxRigidBodyShape::Unknown(v) => format!("unknown({v})"),
                },
                size: rb.size,
                position: rb.position,
                rotation: rb.rotation,
                physics_mode: match rb.physics_mode {
                    PmxPhysicsMode::FollowBone => "followBone".to_string(),
                    PmxPhysicsMode::Dynamic => "dynamic".to_string(),
                    PmxPhysicsMode::PhysicsPlusBone => "physicsPlusBone".to_string(),
                    PmxPhysicsMode::Unknown(v) => format!("unknown({v})"),
                },
            })
            .collect()
    } else {
        Vec::new()
    };

    PmxPreviewPayload {
        model_name: display_name(&doc.model_info.name_jp, &doc.model_info.name_en),
        vertex_count: v_count,
        face_count: doc.indices.len() / 3,
        bounds_min: bmin,
        bounds_max: bmax,
        bounds_center,
        bounds_radius,
        positions,
        normals,
        uvs,
        submeshes,
        skeleton,
        rigid_bodies,
        disclaimer: PREVIEW_3D_DISCLAIMER.to_string(),
    }
}

pub fn compute_vertex_diff_mask_bytes(from_bytes: &[u8], to_bytes: &[u8]) -> Result<VertexDiffMask> {
    let from = parse_full_pmx_bytes(from_bytes)?;
    let to = parse_full_pmx_bytes(to_bytes)?;
    Ok(compute_vertex_diff_mask(&from, &to))
}

/// Computes a per-vertex change intensity mask (`0 = unchanged`, `1 = weight_changed`,
/// `2 = position_changed`) ONLY when exact vertex count AND triangle index topology match.
pub fn compute_vertex_diff_mask(from: &FullPmxDocument, to: &FullPmxDocument) -> VertexDiffMask {
    let vf = from.vertices.len();
    let vt = to.vertices.len();
    let ff = from.indices.len() / 3;
    let ft = to.indices.len() / 3;

    if vf != vt {
        let min_v = vf.min(vt) as f64;
        let max_v = vf.max(vt).max(1) as f64;
        return VertexDiffMask {
            topology_matched: false,
            vertex_count_from: vf,
            vertex_count_to: vt,
            face_count_from: ff,
            face_count_to: ft,
            coverage_pct: ((min_v / max_v) * 1000.0).round() / 10.0,
            reason: Some(format!(
                "Vertex count mismatch ({vf} vs {vt}); per-vertex heatmap disabled — use structural diff instead"
            )),
            unchanged_count: 0,
            weight_changed_count: 0,
            position_changed_count: 0,
            mask: Vec::new(),
        };
    }

    if from.indices != to.indices {
        let matching_indices = from
            .indices
            .iter()
            .zip(to.indices.iter())
            .filter(|(a, b)| a == b)
            .count();
        let denom = from.indices.len().max(to.indices.len()).max(1) as f64;
        return VertexDiffMask {
            topology_matched: false,
            vertex_count_from: vf,
            vertex_count_to: vt,
            face_count_from: ff,
            face_count_to: ft,
            coverage_pct: ((matching_indices as f64 / denom) * 1000.0).round() / 10.0,
            reason: Some(format!(
                "Triangle face topology differs (faces {ff} vs {ft}); per-vertex heatmap disabled"
            )),
            unchanged_count: 0,
            weight_changed_count: 0,
            position_changed_count: 0,
            mask: Vec::new(),
        };
    }

    // Build bone-name ID tables so bone reordering does not flag false weight differences
    let mut name_to_id: HashMap<String, u32> = HashMap::new();
    let mut next_id = 1u32;
    let mut map_bones = |bones: &[crate::pmx_codec::FullPmxBone]| -> Vec<u32> {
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

    let mut mask = Vec::with_capacity(vf);
    let mut unchanged_count = 0usize;
    let mut weight_changed_count = 0usize;
    let mut position_changed_count = 0usize;

    for i in 0..vf {
        let a = &from.vertices[i];
        let b = &to.vertices[i];
        let pos_changed = (a.position[0] - b.position[0]).abs() > 1e-4
            || (a.position[1] - b.position[1]).abs() > 1e-4
            || (a.position[2] - b.position[2]).abs() > 1e-4;
        if pos_changed {
            mask.push(2);
            position_changed_count += 1;
        } else if !weights_eq(&a.weight, &from_bone_ids, &b.weight, &to_bone_ids) {
            mask.push(1);
            weight_changed_count += 1;
        } else {
            mask.push(0);
            unchanged_count += 1;
        }
    }

    VertexDiffMask {
        topology_matched: true,
        vertex_count_from: vf,
        vertex_count_to: vt,
        face_count_from: ff,
        face_count_to: ft,
        coverage_pct: 100.0,
        reason: None,
        unchanged_count,
        weight_changed_count,
        position_changed_count,
        mask,
    }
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
        let bi = w.bones[s];
        if bi < 0 || weight.abs() <= 1e-5 {
            continue;
        }
        let bid = bone_ids
            .get(bi as usize)
            .copied()
            .unwrap_or(u32::MAX - (bi as u32).min(1_000_000));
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
    for i in 1..len {
        let mut j = i;
        while j > 0 && pairs[j - 1].0 > pairs[j].0 {
            pairs.swap(j - 1, j);
            j -= 1;
        }
    }
    (pairs, len)
}

fn weights_eq(w1: &PmxWeight, b1: &[u32], w2: &PmxWeight, b2: &[u32]) -> bool {
    if w1.weight_type != w2.weight_type {
        return false;
    }
    let (p1, l1) = canonicalize_weight(w1, b1);
    let (p2, l2) = canonicalize_weight(w2, b2);
    if l1 != l2 {
        return false;
    }
    for i in 0..l1 {
        if p1[i].0 != p2[i].0 || (p1[i].1 - p2[i].1).abs() > 1e-4 {
            return false;
        }
    }
    true
}

fn display_name(jp: &str, en: &str) -> String {
    let j = jp.trim();
    if !j.is_empty() {
        j.to_string()
    } else {
        en.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pmx::test_helpers::build_sample_pmx;

    #[test]
    fn preview_mesh_and_vertex_diff_mask_matched_and_mismatched_topology() {
        let a_bytes = build_sample_pmx(
            false,
            "PreviewA",
            &[r"tex\Body.png"],
            &["センター", "上半身"],
            (0, 1, 0.7),
            1.0,
            0.9,
            true,
        );
        let mut doc_a = parse_full_pmx_bytes(&a_bytes).unwrap();
        let mut doc_b = doc_a.clone();

        // Change weight on v0 and move position on v1; leave v2 unchanged
        doc_b.vertices[0].weight.weights = [0.3, 0.7, 0.0, 0.0];
        doc_b.vertices[1].position[0] += 0.25;

        let preview = extract_pmx_preview_mesh(&doc_a, &PreviewMeshOptions::default());
        assert_eq!(preview.vertex_count, 3);
        assert_eq!(preview.face_count, 1);
        assert_eq!(preview.positions.len(), 9);
        assert_eq!(preview.normals.len(), 9);
        assert_eq!(preview.uvs.len(), 6);
        assert_eq!(preview.submeshes.len(), 1);
        let sm = &preview.submeshes[0];
        assert_eq!(sm.texture_path.as_deref(), Some("tex/Body.png"));
        assert_eq!(sm.specular, [0.2, 0.2, 0.2]);
        assert!((sm.specular_power - 5.0).abs() < 1e-6);
        assert_eq!(sm.ambient, [0.5, 0.5, 0.5]);
        assert!(!sm.edge_enabled); // draw_flags 0x0F has bit 4 clear
        assert!(sm.double_sided); // bit 0 set
        assert_eq!(sm.edge_color, [0.0, 0.0, 0.0, 1.0]);
        assert!((sm.edge_scale - 1.0).abs() < 1e-6);
        assert_eq!(sm.sphere_texture_path, None);
        assert_eq!(sm.sphere_mode, 0);
        assert_eq!(sm.toon_texture_path, None);
        assert!(sm.is_shared_toon);
        assert_eq!(sm.shared_toon_index, 0);
        assert_eq!(preview.skeleton.len(), 2);
        assert_eq!(preview.rigid_bodies.len(), 2);

        // Verify custom toon texture, sphere map (.spa), and edge outline bit 0x10
        let mut doc_mmd = doc_a.clone();
        doc_mmd.textures.push(r"Cel\hair_spa.spa".to_string());
        doc_mmd.textures.push(r"Cel\skin_toon.bmp".to_string());
        let mat0 = &mut doc_mmd.materials[0];
        mat0.draw_flags |= 0x10;
        mat0.edge_color = [0.25, 0.1, 0.1, 1.0];
        mat0.edge_scale = 0.75;
        mat0.sphere_texture_index = 1;
        mat0.sphere_mode = 2; // add (.spa)
        mat0.toon_is_internal = false;
        mat0.toon_index = 2;

        let mmd_preview = extract_pmx_preview_mesh(&doc_mmd, &PreviewMeshOptions::default());
        let msm = &mmd_preview.submeshes[0];
        assert!(msm.edge_enabled);
        assert_eq!(msm.edge_color, [0.25, 0.1, 0.1, 1.0]);
        assert!((msm.edge_scale - 0.75).abs() < 1e-6);
        assert_eq!(msm.sphere_texture_path.as_deref(), Some("Cel/hair_spa.spa"));
        assert_eq!(msm.sphere_mode, 2);
        assert_eq!(msm.toon_texture_path.as_deref(), Some("Cel/skin_toon.bmp"));
        assert!(!msm.is_shared_toon);
        assert_eq!(msm.shared_toon_index, -1);

        // Verify exact camelCase JSON contract
        let json = serde_json::to_value(msm).unwrap();
        assert!(json.get("specular").is_some());
        assert!(json.get("specularPower").is_some());
        assert!(json.get("ambient").is_some());
        assert!(json.get("edgeEnabled").is_some());
        assert!(json.get("edgeColor").is_some());
        assert!(json.get("edgeScale").is_some());
        assert!(json.get("doubleSided").is_some());
        assert!(json.get("texturePath").is_some());
        assert!(json.get("sphereTexturePath").is_some());
        assert!(json.get("sphereMode").is_some());
        assert!(json.get("toonTexturePath").is_some());
        assert!(json.get("isSharedToon").is_some());
        assert!(json.get("sharedToonIndex").is_some());

        let diff_ok = compute_vertex_diff_mask(&doc_a, &doc_b);
        assert!(diff_ok.topology_matched);
        assert_eq!(diff_ok.mask, vec![1, 2, 0]);
        assert_eq!(diff_ok.weight_changed_count, 1);
        assert_eq!(diff_ok.position_changed_count, 1);
        assert_eq!(diff_ok.unchanged_count, 1);

        // Alter vertex count -> topology_matched MUST be false and mask empty!
        doc_a.vertices.pop();
        let diff_mismatch = compute_vertex_diff_mask(&doc_a, &doc_b);
        assert!(!diff_mismatch.topology_matched);
        assert!(diff_mismatch.mask.is_empty());
        assert!(diff_mismatch.reason.is_some());
    }

    #[test]
    fn real_workspace_preview_and_topology_mismatch_guard() {
        let body_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\01_Body\Anchorage_Body_v1.pmx");
        let full_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\02_Full\Anchorage_Full_v1.pmx");
        let fixed_path =
            Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\02_Full\Anchorage_PE_Fixed_v1.pmx");
        if !body_path.is_file() || !full_path.is_file() || !fixed_path.is_file() {
            return;
        }

        let body = parse_full_pmx_file(body_path).unwrap();
        let full = parse_full_pmx_file(full_path).unwrap();
        let fixed = parse_full_pmx_file(fixed_path).unwrap();

        let payload = extract_pmx_preview_mesh(&body, &PreviewMeshOptions::default());
        assert_eq!(payload.vertex_count, 39_409);
        assert_eq!(payload.face_count, 65_617);
        assert_eq!(payload.submeshes.len(), 22);
        assert_eq!(payload.skeleton.len(), 199);
        assert_eq!(payload.rigid_bodies.len(), 94);

        // Body vs Full -> mismatched topology!
        let mismatch = compute_vertex_diff_mask(&body, &full);
        assert!(!mismatch.topology_matched);
        assert!(mismatch.mask.is_empty());

        // Full vs PE_Fixed (same 48,384 vertices & topology!) -> topologyMatched = true!
        let matched = compute_vertex_diff_mask(&full, &fixed);
        assert!(matched.topology_matched);
        assert_eq!(matched.mask.len(), 48_384);

        // Real Toon/SPA model check (08_Moon_33 has Cel/ toon & spa maps!)
        let moon33_path =
            Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\08_Moon_33\Anchorage_Moon_33_v1.pmx");
        if moon33_path.is_file() {
            let m33 = parse_full_pmx_file(moon33_path).unwrap();
            let p33 = extract_pmx_preview_mesh(&m33, &PreviewMeshOptions::default());
            assert!(p33.submeshes.iter().any(|s| s.texture_path.is_some()));
            assert!(
                p33.submeshes.iter().any(|s| s.toon_texture_path.is_some() || s.sphere_texture_path.is_some()),
                "Expected real 08_Moon_33 model to expose custom toon/sphere texture paths"
            );
        }
    }
}
