use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::versioning::normalize_rel_path;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use uuid::Uuid;

pub const TOOL_BUNDLE_KINDS: &[&str] = &[
    "pmxeditor_full",
    "pmxeditor_plugins",
    "blender_addons",
    "custom_tool",
];

// -----------------------------------------------------------------------------
// Validation & Hashing Helpers
// -----------------------------------------------------------------------------

/// Validates a tool bundle slug: 1..=64 ASCII chars, starts with `[a-z0-9]`,
/// remaining chars `[a-z0-9._-]`, contains no `..`, and does not end with `.`.
pub fn is_valid_tool_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    if slug.contains("..") || slug.ends_with('.') {
        return false;
    }
    bytes.iter().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'.' || *b == b'_' || *b == b'-'
    })
}

/// Validates a tool bundle kind against the supported set.
pub fn is_valid_tool_kind(kind: &str) -> bool {
    TOOL_BUNDLE_KINDS.contains(&kind)
}

fn is_valid_blake3_hex(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Deterministic BLAKE3 content hash over sorted `rel_path\0blake3_hash\0raw_size\n`.
pub fn compute_tool_bundle_content_hash(files: &[(String, String, u64)]) -> String {
    let mut sorted: Vec<(&str, &str, u64)> = files
        .iter()
        .map(|(p, h, sz)| (p.as_str(), h.as_str(), *sz))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = blake3::Hasher::new();
    for (rel_path, blake3_hash, raw_size) in sorted {
        hasher.update(rel_path.as_bytes());
        hasher.update(b"\0");
        hasher.update(blake3_hash.to_ascii_lowercase().as_bytes());
        hasher.update(b"\0");
        hasher.update(raw_size.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

// -----------------------------------------------------------------------------
// Public DTOs (camelCase JSON)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleSummary {
    pub slug: String,
    pub name: String,
    pub kind: String,
    pub target_app: String,
    pub target_version: String,
    pub description: String,
    pub current_revision_id: Option<String>,
    pub current_revision_no: u64,
    pub content_hash: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub source_node: String,
    pub default_install_subdir: String,
    pub metadata: serde_json::Value,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleRevision {
    pub id: String,
    pub bundle_slug: String,
    pub revision_no: u64,
    pub parent_revision_id: Option<String>,
    pub content_hash: String,
    pub changelog: String,
    pub source_node: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleFileEntry {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleDetail {
    pub bundle: ToolBundleSummary,
    pub files: Vec<ToolBundleFileEntry>,
    pub revisions: Vec<ToolBundleRevision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleFileRefInput {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    #[serde(default)]
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertToolBundleRevisionInput {
    pub slug: String,
    pub name: String,
    pub kind: String,
    pub target_app: String,
    #[serde(default)]
    pub target_version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub changelog: String,
    #[serde(default)]
    pub source_node: String,
    #[serde(default)]
    pub default_install_subdir: String,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    pub files: Vec<ToolBundleFileRefInput>,
}

// -----------------------------------------------------------------------------
// Row Mappers
// -----------------------------------------------------------------------------

fn map_tool_bundle_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<ToolBundleSummary> {
    let metadata_raw: String = row.get(13)?;
    let metadata: serde_json::Value =
        serde_json::from_str(&metadata_raw).unwrap_or_else(|_| serde_json::json!({}));
    Ok(ToolBundleSummary {
        slug: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        target_app: row.get(3)?,
        target_version: row.get(4)?,
        description: row.get(5)?,
        current_revision_id: row.get(6)?,
        current_revision_no: row.get::<_, i64>(7)?.max(0) as u64,
        content_hash: row.get(8)?,
        file_count: row.get::<_, i64>(9)?.max(0) as u64,
        total_bytes: row.get::<_, i64>(10)?.max(0) as u64,
        source_node: row.get(11)?,
        default_install_subdir: row.get(12)?,
        metadata,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        deleted_at: row.get(16)?,
    })
}

fn map_tool_bundle_revision(row: &rusqlite::Row<'_>) -> rusqlite::Result<ToolBundleRevision> {
    Ok(ToolBundleRevision {
        id: row.get(0)?,
        bundle_slug: row.get(1)?,
        revision_no: row.get::<_, i64>(2)?.max(0) as u64,
        parent_revision_id: row.get(3)?,
        content_hash: row.get(4)?,
        changelog: row.get(5)?,
        source_node: row.get(6)?,
        file_count: row.get::<_, i64>(7)?.max(0) as u64,
        total_bytes: row.get::<_, i64>(8)?.max(0) as u64,
        created_at: row.get(9)?,
    })
}

fn map_tool_bundle_file_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<ToolBundleFileEntry> {
    Ok(ToolBundleFileEntry {
        rel_path: row.get(0)?,
        blake3_hash: row.get(1)?,
        raw_size: row.get::<_, i64>(2)?.max(0) as u64,
        is_executable: row.get::<_, i64>(3)? != 0,
    })
}

// -----------------------------------------------------------------------------
// VaultDb Methods
// -----------------------------------------------------------------------------

impl VaultDb {
    fn get_tool_bundle_summary_raw(
        &self,
        slug: &str,
        include_deleted: bool,
    ) -> VaultResult<Option<ToolBundleSummary>> {
        let sql = if include_deleted {
            "SELECT slug, name, kind, target_app, target_version, description,
                    current_revision_id, current_revision_no, content_hash,
                    file_count, total_bytes, source_node, default_install_subdir,
                    metadata_json, created_at, updated_at, deleted_at
             FROM tool_bundles WHERE slug = ?1"
        } else {
            "SELECT slug, name, kind, target_app, target_version, description,
                    current_revision_id, current_revision_no, content_hash,
                    file_count, total_bytes, source_node, default_install_subdir,
                    metadata_json, created_at, updated_at, deleted_at
             FROM tool_bundles WHERE slug = ?1 AND deleted_at IS NULL"
        };
        self.connection()
            .query_row(sql, params![slug], map_tool_bundle_summary)
            .optional()
            .map_err(Into::into)
    }

    fn list_tool_bundle_revisions_raw(&self, slug: &str) -> VaultResult<Vec<ToolBundleRevision>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, bundle_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, created_at
             FROM tool_bundle_revisions
             WHERE bundle_slug = ?1
             ORDER BY revision_no DESC",
        )?;
        let rows = stmt.query_map(params![slug], map_tool_bundle_revision)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    fn list_tool_bundle_files_raw(
        &self,
        revision_id: &str,
    ) -> VaultResult<Vec<ToolBundleFileEntry>> {
        let mut stmt = self.connection().prepare(
            "SELECT rel_path, blake3_hash, raw_size, is_executable
             FROM tool_bundle_files
             WHERE revision_id = ?1
             ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map(params![revision_id], map_tool_bundle_file_entry)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_tool_bundles(
        &self,
        kind_filter: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<ToolBundleSummary>> {
        let kind_clean = kind_filter.map(str::trim).filter(|s| !s.is_empty());
        let mut sql = String::from(
            "SELECT slug, name, kind, target_app, target_version, description,
                    current_revision_id, current_revision_no, content_hash,
                    file_count, total_bytes, source_node, default_install_subdir,
                    metadata_json, created_at, updated_at, deleted_at
             FROM tool_bundles WHERE 1=1",
        );
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        if kind_clean.is_some() {
            sql.push_str(" AND kind = ?1");
        }
        sql.push_str(" ORDER BY updated_at DESC, slug ASC");

        let mut stmt = self.connection().prepare(&sql)?;
        let rows = if let Some(kind) = kind_clean {
            stmt.query_map(params![kind], map_tool_bundle_summary)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], map_tool_bundle_summary)?
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn get_tool_bundle(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        include_deleted: bool,
    ) -> VaultResult<ToolBundleDetail> {
        let slug_clean = slug.trim();
        let bundle = self
            .get_tool_bundle_summary_raw(slug_clean, include_deleted)?
            .ok_or_else(|| VaultError::NotFound(format!("Tool bundle not found: {slug_clean}")))?;
        let revisions = self.list_tool_bundle_revisions_raw(slug_clean)?;
        let target_revision_id = match revision_no {
            Some(rev_no) => {
                let rev = revisions
                    .iter()
                    .find(|r| r.revision_no == rev_no)
                    .ok_or_else(|| {
                        VaultError::NotFound(format!(
                            "Revision {rev_no} not found for tool bundle '{slug_clean}'"
                        ))
                    })?;
                Some(rev.id.clone())
            }
            None => bundle.current_revision_id.clone(),
        };
        let files = match target_revision_id {
            Some(ref rev_id) => self.list_tool_bundle_files_raw(rev_id)?,
            None => Vec::new(),
        };
        Ok(ToolBundleDetail {
            bundle,
            files,
            revisions,
        })
    }

    pub fn upsert_tool_bundle_revision(
        &self,
        input: UpsertToolBundleRevisionInput,
    ) -> VaultResult<ToolBundleDetail> {
        let slug = input.slug.trim();
        if !is_valid_tool_slug(slug) {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid tool bundle slug '{slug}': must be 1..=64 ASCII chars matching ^[a-z0-9][a-z0-9._-]*$ with no '..'"
            )));
        }
        let kind = input.kind.trim();
        if !is_valid_tool_kind(kind) {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid tool bundle kind '{kind}': expected one of {}",
                TOOL_BUNDLE_KINDS.join(", ")
            )));
        }
        let name = input.name.trim();
        if name.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Tool bundle name must not be empty".to_string(),
            ));
        }
        let target_app = input.target_app.trim();
        if target_app.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Tool bundle target_app must not be empty".to_string(),
            ));
        }

        let target_version = input.target_version.trim();
        let description = input.description.trim();
        let changelog = input.changelog.trim();
        let source_node = input.source_node.trim();
        let default_install_subdir_raw = input.default_install_subdir.trim();
        let default_install_subdir =
            if default_install_subdir_raw.is_empty() || default_install_subdir_raw == "." {
                String::new()
            } else {
                if default_install_subdir_raw.contains('\0') {
                    return Err(VaultError::PathViolation(
                        "NUL byte not allowed in default_install_subdir".to_string(),
                    ));
                }
                normalize_rel_path(default_install_subdir_raw)?
            };

        // Validate, normalize, and deduplicate every file entry before starting transaction.
        let mut seen_paths = HashSet::with_capacity(input.files.len());
        let mut prepared: Vec<ToolBundleFileEntry> = Vec::with_capacity(input.files.len());
        let mut total_bytes: u64 = 0;

        for f in input.files {
            if f.rel_path.contains('\0') {
                return Err(VaultError::PathViolation(format!(
                    "NUL byte not allowed in rel_path for tool bundle '{slug}'"
                )));
            }
            let rel_path = normalize_rel_path(&f.rel_path)?;
            if !seen_paths.insert(rel_path.clone()) {
                return Err(VaultError::InvalidArgument(format!(
                    "Duplicate rel_path in tool bundle '{slug}': {rel_path}"
                )));
            }
            let blake3_hash = f.blake3_hash.trim().to_ascii_lowercase();
            if !is_valid_blake3_hex(&blake3_hash) {
                return Err(VaultError::InvalidArgument(format!(
                    "Invalid blake3 hash for '{rel_path}': expected 64 hex characters"
                )));
            }
            let _ = i64::try_from(f.raw_size).map_err(|_| {
                VaultError::InvalidArgument(format!("raw_size exceeds i64 range for '{rel_path}'"))
            })?;
            total_bytes = total_bytes.checked_add(f.raw_size).ok_or_else(|| {
                VaultError::InvalidArgument("Tool bundle total_bytes overflow".to_string())
            })?;
            prepared.push(ToolBundleFileEntry {
                rel_path,
                blake3_hash,
                raw_size: f.raw_size,
                is_executable: f.is_executable,
            });
        }
        let total_bytes_i64 = i64::try_from(total_bytes).map_err(|_| {
            VaultError::InvalidArgument("Tool bundle total_bytes exceeds i64 range".to_string())
        })?;
        prepared.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

        let hash_inputs: Vec<(String, String, u64)> = prepared
            .iter()
            .map(|f| (f.rel_path.clone(), f.blake3_hash.clone(), f.raw_size))
            .collect();
        let content_hash = compute_tool_bundle_content_hash(&hash_inputs);
        let file_count = prepared.len() as u64;

        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            // Re-verify blob existence and exact raw_size inside BEGIN IMMEDIATE to prevent
            // TOCTOU races with GC/sweep and reject spoofed manifest sizes.
            for f in &prepared {
                let blob = self
                    .get_blob(&f.blake3_hash)?
                    .ok_or_else(|| VaultError::BlobMissing {
                        path: PathBuf::from(format!("blobs/{}", f.blake3_hash)),
                        hash: f.blake3_hash.clone(),
                    })?;
                if blob.raw_size != f.raw_size {
                    return Err(VaultError::InvalidArgument(format!(
                        "raw_size mismatch for '{}' ({}): manifest declared {}, blob has {}",
                        f.rel_path, f.blake3_hash, f.raw_size, blob.raw_size
                    )));
                }
            }

            let existing = self.get_tool_bundle_summary_raw(slug, true)?;
            let active_rev_no = existing
                .as_ref()
                .filter(|b| b.deleted_at.is_none())
                .map(|b| b.current_revision_no)
                .unwrap_or(0);

            if let Some(expected) = input.expected_revision_no {
                if expected != active_rev_no {
                    let actual_hash = existing
                        .as_ref()
                        .filter(|b| b.deleted_at.is_none())
                        .map(|b| b.content_hash.as_str())
                        .unwrap_or("");
                    return Err(VaultError::Conflict(format!(
                        "TOOL_BUNDLE_CONFLICT:{slug}:{active_rev_no}:{actual_hash}: expected revision {expected}, actual {active_rev_no}"
                    )));
                }
            }

            let metadata_value = input.metadata.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .map(|b| b.metadata.clone())
                    .unwrap_or_else(|| serde_json::json!({}))
            });
            let metadata_json = serde_json::to_string(&metadata_value)?;
            let now = Utc::now().to_rfc3339();

            // If active bundle already has the exact same content hash and file entries
            // (including is_executable), update metadata in place without creating a redundant revision.
            if let Some(ref cur) = existing {
                if cur.deleted_at.is_none() && cur.content_hash == content_hash {
                    if let Some(ref rev_id) = cur.current_revision_id {
                        let cur_files = self.list_tool_bundle_files_raw(rev_id)?;
                        let same_files = cur_files.len() == prepared.len()
                            && cur_files.iter().zip(prepared.iter()).all(|(a, b)| {
                                a.rel_path == b.rel_path
                                    && a.blake3_hash == b.blake3_hash
                                    && a.raw_size == b.raw_size
                                    && a.is_executable == b.is_executable
                            });
                        if same_files {
                            conn.execute(
                                "UPDATE tool_bundles
                                 SET name = ?1,
                                     kind = ?2,
                                     target_app = ?3,
                                     target_version = ?4,
                                     description = ?5,
                                     source_node = ?6,
                                     default_install_subdir = ?7,
                                     metadata_json = ?8,
                                     updated_at = ?9
                                 WHERE slug = ?10",
                                params![
                                    name,
                                    kind,
                                    target_app,
                                    target_version,
                                    description,
                                    source_node,
                                    default_install_subdir,
                                    metadata_json,
                                    now,
                                    slug,
                                ],
                            )?;
                            return Ok(());
                        }
                    }
                }
            }

            let next_rev_no = existing
                .as_ref()
                .map(|b| b.current_revision_no)
                .unwrap_or(0)
                + 1;
            let parent_revision_id = existing
                .as_ref()
                .and_then(|b| b.current_revision_id.clone());
            let created_at = existing
                .as_ref()
                .map(|b| b.created_at.clone())
                .unwrap_or_else(|| now.clone());
            let rev_id = Uuid::new_v4().to_string();

            conn.execute(
                "INSERT INTO tool_bundle_revisions (
                    id, bundle_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    rev_id,
                    slug,
                    next_rev_no as i64,
                    parent_revision_id,
                    content_hash,
                    changelog,
                    source_node,
                    file_count as i64,
                    total_bytes_i64,
                    now,
                ],
            )?;

            for f in &prepared {
                conn.execute(
                    "INSERT INTO tool_bundle_files (
                        revision_id, rel_path, blake3_hash, raw_size, is_executable
                     ) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        rev_id,
                        f.rel_path,
                        f.blake3_hash,
                        f.raw_size as i64,
                        if f.is_executable { 1 } else { 0 },
                    ],
                )?;
            }

            conn.execute(
                "INSERT INTO tool_bundles (
                    slug, name, kind, target_app, target_version, description,
                    current_revision_id, current_revision_no, content_hash,
                    file_count, total_bytes, source_node, default_install_subdir,
                    metadata_json, created_at, updated_at, deleted_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL)
                 ON CONFLICT(slug) DO UPDATE SET
                    name = excluded.name,
                    kind = excluded.kind,
                    target_app = excluded.target_app,
                    target_version = excluded.target_version,
                    description = excluded.description,
                    current_revision_id = excluded.current_revision_id,
                    current_revision_no = excluded.current_revision_no,
                    content_hash = excluded.content_hash,
                    file_count = excluded.file_count,
                    total_bytes = excluded.total_bytes,
                    source_node = excluded.source_node,
                    default_install_subdir = excluded.default_install_subdir,
                    metadata_json = excluded.metadata_json,
                    updated_at = excluded.updated_at,
                    deleted_at = NULL",
                params![
                    slug,
                    name,
                    kind,
                    target_app,
                    target_version,
                    description,
                    rev_id,
                    next_rev_no as i64,
                    content_hash,
                    file_count as i64,
                    total_bytes_i64,
                    source_node,
                    default_install_subdir,
                    metadata_json,
                    created_at,
                    now,
                ],
            )?;

            let _ = self.recompute_blob_ref_counts()?;
            Ok(())
        })();

        if let Err(err) = tx_res {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
        conn.execute_batch("COMMIT")?;

        self.get_tool_bundle(slug, None, false)
    }

    pub fn delete_tool_bundle(&self, slug: &str) -> VaultResult<bool> {
        let slug_clean = slug.trim();
        if slug_clean.is_empty() {
            return Ok(false);
        }
        let conn = self.connection();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<bool> = (|| {
            conn.execute(
                "DELETE FROM tool_bundle_files
                 WHERE revision_id IN (
                     SELECT id FROM tool_bundle_revisions WHERE bundle_slug = ?1
                 )",
                params![slug_clean],
            )?;
            conn.execute(
                "DELETE FROM tool_bundle_revisions WHERE bundle_slug = ?1",
                params![slug_clean],
            )?;
            let affected = conn.execute(
                "DELETE FROM tool_bundles WHERE slug = ?1",
                params![slug_clean],
            )?;
            if affected > 0 {
                let _ = self.recompute_blob_ref_counts()?;
            }
            Ok(affected > 0)
        })();

        match tx_res {
            Ok(deleted) => {
                conn.execute_batch("COMMIT")?;
                Ok(deleted)
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn list_tool_bundle_referenced_hashes(&self) -> VaultResult<HashSet<String>> {
        let mut stmt = self
            .connection()
            .prepare("SELECT DISTINCT blake3_hash FROM tool_bundle_files")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for r in rows {
            let h = r?.trim().to_ascii_lowercase();
            if !h.is_empty() {
                set.insert(h);
            }
        }
        Ok(set)
    }
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultEngine;
    use tempfile::tempdir;

    fn stage_blob(engine: &VaultEngine, bytes: &[u8], hint: &str) -> (String, u64) {
        let stored = engine.cas().put_bytes(bytes, Some(hint)).unwrap();
        engine
            .db()
            .ensure_blob_present(
                &stored.blake3_hash,
                stored.raw_size,
                stored.stored_size,
                stored.compression,
            )
            .unwrap();
        (stored.blake3_hash, stored.raw_size)
    }

    #[test]
    fn slug_kind_path_and_missing_blob_validation() {
        assert!(is_valid_tool_slug("a"));
        assert!(is_valid_tool_slug("pmxeditor-0.2.7_full"));
        assert!(is_valid_tool_slug("blender-5.3-addons"));
        assert!(is_valid_tool_slug(&"a".repeat(64)));

        assert!(!is_valid_tool_slug(""));
        assert!(!is_valid_tool_slug(&"a".repeat(65)));
        assert!(!is_valid_tool_slug("-bad"));
        assert!(!is_valid_tool_slug(".bad"));
        assert!(!is_valid_tool_slug("_bad"));
        assert!(!is_valid_tool_slug("Upper"));
        assert!(!is_valid_tool_slug("a..b"));
        assert!(!is_valid_tool_slug("foo."));
        assert!(!is_valid_tool_slug("a."));
        assert!(!is_valid_tool_slug("a/b"));
        assert!(!is_valid_tool_slug("a b"));

        assert!(is_valid_tool_kind("pmxeditor_full"));
        assert!(is_valid_tool_kind("pmxeditor_plugins"));
        assert!(is_valid_tool_kind("blender_addons"));
        assert!(is_valid_tool_kind("custom_tool"));
        assert!(!is_valid_tool_kind("pmxeditor"));
        assert!(!is_valid_tool_kind(""));

        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();
        let (h1, s1) = stage_blob(&engine, b"print('hi')", "addon.py");

        // Invalid slug
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "bad..slug".into(),
                name: "Bad".into(),
                kind: "custom_tool".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Invalid kind
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Bad kind".into(),
                kind: "unknown".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Empty name
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "   ".into(),
                kind: "custom_tool".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Path traversal rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Traversal".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "../evil.py".into(),
                    blake3_hash: h1.clone(),
                    raw_size: s1,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::PathViolation(_)));

        // Empty rel_path rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Empty path".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "".into(),
                    blake3_hash: h1.clone(),
                    raw_size: s1,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Duplicate normalized rel_path rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Dup path".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![
                    ToolBundleFileRefInput {
                        rel_path: "scripts/./addon.py".into(),
                        blake3_hash: h1.clone(),
                        raw_size: s1,
                        is_executable: false,
                    },
                    ToolBundleFileRefInput {
                        rel_path: "scripts\\addon.py".into(),
                        blake3_hash: h1.clone(),
                        raw_size: s1,
                        is_executable: false,
                    },
                ],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Invalid hash format rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Bad hash".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "scripts/addon.py".into(),
                    blake3_hash: "not-a-hash".into(),
                    raw_size: s1,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));

        // Missing blob rejected with VaultError::BlobMissing
        let missing_hash = "0".repeat(64);
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Missing blob".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "scripts/addon.py".into(),
                    blake3_hash: missing_hash.clone(),
                    raw_size: 42,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::BlobMissing { hash, .. } if hash == missing_hash));

        // NUL byte in rel_path rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "NUL rel path".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "scripts/ad\0don.py".into(),
                    blake3_hash: h1.clone(),
                    raw_size: s1,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::PathViolation(_)));

        // default_install_subdir traversal / absolute / NUL byte rejected
        for bad_subdir in ["../../outside", "/etc", "C:\\Windows", "sub\0dir"] {
            let err = engine
                .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                    slug: "valid-slug".into(),
                    name: "Bad subdir".into(),
                    kind: "blender_addons".into(),
                    target_app: "blender".into(),
                    target_version: String::new(),
                    description: String::new(),
                    changelog: String::new(),
                    source_node: String::new(),
                    default_install_subdir: bad_subdir.into(),
                    metadata: None,
                    expected_revision_no: None,
                    files: vec![],
                })
                .unwrap_err();
            assert!(
                matches!(err, VaultError::PathViolation(_)),
                "expected PathViolation for default_install_subdir={bad_subdir:?}, got {err:?}"
            );
        }

        // Valid default_install_subdir="." normalizes to "" and "scripts\\addons" normalizes to "scripts/addons"
        let dot_bundle = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "subdir-dot".into(),
                name: "Dot subdir".into(),
                kind: "custom_tool".into(),
                target_app: "custom".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: ".".into(),
                metadata: None,
                expected_revision_no: None,
                files: vec![],
            })
            .unwrap();
        assert_eq!(dot_bundle.bundle.default_install_subdir, "");

        let norm_bundle = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "subdir-norm".into(),
                name: "Norm subdir".into(),
                kind: "custom_tool".into(),
                target_app: "custom".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: "scripts\\addons".into(),
                metadata: None,
                expected_revision_no: None,
                files: vec![],
            })
            .unwrap();
        assert_eq!(norm_bundle.bundle.default_install_subdir, "scripts/addons");

        // Spoofed/mismatched raw_size rejected
        let err = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "valid-slug".into(),
                name: "Size mismatch".into(),
                kind: "blender_addons".into(),
                target_app: "blender".into(),
                target_version: String::new(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "scripts/addon.py".into(),
                    blake3_hash: h1,
                    raw_size: s1 + 999,
                    is_executable: false,
                }],
            })
            .unwrap_err();
        assert!(matches!(err, VaultError::InvalidArgument(_)));
    }

    #[test]
    fn recompute_blob_ref_counts_preserves_skill_only_blob() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let body = "# Skill RefCount Test\nMust retain ref_count >= 1.";
        let pushed = engine
            .upsert_skill_revision(crate::skills_hub::UpsertSkillRevisionInput {
                slug: "refcount-skill".into(),
                scope: Some("global".into()),
                name: Some("RefCount Skill".into()),
                description: None,
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![crate::skills_hub::SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(body.into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(pushed.status, crate::skills_hub::SkillPushStatus::Pushed);

        let skill_detail = engine.get_skill_detail("refcount-skill", false).unwrap();
        let skill_hash = skill_detail.files[0].blake3_hash.clone();

        let unreferenced = engine.db().recompute_blob_ref_counts().unwrap();
        assert!(unreferenced.iter().all(|b| b.blake3_hash != skill_hash));
        assert!(engine.db().get_blob(&skill_hash).unwrap().unwrap().ref_count >= 1);
    }

    #[test]
    fn upsert_revisions_deterministic_hash_optimistic_lock_and_history_fetch() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let (ha, sa) = stage_blob(&engine, b"plugin-a-v1", "a.dll");
        let (hb, sb) = stage_blob(&engine, b"plugin-b-v1", "b.dll");
        let (ha2, sa2) = stage_blob(&engine, b"plugin-a-v2", "a.dll");

        let expected_v1_hash = compute_tool_bundle_content_hash(&[
            ("b.dll".into(), hb.clone(), sb),
            ("_plugin/a.dll".into(), ha.clone(), sa),
        ]);

        // v1 inserted in unsorted order
        let v1 = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "pmxeditor-plugins".into(),
                name: "PE 插件配置".into(),
                kind: "pmxeditor_plugins".into(),
                target_app: "pmxeditor".into(),
                target_version: "0.2.7".into(),
                description: "v1 plugins".into(),
                changelog: "initial pack".into(),
                source_node: "win-ws-1".into(),
                default_install_subdir: "".into(),
                metadata: Some(serde_json::json!({ "pluginCount": 2 })),
                expected_revision_no: Some(0),
                files: vec![
                    ToolBundleFileRefInput {
                        rel_path: "b.dll".into(),
                        blake3_hash: hb.clone(),
                        raw_size: sb,
                        is_executable: false,
                    },
                    ToolBundleFileRefInput {
                        rel_path: "_plugin\\a.dll".into(),
                        blake3_hash: ha.clone(),
                        raw_size: sa,
                        is_executable: true,
                    },
                ],
            })
            .unwrap();

        assert_eq!(v1.bundle.current_revision_no, 1);
        assert_eq!(v1.bundle.content_hash, expected_v1_hash);
        assert_eq!(v1.bundle.file_count, 2);
        assert_eq!(v1.bundle.total_bytes, sa + sb);
        assert_eq!(v1.files.len(), 2);
        assert_eq!(v1.files[0].rel_path, "_plugin/a.dll");
        assert!(v1.files[0].is_executable);
        assert_eq!(v1.files[1].rel_path, "b.dll");
        assert_eq!(v1.revisions.len(), 1);
        assert!(v1.revisions[0].parent_revision_id.is_none());

        // Same content & files updates metadata in place without creating revision 2
        let v1_meta = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "pmxeditor-plugins".into(),
                name: "PE 插件配置 (已更新描述)".into(),
                kind: "pmxeditor_plugins".into(),
                target_app: "pmxeditor".into(),
                target_version: "0.2.7.3".into(),
                description: "updated metadata".into(),
                changelog: "no file changes".into(),
                source_node: "win-ws-1".into(),
                default_install_subdir: "".into(),
                metadata: None,
                expected_revision_no: Some(1),
                files: vec![
                    ToolBundleFileRefInput {
                        rel_path: "_plugin/a.dll".into(),
                        blake3_hash: ha.clone(),
                        raw_size: sa,
                        is_executable: true,
                    },
                    ToolBundleFileRefInput {
                        rel_path: "b.dll".into(),
                        blake3_hash: hb.clone(),
                        raw_size: sb,
                        is_executable: false,
                    },
                ],
            })
            .unwrap();
        assert_eq!(v1_meta.bundle.current_revision_no, 1);
        assert_eq!(v1_meta.bundle.name, "PE 插件配置 (已更新描述)");
        assert_eq!(
            v1_meta.bundle.metadata,
            serde_json::json!({ "pluginCount": 2 })
        );

        // Stale expected_revision_no rejected
        let conflict = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "pmxeditor-plugins".into(),
                name: "Stale".into(),
                kind: "pmxeditor_plugins".into(),
                target_app: "pmxeditor".into(),
                target_version: "0.2.7.3".into(),
                description: String::new(),
                changelog: String::new(),
                source_node: String::new(),
                default_install_subdir: String::new(),
                metadata: None,
                expected_revision_no: Some(0),
                files: vec![],
            })
            .unwrap_err();
        assert!(matches!(conflict, VaultError::Conflict(_)));

        // v2 with updated plugin a
        let v2 = engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "pmxeditor-plugins".into(),
                name: "PE 插件配置 v2".into(),
                kind: "pmxeditor_plugins".into(),
                target_app: "pmxeditor".into(),
                target_version: "0.2.7.3".into(),
                description: "v2 plugins".into(),
                changelog: "upgrade a.dll".into(),
                source_node: "win-ws-2".into(),
                default_install_subdir: "".into(),
                metadata: Some(serde_json::json!({ "pluginCount": 2, "rev": 2 })),
                expected_revision_no: Some(1),
                files: vec![
                    ToolBundleFileRefInput {
                        rel_path: "_plugin/a.dll".into(),
                        blake3_hash: ha2.clone(),
                        raw_size: sa2,
                        is_executable: true,
                    },
                    ToolBundleFileRefInput {
                        rel_path: "b.dll".into(),
                        blake3_hash: hb.clone(),
                        raw_size: sb,
                        is_executable: false,
                    },
                ],
            })
            .unwrap();
        assert_eq!(v2.bundle.current_revision_no, 2);
        assert_eq!(v2.revisions.len(), 2);
        assert_eq!(v2.revisions[0].revision_no, 2);
        assert_eq!(
            v2.revisions[0].parent_revision_id.as_deref(),
            v1.bundle.current_revision_id.as_deref()
        );
        assert_ne!(v2.bundle.content_hash, v1.bundle.content_hash);

        // Historical revision 1 fetch
        let hist = engine
            .get_tool_bundle("pmxeditor-plugins", Some(1), false)
            .unwrap();
        assert_eq!(hist.files.len(), 2);
        assert_eq!(hist.files[0].blake3_hash, ha);
        assert_eq!(hist.files[1].blake3_hash, hb);

        // Kind filter
        assert_eq!(
            engine
                .list_tool_bundles(Some("pmxeditor_plugins"), false)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            engine
                .list_tool_bundles(Some("blender_addons"), false)
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn tool_bundle_blobs_are_protected_from_refcount_gc_sweep_and_lru_eviction() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let payload = b"unique-pmx-agent-binary-protected-from-gc".to_vec();
        let (hash, size) = stage_blob(&engine, &payload, "PmxAgent.dll");
        engine.touch_blob_lru(&hash, Some(false)).unwrap();

        // Attach blob ONLY to tool_bundle_files
        engine
            .upsert_tool_bundle_revision(UpsertToolBundleRevisionInput {
                slug: "pmxeditor-full".into(),
                name: "PmxEditor 完整套件".into(),
                kind: "pmxeditor_full".into(),
                target_app: "pmxeditor".into(),
                target_version: "0.2.7.3".into(),
                description: "full suite".into(),
                changelog: "initial".into(),
                source_node: "nas-1".into(),
                default_install_subdir: "".into(),
                metadata: None,
                expected_revision_no: None,
                files: vec![ToolBundleFileRefInput {
                    rel_path: "_plugin/PmxAgent.dll".into(),
                    blake3_hash: hash.clone(),
                    raw_size: size,
                    is_executable: false,
                }],
            })
            .unwrap();

        // 1. recompute_blob_ref_counts counts tool_bundle_files
        let unreferenced = engine.db().recompute_blob_ref_counts().unwrap();
        assert!(unreferenced.iter().all(|b| b.blake3_hash != hash));
        assert_eq!(engine.db().get_blob(&hash).unwrap().unwrap().ref_count, 1);

        // 2. delete_blob_record_if_unreferenced refuses to delete
        assert!(!engine.delete_blob_record_if_unreferenced(&hash).unwrap());

        // 3. Edge Mirror LRU eviction excludes tool bundle blob
        let evictable = engine
            .list_evictable_blobs_lru("edge-node", &[], &[])
            .unwrap();
        assert!(evictable.iter().all(|e| e.blake3_hash != hash));

        // 4. Root-tracing GC preserves blob & reports protection reason
        let gc = engine.gc_v2_with_pins(false, &HashSet::new()).unwrap();
        assert!(
            gc.retained_reasons
                .iter()
                .any(|r| r.contains("工具与插件包保护")),
            "expected tool bundle GC protection reason, got {:?}",
            gc.retained_reasons
        );
        assert!(engine.db().get_blob(&hash).unwrap().is_some());
        assert_eq!(engine.cas().read_blob_bytes(&hash, None).unwrap(), payload);

        // 5. sweep_unreferenced_storage preserves blob
        let sweep = engine.sweep_unreferenced_storage().unwrap();
        assert_eq!(sweep.removed_blobs, 0);
        assert!(engine.db().get_blob(&hash).unwrap().is_some());
        assert_eq!(engine.cas().read_blob_bytes(&hash, None).unwrap(), payload);

        // 6. Delete tool bundle -> blob becomes unreferenced cleanly
        assert!(engine.delete_tool_bundle("pmxeditor-full").unwrap());
        assert!(!engine.delete_tool_bundle("pmxeditor-full").unwrap());
        assert_eq!(engine.db().get_blob(&hash).unwrap().unwrap().ref_count, 0);
        assert!(engine
            .list_tool_bundle_referenced_hashes()
            .unwrap()
            .is_empty());

        let sweep_after = engine.sweep_unreferenced_storage().unwrap();
        assert_eq!(sweep_after.removed_blobs, 1);
        assert!(engine.db().get_blob(&hash).unwrap().is_none());
    }
}
