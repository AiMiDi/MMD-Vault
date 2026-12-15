use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::{Result, ScannerPmxError};
use crate::packager::resolve_path_case_insensitive;
use crate::pmx::{normalize_pmx_rel_path, parse_pmx_summary_file, PmxQuickStats};
use crate::savepoints::{
    discover_savepoints_in_dir_with_depth, is_savepoints_history_dir_name, SavePointEntry,
};

fn default_true() -> bool {
    true
}

fn default_max_depth() -> usize {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanConfig {
    /// Additional directory name patterns (exact or with leading/trailing `*`) to ignore.
    #[serde(default)]
    pub extra_ignored_dirs: Vec<String>,
    /// If true, do not skip default ignored tool/acceptance/scratch directories.
    #[serde(default)]
    pub include_ignored_dirs: bool,
    /// Include Blender `.blend1`/`.blend2` auto-backup files (default false).
    #[serde(default)]
    pub include_blend_backups: bool,
    /// Parse primary `.pmx` files for quick stats and referenced texture association (default true).
    #[serde(default = "default_true")]
    pub parse_pmx_stats: bool,
    /// Discover SavePoints `.*_history` directories inside variants (default true).
    #[serde(default = "default_true")]
    pub discover_savepoints: bool,
    /// Maximum directory recursion depth under workspace root (default 5).
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            extra_ignored_dirs: Vec::new(),
            include_ignored_dirs: false,
            include_blend_backups: false,
            parse_pmx_stats: true,
            discover_savepoints: true,
            max_depth: default_max_depth(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileRole {
    Blend,
    Pmx,
    Texture,
    Md,
    Vmd,
    Thumbnail,
    Other,
}

impl FileRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blend => "blend",
            Self::Pmx => "pmx",
            Self::Texture => "texture",
            Self::Md => "md",
            Self::Vmd => "vmd",
            Self::Thumbnail => "thumbnail",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedFile {
    /// Relative path from the variant's `work_dir` using POSIX `/` separators.
    pub rel_path: String,
    /// Absolute path on disk.
    pub abs_path: PathBuf,
    pub role: FileRole,
    pub size_bytes: u64,
    /// Modification time as Unix epoch seconds.
    pub mtime: i64,
    /// True if this texture is explicitly referenced by a `.pmx` file in this variant.
    pub referenced_by_pmx: bool,
    /// Optional fine-grained media kind (`"audio"` | `"motion"` | `"pose"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedVariant {
    /// Deterministic key derived from the relative `work_dir` path under workspace root.
    pub key: String,
    /// `"model"` for character/skin models, `"motion"` for standalone VMD/VPD projects, `"audio"` for standalone WAV/audio projects.
    pub asset_kind: String,
    pub character_name: String,
    pub skin_name: String,
    pub name: String,
    pub work_dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_pmx_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_blend_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pmx_stats: Option<PmxQuickStats>,
    pub tags: Vec<String>,
    pub files: Vec<ScannedFile>,
    pub savepoints: Vec<SavePointEntry>,
    pub total_size_bytes: u64,
    pub latest_mtime: i64,
    pub has_blend: bool,
    pub has_pmx: bool,
    pub has_md: bool,
    pub has_vmd: bool,
    pub has_audio: bool,
    pub has_savepoints: bool,
    pub texture_count: usize,
    pub audio_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedSkin {
    pub name: String,
    pub variants: Vec<ScannedVariant>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedCharacter {
    pub name: String,
    pub skins: Vec<ScannedSkin>,
    pub variant_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredDirInfo {
    pub path: PathBuf,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScanResult {
    pub root: PathBuf,
    pub characters: Vec<ScannedCharacter>,
    /// Standalone motion/audio project directories (containing only VMD/VPD/WAV without models),
    /// kept cleanly out of character trees so they are never forced into a fake character.
    pub media_assets: Vec<ScannedVariant>,
    pub ignored_dirs: Vec<IgnoredDirInfo>,
    pub total_characters: usize,
    pub total_skins: usize,
    pub total_variants: usize,
    pub total_media_assets: usize,
    pub total_files: usize,
    pub total_bytes: u64,
    pub total_savepoints: usize,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

const DEFAULT_IGNORED_TOP_LEVEL: &[(&str, &str)] = &[
    (".agents", "system/skills"),
    (".git", "git"),
    ("model-manager", "app"),
    ("SavePoints工具", "tool/addon"),
    ("MD_MCP", "tool/mcp"),
    ("AC_print_probe", "probe/scratch"),
    ("PE_MCP_*", "acceptance/test"),
    ("Blender_MMD_Tool_*", "acceptance/test"),
    ("PMX联合验收_*", "acceptance/test"),
    ("__pycache__", "cache"),
    ("node_modules", "deps"),
    ("target", "build"),
];

const DEFAULT_IGNORED_SUBDIRS: &[&str] = &[
    "制作记录",
    "08_制作记录",
    "19_PMX制作",
    "21_PMX制作",
    "20_整套复查",
    "*参考",
    "换底工具",
    "三视图分幅",
    "*压缩包",
    "*分包",
    "*归档",
    "08_插件实测",
    "09_MMD与插件*",
    "10_PE与BMT*",
    "11_PE与BMT*",
    "*_实测",
    "*_复测",
    "__pycache__",
    ".git",
    "node_modules",
    "target",
];

const AUXILIARY_SUBDIR_NAMES: &[&str] = &[
    "pmx",
    "tex",
    "textures",
    "texture",
    "tex_local",
    "cel",
    "pbr",
    "pbr_4k",
    "maps",
    "toon",
    "spa",
    "sph",
    "ucupaint_图层",
    "印花分片",
    "06_贴图",
    "04_贴图与单品",
    "贴图",
    "材质",
    "预览",
    "preview",
    "previews",
    "验证",
    "check",
    "checks",
    "演示",
    "demo",
    "三视图",
    "render",
    "renders",
    "动作",
    "vmd",
    "05_试穿动作",
];

const TEXTURE_DIR_NAMES: &[&str] = &[
    "tex",
    "textures",
    "texture",
    "tex_local",
    "cel",
    "pbr",
    "pbr_4k",
    "maps",
    "toon",
    "spa",
    "sph",
    "ucupaint_图层",
    "印花分片",
    "06_贴图",
    "04_贴图与单品",
    "贴图",
    "材质",
];

const PREVIEW_DIR_NAMES: &[&str] = &[
    "预览",
    "preview",
    "previews",
    "三视图",
    "render",
    "renders",
];

const VERIFY_DIR_NAMES: &[&str] = &["验证", "check", "checks"];

/// Scans a 3D model workspace directory strictly READ-ONLY, grouping discovered variants into
/// Character → Skin → Variant trees, associating `.blend`/`.pmx`/textures/MD/VMD/previews,
/// reading PMX quick stats, and discovering SavePoints histories.
pub fn scan_workspace(root: &Path, config: &ScanConfig) -> Result<WorkspaceScanResult> {
    if !root.is_dir() {
        return Err(ScannerPmxError::NotFound(root.to_path_buf()));
    }

    let started = Instant::now();
    let mut ignored_dirs = Vec::new();
    let mut warnings = Vec::new();
    let mut all_variants: Vec<ScannedVariant> = Vec::new();

    let mut top_entries: Vec<PathBuf> = fs::read_dir(root)
        .map_err(|e| ScannerPmxError::io_path(root, e))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    top_entries.sort();

    for top_dir in top_entries {
        let dir_name = top_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        if let Some(reason) = match_ignored_top_level(&dir_name, config) {
            ignored_dirs.push(IgnoredDirInfo {
                path: top_dir,
                name: dir_name,
                reason,
            });
            continue;
        }

        let discovered = discover_variants_in_subtree(
            root,
            &top_dir,
            &dir_name,
            1,
            config,
            &mut warnings,
        );
        all_variants.extend(discovered);
    }

    // Separate character model variants from standalone motion/audio projects
    let mut tree: BTreeMap<String, BTreeMap<String, Vec<ScannedVariant>>> = BTreeMap::new();
    let mut media_assets: Vec<ScannedVariant> = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    let mut total_savepoints = 0usize;

    for v in all_variants {
        total_files += v.files.len();
        total_bytes += v.total_size_bytes;
        total_savepoints += v.savepoints.len();
        if v.asset_kind == "model" {
            tree.entry(v.character_name.clone())
                .or_default()
                .entry(v.skin_name.clone())
                .or_default()
                .push(v);
        } else {
            media_assets.push(v);
        }
    }
    media_assets.sort_by(|a, b| a.name.cmp(&b.name));

    let mut characters = Vec::with_capacity(tree.len());
    let mut total_skins = 0usize;
    let mut total_variants = 0usize;

    for (char_name, skins_map) in tree {
        let mut skins = Vec::with_capacity(skins_map.len());
        let mut char_variant_count = 0usize;
        for (skin_name, mut variants) in skins_map {
            variants.sort_by(|a, b| a.name.cmp(&b.name));
            char_variant_count += variants.len();
            total_variants += variants.len();
            skins.push(ScannedSkin {
                name: skin_name,
                variants,
            });
        }
        total_skins += skins.len();
        characters.push(ScannedCharacter {
            name: char_name,
            skins,
            variant_count: char_variant_count,
        });
    }

    let total_characters = characters.len();
    let total_media_assets = media_assets.len();

    Ok(WorkspaceScanResult {
        root: root.to_path_buf(),
        characters,
        media_assets,
        ignored_dirs,
        total_characters,
        total_skins,
        total_variants,
        total_media_assets,
        total_files,
        total_bytes,
        total_savepoints,
        warnings,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn discover_variants_in_subtree(
    workspace_root: &Path,
    dir: &Path,
    top_dir_name: &str,
    depth: usize,
    config: &ScanConfig,
    warnings: &mut Vec<String>,
) -> Vec<ScannedVariant> {
    let mut child_dirs: Vec<PathBuf> = Vec::new();
    let mut aux_dirs: Vec<PathBuf> = Vec::new();
    let mut direct_files: Vec<PathBuf> = Vec::new();

    let Ok(rd) = fs::read_dir(dir) else {
        warnings.push(format!("Cannot read directory: {}", dir.display()));
        return Vec::new();
    };

    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if is_savepoints_history_dir_name(&name) {
                continue;
            }
            if is_ignored_subdir(&name, config) {
                continue;
            }
            if is_auxiliary_subdir(&name) {
                aux_dirs.push(path);
            } else {
                child_dirs.push(path);
            }
        } else if path.is_file() {
            direct_files.push(path);
        }
    }

    child_dirs.sort();
    aux_dirs.sort();
    direct_files.sort();

    // Recursively discover variants in non-auxiliary child subdirectories
    let mut child_variants = Vec::new();
    if depth < config.max_depth {
        for cdir in &child_dirs {
            let sub = discover_variants_in_subtree(
                workspace_root,
                cdir,
                top_dir_name,
                depth + 1,
                config,
                warnings,
            );
            child_variants.extend(sub);
        }
    }

    // Collect this directory's own files + files inside its auxiliary subdirs (PMX/, tex/, 预览/, etc.)
    let mut own_file_paths = direct_files;
    for adir in &aux_dirs {
        for entry in WalkDir::new(adir)
            .max_depth(4)
            .into_iter()
            .filter_entry(|e| {
                if !e.file_type().is_dir() || e.depth() == 0 {
                    return true;
                }
                let n = e.file_name().to_string_lossy();
                !is_savepoints_history_dir_name(&n) && !is_ignored_subdir(&n, config)
            })
            .flatten()
        {
            if entry.file_type().is_file() {
                own_file_paths.push(entry.into_path());
            }
        }
    }

    // Check whether this directory itself directly holds primary model assets (.blend, .pmx, .zprj, .zpac)
    // OR standalone motion/audio media assets (.vmd, .vpd, .wav, .mp3, .flac, .ogg, .m4a).
    let has_own_primary = own_file_paths.iter().any(|p| is_primary_model_file(p));
    let has_own_media = own_file_paths.iter().any(|p| is_standalone_media_file(p));

    if child_variants.is_empty() {
        if has_own_primary {
            if let Some(variant) = build_variant(
                workspace_root,
                dir,
                top_dir_name,
                own_file_paths,
                false,
                false,
                config,
                warnings,
            ) {
                return vec![variant];
            }
        } else if has_own_media {
            if let Some(media_variant) = build_variant(
                workspace_root,
                dir,
                top_dir_name,
                own_file_paths,
                false,
                true,
                config,
                warnings,
            ) {
                return vec![media_variant];
            }
        }
        return Vec::new();
    }

    // Container directory that has child variants AND also has direct root primary files (e.g. `舟畔共明月` root `.blend` files)
    let mut result = child_variants;
    if has_own_primary {
        if let Some(root_variant) = build_variant(
            workspace_root,
            dir,
            top_dir_name,
            own_file_paths,
            true,
            false,
            config,
            warnings,
        ) {
            result.push(root_variant);
        }
    }
    result
}

fn build_variant(
    workspace_root: &Path,
    work_dir: &Path,
    top_dir_name: &str,
    raw_file_paths: Vec<PathBuf>,
    is_container_root: bool,
    is_standalone_media: bool,
    config: &ScanConfig,
    warnings: &mut Vec<String>,
) -> Option<ScannedVariant> {
    let rel_from_workspace = work_dir
        .strip_prefix(workspace_root)
        .ok()
        .map(|p| normalize_pmx_rel_path(&p.to_string_lossy()))
        .unwrap_or_else(|| top_dir_name.to_string());

    let (character_name, skin_name, mut variant_name) = if is_standalone_media {
        let display = rel_from_workspace.replace('/', " / ");
        (String::new(), String::new(), display)
    } else {
        classify_variant_identity(top_dir_name, &rel_from_workspace)
    };
    if is_container_root {
        variant_name = format!("{variant_name} (主工程)");
    }

    // Filter out scratch/cache/backup files and build initial file list
    let mut pmx_paths: Vec<PathBuf> = Vec::new();
    let mut blend_paths: Vec<PathBuf> = Vec::new();
    let mut kept_paths: Vec<PathBuf> = Vec::new();

    for p in raw_file_paths {
        if should_skip_file(&p, config) {
            continue;
        }
        let ext = lowercase_ext(&p);
        if ext == "pmx" {
            pmx_paths.push(p.clone());
        } else if ext == "blend" {
            blend_paths.push(p.clone());
        }
        kept_paths.push(p);
    }

    let primary_pmx_path = pick_primary_pmx(&pmx_paths);
    let primary_blend_path = pick_primary_blend(&blend_paths);

    // Parse PMX quick stats & collect PMX-referenced textures (including textures resolved on disk)
    let mut pmx_stats: Option<PmxQuickStats> = None;
    let mut pmx_referenced_abs: HashSet<String> = HashSet::new();
    let mut extra_pmx_textures: Vec<PathBuf> = Vec::new();

    if config.parse_pmx_stats && !pmx_paths.is_empty() {
        // Parse primary PMX first; if there are <= 2 PMX files (e.g. Full + Lite), parse both so all referenced textures are associated
        let mut to_parse: Vec<&PathBuf> = Vec::new();
        if let Some(ref primary) = primary_pmx_path {
            to_parse.push(primary);
        }
        if pmx_paths.len() <= 2 {
            for p in &pmx_paths {
                if Some(p) != primary_pmx_path.as_ref() {
                    to_parse.push(p);
                }
            }
        }

        for pmx_path in to_parse {
            match parse_pmx_summary_file(pmx_path) {
                Ok(summary) => {
                    if pmx_stats.is_none() {
                        pmx_stats = Some(summary.stats);
                    }
                    if let Some(pmx_dir) = pmx_path.parent() {
                        for tex_rel in summary.referenced_textures {
                            if let Some(resolved) =
                                resolve_path_case_insensitive(pmx_dir, &tex_rel)
                            {
                                let key = resolved.to_string_lossy().to_lowercase();
                                pmx_referenced_abs.insert(key);
                                extra_pmx_textures.push(resolved);
                            }
                        }
                    }
                }
                Err(err) => {
                    warnings.push(format!(
                        "Failed to parse PMX {}: {}",
                        pmx_path.display(),
                        err
                    ));
                }
            }
        }
    }

    // Ensure any PMX-referenced textures located inside work_dir (or even sibling subdirs) are included cleanly
    let mut seen_abs: HashSet<String> = kept_paths
        .iter()
        .map(|p| p.to_string_lossy().to_lowercase())
        .collect();
    for tex in extra_pmx_textures {
        let key = tex.to_string_lossy().to_lowercase();
        if tex.is_file() && seen_abs.insert(key) {
            kept_paths.push(tex);
        }
    }

    let mut files = Vec::with_capacity(kept_paths.len());
    let mut total_size_bytes = 0u64;
    let mut latest_mtime = 0i64;
    let mut has_blend = false;
    let mut has_pmx = false;
    let mut has_md = false;
    let mut has_vmd = false;
    let mut has_audio = false;
    let mut texture_count = 0usize;
    let mut audio_count = 0usize;

    for abs_path in kept_paths {
        let meta = match fs::metadata(&abs_path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let size_bytes = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let rel_path = abs_path
            .strip_prefix(work_dir)
            .ok()
            .map(|p| normalize_pmx_rel_path(&p.to_string_lossy()))
            .unwrap_or_else(|| {
                abs_path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });

        let referenced_by_pmx =
            pmx_referenced_abs.contains(&abs_path.to_string_lossy().to_lowercase());
        let role = classify_file_role(&abs_path, &rel_path, referenced_by_pmx);
        let media_kind = classify_media_kind(&abs_path);

        match role {
            FileRole::Blend => has_blend = true,
            FileRole::Pmx => has_pmx = true,
            FileRole::Md => has_md = true,
            FileRole::Vmd => has_vmd = true,
            FileRole::Texture => texture_count += 1,
            FileRole::Thumbnail | FileRole::Other => {}
        }
        if media_kind.as_deref() == Some("audio") {
            has_audio = true;
            audio_count += 1;
        }

        total_size_bytes += size_bytes;
        if mtime > latest_mtime {
            latest_mtime = mtime;
        }

        files.push(ScannedFile {
            rel_path,
            abs_path,
            role,
            size_bytes,
            mtime,
            referenced_by_pmx,
            media_kind,
        });
    }

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let thumbnail_path = select_best_thumbnail(&files);

    // Discover SavePoints histories belonging to this variant
    let savepoints = if config.discover_savepoints {
        let depth = if is_container_root { 1 } else { 2 };
        discover_savepoints_in_dir_with_depth(work_dir, depth).unwrap_or_default()
    } else {
        Vec::new()
    };
    let has_savepoints = !savepoints.is_empty();

    let asset_kind = if is_standalone_media {
        if has_vmd {
            "motion".to_string()
        } else {
            "audio".to_string()
        }
    } else {
        "model".to_string()
    };

    let mut tags = Vec::new();
    if rel_from_workspace.contains("正式版") || variant_name.contains("正式版") {
        tags.push("正式版".to_string());
    }
    if has_pmx {
        tags.push("PMX".to_string());
    }
    if has_blend {
        tags.push("Blender".to_string());
    }
    if has_md {
        tags.push("MD".to_string());
    }
    if has_vmd {
        tags.push("VMD".to_string());
    }
    if has_audio {
        tags.push("WAV".to_string());
    }
    if has_savepoints {
        tags.push("SavePoints".to_string());
    }
    if files
        .iter()
        .any(|f| f.rel_path.to_lowercase().starts_with("cel/") || f.rel_path.to_lowercase().contains("toon"))
    {
        tags.push("Toon".to_string());
    }

    let key = if is_container_root {
        format!("{rel_from_workspace}::__root__")
    } else {
        rel_from_workspace
    };

    Some(ScannedVariant {
        key,
        asset_kind,
        character_name,
        skin_name,
        name: variant_name,
        work_dir: work_dir.to_path_buf(),
        thumbnail_path,
        primary_pmx_path,
        primary_blend_path,
        pmx_stats,
        tags,
        files,
        savepoints,
        total_size_bytes,
        latest_mtime,
        has_blend,
        has_pmx,
        has_md,
        has_vmd,
        has_audio,
        has_savepoints,
        texture_count,
        audio_count,
    })
}

/// Maps a discovered variant's relative path under workspace root to `(character_name, skin_name, variant_name)`.
/// Calibrated specifically for `f:\blender` conventions with clean generic fallback for new folders.
pub fn classify_variant_identity(
    top_dir_name: &str,
    rel_from_workspace: &str,
) -> (String, String, String) {
    let segments: Vec<&str> = rel_from_workspace
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let sub_rel = if segments.len() > 1 {
        segments[1..].join(" / ")
    } else {
        top_dir_name.to_string()
    };
    let leaf = segments.last().copied().unwrap_or(top_dir_name);

    // 1. 安克雷奇 family rules
    if top_dir_name == "00_安克雷奇_高模" {
        let skin = if leaf.contains("披发") || leaf.contains("蕾丝") {
            "披发眼罩"
        } else if leaf.contains("完整版") || leaf.contains("原皮") {
            "原皮"
        } else if leaf.contains("素体") {
            "素体"
        } else if leaf.contains("对比") {
            "高模对比"
        } else {
            "高模"
        };
        return ("安克雷奇".to_string(), skin.to_string(), sub_rel);
    }

    if top_dir_name == "安克雷奇_正式版1" {
        // Strip intermediate `01_PMX / ` from display name so `01_Body`..`08_Moon_33` look crisp
        let vname = if segments.len() >= 3 && segments[1].eq_ignore_ascii_case("01_PMX") {
            segments[2..].join(" / ")
        } else {
            sub_rel
        };
        return ("安克雷奇".to_string(), "正式版1".to_string(), vname);
    }

    if top_dir_name == "睡衣皮肤版" {
        return ("安克雷奇".to_string(), "睡衣".to_string(), sub_rel);
    }

    if top_dir_name == "舟畔共明月" {
        return ("安克雷奇".to_string(), "舟畔共明月".to_string(), sub_rel);
    }

    // 2. 纳西莫夫 family rules (flat top-level folders)
    if top_dir_name.starts_with("纳西莫夫睡衣") {
        return ("纳西莫夫".to_string(), "睡衣".to_string(), sub_rel);
    }
    if top_dir_name.starts_with("纳西莫夫赛车服") {
        return ("纳西莫夫".to_string(), "赛车服".to_string(), sub_rel);
    }
    if top_dir_name.contains("纳西莫夫") {
        let stripped = strip_prefix_tokens(top_dir_name, "纳西莫夫");
        let skin = extract_skin_token(&stripped);
        return ("纳西莫夫".to_string(), skin, sub_rel);
    }

    // 3. Generic 安克雷奇 rule for any future top-level folders containing 安克雷奇
    if top_dir_name.contains("安克雷奇") {
        let stripped = strip_prefix_tokens(top_dir_name, "安克雷奇");
        let skin = extract_skin_token(&stripped);
        return ("安克雷奇".to_string(), skin, sub_rel);
    }

    // 4. Generic fallback for any new character/skin directory
    let clean_top = strip_leading_number_prefix(top_dir_name);
    let parts: Vec<&str> = clean_top
        .split(|c| c == '_' || c == '-' || c == ' ')
        .filter(|s| !s.is_empty())
        .collect();
    match parts.as_slice() {
        [char_part, skin_part, ..]
            if !skin_part.eq_ignore_ascii_case("pmx")
                && !skin_part.eq_ignore_ascii_case("blend") =>
        {
            (
                (*char_part).to_string(),
                (*skin_part).to_string(),
                sub_rel,
            )
        }
        [char_part, ..] => (
            (*char_part).to_string(),
            "默认".to_string(),
            sub_rel,
        ),
        [] => (top_dir_name.to_string(), "默认".to_string(), sub_rel),
    }
}

fn strip_leading_number_prefix(s: &str) -> &str {
    if let Some((head, tail)) = s.split_once('_') {
        if !head.is_empty() && head.chars().all(|c| c.is_ascii_digit()) {
            return tail;
        }
    }
    s
}

fn strip_prefix_tokens(name: &str, keyword: &str) -> String {
    let cleaned = strip_leading_number_prefix(name);
    cleaned
        .replace(keyword, "")
        .trim_matches(|c| c == '_' || c == '-' || c == ' ')
        .to_string()
}

fn extract_skin_token(stripped: &str) -> String {
    if stripped.is_empty() {
        return "默认".to_string();
    }
    let first = stripped
        .split(|c| c == '_' || c == '-')
        .find(|s| !s.is_empty() && !s.eq_ignore_ascii_case("pmx"))
        .unwrap_or("默认");
    first.to_string()
}

/// Classifies a file into one of the canonical `FileRole` variants.
pub fn classify_file_role(path: &Path, rel_path: &str, referenced_by_pmx: bool) -> FileRole {
    let ext = lowercase_ext(path);
    match ext.as_str() {
        "blend" => FileRole::Blend,
        "pmx" => FileRole::Pmx,
        "zprj" | "zpac" => FileRole::Md,
        "vmd" | "vpd" => FileRole::Vmd,
        "tga" | "dds" | "bmp" | "spa" | "sph" => FileRole::Texture,
        "png" | "jpg" | "jpeg" | "webp" => {
            if referenced_by_pmx || is_in_texture_dir(rel_path) {
                FileRole::Texture
            } else if is_preview_image_candidate(path, rel_path) {
                FileRole::Thumbnail
            } else {
                FileRole::Texture
            }
        }
        _ => FileRole::Other,
    }
}

fn is_primary_model_file(path: &Path) -> bool {
    matches!(
        lowercase_ext(path).as_str(),
        "blend" | "pmx" | "zprj" | "zpac"
    )
}

fn is_standalone_media_file(path: &Path) -> bool {
    matches!(
        lowercase_ext(path).as_str(),
        "vmd" | "vpd" | "wav" | "mp3" | "flac" | "ogg" | "m4a"
    )
}

fn classify_media_kind(path: &Path) -> Option<String> {
    match lowercase_ext(path).as_str() {
        "wav" | "mp3" | "flac" | "ogg" | "m4a" => Some("audio".to_string()),
        "vmd" => Some("motion".to_string()),
        "vpd" => Some("pose".to_string()),
        _ => None,
    }
}

fn should_skip_file(path: &Path, config: &ScanConfig) -> bool {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if matches!(file_name.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store") {
        return true;
    }

    let ext = lowercase_ext(path);
    if matches!(
        ext.as_str(),
        "npz" | "npy" | "pyc" | "pyo" | "log" | "tmp" | "bak"
    ) {
        return true;
    }

    if !config.include_blend_backups && ext.starts_with("blend") && ext.len() > 5 {
        if ext[5..].chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }

    false
}

fn lowercase_ext(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default()
}

fn is_in_texture_dir(rel_path: &str) -> bool {
    let parts: Vec<&str> = rel_path.split('/').collect();
    if parts.len() <= 1 {
        return false;
    }
    for dir in &parts[..parts.len() - 1] {
        let lower = dir.to_lowercase();
        if TEXTURE_DIR_NAMES.iter().any(|&t| lower == t.to_lowercase()) {
            return true;
        }
    }
    false
}

fn is_in_named_dir(rel_path: &str, names: &[&str]) -> bool {
    let parts: Vec<&str> = rel_path.split('/').collect();
    if parts.len() <= 1 {
        return false;
    }
    for dir in &parts[..parts.len() - 1] {
        let lower = dir.to_lowercase();
        if names.iter().any(|&n| lower == n.to_lowercase()) {
            return true;
        }
    }
    false
}

fn looks_like_texture_map_filename(stem_lower: &str) -> bool {
    let bad_tokens = [
        "_nm",
        "_normal",
        "_bump",
        "_ilm",
        "_ramp",
        "_mask",
        "_tex",
        "_uv_",
        "_albedo",
        "_basecolor",
        "_diffuse",
        "_roughness",
        "_metallic",
        "_ao",
        "_alpha",
        "_specular",
        "_emission",
        "toon",
        "uvmap",
        "uv_layout",
    ];
    bad_tokens.iter().any(|t| stem_lower.contains(t))
}

fn is_preview_image_candidate(path: &Path, rel_path: &str) -> bool {
    let stem_lower = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    if looks_like_texture_map_filename(&stem_lower) {
        return false;
    }
    if is_in_named_dir(rel_path, PREVIEW_DIR_NAMES) || is_in_named_dir(rel_path, VERIFY_DIR_NAMES) {
        return true;
    }

    let preview_keywords = [
        "三视图",
        "试穿",
        "预览",
        "展示",
        "对比",
        "刚体",
        "渲染",
        "封面",
        "效果图",
        "正视",
        "近景",
        "成品",
        "preview",
        "render",
        "thumb",
        "thumbnail",
        "cover",
        "showcase",
        "turntable",
        "snapshot",
        "blender",
        "pmx",
        "pe",
    ];
    if preview_keywords.iter().any(|k| stem_lower.contains(k)) {
        return true;
    }

    // Any top-level non-texture-named image directly inside the variant root (not in tex/)
    !rel_path.contains('/')
}

fn select_best_thumbnail(files: &[ScannedFile]) -> Option<PathBuf> {
    let mut best: Option<(i32, i64, &ScannedFile)> = None;
    for f in files {
        if f.role != FileRole::Thumbnail {
            continue;
        }
        let stem = f
            .abs_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();

        let mut score = 10;
        if is_in_named_dir(&f.rel_path, PREVIEW_DIR_NAMES) {
            score += 40;
        } else if !f.rel_path.contains('/') {
            score += 30;
        } else if is_in_named_dir(&f.rel_path, VERIFY_DIR_NAMES) {
            score += 20;
        }

        if stem.contains("三视图")
            || stem.contains("preview")
            || stem.contains("预览")
            || stem.contains("cover")
            || stem.contains("封面")
            || stem == "outfit"
            || stem.contains("整套")
        {
            score += 20;
        } else if stem.contains("展示")
            || stem.contains("render")
            || stem.contains("正视")
            || stem.contains("成品")
            || stem == "editions"
            || stem == "motion"
        {
            score += 15;
        }

        // Slightly penalize diagnostic/rig/close-up comparison screenshots compared to full previews
        if stem.contains("刚体")
            || stem.contains("rigid")
            || stem.contains("rigdetail")
            || stem.contains("dressrig")
            || stem.contains("对比")
            || stem.contains("bug")
            || stem.contains("sheet")
        {
            score -= 8;
        }

        let candidate = (score, f.mtime, f);
        match best {
            None => best = Some(candidate),
            Some((b_score, b_mtime, b_file)) => {
                if score > b_score
                    || (score == b_score && f.mtime > b_mtime)
                    || (score == b_score && f.mtime == b_mtime && f.rel_path < b_file.rel_path)
                {
                    best = Some(candidate);
                }
            }
        }
    }
    best.map(|(_, _, f)| f.abs_path.clone())
}

fn pick_primary_pmx(pmx_paths: &[PathBuf]) -> Option<PathBuf> {
    if pmx_paths.is_empty() {
        return None;
    }
    let mut scored: Vec<(i32, u32, i64, &PathBuf)> = pmx_paths
        .iter()
        .map(|p| {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let mut priority = 10;
            if name.contains("lite") || name.contains("test") || name.contains("backup") {
                priority -= 5;
            }
            if name.contains("fixed") || name.contains("toon") || name.contains("full") {
                priority += 2;
            }
            let ver = extract_version_number(&name);
            let mtime = fs::metadata(p)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            (priority, ver, mtime, p)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(b.3))
    });
    Some(scored[0].3.clone())
}

fn pick_primary_blend(blend_paths: &[PathBuf]) -> Option<PathBuf> {
    if blend_paths.is_empty() {
        return None;
    }
    let mut scored: Vec<(u32, i64, &PathBuf)> = blend_paths
        .iter()
        .map(|p| {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let ver = extract_version_number(&name);
            let mtime = fs::metadata(p)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            (ver, mtime, p)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(b.2)));
    Some(scored[0].2.clone())
}

fn extract_version_number(lower_name: &str) -> u32 {
    let bytes = lower_name.as_bytes();
    let mut best = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'v' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if let Ok(num) = lower_name[i + 1..j].parse::<u32>() {
                if num > best {
                    best = num;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    best
}

fn is_auxiliary_subdir(name: &str) -> bool {
    let lower = name.to_lowercase();
    AUXILIARY_SUBDIR_NAMES
        .iter()
        .any(|&aux| lower == aux.to_lowercase())
}

fn match_ignored_top_level(name: &str, config: &ScanConfig) -> Option<String> {
    if !config.include_ignored_dirs {
        for &(pat, reason) in DEFAULT_IGNORED_TOP_LEVEL {
            if wildcard_match_ci(pat, name) {
                return Some(reason.to_string());
            }
        }
    }
    for pat in &config.extra_ignored_dirs {
        if wildcard_match_ci(pat, name) {
            return Some("user_ignored".to_string());
        }
    }
    None
}

fn is_ignored_subdir(name: &str, config: &ScanConfig) -> bool {
    if !config.include_ignored_dirs {
        for &pat in DEFAULT_IGNORED_SUBDIRS {
            if wildcard_match_ci(pat, name) {
                return true;
            }
        }
    }
    for pat in &config.extra_ignored_dirs {
        if wildcard_match_ci(pat, name) {
            return true;
        }
    }
    false
}

/// Simple case-insensitive pattern matcher supporting leading/trailing `*`.
fn wildcard_match_ci(pattern: &str, value: &str) -> bool {
    let p = pattern.to_lowercase();
    let v = value.to_lowercase();
    match (p.starts_with('*'), p.ends_with('*')) {
        (true, true) => {
            let inner = p.trim_matches('*');
            !inner.is_empty() && v.contains(inner)
        }
        (true, false) => v.ends_with(&p[1..]),
        (false, true) => v.starts_with(&p[..p.len() - 1]),
        (false, false) => v == p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pmx::test_helpers::build_sample_pmx;

    #[test]
    fn scans_synthetic_workspace_with_nested_pmx_savepoints_and_ignored_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // Ignored top-level tool dirs
        fs::create_dir_all(root.join("SavePoints工具")).unwrap();
        fs::write(root.join("SavePoints工具").join("userpref.blend"), b"B").unwrap();
        fs::create_dir_all(root.join("PE_MCP_实测_1215")).unwrap();
        fs::write(root.join("PE_MCP_实测_1215").join("test.pmx"), b"PMX ").unwrap();

        // 安克雷奇 -> 睡衣 -> nested PMX/ layout + ignored 08_制作记录 + SavePoints history
        let sleep_var = root.join("睡衣皮肤版").join("正式版1").join("01_长上衣版");
        fs::create_dir_all(sleep_var.join("PMX").join("tex")).unwrap();
        fs::create_dir_all(sleep_var.join("预览")).unwrap();
        fs::create_dir_all(root.join("睡衣皮肤版").join("08_制作记录")).unwrap();
        fs::write(
            root.join("睡衣皮肤版").join("08_制作记录").join("huge.npz"),
            b"NPZ",
        )
        .unwrap();

        let pmx_bytes = build_sample_pmx(
            false,
            "AC_Sleep_v1",
            &[r"tex\Body.png"],
            &["センター", "上半身"],
            (0, 1, 0.5),
            1.0,
            0.9,
            true,
        );
        fs::write(sleep_var.join("AC_Sleep.blend"), b"BLENDER").unwrap();
        fs::write(sleep_var.join("AC_Sleep.blend1"), b"BACKUP").unwrap();
        fs::write(sleep_var.join("PMX").join("AC_Sleep_v1.pmx"), &pmx_bytes).unwrap();
        fs::write(
            sleep_var.join("PMX").join("tex").join("Body.png"),
            b"\x89PNGTEX",
        )
        .unwrap();
        fs::write(
            sleep_var.join("预览").join("三视图.png"),
            b"\x89PNGPREVIEW",
        )
        .unwrap();

        // SavePoints history next to AC_Sleep.blend
        let sp = sleep_var.join(".AC_Sleep_history");
        fs::create_dir_all(sp.join("v001")).unwrap();
        fs::write(sp.join("v001").join("snapshot.blend_snapshot"), b"SNAP").unwrap();
        fs::write(
            sp.join("manifest.json"),
            r#"{"schema_version":1,"versions":[{"id":"v001","timestamp":"2026-12-15 20:00:00","note":"初版","blend":"v001/snapshot.blend_snapshot"}]}"#,
        )
        .unwrap();

        // 纳西莫夫 -> 赛车服
        let nakh = root.join("纳西莫夫赛车服_PMX");
        fs::create_dir_all(nakh.join("TEX")).unwrap();
        fs::write(nakh.join("Nakhimov_Racing_Toon.pmx"), &pmx_bytes).unwrap();
        fs::write(nakh.join("TEX").join("Body.png"), b"\x89PNG").unwrap();

        let res = scan_workspace(root, &ScanConfig::default()).unwrap();
        assert_eq!(res.total_characters, 2);
        assert_eq!(res.total_variants, 2);
        assert_eq!(res.ignored_dirs.len(), 2);
        assert_eq!(res.total_savepoints, 1);

        let anc = res.characters.iter().find(|c| c.name == "安克雷奇").unwrap();
        let sleep_skin = anc.skins.iter().find(|s| s.name == "睡衣").unwrap();
        assert_eq!(sleep_skin.variants.len(), 1);
        let v = &sleep_skin.variants[0];
        assert_eq!(v.name, "正式版1 / 01_长上衣版");
        assert!(v.has_blend);
        assert!(v.has_pmx);
        assert!(v.has_savepoints);
        assert_eq!(v.savepoints.len(), 1);
        assert_eq!(v.pmx_stats.as_ref().unwrap().vertex_count, 3);
        assert!(v
            .thumbnail_path
            .as_ref()
            .unwrap()
            .ends_with("三视图.png"));
        // .blend1 backup excluded by default
        assert!(!v.files.iter().any(|f| f.rel_path.ends_with(".blend1")));
        // Referenced texture flagged accurately
        let body_tex = v
            .files
            .iter()
            .find(|f| f.rel_path == "PMX/tex/Body.png")
            .unwrap();
        assert_eq!(body_tex.role, FileRole::Texture);
        assert!(body_tex.referenced_by_pmx);
    }

    #[test]
    fn scans_standalone_vmd_and_wav_directories_as_media_assets_without_fake_character() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let dance_dir = root.join("Dance_01");
        fs::create_dir_all(&dance_dir).unwrap();
        fs::write(dance_dir.join("charA.vmd"), b"VMD").unwrap();
        fs::write(dance_dir.join("camera.vmd"), b"VMD").unwrap();
        fs::write(dance_dir.join("song.wav"), b"RIFF").unwrap();

        let audio_dir = root.join("BGM_Pack");
        fs::create_dir_all(&audio_dir).unwrap();
        fs::write(audio_dir.join("theme.wav"), b"RIFF").unwrap();

        let res = scan_workspace(root, &ScanConfig::default()).unwrap();
        assert_eq!(res.total_characters, 0, "Standalone media must never create fake characters");
        assert_eq!(res.total_media_assets, 2);

        let dance = res.media_assets.iter().find(|m| m.name == "Dance_01").unwrap();
        assert_eq!(dance.asset_kind, "motion");
        assert!(dance.has_vmd && dance.has_audio);
        assert_eq!(dance.audio_count, 1);

        let bgm = res.media_assets.iter().find(|m| m.name == "BGM_Pack").unwrap();
        assert_eq!(bgm.asset_kind, "audio");
        assert!(!bgm.has_vmd && bgm.has_audio);
    }

    #[test]
    fn read_only_integration_scan_real_f_blender() {
        let root = Path::new(r"f:\blender");
        if !root.exists() {
            return;
        }
        let res = scan_workspace(root, &ScanConfig::default())
            .expect("read-only scan of f:\\blender should succeed");

        let char_names: Vec<&str> = res.characters.iter().map(|c| c.name.as_str()).collect();
        assert!(
            char_names.contains(&"安克雷奇"),
            "Expected 安克雷奇 in {char_names:?}"
        );
        assert!(
            char_names.contains(&"纳西莫夫"),
            "Expected 纳西莫夫 in {char_names:?}"
        );
        // Must have skipped tool/test dirs and never included any .npz/.npy physics caches
        assert!(res.ignored_dirs.iter().any(|d| d.name == "SavePoints工具"));
        for c in &res.characters {
            for s in &c.skins {
                for v in &s.variants {
                    for f in &v.files {
                        let lower = f.rel_path.to_lowercase();
                        assert!(
                            !lower.ends_with(".npz") && !lower.ends_with(".npy"),
                            "Physics cache leaked into scan: {}",
                            f.abs_path.display()
                        );
                    }
                }
            }
        }
        assert!(
            res.total_variants >= 15,
            "Expected >= 15 discovered variants in f:\\blender, got {}",
            res.total_variants
        );
        eprintln!(
            "f:\\blender scan: {} chars, {} skins, {} variants, {} files, {:.1} MB, {} warnings, {} ms",
            res.total_characters,
            res.total_skins,
            res.total_variants,
            res.total_files,
            res.total_bytes as f64 / (1024.0 * 1024.0),
            res.warnings.len(),
            res.duration_ms
        );
        for c in &res.characters {
            eprintln!("  Character: {} ({} variants)", c.name, c.variant_count);
            for s in &c.skins {
                eprintln!("    Skin: {} ({})", s.name, s.variants.len());
                for v in &s.variants {
                    let pmx_info = v
                        .pmx_stats
                        .as_ref()
                        .map(|p| format!("{}v/{}b/{}rb", p.vertex_count, p.bone_count, p.rigid_body_count))
                        .unwrap_or_else(|| "-".to_string());
                    let thumb = v
                        .thumbnail_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "none".to_string());
                    eprintln!(
                        "      - {} | blend={} pmx={} md={} vmd={} tex={} | pmx=[{}] | thumb={}",
                        v.name, v.has_blend, v.has_pmx, v.has_md, v.has_vmd, v.texture_count, pmx_info, thumb
                    );
                }
            }
        }
        if !res.warnings.is_empty() {
            eprintln!("  Warnings: {:?}", res.warnings);
        }
    }
}
