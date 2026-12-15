pub mod compat;
pub mod encoding;
pub mod types;

#[cfg(feature = "native-libmmd")]
mod native;
#[cfg(not(feature = "native-libmmd"))]
mod stub;

#[cfg(feature = "native-libmmd")]
use native as backend;
#[cfg(not(feature = "native-libmmd"))]
use stub as backend;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;

pub use compat::check_motion_compatibility;
pub use types::{
    AliasCandidateEntry, AnalysisOutput, AnalysisSummary, AssemblyBaselineDiff,
    AssemblyVerificationReport, BridgeError, Capabilities, CompatibilityReport,
    DuplicateNameAmbiguity, ExactMatchEntry, MissingTrackEntry, MmdFormat, PmdAnalysis,
    PmxAnalysis, PmxBoneEntry, PmxMaterialSummary, PmxMorphEntry, Result, SjisTruncationWarning,
    VmdAnalysis, VmdTrackNameEntry, VpdAnalysis, COMPATIBILITY_DISCLAIMER, SCHEMA_VERSION,
};

/// Return runtime capabilities and build provenance of this `libmmd-bridge` build.
pub fn capabilities() -> Capabilities {
    backend::capabilities()
}

/// Detect MMD asset format from raw magic bytes first, falling back to file extension.
pub fn detect_format(data: &[u8], path: Option<&Path>) -> Result<MmdFormat> {
    if data.starts_with(b"PMX ") {
        return Ok(MmdFormat::Pmx);
    }
    if data.starts_with(b"Vocaloid Motion Data") {
        return Ok(MmdFormat::Vmd);
    }
    if data.starts_with(b"Pmd") {
        return Ok(MmdFormat::Pmd);
    }
    if data.starts_with(b"Vocaloid Pose Data file") {
        return Ok(MmdFormat::Vpd);
    }
    if let Some(p) = path {
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if let Some(fmt) = MmdFormat::from_name(ext) {
                return Ok(fmt);
            }
        }
    }
    Err(BridgeError::UnsupportedFormat(
        "could not infer PMX/VMD/PMD/VPD from magic bytes or extension".to_string(),
    ))
}

/// Compute lowercase hex BLAKE3 digest of a byte slice.
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Verify an optional expected BLAKE3 hex hash against `actual`.
pub fn verify_blake3(actual: &str, expected: Option<&str>) -> Result<()> {
    if let Some(exp) = expected {
        let exp_norm = exp.trim().to_ascii_lowercase();
        if !exp_norm.is_empty() && exp_norm != actual {
            return Err(BridgeError::HashMismatch {
                expected: exp_norm,
                actual: actual.to_string(),
            });
        }
    }
    Ok(())
}

/// Parse raw PMX bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_pmx_bytes(data: &[u8]) -> Result<(PmxAnalysis, Vec<String>)> {
    backend::analyze_pmx_bytes(data)
}

/// Parse raw VMD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_vmd_bytes(data: &[u8]) -> Result<(VmdAnalysis, Vec<String>)> {
    backend::analyze_vmd_bytes(data)
}

/// Parse raw PMD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_pmd_bytes(data: &[u8]) -> Result<(PmdAnalysis, Vec<String>)> {
    backend::analyze_pmd_bytes(data)
}

/// Parse raw VPD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_vpd_bytes(data: &[u8]) -> Result<(VpdAnalysis, Vec<String>)> {
    backend::analyze_vpd_bytes(data)
}

/// Analyze raw bytes into a full versioned `AnalysisOutput` envelope.
pub fn analyze_bytes(
    data: &[u8],
    format_hint: Option<MmdFormat>,
    path_hint: Option<&Path>,
    expected_blake3: Option<&str>,
) -> Result<AnalysisOutput> {
    let file_hash = blake3_hex(data);
    verify_blake3(&file_hash, expected_blake3)?;

    let format = match format_hint {
        Some(f) => f,
        None => detect_format(data, path_hint)?,
    };

    let caps = capabilities();
    let (summary, warnings) = match format {
        MmdFormat::Pmx => {
            let (pmx, w) = analyze_pmx_bytes(data)?;
            (AnalysisSummary::Pmx(pmx), w)
        }
        MmdFormat::Vmd => {
            let (vmd, w) = analyze_vmd_bytes(data)?;
            (AnalysisSummary::Vmd(vmd), w)
        }
        MmdFormat::Pmd => {
            let (pmd, w) = analyze_pmd_bytes(data)?;
            (AnalysisSummary::Pmd(pmd), w)
        }
        MmdFormat::Vpd => {
            let (vpd, w) = analyze_vpd_bytes(data)?;
            (AnalysisSummary::Vpd(vpd), w)
        }
    };

    Ok(AnalysisOutput {
        status: "ok".to_string(),
        format,
        file_hash,
        file_size: data.len(),
        parser_build_id: caps.parser_build_id,
        backend: caps.backend,
        schema_version: caps.schema_version,
        generated_at: Utc::now().to_rfc3339(),
        warnings,
        summary,
    })
}

/// Read a file from disk (read-only), verify optional BLAKE3 hash, and analyze it.
pub fn analyze_file(
    path: &Path,
    format_hint: Option<MmdFormat>,
    expected_blake3: Option<&str>,
) -> Result<AnalysisOutput> {
    let data = fs::read(path)?;
    analyze_bytes(&data, format_hint, Some(path), expected_blake3)
}

/// Compute structured count and name deltas between a generated PMX and a baseline PMX.
pub fn compute_assembly_baseline_diff(
    generated: &PmxAnalysis,
    baseline: &PmxAnalysis,
    baseline_file_hash: String,
) -> AssemblyBaselineDiff {
    let diff_i64 = |a: usize, b: usize| -> i64 { (a as i64) - (b as i64) };

    let gen_bones: BTreeSet<&str> = generated.bone_names.iter().map(String::as_str).collect();
    let base_bones: BTreeSet<&str> = baseline.bone_names.iter().map(String::as_str).collect();
    let added_bones = gen_bones
        .difference(&base_bones)
        .map(|s| (*s).to_string())
        .collect();
    let removed_bones = base_bones
        .difference(&gen_bones)
        .map(|s| (*s).to_string())
        .collect();

    let gen_morphs: BTreeSet<&str> = generated.morph_names.iter().map(String::as_str).collect();
    let base_morphs: BTreeSet<&str> = baseline.morph_names.iter().map(String::as_str).collect();
    let added_morphs = gen_morphs
        .difference(&base_morphs)
        .map(|s| (*s).to_string())
        .collect();
    let removed_morphs = base_morphs
        .difference(&gen_morphs)
        .map(|s| (*s).to_string())
        .collect();

    let gen_tex: BTreeSet<&str> = generated.texture_paths.iter().map(String::as_str).collect();
    let base_tex: BTreeSet<&str> = baseline.texture_paths.iter().map(String::as_str).collect();
    let added_textures = gen_tex
        .difference(&base_tex)
        .map(|s| (*s).to_string())
        .collect();
    let removed_textures = base_tex
        .difference(&gen_tex)
        .map(|s| (*s).to_string())
        .collect();

    AssemblyBaselineDiff {
        baseline_file_hash,
        baseline_model_name: baseline.model_name_jp.clone(),
        vertex_delta: diff_i64(generated.vertex_count, baseline.vertex_count),
        face_delta: diff_i64(generated.face_count, baseline.face_count),
        material_delta: diff_i64(generated.material_count, baseline.material_count),
        texture_delta: diff_i64(generated.texture_paths.len(), baseline.texture_paths.len()),
        bone_delta: diff_i64(generated.bone_count, baseline.bone_count),
        ik_delta: diff_i64(generated.ik_count, baseline.ik_count),
        morph_delta: diff_i64(generated.morph_count, baseline.morph_count),
        display_frame_delta: diff_i64(generated.display_frame_count, baseline.display_frame_count),
        rigid_body_delta: diff_i64(generated.rigid_body_count, baseline.rigid_body_count),
        joint_delta: diff_i64(generated.joint_count, baseline.joint_count),
        soft_body_delta: diff_i64(generated.soft_body_count, baseline.soft_body_count),
        added_bones,
        removed_bones,
        added_morphs,
        removed_morphs,
        added_textures,
        removed_textures,
    }
}

/// Validate structural PMX invariants and relative texture presence on disk.
/// Returns `(missing_textures, warnings, errors)`.
pub fn validate_pmx_assembly_invariants(
    pmx: &PmxAnalysis,
    pmx_dir: Option<&Path>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut missing_textures = Vec::new();
    let mut warnings = pmx.decode_warnings.clone();
    let mut errors = Vec::new();

    if pmx.vertex_count == 0 {
        errors.push("PMX contains 0 vertices".to_string());
    }
    if pmx.face_count == 0 {
        errors.push("PMX contains 0 faces".to_string());
    }
    if pmx.bone_count == 0 {
        errors.push("PMX contains 0 bones".to_string());
    }
    if pmx.material_count == 0 {
        errors.push("PMX contains 0 materials".to_string());
    }

    let tex_count = pmx.texture_paths.len() as i32;
    let mut total_material_faces: usize = 0;
    for mat in &pmx.materials {
        total_material_faces = total_material_faces.saturating_add(mat.face_count);
        if mat.texture_index >= tex_count || mat.texture_index < -1 {
            errors.push(format!(
                "Material[{}] '{}' has out-of-bounds textureIndex {} (textureCount={tex_count})",
                mat.index, mat.name_jp, mat.texture_index
            ));
        }
        if mat.sphere_texture_index >= tex_count || mat.sphere_texture_index < -1 {
            errors.push(format!(
                "Material[{}] '{}' has out-of-bounds sphereTextureIndex {} (textureCount={tex_count})",
                mat.index, mat.name_jp, mat.sphere_texture_index
            ));
        }
        if mat.toon_mode == 0 && (mat.toon_texture_index >= tex_count || mat.toon_texture_index < -1)
        {
            errors.push(format!(
                "Material[{}] '{}' has out-of-bounds separate toonTextureIndex {} (textureCount={tex_count})",
                mat.index, mat.name_jp, mat.toon_texture_index
            ));
        }
    }

    if !pmx.materials.is_empty() {
        if total_material_faces > pmx.face_count {
            errors.push(format!(
                "Material face sum ({total_material_faces}) exceeds PMX faceCount ({})",
                pmx.face_count
            ));
        } else if total_material_faces < pmx.face_count {
            warnings.push(format!(
                "Material face sum ({total_material_faces}) is less than PMX faceCount ({})",
                pmx.face_count
            ));
        }
    }

    let bone_count_i32 = pmx.bone_count as i32;
    for bone in &pmx.bones {
        if bone.parent_index >= bone_count_i32 || bone.parent_index < -1 {
            errors.push(format!(
                "Bone[{}] '{}' has out-of-bounds parentIndex {} (boneCount={bone_count_i32})",
                bone.index, bone.name_jp, bone.parent_index
            ));
        } else if bone.parent_index == bone.index as i32 {
            errors.push(format!(
                "Bone[{}] '{}' references itself as parentIndex",
                bone.index, bone.name_jp
            ));
        }
    }

    if let Some(base_dir) = pmx_dir {
        for tex_rel in &pmx.texture_paths {
            let trimmed = tex_rel.trim();
            if trimmed.is_empty() {
                warnings.push("PMX texture table contains an empty texture path".to_string());
                continue;
            }
            let normalized_rel = normalize_relative_texture_path(trimmed);
            let has_parent_traversal = normalized_rel
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir));
            if has_parent_traversal {
                warnings.push(format!(
                    "Texture path '{trimmed}' escapes or uses non-relative path segments"
                ));
            }
            let full_path = base_dir.join(&normalized_rel);
            if !full_path.is_file() {
                missing_textures.push(trimmed.to_string());
            }
        }
        if !missing_textures.is_empty() {
            warnings.push(format!(
                "{} referenced texture(s) not found relative to '{}'",
                missing_textures.len(),
                base_dir.display()
            ));
        }
    }

    (missing_textures, warnings, errors)
}

fn normalize_relative_texture_path(rel: &str) -> PathBuf {
    let mut pb = PathBuf::new();
    for seg in rel.split(['\\', '/']) {
        if !seg.is_empty() && seg != "." {
            pb.push(seg);
        }
    }
    pb
}

/// Independently load and verify a generated PMX model via C++ `libMMD`, checking geometry/index
/// integrity, relative texture presence, optional baseline PMX diffs, and optional VMD compatibility.
/// Never panics on corrupt/missing files; returns a structured `AssemblyVerificationReport`.
pub fn verify_pmx_assembly(
    pmx_path: &Path,
    baseline_path: Option<&Path>,
    vmd_path: Option<&Path>,
) -> AssemblyVerificationReport {
    let caps = capabilities();
    let generated_at = Utc::now().to_rfc3339();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    let pmx_bytes = match fs::read(pmx_path) {
        Ok(b) => b,
        Err(e) => {
            return AssemblyVerificationReport {
                ok: false,
                status: "error".to_string(),
                file_hash: None,
                parser_build_id: caps.parser_build_id,
                backend: caps.backend,
                schema_version: caps.schema_version,
                generated_at,
                pmx_summary: None,
                missing_textures: Vec::new(),
                baseline_diff: None,
                motion_compat: None,
                warnings,
                errors: vec![format!("Failed to read PMX '{}': {e}", pmx_path.display())],
                physics_verified: false,
                disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
            };
        }
    };

    let pmx_hash = blake3_hex(&pmx_bytes);
    let (pmx, pmx_warnings) = match analyze_pmx_bytes(&pmx_bytes) {
        Ok(r) => r,
        Err(e) => {
            return AssemblyVerificationReport {
                ok: false,
                status: "error".to_string(),
                file_hash: Some(pmx_hash),
                parser_build_id: caps.parser_build_id,
                backend: caps.backend,
                schema_version: caps.schema_version,
                generated_at,
                pmx_summary: None,
                missing_textures: Vec::new(),
                baseline_diff: None,
                motion_compat: None,
                warnings,
                errors: vec![format!("[{}] {e}", e.error_code())],
                physics_verified: false,
                disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
            };
        }
    };
    warnings.extend(pmx_warnings);

    let (missing_textures, inv_warnings, inv_errors) =
        validate_pmx_assembly_invariants(&pmx, pmx_path.parent());
    warnings.extend(inv_warnings);
    errors.extend(inv_errors);

    let baseline_diff = if let Some(bp) = baseline_path {
        match fs::read(bp) {
            Ok(base_bytes) => {
                let base_hash = blake3_hex(&base_bytes);
                match analyze_pmx_bytes(&base_bytes) {
                    Ok((base_pmx, base_warns)) => {
                        warnings.extend(base_warns);
                        Some(compute_assembly_baseline_diff(&pmx, &base_pmx, base_hash))
                    }
                    Err(e) => {
                        errors.push(format!(
                            "Failed to analyze baseline PMX '{}': [{}] {e}",
                            bp.display(),
                            e.error_code()
                        ));
                        None
                    }
                }
            }
            Err(e) => {
                errors.push(format!("Failed to read baseline PMX '{}': {e}", bp.display()));
                None
            }
        }
    } else {
        None
    };

    let motion_compat = if let Some(vp) = vmd_path {
        match fs::read(vp) {
            Ok(vmd_bytes) => match analyze_vmd_bytes(&vmd_bytes) {
                Ok((vmd, vmd_warns)) => {
                    warnings.extend(vmd_warns);
                    let report = check_motion_compatibility(&pmx, &vmd);
                    if !report.not_applicable {
                        if !report.missing_bones.is_empty() {
                            warnings.push(format!(
                                "VMD motion compatibility reports {} missing bone(s)",
                                report.missing_bones.len()
                            ));
                        }
                        if !report.missing_morphs.is_empty() {
                            warnings.push(format!(
                                "VMD motion compatibility reports {} missing morph(s)",
                                report.missing_morphs.len()
                            ));
                        }
                    }
                    Some(report)
                }
                Err(e) => {
                    errors.push(format!(
                        "Failed to analyze VMD '{}': [{}] {e}",
                        vp.display(),
                        e.error_code()
                    ));
                    None
                }
            },
            Err(e) => {
                errors.push(format!("Failed to read VMD '{}': {e}", vp.display()));
                None
            }
        }
    } else {
        None
    };

    let ok = errors.is_empty();
    let status = if ok { "ok" } else { "failed" }.to_string();

    AssemblyVerificationReport {
        ok,
        status,
        file_hash: Some(pmx_hash),
        parser_build_id: caps.parser_build_id,
        backend: caps.backend,
        schema_version: caps.schema_version,
        generated_at,
        pmx_summary: Some(pmx),
        missing_textures,
        baseline_diff,
        motion_compat,
        warnings,
        errors,
        physics_verified: false,
        disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
    }
}
