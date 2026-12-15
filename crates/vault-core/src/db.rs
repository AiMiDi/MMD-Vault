use crate::error::{VaultError, VaultResult};
use crate::models::{
    AppSettings, BlobRecord, Character, CharacterNode, CompressionKind, FileRole, FileRoleCounts,
    LibraryTree, PmxQuickStats, Skin, SkinNode, SourceType, TestRun, Variant, VariantSummary,
    VaultStats, Version, VersionFile,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

pub struct VaultDb {
    conn: Connection,
}

impl VaultDb {
    /// Opens or creates the SQLite database at `db_path` with SMB-safe journal mode,
    /// foreign keys ON, and busy_timeout = 10000ms.
    pub fn open(db_path: &Path) -> VaultResult<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        let db = Self { conn };
        let journal = resolve_sqlite_journal_mode(Some(db_path));
        db.configure_and_migrate(journal)?;
        Ok(db)
    }

    /// Opens an in-memory SQLite database (primarily for unit tests).
    pub fn open_in_memory() -> VaultResult<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.configure_and_migrate("MEMORY")?;
        Ok(db)
    }

    pub fn journal_mode(&self) -> VaultResult<String> {
        let mode: String = self
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        Ok(mode)
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    fn configure_and_migrate(&self, journal_mode: &str) -> VaultResult<()> {
        let pragmas = format!(
            "
            PRAGMA journal_mode = {journal_mode};
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 10000;
            "
        );
        self.conn.execute_batch(&pragmas)?;

        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS characters (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                sort_order INTEGER NOT NULL DEFAULT 0,
                notes TEXT NOT NULL DEFAULT '',
                cover_path TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS skins (
                id TEXT PRIMARY KEY,
                character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                sort_order INTEGER NOT NULL DEFAULT 0,
                UNIQUE(character_id, name)
            );

            CREATE TABLE IF NOT EXISTS variants (
                id TEXT PRIMARY KEY,
                skin_id TEXT NOT NULL REFERENCES skins(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                work_dir TEXT NOT NULL,
                active_version_id TEXT,
                thumbnail_path TEXT,
                tags_json TEXT NOT NULL DEFAULT '[]',
                pmx_stats_json TEXT,
                file_counts_json TEXT NOT NULL DEFAULT '{}',
                savepoints_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(skin_id, name)
            );

            CREATE INDEX IF NOT EXISTS idx_variants_skin_id ON variants(skin_id);
            CREATE INDEX IF NOT EXISTS idx_variants_work_dir ON variants(work_dir);

            CREATE TABLE IF NOT EXISTS blobs (
                blake3_hash TEXT PRIMARY KEY,
                raw_size INTEGER NOT NULL,
                stored_size INTEGER NOT NULL,
                compression TEXT NOT NULL,
                ref_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS versions (
                id TEXT PRIMARY KEY,
                variant_id TEXT NOT NULL REFERENCES variants(id) ON DELETE CASCADE,
                parent_version_id TEXT REFERENCES versions(id) ON DELETE SET NULL,
                branch_name TEXT NOT NULL DEFAULT 'main',
                version_label TEXT NOT NULL,
                message TEXT NOT NULL DEFAULT '',
                is_release INTEGER NOT NULL DEFAULT 0,
                source_type TEXT NOT NULL DEFAULT 'snapshot',
                source_ref TEXT,
                thumbnail_path TEXT,
                total_raw_size INTEGER NOT NULL DEFAULT 0,
                total_stored_size INTEGER NOT NULL DEFAULT 0,
                file_count INTEGER NOT NULL DEFAULT 0,
                pmx_stats_json TEXT,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_versions_variant_id ON versions(variant_id);
            CREATE INDEX IF NOT EXISTS idx_versions_branch ON versions(variant_id, branch_name);
            CREATE INDEX IF NOT EXISTS idx_versions_source_ref ON versions(variant_id, source_type, source_ref);

            CREATE TABLE IF NOT EXISTS version_files (
                id TEXT PRIMARY KEY,
                version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                abs_source_path TEXT NOT NULL DEFAULT '',
                role TEXT NOT NULL,
                blake3_hash TEXT NOT NULL REFERENCES blobs(blake3_hash),
                raw_size INTEGER NOT NULL,
                stored_size INTEGER NOT NULL,
                mtime INTEGER NOT NULL DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_version_files_version_id ON version_files(version_id);
            CREATE INDEX IF NOT EXISTS idx_version_files_hash ON version_files(blake3_hash);

            CREATE TABLE IF NOT EXISTS vault_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS test_runs (
                id TEXT PRIMARY KEY,
                version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                kind TEXT NOT NULL,
                status TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                metrics_json TEXT,
                artifact_path TEXT,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_test_runs_version_id ON test_runs(version_id);
            ",
        )?;

        Ok(())
    }

    // -------------------------------------------------------------------------
    // Characters / Skins / Variants
    // -------------------------------------------------------------------------

    pub fn upsert_character(
        &self,
        name: &str,
        sort_order: Option<i64>,
        notes: Option<&str>,
        cover_path: Option<&str>,
    ) -> VaultResult<Character> {
        let now = Utc::now().to_rfc3339();
        let existing: Option<Character> = self
            .conn
            .query_row(
                "SELECT id, name, sort_order, notes, cover_path, created_at, updated_at FROM characters WHERE name = ?1",
                params![name],
                Self::map_character,
            )
            .optional()?;

        if let Some(mut ch) = existing {
            let new_sort = sort_order.unwrap_or(ch.sort_order);
            let new_notes = notes.unwrap_or(&ch.notes).to_string();
            let new_cover = cover_path.map(|s| s.to_string()).or(ch.cover_path.clone());
            self.conn.execute(
                "UPDATE characters SET sort_order = ?1, notes = ?2, cover_path = ?3, updated_at = ?4 WHERE id = ?5",
                params![new_sort, new_notes, new_cover, now, ch.id],
            )?;
            ch.sort_order = new_sort;
            ch.notes = new_notes;
            ch.cover_path = new_cover;
            ch.updated_at = now;
            return Ok(ch);
        }

        let id = Uuid::new_v4().to_string();
        let sort = sort_order.unwrap_or(0);
        let notes_str = notes.unwrap_or("").to_string();
        let cover = cover_path.map(|s| s.to_string());
        self.conn.execute(
            "INSERT INTO characters (id, name, sort_order, notes, cover_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, name, sort, notes_str, cover, now, now],
        )?;

        Ok(Character {
            id,
            name: name.to_string(),
            sort_order: sort,
            notes: notes_str,
            cover_path: cover,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn upsert_skin(
        &self,
        character_id: &str,
        name: &str,
        description: Option<&str>,
        sort_order: Option<i64>,
    ) -> VaultResult<Skin> {
        let existing: Option<Skin> = self
            .conn
            .query_row(
                "SELECT id, character_id, name, description, sort_order FROM skins WHERE character_id = ?1 AND name = ?2",
                params![character_id, name],
                Self::map_skin,
            )
            .optional()?;

        if let Some(mut sk) = existing {
            let new_desc = description.unwrap_or(&sk.description).to_string();
            let new_sort = sort_order.unwrap_or(sk.sort_order);
            self.conn.execute(
                "UPDATE skins SET description = ?1, sort_order = ?2 WHERE id = ?3",
                params![new_desc, new_sort, sk.id],
            )?;
            sk.description = new_desc;
            sk.sort_order = new_sort;
            return Ok(sk);
        }

        let id = Uuid::new_v4().to_string();
        let desc = description.unwrap_or("").to_string();
        let sort = sort_order.unwrap_or(0);
        self.conn.execute(
            "INSERT INTO skins (id, character_id, name, description, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, character_id, name, desc, sort],
        )?;

        Ok(Skin {
            id,
            character_id: character_id.to_string(),
            name: name.to_string(),
            description: desc,
            sort_order: sort,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_variant(
        &self,
        skin_id: &str,
        name: &str,
        work_dir: &str,
        thumbnail_path: Option<&str>,
        tags: Option<&[String]>,
        pmx_stats: Option<&PmxQuickStats>,
        file_counts: Option<&FileRoleCounts>,
        savepoints_count: Option<u64>,
    ) -> VaultResult<Variant> {
        let now = Utc::now().to_rfc3339();
        // Match first by work_dir, then by (skin_id, name) so re-categorized folders keep version history intact.
        let existing: Option<Variant> = self
            .conn
            .query_row(
                "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
                 FROM variants WHERE work_dir = ?1",
                params![work_dir],
                Self::map_variant,
            )
            .optional()?
            .or(self
                .conn
                .query_row(
                    "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
                     FROM variants WHERE skin_id = ?1 AND name = ?2",
                    params![skin_id, name],
                    Self::map_variant,
                )
                .optional()?);

        if let Some(mut v) = existing {
            let new_thumb = thumbnail_path
                .map(|s| s.to_string())
                .or(v.thumbnail_path.clone());
            let new_tags = tags.map(|t| t.to_vec()).unwrap_or_else(|| v.tags.clone());
            let new_pmx = pmx_stats.cloned().or(v.pmx_stats.clone());
            let new_counts = file_counts
                .cloned()
                .unwrap_or_else(|| v.file_counts.clone());
            let new_sp_count = savepoints_count.unwrap_or(v.savepoints_count);

            let tags_json = serde_json::to_string(&new_tags)?;
            let pmx_json = new_pmx
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            let counts_json = serde_json::to_string(&new_counts)?;

            self.conn.execute(
                "UPDATE variants
                 SET skin_id = ?1, name = ?2, work_dir = ?3, thumbnail_path = ?4,
                     tags_json = ?5, pmx_stats_json = ?6, file_counts_json = ?7,
                     savepoints_count = ?8, updated_at = ?9
                 WHERE id = ?10",
                params![
                    skin_id,
                    name,
                    work_dir,
                    new_thumb,
                    tags_json,
                    pmx_json,
                    counts_json,
                    new_sp_count as i64,
                    now,
                    v.id
                ],
            )?;

            v.skin_id = skin_id.to_string();
            v.name = name.to_string();
            v.work_dir = work_dir.to_string();
            v.thumbnail_path = new_thumb;
            v.tags = new_tags;
            v.pmx_stats = new_pmx;
            v.file_counts = new_counts;
            v.savepoints_count = new_sp_count;
            v.updated_at = now;
            return Ok(v);
        }

        let id = Uuid::new_v4().to_string();
        let tags_vec = tags.map(|t| t.to_vec()).unwrap_or_default();
        let counts = file_counts.cloned().unwrap_or_default();
        let sp_count = savepoints_count.unwrap_or(0);
        let tags_json = serde_json::to_string(&tags_vec)?;
        let pmx_json = pmx_stats.map(serde_json::to_string).transpose()?;
        let counts_json = serde_json::to_string(&counts)?;

        self.conn.execute(
            "INSERT INTO variants (id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                skin_id,
                name,
                work_dir,
                thumbnail_path,
                tags_json,
                pmx_json,
                counts_json,
                sp_count as i64,
                now,
                now
            ],
        )?;

        Ok(Variant {
            id,
            skin_id: skin_id.to_string(),
            name: name.to_string(),
            work_dir: work_dir.to_string(),
            active_version_id: None,
            thumbnail_path: thumbnail_path.map(|s| s.to_string()),
            tags: tags_vec,
            pmx_stats: pmx_stats.cloned(),
            file_counts: counts,
            savepoints_count: sp_count,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_variant(&self, variant_id: &str) -> VaultResult<Variant> {
        self.conn
            .query_row(
                "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
                 FROM variants WHERE id = ?1",
                params![variant_id],
                Self::map_variant,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Variant not found: {variant_id}")))
    }

    pub fn get_character_and_skin_for_variant(
        &self,
        variant_id: &str,
    ) -> VaultResult<(Character, Skin, Variant)> {
        let variant = self.get_variant(variant_id)?;
        let skin: Skin = self
            .conn
            .query_row(
                "SELECT id, character_id, name, description, sort_order FROM skins WHERE id = ?1",
                params![variant.skin_id],
                Self::map_skin,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Skin not found: {}", variant.skin_id)))?;
        let character: Character = self
            .conn
            .query_row(
                "SELECT id, name, sort_order, notes, cover_path, created_at, updated_at FROM characters WHERE id = ?1",
                params![skin.character_id],
                Self::map_character,
            )
            .optional()?
            .ok_or_else(|| {
                VaultError::NotFound(format!("Character not found: {}", skin.character_id))
            })?;
        Ok((character, skin, variant))
    }

    pub fn get_variant_summary(&self, variant_id: &str) -> VaultResult<VariantSummary> {
        let variant = self.get_variant(variant_id)?;
        let (character_id, character_name, skin_name): (String, String, String) = self
            .conn
            .query_row(
                "SELECT c.id, c.name, s.name
                 FROM skins s
                 JOIN characters c ON c.id = s.character_id
                 WHERE s.id = ?1",
                params![variant.skin_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
        self.build_variant_summary(variant, character_id, character_name, skin_name)
    }

    pub fn update_variant_active_version(
        &self,
        variant_id: &str,
        version_id: Option<&str>,
        pmx_stats: Option<&PmxQuickStats>,
        thumbnail_path: Option<&str>,
    ) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        let existing = self.get_variant(variant_id)?;
        let new_pmx = pmx_stats.cloned().or(existing.pmx_stats);
        let new_thumb = thumbnail_path
            .map(|s| s.to_string())
            .or(existing.thumbnail_path);
        let pmx_json = new_pmx.as_ref().map(serde_json::to_string).transpose()?;

        self.conn.execute(
            "UPDATE variants SET active_version_id = ?1, pmx_stats_json = ?2, thumbnail_path = ?3, updated_at = ?4 WHERE id = ?5",
            params![version_id, pmx_json, new_thumb, now, variant_id],
        )?;
        Ok(())
    }

    pub fn update_variant_thumbnail(&self, variant_id: &str, thumbnail_path: &str) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        let affected = self.conn.execute(
            "UPDATE variants SET thumbnail_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![thumbnail_path, now, variant_id],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Variant not found: {variant_id}"
            )));
        }
        Ok(())
    }

    pub fn list_variants(&self) -> VaultResult<Vec<Variant>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
             FROM variants ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], Self::map_variant)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Library Tree & Vault Stats
    // -------------------------------------------------------------------------

    pub fn get_library_tree(&self) -> VaultResult<LibraryTree> {
        let mut ch_stmt = self.conn.prepare(
            "SELECT id, name, sort_order, notes, cover_path, created_at, updated_at
             FROM characters ORDER BY sort_order ASC, name ASC",
        )?;
        let characters: Vec<Character> = ch_stmt
            .query_map([], Self::map_character)?
            .collect::<Result<_, _>>()?;

        let mut sk_stmt = self.conn.prepare(
            "SELECT id, character_id, name, description, sort_order
             FROM skins ORDER BY sort_order ASC, name ASC",
        )?;
        let skins: Vec<Skin> = sk_stmt
            .query_map([], Self::map_skin)?
            .collect::<Result<_, _>>()?;

        let mut v_stmt = self.conn.prepare(
            "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
             FROM variants ORDER BY updated_at DESC, name ASC",
        )?;
        let variants: Vec<Variant> = v_stmt
            .query_map([], Self::map_variant)?
            .collect::<Result<_, _>>()?;

        let mut variants_by_skin: HashMap<String, Vec<Variant>> = HashMap::new();
        for v in variants {
            variants_by_skin
                .entry(v.skin_id.clone())
                .or_default()
                .push(v);
        }

        let mut skins_by_char: HashMap<String, Vec<Skin>> = HashMap::new();
        for sk in skins {
            skins_by_char
                .entry(sk.character_id.clone())
                .or_default()
                .push(sk);
        }

        let mut character_nodes = Vec::with_capacity(characters.len());
        for ch in characters {
            let ch_skins = skins_by_char.remove(&ch.id).unwrap_or_default();
            let mut skin_nodes = Vec::with_capacity(ch_skins.len());
            for sk in ch_skins {
                let sk_variants = variants_by_skin.remove(&sk.id).unwrap_or_default();
                let mut variant_summaries = Vec::with_capacity(sk_variants.len());
                for v in sk_variants {
                    let summary = self.build_variant_summary(
                        v,
                        ch.id.clone(),
                        ch.name.clone(),
                        sk.name.clone(),
                    )?;
                    variant_summaries.push(summary);
                }
                skin_nodes.push(SkinNode {
                    id: sk.id,
                    character_id: sk.character_id,
                    name: sk.name,
                    description: sk.description,
                    sort_order: sk.sort_order,
                    variants: variant_summaries,
                });
            }
            character_nodes.push(CharacterNode {
                id: ch.id,
                name: ch.name,
                sort_order: ch.sort_order,
                notes: ch.notes,
                cover_path: ch.cover_path,
                created_at: ch.created_at,
                updated_at: ch.updated_at,
                skins: skin_nodes,
            });
        }

        let stats = self.get_vault_stats()?;
        Ok(LibraryTree {
            characters: character_nodes,
            stats,
        })
    }

    fn build_variant_summary(
        &self,
        v: Variant,
        character_id: String,
        character_name: String,
        skin_name: String,
    ) -> VaultResult<VariantSummary> {
        let (version_count, has_release_int): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(is_release), 0) FROM versions WHERE variant_id = ?1",
            params![v.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let active_info: Option<(String, bool, String)> = if let Some(ref active_id) = v.active_version_id {
            self.conn
                .query_row(
                    "SELECT version_label, is_release, message FROM versions WHERE id = ?1",
                    params![active_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? != 0,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?
        } else {
            self.conn
                .query_row(
                    "SELECT version_label, is_release, message FROM versions WHERE variant_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![v.id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? != 0,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?
        };

        let (current_version_label, is_release, latest_message) = match active_info {
            Some((label, rel, msg)) => (
                Some(label),
                rel,
                if msg.is_empty() { None } else { Some(msg) },
            ),
            None => (None, false, None),
        };

        Ok(VariantSummary {
            id: v.id,
            skin_id: v.skin_id,
            character_id,
            character_name,
            skin_name,
            name: v.name,
            work_dir: v.work_dir,
            active_version_id: v.active_version_id,
            current_version_label,
            is_release,
            has_release: has_release_int != 0,
            version_count: version_count.max(0) as u64,
            thumbnail_path: v.thumbnail_path,
            tags: v.tags,
            pmx_stats: v.pmx_stats,
            file_counts: v.file_counts,
            has_save_points: v.savepoints_count > 0,
            save_points_count: v.savepoints_count,
            latest_message,
            created_at: v.created_at,
            updated_at: v.updated_at,
        })
    }

    pub fn get_vault_stats(&self) -> VaultResult<VaultStats> {
        let (total_blobs, total_stored_bytes): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(stored_size), 0) FROM blobs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let total_logical_bytes: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(raw_size), 0) FROM version_files",
            [],
            |row| row.get(0),
        )?;

        let total_characters: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM characters", [], |row| row.get(0))?;
        let total_skins: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM skins", [], |row| row.get(0))?;
        let total_variants: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM variants", [], |row| row.get(0))?;
        let total_versions: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM versions", [], |row| row.get(0))?;

        let logical = total_logical_bytes.max(0) as u64;
        let stored = total_stored_bytes.max(0) as u64;
        let saved = logical.saturating_sub(stored);
        let dedup_ratio = if logical > 0 {
            saved as f64 / logical as f64
        } else {
            0.0
        };

        Ok(VaultStats {
            total_blobs: total_blobs.max(0) as u64,
            total_logical_bytes: logical,
            total_stored_bytes: stored,
            saved_bytes: saved,
            dedup_ratio,
            total_characters: total_characters.max(0) as u64,
            total_skins: total_skins.max(0) as u64,
            total_variants: total_variants.max(0) as u64,
            total_versions: total_versions.max(0) as u64,
        })
    }

    // -------------------------------------------------------------------------
    // Blobs
    // -------------------------------------------------------------------------

    pub fn get_blob(&self, hash: &str) -> VaultResult<Option<BlobRecord>> {
        self.conn
            .query_row(
                "SELECT blake3_hash, raw_size, stored_size, compression, ref_count, created_at
                 FROM blobs WHERE blake3_hash = ?1",
                params![hash],
                Self::map_blob,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_blobs(&self) -> VaultResult<Vec<BlobRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT blake3_hash, raw_size, stored_size, compression, ref_count, created_at FROM blobs",
        )?;
        let rows = stmt.query_map([], Self::map_blob)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Ensures a blob row exists in SQLite (with `ref_count = 0` if newly inserted).
    /// Returns `true` if the blob row already existed before this call.
    pub fn ensure_blob_present(
        &self,
        blake3_hash: &str,
        raw_size: u64,
        stored_size: u64,
        compression: CompressionKind,
    ) -> VaultResult<bool> {
        let existed = self.get_blob(blake3_hash)?.is_some();
        if !existed {
            let now = Utc::now().to_rfc3339();
            self.conn.execute(
                "INSERT OR IGNORE INTO blobs (blake3_hash, raw_size, stored_size, compression, ref_count, created_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                params![
                    blake3_hash,
                    raw_size as i64,
                    stored_size as i64,
                    compression.as_str(),
                    now
                ],
            )?;
        }
        Ok(existed)
    }

    /// Registers a blob if missing (returns `true` if newly inserted), and increments its `ref_count` by 1.
    pub fn record_blob_ref(
        &self,
        blake3_hash: &str,
        raw_size: u64,
        stored_size: u64,
        compression: CompressionKind,
    ) -> VaultResult<bool> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT ref_count FROM blobs WHERE blake3_hash = ?1",
                params![blake3_hash],
                |row| row.get(0),
            )
            .optional()?;

        if existing.is_some() {
            self.conn.execute(
                "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
                params![blake3_hash],
            )?;
            Ok(false)
        } else {
            let now = Utc::now().to_rfc3339();
            self.conn.execute(
                "INSERT INTO blobs (blake3_hash, raw_size, stored_size, compression, ref_count, created_at)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                params![
                    blake3_hash,
                    raw_size as i64,
                    stored_size as i64,
                    compression.as_str(),
                    now
                ],
            )?;
            Ok(true)
        }
    }

    /// Recomputes accurate `ref_count` for all blobs from `version_files` and returns unreferenced blobs.
    pub fn recompute_blob_ref_counts(&self) -> VaultResult<Vec<BlobRecord>> {
        self.conn.execute(
            "UPDATE blobs
             SET ref_count = (
                 SELECT COUNT(*) FROM version_files vf WHERE vf.blake3_hash = blobs.blake3_hash
             )",
            [],
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT blake3_hash, raw_size, stored_size, compression, ref_count, created_at
             FROM blobs WHERE ref_count <= 0",
        )?;
        let rows = stmt.query_map([], Self::map_blob)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn delete_blob_record(&self, blake3_hash: &str) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM blobs WHERE blake3_hash = ?1 AND ref_count <= 0",
            params![blake3_hash],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Versions & Version Files
    // -------------------------------------------------------------------------

    pub fn insert_version(&self, v: &Version) -> VaultResult<()> {
        let pmx_json = v.pmx_stats.as_ref().map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "INSERT INTO versions (
                id, variant_id, parent_version_id, branch_name, version_label, message,
                is_release, source_type, source_ref, thumbnail_path,
                total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                v.id,
                v.variant_id,
                v.parent_version_id,
                v.branch_name,
                v.version_label,
                v.message,
                if v.is_release { 1 } else { 0 },
                v.source_type.as_str(),
                v.source_ref,
                v.thumbnail_path,
                v.total_raw_size as i64,
                v.total_stored_size as i64,
                v.file_count as i64,
                pmx_json,
                v.created_at
            ],
        )?;
        Ok(())
    }

    pub fn insert_version_file(&self, vf: &VersionFile) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO version_files (
                id, version_id, rel_path, abs_source_path, role, blake3_hash, raw_size, stored_size, mtime
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                vf.id,
                vf.version_id,
                vf.rel_path,
                vf.abs_source_path,
                vf.role.as_str(),
                vf.blake3_hash,
                vf.raw_size as i64,
                vf.stored_size as i64,
                vf.mtime
            ],
        )?;
        Ok(())
    }

    pub fn get_version(&self, version_id: &str) -> VaultResult<Version> {
        self.conn
            .query_row(
                "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                        is_release, source_type, source_ref, thumbnail_path,
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at
                 FROM versions WHERE id = ?1",
                params![version_id],
                Self::map_version,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Version not found: {version_id}")))
    }

    pub fn list_versions(&self, variant_id: &str) -> VaultResult<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                    is_release, source_type, source_ref, thumbnail_path,
                    total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at
             FROM versions WHERE variant_id = ?1 ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map(params![variant_id], Self::map_version)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_versions_on_branch(
        &self,
        variant_id: &str,
        branch_name: &str,
    ) -> VaultResult<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                    is_release, source_type, source_ref, thumbnail_path,
                    total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at
             FROM versions WHERE variant_id = ?1 AND branch_name = ?2 ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map(params![variant_id, branch_name], Self::map_version)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn find_version_by_source_ref(
        &self,
        variant_id: &str,
        source_type: SourceType,
        source_ref: &str,
    ) -> VaultResult<Option<Version>> {
        self.conn
            .query_row(
                "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                        is_release, source_type, source_ref, thumbnail_path,
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at
                 FROM versions WHERE variant_id = ?1 AND source_type = ?2 AND source_ref = ?3 LIMIT 1",
                params![variant_id, source_type.as_str(), source_ref],
                Self::map_version,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_version_files(&self, version_id: &str) -> VaultResult<Vec<VersionFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, version_id, rel_path, abs_source_path, role, blake3_hash, raw_size, stored_size, mtime
             FROM version_files WHERE version_id = ?1 ORDER BY role ASC, rel_path ASC",
        )?;
        let rows = stmt.query_map(params![version_id], Self::map_version_file)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn set_version_release(&self, version_id: &str, is_release: bool) -> VaultResult<Version> {
        let affected = self.conn.execute(
            "UPDATE versions SET is_release = ?1 WHERE id = ?2",
            params![if is_release { 1 } else { 0 }, version_id],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Version not found: {version_id}"
            )));
        }
        self.get_version(version_id)
    }

    pub fn delete_version(&self, version_id: &str) -> VaultResult<()> {
        let v = self.get_version(version_id)?;
        // Clear active_version_id if pointing to this version
        self.conn.execute(
            "UPDATE variants SET active_version_id = NULL WHERE id = ?1 AND active_version_id = ?2",
            params![v.variant_id, version_id],
        )?;
        self.conn
            .execute("DELETE FROM versions WHERE id = ?1", params![version_id])?;
        let _ = self.recompute_blob_ref_counts()?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Settings
    // -------------------------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> VaultResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM vault_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO vault_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_all_settings(&self) -> VaultResult<HashMap<String, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value FROM vault_settings")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (k, v) = r?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn load_app_settings(&self, defaults: &AppSettings) -> VaultResult<AppSettings> {
        let mut raw = self.get_all_settings()?;
        let mut settings = defaults.clone();

        if let Some(v) = raw.remove("workspaceRoot") {
            settings.workspace_root = v;
        }
        if let Some(v) = raw.remove("vaultRoot") {
            settings.vault_root = v;
        }
        if let Some(v) = raw.remove("blenderPath") {
            settings.blender_path = v;
        }
        if let Some(v) = raw.remove("pmxEditorPath") {
            settings.pmx_editor_path = v;
        }
        if let Some(v) = raw.remove("mdPath") {
            settings.md_path = v;
        }
        if let Some(v) = raw.remove("pythonPath") {
            settings.python_path = v;
        }
        if let Some(v) = raw.remove("autoSafetyBackup") {
            settings.auto_safety_backup = v == "true" || v == "1";
        }
        if let Some(v) = raw.remove("autoGenerateThumbnails") {
            settings.auto_generate_thumbnails = v == "true" || v == "1";
        }
        if let Some(v) = raw.remove("remoteVaultUrl") {
            settings.remote_vault_url = v;
        }
        if let Some(v) = raw.remove("remoteApiToken") {
            settings.remote_api_token = v;
        }
        if let Some(v) = raw.remove("autoPushToNas") {
            settings.auto_push_to_nas = v == "true" || v == "1";
        }
        settings.extra = raw;
        Ok(settings)
    }

    pub fn save_app_settings(&self, settings: &AppSettings) -> VaultResult<()> {
        self.set_setting("workspaceRoot", &settings.workspace_root)?;
        self.set_setting("vaultRoot", &settings.vault_root)?;
        self.set_setting("blenderPath", &settings.blender_path)?;
        self.set_setting("pmxEditorPath", &settings.pmx_editor_path)?;
        self.set_setting("mdPath", &settings.md_path)?;
        self.set_setting("pythonPath", &settings.python_path)?;
        self.set_setting(
            "autoSafetyBackup",
            if settings.auto_safety_backup {
                "true"
            } else {
                "false"
            },
        )?;
        self.set_setting(
            "autoGenerateThumbnails",
            if settings.auto_generate_thumbnails {
                "true"
            } else {
                "false"
            },
        )?;
        self.set_setting("remoteVaultUrl", &settings.remote_vault_url)?;
        self.set_setting("remoteApiToken", &settings.remote_api_token)?;
        self.set_setting(
            "autoPushToNas",
            if settings.auto_push_to_nas {
                "true"
            } else {
                "false"
            },
        )?;
        for (k, v) in &settings.extra {
            self.set_setting(k, v)?;
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Test Runs (future-ready for MCP / physics verification)
    // -------------------------------------------------------------------------

    pub fn insert_test_run(
        &self,
        version_id: &str,
        kind: &str,
        status: &str,
        summary: &str,
        metrics: Option<&serde_json::Value>,
        artifact_path: Option<&str>,
    ) -> VaultResult<TestRun> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let metrics_json = metrics.map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "INSERT INTO test_runs (id, version_id, kind, status, summary, metrics_json, artifact_path, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, version_id, kind, status, summary, metrics_json, artifact_path, now],
        )?;
        Ok(TestRun {
            id,
            version_id: version_id.to_string(),
            kind: kind.to_string(),
            status: status.to_string(),
            summary: summary.to_string(),
            metrics: metrics.cloned(),
            artifact_path: artifact_path.map(|s| s.to_string()),
            created_at: now,
        })
    }

    pub fn list_test_runs(&self, version_id: &str) -> VaultResult<Vec<TestRun>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, version_id, kind, status, summary, metrics_json, artifact_path, created_at
             FROM test_runs WHERE version_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![version_id], |row| {
            let metrics_json: Option<String> = row.get(5)?;
            let metrics = metrics_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok());
            Ok(TestRun {
                id: row.get(0)?,
                version_id: row.get(1)?,
                kind: row.get(2)?,
                status: row.get(3)?,
                summary: row.get(4)?,
                metrics,
                artifact_path: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    // -------------------------------------------------------------------------
    // Row mappers
    // -------------------------------------------------------------------------

    fn map_character(row: &rusqlite::Row<'_>) -> rusqlite::Result<Character> {
        Ok(Character {
            id: row.get(0)?,
            name: row.get(1)?,
            sort_order: row.get(2)?,
            notes: row.get(3)?,
            cover_path: row.get(4)?,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        })
    }

    fn map_skin(row: &rusqlite::Row<'_>) -> rusqlite::Result<Skin> {
        Ok(Skin {
            id: row.get(0)?,
            character_id: row.get(1)?,
            name: row.get(2)?,
            description: row.get(3)?,
            sort_order: row.get(4)?,
        })
    }

    fn map_variant(row: &rusqlite::Row<'_>) -> rusqlite::Result<Variant> {
        let tags_json: String = row.get(6)?;
        let pmx_stats_json: Option<String> = row.get(7)?;
        let file_counts_json: String = row.get(8)?;
        let savepoints_count: i64 = row.get(9)?;

        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let pmx_stats: Option<PmxQuickStats> = pmx_stats_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        let file_counts: FileRoleCounts =
            serde_json::from_str(&file_counts_json).unwrap_or_default();

        Ok(Variant {
            id: row.get(0)?,
            skin_id: row.get(1)?,
            name: row.get(2)?,
            work_dir: row.get(3)?,
            active_version_id: row.get(4)?,
            thumbnail_path: row.get(5)?,
            tags,
            pmx_stats,
            file_counts,
            savepoints_count: savepoints_count.max(0) as u64,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
        })
    }

    fn map_version(row: &rusqlite::Row<'_>) -> rusqlite::Result<Version> {
        let is_release: i64 = row.get(6)?;
        let source_type_str: String = row.get(7)?;
        let total_raw: i64 = row.get(10)?;
        let total_stored: i64 = row.get(11)?;
        let file_count: i64 = row.get(12)?;
        let pmx_stats_json: Option<String> = row.get(13)?;
        let pmx_stats: Option<PmxQuickStats> = pmx_stats_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        Ok(Version {
            id: row.get(0)?,
            variant_id: row.get(1)?,
            parent_version_id: row.get(2)?,
            branch_name: row.get(3)?,
            version_label: row.get(4)?,
            message: row.get(5)?,
            is_release: is_release != 0,
            source_type: SourceType::from_db_str(&source_type_str),
            source_ref: row.get(8)?,
            thumbnail_path: row.get(9)?,
            total_raw_size: total_raw.max(0) as u64,
            total_stored_size: total_stored.max(0) as u64,
            file_count: file_count.max(0) as u64,
            pmx_stats,
            created_at: row.get(14)?,
        })
    }

    fn map_version_file(row: &rusqlite::Row<'_>) -> rusqlite::Result<VersionFile> {
        let role_str: String = row.get(4)?;
        let raw_size: i64 = row.get(6)?;
        let stored_size: i64 = row.get(7)?;
        Ok(VersionFile {
            id: row.get(0)?,
            version_id: row.get(1)?,
            rel_path: row.get(2)?,
            abs_source_path: row.get(3)?,
            role: FileRole::from_db_str(&role_str),
            blake3_hash: row.get(5)?,
            raw_size: raw_size.max(0) as u64,
            stored_size: stored_size.max(0) as u64,
            mtime: row.get(8)?,
        })
    }

    fn map_blob(row: &rusqlite::Row<'_>) -> rusqlite::Result<BlobRecord> {
        let raw_size: i64 = row.get(1)?;
        let stored_size: i64 = row.get(2)?;
        let comp_str: String = row.get(3)?;
        Ok(BlobRecord {
            blake3_hash: row.get(0)?,
            raw_size: raw_size.max(0) as u64,
            stored_size: stored_size.max(0) as u64,
            compression: CompressionKind::from_db_str(&comp_str),
            ref_count: row.get(4)?,
            created_at: row.get(5)?,
        })
    }
}

/// Resolves the SQLite journal mode safely:
/// 1. Explicit `MODEL_VAULT_SQLITE_JOURNAL` env var (`WAL`, `DELETE`, `TRUNCATE`, `PERSIST`, `MEMORY`, `OFF`)
/// 2. Auto-selects `DELETE` for Windows SMB UNC paths (`\\server\share\...` or `//server/share/...`)
///    because SQLite WAL shared-memory (`-shm`) locks are unsafe over SMB/CIFS shares.
/// 3. Defaults to `WAL` for local disks and Linux container volumes.
pub fn resolve_sqlite_journal_mode(db_path: Option<&Path>) -> &'static str {
    if let Ok(env_val) = std::env::var("MODEL_VAULT_SQLITE_JOURNAL") {
        match env_val.trim().to_ascii_uppercase().as_str() {
            "WAL" => return "WAL",
            "DELETE" => return "DELETE",
            "TRUNCATE" => return "TRUNCATE",
            "PERSIST" => return "PERSIST",
            "MEMORY" => return "MEMORY",
            "OFF" => return "OFF",
            _ => {}
        }
    }
    if let Some(p) = db_path {
        let s = p.to_string_lossy();
        if s.starts_with(r"\\") || s.starts_with("//") {
            return "DELETE";
        }
    }
    "WAL"
}
