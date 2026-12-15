use std::collections::HashMap;

use crate::encoding::{decode_hex, matches_sjis_truncation, normalize_mmd_name, standard_mmd_aliases};
use crate::types::{
    AliasCandidateEntry, CompatibilityReport, DuplicateNameAmbiguity, ExactMatchEntry,
    MissingTrackEntry, PmxAnalysis, SjisTruncationWarning, VmdAnalysis, VmdTrackNameEntry,
    COMPATIBILITY_DISCLAIMER,
};

const VMD_NAME_SLOT_BYTES: usize = 15;

struct PmxNameSlot<'a> {
    index: usize,
    name_jp: &'a str,
    name_en: &'a str,
    norm_jp: String,
    norm_en: String,
}

/// Compare a parsed PMX model and a parsed VMD motion for bone & morph name compatibility.
///
/// Rules (per §6.4):
/// - Pure-camera/lighting VMDs return `not_applicable: true` with empty match/missing lists.
/// - Duplicate names in PMX are NEVER counted as unambiguous exact matches; they are reported
///   under `duplicate_bone_ambiguities` / `duplicate_morph_ambiguities`.
/// - Exact matches, Shift-JIS 15-byte truncation warnings, alias/normalized candidates, and
///   missing tracks are reported separately.
/// - `physics_verified` is ALWAYS `false`, accompanied by an explicit disclaimer.
pub fn check_motion_compatibility(pmx: &PmxAnalysis, vmd: &VmdAnalysis) -> CompatibilityReport {
    if vmd.is_camera_only {
        return CompatibilityReport {
            not_applicable: true,
            not_applicable_reason: Some(
                "Pure camera/lighting VMD has no bone or morph tracks; model name compatibility is not applicable."
                    .to_string(),
            ),
            pmx_model_name: pmx.model_name_jp.clone(),
            vmd_target_model_name: vmd.target_model_name.clone(),
            total_vmd_unique_bones: 0,
            total_vmd_unique_morphs: 0,
            vmd_bone_keyframe_count: vmd.bone_keyframe_count,
            vmd_morph_keyframe_count: vmd.morph_keyframe_count,
            exact_bone_matches: Vec::new(),
            exact_morph_matches: Vec::new(),
            alias_bone_candidates: Vec::new(),
            alias_morph_candidates: Vec::new(),
            sjis_truncation_warnings: Vec::new(),
            duplicate_bone_ambiguities: Vec::new(),
            duplicate_morph_ambiguities: Vec::new(),
            missing_bones: Vec::new(),
            missing_morphs: Vec::new(),
            bone_exact_coverage: 0.0,
            bone_candidate_coverage: 0.0,
            morph_exact_coverage: 0.0,
            morph_candidate_coverage: 0.0,
            physics_verified: false,
            disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
        };
    }

    // Build PMX bone slots (support both full `bones` list and fallback `bone_names` list)
    let pmx_bones: Vec<PmxNameSlot<'_>> = if !pmx.bones.is_empty() {
        pmx.bones
            .iter()
            .map(|b| PmxNameSlot {
                index: b.index,
                name_jp: b.name_jp.as_str(),
                name_en: b.name_en.as_str(),
                norm_jp: normalize_mmd_name(&b.name_jp),
                norm_en: normalize_mmd_name(&b.name_en),
            })
            .collect()
    } else {
        pmx.bone_names
            .iter()
            .enumerate()
            .map(|(idx, name)| PmxNameSlot {
                index: idx,
                name_jp: name.as_str(),
                name_en: "",
                norm_jp: normalize_mmd_name(name),
                norm_en: String::new(),
            })
            .collect()
    };

    let pmx_morphs: Vec<PmxNameSlot<'_>> = if !pmx.morphs.is_empty() {
        pmx.morphs
            .iter()
            .map(|m| PmxNameSlot {
                index: m.index,
                name_jp: m.name_jp.as_str(),
                name_en: m.name_en.as_str(),
                norm_jp: normalize_mmd_name(&m.name_jp),
                norm_en: normalize_mmd_name(&m.name_en),
            })
            .collect()
    } else {
        pmx.morph_names
            .iter()
            .enumerate()
            .map(|(idx, name)| PmxNameSlot {
                index: idx,
                name_jp: name.as_str(),
                name_en: "",
                norm_jp: normalize_mmd_name(name),
                norm_en: String::new(),
            })
            .collect()
    };

    // Build synthetic track entries if caller only populated `unique_bone_names` / `unique_morph_names`
    let fallback_bones: Vec<VmdTrackNameEntry>;
    let bone_tracks: &[VmdTrackNameEntry] = if !vmd.bone_tracks.is_empty() {
        &vmd.bone_tracks
    } else {
        fallback_bones = vmd
            .unique_bone_names
            .iter()
            .map(|name| {
                let (sjis, _) = crate::encoding::encode_sjis(name);
                VmdTrackNameEntry {
                    name: name.clone(),
                    raw_bytes_hex: crate::encoding::encode_hex(&sjis),
                    raw_byte_len: sjis.len(),
                    keyframe_count: 1,
                    frame_min: 0,
                    frame_max: 0,
                    may_be_sjis_truncated: sjis.len() >= VMD_NAME_SLOT_BYTES,
                    decode_warnings: Vec::new(),
                }
            })
            .collect();
        &fallback_bones
    };

    let fallback_morphs: Vec<VmdTrackNameEntry>;
    let morph_tracks: &[VmdTrackNameEntry] = if !vmd.morph_tracks.is_empty() {
        &vmd.morph_tracks
    } else {
        fallback_morphs = vmd
            .unique_morph_names
            .iter()
            .map(|name| {
                let (sjis, _) = crate::encoding::encode_sjis(name);
                VmdTrackNameEntry {
                    name: name.clone(),
                    raw_bytes_hex: crate::encoding::encode_hex(&sjis),
                    raw_byte_len: sjis.len(),
                    keyframe_count: 1,
                    frame_min: 0,
                    frame_max: 0,
                    may_be_sjis_truncated: sjis.len() >= VMD_NAME_SLOT_BYTES,
                    decode_warnings: Vec::new(),
                }
            })
            .collect();
        &fallback_morphs
    };

    let mut sjis_truncation_warnings = Vec::new();

    let (exact_bone_matches, alias_bone_candidates, duplicate_bone_ambiguities, missing_bones) =
        match_track_set(
            "bone",
            &pmx_bones,
            bone_tracks,
            &mut sjis_truncation_warnings,
        );

    let (exact_morph_matches, alias_morph_candidates, duplicate_morph_ambiguities, missing_morphs) =
        match_track_set(
            "morph",
            &pmx_morphs,
            morph_tracks,
            &mut sjis_truncation_warnings,
        );

    let total_bones = bone_tracks.len();
    let total_morphs = morph_tracks.len();

    let bone_exact_coverage = ratio(exact_bone_matches.len(), total_bones);
    let bone_candidate_coverage = ratio(
        total_bones.saturating_sub(missing_bones.len()),
        total_bones,
    );
    let morph_exact_coverage = ratio(exact_morph_matches.len(), total_morphs);
    let morph_candidate_coverage = ratio(
        total_morphs.saturating_sub(missing_morphs.len()),
        total_morphs,
    );

    CompatibilityReport {
        not_applicable: false,
        not_applicable_reason: None,
        pmx_model_name: pmx.model_name_jp.clone(),
        vmd_target_model_name: vmd.target_model_name.clone(),
        total_vmd_unique_bones: total_bones,
        total_vmd_unique_morphs: total_morphs,
        vmd_bone_keyframe_count: vmd.bone_keyframe_count,
        vmd_morph_keyframe_count: vmd.morph_keyframe_count,
        exact_bone_matches,
        exact_morph_matches,
        alias_bone_candidates,
        alias_morph_candidates,
        sjis_truncation_warnings,
        duplicate_bone_ambiguities,
        duplicate_morph_ambiguities,
        missing_bones,
        missing_morphs,
        bone_exact_coverage,
        bone_candidate_coverage,
        morph_exact_coverage,
        morph_candidate_coverage,
        physics_verified: false,
        disclaimer: COMPATIBILITY_DISCLAIMER.to_string(),
    }
}

fn match_track_set(
    track_kind: &str,
    pmx_slots: &[PmxNameSlot<'_>],
    vmd_tracks: &[VmdTrackNameEntry],
    sjis_warnings: &mut Vec<SjisTruncationWarning>,
) -> (
    Vec<ExactMatchEntry>,
    Vec<AliasCandidateEntry>,
    Vec<DuplicateNameAmbiguity>,
    Vec<MissingTrackEntry>,
) {
    let mut exact_map: HashMap<&str, Vec<&PmxNameSlot<'_>>> = HashMap::new();
    let mut en_map: HashMap<&str, Vec<&PmxNameSlot<'_>>> = HashMap::new();
    let mut norm_map: HashMap<&str, Vec<&PmxNameSlot<'_>>> = HashMap::new();

    for slot in pmx_slots {
        if !slot.name_jp.is_empty() {
            exact_map.entry(slot.name_jp).or_default().push(slot);
        }
        if !slot.name_en.is_empty() {
            en_map.entry(slot.name_en).or_default().push(slot);
        }
        if !slot.norm_jp.is_empty() {
            norm_map.entry(slot.norm_jp.as_str()).or_default().push(slot);
        }
        if !slot.norm_en.is_empty() && slot.norm_en != slot.norm_jp {
            norm_map.entry(slot.norm_en.as_str()).or_default().push(slot);
        }
    }

    let mut exact_matches = Vec::new();
    let mut alias_candidates = Vec::new();
    let mut duplicates = Vec::new();
    let mut missing = Vec::new();

    for track in vmd_tracks {
        // 1. Exact JP name check (guarding against duplicate names in PMX)
        if let Some(matches) = exact_map.get(track.name.as_str()) {
            if matches.len() == 1 {
                let slot = matches[0];
                exact_matches.push(ExactMatchEntry {
                    vmd_name: track.name.clone(),
                    pmx_name: slot.name_jp.to_string(),
                    pmx_index: slot.index,
                    keyframe_count: track.keyframe_count,
                });
            } else {
                let indices: Vec<usize> = matches.iter().map(|s| s.index).collect();
                duplicates.push(DuplicateNameAmbiguity {
                    track_kind: track_kind.to_string(),
                    name: track.name.clone(),
                    pmx_indices: indices.clone(),
                    keyframe_count: track.keyframe_count,
                    message: format!(
                        "PMX contains {} {track_kind}s named '{}' (indices {:?}); cannot treat as an unambiguous exact match",
                        matches.len(),
                        track.name,
                        indices
                    ),
                });
            }
            continue;
        }

        // 2. Shift-JIS 15-byte truncation check against longer PMX names
        let raw_bytes = decode_hex(&track.raw_bytes_hex);
        let truncated_candidates: Vec<&PmxNameSlot<'_>> = pmx_slots
            .iter()
            .filter(|slot| matches_sjis_truncation(slot.name_jp, &raw_bytes, VMD_NAME_SLOT_BYTES))
            .collect();
        if !truncated_candidates.is_empty() {
            let candidate_names: Vec<String> = truncated_candidates
                .iter()
                .map(|s| s.name_jp.to_string())
                .collect();
            let candidate_indices: Vec<usize> =
                truncated_candidates.iter().map(|s| s.index).collect();
            sjis_warnings.push(SjisTruncationWarning {
                track_kind: track_kind.to_string(),
                vmd_name: track.name.clone(),
                vmd_raw_bytes_hex: track.raw_bytes_hex.clone(),
                candidate_pmx_names: candidate_names.clone(),
                candidate_pmx_indices: candidate_indices,
                keyframe_count: track.keyframe_count,
                message: format!(
                    "VMD {track_kind} '{}' ({} raw Shift-JIS bytes) matches 15-byte truncated prefix of PMX {track_kind}(s) {:?}",
                    track.name,
                    raw_bytes.len(),
                    candidate_names
                ),
            });
            continue;
        }

        // 3. Alias / English / Normalized candidate check
        let mut found_alias = false;

        // 3a. Exact English name match
        if let Some(en_hits) = en_map.get(track.name.as_str()) {
            for slot in en_hits {
                alias_candidates.push(AliasCandidateEntry {
                    vmd_name: track.name.clone(),
                    pmx_name: slot.name_jp.to_string(),
                    pmx_index: slot.index,
                    match_reason: "english_name".to_string(),
                    keyframe_count: track.keyframe_count,
                });
            }
            found_alias = true;
        }

        // 3b. Normalized name (fullwidth/halfwidth/whitespace/case)
        if !found_alias {
            let norm = normalize_mmd_name(&track.name);
            if let Some(norm_hits) = norm_map.get(norm.as_str()) {
                for slot in norm_hits {
                    alias_candidates.push(AliasCandidateEntry {
                        vmd_name: track.name.clone(),
                        pmx_name: slot.name_jp.to_string(),
                        pmx_index: slot.index,
                        match_reason: "normalized".to_string(),
                        keyframe_count: track.keyframe_count,
                    });
                }
                found_alias = true;
            }
        }

        // 3c. Curated standard JP <-> EN MMD alias table
        if !found_alias {
            let aliases = standard_mmd_aliases(&track.name);
            for &alias_norm in aliases {
                if let Some(hits) = norm_map.get(alias_norm) {
                    for slot in hits {
                        alias_candidates.push(AliasCandidateEntry {
                            vmd_name: track.name.clone(),
                            pmx_name: slot.name_jp.to_string(),
                            pmx_index: slot.index,
                            match_reason: "standard_alias".to_string(),
                            keyframe_count: track.keyframe_count,
                        });
                    }
                    found_alias = true;
                    break;
                }
            }
        }

        if found_alias {
            continue;
        }

        // 4. Missing track (still note if 15-byte slot was saturated)
        if track.may_be_sjis_truncated || raw_bytes.len() >= VMD_NAME_SLOT_BYTES {
            sjis_warnings.push(SjisTruncationWarning {
                track_kind: track_kind.to_string(),
                vmd_name: track.name.clone(),
                vmd_raw_bytes_hex: track.raw_bytes_hex.clone(),
                candidate_pmx_names: Vec::new(),
                candidate_pmx_indices: Vec::new(),
                keyframe_count: track.keyframe_count,
                message: format!(
                    "Missing VMD {track_kind} '{}' fills all {} bytes of the Shift-JIS VMD field and may have been truncated on export",
                    track.name,
                    raw_bytes.len()
                ),
            });
        }

        missing.push(MissingTrackEntry {
            name: track.name.clone(),
            raw_bytes_hex: track.raw_bytes_hex.clone(),
            keyframe_count: track.keyframe_count,
        });
    }

    (exact_matches, alias_candidates, duplicates, missing)
}

fn ratio(num: usize, denom: usize) -> f64 {
    if denom == 0 {
        1.0
    } else {
        (num as f64) / (denom as f64)
    }
}
