use std::collections::HashMap;
use std::path::Path;

use encoding_rs::SHIFT_JIS;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::pmx::{parse_pmx_file, PmxDocument};
use crate::vmd::{hex_to_bytes, parse_motion_file, VmdAnalysis, VmdTrackNameInfo};

pub const COMPATIBILITY_DISCLAIMER: &str =
    "Name coverage only; pose, proportions, IK, bone hierarchy, physics, and clipping require independent verification.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AliasCandidate {
    pub vmd_name: String,
    pub pmx_name: String,
    pub pmx_index: usize,
    /// `"englishName"` | `"normalized"` | `"standardAlias"`
    pub match_kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TruncationWarning {
    pub vmd_name: String,
    pub raw_hex: String,
    pub raw_byte_len: usize,
    pub had_decode_error: bool,
    pub candidate_pmx_names: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateAmbiguity {
    pub vmd_name: String,
    pub pmx_indices: Vec<usize>,
    pub pmx_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityReport {
    pub model_name: String,
    pub motion_target_name: String,
    pub motion_version: String,
    pub is_pose: bool,
    pub is_camera_only: bool,
    pub not_applicable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason: Option<String>,
    /// Always `false`: name matching never verifies physical simulation or clipping.
    pub physics_verified: bool,
    pub disclaimer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_max: Option<u32>,
    pub vmd_bone_keyframe_count: usize,
    pub vmd_morph_keyframe_count: usize,
    pub vmd_unique_bone_count: usize,
    pub vmd_unique_morph_count: usize,
    pub exact_bone_matches: Vec<String>,
    pub exact_morph_matches: Vec<String>,
    pub bone_alias_candidates: Vec<AliasCandidate>,
    pub morph_alias_candidates: Vec<AliasCandidate>,
    pub bone_truncation_warnings: Vec<TruncationWarning>,
    pub morph_truncation_warnings: Vec<TruncationWarning>,
    pub ambiguous_duplicate_bones: Vec<DuplicateAmbiguity>,
    pub ambiguous_duplicate_morphs: Vec<DuplicateAmbiguity>,
    pub missing_bones: Vec<String>,
    pub missing_morphs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bone_coverage_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bone_coverage_with_candidates_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morph_coverage_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub morph_coverage_with_candidates_ratio: Option<f64>,
    pub warnings: Vec<String>,
}

/// Convenience helper: parses a PMX file and a VMD/VPD file strictly read-only and checks name compatibility.
pub fn check_pmx_vmd_files(pmx_path: &Path, motion_path: &Path) -> Result<CompatibilityReport> {
    let pmx = parse_pmx_file(pmx_path)?;
    let vmd = parse_motion_file(motion_path)?;
    Ok(check_pmx_vmd_compatibility(&pmx, &vmd))
}

/// Checks pure-Rust name compatibility between a parsed `PmxDocument` and a parsed `VmdAnalysis` (VMD or VPD).
pub fn check_pmx_vmd_compatibility(pmx: &PmxDocument, vmd: &VmdAnalysis) -> CompatibilityReport {
    let model_name = if !pmx.model_info.name_jp.trim().is_empty() {
        pmx.model_info.name_jp.trim().to_string()
    } else {
        pmx.model_info.name_en.trim().to_string()
    };

    let bones: Vec<(String, String)> = pmx
        .bones
        .iter()
        .map(|b| (b.name_jp.clone(), b.name_en.clone()))
        .collect();
    let morphs: Vec<(String, String)> = pmx
        .morphs
        .iter()
        .map(|m| (m.name_jp.clone(), m.name_en.clone()))
        .collect();

    check_compatibility_from_lists(&model_name, &bones, &morphs, vmd)
}

/// Core compatibility matcher operating on `(name_jp, name_en)` bone & morph slices and a `VmdAnalysis`.
pub fn check_compatibility_from_lists(
    model_name: &str,
    pmx_bones: &[(String, String)],
    pmx_morphs: &[(String, String)],
    vmd: &VmdAnalysis,
) -> CompatibilityReport {
    let mut warnings = vmd.warnings.clone();

    if vmd.is_camera_only {
        return CompatibilityReport {
            model_name: model_name.to_string(),
            motion_target_name: vmd.target_model_name.clone(),
            motion_version: vmd.version.clone(),
            is_pose: vmd.is_pose,
            is_camera_only: true,
            not_applicable: true,
            not_applicable_reason: Some(
                "Pure camera/light/shadow VMD has no model bone or morph tracks".to_string(),
            ),
            physics_verified: false,
            disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
            frame_min: vmd.frame_min,
            frame_max: vmd.frame_max,
            vmd_bone_keyframe_count: vmd.bone_keyframe_count,
            vmd_morph_keyframe_count: vmd.morph_keyframe_count,
            vmd_unique_bone_count: vmd.bone_tracks.len(),
            vmd_unique_morph_count: vmd.morph_tracks.len(),
            exact_bone_matches: Vec::new(),
            exact_morph_matches: Vec::new(),
            bone_alias_candidates: Vec::new(),
            morph_alias_candidates: Vec::new(),
            bone_truncation_warnings: Vec::new(),
            morph_truncation_warnings: Vec::new(),
            ambiguous_duplicate_bones: Vec::new(),
            ambiguous_duplicate_morphs: Vec::new(),
            missing_bones: Vec::new(),
            missing_morphs: Vec::new(),
            bone_coverage_ratio: None,
            bone_coverage_with_candidates_ratio: None,
            morph_coverage_ratio: None,
            morph_coverage_with_candidates_ratio: None,
            warnings,
        };
    }

    let bone_res = match_track_domain(pmx_bones, &vmd.bone_tracks, true, &mut warnings);
    let morph_res = match_track_domain(pmx_morphs, &vmd.morph_tracks, false, &mut warnings);

    let vmd_unique_bone_count = vmd.bone_tracks.len();
    let vmd_unique_morph_count = vmd.morph_tracks.len();

    let bone_coverage_ratio = ratio_opt(bone_res.exact.len(), vmd_unique_bone_count);
    let bone_covered_any = bone_res.exact.len()
        + bone_res.aliases.len()
        + bone_res
            .truncations
            .iter()
            .filter(|t| !t.candidate_pmx_names.is_empty())
            .count()
        + bone_res.duplicates.len();
    let bone_coverage_with_candidates_ratio = ratio_opt(bone_covered_any, vmd_unique_bone_count);

    let morph_coverage_ratio = ratio_opt(morph_res.exact.len(), vmd_unique_morph_count);
    let morph_covered_any = morph_res.exact.len()
        + morph_res.aliases.len()
        + morph_res
            .truncations
            .iter()
            .filter(|t| !t.candidate_pmx_names.is_empty())
            .count()
        + morph_res.duplicates.len();
    let morph_coverage_with_candidates_ratio = ratio_opt(morph_covered_any, vmd_unique_morph_count);

    CompatibilityReport {
        model_name: model_name.to_string(),
        motion_target_name: vmd.target_model_name.clone(),
        motion_version: vmd.version.clone(),
        is_pose: vmd.is_pose,
        is_camera_only: false,
        not_applicable: false,
        not_applicable_reason: None,
        physics_verified: false,
        disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
        frame_min: vmd.frame_min,
        frame_max: vmd.frame_max,
        vmd_bone_keyframe_count: vmd.bone_keyframe_count,
        vmd_morph_keyframe_count: vmd.morph_keyframe_count,
        vmd_unique_bone_count,
        vmd_unique_morph_count,
        exact_bone_matches: bone_res.exact,
        exact_morph_matches: morph_res.exact,
        bone_alias_candidates: bone_res.aliases,
        morph_alias_candidates: morph_res.aliases,
        bone_truncation_warnings: bone_res.truncations,
        morph_truncation_warnings: morph_res.truncations,
        ambiguous_duplicate_bones: bone_res.duplicates,
        ambiguous_duplicate_morphs: morph_res.duplicates,
        missing_bones: bone_res.missing,
        missing_morphs: morph_res.missing,
        bone_coverage_ratio,
        bone_coverage_with_candidates_ratio,
        morph_coverage_ratio,
        morph_coverage_with_candidates_ratio,
        warnings,
    }
}

struct DomainMatchResult {
    exact: Vec<String>,
    aliases: Vec<AliasCandidate>,
    truncations: Vec<TruncationWarning>,
    duplicates: Vec<DuplicateAmbiguity>,
    missing: Vec<String>,
}

fn match_track_domain(
    pmx_entries: &[(String, String)],
    vmd_tracks: &[VmdTrackNameInfo],
    is_bone: bool,
    warnings: &mut Vec<String>,
) -> DomainMatchResult {
    let mut exact_jp_indices: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut en_lower_indices: HashMap<String, Vec<usize>> = HashMap::new();
    let mut norm_jp_indices: HashMap<String, Vec<usize>> = HashMap::new();
    let mut sjis_encoded: Vec<(usize, &str, Vec<u8>)> = Vec::with_capacity(pmx_entries.len());

    for (idx, (jp, en)) in pmx_entries.iter().enumerate() {
        if !jp.is_empty() {
            exact_jp_indices.entry(jp.as_str()).or_default().push(idx);
            let norm = normalize_mmd_name(jp);
            if !norm.is_empty() {
                norm_jp_indices.entry(norm).or_default().push(idx);
            }
            let (enc, _, _) = SHIFT_JIS.encode(jp);
            sjis_encoded.push((idx, jp.as_str(), enc.into_owned()));
        }
        let en_trim = en.trim();
        if !en_trim.is_empty() {
            en_lower_indices
                .entry(normalize_mmd_name(en_trim))
                .or_default()
                .push(idx);
        }
    }

    let mut exact = Vec::new();
    let mut aliases = Vec::new();
    let mut truncations = Vec::new();
    let mut duplicates = Vec::new();
    let mut missing = Vec::new();

    for track in vmd_tracks {
        let vmd_raw = hex_to_bytes(&track.raw_hex).unwrap_or_default();

        // 1. Exact Japanese name match (with duplicate-name ambiguity protection per §6.4!)
        if let Some(indices) = exact_jp_indices.get(track.name.as_str()) {
            if indices.len() > 1 {
                duplicates.push(DuplicateAmbiguity {
                    vmd_name: track.name.clone(),
                    pmx_indices: indices.clone(),
                    pmx_names: indices
                        .iter()
                        .map(|&i| pmx_entries[i].0.clone())
                        .collect(),
                });
                continue;
            }
            // Check if a longer Shift-JIS PMX name ALSO shares this exact 15-byte prefix
            if track.may_be_truncated && vmd_raw.len() == 15 {
                let longer: Vec<String> = sjis_encoded
                    .iter()
                    .filter(|(_, _, enc)| enc.len() > 15 && enc.starts_with(&vmd_raw))
                    .map(|(_, name, _)| (*name).to_string())
                    .collect();
                if !longer.is_empty() {
                    warnings.push(format!(
                        "Track '{}' matched exact 15-byte name, but longer PMX names also share its Shift-JIS prefix: {:?}",
                        track.name, longer
                    ));
                }
            }
            exact.push(track.name.clone());
            continue;
        }

        // 2. Shift-JIS 15-byte truncation / encoding prefix matching
        if (track.may_be_truncated || track.had_decode_error) && !vmd_raw.is_empty() {
            let mut prefix_candidates: Vec<String> = sjis_encoded
                .iter()
                .filter(|(_, _, enc)| {
                    if enc.len() > vmd_raw.len() && enc.starts_with(&vmd_raw) {
                        return true;
                    }
                    // Handle trailing split 2-byte Shift-JIS lead byte at index 14
                    if track.had_decode_error
                        && vmd_raw.len() == 15
                        && enc.len() >= 15
                        && enc.starts_with(&vmd_raw[..14])
                    {
                        return true;
                    }
                    false
                })
                .map(|(_, name, _)| (*name).to_string())
                .collect();
            prefix_candidates.sort();
            prefix_candidates.dedup();

            if !prefix_candidates.is_empty() {
                truncations.push(TruncationWarning {
                    vmd_name: track.name.clone(),
                    raw_hex: track.raw_hex.clone(),
                    raw_byte_len: track.raw_byte_len,
                    had_decode_error: track.had_decode_error,
                    candidate_pmx_names: prefix_candidates,
                    reason: if track.had_decode_error {
                        "15-byte Shift-JIS field cut mid-character; matched longer PMX name prefix"
                            .to_string()
                    } else {
                        "15-byte Shift-JIS field likely truncated; matched longer PMX name prefix"
                            .to_string()
                    },
                });
                continue;
            }
        }

        // 3. Normalized JP match (full-width/half-width, whitespace, case)
        let norm_vmd = normalize_mmd_name(&track.name);
        if let Some(indices) = norm_jp_indices.get(&norm_vmd) {
            if indices.len() > 1 {
                duplicates.push(DuplicateAmbiguity {
                    vmd_name: track.name.clone(),
                    pmx_indices: indices.clone(),
                    pmx_names: indices
                        .iter()
                        .map(|&i| pmx_entries[i].0.clone())
                        .collect(),
                });
            } else {
                let idx = indices[0];
                aliases.push(AliasCandidate {
                    vmd_name: track.name.clone(),
                    pmx_name: pmx_entries[idx].0.clone(),
                    pmx_index: idx,
                    match_kind: "normalized".to_string(),
                });
            }
            continue;
        }

        // 4. PMX English name match
        if let Some(indices) = en_lower_indices.get(&norm_vmd) {
            let idx = indices[0];
            let display = if !pmx_entries[idx].0.is_empty() {
                pmx_entries[idx].0.clone()
            } else {
                pmx_entries[idx].1.clone()
            };
            aliases.push(AliasCandidate {
                vmd_name: track.name.clone(),
                pmx_name: display,
                pmx_index: idx,
                match_kind: "englishName".to_string(),
            });
            continue;
        }

        // 5. Standard MMD JP <-> EN alias lookup
        if let Some((idx, pmx_name)) =
            lookup_standard_alias(&norm_vmd, is_bone, &norm_jp_indices, &en_lower_indices, pmx_entries)
        {
            aliases.push(AliasCandidate {
                vmd_name: track.name.clone(),
                pmx_name,
                pmx_index: idx,
                match_kind: "standardAlias".to_string(),
            });
            continue;
        }

        // Record unmatched truncation/encoding warning separately so the artist sees WHY it missed
        if track.may_be_truncated || track.had_decode_error {
            truncations.push(TruncationWarning {
                vmd_name: track.name.clone(),
                raw_hex: track.raw_hex.clone(),
                raw_byte_len: track.raw_byte_len,
                had_decode_error: track.had_decode_error,
                candidate_pmx_names: Vec::new(),
                reason: if track.had_decode_error {
                    "Shift-JIS decoding error and no PMX name matched".to_string()
                } else {
                    "15-byte Shift-JIS field reached limit and no PMX name matched".to_string()
                },
            });
        }

        missing.push(track.name.clone());
    }

    DomainMatchResult {
        exact,
        aliases,
        truncations,
        duplicates,
        missing,
    }
}

fn ratio_opt(num: usize, den: usize) -> Option<f64> {
    if den == 0 {
        None
    } else {
        Some(((num as f64 / den as f64) * 10000.0).round() / 10000.0)
    }
}

/// Normalizes full-width ASCII (`！..～`), ideographic spaces, whitespace, and ASCII case.
fn normalize_mmd_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        let mapped = match ch {
            '\u{3000}' | '\t' | '\r' | '\n' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            other => other,
        };
        if mapped == ' ' || mapped == '_' {
            continue;
        }
        for lc in mapped.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

const STANDARD_BONE_ALIASES: &[(&str, &[&str])] = &[
    ("全ての親", &["mother", "allparent", "root"]),
    ("センター", &["center"]),
    ("グルーブ", &["groove"]),
    ("腰", &["waist", "hips", "pelvis"]),
    ("下半身", &["lowerbody"]),
    ("上半身", &["upperbody"]),
    ("上半身2", &["upperbody2"]),
    ("首", &["neck"]),
    ("頭", &["head"]),
    ("両目", &["eyes"]),
    ("左目", &["lefteye", "eyel"]),
    ("右目", &["righteye", "eyer"]),
    ("左肩", &["leftshoulder", "shoulderl"]),
    ("右肩", &["rightshoulder", "shoulderr"]),
    ("左腕", &["leftarm", "arml"]),
    ("右腕", &["rightarm", "armr"]),
    ("左ひじ", &["leftelbow", "elbowl"]),
    ("右ひじ", &["rightelbow", "elbowr"]),
    ("左手首", &["leftwrist", "wristl"]),
    ("右手首", &["rightwrist", "wristr"]),
    ("左足", &["leftleg", "legl"]),
    ("右足", &["rightleg", "legr"]),
    ("左ひざ", &["leftknee", "kneel"]),
    ("右ひざ", &["rightknee", "kneer"]),
    ("左足首", &["leftankle", "anklel"]),
    ("右足首", &["rightankle", "ankler"]),
    ("左足ik", &["leftlegik", "legikl"]),
    ("右足ik", &["rightlegik", "legikr"]),
    ("左つま先ik", &["lefttoeik", "toeikl"]),
    ("右つま先ik", &["righttoeik", "toeikr"]),
];

const STANDARD_MORPH_ALIASES: &[(&str, &[&str])] = &[
    ("まばたき", &["blink"]),
    ("笑い", &["smile", "blinkhappy"]),
    ("ウィンク", &["wink"]),
    ("ウィンク右", &["winkright", "winkr"]),
    ("あ", &["a", "aa"]),
    ("い", &["i", "ih"]),
    ("う", &["u", "ou"]),
    ("え", &["e", "ee"]),
    ("お", &["o", "oh"]),
    ("真面目", &["serious"]),
    ("困る", &["troubled", "sad"]),
    ("にこり", &["cheerful", "happy"]),
    ("怒り", &["angry"]),
];

fn lookup_standard_alias(
    norm_vmd: &str,
    is_bone: bool,
    norm_jp_indices: &HashMap<String, Vec<usize>>,
    en_lower_indices: &HashMap<String, Vec<usize>>,
    pmx_entries: &[(String, String)],
) -> Option<(usize, String)> {
    let table = if is_bone {
        STANDARD_BONE_ALIASES
    } else {
        STANDARD_MORPH_ALIASES
    };

    for &(jp, ens) in table {
        let norm_jp = normalize_mmd_name(jp);
        if norm_vmd == norm_jp {
            // VMD has JP name; check if PMX uses any standard EN alias
            for &en in ens {
                if let Some(idxs) = en_lower_indices.get(en).or_else(|| norm_jp_indices.get(en)) {
                    let i = idxs[0];
                    let display = if !pmx_entries[i].0.is_empty() {
                        pmx_entries[i].0.clone()
                    } else {
                        pmx_entries[i].1.clone()
                    };
                    return Some((i, display));
                }
            }
        } else if ens.contains(&norm_vmd) {
            // VMD has EN name; check if PMX has canonical JP name
            if let Some(idxs) = norm_jp_indices.get(&norm_jp) {
                let i = idxs[0];
                return Some((i, pmx_entries[i].0.clone()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pmx::parse_pmx_file;
    use crate::vmd::test_helpers::build_synthetic_vmd_v2;
    use crate::vmd::{parse_vmd_bytes, parse_vmd_file};

    #[test]
    fn compatibility_handles_exact_alias_truncation_duplicate_missing_and_camera_only() {
        let pmx_bones = vec![
            ("センター".to_string(), "center".to_string()),
            ("上半身".to_string(), "upper body".to_string()),
            ("左足ＩＫ".to_string(), "left leg IK".to_string()), // full-width IK
            ("重複ボーン".to_string(), "dup1".to_string()),
            ("重複ボーン".to_string(), "dup2".to_string()), // duplicate!
            (
                "左スカート前中央_物理用01".to_string(),
                "skirt_f_c_01".to_string(),
            ), // >15 bytes in Shift-JIS!
        ];
        let pmx_morphs = vec![
            ("まばたき".to_string(), "blink".to_string()),
            ("あ".to_string(), "a".to_string()),
        ];

        // Build VMD with:
        // - exact: センター
        // - normalized width: 左足IK (half-width vs full-width ＩＫ)
        // - standard EN alias: upper body -> 上半身
        // - duplicate ambiguity: 重複ボーン
        // - 15-byte Shift-JIS truncated: 左スカート前中央_物理用01 (automatically truncated to 15 bytes in VMD!)
        // - missing: 存在しない骨
        let vmd_bytes = build_synthetic_vmd_v2(
            "TestModel",
            &[
                ("センター", 0),
                ("左足IK", 5),
                ("upper body", 10),
                ("重複ボーン", 15),
                ("左スカート前中央_物理用01", 20),
                ("存在しない骨", 25),
            ],
            &[("まばたき", 0), ("missing_morph", 10)],
            &[],
        );
        let vmd = parse_vmd_bytes(&vmd_bytes).unwrap();
        let report = check_compatibility_from_lists("TestPMX", &pmx_bones, &pmx_morphs, &vmd);

        assert!(!report.not_applicable);
        assert!(!report.physics_verified);
        assert_eq!(report.exact_bone_matches, vec!["センター"]);
        assert_eq!(report.ambiguous_duplicate_bones.len(), 1);
        assert_eq!(report.ambiguous_duplicate_bones[0].vmd_name, "重複ボーン");
        assert_eq!(report.ambiguous_duplicate_bones[0].pmx_indices, vec![3, 4]);
        assert!(report
            .bone_alias_candidates
            .iter()
            .any(|a| a.vmd_name == "左足IK" && a.pmx_name == "左足ＩＫ"));
        assert!(report
            .bone_alias_candidates
            .iter()
            .any(|a| a.vmd_name == "upper body" && a.pmx_name == "上半身"));
        assert_eq!(report.bone_truncation_warnings.len(), 1);
        assert_eq!(
            report.bone_truncation_warnings[0].candidate_pmx_names,
            vec!["左スカート前中央_物理用01"]
        );
        assert_eq!(report.missing_bones, vec!["存在しない骨"]);
        assert_eq!(report.exact_morph_matches, vec!["まばたき"]);
        assert_eq!(report.missing_morphs, vec!["missing_morph"]);

        // Pure camera VMD -> notApplicable = true
        let cam_bytes = build_synthetic_vmd_v2("カメラ・照明", &[], &[], &[0, 30, 60]);
        let cam = parse_vmd_bytes(&cam_bytes).unwrap();
        let cam_report = check_compatibility_from_lists("TestPMX", &pmx_bones, &pmx_morphs, &cam);
        assert!(cam_report.not_applicable);
        assert!(cam_report.is_camera_only);
        assert!(!cam_report.physics_verified);
        assert!(cam_report.bone_coverage_ratio.is_none());
    }

    #[test]
    fn real_workspace_anchorage_release1_11_pmx_and_5_vmd_cross_verification() {
        let base = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX");
        if !base.is_dir() {
            return;
        }

        let mut pmx_files = Vec::new();
        let mut vmd_files = Vec::new();
        for entry in walkdir::WalkDir::new(base).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            match p.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("pmx") => pmx_files.push(p.to_path_buf()),
                Some("vmd") => vmd_files.push(p.to_path_buf()),
                _ => {}
            }
        }
        pmx_files.sort();
        vmd_files.sort();

        assert_eq!(pmx_files.len(), 11, "Expected 11 PMX files under 01_PMX");
        assert_eq!(vmd_files.len(), 5, "Expected 5 VMD files under 01_PMX");

        // All 11 PMX parse cleanly
        let mut parsed_pmx = Vec::new();
        for p in &pmx_files {
            let doc = parse_pmx_file(p)
                .unwrap_or_else(|e| panic!("Failed to parse PMX {}: {e}", p.display()));
            parsed_pmx.push((p.clone(), doc));
        }

        // All 5 VMD parse cleanly and match §6.4 exact numbers
        let mut step_test: Option<VmdAnalysis> = None;
        let mut back_hair: Option<VmdAnalysis> = None;
        for v in &vmd_files {
            let analysis = parse_vmd_file(v)
                .unwrap_or_else(|e| panic!("Failed to parse VMD {}: {e}", v.display()));
            let fname = v.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if fname.eq_ignore_ascii_case("StepTest.vmd") {
                assert_eq!(analysis.bone_keyframe_count, 455);
                assert_eq!(analysis.morph_keyframe_count, 42);
                assert_eq!(analysis.frame_max, Some(240));
                assert_eq!(analysis.unique_bone_names.len(), 31);
                assert_eq!(analysis.unique_morph_names.len(), 5);
                step_test = Some(analysis);
            } else if fname.contains("后发检查_84帧") {
                assert_eq!(analysis.bone_keyframe_count, 84);
                assert_eq!(analysis.frame_max, Some(83));
                back_hair = Some(analysis);
            }
        }

        let step = step_test.expect("StepTest.vmd must exist under 01_PMX");
        assert!(back_hair.is_some(), "后发检查_84帧.vmd must exist under 01_PMX");

        // Verify StepTest.vmd's 31 unique bones & 5 unique morphs match all 4 models in 07_Moon & 08_Moon_33!
        let moon_models: Vec<_> = parsed_pmx
            .iter()
            .filter(|(p, _)| {
                let s = p.to_string_lossy();
                s.contains("07_Moon") || s.contains("08_Moon_33")
            })
            .collect();
        assert_eq!(moon_models.len(), 4);

        for (pmx_path, doc) in moon_models {
            let report = check_pmx_vmd_compatibility(doc, &step);
            assert!(
                !report.physics_verified,
                "physics_verified must always be false"
            );
            assert_eq!(
                report.exact_bone_matches.len(),
                31,
                "Expected 31/31 exact bone matches for StepTest.vmd on {} (missing={:?}, dup={:?})",
                pmx_path.display(),
                report.missing_bones,
                report.ambiguous_duplicate_bones
            );
            assert_eq!(
                report.exact_morph_matches.len(),
                5,
                "Expected 5/5 exact morph matches for StepTest.vmd on {} (missing={:?})",
                pmx_path.display(),
                report.missing_morphs
            );
            assert_eq!(report.bone_coverage_ratio, Some(1.0));
            assert_eq!(report.morph_coverage_ratio, Some(1.0));
        }
    }
}
