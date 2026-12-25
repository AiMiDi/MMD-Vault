use crate::api_types::VerifyCommitAssemblyRequest;
use crate::python_bridge::{
    parse_assemble_prune_summary, parse_consistency_report, run_python_assemble_blend,
    run_python_verify_assembly, BlendVerifyOptions,
};
use crate::security::validate_allowed_file_path;
use crate::service::ApiError;
use crate::v2_downloads::{DownloadAndRestoreRegistry, ReadyDownloadArtifact};
use crate::v2_jobs::{cancel_job_record, complete_job, fail_job, start_job, JobCancelRegistry};
use crate::v2_m4l::detect_mmd_analyzer_path;
use crate::v2_media::MediaTrackItemDto;
use crate::v2_parts::select_commit_author_docs;
use chrono::{Duration, Utc};
use scanner_pmx::pmx::{normalize_pmx_rel_path, parse_pmx_bytes};
use scanner_pmx::pmx_codec::{
    assemble_pmx_parts_with_options_and_manifests, extract_pmx_part, parse_full_pmx_bytes,
    FullPmxDocument, PmxAssemblyInput, PmxAssemblyMode, PmxAssemblyOptions,
    PmxDisplayFramePolicy, PmxExactRestoreManifest, PmxModelInfoOverride, PmxTexturePolicy,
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
    is_author_doc_rel_path, validate_assembly_hooks, AppSettings, ArmatureMergePolicy,
    AssemblyConsistencyReport, AssemblyRecipeMode, AssemblyRecipeV1, AssemblySlotRecord,
    BlenderAssemblyRecipe, CasStore, CommitEntrySource, DependencyRecord, FileRole, JobRecord,
    MediaTrackRecord, PartSlotDefinition, PartSlotRole, SavedAssemblySummary, SlotAssemblyOverride,
    SynthesizedCommitEntry, VaultEngine, VersionFile,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_asset_id: Option<String>,
    #[serde(default)]
    pub parameters: Option<Value>,
}

fn slot_occurrence_id(slot: &AssemblySlotInput) -> Option<String> {
    slot.occurrence_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            slot.parameters
                .as_ref()
                .and_then(|v| v.get("occurrenceId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn slot_part_asset_id(slot: &AssemblySlotInput) -> Option<String> {
    slot.part_asset_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            slot.parameters
                .as_ref()
                .and_then(|v| v.get("partAssetId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
}

struct GroupedSlotInput {
    slot: AssemblySlotInput,
    occurrence_ids: Vec<String>,
    slot_override: SlotAssemblyOverride,
}

fn merge_slot_override(dst: &mut SlotAssemblyOverride, src: &SlotAssemblyOverride) {
    for item in &src.hide_base_objects {
        if !item.trim().is_empty() && !dst.hide_base_objects.contains(item) {
            dst.hide_base_objects.push(item.clone());
        }
    }
    for item in &src.strip_base_materials {
        if !item.trim().is_empty() && !dst.strip_base_materials.contains(item) {
            dst.strip_base_materials.push(item.clone());
        }
    }
    if src.armature_merge_policy.is_some() {
        dst.armature_merge_policy = src.armature_merge_policy;
    }
    for (k, v) in &src.bone_remap_map {
        dst.bone_remap_map.insert(k.clone(), v.clone());
    }
    if src.allow_texture_rewrite.is_some() {
        dst.allow_texture_rewrite = src.allow_texture_rewrite;
    }
    for item in &src.overlay_paths {
        if !item.trim().is_empty() && !dst.overlay_paths.contains(item) {
            dst.overlay_paths.push(item.clone());
        }
    }
    for (k, v) in &src.extra_options {
        dst.extra_options.insert(k.clone(), v.clone());
    }
}

/// Groups multiple L1 slice selections sharing `(slot_ci, commit_id)` so unextracted source
/// commits are never merged K times in `build_l3_pmx` or `build_l3_blend`.
fn group_assembly_slots(
    slots: &[AssemblySlotInput],
    recipe: Option<&AssemblyRecipeV1>,
) -> Vec<GroupedSlotInput> {
    let mut groups: Vec<GroupedSlotInput> = Vec::new();
    let mut key_to_idx: HashMap<(String, String), usize> = HashMap::new();
    for s in slots {
        let key = (
            s.slot.trim().to_ascii_lowercase(),
            s.commit_id.trim().to_string(),
        );
        let ov = extract_slot_override_from_params_and_recipe(&s.slot, s.parameters.as_ref(), recipe);
        let occ_id = slot_occurrence_id(s);
        if let Some(&idx) = key_to_idx.get(&key) {
            let g = &mut groups[idx];
            if let Some(oid) = occ_id {
                if !g.occurrence_ids.contains(&oid) {
                    g.occurrence_ids.push(oid);
                }
            }
            merge_slot_override(&mut g.slot_override, &ov);
        } else {
            let idx = groups.len();
            key_to_idx.insert(key, idx);
            groups.push(GroupedSlotInput {
                slot: s.clone(),
                occurrence_ids: occ_id.into_iter().collect(),
                slot_override: ov,
            });
        }
    }
    groups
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
    #[serde(default)]
    pub recipe: Option<AssemblyRecipeV1>,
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
    #[serde(default)]
    pub recipe: Option<AssemblyRecipeV1>,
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
    #[serde(default)]
    pub recipe: Option<AssemblyRecipeV1>,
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
    #[serde(default)]
    pub preserved_doc_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consistency_report: Option<AssemblyConsistencyReport>,
}

impl VerificationReportDto {
    pub fn simple(ok: bool, engine: impl Into<String>) -> Self {
        Self {
            ok,
            engine: engine.into(),
            vertex_count: None,
            bone_count: None,
            material_count: None,
            missing_textures: Vec::new(),
            warnings: Vec::new(),
            errors: Vec::new(),
            physics_verified: false,
            exact_restore_attempted: false,
            exact_restore_verified: false,
            source_blake3: None,
            output_blake3: None,
            fallback_to_free_compose: false,
            fallback_reason: None,
            preserved_extra_assets: Vec::new(),
            preserved_doc_files: Vec::new(),
            consistency_report: None,
        }
    }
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
    #[serde(default)]
    pub preserved_doc_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consistency_report: Option<AssemblyConsistencyReport>,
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

pub(crate) fn load_slot_registry_map(
    engine: &VaultEngine,
) -> HashMap<String, PartSlotDefinition> {
    engine
        .db()
        .get_part_slot_registry()
        .unwrap_or_default()
        .into_iter()
        .map(|d| (d.key.to_ascii_lowercase(), d))
        .collect()
}

pub(crate) fn resolve_base_slot_key<'a>(
    recipe: Option<&'a AssemblyRecipeV1>,
    slot_keys: &[String],
    registry: &HashMap<String, PartSlotDefinition>,
) -> String {
    if let Some(r) = recipe {
        let explicit = r.base_slot.trim().to_ascii_lowercase();
        if !explicit.is_empty()
            && slot_keys
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&explicit))
        {
            return explicit;
        }
    }
    if slot_keys.iter().any(|k| k.eq_ignore_ascii_case("body")) {
        return "body".to_string();
    }
    if let Some(first_base) = slot_keys.iter().find(|k| {
        registry
            .get(&k.to_ascii_lowercase())
            .map(|d| d.role == PartSlotRole::Base)
            .unwrap_or(false)
    }) {
        return first_base.to_ascii_lowercase();
    }
    slot_keys
        .first()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "body".to_string())
}

pub(crate) fn resolve_strip_base_materials_for_doc(
    base_doc: &FullPmxDocument,
    specs: &[String],
) -> Vec<usize> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in specs {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(idx) = trimmed.parse::<usize>() {
            if idx < base_doc.materials.len() && seen.insert(idx) {
                out.push(idx);
            }
            continue;
        }
        let target_ci = trimmed.to_ascii_lowercase();
        for (idx, mat) in base_doc.materials.iter().enumerate() {
            let jp = mat.name_jp.trim().to_ascii_lowercase();
            let en = mat.name_en.trim().to_ascii_lowercase();
            if (jp == target_ci || en == target_ci) && seen.insert(idx) {
                out.push(idx);
            }
        }
    }
    out
}

pub(crate) fn extract_slot_override_from_params_and_recipe(
    slot_key: &str,
    parameters: Option<&Value>,
    recipe: Option<&AssemblyRecipeV1>,
) -> SlotAssemblyOverride {
    let mut out = SlotAssemblyOverride::default();

    // Lower precedence: `AssemblySlotInput.parameters`
    if let Some(obj) = parameters.and_then(Value::as_object) {
        if let Some(arr) = obj.get("hideBaseObjects").and_then(Value::as_array) {
            out.hide_base_objects = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(arr) = obj.get("stripBaseMaterials").and_then(Value::as_array) {
            out.strip_base_materials = arr
                .iter()
                .filter_map(|v| {
                    v.as_str()
                        .map(|s| s.trim().to_string())
                        .or_else(|| v.as_u64().map(|n| n.to_string()))
                })
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(pol_val) = obj.get("armatureMergePolicy") {
            if let Ok(pol) = serde_json::from_value::<ArmatureMergePolicy>(pol_val.clone()) {
                out.armature_merge_policy = Some(pol);
            }
        }
        if let Some(map_obj) = obj.get("boneRemapMap").and_then(Value::as_object) {
            for (k, v) in map_obj {
                if let Some(dst) = v.as_str() {
                    out.bone_remap_map.insert(k.clone(), dst.to_string());
                }
            }
        }
        if let Some(flag) = obj.get("allowTextureRewrite").and_then(Value::as_bool) {
            out.allow_texture_rewrite = Some(flag);
        }
        if let Some(arr) = obj.get("overlayPaths").and_then(Value::as_array) {
            out.overlay_paths = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }

    // Higher precedence: `recipe.slots[slot]`
    if let Some(r) = recipe {
        let slot_ci = slot_key.trim().to_ascii_lowercase();
        let ov_opt = r.slots.get(slot_key).or_else(|| {
            r.slots
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase() == slot_ci)
                .map(|(_, v)| v)
        });
        if let Some(ov) = ov_opt {
            for item in &ov.hide_base_objects {
                if !item.trim().is_empty() && !out.hide_base_objects.contains(item) {
                    out.hide_base_objects.push(item.clone());
                }
            }
            for item in &ov.strip_base_materials {
                if !item.trim().is_empty() && !out.strip_base_materials.contains(item) {
                    out.strip_base_materials.push(item.clone());
                }
            }
            if ov.armature_merge_policy.is_some() {
                out.armature_merge_policy = ov.armature_merge_policy;
            }
            for (k, v) in &ov.bone_remap_map {
                out.bone_remap_map.insert(k.clone(), v.clone());
            }
            if ov.allow_texture_rewrite.is_some() {
                out.allow_texture_rewrite = ov.allow_texture_rewrite;
            }
            for item in &ov.overlay_paths {
                if !item.trim().is_empty() && !out.overlay_paths.contains(item) {
                    out.overlay_paths.push(item.clone());
                }
            }
            for (k, v) in &ov.extra_options {
                out.extra_options.insert(k.clone(), v.clone());
            }
        }
    }

    out
}

pub(crate) fn load_pmx_exact_restore_manifest(
    engine: &VaultEngine,
    commit_files: &[VersionFile],
) -> Option<PmxExactRestoreManifest> {
    let mf = commit_files.iter().find(|f| {
        Path::new(&f.rel_path)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("pmx_exact_restore_manifest.json"))
            .unwrap_or(false)
    })?;
    let bytes = engine.read_blob(&mf.blake3_hash).ok()?;
    serde_json::from_slice::<PmxExactRestoreManifest>(&bytes).ok()
}

pub(crate) fn check_exact_restore_eligible(
    parts: &[(Option<&PmxExactRestoreManifest>, &str)],
    strip_base_materials_active: bool,
) -> bool {
    if strip_base_materials_active || parts.is_empty() {
        return false;
    }
    let Some((Some(first_mf), first_hash)) = parts.first() else {
        return false;
    };
    if !first_hash.eq_ignore_ascii_case(&first_mf.part_mapping.part_pmx_blake3) {
        return false;
    }
    let mut covered: HashSet<usize> = HashSet::new();
    for &idx in &first_mf.part_mapping.material_old_indices {
        if !covered.insert(idx) {
            return false;
        }
    }
    for (mf_opt, pmx_hash) in parts.iter().skip(1) {
        let Some(mf) = mf_opt else {
            return false;
        };
        if mf.source_commit_id != first_mf.source_commit_id
            || !mf
                .source_pmx_blake3
                .eq_ignore_ascii_case(&first_mf.source_pmx_blake3)
            || !pmx_hash.eq_ignore_ascii_case(&mf.part_mapping.part_pmx_blake3)
        {
            return false;
        }
        for &idx in &mf.part_mapping.material_old_indices {
            if !covered.insert(idx) {
                return false;
            }
        }
    }
    covered.len() == first_mf.material_count
        && (0..first_mf.material_count).all(|i| covered.contains(&i))
}

pub(crate) fn pmx_options_from_recipe(
    recipe: Option<&AssemblyRecipeV1>,
    allow_texture_rewrite: bool,
    base_slot_key: Option<String>,
) -> PmxAssemblyOptions {
    let Some(r) = recipe else {
        return PmxAssemblyOptions {
            allow_texture_rewrite,
            base_slot_key,
            ..Default::default()
        };
    };
    let mode = match r.mode {
        AssemblyRecipeMode::ExactRestore => PmxAssemblyMode::ExactRestore,
        AssemblyRecipeMode::FreeCompose | AssemblyRecipeMode::FileOverlay => {
            PmxAssemblyMode::FreeCompose
        }
    };
    let pmx_cfg = r.pmx.as_ref();
    let texture_policy = pmx_cfg.map(|p| match p.texture_policy {
        vault_core::PmxTexturePolicy::PreserveAliases => PmxTexturePolicy::PreserveAliases,
        vault_core::PmxTexturePolicy::Dedup => PmxTexturePolicy::Dedup,
        vault_core::PmxTexturePolicy::RewriteOnCollision => PmxTexturePolicy::RewriteOnCollision,
    });
    let display_frame_policy = pmx_cfg
        .map(|p| match p.display_frame_policy {
            vault_core::PmxDisplayFramePolicy::MergeByName => PmxDisplayFramePolicy::MergeByName,
            vault_core::PmxDisplayFramePolicy::Prefix => PmxDisplayFramePolicy::Prefix,
        })
        .unwrap_or(PmxDisplayFramePolicy::MergeByName);
    let model_info = pmx_cfg
        .and_then(|p| p.model_info.as_ref())
        .map(|mi| PmxModelInfoOverride {
            preserve_from_base: mi.preserve_from_base,
            name_jp: mi.name_jp.clone(),
            name_en: mi.name_en.clone(),
            comment_jp: mi.comment_jp.clone(),
            comment_en: mi.comment_en.clone(),
        });
    PmxAssemblyOptions {
        allow_texture_rewrite,
        mode,
        strict_exact_restore: r.strict_exact_restore,
        material_draw_order: pmx_cfg
            .map(|p| p.material_draw_order.clone())
            .unwrap_or_default(),
        model_info,
        texture_policy,
        display_frame_policy,
        extra_asset_paths: pmx_cfg
            .map(|p| p.extra_asset_paths.clone())
            .unwrap_or_default(),
        base_slot_key,
    }
}

/// Validates allow-listed assembly hooks BEFORE invoking Blender.
/// Validates hook filenames without touching the filesystem or requiring desktop mode.
/// Must be called on EVERY recipe write/ingest boundary (`upsert_branch_composition_v2`,
/// `save_assembly_v2`, `build_assembly_v2`, `preview_branch_sync_v2`, `execute_branch_sync_v2`,
/// and `import_synced_compositions`).
pub(crate) fn validate_recipe_hooks_only(recipe: Option<&AssemblyRecipeV1>) -> Result<(), ApiError> {
    let Some(hooks) = recipe.and_then(|r| r.hooks.as_ref()) else {
        return Ok(());
    };
    if !hooks.has_any() {
        return Ok(());
    }
    validate_assembly_hooks(hooks).map_err(|e| ApiError::bad_request_code("INVALID_HOOK_NAME", e))
}

/// Validates a user/recipe-supplied `referenceBlendPath` against allowed local roots
/// (`workspace_root`, `vault_root`, `engine.vault_root()`), explicitly rejecting UNC/SMB paths.
pub(crate) fn validate_allowed_reference_blend_path(
    engine: &VaultEngine,
    settings: &AppSettings,
    raw_path: &str,
) -> Result<PathBuf, ApiError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request_code(
            "INVALID_REFERENCE_PATH",
            "referenceBlendPath cannot be empty",
        ));
    }
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err(ApiError::bad_request_code(
            "INVALID_REFERENCE_PATH",
            format!("UNC/network referenceBlendPath is forbidden: '{trimmed}'"),
        ));
    }
    let mut allowed_roots = Vec::new();
    if !settings.workspace_root.trim().is_empty() {
        allowed_roots.push(PathBuf::from(settings.workspace_root.trim()));
    }
    if !settings.vault_root.trim().is_empty() {
        allowed_roots.push(PathBuf::from(settings.vault_root.trim()));
    }
    allowed_roots.push(engine.vault_root().to_path_buf());
    let validated = validate_allowed_file_path(trimmed, &allowed_roots).map_err(|e| {
        ApiError::forbidden(format!("referenceBlendPath rejected: {e}"))
    })?;
    if !validated
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("blend"))
    {
        return Err(ApiError::bad_request_code(
            "INVALID_REFERENCE_PATH",
            format!("referenceBlendPath must point to a .blend file: '{trimmed}'"),
        ));
    }
    Ok(validated)
}

/// Validates `recipe.blender.verify.referenceBlendPath` when set, returning `Ok(())` when absent.
pub(crate) fn validate_recipe_reference_blend_path(
    engine: &VaultEngine,
    settings: &AppSettings,
    recipe: Option<&AssemblyRecipeV1>,
) -> Result<(), ApiError> {
    let Some(raw_ref) = recipe
        .and_then(|r| r.blender.as_ref())
        .and_then(|b| b.verify.as_ref())
        .and_then(|v| v.reference_blend_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let _ = validate_allowed_reference_blend_path(engine, settings, raw_ref)?;
    Ok(())
}

/// Rejects invalid hook names (`INVALID_HOOK_NAME`), non-desktop execution (`HOOKS_DESKTOP_ONLY`),
/// and symlinks/paths escaping `<vault_root>/assembly_hooks` (`HOOK_PATH_INVALID`).
pub(crate) fn validate_and_resolve_hooks_dir(
    engine: &VaultEngine,
    runtime_mode: &str,
    recipe: Option<&AssemblyRecipeV1>,
) -> Result<Option<PathBuf>, ApiError> {
    let Some(hooks) = recipe.and_then(|r| r.hooks.as_ref()) else {
        return Ok(None);
    };
    if !hooks.has_any() {
        return Ok(None);
    }
    validate_assembly_hooks(hooks)
        .map_err(|e| ApiError::bad_request_code("INVALID_HOOK_NAME", e))?;
    if runtime_mode != "desktop" {
        return Err(ApiError::bad_request_code(
            "HOOKS_DESKTOP_ONLY",
            "自定义装配钩子脚本仅允许在 Windows 桌面端运行",
        ));
    }

    let hooks_dir = engine.vault_root().join("assembly_hooks");
    if !hooks_dir.is_dir() {
        return Err(ApiError::bad_request_code(
            "HOOK_NOT_FOUND",
            format!(
                "装配钩子目录不存在: {}",
                hooks_dir.to_string_lossy()
            ),
        ));
    }
    let hooks_dir_canon = fs::canonicalize(&hooks_dir)
        .map_err(|e| ApiError::bad_request_code("HOOK_PATH_INVALID", e.to_string()))?;

    for name in [
        hooks.pre_merge.as_deref(),
        hooks.post_merge.as_deref(),
        hooks.post_verify.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let candidate = hooks_dir_canon.join(trimmed);
        let resolved = fs::canonicalize(&candidate).map_err(|_| {
            ApiError::bad_request_code(
                "HOOK_NOT_FOUND",
                format!("找不到装配钩子脚本: {trimmed}"),
            )
        })?;
        if resolved.parent() != Some(hooks_dir_canon.as_path()) {
            return Err(ApiError::bad_request_code(
                "INVALID_HOOK_NAME",
                format!("钩子脚本路径越界被拒绝: {trimmed}"),
            ));
        }
        if !resolved.is_file() {
            return Err(ApiError::bad_request_code(
                "HOOK_NOT_FOUND",
                format!("装配钩子不是有效文件: {trimmed}"),
            ));
        }
    }

    Ok(Some(hooks_dir_canon))
}

pub(crate) fn build_effective_blender_recipe(
    recipe: Option<&AssemblyRecipeV1>,
    slot_overrides: &[SlotAssemblyOverride],
) -> (AssemblyRecipeV1, Vec<String>, String, bool) {
    let mut eff = recipe.cloned().unwrap_or_default();
    let has_global_blender_cfg = eff.blender.is_some();
    let mut blender_cfg = eff
        .blender
        .take()
        .unwrap_or_else(BlenderAssemblyRecipe::default);
    let mut hide_set: HashSet<String> = blender_cfg
        .hide_base_objects
        .iter()
        .cloned()
        .collect();
    for ov in slot_overrides {
        for obj in &ov.hide_base_objects {
            if !obj.trim().is_empty() && hide_set.insert(obj.clone()) {
                blender_cfg.hide_base_objects.push(obj.clone());
            }
        }
        // Per-slot / recipe.slots boneRemapMap overrides global recipe.blender.boneRemapMap.
        for (k, v) in &ov.bone_remap_map {
            blender_cfg.bone_remap_map.insert(k.clone(), v.clone());
        }
        if let Some(pol) = ov.armature_merge_policy {
            if !has_global_blender_cfg {
                blender_cfg.armature_merge_policy = pol;
            }
        }
    }
    let policy_str = match blender_cfg.armature_merge_policy {
        ArmatureMergePolicy::MergeIncrementalBones => "merge_incremental_bones",
        ArmatureMergePolicy::RebindOnly => "rebind_only",
        ArmatureMergePolicy::KeepSeparate => "keep_separate",
    }
    .to_string();
    // Explicitly preserve Gap 1 pruning fields on the effective Blender recipe.
    let prune_unused_bones = blender_cfg.prune_unused_bones;
    let prune_orphan_physics_helpers = blender_cfg.prune_orphan_physics_helpers;
    blender_cfg.prune_unused_bones = prune_unused_bones;
    blender_cfg.prune_orphan_physics_helpers = prune_orphan_physics_helpers;

    let hide_objs = blender_cfg.hide_base_objects.clone();
    let preserve_physics = blender_cfg.preserve_physics_helpers;
    eff.blender = Some(blender_cfg);
    (eff, hide_objs, policy_str, preserve_physics)
}

pub(crate) fn effective_include_doc_files(recipe: Option<&AssemblyRecipeV1>) -> bool {
    recipe
        .and_then(|r| r.pmx.as_ref())
        .map(|p| p.include_doc_files)
        .unwrap_or(true)
}

fn collision_doc_rel_path(slot_key: &str, orig_rel: &str, attempt: usize) -> String {
    let safe_slot = sanitize_zip_segment(slot_key);
    let fname = Path::new(orig_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(orig_rel);
    if attempt == 0 {
        return format!("docs/{safe_slot}_{fname}");
    }
    let p = Path::new(fname);
    match (
        p.file_stem().and_then(|s| s.to_str()),
        p.extension().and_then(|e| e.to_str()),
    ) {
        (Some(stem), Some(ext)) if !ext.is_empty() => {
            format!("docs/{safe_slot}_{stem}_{}.{ext}", attempt + 1)
        }
        _ => format!("docs/{safe_slot}_{fname}_{}", attempt + 1),
    }
}

/// Collects author doc files (`.txt`/`.md`/`.pdf` matching `vault_core::is_author_doc_rel_path`)
/// from a base commit and participating part slot commits.
/// Deduplicates identical `(rel_path_ci, blake3_hash)`. When two commits share a doc path with
/// different `blake3_hash`, keeps the base/earlier file at `<rel>` and places the colliding slot
/// copy at `docs/<slot>_<filename>` (disambiguating with `_2`, `_3`, ... if needed).
pub(crate) fn collect_merged_author_doc_files<'a>(
    base_files: &'a [VersionFile],
    base_parent: &str,
    base_single_model: bool,
    slot_sources: &[(&str, &'a [VersionFile], &str, bool)],
    reserved_paths_ci: &HashSet<String>,
) -> Vec<(String, &'a VersionFile)> {
    let mut occupied: HashMap<String, String> = HashMap::new(); // norm_rel_ci -> blake3_hash
    let mut out: Vec<(String, &'a VersionFile)> = Vec::new();

    for (orig_rel, vf) in select_commit_author_docs(base_files, base_parent, base_single_model) {
        let ci = normalize_pmx_rel_path(&orig_rel).to_ascii_lowercase();
        if reserved_paths_ci.contains(&ci) {
            continue;
        }
        if occupied.get(&ci).map(String::as_str) == Some(vf.blake3_hash.as_str()) {
            continue;
        }
        if !occupied.contains_key(&ci) {
            occupied.insert(ci, vf.blake3_hash.clone());
            out.push((orig_rel, vf));
        }
    }

    for (slot_key, files, parent, single_model) in slot_sources {
        for (orig_rel, vf) in select_commit_author_docs(files, parent, *single_model) {
            let orig_ci = normalize_pmx_rel_path(&orig_rel).to_ascii_lowercase();
            if occupied.get(&orig_ci).map(String::as_str) == Some(vf.blake3_hash.as_str()) {
                continue;
            }
            if !reserved_paths_ci.contains(&orig_ci) && !occupied.contains_key(&orig_ci) {
                occupied.insert(orig_ci, vf.blake3_hash.clone());
                out.push((orig_rel, vf));
                continue;
            }
            for attempt in 0..100usize {
                let candidate = collision_doc_rel_path(slot_key, &orig_rel, attempt);
                let cand_ci = normalize_pmx_rel_path(&candidate).to_ascii_lowercase();
                if occupied.get(&cand_ci).map(String::as_str) == Some(vf.blake3_hash.as_str()) {
                    break;
                }
                if !reserved_paths_ci.contains(&cand_ci) && !occupied.contains_key(&cand_ci) {
                    occupied.insert(cand_ci, vf.blake3_hash.clone());
                    out.push((candidate, vf));
                    break;
                }
            }
        }
    }

    out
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

    let mut slot_sources: HashMap<String, HashSet<(String, String)>> = HashMap::new();
    let mut seen_slot_commits: HashSet<(String, String, String)> = HashSet::new();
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
    let slot_registry = load_slot_registry_map(engine);
    let slot_keys_in_order: Vec<String> = req.slots.iter().map(|s| s.slot.clone()).collect();
    let base_slot_key = resolve_base_slot_key(req.recipe.as_ref(), &slot_keys_in_order, &slot_registry);

    for slot_in in &req.slots {
        let slot_key = slot_in.slot.trim().to_ascii_lowercase();
        slot_sources
            .entry(slot_key.clone())
            .or_default()
            .insert((slot_in.asset_id.clone(), slot_in.commit_id.clone()));
        let is_first_for_slot_commit = seen_slot_commits.insert((
            slot_key.clone(),
            slot_in.asset_id.clone(),
            slot_in.commit_id.clone(),
        ));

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

        if seen_dep_commits.insert(slot_in.commit_id.clone()) {
            total_bytes += slot_bytes;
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
        // (only once per `(slot, asset_id, commit_id)` so multi-slice L1 selections do not repeat work).
        if is_first_for_slot_commit {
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
                        if slot_key == base_slot_key
                            || (base_bone_names.is_none() && enriched_slots.is_empty())
                        {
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
        }

        enriched_slots.push(AssemblySlotInput {
            slot: slot_in.slot.clone(),
            asset_id: slot_in.asset_id.clone(),
            commit_id: slot_in.commit_id.clone(),
            asset_name: Some(asset_name),
            version_label: Some(version_label),
            character_name: char_name,
            level: slot_in.level.clone(),
            occurrence_id: slot_occurrence_id(slot_in),
            part_asset_id: slot_part_asset_id(slot_in),
            parameters: slot_in.parameters.clone(),
        });
    }

    // Slot conflict check for exclusive slots defined in the part slot registry.
    // Multiple L1 slices from the SAME `(slot, asset_id, commit_id)` are not a conflict.
    for (slot_name, sources) in &slot_sources {
        let cnt = sources.len();
        let is_exclusive = slot_registry
            .get(slot_name)
            .map(|d| d.role == PartSlotRole::Exclusive)
            .unwrap_or(false);
        if cnt > 1 && is_exclusive {
            issues.push(AssemblyIssueDto {
                severity: "warning".to_string(),
                code: "SLOT_CONFLICT".to_string(),
                slot: Some(slot_name.clone()),
                message: format!("独占槽位 '{slot_name}' 被放入了 {cnt} 个部件，可能产生模型重叠"),
                fix_hint: Some("建议保留 1 个主部件，或将槽位角色调整为可叠加 (multi)。".to_string()),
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

    // Validate all referenced slot commits exist and validate any recipe hook filenames
    validate_recipe_hooks_only(req.recipe.as_ref())?;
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
        "recipe": req.recipe,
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
        let mut params_val = s.parameters.clone().unwrap_or_else(|| json!({}));
        if !params_val.is_object() {
            params_val = json!({});
        }
        if let Some(obj) = params_val.as_object_mut() {
            if let Some(occ_id) = slot_occurrence_id(s) {
                obj.entry("occurrenceId".to_string())
                    .or_insert_with(|| Value::String(occ_id));
            }
            if let Some(paid) = slot_part_asset_id(s) {
                obj.entry("partAssetId".to_string())
                    .or_insert_with(|| Value::String(paid));
            }
        }
        slot_rows.push(AssemblySlotRecord {
            id: Uuid::new_v4().to_string(),
            owner_commit_id: commit_id.clone(),
            slot: s.slot.clone(),
            ordinal: idx as i64,
            target_asset_id: resolved_asset_id.clone(),
            target_commit_id: s.commit_id.clone(),
            parameters: params_val,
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
    runtime_mode: &str,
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
    let (assembly_name, slots, saved_recipe) = if let Some(ref outfit_cid) = req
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
        let manifest_recipe = engine
            .db()
            .list_version_files(outfit_cid)
            .ok()
            .and_then(|files| {
                files
                    .into_iter()
                    .find(|f| f.rel_path.eq_ignore_ascii_case("assembly_manifest.json"))
            })
            .and_then(|mf| engine.read_blob(&mf.blake3_hash).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|val| val.get("recipe").cloned())
            .and_then(|rv| serde_json::from_value::<AssemblyRecipeV1>(rv).ok());
        let mapped: Vec<AssemblySlotInput> = saved_slots
            .into_iter()
            .map(|s| {
                let occ_id = s
                    .parameters
                    .get("occurrenceId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned);
                let part_aid = s
                    .parameters
                    .get("partAssetId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned);
                AssemblySlotInput {
                    slot: s.slot,
                    asset_id: s.target_asset_id,
                    commit_id: s.target_commit_id,
                    asset_name: None,
                    version_label: None,
                    character_name: None,
                    level: None,
                    occurrence_id: occ_id,
                    part_asset_id: part_aid,
                    parameters: Some(s.parameters),
                }
            })
            .collect();
        (asset.name, mapped, manifest_recipe)
    } else if let Some(ref resolve_req) = req.resolve_request {
        (
            resolve_req.name.clone(),
            resolve_req.slots.clone(),
            resolve_req.recipe.clone(),
        )
    } else {
        return Err(ApiError::bad_request(
            "Either outfitCommitId or resolveRequest must be provided",
        ));
    };

    if slots.is_empty() {
        return Err(ApiError::bad_request("No assembly slots provided"));
    }

    let effective_recipe = req.recipe.clone().or(saved_recipe);
    // Validate hook filenames on ALL target formats BEFORE checking desktop-only or starting a job.
    validate_recipe_hooks_only(effective_recipe.as_ref())?;
    if target_format == "blend" {
        let _ = validate_and_resolve_hooks_dir(engine, runtime_mode, effective_recipe.as_ref())?;
        validate_recipe_reference_blend_path(engine, settings, effective_recipe.as_ref())?;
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
        "sources" => build_sources_zip(
            engine,
            registry,
            cancel_reg,
            &job,
            &assembly_name,
            &slots,
            req.outfit_commit_id.as_deref(),
            effective_recipe.as_ref(),
        ),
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
            effective_recipe.as_ref(),
        ),
        "blend" => build_l3_blend(
            engine,
            settings,
            registry,
            cancel_reg,
            runtime_mode,
            &job,
            &assembly_name,
            &slots,
            req.outfit_commit_id.as_deref(),
            req.save_as_asset_name.as_deref(),
            effective_recipe.as_ref(),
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

#[allow(clippy::too_many_arguments)]
fn build_sources_zip(
    engine: &VaultEngine,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    job: &JobRecord,
    assembly_name: &str,
    slots: &[AssemblySlotInput],
    outfit_commit_id: Option<&str>,
    recipe: Option<&AssemblyRecipeV1>,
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
        "recipe": recipe,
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
    let report = VerificationReportDto::simple(true, "vault-l2-packager");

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
        exact_restore_attempted: false,
        exact_restore_verified: false,
        source_blake3: None,
        output_blake3: None,
        fallback_to_free_compose: false,
        fallback_reason: None,
        preserved_extra_assets: Vec::new(),
        preserved_doc_files: Vec::new(),
        consistency_report: None,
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
    recipe: Option<&AssemblyRecipeV1>,
) -> Result<BuildAssemblyResponse, ApiError> {
    // Load PMX documents + optional exact-restore manifests for all slots that contain a PMX
    struct LoadedSlotPmx {
        slot: AssemblySlotInput,
        pmx_bytes: Vec<u8>,
        pmx_blake3: String,
        doc: FullPmxDocument,
        tex_hashes: HashMap<String, String>,
        tex_files_ci: HashMap<String, VersionFile>,
        all_files_ci: HashMap<String, VersionFile>,
        raw_files: Vec<VersionFile>,
        pmx_parent: String,
        single_model: bool,
        manifest: Option<PmxExactRestoreManifest>,
        slot_override: SlotAssemblyOverride,
    }

    let grouped_slots = group_assembly_slots(slots, recipe);
    let mut loaded: Vec<LoadedSlotPmx> = Vec::new();
    for group in grouped_slots {
        if cancel_reg.is_cancelled(&job.id) {
            return Err(ApiError::conflict("JOB_CANCELLED: 用户已取消构建任务"));
        }
        let s = group.slot;
        let files = engine.db().list_version_files(&s.commit_id)?;
        let Some(pmx_vf) = files
            .iter()
            .filter(|f| f.role == FileRole::Pmx)
            .max_by_key(|f| f.raw_size)
        else {
            continue;
        };
        let mut pmx_bytes = engine.read_blob(&pmx_vf.blake3_hash)?;
        let mut pmx_blake3 = pmx_vf.blake3_hash.clone();
        let mut doc = parse_full_pmx_bytes(&pmx_bytes)
            .map_err(|e| ApiError::bad_request(format!("槽位 '{}' PMX 解析失败: {e}", s.slot)))?;
        let mut manifest = load_pmx_exact_restore_manifest(engine, &files);

        // If grouped L1 occurrences target this full unextracted source commit with materialIndices,
        // union them and extract that exact subset ONCE in memory (never merging K full copies).
        if !group.occurrence_ids.is_empty() && !doc.materials.is_empty() {
            let mut mat_set: HashSet<usize> = HashSet::new();
            for occ_id in &group.occurrence_ids {
                if let Ok(occ_item) = engine.db().get_part_wardrobe_item(occ_id) {
                    if occ_item.commit_id == s.commit_id {
                        if let Some(arr) = occ_item
                            .locator
                            .get("materialIndices")
                            .and_then(Value::as_array)
                        {
                            for v in arr {
                                if let Some(idx) = v.as_u64().map(|n| n as usize) {
                                    if idx < doc.materials.len() {
                                        mat_set.insert(idx);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !mat_set.is_empty() && mat_set.len() < doc.materials.len() {
                let mut union_indices: Vec<usize> = mat_set.into_iter().collect();
                union_indices.sort_unstable();
                let extracted = extract_pmx_part(&doc, &union_indices, &s.slot)?;
                doc = parse_full_pmx_bytes(&extracted.pmx_bytes).map_err(|e| {
                    ApiError::bad_request(format!("槽位 '{}' L1 切片 PMX 重读失败: {e}", s.slot))
                })?;
                pmx_bytes = extracted.pmx_bytes;
                pmx_blake3 = extracted.pmx_blake3;
                manifest = None;
            }
        }

        let (tex_hashes, tex_files_ci) = collect_slot_textures(&files, &pmx_vf.rel_path);
        let pmx_parent = Path::new(&pmx_vf.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|p| !p.is_empty() && p != ".")
            .unwrap_or_default();
        let mut all_files_ci: HashMap<String, VersionFile> = HashMap::new();
        for f in &files {
            let norm = normalize_pmx_rel_path(&f.rel_path);
            all_files_ci.insert(norm.to_ascii_lowercase(), f.clone());
            if !pmx_parent.is_empty() {
                let prefix = format!("{pmx_parent}/");
                if let Some(stripped) = norm.strip_prefix(&prefix) {
                    all_files_ci.insert(stripped.to_ascii_lowercase(), f.clone());
                }
            }
        }
        let single_model = files.iter().filter(|f| f.role == FileRole::Pmx).count() <= 1;
        loaded.push(LoadedSlotPmx {
            slot: s,
            pmx_bytes,
            pmx_blake3,
            doc,
            tex_hashes,
            tex_files_ci,
            all_files_ci,
            raw_files: files,
            pmx_parent,
            single_model,
            manifest,
            slot_override: group.slot_override,
        });
    }

    if loaded.is_empty() {
        return Err(ApiError::bad_request(
            "所选槽位中未找到可合装的 PMX 文件，请改用 sources 源码包导出。",
        ));
    }

    let slot_registry = load_slot_registry_map(engine);
    let slot_keys: Vec<String> = loaded.iter().map(|l| l.slot.slot.clone()).collect();
    let base_slot_key = resolve_base_slot_key(recipe, &slot_keys, &slot_registry);
    let base_idx = loaded
        .iter()
        .position(|l| l.slot.slot.eq_ignore_ascii_case(&base_slot_key))
        .unwrap_or(0);
    let base = loaded.remove(base_idx);

    let mut effective_allow_rewrite = allow_texture_rewrite;
    let mut addons: Vec<PmxAssemblyInput> = Vec::with_capacity(loaded.len());
    let mut addon_tex_maps: HashMap<String, HashMap<String, VersionFile>> = HashMap::new();
    let mut addon_doc_sources: Vec<(String, Vec<VersionFile>, String, bool)> =
        Vec::with_capacity(loaded.len());
    let mut extra_file_pool_ci: HashMap<String, VersionFile> = base.all_files_ci.clone();

    for (idx, item) in loaded.into_iter().enumerate() {
        let label = format!("{}_{}", sanitize_zip_segment(&item.slot.slot), idx + 1);
        addon_tex_maps.insert(label.clone(), item.tex_files_ci);
        addon_doc_sources.push((
            item.slot.slot.clone(),
            item.raw_files,
            item.pmx_parent,
            item.single_model,
        ));
        for (k, v) in item.all_files_ci {
            extra_file_pool_ci.entry(k).or_insert(v);
        }
        if let Some(flag) = item.slot_override.allow_texture_rewrite {
            if !flag {
                effective_allow_rewrite = false;
            }
        }
        let strip_indices = resolve_strip_base_materials_for_doc(
            &base.doc,
            &item.slot_override.strip_base_materials,
        );
        addons.push(PmxAssemblyInput {
            label,
            doc: item.doc,
            texture_hashes: item.tex_hashes,
            strip_base_materials: strip_indices,
            slot_key: Some(item.slot.slot.clone()),
            part_pmx_blake3: Some(item.pmx_blake3),
            exact_restore_manifest: item.manifest,
        });
    }

    let pmx_options = pmx_options_from_recipe(
        recipe,
        effective_allow_rewrite,
        Some(base.slot.slot.clone()),
    );

    let assembled = assemble_pmx_parts_with_options_and_manifests(
        &base.doc,
        &base.tex_hashes,
        base.manifest.as_ref(),
        Some(&base.pmx_blake3),
        &addons,
        assembly_name,
        &pmx_options,
    )
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("EXACT_RESTORE_MISMATCH") {
            ApiError::bad_request_code("EXACT_RESTORE_MISMATCH", msg)
        } else {
            ApiError::from(e)
        }
    })?;

    // Collect merged texture files (preserving rewritten paths AND aliases)
    let mut final_textures: BTreeMap<String, VersionFile> = BTreeMap::new();
    for t in &base.doc.referenced_textures() {
        let norm = normalize_pmx_rel_path(t);
        if let Some(vf) = base.tex_files_ci.get(&norm.to_ascii_lowercase()) {
            final_textures.insert(norm, vf.clone());
        }
    }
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

    // Also include extra unreferenced sidecar assets (e.g. hair_flow.png) zero-copy!
    let mut preserved_extra_assets: Vec<String> = Vec::new();
    let mut extra_seen: HashSet<String> = HashSet::new();
    let mut source_extra_refs: HashMap<String, (String, u64)> = HashMap::new();
    if let Some(ref mf) = base.manifest {
        for sc in &mf.unreferenced_files {
            source_extra_refs.insert(
                normalize_pmx_rel_path(&sc.rel_path).to_ascii_lowercase(),
                (sc.blake3_hash.clone(), sc.raw_size),
            );
        }
    }
    for addon in &addons {
        if let Some(ref mf) = addon.exact_restore_manifest {
            for sc in &mf.unreferenced_files {
                source_extra_refs
                    .entry(normalize_pmx_rel_path(&sc.rel_path).to_ascii_lowercase())
                    .or_insert_with(|| (sc.blake3_hash.clone(), sc.raw_size));
            }
        }
    }

    let mut candidate_extras: Vec<String> = assembled.extra_asset_paths.clone();
    for p in &assembled.verification.preserved_extra_assets {
        candidate_extras.push(p.clone());
    }
    if let Some(r) = recipe {
        if let Some(ref pmx_r) = r.pmx {
            candidate_extras.extend(pmx_r.extra_asset_paths.clone());
        }
    }
    for raw_extra in candidate_extras {
        let norm = normalize_pmx_rel_path(&raw_extra);
        let ci = norm.to_ascii_lowercase();
        if ci.is_empty() || final_textures.keys().any(|k| normalize_pmx_rel_path(k).to_ascii_lowercase() == ci) {
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
            }
            continue;
        }
        if let Some(vf) = extra_file_pool_ci.get(&ci) {
            final_textures.insert(norm.clone(), vf.clone());
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
            }
        } else if let Some((hash, sz)) = source_extra_refs.get(&ci) {
            final_textures.insert(
                norm.clone(),
                VersionFile {
                    id: String::new(),
                    version_id: String::new(),
                    rel_path: norm.clone(),
                    abs_source_path: String::new(),
                    role: FileRole::Texture,
                    blake3_hash: hash.clone(),
                    raw_size: *sz,
                    stored_size: *sz,
                    mtime: 0,
                },
            );
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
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
    let exact_restore_attempted = assembled.verification.exact_restore_attempted;
    let exact_restore_verified = assembled.verification.exact_restore_verified;
    let source_blake3 = assembled.verification.source_blake3.clone();
    let output_blake3 = assembled.verification.output_blake3.clone();
    let fallback_to_free_compose = assembled.verification.fallback_to_free_compose;
    let fallback_reason = assembled.verification.fallback_reason.clone();

    let safe_name = sanitize_zip_segment(assembly_name);
    let pmx_filename = format!("{safe_name}.pmx");
    let zip_name = format!("{safe_name}_L3_pmx.zip");

    // Collect author doc files zero-copy (deduplicating identical `(rel, hash)` and
    // placing colliding slot docs under `docs/<slot>_<filename>`).
    let include_doc_files = effective_include_doc_files(recipe);
    let merged_doc_files: Vec<(String, &VersionFile)> = if include_doc_files {
        let mut reserved_ci: HashSet<String> = final_textures
            .keys()
            .map(|k| normalize_pmx_rel_path(k).to_ascii_lowercase())
            .collect();
        reserved_ci.insert(normalize_pmx_rel_path(&pmx_filename).to_ascii_lowercase());
        reserved_ci.insert("assembly_verification_report.json".to_string());
        let slot_refs: Vec<(&str, &[VersionFile], &str, bool)> = addon_doc_sources
            .iter()
            .map(|(slot_k, rfiles, parent, single)| {
                (slot_k.as_str(), rfiles.as_slice(), parent.as_str(), *single)
            })
            .collect();
        collect_merged_author_doc_files(
            &base.raw_files,
            &base.pmx_parent,
            base.single_model,
            &slot_refs,
            &reserved_ci,
        )
    } else {
        Vec::new()
    };
    let preserved_doc_files: Vec<String> =
        merged_doc_files.iter().map(|(rel, _)| rel.clone()).collect();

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
        exact_restore_attempted,
        exact_restore_verified,
        source_blake3: source_blake3.clone(),
        output_blake3: output_blake3.clone(),
        fallback_to_free_compose,
        fallback_reason: fallback_reason.clone(),
        preserved_extra_assets: preserved_extra_assets.clone(),
        preserved_doc_files: preserved_doc_files.clone(),
        consistency_report: None,
    };

    // Write verified L3 PMX + textures + author docs + report into downloadable ZIP in `<vault_root>/exports/`
    let exports_dir = engine.vault_root().join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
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

    for (rel, vf) in &merged_doc_files {
        let db = engine.read_blob(&vf.blake3_hash)?;
        zip.start_file(rel, opts)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        zip.write_all(&db)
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
        for (rel, vf) in &merged_doc_files {
            commit_entries.push(SynthesizedCommitEntry {
                rel_path: rel.clone(),
                role: FileRole::Other,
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
            exact_restore_attempted,
            exact_restore_verified,
            source_blake3,
            output_blake3,
            fallback_to_free_compose,
            fallback_reason,
            preserved_extra_assets,
            preserved_doc_files,
            consistency_report: None,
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
            "exactRestoreAttempted": exact_restore_attempted,
            "exactRestoreVerified": exact_restore_verified,
            "sourceBlake3": source_blake3,
            "outputBlake3": output_blake3,
            "fallbackToFreeCompose": fallback_to_free_compose,
            "fallbackReason": fallback_reason,
            "preservedExtraAssets": preserved_extra_assets,
            "preservedDocFiles": preserved_doc_files,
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
        exact_restore_attempted,
        exact_restore_verified,
        source_blake3,
        output_blake3,
        fallback_to_free_compose,
        fallback_reason,
        preserved_extra_assets,
        preserved_doc_files,
        consistency_report: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_l3_blend(
    engine: &VaultEngine,
    settings: &AppSettings,
    registry: &DownloadAndRestoreRegistry,
    cancel_reg: &JobCancelRegistry,
    runtime_mode: &str,
    job: &JobRecord,
    assembly_name: &str,
    slots: &[AssemblySlotInput],
    outfit_commit_id: Option<&str>,
    save_as_asset_name: Option<&str>,
    recipe: Option<&AssemblyRecipeV1>,
) -> Result<BuildAssemblyResponse, ApiError> {
    let hooks_dir_opt = validate_and_resolve_hooks_dir(engine, runtime_mode, recipe)?;
    validate_recipe_reference_blend_path(engine, settings, recipe)?;
    if !blender_available_on_host(settings) {
        return Err(ApiError::bad_request(
            "BLENDER_UNAVAILABLE: .blend L3 装配需要 Windows 本机安装并配置 Blender（NAS 无头模式仅支持 sources 与纯 Rust PMX 装配）",
        ));
    }

    let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let grouped_slots = group_assembly_slots(slots, recipe);
    let mut blend_paths: Vec<(String, PathBuf, Vec<VersionFile>, String, bool)> = Vec::new();
    let mut slot_overrides: Vec<SlotAssemblyOverride> = Vec::new();
    for (idx, group) in grouped_slots.into_iter().enumerate() {
        if cancel_reg.is_cancelled(&job.id) {
            return Err(ApiError::conflict("JOB_CANCELLED: 用户已取消构建任务"));
        }
        let s = group.slot;
        slot_overrides.push(group.slot_override);
        let files = engine.db().list_version_files(&s.commit_id)?;
        let Some(blend_vf) = files
            .iter()
            .filter(|f| f.role == FileRole::Blend)
            .max_by_key(|f| f.raw_size)
        else {
            continue;
        };
        let blend_parent = Path::new(&blend_vf.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|p| !p.is_empty() && p != ".")
            .unwrap_or_default();
        let single_model = files.iter().filter(|f| f.role == FileRole::Blend).count() <= 1;
        let bytes = engine.read_blob(&blend_vf.blake3_hash)?;
        let dst = tmp.path().join(format!("{:02}_{}.blend", idx, sanitize_zip_segment(&s.slot)));
        fs::write(&dst, &bytes).map_err(|e| ApiError::internal(e.to_string()))?;
        blend_paths.push((s.slot.clone(), dst, files, blend_parent, single_model));
    }

    if blend_paths.len() < 2 {
        return Err(ApiError::bad_request(
            ".blend L3 装配至少需要 1 个基础素体 .blend 与 1 个部件 .blend",
        ));
    }

    let slot_registry = load_slot_registry_map(engine);
    let slot_keys: Vec<String> = blend_paths.iter().map(|(k, _, _, _, _)| k.clone()).collect();
    let base_slot_key = resolve_base_slot_key(recipe, &slot_keys, &slot_registry);
    let base_idx = blend_paths
        .iter()
        .position(|(slot, _, _, _, _)| slot.eq_ignore_ascii_case(&base_slot_key))
        .unwrap_or(0);
    let (_, base_blend, base_files, base_parent, base_single_model) =
        blend_paths.remove(base_idx);
    let mut part_blends: Vec<PathBuf> = Vec::with_capacity(blend_paths.len());
    let mut addon_doc_sources: Vec<(String, Vec<VersionFile>, String, bool)> =
        Vec::with_capacity(blend_paths.len());
    for (slot_k, p, rfiles, parent, single) in blend_paths {
        part_blends.push(p);
        addon_doc_sources.push((slot_k, rfiles, parent, single));
    }

    let (eff_recipe, hide_base_objects, policy_str, preserve_physics) =
        build_effective_blender_recipe(recipe, &slot_overrides);
    let (prune_unused_bones, prune_orphan_physics_helpers) = eff_recipe
        .blender
        .as_ref()
        .map(|b| (b.prune_unused_bones, b.prune_orphan_physics_helpers))
        .unwrap_or((false, None));
    let recipe_path = tmp.path().join("recipe.json");
    let recipe_bytes = serde_json::to_vec_pretty(&eff_recipe)
        .map_err(|e| ApiError::internal(format!("Serialize recipe.json failed: {e}")))?;
    fs::write(&recipe_path, recipe_bytes).map_err(|e| ApiError::internal(e.to_string()))?;

    let exports_dir = engine.vault_root().join("exports");
    fs::create_dir_all(&exports_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let safe_name = sanitize_zip_segment(assembly_name);
    let out_blend = exports_dir.join(format!("asm_blend_{}_{}.blend", job.id, safe_name));

    let py_res = run_python_assemble_blend(
        &settings.python_path,
        &base_blend,
        &part_blends,
        &out_blend,
        &hide_base_objects,
        Some(settings.blender_path.trim()),
        Some(&recipe_path),
        hooks_dir_opt.as_deref(),
        Some(&policy_str),
        preserve_physics,
        prune_unused_bones,
        prune_orphan_physics_helpers,
    )
    .map_err(ApiError::bad_request)?;
    let prune_summary = parse_assemble_prune_summary(&py_res);

    let ok = py_res.get("ok").and_then(Value::as_bool).unwrap_or(false)
        && py_res.get("verified").and_then(Value::as_bool).unwrap_or(false)
        && out_blend.is_file();

    let ver_obj = py_res.get("verification");
    let mut consistency_report = ver_obj.and_then(|v| parse_consistency_report(v, &out_blend));
    if consistency_report.is_none() && out_blend.is_file() {
        let verify_opts = BlendVerifyOptions {
            expect_objects: Vec::new(),
            pose_bones: eff_recipe
                .blender
                .as_ref()
                .and_then(|b| b.verify.as_ref())
                .map(|v| v.pose_test_bones.clone())
                .unwrap_or_default(),
            recipe_json: Some(recipe_path.clone()),
            hooks_dir: hooks_dir_opt.clone(),
            reference_blend: None,
            max_vertex_delta: eff_recipe
                .blender
                .as_ref()
                .and_then(|b| b.verify.as_ref())
                .and_then(|v| v.max_vertex_delta),
            check_drivers: eff_recipe
                .blender
                .as_ref()
                .and_then(|b| b.verify.as_ref())
                .map(|v| v.check_drivers)
                .unwrap_or(true),
            check_shape_keys: eff_recipe
                .blender
                .as_ref()
                .and_then(|b| b.verify.as_ref())
                .map(|v| v.check_shape_keys)
                .unwrap_or(true),
            no_pose_check: false,
        };
        if let Ok(vr) = run_python_verify_assembly(
            &settings.python_path,
            &out_blend,
            &verify_opts,
            Some(settings.blender_path.trim()),
        ) {
            consistency_report = parse_consistency_report(&vr, &out_blend);
        }
    }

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

    let include_doc_files = effective_include_doc_files(recipe);
    let merged_doc_files: Vec<(String, &VersionFile)> = if include_doc_files {
        let mut reserved_ci = HashSet::new();
        reserved_ci.insert(normalize_pmx_rel_path(&format!("{safe_name}.blend")).to_ascii_lowercase());
        let slot_refs: Vec<(&str, &[VersionFile], &str, bool)> = addon_doc_sources
            .iter()
            .map(|(slot_k, rfiles, parent, single)| {
                (slot_k.as_str(), rfiles.as_slice(), parent.as_str(), *single)
            })
            .collect();
        collect_merged_author_doc_files(
            &base_files,
            &base_parent,
            base_single_model,
            &slot_refs,
            &reserved_ci,
        )
    } else {
        Vec::new()
    };
    let preserved_doc_files: Vec<String> =
        merged_doc_files.iter().map(|(rel, _)| rel.clone()).collect();

    let report = VerificationReportDto {
        ok,
        engine: "blender-reopen-verify".to_string(),
        vertex_count: consistency_report.as_ref().map(|c| c.summary.total_vertices),
        bone_count: consistency_report
            .as_ref()
            .map(|c| c.summary.total_bones)
            .or_else(|| py_res.get("baseBoneCount").and_then(Value::as_u64)),
        material_count: None,
        missing_textures: ver_obj
            .and_then(|v| v.get("missingImages"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
            .unwrap_or_default(),
        warnings,
        errors,
        physics_verified: false,
        exact_restore_attempted: false,
        exact_restore_verified: false,
        source_blake3: None,
        output_blake3: None,
        fallback_to_free_compose: false,
        fallback_reason: None,
        preserved_extra_assets: Vec::new(),
        preserved_doc_files: preserved_doc_files.clone(),
        consistency_report: consistency_report.clone(),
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
            let mut commit_entries = vec![SynthesizedCommitEntry {
                rel_path: format!("{safe_name}.blend"),
                role: FileRole::Blend,
                source: CommitEntrySource::RawBytes { bytes: blend_bytes },
            }];
            for (rel, vf) in &merged_doc_files {
                commit_entries.push(SynthesizedCommitEntry {
                    rel_path: rel.clone(),
                    role: FileRole::Other,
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
                &format!("L3 Blender 校验合装: {save_name}"),
                false,
                Some("assembly_l3_blend"),
                commit_entries,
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
            exact_restore_attempted: false,
            exact_restore_verified: false,
            source_blake3: None,
            output_blake3: None,
            fallback_to_free_compose: false,
            fallback_reason: None,
            preserved_extra_assets: Vec::new(),
            preserved_doc_files,
            consistency_report,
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
            "preservedDocFiles": preserved_doc_files,
            "prunedBoneCount": prune_summary.pruned_bone_count,
            "prunedBoneNames": prune_summary.pruned_bone_names,
            "prunedPhysicsHelperCount": prune_summary.pruned_physics_helper_count,
            "prunedPhysicsHelperNames": prune_summary.pruned_physics_helper_names,
            "verificationReport": report,
            "consistencyReport": consistency_report,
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
        exact_restore_attempted: false,
        exact_restore_verified: false,
        source_blake3: None,
        output_blake3: None,
        fallback_to_free_compose: false,
        fallback_reason: None,
        preserved_extra_assets: Vec::new(),
        preserved_doc_files,
        consistency_report,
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
    pub slot_key: Option<String>,
    pub doc: FullPmxDocument,
    pub pmx_blake3: Option<String>,
    pub tex_hashes: HashMap<String, String>,
    pub tex_files_ci: HashMap<String, VersionFile>,
    pub all_files_ci: HashMap<String, VersionFile>,
    pub strip_base_materials: Vec<usize>,
    pub exact_restore_manifest: Option<PmxExactRestoreManifest>,
}

pub(crate) struct AssembledPmxForCompose {
    pub pmx_bytes: Vec<u8>,
    pub stats: scanner_pmx::pmx::PmxQuickStats,
    pub final_textures: BTreeMap<String, VersionFile>,
    pub rewritten_paths: Vec<String>,
    pub preserved_extra_assets: Vec<String>,
    #[allow(dead_code)]
    pub preserved_doc_files: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub missing_textures: Vec<String>,
    pub verification: scanner_pmx::pmx_codec::AssemblyVerificationReport,
}

/// Shared pure-Rust PMX assembly + texture rewrite + exact-restore + independent re-parse helper
/// used by branch composition sync (`v2_branch_compose.rs`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_pmx_from_slot_docs_with_recipe(
    base_doc: &FullPmxDocument,
    base_tex_hashes: &HashMap<String, String>,
    base_tex_files_ci: &HashMap<String, VersionFile>,
    base_all_files_ci: &HashMap<String, VersionFile>,
    base_manifest: Option<&PmxExactRestoreManifest>,
    base_pmx_blake3: Option<&str>,
    base_slot_key: Option<String>,
    addons_loaded: Vec<LoadedPmxSlotForCompose>,
    assembly_name: &str,
    allow_texture_rewrite: bool,
    recipe: Option<&AssemblyRecipeV1>,
) -> Result<AssembledPmxForCompose, ApiError> {
    let mut addons: Vec<PmxAssemblyInput> = Vec::with_capacity(addons_loaded.len());
    let mut addon_tex_maps: HashMap<String, HashMap<String, VersionFile>> = HashMap::new();
    let mut extra_file_pool_ci: HashMap<String, VersionFile> = base_all_files_ci.clone();
    let mut source_extra_refs: HashMap<String, (String, u64)> = HashMap::new();

    if let Some(mf) = base_manifest {
        for sc in &mf.unreferenced_files {
            source_extra_refs.insert(
                normalize_pmx_rel_path(&sc.rel_path).to_ascii_lowercase(),
                (sc.blake3_hash.clone(), sc.raw_size),
            );
        }
    }

    for item in addons_loaded {
        addon_tex_maps.insert(item.label.clone(), item.tex_files_ci);
        for (k, v) in item.all_files_ci {
            extra_file_pool_ci.entry(k).or_insert(v);
        }
        if let Some(ref mf) = item.exact_restore_manifest {
            for sc in &mf.unreferenced_files {
                source_extra_refs
                    .entry(normalize_pmx_rel_path(&sc.rel_path).to_ascii_lowercase())
                    .or_insert_with(|| (sc.blake3_hash.clone(), sc.raw_size));
            }
        }
        addons.push(PmxAssemblyInput {
            label: item.label,
            doc: item.doc,
            texture_hashes: item.tex_hashes,
            strip_base_materials: item.strip_base_materials,
            slot_key: item.slot_key,
            part_pmx_blake3: item.pmx_blake3,
            exact_restore_manifest: item.exact_restore_manifest,
        });
    }

    let options = pmx_options_from_recipe(recipe, allow_texture_rewrite, base_slot_key);
    let assembled = assemble_pmx_parts_with_options_and_manifests(
        base_doc,
        base_tex_hashes,
        base_manifest,
        base_pmx_blake3,
        &addons,
        assembly_name,
        &options,
    )
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("EXACT_RESTORE_MISMATCH") {
            ApiError::bad_request_code("EXACT_RESTORE_MISMATCH", msg)
        } else {
            ApiError::from(e)
        }
    })?;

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

    let mut preserved_extra_assets: Vec<String> = Vec::new();
    let mut extra_seen: HashSet<String> = HashSet::new();
    let mut candidate_extras: Vec<String> = assembled.extra_asset_paths.clone();
    for p in &assembled.verification.preserved_extra_assets {
        candidate_extras.push(p.clone());
    }
    if let Some(r) = recipe {
        if let Some(ref pmx_r) = r.pmx {
            candidate_extras.extend(pmx_r.extra_asset_paths.clone());
        }
    }
    for raw_extra in candidate_extras {
        let norm = normalize_pmx_rel_path(&raw_extra);
        let ci = norm.to_ascii_lowercase();
        if ci.is_empty()
            || final_textures
                .keys()
                .any(|k| normalize_pmx_rel_path(k).to_ascii_lowercase() == ci)
        {
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
            }
            continue;
        }
        if let Some(vf) = extra_file_pool_ci.get(&ci) {
            final_textures.insert(norm.clone(), vf.clone());
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
            }
        } else if let Some((hash, sz)) = source_extra_refs.get(&ci) {
            final_textures.insert(
                norm.clone(),
                VersionFile {
                    id: String::new(),
                    version_id: String::new(),
                    rel_path: norm.clone(),
                    abs_source_path: String::new(),
                    role: FileRole::Texture,
                    blake3_hash: hash.clone(),
                    raw_size: *sz,
                    stored_size: *sz,
                    mtime: 0,
                },
            );
            if extra_seen.insert(ci) {
                preserved_extra_assets.push(norm);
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

    let mut preserved_doc_files: Vec<String> = Vec::new();
    if effective_include_doc_files(recipe) {
        let mut seen_doc_keys: HashSet<String> = HashSet::new();
        let mut collect_from_ci = |map: &HashMap<String, VersionFile>| {
            let mut items: Vec<(&String, &VersionFile)> = map.iter().collect();
            items.sort_by_key(|(k, _)| k.as_str());
            for (_, vf) in items {
                if matches!(vf.role, FileRole::Pmx | FileRole::Blend | FileRole::Texture) {
                    continue;
                }
                let norm = normalize_pmx_rel_path(&vf.rel_path);
                if is_author_doc_rel_path(&norm) && seen_doc_keys.insert(vf.blake3_hash.clone()) {
                    preserved_doc_files.push(norm);
                }
            }
        };
        collect_from_ci(base_all_files_ci);
        for addon_map in extra_file_pool_ci.values() {
            if matches!(addon_map.role, FileRole::Pmx | FileRole::Blend | FileRole::Texture) {
                continue;
            }
            let norm = normalize_pmx_rel_path(&addon_map.rel_path);
            if is_author_doc_rel_path(&norm) && seen_doc_keys.insert(addon_map.blake3_hash.clone()) {
                preserved_doc_files.push(norm);
            }
        }
        preserved_doc_files.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    }

    Ok(AssembledPmxForCompose {
        pmx_bytes: assembled.pmx_bytes,
        stats: assembled.stats,
        final_textures,
        rewritten_paths,
        preserved_extra_assets,
        preserved_doc_files,
        errors,
        warnings,
        missing_textures,
        verification: assembled.verification,
    })
}

/// Stages a commit's `.blend` (+ textures & optional reference `.blend`) lock-free into `TempDir`
/// and runs Pass-2 Blender `verify-assembly`. Caller enforces desktop-only guard (`require_preview_client`).
pub fn verify_commit_assembly_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    commit_id: &str,
    req: VerifyCommitAssemblyRequest,
) -> Result<AssemblyConsistencyReport, ApiError> {
    let _ver = engine.db().get_version(commit_id)?;
    let files = engine.db().list_version_files(commit_id)?;

    let explicit_fid = req
        .file_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let selected_blend = if let Some(fid) = explicit_fid {
        files
            .iter()
            .find(|f| f.role == FileRole::Blend && (f.id == fid || f.rel_path == fid))
    } else {
        files
            .iter()
            .filter(|f| f.role == FileRole::Blend)
            .max_by_key(|f| f.raw_size)
    };

    // Pure-Rust PMX integrity fallback on desktop when verifying a PMX-only commit (or explicit PMX fileId)
    let Some(target_vf) = selected_blend else {
        let pmx_vf = if let Some(fid) = explicit_fid {
            files
                .iter()
                .find(|f| f.role == FileRole::Pmx && (f.id == fid || f.rel_path == fid))
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "No .blend or .pmx file matching '{fid}' found in commit {commit_id}"
                    ))
                })?
        } else {
            files
                .iter()
                .filter(|f| f.role == FileRole::Pmx)
                .max_by_key(|f| f.raw_size)
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "No .blend or .pmx file found in commit {commit_id}"
                    ))
                })?
        };
        let pmx_bytes = engine.read_blob(&pmx_vf.blake3_hash)?;
        let doc = parse_full_pmx_bytes(&pmx_bytes)
            .map_err(|e| ApiError::bad_request(format!("PMX 解析失败: {e}")))?;
        let integrity = scanner_pmx::pmx_codec::verify_full_pmx(&doc);
        let mut missing_images = Vec::new();
        let mut errors = integrity.out_of_bounds_errors.clone();
        let mut warnings = Vec::new();

        let pmx_parent = Path::new(&pmx_vf.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|s| !s.is_empty() && s != ".")
            .unwrap_or_default();
        let commit_rels_ci: HashSet<String> = files
            .iter()
            .map(|f| normalize_pmx_rel_path(&f.rel_path).to_ascii_lowercase())
            .collect();
        for tex in doc.referenced_textures() {
            let k1 = normalize_pmx_rel_path(&tex).to_ascii_lowercase();
            let k2 = if pmx_parent.is_empty() {
                k1.clone()
            } else {
                normalize_pmx_rel_path(&format!("{pmx_parent}/{tex}")).to_ascii_lowercase()
            };
            if !commit_rels_ci.contains(&k1) && !commit_rels_ci.contains(&k2) {
                missing_images.push(tex.clone());
                warnings.push(format!("缺少引用贴图: {tex}"));
            }
        }
        if !integrity.valid && errors.is_empty() {
            errors.push("PMX 完整性校验未通过".to_string());
        }
        let passed = errors.is_empty();
        let report = AssemblyConsistencyReport {
            schema_version: 1,
            passed,
            engine: "pmx-consistency-v1".to_string(),
            blender_version: String::new(),
            blend_path: pmx_vf.rel_path.clone(),
            summary: vault_core::AssemblyConsistencySummary {
                mesh_count: doc.materials.len() as u64,
                armature_count: u64::from(!doc.bones.is_empty()),
                total_vertices: doc.vertices.len() as u64,
                total_faces: (doc.indices.len() / 3) as u64,
                total_shape_keys: doc.morphs.len() as u64,
                total_bones: doc.bones.len() as u64,
                total_uv_layers: 1 + doc.header.additional_vec4_count as u64,
                total_vertex_groups: doc.bones.len() as u64,
            },
            meshes: Vec::new(),
            drivers_checked: 0,
            broken_drivers: Vec::new(),
            shape_key_errors: Vec::new(),
            pose_checks: Vec::new(),
            reference_parity: None,
            missing_objects: Vec::new(),
            missing_images,
            missing_libraries: Vec::new(),
            warnings,
            errors,
        };
        let _ = engine.db().insert_test_run(
            commit_id,
            "assembly_consistency_verify",
            if report.passed { "passed" } else { "failed" },
            if report.passed {
                "纯 Rust PMX 一致性校验通过"
            } else {
                "纯 Rust PMX 一致性校验发现异常"
            },
            Some(&serde_json::to_value(&report).unwrap_or_else(|_| json!({}))),
            Some(&pmx_vf.rel_path),
        );
        return Ok(report);
    };

    if !blender_available_on_host(settings) {
        return Err(ApiError::bad_request_code(
            "BLENDER_UNAVAILABLE",
            "当前运行环境未配置 Blender，无法执行 .blend 一致性验证",
        ));
    }

    let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
    let target_dir = tmp.path().join("target");
    fs::create_dir_all(&target_dir).map_err(|e| ApiError::internal(e.to_string()))?;
    let target_blend_path = target_dir.join(
        Path::new(&target_vf.rel_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.blend"),
    );
    fs::write(&target_blend_path, engine.read_blob(&target_vf.blake3_hash)?)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    for tf in &files {
        if tf.role == FileRole::Texture {
            if let Ok(bytes) = engine.read_blob(&tf.blake3_hash) {
                let dst = target_dir.join(&tf.rel_path);
                if let Some(p) = dst.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let _ = fs::write(&dst, bytes);
            }
        }
    }

    let mut reference_blend_path: Option<PathBuf> = None;
    if let Some(ref_cid) = req
        .reference_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _rver = engine.db().get_version(ref_cid)?;
        let rfiles = engine.db().list_version_files(ref_cid)?;
        let ref_vf = if let Some(rfid) = req
            .reference_file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            rfiles
                .iter()
                .find(|f| f.role == FileRole::Blend && (f.id == rfid || f.rel_path == rfid))
                .ok_or_else(|| {
                    ApiError::not_found(format!(
                        "Reference .blend '{rfid}' not found in commit {ref_cid}"
                    ))
                })?
        } else {
            rfiles
                .iter()
                .filter(|f| f.role == FileRole::Blend)
                .max_by_key(|f| f.raw_size)
                .ok_or_else(|| {
                    ApiError::not_found(format!("No .blend file found in reference commit {ref_cid}"))
                })?
        };
        let ref_dir = tmp.path().join("reference");
        fs::create_dir_all(&ref_dir).map_err(|e| ApiError::internal(e.to_string()))?;
        let rpath = ref_dir.join(
            Path::new(&ref_vf.rel_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("reference.blend"),
        );
        fs::write(&rpath, engine.read_blob(&ref_vf.blake3_hash)?)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        reference_blend_path = Some(rpath);
    } else if let Some(raw_ref_path) = req
        .reference_blend_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let validated = validate_allowed_reference_blend_path(engine, settings, raw_ref_path)?;
        reference_blend_path = Some(validated);
    }

    let opts = BlendVerifyOptions {
        expect_objects: req.expect_objects,
        pose_bones: req.pose_test_bones,
        recipe_json: None,
        hooks_dir: None,
        reference_blend: reference_blend_path,
        max_vertex_delta: req.max_vertex_delta,
        check_drivers: req.check_drivers.unwrap_or(true),
        check_shape_keys: req.check_shape_keys.unwrap_or(true),
        no_pose_check: false,
    };

    let py_val = run_python_verify_assembly(
        &settings.python_path,
        &target_blend_path,
        &opts,
        Some(settings.blender_path.trim()),
    )
    .map_err(ApiError::bad_request)?;

    let report = parse_consistency_report(&py_val, &target_blend_path).ok_or_else(|| {
        ApiError::internal(format!(
            "Failed to parse AssemblyConsistencyReport from verify-assembly: {py_val}"
        ))
    })?;

    let _ = engine.db().insert_test_run(
        commit_id,
        "assembly_consistency_verify",
        if report.passed { "passed" } else { "failed" },
        if report.passed {
            "Pass-2 Blender 一致性验证通过"
        } else {
            "Pass-2 Blender 一致性验证发现异常"
        },
        Some(&serde_json::to_value(&report).unwrap_or_else(|_| json!({}))),
        Some(&target_vf.rel_path),
    );

    Ok(report)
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
