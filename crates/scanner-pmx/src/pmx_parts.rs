use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::pmx::{normalize_pmx_rel_path, PmxWeightType};
use crate::pmx_codec::{parse_full_pmx_bytes, parse_full_pmx_file, FullPmxDocument};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartSlot {
    Body,
    Hair,
    Top,
    Bottom,
    Outfit,
    Shoes,
    Accessory,
    Other,
}

impl PartSlot {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Hair => "hair",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Outfit => "outfit",
            Self::Shoes => "shoes",
            Self::Accessory => "accessory",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PmxPartCandidate {
    pub id_hint: String,
    pub name: String,
    pub slot_guess: PartSlot,
    pub confidence: f64,
    pub material_indices: Vec<usize>,
    pub material_names: Vec<String>,
    pub vertex_count: usize,
    pub face_count: usize,
    pub referenced_textures: Vec<String>,
    pub bound_bones: Vec<String>,
    pub fingerprint: String,
    pub needs_review: bool,
    pub auto_extractable: bool,
    pub warnings: Vec<String>,
}

/// Convenience helper: parses a PMX file read-only and extracts L1 part candidates.
pub fn analyze_pmx_parts_file(path: &Path) -> Result<Vec<PmxPartCandidate>> {
    let doc = parse_full_pmx_file(path)?;
    Ok(analyze_pmx_parts(&doc))
}

/// Convenience helper: parses PMX bytes and extracts L1 part candidates.
pub fn analyze_pmx_parts_bytes(data: &[u8]) -> Result<Vec<PmxPartCandidate>> {
    let doc = parse_full_pmx_bytes(data)?;
    Ok(analyze_pmx_parts(&doc))
}

/// M4 L1 PMX Part Candidate Analyzer.
/// Inspects material face ranges, exact vertex sharing across materials, dominant bone bindings,
/// shared texture atlases, and JP/CN/EN names. Excludes helper/collider proxies and flags
/// merged multi-material meshes or shared-vertex boundaries as `needsReview = true`.
pub fn analyze_pmx_parts(doc: &FullPmxDocument) -> Vec<PmxPartCandidate> {
    if doc.materials.is_empty() {
        return Vec::new();
    }

    let mat_ranges = doc.material_index_ranges();
    let v_len = doc.vertices.len();

    // Map each vertex -> list of material indices that use it (detects shared-vertex seams accurately!)
    let mut vert_mats: Vec<Vec<usize>> = vec![Vec::new(); v_len];
    struct MatMeta {
        index: usize,
        name: String,
        slot: PartSlot,
        slot_confidence: f64,
        verts: HashSet<u32>,
        face_count: usize,
        textures: Vec<String>,
        top_bones: Vec<String>,
    }

    let mut valid_mats: Vec<MatMeta> = Vec::new();
    // Track which materials use each normalized texture path (to detect shared texture atlases!)
    let mut tex_to_mats: HashMap<String, Vec<usize>> = HashMap::new();

    for (mi, mat) in doc.materials.iter().enumerate() {
        let name = display_name(&mat.name_jp, &mat.name_en);
        let (s, e) = mat_ranges[mi];
        let face_count = e.saturating_sub(s) / 3;
        if face_count == 0 || is_proxy_or_helper_material(&name) {
            continue;
        }

        let mut verts = HashSet::new();
        let mut bone_counts: HashMap<i32, usize> = HashMap::new();
        for &vi in &doc.indices[s..e] {
            if (vi as usize) >= v_len {
                continue;
            }
            if verts.insert(vi) {
                vert_mats[vi as usize].push(mi);
                let v = &doc.vertices[vi as usize];
                let slots = match v.weight.weight_type {
                    PmxWeightType::Bdef1 => 1,
                    PmxWeightType::Bdef2 | PmxWeightType::Sdef => 2,
                    PmxWeightType::Bdef4 | PmxWeightType::Qdef => 4,
                };
                for k in 0..slots {
                    let bi = v.weight.bones[k];
                    if bi >= 0 && v.weight.weights[k] > 0.05 {
                        *bone_counts.entry(bi).or_insert(0) += 1;
                    }
                }
            }
        }
        if verts.is_empty() {
            continue;
        }

        let mut bone_ranked: Vec<(usize, String)> = bone_counts
            .into_iter()
            .filter_map(|(bi, cnt)| {
                doc.bones
                    .get(bi as usize)
                    .map(|b| (cnt, display_name(&b.name_jp, &b.name_en)))
            })
            .filter(|(_, n)| !n.is_empty())
            .collect();
        bone_ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let top_bones: Vec<String> = bone_ranked
            .into_iter()
            .take(12)
            .map(|(_, n)| n)
            .collect();

        let mut textures = Vec::new();
        let mut tex_seen = HashSet::new();
        for ti in [
            mat.texture_index,
            if mat.sphere_mode != 0 {
                mat.sphere_texture_index
            } else {
                -1
            },
            if !mat.toon_is_internal {
                mat.toon_index
            } else {
                -1
            },
        ] {
            if ti >= 0 {
                if let Some(raw) = doc.textures.get(ti as usize) {
                    let norm = normalize_pmx_rel_path(raw);
                    if !norm.is_empty() && tex_seen.insert(norm.to_lowercase()) {
                        tex_to_mats
                            .entry(norm.to_lowercase())
                            .or_default()
                            .push(mi);
                        textures.push(norm);
                    }
                }
            }
        }

        let (slot, slot_confidence) = classify_material_slot(&name, &textures, &top_bones);
        valid_mats.push(MatMeta {
            index: mi,
            name: if name.is_empty() {
                format!("Material_{mi}")
            } else {
                name
            },
            slot,
            slot_confidence,
            verts,
            face_count,
            textures,
            top_bones,
        });
    }

    if valid_mats.is_empty() {
        return Vec::new();
    }

    // Build material-to-material vertex sharing map
    let mut mat_shared_neighbors: HashMap<usize, HashMap<usize, usize>> = HashMap::new();
    for mats_at_v in &vert_mats {
        if mats_at_v.len() < 2 {
            continue;
        }
        for i in 0..mats_at_v.len() {
            for j in (i + 1)..mats_at_v.len() {
                let a = mats_at_v[i];
                let b = mats_at_v[j];
                *mat_shared_neighbors.entry(a).or_default().entry(b).or_insert(0) += 1;
                *mat_shared_neighbors.entry(b).or_default().entry(a).or_insert(0) += 1;
            }
        }
    }

    // Detect if the entire PMX is a heavy merged multi-material mesh (e.g. Anchorage_Full_v1.pmx: 25 mats)
    let is_merged_multi_material_model = valid_mats.len() >= 15;

    // Group materials cleanly by `(slot, group_stem)` so sub-materials of the same part
    // (e.g. 旗袍_主体 + 旗袍_镶边, or 素体_颜 + 素体_体) form intuitive wardrobe candidates,
    // while keeping distinct outfits/accessories/hair separate.
    let mut groups: BTreeMap<(PartSlot, String), Vec<usize>> = BTreeMap::new();
    for (idx_in_valid, m) in valid_mats.iter().enumerate() {
        let group_key = derive_part_group_name(m.slot, &m.name);
        groups
            .entry((m.slot, group_key))
            .or_default()
            .push(idx_in_valid);
    }

    let mut candidates = Vec::with_capacity(groups.len());

    for ((slot, group_name), member_indices) in groups {
        let mut mat_indices: Vec<usize> = Vec::with_capacity(member_indices.len());
        let mut mat_names: Vec<String> = Vec::with_capacity(member_indices.len());
        let mut mat_set: HashSet<usize> = HashSet::new();
        let mut union_verts: HashSet<u32> = HashSet::new();
        let mut total_faces = 0usize;
        let mut tex_set: BTreeSet<String> = BTreeSet::new();
        let mut bone_freq: HashMap<String, usize> = HashMap::new();
        let mut conf_sum = 0.0f64;

        for &vi in &member_indices {
            let m = &valid_mats[vi];
            mat_indices.push(m.index);
            mat_set.insert(m.index);
            mat_names.push(m.name.clone());
            union_verts.extend(m.verts.iter().copied());
            total_faces += m.face_count;
            for t in &m.textures {
                tex_set.insert(t.clone());
            }
            for b in &m.top_bones {
                *bone_freq.entry(b.clone()).or_insert(0) += 1;
            }
            conf_sum += m.slot_confidence;
        }

        let mut warnings = Vec::new();
        let mut needs_review = false;

        // Check shared vertices with materials OUTSIDE this candidate
        let mut external_shared_verts = 0usize;
        for &mi in &mat_indices {
            if let Some(neighbors) = mat_shared_neighbors.get(&mi) {
                for (&other_mi, &cnt) in neighbors {
                    if !mat_set.contains(&other_mi) {
                        external_shared_verts += cnt;
                    }
                }
            }
        }
        if external_shared_verts > 0 {
            needs_review = true;
            warnings.push(format!(
                "shared_vertices: shares {external_shared_verts} boundary vertex reference(s) with other material groups"
            ));
        }

        // Check shared texture atlases across different candidate parts
        let mut shared_atlas_textures = Vec::new();
        for t in &tex_set {
            if let Some(users) = tex_to_mats.get(&t.to_lowercase()) {
                if users.iter().any(|u| !mat_set.contains(u)) {
                    shared_atlas_textures.push(t.clone());
                }
            }
        }
        if !shared_atlas_textures.is_empty() {
            needs_review = true;
            warnings.push(format!(
                "shared_texture_atlas: shares {} texture(s) with other parts (e.g. {})",
                shared_atlas_textures.len(),
                shared_atlas_textures[0]
            ));
        }

        if is_merged_multi_material_model {
            needs_review = true;
            warnings.push(format!(
                "merged_multi_material_mesh: source PMX has {} active materials; manual review required before extraction",
                valid_mats.len()
            ));
        }
        if mat_indices.len() > 1 {
            warnings.push(format!(
                "multi_material_candidate: groups {} materials",
                mat_indices.len()
            ));
        }
        if slot == PartSlot::Other {
            needs_review = true;
            warnings.push("ambiguous_slot: could not infer wardrobe slot with high confidence".to_string());
        }

        let mut bones_sorted: Vec<(usize, String)> = bone_freq
            .into_iter()
            .map(|(b, c)| (c, b))
            .collect();
        bones_sorted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let bound_bones: Vec<String> = bones_sorted.into_iter().take(16).map(|(_, b)| b).collect();
        let referenced_textures: Vec<String> = tex_set.into_iter().collect();

        let avg_conf = (conf_sum / member_indices.len() as f64).clamp(0.1, 0.99);
        let confidence = if needs_review {
            (avg_conf * 0.85 * 100.0).round() / 100.0
        } else {
            (avg_conf * 100.0).round() / 100.0
        };

        let fingerprint = compute_part_fingerprint(
            slot,
            &mat_names,
            union_verts.len(),
            total_faces,
            &referenced_textures,
            &bound_bones,
        );
        let id_hint = format!("{}_{}", slot.as_str(), &fingerprint[..12]);

        candidates.push(PmxPartCandidate {
            id_hint,
            name: group_name,
            slot_guess: slot,
            confidence,
            material_indices: mat_indices,
            material_names: mat_names,
            vertex_count: union_verts.len(),
            face_count: total_faces,
            referenced_textures,
            bound_bones,
            fingerprint,
            needs_review,
            auto_extractable: !needs_review,
            warnings,
        });
    }

    candidates
}

fn is_proxy_or_helper_material(name: &str) -> bool {
    let lower = name.to_lowercase();
    let skip_tokens = [
        "collider",
        "rigidbody",
        "rigid_body",
        "rb_proxy",
        "joint_proxy",
        "widget",
        "helper",
        "dummy",
        "collision_box",
        "刚体代理",
        "碰撞代理",
        "辅助控制器",
        "碰撞体",
    ];
    skip_tokens.iter().any(|t| lower.contains(t))
}

fn classify_material_slot(
    name: &str,
    textures: &[String],
    top_bones: &[String],
) -> (PartSlot, f64) {
    let lower = name.to_lowercase();
    let tex_joined = textures.join(" ").to_lowercase();

    // Check explicit hair keywords first
    if contains_any(
        &lower,
        &[
            "hair", "髪", "发", "辮", "辫", "刘海", "前髪", "後髪", "后发", "鬓", "ツイン",
            "ポニテ", "bangs", "ahoge", "braid",
        ],
    ) {
        return (PartSlot::Hair, 0.92);
    }

    // Check shoes/footwear before body (so "足" in shoes doesn't trigger body)
    if contains_any(
        &lower,
        &[
            "shoe", "boot", "heel", "sandal", "slipper", "footwear", "鞋", "靴", "履", "高跟",
        ],
    ) {
        return (PartSlot::Shoes, 0.92);
    }

    // Accessories / trims / lace / headwear / eyepatch
    if contains_any(
        &lower,
        &[
            "lace", "ribbon", "bow", "hat", "cap", "crown", "tiara", "glasses", "eyepatch",
            "mask", "ring", "earring", "necklace", "choker", "bracelet", "badge", "buckle",
            "pin", "clip", "flower", "petal", "bell", "chain", "acc", "饰", "蕾丝", "花边",
            "眼罩", "头饰", "发饰", "蝴蝶结", "丝带", "项链", "耳环", "挂件", "吊坠",
            "配饰", "腰带", "belt", "collar", "cuff", "扣", "镶边",
        ],
    ) {
        return (PartSlot::Accessory, 0.88);
    }

    // Full outfit / dress / qipao / sleepwear / racing suit
    if contains_any(
        &lower,
        &[
            "dress", "qipao", "cheongsam", "outfit", "suit", "uniform", "swimsuit", "bodysuit",
            "pajama", "sleepwear", "racing", "旗袍", "连衣裙", "套装", "赛车服", "睡衣",
            "制服", "礼服", "衣裙", "衣装", "服",
        ],
    ) {
        return (PartSlot::Outfit, 0.88);
    }

    // Top / shirt / jacket / coat / bra / innerwear
    if contains_any(
        &lower,
        &[
            "shirt", "top", "blouse", "jacket", "coat", "sweater", "hoodie", "cardigan", "vest",
            "sleeve", "bra", "camisole", "shawl", "cape", "cloak", "上衣", "外衫", "外套",
            "衬衫", "内搭", "吊带", "披肩", "斗篷", "袖", "胸衣",
        ],
    ) {
        return (PartSlot::Top, 0.88);
    }

    // Bottom / skirt / pants / socks / stockings / legwear
    if contains_any(
        &lower,
        &[
            "skirt", "pants", "shorts", "trousers", "jeans", "sock", "stocking", "tight",
            "legging", "panty", "underwear", "garter", "裙", "裤", "下装", "袜", "丝袜",
            "腿环", "内裤", "短裤",
        ],
    ) {
        return (PartSlot::Bottom, 0.88);
    }

    // Body / face / skin / eyes / mouth / nails
    if contains_any(
        &lower,
        &[
            "body", "skin", "face", "head", "eye", "iris", "pupil", "lash", "brow", "mouth",
            "tooth", "teeth", "tongue", "nail", "hand", "arm", "leg", "foot", "blush", "cheek",
            "体", "素体", "肌", "顔", "脸", "目", "眼", "瞳", "睫", "眉", "口", "齿", "歯",
            "舌", "爪", "指甲", "白目", "ハイライト",
        ],
    ) {
        return (PartSlot::Body, 0.90);
    }

    // Fallback: inspect texture names and dominant bones
    if contains_any(&tex_joined, &["hair", "髪", "发"]) {
        return (PartSlot::Hair, 0.72);
    }
    if contains_any(&tex_joined, &["body", "face", "skin", "eye", "肌", "顔"]) {
        return (PartSlot::Body, 0.72);
    }
    if contains_any(&tex_joined, &["cloth", "dress", "shirt", "outfit", "服", "裙"]) {
        return (PartSlot::Outfit, 0.70);
    }
    if top_bones
        .iter()
        .any(|b| b.contains("髪") || b.contains("发") || b.to_lowercase().contains("hair"))
    {
        return (PartSlot::Hair, 0.65);
    }
    if top_bones
        .iter()
        .any(|b| b.contains("スカート") || b.contains("裙") || b.to_lowercase().contains("skirt"))
    {
        return (PartSlot::Bottom, 0.65);
    }

    (PartSlot::Other, 0.45)
}

fn derive_part_group_name(slot: PartSlot, mat_name: &str) -> String {
    match slot {
        PartSlot::Body => "素体与面部 (Body)".to_string(),
        PartSlot::Hair => "发型 (Hair)".to_string(),
        PartSlot::Shoes => "鞋履 (Shoes)".to_string(),
        _ => {
            // Preserve clean prefix before trailing numeric/subpart suffix if recognizable, else keep material name
            let cleaned = mat_name.trim();
            if cleaned.is_empty() {
                slot.as_str().to_string()
            } else {
                cleaned.to_string()
            }
        }
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn display_name(jp: &str, en: &str) -> String {
    let j = jp.trim();
    if !j.is_empty() {
        j.to_string()
    } else {
        en.trim().to_string()
    }
}

fn compute_part_fingerprint(
    slot: PartSlot,
    mat_names: &[String],
    verts: usize,
    faces: usize,
    textures: &[String],
    bones: &[String],
) -> String {
    let mut h = blake3::Hasher::new();
    h.update(slot.as_str().as_bytes());
    h.update(&[0]);
    for m in mat_names {
        h.update(m.as_bytes());
        h.update(&[1]);
    }
    h.update(&(verts as u64).to_le_bytes());
    h.update(&(faces as u64).to_le_bytes());
    for t in textures {
        h.update(t.to_lowercase().as_bytes());
        h.update(&[2]);
    }
    for b in bones.iter().take(6) {
        h.update(b.as_bytes());
        h.update(&[3]);
    }
    h.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_workspace_part_analysis_on_sleep_and_merged_full_models() {
        let full_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\02_Full\Anchorage_Full_v1.pmx");
        let sleep_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\04_Sleep\AC_Sleep_v1.pmx");
        if !full_path.is_file() || !sleep_path.is_file() {
            return;
        }

        // Merged 25-material Anchorage_Full_v1.pmx must emit review-required candidates and never falsely claim auto-extractable!
        let full_parts = analyze_pmx_parts_file(full_path).unwrap();
        assert!(!full_parts.is_empty());
        assert!(
            full_parts.iter().all(|p| p.needs_review && !p.auto_extractable),
            "Merged 25-material Anchorage_Full_v1.pmx candidates must require manual review"
        );
        assert!(full_parts.iter().any(|p| p.slot_guess == PartSlot::Body));

        // AC_Sleep_v1.pmx should find body, hair, and clothing/accessory candidates
        let sleep_parts = analyze_pmx_parts_file(sleep_path).unwrap();
        assert!(sleep_parts.len() >= 3);
        assert!(sleep_parts.iter().any(|p| p.slot_guess == PartSlot::Body));
        assert!(sleep_parts.iter().any(|p| p.slot_guess == PartSlot::Hair));
        assert!(sleep_parts.iter().all(|p| p.vertex_count > 0 && p.face_count > 0));
    }
}
