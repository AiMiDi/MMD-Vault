use crate::service::ApiError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use vault_core::VaultEngine;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAiRefRequest {
    #[serde(rename = "ref")]
    pub raw_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedAiRefResponse {
    pub raw_ref: String,
    pub canonical_short_ref: String,
    pub legacy_uri: String,
    pub kind: String, // "reference" | "asset" | "version" | "media" | "part"
    pub is_legacy_format: bool,
    pub asset_id: String,
    pub variant_id: Option<String>,
    pub version_id: Option<String>,
    pub version_label: Option<String>,
    pub file_id: Option<String>,
    pub part_id: Option<String>,
    pub blake3_hash: Option<String>,
    pub rel_path: Option<String>,
    pub file_name: Option<String>,
    pub url: Option<String>,
    pub title: String,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub work_dir: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedAiRef {
    canonical_kind: &'static str,
    is_legacy_format: bool,
    primary_id: String,
    version_token: Option<String>,
    file_token: Option<String>,
    bracket_version_id: Option<String>,
    bracket_file_id: Option<String>,
}

fn is_uuid_like(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

pub fn shorten_id(id: &str) -> String {
    let trimmed = id.trim();
    if is_uuid_like(trimmed) {
        trimmed[..8].to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn parse_bracket_kv(raw_tail: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(open_idx) = raw_tail.rfind('[') else {
        return map;
    };
    let rest = &raw_tail[open_idx + 1..];
    let Some(close_idx) = rest.rfind(']') else {
        return map;
    };
    let inner = &rest[..close_idx];
    for part in inner.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() && val != "none" {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

fn parse_ai_ref(raw: &str) -> Result<ParsedAiRef, ApiError> {
    let trimmed = raw.trim();
    let Some(uri_start) = trimmed.find("mmd-vault://") else {
        return Err(ApiError::bad_request(
            "Invalid AI reference: expected URI starting with 'mmd-vault://'",
        ));
    };
    let after_scheme = &trimmed[uri_start + "mmd-vault://".len()..];
    let (uri_body, tail) = match after_scheme.split_once('|') {
        Some((left, right)) => (left.trim(), right),
        None => {
            let end = after_scheme
                .find(|c: char| c.is_whitespace())
                .unwrap_or(after_scheme.len());
            (&after_scheme[..end], &after_scheme[end..])
        }
    };

    let mut segments = uri_body.splitn(3, '/');
    let raw_kind = segments
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing resource kind in mmd-vault:// URI"))?;
    let second = segments
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing resource ID in mmd-vault:// URI"))?;
    let third = segments
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let (canonical_kind, is_legacy_format) = match raw_kind.to_ascii_lowercase().as_str() {
        "r" => ("reference", false),
        "reference" => ("reference", true),
        "a" => ("asset", false),
        "asset" => ("asset", true),
        "v" => ("version", false),
        "version" => ("version", true),
        "m" => ("media", false),
        "media" => ("media", true),
        "p" => ("part", false),
        "part" => ("part", true),
        other => {
            return Err(ApiError::bad_request(format!(
                "Unsupported mmd-vault:// resource kind '{other}'"
            )));
        }
    };

    let (primary_id, version_token) = match second.split_once('@') {
        Some((id_part, ver_part)) => (
            id_part.trim().to_string(),
            Some(ver_part.trim().to_string()).filter(|s| !s.is_empty()),
        ),
        None => (second.to_string(), None),
    };
    if primary_id.is_empty() {
        return Err(ApiError::bad_request("Empty resource ID in mmd-vault:// URI"));
    }

    let kv = parse_bracket_kv(tail);
    let bracket_version_id = kv
        .get("versionId")
        .or_else(|| kv.get("commitId"))
        .cloned();
    let bracket_file_id = kv.get("fileId").cloned();

    Ok(ParsedAiRef {
        canonical_kind,
        is_legacy_format,
        primary_id,
        version_token,
        file_token: third,
        bracket_version_id,
        bracket_file_id,
    })
}

pub fn resolve_ai_ref_v2(
    engine: &VaultEngine,
    raw_ref: &str,
) -> Result<ResolvedAiRefResponse, ApiError> {
    let parsed = parse_ai_ref(raw_ref)?;
    let db = engine.db();

    if parsed.canonical_kind == "part" {
        let (part_id, asset_id, commit_id, part_name, _slot) =
            db.resolve_part_by_id_or_prefix(&parsed.primary_id)?;
        let asset = db.get_asset_record(&asset_id)?;
        let ver = db.get_version(&commit_id).ok();
        let short_part = shorten_id(&part_id);
        return Ok(ResolvedAiRefResponse {
            raw_ref: raw_ref.trim().to_string(),
            canonical_short_ref: format!("mmd-vault://p/{short_part}"),
            legacy_uri: format!("mmd-vault://part/{part_id}"),
            kind: "part".to_string(),
            is_legacy_format: parsed.is_legacy_format,
            asset_id,
            variant_id: asset.legacy_variant_id,
            version_id: Some(commit_id),
            version_label: ver.map(|v| v.version_label),
            file_id: None,
            part_id: Some(part_id),
            blake3_hash: None,
            rel_path: None,
            file_name: None,
            url: None,
            title: part_name,
            character_name: asset.character_name,
            skin_name: asset.skin_name,
            work_dir: asset.work_dir,
        });
    }

    let (asset_id, opt_variant_id) = db.resolve_asset_by_id_or_prefix(&parsed.primary_id)?;
    let asset = db.get_asset_record(&asset_id)?;
    let variant_id = opt_variant_id.or(asset.legacy_variant_id.clone());

    let resolve_active_or_latest = |vid_str: &str| -> Result<Option<vault_core::Version>, ApiError> {
        let summary = db.get_variant_summary(vid_str).ok();
        let active_id = summary.and_then(|s| s.active_version_id);
        if let Some(aid) = active_id {
            if let Ok(v) = db.get_version(&aid) {
                return Ok(Some(v));
            }
        }
        Ok(db.list_versions(vid_str)?.into_iter().next())
    };

    let resolved_version = if let Some(ref vid_str) = variant_id {
        // Prefer exact bracket `versionId` from legacy strings when present, else URI `@token`, else active/latest.
        // For legacy `mmd-vault://asset/<id> | ... [versionId=<old>]` refs, if that old informational version was
        // later pruned, gracefully fall back to the asset's current active/latest version.
        if let Some(ref bv) = parsed.bracket_version_id {
            match db.resolve_version_by_token(vid_str, bv) {
                Ok(v) => Some(v),
                Err(vault_core::VaultError::NotFound(_))
                    if parsed.canonical_kind == "asset" && parsed.version_token.is_none() =>
                {
                    resolve_active_or_latest(vid_str)?
                }
                Err(err) => return Err(err.into()),
            }
        } else if let Some(ref vt) = parsed.version_token {
            Some(db.resolve_version_by_token(vid_str, vt)?)
        } else {
            resolve_active_or_latest(vid_str)?
        }
    } else {
        None
    };

    let requested_file_token = parsed
        .file_token
        .as_deref()
        .or(parsed.bracket_file_id.as_deref());

    let has_explicit_version =
        parsed.version_token.is_some() || parsed.bracket_version_id.is_some();

    let mut resolved_version = resolved_version;
    let resolved_file = match (resolved_version.as_ref(), requested_file_token) {
        (Some(ver), Some(ftok)) => match db.resolve_version_file_by_token(&ver.id, ftok) {
            Ok(f) => Some(f),
            Err(vault_core::VaultError::NotFound(_)) if !has_explicit_version => {
                if let Some(ref vid_str) = variant_id {
                    let (hist_ver, hist_file) =
                        db.resolve_version_file_across_variant_by_token(vid_str, ftok)?;
                    resolved_version = Some(hist_ver);
                    Some(hist_file)
                } else {
                    return Err(ApiError::not_found(format!(
                        "File '{ftok}' not found in asset {asset_id}"
                    )));
                }
            }
            Err(err) => return Err(err.into()),
        },
        (None, Some(ftok)) => {
            return Err(ApiError::not_found(format!(
                "Cannot resolve file '{ftok}': asset {asset_id} has no versions"
            )));
        }
        _ => None,
    };

    let short_asset = shorten_id(&asset_id);

    let (canonical_short_ref, legacy_uri) = match parsed.canonical_kind {
        "reference" => {
            let ver_short = if has_explicit_version {
                resolved_version
                    .as_ref()
                    .map(|v| format!("@{}", shorten_id(&v.id)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let ver_legacy = if has_explicit_version {
                resolved_version
                    .as_ref()
                    .map(|v| format!("@{}", v.version_label))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            if let Some(ref f) = resolved_file {
                (
                    format!("mmd-vault://r/{short_asset}{ver_short}/{}", shorten_id(&f.id)),
                    format!("mmd-vault://reference/{asset_id}{ver_legacy}/{}", f.id),
                )
            } else {
                (
                    format!("mmd-vault://r/{short_asset}{ver_short}"),
                    format!("mmd-vault://reference/{asset_id}{ver_legacy}"),
                )
            }
        }
        "version" => {
            let ver_short = resolved_version
                .as_ref()
                .map(|v| format!("@{}", shorten_id(&v.id)))
                .unwrap_or_default();
            let ver_legacy = resolved_version
                .as_ref()
                .map(|v| format!("@{}", v.version_label))
                .unwrap_or_default();
            (
                format!("mmd-vault://v/{short_asset}{ver_short}"),
                format!("mmd-vault://version/{asset_id}{ver_legacy}"),
            )
        }
        "media" => {
            let ver_short = if has_explicit_version {
                resolved_version
                    .as_ref()
                    .map(|v| format!("@{}", shorten_id(&v.id)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let ver_legacy = if has_explicit_version {
                resolved_version
                    .as_ref()
                    .map(|v| format!("@{}", v.version_label))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            (
                format!("mmd-vault://m/{short_asset}{ver_short}"),
                format!("mmd-vault://media/{asset_id}{ver_legacy}"),
            )
        }
        _ => (
            format!("mmd-vault://a/{short_asset}"),
            format!("mmd-vault://asset/{asset_id}"),
        ),
    };

    let (file_id, blake3_hash, rel_path, file_name, url) = if let Some(ref f) = resolved_file {
        let fname = Path::new(&f.rel_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&f.rel_path)
            .to_string();
        let u = if parsed.canonical_kind == "reference" {
            format!("/api/blobs/{}", f.blake3_hash)
        } else if let Some(ref ver) = resolved_version {
            format!("/api/v2/commits/{}/files/{}/content", ver.id, f.id)
        } else {
            format!("/api/blobs/{}", f.blake3_hash)
        };
        (
            Some(f.id.clone()),
            Some(f.blake3_hash.clone()),
            Some(f.rel_path.clone()),
            Some(fname),
            Some(u),
        )
    } else {
        (None, None, None, None, None)
    };

    Ok(ResolvedAiRefResponse {
        raw_ref: raw_ref.trim().to_string(),
        canonical_short_ref,
        legacy_uri,
        kind: parsed.canonical_kind.to_string(),
        is_legacy_format: parsed.is_legacy_format,
        asset_id,
        variant_id,
        version_id: resolved_version.as_ref().map(|v| v.id.clone()),
        version_label: resolved_version.as_ref().map(|v| v.version_label.clone()),
        file_id,
        part_id: None,
        blake3_hash,
        rel_path,
        file_name,
        url,
        title: asset.name,
        character_name: asset.character_name,
        skin_name: asset.skin_name,
        work_dir: asset.work_dir,
    })
}
