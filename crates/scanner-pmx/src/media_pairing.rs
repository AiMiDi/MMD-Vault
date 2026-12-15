use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::pmx::normalize_pmx_rel_path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmdMediaCandidate {
    pub id: String,
    pub rel_path: String,
    pub dir_path: String,
    pub file_name: String,
    pub blake3_hash: String,
    pub frame_max: Option<u32>,
    #[serde(default = "default_fps_num")]
    pub fps_num: u32,
    #[serde(default = "default_fps_den")]
    pub fps_den: u32,
    #[serde(default)]
    pub is_camera_only: bool,
    #[serde(default)]
    pub is_pose: bool,
    #[serde(default)]
    pub target_model_name: String,
}

fn default_fps_num() -> u32 {
    30
}

fn default_fps_den() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WavMediaCandidate {
    pub id: String,
    pub rel_path: String,
    pub dir_path: String,
    pub file_name: String,
    pub blake3_hash: String,
    pub duration_us: u64,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioPairingRecommendation {
    pub vmd_id: String,
    pub vmd_path: String,
    pub wav_id: String,
    pub wav_path: String,
    pub wav_blake3_hash: String,
    pub confidence: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_diff_us: Option<i64>,
    pub reasons: Vec<String>,
    /// True when multiple WAV entries share the exact same filename with DIFFERENT BLAKE3 content hashes.
    pub duplicate_wav_name_warning: bool,
}

/// Recommends VMD <-> WAV pairings based on directory proximity, normalized filename token similarity,
/// and duration match against VMD `frameMax / (fpsNum / fpsDen)` (default 30 fps).
/// Explicitly distinguishes same-name different-content WAVs by their `blake3Hash`.
pub fn recommend_audio_pairings(
    vmd_entries: &[VmdMediaCandidate],
    wav_entries: &[WavMediaCandidate],
) -> Vec<AudioPairingRecommendation> {
    if vmd_entries.is_empty() || wav_entries.is_empty() {
        return Vec::new();
    }

    // Detect same-filename different-content WAV collisions so callers never confuse them!
    let mut name_to_hashes: HashMap<String, HashSet<String>> = HashMap::new();
    for w in wav_entries {
        name_to_hashes
            .entry(w.file_name.to_lowercase())
            .or_default()
            .insert(w.blake3_hash.to_lowercase());
    }

    let mut recs = Vec::new();

    for vmd in vmd_entries {
        let vmd_dir = normalize_pmx_rel_path(&vmd.dir_path).to_lowercase();
        let vmd_tokens = tokenize_stem(&vmd.file_name);
        let vmd_dur_us = compute_vmd_duration_us(vmd);

        for wav in wav_entries {
            let wav_dir = normalize_pmx_rel_path(&wav.dir_path).to_lowercase();
            let wav_tokens = tokenize_stem(&wav.file_name);

            let mut score = 0.0f64;
            let mut reasons = Vec::new();

            // 1. Directory proximity
            let same_dir = vmd_dir == wav_dir;
            let related_dir = !same_dir && is_parent_or_sibling_dir(&vmd_dir, &wav_dir);
            if same_dir {
                score += 0.45;
                reasons.push("same_directory".to_string());
            } else if related_dir {
                score += 0.20;
                reasons.push("sibling_or_parent_directory".to_string());
            }

            // 2. Filename similarity (stem overlap / Jaccard)
            let name_sim = stem_similarity(&vmd_tokens, &wav_tokens);
            if name_sim >= 0.99 {
                score += 0.35;
                reasons.push("exact_stem_match".to_string());
            } else if name_sim >= 0.4 {
                score += 0.35 * name_sim;
                reasons.push(format!("filename_similarity:{:.2}", name_sim));
            } else if name_sim > 0.0 {
                score += 0.20 * name_sim;
                reasons.push(format!("partial_name_overlap:{:.2}", name_sim));
            }

            // 3. Duration match (skip duration scoring for static .vpd poses!)
            let mut duration_diff_us: Option<i64> = None;
            if !vmd.is_pose {
                if let Some(vd) = vmd_dur_us {
                    let diff = (wav.duration_us as i64) - (vd as i64);
                    duration_diff_us = Some(diff);
                    let abs_diff = diff.unsigned_abs();
                    if abs_diff <= 2_000_000 {
                        score += 0.25;
                        reasons.push(format!("duration_match_within_2s ({} ms)", abs_diff / 1000));
                    } else if abs_diff <= 5_000_000 {
                        score += 0.15;
                        reasons.push(format!("duration_match_within_5s ({} ms)", abs_diff / 1000));
                    } else if abs_diff <= 15_000_000 {
                        score += 0.06;
                        reasons.push(format!("duration_close_within_15s ({} ms)", abs_diff / 1000));
                    } else if wav.duration_us >= vd {
                        // Song is longer than motion clip (common for short dance cuts)
                        score += 0.02;
                    }
                }
            } else if same_dir && name_sim >= 0.5 {
                reasons.push("static_pose_same_dir_match".to_string());
            } else {
                // Static poses shouldn't be auto-paired to arbitrary background songs
                continue;
            }

            if score < 0.15 {
                continue;
            }

            let duplicate_wav_name_warning = name_to_hashes
                .get(&wav.file_name.to_lowercase())
                .map(|set| set.len() > 1)
                .unwrap_or(false);
            if duplicate_wav_name_warning {
                let short_hash = &wav.blake3_hash[..wav.blake3_hash.len().min(12)];
                reasons.push(format!(
                    "duplicate_wav_filename_disambiguated_by_blake3:{short_hash}"
                ));
            }

            let confidence = (score.min(1.0) * 1000.0).round() / 1000.0;
            recs.push(AudioPairingRecommendation {
                vmd_id: vmd.id.clone(),
                vmd_path: vmd.rel_path.clone(),
                wav_id: wav.id.clone(),
                wav_path: wav.rel_path.clone(),
                wav_blake3_hash: wav.blake3_hash.clone(),
                confidence,
                duration_diff_us,
                reasons,
                duplicate_wav_name_warning,
            });
        }
    }

    recs.sort_by(|a, b| {
        a.vmd_id
            .cmp(&b.vmd_id)
            .then_with(|| {
                b.confidence
                    .partial_cmp(&a.confidence)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.wav_blake3_hash.cmp(&b.wav_blake3_hash))
    });
    recs
}

fn compute_vmd_duration_us(vmd: &VmdMediaCandidate) -> Option<u64> {
    let fmax = vmd.frame_max?;
    let fps_num = vmd.fps_num.max(1) as u128;
    let fps_den = vmd.fps_den.max(1) as u128;
    Some(((fmax as u128 * 1_000_000u128 * fps_den) / fps_num) as u64)
}

fn is_parent_or_sibling_dir(a: &str, b: &str) -> bool {
    let pa = parent_dir(a);
    let pb = parent_dir(b);
    pa == b || pb == a || (!pa.is_empty() && pa == pb)
}

fn parent_dir(p: &str) -> &str {
    match p.rfind('/') {
        Some(idx) => &p[..idx],
        None => "",
    }
}

fn tokenize_stem(file_name: &str) -> HashSet<String> {
    let stem = match file_name.rfind('.') {
        Some(idx) => &file_name[..idx],
        None => file_name,
    };
    let noise = [
        "motion", "dance", "vmd", "wav", "audio", "bgm", "song", "cam", "camera", "morph", "face",
        "lip", "动作", "镜头", "音频", "原曲", "表情",
    ];
    let mut set = HashSet::new();
    for raw in stem.split(|c: char| !c.is_alphanumeric()) {
        let low = raw.to_lowercase();
        if low.is_empty() || noise.contains(&low.as_str()) {
            continue;
        }
        set.insert(low);
    }
    if set.is_empty() && !stem.is_empty() {
        set.insert(stem.to_lowercase());
    }
    set
}

fn stem_similarity(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    if inter == 0 {
        // Substring check for CJK combined stems like "极乐净土动作" vs "极乐净土"
        for ta in a {
            for tb in b {
                if ta.len() >= 2 && tb.len() >= 2 && (ta.contains(tb) || tb.contains(ta)) {
                    return 0.75;
                }
            }
        }
        return 0.0;
    }
    let union = a.union(b).count();
    inter as f64 / union as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommends_pairings_and_disambiguates_same_name_different_content_wavs() {
        let vmds = vec![VmdMediaCandidate {
            id: "vmd-1".to_string(),
            rel_path: "dance/StepTest_motion.vmd".to_string(),
            dir_path: "dance".to_string(),
            file_name: "StepTest_motion.vmd".to_string(),
            blake3_hash: "vmdhash1".to_string(),
            frame_max: Some(240), // 8.0s at 30fps
            fps_num: 30,
            fps_den: 1,
            is_camera_only: false,
            is_pose: false,
            target_model_name: "Anchorage".to_string(),
        }];

        let wavs = vec![
            WavMediaCandidate {
                id: "wav-orig".to_string(),
                rel_path: "dance/StepTest.wav".to_string(),
                dir_path: "dance".to_string(),
                file_name: "StepTest.wav".to_string(),
                blake3_hash: "aaaa1111bbbb2222".to_string(),
                duration_us: 8_100_000, // 8.1s -> exact match!
                sample_rate: 44_100,
                channels: 2,
            },
            WavMediaCandidate {
                id: "wav-alt".to_string(),
                rel_path: "alt/StepTest.wav".to_string(),
                dir_path: "alt".to_string(),
                file_name: "StepTest.wav".to_string(),
                blake3_hash: "cccc3333dddd4444".to_string(),
                duration_us: 180_000_000, // 180s -> different content, same filename!
                sample_rate: 48_000,
                channels: 2,
            },
        ];

        let recs = recommend_audio_pairings(&vmds, &wavs);
        assert_eq!(recs.len(), 2);
        // Same-dir + 8.1s duration match ranks strictly #1
        assert_eq!(recs[0].wav_id, "wav-orig");
        assert_eq!(recs[0].wav_blake3_hash, "aaaa1111bbbb2222");
        assert!(recs[0].confidence > recs[1].confidence);
        assert!(recs[0].duplicate_wav_name_warning);
        assert!(recs[1].duplicate_wav_name_warning);
        assert_ne!(recs[0].wav_blake3_hash, recs[1].wav_blake3_hash);
    }
}
