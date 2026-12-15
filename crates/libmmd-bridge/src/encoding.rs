use encoding_rs::SHIFT_JIS;

/// Decode a lowercase/uppercase hex string into raw bytes.
pub fn decode_hex(hex: &str) -> Vec<u8> {
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        let hi = hex_nibble(bytes[i]);
        let lo = hex_nibble(bytes[i + 1]);
        if let (Some(h), Some(l)) = (hi, lo) {
            out.push((h << 4) | l);
        }
        i += 2;
    }
    out
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Inspect raw Shift-JIS bytes decoded by libMMD, verifying against `encoding_rs::SHIFT_JIS`
/// and flagging invalid byte sequences, trailing lead-byte truncation, or 15-byte VMD slot saturation.
pub fn inspect_sjis_field(
    field_label: &str,
    libmmd_utf8: &str,
    raw_bytes: &[u8],
    max_slot_len: Option<usize>,
) -> (String, Vec<String>) {
    let mut warnings = Vec::new();
    let (decoded_rs, had_errors) = SHIFT_JIS.decode_without_bom_handling(raw_bytes);

    if had_errors {
        warnings.push(format!(
            "{field_label}: Shift-JIS raw bytes ({}) contain invalid/unmapped or split multi-byte sequence",
            encode_hex(raw_bytes)
        ));
    }

    if let Some(limit) = max_slot_len {
        if raw_bytes.len() >= limit {
            warnings.push(format!(
                "{field_label}: raw Shift-JIS bytes reached fixed {limit}-byte VMD slot limit (possible truncation)"
            ));
        }
    }

    // Prefer libMMD UTF-8 string when valid & non-empty; fall back to encoding_rs decode if needed
    let chosen = if !libmmd_utf8.is_empty() && !libmmd_utf8.contains('\u{FFFD}') {
        if !had_errors && decoded_rs.as_ref() != libmmd_utf8 {
            warnings.push(format!(
                "{field_label}: libMMD Shift-JIS decode ('{libmmd_utf8}') differs from encoding_rs ('{decoded_rs}')"
            ));
        }
        libmmd_utf8.to_string()
    } else if !raw_bytes.is_empty() {
        decoded_rs.into_owned()
    } else {
        String::new()
    };

    (chosen, warnings)
}

/// Encode a UTF-8 string into Shift-JIS bytes (lossy for unmappable chars).
/// Returns `(bytes, had_unmappable)`.
pub fn encode_sjis(s: &str) -> (Vec<u8>, bool) {
    let (cow, _, had_unmappable) = SHIFT_JIS.encode(s);
    (cow.into_owned(), had_unmappable)
}

/// Check if `pmx_name` encoded as Shift-JIS exceeds `slot_limit` (15 bytes for VMD bone/morph)
/// and its truncated prefix matches `vmd_raw_bytes`.
pub fn matches_sjis_truncation(pmx_name: &str, vmd_raw_bytes: &[u8], slot_limit: usize) -> bool {
    if vmd_raw_bytes.is_empty() || vmd_raw_bytes.len() > slot_limit {
        return false;
    }
    let (pmx_sjis, _) = encode_sjis(pmx_name);
    if pmx_sjis.len() <= slot_limit {
        return false;
    }
    // Case 1: exact raw 15-byte cut (even mid-character)
    if vmd_raw_bytes.len() == slot_limit && pmx_sjis[..slot_limit] == *vmd_raw_bytes {
        return true;
    }
    // Case 2: clean Shift-JIS character boundary cut <= 15 bytes (e.g. 14 bytes when 15th byte would split a 2-byte char)
    if vmd_raw_bytes.len() == slot_limit - 1 && pmx_sjis.starts_with(vmd_raw_bytes) {
        let next_byte = pmx_sjis[slot_limit - 1];
        if is_sjis_lead_byte(next_byte) {
            return true;
        }
    }
    false
}

fn is_sjis_lead_byte(b: u8) -> bool {
    (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b)
}

/// Normalize bone/morph name for fuzzy alias comparison:
/// - trims ASCII and fullwidth whitespace
/// - collapses fullwidth ASCII (`！`..`～`) to halfwidth ASCII
/// - normalizes separators (`_`, `-`, `.`, spaces)
/// - lowercases ASCII
pub fn normalize_mmd_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.trim().chars() {
        let mapped = match ch {
            '\u{3000}' => ' ', // fullwidth space
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32((ch as u32) - 0xFEE0).unwrap_or(ch)
            }
            _ => ch,
        };
        let lower = mapped.to_ascii_lowercase();
        if lower == ' ' || lower == '_' || lower == '-' || lower == '\t' {
            continue;
        }
        out.push(lower);
    }
    out
}

/// Curated standard MMD JP <-> EN bone/morph alias table (normalized keys).
/// Used ONLY to surface alias *candidates* — never counted as exact matches!
pub fn standard_mmd_aliases(name: &str) -> &'static [&'static str] {
    let norm = normalize_mmd_name(name);
    for group in STANDARD_ALIAS_GROUPS {
        for &entry in *group {
            if entry == norm {
                return group;
            }
        }
    }
    &[]
}

const STANDARD_ALIAS_GROUPS: &[&[&str]] = &[
    &["全ての親", "motherbone", "root", "allparent"],
    &["センター", "center"],
    &["グルーブ", "groove"],
    &["腰", "waist", "hips"],
    &["下半身", "lowerbody"],
    &["上半身", "upperbody"],
    &["上半身2", "upperbody2"],
    &["首", "neck"],
    &["頭", "head"],
    &["左目", "lefteye", "eyel"],
    &["右目", "righteye", "eyer"],
    &["両目", "botheyes", "eyes"],
    &["左肩", "leftshoulder", "shoulderl"],
    &["右肩", "rightshoulder", "shoulderr"],
    &["左腕", "leftarm", "arml"],
    &["右腕", "rightarm", "armr"],
    &["左ひじ", "leftelbow", "elbowl"],
    &["右ひじ", "rightelbow", "elbowr"],
    &["左手首", "leftwrist", "wristl"],
    &["右手首", "rightwrist", "wristr"],
    &["左足", "leftleg", "legl"],
    &["右足", "rightleg", "legr"],
    &["左ひざ", "leftknee", "kneel"],
    &["右ひざ", "rightknee", "kneer"],
    &["左足首", "leftankle", "anklel"],
    &["右足首", "rightankle", "ankler"],
    &["左足ik", "leftlegik", "legikl", "iklegl"],
    &["右足ik", "rightlegik", "legikr", "iklegr"],
    &["左つま先ik", "lefttoeik", "toeikl"],
    &["右つま先ik", "righttoeik", "toeikr"],
    // Common facial morphs
    &["まばたき", "blink"],
    &["笑い", "smile", "blinkhappy"],
    &["ウィンク", "wink"],
    &["ウィンク右", "winkright", "winkr"],
    &["あ", "a", "aa"],
    &["い", "i", "ii"],
    &["う", "u", "uu"],
    &["え", "e", "ee"],
    &["お", "o", "oo"],
];
