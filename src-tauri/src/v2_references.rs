use crate::image_meta::{content_type_for_path, probe_image_bytes};
use crate::service::ApiError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use vault_core::{
    normalize_rel_path, stage_version_files, ArchivedFileHandle, AssetRecord, BlobImageMetaRecord,
    CasStore, CommitEntrySource, CreateVersionInput, FileRole, SnapshotFileInput, SourceType,
    StagedVersionFile, SynthesizedCommitEntry, VaultDb, VaultEngine, Version, VersionFile,
    DEFAULT_BRANCH,
};
use walkdir::WalkDir;

const ALLOWED_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListReferencesQuery {
    pub q: Option<String>,
    pub character: Option<String>,
    pub skin: Option<String>,
    pub ref_type: Option<String>,
    pub tag: Option<String>,
    pub category_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadReferenceImageQuery {
    pub file_name: Option<String>,
    pub message: Option<String>,
    pub version_label: Option<String>,
    pub replace_existing: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateReferenceRequest {
    pub title: String,
    #[serde(default)]
    pub character_name: Option<String>,
    #[serde(default)]
    pub skin_name: Option<String>,
    #[serde(default)]
    pub ref_type: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub category_ids: Vec<String>,
    #[serde(default)]
    pub source_dir: Option<String>,
    #[serde(default)]
    pub source_files: Vec<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReferenceRequest {
    pub title: Option<String>,
    pub character_name: Option<String>,
    pub skin_name: Option<String>,
    pub ref_type: Option<String>,
    pub tags: Option<Vec<String>>,
    pub notes: Option<String>,
    pub category_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateReferenceVersionRequest {
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub is_release: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReferenceVersionRequest {
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub is_release: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReferenceVersionRequest {
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceImageDto {
    pub file_id: String,
    pub rel_path: String,
    pub file_name: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceSetDto {
    pub asset_id: String,
    pub variant_id: String,
    pub title: String,
    pub character_name: String,
    pub skin_name: String,
    pub ref_type: String,
    pub tags: Vec<String>,
    pub notes: String,
    pub category_ids: Vec<String>,
    pub active_version_id: Option<String>,
    pub active_version_label: Option<String>,
    pub version_count: u64,
    pub image_count: u64,
    pub total_bytes: u64,
    pub cover_url: Option<String>,
    pub preview_images: Vec<String>,
    pub images: Vec<ReferenceImageDto>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceListResponse {
    pub references: Vec<ReferenceSetDto>,
    pub total: usize,
    pub characters: Vec<String>,
    pub skins: Vec<String>,
    pub skins_by_character: BTreeMap<String, Vec<String>>,
    pub ref_types: Vec<String>,
    #[serde(default)]
    pub ref_type_labels: BTreeMap<String, String>,
    pub all_tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReferenceTypeLabelsRequest {
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceTypeLabelsResponse {
    pub labels: BTreeMap<String, String>,
    pub defaults: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceVersionSummaryDto {
    pub version_id: String,
    pub version_label: String,
    pub message: String,
    pub is_current: bool,
    pub is_release: bool,
    pub image_count: u64,
    pub total_bytes: u64,
    pub created_at: String,
    pub cover_url: Option<String>,
    pub file_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceVersionListResponse {
    pub asset_id: String,
    pub variant_id: String,
    pub title: String,
    pub character_name: String,
    pub skin_name: String,
    pub active_version_id: Option<String>,
    pub active_version_label: Option<String>,
    pub versions: Vec<ReferenceVersionSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceVersionDetailDto {
    pub asset_id: String,
    pub variant_id: String,
    pub title: String,
    pub character_name: String,
    pub skin_name: String,
    pub version_id: String,
    pub version_label: String,
    pub message: String,
    pub is_current: bool,
    pub is_release: bool,
    pub image_count: u64,
    pub total_bytes: u64,
    pub created_at: String,
    pub cover_url: Option<String>,
    pub images: Vec<ReferenceImageDto>,
}

/// Raw snapshot collected under a brief SQLite lock before probing image headers lock-free!
pub struct RawReferenceSnapshot {
    pub asset_id: String,
    pub variant_id: String,
    pub title: String,
    pub character_name: String,
    pub skin_name: String,
    pub ref_type: String,
    pub tags: Vec<String>,
    pub notes: String,
    pub category_ids: Vec<String>,
    pub active_version_id: Option<String>,
    pub active_version_label: Option<String>,
    pub version_count: u64,
    pub preview_images: Vec<String>,
    pub files: Vec<(VersionFile, Option<ArchivedFileHandle>)>,
    pub image_meta_cache: HashMap<String, BlobImageMetaRecord>,
    pub created_at: String,
    pub updated_at: String,
}

/// Raw historical version snapshot collected under a brief SQLite lock before lock-free header probing.
pub struct RawReferenceVersionDetailSnapshot {
    pub asset_id: String,
    pub variant_id: String,
    pub title: String,
    pub character_name: String,
    pub skin_name: String,
    pub version: Version,
    pub is_current: bool,
    pub files: Vec<(VersionFile, Option<ArchivedFileHandle>)>,
    pub image_meta_cache: HashMap<String, BlobImageMetaRecord>,
}

fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| {
            let low = s.to_ascii_lowercase();
            ALLOWED_IMAGE_EXTS.iter().any(|allowed| *allowed == low)
        })
        .unwrap_or(false)
}

pub fn detect_reference_image_ext(
    bytes: &[u8],
    content_type: Option<&str>,
    file_name: Option<&str>,
) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some("bmp");
    }
    if let Some(ct) = content_type {
        let low = ct.to_ascii_lowercase();
        if low.contains("image/png") {
            return Some("png");
        }
        if low.contains("image/jpeg") || low.contains("image/jpg") {
            return Some("jpg");
        }
        if low.contains("image/webp") {
            return Some("webp");
        }
        if low.contains("image/bmp") {
            return Some("bmp");
        }
    }
    if let Some(fname) = file_name {
        let ext = Path::new(fname)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        return match ext.as_str() {
            "png" => Some("png"),
            "jpg" | "jpeg" => Some("jpg"),
            "webp" => Some("webp"),
            "bmp" => Some("bmp"),
            _ => None,
        };
    }
    None
}

pub fn sanitize_upload_image_name(raw: Option<&str>, ext: &str, hash_prefix: &str) -> String {
    let candidate = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| Path::new(s).file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("");

    let cleaned: String = candidate
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        return format!("ref_{hash_prefix}.{ext}");
    }
    let has_valid_ext = Path::new(trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let low = e.to_ascii_lowercase();
            ALLOWED_IMAGE_EXTS.iter().any(|allowed| *allowed == low)
        })
        .unwrap_or(false);
    if has_valid_ext {
        trimmed.to_string()
    } else {
        format!("{trimmed}.{ext}")
    }
}

/// Disambiguates `candidate` against `existing_rel_paths` (case-insensitive) so uploading a new image
/// with the same filename never overwrites a different existing image in the set.
fn disambiguate_rel_path(candidate: &str, existing_rel_paths: &[String]) -> String {
    let existing_lower: HashSet<String> = existing_rel_paths
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if !existing_lower.contains(&candidate.to_ascii_lowercase()) {
        return candidate.to_string();
    }
    let p = Path::new(candidate);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("ref");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("png");
    let parent = p
        .parent()
        .map(|d| d.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();

    for idx in 2..=10_000 {
        let next_name = format!("{stem}_{idx}.{ext}");
        let next_rel = if parent.is_empty() {
            next_name
        } else {
            format!("{parent}/{next_name}")
        };
        if !existing_lower.contains(&next_rel.to_ascii_lowercase()) {
            return next_rel;
        }
    }
    format!("{stem}_{}.{ext}", uuid::Uuid::new_v4())
}

/// Lock-free collection + CAS staging of local `sourceDir` / `sourceFiles` images for `POST /api/v2/references`.
pub fn stage_reference_source_images(
    cas: &CasStore,
    source_dir: Option<&str>,
    source_files: &[String],
) -> Result<Vec<StagedVersionFile>, ApiError> {
    let mut inputs: Vec<SnapshotFileInput> = Vec::new();
    let mut used_rels: Vec<String> = Vec::new();

    if let Some(dir_str) = source_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let root = PathBuf::from(dir_str);
        if !root.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Reference sourceDir does not exist: {dir_str}"
            )));
        }
        let mut dir_paths: Vec<PathBuf> = WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file() && is_supported_image_path(e.path()))
            .map(|e| e.into_path())
            .collect();
        dir_paths.sort();

        for p in dir_paths {
            let rel_raw = p
                .strip_prefix(&root)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .or_else(|| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_default();
            if let Ok(norm) = normalize_rel_path(&rel_raw) {
                let unique = disambiguate_rel_path(&norm, &used_rels);
                used_rels.push(unique.clone());
                inputs.push(SnapshotFileInput {
                    rel_path: unique,
                    abs_source_path: p.to_string_lossy().to_string(),
                    role: FileRole::Thumbnail,
                });
            }
        }
    }

    for f_str in source_files {
        let trimmed = f_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if !p.is_file() {
            return Err(ApiError::bad_request(format!(
                "Reference sourceFile does not exist: {trimmed}"
            )));
        }
        if !is_supported_image_path(&p) {
            return Err(ApiError::bad_request(format!(
                "Unsupported reference image extension (expected png/jpg/jpeg/webp/bmp): {trimmed}"
            )));
        }
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "image.png".to_string());
        let norm = normalize_rel_path(&fname)?;
        let unique = disambiguate_rel_path(&norm, &used_rels);
        used_rels.push(unique.clone());
        inputs.push(SnapshotFileInput {
            rel_path: unique,
            abs_source_path: p.to_string_lossy().to_string(),
            role: FileRole::Thumbnail,
        });
    }

    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    Ok(stage_version_files(cas, inputs)?)
}

/// Syncs `variants.thumbnail_path` (slot 0) and `variants.secondary_thumbnail_path` (slot 1)
/// directly to `/api/blobs/<hash>` from the active version's first two unique images.
pub fn sync_reference_cover_slots(
    db: &VaultDb,
    variant_id: &str,
    active_files: &[VersionFile],
) -> Result<(), ApiError> {
    let mut urls: Vec<String> = Vec::with_capacity(2);
    for vf in active_files {
        let url = format!("/api/blobs/{}", vf.blake3_hash);
        if !urls.iter().any(|u| u == &url) {
            urls.push(url);
        }
        if urls.len() >= 2 {
            break;
        }
    }

    if let Some(first) = urls.first() {
        db.update_variant_thumbnail(variant_id, first)?;
    } else {
        db.clear_variant_primary_thumbnail(variant_id)?;
    }

    let second = urls.get(1).map(|s| s.as_str());
    db.update_variant_secondary_thumbnail(variant_id, second)?;
    Ok(())
}

fn resolve_reference_asset(
    db: &VaultDb,
    asset_id_or_variant: &str,
) -> Result<(AssetRecord, String), ApiError> {
    let asset = db.get_asset_record(asset_id_or_variant)?;
    if asset.kind != "reference" {
        return Err(ApiError::bad_request(format!(
            "Asset {} is kind '{}', expected 'reference'",
            asset.id, asset.kind
        )));
    }
    let variant_id = asset.legacy_variant_id.clone().ok_or_else(|| {
        ApiError::internal(format!("Reference asset {} has no backing variant", asset.id))
    })?;
    Ok((asset, variant_id))
}

fn rel_path_file_name(rel_path: &str) -> String {
    Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path)
        .to_string()
}

/// Snapshots a single reference set under a brief SQLite lock (0 full-image reads).
pub fn snapshot_single_reference(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
) -> Result<RawReferenceSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let summary = db.get_variant_summary(&variant_id)?;
    let meta = db.get_reference_meta(&asset.id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));

    let raw_files: Vec<VersionFile> = match active_ver_id {
        Some(ref vid) => db.list_version_files(vid)?,
        None => Vec::new(),
    };
    let hashes: Vec<String> = raw_files.iter().map(|vf| vf.blake3_hash.clone()).collect();
    let image_meta_cache = if hashes.is_empty() {
        HashMap::new()
    } else {
        db.get_blob_image_meta_batch(&hashes).unwrap_or_default()
    };
    let active_files: Vec<(VersionFile, Option<ArchivedFileHandle>)> = raw_files
        .into_iter()
        .map(|vf| {
            let handle = if image_meta_cache.contains_key(&vf.blake3_hash) {
                None
            } else {
                engine.open_archived_file(&vf.blake3_hash).ok()
            };
            (vf, handle)
        })
        .collect();

    let ref_type = meta
        .as_ref()
        .map(|m| m.ref_type.clone())
        .unwrap_or_else(|| "concept".to_string());
    let character_name = meta
        .as_ref()
        .map(|m| m.character_name.clone())
        .unwrap_or_default();
    let skin_name = meta
        .as_ref()
        .map(|m| m.skin_name.clone())
        .unwrap_or_default();
    let notes = meta.as_ref().map(|m| m.notes.clone()).unwrap_or_default();

    Ok(RawReferenceSnapshot {
        asset_id: asset.id,
        variant_id,
        title: asset.name,
        character_name,
        skin_name,
        ref_type,
        tags: summary.tags,
        notes,
        category_ids: asset.category_ids,
        active_version_id: active_ver_id,
        active_version_label: summary.current_version_label,
        version_count: summary.version_count,
        preview_images: summary.preview_images,
        files: active_files,
        image_meta_cache,
        created_at: asset.created_at,
        updated_at: asset.updated_at,
    })
}

/// Snapshots ALL `kind = 'reference'` assets, known character names, custom type labels,
/// and cached `blob_image_meta` entries under a brief SQLite lock.
pub fn snapshot_all_references(
    engine: &VaultEngine,
) -> Result<
    (
        Vec<RawReferenceSnapshot>,
        Vec<String>,
        BTreeMap<String, String>,
        HashMap<String, BlobImageMetaRecord>,
    ),
    ApiError,
> {
    let db = engine.db();
    let ref_assets = db.list_assets_by_kind("reference")?;
    let meta_map = db.list_all_reference_meta()?;
    let known_chars = db.list_character_names()?;
    let type_labels = db.get_reference_type_labels()?;

    struct PendingRefSnapshot {
        asset: AssetRecord,
        variant_id: String,
        summary: vault_core::VariantSummary,
        active_ver_id: Option<String>,
        raw_files: Vec<VersionFile>,
    }

    let mut pending = Vec::with_capacity(ref_assets.len());
    let mut all_hashes = Vec::new();
    for asset in ref_assets {
        let Some(variant_id) = asset.legacy_variant_id.clone() else {
            continue;
        };
        let Ok(summary) = db.get_variant_summary(&variant_id) else {
            continue;
        };
        let versions = db.list_versions(&variant_id).unwrap_or_default();
        let active_ver_id = summary
            .active_version_id
            .clone()
            .or_else(|| versions.first().map(|v| v.id.clone()));

        let raw_files: Vec<VersionFile> = match active_ver_id {
            Some(ref vid) => db.list_version_files(vid).unwrap_or_default(),
            None => Vec::new(),
        };
        for vf in &raw_files {
            all_hashes.push(vf.blake3_hash.clone());
        }
        pending.push(PendingRefSnapshot {
            asset,
            variant_id,
            summary,
            active_ver_id,
            raw_files,
        });
    }

    // Batch-fetch image metadata BEFORE opening CAS handles so warm cache hits skip SQLite + HDD stat().
    let meta_cache = if all_hashes.is_empty() {
        HashMap::new()
    } else {
        db.get_blob_image_meta_batch(&all_hashes).unwrap_or_default()
    };

    let mut out = Vec::with_capacity(pending.len());
    for item in pending {
        let active_files: Vec<(VersionFile, Option<ArchivedFileHandle>)> = item
            .raw_files
            .into_iter()
            .map(|vf| {
                let handle = if meta_cache.contains_key(&vf.blake3_hash) {
                    None
                } else {
                    engine.open_archived_file(&vf.blake3_hash).ok()
                };
                (vf, handle)
            })
            .collect();

        let meta = meta_map.get(&item.asset.id);
        out.push(RawReferenceSnapshot {
            asset_id: item.asset.id,
            variant_id: item.variant_id,
            title: item.asset.name,
            character_name: meta.map(|m| m.character_name.clone()).unwrap_or_default(),
            skin_name: meta.map(|m| m.skin_name.clone()).unwrap_or_default(),
            ref_type: meta
                .map(|m| m.ref_type.clone())
                .unwrap_or_else(|| "concept".to_string()),
            tags: item.summary.tags,
            notes: meta.map(|m| m.notes.clone()).unwrap_or_default(),
            category_ids: item.asset.category_ids,
            active_version_id: item.active_ver_id,
            active_version_label: item.summary.current_version_label,
            version_count: item.summary.version_count,
            preview_images: item.summary.preview_images,
            files: active_files,
            image_meta_cache: HashMap::new(),
            created_at: item.asset.created_at,
            updated_at: item.asset.updated_at,
        });
    }

    Ok((out, known_chars, type_labels, meta_cache))
}

/// Lock-free hydration of reference image files using cached `blob_image_meta` first,
/// and reading at most the first 64 KiB header on cache miss!
fn hydrate_reference_images(
    files: Vec<(VersionFile, Option<ArchivedFileHandle>)>,
    meta_cache: &HashMap<String, BlobImageMetaRecord>,
) -> (Vec<ReferenceImageDto>, u64, Vec<BlobImageMetaRecord>) {
    let mut images = Vec::with_capacity(files.len());
    let mut newly_probed = Vec::new();
    let mut total_bytes: u64 = 0;

    for (vf, handle_opt) in files {
        total_bytes += vf.raw_size;
        let file_name = rel_path_file_name(&vf.rel_path);

        let fallback_fmt = Path::new(&vf.rel_path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_else(|| "IMAGE".to_string());

        let (width, height, format) = if let Some(cached) = meta_cache.get(&vf.blake3_hash) {
            (
                cached.width,
                cached.height,
                cached.format.clone().unwrap_or(fallback_fmt),
            )
        } else {
            // Read at most the first 64 KiB via `read_range` so 8K reference sheets probe dimensions in <0.1ms!
            let probed = handle_opt.and_then(|h| {
                if h.raw_size == 0 {
                    return None;
                }
                let end = (h.raw_size - 1).min(64 * 1024 - 1);
                h.read_range(0, end)
                    .ok()
                    .and_then(|head| probe_image_bytes(&head, &vf.rel_path))
            });
            if let Some(m) = probed {
                let fmt = m.format.to_string();
                newly_probed.push(BlobImageMetaRecord {
                    blake3_hash: vf.blake3_hash.clone(),
                    width: Some(m.width),
                    height: Some(m.height),
                    format: Some(fmt.clone()),
                    mime: Some(content_type_for_path(&vf.rel_path).to_string()),
                    updated_at: String::new(),
                });
                (Some(m.width), Some(m.height), fmt)
            } else {
                (None, None, fallback_fmt)
            }
        };

        let url = format!("/api/blobs/{}", vf.blake3_hash);
        images.push(ReferenceImageDto {
            file_id: vf.id,
            rel_path: vf.rel_path,
            file_name,
            blake3_hash: vf.blake3_hash,
            raw_size: vf.raw_size,
            width,
            height,
            format,
            url,
        });
    }

    (images, total_bytes, newly_probed)
}

/// Lock-free hydration of a `RawReferenceSnapshot` into `ReferenceSetDto` + any newly probed image metadata.
pub fn hydrate_reference_dto(
    raw: RawReferenceSnapshot,
) -> (ReferenceSetDto, Vec<BlobImageMetaRecord>) {
    hydrate_reference_dto_with_cache(raw, None)
}

fn hydrate_reference_dto_with_cache(
    raw: RawReferenceSnapshot,
    shared_cache: Option<&HashMap<String, BlobImageMetaRecord>>,
) -> (ReferenceSetDto, Vec<BlobImageMetaRecord>) {
    let cache_ref = shared_cache.unwrap_or(&raw.image_meta_cache);
    let (images, total_bytes, newly_probed) = hydrate_reference_images(raw.files, cache_ref);

    let mut preview_images = Vec::with_capacity(2);
    for p in raw.preview_images {
        if !p.trim().is_empty() && !preview_images.iter().any(|x| x == &p) {
            preview_images.push(p);
        }
        if preview_images.len() >= 2 {
            break;
        }
    }
    if preview_images.len() < 2 {
        for img in &images {
            if !preview_images.iter().any(|x| x == &img.url) {
                preview_images.push(img.url.clone());
            }
            if preview_images.len() >= 2 {
                break;
            }
        }
    }
    let cover_url = preview_images
        .first()
        .cloned()
        .or_else(|| images.first().map(|i| i.url.clone()));

    (
        ReferenceSetDto {
            asset_id: raw.asset_id,
            variant_id: raw.variant_id,
            title: raw.title,
            character_name: raw.character_name,
            skin_name: raw.skin_name,
            ref_type: raw.ref_type,
            tags: raw.tags,
            notes: raw.notes,
            category_ids: raw.category_ids,
            active_version_id: raw.active_version_id,
            active_version_label: raw.active_version_label,
            version_count: raw.version_count,
            image_count: images.len() as u64,
            total_bytes,
            cover_url,
            preview_images,
            images,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        },
        newly_probed,
    )
}

/// Lock-free hydration of a historical `RawReferenceVersionDetailSnapshot` into `ReferenceVersionDetailDto`.
pub fn hydrate_reference_version_detail(
    raw: RawReferenceVersionDetailSnapshot,
) -> (ReferenceVersionDetailDto, Vec<BlobImageMetaRecord>) {
    let (images, total_bytes, newly_probed) =
        hydrate_reference_images(raw.files, &raw.image_meta_cache);
    let cover_url = images.first().map(|i| i.url.clone());
    (
        ReferenceVersionDetailDto {
            asset_id: raw.asset_id,
            variant_id: raw.variant_id,
            title: raw.title,
            character_name: raw.character_name,
            skin_name: raw.skin_name,
            version_id: raw.version.id,
            version_label: raw.version.version_label,
            message: raw.version.message,
            is_current: raw.is_current,
            is_release: raw.version.is_release,
            image_count: images.len() as u64,
            total_bytes,
            created_at: raw.version.created_at,
            cover_url,
            images,
        },
        newly_probed,
    )
}

/// Applies query filters & builds facet arrays (`characters`, `skins`, `skinsByCharacter`, `refTypes`, `refTypeLabels`, `allTags`) lock-free.
pub fn filter_and_build_reference_list(
    raw_sets: Vec<RawReferenceSnapshot>,
    known_characters: Vec<String>,
    ref_type_labels: BTreeMap<String, String>,
    shared_meta_cache: &HashMap<String, BlobImageMetaRecord>,
    query: &ListReferencesQuery,
) -> (ReferenceListResponse, Vec<BlobImageMetaRecord>) {
    let mut all_hydrated: Vec<ReferenceSetDto> = Vec::with_capacity(raw_sets.len());
    let mut newly_probed_all: Vec<BlobImageMetaRecord> = Vec::new();
    let mut seen_probed: HashSet<String> = HashSet::new();
    for raw in raw_sets {
        let (dto, probed) = hydrate_reference_dto_with_cache(raw, Some(shared_meta_cache));
        for p in probed {
            if seen_probed.insert(p.blake3_hash.clone()) {
                newly_probed_all.push(p);
            }
        }
        all_hydrated.push(dto);
    }
    all_hydrated.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.title.cmp(&b.title))
    });

    // Facets across all reference sets (+ existing character names for smooth UI filtering/autocomplete)
    let mut char_set: BTreeSet<String> = known_characters
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut skin_set: BTreeSet<String> = BTreeSet::new();
    let mut skins_by_char_set: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut type_set: HashSet<String> = HashSet::new();
    let mut tag_set: BTreeSet<String> = BTreeSet::new();

    for r in &all_hydrated {
        let cn = r.character_name.trim();
        let sn = r.skin_name.trim();
        if !cn.is_empty() {
            char_set.insert(cn.to_string());
        }
        if !sn.is_empty() {
            skin_set.insert(sn.to_string());
            if !cn.is_empty() {
                skins_by_char_set
                    .entry(cn.to_string())
                    .or_default()
                    .insert(sn.to_string());
            }
        }
        if !r.ref_type.trim().is_empty() {
            type_set.insert(r.ref_type.clone());
        }
        for t in &r.tags {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                tag_set.insert(trimmed.to_string());
            }
        }
    }

    let skins_by_character: BTreeMap<String, Vec<String>> = skins_by_char_set
        .into_iter()
        .map(|(ch, skins)| (ch, skins.into_iter().collect()))
        .collect();

    const CANONICAL_ORDER: &[&str] = &[
        "turnaround",
        "concept",
        "outfit",
        "hair",
        "face",
        "prop",
        "other",
    ];
    let mut ref_types: Vec<String> = CANONICAL_ORDER
        .iter()
        .filter(|t| type_set.contains(**t))
        .map(|t| (*t).to_string())
        .collect();
    for extra in &type_set {
        if !ref_types.iter().any(|x| x == extra) {
            ref_types.push(extra.clone());
        }
    }

    let q_lower = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let char_lower = query
        .character
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let skin_lower = query
        .skin
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let type_lower = query
        .ref_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let lower = s.to_lowercase();
            ref_type_labels
                .iter()
                .find(|(_, label)| label.to_lowercase() == lower)
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| VaultDb::normalize_ref_type(Some(s)))
        });
    let tag_lower = query
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let cat_filter = query
        .category_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let filtered: Vec<ReferenceSetDto> = all_hydrated
        .into_iter()
        .filter(|r| {
            if let Some(ref ch) = char_lower {
                if r.character_name.trim().to_ascii_lowercase() != *ch {
                    return false;
                }
            }
            if let Some(ref sk) = skin_lower {
                if sk == "__none__" || sk == "__unassigned__" {
                    if !r.skin_name.trim().is_empty() {
                        return false;
                    }
                } else if r.skin_name.trim().to_ascii_lowercase() != *sk {
                    return false;
                }
            }
            if let Some(ref rt) = type_lower {
                if r.ref_type != *rt {
                    return false;
                }
            }
            if let Some(ref tg) = tag_lower {
                if !r.tags.iter().any(|t| t.to_ascii_lowercase() == *tg) {
                    return false;
                }
            }
            if let Some(cid) = cat_filter {
                if !r.category_ids.iter().any(|c| c == cid) {
                    return false;
                }
            }
            if let Some(ref q) = q_lower {
                let type_label_lower = ref_type_labels
                    .get(&r.ref_type)
                    .map(|l| l.to_lowercase())
                    .unwrap_or_default();
                let hit = r.title.to_lowercase().contains(q)
                    || r.character_name.to_lowercase().contains(q)
                    || r.skin_name.to_lowercase().contains(q)
                    || r.notes.to_lowercase().contains(q)
                    || r.ref_type.to_lowercase().contains(q)
                    || type_label_lower.contains(q)
                    || r.tags.iter().any(|t| t.to_lowercase().contains(q))
                    || r.images
                        .iter()
                        .any(|i| i.file_name.to_lowercase().contains(q));
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();

    let total = filtered.len();
    (
        ReferenceListResponse {
            references: filtered,
            total,
            characters: char_set.into_iter().collect(),
            skins: skin_set.into_iter().collect(),
            skins_by_character,
            ref_types,
            ref_type_labels,
            all_tags: tag_set.into_iter().collect(),
        },
        newly_probed_all,
    )
}

/// Persists a newly created reference set + optional staged source images under a brief SQLite lock.
pub fn commit_new_reference_set(
    engine: &VaultEngine,
    req: &CreateReferenceRequest,
    staged_files: Vec<StagedVersionFile>,
) -> Result<RawReferenceSnapshot, ApiError> {
    let clean_title = req.title.trim();
    if clean_title.is_empty() {
        return Err(ApiError::bad_request("Reference title cannot be empty"));
    }

    let clean_tags: Vec<String> = req
        .tags
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let work_dir = req
        .source_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("references/{}", uuid::Uuid::new_v4()));

    let (asset_id, variant_id) = engine.db().create_reference_asset(
        clean_title,
        &work_dir,
        "reference",
        &clean_tags,
        req.ref_type.as_deref(),
        req.character_name.as_deref().unwrap_or(""),
        req.skin_name.as_deref().unwrap_or(""),
        req.notes.as_deref().unwrap_or(""),
    )?;

    if !req.category_ids.is_empty() {
        engine
            .db()
            .set_asset_categories(&asset_id, &req.category_ids, Some("reference"))?;
    }

    if !staged_files.is_empty() {
        // Deduplicate identical hashes in initial source batch
        let mut seen_hashes = HashSet::new();
        let deduped: Vec<StagedVersionFile> = staged_files
            .into_iter()
            .filter(|sf| seen_hashes.insert(sf.stored.blake3_hash.clone()))
            .collect();

        let msg = req
            .message
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("初始导入 {} 张参考图", deduped.len()));

        let (_ver, stored_files) = engine.commit_staged_version(
            CreateVersionInput {
                variant_id: variant_id.clone(),
                parent_version_id: None,
                branch_name: Some(DEFAULT_BRANCH.to_string()),
                version_label: Some("v1.0".to_string()),
                message: msg,
                is_release: false,
                source_type: SourceType::Import,
                source_ref: Some("reference_create".to_string()),
                thumbnail_path: None,
                pmx_stats: None,
                files: Vec::new(),
            },
            deduped,
        )?;
        sync_reference_cover_slots(engine.db(), &variant_id, &stored_files)?;
    }

    snapshot_single_reference(engine, &asset_id)
}

/// Appends or replaces one pre-staged CAS image blob in a reference set under a brief SQLite lock.
#[allow(clippy::too_many_arguments)]
pub fn commit_uploaded_reference_image(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    stored: &vault_core::StoredBlobInfo,
    file_name: &str,
    message: Option<&str>,
    version_label: Option<&str>,
    replace_existing: bool,
) -> Result<RawReferenceSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;

    db.ensure_blob_present(
        &stored.blake3_hash,
        stored.raw_size,
        stored.stored_size,
        stored.compression,
    )?;

    let summary = db.get_variant_summary(&variant_id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));

    let existing_files: Vec<VersionFile> = match active_ver_id {
        Some(ref vid) => db.list_version_files(vid)?,
        None => Vec::new(),
    };

    let clean_label = version_label.map(str::trim).filter(|s| !s.is_empty());
    let clean_msg = message.map(str::trim).filter(|s| !s.is_empty());

    let replace_idx = if replace_existing {
        existing_files.iter().position(|f| {
            f.rel_path.eq_ignore_ascii_case(file_name)
                || rel_path_file_name(&f.rel_path).eq_ignore_ascii_case(file_name)
        })
    } else {
        None
    };

    let (entries, default_msg, source_ref) = if let Some(idx) = replace_idx {
        let target = &existing_files[idx];
        if target.blake3_hash.eq_ignore_ascii_case(&stored.blake3_hash)
            && clean_label.is_none()
            && clean_msg.is_none()
        {
            sync_reference_cover_slots(db, &variant_id, &existing_files)?;
            return snapshot_single_reference(engine, &asset.id);
        }

        let target_rel = target.rel_path.clone();
        let mut entries: Vec<SynthesizedCommitEntry> = Vec::with_capacity(existing_files.len());
        for (i, ef) in existing_files.iter().enumerate() {
            if i == idx {
                entries.push(SynthesizedCommitEntry {
                    rel_path: ef.rel_path.clone(),
                    role: ef.role,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: stored.blake3_hash.clone(),
                        raw_size: stored.raw_size,
                    },
                });
            } else {
                entries.push(SynthesizedCommitEntry {
                    rel_path: ef.rel_path.clone(),
                    role: ef.role,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: ef.blake3_hash.clone(),
                        raw_size: ef.raw_size,
                    },
                });
            }
        }
        (
            entries,
            format!("更新参考图 {target_rel}"),
            "reference_replace_image",
        )
    } else {
        // Exact content deduplication when not explicitly replacing a filename or tagging a new label
        if existing_files
            .iter()
            .any(|f| f.blake3_hash.eq_ignore_ascii_case(&stored.blake3_hash))
            && clean_label.is_none()
        {
            sync_reference_cover_slots(db, &variant_id, &existing_files)?;
            return snapshot_single_reference(engine, &asset.id);
        }

        let existing_rels: Vec<String> =
            existing_files.iter().map(|f| f.rel_path.clone()).collect();
        let unique_rel = disambiguate_rel_path(file_name, &existing_rels);

        let mut entries: Vec<SynthesizedCommitEntry> = Vec::with_capacity(existing_files.len() + 1);
        for ef in &existing_files {
            entries.push(SynthesizedCommitEntry {
                rel_path: ef.rel_path.clone(),
                role: ef.role,
                source: CommitEntrySource::ExistingHash {
                    blake3_hash: ef.blake3_hash.clone(),
                    raw_size: ef.raw_size,
                },
            });
        }
        entries.push(SynthesizedCommitEntry {
            rel_path: unique_rel.clone(),
            role: FileRole::Thumbnail,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: stored.blake3_hash.clone(),
                raw_size: stored.raw_size,
            },
        });
        (
            entries,
            format!("添加参考图 {unique_rel}"),
            "reference_upload",
        )
    };

    let parent_ids: Vec<String> = active_ver_id.into_iter().collect();
    let commit_msg = clean_msg.map(ToOwned::to_owned).unwrap_or(default_msg);

    let created = engine.create_commit_from_entries(
        &asset.id,
        DEFAULT_BRANCH,
        &parent_ids,
        clean_label,
        &commit_msg,
        false,
        Some(source_ref),
        entries,
    )?;

    db.touch_asset_updated_at(&asset.id)?;
    let new_files = db.list_version_files(&created.commit.id)?;
    sync_reference_cover_slots(db, &variant_id, &new_files)?;
    snapshot_single_reference(engine, &asset.id)
}

/// Removes one image by `file_id` by recording a new commit (preserving history in earlier commits).
pub fn commit_delete_reference_image(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    file_id: &str,
) -> Result<RawReferenceSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let summary = db.get_variant_summary(&variant_id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()))
        .ok_or_else(|| {
            ApiError::not_found(format!("Reference set {} has no committed images", asset.id))
        })?;

    let existing_files = db.list_version_files(&active_ver_id)?;
    let removed = existing_files
        .iter()
        .find(|f| f.id == file_id)
        .cloned()
        .ok_or_else(|| {
            ApiError::not_found(format!(
                "Reference image {file_id} not found in active commit of {}",
                asset.id
            ))
        })?;

    let entries: Vec<SynthesizedCommitEntry> = existing_files
        .into_iter()
        .filter(|f| f.id != file_id)
        .map(|ef| SynthesizedCommitEntry {
            rel_path: ef.rel_path,
            role: ef.role,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: ef.blake3_hash,
                raw_size: ef.raw_size,
            },
        })
        .collect();

    let created = engine.create_commit_from_entries(
        &asset.id,
        DEFAULT_BRANCH,
        &[active_ver_id],
        None,
        &format!("移除参考图 {}", removed.rel_path),
        false,
        Some("reference_delete_image"),
        entries,
    )?;

    db.touch_asset_updated_at(&asset.id)?;
    let new_files = db.list_version_files(&created.commit.id)?;
    sync_reference_cover_slots(db, &variant_id, &new_files)?;
    snapshot_single_reference(engine, &asset.id)
}

/// Lists all historical versions of a reference set (newest-first, lightweight metadata only, 0 CAS reads).
pub fn list_reference_versions(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
) -> Result<ReferenceVersionListResponse, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let summary = db.get_variant_summary(&variant_id)?;
    let meta = db.get_reference_meta(&asset.id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));
    let active_ver_label = active_ver_id
        .as_deref()
        .and_then(|aid| versions.iter().find(|v| v.id == aid))
        .map(|v| v.version_label.clone())
        .or(summary.current_version_label);

    let mut out = Vec::with_capacity(versions.len());
    for v in versions {
        let files = db.list_version_files(&v.id)?;
        let image_count = files.len() as u64;
        let total_bytes: u64 = files.iter().map(|f| f.raw_size).sum();
        let cover_url = files
            .first()
            .map(|f| format!("/api/blobs/{}", f.blake3_hash));
        let file_names: Vec<String> = files
            .iter()
            .map(|f| rel_path_file_name(&f.rel_path))
            .collect();
        let is_current = active_ver_id.as_deref() == Some(v.id.as_str());
        out.push(ReferenceVersionSummaryDto {
            version_id: v.id,
            version_label: v.version_label,
            message: v.message,
            is_current,
            is_release: v.is_release,
            image_count,
            total_bytes,
            created_at: v.created_at,
            cover_url,
            file_names,
        });
    }

    Ok(ReferenceVersionListResponse {
        asset_id: asset.id,
        variant_id,
        title: asset.name,
        character_name: meta.as_ref().map(|m| m.character_name.clone()).unwrap_or_default(),
        skin_name: meta.as_ref().map(|m| m.skin_name.clone()).unwrap_or_default(),
        active_version_id: active_ver_id,
        active_version_label: active_ver_label,
        versions: out,
    })
}

/// Snapshots a specific historical version of a reference set under a brief SQLite lock (0 image reads).
pub fn snapshot_reference_version_detail(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    version_id: &str,
) -> Result<RawReferenceVersionDetailSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let version = db.get_version(version_id)?;
    if version.variant_id != variant_id {
        return Err(ApiError::not_found(format!(
            "Version {version_id} does not belong to reference asset {}",
            asset.id
        )));
    }
    let summary = db.get_variant_summary(&variant_id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));
    let is_current = active_ver_id.as_deref() == Some(version.id.as_str());
    let meta = db.get_reference_meta(&asset.id)?;
    let raw_files: Vec<VersionFile> = db.list_version_files(&version.id)?;
    let hashes: Vec<String> = raw_files.iter().map(|vf| vf.blake3_hash.clone()).collect();
    let image_meta_cache = if hashes.is_empty() {
        HashMap::new()
    } else {
        db.get_blob_image_meta_batch(&hashes).unwrap_or_default()
    };
    let files: Vec<(VersionFile, Option<ArchivedFileHandle>)> = raw_files
        .into_iter()
        .map(|vf| {
            let handle = if image_meta_cache.contains_key(&vf.blake3_hash) {
                None
            } else {
                engine.open_archived_file(&vf.blake3_hash).ok()
            };
            (vf, handle)
        })
        .collect();

    Ok(RawReferenceVersionDetailSnapshot {
        asset_id: asset.id,
        variant_id,
        title: asset.name,
        character_name: meta.as_ref().map(|m| m.character_name.clone()).unwrap_or_default(),
        skin_name: meta.as_ref().map(|m| m.skin_name.clone()).unwrap_or_default(),
        version,
        is_current,
        files,
        image_meta_cache,
    })
}

/// Creates a new immutable snapshot commit cloning the current version's images.
pub fn commit_create_reference_version(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    req: &CreateReferenceVersionRequest,
) -> Result<RawReferenceSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let summary = db.get_variant_summary(&variant_id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));

    let existing_files: Vec<VersionFile> = match active_ver_id {
        Some(ref vid) => db.list_version_files(vid)?,
        None => Vec::new(),
    };
    let entries: Vec<SynthesizedCommitEntry> = existing_files
        .into_iter()
        .map(|ef| SynthesizedCommitEntry {
            rel_path: ef.rel_path,
            role: ef.role,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: ef.blake3_hash,
                raw_size: ef.raw_size,
            },
        })
        .collect();

    let clean_label = req
        .version_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let commit_msg = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "创建参考图版本快照".to_string());
    let parent_ids: Vec<String> = active_ver_id.into_iter().collect();

    let created = engine.create_commit_from_entries(
        &asset.id,
        DEFAULT_BRANCH,
        &parent_ids,
        clean_label,
        &commit_msg,
        req.is_release.unwrap_or(false),
        Some("reference_snapshot"),
        entries,
    )?;

    db.touch_asset_updated_at(&asset.id)?;
    let new_files = db.list_version_files(&created.commit.id)?;
    sync_reference_cover_slots(db, &variant_id, &new_files)?;
    snapshot_single_reference(engine, &asset.id)
}

/// Updates label, message, or release flag on an existing reference version.
pub fn commit_update_reference_version(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    version_id: &str,
    req: &UpdateReferenceVersionRequest,
) -> Result<RawReferenceVersionDetailSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let existing = db.get_version(version_id)?;
    if existing.variant_id != variant_id {
        return Err(ApiError::not_found(format!(
            "Version {version_id} does not belong to reference asset {}",
            asset.id
        )));
    }
    db.update_version_metadata(
        version_id,
        req.version_label.as_deref(),
        req.message.as_deref(),
        req.is_release,
    )?;
    db.touch_asset_updated_at(&asset.id)?;
    snapshot_reference_version_detail(engine, &asset.id, version_id)
}

/// Non-destructively restores a reference set to `version_id` by creating a new head commit copying its files.
pub fn commit_restore_reference_version(
    engine: &VaultEngine,
    asset_id_or_variant: &str,
    version_id: &str,
    req: &RestoreReferenceVersionRequest,
) -> Result<RawReferenceSnapshot, ApiError> {
    let db = engine.db();
    let (asset, variant_id) = resolve_reference_asset(db, asset_id_or_variant)?;
    let target_ver = db.get_version(version_id)?;
    if target_ver.variant_id != variant_id {
        return Err(ApiError::not_found(format!(
            "Version {version_id} does not belong to reference asset {}",
            asset.id
        )));
    }
    let summary = db.get_variant_summary(&variant_id)?;
    let versions = db.list_versions(&variant_id)?;
    let active_ver_id = summary
        .active_version_id
        .clone()
        .or_else(|| versions.first().map(|v| v.id.clone()));

    let target_files = db.list_version_files(&target_ver.id)?;
    let entries: Vec<SynthesizedCommitEntry> = target_files
        .into_iter()
        .map(|ef| SynthesizedCommitEntry {
            rel_path: ef.rel_path,
            role: ef.role,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: ef.blake3_hash,
                raw_size: ef.raw_size,
            },
        })
        .collect();

    let clean_label = req
        .version_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let commit_msg = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("恢复自版本 {}", target_ver.version_label));
    let parent_ids: Vec<String> = active_ver_id.into_iter().collect();

    let created = engine.create_commit_from_entries(
        &asset.id,
        DEFAULT_BRANCH,
        &parent_ids,
        clean_label,
        &commit_msg,
        false,
        Some("reference_restore"),
        entries,
    )?;

    db.touch_asset_updated_at(&asset.id)?;
    let new_files = db.list_version_files(&created.commit.id)?;
    sync_reference_cover_slots(db, &variant_id, &new_files)?;
    snapshot_single_reference(engine, &asset.id)
}
