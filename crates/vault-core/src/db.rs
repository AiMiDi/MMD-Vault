use crate::error::{VaultError, VaultResult};
use crate::models::{
    default_part_slot_definitions, validate_part_slot_definitions, AppSettings, AssemblyRecipeV1,
    AssemblySlotRecord, AssetRecord, BlobImageMetaRecord, BlobPreviewGlbRecord,
    BlobRecord, BranchComposeMode, BranchCompositionRecord, BranchCompositionSlotInput,
    BranchCompositionSlotRecord, BranchRole, BranchSlotSourceKind, BranchSlotTrackingMode,
    CachedAnalysisRecord, CachedCompatibilityRecord, CategoriesListResponse, CategoryRecord,
    Character, CharacterNode, CharacterStorageBreakdown, ChunkRecord, CompressionKind,
    CreateCategoryInput, DependencyRecord, FileChunkRef, FileLayoutRecord, FileRole,
    FileRoleCounts, JobRecord, LayoutKind, LeaseRecord, LibraryTree, MediaTrackRecord,
    OutboxRecord, PartBindingRecord, PartOccurrenceRecord, PartSlotDefinition, PartWardrobeFilter,
    PartWardrobeItem, PmxQuickStats, PruneEmptyReport, RefKind, RefLogRecord, RefRecord,
    ReferenceMetaRecord, SavedAssemblySummary, ShelfFileEntry, ShelfRecord, Skin, SkinNode,
    SourceType, SyncedBranchCompositionInput, TestRun, UpdateCategoryInput, UpdatePartBindingInput,
    UpdateVariantInput, Variant, VariantSummary, VaultStats, Version, VersionFile,
    WorkingCopyRecord, WorkspaceFileRecord, WorkspaceRecord,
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
            PRAGMA cache_size = -16384;
            PRAGMA temp_store = MEMORY;
            PRAGMA wal_autocheckpoint = 1000;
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
                kind TEXT NOT NULL DEFAULT 'custom',
                color TEXT NOT NULL DEFAULT '#38bdf8',
                icon TEXT NOT NULL DEFAULT 'folder',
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

            -- M3 / M3G Chunked Storage Tables (100% additive)
            CREATE TABLE IF NOT EXISTS chunks (
                chunk_hash TEXT PRIMARY KEY,
                raw_size INTEGER NOT NULL,
                stored_size INTEGER NOT NULL,
                codec TEXT NOT NULL,
                ref_count INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS file_chunks (
                file_hash TEXT NOT NULL,
                ordinal INTEGER NOT NULL,
                offset INTEGER NOT NULL,
                chunk_hash TEXT NOT NULL REFERENCES chunks(chunk_hash),
                raw_size INTEGER NOT NULL,
                PRIMARY KEY (file_hash, ordinal)
            );

            CREATE INDEX IF NOT EXISTS idx_file_chunks_chunk ON file_chunks(chunk_hash);

            -- M2W Personal P4-Style Workspace Tables (100% additive)
            CREATE TABLE IF NOT EXISTS workspaces (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                local_root TEXT NOT NULL UNIQUE,
                vault_id TEXT NOT NULL DEFAULT 'default',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS working_copies (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                branch_name TEXT NOT NULL DEFAULT 'main',
                base_commit_id TEXT,
                last_remote_head TEXT,
                local_dir TEXT NOT NULL UNIQUE,
                managed INTEGER NOT NULL DEFAULT 0,
                scope_json TEXT NOT NULL DEFAULT '{}',
                status TEXT NOT NULL DEFAULT 'synced',
                last_verified_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_working_copies_workspace ON working_copies(workspace_id);
            CREATE INDEX IF NOT EXISTS idx_working_copies_asset ON working_copies(asset_id);

            CREATE TABLE IF NOT EXISTS workspace_files (
                copy_id TEXT NOT NULL REFERENCES working_copies(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                base_hash TEXT,
                materialized_state TEXT NOT NULL DEFAULT 'materialized',
                observed_hash TEXT,
                observed_size INTEGER NOT NULL DEFAULT 0,
                observed_mtime INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (copy_id, rel_path)
            );

            CREATE TABLE IF NOT EXISTS shelves (
                id TEXT PRIMARY KEY,
                copy_id TEXT NOT NULL REFERENCES working_copies(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                base_commit_id TEXT,
                branch_name TEXT NOT NULL DEFAULT 'main',
                name TEXT NOT NULL,
                message TEXT NOT NULL DEFAULT '',
                files_json TEXT NOT NULL DEFAULT '[]',
                synced_to_nas INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_shelves_copy ON shelves(copy_id);

            CREATE TABLE IF NOT EXISTS outbox (
                id TEXT PRIMARY KEY,
                copy_id TEXT NOT NULL REFERENCES working_copies(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                parent_commit_id TEXT,
                branch_name TEXT NOT NULL DEFAULT 'main',
                expected_head_id TEXT,
                idempotency_key TEXT NOT NULL UNIQUE,
                status TEXT NOT NULL DEFAULT 'pending',
                error_code TEXT,
                error_message TEXT,
                attempts INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_outbox_copy_status ON outbox(copy_id, status);

            -- M4L Analysis & Compatibility Cache Tables (100% additive)
            CREATE TABLE IF NOT EXISTS analysis_results (
                file_hash TEXT NOT NULL,
                parser_build TEXT NOT NULL,
                schema_version INTEGER NOT NULL DEFAULT 1,
                format TEXT NOT NULL,
                status TEXT NOT NULL,
                result_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (file_hash, parser_build, schema_version)
            );

            CREATE TABLE IF NOT EXISTS compatibility_reports (
                pmx_hash TEXT NOT NULL,
                vmd_hash TEXT NOT NULL,
                parser_build TEXT NOT NULL,
                schema_version INTEGER NOT NULL DEFAULT 1,
                result_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (pmx_hash, vmd_hash, parser_build, schema_version)
            );

            -- Wave 3 (M4–M9) Additive Schema: Parts, Bindings, Dependencies, Assembly Slots, Media Tracks, Jobs & Leases
            CREATE TABLE IF NOT EXISTS part_occurrences (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                file_id TEXT NOT NULL,
                file_hash TEXT NOT NULL,
                source_format TEXT NOT NULL,
                name TEXT NOT NULL,
                slot TEXT NOT NULL DEFAULT 'other',
                locator_json TEXT NOT NULL DEFAULT '{}',
                fingerprint TEXT NOT NULL DEFAULT '',
                vertex_count INTEGER NOT NULL DEFAULT 0,
                face_count INTEGER NOT NULL DEFAULT 0,
                materials_json TEXT NOT NULL DEFAULT '[]',
                textures_json TEXT NOT NULL DEFAULT '[]',
                bones_json TEXT NOT NULL DEFAULT '[]',
                dependencies_json TEXT NOT NULL DEFAULT '[]',
                confidence REAL NOT NULL DEFAULT 0.5,
                needs_review INTEGER NOT NULL DEFAULT 0,
                warnings_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_part_occ_commit ON part_occurrences(commit_id);
            CREATE INDEX IF NOT EXISTS idx_part_occ_asset ON part_occurrences(asset_id);
            CREATE INDEX IF NOT EXISTS idx_part_occ_fp ON part_occurrences(asset_id, fingerprint);

            CREATE TABLE IF NOT EXISTS part_bindings (
                id TEXT PRIMARY KEY,
                occurrence_id TEXT NOT NULL UNIQUE REFERENCES part_occurrences(id) ON DELETE CASCADE,
                part_asset_id TEXT REFERENCES assets(id) ON DELETE SET NULL,
                display_name TEXT,
                slot TEXT,
                group_key TEXT,
                excluded INTEGER NOT NULL DEFAULT 0,
                review_state TEXT NOT NULL DEFAULT 'auto',
                compatible_chars_json TEXT NOT NULL DEFAULT '[]',
                tags_json TEXT NOT NULL DEFAULT '[]',
                notes TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS dependencies (
                id TEXT PRIMARY KEY,
                owner_commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                target_asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE RESTRICT,
                target_commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE RESTRICT,
                role TEXT NOT NULL DEFAULT 'required',
                required INTEGER NOT NULL DEFAULT 1,
                rel_path_override TEXT,
                notes TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_deps_owner ON dependencies(owner_commit_id);
            CREATE INDEX IF NOT EXISTS idx_deps_target ON dependencies(target_commit_id);

            CREATE TABLE IF NOT EXISTS assembly_slots (
                id TEXT PRIMARY KEY,
                owner_commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                slot TEXT NOT NULL,
                ordinal INTEGER NOT NULL DEFAULT 0,
                target_asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE RESTRICT,
                target_commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE RESTRICT,
                parameters_json TEXT NOT NULL DEFAULT '{}'
            );

            CREATE INDEX IF NOT EXISTS idx_asm_slots_owner ON assembly_slots(owner_commit_id);

            CREATE TABLE IF NOT EXISTS media_tracks (
                id TEXT PRIMARY KEY,
                project_commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                track_kind TEXT NOT NULL,
                track_name TEXT NOT NULL,
                target_asset_id TEXT,
                target_commit_id TEXT,
                file_id TEXT,
                offset_us INTEGER NOT NULL DEFAULT 0,
                fps_num INTEGER NOT NULL DEFAULT 30,
                fps_den INTEGER NOT NULL DEFAULT 1,
                in_us INTEGER NOT NULL DEFAULT 0,
                out_us INTEGER,
                speed REAL NOT NULL DEFAULT 1.0,
                loop_flag INTEGER NOT NULL DEFAULT 0,
                metadata_json TEXT NOT NULL DEFAULT '{}'
            );

            CREATE INDEX IF NOT EXISTS idx_media_tracks_commit ON media_tracks(project_commit_id);

            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                input_hash TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'queued',
                progress REAL NOT NULL DEFAULT 0.0,
                stage TEXT NOT NULL DEFAULT '',
                message TEXT NOT NULL DEFAULT '',
                error_code TEXT,
                error_detail TEXT,
                result_json TEXT,
                artifact_path TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_jobs_kind_hash ON jobs(kind, input_hash);

            CREATE TABLE IF NOT EXISTS leases (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                commit_id TEXT,
                file_hash TEXT,
                expires_at TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_leases_expires ON leases(expires_at);

            CREATE TABLE IF NOT EXISTS reference_meta (
                asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                ref_type TEXT NOT NULL DEFAULT 'concept',
                character_name TEXT NOT NULL DEFAULT '',
                skin_name TEXT NOT NULL DEFAULT '',
                notes TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_reference_meta_type ON reference_meta(ref_type);
            CREATE INDEX IF NOT EXISTS idx_reference_meta_char ON reference_meta(character_name);

            -- Parts-Driven Composable Branches & Auto-Propagation (100% additive)
            CREATE TABLE IF NOT EXISTS branch_compositions (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                branch_name TEXT NOT NULL,
                base_asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                base_branch_name TEXT NOT NULL DEFAULT 'main',
                compose_mode TEXT NOT NULL DEFAULT 'auto',
                branch_role TEXT NOT NULL DEFAULT 'source',
                auto_sync INTEGER NOT NULL DEFAULT 0,
                preserve_local_overlays INTEGER NOT NULL DEFAULT 1,
                last_synced_base_commit_id TEXT REFERENCES versions(id) ON DELETE SET NULL,
                last_synced_branch_commit_id TEXT REFERENCES versions(id) ON DELETE SET NULL,
                last_sync_status TEXT NOT NULL DEFAULT 'idle',
                last_sync_message TEXT NOT NULL DEFAULT '',
                last_sync_report_json TEXT,
                recipe_json TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(asset_id, branch_name)
            );

            CREATE INDEX IF NOT EXISTS idx_branch_comp_asset ON branch_compositions(asset_id);
            CREATE INDEX IF NOT EXISTS idx_branch_comp_base ON branch_compositions(base_asset_id, base_branch_name);

            CREATE TABLE IF NOT EXISTS branch_composition_slots (
                id TEXT PRIMARY KEY,
                composition_id TEXT NOT NULL REFERENCES branch_compositions(id) ON DELETE CASCADE,
                slot TEXT NOT NULL,
                ordinal INTEGER NOT NULL DEFAULT 0,
                source_kind TEXT NOT NULL DEFAULT 'part_asset',
                target_asset_id TEXT REFERENCES assets(id) ON DELETE SET NULL,
                target_branch_name TEXT DEFAULT 'main',
                pinned_commit_id TEXT REFERENCES versions(id) ON DELETE SET NULL,
                tracking_mode TEXT NOT NULL DEFAULT 'follow_branch',
                part_occurrence_id TEXT REFERENCES part_occurrences(id) ON DELETE SET NULL,
                overlay_paths_json TEXT NOT NULL DEFAULT '[]',
                strip_base_materials_json TEXT NOT NULL DEFAULT '[]',
                allow_texture_rewrite INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 1,
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_branch_comp_slots_comp ON branch_composition_slots(composition_id);
            CREATE INDEX IF NOT EXISTS idx_branch_comp_slots_target ON branch_composition_slots(target_asset_id);

            CREATE TABLE IF NOT EXISTS blob_image_meta (
                blake3_hash TEXT PRIMARY KEY,
                width INTEGER,
                height INTEGER,
                format TEXT,
                mime TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS blob_preview_glbs (
                source_blake3_hash TEXT PRIMARY KEY,
                glb_blake3_hash TEXT NOT NULL,
                vertex_count INTEGER NOT NULL DEFAULT 0,
                face_count INTEGER NOT NULL DEFAULT 0,
                file_size INTEGER NOT NULL DEFAULT 0,
                generator TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_blob_preview_glbs_glb_hash ON blob_preview_glbs(glb_blake3_hash);

            -- Skill & Lesson Hub DDL (100% additive, FTS5 native in bundled rusqlite)
            CREATE TABLE IF NOT EXISTS skills (
                slug TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                scope TEXT NOT NULL DEFAULT 'global',
                current_revision_id TEXT,
                current_revision_no INTEGER NOT NULL DEFAULT 0,
                content_hash TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                frontmatter_json TEXT NOT NULL DEFAULT '{}',
                tags_json TEXT NOT NULL DEFAULT '[]',
                tags_text TEXT NOT NULL DEFAULT '',
                skill_md_body TEXT NOT NULL DEFAULT '',
                source_node TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                deleted_at TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_skills_scope_deleted ON skills(scope, deleted_at);
            CREATE INDEX IF NOT EXISTS idx_skills_updated ON skills(updated_at DESC);

            CREATE TABLE IF NOT EXISTS skill_revisions (
                id TEXT PRIMARY KEY,
                skill_slug TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
                revision_no INTEGER NOT NULL,
                parent_revision_id TEXT REFERENCES skill_revisions(id) ON DELETE SET NULL,
                content_hash TEXT NOT NULL,
                changelog TEXT NOT NULL DEFAULT '',
                source_node TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                changed_files_json TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                UNIQUE(skill_slug, revision_no)
            );
            CREATE INDEX IF NOT EXISTS idx_skill_rev_slug ON skill_revisions(skill_slug, revision_no DESC);

            CREATE TABLE IF NOT EXISTS skill_revision_files (
                revision_id TEXT NOT NULL REFERENCES skill_revisions(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                blake3_hash TEXT NOT NULL REFERENCES blobs(blake3_hash),
                raw_size INTEGER NOT NULL,
                mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
                is_text INTEGER NOT NULL DEFAULT 0,
                is_executable INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (revision_id, rel_path)
            );
            CREATE INDEX IF NOT EXISTS idx_skill_rev_files_hash ON skill_revision_files(blake3_hash);

            CREATE VIRTUAL TABLE IF NOT EXISTS skills_fts USING fts5(
                slug, name, description, tags_text, skill_md_body,
                content='skills', content_rowid='rowid',
                tokenize='unicode61 remove_diacritics 2'
            );
            CREATE TRIGGER IF NOT EXISTS skills_ai AFTER INSERT ON skills BEGIN
                INSERT INTO skills_fts(rowid, slug, name, description, tags_text, skill_md_body)
                VALUES (new.rowid, new.slug, new.name, new.description, new.tags_text, new.skill_md_body);
            END;
            CREATE TRIGGER IF NOT EXISTS skills_ad AFTER DELETE ON skills BEGIN
                INSERT INTO skills_fts(skills_fts, rowid, slug, name, description, tags_text, skill_md_body)
                VALUES ('delete', old.rowid, old.slug, old.name, old.description, old.tags_text, old.skill_md_body);
            END;
            CREATE TRIGGER IF NOT EXISTS skills_au AFTER UPDATE ON skills BEGIN
                INSERT INTO skills_fts(skills_fts, rowid, slug, name, description, tags_text, skill_md_body)
                VALUES ('delete', old.rowid, old.slug, old.name, old.description, old.tags_text, old.skill_md_body);
                INSERT INTO skills_fts(rowid, slug, name, description, tags_text, skill_md_body)
                VALUES (new.rowid, new.slug, new.name, new.description, new.tags_text, new.skill_md_body);
            END;

            CREATE TABLE IF NOT EXISTS skill_lessons (
                id TEXT PRIMARY KEY,
                scope TEXT NOT NULL DEFAULT 'global',
                tier TEXT NOT NULL CHECK(tier IN ('memory','rule','skill')),
                slug TEXT NOT NULL DEFAULT '',
                title TEXT NOT NULL,
                problem TEXT NOT NULL,
                error_signature TEXT NOT NULL DEFAULT '',
                solution TEXT NOT NULL,
                tags_json TEXT NOT NULL DEFAULT '[]',
                tags_text TEXT NOT NULL DEFAULT '',
                target_path TEXT NOT NULL DEFAULT '',
                content_hash TEXT NOT NULL DEFAULT '',
                source_candidate_id TEXT,
                source_node TEXT NOT NULL DEFAULT '',
                hit_count INTEGER NOT NULL DEFAULT 0,
                last_hit_at TEXT,
                status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','archived','superseded')),
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_skill_lessons_scope_tier_status ON skill_lessons(scope, tier, status);

            CREATE TABLE IF NOT EXISTS skill_lesson_candidates (
                id TEXT PRIMARY KEY,
                scope TEXT NOT NULL DEFAULT 'global',
                signal_type TEXT NOT NULL DEFAULT 'manual',
                recommended_tier TEXT NOT NULL CHECK(recommended_tier IN ('memory','rule','skill')),
                confidence REAL NOT NULL DEFAULT 0.8,
                fingerprint TEXT NOT NULL,
                title TEXT NOT NULL,
                problem_summary TEXT NOT NULL,
                error_signature TEXT NOT NULL DEFAULT '',
                resolution_summary TEXT NOT NULL,
                tags_json TEXT NOT NULL DEFAULT '[]',
                draft_markdown TEXT NOT NULL DEFAULT '',
                evidence_json TEXT NOT NULL DEFAULT '{}',
                status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved_memory','approved_rule','approved_skill','rejected')),
                occurrence_count INTEGER NOT NULL DEFAULT 1,
                source_node TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(scope, fingerprint)
            );
            CREATE INDEX IF NOT EXISTS idx_skill_cand_scope_status ON skill_lesson_candidates(scope, status);

            CREATE VIRTUAL TABLE IF NOT EXISTS skill_lessons_fts USING fts5(
                title, problem, error_signature, solution, tags_text,
                content='skill_lessons', content_rowid='rowid',
                tokenize='unicode61 remove_diacritics 2'
            );
            CREATE TRIGGER IF NOT EXISTS skill_lessons_ai AFTER INSERT ON skill_lessons BEGIN
                INSERT INTO skill_lessons_fts(rowid, title, problem, error_signature, solution, tags_text)
                VALUES (new.rowid, new.title, new.problem, new.error_signature, new.solution, new.tags_text);
            END;
            CREATE TRIGGER IF NOT EXISTS skill_lessons_ad AFTER DELETE ON skill_lessons BEGIN
                INSERT INTO skill_lessons_fts(skill_lessons_fts, rowid, title, problem, error_signature, solution, tags_text)
                VALUES ('delete', old.rowid, old.title, old.problem, old.error_signature, old.solution, old.tags_text);
            END;
            CREATE TRIGGER IF NOT EXISTS skill_lessons_au AFTER UPDATE ON skill_lessons BEGIN
                INSERT INTO skill_lessons_fts(skill_lessons_fts, rowid, title, problem, error_signature, solution, tags_text)
                VALUES ('delete', old.rowid, old.title, old.problem, old.error_signature, old.solution, old.tags_text);
                INSERT INTO skill_lessons_fts(rowid, title, problem, error_signature, solution, tags_text)
                VALUES (new.rowid, new.title, new.problem, new.error_signature, new.solution, new.tags_text);
            END;

            CREATE TABLE IF NOT EXISTS skill_audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                scope TEXT NOT NULL DEFAULT 'global',
                action TEXT NOT NULL,
                target_slug TEXT NOT NULL DEFAULT '',
                actor_node TEXT NOT NULL DEFAULT '',
                detail_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_skill_audit_created ON skill_audit_log(created_at DESC);

            CREATE TABLE IF NOT EXISTS skill_ratings (
                id TEXT PRIMARY KEY,
                skill_slug TEXT NOT NULL,
                revision_no INTEGER NOT NULL DEFAULT 1,
                score INTEGER NOT NULL CHECK (score >= 1 AND score <= 5),
                outcome TEXT NOT NULL DEFAULT 'success',
                rater_kind TEXT NOT NULL DEFAULT 'ai',
                rater_name TEXT NOT NULL DEFAULT '',
                feedback TEXT NOT NULL DEFAULT '',
                suggested_changes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_skill_ratings_slug_created ON skill_ratings(skill_slug, created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_skill_ratings_slug_rev ON skill_ratings(skill_slug, revision_no);

            -- Placeholder Commits & Multi-Site Edge Mirror DDL (100% additive)
            CREATE TABLE IF NOT EXISTS pending_commit_files (
                commit_id TEXT NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
                rel_path TEXT NOT NULL,
                blake3_hash TEXT NOT NULL,
                raw_size INTEGER NOT NULL,
                file_role TEXT NOT NULL DEFAULT 'other',
                layout TEXT NOT NULL DEFAULT 'whole_blob',
                chunks_json TEXT NOT NULL DEFAULT '[]',
                uploaded INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (commit_id, rel_path)
            );
            CREATE INDEX IF NOT EXISTS idx_pending_cf_hash ON pending_commit_files(blake3_hash);

            CREATE TABLE IF NOT EXISTS blob_access_lru (
                blake3_hash TEXT PRIMARY KEY,
                last_accessed_at TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_blob_lru_pinned_time ON blob_access_lru(pinned, last_accessed_at ASC);

            -- PE & Blender Tool/Plugin Bundles DDL (100% additive)
            CREATE TABLE IF NOT EXISTS tool_bundles (
                slug TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                target_app TEXT NOT NULL,
                target_version TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                current_revision_id TEXT,
                current_revision_no INTEGER NOT NULL DEFAULT 0,
                content_hash TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                source_node TEXT NOT NULL DEFAULT '',
                default_install_subdir TEXT NOT NULL DEFAULT '',
                metadata_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                deleted_at TEXT
            );
            CREATE TABLE IF NOT EXISTS tool_bundle_revisions (
                id TEXT PRIMARY KEY,
                bundle_slug TEXT NOT NULL,
                revision_no INTEGER NOT NULL,
                parent_revision_id TEXT,
                content_hash TEXT NOT NULL,
                changelog TEXT NOT NULL DEFAULT '',
                source_node TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                UNIQUE(bundle_slug, revision_no)
            );
            CREATE TABLE IF NOT EXISTS tool_bundle_files (
                revision_id TEXT NOT NULL,
                rel_path TEXT NOT NULL,
                blake3_hash TEXT NOT NULL,
                raw_size INTEGER NOT NULL,
                is_executable INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (revision_id, rel_path)
            );
            CREATE INDEX IF NOT EXISTS idx_tool_bundle_revs_slug ON tool_bundle_revisions(bundle_slug, revision_no DESC);
            CREATE INDEX IF NOT EXISTS idx_tool_bundle_files_hash ON tool_bundle_files(blake3_hash);

            -- v0.3.0 Production Projects Module DDL (100% additive)
            CREATE TABLE IF NOT EXISTS projects (
                slug TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                project_type TEXT NOT NULL DEFAULT 'general',
                status TEXT NOT NULL DEFAULT 'in_progress',
                description TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                local_dir TEXT NOT NULL DEFAULT '',
                cover_path TEXT NOT NULL DEFAULT '',
                current_revision_id TEXT,
                current_revision_no INTEGER NOT NULL DEFAULT 0,
                content_hash TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                source_node TEXT NOT NULL DEFAULT '',
                metadata_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                deleted_at TEXT,
                active_branch TEXT NOT NULL DEFAULT 'main'
            );
            CREATE TABLE IF NOT EXISTS project_revisions (
                id TEXT PRIMARY KEY,
                project_slug TEXT NOT NULL,
                revision_no INTEGER NOT NULL,
                parent_revision_id TEXT,
                content_hash TEXT NOT NULL,
                changelog TEXT NOT NULL DEFAULT '',
                source_node TEXT NOT NULL DEFAULT '',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                changed_files_json TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                branch_name TEXT NOT NULL DEFAULT 'main',
                version_label TEXT NOT NULL DEFAULT '',
                is_release INTEGER NOT NULL DEFAULT 0,
                references_snapshot_json TEXT NOT NULL DEFAULT '',
                UNIQUE(project_slug, revision_no)
            );
            CREATE TABLE IF NOT EXISTS project_revision_files (
                revision_id TEXT NOT NULL,
                rel_path TEXT NOT NULL,
                blake3_hash TEXT NOT NULL,
                raw_size INTEGER NOT NULL,
                file_role TEXT NOT NULL DEFAULT 'other',
                is_executable INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (revision_id, rel_path)
            );
            CREATE TABLE IF NOT EXISTS project_references (
                id TEXT PRIMARY KEY,
                project_slug TEXT NOT NULL,
                ref_kind TEXT NOT NULL,
                role_label TEXT NOT NULL DEFAULT '',
                target_type TEXT NOT NULL DEFAULT 'asset',
                target_id TEXT NOT NULL DEFAULT '',
                target_commit_id TEXT NOT NULL DEFAULT '',
                target_branch TEXT NOT NULL DEFAULT '',
                display_name TEXT NOT NULL DEFAULT '',
                notes TEXT NOT NULL DEFAULT '',
                required INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_projects_deleted_updated ON projects(deleted_at, updated_at DESC);
            CREATE INDEX IF NOT EXISTS idx_project_revs_slug ON project_revisions(project_slug, revision_no DESC);
            CREATE INDEX IF NOT EXISTS idx_project_rev_files_hash ON project_revision_files(blake3_hash);
            CREATE INDEX IF NOT EXISTS idx_project_refs_slug_updated ON project_references(project_slug, updated_at DESC);

            -- v0.4.0 Project Version Management (branches & tags)
            CREATE TABLE IF NOT EXISTS project_refs (
                id TEXT PRIMARY KEY,
                project_slug TEXT NOT NULL,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                target_revision_id TEXT NOT NULL,
                is_protected INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(project_slug, kind, name)
            );
            CREATE INDEX IF NOT EXISTS idx_project_refs_slug_kind ON project_refs(project_slug, kind, name);
            CREATE INDEX IF NOT EXISTS idx_project_refs_target ON project_refs(target_revision_id);

            -- v0.4.3 Deletion tombstones for mirror sync reconciliation
            CREATE TABLE IF NOT EXISTS deletion_tombstones (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                deleted_at TEXT NOT NULL,
                PRIMARY KEY (entity_type, entity_id)
            );
            CREATE INDEX IF NOT EXISTS idx_deletion_tombstones_type_at ON deletion_tombstones(entity_type, deleted_at);
            ",
        )?;

        self.ensure_column("categories", "kind", "TEXT NOT NULL DEFAULT 'custom'")?;
        self.ensure_column("categories", "color", "TEXT NOT NULL DEFAULT '#38bdf8'")?;
        self.ensure_column("categories", "icon", "TEXT NOT NULL DEFAULT 'folder'")?;
        self.ensure_column("variants", "secondary_thumbnail_path", "TEXT")?;
        self.ensure_column("reference_meta", "skin_name", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column(
            "branch_compositions",
            "branch_role",
            "TEXT NOT NULL DEFAULT 'source'",
        )?;
        self.ensure_column("branch_compositions", "recipe_json", "TEXT")?;
        self.ensure_column("versions", "sync_state", "TEXT NOT NULL DEFAULT 'complete'")?;
        self.ensure_column("versions", "origin_node_id", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("versions", "origin_node_name", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("versions", "uploaded_files", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("versions", "total_files", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("versions", "uploaded_bytes", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("versions", "total_bytes", "INTEGER NOT NULL DEFAULT 0")?;
        self.ensure_column("versions", "sync_updated_at", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column(
            "skill_revisions",
            "changed_files_json",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column("projects", "active_branch", "TEXT NOT NULL DEFAULT 'main'")?;
        self.ensure_column(
            "project_revisions",
            "branch_name",
            "TEXT NOT NULL DEFAULT 'main'",
        )?;
        self.ensure_column(
            "project_revisions",
            "version_label",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "project_revisions",
            "is_release",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column(
            "project_revisions",
            "references_snapshot_json",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_versions_sync_state ON versions(sync_state)",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_reference_meta_char_skin ON reference_meta(character_name, skin_name)",
            [],
        )?;

        self.run_v2_idempotent_backfills()?;
        Ok(())
    }

    fn ensure_column(&self, table: &str, col: &str, col_def: &str) -> VaultResult<()> {
        let pragma = format!("PRAGMA table_info({table})");
        let mut stmt = self.conn.prepare(&pragma)?;
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        if !cols.iter().any(|c| c.eq_ignore_ascii_case(col)) {
            let alter = format!("ALTER TABLE {table} ADD COLUMN {col} {col_def}");
            self.conn.execute(&alter, [])?;
        }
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

            // Never resurrect a branch that was explicitly deleted via `delete_ref`!
            // If the most recent ref_log entry for this (asset, 'branch', name) recorded a deletion
            // (new_target_version_id IS NULL), skip backfilling it on DB reopen.
            let was_explicitly_deleted: bool = self
                .conn
                .query_row(
                    "SELECT CASE WHEN new_target_version_id IS NULL THEN 1 ELSE 0 END
                     FROM ref_log
                     WHERE asset_id = ?1 AND kind = 'branch' AND name = ?2
                     ORDER BY created_at DESC, rowid DESC
                     LIMIT 1",
                    params![asset_id, branch_name],
                    |row| Ok(row.get::<_, i64>(0)? != 0),
                )
                .optional()?
                .unwrap_or(false);
            if was_explicitly_deleted {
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

        // 5. Backfill default branch ref for existing v0.3.0 projects that already have revisions
        let mut proj_stmt = self.conn.prepare(
            "SELECT slug, current_revision_id, COALESCE(NULLIF(TRIM(active_branch), ''), 'main')
             FROM projects
             WHERE current_revision_id IS NOT NULL",
        )?;
        let proj_rows: Vec<(String, String, String)> = proj_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        drop(proj_stmt);

        for (slug, cur_rev_id, branch_name) in proj_rows {
            let rev_exists: bool = self
                .conn
                .query_row(
                    "SELECT 1 FROM project_revisions WHERE id = ?1 AND project_slug = ?2",
                    params![cur_rev_id, slug],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if !rev_exists {
                continue;
            }
            let ref_exists: bool = self
                .conn
                .query_row(
                    "SELECT 1 FROM project_refs WHERE project_slug = ?1 AND kind = 'branch' AND name = ?2",
                    params![slug, branch_name],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if ref_exists {
                continue;
            }
            let now = Utc::now().to_rfc3339();
            let ref_id = Uuid::new_v4().to_string();
            let is_protected = if branch_name == "main" { 1 } else { 0 };
            self.conn.execute(
                "INSERT OR IGNORE INTO project_refs (
                    id, project_slug, kind, name, target_revision_id, is_protected, created_at, updated_at
                 ) VALUES (?1, ?2, 'branch', ?3, ?4, ?5, ?6, ?7)",
                params![ref_id, slug, branch_name, cur_rev_id, is_protected, now, now],
            )?;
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
        self.upsert_variant_with_id(
            None,
            skin_id,
            name,
            work_dir,
            thumbnail_path,
            tags,
            pmx_stats,
            file_counts,
            savepoints_count,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_variant_with_id(
        &self,
        preferred_id: Option<&str>,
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
                "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at, secondary_thumbnail_path
                 FROM variants WHERE work_dir = ?1",
                params![work_dir],
                Self::map_variant,
            )
            .optional()?
            .or(self
                .conn
                .query_row(
                    "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at, secondary_thumbnail_path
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
            self.clear_deletion_tombstone("variant", &v.id)?;
            return Ok(v);
        }

        let id = match preferred_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => {
                let var_exists: Option<i64> = self
                    .conn
                    .query_row("SELECT 1 FROM variants WHERE id = ?1", params![pid], |row| {
                        row.get(0)
                    })
                    .optional()?;
                let asset_conflict: Option<i64> = self
                    .conn
                    .query_row(
                        "SELECT 1 FROM assets WHERE id = ?1 AND (legacy_variant_id IS NULL OR legacy_variant_id != ?1)",
                        params![pid],
                        |row| row.get(0),
                    )
                    .optional()?;
                if var_exists.is_some() || asset_conflict.is_some() {
                    Uuid::new_v4().to_string()
                } else {
                    pid.to_string()
                }
            }
            None => Uuid::new_v4().to_string(),
        };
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
        self.clear_deletion_tombstone("variant", &id)?;

        Ok(Variant {
            id,
            skin_id: skin_id.to_string(),
            name: name.to_string(),
            work_dir: work_dir.to_string(),
            active_version_id: None,
            thumbnail_path: thumbnail_path.map(|s| s.to_string()),
            secondary_thumbnail_path: None,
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
                "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at, secondary_thumbnail_path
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

    pub fn update_variant_secondary_thumbnail(
        &self,
        variant_id: &str,
        secondary_thumbnail_path: Option<&str>,
    ) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        let affected = self.conn.execute(
            "UPDATE variants SET secondary_thumbnail_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![secondary_thumbnail_path, now, variant_id],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Variant not found: {variant_id}"
            )));
        }
        Ok(())
    }

    pub fn clear_variant_primary_thumbnail(&self, variant_id: &str) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        let affected = self.conn.execute(
            "UPDATE variants SET thumbnail_path = NULL, updated_at = ?1 WHERE id = ?2",
            params![now, variant_id],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Variant not found: {variant_id}"
            )));
        }
        Ok(())
    }

    pub fn update_variant_metadata(
        &self,
        variant_id: &str,
        input: UpdateVariantInput,
    ) -> VaultResult<VariantSummary> {
        let own_tx = self.conn.is_autocommit();
        if own_tx {
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
        } else {
            self.conn
                .execute_batch("SAVEPOINT update_variant_metadata")?;
        }
        let tx_res: VaultResult<()> = (|| {
            let (cur_char, cur_skin, cur_var) =
                self.get_character_and_skin_for_variant(variant_id)?;
            let old_skin_id = cur_skin.id.clone();
            let old_character_id = cur_char.id.clone();
            let old_thumb = cur_var.thumbnail_path.clone();
            let old_sec_thumb = cur_var.secondary_thumbnail_path.clone();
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
                self.upsert_character(
                    &target_char_name,
                    None,
                    None,
                    cur_var.thumbnail_path.as_deref(),
                )?
            } else {
                cur_char
            };

            let target_skin =
                if target_skin_name != cur_skin.name || target_char.id != cur_skin.character_id {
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

            if target_skin.id != old_skin_id {
                self.prune_vacated_parent_and_reseed_cover_in_tx(
                    &old_skin_id,
                    if target_char.id != old_character_id {
                        Some(old_character_id.as_str())
                    } else {
                        None
                    },
                    old_thumb.as_deref(),
                    old_sec_thumb.as_deref(),
                    &now,
                )?;
            }

            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                if own_tx {
                    self.conn.execute_batch("COMMIT")?;
                } else {
                    self.conn
                        .execute_batch("RELEASE SAVEPOINT update_variant_metadata")?;
                }
            }
            Err(err) => {
                if own_tx {
                    let _ = self.conn.execute_batch("ROLLBACK");
                } else {
                    let _ = self.conn.execute_batch(
                        "ROLLBACK TO SAVEPOINT update_variant_metadata; RELEASE SAVEPOINT update_variant_metadata",
                    );
                }
                return Err(err);
            }
        }

        self.get_variant_summary(variant_id)
    }

    fn prune_vacated_parent_and_reseed_cover_in_tx(
        &self,
        skin_id: &str,
        character_id: Option<&str>,
        removed_thumb: Option<&str>,
        removed_sec_thumb: Option<&str>,
        now: &str,
    ) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM skins WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM variants WHERE skin_id = ?1)",
            params![skin_id],
        )?;
        if let Some(cid) = character_id {
            let char_deleted = self.conn.execute(
                "DELETE FROM characters WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM skins WHERE character_id = ?1)",
                params![cid],
            )?;
            if char_deleted == 0 {
                let cur_cover: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT cover_path FROM characters WHERE id = ?1",
                        params![cid],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                let cur_cover_trimmed = cur_cover
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let del_thumb = removed_thumb.map(str::trim).filter(|s| !s.is_empty());
                let del_sec = removed_sec_thumb.map(str::trim).filter(|s| !s.is_empty());
                if let Some(cover) = cur_cover_trimmed {
                    if Some(cover) == del_thumb || Some(cover) == del_sec {
                        let replacement: Option<String> = self
                            .conn
                            .query_row(
                                "SELECT v.thumbnail_path
                                 FROM variants v
                                 JOIN skins s ON s.id = v.skin_id
                                 WHERE s.character_id = ?1
                                   AND v.thumbnail_path IS NOT NULL
                                   AND TRIM(v.thumbnail_path) != ''
                                 ORDER BY v.updated_at DESC, v.id ASC
                                 LIMIT 1",
                                params![cid],
                                |row| row.get(0),
                            )
                            .optional()?;
                        self.conn.execute(
                            "UPDATE characters SET cover_path = ?1, updated_at = ?2 WHERE id = ?3",
                            params![replacement, now, cid],
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn delete_variant(&self, variant_id: &str, force: bool) -> VaultResult<()> {
        self.delete_variant_with_tombstone(variant_id, force, true)
    }

    pub fn delete_variant_with_tombstone(
        &self,
        variant_id: &str,
        force: bool,
        record_tombstone: bool,
    ) -> VaultResult<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let variant = self.get_variant(variant_id)?;
            let skin_id = variant.skin_id;
            let character_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT character_id FROM skins WHERE id = ?1",
                    params![skin_id],
                    |row| row.get(0),
                )
                .optional()?;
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
            let external_blockers = self.list_variant_external_blockers(variant_id)?;
            if !external_blockers.is_empty() {
                return Err(VaultError::Conflict(format!(
                    "Variant {variant_id} is referenced by other assets or active jobs: {}",
                    external_blockers.join("; ")
                )));
            }
            let deleted_commit_ids: Vec<String> = if record_tombstone {
                let mut stmt = self
                    .conn
                    .prepare("SELECT id FROM versions WHERE variant_id = ?1")?;
                let rows = stmt.query_map(params![variant_id], |row| row.get::<_, String>(0))?;
                let mut ids = Vec::new();
                for r in rows {
                    ids.push(r?);
                }
                ids
            } else {
                Vec::new()
            };
            // Remove this asset's refs and self-owned provenance rows in the same transaction
            // as its backing variant (external references were already rejected above).
            // Deleting self-owned rows upfront avoids immediate ON DELETE RESTRICT failures
            // when a same-variant commit references an earlier same-variant commit or asset.
            self.conn.execute(
                "DELETE FROM refs WHERE asset_id IN (SELECT id FROM assets WHERE legacy_variant_id = ?1)",
                params![variant_id],
            )?;
            self.conn.execute(
                "DELETE FROM dependencies WHERE owner_commit_id IN (SELECT id FROM versions WHERE variant_id = ?1)",
                params![variant_id],
            )?;
            self.conn.execute(
                "DELETE FROM assembly_slots WHERE owner_commit_id IN (SELECT id FROM versions WHERE variant_id = ?1)",
                params![variant_id],
            )?;
            self.conn
                .execute("DELETE FROM variants WHERE id = ?1", params![variant_id])?;
            let now_cover = Utc::now().to_rfc3339();
            self.prune_vacated_parent_and_reseed_cover_in_tx(
                &skin_id,
                character_id.as_deref(),
                variant.thumbnail_path.as_deref(),
                variant.secondary_thumbnail_path.as_deref(),
                &now_cover,
            )?;
            if record_tombstone {
                let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
                self.conn.execute(
                    "INSERT INTO deletion_tombstones (entity_type, entity_id, deleted_at)
                     VALUES ('variant', ?1, ?2)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET deleted_at = excluded.deleted_at",
                    params![variant_id, now],
                )?;
                for cid in &deleted_commit_ids {
                    self.conn.execute(
                        "INSERT INTO deletion_tombstones (entity_type, entity_id, deleted_at)
                         VALUES ('commit', ?1, ?2)
                         ON CONFLICT(entity_type, entity_id) DO UPDATE SET deleted_at = excluded.deleted_at",
                        params![cid, now],
                    )?;
                }
            }
            self.recompute_blob_ref_counts()?;
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub(crate) fn clear_deletion_tombstone(
        &self,
        entity_type: &str,
        entity_id: &str,
    ) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM deletion_tombstones WHERE entity_type = ?1 AND entity_id = ?2",
            params![entity_type, entity_id],
        )?;
        Ok(())
    }

    pub fn list_deletion_tombstones(
        &self,
        entity_type: &str,
        since: Option<&str>,
    ) -> VaultResult<Vec<String>> {
        let live_guard = match entity_type {
            "variant" => " AND NOT EXISTS (SELECT 1 FROM variants v WHERE v.id = deletion_tombstones.entity_id)",
            "commit" => " AND NOT EXISTS (SELECT 1 FROM versions v WHERE v.id = deletion_tombstones.entity_id)",
            _ => "",
        };
        if let Some(s) = since.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(since_dt) = chrono::DateTime::parse_from_rfc3339(s) {
                let since_utc = since_dt.with_timezone(&Utc);
                let sql = format!(
                    "SELECT entity_id, deleted_at FROM deletion_tombstones
                     WHERE entity_type = ?1{live_guard}"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params![entity_type], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                let mut matched: Vec<(Option<chrono::DateTime<Utc>>, String, String)> = Vec::new();
                for r in rows {
                    let (entity_id, deleted_at) = r?;
                    match chrono::DateTime::parse_from_rfc3339(deleted_at.trim()) {
                        Ok(dt) => {
                            let dt_utc = dt.with_timezone(&Utc);
                            if dt_utc >= since_utc {
                                matched.push((Some(dt_utc), deleted_at, entity_id));
                            }
                        }
                        Err(_) => {
                            if deleted_at.as_str() >= s {
                                matched.push((None, deleted_at, entity_id));
                            }
                        }
                    }
                }
                matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
                return Ok(matched.into_iter().map(|(_, _, id)| id).collect());
            }
            let sql = format!(
                "SELECT entity_id FROM deletion_tombstones
                 WHERE entity_type = ?1 AND deleted_at >= ?2{live_guard}
                 ORDER BY deleted_at ASC, entity_id ASC"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![entity_type, s], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        } else {
            let sql = format!(
                "SELECT entity_id, deleted_at FROM deletion_tombstones
                 WHERE entity_type = ?1{live_guard}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![entity_type], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut matched: Vec<(Option<chrono::DateTime<Utc>>, String, String)> = Vec::new();
            for r in rows {
                let (entity_id, deleted_at) = r?;
                let parsed = chrono::DateTime::parse_from_rfc3339(deleted_at.trim())
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc));
                matched.push((parsed, deleted_at, entity_id));
            }
            matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
            Ok(matched.into_iter().map(|(_, _, id)| id).collect())
        }
    }

    /// Checks whether any version belonging to `variant_id` is locked by another asset's
    /// dependencies/assembly_slots/media_tracks or by an active job lease.
    pub fn list_variant_external_blockers(&self, variant_id: &str) -> VaultResult<Vec<String>> {
        let mut blockers = Vec::new();
        let dep_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM dependencies d
             JOIN versions ov ON ov.id = d.owner_commit_id
             LEFT JOIN versions tv ON tv.id = d.target_commit_id
             WHERE ov.variant_id != ?1
               AND (
                   tv.variant_id = ?1
                   OR d.target_asset_id IN (SELECT id FROM assets WHERE legacy_variant_id = ?1)
               )",
            params![variant_id],
            |row| row.get(0),
        )?;
        if dep_cnt > 0 {
            blockers.push(format!("被其他资产依赖锁定 ({dep_cnt} 处)"));
        }
        let asm_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM assembly_slots a
             JOIN versions ov ON ov.id = a.owner_commit_id
             LEFT JOIN versions tv ON tv.id = a.target_commit_id
             WHERE ov.variant_id != ?1
               AND (
                   tv.variant_id = ?1
                   OR a.target_asset_id IN (SELECT id FROM assets WHERE legacy_variant_id = ?1)
               )",
            params![variant_id],
            |row| row.get(0),
        )?;
        if asm_cnt > 0 {
            blockers.push(format!("被换装搭配槽位锁定 ({asm_cnt} 处)"));
        }
        let media_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM media_tracks m
             JOIN versions pv ON pv.id = m.project_commit_id
             LEFT JOIN versions tv ON tv.id = m.target_commit_id
             WHERE pv.variant_id != ?1
               AND (
                   tv.variant_id = ?1
                   OR (m.target_asset_id IS NOT NULL AND m.target_asset_id IN (SELECT id FROM assets WHERE legacy_variant_id = ?1))
               )",
            params![variant_id],
            |row| row.get(0),
        )?;
        if media_cnt > 0 {
            blockers.push(format!("被演出轨道锁定 ({media_cnt} 处)"));
        }
        let now = Utc::now().to_rfc3339();
        let lease_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM leases l
             JOIN versions v ON v.id = l.commit_id
             WHERE v.variant_id = ?1 AND l.expires_at > ?2",
            params![variant_id, now],
            |row| row.get(0),
        )?;
        if lease_cnt > 0 {
            blockers.push(format!("被活动任务租约锁定 ({lease_cnt} 项)"));
        }
        Ok(blockers)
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
            "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at, secondary_thumbnail_path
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
            "SELECT id, skin_id, name, work_dir, active_version_id, thumbnail_path, tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at, secondary_thumbnail_path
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

        // Precompute version counts, active/latest version info, and thumbnail fallback hashes
        // in 3 grouped SQL queries instead of 2–3 queries per variant.
        let variant_stats_map = self.load_variant_version_stats_map()?;
        let (version_info_by_id, latest_info_by_variant) = self.load_version_active_info_maps()?;
        let mut needed_thumb_vids: Vec<String> = Vec::new();
        let mut needed_thumb_seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for ch in &characters {
            if ch.name.starts_with('_') {
                continue;
            }
            if let Some(ch_skins) = skins_by_char.get(&ch.id) {
                for sk in ch_skins {
                    if let Some(sk_variants) = variants_by_skin.get(&sk.id) {
                        for v in sk_variants {
                            let existing_count = usize::from(
                                v.thumbnail_path
                                    .as_deref()
                                    .map(|s| !s.trim().is_empty())
                                    .unwrap_or(false),
                            ) + usize::from(
                                v.secondary_thumbnail_path
                                    .as_deref()
                                    .map(|s| !s.trim().is_empty())
                                    .unwrap_or(false),
                            );
                            if existing_count < 2 {
                                let resolved_vid = v
                                    .active_version_id
                                    .as_deref()
                                    .and_then(|aid| version_info_by_id.get(aid).map(|i| i.0.as_str()))
                                    .or_else(|| latest_info_by_variant.get(&v.id).map(|i| i.0.as_str()));
                                if let Some(vid) = resolved_vid {
                                    if needed_thumb_seen.insert(vid.to_string()) {
                                        needed_thumb_vids.push(vid.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let thumb_hashes_by_vid = self.load_thumbnail_hashes_by_version(&needed_thumb_vids)?;

        let mut character_nodes = Vec::with_capacity(characters.len());
        for ch in characters {
            // Keep internal standalone asset containers (`_部件库`, `_动作与音频`, `_换装搭配`, `_演出工程`)
            // out of the character tree so non-character assets are never forced into fake characters!
            if ch.name.starts_with('_') {
                continue;
            }
            let ch_skins = skins_by_char.remove(&ch.id).unwrap_or_default();
            let mut skin_nodes = Vec::with_capacity(ch_skins.len());
            for sk in ch_skins {
                let sk_variants = variants_by_skin.remove(&sk.id).unwrap_or_default();
                let mut variant_summaries = Vec::with_capacity(sk_variants.len());
                for v in sk_variants {
                    let summary = Self::assemble_variant_summary(
                        v,
                        ch.id.clone(),
                        ch.name.clone(),
                        sk.name.clone(),
                        &variant_stats_map,
                        &version_info_by_id,
                        &latest_info_by_variant,
                        &thumb_hashes_by_vid,
                    );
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

    fn load_variant_version_stats_map(&self) -> VaultResult<HashMap<String, (u64, bool)>> {
        let mut stmt = self.conn.prepare(
            "SELECT variant_id, COUNT(*), COALESCE(MAX(is_release), 0)
             FROM versions
             GROUP BY variant_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u64,
                row.get::<_, i64>(2)? != 0,
            ))
        })?;
        let mut map = HashMap::new();
        for r in rows {
            let (vid, cnt, has_rel) = r?;
            map.insert(vid, (cnt, has_rel));
        }
        Ok(map)
    }

    #[allow(clippy::type_complexity)]
    fn load_version_active_info_maps(
        &self,
    ) -> VaultResult<(
        HashMap<String, (String, String, bool, String)>,
        HashMap<String, (String, String, bool, String)>,
    )> {
        let mut stmt = self.conn.prepare(
            "SELECT id, variant_id, version_label, is_release, message
             FROM versions
             ORDER BY created_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? != 0,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut by_id = HashMap::new();
        let mut latest_by_variant = HashMap::new();
        for r in rows {
            let (id, variant_id, label, is_rel, msg) = r?;
            let tuple = (id.clone(), label, is_rel, msg);
            latest_by_variant.entry(variant_id).or_insert_with(|| tuple.clone());
            by_id.insert(id, tuple);
        }
        Ok((by_id, latest_by_variant))
    }

    fn load_thumbnail_hashes_by_version(
        &self,
        version_ids: &[String],
    ) -> VaultResult<HashMap<String, Vec<String>>> {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        if version_ids.is_empty() {
            return Ok(map);
        }
        for chunk in version_ids.chunks(500) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT version_id, blake3_hash FROM version_files
                 WHERE role = 'thumbnail' AND version_id IN ({placeholders})
                 ORDER BY version_id ASC, rel_path ASC"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let params_refs: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(params_refs.as_slice(), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for r in rows {
                let (vid, hash) = r?;
                let list = map.entry(vid).or_default();
                if list.len() < 4 {
                    list.push(hash);
                }
            }
        }
        Ok(map)
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble_variant_summary(
        v: Variant,
        character_id: String,
        character_name: String,
        skin_name: String,
        variant_stats_map: &HashMap<String, (u64, bool)>,
        version_info_by_id: &HashMap<String, (String, String, bool, String)>,
        latest_info_by_variant: &HashMap<String, (String, String, bool, String)>,
        thumb_hashes_by_vid: &HashMap<String, Vec<String>>,
    ) -> VariantSummary {
        let (version_count, has_release) = variant_stats_map
            .get(&v.id)
            .copied()
            .unwrap_or((0, false));

        let active_info = if let Some(ref active_id) = v.active_version_id {
            version_info_by_id.get(active_id)
        } else {
            latest_info_by_variant.get(&v.id)
        };

        let (resolved_ver_id, current_version_label, is_release, latest_message) = match active_info
        {
            Some((vid, label, rel, msg)) => (
                Some(vid.as_str()),
                Some(label.clone()),
                *rel,
                if msg.is_empty() {
                    None
                } else {
                    Some(msg.clone())
                },
            ),
            None => (None, None, false, None),
        };

        let mut preview_images: Vec<String> = Vec::with_capacity(2);
        if let Some(ref p) = v.thumbnail_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !preview_images.iter().any(|x| x == trimmed) {
                preview_images.push(trimmed.to_string());
            }
        }
        if let Some(ref p) = v.secondary_thumbnail_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !preview_images.iter().any(|x| x == trimmed) {
                preview_images.push(trimmed.to_string());
            }
        }
        if preview_images.len() < 2 {
            if let Some(vid) = resolved_ver_id {
                if let Some(hashes) = thumb_hashes_by_vid.get(vid) {
                    for hash in hashes {
                        let h = hash.trim();
                        if h.is_empty() {
                            continue;
                        }
                        let url = format!("/api/blobs/{h}");
                        if !preview_images.iter().any(|x| x == &url) {
                            preview_images.push(url);
                        }
                        if preview_images.len() >= 2 {
                            break;
                        }
                    }
                }
            }
        }

        VariantSummary {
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
            has_release,
            version_count,
            thumbnail_path: v.thumbnail_path,
            secondary_thumbnail_path: v.secondary_thumbnail_path,
            preview_images,
            tags: v.tags,
            pmx_stats: v.pmx_stats,
            file_counts: v.file_counts,
            has_save_points: v.savepoints_count > 0,
            save_points_count: v.savepoints_count,
            latest_message,
            created_at: v.created_at,
            updated_at: v.updated_at,
        }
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

        let active_info: Option<(String, String, bool, String)> = if let Some(ref active_id) = v.active_version_id {
            self.conn
                .query_row(
                    "SELECT id, version_label, is_release, message FROM versions WHERE id = ?1",
                    params![active_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)? != 0,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?
        } else {
            self.conn
                .query_row(
                    "SELECT id, version_label, is_release, message FROM versions WHERE variant_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![v.id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)? != 0,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?
        };

        let (resolved_ver_id, current_version_label, is_release, latest_message) = match active_info {
            Some((vid, label, rel, msg)) => (
                Some(vid),
                Some(label),
                rel,
                if msg.is_empty() { None } else { Some(msg) },
            ),
            None => (None, None, false, None),
        };

        // Aggregate ordered, deduplicated previewImages: [thumbnailPath, secondaryThumbnailPath],
        // and when < 2 entries, auto-append archived role=='thumbnail' CAS blobs from the active version!
        let mut preview_images: Vec<String> = Vec::with_capacity(2);
        if let Some(ref p) = v.thumbnail_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !preview_images.iter().any(|x| x == trimmed) {
                preview_images.push(trimmed.to_string());
            }
        }
        if let Some(ref p) = v.secondary_thumbnail_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !preview_images.iter().any(|x| x == trimmed) {
                preview_images.push(trimmed.to_string());
            }
        }
        if preview_images.len() < 2 {
            if let Some(ref vid) = resolved_ver_id {
                if let Ok(mut stmt) = self.conn.prepare(
                    "SELECT blake3_hash FROM version_files
                     WHERE version_id = ?1 AND role = 'thumbnail'
                     ORDER BY rel_path ASC LIMIT 4",
                ) {
                    if let Ok(rows) = stmt.query_map(params![vid], |row| row.get::<_, String>(0)) {
                        for hash_res in rows.flatten() {
                            let h = hash_res.trim();
                            if h.is_empty() {
                                continue;
                            }
                            let url = format!("/api/blobs/{h}");
                            if !preview_images.iter().any(|x| x == &url) {
                                preview_images.push(url);
                            }
                            if preview_images.len() >= 2 {
                                break;
                            }
                        }
                    }
                }
            }
        }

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
            secondary_thumbnail_path: v.secondary_thumbnail_path,
            preview_images,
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
        let (total_blobs, whole_blob_stored_bytes): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN compression != 'chunked' THEN stored_size ELSE 0 END), 0) FROM blobs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let chunk_stored_bytes: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(stored_size), 0) FROM chunks",
            [],
            |row| row.get(0),
        )?;
        let total_stored_bytes = whole_blob_stored_bytes + chunk_stored_bytes;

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

    /// Ensures multiple blob rows (and their `whole_blob` `file_layouts` rows) exist in SQLite
    /// inside a single `BEGIN IMMEDIATE ... COMMIT` transaction using cached prepared statements.
    pub fn ensure_blobs_present_batch(
        &self,
        items: &[(String, u64, u64, CompressionKind)],
    ) -> VaultResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            let mut blob_stmt = self.conn.prepare_cached(
                "INSERT OR IGNORE INTO blobs (blake3_hash, raw_size, stored_size, compression, ref_count, created_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            )?;
            let mut layout_stmt = self.conn.prepare_cached(
                "INSERT OR IGNORE INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
                 VALUES (?1, ?2, 'whole_blob', ?1, NULL, ?3)",
            )?;
            for (blake3_hash, raw_size, stored_size, compression) in items {
                let raw_i64 = i64::try_from(*raw_size).map_err(|_| {
                    VaultError::InvalidArgument(format!(
                        "raw_size exceeds i64 range for blob '{blake3_hash}'"
                    ))
                })?;
                let stored_i64 = i64::try_from(*stored_size).map_err(|_| {
                    VaultError::InvalidArgument(format!(
                        "stored_size exceeds i64 range for blob '{blake3_hash}'"
                    ))
                })?;
                blob_stmt.execute(params![
                    blake3_hash,
                    raw_i64,
                    stored_i64,
                    compression.as_str(),
                    &now,
                ])?;
                layout_stmt.execute(params![blake3_hash, raw_i64, &now])?;
            }
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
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

    /// Recomputes accurate `ref_count` for all blobs from `version_files`,
    /// `tool_bundle_files`, `skill_revision_files`, and active `project_revision_files`
    /// and returns unreferenced blobs.
    pub fn recompute_blob_ref_counts(&self) -> VaultResult<Vec<BlobRecord>> {
        self.conn.execute(
            "UPDATE blobs
             SET ref_count = (
                 SELECT COUNT(*) FROM version_files vf WHERE vf.blake3_hash = blobs.blake3_hash
             ) + (
                 SELECT COUNT(*) FROM tool_bundle_files tbf WHERE tbf.blake3_hash = blobs.blake3_hash
             ) + (
                 SELECT COUNT(*) FROM skill_revision_files srf WHERE srf.blake3_hash = blobs.blake3_hash
             ) + (
                 SELECT COUNT(*)
                 FROM project_revision_files prf
                 JOIN project_revisions pr ON pr.id = prf.revision_id
                 JOIN projects p ON p.slug = pr.project_slug
                 WHERE prf.blake3_hash = blobs.blake3_hash AND p.deleted_at IS NULL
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
        let affected = self.conn.execute(
            "DELETE FROM blobs WHERE blake3_hash = ?1 AND ref_count <= 0",
            params![blake3_hash],
        )?;
        if affected > 0 {
            let _ = self.conn.execute(
                "DELETE FROM blob_access_lru WHERE blake3_hash = ?1",
                params![blake3_hash],
            );
        }
        Ok(())
    }

    /// Deletes a blob catalog row (and its `blob_access_lru` entry) only when `ref_count <= 0`
    /// and zero references remain in `version_files`, `skill_revision_files`, `tool_bundle_files`,
    /// active `project_revision_files`, or active `placeholder`/`uploading` `pending_commit_files`.
    /// Returns `true` iff the row was deleted.
    pub fn delete_blob_record_if_unreferenced(&self, blake3_hash: &str) -> VaultResult<bool> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        if hash.is_empty() {
            return Ok(false);
        }
        let vf_refs: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM version_files WHERE blake3_hash = ?1",
            params![hash],
            |row| row.get(0),
        )?;
        if vf_refs > 0 {
            return Ok(false);
        }
        let skill_refs: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM skill_revision_files WHERE blake3_hash = ?1",
            params![hash],
            |row| row.get(0),
        )?;
        if skill_refs > 0 {
            return Ok(false);
        }
        let tool_refs: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tool_bundle_files WHERE blake3_hash = ?1",
            params![hash],
            |row| row.get(0),
        )?;
        if tool_refs > 0 {
            return Ok(false);
        }
        let project_refs: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM project_revision_files prf
             JOIN project_revisions pr ON pr.id = prf.revision_id
             JOIN projects p ON p.slug = pr.project_slug
             WHERE prf.blake3_hash = ?1 AND p.deleted_at IS NULL",
            params![hash],
            |row| row.get(0),
        )?;
        if project_refs > 0 {
            return Ok(false);
        }
        let pending_refs: i64 = self.conn.query_row(
            "SELECT COUNT(*)
             FROM pending_commit_files pcf
             JOIN versions v ON v.id = pcf.commit_id
             WHERE pcf.blake3_hash = ?1 AND v.sync_state IN ('placeholder', 'uploading')",
            params![hash],
            |row| row.get(0),
        )?;
        if pending_refs > 0 {
            return Ok(false);
        }
        let affected = self.conn.execute(
            "DELETE FROM blobs WHERE blake3_hash = ?1 AND ref_count <= 0",
            params![hash],
        )?;
        if affected > 0 {
            self.conn.execute(
                "DELETE FROM blob_access_lru WHERE blake3_hash = ?1",
                params![hash],
            )?;
            Ok(true)
        } else {
            Ok(false)
        }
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
                total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                sync_state, origin_node_id, origin_node_name,
                uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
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
                v.created_at,
                v.sync_state.as_str(),
                v.origin_node_id,
                v.origin_node_name,
                v.uploaded_files as i64,
                v.total_files as i64,
                v.uploaded_bytes as i64,
                v.total_bytes as i64,
                v.sync_updated_at,
            ],
        )?;
        self.clear_deletion_tombstone("commit", &v.id)?;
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
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                        sync_state, origin_node_id, origin_node_name,
                        uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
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
                    total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                    sync_state, origin_node_id, origin_node_name,
                    uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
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
                    total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                    sync_state, origin_node_id, origin_node_name,
                    uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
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
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                        sync_state, origin_node_id, origin_node_name,
                        uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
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

    pub fn update_version_metadata(
        &self,
        version_id: &str,
        version_label: Option<&str>,
        message: Option<&str>,
        is_release: Option<bool>,
    ) -> VaultResult<Version> {
        let existing = self.get_version(version_id)?;
        let final_label = version_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or(existing.version_label);
        let final_message = message
            .map(|s| s.trim().to_string())
            .unwrap_or(existing.message);
        let final_release = is_release.unwrap_or(existing.is_release);
        self.conn.execute(
            "UPDATE versions SET version_label = ?1, message = ?2, is_release = ?3 WHERE id = ?4",
            params![
                final_label,
                final_message,
                if final_release { 1 } else { 0 },
                version_id
            ],
        )?;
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

        let (
            mut character_name,
            mut skin_name,
            work_dir,
            thumbnail_path,
            secondary_thumbnail_path,
            preview_images,
            tags,
            pmx_stats,
            version_count,
        ) = if let Some(ref vid) = legacy_variant_id {
            let summary = self.get_variant_summary(vid)?;
            (
                Some(summary.character_name),
                Some(summary.skin_name),
                Some(summary.work_dir),
                summary.thumbnail_path,
                summary.secondary_thumbnail_path,
                summary.preview_images,
                summary.tags,
                summary.pmx_stats,
                summary.version_count,
            )
        } else {
            (None, None, None, None, None, Vec::new(), Vec::new(), None, 0)
        };

        if kind == "reference" {
            if let Ok(Some(rmeta)) = self.get_reference_meta(&asset_id) {
                let c = rmeta.character_name.trim();
                character_name = if c.is_empty() {
                    None
                } else {
                    Some(c.to_string())
                };
                let s = rmeta.skin_name.trim();
                skin_name = if s.is_empty() {
                    None
                } else {
                    Some(s.to_string())
                };
            } else {
                if character_name.as_deref() == Some("_参考图库") {
                    character_name = None;
                }
                if skin_name.as_deref() == Some("参考图集") {
                    skin_name = None;
                }
            }
        }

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

        let mut cat_stmt = self.conn.prepare(
            "SELECT category_id FROM asset_categories WHERE asset_id = ?1 ORDER BY category_id ASC",
        )?;
        let category_ids: Vec<String> = cat_stmt
            .query_map(params![asset_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        drop(cat_stmt);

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
            secondary_thumbnail_path,
            preview_images,
            tags,
            pmx_stats,
            version_count,
            branch_count: branch_count.max(0) as u64,
            tag_count: tag_count.max(0) as u64,
            availability,
            category_ids,
            created_at,
            updated_at,
        })
    }

    pub fn list_assets(&self) -> VaultResult<Vec<AssetRecord>> {
        self.list_assets_internal(None)
    }

    pub fn list_assets_by_kind(&self, kind: &str) -> VaultResult<Vec<AssetRecord>> {
        self.list_assets_internal(Some(kind))
    }

    fn list_assets_internal(&self, kind_filter: Option<&str>) -> VaultResult<Vec<AssetRecord>> {
        // 1. Grouped ref counts across all assets
        let mut ref_stmt = self.conn.prepare(
            "SELECT asset_id,
                    COALESCE(SUM(CASE WHEN kind = 'branch' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 'tag' THEN 1 ELSE 0 END), 0)
             FROM refs
             GROUP BY asset_id",
        )?;
        let mut ref_counts: HashMap<String, (u64, u64)> = HashMap::new();
        for r in ref_stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u64,
                row.get::<_, i64>(2)?.max(0) as u64,
            ))
        })? {
            let (aid, b, t) = r?;
            ref_counts.insert(aid, (b, t));
        }
        drop(ref_stmt);

        // 2. Grouped asset categories
        let mut cat_stmt = self.conn.prepare(
            "SELECT asset_id, category_id
             FROM asset_categories
             ORDER BY asset_id ASC, category_id ASC",
        )?;
        let mut categories_by_asset: HashMap<String, Vec<String>> = HashMap::new();
        for r in cat_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (aid, cid) = r?;
            categories_by_asset.entry(aid).or_default().push(cid);
        }
        drop(cat_stmt);

        // 3. Batch version stats, active/latest version info
        let variant_stats_map = self.load_variant_version_stats_map()?;
        let (version_info_by_id, latest_info_by_variant) = self.load_version_active_info_maps()?;

        // 4. Single joined query for assets + variant + skin + character + reference_meta
        let sql = if kind_filter.is_some() {
            "SELECT a.id, a.kind, a.name, a.legacy_variant_id, a.origin, a.status,
                    a.workspace_id, a.created_at, a.updated_at,
                    v.id, v.skin_id, v.name, v.work_dir, v.active_version_id, v.thumbnail_path,
                    v.tags_json, v.pmx_stats_json, v.file_counts_json, v.savepoints_count,
                    v.created_at, v.updated_at, v.secondary_thumbnail_path,
                    c.id, c.name, s.name,
                    rm.character_name, rm.skin_name
             FROM assets a
             LEFT JOIN variants v ON v.id = a.legacy_variant_id
             LEFT JOIN skins s ON s.id = v.skin_id
             LEFT JOIN characters c ON c.id = s.character_id
             LEFT JOIN reference_meta rm ON rm.asset_id = a.id
             WHERE a.kind = ?1
             ORDER BY a.updated_at DESC, a.name ASC"
        } else {
            "SELECT a.id, a.kind, a.name, a.legacy_variant_id, a.origin, a.status,
                    a.workspace_id, a.created_at, a.updated_at,
                    v.id, v.skin_id, v.name, v.work_dir, v.active_version_id, v.thumbnail_path,
                    v.tags_json, v.pmx_stats_json, v.file_counts_json, v.savepoints_count,
                    v.created_at, v.updated_at, v.secondary_thumbnail_path,
                    c.id, c.name, s.name,
                    rm.character_name, rm.skin_name
             FROM assets a
             LEFT JOIN variants v ON v.id = a.legacy_variant_id
             LEFT JOIN skins s ON s.id = v.skin_id
             LEFT JOIN characters c ON c.id = s.character_id
             LEFT JOIN reference_meta rm ON rm.asset_id = a.id
             ORDER BY a.updated_at DESC, a.name ASC"
        };

        struct RawAssetRow {
            id: String,
            kind: String,
            name: String,
            legacy_variant_id: Option<String>,
            origin: String,
            status: String,
            workspace_id: Option<String>,
            created_at: String,
            updated_at: String,
            variant: Option<(Variant, String, String, String)>,
            ref_char_name: Option<String>,
            ref_skin_name: Option<String>,
        }

        let mut stmt = self.conn.prepare(sql)?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<RawAssetRow> {
            let var_id: Option<String> = row.get(9)?;
            let variant = if let Some(vid) = var_id {
                let tags_json: String = row.get(15)?;
                let pmx_stats_json: Option<String> = row.get(16)?;
                let file_counts_json: String = row.get(17)?;
                let savepoints_count: i64 = row.get(18)?;
                let v = Variant {
                    id: vid,
                    skin_id: row.get(10)?,
                    name: row.get(11)?,
                    work_dir: row.get(12)?,
                    active_version_id: row.get(13)?,
                    thumbnail_path: row.get(14)?,
                    secondary_thumbnail_path: row.get(21)?,
                    tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                    pmx_stats: pmx_stats_json
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok()),
                    file_counts: serde_json::from_str(&file_counts_json).unwrap_or_default(),
                    savepoints_count: savepoints_count.max(0) as u64,
                    created_at: row.get(19)?,
                    updated_at: row.get(20)?,
                };
                Some((v, row.get(22)?, row.get(23)?, row.get(24)?))
            } else {
                None
            };
            Ok(RawAssetRow {
                id: row.get(0)?,
                kind: row.get(1)?,
                name: row.get(2)?,
                legacy_variant_id: row.get(3)?,
                origin: row.get(4)?,
                status: row.get(5)?,
                workspace_id: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                variant,
                ref_char_name: row.get(25)?,
                ref_skin_name: row.get(26)?,
            })
        };

        let raw_rows: Vec<RawAssetRow> = if let Some(k) = kind_filter {
            stmt.query_map(params![k], map_row)?
                .collect::<Result<_, _>>()?
        } else {
            stmt.query_map([], map_row)?.collect::<Result<_, _>>()?
        };
        drop(stmt);

        // 5. Batch thumbnail fallback hashes ONLY for versions that need < 2 preview images
        let mut needed_thumb_vids: Vec<String> = Vec::new();
        let mut needed_thumb_seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for raw in &raw_rows {
            if let Some((ref v, _, _, _)) = raw.variant {
                let existing_count = usize::from(
                    v.thumbnail_path
                        .as_deref()
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false),
                ) + usize::from(
                    v.secondary_thumbnail_path
                        .as_deref()
                        .map(|s| !s.trim().is_empty())
                        .unwrap_or(false),
                );
                if existing_count < 2 {
                    let resolved_vid = v
                        .active_version_id
                        .as_deref()
                        .and_then(|aid| version_info_by_id.get(aid).map(|i| i.0.as_str()))
                        .or_else(|| latest_info_by_variant.get(&v.id).map(|i| i.0.as_str()));
                    if let Some(vid) = resolved_vid {
                        if needed_thumb_seen.insert(vid.to_string()) {
                            needed_thumb_vids.push(vid.to_string());
                        }
                    }
                }
            }
        }
        let thumb_hashes_by_vid = self.load_thumbnail_hashes_by_version(&needed_thumb_vids)?;

        // 6. Assemble AssetRecords with per-call work_dir `is_dir()` cache
        let mut dir_exists_cache: HashMap<String, bool> = HashMap::new();
        let mut out = Vec::with_capacity(raw_rows.len());
        for raw in raw_rows {
            let (branch_count, tag_count) = ref_counts.get(&raw.id).copied().unwrap_or((0, 0));
            let (
                mut character_name,
                mut skin_name,
                work_dir,
                thumbnail_path,
                secondary_thumbnail_path,
                preview_images,
                tags,
                pmx_stats,
                version_count,
            ) = if let Some((v, ch_id, ch_name, sk_name)) = raw.variant {
                let summary = Self::assemble_variant_summary(
                    v,
                    ch_id,
                    ch_name,
                    sk_name,
                    &variant_stats_map,
                    &version_info_by_id,
                    &latest_info_by_variant,
                    &thumb_hashes_by_vid,
                );
                (
                    Some(summary.character_name),
                    Some(summary.skin_name),
                    Some(summary.work_dir),
                    summary.thumbnail_path,
                    summary.secondary_thumbnail_path,
                    summary.preview_images,
                    summary.tags,
                    summary.pmx_stats,
                    summary.version_count,
                )
            } else {
                (None, None, None, None, None, Vec::new(), Vec::new(), None, 0)
            };

            if raw.kind == "reference" {
                if raw.ref_char_name.is_some() || raw.ref_skin_name.is_some() {
                    let c = raw.ref_char_name.as_deref().unwrap_or("").trim();
                    character_name = if c.is_empty() {
                        None
                    } else {
                        Some(c.to_string())
                    };
                    let s = raw.ref_skin_name.as_deref().unwrap_or("").trim();
                    skin_name = if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    };
                } else {
                    if character_name.as_deref() == Some("_参考图库") {
                        character_name = None;
                    }
                    if skin_name.as_deref() == Some("参考图集") {
                        skin_name = None;
                    }
                }
            }

            let availability = if version_count > 0 {
                let wd_exists = work_dir
                    .as_deref()
                    .map(|p| {
                        *dir_exists_cache
                            .entry(p.to_string())
                            .or_insert_with(|| Path::new(p).is_dir())
                    })
                    .unwrap_or(false);
                if wd_exists {
                    "archived".to_string()
                } else {
                    "source_offline".to_string()
                }
            } else {
                "scanned_only".to_string()
            };

            let category_ids = categories_by_asset.remove(&raw.id).unwrap_or_default();
            out.push(AssetRecord {
                id: raw.id,
                kind: raw.kind,
                name: raw.name,
                legacy_variant_id: raw.legacy_variant_id,
                origin: raw.origin,
                status: raw.status,
                workspace_id: raw.workspace_id,
                character_name,
                skin_name,
                work_dir,
                thumbnail_path,
                secondary_thumbnail_path,
                preview_images,
                tags,
                pmx_stats,
                version_count,
                branch_count,
                tag_count,
                availability,
                category_ids,
                created_at: raw.created_at,
                updated_at: raw.updated_at,
            });
        }
        Ok(out)
    }

    /// Resolves an asset/variant by exact ID or unambiguous ID prefix (min 4 chars) for short AI refs.
    fn escape_sql_like_prefix(token: &str) -> String {
        let mut out = String::with_capacity(token.len() + 4);
        for ch in token.chars() {
            match ch {
                '\\' | '%' | '_' => {
                    out.push('\\');
                    out.push(ch);
                }
                _ => out.push(ch),
            }
        }
        out.push('%');
        out
    }

    pub fn resolve_asset_by_id_or_prefix(&self, token: &str) -> VaultResult<(String, Option<String>)> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err(VaultError::InvalidArgument("Asset ID cannot be empty".to_string()));
        }
        if let Ok(exact) = self.resolve_asset_ids(clean) {
            return Ok(exact);
        }
        if clean.len() < 4 {
            return Err(VaultError::NotFound(format!("Asset not found: {clean}")));
        }
        let like_pat = Self::escape_sql_like_prefix(clean);
        let mut stmt = self.conn.prepare(
            "SELECT id, legacy_variant_id FROM assets
             WHERE id LIKE ?1 ESCAPE '\\' OR legacy_variant_id LIKE ?1 ESCAPE '\\'
             LIMIT 3",
        )?;
        let matches: Vec<(String, Option<String>)> = stmt
            .query_map(params![like_pat], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        match matches.len() {
            0 => Err(VaultError::NotFound(format!("Asset not found for prefix: {clean}"))),
            1 => Ok(matches.into_iter().next().unwrap()),
            _ => {
                let ids: Vec<String> = matches.into_iter().map(|(id, _)| id).collect();
                Err(VaultError::Conflict(format!(
                    "AMBIGUOUS_REF: prefix '{clean}' matches multiple assets: {}",
                    ids.join(", ")
                )))
            }
        }
    }

    /// Resolves a version belonging to `variant_id` by exact ID, unambiguous ID prefix (min 4 chars),
    /// or version label (newest matching label).
    pub fn resolve_version_by_token(&self, variant_id: &str, token: &str) -> VaultResult<Version> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err(VaultError::InvalidArgument("Version token cannot be empty".to_string()));
        }
        if let Ok(v) = self.get_version(clean) {
            if v.variant_id == variant_id {
                return Ok(v);
            }
        }
        if clean.len() >= 4 {
            let like_pat = Self::escape_sql_like_prefix(clean);
            let mut stmt = self.conn.prepare(
                "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                        is_release, source_type, source_ref, thumbnail_path,
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                        sync_state, origin_node_id, origin_node_name,
                        uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
                 FROM versions
                 WHERE variant_id = ?1 AND id LIKE ?2 ESCAPE '\\'
                 LIMIT 3",
            )?;
            let matches: Vec<Version> = stmt
                .query_map(params![variant_id, like_pat], Self::map_version)?
                .collect::<Result<_, _>>()?;
            if matches.len() == 1 {
                return Ok(matches.into_iter().next().unwrap());
            } else if matches.len() > 1 {
                let ids: Vec<String> = matches.into_iter().map(|v| v.id).collect();
                return Err(VaultError::Conflict(format!(
                    "AMBIGUOUS_REF: version prefix '{clean}' matches multiple versions: {}",
                    ids.join(", ")
                )));
            }
        }
        let by_label: Option<Version> = self
            .conn
            .query_row(
                "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                        is_release, source_type, source_ref, thumbnail_path,
                        total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                        sync_state, origin_node_id, origin_node_name,
                        uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
                 FROM versions
                 WHERE variant_id = ?1 AND version_label = ?2
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT 1",
                params![variant_id, clean],
                Self::map_version,
            )
            .optional()?;
        by_label.ok_or_else(|| {
            VaultError::NotFound(format!("Version '{clean}' not found for variant {variant_id}"))
        })
    }

    /// Resolves a file inside `version_id` by exact `file_id`, unambiguous `file_id` prefix (min 4 chars),
    /// or exact `rel_path` / filename match.
    pub fn resolve_version_file_by_token(
        &self,
        version_id: &str,
        token: &str,
    ) -> VaultResult<VersionFile> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err(VaultError::InvalidArgument("File token cannot be empty".to_string()));
        }
        let files = self.list_version_files(version_id)?;
        if let Some(exact) = files.iter().find(|f| f.id == clean) {
            return Ok(exact.clone());
        }
        if clean.len() >= 4 {
            let prefix_lower = clean.to_ascii_lowercase();
            let prefix_matches: Vec<&VersionFile> = files
                .iter()
                .filter(|f| f.id.to_ascii_lowercase().starts_with(&prefix_lower))
                .collect();
            if prefix_matches.len() == 1 {
                return Ok(prefix_matches[0].clone());
            } else if prefix_matches.len() > 1 {
                let ids: Vec<String> = prefix_matches.into_iter().map(|f| f.id.clone()).collect();
                return Err(VaultError::Conflict(format!(
                    "AMBIGUOUS_REF: file prefix '{clean}' matches multiple files: {}",
                    ids.join(", ")
                )));
            }
        }
        if let Some(by_path) = files.iter().find(|f| {
            f.rel_path == clean
                || Path::new(&f.rel_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.eq_ignore_ascii_case(clean))
                    .unwrap_or(false)
        }) {
            return Ok(by_path.clone());
        }
        Err(VaultError::NotFound(format!(
            "File '{clean}' not found in version {version_id}"
        )))
    }

    /// Fallback lookup when a reference image ref omits `@version` and the reference set later
    /// advanced to a newer commit (generating fresh `version_files.id` UUIDs). Searches all
    /// versions of `variant_id` (newest first) by exact file ID or unambiguous prefix (min 4 chars).
    pub fn resolve_version_file_across_variant_by_token(
        &self,
        variant_id: &str,
        token: &str,
    ) -> VaultResult<(Version, VersionFile)> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err(VaultError::InvalidArgument("File token cannot be empty".to_string()));
        }
        let exact: Option<VersionFile> = self
            .conn
            .query_row(
                "SELECT vf.id, vf.version_id, vf.rel_path, vf.abs_source_path, vf.role,
                        vf.blake3_hash, vf.raw_size, vf.stored_size, vf.mtime
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 WHERE v.variant_id = ?1 AND vf.id = ?2
                 ORDER BY v.created_at DESC
                 LIMIT 1",
                params![variant_id, clean],
                Self::map_version_file,
            )
            .optional()?;
        if let Some(vf) = exact {
            let ver = self.get_version(&vf.version_id)?;
            return Ok((ver, vf));
        }
        if clean.len() >= 4 {
            let like_pat = Self::escape_sql_like_prefix(clean);
            let mut stmt = self.conn.prepare(
                "SELECT vf.id, vf.version_id, vf.rel_path, vf.abs_source_path, vf.role,
                        vf.blake3_hash, vf.raw_size, vf.stored_size, vf.mtime
                 FROM version_files vf
                 JOIN versions v ON v.id = vf.version_id
                 WHERE v.variant_id = ?1 AND vf.id LIKE ?2 ESCAPE '\\'
                 ORDER BY v.created_at DESC
                 LIMIT 3",
            )?;
            let matches: Vec<VersionFile> = stmt
                .query_map(params![variant_id, like_pat], Self::map_version_file)?
                .collect::<Result<_, _>>()?;
            match matches.len() {
                1 => {
                    let vf = matches.into_iter().next().unwrap();
                    let ver = self.get_version(&vf.version_id)?;
                    return Ok((ver, vf));
                }
                n if n > 1 => {
                    let ids: Vec<String> = matches.into_iter().map(|f| f.id).collect();
                    return Err(VaultError::Conflict(format!(
                        "AMBIGUOUS_REF: file prefix '{clean}' matches multiple files across versions: {}",
                        ids.join(", ")
                    )));
                }
                _ => {}
            }
        }
        Err(VaultError::NotFound(format!(
            "File '{clean}' not found in variant {variant_id}"
        )))
    }

    /// Resolves a part occurrence ID by exact match or unambiguous prefix (min 4 chars).
    pub fn resolve_part_by_id_or_prefix(
        &self,
        token: &str,
    ) -> VaultResult<(String, String, String, String, String)> {
        let clean = token.trim();
        if clean.is_empty() {
            return Err(VaultError::InvalidArgument("Part ID cannot be empty".to_string()));
        }
        let exact: Option<(String, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT id, asset_id, commit_id, name, slot FROM part_occurrences WHERE id = ?1",
                params![clean],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        if let Some(row) = exact {
            return Ok(row);
        }
        if clean.len() < 4 {
            return Err(VaultError::NotFound(format!("Part not found: {clean}")));
        }
        let like_pat = Self::escape_sql_like_prefix(clean);
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, commit_id, name, slot FROM part_occurrences WHERE id LIKE ?1 ESCAPE '\\' LIMIT 3",
        )?;
        let matches: Vec<(String, String, String, String, String)> = stmt
            .query_map(params![like_pat], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        match matches.len() {
            0 => Err(VaultError::NotFound(format!("Part not found for prefix: {clean}"))),
            1 => Ok(matches.into_iter().next().unwrap()),
            _ => {
                let ids: Vec<String> = matches.into_iter().map(|r| r.0).collect();
                Err(VaultError::Conflict(format!(
                    "AMBIGUOUS_REF: part prefix '{clean}' matches multiple parts: {}",
                    ids.join(", ")
                )))
            }
        }
    }

    pub fn upsert_category(
        &self,
        name: &str,
        parent_id: Option<&str>,
        sort_order: i64,
    ) -> VaultResult<CategoryRecord> {
        self.create_category(CreateCategoryInput {
            name: name.to_string(),
            parent_id: parent_id.map(ToOwned::to_owned),
            kind: None,
            color: None,
            icon: None,
            sort_order: Some(sort_order),
        })
    }

    pub fn create_category(&self, input: CreateCategoryInput) -> VaultResult<CategoryRecord> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Category name cannot be empty".to_string(),
            ));
        }
        let parent_id = input
            .parent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(ref pid) = parent_id {
            let exists: bool = self
                .conn
                .query_row("SELECT 1 FROM categories WHERE id = ?1", params![pid], |_| {
                    Ok(true)
                })
                .optional()?
                .unwrap_or(false);
            if !exists {
                return Err(VaultError::NotFound(format!(
                    "Parent category not found: {pid}"
                )));
            }
        }
        let kind = input
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("custom")
            .to_string();
        let color = input
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("#38bdf8")
            .to_string();
        let icon = input
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("folder")
            .to_string();
        let sort_order = input.sort_order.unwrap_or(0);
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO categories (id, parent_id, name, kind, color, icon, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, parent_id, name, kind, color, icon, sort_order, now],
        )?;
        Ok(CategoryRecord {
            id,
            parent_id,
            name: name.to_string(),
            kind,
            color,
            icon,
            sort_order,
            asset_count: 0,
            created_at: now,
        })
    }

    pub fn get_category(&self, category_id: &str) -> VaultResult<CategoryRecord> {
        self.conn
            .query_row(
                "SELECT c.id, c.parent_id, c.name, c.kind, c.color, c.icon, c.sort_order,
                        (SELECT COUNT(*) FROM asset_categories ac WHERE ac.category_id = c.id) AS asset_count,
                        c.created_at
                 FROM categories c
                 WHERE c.id = ?1",
                params![category_id],
                |row| {
                    Ok(CategoryRecord {
                        id: row.get(0)?,
                        parent_id: row.get(1)?,
                        name: row.get(2)?,
                        kind: row.get(3)?,
                        color: row.get(4)?,
                        icon: row.get(5)?,
                        sort_order: row.get(6)?,
                        asset_count: row.get::<_, i64>(7)?.max(0) as u64,
                        created_at: row.get(8)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Category not found: {category_id}")))
    }

    pub fn list_categories_with_memberships(&self) -> VaultResult<CategoriesListResponse> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.parent_id, c.name, c.kind, c.color, c.icon, c.sort_order,
                    (SELECT COUNT(*) FROM asset_categories ac WHERE ac.category_id = c.id) AS asset_count,
                    c.created_at
             FROM categories c
             ORDER BY c.sort_order ASC, c.name ASC, c.created_at ASC",
        )?;
        let categories: Vec<CategoryRecord> = stmt
            .query_map([], |row| {
                Ok(CategoryRecord {
                    id: row.get(0)?,
                    parent_id: row.get(1)?,
                    name: row.get(2)?,
                    kind: row.get(3)?,
                    color: row.get(4)?,
                    icon: row.get(5)?,
                    sort_order: row.get(6)?,
                    asset_count: row.get::<_, i64>(7)?.max(0) as u64,
                    created_at: row.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        let mut map_stmt = self.conn.prepare(
            "SELECT asset_id, category_id FROM asset_categories ORDER BY asset_id ASC, category_id ASC",
        )?;
        let pairs: Vec<(String, String)> = map_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        drop(map_stmt);

        let mut asset_categories: HashMap<String, Vec<String>> = HashMap::new();
        for (aid, cid) in pairs {
            asset_categories.entry(aid).or_default().push(cid);
        }

        let mut kind_stmt = self.conn.prepare("SELECT id, kind FROM assets")?;
        let kind_rows: Vec<(String, String)> = kind_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        drop(kind_stmt);
        let mut asset_kinds: HashMap<String, String> = HashMap::new();
        for (aid, k) in kind_rows {
            asset_kinds.insert(aid, k);
        }

        Ok(CategoriesListResponse {
            categories,
            asset_categories,
            asset_kinds,
        })
    }

    pub fn update_category(
        &self,
        category_id: &str,
        input: UpdateCategoryInput,
    ) -> VaultResult<CategoryRecord> {
        let cur = self.get_category(category_id)?;

        let new_name = match input.name {
            Some(n) => {
                let trimmed = n.trim();
                if trimmed.is_empty() {
                    return Err(VaultError::InvalidArgument(
                        "Category name cannot be empty".to_string(),
                    ));
                }
                trimmed.to_string()
            }
            None => cur.name,
        };

        let new_parent = match input.parent_id {
            Some(Some(pid)) if !pid.trim().is_empty() => {
                let pid_clean = pid.trim().to_string();
                // Verify target parent exists and does not form a cycle
                let exists: bool = self
                    .conn
                    .query_row(
                        "SELECT 1 FROM categories WHERE id = ?1",
                        params![pid_clean],
                        |_| Ok(true),
                    )
                    .optional()?
                    .unwrap_or(false);
                if !exists {
                    return Err(VaultError::NotFound(format!(
                        "Parent category not found: {pid_clean}"
                    )));
                }
                self.check_category_cycle(category_id, &pid_clean)?;
                Some(pid_clean)
            }
            Some(_) => None, // explicit null or empty string clears parent to root
            None => cur.parent_id,
        };

        let new_kind = input
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or(cur.kind);
        let new_color = input
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or(cur.color);
        let new_icon = input
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or(cur.icon);
        let new_sort_order = input.sort_order.unwrap_or(cur.sort_order);

        self.conn.execute(
            "UPDATE categories
             SET name = ?1, parent_id = ?2, kind = ?3, color = ?4, icon = ?5, sort_order = ?6
             WHERE id = ?7",
            params![
                new_name,
                new_parent,
                new_kind,
                new_color,
                new_icon,
                new_sort_order,
                category_id
            ],
        )?;

        self.get_category(category_id)
    }

    fn check_category_cycle(&self, category_id: &str, candidate_parent_id: &str) -> VaultResult<()> {
        let mut cur = candidate_parent_id.to_string();
        let mut visited = std::collections::HashSet::new();
        loop {
            if cur == category_id || !visited.insert(cur.clone()) {
                return Err(VaultError::InvalidArgument(
                    "Category cycle detected: cannot set parent to self or descendant".to_string(),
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
        Ok(())
    }

    pub fn move_category(&self, category_id: &str, new_parent_id: Option<&str>) -> VaultResult<()> {
        if let Some(pid) = new_parent_id {
            self.check_category_cycle(category_id, pid)?;
        }
        self.conn.execute(
            "UPDATE categories SET parent_id = ?1 WHERE id = ?2",
            params![new_parent_id, category_id],
        )?;
        Ok(())
    }

    /// Safely deletes ONLY the category & its `asset_categories` rows, reparenting child categories
    /// to the deleted category's parent (or root). NEVER deletes any asset, variant, or version!
    pub fn delete_category(&self, category_id: &str) -> VaultResult<()> {
        let cur = self.get_category(category_id)?;
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res: VaultResult<()> = (|| {
            // Reparent direct children to the deleted category's parent so child groups survive cleanly
            self.conn.execute(
                "UPDATE categories SET parent_id = ?1 WHERE parent_id = ?2",
                params![cur.parent_id, category_id],
            )?;
            self.conn.execute(
                "DELETE FROM asset_categories WHERE category_id = ?1",
                params![category_id],
            )?;
            self.conn.execute(
                "DELETE FROM categories WHERE id = ?1",
                params![category_id],
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn assign_asset_category(&self, asset_id: &str, category_id: &str) -> VaultResult<()> {
        let (resolved_asset_id, _) = self.resolve_asset_ids(asset_id)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO asset_categories (asset_id, category_id) VALUES (?1, ?2)",
            params![resolved_asset_id, category_id],
        )?;
        Ok(())
    }

    pub fn set_asset_categories(
        &self,
        asset_id_or_variant: &str,
        category_ids: &[String],
        asset_kind: Option<&str>,
    ) -> VaultResult<AssetRecord> {
        let (asset_id, _) = self.resolve_asset_ids(asset_id_or_variant)?;

        // Validate every category exists
        let mut unique_cats: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for cid in category_ids {
            let trimmed = cid.trim();
            if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
                continue;
            }
            let exists: bool = self
                .conn
                .query_row("SELECT 1 FROM categories WHERE id = ?1", params![trimmed], |_| {
                    Ok(true)
                })
                .optional()?
                .unwrap_or(false);
            if !exists {
                return Err(VaultError::NotFound(format!(
                    "Category not found: {trimmed}"
                )));
            }
            unique_cats.push(trimmed.to_string());
        }

        let clean_kind = asset_kind
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res: VaultResult<()> = (|| {
            self.conn.execute(
                "DELETE FROM asset_categories WHERE asset_id = ?1",
                params![asset_id],
            )?;
            for cid in &unique_cats {
                self.conn.execute(
                    "INSERT OR IGNORE INTO asset_categories (asset_id, category_id) VALUES (?1, ?2)",
                    params![asset_id, cid],
                )?;
            }
            if let Some(ref k) = clean_kind {
                let now = Utc::now().to_rfc3339();
                self.conn.execute(
                    "UPDATE assets SET kind = ?1, updated_at = ?2 WHERE id = ?3",
                    params![k, now, asset_id],
                )?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                self.get_asset_record(&asset_id)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn batch_assign_category(
        &self,
        asset_ids: &[String],
        category_id: &str,
        mode: &str,
    ) -> VaultResult<u64> {
        let _ = self.get_category(category_id)?;
        let mode_low = mode.trim().to_ascii_lowercase();
        if mode_low != "add" && mode_low != "remove" {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid batch-assign mode '{mode}'; expected 'add' or 'remove'"
            )));
        }

        let mut updated = 0u64;
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res: VaultResult<()> = (|| {
            for raw_id in asset_ids {
                let Ok((aid, _)) = self.resolve_asset_ids(raw_id) else {
                    continue;
                };
                if mode_low == "add" {
                    let changed = self.conn.execute(
                        "INSERT OR IGNORE INTO asset_categories (asset_id, category_id) VALUES (?1, ?2)",
                        params![aid, category_id],
                    )?;
                    if changed > 0 {
                        updated += 1;
                    }
                } else {
                    let changed = self.conn.execute(
                        "DELETE FROM asset_categories WHERE asset_id = ?1 AND category_id = ?2",
                        params![aid, category_id],
                    )?;
                    if changed > 0 {
                        updated += 1;
                    }
                }
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(updated)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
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

    /// Batched parent lookup for every commit belonging to `variant_id`.
    pub fn list_commit_parents_for_variant(
        &self,
        variant_id: &str,
    ) -> VaultResult<HashMap<String, Vec<String>>> {
        let mut stmt = self.conn.prepare(
            "SELECT cp.version_id, cp.parent_version_id
             FROM commit_parents cp
             JOIN versions v ON v.id = cp.version_id
             WHERE v.variant_id = ?1
             ORDER BY cp.version_id ASC, cp.ordinal ASC",
        )?;
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for r in stmt.query_map(params![variant_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (vid, pid) = r?;
            map.entry(vid).or_default().push(pid);
        }
        Ok(map)
    }

    /// Batched `(version_id -> Vec<blake3_hash>)` lookup for every commit belonging to `variant_id`.
    pub fn list_version_file_hashes_for_variant(
        &self,
        variant_id: &str,
    ) -> VaultResult<HashMap<String, Vec<String>>> {
        let mut stmt = self.conn.prepare(
            "SELECT vf.version_id, vf.blake3_hash
             FROM version_files vf
             JOIN versions v ON v.id = vf.version_id
             WHERE v.variant_id = ?1",
        )?;
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for r in stmt.query_map(params![variant_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (vid, hash) = r?;
            map.entry(vid).or_default().push(hash);
        }
        Ok(map)
    }

    // -------------------------------------------------------------------------
    // Cached Blob Image Metadata
    // -------------------------------------------------------------------------

    pub fn get_blob_image_meta(
        &self,
        blake3_hash: &str,
    ) -> VaultResult<Option<BlobImageMetaRecord>> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        self.conn
            .query_row(
                "SELECT blake3_hash, width, height, format, mime, updated_at
                 FROM blob_image_meta WHERE blake3_hash = ?1",
                params![hash],
                |row| {
                    Ok(BlobImageMetaRecord {
                        blake3_hash: row.get(0)?,
                        width: row.get::<_, Option<i64>>(1)?.map(|v| v.max(0) as u32),
                        height: row.get::<_, Option<i64>>(2)?.map(|v| v.max(0) as u32),
                        format: row.get(3)?,
                        mime: row.get(4)?,
                        updated_at: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn get_blob_image_meta_batch(
        &self,
        blake3_hashes: &[String],
    ) -> VaultResult<HashMap<String, BlobImageMetaRecord>> {
        let mut out = HashMap::new();
        if blake3_hashes.is_empty() {
            return Ok(out);
        }
        let mut normalized: Vec<String> = blake3_hashes
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        normalized.sort();
        normalized.dedup();

        for chunk in normalized.chunks(500) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT blake3_hash, width, height, format, mime, updated_at
                 FROM blob_image_meta
                 WHERE blake3_hash IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let params_refs: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(params_refs.as_slice(), |row| {
                Ok(BlobImageMetaRecord {
                    blake3_hash: row.get(0)?,
                    width: row.get::<_, Option<i64>>(1)?.map(|v| v.max(0) as u32),
                    height: row.get::<_, Option<i64>>(2)?.map(|v| v.max(0) as u32),
                    format: row.get(3)?,
                    mime: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?;
            for r in rows {
                let rec = r?;
                out.insert(rec.blake3_hash.clone(), rec);
            }
        }
        Ok(out)
    }

    pub fn upsert_blob_image_meta(
        &self,
        blake3_hash: &str,
        width: Option<u32>,
        height: Option<u32>,
        format: Option<&str>,
        mime: Option<&str>,
    ) -> VaultResult<()> {
        let hash = blake3_hash.trim().to_ascii_lowercase();
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO blob_image_meta (blake3_hash, width, height, format, mime, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(blake3_hash) DO UPDATE SET
                width = excluded.width,
                height = excluded.height,
                format = excluded.format,
                mime = excluded.mime,
                updated_at = excluded.updated_at",
            params![
                hash,
                width.map(|v| v as i64),
                height.map(|v| v as i64),
                format,
                mime,
                now
            ],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Cached Blender 3D Preview GLB Sidecars (never stored in version_files)
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_blob_preview_glb(
        &self,
        source_blake3_hash: &str,
        glb_blake3_hash: &str,
        vertex_count: u64,
        face_count: u64,
        file_size: u64,
        generator: &str,
    ) -> VaultResult<BlobPreviewGlbRecord> {
        let source_hash = source_blake3_hash.trim().to_ascii_lowercase();
        let glb_hash = glb_blake3_hash.trim().to_ascii_lowercase();
        if source_hash.is_empty() || glb_hash.is_empty() {
            return Err(VaultError::InvalidArgument(
                "source_blake3_hash and glb_blake3_hash cannot be empty".to_string(),
            ));
        }
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO blob_preview_glbs (
                source_blake3_hash, glb_blake3_hash, vertex_count, face_count, file_size, generator, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(source_blake3_hash) DO UPDATE SET
                glb_blake3_hash = excluded.glb_blake3_hash,
                vertex_count = excluded.vertex_count,
                face_count = excluded.face_count,
                file_size = excluded.file_size,
                generator = excluded.generator,
                created_at = excluded.created_at",
            params![
                source_hash,
                glb_hash,
                vertex_count as i64,
                face_count as i64,
                file_size as i64,
                generator,
                now
            ],
        )?;
        Ok(BlobPreviewGlbRecord {
            source_blake3_hash: source_hash,
            glb_blake3_hash: glb_hash,
            vertex_count,
            face_count,
            file_size,
            generator: generator.to_string(),
            created_at: now,
        })
    }

    pub fn get_blob_preview_glb(
        &self,
        source_blake3_hash: &str,
    ) -> VaultResult<Option<BlobPreviewGlbRecord>> {
        let source_hash = source_blake3_hash.trim().to_ascii_lowercase();
        self.conn
            .query_row(
                "SELECT source_blake3_hash, glb_blake3_hash, vertex_count, face_count, file_size, generator, created_at
                 FROM blob_preview_glbs WHERE source_blake3_hash = ?1",
                params![source_hash],
                |row| {
                    Ok(BlobPreviewGlbRecord {
                        source_blake3_hash: row.get(0)?,
                        glb_blake3_hash: row.get(1)?,
                        vertex_count: row.get::<_, i64>(2)?.max(0) as u64,
                        face_count: row.get::<_, i64>(3)?.max(0) as u64,
                        file_size: row.get::<_, i64>(4)?.max(0) as u64,
                        generator: row.get(5)?,
                        created_at: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_all_blob_preview_glbs(&self) -> VaultResult<Vec<BlobPreviewGlbRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_blake3_hash, glb_blake3_hash, vertex_count, face_count, file_size, generator, created_at
             FROM blob_preview_glbs
             ORDER BY created_at DESC, source_blake3_hash ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(BlobPreviewGlbRecord {
                source_blake3_hash: row.get(0)?,
                glb_blake3_hash: row.get(1)?,
                vertex_count: row.get::<_, i64>(2)?.max(0) as u64,
                face_count: row.get::<_, i64>(3)?.max(0) as u64,
                file_size: row.get::<_, i64>(4)?.max(0) as u64,
                generator: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn delete_blob_preview_glb(&self, source_blake3_hash: &str) -> VaultResult<bool> {
        let source_hash = source_blake3_hash.trim().to_ascii_lowercase();
        let affected = self.conn.execute(
            "DELETE FROM blob_preview_glbs WHERE source_blake3_hash = ?1",
            params![source_hash],
        )?;
        Ok(affected > 0)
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

    pub fn delete_setting(&self, key: &str) -> VaultResult<()> {
        self.conn
            .execute("DELETE FROM vault_settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub const EDGE_MIRROR_CONFIG_SETTING_KEY: &'static str = "edge_mirror_config";
    pub const EDGE_MIRROR_STATE_SETTING_KEY: &'static str = "edge_mirror_state";
    pub const EDGE_MIRROR_PREFS_SETTING_KEY: &'static str = "edge_mirror_prefs";

    pub fn is_protected_internal_setting_key(key: &str) -> bool {
        matches!(
            key,
            Self::REFERENCE_TYPE_LABELS_SETTING_KEY
                | Self::PART_SLOT_REGISTRY_SETTING_KEY
                | Self::EDGE_MIRROR_CONFIG_SETTING_KEY
                | Self::EDGE_MIRROR_STATE_SETTING_KEY
                | Self::EDGE_MIRROR_PREFS_SETTING_KEY
                | crate::auth::AUTH_ADMIN_CONFIG_KEY
                | crate::auth::AUTH_SESSIONS_KEY
                | crate::auth::AUTH_API_TOKEN_KEY
        )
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
        // Keep internal managed settings isolated from general AppSettings so saving Settings
        // never leaks or clobbers custom labels, password hashes, sessions, or DB API tokens.
        raw.retain(|k, _| !Self::is_protected_internal_setting_key(k));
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
            if Self::is_protected_internal_setting_key(k) {
                continue;
            }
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
    // M3 / M3G Chunk Store, File Layouts & Storage Breakdown Queries
    // -------------------------------------------------------------------------

    pub fn get_chunk(&self, chunk_hash: &str) -> VaultResult<Option<ChunkRecord>> {
        self.conn
            .query_row(
                "SELECT chunk_hash, raw_size, stored_size, codec, ref_count, created_at
                 FROM chunks WHERE chunk_hash = ?1",
                params![chunk_hash],
                Self::map_chunk,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_chunks(&self) -> VaultResult<Vec<ChunkRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT chunk_hash, raw_size, stored_size, codec, ref_count, created_at FROM chunks",
        )?;
        let rows = stmt.query_map([], Self::map_chunk)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn ensure_chunk_present(
        &self,
        chunk_hash: &str,
        raw_size: u64,
        stored_size: u64,
        codec: CompressionKind,
    ) -> VaultResult<bool> {
        let existed = self.get_chunk(chunk_hash)?.is_some();
        if !existed {
            let now = Utc::now().to_rfc3339();
            self.conn.execute(
                "INSERT OR IGNORE INTO chunks (chunk_hash, raw_size, stored_size, codec, ref_count, created_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                params![
                    chunk_hash,
                    raw_size as i64,
                    stored_size as i64,
                    codec.as_str(),
                    now
                ],
            )?;
        }
        Ok(existed)
    }

    pub fn record_chunked_file_layout(
        &self,
        file_hash: &str,
        raw_size: u64,
        chunker_id: &str,
        chunks: &[(u32, u64, String, u64, u64, CompressionKind)], // (ordinal, offset, chunk_hash, chunk_raw_size, chunk_stored_size, codec)
    ) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        // Keep a lightweight logical catalog row in `blobs` (stored_size = 0, compression = 'chunked')
        // so `version_files.blake3_hash REFERENCES blobs(blake3_hash)` stays 100% FK-valid with ZERO whole-blob duplicate on disk!
        let existing_blob: Option<String> = self
            .conn
            .query_row(
                "SELECT compression FROM blobs WHERE blake3_hash = ?1",
                params![file_hash],
                |row| row.get(0),
            )
            .optional()?;
        if existing_blob.is_none() {
            self.conn.execute(
                "INSERT INTO blobs (blake3_hash, raw_size, stored_size, compression, ref_count, created_at)
                 VALUES (?1, ?2, 0, 'chunked', 1, ?3)",
                params![file_hash, raw_size as i64, now],
            )?;
        } else {
            self.conn.execute(
                "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
                params![file_hash],
            )?;
        }

        // Insert chunks first so file_chunks FK succeeds
        for &(_, _, ref chash, craw, cstored, codec) in chunks {
            self.ensure_chunk_present(chash, craw, cstored, codec)?;
        }

        // Only populate file_chunks if not already recorded for this file_hash
        let existing_fc: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM file_chunks WHERE file_hash = ?1",
            params![file_hash],
            |row| row.get(0),
        )?;
        if existing_fc == 0 {
            for &(ordinal, offset, ref chash, craw, _, _) in chunks {
                self.conn.execute(
                    "INSERT INTO file_chunks (file_hash, ordinal, offset, chunk_hash, raw_size)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![file_hash, ordinal as i64, offset as i64, chash, craw as i64],
                )?;
                self.conn.execute(
                    "UPDATE chunks SET ref_count = ref_count + 1 WHERE chunk_hash = ?1",
                    params![chash],
                )?;
            }
        }

        self.conn.execute(
            "INSERT INTO file_layouts (file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at)
             VALUES (?1, ?2, 'chunked', NULL, ?3, ?4)
             ON CONFLICT(file_hash) DO UPDATE SET
                 layout_kind = 'chunked',
                 chunker_id = excluded.chunker_id",
            params![file_hash, raw_size as i64, chunker_id, now],
        )?;
        Ok(())
    }

    pub fn list_file_chunks(&self, file_hash: &str) -> VaultResult<Vec<FileChunkRef>> {
        let mut stmt = self.conn.prepare(
            "SELECT file_hash, ordinal, offset, chunk_hash, raw_size
             FROM file_chunks WHERE file_hash = ?1 ORDER BY ordinal ASC",
        )?;
        let rows = stmt.query_map(params![file_hash], |row| {
            let ord: i64 = row.get(1)?;
            let off: i64 = row.get(2)?;
            let sz: i64 = row.get(4)?;
            Ok(FileChunkRef {
                file_hash: row.get(0)?,
                ordinal: ord.max(0) as u32,
                offset: off.max(0) as u64,
                chunk_hash: row.get(3)?,
                raw_size: sz.max(0) as u64,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_all_file_layouts(&self) -> VaultResult<Vec<FileLayoutRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT file_hash, raw_size, layout_kind, legacy_blob_hash, chunker_id, created_at
             FROM file_layouts",
        )?;
        let rows = stmt.query_map([], |row| {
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
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn delete_file_layout_and_chunks(&self, file_hash: &str) -> VaultResult<()> {
        self.conn
            .execute("DELETE FROM file_chunks WHERE file_hash = ?1", params![file_hash])?;
        self.conn
            .execute("DELETE FROM file_layouts WHERE file_hash = ?1", params![file_hash])?;
        self.conn.execute(
            "DELETE FROM blobs WHERE blake3_hash = ?1",
            params![file_hash],
        )?;
        Ok(())
    }

    pub fn delete_chunk_record(&self, chunk_hash: &str) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM chunks WHERE chunk_hash = ?1",
            params![chunk_hash],
        )?;
        Ok(())
    }

    pub fn recompute_chunk_ref_counts(&self) -> VaultResult<()> {
        self.conn.execute(
            "UPDATE chunks
             SET ref_count = (
                 SELECT COUNT(*) FROM file_chunks fc WHERE fc.chunk_hash = chunks.chunk_hash
             )",
            [],
        )?;
        Ok(())
    }

    pub fn delete_analysis_and_compat_for_hash(&self, file_hash: &str) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM analysis_results WHERE file_hash = ?1",
            params![file_hash],
        )?;
        self.conn.execute(
            "DELETE FROM compatibility_reports WHERE pmx_hash = ?1 OR vmd_hash = ?1",
            params![file_hash],
        )?;
        Ok(())
    }

    pub fn replace_commit_parents(&self, version_id: &str, new_parents: &[String]) -> VaultResult<()> {
        let primary = new_parents.first().map(|s| s.as_str());
        self.conn.execute(
            "UPDATE versions SET parent_version_id = ?1 WHERE id = ?2",
            params![primary, version_id],
        )?;
        self.conn.execute(
            "DELETE FROM commit_parents WHERE version_id = ?1",
            params![version_id],
        )?;
        for (idx, pid) in new_parents.iter().enumerate() {
            self.conn.execute(
                "INSERT OR IGNORE INTO commit_parents (version_id, parent_version_id, ordinal)
                 VALUES (?1, ?2, ?3)",
                params![version_id, pid, idx as i64],
            )?;
        }
        Ok(())
    }

    pub fn list_all_variant_ids(&self) -> VaultResult<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT id FROM variants")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut set = std::collections::HashSet::new();
        for r in rows {
            set.insert(r?);
        }
        Ok(set)
    }

    pub fn list_variant_file_hashes(
        &self,
        variant_id: &str,
    ) -> VaultResult<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT vf.blake3_hash
             FROM version_files vf
             JOIN versions v ON v.id = vf.version_id
             WHERE v.variant_id = ?1",
        )?;
        let rows = stmt.query_map(params![variant_id], |row| row.get::<_, String>(0))?;
        let mut set = std::collections::HashSet::new();
        for r in rows {
            set.insert(r?);
        }
        Ok(set)
    }

    pub fn list_all_referenced_thumbnail_paths(
        &self,
    ) -> VaultResult<std::collections::HashSet<std::path::PathBuf>> {
        let mut paths = std::collections::HashSet::new();
        let queries = [
            "SELECT thumbnail_path FROM variants WHERE thumbnail_path IS NOT NULL AND thumbnail_path != ''",
            "SELECT secondary_thumbnail_path FROM variants WHERE secondary_thumbnail_path IS NOT NULL AND secondary_thumbnail_path != ''",
            "SELECT thumbnail_path FROM versions WHERE thumbnail_path IS NOT NULL AND thumbnail_path != ''",
            "SELECT cover_path FROM characters WHERE cover_path IS NOT NULL AND cover_path != ''",
        ];
        for q in queries {
            let mut stmt = self.conn.prepare(q)?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for r in rows {
                let p = r?;
                if !p.trim().is_empty() {
                    paths.insert(std::path::PathBuf::from(p));
                }
            }
        }
        Ok(paths)
    }

    pub fn checkpoint_wal_truncate(&self) {
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Collects all protection reasons that prevent deleting a specific version commit.
    pub fn list_commit_protection_reasons(
        &self,
        asset_id: &str,
        variant: &Variant,
        version: &Version,
    ) -> VaultResult<Vec<String>> {
        let mut reasons = Vec::new();

        // 1. Explicit branch/tag refs pointing directly to this commit
        let mut ref_stmt = self.conn.prepare(
            "SELECT kind, name, is_protected FROM refs WHERE asset_id = ?1 AND target_version_id = ?2 ORDER BY kind ASC, name ASC",
        )?;
        let ref_rows: Vec<(String, String, bool)> = ref_stmt
            .query_map(params![asset_id, version.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            })?
            .collect::<Result<_, _>>()?;
        for (kind, name, is_prot) in ref_rows {
            if kind == "branch" {
                reasons.push(format!("分支头引用: {name}"));
            } else if is_prot {
                reasons.push(format!("受保护标签固定: {name}"));
            } else {
                reasons.push(format!("标签固定: {name}"));
            }
        }

        // 2. Formal release flag
        if version.is_release {
            reasons.push("已标记为正式版（请先取消正式版标记再删除）".to_string());
        }

        // 2b. Uncompleted placeholder / uploading commit
        if version.sync_state.is_incomplete() {
            reasons.push("待同步占位提交（上传中或等待上传完成）".to_string());
        }

        // 3. Variant's active_version_id
        if variant.active_version_id.as_deref() == Some(version.id.as_str()) {
            reasons.push("当前活跃版本".to_string());
        }

        // 4. Personal workspace working copy base_commit_id
        let wc_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM working_copies WHERE base_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if wc_cnt > 0 {
            reasons.push(format!("工作区基线引用 ({wc_cnt} 个副本)"));
        }

        // 5. Unconfirmed outbox entries
        let ob_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM outbox WHERE commit_id = ?1 AND status != 'confirmed'",
            params![version.id],
            |row| row.get(0),
        )?;
        if ob_cnt > 0 {
            reasons.push(format!("离线待推队列引用 ({ob_cnt} 条)"));
        }

        // 6. Shelf base commit references
        let shelf_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM shelves WHERE base_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if shelf_cnt > 0 {
            reasons.push(format!("本地暂存基线引用 ({shelf_cnt} 个)"));
        }

        // 7. Dependencies / assembly_slots / media_tracks target commit locks
        let dep_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM dependencies WHERE target_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if dep_cnt > 0 {
            reasons.push(format!("被依赖关系锁定 ({dep_cnt} 处)"));
        }

        let asm_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM assembly_slots WHERE target_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if asm_cnt > 0 {
            reasons.push(format!("被换装搭配锁定 ({asm_cnt} 处)"));
        }

        let media_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_tracks WHERE target_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if media_cnt > 0 {
            reasons.push(format!("被演出轨道锁定 ({media_cnt} 处)"));
        }

        let comp_base_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM branch_compositions WHERE last_synced_base_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if comp_base_cnt > 0 {
            reasons.push(format!("被派生分支同步基线锁定 ({comp_base_cnt} 处)"));
        }

        let comp_pin_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM branch_composition_slots WHERE pinned_commit_id = ?1",
            params![version.id],
            |row| row.get(0),
        )?;
        if comp_pin_cnt > 0 {
            reasons.push(format!("被派生分支锁定部件提交 ({comp_pin_cnt} 处)"));
        }

        // 8. Active job leases
        let now = Utc::now().to_rfc3339();
        let lease_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM leases WHERE commit_id = ?1 AND expires_at > ?2",
            params![version.id, now],
            |row| row.get(0),
        )?;
        if lease_cnt > 0 {
            reasons.push(format!("被活动任务租约锁定 ({lease_cnt} 项)"));
        }

        Ok(reasons)
    }

    pub fn count_total_file_chunks(&self) -> VaultResult<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM file_chunks", [], |row| row.get(0))?;
        Ok(n.max(0) as u64)
    }

    pub fn count_character_variants(&self, character_id: &str) -> VaultResult<u64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(v.id) FROM variants v JOIN skins sk ON v.skin_id = sk.id WHERE sk.character_id = ?1",
            params![character_id],
            |row| row.get(0),
        )?;
        Ok(n.max(0) as u64)
    }

    pub fn increment_blob_ref_count(&self, blake3_hash: &str) -> VaultResult<()> {
        self.conn.execute(
            "UPDATE blobs SET ref_count = ref_count + 1 WHERE blake3_hash = ?1",
            params![blake3_hash],
        )?;
        Ok(())
    }

    pub fn begin_immediate(&self) -> VaultResult<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(())
    }

    pub fn commit_tx(&self) -> VaultResult<()> {
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }

    pub fn rollback_tx(&self) {
        let _ = self.conn.execute_batch("ROLLBACK");
    }

    /// Ensures a character -> skin -> variant -> asset chain exists preserving an exact stable `preferred_id`
    /// when syncing across PC and NAS (§4.4 #4 stable ID alignment).
    pub fn ensure_synced_variant_with_id(
        &self,
        preferred_id: Option<&str>,
        character_name: &str,
        skin_name: &str,
        variant_name: &str,
        work_dir: &str,
    ) -> VaultResult<(String, String)> {
        if let Some(pid) = preferred_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok((aid, Some(vid))) = self.resolve_asset_ids(pid) {
                self.clear_deletion_tombstone("variant", &vid)?;
                return Ok((aid, vid));
            }
            let ch = self.upsert_character(character_name, None, None, None)?;
            let sk = self.upsert_skin(&ch.id, skin_name, None, None)?;
            let now = Utc::now().to_rfc3339();
            // If a variant with same (skin_id, name) already exists, reuse it and alias asset or return it
            let existing: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM variants WHERE skin_id = ?1 AND name = ?2",
                    params![sk.id, variant_name],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(vid) = existing {
                self.clear_deletion_tombstone("variant", &vid)?;
                let (aid, _) = self.resolve_asset_ids(&vid)?;
                return Ok((aid, vid));
            }
            self.conn.execute(
                "INSERT INTO variants (
                    id, skin_id, name, work_dir, active_version_id, thumbnail_path,
                    tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, '[]', NULL, '{}', 0, ?5, ?5)",
                params![pid, sk.id, variant_name, work_dir, now],
            )?;
            self.conn.execute(
                "INSERT OR IGNORE INTO assets (id, kind, name, legacy_variant_id, origin, status, created_at, updated_at)
                 VALUES (?1, 'model', ?2, ?1, 'sync', 'active', ?3, ?3)",
                params![pid, variant_name, now],
            )?;
            self.clear_deletion_tombstone("variant", pid)?;
            return Ok((pid.to_string(), pid.to_string()));
        }

        let ch = self.upsert_character(character_name, None, None, None)?;
        let sk = self.upsert_skin(&ch.id, skin_name, None, None)?;
        let var = self.upsert_variant(
            &sk.id,
            variant_name,
            work_dir,
            None,
            Some(&[]),
            None,
            Some(&FileRoleCounts::default()),
            Some(0),
        )?;
        let (aid, _) = self.resolve_asset_ids(&var.id)?;
        Ok((aid, var.id))
    }

    pub fn list_character_storage_breakdowns(&self) -> VaultResult<Vec<CharacterStorageBreakdown>> {
        let mut stmt = self.conn.prepare(
            "SELECT
                c.id,
                c.name,
                COALESCE(SUM(vf.raw_size), 0) AS logical_bytes,
                COUNT(DISTINCT ver.id) AS version_count,
                COUNT(vf.id) AS file_count
             FROM characters c
             LEFT JOIN skins s ON s.character_id = c.id
             LEFT JOIN variants v ON v.skin_id = s.id
             LEFT JOIN versions ver ON ver.variant_id = v.id
             LEFT JOIN version_files vf ON vf.version_id = ver.id
             GROUP BY c.id, c.name
             ORDER BY c.sort_order ASC, c.name ASC",
        )?;
        let base_rows: Vec<(String, String, u64, u64, u64)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?.max(0) as u64,
                    row.get::<_, i64>(3)?.max(0) as u64,
                    row.get::<_, i64>(4)?.max(0) as u64,
                ))
            })?
            .collect::<Result<_, _>>()?;

        let mut out = Vec::with_capacity(base_rows.len());
        for (cid, cname, logical_bytes, version_count, file_count) in base_rows {
            let unique_file_bytes: i64 = self.conn.query_row(
                "SELECT COALESCE(SUM(u.raw_size), 0) FROM (
                    SELECT vf.blake3_hash, MAX(vf.raw_size) AS raw_size
                    FROM skins s
                    JOIN variants v ON v.skin_id = s.id
                    JOIN versions ver ON ver.variant_id = v.id
                    JOIN version_files vf ON vf.version_id = ver.id
                    WHERE s.character_id = ?1
                    GROUP BY vf.blake3_hash
                ) u",
                params![cid],
                |row| row.get(0),
            )?;
            out.push(CharacterStorageBreakdown {
                character_id: cid,
                character_name: cname,
                logical_bytes,
                unique_file_bytes: unique_file_bytes.max(0) as u64,
                version_count,
                file_count,
            });
        }
        Ok(out)
    }

    pub fn list_all_refs_raw(&self) -> VaultResult<Vec<RefRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, kind, name, target_version_id, generation, is_protected, created_at, updated_at
             FROM refs",
        )?;
        let rows = stmt.query_map([], Self::map_ref)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_all_versions_raw(&self) -> VaultResult<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, variant_id, parent_version_id, branch_name, version_label, message,
                    is_release, source_type, source_ref, thumbnail_path,
                    total_raw_size, total_stored_size, file_count, pmx_stats_json, created_at,
                    sync_state, origin_node_id, origin_node_name,
                    uploaded_files, total_files, uploaded_bytes, total_bytes, sync_updated_at
             FROM versions",
        )?;
        let rows = stmt.query_map([], Self::map_version)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    // -------------------------------------------------------------------------
    // M2W Personal Workspace CRUD
    // -------------------------------------------------------------------------

    pub fn upsert_workspace(
        &self,
        name: &str,
        local_root: &str,
        vault_id: &str,
    ) -> VaultResult<WorkspaceRecord> {
        let now = Utc::now().to_rfc3339();
        if let Some(mut existing) = self
            .conn
            .query_row(
                "SELECT id, name, local_root, vault_id, created_at, updated_at
                 FROM workspaces WHERE local_root = ?1",
                params![local_root],
                Self::map_workspace,
            )
            .optional()?
        {
            self.conn.execute(
                "UPDATE workspaces SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![name, now, existing.id],
            )?;
            existing.name = name.to_string();
            existing.updated_at = now;
            return Ok(existing);
        }

        let id = Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO workspaces (id, name, local_root, vault_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, name, local_root, vault_id, now, now],
        )?;
        Ok(WorkspaceRecord {
            id,
            name: name.to_string(),
            local_root: local_root.to_string(),
            vault_id: vault_id.to_string(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn list_workspaces(&self) -> VaultResult<Vec<WorkspaceRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, local_root, vault_id, created_at, updated_at
             FROM workspaces ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], Self::map_workspace)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn get_workspace(&self, workspace_id: &str) -> VaultResult<WorkspaceRecord> {
        self.conn
            .query_row(
                "SELECT id, name, local_root, vault_id, created_at, updated_at
                 FROM workspaces WHERE id = ?1",
                params![workspace_id],
                Self::map_workspace,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Workspace not found: {workspace_id}")))
    }

    pub fn insert_working_copy(&self, copy: &WorkingCopyRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO working_copies (
                id, workspace_id, asset_id, branch_name, base_commit_id, last_remote_head,
                local_dir, managed, scope_json, status, last_verified_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                copy.id,
                copy.workspace_id,
                copy.asset_id,
                copy.branch_name,
                copy.base_commit_id,
                copy.last_remote_head,
                copy.local_dir,
                if copy.managed { 1 } else { 0 },
                copy.scope_json,
                copy.status,
                copy.last_verified_at,
                copy.created_at,
                copy.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_working_copies(&self, workspace_id: Option<&str>) -> VaultResult<Vec<WorkingCopyRecord>> {
        let sql = if workspace_id.is_some() {
            "SELECT wc.id, wc.workspace_id, wc.asset_id, a.name, wc.branch_name, wc.base_commit_id,
                    ver.version_label, wc.last_remote_head, wc.local_dir, wc.managed, wc.scope_json,
                    wc.status, wc.last_verified_at, wc.created_at, wc.updated_at
             FROM working_copies wc
             JOIN assets a ON a.id = wc.asset_id
             LEFT JOIN versions ver ON ver.id = wc.base_commit_id
             WHERE wc.workspace_id = ?1
             ORDER BY wc.updated_at DESC"
        } else {
            "SELECT wc.id, wc.workspace_id, wc.asset_id, a.name, wc.branch_name, wc.base_commit_id,
                    ver.version_label, wc.last_remote_head, wc.local_dir, wc.managed, wc.scope_json,
                    wc.status, wc.last_verified_at, wc.created_at, wc.updated_at
             FROM working_copies wc
             JOIN assets a ON a.id = wc.asset_id
             LEFT JOIN versions ver ON ver.id = wc.base_commit_id
             ORDER BY wc.updated_at DESC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = if let Some(wid) = workspace_id {
            stmt.query_map(params![wid], Self::map_working_copy)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], Self::map_working_copy)?
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn get_working_copy(&self, copy_id_or_workspace: &str) -> VaultResult<WorkingCopyRecord> {
        if let Some(wc) = self
            .conn
            .query_row(
                "SELECT wc.id, wc.workspace_id, wc.asset_id, a.name, wc.branch_name, wc.base_commit_id,
                        ver.version_label, wc.last_remote_head, wc.local_dir, wc.managed, wc.scope_json,
                        wc.status, wc.last_verified_at, wc.created_at, wc.updated_at
                 FROM working_copies wc
                 JOIN assets a ON a.id = wc.asset_id
                 LEFT JOIN versions ver ON ver.id = wc.base_commit_id
                 WHERE wc.id = ?1",
                params![copy_id_or_workspace],
                Self::map_working_copy,
            )
            .optional()?
        {
            return Ok(wc);
        }
        // Fallback: if caller passed a workspace_id with a working copy, pick the newest one
        self.conn
            .query_row(
                "SELECT wc.id, wc.workspace_id, wc.asset_id, a.name, wc.branch_name, wc.base_commit_id,
                        ver.version_label, wc.last_remote_head, wc.local_dir, wc.managed, wc.scope_json,
                        wc.status, wc.last_verified_at, wc.created_at, wc.updated_at
                 FROM working_copies wc
                 JOIN assets a ON a.id = wc.asset_id
                 LEFT JOIN versions ver ON ver.id = wc.base_commit_id
                 WHERE wc.workspace_id = ?1
                 ORDER BY wc.updated_at DESC LIMIT 1",
                params![copy_id_or_workspace],
                Self::map_working_copy,
            )
            .optional()?
            .ok_or_else(|| {
                VaultError::NotFound(format!("Working copy not found: {copy_id_or_workspace}"))
            })
    }

    pub fn update_working_copy_state(
        &self,
        copy_id: &str,
        branch_name: Option<&str>,
        base_commit_id: Option<Option<&str>>,
        last_remote_head: Option<Option<&str>>,
        status: Option<&str>,
        last_verified_at: Option<Option<&str>>,
    ) -> VaultResult<WorkingCopyRecord> {
        let mut cur = self.get_working_copy(copy_id)?;
        let now = Utc::now().to_rfc3339();
        if let Some(b) = branch_name {
            cur.branch_name = b.to_string();
        }
        if let Some(bc) = base_commit_id {
            cur.base_commit_id = bc.map(ToOwned::to_owned);
        }
        if let Some(rh) = last_remote_head {
            cur.last_remote_head = rh.map(ToOwned::to_owned);
        }
        if let Some(st) = status {
            cur.status = st.to_string();
        }
        if let Some(lv) = last_verified_at {
            cur.last_verified_at = lv.map(ToOwned::to_owned);
        }
        cur.updated_at = now;
        self.conn.execute(
            "UPDATE working_copies
             SET branch_name = ?1, base_commit_id = ?2, last_remote_head = ?3,
                 status = ?4, last_verified_at = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                cur.branch_name,
                cur.base_commit_id,
                cur.last_remote_head,
                cur.status,
                cur.last_verified_at,
                cur.updated_at,
                cur.id
            ],
        )?;
        self.get_working_copy(&cur.id)
    }

    pub fn upsert_workspace_file(&self, wf: &WorkspaceFileRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO workspace_files (
                copy_id, rel_path, base_hash, materialized_state,
                observed_hash, observed_size, observed_mtime
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(copy_id, rel_path) DO UPDATE SET
                base_hash = excluded.base_hash,
                materialized_state = excluded.materialized_state,
                observed_hash = excluded.observed_hash,
                observed_size = excluded.observed_size,
                observed_mtime = excluded.observed_mtime",
            params![
                wf.copy_id,
                wf.rel_path,
                wf.base_hash,
                wf.materialized_state,
                wf.observed_hash,
                wf.observed_size as i64,
                wf.observed_mtime
            ],
        )?;
        Ok(())
    }

    pub fn list_workspace_files(&self, copy_id: &str) -> VaultResult<Vec<WorkspaceFileRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT copy_id, rel_path, base_hash, materialized_state, observed_hash, observed_size, observed_mtime
             FROM workspace_files WHERE copy_id = ?1 ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map(params![copy_id], |row| {
            let sz: i64 = row.get(5)?;
            Ok(WorkspaceFileRecord {
                copy_id: row.get(0)?,
                rel_path: row.get(1)?,
                base_hash: row.get(2)?,
                materialized_state: row.get(3)?,
                observed_hash: row.get(4)?,
                observed_size: sz.max(0) as u64,
                observed_mtime: row.get(6)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn replace_workspace_files(
        &self,
        copy_id: &str,
        files: &[WorkspaceFileRecord],
    ) -> VaultResult<()> {
        self.conn
            .execute("DELETE FROM workspace_files WHERE copy_id = ?1", params![copy_id])?;
        for wf in files {
            self.upsert_workspace_file(wf)?;
        }
        Ok(())
    }

    pub fn insert_shelf(&self, shelf: &ShelfRecord) -> VaultResult<()> {
        let files_json = serde_json::to_string(&shelf.files)?;
        self.conn.execute(
            "INSERT INTO shelves (
                id, copy_id, asset_id, base_commit_id, branch_name, name, message,
                files_json, synced_to_nas, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                shelf.id,
                shelf.copy_id,
                shelf.asset_id,
                shelf.base_commit_id,
                shelf.branch_name,
                shelf.name,
                shelf.message,
                files_json,
                if shelf.synced_to_nas { 1 } else { 0 },
                shelf.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_shelves(&self, copy_id: Option<&str>) -> VaultResult<Vec<ShelfRecord>> {
        let sql = if copy_id.is_some() {
            "SELECT id, copy_id, asset_id, base_commit_id, branch_name, name, message, files_json, synced_to_nas, created_at
             FROM shelves WHERE copy_id = ?1 ORDER BY created_at DESC"
        } else {
            "SELECT id, copy_id, asset_id, base_commit_id, branch_name, name, message, files_json, synced_to_nas, created_at
             FROM shelves ORDER BY created_at DESC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = if let Some(cid) = copy_id {
            stmt.query_map(params![cid], Self::map_shelf)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], Self::map_shelf)?
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn get_shelf(&self, shelf_id: &str) -> VaultResult<ShelfRecord> {
        self.conn
            .query_row(
                "SELECT id, copy_id, asset_id, base_commit_id, branch_name, name, message, files_json, synced_to_nas, created_at
                 FROM shelves WHERE id = ?1",
                params![shelf_id],
                Self::map_shelf,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Shelf not found: {shelf_id}")))
    }

    pub fn delete_shelf(&self, shelf_id: &str) -> VaultResult<()> {
        self.conn
            .execute("DELETE FROM shelves WHERE id = ?1", params![shelf_id])?;
        Ok(())
    }

    pub fn insert_outbox(&self, rec: &OutboxRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO outbox (
                id, copy_id, asset_id, commit_id, parent_commit_id, branch_name,
                expected_head_id, idempotency_key, status, error_code, error_message,
                attempts, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                rec.id,
                rec.copy_id,
                rec.asset_id,
                rec.commit_id,
                rec.parent_commit_id,
                rec.branch_name,
                rec.expected_head_id,
                rec.idempotency_key,
                rec.status,
                rec.error_code,
                rec.error_message,
                rec.attempts,
                rec.created_at,
                rec.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_outbox_by_idempotency_key(&self, key: &str) -> VaultResult<Option<OutboxRecord>> {
        self.conn
            .query_row(
                "SELECT id, copy_id, asset_id, commit_id, parent_commit_id, branch_name,
                        expected_head_id, idempotency_key, status, error_code, error_message,
                        attempts, created_at, updated_at
                 FROM outbox WHERE idempotency_key = ?1",
                params![key],
                Self::map_outbox,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_outbox(&self, copy_id: Option<&str>) -> VaultResult<Vec<OutboxRecord>> {
        let sql = if copy_id.is_some() {
            "SELECT id, copy_id, asset_id, commit_id, parent_commit_id, branch_name,
                    expected_head_id, idempotency_key, status, error_code, error_message,
                    attempts, created_at, updated_at
             FROM outbox WHERE copy_id = ?1 ORDER BY created_at ASC, rowid ASC"
        } else {
            "SELECT id, copy_id, asset_id, commit_id, parent_commit_id, branch_name,
                    expected_head_id, idempotency_key, status, error_code, error_message,
                    attempts, created_at, updated_at
             FROM outbox ORDER BY created_at ASC, rowid ASC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = if let Some(cid) = copy_id {
            stmt.query_map(params![cid], Self::map_outbox)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            stmt.query_map([], Self::map_outbox)?
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn update_outbox_status(
        &self,
        outbox_id: &str,
        status: &str,
        error_code: Option<&str>,
        error_message: Option<&str>,
        increment_attempts: bool,
    ) -> VaultResult<OutboxRecord> {
        let now = Utc::now().to_rfc3339();
        if increment_attempts {
            self.conn.execute(
                "UPDATE outbox
                 SET status = ?1, error_code = ?2, error_message = ?3,
                     attempts = attempts + 1, updated_at = ?4
                 WHERE id = ?5",
                params![status, error_code, error_message, now, outbox_id],
            )?;
        } else {
            self.conn.execute(
                "UPDATE outbox
                 SET status = ?1, error_code = ?2, error_message = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![status, error_code, error_message, now, outbox_id],
            )?;
        }
        self.conn
            .query_row(
                "SELECT id, copy_id, asset_id, commit_id, parent_commit_id, branch_name,
                        expected_head_id, idempotency_key, status, error_code, error_message,
                        attempts, created_at, updated_at
                 FROM outbox WHERE id = ?1",
                params![outbox_id],
                Self::map_outbox,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Outbox entry not found: {outbox_id}")))
    }

    // -------------------------------------------------------------------------
    // M4L Analysis & Compatibility Cache CRUD
    // -------------------------------------------------------------------------

    pub fn get_cached_analysis(
        &self,
        file_hash: &str,
        parser_build: &str,
        schema_version: u32,
    ) -> VaultResult<Option<CachedAnalysisRecord>> {
        self.conn
            .query_row(
                "SELECT file_hash, parser_build, schema_version, format, status, result_json, created_at
                 FROM analysis_results
                 WHERE file_hash = ?1 AND parser_build = ?2 AND schema_version = ?3",
                params![file_hash, parser_build, schema_version as i64],
                |row| {
                    Ok(CachedAnalysisRecord {
                        file_hash: row.get(0)?,
                        parser_build: row.get(1)?,
                        schema_version: row.get::<_, i64>(2)?.max(0) as u32,
                        format: row.get(3)?,
                        status: row.get(4)?,
                        result_json: row.get(5)?,
                        created_at: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_cached_analysis(&self, rec: &CachedAnalysisRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO analysis_results (
                file_hash, parser_build, schema_version, format, status, result_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(file_hash, parser_build, schema_version) DO UPDATE SET
                format = excluded.format,
                status = excluded.status,
                result_json = excluded.result_json,
                created_at = excluded.created_at",
            params![
                rec.file_hash,
                rec.parser_build,
                rec.schema_version as i64,
                rec.format,
                rec.status,
                rec.result_json,
                rec.created_at
            ],
        )?;
        Ok(())
    }

    pub fn get_cached_compatibility(
        &self,
        pmx_hash: &str,
        vmd_hash: &str,
        parser_build: &str,
        schema_version: u32,
    ) -> VaultResult<Option<CachedCompatibilityRecord>> {
        self.conn
            .query_row(
                "SELECT pmx_hash, vmd_hash, parser_build, schema_version, result_json, created_at
                 FROM compatibility_reports
                 WHERE pmx_hash = ?1 AND vmd_hash = ?2 AND parser_build = ?3 AND schema_version = ?4",
                params![pmx_hash, vmd_hash, parser_build, schema_version as i64],
                |row| {
                    Ok(CachedCompatibilityRecord {
                        pmx_hash: row.get(0)?,
                        vmd_hash: row.get(1)?,
                        parser_build: row.get(2)?,
                        schema_version: row.get::<_, i64>(3)?.max(0) as u32,
                        result_json: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_cached_compatibility(&self, rec: &CachedCompatibilityRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO compatibility_reports (
                pmx_hash, vmd_hash, parser_build, schema_version, result_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(pmx_hash, vmd_hash, parser_build, schema_version) DO UPDATE SET
                result_json = excluded.result_json,
                created_at = excluded.created_at",
            params![
                rec.pmx_hash,
                rec.vmd_hash,
                rec.parser_build,
                rec.schema_version as i64,
                rec.result_json,
                rec.created_at
            ],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Wave 3 (M4–M9): Standalone Assets, Parts, Bindings, Dependencies, Slots, Media Tracks, Jobs & Leases
    // -------------------------------------------------------------------------

    /// Creates or retrieves a standalone non-character asset (`part`, `motion`, `audio`, `outfit`, `scene`)
    /// backed by an internal variant so all v2 commits, refs, manifests, downloads, and GC work seamlessly!
    pub fn upsert_standalone_asset(
        &self,
        kind: &str,
        name: &str,
        work_dir: &str,
        origin: &str,
        tags: &[String],
    ) -> VaultResult<(String, String)> {
        let bucket_char = match kind {
            "part" => "_部件库",
            "motion" | "audio" => "_动作与音频",
            "outfit" => "_换装搭配",
            "scene" => "_演出工程",
            "reference" => "_参考图库",
            _ => "_独立资产",
        };
        let bucket_skin = match kind {
            "part" => "独立部件",
            "motion" => "动作",
            "audio" => "音频",
            "outfit" => "搭配组合",
            "scene" => "舞台演出",
            "reference" => "参考图集",
            _ => "默认",
        };
        let ch = self.upsert_character(bucket_char, Some(900), Some("系统独立资产容器"), None)?;
        let sk = self.upsert_skin(&ch.id, bucket_skin, Some(kind), Some(0))?;
        let var = self.upsert_variant(
            &sk.id,
            name,
            work_dir,
            None,
            Some(tags),
            None,
            Some(&FileRoleCounts::default()),
            Some(0),
        )?;
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO assets (id, kind, name, legacy_variant_id, origin, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?1, ?4, 'active', ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, name = excluded.name, origin = excluded.origin, updated_at = excluded.updated_at",
            params![var.id, kind, name, origin, now],
        )?;
        Ok((var.id.clone(), var.id))
    }

    pub const PART_SLOT_REGISTRY_SETTING_KEY: &'static str = "part_slot_registry";

    /// Returns the effective part slot registry from `vault_settings['part_slot_registry']`,
    /// re-merging any missing built-ins and falling back to the 11 canonical defaults if absent or invalid.
    pub fn get_part_slot_registry(&self) -> VaultResult<Vec<PartSlotDefinition>> {
        if let Some(raw_json) = self.get_setting(Self::PART_SLOT_REGISTRY_SETTING_KEY)? {
            if let Ok(parsed) = serde_json::from_str::<Vec<PartSlotDefinition>>(&raw_json) {
                if let Ok(validated) = validate_part_slot_definitions(&parsed) {
                    return Ok(validated);
                }
            }
        }
        Ok(default_part_slot_definitions())
    }

    /// Validates, normalizes, and persists the part slot registry in `vault_settings`.
    pub fn save_part_slot_registry(
        &self,
        slots: &[PartSlotDefinition],
    ) -> VaultResult<Vec<PartSlotDefinition>> {
        let validated =
            validate_part_slot_definitions(slots).map_err(VaultError::InvalidArgument)?;
        let json = serde_json::to_string(&validated)?;
        self.set_setting(Self::PART_SLOT_REGISTRY_SETTING_KEY, &json)?;
        Ok(validated)
    }

    pub const REFERENCE_TYPE_LABELS_SETTING_KEY: &'static str = "referenceTypeLabels";

    pub const CANONICAL_REFERENCE_TYPE_DEFAULTS: &'static [(&'static str, &'static str)] = &[
        ("turnaround", "三视图"),
        ("concept", "角色设定"),
        ("outfit", "服装细节"),
        ("hair", "发型参考"),
        ("face", "五官表情"),
        ("prop", "道具配饰"),
        ("other", "其他"),
    ];

    pub fn default_reference_type_labels() -> std::collections::BTreeMap<String, String> {
        Self::CANONICAL_REFERENCE_TYPE_DEFAULTS
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// Returns the effective display label map for all canonical reference types,
    /// merging any user-customized names persisted in `settings['referenceTypeLabels']`.
    pub fn get_reference_type_labels(&self) -> VaultResult<std::collections::BTreeMap<String, String>> {
        let mut labels = Self::default_reference_type_labels();
        if let Some(raw_json) = self.get_setting(Self::REFERENCE_TYPE_LABELS_SETTING_KEY)? {
            if let Ok(overrides) =
                serde_json::from_str::<std::collections::BTreeMap<String, String>>(&raw_json)
            {
                for (k, v) in overrides {
                    let clean_key = k.trim().to_ascii_lowercase();
                    let clean_val = v.trim();
                    if labels.contains_key(&clean_key) && !clean_val.is_empty() {
                        labels.insert(clean_key, clean_val.to_string());
                    }
                }
            }
        }
        Ok(labels)
    }

    /// Validates and persists custom display names for canonical reference types in `settings`.
    /// Canonical keys in `reference_meta.ref_type` remain unchanged so existing references,
    /// filters, and links stay intact.
    pub fn set_reference_type_labels(
        &self,
        requested: &std::collections::BTreeMap<String, String>,
    ) -> VaultResult<std::collections::BTreeMap<String, String>> {
        let defaults = Self::default_reference_type_labels();
        let mut effective = self.get_reference_type_labels()?;

        for (raw_key, raw_val) in requested {
            let key = raw_key.trim().to_ascii_lowercase();
            if !defaults.contains_key(&key) {
                return Err(VaultError::InvalidArgument(format!(
                    "Unknown reference type key: '{raw_key}'"
                )));
            }
            let val = raw_val.trim();
            if val.is_empty() {
                return Err(VaultError::InvalidArgument(format!(
                    "分类名称不能为空 ({key})"
                )));
            }
            if val.chars().count() > 32 {
                return Err(VaultError::InvalidArgument(format!(
                    "分类名称过长（最多 32 个字符）: '{val}'"
                )));
            }
            effective.insert(key, val.to_string());
        }

        // Prevent duplicate display labels across distinct reference type keys
        let mut seen_lower: HashMap<String, String> = HashMap::new();
        for (key, label) in &effective {
            let norm = label.to_lowercase();
            if let Some(other_key) = seen_lower.insert(norm, key.clone()) {
                return Err(VaultError::Conflict(format!(
                    "分类名称重复：'{label}' 同时被 '{other_key}' 与 '{key}' 使用"
                )));
            }
        }

        let mut overrides = std::collections::BTreeMap::new();
        for (k, v) in &effective {
            if defaults.get(k).map(String::as_str) != Some(v.as_str()) {
                overrides.insert(k.clone(), v.clone());
            }
        }
        let json = serde_json::to_string(&overrides)?;
        self.set_setting(Self::REFERENCE_TYPE_LABELS_SETTING_KEY, &json)?;
        Ok(effective)
    }

    /// Normalizes a reference image set type into one of the canonical values.
    pub fn normalize_ref_type(raw: Option<&str>) -> String {
        match raw
            .map(str::trim)
            .unwrap_or("concept")
            .to_ascii_lowercase()
            .as_str()
        {
            "turnaround" | "3view" | "三视图" => "turnaround".to_string(),
            "concept" | "设定" | "角色设定" => "concept".to_string(),
            "outfit" | "clothing" | "服装" | "服装细节" => "outfit".to_string(),
            "hair" | "发型" | "发型参考" => "hair".to_string(),
            "face" | "expression" | "五官" | "五官表情" => "face".to_string(),
            "prop" | "accessory" | "道具" | "道具配饰" => "prop".to_string(),
            "other" | "其他" => "other".to_string(),
            _ => "concept".to_string(),
        }
    }

    /// Normalizes a reference type against BOTH custom persisted display names and canonical keys/aliases.
    pub fn normalize_ref_type_with_labels(&self, raw: Option<&str>) -> String {
        if let Some(clean) = raw.map(str::trim).filter(|s| !s.is_empty()) {
            let lower = clean.to_lowercase();
            if let Ok(labels) = self.get_reference_type_labels() {
                for (key, label) in labels {
                    if label.to_lowercase() == lower {
                        return key;
                    }
                }
            }
        }
        Self::normalize_ref_type(raw)
    }

    /// Creates a fresh standalone `kind = "reference"` asset backed by `_参考图库/参考图集`
    /// (guaranteeing unique `variants.(skin_id, name)` even when two reference sets share a title)
    /// and writes its `reference_meta` row. Returns `(asset_id, variant_id)`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_reference_asset(
        &self,
        title: &str,
        work_dir: &str,
        origin: &str,
        tags: &[String],
        ref_type: Option<&str>,
        character_name: &str,
        skin_name: &str,
        notes: &str,
    ) -> VaultResult<(String, String)> {
        let clean_title = title.trim();
        if clean_title.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Reference title cannot be empty".to_string(),
            ));
        }

        let ch = self.upsert_character("_参考图库", Some(900), Some("系统独立资产容器"), None)?;
        let sk = self.upsert_skin(&ch.id, "参考图集", Some("reference"), Some(0))?;

        let id = Uuid::new_v4().to_string();
        let short = &id[..8];
        let name_taken: bool = self
            .conn
            .query_row(
                "SELECT 1 FROM variants WHERE skin_id = ?1 AND name = ?2",
                params![sk.id, clean_title],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        let variant_name = if name_taken {
            format!("{clean_title} ({short})")
        } else {
            clean_title.to_string()
        };

        let now = Utc::now().to_rfc3339();
        let tags_json = serde_json::to_string(tags)?;
        let counts_json = serde_json::to_string(&FileRoleCounts::default())?;

        self.conn.execute(
            "INSERT INTO variants (
                id, skin_id, name, work_dir, active_version_id, thumbnail_path,
                tags_json, pmx_stats_json, file_counts_json, savepoints_count, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, NULL, ?6, 0, ?7, ?7)",
            params![id, sk.id, variant_name, work_dir, tags_json, counts_json, now],
        )?;
        self.conn.execute(
            "INSERT INTO assets (id, kind, name, legacy_variant_id, origin, status, workspace_id, created_at, updated_at)
             VALUES (?1, 'reference', ?2, ?1, ?3, 'active', NULL, ?4, ?4)",
            params![id, clean_title, origin, now],
        )?;

        let clean_type = self.normalize_ref_type_with_labels(ref_type);
        self.upsert_reference_meta(
            &id,
            &clean_type,
            character_name.trim(),
            skin_name.trim(),
            notes.trim(),
        )?;
        Ok((id.clone(), id))
    }

    pub fn upsert_reference_meta(
        &self,
        asset_id: &str,
        ref_type: &str,
        character_name: &str,
        skin_name: &str,
        notes: &str,
    ) -> VaultResult<ReferenceMetaRecord> {
        let now = Utc::now().to_rfc3339();
        let clean_type = self.normalize_ref_type_with_labels(Some(ref_type));
        let clean_char = character_name.trim().to_string();
        let clean_skin = skin_name.trim().to_string();
        let clean_notes = notes.trim().to_string();
        self.conn.execute(
            "INSERT INTO reference_meta (asset_id, ref_type, character_name, skin_name, notes, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(asset_id) DO UPDATE SET
               ref_type = excluded.ref_type,
               character_name = excluded.character_name,
               skin_name = excluded.skin_name,
               notes = excluded.notes,
               updated_at = excluded.updated_at",
            params![asset_id, clean_type, clean_char, clean_skin, clean_notes, now],
        )?;
        Ok(ReferenceMetaRecord {
            asset_id: asset_id.to_string(),
            ref_type: clean_type,
            character_name: clean_char,
            skin_name: clean_skin,
            notes: clean_notes,
            updated_at: now,
        })
    }

    pub fn get_reference_meta(&self, asset_id: &str) -> VaultResult<Option<ReferenceMetaRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT asset_id, ref_type, character_name, skin_name, notes, updated_at
                 FROM reference_meta WHERE asset_id = ?1",
                params![asset_id],
                |r| {
                    Ok(ReferenceMetaRecord {
                        asset_id: r.get(0)?,
                        ref_type: r.get(1)?,
                        character_name: r.get(2)?,
                        skin_name: r.get(3)?,
                        notes: r.get(4)?,
                        updated_at: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_all_reference_meta(&self) -> VaultResult<HashMap<String, ReferenceMetaRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, ref_type, character_name, skin_name, notes, updated_at FROM reference_meta",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ReferenceMetaRecord {
                asset_id: r.get(0)?,
                ref_type: r.get(1)?,
                character_name: r.get(2)?,
                skin_name: r.get(3)?,
                notes: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        let mut map = HashMap::new();
        for rec in rows {
            let rec = rec?;
            map.insert(rec.asset_id.clone(), rec);
        }
        Ok(map)
    }

    /// Updates `assets.updated_at` timestamp for an existing asset.
    pub fn touch_asset_updated_at(&self, asset_id: &str) -> VaultResult<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE assets SET updated_at = ?1 WHERE id = ?2",
            params![now, asset_id],
        )?;
        Ok(())
    }

    /// Updates `assets.kind` for an existing asset (e.g. during sync finalize).
    pub fn set_asset_kind(&self, asset_id: &str, kind: &str) -> VaultResult<()> {
        let clean = kind.trim();
        if clean.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE assets SET kind = ?1, updated_at = ?2 WHERE id = ?3",
            params![clean, now, asset_id],
        )?;
        Ok(())
    }

    /// Updates title, tags, and `reference_meta` fields for an existing `kind = 'reference'` asset.
    #[allow(clippy::too_many_arguments)]
    pub fn update_reference_asset(
        &self,
        asset_id_or_variant: &str,
        title: Option<&str>,
        character_name: Option<&str>,
        skin_name: Option<&str>,
        ref_type: Option<&str>,
        tags: Option<&[String]>,
        notes: Option<&str>,
    ) -> VaultResult<(String, String)> {
        let (asset_id, opt_vid) = self.resolve_asset_ids(asset_id_or_variant)?;
        let variant_id = opt_vid.ok_or_else(|| {
            VaultError::InvalidArgument(format!(
                "Reference asset {asset_id} has no backing variant"
            ))
        })?;
        let now = Utc::now().to_rfc3339();

        if let Some(new_title) = title.map(str::trim).filter(|s| !s.is_empty()) {
            self.conn.execute(
                "UPDATE assets SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_title, now, asset_id],
            )?;
            // Best-effort sync variant display name if no UNIQUE(skin_id, name) collision
            let _ = self.conn.execute(
                "UPDATE variants SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_title, now, variant_id],
            );
        }

        if let Some(new_tags) = tags {
            let tags_json = serde_json::to_string(new_tags)?;
            self.conn.execute(
                "UPDATE variants SET tags_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![tags_json, now, variant_id],
            )?;
            self.conn.execute(
                "UPDATE assets SET updated_at = ?1 WHERE id = ?2",
                params![now, asset_id],
            )?;
        }

        let existing_meta = self.get_reference_meta(&asset_id)?;
        let final_type = ref_type
            .map(|s| self.normalize_ref_type_with_labels(Some(s)))
            .or_else(|| existing_meta.as_ref().map(|m| m.ref_type.clone()))
            .unwrap_or_else(|| "concept".to_string());
        let final_char = character_name
            .map(|s| s.trim().to_string())
            .or_else(|| existing_meta.as_ref().map(|m| m.character_name.clone()))
            .unwrap_or_default();
        let final_skin = skin_name
            .map(|s| s.trim().to_string())
            .or_else(|| existing_meta.as_ref().map(|m| m.skin_name.clone()))
            .unwrap_or_default();
        let final_notes = notes
            .map(|s| s.trim().to_string())
            .or_else(|| existing_meta.as_ref().map(|m| m.notes.clone()))
            .unwrap_or_default();

        self.upsert_reference_meta(
            &asset_id,
            &final_type,
            &final_char,
            &final_skin,
            &final_notes,
        )?;
        self.conn.execute(
            "UPDATE assets SET updated_at = ?1 WHERE id = ?2",
            params![now, asset_id],
        )?;
        Ok((asset_id, variant_id))
    }

    pub fn list_character_names(&self) -> VaultResult<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM characters WHERE name NOT LIKE '\\_%' ESCAPE '\\' ORDER BY sort_order ASC, name ASC",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Upserts a `part_occurrences` row and ensures a `part_bindings` row exists WITHOUT overwriting
    /// manual user customizations (display_name, slot, group_key, excluded, review_state, tags, notes)!
    /// If a manual binding existed for a previous commit on the same `(asset_id, fingerprint)` or `(asset_id, name)`,
    /// carries that manual binding forward cleanly!
    pub fn upsert_part_occurrence_preserving_bindings(
        &self,
        occ: &PartOccurrenceRecord,
    ) -> VaultResult<(PartOccurrenceRecord, bool)> {
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM part_occurrences
                 WHERE commit_id = ?1 AND file_id = ?2 AND (fingerprint = ?3 OR name = ?4)
                 LIMIT 1",
                params![occ.commit_id, occ.file_id, occ.fingerprint, occ.name],
                |row| row.get(0),
            )
            .optional()?;

        let mats_json = serde_json::to_string(&occ.materials)?;
        let tex_json = serde_json::to_string(&occ.textures)?;
        let bones_json = serde_json::to_string(&occ.bones)?;
        let deps_json = serde_json::to_string(&occ.dependencies)?;
        let warn_json = serde_json::to_string(&occ.warnings)?;

        let final_id = if let Some(eid) = existing_id {
            self.conn.execute(
                "UPDATE part_occurrences
                 SET file_hash = ?1, source_format = ?2, name = ?3, slot = ?4, locator_json = ?5,
                     fingerprint = ?6, vertex_count = ?7, face_count = ?8, materials_json = ?9,
                     textures_json = ?10, bones_json = ?11, dependencies_json = ?12,
                     confidence = ?13, needs_review = ?14, warnings_json = ?15
                 WHERE id = ?16",
                params![
                    occ.file_hash,
                    occ.source_format,
                    occ.name,
                    occ.slot,
                    occ.locator_json,
                    occ.fingerprint,
                    occ.vertex_count as i64,
                    occ.face_count as i64,
                    mats_json,
                    tex_json,
                    bones_json,
                    deps_json,
                    occ.confidence,
                    if occ.needs_review { 1 } else { 0 },
                    warn_json,
                    eid
                ],
            )?;
            eid
        } else {
            self.conn.execute(
                "INSERT INTO part_occurrences (
                    id, asset_id, commit_id, file_id, file_hash, source_format, name, slot,
                    locator_json, fingerprint, vertex_count, face_count, materials_json,
                    textures_json, bones_json, dependencies_json, confidence, needs_review,
                    warnings_json, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                params![
                    occ.id,
                    occ.asset_id,
                    occ.commit_id,
                    occ.file_id,
                    occ.file_hash,
                    occ.source_format,
                    occ.name,
                    occ.slot,
                    occ.locator_json,
                    occ.fingerprint,
                    occ.vertex_count as i64,
                    occ.face_count as i64,
                    mats_json,
                    tex_json,
                    bones_json,
                    deps_json,
                    occ.confidence,
                    if occ.needs_review { 1 } else { 0 },
                    warn_json,
                    occ.created_at
                ],
            )?;
            occ.id.clone()
        };

        // Ensure binding exists; if new, carry over any manual binding from same asset + fingerprint/name!
        let existing_binding_state: Option<(String, i64, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT review_state, excluded, group_key, display_name FROM part_bindings WHERE occurrence_id = ?1",
                params![final_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;

        let mut preserved_manual = false;
        if let Some((rstate, excl, gkey, dname)) = existing_binding_state {
            if rstate != "auto" || excl != 0 || gkey.is_some() || dname.is_some() {
                preserved_manual = true;
            }
        } else {
            let inherited: Option<(
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                i64,
                String,
                String,
                String,
                String,
            )> = self
                .conn
                .query_row(
                    "SELECT pb.part_asset_id, pb.display_name, pb.slot, pb.group_key, pb.excluded,
                            pb.review_state, pb.compatible_chars_json, pb.tags_json, pb.notes
                     FROM part_bindings pb
                     JOIN part_occurrences po ON po.id = pb.occurrence_id
                     WHERE po.asset_id = ?1 AND (po.fingerprint = ?2 OR po.name = ?3)
                       AND (pb.review_state != 'auto' OR pb.excluded != 0 OR pb.group_key IS NOT NULL OR pb.display_name IS NOT NULL)
                     ORDER BY pb.updated_at DESC
                     LIMIT 1",
                    params![occ.asset_id, occ.fingerprint, occ.name],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                            row.get(8)?,
                        ))
                    },
                )
                .optional()?;

            let now = Utc::now().to_rfc3339();
            let bid = Uuid::new_v4().to_string();
            if let Some((paid, dname, slot, gkey, excl, rstate, cchars, tags, notes)) = inherited {
                preserved_manual = true;
                self.conn.execute(
                    "INSERT INTO part_bindings (
                        id, occurrence_id, part_asset_id, display_name, slot, group_key,
                        excluded, review_state, compatible_chars_json, tags_json, notes, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![bid, final_id, paid, dname, slot, gkey, excl, rstate, cchars, tags, notes, now],
                )?;
            } else {
                self.conn.execute(
                    "INSERT INTO part_bindings (
                        id, occurrence_id, part_asset_id, display_name, slot, group_key,
                        excluded, review_state, compatible_chars_json, tags_json, notes, updated_at
                     ) VALUES (?1, ?2, NULL, NULL, NULL, NULL, 0, 'auto', '[]', '[]', '', ?3)",
                    params![bid, final_id, now],
                )?;
            }
        }

        let mut out = occ.clone();
        out.id = final_id;
        Ok((out, preserved_manual))
    }

    /// Marks stale occurrences in a commit (whose locator vanished on rescan) as `needs_rebind`
    /// without deleting historical manual bindings!
    pub fn mark_stale_part_occurrences_needs_rebind(
        &self,
        commit_id: &str,
        file_id: &str,
        active_occurrence_ids: &[String],
    ) -> VaultResult<u64> {
        let active_set: std::collections::HashSet<&str> =
            active_occurrence_ids.iter().map(String::as_str).collect();
        let mut stmt = self.conn.prepare(
            "SELECT id FROM part_occurrences WHERE commit_id = ?1 AND file_id = ?2",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![commit_id, file_id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let now = Utc::now().to_rfc3339();
        let mut marked = 0u64;
        for oid in ids {
            if !active_set.contains(oid.as_str()) {
                self.conn.execute(
                    "UPDATE part_bindings SET review_state = 'needs_rebind', updated_at = ?1 WHERE occurrence_id = ?2",
                    params![now, oid],
                )?;
                marked += 1;
            }
        }
        Ok(marked)
    }

    pub fn update_part_binding(
        &self,
        part_or_occurrence_id: &str,
        input: UpdatePartBindingInput,
    ) -> VaultResult<PartWardrobeItem> {
        // Resolve by occurrence_id OR part_bindings.id
        let occ_id: String = self
            .conn
            .query_row(
                "SELECT po.id FROM part_occurrences po
                 LEFT JOIN part_bindings pb ON pb.occurrence_id = po.id
                 WHERE po.id = ?1 OR pb.id = ?1
                 LIMIT 1",
                params![part_or_occurrence_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                VaultError::NotFound(format!("Part occurrence not found: {part_or_occurrence_id}"))
            })?;

        let existing: PartBindingRecord = self
            .conn
            .query_row(
                "SELECT id, occurrence_id, part_asset_id, display_name, slot, group_key,
                        excluded, review_state, compatible_chars_json, tags_json, notes, updated_at
                 FROM part_bindings WHERE occurrence_id = ?1",
                params![occ_id],
                Self::map_part_binding,
            )
            .optional()?
            .unwrap_or_else(|| PartBindingRecord {
                id: Uuid::new_v4().to_string(),
                occurrence_id: occ_id.clone(),
                part_asset_id: None,
                display_name: None,
                slot: None,
                group_key: None,
                excluded: false,
                review_state: "auto".to_string(),
                compatible_chars: Vec::new(),
                tags: Vec::new(),
                notes: String::new(),
                updated_at: Utc::now().to_rfc3339(),
            });

        let part_asset_id = input.part_asset_id.or(existing.part_asset_id);
        let display_name = input.display_name.or(existing.display_name);
        let slot = match input.slot {
            Some(raw) => {
                let norm = raw.trim().to_ascii_lowercase();
                if !crate::models::is_valid_part_slot_key(&norm) {
                    return Err(VaultError::InvalidArgument(format!(
                        "INVALID_SLOT_KEY: invalid part slot key '{norm}'"
                    )));
                }
                Some(norm)
            }
            None => existing.slot,
        };
        let group_key = input.group_key.or(existing.group_key);
        let excluded = input.excluded.unwrap_or(existing.excluded);
        let review_state = input.review_state.unwrap_or_else(|| {
            if excluded {
                "excluded".to_string()
            } else if existing.review_state == "auto" {
                "confirmed".to_string()
            } else {
                existing.review_state
            }
        });
        let compatible_chars = input.compatible_chars.unwrap_or(existing.compatible_chars);
        let tags = input.tags.unwrap_or(existing.tags);
        let notes = input.notes.unwrap_or(existing.notes);
        let now = Utc::now().to_rfc3339();

        self.conn.execute(
            "INSERT INTO part_bindings (
                id, occurrence_id, part_asset_id, display_name, slot, group_key,
                excluded, review_state, compatible_chars_json, tags_json, notes, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(occurrence_id) DO UPDATE SET
                part_asset_id = excluded.part_asset_id,
                display_name = excluded.display_name,
                slot = excluded.slot,
                group_key = excluded.group_key,
                excluded = excluded.excluded,
                review_state = excluded.review_state,
                compatible_chars_json = excluded.compatible_chars_json,
                tags_json = excluded.tags_json,
                notes = excluded.notes,
                updated_at = excluded.updated_at",
            params![
                existing.id,
                occ_id,
                part_asset_id,
                display_name,
                slot,
                group_key,
                if excluded { 1 } else { 0 },
                review_state,
                serde_json::to_string(&compatible_chars)?,
                serde_json::to_string(&tags)?,
                notes,
                now
            ],
        )?;

        self.get_part_wardrobe_item(&occ_id)
    }

    pub fn get_part_wardrobe_item(&self, part_or_occ_id: &str) -> VaultResult<PartWardrobeItem> {
        let mut stmt = self.conn.prepare(
            "SELECT
                po.id, po.asset_id, a.name, c.name, po.commit_id, ver.version_label,
                po.file_id, po.file_hash, po.source_format, po.name, po.slot,
                po.locator_json, po.fingerprint, po.vertex_count, po.face_count,
                po.materials_json, po.textures_json, po.bones_json, po.dependencies_json,
                po.confidence, po.needs_review, po.warnings_json, po.created_at,
                pb.part_asset_id, pb.display_name, pb.slot, pb.group_key, pb.excluded,
                pb.review_state, pb.compatible_chars_json, pb.tags_json, pb.notes, pb.updated_at,
                pv.active_version_id
             FROM part_occurrences po
             JOIN assets a ON a.id = po.asset_id
             JOIN versions ver ON ver.id = po.commit_id
             LEFT JOIN variants v ON v.id = a.legacy_variant_id
             LEFT JOIN skins s ON s.id = v.skin_id
             LEFT JOIN characters c ON c.id = s.character_id
             LEFT JOIN part_bindings pb ON pb.occurrence_id = po.id
             LEFT JOIN variants pv ON pv.id = pb.part_asset_id
             WHERE po.id = ?1
             LIMIT 1",
        )?;
        stmt.query_row(params![part_or_occ_id], Self::map_part_wardrobe_row)
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Part not found: {part_or_occ_id}")))
    }

    pub fn list_parts_wardrobe(
        &self,
        query: Option<&str>,
        slot_filter: Option<&str>,
        character_filter: Option<&str>,
        format_filter: Option<&str>,
        level_filter: Option<&str>,
        include_excluded: bool,
    ) -> VaultResult<Vec<PartWardrobeItem>> {
        self.list_parts_wardrobe_filtered(&PartWardrobeFilter {
            query,
            slot_filter,
            character_filter,
            format_filter,
            level_filter,
            asset_id: None,
            commit_id: None,
            include_excluded,
            limit: None,
            offset: None,
        })
    }

    pub fn list_parts_wardrobe_filtered(
        &self,
        filter: &PartWardrobeFilter<'_>,
    ) -> VaultResult<Vec<PartWardrobeItem>> {
        let q_low = filter
            .query
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let slot_low = filter
            .slot_filter
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "all");
        let char_low = filter
            .character_filter
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let fmt_low = filter
            .format_filter
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "all");
        let lvl_low = filter
            .level_filter
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty() && s != "ALL");
        let asset_id_clean = filter.asset_id.map(str::trim).filter(|s| !s.is_empty());
        let commit_id_clean = filter.commit_id.map(str::trim).filter(|s| !s.is_empty());

        let mut where_clauses: Vec<String> = Vec::new();
        let mut bound: Vec<rusqlite::types::Value> = Vec::new();

        if !filter.include_excluded {
            where_clauses.push("COALESCE(pb.excluded, 0) = 0".to_string());
        }
        if let Some(ref sl) = slot_low {
            bound.push(rusqlite::types::Value::Text(sl.clone()));
            where_clauses.push(format!(
                "LOWER(COALESCE(NULLIF(TRIM(pb.slot), ''), po.slot)) = ?{}",
                bound.len()
            ));
        }
        if let Some(ref fm) = fmt_low {
            bound.push(rusqlite::types::Value::Text(fm.clone()));
            where_clauses.push(format!("LOWER(po.source_format) = ?{}", bound.len()));
        }
        if let Some(ref lv) = lvl_low {
            if lv == "L2" {
                where_clauses.push("pb.part_asset_id IS NOT NULL".to_string());
            } else if lv == "L1" {
                where_clauses.push("pb.part_asset_id IS NULL".to_string());
            } else {
                return Ok(Vec::new());
            }
        }
        if let Some(aid) = asset_id_clean {
            bound.push(rusqlite::types::Value::Text(aid.to_string()));
            where_clauses.push(format!("po.asset_id = ?{}", bound.len()));
        }
        if let Some(cid) = commit_id_clean {
            bound.push(rusqlite::types::Value::Text(cid.to_string()));
            where_clauses.push(format!("po.commit_id = ?{}", bound.len()));
        }
        if let Some(ref ch) = char_low {
            let escaped = format!(
                "%{}%",
                ch.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            );
            bound.push(rusqlite::types::Value::Text(escaped));
            let idx = bound.len();
            where_clauses.push(format!(
                "(LOWER(COALESCE(c.name, '')) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(COALESCE(pb.compatible_chars_json, '')) LIKE ?{idx} ESCAPE '\\')"
            ));
        }
        if let Some(ref q) = q_low {
            let escaped = format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            );
            bound.push(rusqlite::types::Value::Text(escaped));
            let idx = bound.len();
            where_clauses.push(format!(
                "(LOWER(COALESCE(NULLIF(TRIM(pb.display_name), ''), po.name)) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(po.name) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(a.name) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(COALESCE(pb.group_key, '')) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(po.materials_json) LIKE ?{idx} ESCAPE '\\' \
                  OR LOWER(COALESCE(pb.tags_json, '')) LIKE ?{idx} ESCAPE '\\')"
            ));
        }

        let mut sql = String::from(
            "SELECT
                po.id, po.asset_id, a.name, c.name, po.commit_id, ver.version_label,
                po.file_id, po.file_hash, po.source_format, po.name, po.slot,
                po.locator_json, po.fingerprint, po.vertex_count, po.face_count,
                po.materials_json, po.textures_json, po.bones_json, po.dependencies_json,
                po.confidence, po.needs_review, po.warnings_json, po.created_at,
                pb.part_asset_id, pb.display_name, pb.slot, pb.group_key, pb.excluded,
                pb.review_state, pb.compatible_chars_json, pb.tags_json, pb.notes, pb.updated_at,
                pv.active_version_id
             FROM part_occurrences po
             JOIN assets a ON a.id = po.asset_id
             JOIN versions ver ON ver.id = po.commit_id
             LEFT JOIN variants v ON v.id = a.legacy_variant_id
             LEFT JOIN skins s ON s.id = v.skin_id
             LEFT JOIN characters c ON c.id = s.character_id
             LEFT JOIN part_bindings pb ON pb.occurrence_id = po.id
             LEFT JOIN variants pv ON pv.id = pb.part_asset_id",
        );
        if !where_clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&where_clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY po.created_at DESC, po.name ASC");

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(bound.iter()),
            Self::map_part_wardrobe_row,
        )?;
        let mut out = Vec::new();
        for item_res in rows {
            out.push(item_res?);
        }

        // Synthesize standalone `assets WHERE kind = 'part'` not already bound via `part_bindings.part_asset_id`.
        if lvl_low.as_deref() != Some("L1") {
            let standalone = self.collect_standalone_l2_parts(
                q_low.as_deref(),
                slot_low.as_deref(),
                char_low.as_deref(),
                fmt_low.as_deref(),
                asset_id_clean,
                commit_id_clean,
            )?;
            out.extend(standalone);
        }

        // Sort L2 before L1, preserving newest-first creation ordering within each level.
        out.sort_by(|a, b| {
            let rank = |lvl: &str| match lvl {
                "L2" => 0u8,
                "L1" => 1u8,
                _ => 2u8,
            };
            rank(&a.level)
                .cmp(&rank(&b.level))
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| a.display_name.cmp(&b.display_name))
        });

        let offset = filter.offset.unwrap_or(0);
        if offset > 0 {
            if offset >= out.len() {
                return Ok(Vec::new());
            }
            out.drain(0..offset);
        }
        if let Some(lim) = filter.limit {
            out.truncate(lim);
        }
        Ok(out)
    }

    fn collect_standalone_l2_parts(
        &self,
        q_low: Option<&str>,
        slot_low: Option<&str>,
        char_low: Option<&str>,
        fmt_low: Option<&str>,
        asset_id_clean: Option<&str>,
        commit_id_clean: Option<&str>,
    ) -> VaultResult<Vec<PartWardrobeItem>> {
        use std::collections::HashSet;

        let mut bound_ids: HashSet<String> = HashSet::new();
        {
            let mut bst = self.conn.prepare(
                "SELECT DISTINCT part_asset_id FROM part_bindings WHERE part_asset_id IS NOT NULL",
            )?;
            let brows = bst.query_map([], |row| row.get::<_, String>(0))?;
            for r in brows {
                bound_ids.insert(r?);
            }
        }

        let slot_defs = self
            .get_part_slot_registry()
            .unwrap_or_else(|_| default_part_slot_definitions());
        let known_slot_keys: HashSet<String> = slot_defs
            .iter()
            .map(|d| d.key.trim().to_ascii_lowercase())
            .collect();

        let known_chars: HashSet<String> = {
            let mut cst = self.conn.prepare("SELECT name FROM characters")?;
            let crows = cst.query_map([], |row| row.get::<_, String>(0))?;
            let mut set = HashSet::new();
            for r in crows {
                let n = r?;
                let t = n.trim();
                if !t.is_empty() && !t.starts_with('_') {
                    set.insert(t.to_lowercase());
                }
            }
            set
        };

        let mut astmt = self.conn.prepare(
            "SELECT
                a.id, a.name, a.legacy_variant_id, a.created_at, a.updated_at,
                v.active_version_id, v.tags_json, c.name
             FROM assets a
             LEFT JOIN variants v ON v.id = a.legacy_variant_id
             LEFT JOIN skins s ON s.id = v.skin_id
             LEFT JOIN characters c ON c.id = s.character_id
             WHERE a.kind = 'part'
             ORDER BY a.created_at DESC, a.name ASC",
        )?;
        let part_rows: Vec<(
            String,
            String,
            Option<String>,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = astmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(astmt);

        let mut results = Vec::new();
        for (
            asset_id,
            asset_name,
            legacy_variant_id,
            created_at,
            updated_at,
            active_version_id,
            tags_json,
            raw_char_name,
        ) in part_rows
        {
            if bound_ids.contains(&asset_id) {
                continue;
            }
            if let Some(aid) = asset_id_clean {
                if asset_id != aid {
                    continue;
                }
            }

            let resolved_ver: Option<(String, String)> = if let Some(ref vid) = active_version_id {
                self.conn
                    .query_row(
                        "SELECT id, version_label FROM versions WHERE id = ?1",
                        params![vid],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?
            } else if let Some(ref lvid) = legacy_variant_id {
                self.conn
                    .query_row(
                        "SELECT id, version_label FROM versions WHERE variant_id = ?1 ORDER BY created_at DESC LIMIT 1",
                        params![lvid],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?
            } else {
                None
            };

            let (part_commit_id, version_label) = match resolved_ver {
                Some((cid, label)) => (Some(cid), label),
                None => continue,
            };

            if let Some(cid_filter) = commit_id_clean {
                if part_commit_id.as_deref() != Some(cid_filter) {
                    continue;
                }
            }

            let tags: Vec<String> = tags_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();

            let mut file_id = String::new();
            let mut file_hash = String::new();
            let mut inferred_format = String::new();
            if let Some(ref cid) = part_commit_id {
                let mut fstmt = self.conn.prepare(
                    "SELECT id, rel_path, role, blake3_hash
                     FROM version_files
                     WHERE version_id = ?1
                     ORDER BY rel_path ASC",
                )?;
                let files: Vec<(String, String, String, String)> = fstmt
                    .query_map(params![cid], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                drop(fstmt);

                if let Some((fid, _, _, fhash)) = files.iter().find(|(_, rel, role, _)| {
                    role.eq_ignore_ascii_case("pmx") || rel.to_ascii_lowercase().ends_with(".pmx")
                }) {
                    inferred_format = "pmx".to_string();
                    file_id = fid.clone();
                    file_hash = fhash.clone();
                } else if let Some((fid, _, _, fhash)) = files.iter().find(|(_, rel, role, _)| {
                    role.eq_ignore_ascii_case("blend")
                        || rel.to_ascii_lowercase().ends_with(".blend")
                }) {
                    inferred_format = "blend".to_string();
                    file_id = fid.clone();
                    file_hash = fhash.clone();
                } else if let Some((fid, _, _, fhash)) = files.first() {
                    file_id = fid.clone();
                    file_hash = fhash.clone();
                }
            }

            if inferred_format.is_empty() {
                if tags.iter().any(|t| t.eq_ignore_ascii_case("pmx")) {
                    inferred_format = "pmx".to_string();
                } else if tags.iter().any(|t| t.eq_ignore_ascii_case("blend")) {
                    inferred_format = "blend".to_string();
                } else {
                    inferred_format = "pmx".to_string();
                }
            }

            let slot = Self::infer_standalone_part_slot(
                &asset_name,
                &tags,
                &slot_defs,
                &known_slot_keys,
            );

            let character_name = raw_char_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.starts_with('_'))
                .or_else(|| {
                    let is_meta = |t: &str| {
                        let tl = t.trim().to_ascii_lowercase();
                        tl.is_empty()
                            || matches!(
                                tl.as_str(),
                                "l1" | "l2" | "l3" | "pmx" | "blend" | "part" | "model" | "adaptation"
                            )
                            || tl.starts_with("from:")
                            || tl.starts_with("slot:")
                            || known_slot_keys.contains(&tl)
                    };
                    tags.iter()
                        .find(|t| !is_meta(t) && known_chars.contains(&t.trim().to_lowercase()))
                        .or_else(|| tags.iter().find(|t| !is_meta(t)))
                        .map(|s| s.trim().to_string())
                });

            if let Some(sl) = slot_low {
                if slot.to_ascii_lowercase() != sl {
                    continue;
                }
            }
            if let Some(fm) = fmt_low {
                if inferred_format.to_ascii_lowercase() != fm {
                    continue;
                }
            }
            if let Some(ch) = char_low {
                let char_hit = character_name
                    .as_deref()
                    .is_some_and(|cn| cn.to_lowercase().contains(ch))
                    || tags.iter().any(|t| t.to_lowercase().contains(ch));
                if !char_hit {
                    continue;
                }
            }
            if let Some(q) = q_low {
                let q_hit = asset_name.to_lowercase().contains(q)
                    || slot.to_lowercase().contains(q)
                    || character_name
                        .as_deref()
                        .is_some_and(|cn| cn.to_lowercase().contains(q))
                    || tags.iter().any(|t| t.to_lowercase().contains(q));
                if !q_hit {
                    continue;
                }
            }

            results.push(PartWardrobeItem {
                id: asset_id.clone(),
                occurrence_id: format!("standalone:{asset_id}"),
                asset_id: asset_id.clone(),
                asset_name: asset_name.clone(),
                character_name,
                commit_id: part_commit_id.clone().unwrap_or_default(),
                version_label,
                file_id,
                file_hash,
                source_format: inferred_format,
                name: asset_name.clone(),
                display_name: asset_name,
                slot,
                level: "L2".to_string(),
                part_asset_id: Some(asset_id),
                part_commit_id,
                group_key: None,
                excluded: false,
                review_state: "confirmed".to_string(),
                locator: serde_json::json!({ "standalone": true }),
                fingerprint: String::new(),
                vertex_count: 0,
                face_count: 0,
                materials: Vec::new(),
                textures: Vec::new(),
                bones: Vec::new(),
                dependencies: Vec::new(),
                compatible_chars: Vec::new(),
                tags,
                notes: String::new(),
                confidence: 1.0,
                needs_review: false,
                warnings: Vec::new(),
                created_at,
                updated_at,
            });
        }

        Ok(results)
    }

    fn infer_standalone_part_slot(
        asset_name: &str,
        tags: &[String],
        slot_defs: &[PartSlotDefinition],
        known_slot_keys: &std::collections::HashSet<String>,
    ) -> String {
        // 1. Prefer explicit registered slot key in variant tags (stripping optional `slot:` prefix, excluding `"other"` first).
        for tag in tags {
            let tl = tag.trim().to_ascii_lowercase();
            let candidate = tl.strip_prefix("slot:").unwrap_or(&tl);
            if candidate != "other" && known_slot_keys.contains(candidate) {
                return candidate.to_string();
            }
        }

        // 2. Fallback to slot registry keyword matching against asset name:
        //    custom slots first, then built-ins in specificity order.
        let lower_name = asset_name.to_lowercase();
        for def in slot_defs {
            if def.builtin {
                continue;
            }
            let key = def.key.trim().to_ascii_lowercase();
            if key.is_empty() || key == "other" {
                continue;
            }
            if def
                .keywords
                .iter()
                .any(|kw| !kw.trim().is_empty() && lower_name.contains(&kw.trim().to_lowercase()))
            {
                return key;
            }
        }

        const BUILTIN_ORDER: &[&str] = &[
            "hair",
            "shoes",
            "accessory",
            "outfit",
            "top",
            "bottom",
            "head",
            "body",
            "material",
            "physics",
        ];
        let builtin_by_key: HashMap<String, &PartSlotDefinition> = slot_defs
            .iter()
            .filter(|d| d.builtin)
            .map(|d| (d.key.trim().to_ascii_lowercase(), d))
            .collect();
        for &spec_key in BUILTIN_ORDER {
            if let Some(def) = builtin_by_key.get(spec_key) {
                if def.keywords.iter().any(|kw| {
                    !kw.trim().is_empty() && lower_name.contains(&kw.trim().to_lowercase())
                }) {
                    return spec_key.to_string();
                }
            }
        }

        "other".to_string()
    }

    fn map_part_wardrobe_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PartWardrobeItem> {
        let occ_id: String = row.get(0)?;
        let raw_name: String = row.get(9)?;
        let raw_slot: String = row.get(10)?;
        let locator_str: String = row.get(11)?;
        let mats_str: String = row.get(15)?;
        let tex_str: String = row.get(16)?;
        let bones_str: String = row.get(17)?;
        let deps_str: String = row.get(18)?;
        let needs_rev_i: i64 = row.get(20)?;
        let warn_str: String = row.get(21)?;
        let created_at: String = row.get(22)?;

        let part_asset_id: Option<String> = row.get(23)?;
        let disp_opt: Option<String> = row.get(24)?;
        let slot_opt: Option<String> = row.get(25)?;
        let group_key: Option<String> = row.get(26)?;
        let excl_i: Option<i64> = row.get(27)?;
        let rstate_opt: Option<String> = row.get(28)?;
        let cchars_str: Option<String> = row.get(29)?;
        let tags_str: Option<String> = row.get(30)?;
        let notes_opt: Option<String> = row.get(31)?;
        let upd_opt: Option<String> = row.get(32)?;
        let part_commit_id: Option<String> = row.get(33)?;

        let level = if part_asset_id.is_some() {
            "L2".to_string()
        } else {
            "L1".to_string()
        };
        let display_name = disp_opt
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| raw_name.clone());
        let slot = slot_opt
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(raw_slot);
        let excluded = excl_i.unwrap_or(0) != 0;

        Ok(PartWardrobeItem {
            id: occ_id.clone(),
            occurrence_id: occ_id,
            asset_id: row.get(1)?,
            asset_name: row.get(2)?,
            character_name: row.get(3)?,
            commit_id: row.get(4)?,
            version_label: row.get(5)?,
            file_id: row.get(6)?,
            file_hash: row.get(7)?,
            source_format: row.get(8)?,
            name: raw_name,
            display_name,
            slot,
            level,
            part_asset_id,
            part_commit_id,
            group_key,
            excluded,
            review_state: rstate_opt.unwrap_or_else(|| "auto".to_string()),
            locator: serde_json::from_str(&locator_str).unwrap_or_else(|_| serde_json::json!({})),
            fingerprint: row.get(12)?,
            vertex_count: row.get::<_, i64>(13)?.max(0) as u64,
            face_count: row.get::<_, i64>(14)?.max(0) as u64,
            materials: serde_json::from_str(&mats_str).unwrap_or_default(),
            textures: serde_json::from_str(&tex_str).unwrap_or_default(),
            bones: serde_json::from_str(&bones_str).unwrap_or_default(),
            dependencies: serde_json::from_str(&deps_str).unwrap_or_default(),
            compatible_chars: cchars_str
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default(),
            tags: tags_str
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default(),
            notes: notes_opt.unwrap_or_default(),
            confidence: row.get(19)?,
            needs_review: needs_rev_i != 0,
            warnings: serde_json::from_str(&warn_str).unwrap_or_default(),
            created_at: created_at.clone(),
            updated_at: upd_opt.unwrap_or(created_at),
        })
    }

    pub fn replace_commit_dependencies(
        &self,
        owner_commit_id: &str,
        deps: &[DependencyRecord],
    ) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM dependencies WHERE owner_commit_id = ?1",
            params![owner_commit_id],
        )?;
        for d in deps {
            self.conn.execute(
                "INSERT INTO dependencies (
                    id, owner_commit_id, target_asset_id, target_commit_id, role, required, rel_path_override, notes
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    d.id,
                    owner_commit_id,
                    d.target_asset_id,
                    d.target_commit_id,
                    d.role,
                    if d.required { 1 } else { 0 },
                    d.rel_path_override,
                    d.notes
                ],
            )?;
        }
        Ok(())
    }

    pub fn upsert_commit_dependency_by_role(
        &self,
        owner_commit_id: &str,
        role: &str,
        dep: &DependencyRecord,
    ) -> VaultResult<DependencyRecord> {
        let clean_role = role.trim();
        if clean_role.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Dependency role cannot be empty".to_string(),
            ));
        }
        let id = if dep.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            dep.id.trim().to_string()
        };
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            self.conn.execute(
                "DELETE FROM dependencies WHERE owner_commit_id = ?1 AND role = ?2",
                params![owner_commit_id, clean_role],
            )?;
            self.conn.execute(
                "INSERT INTO dependencies (
                    id, owner_commit_id, target_asset_id, target_commit_id, role, required, rel_path_override, notes
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    owner_commit_id,
                    dep.target_asset_id,
                    dep.target_commit_id,
                    clean_role,
                    if dep.required { 1 } else { 0 },
                    dep.rel_path_override,
                    dep.notes
                ],
            )?;
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(DependencyRecord {
                    id,
                    owner_commit_id: owner_commit_id.to_string(),
                    target_asset_id: dep.target_asset_id.clone(),
                    target_commit_id: dep.target_commit_id.clone(),
                    role: clean_role.to_string(),
                    required: dep.required,
                    rel_path_override: dep.rel_path_override.clone(),
                    notes: dep.notes.clone(),
                })
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn list_dependents_by_target_commit(
        &self,
        target_commit_id: &str,
        role_filter: Option<&str>,
    ) -> VaultResult<Vec<DependencyRecord>> {
        let clean_role = role_filter.map(str::trim).filter(|s| !s.is_empty());
        let rows = if let Some(role) = clean_role {
            let mut stmt = self.conn.prepare(
                "SELECT id, owner_commit_id, target_asset_id, target_commit_id, role, required, rel_path_override, notes
                 FROM dependencies WHERE target_commit_id = ?1 AND role = ?2",
            )?;
            let mapped = stmt.query_map(params![target_commit_id, role], |row| {
                Ok(DependencyRecord {
                    id: row.get(0)?,
                    owner_commit_id: row.get(1)?,
                    target_asset_id: row.get(2)?,
                    target_commit_id: row.get(3)?,
                    role: row.get(4)?,
                    required: row.get::<_, i64>(5)? != 0,
                    rel_path_override: row.get(6)?,
                    notes: row.get(7)?,
                })
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, owner_commit_id, target_asset_id, target_commit_id, role, required, rel_path_override, notes
                 FROM dependencies WHERE target_commit_id = ?1",
            )?;
            let mapped = stmt.query_map(params![target_commit_id], |row| {
                Ok(DependencyRecord {
                    id: row.get(0)?,
                    owner_commit_id: row.get(1)?,
                    target_asset_id: row.get(2)?,
                    target_commit_id: row.get(3)?,
                    role: row.get(4)?,
                    required: row.get::<_, i64>(5)? != 0,
                    rel_path_override: row.get(6)?,
                    notes: row.get(7)?,
                })
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn list_commit_dependencies(&self, owner_commit_id: &str) -> VaultResult<Vec<DependencyRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, owner_commit_id, target_asset_id, target_commit_id, role, required, rel_path_override, notes
             FROM dependencies WHERE owner_commit_id = ?1",
        )?;
        let rows = stmt.query_map(params![owner_commit_id], |row| {
            Ok(DependencyRecord {
                id: row.get(0)?,
                owner_commit_id: row.get(1)?,
                target_asset_id: row.get(2)?,
                target_commit_id: row.get(3)?,
                role: row.get(4)?,
                required: row.get::<_, i64>(5)? != 0,
                rel_path_override: row.get(6)?,
                notes: row.get(7)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn replace_assembly_slots(
        &self,
        owner_commit_id: &str,
        slots: &[AssemblySlotRecord],
    ) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM assembly_slots WHERE owner_commit_id = ?1",
            params![owner_commit_id],
        )?;
        for s in slots {
            self.conn.execute(
                "INSERT INTO assembly_slots (
                    id, owner_commit_id, slot, ordinal, target_asset_id, target_commit_id, parameters_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    s.id,
                    owner_commit_id,
                    s.slot,
                    s.ordinal,
                    s.target_asset_id,
                    s.target_commit_id,
                    serde_json::to_string(&s.parameters)?
                ],
            )?;
        }
        Ok(())
    }

    pub fn list_assembly_slots(&self, owner_commit_id: &str) -> VaultResult<Vec<AssemblySlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, owner_commit_id, slot, ordinal, target_asset_id, target_commit_id, parameters_json
             FROM assembly_slots WHERE owner_commit_id = ?1 ORDER BY ordinal ASC",
        )?;
        let rows = stmt.query_map(params![owner_commit_id], |row| {
            let p_str: String = row.get(6)?;
            Ok(AssemblySlotRecord {
                id: row.get(0)?,
                owner_commit_id: row.get(1)?,
                slot: row.get(2)?,
                ordinal: row.get(3)?,
                target_asset_id: row.get(4)?,
                target_commit_id: row.get(5)?,
                parameters: serde_json::from_str(&p_str).unwrap_or_else(|_| serde_json::json!({})),
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_assembly_slots_for_commit(
        &self,
        owner_commit_id: &str,
    ) -> VaultResult<Vec<AssemblySlotRecord>> {
        self.list_assembly_slots(owner_commit_id)
    }

    /// Transactionally replaces `assembly_slots` for `owner_commit_id` (used by NAS composition sync).
    pub fn replace_assembly_slots_for_commit(
        &self,
        owner_commit_id: &str,
        slots: &[AssemblySlotRecord],
    ) -> VaultResult<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res = self.replace_assembly_slots(owner_commit_id, slots);
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Transactionally replaces `dependencies` for `owner_commit_id` (used by NAS composition sync).
    pub fn replace_commit_dependencies_for_commit(
        &self,
        owner_commit_id: &str,
        deps: &[DependencyRecord],
    ) -> VaultResult<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let res = self.replace_commit_dependencies(owner_commit_id, deps);
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn commit_exists(&self, commit_id: &str) -> VaultResult<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM versions WHERE id = ?1",
                params![commit_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Resolves a synced asset reference using strict priority:
    /// 1. Direct `preferred_id` (`resolve_asset_ids`)
    /// 2. `hint_commit_id` (`versions.id` -> `variant_id` -> `asset_id`)
    /// 3. Name matching: `(character_name, skin_name, variant_name)` for `model`,
    ///    or `(asset_kind, asset_name)` for non-model assets.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_asset_id_by_commit_or_names(
        &self,
        preferred_id: &str,
        asset_kind: &str,
        asset_name: &str,
        character_name: Option<&str>,
        skin_name: Option<&str>,
        variant_name: Option<&str>,
        hint_commit_id: Option<&str>,
    ) -> VaultResult<Option<String>> {
        let clean_pref = preferred_id.trim();
        if !clean_pref.is_empty() {
            if let Ok((aid, _)) = self.resolve_asset_ids(clean_pref) {
                return Ok(Some(aid));
            }
        }

        if let Some(cid) = hint_commit_id.map(str::trim).filter(|s| !s.is_empty()) {
            let var_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT variant_id FROM versions WHERE id = ?1",
                    params![cid],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(vid) = var_id {
                if let Ok((aid, _)) = self.resolve_asset_ids(&vid) {
                    return Ok(Some(aid));
                }
            }
        }

        let clean_kind = asset_kind.trim().to_ascii_lowercase();
        if clean_kind == "model" {
            if let (Some(cn), Some(sn), Some(vn)) = (
                character_name.map(str::trim).filter(|s| !s.is_empty()),
                skin_name.map(str::trim).filter(|s| !s.is_empty()),
                variant_name.map(str::trim).filter(|s| !s.is_empty()),
            ) {
                let matched_vid: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT v.id
                         FROM variants v
                         JOIN skins s ON s.id = v.skin_id
                         JOIN characters c ON c.id = s.character_id
                         WHERE c.name = ?1 AND s.name = ?2 AND v.name = ?3
                         LIMIT 1",
                        params![cn, sn, vn],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(vid) = matched_vid {
                    if let Ok((aid, _)) = self.resolve_asset_ids(&vid) {
                        return Ok(Some(aid));
                    }
                }
            }
        }

        let clean_name = asset_name.trim();
        if !clean_kind.is_empty() && !clean_name.is_empty() {
            let matched_aid: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM assets WHERE kind = ?1 AND name = ?2 ORDER BY updated_at DESC LIMIT 1",
                    params![clean_kind, clean_name],
                    |row| row.get(0),
                )
                .optional()?;
            if matched_aid.is_some() {
                return Ok(matched_aid);
            }
        }

        Ok(None)
    }

    pub fn replace_media_tracks(
        &self,
        project_commit_id: &str,
        tracks: &[MediaTrackRecord],
    ) -> VaultResult<()> {
        self.conn.execute(
            "DELETE FROM media_tracks WHERE project_commit_id = ?1",
            params![project_commit_id],
        )?;
        for t in tracks {
            self.conn.execute(
                "INSERT INTO media_tracks (
                    id, project_commit_id, track_kind, track_name, target_asset_id, target_commit_id,
                    file_id, offset_us, fps_num, fps_den, in_us, out_us, speed, loop_flag, metadata_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    t.id,
                    project_commit_id,
                    t.track_kind,
                    t.track_name,
                    t.target_asset_id,
                    t.target_commit_id,
                    t.file_id,
                    t.offset_us,
                    t.fps_num,
                    t.fps_den,
                    t.in_us,
                    t.out_us,
                    t.speed,
                    if t.loop_flag { 1 } else { 0 },
                    serde_json::to_string(&t.metadata)?
                ],
            )?;
        }
        Ok(())
    }

    pub fn list_media_tracks(&self, project_commit_id: &str) -> VaultResult<Vec<MediaTrackRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_commit_id, track_kind, track_name, target_asset_id, target_commit_id,
                    file_id, offset_us, fps_num, fps_den, in_us, out_us, speed, loop_flag, metadata_json
             FROM media_tracks WHERE project_commit_id = ?1 ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map(params![project_commit_id], |row| {
            let m_str: String = row.get(14)?;
            Ok(MediaTrackRecord {
                id: row.get(0)?,
                project_commit_id: row.get(1)?,
                track_kind: row.get(2)?,
                track_name: row.get(3)?,
                target_asset_id: row.get(4)?,
                target_commit_id: row.get(5)?,
                file_id: row.get(6)?,
                offset_us: row.get(7)?,
                fps_num: row.get(8)?,
                fps_den: row.get(9)?,
                in_us: row.get(10)?,
                out_us: row.get(11)?,
                speed: row.get(12)?,
                loop_flag: row.get::<_, i64>(13)? != 0,
                metadata: serde_json::from_str(&m_str).unwrap_or_else(|_| serde_json::json!({})),
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn insert_job(&self, job: &JobRecord) -> VaultResult<()> {
        let res_str = job.result.as_ref().map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "INSERT INTO jobs (
                id, kind, input_hash, status, progress, stage, message,
                error_code, error_detail, result_json, artifact_path, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                job.id,
                job.kind,
                job.input_hash,
                job.status,
                job.progress,
                job.stage,
                job.message,
                job.error_code,
                job.error_detail,
                res_str,
                job.artifact_path,
                job.created_at,
                job.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn update_job(&self, job: &JobRecord) -> VaultResult<()> {
        let res_str = job.result.as_ref().map(serde_json::to_string).transpose()?;
        self.conn.execute(
            "UPDATE jobs SET
                status = ?1, progress = ?2, stage = ?3, message = ?4,
                error_code = ?5, error_detail = ?6, result_json = ?7,
                artifact_path = ?8, updated_at = ?9
             WHERE id = ?10",
            params![
                job.status,
                job.progress,
                job.stage,
                job.message,
                job.error_code,
                job.error_detail,
                res_str,
                job.artifact_path,
                job.updated_at,
                job.id
            ],
        )?;
        Ok(())
    }

    pub fn get_job(&self, job_id: &str) -> VaultResult<JobRecord> {
        self.conn
            .query_row(
                "SELECT id, kind, input_hash, status, progress, stage, message,
                        error_code, error_detail, result_json, artifact_path, created_at, updated_at
                 FROM jobs WHERE id = ?1",
                params![job_id],
                Self::map_job,
            )
            .optional()?
            .ok_or_else(|| VaultError::NotFound(format!("Job not found: {job_id}")))
    }

    pub fn list_jobs(&self, limit: usize) -> VaultResult<Vec<JobRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, input_hash, status, progress, stage, message,
                    error_code, error_detail, result_json, artifact_path, created_at, updated_at
             FROM jobs ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], Self::map_job)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn insert_lease(&self, lease: &LeaseRecord) -> VaultResult<()> {
        self.conn.execute(
            "INSERT INTO leases (id, job_id, commit_id, file_hash, expires_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                lease.id,
                lease.job_id,
                lease.commit_id,
                lease.file_hash,
                lease.expires_at,
                lease.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_active_leases(&self) -> VaultResult<Vec<LeaseRecord>> {
        let now = Utc::now().to_rfc3339();
        let mut stmt = self.conn.prepare(
            "SELECT id, job_id, commit_id, file_hash, expires_at, created_at
             FROM leases WHERE expires_at > ?1",
        )?;
        let rows = stmt.query_map(params![now], |row| {
            Ok(LeaseRecord {
                id: row.get(0)?,
                job_id: row.get(1)?,
                commit_id: row.get(2)?,
                file_hash: row.get(3)?,
                expires_at: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn delete_leases_for_job(&self, job_id: &str) -> VaultResult<()> {
        self.conn
            .execute("DELETE FROM leases WHERE job_id = ?1", params![job_id])?;
        Ok(())
    }

    /// Lists all referenced commit IDs across `dependencies`, `assembly_slots`, `media_tracks`,
    /// `branch_compositions`, and `branch_composition_slots` for GC protection!
    pub fn list_all_referenced_target_commits(&self) -> VaultResult<Vec<String>> {
        let mut out = Vec::new();
        for sql in [
            "SELECT DISTINCT target_commit_id FROM dependencies WHERE target_commit_id IS NOT NULL",
            "SELECT DISTINCT target_commit_id FROM assembly_slots WHERE target_commit_id IS NOT NULL",
            "SELECT DISTINCT target_commit_id FROM media_tracks WHERE target_commit_id IS NOT NULL",
            "SELECT DISTINCT last_synced_base_commit_id FROM branch_compositions WHERE last_synced_base_commit_id IS NOT NULL",
            "SELECT DISTINCT pinned_commit_id FROM branch_composition_slots WHERE pinned_commit_id IS NOT NULL",
        ] {
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Parts-Driven Composable Branches & Saved Assemblies Helpers
    // -------------------------------------------------------------------------

    pub const MAX_BRANCH_COMPOSITION_DEPTH: usize = 8;

    /// Rejects self-references, cycles, and derivation chains deeper than 8 hops.
    pub fn check_branch_composition_cycle(
        &self,
        asset_id: &str,
        branch_name: &str,
        candidate_base_asset_id: &str,
        candidate_base_branch_name: &str,
    ) -> VaultResult<()> {
        let target_key = (asset_id.to_string(), branch_name.trim().to_string());
        let mut cur_asset = candidate_base_asset_id.to_string();
        let mut cur_branch = candidate_base_branch_name.trim().to_string();
        let mut visited = std::collections::HashSet::new();
        visited.insert(target_key.clone());

        for depth in 1..=Self::MAX_BRANCH_COMPOSITION_DEPTH + 1 {
            let cur_key = (cur_asset.clone(), cur_branch.clone());
            if cur_key == target_key {
                return Err(VaultError::InvalidArgument(format!(
                    "Branch composition cycle detected: '{branch_name}' cannot derive from '{candidate_base_branch_name}'"
                )));
            }
            if !visited.insert(cur_key) {
                return Err(VaultError::InvalidArgument(
                    "Branch composition cycle detected in upstream chain".to_string(),
                ));
            }
            if depth > Self::MAX_BRANCH_COMPOSITION_DEPTH {
                return Err(VaultError::InvalidArgument(format!(
                    "Branch composition chain exceeds maximum depth of {}",
                    Self::MAX_BRANCH_COMPOSITION_DEPTH
                )));
            }
            let next: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT base_asset_id, base_branch_name FROM branch_compositions WHERE asset_id = ?1 AND branch_name = ?2",
                    params![cur_asset, cur_branch],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            match next {
                Some((na, nb)) => {
                    cur_asset = na;
                    cur_branch = nb;
                }
                None => break,
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.upsert_branch_composition_inner(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            BranchRole::Source,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            None,
            slots,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition_with_role(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        branch_role: BranchRole,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.upsert_branch_composition_inner(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            branch_role,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            None,
            slots,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_branch_composition_with_recipe(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        branch_role: BranchRole,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        recipe: Option<&AssemblyRecipeV1>,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        self.upsert_branch_composition_inner(
            asset_id,
            branch_name,
            base_asset_id,
            base_branch_name,
            branch_role,
            compose_mode,
            auto_sync,
            preserve_local_overlays,
            Some(recipe),
            slots,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_branch_composition_inner(
        &self,
        asset_id: &str,
        branch_name: &str,
        base_asset_id: &str,
        base_branch_name: &str,
        branch_role: BranchRole,
        compose_mode: BranchComposeMode,
        auto_sync: bool,
        preserve_local_overlays: bool,
        recipe_update: Option<Option<&AssemblyRecipeV1>>,
        slots: &[BranchCompositionSlotInput],
    ) -> VaultResult<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)> {
        let (resolved_asset_id, _) = self.resolve_asset_ids(asset_id)?;
        let (resolved_base_asset_id, _) = self.resolve_asset_ids(base_asset_id)?;
        let clean_branch = branch_name.trim();
        let clean_base_branch = if base_branch_name.trim().is_empty() {
            "main"
        } else {
            base_branch_name.trim()
        };

        if clean_branch.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Branch name cannot be empty".to_string(),
            ));
        }
        let allow_main_shadow =
            branch_role == BranchRole::ExportShadow && resolved_base_asset_id != resolved_asset_id;
        if clean_branch == "main" && !allow_main_shadow {
            return Err(VaultError::ProtectedRef(
                "Default branch 'main' cannot be bound as a derived branch composition".to_string(),
            ));
        }

        let effective_auto_sync = if branch_role == BranchRole::ExportShadow {
            false
        } else {
            auto_sync
        };

        self.check_branch_composition_cycle(
            &resolved_asset_id,
            clean_branch,
            &resolved_base_asset_id,
            clean_base_branch,
        )?;

        let now = Utc::now().to_rfc3339();
        let existing: Option<BranchCompositionRecord> = self
            .conn
            .query_row(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions WHERE asset_id = ?1 AND branch_name = ?2",
                params![resolved_asset_id, clean_branch],
                Self::map_branch_composition,
            )
            .optional()?;

        let comp_id = existing
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let next_recipe_json: Option<String> = match recipe_update {
            Some(Some(r)) => Some(serde_json::to_string(r)?),
            Some(None) => None,
            None => existing
                .as_ref()
                .and_then(|ex| ex.recipe.as_ref())
                .map(serde_json::to_string)
                .transpose()?,
        };

        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            if let Some(ref ex) = existing {
                let base_changed = ex.base_asset_id != resolved_base_asset_id
                    || ex.base_branch_name != clean_base_branch;
                let (next_status, next_msg, next_base_synced) = if base_changed {
                    ("idle", "", None)
                } else {
                    (
                        ex.last_sync_status.as_str(),
                        ex.last_sync_message.as_str(),
                        ex.last_synced_base_commit_id.as_deref(),
                    )
                };
                self.conn.execute(
                    "UPDATE branch_compositions
                     SET base_asset_id = ?1, base_branch_name = ?2, compose_mode = ?3,
                         auto_sync = ?4, preserve_local_overlays = ?5,
                         last_synced_base_commit_id = ?6, last_sync_status = ?7,
                         last_sync_message = ?8, updated_at = ?9, branch_role = ?10,
                         recipe_json = ?11
                     WHERE id = ?12",
                    params![
                        resolved_base_asset_id,
                        clean_base_branch,
                        compose_mode.as_str(),
                        if effective_auto_sync { 1 } else { 0 },
                        if preserve_local_overlays { 1 } else { 0 },
                        next_base_synced,
                        next_status,
                        next_msg,
                        now,
                        branch_role.as_str(),
                        next_recipe_json,
                        comp_id
                    ],
                )?;
            } else {
                self.conn.execute(
                    "INSERT INTO branch_compositions (
                        id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        branch_role, auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, recipe_json, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, 'idle', '', NULL, ?10, ?11, ?12)",
                    params![
                        comp_id,
                        resolved_asset_id,
                        clean_branch,
                        resolved_base_asset_id,
                        clean_base_branch,
                        compose_mode.as_str(),
                        branch_role.as_str(),
                        if effective_auto_sync { 1 } else { 0 },
                        if preserve_local_overlays { 1 } else { 0 },
                        next_recipe_json,
                        now,
                        now
                    ],
                )?;
            }

            self.conn.execute(
                "DELETE FROM branch_composition_slots WHERE composition_id = ?1",
                params![comp_id],
            )?;

            for (idx, s) in slots.iter().enumerate() {
                let slot_id = Uuid::new_v4().to_string();
                let ord = if s.ordinal == 0 && idx > 0 {
                    idx as i64
                } else {
                    s.ordinal
                };
                let clean_slot = if s.slot.trim().is_empty() {
                    "other"
                } else {
                    s.slot.trim()
                };
                let target_asset_id = match s.target_asset_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    Some(tid) => Some(self.resolve_asset_ids(tid)?.0),
                    None => None,
                };
                let target_branch = s
                    .target_branch_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        if s.source_kind == BranchSlotSourceKind::PartAsset {
                            Some("main".to_string())
                        } else {
                            None
                        }
                    });
                let pinned_commit_id = s
                    .pinned_commit_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned);
                let occ_id = s
                    .part_occurrence_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned);
                let overlay_json = serde_json::to_string(&s.overlay_paths)?;
                let strip_json = serde_json::to_string(&s.strip_base_materials)?;

                self.conn.execute(
                    "INSERT INTO branch_composition_slots (
                        id, composition_id, slot, ordinal, source_kind, target_asset_id,
                        target_branch_name, pinned_commit_id, tracking_mode, part_occurrence_id,
                        overlay_paths_json, strip_base_materials_json, allow_texture_rewrite,
                        enabled, notes, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                    params![
                        slot_id,
                        comp_id,
                        clean_slot,
                        ord,
                        s.source_kind.as_str(),
                        target_asset_id,
                        target_branch,
                        pinned_commit_id,
                        s.tracking_mode.as_str(),
                        occ_id,
                        overlay_json,
                        strip_json,
                        if s.allow_texture_rewrite { 1 } else { 0 },
                        if s.enabled { 1 } else { 0 },
                        s.notes,
                        now
                    ],
                )?;
            }
            Ok(())
        })();

        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                self.get_branch_composition(&comp_id)?.ok_or_else(|| {
                    VaultError::NotFound(format!("Branch composition not found: {comp_id}"))
                })
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn update_branch_composition_recipe(
        &self,
        composition_id: &str,
        recipe: Option<&AssemblyRecipeV1>,
    ) -> VaultResult<BranchCompositionRecord> {
        let now = Utc::now().to_rfc3339();
        let recipe_json = recipe.map(serde_json::to_string).transpose()?;
        let affected = self.conn.execute(
            "UPDATE branch_compositions SET recipe_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![recipe_json, now, composition_id],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Branch composition not found: {composition_id}"
            )));
        }
        self.get_branch_composition(composition_id)?
            .map(|(c, _)| c)
            .ok_or_else(|| {
                VaultError::NotFound(format!("Branch composition not found: {composition_id}"))
            })
    }

    /// Idempotently upserts a synced branch composition keyed by `(resolved_asset_id, branch_name)`.
    ///
    /// Performs FK existence checks on all commit/asset/occurrence references (storing `NULL` and
    /// recording warnings rather than failing on missing optional refs), and protects receiver sync
    /// pointers against stale overwrites when `!input.force_overwrite`.
    pub fn upsert_synced_branch_composition(
        &self,
        input: &SyncedBranchCompositionInput,
    ) -> VaultResult<(
        BranchCompositionRecord,
        Vec<BranchCompositionSlotRecord>,
        Vec<String>,
    )> {
        let (resolved_asset_id, _) = self.resolve_asset_ids(&input.asset_id)?;
        let (resolved_base_asset_id, _) = self.resolve_asset_ids(&input.base_asset_id)?;
        let clean_branch = input.branch_name.trim();
        let clean_base_branch = if input.base_branch_name.trim().is_empty() {
            "main"
        } else {
            input.base_branch_name.trim()
        };

        if clean_branch.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Branch name cannot be empty".to_string(),
            ));
        }
        let allow_main_shadow = input.branch_role == BranchRole::ExportShadow
            && resolved_base_asset_id != resolved_asset_id;
        if clean_branch == "main" && !allow_main_shadow {
            return Err(VaultError::ProtectedRef(
                "Default branch 'main' cannot be bound as a derived branch composition".to_string(),
            ));
        }

        self.check_branch_composition_cycle(
            &resolved_asset_id,
            clean_branch,
            &resolved_base_asset_id,
            clean_base_branch,
        )?;

        let mut warnings = Vec::new();
        let mut incoming_synced_base = input
            .last_synced_base_commit_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(ref cid) = incoming_synced_base {
            if !self.commit_exists(cid)? {
                warnings.push(format!(
                    "composition '{clean_branch}': last_synced_base_commit_id '{cid}' missing on receiver; stored NULL"
                ));
                incoming_synced_base = None;
            }
        }

        let mut incoming_synced_branch = input
            .last_synced_branch_commit_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(ref cid) = incoming_synced_branch {
            if !self.commit_exists(cid)? {
                warnings.push(format!(
                    "composition '{clean_branch}': last_synced_branch_commit_id '{cid}' missing on receiver; stored NULL"
                ));
                incoming_synced_branch = None;
            }
        }

        let existing: Option<BranchCompositionRecord> = self
            .conn
            .query_row(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions WHERE asset_id = ?1 AND branch_name = ?2",
                params![resolved_asset_id, clean_branch],
                Self::map_branch_composition,
            )
            .optional()?;

        let incoming_updated_at = input
            .updated_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let incoming_is_older = !input.force_overwrite
            && existing
                .as_ref()
                .zip(incoming_updated_at)
                .is_some_and(|(ex, inc)| {
                    let ex_ts = ex.updated_at.trim();
                    if ex_ts.is_empty() {
                        return false;
                    }
                    match (
                        chrono::DateTime::parse_from_rfc3339(inc),
                        chrono::DateTime::parse_from_rfc3339(ex_ts),
                    ) {
                        (Ok(inc_dt), Ok(ex_dt)) => inc_dt < ex_dt,
                        _ => inc < ex_ts,
                    }
                });

        let preserve_for_null_branch = existing
            .as_ref()
            .is_some_and(|ex| ex.last_synced_branch_commit_id.is_some())
            && incoming_synced_branch.is_none()
            && !input.force_overwrite;

        let preserve_existing_sync_ptrs = preserve_for_null_branch || incoming_is_older;

        let (
            final_synced_base,
            final_synced_branch,
            final_sync_status,
            final_sync_message,
            final_sync_report_json,
        ) = if preserve_existing_sync_ptrs {
            let ex = existing.as_ref().unwrap();
            if incoming_is_older {
                warnings.push(format!(
                    "composition '{clean_branch}': preserved receiver sync pointers because incoming updatedAt is older than existing updatedAt"
                ));
            } else {
                warnings.push(format!(
                    "composition '{clean_branch}': preserved receiver sync pointers because incoming last_synced_branch_commit_id is null"
                ));
            }
            (
                ex.last_synced_base_commit_id.clone(),
                ex.last_synced_branch_commit_id.clone(),
                ex.last_sync_status.clone(),
                ex.last_sync_message.clone(),
                ex.last_sync_report
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            )
        } else {
            let status = if input.last_sync_status.trim().is_empty() {
                "idle".to_string()
            } else {
                input.last_sync_status.trim().to_string()
            };
            (
                incoming_synced_base,
                incoming_synced_branch,
                status,
                input.last_sync_message.clone(),
                input
                    .last_sync_report
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            )
        };

        let recipe_json = input
            .recipe
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let effective_auto_sync = if input.branch_role == BranchRole::ExportShadow {
            false
        } else {
            input.auto_sync
        };
        let now = Utc::now().to_rfc3339();
        let updated_at = if incoming_is_older {
            existing.as_ref().unwrap().updated_at.clone()
        } else {
            incoming_updated_at
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| now.clone())
        };

        let comp_id = existing
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let mut prepared_slots = Vec::with_capacity(input.slots.len());
        for (idx, s) in input.slots.iter().enumerate() {
            let ord = if s.ordinal == 0 && idx > 0 {
                idx as i64
            } else {
                s.ordinal
            };
            let clean_slot = if s.slot.trim().is_empty() {
                "other"
            } else {
                s.slot.trim()
            };
            let target_asset_id = match s
                .target_asset_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                Some(tid) => match self.resolve_asset_ids(tid) {
                    Ok((aid, _)) => Some(aid),
                    Err(_) => {
                        warnings.push(format!(
                            "composition '{clean_branch}' slot '{clean_slot}': target_asset_id '{tid}' missing on receiver; stored NULL"
                        ));
                        None
                    }
                },
                None => None,
            };
            let target_branch = s
                .target_branch_name
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| {
                    if s.source_kind == BranchSlotSourceKind::PartAsset {
                        Some("main".to_string())
                    } else {
                        None
                    }
                });
            let mut pinned_commit_id = s
                .pinned_commit_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(ToOwned::to_owned);
            if let Some(ref cid) = pinned_commit_id {
                if !self.commit_exists(cid)? {
                    warnings.push(format!(
                        "composition '{clean_branch}' slot '{clean_slot}': pinned_commit_id '{cid}' missing on receiver; stored NULL"
                    ));
                    pinned_commit_id = None;
                }
            }
            let mut occ_id = s
                .part_occurrence_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(ToOwned::to_owned);
            if let Some(ref oid) = occ_id {
                if !self.part_occurrence_exists(oid)? {
                    warnings.push(format!(
                        "composition '{clean_branch}' slot '{clean_slot}': part_occurrence_id '{oid}' missing on receiver; stored NULL"
                    ));
                    occ_id = None;
                }
            }
            prepared_slots.push((
                Uuid::new_v4().to_string(),
                clean_slot.to_string(),
                ord,
                s.source_kind,
                target_asset_id,
                target_branch,
                pinned_commit_id,
                s.tracking_mode,
                occ_id,
                serde_json::to_string(&s.overlay_paths)?,
                serde_json::to_string(&s.strip_base_materials)?,
                s.allow_texture_rewrite,
                s.enabled,
                s.notes.clone(),
            ));
        }

        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let tx_res: VaultResult<()> = (|| {
            if existing.is_some() {
                self.conn.execute(
                    "UPDATE branch_compositions
                     SET base_asset_id = ?1,
                         base_branch_name = ?2,
                         compose_mode = ?3,
                         branch_role = ?4,
                         auto_sync = ?5,
                         preserve_local_overlays = ?6,
                         recipe_json = ?7,
                         last_synced_base_commit_id = ?8,
                         last_synced_branch_commit_id = ?9,
                         last_sync_status = ?10,
                         last_sync_message = ?11,
                         last_sync_report_json = ?12,
                         updated_at = ?13
                     WHERE id = ?14",
                    params![
                        resolved_base_asset_id,
                        clean_base_branch,
                        input.compose_mode.as_str(),
                        input.branch_role.as_str(),
                        if effective_auto_sync { 1 } else { 0 },
                        if input.preserve_local_overlays { 1 } else { 0 },
                        recipe_json,
                        final_synced_base,
                        final_synced_branch,
                        final_sync_status,
                        final_sync_message,
                        final_sync_report_json,
                        updated_at,
                        comp_id
                    ],
                )?;
            } else {
                self.conn.execute(
                    "INSERT INTO branch_compositions (
                        id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        branch_role, auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, recipe_json, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                    params![
                        comp_id,
                        resolved_asset_id,
                        clean_branch,
                        resolved_base_asset_id,
                        clean_base_branch,
                        input.compose_mode.as_str(),
                        input.branch_role.as_str(),
                        if effective_auto_sync { 1 } else { 0 },
                        if input.preserve_local_overlays { 1 } else { 0 },
                        final_synced_base,
                        final_synced_branch,
                        final_sync_status,
                        final_sync_message,
                        final_sync_report_json,
                        recipe_json,
                        now,
                        updated_at
                    ],
                )?;
            }

            self.conn.execute(
                "DELETE FROM branch_composition_slots WHERE composition_id = ?1",
                params![comp_id],
            )?;

            for (
                slot_id,
                clean_slot,
                ord,
                source_kind,
                target_asset_id,
                target_branch,
                pinned_commit_id,
                tracking_mode,
                occ_id,
                overlay_json,
                strip_json,
                allow_texture_rewrite,
                enabled,
                notes,
            ) in prepared_slots
            {
                self.conn.execute(
                    "INSERT INTO branch_composition_slots (
                        id, composition_id, slot, ordinal, source_kind, target_asset_id,
                        target_branch_name, pinned_commit_id, tracking_mode, part_occurrence_id,
                        overlay_paths_json, strip_base_materials_json, allow_texture_rewrite,
                        enabled, notes, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                    params![
                        slot_id,
                        comp_id,
                        clean_slot,
                        ord,
                        source_kind.as_str(),
                        target_asset_id,
                        target_branch,
                        pinned_commit_id,
                        tracking_mode.as_str(),
                        occ_id,
                        overlay_json,
                        strip_json,
                        if allow_texture_rewrite { 1 } else { 0 },
                        if enabled { 1 } else { 0 },
                        notes,
                        now
                    ],
                )?;
            }
            Ok(())
        })();

        match tx_res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT")?;
                let (comp, slots) = self.get_branch_composition(&comp_id)?.ok_or_else(|| {
                    VaultError::NotFound(format!("Branch composition not found: {comp_id}"))
                })?;
                Ok((comp, slots, warnings))
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn list_branch_composition_slots(
        &self,
        composition_id: &str,
    ) -> VaultResult<Vec<BranchCompositionSlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, composition_id, slot, ordinal, source_kind, target_asset_id,
                    target_branch_name, pinned_commit_id, tracking_mode, part_occurrence_id,
                    overlay_paths_json, strip_base_materials_json, allow_texture_rewrite,
                    enabled, notes, created_at
             FROM branch_composition_slots
             WHERE composition_id = ?1
             ORDER BY ordinal ASC, created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map(params![composition_id], Self::map_branch_composition_slot)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn get_branch_composition(
        &self,
        composition_id: &str,
    ) -> VaultResult<Option<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)>> {
        let comp: Option<BranchCompositionRecord> = self
            .conn
            .query_row(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions WHERE id = ?1",
                params![composition_id],
                Self::map_branch_composition,
            )
            .optional()?;
        match comp {
            Some(c) => {
                let slots = self.list_branch_composition_slots(&c.id)?;
                Ok(Some((c, slots)))
            }
            None => Ok(None),
        }
    }

    pub fn get_branch_composition_by_branch(
        &self,
        asset_id: &str,
        branch_name: &str,
    ) -> VaultResult<Option<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)>> {
        let (resolved_asset_id, _) = self.resolve_asset_ids(asset_id)?;
        let comp: Option<BranchCompositionRecord> = self
            .conn
            .query_row(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions WHERE asset_id = ?1 AND branch_name = ?2",
                params![resolved_asset_id, branch_name.trim()],
                Self::map_branch_composition,
            )
            .optional()?;
        match comp {
            Some(c) => {
                let slots = self.list_branch_composition_slots(&c.id)?;
                Ok(Some((c, slots)))
            }
            None => Ok(None),
        }
    }

    pub fn list_branch_compositions_for_asset(
        &self,
        asset_id: &str,
    ) -> VaultResult<Vec<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)>> {
        let (resolved_asset_id, _) = self.resolve_asset_ids(asset_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                    auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                    last_synced_branch_commit_id, last_sync_status, last_sync_message,
                    last_sync_report_json, created_at, updated_at, branch_role, recipe_json
             FROM branch_compositions
             WHERE asset_id = ?1
             ORDER BY branch_name ASC",
        )?;
        let comps: Vec<BranchCompositionRecord> = stmt
            .query_map(params![resolved_asset_id], Self::map_branch_composition)?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        let mut out = Vec::with_capacity(comps.len());
        for c in comps {
            let slots = self.list_branch_composition_slots(&c.id)?;
            out.push((c, slots));
        }
        Ok(out)
    }

    pub fn list_dependent_branch_compositions(
        &self,
        base_asset_id: &str,
        base_branch_name: Option<&str>,
    ) -> VaultResult<Vec<(BranchCompositionRecord, Vec<BranchCompositionSlotRecord>)>> {
        let (resolved_base_asset_id, _) = self.resolve_asset_ids(base_asset_id)?;
        let comps: Vec<BranchCompositionRecord> = if let Some(bn) =
            base_branch_name.map(str::trim).filter(|s| !s.is_empty())
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions
                 WHERE base_asset_id = ?1 AND base_branch_name = ?2
                 ORDER BY asset_id ASC, branch_name ASC",
            )?;
            let rows = stmt.query_map(
                params![resolved_base_asset_id, bn],
                Self::map_branch_composition,
            )?;
            rows.collect::<Result<_, _>>()?
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT id, asset_id, branch_name, base_asset_id, base_branch_name, compose_mode,
                        auto_sync, preserve_local_overlays, last_synced_base_commit_id,
                        last_synced_branch_commit_id, last_sync_status, last_sync_message,
                        last_sync_report_json, created_at, updated_at, branch_role, recipe_json
                 FROM branch_compositions
                 WHERE base_asset_id = ?1
                 ORDER BY base_branch_name ASC, asset_id ASC, branch_name ASC",
            )?;
            let rows = stmt.query_map(params![resolved_base_asset_id], Self::map_branch_composition)?;
            rows.collect::<Result<_, _>>()?
        };

        let mut out = Vec::with_capacity(comps.len());
        for c in comps {
            let slots = self.list_branch_composition_slots(&c.id)?;
            out.push((c, slots));
        }
        Ok(out)
    }

    pub fn delete_branch_composition(&self, composition_id: &str) -> VaultResult<bool> {
        let affected = self.conn.execute(
            "DELETE FROM branch_compositions WHERE id = ?1",
            params![composition_id],
        )?;
        Ok(affected > 0)
    }

    pub fn delete_branch_composition_by_branch(
        &self,
        asset_id: &str,
        branch_name: &str,
    ) -> VaultResult<bool> {
        let affected = self.conn.execute(
            "DELETE FROM branch_compositions WHERE asset_id = ?1 AND branch_name = ?2",
            params![asset_id, branch_name.trim()],
        )?;
        Ok(affected > 0)
    }

    pub fn update_branch_composition_sync_state(
        &self,
        composition_id: &str,
        last_synced_base_commit_id: Option<&str>,
        last_synced_branch_commit_id: Option<&str>,
        last_sync_status: &str,
        last_sync_message: &str,
        last_sync_report: Option<&serde_json::Value>,
    ) -> VaultResult<BranchCompositionRecord> {
        let now = Utc::now().to_rfc3339();
        let report_json = last_sync_report.map(serde_json::to_string).transpose()?;
        let affected = self.conn.execute(
            "UPDATE branch_compositions
             SET last_synced_base_commit_id = ?1,
                 last_synced_branch_commit_id = ?2,
                 last_sync_status = ?3,
                 last_sync_message = ?4,
                 last_sync_report_json = ?5,
                 updated_at = ?6
             WHERE id = ?7",
            params![
                last_synced_base_commit_id,
                last_synced_branch_commit_id,
                last_sync_status,
                last_sync_message,
                report_json,
                now,
                composition_id
            ],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Branch composition not found: {composition_id}"
            )));
        }
        self.get_branch_composition(composition_id)?
            .map(|(c, _)| c)
            .ok_or_else(|| {
                VaultError::NotFound(format!("Branch composition not found: {composition_id}"))
            })
    }

    /// Upgrades a `part_occurrence` slot to an extracted L2 `part_asset` slot.
    pub fn upgrade_branch_composition_slot_to_part_asset(
        &self,
        slot_id: &str,
        part_asset_id: &str,
        target_branch_name: &str,
        pinned_commit_id: Option<&str>,
        tracking_mode: BranchSlotTrackingMode,
    ) -> VaultResult<()> {
        let (resolved_part_asset_id, _) = self.resolve_asset_ids(part_asset_id)?;
        let affected = self.conn.execute(
            "UPDATE branch_composition_slots
             SET source_kind = 'part_asset',
                 target_asset_id = ?1,
                 target_branch_name = ?2,
                 pinned_commit_id = ?3,
                 tracking_mode = ?4
             WHERE id = ?5",
            params![
                resolved_part_asset_id,
                target_branch_name.trim(),
                pinned_commit_id,
                tracking_mode.as_str(),
                slot_id
            ],
        )?;
        if affected == 0 {
            return Err(VaultError::NotFound(format!(
                "Branch composition slot not found: {slot_id}"
            )));
        }
        Ok(())
    }

    /// Lists saved standalone `outfit`/`scene` assemblies with their latest commit's slots and dependencies.
    pub fn list_saved_assemblies(&self) -> VaultResult<Vec<SavedAssemblySummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM assets WHERE kind IN ('outfit', 'scene') ORDER BY updated_at DESC, name ASC",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let asset = self.get_asset_record(&id)?;
            let latest_version: Option<Version> = if let Some(ref vid) = asset.legacy_variant_id {
                let versions = self.list_versions(vid)?;
                versions.into_iter().next()
            } else {
                None
            };
            let (latest_commit_id, latest_version_label, branch_name, file_count, total_raw_size, slots, dependencies) =
                if let Some(v) = latest_version {
                    let slots = self.list_assembly_slots(&v.id)?;
                    let deps = self.list_commit_dependencies(&v.id)?;
                    (
                        Some(v.id),
                        Some(v.version_label),
                        Some(v.branch_name),
                        v.file_count,
                        v.total_raw_size,
                        slots,
                        deps,
                    )
                } else {
                    (None, None, None, 0, 0, Vec::new(), Vec::new())
                };
            out.push(SavedAssemblySummary {
                asset_id: asset.id,
                name: asset.name,
                kind: asset.kind,
                origin: asset.origin,
                latest_commit_id,
                latest_version_label,
                branch_name,
                thumbnail_path: asset.thumbnail_path,
                tags: asset.tags,
                file_count,
                total_raw_size,
                slots,
                dependencies,
                created_at: asset.created_at,
                updated_at: asset.updated_at,
            });
        }
        Ok(out)
    }

    pub fn part_occurrence_exists(&self, occurrence_id: &str) -> VaultResult<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM part_occurrences WHERE id = ?1",
                params![occurrence_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn map_branch_composition(
        row: &rusqlite::Row<'_>,
    ) -> rusqlite::Result<BranchCompositionRecord> {
        let mode_str: String = row.get(5)?;
        let auto_sync: i64 = row.get(6)?;
        let preserve_overlays: i64 = row.get(7)?;
        let report_str: Option<String> = row.get(12)?;
        let role_str: String = row.get(15)?;
        let recipe_str: Option<String> = row.get(16)?;
        Ok(BranchCompositionRecord {
            id: row.get(0)?,
            asset_id: row.get(1)?,
            branch_name: row.get(2)?,
            base_asset_id: row.get(3)?,
            base_branch_name: row.get(4)?,
            branch_role: BranchRole::from_db_str(&role_str),
            compose_mode: BranchComposeMode::from_db_str(&mode_str),
            auto_sync: auto_sync != 0,
            preserve_local_overlays: preserve_overlays != 0,
            recipe: recipe_str.as_deref().and_then(|s| serde_json::from_str(s).ok()),
            last_synced_base_commit_id: row.get(8)?,
            last_synced_branch_commit_id: row.get(9)?,
            last_sync_status: row.get(10)?,
            last_sync_message: row.get(11)?,
            last_sync_report: report_str.as_deref().and_then(|s| serde_json::from_str(s).ok()),
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
        })
    }

    fn map_branch_composition_slot(
        row: &rusqlite::Row<'_>,
    ) -> rusqlite::Result<BranchCompositionSlotRecord> {
        let kind_str: String = row.get(4)?;
        let tracking_str: String = row.get(8)?;
        let overlay_str: String = row.get(10)?;
        let strip_str: String = row.get(11)?;
        let allow_rewrite: i64 = row.get(12)?;
        let enabled: i64 = row.get(13)?;
        Ok(BranchCompositionSlotRecord {
            id: row.get(0)?,
            composition_id: row.get(1)?,
            slot: row.get(2)?,
            ordinal: row.get(3)?,
            source_kind: BranchSlotSourceKind::from_db_str(&kind_str),
            target_asset_id: row.get(5)?,
            target_branch_name: row.get(6)?,
            pinned_commit_id: row.get(7)?,
            tracking_mode: BranchSlotTrackingMode::from_db_str(&tracking_str),
            part_occurrence_id: row.get(9)?,
            overlay_paths: serde_json::from_str(&overlay_str).unwrap_or_default(),
            strip_base_materials: serde_json::from_str(&strip_str).unwrap_or_default(),
            allow_texture_rewrite: allow_rewrite != 0,
            enabled: enabled != 0,
            notes: row.get(14)?,
            created_at: row.get(15)?,
        })
    }

    fn map_part_binding(row: &rusqlite::Row<'_>) -> rusqlite::Result<PartBindingRecord> {
        let excl: i64 = row.get(6)?;
        let cc_str: String = row.get(8)?;
        let tg_str: String = row.get(9)?;
        Ok(PartBindingRecord {
            id: row.get(0)?,
            occurrence_id: row.get(1)?,
            part_asset_id: row.get(2)?,
            display_name: row.get(3)?,
            slot: row.get(4)?,
            group_key: row.get(5)?,
            excluded: excl != 0,
            review_state: row.get(7)?,
            compatible_chars: serde_json::from_str(&cc_str).unwrap_or_default(),
            tags: serde_json::from_str(&tg_str).unwrap_or_default(),
            notes: row.get(10)?,
            updated_at: row.get(11)?,
        })
    }

    fn map_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<JobRecord> {
        let res_str: Option<String> = row.get(9)?;
        Ok(JobRecord {
            id: row.get(0)?,
            kind: row.get(1)?,
            input_hash: row.get(2)?,
            status: row.get(3)?,
            progress: row.get(4)?,
            stage: row.get(5)?,
            message: row.get(6)?,
            error_code: row.get(7)?,
            error_detail: row.get(8)?,
            result: res_str.as_deref().and_then(|s| serde_json::from_str(s).ok()),
            artifact_path: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
        })
    }

    // -------------------------------------------------------------------------
    // Row mappers
    // -------------------------------------------------------------------------

    fn map_chunk(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChunkRecord> {
        let raw_size: i64 = row.get(1)?;
        let stored_size: i64 = row.get(2)?;
        let codec_str: String = row.get(3)?;
        Ok(ChunkRecord {
            chunk_hash: row.get(0)?,
            raw_size: raw_size.max(0) as u64,
            stored_size: stored_size.max(0) as u64,
            codec: CompressionKind::from_db_str(&codec_str),
            ref_count: row.get(4)?,
            created_at: row.get(5)?,
        })
    }

    fn map_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRecord> {
        Ok(WorkspaceRecord {
            id: row.get(0)?,
            name: row.get(1)?,
            local_root: row.get(2)?,
            vault_id: row.get(3)?,
            created_at: row.get(4)?,
            updated_at: row.get(5)?,
        })
    }

    fn map_working_copy(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkingCopyRecord> {
        let managed_int: i64 = row.get(9)?;
        Ok(WorkingCopyRecord {
            id: row.get(0)?,
            workspace_id: row.get(1)?,
            asset_id: row.get(2)?,
            asset_name: row.get(3)?,
            branch_name: row.get(4)?,
            base_commit_id: row.get(5)?,
            base_version_label: row.get(6)?,
            last_remote_head: row.get(7)?,
            local_dir: row.get(8)?,
            managed: managed_int != 0,
            scope_json: row.get(10)?,
            status: row.get(11)?,
            last_verified_at: row.get(12)?,
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
        })
    }

    fn map_shelf(row: &rusqlite::Row<'_>) -> rusqlite::Result<ShelfRecord> {
        let files_json: String = row.get(7)?;
        let synced: i64 = row.get(8)?;
        let files: Vec<ShelfFileEntry> = serde_json::from_str(&files_json).unwrap_or_default();
        Ok(ShelfRecord {
            id: row.get(0)?,
            copy_id: row.get(1)?,
            asset_id: row.get(2)?,
            base_commit_id: row.get(3)?,
            branch_name: row.get(4)?,
            name: row.get(5)?,
            message: row.get(6)?,
            files,
            synced_to_nas: synced != 0,
            created_at: row.get(9)?,
        })
    }

    fn map_outbox(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRecord> {
        Ok(OutboxRecord {
            id: row.get(0)?,
            copy_id: row.get(1)?,
            asset_id: row.get(2)?,
            commit_id: row.get(3)?,
            parent_commit_id: row.get(4)?,
            branch_name: row.get(5)?,
            expected_head_id: row.get(6)?,
            idempotency_key: row.get(7)?,
            status: row.get(8)?,
            error_code: row.get(9)?,
            error_message: row.get(10)?,
            attempts: row.get(11)?,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    }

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
            secondary_thumbnail_path: row.get(12).ok().flatten(),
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
        let sync_state_str: String = row.get(15)?;
        let uploaded_files: i64 = row.get(18)?;
        let total_files: i64 = row.get(19)?;
        let uploaded_bytes: i64 = row.get(20)?;
        let total_bytes: i64 = row.get(21)?;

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
            sync_state: crate::models::CommitSyncState::from_db_str(&sync_state_str),
            origin_node_id: row.get(16)?,
            origin_node_name: row.get(17)?,
            uploaded_files: uploaded_files.max(0) as u64,
            total_files: total_files.max(0) as u64,
            uploaded_bytes: uploaded_bytes.max(0) as u64,
            total_bytes: total_bytes.max(0) as u64,
            sync_updated_at: row.get(22)?,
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
