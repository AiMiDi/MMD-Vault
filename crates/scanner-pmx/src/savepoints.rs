use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::{Result, ScannerPmxError};
use crate::pmx::normalize_pmx_rel_path;

/// A single version entry discovered from a Blender SavePoints v1.5.x `.<stem>_history` directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePointEntry {
    /// Deterministic unique ID combining blend stem and version id (e.g. "model::v002").
    pub id: String,
    /// Path to the parent `.blend` file associated with this SavePoints history.
    pub blend_path: PathBuf,
    /// Path to the actual snapshot file (`snapshot.blend_snapshot` or legacy `snapshot.blend`).
    pub snapshot_path: PathBuf,
    /// SavePoints version label (e.g. `"v001"`, `"v002"`, `"autosave"`).
    pub version_label: String,
    /// User note / commit message recorded in SavePoints `manifest.json`.
    pub message: String,
    /// Timestamp string as stored in SavePoints (e.g. `"2026-12-15 21:00:00"`), or fallback mtime.
    pub timestamp: String,
    /// Optional viewport capture PNG (`vXXX/thumbnail.png`) if present on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_path: Option<PathBuf>,
    /// Snapshot file size in bytes.
    pub size_bytes: u64,
    /// SavePoints tag (`NONE`, `STABLE`, `MILESTONE`, `EXPERIMENT`, `BUG`).
    #[serde(default = "default_tag")]
    pub tag: String,
    /// Whether this snapshot is marked protected in SavePoints.
    #[serde(default)]
    pub is_protected: bool,
    /// Optional object count recorded by SavePoints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_count: Option<u64>,
    /// True if this entry is the rotating `autosave` slot.
    #[serde(default)]
    pub is_autosave: bool,
    /// Optional SavePoints `project_uuid` from `manifest.json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_uuid: Option<String>,
    /// The `.<stem>_history` directory this entry came from.
    pub history_dir: PathBuf,
}

fn default_tag() -> String {
    "NONE".to_string()
}

#[derive(Debug, Deserialize)]
struct SavePointsManifest {
    #[serde(default)]
    parent_file: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    schema_version: Option<u32>,
    #[serde(default)]
    project_uuid: Option<String>,
    #[serde(default)]
    versions: Vec<ManifestVersionEntry>,
}

#[derive(Debug, Deserialize)]
struct ManifestVersionEntry {
    id: String,
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    blend: Option<String>,
    #[serde(default)]
    object_count: Option<u64>,
    #[serde(default)]
    file_size: Option<u64>,
    #[serde(default)]
    is_protected: bool,
    #[serde(default)]
    tag: Option<String>,
}

/// Checks whether a directory name matches SavePoints' `.<stem>_history` (or legacy `<stem>_history`) naming convention.
pub fn is_savepoints_history_dir_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with("_history") && (lower.starts_with('.') || lower.len() > "_history".len())
}

/// Extracts the `<stem>` from `.<stem>_history` (or `<stem>_history`).
pub fn extract_blend_stem_from_history_dir(name: &str) -> Option<String> {
    let trimmed = name.strip_prefix('.').unwrap_or(name);
    let lower = trimmed.to_lowercase();
    if !lower.ends_with("_history") {
        return None;
    }
    let stem_len = trimmed.len().saturating_sub("_history".len());
    let stem = &trimmed[..stem_len];
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

/// Read-only discovery of SavePoints entries for a specific `.blend` file.
/// Checks `<dir>/.<stem>_history` (and falls back to `<dir>/<stem>_history` if present).
pub fn read_savepoints_for_blend(blend_path: &Path) -> Result<Vec<SavePointEntry>> {
    let Some(parent) = blend_path.parent() else {
        return Ok(Vec::new());
    };
    let Some(stem) = blend_path.file_stem().and_then(|s| s.to_str()) else {
        return Ok(Vec::new());
    };

    let hidden_dir = parent.join(format!(".{stem}_history"));
    if hidden_dir.is_dir() {
        return read_savepoints_history_dir(&hidden_dir, Some(blend_path));
    }

    let visible_dir = parent.join(format!("{stem}_history"));
    if visible_dir.is_dir() {
        return read_savepoints_history_dir(&visible_dir, Some(blend_path));
    }

    Ok(Vec::new())
}

/// Read-only discovery of all SavePoints history directories under `dir` (up to `max_depth`, default 2).
pub fn discover_savepoints_in_dir(dir: &Path) -> Result<Vec<SavePointEntry>> {
    discover_savepoints_in_dir_with_depth(dir, 2)
}

/// Read-only discovery of SavePoints history directories under `dir` up to `max_depth`.
pub fn discover_savepoints_in_dir_with_depth(
    dir: &Path,
    max_depth: usize,
) -> Result<Vec<SavePointEntry>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut history_dirs = Vec::new();
    let mut iter = WalkDir::new(dir).min_depth(1).max_depth(max_depth).into_iter();
    while let Some(entry_res) = iter.next() {
        let Ok(entry) = entry_res else {
            continue;
        };
        if !entry.file_type().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if is_savepoints_history_dir_name(&name) {
            let candidate = entry.path();
            // Confirm it's genuinely a SavePoints directory (has manifest.json or v*/snapshot.blend*)
            if looks_like_savepoints_dir(candidate) {
                history_dirs.push(candidate.to_path_buf());
            }
            iter.skip_current_dir();
        }
    }

    history_dirs.sort();

    let mut all_entries = Vec::new();
    let mut seen_snapshots = HashSet::new();
    for hdir in history_dirs {
        if let Ok(entries) = read_savepoints_history_dir(&hdir, None) {
            for e in entries {
                let key = e.snapshot_path.to_string_lossy().to_lowercase();
                if seen_snapshots.insert(key) {
                    all_entries.push(e);
                }
            }
        }
    }

    Ok(all_entries)
}

/// Parses a SavePoints `.<stem>_history` directory read-only.
/// Reads `manifest.json` (SavePoints v1.5.x schema v1) with graceful fallback to directory scan if manifest is absent.
pub fn read_savepoints_history_dir(
    history_dir: &Path,
    fallback_blend_path: Option<&Path>,
) -> Result<Vec<SavePointEntry>> {
    if !history_dir.is_dir() {
        return Err(ScannerPmxError::NotFound(history_dir.to_path_buf()));
    }

    let dir_name = history_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let inferred_stem = extract_blend_stem_from_history_dir(dir_name)
        .unwrap_or_else(|| "model".to_string());

    let sibling_blend = history_dir
        .parent()
        .map(|p| p.join(format!("{inferred_stem}.blend")));

    let manifest_path = history_dir.join("manifest.json");
    if manifest_path.is_file() {
        let raw = fs::read_to_string(&manifest_path)
            .map_err(|e| ScannerPmxError::io_path(&manifest_path, e))?;
        let manifest: SavePointsManifest = serde_json::from_str(&raw)?;

        // Prefer the actual sibling `.blend` on disk if it exists (handles moved folders cleanly),
        // then explicit fallback_blend_path, then manifest.parent_file.
        let blend_path = resolve_blend_path(
            sibling_blend.as_deref(),
            fallback_blend_path,
            manifest.parent_file.as_deref(),
        );
        let stem_key = blend_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&inferred_stem);

        let mut entries = Vec::with_capacity(manifest.versions.len());
        for ver in manifest.versions {
            let Some(snapshot_path) =
                resolve_snapshot_path(history_dir, &ver.id, ver.blend.as_deref())
            else {
                continue;
            };

            let thumbnail_path =
                resolve_thumbnail_path(history_dir, &ver.id, ver.thumbnail.as_deref());

            let size_bytes = ver
                .file_size
                .filter(|&sz| sz > 0)
                .or_else(|| fs::metadata(&snapshot_path).ok().map(|m| m.len()))
                .unwrap_or(0);

            let is_autosave = ver.id.eq_ignore_ascii_case("autosave");
            let tag = ver
                .tag
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(default_tag);

            entries.push(SavePointEntry {
                id: format!("{stem_key}::{}", ver.id),
                blend_path: blend_path.clone(),
                snapshot_path,
                version_label: ver.id,
                message: ver.note,
                timestamp: ver.timestamp,
                thumbnail_path,
                size_bytes,
                tag,
                is_protected: ver.is_protected,
                object_count: ver.object_count,
                is_autosave,
                project_uuid: manifest.project_uuid.clone(),
                history_dir: history_dir.to_path_buf(),
            });
        }
        return Ok(entries);
    }

    // Fallback when manifest.json is missing: scan immediate subdirectories (`v001`, `autosave`, ...)
    let blend_path = resolve_blend_path(sibling_blend.as_deref(), fallback_blend_path, None);
    let stem_key = blend_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&inferred_stem);

    let mut entries = Vec::new();
    let rd = fs::read_dir(history_dir).map_err(|e| ScannerPmxError::io_path(history_dir, e))?;
    for item in rd.flatten() {
        let p = item.path();
        if !p.is_dir() {
            continue;
        }
        let ver_id = item.file_name().to_string_lossy().to_string();
        let Some(snapshot_path) = resolve_snapshot_path(history_dir, &ver_id, None) else {
            continue;
        };
        let thumbnail_path = resolve_thumbnail_path(history_dir, &ver_id, None);
        let meta = fs::metadata(&snapshot_path).ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let timestamp = meta
            .and_then(|m| m.modified().ok())
            .map(format_system_time)
            .unwrap_or_default();
        let is_autosave = ver_id.eq_ignore_ascii_case("autosave");

        entries.push(SavePointEntry {
            id: format!("{stem_key}::{ver_id}"),
            blend_path: blend_path.clone(),
            snapshot_path,
            version_label: ver_id,
            message: String::new(),
            timestamp,
            thumbnail_path,
            size_bytes,
            tag: default_tag(),
            is_protected: false,
            object_count: None,
            is_autosave,
            project_uuid: None,
            history_dir: history_dir.to_path_buf(),
        });
    }

    // Newest-first deterministic sort (by version label descending, autosave last or by timestamp)
    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.version_label.cmp(&a.version_label)));
    Ok(entries)
}

fn looks_like_savepoints_dir(dir: &Path) -> bool {
    if dir.join("manifest.json").is_file() {
        return true;
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir()
                && (p.join("snapshot.blend_snapshot").is_file()
                    || p.join("snapshot.blend").is_file())
            {
                return true;
            }
        }
    }
    false
}

fn resolve_blend_path(
    sibling_blend: Option<&Path>,
    fallback: Option<&Path>,
    manifest_parent: Option<&str>,
) -> PathBuf {
    if let Some(sb) = sibling_blend {
        if sb.is_file() {
            return sb.to_path_buf();
        }
    }
    if let Some(fb) = fallback {
        return fb.to_path_buf();
    }
    if let Some(mp) = manifest_parent {
        if !mp.trim().is_empty() {
            return PathBuf::from(mp);
        }
    }
    sibling_blend
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("unknown.blend"))
}

fn resolve_snapshot_path(
    history_dir: &Path,
    ver_id: &str,
    manifest_blend_rel: Option<&str>,
) -> Option<PathBuf> {
    if let Some(rel) = manifest_blend_rel {
        let norm = normalize_pmx_rel_path(rel);
        if !norm.is_empty() && !norm.starts_with("..") {
            let candidate = history_dir.join(norm.replace('/', std::path::MAIN_SEPARATOR_STR));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let modern = history_dir.join(ver_id).join("snapshot.blend_snapshot");
    if modern.is_file() {
        return Some(modern);
    }
    let legacy = history_dir.join(ver_id).join("snapshot.blend");
    if legacy.is_file() {
        return Some(legacy);
    }
    None
}

fn resolve_thumbnail_path(
    history_dir: &Path,
    ver_id: &str,
    manifest_thumb_rel: Option<&str>,
) -> Option<PathBuf> {
    if let Some(rel) = manifest_thumb_rel {
        let norm = normalize_pmx_rel_path(rel);
        if !norm.is_empty() && !norm.starts_with("..") {
            let candidate = history_dir.join(norm.replace('/', std::path::MAIN_SEPARATOR_STR));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let default_thumb = history_dir.join(ver_id).join("thumbnail.png");
    if default_thumb.is_file() {
        return Some(default_thumb);
    }
    None
}

fn format_system_time(t: std::time::SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_savepoints_v153_manifest_modern_legacy_and_autosave() {
        let tmp = tempfile::tempdir().unwrap();
        let blend_path = tmp.path().join("安克雷奇_睡衣.blend");
        fs::write(&blend_path, b"BLENDER17-01v0503").unwrap();

        let hist_dir = tmp.path().join(".安克雷奇_睡衣_history");
        fs::create_dir_all(hist_dir.join("v002")).unwrap();
        fs::create_dir_all(hist_dir.join("v001")).unwrap();
        fs::create_dir_all(hist_dir.join("autosave")).unwrap();

        fs::write(
            hist_dir.join("v002").join("snapshot.blend_snapshot"),
            b"SNAPSHOT_V2_DATA",
        )
        .unwrap();
        fs::write(hist_dir.join("v002").join("thumbnail.png"), b"\x89PNG").unwrap();
        // Legacy v001 filename fallback
        fs::write(hist_dir.join("v001").join("snapshot.blend"), b"LEGACY_V1").unwrap();
        // Autosave without thumbnail
        fs::write(
            hist_dir.join("autosave").join("snapshot.blend_snapshot"),
            b"AUTOSAVE",
        )
        .unwrap();

        let manifest_json = r#"{
            "parent_file": "F:\\old_moved_path\\安克雷奇_睡衣.blend",
            "schema_version": 1,
            "project_uuid": "11111111-2222-3333-4444-555555555555",
            "versions": [
                {
                    "id": "v002",
                    "timestamp": "2026-12-15 21:00:00",
                    "note": "腰部物理与五圈下摆调整",
                    "thumbnail": "v002/thumbnail.png",
                    "blend": "v002/snapshot.blend_snapshot",
                    "object_count": 42,
                    "file_size": 16,
                    "is_protected": true,
                    "tag": "MILESTONE"
                },
                {
                    "id": "v001",
                    "timestamp": "2026-12-14 18:30:00",
                    "note": "初始导入",
                    "thumbnail": "",
                    "blend": "v001/missing_name.blend_snapshot",
                    "object_count": 38,
                    "file_size": 0,
                    "is_protected": false,
                    "tag": "STABLE"
                },
                {
                    "id": "autosave",
                    "timestamp": "2026-12-15 21:05:00",
                    "note": "Auto-save",
                    "blend": "autosave/snapshot.blend_snapshot"
                }
            ]
        }"#;
        fs::write(hist_dir.join("manifest.json"), manifest_json).unwrap();

        let entries = discover_savepoints_in_dir(tmp.path()).unwrap();
        assert_eq!(entries.len(), 3);

        // v002
        assert_eq!(entries[0].version_label, "v002");
        assert_eq!(entries[0].id, "安克雷奇_睡衣::v002");
        assert_eq!(entries[0].blend_path, blend_path); // prefers existing sibling .blend over moved manifest path
        assert_eq!(entries[0].message, "腰部物理与五圈下摆调整");
        assert_eq!(entries[0].tag, "MILESTONE");
        assert!(entries[0].is_protected);
        assert_eq!(entries[0].object_count, Some(42));
        assert!(entries[0].thumbnail_path.as_ref().unwrap().exists());
        assert!(!entries[0].is_autosave);

        // v001 legacy fallback
        assert_eq!(entries[1].version_label, "v001");
        assert!(entries[1].snapshot_path.ends_with("snapshot.blend"));
        assert_eq!(entries[1].size_bytes, 9); // computed from actual file metadata because manifest had 0
        assert!(entries[1].thumbnail_path.is_none());

        // autosave
        assert_eq!(entries[2].version_label, "autosave");
        assert!(entries[2].is_autosave);
        assert_eq!(entries[2].tag, "NONE");
    }

    #[test]
    fn fallback_scan_when_manifest_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let hist_dir = tmp.path().join(".char_history");
        fs::create_dir_all(hist_dir.join("v001")).unwrap();
        fs::write(
            hist_dir.join("v001").join("snapshot.blend_snapshot"),
            b"DATA",
        )
        .unwrap();

        let entries = read_savepoints_history_dir(&hist_dir, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version_label, "v001");
        assert_eq!(entries[0].size_bytes, 4);
    }
}
