use crate::api_types::{PartSlotRegistryResponse, UpdatePartSlotsRequest};
use crate::python_bridge::{run_python_extract_blend_part, run_python_index_blend};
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
    default_part_slot_definitions, AppSettings, CommitEntrySource, DependencyRecord, FileRole,
    PartOccurrenceRecord, PartSlotDefinition, PartWardrobeFilter, PartWardrobeItem,
    SynthesizedCommitEntry, UpdatePartBindingInput, VaultEngine, VersionFile,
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

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPartRequest {
    pub part_name: Option<String>,
    pub branch_name: Option<String>,
    #[serde(default)]
    pub include_blend: bool,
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
        let extracted_bytes =
            fs::read(&out_blend).map_err(|e| ApiError::internal(format!("Read extracted blend: {e}")))?;
        entries.push(SynthesizedCommitEntry {
            rel_path: format!("{safe_stem}.blend"),
            role: FileRole::Blend,
            source: CommitEntrySource::RawBytes {
                bytes: extracted_bytes,
            },
        });
        let manifest_json = serde_json::to_vec_pretty(&json!({
            "schemaVersion": 1,
            "level": "L2",
            "format": "blend",
            "partName": part_name,
            "slot": part.slot,
            "sourceAssetId": part.asset_id,
            "sourceCommitId": part.commit_id,
            "sourceFileId": source_vf.id,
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
