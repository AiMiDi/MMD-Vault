use crate::service::ApiError;
use chrono::Utc;
use scanner_pmx::compat::{check_pmx_vmd_compatibility, CompatibilityReport};
use scanner_pmx::pmx::{normalize_pmx_rel_path, parse_pmx_bytes};
use scanner_pmx::vmd::parse_motion_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use vault_core::{CachedAnalysisRecord, CachedCompatibilityRecord, FileRole, VaultEngine};

pub const RUST_PARSER_BUILD: &str = concat!("scanner-pmx/", env!("CARGO_PKG_VERSION"));
pub const ANALYSIS_SCHEMA_VERSION: u32 = 1;

// -----------------------------------------------------------------------------
// DTOs aligned with M4L spec & Frontend `CompatibilityModal` / `FileAnalysisResponse`
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MmdAnalyzerCapabilityInfo {
    pub available: bool,
    pub engine: String, // "libmmd-cpp" | "rust-native"
    pub binary_path: Option<String>,
    pub parser_build_id: String,
    pub supports_pmx: bool,
    pub supports_vmd: bool,
    pub supports_pmd: bool,
    pub supports_vpd: bool,
    pub lib_hash: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityPreviewRequest {
    pub pmx_commit_id: String,
    pub pmx_file_id: Option<String>,
    pub vmd_commit_id: String,
    pub vmd_file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatTrackMatchDto {
    pub name: String,
    pub matched_by: String, // "exact" | "normalized" | "alias" | "truncated_sjis"
    pub target_name: Option<String>,
    pub frame_count: Option<u64>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatWarningItemDto {
    pub kind: String,  // "sjis_truncation" | "duplicate_name" | "alias_candidate" | "encoding" | "other"
    pub track: String, // "bone" | "morph" | "general"
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityPreviewResponse {
    pub pmx_commit_id: String,
    pub pmx_file_id: String,
    pub pmx_file_name: String,
    pub pmx_file_hash: String,
    pub vmd_commit_id: String,
    pub vmd_file_id: String,
    pub vmd_file_name: String,
    pub vmd_file_hash: String,
    pub analyzer_engine: String,
    pub parser_build: String,
    pub is_camera_only: bool,
    pub is_pose: bool,
    pub not_applicable: bool,
    pub not_applicable_reason: Option<String>,
    pub bone_coverage_pct: f64,
    pub morph_coverage_pct: f64,
    pub bone_coverage_with_candidates_pct: f64,
    pub morph_coverage_with_candidates_pct: f64,
    pub total_vmd_bones: u64,
    pub matched_bones_count: u64,
    pub total_vmd_morphs: u64,
    pub matched_morphs_count: u64,
    pub total_bone_keyframes: u64,
    pub total_morph_keyframes: u64,
    pub max_frame: u64,
    pub matched_bones: Vec<CompatTrackMatchDto>,
    pub missing_bones: Vec<String>,
    pub matched_morphs: Vec<CompatTrackMatchDto>,
    pub missing_morphs: Vec<String>,
    pub warnings: Vec<CompatWarningItemDto>,
    pub physics_verified: bool,
    pub disclaimer: String,
    pub discrepancy_notes: Vec<String>,
    pub libmmd_cross_check: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAnalysisResponse {
    pub file_id: String,
    pub commit_id: String,
    pub rel_path: String,
    pub file_hash: String,
    pub role: FileRole,
    pub engine: String,
    pub parser_build: String,
    pub schema_version: u32,
    pub status: String,
    pub cache_hit: bool,
    pub summary: Value,
    pub missing_textures_in_commit: Vec<String>,
    pub warnings: Vec<String>,
    pub libmmd_cross_check: Option<Value>,
    pub cached_at: String,
}

// -----------------------------------------------------------------------------
// Optional `mmd-analyzer.exe` (C++ libMMD Rust FFI) Discovery & Subprocess Probe
// -----------------------------------------------------------------------------

pub fn detect_mmd_analyzer_path() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("MODEL_VAULT_MMD_ANALYZER_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    let bin_name = if cfg!(windows) {
        "mmd-analyzer.exe"
    } else {
        "mmd-analyzer"
    };

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(bin_name));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("release").join(bin_name));
                candidates.push(parent.join("debug").join(bin_name));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("target").join("release").join(bin_name));
        candidates.push(cwd.join("target").join("debug").join(bin_name));
        candidates.push(
            cwd.join("crates")
                .join("libmmd-bridge")
                .join("target")
                .join("release")
                .join(bin_name),
        );
        candidates.push(
            cwd.join("crates")
                .join("libmmd-bridge")
                .join("target")
                .join("debug")
                .join(bin_name),
        );
    }

    candidates.into_iter().find(|p| p.is_file())
}

pub fn probe_mmd_analyzer_capabilities() -> MmdAnalyzerCapabilityInfo {
    if let Some(bin) = detect_mmd_analyzer_path() {
        if let Ok(out) = Command::new(&bin).arg("capabilities").output() {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<Value>(&out.stdout) {
                    let avail = val
                        .get("available")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if avail {
                        return MmdAnalyzerCapabilityInfo {
                            available: true,
                            engine: val
                                .get("backend")
                                .and_then(|v| v.as_str())
                                .unwrap_or("libmmd-cpp")
                                .to_string(),
                            binary_path: Some(bin.to_string_lossy().to_string()),
                            parser_build_id: val
                                .get("parserBuildId")
                                .and_then(|v| v.as_str())
                                .unwrap_or("libmmd-cpp")
                                .to_string(),
                            supports_pmx: val
                                .get("supportsPmx")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(true),
                            supports_vmd: val
                                .get("supportsVmd")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(true),
                            supports_pmd: val
                                .get("supportsPmd")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                            supports_vpd: val
                                .get("supportsVpd")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                            lib_hash: val
                                .get("libHash")
                                .and_then(|v| v.as_str())
                                .map(ToOwned::to_owned),
                        };
                    }
                }
            }
        }
    }

    MmdAnalyzerCapabilityInfo {
        available: true,
        engine: "rust-native".to_string(),
        binary_path: None,
        parser_build_id: RUST_PARSER_BUILD.to_string(),
        supports_pmx: true,
        supports_vmd: true,
        supports_pmd: false,
        supports_vpd: true,
        lib_hash: None,
    }
}

fn run_mmd_analyzer_file(
    bin: &Path,
    bytes: &[u8],
    ext: &str,
    expected_blake3: &str,
) -> Option<Value> {
    let tmp = TempDir::new().ok()?;
    let tmp_file = tmp.path().join(format!("input.{ext}"));
    fs::write(&tmp_file, bytes).ok()?;
    let out = Command::new(bin)
        .args([
            "analyze",
            "--file",
            &tmp_file.to_string_lossy(),
            "--format",
            ext,
            "--expected-blake3",
            expected_blake3,
        ])
        .output()
        .ok()?;
    serde_json::from_slice::<Value>(&out.stdout).ok()
}

fn run_mmd_analyzer_compat(bin: &Path, pmx_bytes: &[u8], vmd_bytes: &[u8]) -> Option<Value> {
    let tmp = TempDir::new().ok()?;
    let pmx_path = tmp.path().join("model.pmx");
    let vmd_path = tmp.path().join("motion.vmd");
    fs::write(&pmx_path, pmx_bytes).ok()?;
    fs::write(&vmd_path, vmd_bytes).ok()?;
    let out = Command::new(bin)
        .args([
            "compat",
            "--pmx",
            &pmx_path.to_string_lossy(),
            "--vmd",
            &vmd_path.to_string_lossy(),
        ])
        .output()
        .ok()?;
    serde_json::from_slice::<Value>(&out.stdout).ok()
}

// -----------------------------------------------------------------------------
// File Structural Analysis (`GET /api/v2/commits/:id/files/:fileId/analysis`)
// -----------------------------------------------------------------------------

pub fn analyze_commit_file_v2(
    engine: &VaultEngine,
    commit_id: &str,
    file_id: &str,
) -> Result<FileAnalysisResponse, ApiError> {
    let all_files = engine.db().list_version_files(commit_id)?;
    let vf = all_files
        .iter()
        .find(|f| f.id == file_id || f.rel_path == file_id)
        .ok_or_else(|| {
            ApiError::not_found(format!("File {file_id} not found in commit {commit_id}"))
        })?;

    let ext = Path::new(&vf.rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let cap = probe_mmd_analyzer_capabilities();
    let parser_build = if cap.engine == "libmmd-cpp" {
        format!("{RUST_PARSER_BUILD}+{}", cap.parser_build_id)
    } else {
        RUST_PARSER_BUILD.to_string()
    };

    // 1. Check structural cache by `(file_hash, parser_build, schema_version)`!
    let (mut summary, mut warnings, mut status, libmmd_cross_check, cached_at, cache_hit) =
        if let Some(cached) =
            engine
                .db()
                .get_cached_analysis(&vf.blake3_hash, &parser_build, ANALYSIS_SCHEMA_VERSION)?
        {
            let parsed: Value = serde_json::from_str(&cached.result_json).unwrap_or_else(|_| json!({}));
            let s = parsed.get("summary").cloned().unwrap_or_else(|| parsed.clone());
            let w: Vec<String> = parsed
                .get("warnings")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let cc = parsed.get("libmmdCrossCheck").cloned();
            (s, w, cached.status, cc, cached.created_at, true)
        } else {
            let bytes = engine.read_blob(&vf.blake3_hash)?;
            let mut w: Vec<String> = Vec::new();
            let mut st = "ok".to_string();
            let sum = match ext.as_str() {
                "pmx" => match parse_pmx_bytes(&bytes) {
                    Ok(doc) => json!({
                        "format": "pmx",
                        "version": doc.header.version,
                        "modelNameJp": doc.model_info.name_jp,
                        "modelNameEn": doc.model_info.name_en,
                        "commentJp": doc.model_info.comment_jp,
                        "vertexCount": doc.vertices.len(),
                        "faceCount": doc.face_count,
                        "materialCount": doc.materials.len(),
                        "texturePaths": doc.referenced_textures(),
                        "boneCount": doc.bones.len(),
                        "morphCount": doc.morphs.len(),
                        "rigidBodyCount": doc.rigid_bodies.len(),
                        "jointCount": doc.joints.len(),
                    }),
                    Err(err) => {
                        st = "error".to_string();
                        w.push(format!("PMX 解析失败: {err}"));
                        json!({ "format": "pmx", "error": err.to_string() })
                    }
                },
                "vmd" | "vpd" => match parse_motion_bytes(&bytes, Some(&ext)) {
                    Ok(vmd) => {
                        w.extend(vmd.warnings.clone());
                        serde_json::to_value(&vmd).unwrap_or_else(|_| json!({}))
                    }
                    Err(err) => {
                        st = "error".to_string();
                        w.push(format!("动作解析失败: {err}"));
                        json!({ "format": ext, "error": err.to_string() })
                    }
                },
                _ => {
                    json!({
                        "format": ext,
                        "rawSize": vf.raw_size,
                        "role": vf.role,
                    })
                }
            };

            let cross_check = if matches!(ext.as_str(), "pmx" | "vmd" | "pmd" | "vpd") {
                cap.binary_path
                    .as_deref()
                    .and_then(|p| run_mmd_analyzer_file(Path::new(p), &bytes, &ext, &vf.blake3_hash))
            } else {
                None
            };

            let now = Utc::now().to_rfc3339();
            let cache_blob = json!({
                "summary": sum,
                "warnings": w,
                "libmmdCrossCheck": cross_check,
            });
            let _ = engine.db().save_cached_analysis(&CachedAnalysisRecord {
                file_hash: vf.blake3_hash.clone(),
                parser_build: parser_build.clone(),
                schema_version: ANALYSIS_SCHEMA_VERSION,
                format: ext.clone(),
                status: st.clone(),
                result_json: cache_blob.to_string(),
                created_at: now.clone(),
            });
            (sum, w, st, cross_check, now, false)
        };

    // 2. Per §10 M4L bullet 4: relative texture references MUST be resolved independently per commit!
    let mut missing_textures_in_commit = Vec::new();
    if ext == "pmx" {
        if let Some(tex_arr) = summary.get("texturePaths").and_then(|v| v.as_array()) {
            let commit_rels_ci: HashSet<String> = all_files
                .iter()
                .map(|f| normalize_pmx_rel_path(&f.rel_path).to_ascii_lowercase())
                .collect();
            let pmx_parent = Path::new(&vf.rel_path)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();

            for tex_val in tex_arr {
                if let Some(tex_rel) = tex_val.as_str() {
                    let candidate = if pmx_parent.is_empty() {
                        normalize_pmx_rel_path(tex_rel)
                    } else {
                        normalize_pmx_rel_path(&format!("{pmx_parent}/{tex_rel}"))
                    };
                    let k1 = candidate.to_ascii_lowercase();
                    let k2 = normalize_pmx_rel_path(tex_rel).to_ascii_lowercase();
                    if !commit_rels_ci.contains(&k1) && !commit_rels_ci.contains(&k2) {
                        missing_textures_in_commit.push(candidate);
                    }
                }
            }
            if !missing_textures_in_commit.is_empty() {
                warnings.push(format!(
                    "当前提交中缺少 {} 张 PMX 引用贴图",
                    missing_textures_in_commit.len()
                ));
            }
            if let Some(obj) = summary.as_object_mut() {
                obj.insert(
                    "missingTexturesInCommit".to_string(),
                    json!(missing_textures_in_commit),
                );
            }
        }
    }

    Ok(FileAnalysisResponse {
        file_id: vf.id.clone(),
        commit_id: commit_id.to_string(),
        rel_path: vf.rel_path.clone(),
        file_hash: vf.blake3_hash.clone(),
        role: vf.role,
        engine: cap.engine,
        parser_build,
        schema_version: ANALYSIS_SCHEMA_VERSION,
        status: {
            if status.is_empty() {
                status = "ok".to_string();
            }
            status
        },
        cache_hit,
        summary,
        missing_textures_in_commit,
        warnings,
        libmmd_cross_check,
        cached_at,
    })
}

// -----------------------------------------------------------------------------
// PMX + VMD/VPD Compatibility Preview (`POST /api/v2/compatibility/preview`)
// -----------------------------------------------------------------------------

pub fn preview_compatibility_v2(
    engine: &VaultEngine,
    req: CompatibilityPreviewRequest,
) -> Result<CompatibilityPreviewResponse, ApiError> {
    let pmx_files = engine.db().list_version_files(&req.pmx_commit_id)?;
    let pmx_vf = match req.pmx_file_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(fid) => pmx_files
            .iter()
            .find(|f| f.id == fid || f.rel_path == fid)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "PMX file '{fid}' not found in commit {}",
                    req.pmx_commit_id
                ))
            })?,
        None => pmx_files
            .iter()
            .filter(|f| f.role == FileRole::Pmx)
            .max_by_key(|f| f.raw_size)
            .ok_or_else(|| {
                ApiError::not_found(format!("No PMX file found in commit {}", req.pmx_commit_id))
            })?,
    };

    let vmd_files = engine.db().list_version_files(&req.vmd_commit_id)?;
    let vmd_vf = match req.vmd_file_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(fid) => vmd_files
            .iter()
            .find(|f| f.id == fid || f.rel_path == fid)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "VMD/VPD file '{fid}' not found in commit {}",
                    req.vmd_commit_id
                ))
            })?,
        None => vmd_files
            .iter()
            .filter(|f| f.role == FileRole::Vmd)
            .max_by_key(|f| f.raw_size)
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "No VMD/VPD file found in commit {}",
                    req.vmd_commit_id
                ))
            })?,
    };

    let cap = probe_mmd_analyzer_capabilities();
    let parser_build = if cap.engine == "libmmd-cpp" {
        format!("{RUST_PARSER_BUILD}+{}", cap.parser_build_id)
    } else {
        RUST_PARSER_BUILD.to_string()
    };

    // Check cache by `(pmx_hash, vmd_hash, parser_build, schema_version)`
    if let Some(cached) = engine.db().get_cached_compatibility(
        &pmx_vf.blake3_hash,
        &vmd_vf.blake3_hash,
        &parser_build,
        ANALYSIS_SCHEMA_VERSION,
    )? {
        if let Ok(mut dto) = serde_json::from_str::<CompatibilityPreviewResponse>(&cached.result_json) {
            dto.pmx_commit_id = req.pmx_commit_id;
            dto.pmx_file_id = pmx_vf.id.clone();
            dto.pmx_file_name = pmx_vf.rel_path.clone();
            dto.vmd_commit_id = req.vmd_commit_id;
            dto.vmd_file_id = vmd_vf.id.clone();
            dto.vmd_file_name = vmd_vf.rel_path.clone();
            return Ok(dto);
        }
    }

    let pmx_bytes = engine.read_blob(&pmx_vf.blake3_hash)?;
    let vmd_bytes = engine.read_blob(&vmd_vf.blake3_hash)?;
    let vmd_ext = Path::new(&vmd_vf.rel_path)
        .extension()
        .and_then(|e| e.to_str());

    let pmx_doc = parse_pmx_bytes(&pmx_bytes)
        .map_err(|e| ApiError::bad_request(format!("Failed to parse PMX: {e}")))?;
    let vmd_doc = parse_motion_bytes(&vmd_bytes, vmd_ext)
        .map_err(|e| ApiError::bad_request(format!("Failed to parse VMD/VPD: {e}")))?;

    let report: CompatibilityReport = check_pmx_vmd_compatibility(&pmx_doc, &vmd_doc);

    // Optional libMMD C++ cross-check (only when mmd-analyzer.exe is available on Windows!)
    let mut discrepancy_notes = Vec::new();
    let libmmd_cross_check = if let Some(ref bin) = cap.binary_path {
        let cc = run_mmd_analyzer_compat(Path::new(bin), &pmx_bytes, &vmd_bytes);
        if let Some(ref val) = cc {
            let root = val.get("report").unwrap_or(val);
            if let Some(cpp_exact_bones) = root
                .get("exactBoneMatches")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
            {
                if cpp_exact_bones != report.exact_bone_matches.len() {
                    discrepancy_notes.push(format!(
                        "Rust ({}) 与 libMMD C++ ({}) 精确匹配骨骼数不一致",
                        report.exact_bone_matches.len(),
                        cpp_exact_bones
                    ));
                }
            }
            if let Some(cpp_missing) = root
                .get("missingBones")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
            {
                if cpp_missing != report.missing_bones.len() {
                    discrepancy_notes.push(format!(
                        "Rust ({}) 与 libMMD C++ ({}) 缺失骨骼数不一致",
                        report.missing_bones.len(),
                        cpp_missing
                    ));
                }
            }
        }
        cc
    } else {
        None
    };

    let bone_kf_map: HashMap<&str, u64> = vmd_doc
        .bone_tracks
        .iter()
        .map(|t| (t.name.as_str(), t.keyframe_count as u64))
        .collect();
    let morph_kf_map: HashMap<&str, u64> = vmd_doc
        .morph_tracks
        .iter()
        .map(|t| (t.name.as_str(), t.keyframe_count as u64))
        .collect();

    let mut matched_bones: Vec<CompatTrackMatchDto> = report
        .exact_bone_matches
        .iter()
        .map(|name| CompatTrackMatchDto {
            name: name.clone(),
            matched_by: "exact".to_string(),
            target_name: Some(name.clone()),
            frame_count: bone_kf_map.get(name.as_str()).copied(),
            warnings: Vec::new(),
        })
        .collect();
    for a in &report.bone_alias_candidates {
        matched_bones.push(CompatTrackMatchDto {
            name: a.vmd_name.clone(),
            matched_by: if a.match_kind == "normalized" {
                "normalized".to_string()
            } else {
                "alias".to_string()
            },
            target_name: Some(a.pmx_name.clone()),
            frame_count: bone_kf_map.get(a.vmd_name.as_str()).copied(),
            warnings: vec![format!("通过 {} 匹配到 {}", a.match_kind, a.pmx_name)],
        });
    }

    let mut matched_morphs: Vec<CompatTrackMatchDto> = report
        .exact_morph_matches
        .iter()
        .map(|name| CompatTrackMatchDto {
            name: name.clone(),
            matched_by: "exact".to_string(),
            target_name: Some(name.clone()),
            frame_count: morph_kf_map.get(name.as_str()).copied(),
            warnings: Vec::new(),
        })
        .collect();
    for a in &report.morph_alias_candidates {
        matched_morphs.push(CompatTrackMatchDto {
            name: a.vmd_name.clone(),
            matched_by: if a.match_kind == "normalized" {
                "normalized".to_string()
            } else {
                "alias".to_string()
            },
            target_name: Some(a.pmx_name.clone()),
            frame_count: morph_kf_map.get(a.vmd_name.as_str()).copied(),
            warnings: vec![format!("通过 {} 匹配到 {}", a.match_kind, a.pmx_name)],
        });
    }

    let mut warnings: Vec<CompatWarningItemDto> = Vec::new();
    for tw in &report.bone_truncation_warnings {
        warnings.push(CompatWarningItemDto {
            kind: "sjis_truncation".to_string(),
            track: "bone".to_string(),
            name: tw.vmd_name.clone(),
            detail: format!("{} (raw={}B)", tw.reason, tw.raw_byte_len),
        });
    }
    for tw in &report.morph_truncation_warnings {
        warnings.push(CompatWarningItemDto {
            kind: "sjis_truncation".to_string(),
            track: "morph".to_string(),
            name: tw.vmd_name.clone(),
            detail: format!("{} (raw={}B)", tw.reason, tw.raw_byte_len),
        });
    }
    for dup in &report.ambiguous_duplicate_bones {
        warnings.push(CompatWarningItemDto {
            kind: "duplicate_name".to_string(),
            track: "bone".to_string(),
            name: dup.vmd_name.clone(),
            detail: format!("模型中存在重名骨骼索引 {:?}", dup.pmx_indices),
        });
    }
    for dup in &report.ambiguous_duplicate_morphs {
        warnings.push(CompatWarningItemDto {
            kind: "duplicate_name".to_string(),
            track: "morph".to_string(),
            name: dup.vmd_name.clone(),
            detail: format!("模型中存在重名表情索引 {:?}", dup.pmx_indices),
        });
    }
    for w in &report.warnings {
        warnings.push(CompatWarningItemDto {
            kind: "other".to_string(),
            track: "general".to_string(),
            name: String::new(),
            detail: w.clone(),
        });
    }

    let bone_cov_pct = report.bone_coverage_ratio.unwrap_or(0.0) * 100.0;
    let morph_cov_pct = report.morph_coverage_ratio.unwrap_or(0.0) * 100.0;
    let bone_cov_cand_pct = report.bone_coverage_with_candidates_ratio.unwrap_or(0.0) * 100.0;
    let morph_cov_cand_pct = report.morph_coverage_with_candidates_ratio.unwrap_or(0.0) * 100.0;

    let dto = CompatibilityPreviewResponse {
        pmx_commit_id: req.pmx_commit_id,
        pmx_file_id: pmx_vf.id.clone(),
        pmx_file_name: pmx_vf.rel_path.clone(),
        pmx_file_hash: pmx_vf.blake3_hash.clone(),
        vmd_commit_id: req.vmd_commit_id,
        vmd_file_id: vmd_vf.id.clone(),
        vmd_file_name: vmd_vf.rel_path.clone(),
        vmd_file_hash: vmd_vf.blake3_hash.clone(),
        analyzer_engine: cap.engine,
        parser_build: parser_build.clone(),
        is_camera_only: report.is_camera_only,
        is_pose: report.is_pose,
        not_applicable: report.not_applicable,
        not_applicable_reason: report.not_applicable_reason,
        bone_coverage_pct: (bone_cov_pct * 10.0).round() / 10.0,
        morph_coverage_pct: (morph_cov_pct * 10.0).round() / 10.0,
        bone_coverage_with_candidates_pct: (bone_cov_cand_pct * 10.0).round() / 10.0,
        morph_coverage_with_candidates_pct: (morph_cov_cand_pct * 10.0).round() / 10.0,
        total_vmd_bones: report.vmd_unique_bone_count as u64,
        matched_bones_count: report.exact_bone_matches.len() as u64,
        total_vmd_morphs: report.vmd_unique_morph_count as u64,
        matched_morphs_count: report.exact_morph_matches.len() as u64,
        total_bone_keyframes: report.vmd_bone_keyframe_count as u64,
        total_morph_keyframes: report.vmd_morph_keyframe_count as u64,
        max_frame: report.frame_max.unwrap_or(0) as u64,
        matched_bones,
        missing_bones: report.missing_bones,
        matched_morphs,
        missing_morphs: report.missing_morphs,
        warnings,
        physics_verified: false,
        disclaimer: report.disclaimer,
        discrepancy_notes,
        libmmd_cross_check,
    };

    if let Ok(serialized) = serde_json::to_string(&dto) {
        let _ = engine
            .db()
            .save_cached_compatibility(&CachedCompatibilityRecord {
                pmx_hash: pmx_vf.blake3_hash.clone(),
                vmd_hash: vmd_vf.blake3_hash.clone(),
                parser_build,
                schema_version: ANALYSIS_SCHEMA_VERSION,
                result_json: serialized,
                created_at: Utc::now().to_rfc3339(),
            });
    }

    Ok(dto)
}
