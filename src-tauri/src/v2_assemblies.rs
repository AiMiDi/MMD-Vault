use crate::python_bridge::run_python_assemble_blend;
use crate::service::ApiError;
use crate::v2_downloads::{DownloadAndRestoreRegistry, ReadyDownloadArtifact};
use crate::v2_jobs::{cancel_job_record, complete_job, fail_job, start_job, JobCancelRegistry};
use crate::v2_m4l::detect_mmd_analyzer_path;
use crate::v2_media::MediaTrackItemDto;
use chrono::{Duration, Utc};
use scanner_pmx::pmx::{normalize_pmx_rel_path, parse_pmx_bytes};
use scanner_pmx::pmx_codec::{
    assemble_pmx_parts_with_options, parse_full_pmx_bytes, FullPmxDocument, PmxAssemblyInput,
    PmxAssemblyOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use uuid::Uuid;
use vault_core::{
    AppSettings, AssemblySlotRecord, CasStore, CommitEntrySource, DependencyRecord, FileRole,
    JobRecord, MediaTrackRecord, SavedAssemblySummary, SynthesizedCommitEntry, VaultEngine,
    VersionFile,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

// -----------------------------------------------------------------------------
// M7 + M8 + M9 DTOs (100% aligned with `src/types/models.ts`)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblySlotInput {
    pub slot: String,
    pub asset_id: String,
    pub commit_id: String,
    pub asset_name: Option<String>,
    pub version_label: Option<String>,
    pub character_name: Option<String>,
    pub level: Option<String>,
    #[serde(default)]
    pub parameters: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyIssueDto {
    pub severity: String, // "error" | "warning" | "info"
    pub code: String,
    pub slot: Option<String>,
    pub message: String,
    pub fix_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyDependencyItemDto {
    pub asset_id: String,
    pub asset_name: String,
    pub commit_id: String,
    pub version_label: Option<String>,
    pub role: String,
    pub required_by: Option<String>,
    pub raw_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssemblyCompatibilityDto {
    pub overall: String,  // "compatible" | "needs_adaptation" | "incompatible" | "unverified"
    pub rig: String,
    pub textures: String,
    pub geometry: String,
    pub motion: String,
    pub issues: Vec<AssemblyIssueDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAssemblyRequest {
    pub name: String,
    #[serde(default)]
    pub slots: Vec<AssemblySlotInput>,
    #[serde(default)]
    pub requested_outputs: Vec<String>, // "sources" | "pmx" | "blend"
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAssemblyResponse {
    pub name: String,
    pub slots: Vec<AssemblySlotInput>,
    pub dependencies: Vec<AssemblyDependencyItemDto>,
    pub total_bytes: u64,
    pub compatibility: AssemblyCompatibilityDto,
    pub allowed_outputs: Vec<String>,
    pub manifest_hash: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAssemblyRequest {
    #[serde(default = "default_outfit_kind")]
    pub kind: String, // "outfit" | "scene"
    pub name: String,
    pub message: Option<String>,
    #[serde(default)]
    pub slots: Vec<AssemblySlotInput>,
    #[serde(default)]
    pub tracks: Vec<MediaTrackItemDto>,
    pub audio_commit_id: Option<String>,
    pub audio_file_id: Option<String>,
}

fn default_outfit_kind() -> String {
    "outfit".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAssemblyResponse {
    pub asset_id: String,
    pub commit_id: String,
    pub version_label: String,
    pub kind: String,
    pub slot_count: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildAssemblyRequest {
    pub outfit_commit_id: Option<String>,
    pub resolve_request: Option<ResolveAssemblyRequest>,
    #[serde(default = "default_target_sources")]
    pub target_format: String, // "sources" | "pmx" | "blend"
    pub run_test_motion_commit_id: Option<String>,
    pub save_as_asset_name: Option<String>,
    #[serde(default)]
    pub allow_texture_rewrite: Option<bool>,
}

fn default_target_sources() -> String {
    "sources".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationReportDto {
    pub ok: bool,
    pub engine: String,
    pub vertex_count: Option<u64>,
    pub bone_count: Option<u64>,
    pub material_count: Option<u64>,
    pub missing_textures: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub physics_verified: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildAssemblyResponse {
    pub job_id: String,
    pub status: String,
    pub target_format: String,
    pub download_url: Option<String>,
    pub output_asset_id: Option<String>,
    pub output_commit_id: Option<String>,
    pub verification_report: Option<VerificationReportDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAdaptationRequest {
    pub source_asset_id: String,
    pub source_commit_id: String,
    pub target_character: String,
    pub name: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAdaptationResponse {
    pub asset_id: String,
    pub commit_id: String,
    pub version_label: String,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatusDto {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub progress: f64,
    pub stage: String,
    pub message: String,
    pub error_code: Option<String>,
    pub error_detail: Option<String>,
    pub result: Option<Value>,
    pub artifact_path: Option<String>,
    pub download_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<JobRecord> for JobStatusDto {
    fn from(j: JobRecord) -> Self {
        let download_url = j
            .result
            .as_ref()
            .and_then(|v| v.get("downloadUrl"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        Self {
            id: j.id,
            kind: j.kind,
            status: j.status,
            progress: j.progress,
            stage: j.stage,
            message: j.message,
            error_code: j.error_code,
            error_detail: j.error_detail,
            result: j.result,
            artifact_path: j.artifact_path,
            download_url,
            created_at: j.created_at,
            updated_at: j.updated_at,
        }
    }
}

pub(crate) fn sanitize_zip_segment(raw: &str) -> String {
    let s: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = s.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

pub(crate) fn blender_available_on_host(settings: &AppSettings) -> bool {
    let p = settings.blender_path.trim();
    if !p.is_empty() && Path::new(p).is_file() {
        return true;
    }
    cfg!(windows) && !p.is_empty()
}

fn worst_compat(levels: &[&str]) -> String {
    if levels.contains(&"incompatible") {
        "incompatible".to_string()
    } else if levels.contains(&"needs_adaptation") {
        "needs_adaptation".to_string()
    } else if levels.contains(&"unverified") {
        "unverified".to_string()
    } else {
        "compatible".to_string()
    }
}

// -----------------------------------------------------------------------------
// M7: Dependency & Compatibility Resolution (`POST /api/v2/assemblies/resolve`)
// -----------------------------------------------------------------------------

pub fn resolve_assembly_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    req: ResolveAssemblyRequest,
) -> Result<ResolveAssemblyResponse, ApiError> {
    if req.slots.is_empty() {
        return Err(ApiError::bad_request(
            "Assembly resolve requires at least one slot",
        ));
    }

    let mut enriched_slots = Vec::with_capacity(req.slots.len());
    let mut dependencies: Vec<AssemblyDependencyItemDto> = Vec::new();
    let mut seen_dep_commits: HashSet<String> = HashSet::new();
    let mut issues: Vec<AssemblyIssueDto> = Vec::new();
    let mut total_bytes: u64 = 0;

    let mut slot_counts: HashMap<String, usize> = HashMap::new();
    let mut distinct_chars: HashSet<String> = HashSet::new();
    let mut has_any_pmx = false;
    let mut has_any_blend = false;
    let mut missing_dep_error = false;
    let mut tex_path_registry: HashMap<String, (String, String)> = HashMap::new(); // norm_ci -> (slot, hash)
    let mut tex_collision_found = false;
    let mut missing_tex_found = false;
    let mut unsupported_geom_found = false;

    let mut base_bone_names: Option<HashSet<String>> = None;
    let mut addon_bone_sets: Vec<(String, HashSet<String>)> = Vec::new();

    for slot_in in &req.slots {
        let slot_key = slot_in.slot.trim().to_ascii_lowercase();
        *slot_counts.entry(slot_key.clone()).or_insert(0) += 1;

        let asset_res = engine.db().get_asset_record(&slot_in.asset_id);
        let ver_res = engine.db().get_version(&slot_in.commit_id);

        let (asset_name, char_name, version_label) = match (asset_res, ver_res) {
            (Ok(a), Ok(v)) => {
                if let Some(ref cn) = a.character_name {
                    if !cn.starts_with('_') && !cn.trim().is_empty() {
                        distinct_chars.insert(cn.clone());
                    }
                }
                (
                    slot_in.asset_name.clone().unwrap_or(a.name),
                    slot_in.character_name.clone().or(a.character_name),
                    slot_in.version_label.clone().unwrap_or(v.version_label),
                )
            }
            _ => {
                missing_dep_error = true;
                issues.push(AssemblyIssueDto {
                    severity: "error".to_string(),
                    code: "MISSING_DEPENDENCY".to_string(),
                    slot: Some(slot_in.slot.clone()),
                    message: format!(
                        "槽位 '{}' 引用的资产/提交 ({} / {}) 不存在于仓库中",
                        slot_in.slot, slot_in.asset_id, slot_in.commit_id
                    ),
                    fix_hint: Some("请检查该部件是否已被删除或尚未同步到当前仓库。".to_string()),
                });
                enriched_slots.push(slot_in.clone());
                continue;
            }
        };

        let files = engine.db().list_version_files(&slot_in.commit_id)?;
        let slot_bytes: u64 = files.iter().map(|f| f.raw_size).sum();
        total_bytes += slot_bytes;

        if seen_dep_commits.insert(slot_in.commit_id.clone()) {
            dependencies.push(AssemblyDependencyItemDto {
                asset_id: slot_in.asset_id.clone(),
                asset_name: asset_name.clone(),
                commit_id: slot_in.commit_id.clone(),
                version_label: Some(version_label.clone()),
                role: format!("slot:{}", slot_in.slot),
                required_by: None,
                raw_size: slot_bytes,
            });
        }

        // Expand transitive recorded commit dependencies (detecting cycles safely)
        if let Ok(sub_deps) = engine.db().list_commit_dependencies(&slot_in.commit_id) {
            for sd in sub_deps {
                if sd.required && seen_dep_commits.insert(sd.target_commit_id.clone()) {
                    match engine.db().get_version(&sd.target_commit_id) {
                        Ok(dv) => {
                            let d_name = engine
                                .db()
                                .get_asset_record(&sd.target_asset_id)
                                .map(|a| a.name)
                                .unwrap_or_else(|_| sd.target_asset_id.clone());
                            total_bytes += dv.total_raw_size;
                            dependencies.push(AssemblyDependencyItemDto {
                                asset_id: sd.target_asset_id,
                                asset_name: d_name,
                                commit_id: sd.target_commit_id,
                                version_label: Some(dv.version_label),
                                role: sd.role,
                                required_by: Some(slot_in.slot.clone()),
                                raw_size: dv.total_raw_size,
                            });
                        }
                        Err(_) => {
                            missing_dep_error = true;
                            issues.push(AssemblyIssueDto {
                                severity: "error".to_string(),
                                code: "MISSING_DEPENDENCY".to_string(),
                                slot: Some(slot_in.slot.clone()),
                                message: format!("缺少前置依赖提交 {}", sd.target_commit_id),
                                fix_hint: Some("请先拉取该依赖提交到仓库。".to_string()),
                            });
                        }
                    }
                }
            }
        }

        // Check CAS blob presence, textures, PMX skeleton/softbody, and Blend presence
        let mut commit_rels_ci: HashMap<String, &VersionFile> = HashMap::new();
        for f in &files {
            if !vault_core::is_archived_file_available(
                engine.db(),
                engine.cas(),
                &f.blake3_hash,
            ) {
                missing_dep_error = true;
                issues.push(AssemblyIssueDto {
                    severity: "error".to_string(),
                    code: "MISSING_BLOB".to_string(),
                    slot: Some(slot_in.slot.clone()),
                    message: format!("文件 '{}' 的内容块 ({}) 未在仓库中归档", f.rel_path, &f.blake3_hash[..f.blake3_hash.len().min(12)]),
                    fix_hint: Some("请先对该变体创建快照或从 NAS 拉取完整数据。".to_string()),
                });
            }
            if f.role == FileRole::Pmx {
                has_any_pmx = true;
            }
            if f.role == FileRole::Blend {
                has_any_blend = true;
            }
            let norm_ci = normalize_pmx_rel_path(&f.rel_path).to_ascii_lowercase();
            commit_rels_ci.insert(norm_ci.clone(), f);

            if f.role == FileRole::Texture {
                if let Some((prev_slot, prev_hash)) = tex_path_registry.get(&norm_ci) {
                    if *prev_hash != f.blake3_hash {
                        tex_collision_found = true;
                        issues.push(AssemblyIssueDto {
                            severity: "warning".to_string(),
                            code: "PATH_COLLISION".to_string(),
                            slot: Some(slot_in.slot.clone()),
                            message: format!(
                                "贴图路径 '{}' 在槽位 '{}' 与 '{}' 间同名但内容不同 (BLAKE3 不同)",
                                f.rel_path, prev_slot, slot_in.slot
                            ),
                            fix_hint: Some("构建 L3 PMX 时将自动重命名冲突贴图到 parts/<槽位>/ 目录避免覆盖。".to_string()),
                        });
                    }
                } else {
                    tex_path_registry.insert(norm_ci, (slot_in.slot.clone(), f.blake3_hash.clone()));
                }
            }
        }

        // Inspect primary PMX of this slot for bones, missing textures, and unsupported softbodies
        if let Some(pmx_vf) = files
            .iter()
            .filter(|f| f.role == FileRole::Pmx)
            .max_by_key(|f| f.raw_size)
        {
            if let Ok(bytes) = engine.read_blob(&pmx_vf.blake3_hash) {
                match parse_full_pmx_bytes(&bytes) {
                    Ok(doc) => {
                        if doc.soft_body_count > 0 || !doc.extra_globals.is_empty() || doc.trailing_bytes_len > 0 {
                            unsupported_geom_found = true;
                            issues.push(AssemblyIssueDto {
                                severity: "error".to_string(),
                                code: "UNSUPPORTED_FORMAT".to_string(),
                                slot: Some(slot_in.slot.clone()),
                                message: format!(
                                    "槽位 '{}' 的 PMX 含 softbody 或未知扩展字节，安全策略拒绝自动拼装以免丢失数据",
                                    slot_in.slot
                                ),
                                fix_hint: Some("请导出 L2 源码包在 PMXEditor / Blender 中手动合装。".to_string()),
                            });
                        }
                        let bones: HashSet<String> = doc
                            .bones
                            .iter()
                            .map(|b| {
                                if !b.name_jp.trim().is_empty() {
                                    b.name_jp.trim().to_string()
                                } else {
                                    b.name_en.trim().to_string()
                                }
                            })
                            .filter(|s| !s.is_empty())
                            .collect();
                        if slot_key == "body" || (base_bone_names.is_none() && enriched_slots.is_empty()) {
                            base_bone_names = Some(bones);
                        } else {
                            addon_bone_sets.push((slot_in.slot.clone(), bones));
                        }

                        // Check referenced textures exist in this slot commit
                        let pmx_parent = Path::new(&pmx_vf.rel_path)
                            .parent()
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_default();
                        for t in doc.referenced_textures() {
                            let k1 = normalize_pmx_rel_path(&t).to_ascii_lowercase();
                            let k2 = if pmx_parent.is_empty() {
                                k1.clone()
                            } else {
                                normalize_pmx_rel_path(&format!("{pmx_parent}/{t}"))
                                    .to_ascii_lowercase()
                            };
                            if !commit_rels_ci.contains_key(&k1) && !commit_rels_ci.contains_key(&k2)
                            {
                                missing_tex_found = true;
                                issues.push(AssemblyIssueDto {
                                    severity: "warning".to_string(),
                                    code: "MISSING_TEXTURE".to_string(),
                                    slot: Some(slot_in.slot.clone()),
                                    message: format!(
                                        "槽位 '{}' 的 PMX 引用贴图 '{}' 未在提交中找到",
                                        slot_in.slot, t
                                    ),
                                    fix_hint: Some("请确认贴图是否已随该变体提交，或在源码包中手动补齐。".to_string()),
                                });
                            }
                        }
                    }
                    Err(e) => {
                        unsupported_geom_found = true;
                        issues.push(AssemblyIssueDto {
                            severity: "error".to_string(),
                            code: "INVALID_PMX".to_string(),
                            slot: Some(slot_in.slot.clone()),
                            message: format!("槽位 '{}' 的 PMX 解析失败: {e}", slot_in.slot),
                            fix_hint: None,
                        });
                    }
                }
            }
        }

        enriched_slots.push(AssemblySlotInput {
            slot: slot_in.slot.clone(),
            asset_id: slot_in.asset_id.clone(),
            commit_id: slot_in.commit_id.clone(),
            asset_name: Some(asset_name),
            version_label: Some(version_label),
            character_name: char_name,
            level: slot_in.level.clone(),
            parameters: slot_in.parameters.clone(),
        });
    }

    // Slot conflict check for exclusive slots (body, hair)
    for (slot_name, cnt) in &slot_counts {
        if *cnt > 1 && matches!(slot_name.as_str(), "body" | "hair") {
            issues.push(AssemblyIssueDto {
                severity: "warning".to_string(),
                code: "SLOT_CONFLICT".to_string(),
                slot: Some(slot_name.clone()),
                message: format!("独占槽位 '{slot_name}' 被放入了 {cnt} 个部件，可能产生模型重叠"),
                fix_hint: Some("建议保留 1 个主素体/发型，或确认其余项为可叠加组件。".to_string()),
            });
        }
    }

    // Rig compatibility: cross-character + bone overlap check
    let mut rig_status = if has_any_pmx { "compatible" } else { "unverified" };
    if distinct_chars.len() > 1 {
        rig_status = "needs_adaptation";
        let chars_str = distinct_chars.iter().cloned().collect::<Vec<_>>().join(" / ");
        issues.push(AssemblyIssueDto {
            severity: "warning".to_string(),
            code: "CROSS_CHARACTER_PARTS".to_string(),
            slot: None,
            message: format!("检测到跨角色混搭 ({chars_str})，身材比例或体型可能需要适配分支"),
            fix_hint: Some("可点击「创建跨角色适配分支」保留原件并记录溯源。".to_string()),
        });
    }
    if let Some(ref base_bones) = base_bone_names {
        for (slot_name, addon_bones) in &addon_bone_sets {
            if addon_bones.is_empty() {
                continue;
            }
            let overlap = addon_bones.intersection(base_bones).count();
            let ratio = overlap as f64 / addon_bones.len() as f64;
            if overlap == 0 {
                rig_status = "needs_adaptation";
                issues.push(AssemblyIssueDto {
                    severity: "warning".to_string(),
                    code: "NO_SHARED_BONES".to_string(),
                    slot: Some(slot_name.clone()),
                    message: format!("槽位 '{slot_name}' 与基础素体无同名骨骼重叠 (0/{})，合装后可能不会随骨架运动", addon_bones.len()),
                    fix_hint: Some("建议先在 PMXEditor 中统一日文标准骨骼名，或创建适配版本。".to_string()),
                });
            } else if ratio < 0.5 && rig_status == "compatible" {
                rig_status = "needs_adaptation";
                issues.push(AssemblyIssueDto {
                    severity: "info".to_string(),
                    code: "PARTIAL_BONE_OVERLAP".to_string(),
                    slot: Some(slot_name.clone()),
                    message: format!(
                        "槽位 '{slot_name}' 骨骼重叠率 {:.0}% ({}/{})，新增附属骨骼将自动并入骨架",
                        ratio * 100.0,
                        overlap,
                        addon_bones.len()
                    ),
                    fix_hint: None,
                });
            }
        }
    }

    let tex_status = if missing_tex_found || tex_collision_found {
        "needs_adaptation"
    } else {
        "compatible"
    };
    let geom_status = if missing_dep_error || unsupported_geom_found {
        "incompatible"
    } else if has_any_pmx || has_any_blend {
        "compatible"
    } else {
        "unverified"
    };
    let motion_status = "unverified";
    let overall = worst_compat(&[rig_status, tex_status, geom_status]);

    let mut allowed_outputs = Vec::new();
    if !missing_dep_error {
        allowed_outputs.push("sources".to_string());
    }
    if !missing_dep_error && !unsupported_geom_found && has_any_pmx {
        allowed_outputs.push("pmx".to_string());
    }
    if !missing_dep_error && has_any_blend && blender_available_on_host(settings) {
        allowed_outputs.push("blend".to_string());
    }

    let manifest_canonical = serde_json::to_vec(&json!({
        "name": req.name,
        "slots": enriched_slots,
        "dependencies": dependencies,
    }))
    .unwrap_or_default();
    let manifest_hash = CasStore::hash_bytes(&manifest_canonical);

    Ok(ResolveAssemblyResponse {
        name: req.name,
        slots: enriched_slots,
        dependencies,
        total_bytes,
        compatibility: AssemblyCompatibilityDto {
            overall,
            rig: rig_status.to_string(),
            textures: tex_status.to_string(),
            geometry: geom_status.to_string(),
            motion: motion_status.to_string(),
            issues,
        },
        allowed_outputs,
        manifest_hash,
    })
}

// -----------------------------------------------------------------------------
// M7 + M9: Save Locked Outfit / Stage Performance (`POST /api/v2/assemblies/save`)
// -----------------------------------------------------------------------------

pub fn save_assembly_v2(
    engine: &VaultEngine,
    req: SaveAssemblyRequest,
) -> Result<SaveAssemblyResponse, ApiError> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("Assembly name cannot be empty"));
    }
    let kind = if req.kind.eq_ignore_ascii_case("scene") {
        "scene"
    } else {
        "outfit"
    };

    // Validate all referenced slot commits exist
    for s in &req.slots {
        let _ = engine.db().get_version(&s.commit_id)?;
    }

    let tags = vec![kind.to_string(), format!("{}slots", req.slots.len())];
    let work_dir_uri = format!("{kind}://{}", sanitize_zip_segment(name));
    let (asset_id, _) = engine
        .db()
        .upsert_standalone_asset(kind, name, &work_dir_uri, "assembly", &tags)?;

    let manifest_bytes = serde_json::to_vec_pretty(&json!({
        "schemaVersion": 1,
        "kind": kind,
        "name": name,
        "slots": req.slots,
        "tracks": req.tracks,
        "audioCommitId": req.audio_commit_id,
        "audioFileId": req.audio_file_id,
        "savedAt": Utc::now().to_rfc3339(),
    }))
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let mut entries = vec![SynthesizedCommitEntry {
        rel_path: "assembly_manifest.json".to_string(),
        role: FileRole::Other,
        source: CommitEntrySource::RawBytes {
            bytes: manifest_bytes,
        },
    }];

    // If a performance scene includes audio reference, link it zero-copy!
    if let (Some(ref acid), Some(ref afid)) = (
        req.audio_commit_id.as_deref().filter(|s| !s.is_empty()),
        req.audio_file_id.as_deref().filter(|s| !s.is_empty()),
    ) {
        if let Ok(afiles) = engine.db().list_version_files(acid) {
            if let Some(af) = afiles.iter().find(|f| f.id == *afid || f.rel_path == *afid) {
                entries.push(SynthesizedCommitEntry {
                    rel_path: af.rel_path.clone(),
                    role: af.role,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: af.blake3_hash.clone(),
                        raw_size: af.raw_size,
                    },
                });
            }
        }
    }

    let message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if kind == "scene" {
                format!("保存舞台演出方案: {name}")
            } else {
                format!("保存换装搭配方案: {name}")
            }
        });

    let commit_res = engine.create_commit_from_entries(
        &asset_id,
        "main",
        &[],
        None,
        &message,
        false,
        Some(kind),
        entries,
    )?;

    let commit_id = commit_res.commit.id.clone();

    // Persist locked assembly_slots + dependencies (so upgrading any source part NEVER drifts this outfit!)
    let mut slot_rows = Vec::with_capacity(req.slots.len());
    let mut dep_rows = Vec::new();
    let mut seen_deps: HashSet<(String, String)> = HashSet::new();

    for (idx, s) in req.slots.iter().enumerate() {
        let (resolved_asset_id, _) = engine
            .db()
            .resolve_asset_ids(&s.asset_id)
            .unwrap_or_else(|_| (s.asset_id.clone(), None));
        slot_rows.push(AssemblySlotRecord {
            id: Uuid::new_v4().to_string(),
            owner_commit_id: commit_id.clone(),
            slot: s.slot.clone(),
            ordinal: idx as i64,
            target_asset_id: resolved_asset_id.clone(),
            target_commit_id: s.commit_id.clone(),
            parameters: s.parameters.clone().unwrap_or_else(|| json!({})),
        });
        if seen_deps.insert((resolved_asset_id.clone(), s.commit_id.clone())) {
            dep_rows.push(DependencyRecord {
                id: Uuid::new_v4().to_string(),
                owner_commit_id: commit_id.clone(),
                target_asset_id: resolved_asset_id,
                target_commit_id: s.commit_id.clone(),
                role: format!("slot:{}", s.slot),
                required: true,
                rel_path_override: None,
                notes: s.asset_name.clone().unwrap_or_default(),
            });
        }
    }
    engine
        .db()
        .replace_assembly_slots(&commit_id, &slot_rows)?;

    if !req.tracks.is_empty() {
        let track_rows: Vec<MediaTrackRecord> = req
            .tracks
            .iter()
            .map(|t| MediaTrackRecord {
                id: Uuid::new_v4().to_string(),
                project_commit_id: commit_id.clone(),
                track_kind: t.track_kind.clone(),
                track_name: t.track_name.clone(),
                target_asset_id: t.target_asset_id.clone(),
                target_commit_id: t.target_commit_id.clone(),
                file_id: t.file_id.clone(),
                offset_us: t.offset_us,
                fps_num: if t.fps_num > 0 { t.fps_num } else { 30 },
                fps_den: if t.fps_den > 0 { t.fps_den } else { 1 },
                in_us: t.in_us.unwrap_or(0),
                out_us: t.out_us,
                speed: if t.speed > 0.0 { t.speed } else { 1.0 },
                loop_flag: t.loop_flag,
                metadata: if t.metadata.is_object() {
                    t.metadata.clone()
                } else {
                    json!({})
                },
            })
            .collect();
        engine.db().replace_media_tracks(&commit_id, &track_rows)?;
        for t in &req.tracks {
            if let (Some(ref taid), Some(ref tcid)) = (&t.target_asset_id, &t.target_commit_id) {
                if engine.db().get_version(tcid).is_ok()
                    && seen_deps.insert((taid.clone(), tcid.clone()))
                {
                    dep_rows.push(DependencyRecord {
                        id: Uuid::new_v4().to_string(),
                        owner_commit_id: commit_id.clone(),
                        target_asset_id: taid.clone(),
                        target_commit_id: tcid.clone(),
                        role: format!("track:{}", t.track_kind),
                        required: true,
                        rel_path_override: t.rel_path.clone(),
                        notes: t.track_name.clone(),
                    });
                }
            }
        }
    }
    engine
        .db()
        .replace_commit_dependencies(&commit_id, &dep_rows)?;

    Ok(SaveAssemblyResponse {
        asset_id,
        commit_id,
        version_label: commit_res.commit.version_label,
        kind: kind.to_string(),
        slot_count: slot_rows.len() as u64,
    })
}

// -----------------------------------------------------------------------------
// M7 + M8: Verified L2 Sources / L3 PMX / L3 Blend Build (`POST /api/v2/assemblies/build`)
// -----------------------------------------------------------------------------

pub fn build_assembly_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    req: BuildAssemblyRequest,
) -> Result<BuildAssemblyResponse, ApiError> {
    let target_format = req.target_format.trim().to_ascii_lowercase();
    if !matches!(target_format.as_str(), "sources" | "pmx" | "blend") {
        return Err(ApiError::bad_request(format!(
            "Unsupported targetFormat '{}'; expected 'sources', 'pmx', or 'blend'",
            req.target_format
        )));
    }

    // Resolve slots either from saved `outfitCommitId` (strictly locked commit IDs!) or `resolveRequest`
    let (assembly_name, slots) = if let Some(ref outfit_cid) = req
        .outfit_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let ver = engine.db().get_version(outfit_cid)?;
        let (aid, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
        let asset = engine.db().get_asset_record(&aid)?;
        let saved_slots = engine.db().list_assembly_slots(outfit_cid)?;
        if saved_slots.is_empty() {
            return Err(ApiError::bad_request(format!(
                "Outfit commit {outfit_cid} has no locked assembly slots"
            )));
        }
        let mapped: Vec<AssemblySlotInput> = saved_slots
            .into_iter()
            .map(|s| AssemblySlotInput {
                slot: s.slot,
                asset_id: s.target_asset_id,
                commit_id: s.target_commit_id,
                asset_name: None,
                version_label: None,
                character_name: None,
                level: None,
                parameters: Some(s.parameters),
            })
            .collect();
        (asset.name, mapped)
    } else if let Some(ref resolve_req) = req.resolve_request {
        (resolve_req.name.clone(), resolve_req.slots.clone())
    } else {
        return Err(ApiError::bad_request(
            "Either outfitCommitId or resolveRequest must be provided",
        ));
    };

    if slots.is_empty() {
        return Err(ApiError::bad_request("No assembly slots provided"));
    }

    let leased_commits: Vec<String> = {
        let mut cids: Vec<String> = slots.iter().map(|s| s.commit_id.clone()).collect();
        if let Some(ref oc) = req.outfit_commit_id {
            cids.push(oc.clone());
        }
        cids
    };
    let input_hash = CasStore::hash_bytes(
        format!("{}:{}:{}", assembly_name, target_format, leased_commits.join(",")).as_bytes(),
    );

    let job = start_job(
        engine,
        &format!("assembly_{target_format}"),
        &input_hash,
        "preparing",
        &format!("正在构建 {target_format} 装配产物: {assembly_name}"),
        &leased_commits,
    )?;

    let result = match target_format.as_str() {
        "sources" => build_sources_zip(engine, registry, cancel_reg, &job, &assembly_name, &slots, req.outfit_commit_id.as_deref()),
        "pmx" => build_l3_pmx(
            engine,
            registry,
            cancel_reg,
            &job,
            &assembly_name,
            &slots,
            req.outfit_commit_id.as_deref(),
            req.run_test_motion_commit_id.as_deref(),
            req.save_as_asset_name.as_deref(),
            req.allow_texture_rewrite.unwrap_or(true),
        ),
        "blend" => build_l3_blend(
            engine,
            settings,
            registry,
            cancel_reg,
            &job,
            &assembly_name,
            &slots,
            req.outfit_commit_id.as_deref(),
            req.save_as_asset_name.as_deref(),
        ),
        _ => unreachable!(),
    };

    match result {
        Ok(resp) => Ok(resp),
        Err(err) => {
            let code = err.error_code.unwrap_or("ASSEMBLY_BUILD_FAILED");
            let _ = fail_job(engine, job, code, &err.message);
            Err(err)
        }
    }
}

fn register_export_artifact(
    registry: &DownloadAndRestoreRegistry,
    file_path: PathBuf,
    file_name: String,
    content_type: &'static str,
) -> Result<String, ApiError> {
    let (hash, size) = CasStore::hash_file(&file_path)?;
    let download_id = Uuid::new_v4().to_string();
    registry.store_artifact(ReadyDownloadArtifact {
        download_id: download_id.clone(),
        file_path,
        file_name,
        content_type,
        total_bytes: size,
        blake3_hash: hash,
        expires_at_dt: Utc::now() + Duration::hours(12),
    });
    Ok(format!("/api/v2/downloads/{download_id}/content"))
}

fn build_sources_zip(
    engine: &VaultEngine,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    job: &JobRecord,
    assembly_name: &str,
    slots: &[AssemblySlotInput],
    outfit_commit_id: Option<&str>,
) -> Result<BuildAssemblyResponse, ApiError> {
    let exports_dir = engine.vault_root().join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let safe_name = sanitize_zip_segment(assembly_name);
    let zip_name = format!("{safe_name}_L2_sources.zip");
    let zip_path = exports_dir.join(format!("asm_{}_{}.zip", job.id, safe_name));

    let file = File::create(&zip_path).map_err(|e| ApiError::internal(e.to_string()))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);

    let mut manifest_entries = Vec::new();
    for (idx, s) in slots.iter().enumerate() {
        if cancel_reg.is_cancelled(&job.id) {
            return Err(ApiError::conflict("JOB_CANCELLED: 用户已取消构建任务"));
        }
        let files = engine.db().list_version_files(&s.commit_id)?;
        let prefix = format!("{:02}_{}", idx + 1, sanitize_zip_segment(&s.slot));
        for vf in &files {
            let bytes = engine.read_blob(&vf.blake3_hash)?;
            let arc_path = format!("{prefix}/{}", vf.rel_path);
            zip.start_file(&arc_path, opts)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            zip.write_all(&bytes)
                .map_err(|e| ApiError::internal(e.to_string()))?;
            manifest_entries.push(json!({
                "slot": s.slot,
                "assetId": s.asset_id,
                "commitId": s.commit_id,
                "archivePath": arc_path,
                "blake3Hash": vf.blake3_hash,
                "rawSize": vf.raw_size,
            }));
        }
    }

    let manifest_bytes = serde_json::to_vec_pretty(&json!({
        "schemaVersion": 1,
        "level": "L2",
        "format": "sources",
        "assemblyName": assembly_name,
        "slots": slots,
        "files": manifest_entries,
        "generatedAt": Utc::now().to_rfc3339(),
    }))
    .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.start_file("assembly_manifest.json", opts)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.write_all(&manifest_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.finish()
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let download_url = register_export_artifact(registry, zip_path.clone(), zip_name, "application/zip")?;
    let report = VerificationReportDto {
        ok: true,
        engine: "vault-l2-packager".to_string(),
        vertex_count: None,
        bone_count: None,
        material_count: None,
        missing_textures: Vec::new(),
        warnings: Vec::new(),
        errors: Vec::new(),
        physics_verified: false,
    };

    if let Some(ocid) = outfit_commit_id {
        let _ = engine.db().insert_test_run(
            ocid,
            "assembly_sources",
            "passed",
            &format!("已生成 L2 锁定源码包 ({} 个文件)", manifest_entries.len()),
            Some(&serde_json::to_value(&report).unwrap_or_else(|_| json!({}))),
            Some(&zip_path.to_string_lossy()),
        );
    }

    let _ = complete_job(
        engine,
        job.clone(),
        "L2 源码合装包构建完成",
        Some(json!({
            "downloadUrl": download_url,
            "targetFormat": "sources",
            "fileCount": manifest_entries.len(),
            "verificationReport": report,
        })),
        Some(zip_path.to_string_lossy().to_string()),
    );

    Ok(BuildAssemblyResponse {
        job_id: job.id.clone(),
        status: "succeeded".to_string(),
        target_format: "sources".to_string(),
        download_url: Some(download_url),
        output_asset_id: None,
        output_commit_id: outfit_commit_id.map(ToOwned::to_owned),
        verification_report: Some(report),
    })
}

pub(crate) fn collect_slot_textures(
    files: &[VersionFile],
    pmx_rel: &str,
) -> (HashMap<String, String>, HashMap<String, VersionFile>) {
    let pmx_parent = Path::new(pmx_rel)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let mut hashes = HashMap::new();
    let mut by_norm_ci = HashMap::new();
    for f in files {
        if f.role == FileRole::Texture {
            let rel_norm = normalize_pmx_rel_path(&f.rel_path);
            let rel_ci = rel_norm.to_ascii_lowercase();
            hashes.insert(rel_norm.clone(), f.blake3_hash.clone());
            by_norm_ci.insert(rel_ci, f.clone());
            if !pmx_parent.is_empty() {
                let prefix = format!("{pmx_parent}/");
                if let Some(stripped) = rel_norm.strip_prefix(&prefix) {
                    hashes.insert(stripped.to_string(), f.blake3_hash.clone());
                    by_norm_ci.insert(stripped.to_ascii_lowercase(), f.clone());
                }
            }
        }
    }
    (hashes, by_norm_ci)
}

#[allow(clippy::too_many_arguments)]
fn build_l3_pmx(
    engine: &VaultEngine,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    job: &JobRecord,
    assembly_name: &str,
    slots: &[AssemblySlotInput],
    outfit_commit_id: Option<&str>,
    test_motion_commit_id: Option<&str>,
    save_as_asset_name: Option<&str>,
    allow_texture_rewrite: bool,
) -> Result<BuildAssemblyResponse, ApiError> {
    // Load PMX documents for all slots that contain a PMX
    struct LoadedSlotPmx {
        slot: AssemblySlotInput,
        pmx_bytes: Vec<u8>,
        doc: FullPmxDocument,
        tex_hashes: HashMap<String, String>,
        tex_files_ci: HashMap<String, VersionFile>,
    }

    let mut loaded: Vec<LoadedSlotPmx> = Vec::new();
    for s in slots {
        if cancel_reg.is_cancelled(&job.id) {
            return Err(ApiError::conflict("JOB_CANCELLED: 用户已取消构建任务"));
        }
        let files = engine.db().list_version_files(&s.commit_id)?;
        let Some(pmx_vf) = files
            .iter()
            .filter(|f| f.role == FileRole::Pmx)
            .max_by_key(|f| f.raw_size)
        else {
            continue;
        };
        let pmx_bytes = engine.read_blob(&pmx_vf.blake3_hash)?;
        let doc = parse_full_pmx_bytes(&pmx_bytes)
            .map_err(|e| ApiError::bad_request(format!("槽位 '{}' PMX 解析失败: {e}", s.slot)))?;
        let (tex_hashes, tex_files_ci) = collect_slot_textures(&files, &pmx_vf.rel_path);
        loaded.push(LoadedSlotPmx {
            slot: s.clone(),
            pmx_bytes,
            doc,
            tex_hashes,
            tex_files_ci,
        });
    }

    if loaded.is_empty() {
        return Err(ApiError::bad_request(
            "所选槽位中未找到可合装的 PMX 文件，请改用 sources 源码包导出。",
        ));
    }

    // Base body = first slot with `slot == "body"`, else slot 0
    let base_idx = loaded
        .iter()
        .position(|l| l.slot.slot.eq_ignore_ascii_case("body"))
        .unwrap_or(0);
    let base = loaded.remove(base_idx);

    let mut addons: Vec<PmxAssemblyInput> = Vec::with_capacity(loaded.len());
    let mut addon_tex_maps: HashMap<String, HashMap<String, VersionFile>> = HashMap::new();
    for (idx, item) in loaded.into_iter().enumerate() {
        let label = format!("{}_{}", sanitize_zip_segment(&item.slot.slot), idx + 1);
        addon_tex_maps.insert(label.clone(), item.tex_files_ci);
        addons.push(PmxAssemblyInput {
            label,
            doc: item.doc,
            texture_hashes: item.tex_hashes,
            strip_base_materials: Vec::new(),
        });
    }

    let assembled = assemble_pmx_parts_with_options(
        &base.doc,
        &base.tex_hashes,
        &addons,
        assembly_name,
        &PmxAssemblyOptions {
            allow_texture_rewrite,
        },
    )?;

    // Collect merged texture files (preserving rewritten paths!) for both verification dir & output ZIP/commit
    let mut final_textures: BTreeMap<String, VersionFile> = BTreeMap::new();
    for t in &base.doc.referenced_textures() {
        let norm = normalize_pmx_rel_path(t);
        if let Some(vf) = base.tex_files_ci.get(&norm.to_ascii_lowercase()) {
            final_textures.insert(norm, vf.clone());
        }
    }
    // Map rewritten addon texture paths cleanly
    let mut rewrite_lookup: HashMap<(String, String), String> = HashMap::new();
    for rw in &assembled.verification.texture_rewrites {
        rewrite_lookup.insert(
            (
                rw.source_label.clone(),
                normalize_pmx_rel_path(&rw.original_path).to_ascii_lowercase(),
            ),
            normalize_pmx_rel_path(&rw.rewritten_path),
        );
    }
    for addon in &addons {
        if let Some(tmap) = addon_tex_maps.get(&addon.label) {
            for t in &addon.doc.referenced_textures() {
                let norm = normalize_pmx_rel_path(t);
                let ci = norm.to_ascii_lowercase();
                let target_rel = rewrite_lookup
                    .get(&(addon.label.clone(), ci.clone()))
                    .cloned()
                    .unwrap_or(norm);
                if let Some(vf) = tmap.get(&ci) {
                    final_textures.entry(target_rel).or_insert_with(|| vf.clone());
                }
            }
        }
    }

    // Independent verification pass 1: pure-Rust independent re-parse (`pmx::parse_pmx_bytes`)
    let mut errors = assembled.verification.integrity.out_of_bounds_errors.clone();
    let mut warnings = assembled.verification.warnings.clone();
    let mut missing_textures = Vec::new();
    let mut engine_label = "scanner-pmx/rust-reparse".to_string();

    let reparsed = parse_pmx_bytes(&assembled.pmx_bytes);
    if let Err(ref e) = reparsed {
        errors.push(format!("独立 Rust 重读校验失败: {e}"));
    }
    if !assembled.verification.ok || !assembled.verification.round_trip_verified {
        errors.push("PMX 装配完整性或往返重读校验未通过".to_string());
    }

    let final_tex_ci: HashSet<String> = final_textures
        .keys()
        .map(|k| normalize_pmx_rel_path(k).to_ascii_lowercase())
        .collect();
    for req_tex in &assembled.referenced_textures {
        let norm_ci = normalize_pmx_rel_path(req_tex).to_ascii_lowercase();
        if !final_tex_ci.contains(&norm_ci) {
            missing_textures.push(req_tex.clone());
        }
    }

    // Independent verification pass 2: optional Windows C++ libMMD `mmd-analyzer.exe verify-assembly` (#107)!
    if let Some(bin) = detect_mmd_analyzer_path() {
        if let Ok(tmp) = TempDir::new() {
            let safe_stem = sanitize_zip_segment(assembly_name);
            let out_pmx = tmp.path().join(format!("{safe_stem}.pmx"));
            let base_pmx = tmp.path().join("baseline.pmx");
            if fs::write(&out_pmx, &assembled.pmx_bytes).is_ok()
                && fs::write(&base_pmx, &base.pmx_bytes).is_ok()
            {
                for (rel, vf) in &final_textures {
                    let dst = tmp.path().join(rel);
                    if let Some(p) = dst.parent() {
                        let _ = fs::create_dir_all(p);
                    }
                    if let Ok(tb) = engine.read_blob(&vf.blake3_hash) {
                        let _ = fs::write(&dst, tb);
                    }
                }
                let mut cmd = Command::new(&bin);
                cmd.args([
                    "verify-assembly",
                    "--pmx",
                    &out_pmx.to_string_lossy(),
                    "--baseline",
                    &base_pmx.to_string_lossy(),
                ]);
                if let Some(mcid) = test_motion_commit_id.map(str::trim).filter(|s| !s.is_empty()) {
                    if let Ok(mfiles) = engine.db().list_version_files(mcid) {
                        if let Some(vmd_vf) = mfiles.iter().find(|f| f.role == FileRole::Vmd) {
                            if let Ok(vb) = engine.read_blob(&vmd_vf.blake3_hash) {
                                let vmd_p = tmp.path().join("test_motion.vmd");
                                if fs::write(&vmd_p, vb).is_ok() {
                                    cmd.args(["--vmd", &vmd_p.to_string_lossy()]);
                                }
                            }
                        }
                    }
                }
                if let Ok(out) = cmd.output() {
                    if let Ok(val) = serde_json::from_slice::<Value>(&out.stdout) {
                        engine_label = format!(
                            "scanner-pmx+{}",
                            val.get("backend")
                                .and_then(Value::as_str)
                                .unwrap_or("libmmd-cpp")
                        );
                        if !val.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                            if let Some(errs) = val.get("errors").and_then(Value::as_array) {
                                for e in errs {
                                    if let Some(s) = e.as_str() {
                                        errors.push(format!("[libMMD] {s}"));
                                    }
                                }
                            } else {
                                errors.push("[libMMD] verify-assembly 返回失败".to_string());
                            }
                        }
                        if let Some(warns) = val.get("warnings").and_then(Value::as_array) {
                            for w in warns {
                                if let Some(s) = w.as_str() {
                                    warnings.push(format!("[libMMD] {s}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let verified_ok = errors.is_empty();
    let verification_report = VerificationReportDto {
        ok: verified_ok,
        engine: engine_label,
        vertex_count: Some(assembled.stats.vertex_count as u64),
        bone_count: Some(assembled.stats.bone_count as u64),
        material_count: Some(assembled.stats.material_count as u64),
        missing_textures,
        warnings,
        errors,
        physics_verified: false,
    };

    // Write verified L3 PMX + textures + report into downloadable ZIP in `<vault_root>/exports/`
    let exports_dir = engine.vault_root().join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let safe_name = sanitize_zip_segment(assembly_name);
    let pmx_filename = format!("{safe_name}.pmx");
    let zip_name = format!("{safe_name}_L3_pmx.zip");
    let zip_path = exports_dir.join(format!("asm_pmx_{}_{}.zip", job.id, safe_name));

    let file = File::create(&zip_path).map_err(|e| ApiError::internal(e.to_string()))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);

    zip.start_file(&pmx_filename, opts)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.write_all(&assembled.pmx_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    for (rel, vf) in &final_textures {
        let tb = engine.read_blob(&vf.blake3_hash)?;
        zip.start_file(rel, opts)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        zip.write_all(&tb)
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }

    let report_bytes = serde_json::to_vec_pretty(&json!({
        "schemaVersion": 1,
        "level": "L3",
        "format": "pmx",
        "assemblyName": assembly_name,
        "pmxBlake3": assembled.pmx_blake3,
        "rustVerification": assembled.verification,
        "verificationReport": verification_report,
        "generatedAt": Utc::now().to_rfc3339(),
    }))
    .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.start_file("assembly_verification_report.json", opts)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.write_all(&report_bytes)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    zip.finish()
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let download_url = register_export_artifact(registry, zip_path.clone(), zip_name, "application/zip")?;

    // Optional: save verified L3 output as a derived standalone asset version (reusing textures zero-copy!)
    let mut output_asset_id = None;
    let mut output_commit_id = None;
    if let Some(save_name) = save_as_asset_name.map(str::trim).filter(|s| !s.is_empty()) {
        let (aid, _) = engine.db().upsert_standalone_asset(
            "outfit",
            save_name,
            &format!("assembled://pmx/{}", sanitize_zip_segment(save_name)),
            "assembly_l3_pmx",
            &["L3".to_string(), "pmx".to_string()],
        )?;
        let mut commit_entries = vec![
            SynthesizedCommitEntry {
                rel_path: pmx_filename,
                role: FileRole::Pmx,
                source: CommitEntrySource::RawBytes {
                    bytes: assembled.pmx_bytes.clone(),
                },
            },
            SynthesizedCommitEntry {
                rel_path: "assembly_verification_report.json".to_string(),
                role: FileRole::Other,
                source: CommitEntrySource::RawBytes {
                    bytes: report_bytes,
                },
            },
        ];
        for (rel, vf) in &final_textures {
            commit_entries.push(SynthesizedCommitEntry {
                rel_path: rel.clone(),
                role: FileRole::Texture,
                source: CommitEntrySource::ExistingHash {
                    blake3_hash: vf.blake3_hash.clone(),
                    raw_size: vf.raw_size,
                },
            });
        }
        let cres = engine.create_commit_from_entries(
            &aid,
            "main",
            &[],
            None,
            &format!("L3 校验合装 PMX: {save_name}"),
            false,
            Some("assembly_l3_pmx"),
            commit_entries,
        )?;
        output_asset_id = Some(aid);
        output_commit_id = Some(cres.commit.id);
    }

    // Record `test_runs` on output commit or outfit commit!
    let test_run_target = output_commit_id.as_deref().or(outfit_commit_id);
    if let Some(tid) = test_run_target {
        let _ = engine.db().insert_test_run(
            tid,
            "assembly_pmx_verify",
            if verified_ok { "passed" } else { "failed" },
            &format!(
                "L3 PMX 独立重读校验{} (顶点={}, 骨骼={}, 材质={})",
                if verified_ok { "通过" } else { "失败" },
                assembled.stats.vertex_count,
                assembled.stats.bone_count,
                assembled.stats.material_count,
            ),
            Some(&serde_json::to_value(&verification_report).unwrap_or_else(|_| json!({}))),
            Some(&zip_path.to_string_lossy()),
        );
    }

    if !verified_ok {
        let _ = fail_job(
            engine,
            job.clone(),
            "VERIFICATION_FAILED",
            &verification_report.errors.join("; "),
        );
        return Ok(BuildAssemblyResponse {
            job_id: job.id.clone(),
            status: "failed".to_string(),
            target_format: "pmx".to_string(),
            download_url: Some(download_url),
            output_asset_id,
            output_commit_id,
            verification_report: Some(verification_report),
        });
    }

    let _ = complete_job(
        engine,
        job.clone(),
        "L3 PMX 装配并通过独立重读校验",
        Some(json!({
            "downloadUrl": download_url,
            "targetFormat": "pmx",
            "outputAssetId": output_asset_id,
            "outputCommitId": output_commit_id,
            "verificationReport": verification_report,
        })),
        Some(zip_path.to_string_lossy().to_string()),
    );

    Ok(BuildAssemblyResponse {
        job_id: job.id.clone(),
        status: "succeeded".to_string(),
        target_format: "pmx".to_string(),
        download_url: Some(download_url),
        output_asset_id,
        output_commit_id,
        verification_report: Some(verification_report),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_l3_blend(
    engine: &VaultEngine,
    settings: &AppSettings,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    job: &JobRecord,
    assembly_name: &str,
    slots: &[AssemblySlotInput],
    outfit_commit_id: Option<&str>,
    save_as_asset_name: Option<&str>,
) -> Result<BuildAssemblyResponse, ApiError> {
    if !blender_available_on_host(settings) {
        return Err(ApiError::bad_request(
            "BLENDER_UNAVAILABLE: .blend L3 装配需要 Windows 本机安装并配置 Blender（NAS 无头模式仅支持 sources 与纯 Rust PMX 装配）",
        ));
    }

    let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let mut blend_paths: Vec<(String, PathBuf)> = Vec::new();
    for (idx, s) in slots.iter().enumerate() {
        if cancel_reg.is_cancelled(&job.id) {
            return Err(ApiError::conflict("JOB_CANCELLED: 用户已取消构建任务"));
        }
        let files = engine.db().list_version_files(&s.commit_id)?;
        let Some(blend_vf) = files
            .iter()
            .filter(|f| f.role == FileRole::Blend)
            .max_by_key(|f| f.raw_size)
        else {
            continue;
        };
        let bytes = engine.read_blob(&blend_vf.blake3_hash)?;
        let dst = tmp.path().join(format!("{:02}_{}.blend", idx, sanitize_zip_segment(&s.slot)));
        fs::write(&dst, &bytes).map_err(|e| ApiError::internal(e.to_string()))?;
        blend_paths.push((s.slot.clone(), dst));
    }

    if blend_paths.len() < 2 {
        return Err(ApiError::bad_request(
            ".blend L3 装配至少需要 1 个基础素体 .blend 与 1 个部件 .blend",
        ));
    }

    let base_idx = blend_paths
        .iter()
        .position(|(slot, _)| slot.eq_ignore_ascii_case("body"))
        .unwrap_or(0);
    let (_, base_blend) = blend_paths.remove(base_idx);
    let part_blends: Vec<PathBuf> = blend_paths.into_iter().map(|(_, p)| p).collect();

    let exports_dir = engine.vault_root().join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let safe_name = sanitize_zip_segment(assembly_name);
    let out_blend = exports_dir.join(format!("asm_blend_{}_{}.blend", job.id, safe_name));

    let py_res = run_python_assemble_blend(
        &settings.python_path,
        &base_blend,
        &part_blends,
        &out_blend,
        &[],
        Some(settings.blender_path.trim()),
    )
    .map_err(ApiError::bad_request)?;

    let ok = py_res.get("ok").and_then(Value::as_bool).unwrap_or(false)
        && py_res.get("verified").and_then(Value::as_bool).unwrap_or(false)
        && out_blend.is_file();

    let ver_obj = py_res.get("verification");
    let warnings: Vec<String> = ver_obj
        .and_then(|v| v.get("warnings"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
        .unwrap_or_default();
    let mut errors: Vec<String> = ver_obj
        .and_then(|v| v.get("errors"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
        .unwrap_or_default();
    if !ok && errors.is_empty() {
        errors.push(
            py_res
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Blender L3 装配或二次重开校验失败")
                .to_string(),
        );
    }

    let report = VerificationReportDto {
        ok,
        engine: "blender-reopen-verify".to_string(),
        vertex_count: None,
        bone_count: py_res.get("baseBoneCount").and_then(Value::as_u64),
        material_count: None,
        missing_textures: ver_obj
            .and_then(|v| v.get("missingImages"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
            .unwrap_or_default(),
        warnings,
        errors,
        physics_verified: false,
    };

    let download_url = if out_blend.is_file() {
        Some(register_export_artifact(
            registry,
            out_blend.clone(),
            format!("{safe_name}_L3.blend"),
            "application/octet-stream",
        )?)
    } else {
        None
    };

    let mut output_asset_id = None;
    let mut output_commit_id = None;
    if ok {
        if let Some(save_name) = save_as_asset_name.map(str::trim).filter(|s| !s.is_empty()) {
            let blend_bytes = fs::read(&out_blend).map_err(|e| ApiError::internal(e.to_string()))?;
            let (aid, _) = engine.db().upsert_standalone_asset(
                "outfit",
                save_name,
                &format!("assembled://blend/{}", sanitize_zip_segment(save_name)),
                "assembly_l3_blend",
                &["L3".to_string(), "blend".to_string()],
            )?;
            let cres = engine.create_commit_from_entries(
                &aid,
                "main",
                &[],
                None,
                &format!("L3 Blender 校验合装: {save_name}"),
                false,
                Some("assembly_l3_blend"),
                vec![SynthesizedCommitEntry {
                    rel_path: format!("{safe_name}.blend"),
                    role: FileRole::Blend,
                    source: CommitEntrySource::RawBytes { bytes: blend_bytes },
                }],
            )?;
            output_asset_id = Some(aid);
            output_commit_id = Some(cres.commit.id);
        }
    }

    if let Some(tid) = output_commit_id.as_deref().or(outfit_commit_id) {
        let _ = engine.db().insert_test_run(
            tid,
            "assembly_blend_verify",
            if ok { "passed" } else { "failed" },
            if ok {
                "L3 Blender 装配并通过独立重开与姿态校验"
            } else {
                "L3 Blender 装配校验失败"
            },
            Some(&py_res),
            Some(&out_blend.to_string_lossy()),
        );
    }

    if !ok {
        let _ = fail_job(engine, job.clone(), "BLENDER_VERIFY_FAILED", &report.errors.join("; "));
        return Ok(BuildAssemblyResponse {
            job_id: job.id.clone(),
            status: "failed".to_string(),
            target_format: "blend".to_string(),
            download_url,
            output_asset_id,
            output_commit_id,
            verification_report: Some(report),
        });
    }

    let _ = complete_job(
        engine,
        job.clone(),
        "L3 Blender 装配并通过重开校验",
        Some(json!({
            "downloadUrl": download_url,
            "targetFormat": "blend",
            "outputAssetId": output_asset_id,
            "outputCommitId": output_commit_id,
            "verificationReport": report,
        })),
        Some(out_blend.to_string_lossy().to_string()),
    );

    Ok(BuildAssemblyResponse {
        job_id: job.id.clone(),
        status: "succeeded".to_string(),
        target_format: "blend".to_string(),
        download_url,
        output_asset_id,
        output_commit_id,
        verification_report: Some(report),
    })
}

// -----------------------------------------------------------------------------
// M9: Cross-Character Adaptation Creation (`POST /api/v2/adaptations`)
// -----------------------------------------------------------------------------

pub fn create_adaptation_v2(
    engine: &VaultEngine,
    req: CreateAdaptationRequest,
) -> Result<CreateAdaptationResponse, ApiError> {
    let target_char = req.target_character.trim();
    if target_char.is_empty() {
        return Err(ApiError::bad_request("targetCharacter cannot be empty"));
    }

    let (source_asset_id, _) = engine.db().resolve_asset_ids(&req.source_asset_id)?;
    let source_asset = engine.db().get_asset_record(&source_asset_id)?;
    let source_ver = engine.db().get_version(&req.source_commit_id)?;
    let source_files = engine.db().list_version_files(&req.source_commit_id)?;

    let adapt_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{} [适配:{}]", source_asset.name, target_char));

    let kind = if source_asset.kind == "part" {
        "part"
    } else {
        "outfit"
    };
    let tags = vec![
        "adaptation".to_string(),
        target_char.to_string(),
        format!("from:{}", source_asset.name),
    ];
    let work_dir_uri = format!(
        "adaptation://{}/{}/{}",
        source_asset_id,
        sanitize_zip_segment(target_char),
        sanitize_zip_segment(&adapt_name)
    );
    let (new_asset_id, _) = engine.db().upsert_standalone_asset(
        kind,
        &adapt_name,
        &work_dir_uri,
        "adaptation",
        &tags,
    )?;

    // Reuse 100% of source files zero-copy + add adaptation provenance manifest!
    let mut entries: Vec<SynthesizedCommitEntry> = source_files
        .iter()
        .filter(|f| f.rel_path != "adaptation_manifest.json")
        .map(|f| SynthesizedCommitEntry {
            rel_path: f.rel_path.clone(),
            role: f.role,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: f.blake3_hash.clone(),
                raw_size: f.raw_size,
            },
        })
        .collect();

    let manifest_bytes = serde_json::to_vec_pretty(&json!({
        "schemaVersion": 1,
        "origin": "adaptation",
        "sourceAssetId": source_asset_id,
        "sourceAssetName": source_asset.name,
        "sourceCommitId": req.source_commit_id,
        "sourceVersionLabel": source_ver.version_label,
        "targetCharacter": target_char,
        "notes": req.notes.clone().unwrap_or_default(),
        "createdAt": Utc::now().to_rfc3339(),
    }))
    .map_err(|e| ApiError::internal(e.to_string()))?;

    entries.push(SynthesizedCommitEntry {
        rel_path: "adaptation_manifest.json".to_string(),
        role: FileRole::Other,
        source: CommitEntrySource::RawBytes {
            bytes: manifest_bytes,
        },
    });

    let cres = engine.create_commit_from_entries(
        &new_asset_id,
        "main",
        &[],
        None,
        &format!(
            "跨角色适配分支: {} -> {} ({})",
            source_asset.name,
            target_char,
            req.notes.as_deref().unwrap_or("保留原件溯源")
        ),
        false,
        Some(&format!("adaptation:{}", req.source_commit_id)),
        entries,
    )?;

    engine.db().replace_commit_dependencies(
        &cres.commit.id,
        &[DependencyRecord {
            id: Uuid::new_v4().to_string(),
            owner_commit_id: cres.commit.id.clone(),
            target_asset_id: source_asset_id,
            target_commit_id: req.source_commit_id,
            role: "adapted_from".to_string(),
            required: false,
            rel_path_override: None,
            notes: format!("Target character: {target_char}"),
        }],
    )?;

    Ok(CreateAdaptationResponse {
        asset_id: new_asset_id,
        commit_id: cres.commit.id,
        version_label: cres.commit.version_label,
        origin: "adaptation".to_string(),
    })
}

// -----------------------------------------------------------------------------
// Job Listing, Polling & Cancellation
// -----------------------------------------------------------------------------

pub fn list_saved_assemblies_v2(
    engine: &VaultEngine,
) -> Result<Vec<SavedAssemblySummary>, ApiError> {
    Ok(engine.list_saved_assemblies()?)
}

pub(crate) struct LoadedPmxSlotForCompose {
    pub label: String,
    pub doc: FullPmxDocument,
    pub tex_hashes: HashMap<String, String>,
    pub tex_files_ci: HashMap<String, VersionFile>,
    pub strip_base_materials: Vec<usize>,
}

pub(crate) struct AssembledPmxForCompose {
    pub pmx_bytes: Vec<u8>,
    pub stats: scanner_pmx::pmx::PmxQuickStats,
    pub final_textures: BTreeMap<String, VersionFile>,
    pub rewritten_paths: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub missing_textures: Vec<String>,
    pub verification: scanner_pmx::pmx_codec::AssemblyVerificationReport,
}

/// Shared pure-Rust PMX assembly + texture rewrite + independent re-parse helper used by
/// branch composition sync (`v2_branch_compose.rs`).
pub(crate) fn assemble_pmx_from_slot_docs(
    base_doc: &FullPmxDocument,
    base_tex_hashes: &HashMap<String, String>,
    base_tex_files_ci: &HashMap<String, VersionFile>,
    addons_loaded: Vec<LoadedPmxSlotForCompose>,
    assembly_name: &str,
    allow_texture_rewrite: bool,
) -> Result<AssembledPmxForCompose, ApiError> {
    let mut addons: Vec<PmxAssemblyInput> = Vec::with_capacity(addons_loaded.len());
    let mut addon_tex_maps: HashMap<String, HashMap<String, VersionFile>> = HashMap::new();
    for item in addons_loaded {
        addon_tex_maps.insert(item.label.clone(), item.tex_files_ci);
        addons.push(PmxAssemblyInput {
            label: item.label,
            doc: item.doc,
            texture_hashes: item.tex_hashes,
            strip_base_materials: item.strip_base_materials,
        });
    }

    let assembled = assemble_pmx_parts_with_options(
        base_doc,
        base_tex_hashes,
        &addons,
        assembly_name,
        &PmxAssemblyOptions {
            allow_texture_rewrite,
        },
    )?;

    let mut final_textures: BTreeMap<String, VersionFile> = BTreeMap::new();
    for t in &base_doc.referenced_textures() {
        let norm = normalize_pmx_rel_path(t);
        if let Some(vf) = base_tex_files_ci.get(&norm.to_ascii_lowercase()) {
            final_textures.insert(norm, vf.clone());
        }
    }

    let mut rewrite_lookup: HashMap<(String, String), String> = HashMap::new();
    let mut rewritten_paths = Vec::new();
    for rw in &assembled.verification.texture_rewrites {
        let rewritten = normalize_pmx_rel_path(&rw.rewritten_path);
        rewritten_paths.push(rewritten.clone());
        rewrite_lookup.insert(
            (
                rw.source_label.clone(),
                normalize_pmx_rel_path(&rw.original_path).to_ascii_lowercase(),
            ),
            rewritten,
        );
    }

    for addon in &addons {
        if let Some(tmap) = addon_tex_maps.get(&addon.label) {
            for t in &addon.doc.referenced_textures() {
                let norm = normalize_pmx_rel_path(t);
                let ci = norm.to_ascii_lowercase();
                let target_rel = rewrite_lookup
                    .get(&(addon.label.clone(), ci.clone()))
                    .cloned()
                    .unwrap_or(norm);
                if let Some(vf) = tmap.get(&ci) {
                    final_textures
                        .entry(target_rel)
                        .or_insert_with(|| vf.clone());
                }
            }
        }
    }

    let mut errors = assembled.verification.integrity.out_of_bounds_errors.clone();
    let warnings = assembled.verification.warnings.clone();
    let mut missing_textures = Vec::new();

    if let Err(e) = parse_pmx_bytes(&assembled.pmx_bytes) {
        errors.push(format!("独立 Rust 重读校验失败: {e}"));
    }
    if !assembled.verification.ok || !assembled.verification.round_trip_verified {
        errors.push("PMX 装配完整性或往返重读校验未通过".to_string());
    }

    let final_tex_ci: HashSet<String> = final_textures
        .keys()
        .map(|k| normalize_pmx_rel_path(k).to_ascii_lowercase())
        .collect();
    for req_tex in &assembled.referenced_textures {
        let norm_ci = normalize_pmx_rel_path(req_tex).to_ascii_lowercase();
        if !final_tex_ci.contains(&norm_ci) {
            missing_textures.push(req_tex.clone());
        }
    }

    Ok(AssembledPmxForCompose {
        pmx_bytes: assembled.pmx_bytes,
        stats: assembled.stats,
        final_textures,
        rewritten_paths,
        errors,
        warnings,
        missing_textures,
        verification: assembled.verification,
    })
}

pub fn list_jobs_v2(engine: &VaultEngine, limit: usize) -> Result<Vec<JobStatusDto>, ApiError> {
    let list = engine.db().list_jobs(limit.clamp(1, 200))?;
    Ok(list.into_iter().map(JobStatusDto::from).collect())
}

pub fn get_job_v2(engine: &VaultEngine, job_id: &str) -> Result<JobStatusDto, ApiError> {
    Ok(JobStatusDto::from(engine.db().get_job(job_id)?))
}

pub fn cancel_job_v2(
    engine: &VaultEngine,
    cancel_reg: &JobCancelRegistry,
    job_id: &str,
) -> Result<JobStatusDto, ApiError> {
    Ok(JobStatusDto::from(cancel_job_record(engine, cancel_reg, job_id)?))
}
