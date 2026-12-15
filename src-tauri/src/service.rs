use crate::api_types::{
    BlobCheckRequest, BlobCheckResponse, CompareVersionsRequest, CreateVersionHttpRequest,
    ExportReleaseHttpRequest, ExportReleaseResponse, FileDiffEntryDto, FileDiffSummaryDto,
    FileEntryDto, GenerateThumbnailsRequest, GenerateThumbnailsResponse, HealthResponse,
    ImportSavePointsResponse, LaunchExternalRequest, LaunchExternalResponse, PutBlobResponse,
    RestoreVersionHttpRequest, ScanSummaryResponse, ScanWorkspaceRequest, TextureItemDto,
    VaultVerifyResponse, VersionBundleResponse,
};
use crate::defaults::{discover_default_settings, resolve_api_token};
use crate::image_meta::{content_type_for_path, probe_image_bytes, probe_image_file, sniff_content_type};
use crate::python_bridge::run_python_thumbnail;
use crate::security::validate_allowed_file_path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use scanner_pmx::launcher::{launch_external, ExternalApp};
use scanner_pmx::packager::{export_release_package as run_packager, PackageFileEntry, ReleasePackageRequest};
use scanner_pmx::pmx::{
    diff_pmx_with_texture_hashes, normalize_pmx_rel_path, parse_pmx_bytes, parse_pmx_summary_file,
    PmxDiffReport,
};
use scanner_pmx::savepoints::{discover_savepoints_in_dir, SavePointEntry};
use scanner_pmx::scanner::{scan_workspace as run_workspace_scan, FileRole as ScanFileRole, ScanConfig};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};
use tempfile::TempDir;
use vault_core::{
    normalize_rel_path, AppSettings, CreateVersionInput, FileRole, FileRoleCounts, LibraryTree,
    PmxQuickStats, RestoreOptions, RestoreReport, SnapshotFileInput, SourceType,
    SyncReceiveVersionPayload, SyncReceiveVersionResult, VariantSummary, VaultEngine, VaultError,
    Version, VersionFile,
};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantDetailResponse {
    pub variant: VariantSummary,
    pub versions: Vec<Version>,
    pub current_files: Vec<FileEntryDto>,
    pub working_files: Vec<FileEntryDto>,
    pub save_points: Vec<SavePointEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionCompareResponse {
    pub from_version: Version,
    pub to_version: Version,
    pub pmx_diff: Option<PmxDiffReport>,
    pub file_diffs: Vec<FileDiffEntryDto>,
    pub summary: FileDiffSummaryDto,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: msg.into(),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl From<VaultError> for ApiError {
    fn from(err: VaultError) -> Self {
        match err {
            VaultError::NotFound(m) => Self::not_found(m),
            VaultError::InvalidArgument(m) => Self::bad_request(m),
            VaultError::IntegrityMismatch { hash, actual } => {
                Self::bad_request(format!("BLAKE3 mismatch: expected {hash}, got {actual}"))
            }
            VaultError::PathViolation(m) => Self::forbidden(m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl From<scanner_pmx::ScannerPmxError> for ApiError {
    fn from(err: scanner_pmx::ScannerPmxError) -> Self {
        match err {
            scanner_pmx::ScannerPmxError::NotFound(p) => {
                Self::not_found(format!("Not found: {}", p.display()))
            }
            scanner_pmx::ScannerPmxError::InvalidPmx(m)
            | scanner_pmx::ScannerPmxError::UnsupportedPmx(m)
            | scanner_pmx::ScannerPmxError::Launch(m)
            | scanner_pmx::ScannerPmxError::Package(m) => Self::bad_request(m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "error": self.message,
            "status": self.status.as_u16(),
        });
        (self.status, Json(body)).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

pub struct AppState {
    engine: Mutex<VaultEngine>,
    settings: Mutex<AppSettings>,
    defaults: AppSettings,
    api_token: Option<String>,
    runtime_mode: String,
}

impl AppState {
    pub fn initialize(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
    ) -> Result<Self, ApiError> {
        let mode = if Path::new("/.dockerenv").exists() {
            "docker"
        } else {
            "server"
        };
        Self::initialize_with_options(
            vault_root_override,
            workspace_root_override,
            resolve_api_token(),
            mode,
        )
    }

    pub fn initialize_with_options(
        vault_root_override: Option<&Path>,
        workspace_root_override: Option<&Path>,
        api_token: Option<String>,
        runtime_mode: &str,
    ) -> Result<Self, ApiError> {
        let defaults = discover_default_settings(vault_root_override, workspace_root_override);
        let engine = VaultEngine::open(&defaults.vault_root)?;
        let mut settings = engine.db().load_app_settings(&defaults)?;

        // Explicit CLI/env overrides always win for this session.
        if let Some(vr) = vault_root_override {
            settings.vault_root = vr.to_string_lossy().to_string();
        }
        if let Some(wr) = workspace_root_override {
            settings.workspace_root = wr.to_string_lossy().to_string();
        }
        // Persist seeded defaults on first run so settings DB is immediately populated.
        engine.db().save_app_settings(&settings)?;

        let clean_token = api_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Ok(Self {
            engine: Mutex::new(engine),
            settings: Mutex::new(settings),
            defaults,
            api_token: clean_token,
            runtime_mode: runtime_mode.to_string(),
        })
    }

    pub fn api_token(&self) -> Option<&str> {
        self.api_token.as_deref()
    }

    pub fn health(&self) -> Result<HealthResponse, ApiError> {
        let settings = self.lock_settings()?;
        Ok(HealthResponse {
            ok: true,
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            mode: self.runtime_mode.clone(),
            can_launch_desktop_apps: cfg!(windows),
            auth_required: self.api_token.is_some(),
            vault_root: settings.vault_root.clone(),
            workspace_root: settings.workspace_root.clone(),
        })
    }

    pub fn get_library_tree(&self) -> Result<LibraryTree, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.get_library_tree()?)
    }

    pub fn scan_workspace(&self, req: ScanWorkspaceRequest) -> Result<ScanSummaryResponse, ApiError> {
        let started = Instant::now();
        let workspace_root = {
            let settings = self.lock_settings()?;
            req.workspace_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| settings.workspace_root.clone())
        };

        let root_path = PathBuf::from(&workspace_root);
        if !root_path.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Workspace directory does not exist: {workspace_root}"
            )));
        }

        // 100% READ-ONLY scan via scanner-pmx
        let scan_res = run_workspace_scan(&root_path, &ScanConfig::default())?;

        let engine = self.lock_engine()?;
        let db = engine.db();
        let existing_dirs: HashSet<String> = db
            .list_variants()?
            .into_iter()
            .map(|v| normalize_dir_key(Path::new(&v.work_dir)))
            .collect();

        let mut new_variants: u64 = 0;
        let mut updated_variants: u64 = 0;

        for (char_idx, ch) in scan_res.characters.iter().enumerate() {
            let first_cover = ch
                .skins
                .iter()
                .flat_map(|s| s.variants.iter())
                .find_map(|v| v.thumbnail_path.as_ref())
                .map(|p| p.to_string_lossy().to_string());

            let ch_rec = db.upsert_character(
                &ch.name,
                Some(char_idx as i64),
                None,
                first_cover.as_deref(),
            )?;

            for (skin_idx, sk) in ch.skins.iter().enumerate() {
                let sk_rec = db.upsert_skin(&ch_rec.id, &sk.name, None, Some(skin_idx as i64))?;

                for sv in &sk.variants {
                    let work_dir_str = sv.work_dir.to_string_lossy().to_string();
                    let is_existing = existing_dirs.contains(&normalize_dir_key(&sv.work_dir));
                    if is_existing {
                        updated_variants += 1;
                    } else {
                        new_variants += 1;
                    }

                    let mut counts = FileRoleCounts::default();
                    for f in &sv.files {
                        counts.increment(map_scan_role(f.role));
                    }

                    let pmx_stats = sv.pmx_stats.as_ref().map(map_pmx_stats);
                    let thumb_str = sv
                        .thumbnail_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().to_string());

                    db.upsert_variant(
                        &sk_rec.id,
                        &sv.name,
                        &work_dir_str,
                        thumb_str.as_deref(),
                        Some(&sv.tags),
                        pmx_stats.as_ref(),
                        Some(&counts),
                        Some(sv.savepoints.len() as u64),
                    )?;
                }
            }
        }

        Ok(ScanSummaryResponse {
            characters_found: scan_res.total_characters as u64,
            skins_found: scan_res.total_skins as u64,
            variants_found: scan_res.total_variants as u64,
            new_variants,
            updated_variants,
            save_points_detected: scan_res.total_savepoints as u64,
            files_indexed: scan_res.total_files as u64,
            duration_ms: started.elapsed().as_millis() as u64,
            warnings: scan_res.warnings,
        })
    }

    pub fn get_variant_detail(&self, variant_id: &str) -> Result<VariantDetailResponse, ApiError> {
        let (variant_summary, versions, current_files, work_dir, child_variant_dirs) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let variant_summary = db.get_variant_summary(variant_id)?;
            let versions = db.list_versions(variant_id)?;
            let current_ver_id = variant_summary
                .active_version_id
                .clone()
                .or_else(|| versions.first().map(|v| v.id.clone()));
            let current_files: Vec<FileEntryDto> = match current_ver_id {
                Some(ref vid) => db
                    .list_version_files(vid)?
                    .into_iter()
                    .map(FileEntryDto::from)
                    .collect(),
                None => Vec::new(),
            };
            let work_dir = PathBuf::from(&variant_summary.work_dir);
            let child_variant_dirs = collect_other_variant_dir_keys(db, variant_id)?;
            (
                variant_summary,
                versions,
                current_files,
                work_dir,
                child_variant_dirs,
            )
        };

        // Live read-only working files + SavePoints discovery (skipping child variants!)
        let working_files = collect_working_file_dtos(&work_dir, &child_variant_dirs);
        let save_points = if work_dir.is_dir() {
            discover_savepoints_in_dir(&work_dir).unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut summary = variant_summary;
        if !save_points.is_empty() && summary.save_points_count != save_points.len() as u64 {
            summary.save_points_count = save_points.len() as u64;
            summary.has_save_points = true;
        }

        Ok(VariantDetailResponse {
            variant: summary,
            versions,
            current_files,
            working_files,
            save_points,
        })
    }

    pub fn create_version(
        &self,
        variant_id: &str,
        req: CreateVersionHttpRequest,
    ) -> Result<Version, ApiError> {
        let (work_dir, child_variant_dirs) = {
            let engine = self.lock_engine()?;
            let db = engine.db();
            let v = db.get_variant(variant_id)?;
            let child_dirs = collect_other_variant_dir_keys(db, variant_id)?;
            (PathBuf::from(v.work_dir), child_dirs)
        };

        if !work_dir.is_dir() {
            return Err(ApiError::bad_request(format!(
                "Variant working directory does not exist: {}",
                work_dir.display()
            )));
        }

        let files = collect_variant_snapshot_files(&work_dir, &child_variant_dirs)?;
        if files.is_empty() {
            return Err(ApiError::bad_request(format!(
                "No trackable model or texture files found in {}",
                work_dir.display()
            )));
        }

        // Capture fresh PMX quick stats from primary PMX if present
        let pmx_stats = select_primary_pmx_from_inputs(&files)
            .and_then(|p| parse_pmx_summary_file(Path::new(&p.abs_source_path)).ok())
            .map(|summary| map_pmx_stats(&summary.stats));

        let engine = self.lock_engine()?;
        let (version, _stored_files) = engine.create_version(CreateVersionInput {
            variant_id: variant_id.to_string(),
            parent_version_id: req.parent_version_id,
            branch_name: req.branch_name,
            version_label: req.version_label,
            message: req.message.unwrap_or_default(),
            is_release: req.is_release.unwrap_or(false),
            source_type: SourceType::Snapshot,
            source_ref: None,
            thumbnail_path: None,
            pmx_stats,
            files,
        })?;

        Ok(version)
    }

    pub fn restore_version(
        &self,
        version_id: &str,
        req: RestoreVersionHttpRequest,
    ) -> Result<RestoreReport, ApiError> {
        let default_backup = self.lock_settings()?.auto_safety_backup;
        let engine = self.lock_engine()?;
        let report = engine.restore_version(
            version_id,
            RestoreOptions {
                target_dir: req.target_dir.filter(|s| !s.trim().is_empty()),
                create_safety_backup: req.create_safety_backup.unwrap_or(default_backup),
                backup_message: req.backup_message,
            },
        )?;
        Ok(report)
    }

    pub fn set_version_release(&self, version_id: &str, is_release: bool) -> Result<Version, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.set_version_release(version_id, is_release)?)
    }

    pub fn compare_versions(
        &self,
        req: CompareVersionsRequest,
    ) -> Result<VersionCompareResponse, ApiError> {
        let engine = self.lock_engine()?;
        let from_version = engine.db().get_version(&req.from_version_id)?;
        let to_version = engine.db().get_version(&req.to_version_id)?;

        let from_files = engine.db().list_version_files(&from_version.id)?;
        let to_files = engine.db().list_version_files(&to_version.id)?;

        let from_map: BTreeMap<String, &VersionFile> =
            from_files.iter().map(|f| (f.rel_path.clone(), f)).collect();
        let to_map: BTreeMap<String, &VersionFile> =
            to_files.iter().map(|f| (f.rel_path.clone(), f)).collect();

        let mut file_diffs: Vec<FileDiffEntryDto> = Vec::new();
        let mut added: u64 = 0;
        let mut removed: u64 = 0;
        let mut modified: u64 = 0;
        let mut unchanged: u64 = 0;

        for (rel, to_f) in &to_map {
            match from_map.get(rel) {
                None => {
                    added += 1;
                    file_diffs.push(FileDiffEntryDto {
                        rel_path: rel.clone(),
                        role: to_f.role,
                        status: "added",
                        before_size: None,
                        after_size: Some(to_f.raw_size),
                        before_hash: None,
                        after_hash: Some(to_f.blake3_hash.clone()),
                    });
                }
                Some(from_f) => {
                    if from_f.blake3_hash == to_f.blake3_hash {
                        unchanged += 1;
                        file_diffs.push(FileDiffEntryDto {
                            rel_path: rel.clone(),
                            role: to_f.role,
                            status: "unchanged",
                            before_size: Some(from_f.raw_size),
                            after_size: Some(to_f.raw_size),
                            before_hash: Some(from_f.blake3_hash.clone()),
                            after_hash: Some(to_f.blake3_hash.clone()),
                        });
                    } else {
                        modified += 1;
                        file_diffs.push(FileDiffEntryDto {
                            rel_path: rel.clone(),
                            role: to_f.role,
                            status: "modified",
                            before_size: Some(from_f.raw_size),
                            after_size: Some(to_f.raw_size),
                            before_hash: Some(from_f.blake3_hash.clone()),
                            after_hash: Some(to_f.blake3_hash.clone()),
                        });
                    }
                }
            }
        }

        for (rel, from_f) in &from_map {
            if !to_map.contains_key(rel) {
                removed += 1;
                file_diffs.push(FileDiffEntryDto {
                    rel_path: rel.clone(),
                    role: from_f.role,
                    status: "removed",
                    before_size: Some(from_f.raw_size),
                    after_size: None,
                    before_hash: Some(from_f.blake3_hash.clone()),
                    after_hash: None,
                });
            }
        }

        // Compute real PMX structural diff by reading both PMX blobs directly from CAS
        let pmx_diff = compute_pmx_diff_from_cas(&engine, &from_files, &to_files);

        Ok(VersionCompareResponse {
            from_version,
            to_version,
            pmx_diff,
            file_diffs,
            summary: FileDiffSummaryDto {
                added,
                removed,
                modified,
                unchanged,
            },
        })
    }

    pub fn get_version_textures(&self, version_id: &str) -> Result<Vec<TextureItemDto>, ApiError> {
        let engine = self.lock_engine()?;
        let _ = engine.db().get_version(version_id)?;
        let files = engine.db().list_version_files(version_id)?;

        let mut textures = Vec::new();
        for vf in files {
            if vf.role != FileRole::Texture && vf.role != FileRole::Thumbnail {
                continue;
            }
            // Prefer probing from immutable CAS blob so historical versions preserve exact snapshot dimensions!
            let meta = engine
                .read_blob(&vf.blake3_hash)
                .ok()
                .and_then(|bytes| probe_image_bytes(&bytes, &vf.rel_path))
                .or_else(|| {
                    if !vf.abs_source_path.is_empty() && Path::new(&vf.abs_source_path).is_file() {
                        probe_image_file(Path::new(&vf.abs_source_path))
                    } else {
                        None
                    }
                });

            let fallback_fmt = Path::new(&vf.rel_path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_uppercase());

            textures.push(TextureItemDto {
                rel_path: vf.rel_path,
                abs_source_path: if vf.abs_source_path.is_empty() {
                    None
                } else {
                    Some(vf.abs_source_path)
                },
                blake3_hash: Some(vf.blake3_hash),
                raw_size: vf.raw_size,
                width: meta.map(|m| m.width),
                height: meta.map(|m| m.height),
                format: meta.map(|m| m.format.to_string()).or(fallback_fmt),
            });
        }
        Ok(textures)
    }

    pub fn import_savepoints(&self, variant_id: &str) -> Result<ImportSavePointsResponse, ApiError> {
        let work_dir = {
            let engine = self.lock_engine()?;
            let v = engine.db().get_variant(variant_id)?;
            PathBuf::from(v.work_dir)
        };

        let mut entries = discover_savepoints_in_dir(&work_dir)?;
        // SavePoints manifest is newest-first; import oldest-first to preserve parent chain.
        entries.reverse();

        let engine = self.lock_engine()?;
        let mut imported = Vec::new();
        let mut skipped_count: u64 = 0;

        for sp in &entries {
            if !sp.snapshot_path.is_file() {
                skipped_count += 1;
                continue;
            }
            if engine
                .db()
                .find_version_by_source_ref(variant_id, SourceType::Savepoints, &sp.id)?
                .is_some()
            {
                skipped_count += 1;
                continue;
            }

            let blend_rel = sp
                .blend_path
                .strip_prefix(&work_dir)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .or_else(|| {
                    sp.blend_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                })
                .unwrap_or_else(|| format!("{}.blend", sp.version_label));

            let mut files = vec![SnapshotFileInput {
                rel_path: normalize_rel_path(&blend_rel)?,
                abs_source_path: sp.snapshot_path.to_string_lossy().to_string(),
                role: FileRole::Blend,
            }];

            if let Some(ref thumb) = sp.thumbnail_path {
                if thumb.is_file() {
                    files.push(SnapshotFileInput {
                        rel_path: format!("_savepoints/{}_thumbnail.png", sp.version_label),
                        abs_source_path: thumb.to_string_lossy().to_string(),
                        role: FileRole::Thumbnail,
                    });
                }
            }

            let is_release = matches!(
                sp.tag.to_ascii_uppercase().as_str(),
                "STABLE" | "MILESTONE"
            );
            let msg = if sp.message.trim().is_empty() {
                format!("SavePoints {} ({})", sp.version_label, sp.timestamp)
            } else {
                sp.message.clone()
            };

            let (ver, _) = engine.create_version(CreateVersionInput {
                variant_id: variant_id.to_string(),
                parent_version_id: None,
                branch_name: Some("savepoints".to_string()),
                version_label: Some(sp.version_label.clone()),
                message: msg,
                is_release,
                source_type: SourceType::Savepoints,
                source_ref: Some(sp.id.clone()),
                thumbnail_path: sp
                    .thumbnail_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string()),
                pmx_stats: None,
                files,
            })?;
            imported.push(ver);
        }

        Ok(ImportSavePointsResponse {
            imported_count: imported.len() as u64,
            skipped_count,
            versions: imported,
        })
    }

    pub fn launch_external_app(
        &self,
        req: LaunchExternalRequest,
    ) -> Result<LaunchExternalResponse, ApiError> {
        if !cfg!(windows) {
            return Err(ApiError::bad_request(
                "当前运行在 NAS / Linux 服务器模式下，无法直接拉起本地桌面软件，请复制路径或在 Windows 客户端打开。",
            ));
        }
        let settings = self.lock_settings()?.clone();
        let app = parse_external_app(&req.app)?;

        let exe_path: Option<PathBuf> = match app {
            ExternalApp::Blender => non_empty_path(&settings.blender_path),
            ExternalApp::PmxEditor => non_empty_path(&settings.pmx_editor_path),
            ExternalApp::MarvelousDesigner => non_empty_path(&settings.md_path),
            ExternalApp::Explorer => None,
        };

        let target = Path::new(&req.target_path);
        let res = launch_external(app, exe_path.as_deref(), target)?;
        Ok(LaunchExternalResponse {
            launched: res.launched,
            message: Some(res.command_summary),
        })
    }

    pub fn export_release_package(
        &self,
        version_id: &str,
        req: ExportReleaseHttpRequest,
    ) -> Result<ExportReleaseResponse, ApiError> {
        let engine = self.lock_engine()?;
        let version = engine.db().get_version(version_id)?;
        let variant = engine.db().get_variant(&version.variant_id)?;
        let version_files = engine.db().list_version_files(version_id)?;

        // Stage exact historical version bytes from CAS into a temporary directory
        let staging = TempDir::new().map_err(|e| ApiError::internal(e.to_string()))?;
        let mut pkg_files: Vec<PackageFileEntry> = Vec::with_capacity(version_files.len());
        let mut has_pmx = false;

        for vf in &version_files {
            let safe_rel = normalize_rel_path(&vf.rel_path)?;
            let staged_path = staging.path().join(Path::new(&safe_rel));
            let comp = engine.db().get_blob(&vf.blake3_hash)?.map(|b| b.compression);
            engine
                .cas()
                .extract_blob_to_file(&vf.blake3_hash, comp, &staged_path)?;

            if vf.role == FileRole::Pmx {
                has_pmx = true;
            }
            pkg_files.push(PackageFileEntry {
                rel_path: safe_rel,
                source_path: staged_path,
                role: Some(vf.role.as_str().to_string()),
            });
        }

        let output_dir = req
            .output_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| engine.vault_root().join("exports"));

        let pack_req = ReleasePackageRequest {
            model_name: variant.name.clone(),
            version_label: version.version_label.clone(),
            changelog: version.message.clone(),
            output_dir,
            package_name: None,
            pmx_source_path: None,
            blend_source_path: None,
            files: pkg_files,
            include_blend: req.include_blend.unwrap_or(false),
            include_readme: req.include_readme.unwrap_or(true),
            create_zip: req.as_zip.unwrap_or(false),
            only_referenced_textures: has_pmx,
        };

        let result = run_packager(&pack_req)?;
        Ok(ExportReleaseResponse {
            output_path: result.output_path.to_string_lossy().to_string(),
            file_count: result.included_files.len() as u64,
            total_bytes: result.total_bytes,
            is_zip: result.zip_path.is_some(),
        })
    }

    pub fn get_settings(&self) -> Result<AppSettings, ApiError> {
        Ok(self.lock_settings()?.clone())
    }

    pub fn update_settings(&self, new_settings: AppSettings) -> Result<AppSettings, ApiError> {
        let mut current = self.lock_settings()?;
        let vault_changed = !new_settings.vault_root.trim().is_empty()
            && new_settings.vault_root != current.vault_root;

        {
            let mut engine = self.lock_engine()?;
            if vault_changed {
                let new_engine = VaultEngine::open(&new_settings.vault_root)?;
                new_engine.db().save_app_settings(&new_settings)?;
                *engine = new_engine;
            } else {
                engine.db().save_app_settings(&new_settings)?;
            }
        }

        *current = new_settings.clone();
        Ok(new_settings)
    }

    pub fn verify_vault(&self) -> Result<VaultVerifyResponse, ApiError> {
        let engine = self.lock_engine()?;
        let report = engine.verify_vault()?;
        let unreferenced = engine.db().recompute_blob_ref_counts()?.len() as u64;
        let stats = engine.get_vault_stats()?;

        Ok(VaultVerifyResponse {
            ok: report.ok,
            checked_blobs: report.checked_blobs,
            valid_blobs: report.valid_blobs,
            corrupted_blobs: report
                .corrupted_blobs
                .into_iter()
                .map(|c| format!("{}: {}", c.blake3_hash, c.reason))
                .collect(),
            missing_blobs: report.missing_blobs,
            unreferenced_blobs: unreferenced,
            total_bytes_verified: report.total_bytes_verified,
            stats,
        })
    }

    pub fn generate_thumbnails(
        &self,
        req: GenerateThumbnailsRequest,
    ) -> Result<GenerateThumbnailsResponse, ApiError> {
        let settings = self.lock_settings()?.clone();
        let (targets, thumbs_dir) = {
            let engine = self.lock_engine()?;
            let thumbs_dir = engine.cas().thumbnails_dir();
            let list = match req.variant_id.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(vid) => vec![engine.db().get_variant(vid)?],
                None => engine.db().list_variants()?,
            };
            (list, thumbs_dir)
        };

        let force = req.force.unwrap_or(false);
        let default_mode = if req.variant_id.is_some() { "auto" } else { "fast" };
        let mode = req
            .mode
            .as_deref()
            .filter(|m| matches!(*m, "auto" | "fast" | "blender"))
            .unwrap_or(default_mode);

        let mut generated: u64 = 0;
        let mut skipped: u64 = 0;
        let mut failed: u64 = 0;
        let mut updated_variants: Vec<String> = Vec::new();

        for var in targets {
            if !force {
                if let Some(ref existing) = var.thumbnail_path {
                    if Path::new(existing).is_file() {
                        skipped += 1;
                        continue;
                    }
                }
            }

            let out_png = thumbs_dir.join(format!("{}.png", var.id));
            let work_dir = Path::new(&var.work_dir);
            if !work_dir.is_dir() {
                skipped += 1;
                continue;
            }

            match run_python_thumbnail(
                &settings.python_path,
                work_dir,
                &out_png,
                Some(&settings.blender_path),
                mode,
            ) {
                Ok(res) if res.ok => {
                    if let Some(out_path) = res.output_path {
                        if Path::new(&out_path).is_file() {
                            let engine = self.lock_engine()?;
                            engine.db().update_variant_thumbnail(&var.id, &out_path)?;
                            generated += 1;
                            updated_variants.push(var.id);
                        } else {
                            skipped += 1;
                        }
                    } else {
                        skipped += 1;
                    }
                }
                Ok(_) | Err(_) => {
                    failed += 1;
                }
            }
        }

        Ok(GenerateThumbnailsResponse {
            generated,
            skipped,
            failed,
            updated_variants,
        })
    }

    pub fn read_raw_file(&self, candidate_path: &str) -> Result<(Vec<u8>, &'static str), ApiError> {
        let allowed_roots = {
            let settings = self.lock_settings()?;
            let engine = self.lock_engine()?;
            let mut roots = vec![
                PathBuf::from(&settings.workspace_root),
                PathBuf::from(&settings.vault_root),
                engine.cas().cache_dir(),
            ];
            if !self.defaults.workspace_root.is_empty() {
                roots.push(PathBuf::from(&self.defaults.workspace_root));
            }
            roots
        };

        let validated = validate_allowed_file_path(candidate_path, &allowed_roots)
            .map_err(ApiError::forbidden)?;
        let bytes = fs::read(&validated).map_err(|e| ApiError::internal(e.to_string()))?;
        let mime = content_type_for_path(candidate_path);
        Ok((bytes, mime))
    }

    pub fn read_blob_raw(&self, hash: &str) -> Result<(Vec<u8>, &'static str), ApiError> {
        let engine = self.lock_engine()?;
        let bytes = engine.read_blob(hash)?;
        let mime = sniff_content_type(&bytes);
        Ok((bytes, mime))
    }

    pub fn read_blob_bytes(&self, hash: &str) -> Result<Vec<u8>, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.read_blob(hash)?)
    }

    // -------------------------------------------------------------------------
    // NAS Sync Server Primitives
    // -------------------------------------------------------------------------

    pub fn check_blobs(&self, req: BlobCheckRequest) -> Result<BlobCheckResponse, ApiError> {
        let engine = self.lock_engine()?;
        let (existing, missing) = engine.check_blobs(&req.hashes)?;
        Ok(BlobCheckResponse { existing, missing })
    }

    pub fn put_verified_blob(
        &self,
        expected_hash: &str,
        data: &[u8],
    ) -> Result<PutBlobResponse, ApiError> {
        let engine = self.lock_engine()?;
        let (info, existed) = engine.put_verified_blob(expected_hash, data)?;
        Ok(PutBlobResponse {
            blake3_hash: info.blake3_hash,
            raw_size: info.raw_size,
            stored_size: info.stored_size,
            existed,
        })
    }

    pub fn receive_synced_version(
        &self,
        payload: SyncReceiveVersionPayload,
    ) -> Result<SyncReceiveVersionResult, ApiError> {
        let engine = self.lock_engine()?;
        Ok(engine.receive_synced_version(payload)?)
    }

    pub fn get_version_bundle(&self, version_id: &str) -> Result<VersionBundleResponse, ApiError> {
        let engine = self.lock_engine()?;
        let db = engine.db();
        let version = db.get_version(version_id)?;
        let (character, skin, variant) = db.get_character_and_skin_for_variant(&version.variant_id)?;
        let files = db.list_version_files(&version.id)?;
        Ok(VersionBundleResponse {
            character,
            skin,
            variant,
            version,
            files,
        })
    }

    fn lock_engine(&self) -> Result<std::sync::MutexGuard<'_, VaultEngine>, ApiError> {
        self.engine
            .lock()
            .map_err(|_| ApiError::internal("VaultEngine mutex poisoned"))
    }

    fn lock_settings(&self) -> Result<std::sync::MutexGuard<'_, AppSettings>, ApiError> {
        self.settings
            .lock()
            .map_err(|_| ApiError::internal("Settings mutex poisoned"))
    }
}

fn non_empty_path(s: &str) -> Option<PathBuf> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn parse_external_app(raw: &str) -> Result<ExternalApp, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "blender" => Ok(ExternalApp::Blender),
        "pmxeditor" | "pmx_editor" | "pmx-editor" | "pe" => Ok(ExternalApp::PmxEditor),
        "md" | "marvelousdesigner" | "marvelous_designer" | "marvelous-designer" => {
            Ok(ExternalApp::MarvelousDesigner)
        }
        "explorer" | "folder" | "dir" => Ok(ExternalApp::Explorer),
        other => Err(ApiError::bad_request(format!(
            "Unsupported external app '{other}'. Expected blender|pmxeditor|md|explorer"
        ))),
    }
}

fn map_scan_role(role: ScanFileRole) -> FileRole {
    match role {
        ScanFileRole::Blend => FileRole::Blend,
        ScanFileRole::Pmx => FileRole::Pmx,
        ScanFileRole::Texture => FileRole::Texture,
        ScanFileRole::Md => FileRole::Md,
        ScanFileRole::Vmd => FileRole::Vmd,
        ScanFileRole::Thumbnail => FileRole::Thumbnail,
        ScanFileRole::Other => FileRole::Other,
    }
}

fn map_pmx_stats(stats: &scanner_pmx::pmx::PmxQuickStats) -> PmxQuickStats {
    PmxQuickStats {
        vertex_count: stats.vertex_count as u64,
        material_count: stats.material_count as u64,
        bone_count: stats.bone_count as u64,
        morph_count: stats.morph_count as u64,
        rigid_body_count: stats.rigid_body_count as u64,
        joint_count: stats.joint_count as u64,
        texture_count: stats.texture_count as u64,
    }
}

/// Normalizes a directory path to a canonical lowercase `/` key for child-variant containment checks.
pub(crate) fn normalize_dir_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy();
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    };
    let forward = stripped.replace('\\', "/");
    let trimmed = forward.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn collect_other_variant_dir_keys(
    db: &vault_core::VaultDb,
    exclude_variant_id: &str,
) -> Result<HashSet<String>, ApiError> {
    let mut keys = HashSet::new();
    for v in db.list_variants()? {
        if v.id != exclude_variant_id && !v.work_dir.trim().is_empty() {
            keys.insert(normalize_dir_key(Path::new(&v.work_dir)));
        }
    }
    Ok(keys)
}

/// Matches `scanner-pmx` ignored scratch/archive/test/reference subdirectories (including wildcards).
fn is_ignored_variant_subdir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | ".svn"
            | "__pycache__"
            | "node_modules"
            | ".agents"
            | ".vscode"
            | "制作记录"
            | "08_制作记录"
            | "19_pmx制作"
            | "21_pmx制作"
            | "20_整套复查"
            | "换底工具"
            | "三视图分幅"
            | "03_pmx压缩包"
            | "03_pmx分包"
            | "07_工作版归档"
            | "07_压缩包"
            | "07_pmx分包"
            | "08_插件实测"
    ) || lower.ends_with("_history")
        || lower.ends_with("参考")
        || lower.ends_with("压缩包")
        || lower.ends_with("分包")
        || lower.ends_with("归档")
        || lower.ends_with("_实测")
        || lower.ends_with("_复测")
        || lower.starts_with(".savepoints")
        || lower.starts_with("09_mmd与插件")
        || lower.starts_with("10_pe与bmt")
        || lower.starts_with("11_pe与bmt")
}

fn is_ignored_variant_filename(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.starts_with(".restore-tmp-")
        || lower.starts_with(".tmp-")
        || lower.ends_with(".blend1")
        || lower.ends_with(".blend2")
        || lower.ends_with(".npz")
        || lower.ends_with(".npy")
        || lower.ends_with(".zip")
        || lower.ends_with(".7z")
        || lower.ends_with(".rar")
}

/// Collects trackable files in a variant's `work_dir` for snapshotting, skipping:
/// - scratch/archive/cache subdirs (`is_ignored_variant_subdir`)
/// - any nested subdirectories that belong to other registered child variants (`child_variant_dirs`)
fn collect_variant_snapshot_files(
    work_dir: &Path,
    child_variant_dirs: &HashSet<String>,
) -> Result<Vec<SnapshotFileInput>, ApiError> {
    let mut results = Vec::new();
    for entry in WalkDir::new(work_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.path() == work_dir {
                return true;
            }
            if e.file_type().is_dir() {
                if let Some(name) = e.file_name().to_str() {
                    if is_ignored_variant_subdir(name) {
                        return false;
                    }
                }
                if !child_variant_dirs.is_empty()
                    && child_variant_dirs.contains(&normalize_dir_key(e.path()))
                {
                    return false;
                }
            }
            true
        })
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if is_ignored_variant_filename(file_name) {
            continue;
        }
        let rel = match path.strip_prefix(work_dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let rel_str = normalize_rel_path(&rel.to_string_lossy())?;
        let role = classify_variant_file_role(path, &rel_str);
        results.push(SnapshotFileInput {
            rel_path: rel_str,
            abs_source_path: path.to_string_lossy().to_string(),
            role,
        });
    }
    results.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(results)
}

fn collect_working_file_dtos(
    work_dir: &Path,
    child_variant_dirs: &HashSet<String>,
) -> Vec<FileEntryDto> {
    if !work_dir.is_dir() {
        return Vec::new();
    }
    let Ok(items) = collect_variant_snapshot_files(work_dir, child_variant_dirs) else {
        return Vec::new();
    };
    items
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let meta = fs::metadata(&item.abs_source_path).ok();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| chrono::DateTime::from_timestamp(d.as_secs() as i64, 0))
                .map(|dt| dt.to_rfc3339());
            FileEntryDto {
                id: format!("work-{idx}-{}", item.rel_path),
                version_id: None,
                rel_path: item.rel_path,
                abs_source_path: Some(item.abs_source_path),
                role: item.role,
                blake3_hash: None,
                raw_size: size,
                stored_size: 0,
                mtime,
            }
        })
        .collect()
}

fn classify_variant_file_role(path: &Path, rel_path: &str) -> FileRole {
    let lower_rel = rel_path.to_ascii_lowercase();
    let is_in_tex_dir = lower_rel.starts_with("tex/")
        || lower_rel.contains("/tex/")
        || lower_rel.starts_with("tex_local/")
        || lower_rel.contains("/tex_local/")
        || lower_rel.starts_with("cel/")
        || lower_rel.contains("/cel/")
        || lower_rel.starts_with("pbr/");
    let is_in_preview_dir = lower_rel.starts_with("preview/")
        || lower_rel.contains("/preview/")
        || lower_rel.starts_with("预览/")
        || lower_rel.contains("/预览/")
        || lower_rel.starts_with("验证/")
        || lower_rel.contains("/验证/");

    let base = FileRole::classify_path(path);
    if is_in_tex_dir && base == FileRole::Thumbnail {
        return FileRole::Texture;
    }
    if is_in_preview_dir && base == FileRole::Texture {
        return FileRole::Thumbnail;
    }
    base
}

fn select_primary_pmx_from_inputs(files: &[SnapshotFileInput]) -> Option<&SnapshotFileInput> {
    let mut pmx_files: Vec<&SnapshotFileInput> =
        files.iter().filter(|f| f.role == FileRole::Pmx).collect();
    if pmx_files.is_empty() {
        return None;
    }
    pmx_files.sort_by_key(|f| {
        let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
        let size = fs::metadata(&f.abs_source_path).map(|m| m.len()).unwrap_or(0);
        (if is_lite { 0 } else { 1 }, size)
    });
    pmx_files.last().copied()
}

fn compute_pmx_diff_from_cas(
    engine: &VaultEngine,
    from_files: &[VersionFile],
    to_files: &[VersionFile],
) -> Option<PmxDiffReport> {
    let from_pmx_list: Vec<&VersionFile> = from_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .collect();
    let to_pmx_list: Vec<&VersionFile> = to_files
        .iter()
        .filter(|f| f.role == FileRole::Pmx)
        .collect();

    if from_pmx_list.is_empty() || to_pmx_list.is_empty() {
        return None;
    }

    // Prefer matching same rel_path (preferring non-Lite, largest)
    let mut common_pairs: Vec<(&VersionFile, &VersionFile)> = Vec::new();
    for f in &from_pmx_list {
        if let Some(t) = to_pmx_list
            .iter()
            .find(|t| t.rel_path.eq_ignore_ascii_case(&f.rel_path))
        {
            common_pairs.push((f, *t));
        }
    }

    let (from_pmx, to_pmx) = if !common_pairs.is_empty() {
        common_pairs.sort_by_key(|(f, _)| {
            let is_lite = f.rel_path.to_ascii_lowercase().contains("lite");
            (if is_lite { 0 } else { 1 }, f.raw_size)
        });
        *common_pairs.last()?
    } else {
        let best_from = *from_pmx_list.iter().max_by_key(|f| f.raw_size)?;
        let best_to = *to_pmx_list.iter().max_by_key(|f| f.raw_size)?;
        (best_from, best_to)
    };

    let from_bytes = engine.read_blob(&from_pmx.blake3_hash).ok()?;
    let to_bytes = engine.read_blob(&to_pmx.blake3_hash).ok()?;

    let from_doc = parse_pmx_bytes(&from_bytes).ok()?;
    let to_doc = parse_pmx_bytes(&to_bytes).ok()?;

    let from_tex_hashes = build_pmx_texture_hash_map(&from_pmx.rel_path, from_files);
    let to_tex_hashes = build_pmx_texture_hash_map(&to_pmx.rel_path, to_files);

    Some(diff_pmx_with_texture_hashes(
        &from_doc,
        &to_doc,
        &from_pmx.rel_path,
        &to_pmx.rel_path,
        Some(&from_tex_hashes),
        Some(&to_tex_hashes),
    ))
}

fn build_pmx_texture_hash_map(
    pmx_rel_path: &str,
    files: &[VersionFile],
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let pmx_parent = Path::new(pmx_rel_path)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();

    for f in files {
        let norm = normalize_pmx_rel_path(&f.rel_path);
        map.insert(norm.clone(), f.blake3_hash.clone());
        if !pmx_parent.is_empty() {
            let prefix = format!("{}/", pmx_parent.trim_end_matches('/'));
            if let Some(stripped) = norm.strip_prefix(&prefix) {
                map.insert(stripped.to_string(), f.blake3_hash.clone());
            } else if norm
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
            {
                let stripped = &norm[prefix.len()..];
                map.insert(stripped.to_string(), f.blake3_hash.clone());
            }
        }
    }
    map
}
