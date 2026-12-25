use crate::api_types::{PartSlotRegistryResponse, UpdatePartSlotsRequest};
use crate::python_bridge::{
    parse_extract_physics_summary, run_python_extract_blend_part, run_python_index_blend,
};
use crate::service::ApiError;
use chrono::Utc;
use scanner_pmx::pmx::normalize_pmx_rel_path;
use scanner_pmx::pmx_codec::{
    extract_pmx_part_with_manifest, parse_full_pmx_bytes, PmxExactRestoreSourceContext,
    PmxSidecarFileRef,
};
use scanner_pmx::pmx_parts::{analyze_pmx_parts_with_rules, SlotClassificationRule};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use tempfile::TempDir;
use uuid::Uuid;
use vault_core::{
    default_part_slot_definitions, is_author_doc_rel_path, AppSettings, CommitEntrySource,
    DependencyRecord, FileRole, PartOccurrenceRecord, PartSlotDefinition, PartWardrobeFilter,
    PartWardrobeItem, SynthesizedCommitEntry, UpdatePartBindingInput, VaultEngine, VersionFile,
};

fn build_pmx_slot_rules(defs: &[PartSlotDefinition]) -> Vec<SlotClassificationRule> {
    defs.iter()
        .map(|d| SlotClassificationRule {
            key: d.key.clone(),
            keywords: d.keywords.clone(),
            builtin: d.builtin,
        })
        .collect()
}

pub fn get_part_slots_v2(engine: &VaultEngine) -> Result<PartSlotRegistryResponse, ApiError> {
    let slots = engine.db().get_part_slot_registry()?;
    Ok(PartSlotRegistryResponse {
        slots,
        defaults: default_part_slot_definitions(),
    })
}

pub fn save_part_slots_v2(
    engine: &VaultEngine,
    req: UpdatePartSlotsRequest,
) -> Result<PartSlotRegistryResponse, ApiError> {
    let saved = engine
        .db()
        .save_part_slot_registry(&req.slots)
        .map_err(|e| ApiError::bad_request_code("INVALID_SLOT_KEY", e.to_string()))?;
    Ok(PartSlotRegistryResponse {
        slots: saved,
        defaults: default_part_slot_definitions(),
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexPartsRequest {
    pub commit_id: String,
    pub file_id: Option<String>,
    #[serde(default)]
    pub include_blend: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexPartsResponse {
    pub commit_id: String,
    pub indexed_count: u64,
    pub preserved_bindings: u64,
    pub needs_rebind_count: u64,
    pub parts: Vec<PartWardrobeItem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPartsQuery {
    pub q: Option<String>,
    pub slot: Option<String>,
    pub character: Option<String>,
    pub format: Option<String>,
    pub level: Option<String>,
    #[serde(default)]
    pub include_excluded: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPartRequest {
    pub part_name: Option<String>,
    pub branch_name: Option<String>,
    #[serde(default)]
    pub include_blend: bool,
    #[serde(default = "default_true")]
    pub include_doc_files: bool,
}

impl Default for ExtractPartRequest {
    fn default() -> Self {
        Self {
            part_name: None,
            branch_name: None,
            include_blend: false,
            include_doc_files: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPartResponse {
    pub part_asset_id: String,
    pub commit_id: String,
    pub version_label: String,
    pub part_name: String,
    pub level: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub preserved_doc_files: Vec<String>,
}

/// Selects sibling author documentation files (`.txt`/`.md`/`.pdf` matching
/// `vault_core::is_author_doc_rel_path`) from a commit's file list.
/// Files inside `model_parent` have that prefix stripped. Root-level docs are also
/// included when `single_model_commit` is true so single-model commits keep top-level
/// `Read me.txt` / `使用说明.txt`.
pub(crate) fn select_commit_author_docs<'a>(
    files: &'a [VersionFile],
    model_parent: &str,
    single_model_commit: bool,
) -> Vec<(String, &'a VersionFile)> {
    let parent_norm = normalize_pmx_rel_path(model_parent);
    let parent_norm = if parent_norm == "." {
        String::new()
    } else {
        parent_norm
    };
    let parent_prefix_ci = if parent_norm.is_empty() {
        String::new()
    } else {
        format!("{}/", parent_norm.to_ascii_lowercase())
    };

    let mut out: Vec<(String, &'a VersionFile)> = Vec::new();
    let mut seen_ci: HashSet<String> = HashSet::new();
    for vf in files {
        if matches!(vf.role, FileRole::Pmx | FileRole::Blend | FileRole::Texture) {
            continue;
        }
        let norm = normalize_pmx_rel_path(&vf.rel_path);
        if !is_author_doc_rel_path(&norm) {
            continue;
        }
        let norm_ci = norm.to_ascii_lowercase();
        let target_rel = if parent_prefix_ci.is_empty() {
            norm.clone()
        } else if norm_ci.starts_with(&parent_prefix_ci) {
            let orig_prefix_len = parent_norm.len() + 1;
            match norm.get(orig_prefix_len..) {
                Some(stripped) if !stripped.is_empty() => stripped.to_string(),
                _ => continue,
            }
        } else if single_model_commit && !norm.contains('/') {
            norm.clone()
        } else {
            continue;
        };
        if seen_ci.insert(target_rel.to_ascii_lowercase()) {
            out.push((target_rel, vf));
        }
    }
    out.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    out
}

fn sanitize_file_stem(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        "part".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

pub fn index_parts_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    req: IndexPartsRequest,
) -> Result<IndexPartsResponse, ApiError> {
    let ver = engine.db().get_version(&req.commit_id)?;
    let (asset_id, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
    let files = engine.db().list_version_files(&req.commit_id)?;

    let target_files: Vec<&VersionFile> = if let Some(ref fid) = req.file_id {
        let trimmed = fid.trim();
        if trimmed.is_empty() {
            files.iter().collect()
        } else {
            let matched: Vec<&VersionFile> = files
                .iter()
                .filter(|f| f.id == trimmed || f.rel_path == trimmed)
                .collect();
            if matched.is_empty() {
                return Err(ApiError::not_found(format!(
                    "File '{trimmed}' not found in commit {}",
                    req.commit_id
                )));
            }
            matched
        }
    } else {
        files.iter().collect()
    };

    let mut warnings = Vec::new();
    let mut indexed_ids = Vec::new();
    let mut preserved_bindings = 0u64;
    let mut needs_rebind_count = 0u64;
    let now = Utc::now().to_rfc3339();

    let slot_defs = engine.db().get_part_slot_registry()?;
    let pmx_slot_rules = build_pmx_slot_rules(&slot_defs);

    // 1. Pure-Rust PMX part analysis (works 100% offline & on ARM64 NAS!)
    for vf in target_files.iter().filter(|f| f.role == FileRole::Pmx) {
        let bytes = match engine.read_blob(&vf.blake3_hash) {
            Ok(b) => b,
            Err(e) => {
                warnings.push(format!("无法从仓库读取 PMX {}: {e}", vf.rel_path));
                continue;
            }
        };
        let doc = match parse_full_pmx_bytes(&bytes) {
            Ok(d) => d,
            Err(e) => {
                warnings.push(format!("解析 PMX {} 失败: {e}", vf.rel_path));
                continue;
            }
        };
        let candidates = analyze_pmx_parts_with_rules(&doc, &pmx_slot_rules);
        let mut active_occ_ids = Vec::with_capacity(candidates.len());

        for c in candidates {
            let slot_key = if c.slot_key.trim().is_empty() {
                c.slot_guess.as_str().to_string()
            } else {
                c.slot_key
            };
            let locator = json!({
                "idHint": c.id_hint,
                "materialIndices": c.material_indices,
                "materialNames": c.material_names,
                "autoExtractable": c.auto_extractable,
            });
            let occ = PartOccurrenceRecord {
                id: Uuid::new_v4().to_string(),
                asset_id: asset_id.clone(),
                commit_id: req.commit_id.clone(),
                file_id: vf.id.clone(),
                file_hash: vf.blake3_hash.clone(),
                source_format: "pmx".to_string(),
                name: c.name,
                slot: slot_key,
                locator_json: locator.to_string(),
                fingerprint: c.fingerprint,
                vertex_count: c.vertex_count as u64,
                face_count: c.face_count as u64,
                materials: c.material_names,
                textures: c.referenced_textures.clone(),
                bones: c.bound_bones,
                dependencies: c.referenced_textures,
                confidence: c.confidence,
                needs_review: c.needs_review,
                warnings: c.warnings,
                created_at: now.clone(),
            };
            let (saved, preserved) = engine
                .db()
                .upsert_part_occurrence_preserving_bindings(&occ)?;
            if preserved {
                preserved_bindings += 1;
            }
            active_occ_ids.push(saved.id.clone());
            indexed_ids.push(saved.id);
        }

        let stale = engine.db().mark_stale_part_occurrences_needs_rebind(
            &req.commit_id,
            &vf.id,
            &active_occ_ids,
        )?;
        needs_rebind_count += stale;
    }

    // 2. Optional Windows Blender `.blend` part indexing (read-only via `--factory-startup --disable-autoexec`)
    let blend_files: Vec<&&VersionFile> = target_files
        .iter()
        .filter(|f| f.role == FileRole::Blend)
        .collect();
    if req.include_blend && !blend_files.is_empty() {
        let blender_opt = {
            let p = settings.blender_path.trim();
            if p.is_empty() {
                None
            } else {
                Some(p)
            }
        };
        if !cfg!(windows) && blender_opt.is_none() {
            warnings.push(
                "当前运行环境未配置 Blender，已跳过 .blend 部件索引（仅完成纯 Rust PMX 索引）。"
                    .to_string(),
            );
        } else {
            for vf in blend_files {
                let bytes = match engine.read_blob(&vf.blake3_hash) {
                    Ok(b) => b,
                    Err(e) => {
                        warnings.push(format!("无法读取 .blend {}: {e}", vf.rel_path));
                        continue;
                    }
                };
                let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
                let fname = Path::new(&vf.rel_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("model.blend");
                let tmp_blend = tmp.path().join(fname);
                fs::write(&tmp_blend, &bytes).map_err(|e| ApiError::internal(e.to_string()))?;
                let slot_rules_path = tmp.path().join("slot_rules.json");
                let slot_rules_opt = serde_json::to_vec(&pmx_slot_rules)
                    .ok()
                    .and_then(|raw| fs::write(&slot_rules_path, raw).ok())
                    .map(|_| slot_rules_path.as_path());

                match run_python_index_blend(
                    &settings.python_path,
                    &tmp_blend,
                    blender_opt,
                    slot_rules_opt,
                ) {
                    Ok(val) if val.get("ok").and_then(Value::as_bool).unwrap_or(false) => {
                        let mut active_occ_ids = Vec::new();
                        if let Some(parts_arr) = val.get("parts").and_then(Value::as_array) {
                            for p in parts_arr {
                                let obj_name = p
                                    .get("objectName")
                                    .and_then(Value::as_str)
                                    .unwrap_or("MeshObject")
                                    .to_string();
                                let slot = p
                                    .get("slotGuess")
                                    .and_then(Value::as_str)
                                    .unwrap_or("other")
                                    .to_string();
                                let fingerprint = p
                                    .get("fingerprint")
                                    .and_then(Value::as_str)
                                    .map(ToOwned::to_owned)
                                    .unwrap_or_else(|| {
                                        vault_core::CasStore::hash_bytes(
                                            format!("blend:{}:{}", vf.rel_path, obj_name).as_bytes(),
                                        )
                                    });
                                let mats = json_str_array(p.get("materialSlots"));
                                let texs = json_str_array(p.get("textures"));
                                let bones = json_str_array(p.get("vertexGroups"));
                                let p_warns = json_str_array(p.get("warnings"));
                                let locator = json!({
                                    "objectName": obj_name,
                                    "collectionPaths": p.get("collectionPaths").cloned().unwrap_or_else(|| json!([])),
                                    "armatureName": p.get("armatureName").cloned().unwrap_or(Value::Null),
                                    "shapeKeyCount": p.get("shapeKeyCount").cloned().unwrap_or_else(|| json!(0)),
                                    "driverCount": p.get("driverCount").cloned().unwrap_or_else(|| json!(0)),
                                });
                                let occ = PartOccurrenceRecord {
                                    id: Uuid::new_v4().to_string(),
                                    asset_id: asset_id.clone(),
                                    commit_id: req.commit_id.clone(),
                                    file_id: vf.id.clone(),
                                    file_hash: vf.blake3_hash.clone(),
                                    source_format: "blend".to_string(),
                                    name: obj_name,
                                    slot,
                                    locator_json: locator.to_string(),
                                    fingerprint,
                                    vertex_count: p
                                        .get("vertexCount")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0),
                                    face_count: p
                                        .get("faceCount")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0),
                                    materials: mats,
                                    textures: texs.clone(),
                                    bones,
                                    dependencies: texs,
                                    confidence: p
                                        .get("confidence")
                                        .and_then(Value::as_f64)
                                        .unwrap_or(0.5),
                                    needs_review: p
                                        .get("needsReview")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(true),
                                    warnings: p_warns,
                                    created_at: now.clone(),
                                };
                                let (saved, preserved) = engine
                                    .db()
                                    .upsert_part_occurrence_preserving_bindings(&occ)?;
                                if preserved {
                                    preserved_bindings += 1;
                                }
                                active_occ_ids.push(saved.id.clone());
                                indexed_ids.push(saved.id);
                            }
                        }
                        let stale = engine.db().mark_stale_part_occurrences_needs_rebind(
                            &req.commit_id,
                            &vf.id,
                            &active_occ_ids,
                        )?;
                        needs_rebind_count += stale;
                    }
                    Ok(val) => {
                        let msg = val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Blender 索引失败");
                        warnings.push(format!(".blend {} 索引跳过: {msg}", vf.rel_path));
                    }
                    Err(e) => {
                        warnings.push(format!(".blend {} 索引不可用: {e}", vf.rel_path));
                    }
                }
            }
        }
    }

    let id_set: HashSet<&str> = indexed_ids.iter().map(String::as_str).collect();
    let all_items = engine.db().list_parts_wardrobe_filtered(&PartWardrobeFilter {
        commit_id: Some(&req.commit_id),
        include_excluded: true,
        ..Default::default()
    })?;
    let parts: Vec<PartWardrobeItem> = all_items
        .into_iter()
        .filter(|p| id_set.contains(p.id.as_str()))
        .collect();

    Ok(IndexPartsResponse {
        commit_id: req.commit_id,
        indexed_count: parts.len() as u64,
        preserved_bindings,
        needs_rebind_count,
        parts,
        warnings,
    })
}

pub fn search_parts_v2(
    engine: &VaultEngine,
    query: SearchPartsQuery,
) -> Result<Vec<PartWardrobeItem>, ApiError> {
    let filter = PartWardrobeFilter {
        query: query.q.as_deref(),
        slot_filter: query.slot.as_deref(),
        character_filter: query.character.as_deref(),
        format_filter: query.format.as_deref(),
        level_filter: query.level.as_deref(),
        include_excluded: query.include_excluded,
        ..Default::default()
    };
    Ok(engine.db().list_parts_wardrobe_filtered(&filter)?)
}

pub fn update_part_binding_v2(
    engine: &VaultEngine,
    part_id: &str,
    mut input: UpdatePartBindingInput,
) -> Result<PartWardrobeItem, ApiError> {
    if let Some(ref raw_slot) = input.slot {
        let normalized = raw_slot.trim().to_ascii_lowercase();
        if !vault_core::is_valid_part_slot_key(&normalized) {
            return Err(ApiError::bad_request_code(
                "INVALID_SLOT_KEY",
                format!("Invalid part slot key: '{raw_slot}'"),
            ));
        }
        input.slot = Some(normalized);
    }
    Ok(engine.db().update_part_binding(part_id, input)?)
}

pub fn extract_part_v2(
    engine: &VaultEngine,
    settings: &AppSettings,
    part_id: &str,
    req: ExtractPartRequest,
) -> Result<ExtractPartResponse, ApiError> {
    let part = engine.db().get_part_wardrobe_item(part_id)?;
    let commit_files = engine.db().list_version_files(&part.commit_id)?;
    let source_vf = commit_files
        .iter()
        .find(|f| f.id == part.file_id || f.blake3_hash == part.file_hash)
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "Source file {} not found in commit {}",
                part.file_id, part.commit_id
            ))
        })?;

    let part_name = req
        .part_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| part.display_name.clone());
    let branch_name = req
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");
    let safe_stem = sanitize_file_stem(&part_name);
    let mut warnings = Vec::new();
    let mut entries: Vec<SynthesizedCommitEntry> = Vec::new();
    let mut preserved_doc_files: Vec<String> = Vec::new();

    if part.source_format.eq_ignore_ascii_case("pmx") {
        let pmx_bytes = engine.read_blob(&source_vf.blake3_hash)?;
        let doc = parse_full_pmx_bytes(&pmx_bytes)
            .map_err(|e| ApiError::bad_request(format!("Failed to parse source PMX: {e}")))?;

        // Resolve material indices from stored locator (fallback to material name match)
        let mut mat_indices: Vec<usize> = part
            .locator
            .get("materialIndices")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as usize))
                    .filter(|&i| i < doc.materials.len())
                    .collect()
            })
            .unwrap_or_default();

        if mat_indices.is_empty() && !part.materials.is_empty() {
            let wanted: HashSet<String> = part
                .materials
                .iter()
                .map(|m| m.to_ascii_lowercase())
                .collect();
            for (idx, m) in doc.materials.iter().enumerate() {
                let jp = m.name_jp.trim().to_ascii_lowercase();
                let en = m.name_en.trim().to_ascii_lowercase();
                if wanted.contains(&jp) || wanted.contains(&en) {
                    mat_indices.push(idx);
                }
            }
        }
        if mat_indices.is_empty() {
            return Err(ApiError::bad_request(
                "Unable to resolve PMX material indices for part extraction",
            ));
        }

        // Build case-insensitive lookup of source commit files for zero-copy texture reuse
        // and collect unreferenced sidecar textures (e.g. hair_flow.png) for lossless restore.
        let pmx_parent = Path::new(&source_vf.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|s| !s.is_empty() && s != ".")
            .unwrap_or_default();
        let mut commit_file_ci: HashMap<String, &VersionFile> = HashMap::new();
        for f in &commit_files {
            commit_file_ci.insert(normalize_pmx_rel_path(&f.rel_path).to_ascii_lowercase(), f);
        }

        let mut doc_ref_tex_ci: HashSet<String> = HashSet::new();
        // Only material-bound textures are taken along by extract_pmx_part.
        // An entry can exist in the PMX texture table without any material
        // referencing it. Keep those files in the sidecar pool as well.
        let used_indices = doc.materials.iter().flat_map(|m| {
            [
                m.texture_index,
                m.sphere_texture_index,
                if m.toon_is_internal { -1 } else { m.toon_index },
            ]
        });
        for idx in used_indices.filter(|&idx| idx >= 0) {
            let Some(t) = doc.textures.get(idx as usize) else {
                continue;
            };
            let norm = normalize_pmx_rel_path(t);
            doc_ref_tex_ci.insert(norm.to_ascii_lowercase());
            if !pmx_parent.is_empty() {
                doc_ref_tex_ci.insert(
                    normalize_pmx_rel_path(&format!("{pmx_parent}/{norm}")).to_ascii_lowercase(),
                );
            }
        }
        let parent_prefix_ci = if pmx_parent.is_empty() {
            String::new()
        } else {
            format!("{}/", normalize_pmx_rel_path(&pmx_parent).to_ascii_lowercase())
        };
        let mut unreferenced_files: Vec<PmxSidecarFileRef> = Vec::new();
        let mut unref_seen: HashSet<String> = HashSet::new();
        for f in &commit_files {
            if f.role != FileRole::Texture {
                continue;
            }
            let norm = normalize_pmx_rel_path(&f.rel_path);
            let norm_ci = norm.to_ascii_lowercase();
            if doc_ref_tex_ci.contains(&norm_ci) {
                continue;
            }
            let rel_for_manifest = if !parent_prefix_ci.is_empty() {
                if let Some(stripped) = norm_ci.strip_prefix(&parent_prefix_ci) {
                    let orig_prefix_len = normalize_pmx_rel_path(&pmx_parent).len() + 1;
                    let rel = norm
                        .get(orig_prefix_len..)
                        .unwrap_or(stripped)
                        .to_string();
                    rel
                } else {
                    continue;
                }
            } else {
                norm.clone()
            };
            if unref_seen.insert(rel_for_manifest.to_ascii_lowercase()) {
                unreferenced_files.push(PmxSidecarFileRef {
                    rel_path: rel_for_manifest,
                    blake3_hash: f.blake3_hash.clone(),
                    raw_size: f.raw_size,
                });
            }
        }

        let source_ctx = PmxExactRestoreSourceContext {
            source_commit_id: part.commit_id.clone(),
            source_file_id: source_vf.id.clone(),
            source_rel_path: source_vf.rel_path.clone(),
            source_pmx_blake3: source_vf.blake3_hash.clone(),
            unreferenced_files: unreferenced_files.clone(),
        };

        let (extracted, exact_manifest) =
            extract_pmx_part_with_manifest(&doc, &mat_indices, &part_name, &source_ctx)?;
        let pmx_rel = format!("{safe_stem}.pmx");
        entries.push(SynthesizedCommitEntry {
            rel_path: pmx_rel.clone(),
            role: FileRole::Pmx,
            source: CommitEntrySource::RawBytes {
                bytes: extracted.pmx_bytes.clone(),
            },
        });

        let mut bundled_textures = Vec::new();
        let mut bundled_ci: HashSet<String> = HashSet::new();
        for tex_rel in &extracted.referenced_textures {
            let norm_tex = normalize_pmx_rel_path(tex_rel);
            let k_direct = norm_tex.to_ascii_lowercase();
            let k_parent = if pmx_parent.is_empty() {
                k_direct.clone()
            } else {
                normalize_pmx_rel_path(&format!("{pmx_parent}/{norm_tex}")).to_ascii_lowercase()
            };

            if let Some(vf_tex) = commit_file_ci
                .get(&k_parent)
                .or_else(|| commit_file_ci.get(&k_direct))
            {
                if bundled_ci.insert(k_direct) {
                    entries.push(SynthesizedCommitEntry {
                        rel_path: norm_tex.clone(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::ExistingHash {
                            blake3_hash: vf_tex.blake3_hash.clone(),
                            raw_size: vf_tex.raw_size,
                        },
                    });
                    bundled_textures.push(norm_tex);
                }
            } else {
                warnings.push(format!("源提交中缺少引用贴图: {norm_tex}"));
            }
        }

        // Bundle unreferenced source sidecar textures (e.g. hair_flow.png) zero-copy as well
        // so downstream exact_restore/free_compose can restore them directly from part commits.
        for sidecar in &unreferenced_files {
            let key_ci = normalize_pmx_rel_path(&sidecar.rel_path).to_ascii_lowercase();
            if bundled_ci.insert(key_ci) {
                entries.push(SynthesizedCommitEntry {
                    rel_path: normalize_pmx_rel_path(&sidecar.rel_path),
                    role: FileRole::Texture,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: sidecar.blake3_hash.clone(),
                        raw_size: sidecar.raw_size,
                    },
                });
            }
        }

        // Bundle sibling author documentation files zero-copy (default enabled)
        if req.include_doc_files {
            let single_model = commit_files
                .iter()
                .filter(|f| f.role == FileRole::Pmx)
                .count()
                <= 1;
            let existing_ci: HashSet<String> = entries
                .iter()
                .map(|e| normalize_pmx_rel_path(&e.rel_path).to_ascii_lowercase())
                .collect();
            for (target_rel, doc_vf) in
                select_commit_author_docs(&commit_files, &pmx_parent, single_model)
            {
                let key_ci = target_rel.to_ascii_lowercase();
                if existing_ci.contains(&key_ci) {
                    continue;
                }
                entries.push(SynthesizedCommitEntry {
                    rel_path: target_rel.clone(),
                    role: FileRole::Other,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: doc_vf.blake3_hash.clone(),
                        raw_size: doc_vf.raw_size,
                    },
                });
                preserved_doc_files.push(target_rel);
            }
        }

        let exact_manifest_bytes = serde_json::to_vec_pretty(&exact_manifest)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        entries.push(SynthesizedCommitEntry {
            rel_path: "pmx_exact_restore_manifest.json".to_string(),
            role: FileRole::Other,
            source: CommitEntrySource::RawBytes {
                bytes: exact_manifest_bytes,
            },
        });

        let manifest_json = serde_json::to_vec_pretty(&json!({
            "schemaVersion": 1,
            "level": "L2",
            "format": "pmx",
            "partName": part_name,
            "slot": part.slot,
            "pmxFile": pmx_rel,
            "pmxBlake3": extracted.pmx_blake3,
            "exactRestoreManifestFile": "pmx_exact_restore_manifest.json",
            "sourceAssetId": part.asset_id,
            "sourceCommitId": part.commit_id,
            "sourceFileId": source_vf.id,
            "sourceFileHash": source_vf.blake3_hash,
            "sourceCharacter": part.character_name,
            "bundledTextures": bundled_textures,
            "unreferencedFiles": unreferenced_files,
            "preservedDocFiles": preserved_doc_files,
            "extractionReport": extracted.report,
            "createdAt": Utc::now().to_rfc3339(),
        }))
        .map_err(|e| ApiError::internal(e.to_string()))?;

        entries.push(SynthesizedCommitEntry {
            rel_path: "part_manifest.json".to_string(),
            role: FileRole::Other,
            source: CommitEntrySource::RawBytes {
                bytes: manifest_json,
            },
        });
    } else if part.source_format.eq_ignore_ascii_case("blend") {
        let blender_opt = {
            let p = settings.blender_path.trim();
            if p.is_empty() {
                None
            } else {
                Some(p)
            }
        };
        if !cfg!(windows) && blender_opt.is_none() {
            return Err(ApiError::bad_request(
                "UNSUPPORTED_FORMAT: .blend 部件提取需要 Windows Blender 环境",
            ));
        }
        let blend_bytes = engine.read_blob(&source_vf.blake3_hash)?;
        let tmp = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
        let src_blend = tmp.path().join("source.blend");
        let out_blend = tmp.path().join(format!("{safe_stem}.blend"));
        fs::write(&src_blend, &blend_bytes).map_err(|e| ApiError::internal(e.to_string()))?;

        let obj_name = part
            .locator
            .get("objectName")
            .and_then(Value::as_str)
            .unwrap_or(&part.name)
            .to_string();
        let py_res = run_python_extract_blend_part(
            &settings.python_path,
            &src_blend,
            &out_blend,
            &[obj_name],
            blender_opt,
        )
        .map_err(ApiError::bad_request)?;
        if !py_res.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            let err = py_res
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Blender 部件提取失败");
            return Err(ApiError::bad_request(err));
        }
        let physics_summary = parse_extract_physics_summary(&py_res);
        let extracted_bytes =
            fs::read(&out_blend).map_err(|e| ApiError::internal(format!("Read extracted blend: {e}")))?;
        entries.push(SynthesizedCommitEntry {
            rel_path: format!("{safe_stem}.blend"),
            role: FileRole::Blend,
            source: CommitEntrySource::RawBytes {
                bytes: extracted_bytes,
            },
        });
        if req.include_doc_files {
            let blend_parent = Path::new(&source_vf.rel_path)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .filter(|s| !s.is_empty() && s != ".")
                .unwrap_or_default();
            let single_model = commit_files
                .iter()
                .filter(|f| f.role == FileRole::Blend)
                .count()
                <= 1;
            let existing_ci: HashSet<String> = entries
                .iter()
                .map(|e| normalize_pmx_rel_path(&e.rel_path).to_ascii_lowercase())
                .collect();
            for (target_rel, doc_vf) in
                select_commit_author_docs(&commit_files, &blend_parent, single_model)
            {
                let key_ci = target_rel.to_ascii_lowercase();
                if existing_ci.contains(&key_ci) {
                    continue;
                }
                entries.push(SynthesizedCommitEntry {
                    rel_path: target_rel.clone(),
                    role: FileRole::Other,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: doc_vf.blake3_hash.clone(),
                        raw_size: doc_vf.raw_size,
                    },
                });
                preserved_doc_files.push(target_rel);
            }
        }
        let manifest_json = serde_json::to_vec_pretty(&json!({
            "schemaVersion": 1,
            "level": "L2",
            "format": "blend",
            "partName": part_name,
            "slot": part.slot,
            "sourceAssetId": part.asset_id,
            "sourceCommitId": part.commit_id,
            "sourceFileId": source_vf.id,
            "preservedDocFiles": preserved_doc_files,
            "extractedPhysicsHelperCount": physics_summary.extracted_physics_helper_count,
            "extractedPhysicsHelpers": physics_summary.extracted_physics_helpers,
            "blenderReport": py_res,
            "createdAt": Utc::now().to_rfc3339(),
        }))
        .map_err(|e| ApiError::internal(e.to_string()))?;
        entries.push(SynthesizedCommitEntry {
            rel_path: "part_manifest.json".to_string(),
            role: FileRole::Other,
            source: CommitEntrySource::RawBytes {
                bytes: manifest_json,
            },
        });
    } else {
        return Err(ApiError::bad_request(format!(
            "Unsupported part source format: {}",
            part.source_format
        )));
    }

    // Create/update standalone L2 `"part"` asset (never creates fake character!)
    let mut tags = vec!["L2".to_string(), part.slot.clone(), part.source_format.clone()];
    if let Some(ref ch) = part.character_name {
        tags.push(ch.clone());
    }
    let work_dir_uri = format!("part://{}/{}", part.asset_id, part.occurrence_id);
    let (part_asset_id, _) = engine.db().upsert_standalone_asset(
        "part",
        &part_name,
        &work_dir_uri,
        "part_extract",
        &tags,
    )?;

    let commit_res = engine.create_commit_from_entries(
        &part_asset_id,
        branch_name,
        &[],
        None,
        &format!("提取 L2 独立部件: {part_name}"),
        false,
        Some(&format!("part_extract:{}", part.commit_id)),
        entries,
    )?;

    // Record provenance dependency back to source commit & upgrade part binding to L2!
    let _ = engine.db().replace_commit_dependencies(
        &commit_res.commit.id,
        &[DependencyRecord {
            id: Uuid::new_v4().to_string(),
            owner_commit_id: commit_res.commit.id.clone(),
            target_asset_id: part.asset_id.clone(),
            target_commit_id: part.commit_id.clone(),
            role: "extracted_from".to_string(),
            required: false,
            rel_path_override: None,
            notes: format!("Extracted {} ({})", part.name, part.slot),
        }],
    );

    let _ = engine.db().update_part_binding(
        &part.occurrence_id,
        UpdatePartBindingInput {
            part_asset_id: Some(part_asset_id.clone()),
            ..Default::default()
        },
    );

    Ok(ExtractPartResponse {
        part_asset_id,
        commit_id: commit_res.commit.id,
        version_label: commit_res.commit.version_label,
        part_name,
        level: "L2".to_string(),
        file_count: commit_res.commit.file_count,
        total_bytes: commit_res.commit.total_raw_size,
        warnings,
        preserved_doc_files,
    })
}

fn json_str_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod assembly_gap_tests {
    use super::*;
    use crate::python_bridge::{parse_assemble_prune_summary, parse_extract_physics_summary};
    use crate::v2_assemblies::{
        build_assembly_v2, build_effective_blender_recipe, resolve_assembly_v2, save_assembly_v2,
        AssemblySlotInput, BuildAssemblyRequest, ResolveAssemblyRequest, SaveAssemblyRequest,
    };
    use crate::v2_downloads::DownloadAndRestoreRegistry;
    use crate::v2_jobs::JobCancelRegistry;
    use std::io::Read;
    use vault_core::{
        ArmatureMergePolicy, AssemblyRecipeV1, BlenderAssemblyRecipe, PmxAssemblyRecipe,
        SlotAssemblyOverride,
    };
    use zip::ZipArchive;

    fn build_minimal_pmx(model_name: &str, mat_names: &[&str], tex_paths: &[&str]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, model_name);
        write_str(&mut buf, model_name);
        write_str(&mut buf, "comment");
        write_str(&mut buf, "comment");

        let vert_count = (mat_names.len() * 3) as i32;
        buf.extend_from_slice(&vert_count.to_le_bytes());
        for i in 0..vert_count {
            let x = (i % 3) as f32;
            let y = (i / 3) as f32;
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&y.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.push(0); // BDEF1
            buf.push(0); // bone 0
            buf.extend_from_slice(&1.0f32.to_le_bytes());
        }

        buf.extend_from_slice(&vert_count.to_le_bytes());
        for idx in 0..vert_count as u16 {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        buf.extend_from_slice(&(tex_paths.len() as i32).to_le_bytes());
        for tp in tex_paths {
            write_str(&mut buf, tp);
        }

        buf.extend_from_slice(&(mat_names.len() as i32).to_le_bytes());
        for (mi, name) in mat_names.iter().enumerate() {
            write_str(&mut buf, name);
            write_str(&mut buf, name);
            for _ in 0..4 {
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
            for _ in 0..3 {
                buf.extend_from_slice(&0.5f32.to_le_bytes());
            }
            buf.extend_from_slice(&5.0f32.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.2f32.to_le_bytes());
            }
            buf.push(0);
            for _ in 0..4 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            let tex_idx = if tex_paths.is_empty() {
                255u8
            } else {
                (mi.min(tex_paths.len() - 1)) as u8
            };
            buf.push(tex_idx);
            buf.push(255u8); // sphere
            buf.push(0u8); // sphere mode
            buf.push(1u8); // internal toon
            buf.push(0u8); // toon index
            write_str(&mut buf, "");
            buf.extend_from_slice(&3i32.to_le_bytes());
        }

        // 1 bone
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "全ての親");
        write_str(&mut buf, "Root");
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }
        buf.push(255u8); // parent = -1
        buf.extend_from_slice(&0i32.to_le_bytes()); // layer
        buf.extend_from_slice(&0x001Eu16.to_le_bytes());
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        // 0 morphs, 0 frames, 0 rigid bodies, 0 joints
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf
    }

    fn init_test_engine() -> (TempDir, VaultEngine, AppSettings) {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        fs::create_dir_all(&vault_root).unwrap();
        let engine = VaultEngine::open(&vault_root).unwrap();
        let settings = AppSettings {
            vault_root: vault_root.to_string_lossy().to_string(),
            workspace_root: tmp.path().to_string_lossy().to_string(),
            ..AppSettings::default()
        };
        (tmp, engine, settings)
    }

    #[test]
    fn pmx_extract_bundles_author_docs_and_respects_include_doc_files_false() {
        let (_tmp, engine, settings) = init_test_engine();
        let (asset_id, _) = engine
            .db()
            .upsert_standalone_asset("model", "Anchorage", "model://anchorage", "test", &[])
            .unwrap();

        let pmx_bytes =
            build_minimal_pmx("Anchorage", &["体_Body", "髪_Hair"], &["tex/body.png", "tex/hair.png"]);
        let readme_bytes = b"Base author readme rules\n".to_vec();
        let rules_bytes = "原皮使用规则：禁止二改贩卖\n".as_bytes().to_vec();
        let root_doc_bytes = "使用说明：请标注作者\n".as_bytes().to_vec();
        let non_doc_bytes = b"scratch todo note\n".to_vec();
        let tex_readme_bytes = b"should not be bundled as doc\n".to_vec();

        let commit = engine
            .create_commit_from_entries(
                &asset_id,
                "main",
                &[],
                None,
                "initial",
                false,
                None,
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "model/anchor.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes { bytes: pmx_bytes },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/tex/body.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"PNG_BODY".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/tex/hair.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"PNG_HAIR".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/Read me.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: readme_bytes.clone(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/原皮_使用规则.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: rules_bytes.clone(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "使用说明.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: root_doc_bytes.clone(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/random_notes.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: non_doc_bytes,
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "model/tex/readme.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: tex_readme_bytes,
                        },
                    },
                ],
            )
            .unwrap();

        let indexed = index_parts_v2(
            &engine,
            &settings,
            IndexPartsRequest {
                commit_id: commit.commit.id.clone(),
                file_id: None,
                include_blend: false,
            },
        )
        .unwrap();
        let hair_part = indexed
            .parts
            .iter()
            .find(|p| p.slot == "hair")
            .expect("hair part indexed");

        // 1. Default ExtractPartRequest keeps include_doc_files == true
        let default_req = ExtractPartRequest::default();
        assert!(default_req.include_doc_files);
        let extracted = extract_part_v2(&engine, &settings, &hair_part.id, default_req).unwrap();

        let mut docs = extracted.preserved_doc_files.clone();
        docs.sort();
        assert_eq!(
            docs,
            vec![
                "Read me.txt".to_string(),
                "使用说明.txt".to_string(),
                "原皮_使用规则.txt".to_string(),
            ]
        );

        let part_files = engine.db().list_version_files(&extracted.commit_id).unwrap();
        let readme_vf = part_files
            .iter()
            .find(|f| f.rel_path == "Read me.txt")
            .expect("Read me.txt in extracted commit");
        assert_eq!(readme_vf.role, FileRole::Other);
        assert_eq!(engine.read_blob(&readme_vf.blake3_hash).unwrap(), readme_bytes);

        let rules_vf = part_files
            .iter()
            .find(|f| f.rel_path == "原皮_使用规则.txt")
            .expect("原皮_使用规则.txt in extracted commit");
        assert_eq!(engine.read_blob(&rules_vf.blake3_hash).unwrap(), rules_bytes);

        let root_vf = part_files
            .iter()
            .find(|f| f.rel_path == "使用说明.txt")
            .expect("使用说明.txt in extracted commit");
        assert_eq!(engine.read_blob(&root_vf.blake3_hash).unwrap(), root_doc_bytes);

        assert!(!part_files.iter().any(|f| f.rel_path.contains("random_notes")));
        assert!(!part_files.iter().any(|f| f.rel_path.contains("tex/readme")));

        let manifest_vf = part_files
            .iter()
            .find(|f| f.rel_path == "part_manifest.json")
            .unwrap();
        let manifest_val: Value =
            serde_json::from_slice(&engine.read_blob(&manifest_vf.blake3_hash).unwrap()).unwrap();
        assert_eq!(
            manifest_val
                .get("preservedDocFiles")
                .and_then(Value::as_array)
                .map(|a| a.len()),
            Some(3)
        );

        // 2. Explicit includeDocFiles: false skips all author docs
        let body_part = indexed
            .parts
            .iter()
            .find(|p| p.slot == "body")
            .expect("body part indexed");
        let skipped = extract_part_v2(
            &engine,
            &settings,
            &body_part.id,
            ExtractPartRequest {
                part_name: Some("BodyNoDocs".to_string()),
                branch_name: None,
                include_blend: false,
                include_doc_files: false,
            },
        )
        .unwrap();
        assert!(skipped.preserved_doc_files.is_empty());
        let skipped_files = engine.db().list_version_files(&skipped.commit_id).unwrap();
        assert!(
            !skipped_files.iter().any(|f| is_author_doc_rel_path(&f.rel_path)),
            "No author doc files should be bundled when includeDocFiles is false"
        );
    }

    #[test]
    fn build_l3_pmx_resolves_doc_collisions_and_respects_include_false() {
        let (_tmp, engine, settings) = init_test_engine();
        let registry = DownloadAndRestoreRegistry::default();
        let cancel_reg = JobCancelRegistry::default();

        let (base_aid, _) = engine
            .db()
            .upsert_standalone_asset("model", "BaseBody", "model://base", "test", &[])
            .unwrap();
        let (hair_aid, _) = engine
            .db()
            .upsert_standalone_asset("part", "HairPart", "part://hair", "test", &[])
            .unwrap();

        let shared_usage = "使用说明：通用版权声明\n".as_bytes().to_vec();
        let base_readme = b"BASE readme rules v1\n".to_vec();
        let hair_readme = b"HAIR slot different author rules v2\n".to_vec();

        let base_commit = engine
            .create_commit_from_entries(
                &base_aid,
                "main",
                &[],
                None,
                "base",
                false,
                None,
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "base.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes {
                            bytes: build_minimal_pmx("BaseBody", &["体"], &["tex/base.png"]),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/base.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"BASE_PNG".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "使用说明.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: shared_usage.clone(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "Read me.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: base_readme.clone(),
                        },
                    },
                ],
            )
            .unwrap();

        let hair_commit = engine
            .create_commit_from_entries(
                &hair_aid,
                "main",
                &[],
                None,
                "hair",
                false,
                None,
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "hair.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes {
                            bytes: build_minimal_pmx("HairPart", &["髪"], &["tex/hair.png"]),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/hair.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"HAIR_PNG".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "使用说明.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: shared_usage.clone(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "Read me.txt".to_string(),
                        role: FileRole::Other,
                        source: CommitEntrySource::RawBytes {
                            bytes: hair_readme.clone(),
                        },
                    },
                ],
            )
            .unwrap();

        let slots = vec![
            AssemblySlotInput {
                slot: "body".to_string(),
                asset_id: base_aid,
                commit_id: base_commit.commit.id,
                asset_name: Some("BaseBody".to_string()),
                version_label: None,
                character_name: None,
                level: Some("L1".to_string()),
                occurrence_id: None,
                part_asset_id: None,
                parameters: None,
            },
            AssemblySlotInput {
                slot: "hair".to_string(),
                asset_id: hair_aid,
                commit_id: hair_commit.commit.id,
                asset_name: Some("HairPart".to_string()),
                version_label: None,
                character_name: None,
                level: Some("L2".to_string()),
                occurrence_id: None,
                part_asset_id: None,
                parameters: None,
            },
        ];

        // 1. Default includeDocFiles == true: deduplicates identical 使用说明.txt and preserves
        // both base Read me.txt AND colliding slot Read me.txt at docs/hair_Read me.txt!
        let resp = build_assembly_v2(
            &engine,
            &settings,
            &registry,
            &cancel_reg,
            "desktop",
            BuildAssemblyRequest {
                outfit_commit_id: None,
                resolve_request: Some(ResolveAssemblyRequest {
                    name: "DocCollisionOutfit".to_string(),
                    slots: slots.clone(),
                    requested_outputs: vec!["pmx".to_string()],
                    recipe: None,
                }),
                target_format: "pmx".to_string(),
                run_test_motion_commit_id: None,
                save_as_asset_name: Some("DocCollisionSaved".to_string()),
                allow_texture_rewrite: Some(true),
                recipe: None,
            },
        )
        .unwrap();

        assert_eq!(resp.status, "succeeded", "errors: {:?}", resp.verification_report);
        let mut docs = resp.preserved_doc_files.clone();
        docs.sort();
        assert_eq!(
            docs,
            vec![
                "Read me.txt".to_string(),
                "docs/hair_Read me.txt".to_string(),
                "使用说明.txt".to_string(),
            ]
        );
        assert_eq!(
            resp.verification_report
                .as_ref()
                .unwrap()
                .preserved_doc_files,
            resp.preserved_doc_files
        );

        let saved_cid = resp.output_commit_id.as_deref().expect("saved commit id");
        let saved_files = engine.db().list_version_files(saved_cid).unwrap();
        let read_saved = |rel: &str| {
            let vf = saved_files
                .iter()
                .find(|f| f.rel_path == rel)
                .unwrap_or_else(|| panic!("missing {rel} in saved commit"));
            assert_eq!(vf.role, FileRole::Other);
            engine.read_blob(&vf.blake3_hash).unwrap()
        };
        assert_eq!(read_saved("使用说明.txt"), shared_usage);
        assert_eq!(read_saved("Read me.txt"), base_readme);
        assert_eq!(read_saved("docs/hair_Read me.txt"), hair_readme);

        // Verify ZIP output also contains all three doc files with exact bytes
        let dl_url = resp.download_url.as_deref().expect("download url");
        let dl_id = dl_url
            .trim_start_matches("/api/v2/downloads/")
            .trim_end_matches("/content");
        let artifact = registry.get_artifact(dl_id).expect("artifact present");
        let zip_file = fs::File::open(&artifact.file_path).unwrap();
        let mut archive = ZipArchive::new(zip_file).unwrap();
        for (entry_name, expected) in [
            ("使用说明.txt", shared_usage.as_slice()),
            ("Read me.txt", base_readme.as_slice()),
            ("docs/hair_Read me.txt", hair_readme.as_slice()),
        ] {
            let mut zf = archive.by_name(entry_name).expect("doc in L3 zip");
            let mut actual = Vec::new();
            zf.read_to_end(&mut actual).unwrap();
            assert_eq!(actual, expected);
        }

        // 2. recipe.pmx.includeDocFiles = false omits all author doc files
        let recipe_no_docs = AssemblyRecipeV1 {
            pmx: Some(PmxAssemblyRecipe {
                include_doc_files: false,
                ..PmxAssemblyRecipe::default()
            }),
            ..AssemblyRecipeV1::default()
        };
        let resp_no_docs = build_assembly_v2(
            &engine,
            &settings,
            &registry,
            &cancel_reg,
            "desktop",
            BuildAssemblyRequest {
                outfit_commit_id: None,
                resolve_request: Some(ResolveAssemblyRequest {
                    name: "DocSkippedOutfit".to_string(),
                    slots,
                    requested_outputs: vec!["pmx".to_string()],
                    recipe: Some(recipe_no_docs),
                }),
                target_format: "pmx".to_string(),
                run_test_motion_commit_id: None,
                save_as_asset_name: Some("DocSkippedSaved".to_string()),
                allow_texture_rewrite: Some(true),
                recipe: None,
            },
        )
        .unwrap();
        assert_eq!(resp_no_docs.status, "succeeded");
        assert!(resp_no_docs.preserved_doc_files.is_empty());
        let saved_no_docs_files = engine
            .db()
            .list_version_files(resp_no_docs.output_commit_id.as_deref().unwrap())
            .unwrap();
        assert!(!saved_no_docs_files
            .iter()
            .any(|f| is_author_doc_rel_path(&f.rel_path)));
    }

    #[test]
    fn python_bridge_parsers_and_effective_blender_recipe_preserve_gap1_fields() {
        let ext = parse_extract_physics_summary(&json!({
            "ok": true,
            "extractedPhysicsHelperCount": 2,
            "extractedPhysicsHelpers": ["rb_hair_01", "jt_hair_01"]
        }));
        assert_eq!(ext.extracted_physics_helper_count, 2);
        assert_eq!(ext.extracted_physics_helpers, vec!["rb_hair_01", "jt_hair_01"]);

        let prune = parse_assemble_prune_summary(&json!({
            "ok": true,
            "prunedBoneCount": 1,
            "prunedBoneNames": ["skirt_old_01"],
            "prunedPhysicsHelperCount": 2,
            "prunedPhysicsHelperNames": ["rb_skirt_01", "jt_skirt_01"]
        }));
        assert_eq!(prune.pruned_bone_count, 1);
        assert_eq!(prune.pruned_bone_names, vec!["skirt_old_01"]);
        assert_eq!(prune.pruned_physics_helper_count, 2);
        assert_eq!(
            prune.pruned_physics_helper_names,
            vec!["rb_skirt_01", "jt_skirt_01"]
        );

        let recipe = AssemblyRecipeV1 {
            blender: Some(BlenderAssemblyRecipe {
                armature_merge_policy: ArmatureMergePolicy::MergeIncrementalBones,
                hide_base_objects: vec!["OldSkirt".to_string()],
                preserve_physics_helpers: true,
                prune_unused_bones: true,
                prune_orphan_physics_helpers: Some(false),
                ..BlenderAssemblyRecipe::default()
            }),
            ..AssemblyRecipeV1::default()
        };
        let overrides = vec![SlotAssemblyOverride {
            hide_base_objects: vec!["OldTop".to_string()],
            ..SlotAssemblyOverride::default()
        }];
        let (eff, hide, policy, preserve_physics) =
            build_effective_blender_recipe(Some(&recipe), &overrides);
        let bl = eff.blender.expect("blender recipe preserved");
        assert_eq!(policy, "merge_incremental_bones");
        assert!(preserve_physics);
        assert_eq!(hide, vec!["OldSkirt".to_string(), "OldTop".to_string()]);
        assert!(bl.prune_unused_bones);
        assert_eq!(bl.prune_orphan_physics_helpers, Some(false));
    }

    #[test]
    fn l1_multi_slice_resolve_dedups_bytes_and_conflicts_and_l3_pmx_slices_once() {
        let (_tmp, engine, settings) = init_test_engine();
        let registry = DownloadAndRestoreRegistry::default();
        let cancel_reg = JobCancelRegistry::default();

        let (base_aid, _) = engine
            .db()
            .upsert_standalone_asset("model", "BaseModel", "model://base_ms", "test", &[])
            .unwrap();
        let (src_aid, _) = engine
            .db()
            .upsert_standalone_asset("model", "MultiSliceSrc", "model://src_ms", "test", &[])
            .unwrap();

        let base_commit = engine
            .create_commit_from_entries(
                &base_aid,
                "main",
                &[],
                None,
                "base",
                false,
                None,
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "base.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes {
                            bytes: build_minimal_pmx("BaseModel", &["体"], &["tex/base.png"]),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/base.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"BASE_PNG_DATA".to_vec(),
                        },
                    },
                ],
            )
            .unwrap();

        // Source character has 3 materials: 0=体_Body (excluded!), 1=髪_Front, 2=髪_Back
        let src_commit = engine
            .create_commit_from_entries(
                &src_aid,
                "main",
                &[],
                None,
                "source",
                false,
                None,
                vec![
                    SynthesizedCommitEntry {
                        rel_path: "src.pmx".to_string(),
                        role: FileRole::Pmx,
                        source: CommitEntrySource::RawBytes {
                            bytes: build_minimal_pmx(
                                "MultiSliceSrc",
                                &["体_Body", "髪_Front", "髪_Back"],
                                &["tex/body.png", "tex/hair_f.png", "tex/hair_b.png"],
                            ),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/body.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"BODY_SRC".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/hair_f.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"HAIR_F".to_vec(),
                        },
                    },
                    SynthesizedCommitEntry {
                        rel_path: "tex/hair_b.png".to_string(),
                        role: FileRole::Texture,
                        source: CommitEntrySource::RawBytes {
                            bytes: b"HAIR_B".to_vec(),
                        },
                    },
                ],
            )
            .unwrap();

        let indexed = index_parts_v2(
            &engine,
            &settings,
            IndexPartsRequest {
                commit_id: src_commit.commit.id.clone(),
                file_id: None,
                include_blend: false,
            },
        )
        .unwrap();
        let hair_slices: Vec<&PartWardrobeItem> = indexed
            .parts
            .iter()
            .filter(|p| p.slot == "hair")
            .collect();
        // If analyzer merged both 髪_* materials into 1 hair candidate, create 2 explicit occurrences
        // referencing material indices [1] and [2] directly so we strictly verify multi-slice union.
        let src_pmx_vf = engine
            .db()
            .list_version_files(&src_commit.commit.id)
            .unwrap()
            .into_iter()
            .find(|f| f.role == FileRole::Pmx)
            .unwrap();
        let (occ_f_id, occ_b_id) = if hair_slices.len() >= 2 {
            (hair_slices[0].occurrence_id.clone(), hair_slices[1].occurrence_id.clone())
        } else {
            let now = Utc::now().to_rfc3339();
            let make_occ = |name: &str, mat_idx: usize| {
                let occ = PartOccurrenceRecord {
                    id: Uuid::new_v4().to_string(),
                    asset_id: src_aid.clone(),
                    commit_id: src_commit.commit.id.clone(),
                    file_id: src_pmx_vf.id.clone(),
                    file_hash: src_pmx_vf.blake3_hash.clone(),
                    source_format: "pmx".to_string(),
                    name: name.to_string(),
                    slot: "hair".to_string(),
                    locator_json: json!({ "materialIndices": [mat_idx], "materialNames": [name] })
                        .to_string(),
                    fingerprint: vault_core::CasStore::hash_bytes(
                        format!("fp:{name}:{mat_idx}").as_bytes(),
                    ),
                    vertex_count: 3,
                    face_count: 1,
                    materials: vec![name.to_string()],
                    textures: vec![],
                    bones: vec![],
                    dependencies: vec![],
                    confidence: 0.9,
                    needs_review: false,
                    warnings: vec![],
                    created_at: now.clone(),
                };
                engine
                    .db()
                    .upsert_part_occurrence_preserving_bindings(&occ)
                    .unwrap()
                    .0
                    .id
            };
            (make_occ("髪_Front", 1), make_occ("髪_Back", 2))
        };

        let multi_slice_slots = vec![
            AssemblySlotInput {
                slot: "body".to_string(),
                asset_id: base_aid.clone(),
                commit_id: base_commit.commit.id.clone(),
                asset_name: Some("BaseModel".to_string()),
                version_label: None,
                character_name: None,
                level: Some("L1".to_string()),
                occurrence_id: None,
                part_asset_id: None,
                parameters: None,
            },
            AssemblySlotInput {
                slot: "hair".to_string(),
                asset_id: src_aid.clone(),
                commit_id: src_commit.commit.id.clone(),
                asset_name: Some("MultiSliceSrc".to_string()),
                version_label: None,
                character_name: None,
                level: Some("L1".to_string()),
                occurrence_id: Some(occ_f_id.clone()),
                part_asset_id: None,
                parameters: None,
            },
            AssemblySlotInput {
                slot: "hair".to_string(),
                asset_id: src_aid.clone(),
                commit_id: src_commit.commit.id.clone(),
                asset_name: Some("MultiSliceSrc".to_string()),
                version_label: None,
                character_name: None,
                level: Some("L1".to_string()),
                occurrence_id: Some(occ_b_id.clone()),
                part_asset_id: None,
                parameters: None,
            },
        ];

        // 1. resolve_assembly_v2: NO false SLOT_CONFLICT and NO 2x total_bytes duplication
        let resolved = resolve_assembly_v2(
            &engine,
            &settings,
            ResolveAssemblyRequest {
                name: "MultiSliceResolve".to_string(),
                slots: multi_slice_slots.clone(),
                requested_outputs: vec!["pmx".to_string()],
                recipe: None,
            },
        )
        .unwrap();
        assert!(
            !resolved
                .compatibility
                .issues
                .iter()
                .any(|i| i.code == "SLOT_CONFLICT"),
            "Same (slot, asset_id, commit_id) L1 slices must NOT emit SLOT_CONFLICT: {:?}",
            resolved.compatibility.issues
        );
        let expected_bytes: u64 = engine
            .db()
            .list_version_files(&base_commit.commit.id)
            .unwrap()
            .iter()
            .map(|f| f.raw_size)
            .sum::<u64>()
            + engine
                .db()
                .list_version_files(&src_commit.commit.id)
                .unwrap()
                .iter()
                .map(|f| f.raw_size)
                .sum::<u64>();
        assert_eq!(resolved.total_bytes, expected_bytes);
        assert_eq!(resolved.slots[1].occurrence_id.as_deref(), Some(occ_f_id.as_str()));
        assert_eq!(resolved.slots[2].occurrence_id.as_deref(), Some(occ_b_id.as_str()));

        // 2. save_assembly_v2 persists occurrenceId in assembly_slots.parameters
        let saved = save_assembly_v2(
            &engine,
            SaveAssemblyRequest {
                kind: "outfit".to_string(),
                name: "MultiSliceOutfit".to_string(),
                message: None,
                slots: multi_slice_slots,
                tracks: vec![],
                audio_commit_id: None,
                audio_file_id: None,
                recipe: None,
            },
        )
        .unwrap();
        let saved_slots = engine.db().list_assembly_slots(&saved.commit_id).unwrap();
        assert_eq!(saved_slots.len(), 3);
        assert_eq!(
            saved_slots[1].parameters.get("occurrenceId").and_then(Value::as_str),
            Some(occ_f_id.as_str())
        );
        assert_eq!(
            saved_slots[2].parameters.get("occurrenceId").and_then(Value::as_str),
            Some(occ_b_id.as_str())
        );

        // 3. build_assembly_v2 from saved outfitCommitId slices unioned material indices [1, 2] ONCE
        // (1 base material + 2 sliced hair materials = 3 materials total, NOT 1 + 2*3 = 7 materials!)
        let built = build_assembly_v2(
            &engine,
            &settings,
            &registry,
            &cancel_reg,
            "desktop",
            BuildAssemblyRequest {
                outfit_commit_id: Some(saved.commit_id),
                resolve_request: None,
                target_format: "pmx".to_string(),
                run_test_motion_commit_id: None,
                save_as_asset_name: Some("MultiSliceBuilt".to_string()),
                allow_texture_rewrite: Some(true),
                recipe: None,
            },
        )
        .unwrap();
        assert_eq!(built.status, "succeeded", "errors: {:?}", built.verification_report);
        let vr = built.verification_report.expect("verification report");
        assert_eq!(
            vr.material_count,
            Some(3),
            "Expected 1 base + 2 sliced hair materials (no 体_Body leak, no 2x full copy)"
        );
    }
}
