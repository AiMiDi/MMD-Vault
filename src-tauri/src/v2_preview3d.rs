use crate::api_types::{
    BlobPreviewGlbDto, CommitPreviewSourcesResponse, GenerateCommitPreviewGlbRequest,
    LinkedShadowPreviewItem, PreviewSourceBlendFileItem, PreviewSourceFileItem,
    PreviewSourceGlbMeta, UpstreamSourcePreviewInfo,
};
use crate::python_bridge::{run_python_export_glb, GlbExportOptions};
use crate::service::ApiError;
use crate::v2_assemblies::blender_available_on_host;
use scanner_pmx::pmx_codec::{parse_full_pmx_bytes, FullPmxDocument};
use scanner_pmx::pmx_preview::{
    compute_vertex_diff_mask, extract_pmx_preview_mesh, PreviewMeshOptions,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use tempfile::TempDir;
use vault_core::{
    AppSettings, ArchivedFileHandle, BlobPreviewGlbRecord, BranchRole, FileRole, VaultEngine,
    VersionFile,
};

pub const MAX_PREVIEW_GLB_BYTES: u64 = 128 * 1024 * 1024;
pub const GLB_MAGIC: &[u8; 4] = b"glTF";

pub(crate) fn is_valid_blake3_hex(hash: &str) -> bool {
    let h = hash.trim();
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn verify_glb_magic_file(path: &Path) -> Result<u64, ApiError> {
    let meta = fs::metadata(path)
        .map_err(|e| ApiError::bad_request(format!("GLB 文件读取失败: {e}")))?;
    let size = meta.len();
    if size < 4 {
        return Err(ApiError::bad_request("GLB 文件过小或为空（缺少 glTF 文件头）"));
    }
    if size > MAX_PREVIEW_GLB_BYTES {
        return Err(ApiError {
            status: axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            message: format!(
                "GLB 预览文件超过 128 MiB 上限（实际 {} 字节）",
                size
            ),
            error_code: Some("GLB_TOO_LARGE"),
            extra: None,
        });
    }
    let mut f = fs::File::open(path)
        .map_err(|e| ApiError::bad_request(format!("GLB 文件打开失败: {e}")))?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)
        .map_err(|e| ApiError::bad_request(format!("GLB 文件头读取失败: {e}")))?;
    if &magic != GLB_MAGIC {
        return Err(ApiError::bad_request(format!(
            "非法 GLB 文件头：期望 'glTF'，实际 {:02x?}",
            magic
        )));
    }
    Ok(size)
}

pub(crate) fn glb_record_to_meta(
    available_in_vault: bool,
    rec: &BlobPreviewGlbRecord,
) -> PreviewSourceGlbMeta {
    PreviewSourceGlbMeta {
        source_blake3_hash: rec.source_blake3_hash.clone(),
        glb_blake3_hash: rec.glb_blake3_hash.clone(),
        glb_url: format!("/api/blobs/{}", rec.glb_blake3_hash),
        vertex_count: rec.vertex_count,
        face_count: rec.face_count,
        file_size: rec.file_size,
        generator: rec.generator.clone(),
        created_at: rec.created_at.clone(),
        available_in_vault,
    }
}

pub(crate) fn glb_record_to_dto(rec: &BlobPreviewGlbRecord, existed: bool) -> BlobPreviewGlbDto {
    BlobPreviewGlbDto {
        source_blake3_hash: rec.source_blake3_hash.clone(),
        glb_blake3_hash: rec.glb_blake3_hash.clone(),
        glb_url: format!("/api/blobs/{}", rec.glb_blake3_hash),
        vertex_count: rec.vertex_count,
        face_count: rec.face_count,
        file_size: rec.file_size,
        generator: rec.generator.clone(),
        created_at: rec.created_at.clone(),
        existed,
    }
}

fn file_name_of(rel_path: &str) -> String {
    Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path)
        .to_string()
}

pub(crate) fn select_primary_pmx_vf<'a>(files: &'a [VersionFile]) -> Option<&'a VersionFile> {
    files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .max_by_key(|f| {
            let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
            (if is_lite { 0 } else { 1 }, f.raw_size)
        })
}

pub(crate) fn select_primary_blend_vf<'a>(files: &'a [VersionFile]) -> Option<&'a VersionFile> {
    files
        .iter()
        .filter(|f| f.role == FileRole::Blend)
        .max_by_key(|f| f.raw_size)
}

pub(crate) fn is_blob_present_in_cas(engine: &VaultEngine, hash: &str) -> bool {
    engine
        .cas()
        .locate_existing_blob(hash)
        .ok()
        .flatten()
        .is_some()
}

fn is_version_file_available(engine: &VaultEngine, vf: &VersionFile) -> bool {
    engine.open_archived_file(&vf.blake3_hash).is_ok()
}

fn safe_stage_rel_path(base: &Path, rel_path: &str) -> Option<std::path::PathBuf> {
    let norm = rel_path.trim().replace('\\', "/");
    let mut out = base.to_path_buf();
    let mut pushed = false;
    for seg in norm.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." || s.contains(':') {
            return None;
        }
        out.push(s);
        pushed = true;
    }
    if pushed {
        Some(out)
    } else {
        None
    }
}

pub(crate) fn write_handle_to_path(handle: &ArchivedFileHandle, dst: &Path) -> Result<(), ApiError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| ApiError::internal(e.to_string()))?;
    }
    let mut reader = handle.open_stream_reader().map_err(ApiError::from)?;
    let mut writer = fs::File::create(dst).map_err(|e| ApiError::internal(e.to_string()))?;
    std::io::copy(&mut reader, &mut writer).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(())
}

pub(crate) struct StagedBlendExportInput {
    pub file_id: String,
    pub rel_path: String,
    pub file_name: String,
    pub source_blake3_hash: String,
    pub blend_handle: ArchivedFileHandle,
    pub texture_handles: Vec<(String, ArchivedFileHandle)>,
}

pub(crate) struct ExportedGlbArtifact {
    pub _tmp: TempDir,
    pub out_glb_path: std::path::PathBuf,
    pub file_size: u64,
    pub vertex_count: u64,
    pub face_count: u64,
    pub generator: String,
}

/// Runs the Python Blender GLB preview exporter completely lock-free against staged temp files.
pub(crate) fn run_staged_blend_glb_export(
    settings: &AppSettings,
    input: &StagedBlendExportInput,
    req_opts: &GenerateCommitPreviewGlbRequest,
) -> Result<ExportedGlbArtifact, ApiError> {
    let blender_opt = {
        let p = settings.blender_path.trim();
        if p.is_empty() {
            None
        } else {
            Some(p)
        }
    };
    if !blender_available_on_host(settings) {
        return Err(ApiError::bad_request(
            "当前运行环境未安装或未配置 Blender，无法生成 .blend GLB 3D 预览。",
        ));
    }

    let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let blend_dst = safe_stage_rel_path(tmp.path(), &input.rel_path)
        .unwrap_or_else(|| tmp.path().join("preview_src.blend"));
    write_handle_to_path(&input.blend_handle, &blend_dst)?;

    for (tex_rel, tex_handle) in &input.texture_handles {
        if let Some(tex_dst) = safe_stage_rel_path(tmp.path(), tex_rel) {
            let _ = write_handle_to_path(tex_handle, &tex_dst);
        }
    }

    let out_glb_path = tmp.path().join("__preview_out.glb");
    let mut opts = GlbExportOptions::default();
    if let Some(sz) = req_opts.max_texture_size {
        opts.max_texture_size = sz;
    }
    if let Some(ref fmt) = req_opts.image_format {
        let upper = fmt.trim().to_ascii_uppercase();
        if matches!(upper.as_str(), "WEBP" | "JPEG" | "AUTO" | "NONE") {
            opts.image_format = upper;
        }
    }

    let res = run_python_export_glb(
        &settings.python_path,
        &blend_dst,
        &out_glb_path,
        &[],
        blender_opt,
        &opts,
    )
    .map_err(ApiError::bad_request)?;

    if !res.ok || !out_glb_path.is_file() {
        let msg = res
            .error
            .unwrap_or_else(|| "Blender GLB 展示预览导出失败".to_string());
        return Err(ApiError::bad_request(msg));
    }

    let file_size = verify_glb_magic_file(&out_glb_path)?;
    Ok(ExportedGlbArtifact {
        _tmp: tmp,
        out_glb_path,
        file_size,
        vertex_count: res.vertex_count,
        face_count: res.face_count,
        generator: res.generator,
    })
}

/// HEADLESS-SAFE: Lists all previewable PMX / `.blend` files (with CAS-backed GLB sidecar status),
/// linked PMX export shadow branches, and upstream source info for a commit.
pub fn get_commit_preview_sources_v2(
    engine: &VaultEngine,
    can_generate_glb_on_server: bool,
    commit_id: &str,
) -> Result<CommitPreviewSourcesResponse, ApiError> {
    let ver = engine.db().get_version(commit_id)?;
    let (asset_id, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
    let files = engine.db().list_version_files(commit_id)?;

    let primary_pmx_id = select_primary_pmx_vf(&files).map(|f| f.id.as_str());
    let primary_blend_id = select_primary_blend_vf(&files).map(|f| f.id.as_str());

    let mut pmx_files = Vec::new();
    let mut blend_files = Vec::new();

    for vf in &files {
        match vf.role {
            FileRole::Pmx => {
                pmx_files.push(PreviewSourceFileItem {
                    file_id: vf.id.clone(),
                    rel_path: vf.rel_path.clone(),
                    file_name: file_name_of(&vf.rel_path),
                    blake3_hash: vf.blake3_hash.clone(),
                    raw_size: vf.raw_size,
                    is_primary: primary_pmx_id == Some(vf.id.as_str()),
                    available_in_vault: is_version_file_available(engine, vf),
                });
            }
            FileRole::Blend => {
                let glb_preview = engine
                    .get_blob_preview_glb(&vf.blake3_hash)?
                    .map(|rec| {
                        let avail = is_blob_present_in_cas(engine, &rec.glb_blake3_hash);
                        glb_record_to_meta(avail, &rec)
                    });
                blend_files.push(PreviewSourceBlendFileItem {
                    file_id: vf.id.clone(),
                    rel_path: vf.rel_path.clone(),
                    file_name: file_name_of(&vf.rel_path),
                    blake3_hash: vf.blake3_hash.clone(),
                    raw_size: vf.raw_size,
                    is_primary: primary_blend_id == Some(vf.id.as_str()),
                    available_in_vault: is_version_file_available(engine, vf),
                    glb_preview,
                });
            }
            _ => {}
        }
    }

    // Build `linked_shadows` from both `branch_compositions` (`export_shadow`) and `exported_from` deps targeting `commit_id`.
    let mut linked_shadows: Vec<LinkedShadowPreviewItem> = Vec::new();
    let mut seen_asset_branch: HashMap<(String, String), usize> = HashMap::new();
    let mut seen_shadow_commits: HashSet<String> = HashSet::new();

    let dependents =
        engine.list_dependent_branch_compositions(&asset_id, Some(&ver.branch_name))?;
    for dep in dependents {
        if dep.branch_role != BranchRole::ExportShadow {
            continue;
        }
        let shadow_commit_id = dep.branch_head_commit_id.clone();
        let (has_pmx, primary_pmx_file_id, primary_pmx_file_name, dep_points_to_this) =
            if let Some(ref scid) = shadow_commit_id {
                let sfiles = engine.db().list_version_files(scid).unwrap_or_default();
                let ppmx = select_primary_pmx_vf(&sfiles);
                let points = engine
                    .db()
                    .list_commit_dependencies(scid)
                    .map(|list| {
                        list.iter()
                            .any(|d| d.role == "exported_from" && d.target_commit_id == commit_id)
                    })
                    .unwrap_or(false);
                (
                    ppmx.is_some(),
                    ppmx.map(|f| f.id.clone()),
                    ppmx.map(|f| file_name_of(&f.rel_path)),
                    points,
                )
            } else {
                (false, None, None, false)
            };

        let is_synced =
            dep.last_synced_base_commit_id.as_deref() == Some(commit_id) || dep_points_to_this;
        let idx = linked_shadows.len();
        seen_asset_branch.insert((dep.asset_id.clone(), dep.branch_name.clone()), idx);
        if let Some(ref scid) = shadow_commit_id {
            seen_shadow_commits.insert(scid.clone());
        }
        linked_shadows.push(LinkedShadowPreviewItem {
            composition_id: dep.composition_id,
            asset_id: dep.asset_id,
            asset_name: dep.asset_name,
            branch_name: dep.branch_name,
            shadow_commit_id,
            shadow_version_label: dep.branch_head_label,
            drift_status: dep.drift_status.as_str().to_string(),
            last_synced_base_commit_id: dep.last_synced_base_commit_id,
            last_synced_base_label: dep.last_synced_base_label,
            is_synced_to_this_commit: is_synced,
            has_pmx,
            primary_pmx_file_id,
            primary_pmx_file_name,
        });
    }

    let exported_from_deps =
        engine.list_dependents_by_target_commit(commit_id, Some("exported_from"))?;
    for d in exported_from_deps {
        if d.owner_commit_id == d.target_commit_id {
            continue;
        }
        if seen_shadow_commits.contains(&d.owner_commit_id) {
            // Ensure `is_synced_to_this_commit` is true if matched via composition HEAD
            if let Ok(owner_ver) = engine.db().get_version(&d.owner_commit_id) {
                if let Ok((sh_aid, _)) = engine.db().resolve_asset_ids(&owner_ver.variant_id) {
                    if let Some(&idx) = seen_asset_branch.get(&(sh_aid, owner_ver.branch_name)) {
                        linked_shadows[idx].is_synced_to_this_commit = true;
                    }
                }
            }
            continue;
        }
        let Ok(owner_ver) = engine.db().get_version(&d.owner_commit_id) else {
            continue;
        };
        let Ok((sh_aid, _)) = engine.db().resolve_asset_ids(&owner_ver.variant_id) else {
            continue;
        };
        if let Some(&idx) = seen_asset_branch.get(&(sh_aid.clone(), owner_ver.branch_name.clone()))
        {
            linked_shadows[idx].is_synced_to_this_commit = true;
            continue;
        }
        let sh_name = engine
            .db()
            .get_asset_record(&sh_aid)
            .map(|a| a.name)
            .unwrap_or_else(|_| sh_aid.clone());
        let sfiles = engine
            .db()
            .list_version_files(&owner_ver.id)
            .unwrap_or_default();
        let ppmx = select_primary_pmx_vf(&sfiles);
        seen_shadow_commits.insert(owner_ver.id.clone());
        linked_shadows.push(LinkedShadowPreviewItem {
            composition_id: format!("dep:{}", d.id),
            asset_id: sh_aid,
            asset_name: sh_name,
            branch_name: owner_ver.branch_name,
            shadow_commit_id: Some(owner_ver.id),
            shadow_version_label: Some(owner_ver.version_label),
            drift_status: "up_to_date".to_string(),
            last_synced_base_commit_id: Some(commit_id.to_string()),
            last_synced_base_label: Some(ver.version_label.clone()),
            is_synced_to_this_commit: true,
            has_pmx: ppmx.is_some(),
            primary_pmx_file_id: ppmx.map(|f| f.id.clone()),
            primary_pmx_file_name: ppmx.map(|f| file_name_of(&f.rel_path)),
        });
    }

    // Build `upstream_source` when this commit belongs to an `export_shadow` branch (or has an `exported_from` dep).
    let commit_exported_from = engine
        .db()
        .list_commit_dependencies(commit_id)
        .ok()
        .and_then(|deps| {
            deps.into_iter()
                .find(|d| d.role == "exported_from" && d.owner_commit_id != d.target_commit_id)
        });

    let comps = engine.list_branch_compositions_for_asset(&asset_id)?;
    let shadow_comp = comps
        .into_iter()
        .find(|c| c.branch_name == ver.branch_name && c.branch_role == BranchRole::ExportShadow);

    let commit_has_cached_glb = |src_cid: &str| -> bool {
        let Ok(sfiles) = engine.db().list_version_files(src_cid) else {
            return false;
        };
        sfiles.iter().filter(|f| f.role == FileRole::Blend).any(|bf| {
            engine
                .get_blob_preview_glb(&bf.blake3_hash)
                .ok()
                .flatten()
                .map(|rec| is_blob_present_in_cas(engine, &rec.glb_blake3_hash))
                .unwrap_or(false)
        })
    };

    let upstream_source = if let Some(sc) = shadow_comp {
        let src_cid = commit_exported_from
            .as_ref()
            .map(|d| d.target_commit_id.clone())
            .or_else(|| sc.last_synced_base_commit_id.clone())
            .or_else(|| sc.base_head_commit_id.clone());
        let src_lbl = src_cid
            .as_deref()
            .and_then(|cid| engine.db().get_version(cid).ok())
            .map(|v| v.version_label);
        let has_cached_glb = src_cid
            .as_deref()
            .map(commit_has_cached_glb)
            .unwrap_or(false);
        Some(UpstreamSourcePreviewInfo {
            composition_id: sc.id,
            asset_id: sc.base_asset_id,
            asset_name: sc.base_asset_name,
            branch_name: sc.base_branch_name,
            source_commit_id: src_cid,
            source_version_label: src_lbl,
            has_cached_glb,
        })
    } else if let Some(dep) = commit_exported_from {
        let src_ver = engine.db().get_version(&dep.target_commit_id).ok();
        let src_name = engine
            .db()
            .get_asset_record(&dep.target_asset_id)
            .map(|a| a.name)
            .unwrap_or_else(|_| dep.target_asset_id.clone());
        let has_cached_glb = commit_has_cached_glb(&dep.target_commit_id);
        Some(UpstreamSourcePreviewInfo {
            composition_id: format!("dep:{}", dep.id),
            asset_id: dep.target_asset_id,
            asset_name: src_name,
            branch_name: src_ver
                .as_ref()
                .map(|v| v.branch_name.clone())
                .unwrap_or_else(|| vault_core::DEFAULT_BRANCH.to_string()),
            source_commit_id: Some(dep.target_commit_id),
            source_version_label: src_ver.map(|v| v.version_label),
            has_cached_glb,
        })
    } else {
        None
    };

    Ok(CommitPreviewSourcesResponse {
        commit_id: ver.id,
        asset_id,
        branch_name: ver.branch_name,
        version_label: ver.version_label,
        can_generate_glb_on_server,
        pmx_files,
        blend_files,
        linked_shadows,
        upstream_source,
    })
}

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
    commit_files: &[VersionFile],
) -> Result<Preview3dMeshPayloadDto, ApiError> {
    let file_name = file_name_of(&vf.rel_path);

    if let Some(rec) = engine.get_blob_preview_glb(&vf.blake3_hash)? {
        if is_blob_present_in_cas(engine, &rec.glb_blake3_hash) {
            return Ok(Preview3dMeshPayloadDto {
                commit_id: commit_id.to_string(),
                version_label,
                file_id: Some(vf.id.clone()),
                file_name,
                format: "glb".to_string(),
                vertex_count: rec.vertex_count as usize,
                face_count: rec.face_count as usize,
                submeshes: Vec::new(),
                bones: Vec::new(),
                rigid_bodies: Vec::new(),
                glb_url: Some(format!("/api/blobs/{}", rec.glb_blake3_hash)),
                unavailable_reason: None,
            });
        }
    }

    if !blender_available_on_host(settings) {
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

    let blend_handle = engine.open_archived_file(&vf.blake3_hash)?;
    let mut texture_handles = Vec::new();
    for tf in commit_files {
        if tf.role == FileRole::Texture {
            if let Ok(th) = engine.open_archived_file(&tf.blake3_hash) {
                texture_handles.push((tf.rel_path.clone(), th));
            }
        }
    }
    let staged = StagedBlendExportInput {
        file_id: vf.id.clone(),
        rel_path: vf.rel_path.clone(),
        file_name: file_name.clone(),
        source_blake3_hash: vf.blake3_hash.clone(),
        blend_handle,
        texture_handles,
    };

    match run_staged_blend_glb_export(settings, &staged, &GenerateCommitPreviewGlbRequest::default())
    {
        Ok(artifact) => {
            let stored = engine.cas().put_file(&artifact.out_glb_path)?;
            engine.db().ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )?;
            let rec = engine.upsert_blob_preview_glb(
                &vf.blake3_hash,
                &stored.blake3_hash,
                artifact.vertex_count,
                artifact.face_count,
                artifact.file_size,
                &artifact.generator,
            )?;
            Ok(Preview3dMeshPayloadDto {
                commit_id: commit_id.to_string(),
                version_label,
                file_id: Some(vf.id.clone()),
                file_name,
                format: "glb".to_string(),
                vertex_count: rec.vertex_count as usize,
                face_count: rec.face_count as usize,
                submeshes: Vec::new(),
                bones: Vec::new(),
                rigid_bodies: Vec::new(),
                glb_url: Some(format!("/api/blobs/{}", rec.glb_blake3_hash)),
                unavailable_reason: None,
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
            unavailable_reason: Some(e.message),
        }),
    }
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
            &files,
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
                    &cmp_files,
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
