use crate::python_bridge::run_python_export_glb;
use crate::service::ApiError;
use scanner_pmx::pmx_codec::{parse_full_pmx_bytes, FullPmxDocument};
use scanner_pmx::pmx_preview::{
    compute_vertex_diff_mask, extract_pmx_preview_mesh, PreviewMeshOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use tempfile::TempDir;
use vault_core::{AppSettings, FileRole, VaultEngine, VersionFile};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dQuery {
    pub file_id: Option<String>,
    pub compare_commit_id: Option<String>,
    pub compare_file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dSubmeshDto {
    pub material_index: usize,
    pub material_name: String,
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub specular_power: f32,
    pub ambient: [f32; 3],
    pub edge_enabled: bool,
    pub edge_color: [f32; 4],
    pub edge_scale: f32,
    pub double_sided: bool,
    pub texture_path: Option<String>,
    pub texture_url: Option<String>,
    pub sphere_texture_path: Option<String>,
    pub sphere_texture_url: Option<String>,
    pub sphere_mode: u8,
    pub toon_texture_path: Option<String>,
    pub toon_texture_url: Option<String>,
    pub is_shared_toon: bool,
    pub shared_toon_index: i32,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dBoneSegmentDto {
    pub name: String,
    pub parent_pos: [f32; 3],
    pub pos: [f32; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dRigidBodyDto {
    pub name: String,
    pub shape: String, // "sphere" | "box" | "capsule"
    pub size: [f32; 3],
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub physics_mode: u8, // 0 = follow_bone, 1 = physics, 2 = physics_bone
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dVertexDiffDto {
    pub topology_matched: bool,
    pub coverage_pct: f64,
    pub reason: Option<String>,
    pub changed_vertex_count: usize,
    pub weight_changed_count: usize,
    pub position_changed_count: usize,
    /// Projected to match `primary.submeshes` sequential vertex layout (`runningVertexOffset + i`)!
    pub vertex_mask: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dMeshPayloadDto {
    pub commit_id: String,
    pub version_label: Option<String>,
    pub file_id: Option<String>,
    pub file_name: String,
    pub format: String, // "pmx" | "glb"
    pub vertex_count: usize,
    pub face_count: usize,
    pub submeshes: Vec<Preview3dSubmeshDto>,
    pub bones: Vec<Preview3dBoneSegmentDto>,
    pub rigid_bodies: Vec<Preview3dRigidBodyDto>,
    pub glb_url: Option<String>,
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview3dResponse {
    pub primary: Preview3dMeshPayloadDto,
    pub compare: Option<Preview3dMeshPayloadDto>,
    pub vertex_diff: Option<Preview3dVertexDiffDto>,
    pub disclaimer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedPmxPreview {
    vertex_count: usize,
    face_count: usize,
    submeshes: Vec<Preview3dSubmeshDto>,
    bones: Vec<Preview3dBoneSegmentDto>,
    rigid_bodies: Vec<Preview3dRigidBodyDto>,
    /// Original PMX vertex index for every vertex across `submeshes` in sequential order.
    flat_orig_indices: Vec<usize>,
}

fn select_preview_file<'a>(
    files: &'a [VersionFile],
    requested_file_id: Option<&str>,
) -> Option<&'a VersionFile> {
    if let Some(fid) = requested_file_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = files.iter().find(|f| f.id == fid || f.rel_path == fid) {
            return Some(found);
        }
    }
    // Prefer primary PMX (non-Lite largest), otherwise primary Blend
    files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .max_by_key(|f| {
            let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
            (if is_lite { 0 } else { 1 }, f.raw_size)
        })
        .or_else(|| {
            files
                .iter()
                .filter(|f| f.role == FileRole::Blend)
                .max_by_key(|f| f.raw_size)
        })
}

fn collapse_rel_segments(raw: &str) -> String {
    let normalized = raw.trim().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in normalized.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." {
            let _ = parts.pop();
        } else {
            parts.push(s);
        }
    }
    parts.join("/")
}

/// Resolves a PMX material texture reference (`texturePath` / `sphereTexturePath` / `toonTexturePath`)
/// against the commit's archived `version_files` into an offline-safe CAS blob URL (`/api/blobs/<hash>`).
pub(crate) fn resolve_commit_texture_url(
    pmx_rel_path: &str,
    tex_rel_path: &str,
    commit_files: &[VersionFile],
) -> Option<String> {
    let clean_tex = collapse_rel_segments(tex_rel_path);
    if clean_tex.is_empty() {
        return None;
    }

    let pmx_norm = collapse_rel_segments(pmx_rel_path);
    let pmx_dir = pmx_norm
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("");

    let cand_rel = if pmx_dir.is_empty() {
        clean_tex.clone()
    } else {
        collapse_rel_segments(&format!("{pmx_dir}/{clean_tex}"))
    };
    let cand_rel_lower = cand_rel.to_ascii_lowercase();
    let cand_root_lower = clean_tex.to_ascii_lowercase();

    let norm_files: Vec<(&VersionFile, String, String)> = commit_files
        .iter()
        .map(|f| {
            let norm = collapse_rel_segments(&f.rel_path);
            let lower = norm.to_ascii_lowercase();
            (f, norm, lower)
        })
        .collect();

    // 1. Exact case-sensitive match (relative to PMX dir first, then commit root)
    if let Some((f, _, _)) = norm_files
        .iter()
        .find(|(_, norm, _)| norm == &cand_rel || norm == &clean_tex)
    {
        return Some(format!("/api/blobs/{}", f.blake3_hash));
    }

    // 2. Case-insensitive path match (relative to PMX dir first, then commit root)
    if let Some((f, _, _)) = norm_files
        .iter()
        .find(|(_, _, lower)| lower == &cand_rel_lower)
    {
        return Some(format!("/api/blobs/{}", f.blake3_hash));
    }
    if let Some((f, _, _)) = norm_files
        .iter()
        .find(|(_, _, lower)| lower == &cand_root_lower)
    {
        return Some(format!("/api/blobs/{}", f.blake3_hash));
    }

    // 3. Unique case-insensitive suffix match (`/.../<clean_tex>`)
    let suffix = format!("/{cand_root_lower}");
    let suffix_matches: Vec<&VersionFile> = norm_files
        .iter()
        .filter(|(_, _, lower)| lower.ends_with(&suffix))
        .map(|(f, _, _)| *f)
        .collect();
    if suffix_matches.len() == 1 {
        return Some(format!("/api/blobs/{}", suffix_matches[0].blake3_hash));
    }

    // 4. Unique case-insensitive basename fallback
    let target_basename = clean_tex
        .rsplit('/')
        .next()
        .unwrap_or(&clean_tex)
        .to_ascii_lowercase();
    if !target_basename.is_empty() {
        let base_matches: Vec<&VersionFile> = norm_files
            .iter()
            .filter(|(_, _, lower)| {
                lower
                    .rsplit('/')
                    .next()
                    .map(|b| b == target_basename)
                    .unwrap_or(false)
            })
            .map(|(f, _, _)| *f)
            .collect();
        if base_matches.len() == 1 {
            return Some(format!("/api/blobs/{}", base_matches[0].blake3_hash));
        }
    }

    None
}

fn attach_commit_texture_urls(
    submeshes: &mut [Preview3dSubmeshDto],
    pmx_rel_path: &str,
    commit_files: &[VersionFile],
) {
    for sub in submeshes {
        sub.texture_url = sub
            .texture_path
            .as_deref()
            .and_then(|p| resolve_commit_texture_url(pmx_rel_path, p, commit_files));
        sub.sphere_texture_url = sub
            .sphere_texture_path
            .as_deref()
            .and_then(|p| resolve_commit_texture_url(pmx_rel_path, p, commit_files));
        sub.toon_texture_url = sub
            .toon_texture_path
            .as_deref()
            .and_then(|p| resolve_commit_texture_url(pmx_rel_path, p, commit_files));
    }
}

fn build_pmx_preview_cached(
    engine: &VaultEngine,
    commit_id: &str,
    version_label: Option<String>,
    vf: &VersionFile,
    commit_files: &[VersionFile],
) -> Result<(Preview3dMeshPayloadDto, Vec<usize>, Option<FullPmxDocument>), ApiError> {
    let cache_dir = engine.vault_root().join("cache").join("previews");
    let _ = fs::create_dir_all(&cache_dir);
    // Versioned cache key (`v2-mmd-tex`) invalidates legacy untextured clay preview caches automatically.
    let cache_path = cache_dir.join(format!("pmx_v2_mmd_tex_{}.json", vf.blake3_hash));

    let file_name = Path::new(&vf.rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&vf.rel_path)
        .to_string();

    if cache_path.is_file() {
        if let Ok(raw) = fs::read(&cache_path) {
            if let Ok(mut cached) = serde_json::from_slice::<CachedPmxPreview>(&raw) {
                attach_commit_texture_urls(&mut cached.submeshes, &vf.rel_path, commit_files);
                return Ok((
                    Preview3dMeshPayloadDto {
                        commit_id: commit_id.to_string(),
                        version_label,
                        file_id: Some(vf.id.clone()),
                        file_name,
                        format: "pmx".to_string(),
                        vertex_count: cached.vertex_count,
                        face_count: cached.face_count,
                        submeshes: cached.submeshes,
                        bones: cached.bones,
                        rigid_bodies: cached.rigid_bodies,
                        glb_url: None,
                        unavailable_reason: None,
                    },
                    cached.flat_orig_indices,
                    None,
                ));
            }
        }
    }

    let bytes = engine.read_blob(&vf.blake3_hash)?;
    let doc = parse_full_pmx_bytes(&bytes)
        .map_err(|e| ApiError::bad_request(format!("Failed to parse PMX for 3D preview: {e}")))?;
    let payload = extract_pmx_preview_mesh(&doc, &PreviewMeshOptions::default());

    // Compact vertices per submesh for fast Three.js rendering while recording exact original vertex indices
    // so `vertexDiff.vertexMask` aligns 1-to-1 with `ModelViewer3D.tsx`'s `runningVertexOffset + i`!
    let mut submeshes = Vec::with_capacity(payload.submeshes.len());
    let mut flat_orig_indices = Vec::new();

    for sub in &payload.submeshes {
        let mut local_map: HashMap<u32, u32> = HashMap::new();
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::with_capacity(sub.indices.len());

        for &orig_idx in &sub.indices {
            let oi = orig_idx as usize;
            if oi * 3 + 2 >= payload.positions.len() {
                continue;
            }
            let local_idx = *local_map.entry(orig_idx).or_insert_with(|| {
                let next = (positions.len() / 3) as u32;
                positions.extend_from_slice(&payload.positions[oi * 3..oi * 3 + 3]);
                normals.extend_from_slice(&payload.normals[oi * 3..oi * 3 + 3]);
                if oi * 2 + 1 < payload.uvs.len() {
                    uvs.extend_from_slice(&payload.uvs[oi * 2..oi * 2 + 2]);
                } else {
                    uvs.extend_from_slice(&[0.0, 0.0]);
                }
                flat_orig_indices.push(oi);
                next
            });
            indices.push(local_idx);
        }

        submeshes.push(Preview3dSubmeshDto {
            material_index: sub.material_index,
            material_name: if sub.name.trim().is_empty() {
                format!("Material_{}", sub.material_index)
            } else {
                sub.name.clone()
            },
            diffuse: sub.diffuse,
            specular: sub.specular,
            specular_power: sub.specular_power,
            ambient: sub.ambient,
            edge_enabled: sub.edge_enabled,
            edge_color: sub.edge_color,
            edge_scale: sub.edge_scale,
            double_sided: sub.double_sided,
            texture_path: sub.texture_path.clone(),
            texture_url: None,
            sphere_texture_path: sub.sphere_texture_path.clone(),
            sphere_texture_url: None,
            sphere_mode: sub.sphere_mode,
            toon_texture_path: sub.toon_texture_path.clone(),
            toon_texture_url: None,
            is_shared_toon: sub.is_shared_toon,
            shared_toon_index: sub.shared_toon_index,
            positions,
            normals,
            uvs,
            indices,
        });
    }

    let bones: Vec<Preview3dBoneSegmentDto> = payload
        .skeleton
        .into_iter()
        .map(|b| Preview3dBoneSegmentDto {
            name: b.name,
            parent_pos: b.start,
            pos: b.end,
        })
        .collect();

    let rigid_bodies: Vec<Preview3dRigidBodyDto> = payload
        .rigid_bodies
        .into_iter()
        .map(|rb| {
            let mode_num = match rb.physics_mode.as_str() {
                "physics" => 1,
                "physics_bone" | "physicsAndBone" => 2,
                _ => 0,
            };
            Preview3dRigidBodyDto {
                name: rb.name,
                shape: rb.shape,
                size: rb.size,
                position: rb.position,
                rotation: rb.rotation,
                physics_mode: mode_num,
            }
        })
        .collect();

    // Cache commit-agnostic geometry + raw PMX material fields, then attach commit-specific CAS texture URLs!
    let cached = CachedPmxPreview {
        vertex_count: payload.vertex_count,
        face_count: payload.face_count,
        submeshes: submeshes.clone(),
        bones: bones.clone(),
        rigid_bodies: rigid_bodies.clone(),
        flat_orig_indices: flat_orig_indices.clone(),
    };
    if let Ok(encoded) = serde_json::to_vec(&cached) {
        let _ = fs::write(&cache_path, encoded);
    }

    attach_commit_texture_urls(&mut submeshes, &vf.rel_path, commit_files);

    Ok((
        Preview3dMeshPayloadDto {
            commit_id: commit_id.to_string(),
            version_label,
            file_id: Some(vf.id.clone()),
            file_name,
            format: "pmx".to_string(),
            vertex_count: payload.vertex_count,
            face_count: payload.face_count,
            submeshes,
            bones,
            rigid_bodies,
            glb_url: None,
            unavailable_reason: None,
        },
        flat_orig_indices,
        Some(doc),
    ))
}

fn build_blend_preview_cached(
    engine: &VaultEngine,
    settings: &AppSettings,
    commit_id: &str,
    version_label: Option<String>,
    vf: &VersionFile,
) -> Result<Preview3dMeshPayloadDto, ApiError> {
    let file_name = Path::new(&vf.rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&vf.rel_path)
        .to_string();

    let cache_dir = engine.vault_root().join("cache").join("previews");
    let _ = fs::create_dir_all(&cache_dir);
    let glb_path = cache_dir.join(format!("blend_{}.glb", vf.blake3_hash));

    if glb_path.is_file() {
        return Ok(Preview3dMeshPayloadDto {
            commit_id: commit_id.to_string(),
            version_label,
            file_id: Some(vf.id.clone()),
            file_name,
            format: "glb".to_string(),
            vertex_count: 0,
            face_count: 0,
            submeshes: Vec::new(),
            bones: Vec::new(),
            rigid_bodies: Vec::new(),
            glb_url: Some(encode_raw_file_url(&glb_path)),
            unavailable_reason: None,
        });
    }

    let blender_opt = {
        let p = settings.blender_path.trim();
        if p.is_empty() {
            None
        } else {
            Some(p)
        }
    };
    if !cfg!(windows) && blender_opt.is_none() {
        return Ok(Preview3dMeshPayloadDto {
            commit_id: commit_id.to_string(),
            version_label,
            file_id: Some(vf.id.clone()),
            file_name,
            format: "glb".to_string(),
            vertex_count: 0,
            face_count: 0,
            submeshes: Vec::new(),
            bones: Vec::new(),
            rigid_bodies: Vec::new(),
            glb_url: None,
            unavailable_reason: Some(
                "当前无头 NAS / 非 Windows 环境未安装 Blender，.blend 3D 展示预览不可用（原文件下载与版本管理不受影响）。"
                    .to_string(),
            ),
        });
    }

    let bytes = engine.read_blob(&vf.blake3_hash)?;
    let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let tmp_blend = tmp.path().join("preview_src.blend");
    fs::write(&tmp_blend, &bytes).map_err(|e| ApiError::internal(e.to_string()))?;

    match run_python_export_glb(&settings.python_path, &tmp_blend, &glb_path, &[], blender_opt) {
        Ok(val) if val.get("ok").and_then(Value::as_bool).unwrap_or(false) && glb_path.is_file() => {
            Ok(Preview3dMeshPayloadDto {
                commit_id: commit_id.to_string(),
                version_label,
                file_id: Some(vf.id.clone()),
                file_name,
                format: "glb".to_string(),
                vertex_count: val.get("vertexCount").and_then(Value::as_u64).unwrap_or(0) as usize,
                face_count: val.get("faceCount").and_then(Value::as_u64).unwrap_or(0) as usize,
                submeshes: Vec::new(),
                bones: Vec::new(),
                rigid_bodies: Vec::new(),
                glb_url: Some(encode_raw_file_url(&glb_path)),
                unavailable_reason: None,
            })
        }
        Ok(val) => {
            let err = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Blender GLB 展示预览导出失败")
                .to_string();
            Ok(Preview3dMeshPayloadDto {
                commit_id: commit_id.to_string(),
                version_label,
                file_id: Some(vf.id.clone()),
                file_name,
                format: "glb".to_string(),
                vertex_count: 0,
                face_count: 0,
                submeshes: Vec::new(),
                bones: Vec::new(),
                rigid_bodies: Vec::new(),
                glb_url: None,
                unavailable_reason: Some(err),
            })
        }
        Err(e) => Ok(Preview3dMeshPayloadDto {
            commit_id: commit_id.to_string(),
            version_label,
            file_id: Some(vf.id.clone()),
            file_name,
            format: "glb".to_string(),
            vertex_count: 0,
            face_count: 0,
            submeshes: Vec::new(),
            bones: Vec::new(),
            rigid_bodies: Vec::new(),
            glb_url: None,
            unavailable_reason: Some(e),
        }),
    }
}

fn encode_raw_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 32);
    encoded.push_str("/api/files/raw?path=");
    for b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'/' | b':') {
            encoded.push(*b as char);
        } else {
            encoded.push_str(&format!("%{:02X}", b));
        }
    }
    encoded
}

pub fn get_commit_preview_3d_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    commit_id: &str,
    query: Preview3dQuery,
) -> Result<Preview3dResponse, ApiError> {
    let ver = engine.db().get_version(commit_id)?;
    let files = engine.db().list_version_files(commit_id)?;
    let primary_vf = select_preview_file(&files, query.file_id.as_deref()).ok_or_else(|| {
        ApiError::not_found(format!(
            "No previewable PMX or Blend file found in commit {commit_id}"
        ))
    })?;

    let (primary, primary_flat_indices, mut primary_doc_opt) = if primary_vf.role == FileRole::Pmx {
        build_pmx_preview_cached(
            engine,
            commit_id,
            Some(ver.version_label.clone()),
            primary_vf,
            &files,
        )?
    } else {
        let p = build_blend_preview_cached(
            engine,
            settings,
            commit_id,
            Some(ver.version_label.clone()),
            primary_vf,
        )?;
        (p, Vec::new(), None)
    };

    let mut compare_payload = None;
    let mut vertex_diff = None;

    if let Some(cmp_cid) = query
        .compare_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cmp_ver = engine.db().get_version(cmp_cid)?;
        let cmp_files = engine.db().list_version_files(cmp_cid)?;
        if let Some(cmp_vf) = select_preview_file(&cmp_files, query.compare_file_id.as_deref()) {
            if cmp_vf.role == FileRole::Pmx {
                let (cmp_dto, _, cmp_doc_opt) = build_pmx_preview_cached(
                    engine,
                    cmp_cid,
                    Some(cmp_ver.version_label.clone()),
                    cmp_vf,
                    &cmp_files,
                )?;
                compare_payload = Some(cmp_dto);

                // Compute per-vertex diff mask strictly with `topologyMatched` guard!
                if primary_vf.role == FileRole::Pmx {
                    let doc_a = match primary_doc_opt.take() {
                        Some(d) => Some(d),
                        None => engine
                            .read_blob(&primary_vf.blake3_hash)
                            .ok()
                            .and_then(|b| parse_full_pmx_bytes(&b).ok()),
                    };
                    let doc_b = match cmp_doc_opt {
                        Some(d) => Some(d),
                        None => engine
                            .read_blob(&cmp_vf.blake3_hash)
                            .ok()
                            .and_then(|b| parse_full_pmx_bytes(&b).ok()),
                    };

                    if let (Some(da), Some(db)) = (doc_a, doc_b) {
                        let raw_diff = compute_vertex_diff_mask(&da, &db);
                        let projected_mask: Vec<u8> = if raw_diff.topology_matched {
                            primary_flat_indices
                                .iter()
                                .map(|&orig_vi| raw_diff.mask.get(orig_vi).copied().unwrap_or(0))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        vertex_diff = Some(Preview3dVertexDiffDto {
                            topology_matched: raw_diff.topology_matched,
                            coverage_pct: raw_diff.coverage_pct,
                            reason: raw_diff.reason,
                            changed_vertex_count: raw_diff.weight_changed_count
                                + raw_diff.position_changed_count,
                            weight_changed_count: raw_diff.weight_changed_count,
                            position_changed_count: raw_diff.position_changed_count,
                            vertex_mask: projected_mask,
                        });
                    }
                }
            } else if cmp_vf.role == FileRole::Blend {
                let cmp_dto = build_blend_preview_cached(
                    engine,
                    settings,
                    cmp_cid,
                    Some(cmp_ver.version_label.clone()),
                    cmp_vf,
                )?;
                compare_payload = Some(cmp_dto);
            }
        }
    }

    Ok(Preview3dResponse {
        primary,
        compare: compare_payload,
        vertex_diff,
        disclaimer: "支持 MMD 贴图、Toon、SPA/SPH 与描边近似预览；高级 MME 特效、驱动器与动态物理需在 MMD/PE 实测".to_string(),
    })
}
