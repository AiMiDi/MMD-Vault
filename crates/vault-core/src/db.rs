use crate::error::{VaultError, VaultResult};
use crate::models::{
    AppSettings, AssetRecord, BlobRecord, CategoryRecord, Character, CharacterNode,
    CompressionKind, FileLayoutRecord, FileRole, FileRoleCounts, LayoutKind, LibraryTree,
    PmxQuickStats, PruneEmptyReport, RefKind, RefLogRecord, RefRecord, Skin, SkinNode, SourceType,
    TestRun, UpdateVariantInput, Variant, VariantSummary, VaultStats, Version, VersionFile,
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

            -- M1 / M2 v2 schema extensions (100% additive & backward-compatible)
            CREATE TABLE IF NOT EXISTS file_layouts (
                file_hash TEXT PRIMARY KEY,
                raw_size INTEGER NOT NULL,
                layout_kind TEXT NOT NULL DEFAULT 'whole_blob',
                legacy_blob_hash TEXT,
                chunker_id TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS assets (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL DEFAULT 'model',
                name TEXT NOT NULL,
                legacy_variant_id TEXT UNIQUE REFERENCES variants(id) ON DELETE CASCADE,
                origin TEXT NOT NULL DEFAULT 'workspace',
                status TEXT NOT NULL DEFAULT 'active',
                workspace_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_assets_legacy_variant ON assets(legacy_variant_id);

            CREATE TABLE IF NOT EXISTS categories (
                id TEXT PRIMARY KEY,
                parent_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
                name TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS asset_categories (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
                PRIMARY KEY (asset_id, category_id)
            );

            CREATE TABLE IF NOT EXISTS refs (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                kind TEXT NOT NULL CHECK(kind IN ('branch', 'tag')),
                name TEXT NOT NULL,
                target_version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE RESTRICT,
                generation INTEGER NOT NULL DEFAULT 1,
                is_protected INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(asset_id, kind, name)
            );

            CREATE INDEX IF NOT EXISTS idx_refs_asset ON refs(asset_id);
            CREATE INDEX IF NOT EXISTS idx_refs_target ON refs(target_version_id);

            CREATE TABLE IF NOT EXISTS ref_log (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                old_target_version_id TEXT,
                new_target_version_id TEXT,
                generation INTEGER NOT NULL,
                reason TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_ref_log_asset ON ref_log(asset_id);

            CREATE TABLE IF NOT EXISTS commit_parents (
                version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                parent_version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                ordinal INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (version_id, ordinal)
            );

            CREATE INDEX IF NOT EXISTS idx_commit_parents_parent ON commit_parents(parent_version_id);

            CREATE TABLE IF NOT EXISTS commit_idempotency (
                idempotency_key TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                version_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL
            );
            ",
        )?;

        self.run_v2_idempotent_backfills()?;
        Ok(())
    }

    /// Idempotently backfills M1/M2 tables from any existing v1 rows on open without altering old IDs.
    fn run_v2_idempotent_backfills(&self) -> VaultResult<()> {
        // 1. Backfill file_layouts for all existing blobs
        self.conn.execute(
            "INSERT OR IGNORE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
             SELECT blake3_hash, raw_size, 'whole_blob', blake3_hash, NULL, created_at FROM blobs",
            [],
        )?;

        // 2. Backfill 1-to-1 assets for all existing variants (preserving stable ID == variant.id)
        self.conn.execute(
            "INSERT OR IGNORE INTO assets (id, kind, name, legacy_variant_id, origin, status, workspace_id, created_at, updated_at)
             SELECT id, 'model', name, id, 'workspace', 'active', NULL, created_at, updated_at FROM variants",
            [],
        )?;

        // 3. Backfill commit_parents (ordinal = 0) from existing versions.parent_version_id
        self.conn.execute(
            "INSERT OR IGNORE INTO commit_parents (version_id, parent_version_id, ordinal)
             SELECT id, parent_version_id, 0 FROM versions WHERE parent_version_id IS NOT NULL",
            [],
        )?;

        // 4. Backfill explicit branch refs for user branches (excluding system 'safety-backup' branch!)
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT v.variant_id, v.branch_name
             FROM versions v
             WHERE v.branch_name != 'safety-backup'",
        )?;
        let pairs: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        for (variant_id, branch_name) in pairs {
            let asset_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM assets WHERE legacy_variant_id = ?1",
                    params![variant_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(asset_id) = asset_id else { continue };

            let exists: bool = self
                .conn
                .query_row(
                    "SELECT 1 FROM refs WHERE asset_id = ?1 AND kind = 'branch' AND name = ?2",
                    params![asset_id, branch_name],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if exists {
                continue;
            }

            // Pick latest commit on this branch (preferring tip with no child on same branch)
            let target_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT v.id
                     FROM versions v
                     WHERE v.variant_id = ?1 AND v.branch_name = ?2
                     ORDER BY
                       CASE WHEN NOT EXISTS (
                         SELECT 1 FROM versions c
                         WHERE c.parent_version_id = v.id AND c.branch_name = v.branch_name
                       ) THEN 0 ELSE 1 END ASC,
                       v.created_at DESC, v.rowid DESC
                     LIMIT 1",
                    params![variant_id, branch_name],
                    |row| row.get(0),
                )
                .optional()?;

            if let Some(tid) = target_id {
                let now = Utc::now().to_rfc3339();
                let ref_id = Uuid::new_v4().to_string();
                self.conn.execute(
                    "INSERT OR IGNORE INTO refs (id, asset_id, kind, name, target_version_id, generation, is_protected, created_at, updated_at)
                     VALUES (?1, ?2, 'branch', ?3, ?4, 1, 0, ?5, ?6)",
                    params![ref_id, asset_id, branch_name, tid, now, now],
                )?;
            }
        }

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

            self.conn.execute(
                "UPDATE assets SET name = ?1, updated_at = ?2 WHERE legacy_variant_id = ?3",
                params![name, now, v.id],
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

        self.conn.execute(
            "INSERT OR IGNORE INTO assets (id, kind, name, legacy_variant_id, origin, status, workspace_id, created_at, updated_at)
             VALUES (?1, 'model', ?2, ?1, 'workspace', 'active', NULL, ?3, ?4)",
            params![id, name, now, now],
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
        // Seed character cover_path if currently empty
        let _ = self.conn.execute(
            "UPDATE characters
             SET cover_path = ?1, updated_at = ?2
             WHERE id = (
                 SELECT s.character_id FROM variants v
                 JOIN skins s ON s.id = v.skin_id
                 WHERE v.id = ?3
             ) AND (cover_path IS NULL OR cover_path = '')",
            params![thumbnail_path, now, variant_id],
        );
        Ok(())
    }

    pub fn update_variant_metadata(
        &self,
        variant_id: &str,
        input: UpdateVariantInput,
    ) -> VaultResult<VariantSummary> {
        let (cur_char, cur_skin, cur_var) = self.get_character_and_skin_for_variant(variant_id)?;
        let now = Utc::now().to_rfc3339();

        let target_char_name = input
            .character_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cur_char.name)
            .to_string();
        let target_skin_name = input
            .skin_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cur_skin.name)
            .to_string();
        let target_var_name = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cur_var.name)
            .to_string();
        let target_work_dir = input
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cur_var.work_dir)
            .to_string();
        let target_tags = input.tags.unwrap_or(cur_var.tags);
        let tags_json = serde_json::to_string(&target_tags)?;

        let target_char = if target_char_name != cur_char.name {
            self.upsert_character(&target_char_name, None, None, cur_var.thumbnail_path.as_deref())?
        } else {
            cur_char
        };

        let target_skin = if target_skin_name != cur_skin.name || target_char.id != cur_skin.character_id {
            self.upsert_skin(&target_char.id, &target_skin_name, None, None)?
        } else {
            cur_skin
        };

        // Check for unique (skin_id, name) collision with a different variant
        let conflict: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM variants WHERE skin_id = ?1 AND name = ?2 AND id != ?3",
                params![target_skin.id, target_var_name, variant_id],
                |row| row.get(0),
            )
            .optional()?;
        if conflict.is_some() {
            return Err(VaultError::Conflict(format!(
                "Variant '{target_var_name}' already exists under skin '{target_skin_name}'"
            )));
        }

        self.conn.execute(
            "UPDATE variants
             SET skin_id = ?1, name = ?2, work_dir = ?3, tags_json = ?4, updated_at = ?5
             WHERE id = ?6",
            params![
                target_skin.id,
                target_var_name,
                target_work_dir,
                tags_json,
                now,
                variant_id
            ],
        )?;

        self.conn.execute(
            "UPDATE assets SET name = ?1, updated_at = ?2 WHERE legacy_variant_id = ?3",
            params![target_var_name, now, variant_id],
        )?;

        self.get_variant_summary(variant_id)
    }

    pub fn delete_variant(&self, variant_id: &str, force: bool) -> VaultResult<()> {
        let _ = self.get_variant(variant_id)?;
        let ver_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM versions WHERE variant_id = ?1",
            params![variant_id],
            |row| row.get(0),
        )?;
        if ver_count > 0 && !force {
            return Err(VaultError::Conflict(format!(
                "Variant {variant_id} has {ver_count} version(s); pass force=true to delete"
            )));
        }
        // Clear refs pointing to versions of this variant when force-deleting
        if let Some(asset_id) = self
            .conn
            .query_row(
                "SELECT id FROM assets WHERE legacy_variant_id = ?1",
                params![variant_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            self.conn
                .execute("DELETE FROM refs WHERE asset_id = ?1", params![asset_id])?;
        }
        self.conn.execute("DELETE FROM variants WHERE id = ?1", params![variant_id])?;
        let _ = self.recompute_blob_ref_counts()?;
        Ok(())
    }

    pub fn prune_empty_variants(&self) -> VaultResult<PruneEmptyReport> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res: VaultResult<PruneEmptyReport> = (|| {
            let pruned_variants = self.conn.execute(
                "DELETE FROM variants
                 WHERE NOT EXISTS (SELECT 1 FROM versions v WHERE v.variant_id = variants.id)",
                [],
            )? as u64;
            let pruned_skins = self.conn.execute(
                "DELETE FROM skins
                 WHERE NOT EXISTS (SELECT 1 FROM variants var WHERE var.skin_id = skins.id)",
                [],
            )? as u64;
            let pruned_characters = self.conn.execute(
                "DELETE FROM characters
                 WHERE NOT EXISTS (SELECT 1 FROM skins sk WHERE sk.character_id = characters.id)",
                [],
            )? as u64;
            Ok(PruneEmptyReport {
                pruned_variants,
                pruned_skins,
                pruned_characters,
            })
        })();
        match res {
            Ok(report) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(report)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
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
            self.conn.execute(
                "INSERT OR IGNORE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
                 VALUES (?1, ?2, 'whole_blob', ?1, NULL, ?3)",
                params![blake3_hash, raw_size as i64, now],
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

        let now = Utc::now().to_rfc3339();
        if existing.is_some() {
            self.conn.execute(
                "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
                params![blake3_hash],
            )?;
            self.conn.execute(
                "INSERT OR IGNORE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
                 VALUES (?1, ?2, 'whole_blob', ?1, NULL, ?3)",
                params![blake3_hash, raw_size as i64, now],
            )?;
            Ok(false)
        } else {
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
            self.conn.execute(
                "INSERT OR IGNORE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
                 VALUES (?1, ?2, 'whole_blob', ?1, NULL, ?3)",
                params![blake3_hash, raw_size as i64, now],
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
        // Refuse deleting a version still referenced by a protected tag/branch
        let protected_ref: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM refs WHERE target_version_id = ?1 AND is_protected != 0 LIMIT 1",
                params![version_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(name) = protected_ref {
            return Err(VaultError::ProtectedRef(format!(
                "Version {version_id} is pinned by protected ref '{name}'"
            )));
        }
        // Detach unprotected refs pointing to this version (or re-point to parent if available)
        if let Some(ref parent_id) = v.parent_version_id {
            self.conn.execute(
                "UPDATE refs SET target_version_id = ?1 WHERE target_version_id = ?2 AND is_protected = 0",
                params![parent_id, version_id],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM refs WHERE target_version_id = ?1 AND is_protected = 0",
                params![version_id],
            )?;
        }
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
    // M1 / M2 v2 Queries: File Layouts, Assets, Categories, Refs, Commit Parents
    // -------------------------------------------------------------------------

    pub fn get_file_layout(&self, file_hash: &str) -> VaultResult<Option<FileLayoutRecord>> {
        self.conn
            .query_row(
                "SELECT file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at
                 FROM file_layouts WHERE file_hash = ?1",
                params![file_hash],
                |row| {
                    let raw_size: i64 = row.get(1)?;
                    let kind_str: String = row.get(2)?;
                    Ok(FileLayoutRecord {
                        file_hash: row.get(0)?,
                        raw_size: raw_size.max(0) as u64,
                        layout_kind: LayoutKind::from_db_str(&kind_str),
                        legacy_blob_hash: row.get(3)?,
                        chunker_id: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Resolves an asset by either `assets.id` OR `assets.legacy_variant_id`.
    pub fn resolve_asset_ids(&self, id_or_variant: &str) -> VaultResult<(String, Option<String>)> {
        self.conn
            .query_row(
                "SELECT id, legacy_variant_id FROM assets WHERE id = ?1 OR legacy_variant_id = ?1 LIMIT 1",
                params![id_or_variant],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Asset not found: {id_or_variant}")))
    }

    pub fn get_asset_record(&self, id_or_variant: &str) -> VaultResult<AssetRecord> {
        let (asset_id, legacy_variant_id) = self.resolve_asset_ids(id_or_variant)?;
        let (kind, name, origin, status, workspace_id, created_at, updated_at): (
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            String,
        ) = self.conn.query_row(
            "SELECT kind, name, origin, status, workspace_id, created_at, updated_at FROM assets WHERE id = ?1",
            params![asset_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )?;

        let (branch_count, tag_count): (i64, i64) = self.conn.query_row(
            "SELECT
               COALESCE(SUM(CASE WHEN kind = 'branch' THEN 1 ELSE 0 END), 0),
               COALESCE(SUM(CASE WHEN kind = 'tag' THEN 1 ELSE 0 END), 0)
             FROM refs WHERE asset_id = ?1",
            params![asset_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let (character_name, skin_name, work_dir, thumbnail_path, tags, pmx_stats, version_count) =
            if let Some(ref vid) = legacy_variant_id {
                let summary = self.get_variant_summary(vid)?;
                (
                    Some(summary.character_name),
                    Some(summary.skin_name),
                    Some(summary.work_dir),
                    summary.thumbnail_path,
                    summary.tags,
                    summary.pmx_stats,
                    summary.version_count,
                )
            } else {
                (None, None, None, None, Vec::new(), None, 0)
            };

        let availability = if version_count > 0 {
            let wd_exists = work_dir
                .as_deref()
                .map(|p| Path::new(p).is_dir())
                .unwrap_or(false);
            if wd_exists {
                "archived".to_string()
            } else {
                "source_offline".to_string()
            }
        } else {
            "scanned_only".to_string()
        };

        Ok(AssetRecord {
            id: asset_id,
            kind,
            name,
            legacy_variant_id,
            origin,
            status,
            workspace_id,
            character_name,
            skin_name,
            work_dir,
            thumbnail_path,
            tags,
            pmx_stats,
            version_count,
            branch_count: branch_count.max(0) as u64,
            tag_count: tag_count.max(0) as u64,
            availability,
            created_at,
            updated_at,
        })
    }

    pub fn list_assets(&self) -> VaultResult<Vec<AssetRecord>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM assets ORDER BY updated_at DESC, name ASC")?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.get_asset_record(&id)?);
        }
        Ok(out)
    }

    pub fn upsert_category(
        &self,
        name: &str,
        parent_id: Option<&str>,
        sort_order: i64,
    ) -> VaultResult<CategoryRecord> {
        // Cycle guard when parent_id is given
        if let Some(pid) = parent_id {
            let exists: bool = self
                .conn
                .query_row("SELECT 1 FROM categories WHERE id = ?1", params![pid], |_| {
                    Ok(true)
                })
                .optional()?
                .unwrap_or(false);
            if !exists {
                return Err(VaultError::NotFound(format!("Parent category not found: {pid}")));
            }
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO categories (id, parent_id, name, sort_order, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, parent_id, name, sort_order, now],
        )?;
        Ok(CategoryRecord {
            id,
            parent_id: parent_id.map(ToOwned::to_owned),
            name: name.to_string(),
            sort_order,
            created_at: now,
        })
    }

    pub fn move_category(&self, category_id: &str, new_parent_id: Option<&str>) -> VaultResult<()> {
        if let Some(mut cur) = new_parent_id.map(ToOwned::to_owned) {
            loop {
                if cur == category_id {
                    return Err(VaultError::InvalidArgument(
                        "Category cycle detected".to_string(),
                    ));
                }
                let next: Option<Option<String>> = self
                    .conn
                    .query_row(
                        "SELECT parent_id FROM categories WHERE id = ?1",
                        params![cur],
                        |row| row.get(0),
                    )
                    .optional()?;
                match next.flatten() {
                    Some(p) => cur = p,
                    None => break,
                }
            }
        }
        self.conn.execute(
            "UPDATE categories SET parent_id = ?1 WHERE id = ?2",
            params![new_parent_id, category_id],
        )?;
        Ok(())
    }

    pub fn assign_asset_category(&self, asset_id: &str, category_id: &str) -> VaultResult<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO asset_categories (asset_id, category_id) VALUES (?1, ?2)",
            params![asset_id, category_id],
        )?;
        Ok(())
    }

    pub fn list_refs(&self, asset_id: &str) -> VaultResult<Vec<RefRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, kind, name, target_version_id, generation, is_protected, created_at, updated_at
             FROM refs WHERE asset_id = ?1
             ORDER BY kind ASC, CASE WHEN name = 'main' THEN 0 ELSE 1 END ASC, name ASC",
        )?;
        let rows = stmt.query_map(params![asset_id], Self::map_ref)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn get_ref(&self, asset_id: &str, kind: RefKind, name: &str) -> VaultResult<Option<RefRecord>> {
        self.conn
            .query_row(
                "SELECT id, asset_id, kind, name, target_version_id, generation, is_protected, created_at, updated_at
                 FROM refs WHERE asset_id = ?1 AND kind = ?2 AND name = ?3",
                params![asset_id, kind.as_str(), name],
                Self::map_ref,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn insert_ref_record(
        &self,
        asset_id: &str,
        kind: RefKind,
        name: &str,
        target_version_id: &str,
        is_protected: bool,
        reason: &str,
    ) -> VaultResult<RefRecord> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO refs (id, asset_id, kind, name, target_version_id, generation, is_protected, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8)",
            params![
                id,
                asset_id,
                kind.as_str(),
                name,
                target_version_id,
                if is_protected { 1 } else { 0 },
                now,
                now
            ],
        )?;
        self.insert_ref_log(asset_id, kind, name, None, Some(target_version_id), 1, reason)?;
        Ok(RefRecord {
            id,
            asset_id: asset_id.to_string(),
            kind,
            name: name.to_string(),
            target_version_id: target_version_id.to_string(),
            generation: 1,
            is_protected,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn advance_branch_ref(
        &self,
        asset_id: &str,
        branch_name: &str,
        new_target_version_id: &str,
        reason: &str,
    ) -> VaultResult<RefRecord> {
        let now = Utc::now().to_rfc3339();
        if let Some(mut existing) = self.get_ref(asset_id, RefKind::Branch, branch_name)? {
            let new_gen = existing.generation + 1;
            let old_target = existing.target_version_id.clone();
            self.conn.execute(
                "UPDATE refs SET target_version_id = ?1, generation = ?2, updated_at = ?3 WHERE id = ?4",
                params![new_target_version_id, new_gen, now, existing.id],
            )?;
            self.insert_ref_log(
                asset_id,
                RefKind::Branch,
                branch_name,
                Some(&old_target),
                Some(new_target_version_id),
                new_gen,
                reason,
            )?;
            existing.target_version_id = new_target_version_id.to_string();
            existing.generation = new_gen;
            existing.updated_at = now;
            Ok(existing)
        } else {
            self.insert_ref_record(
                asset_id,
                RefKind::Branch,
                branch_name,
                new_target_version_id,
                false,
                reason,
            )
        }
    }

    pub fn delete_ref_record(&self, asset_id: &str, kind: RefKind, name: &str) -> VaultResult<()> {
        let existing = self
            .get_ref(asset_id, kind, name)?
            .ok_or_else(|| VaultError::NotFound(format!("Ref {}/{name} not found", kind.as_str())))?;
        if existing.is_protected {
            return Err(VaultError::ProtectedRef(format!(
                "Protected {} '{}' cannot be deleted",
                kind.as_str(),
                name
            )));
        }
        self.conn
            .execute("DELETE FROM refs WHERE id = ?1", params![existing.id])?;
        self.insert_ref_log(
            asset_id,
            kind,
            name,
            Some(&existing.target_version_id),
            None,
            existing.generation + 1,
            "delete_ref",
        )?;
        Ok(())
    }

    fn insert_ref_log(
        &self,
        asset_id: &str,
        kind: RefKind,
        name: &str,
        old_target: Option<&str>,
        new_target: Option<&str>,
        generation: i64,
        reason: &str,
    ) -> VaultResult<()> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO ref_log (id, asset_id, kind, name, old_target_version_id, new_target_version_id, generation, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, asset_id, kind.as_str(), name, old_target, new_target, generation, reason, now],
        )?;
        Ok(())
    }

    pub fn list_ref_log(&self, asset_id: &str) -> VaultResult<Vec<RefLogRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, kind, name, old_target_version_id, new_target_version_id, generation, reason, created_at
             FROM ref_log WHERE asset_id = ?1 ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map(params![asset_id], |row| {
            let k: String = row.get(2)?;
            Ok(RefLogRecord {
                id: row.get(0)?,
                asset_id: row.get(1)?,
                kind: RefKind::from_db_str(&k).unwrap_or(RefKind::Branch),
                name: row.get(3)?,
                old_target_version_id: row.get(4)?,
                new_target_version_id: row.get(5)?,
                generation: row.get(6)?,
                reason: row.get(7)?,
                created_at: row.get(8)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn insert_commit_parents(&self, version_id: &str, parent_ids: &[String]) -> VaultResult<()> {
        for (idx, pid) in parent_ids.iter().enumerate() {
            self.conn.execute(
                "INSERT OR IGNORE INTO commit_parents (version_id, parent_version_id, ordinal)
                 VALUES (?1, ?2, ?3)",
                params![version_id, pid, idx as i64],
            )?;
        }
        Ok(())
    }

    pub fn list_commit_parents(&self, version_id: &str) -> VaultResult<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT parent_version_id FROM commit_parents WHERE version_id = ?1 ORDER BY ordinal ASC",
        )?;
        let mut parents: Vec<String> = stmt
            .query_map(params![version_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        if parents.is_empty() {
            if let Ok(v) = self.get_version(version_id) {
                if let Some(p) = v.parent_version_id {
                    parents.push(p);
                }
            }
        }
        Ok(parents)
    }

    pub fn get_idempotent_commit(
        &self,
        idempotency_key: &str,
        asset_id: &str,
    ) -> VaultResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT version_id FROM commit_idempotency WHERE idempotency_key = ?1 AND asset_id = ?2",
                params![idempotency_key, asset_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn record_idempotent_commit(
        &self,
        idempotency_key: &str,
        asset_id: &str,
        version_id: &str,
    ) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT OR IGNORE INTO commit_idempotency (idempotency_key, asset_id, version_id, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![idempotency_key, asset_id, version_id, now],
        )?;
        Ok(())
    }

    fn map_ref(row: &rusqlite::Row<'_>) -> rusqlite::Result<RefRecord> {
        let k: String = row.get(2)?;
        let prot: i64 = row.get(6)?;
        Ok(RefRecord {
            id: row.get(0)?,
            asset_id: row.get(1)?,
            kind: RefKind::from_db_str(&k).unwrap_or(RefKind::Branch),
            name: row.get(3)?,
            target_version_id: row.get(4)?,
            generation: row.get(5)?,
            is_protected: prot != 0,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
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
