use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use chrono::Local;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{Result, ScannerPmxError};
use crate::pmx::{normalize_pmx_rel_path, parse_pmx_file, PmxQuickStats};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageFileEntry {
    /// Logical relative path inside the package (e.g. "model.pmx", "tex/Body.png").
    pub rel_path: String,
    /// Actual readable file path on disk (working file or CAS-restored temp file).
    pub source_path: PathBuf,
    /// Optional role hint ("pmx", "blend", "texture", "md", "vmd", "thumbnail", "other").
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePackageRequest {
    pub model_name: String,
    pub version_label: String,
    #[serde(default)]
    pub changelog: String,
    /// Destination directory where the release folder or `.zip` will be created.
    pub output_dir: PathBuf,
    /// Optional custom folder / archive stem name (defaults to sanitized `<model_name>_<version_label>`).
    #[serde(default)]
    pub package_name: Option<String>,
    /// Optional primary PMX source file. If `files` is empty, referenced textures are discovered relative to this PMX's folder.
    #[serde(default)]
    pub pmx_source_path: Option<PathBuf>,
    /// Optional `.blend` source file (included when `include_blend` is true).
    #[serde(default)]
    pub blend_source_path: Option<PathBuf>,
    /// Explicit file entries (for example, resolved from a version snapshot in CAS).
    #[serde(default)]
    pub files: Vec<PackageFileEntry>,
    #[serde(default)]
    pub include_blend: bool,
    #[serde(default = "default_true")]
    pub include_readme: bool,
    #[serde(default)]
    pub create_zip: bool,
    /// When true (default) and a PMX is present, includes only textures referenced by PMX files.
    /// When false, includes all provided texture files as well.
    #[serde(default = "default_true")]
    pub only_referenced_textures: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePackageResult {
    pub output_path: PathBuf,
    pub folder_path: Option<PathBuf>,
    pub zip_path: Option<PathBuf>,
    pub included_files: Vec<String>,
    pub missing_textures: Vec<String>,
    pub total_bytes: u64,
    pub pmx_stats: Option<PmxQuickStats>,
    pub readme_generated: bool,
}

/// Organizes a release package containing selected `.pmx`, referenced textures (preserving relative paths),
/// optional `.blend`, auto-generated `README.txt`, and optionally writes a `.zip` archive.
pub fn export_release_package(req: &ReleasePackageRequest) -> Result<ReleasePackageResult> {
    fs::create_dir_all(&req.output_dir)
        .map_err(|e| ScannerPmxError::io_path(&req.output_dir, e))?;

    let pkg_name = req
        .package_name
        .as_deref()
        .map(sanitize_package_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            sanitize_package_name(&format!("{}_{}", req.model_name, req.version_label))
        });

    let mut staged: Vec<(String, PathBuf)> = Vec::new();
    let mut staged_keys: HashSet<String> = HashSet::new();
    let mut missing_textures: Vec<String> = Vec::new();
    let mut primary_pmx_stats: Option<PmxQuickStats> = None;

    // Index explicit entries by lowercase normalized rel_path for quick lookup
    let mut explicit_by_rel: HashMap<String, &PackageFileEntry> = HashMap::new();
    for entry in &req.files {
        let norm = normalize_pmx_rel_path(&entry.rel_path);
        if !norm.is_empty() {
            explicit_by_rel.insert(norm.to_lowercase(), entry);
        }
    }

    // Collect PMX entries from explicit list + pmx_source_path
    let mut pmx_items: Vec<(String, PathBuf)> = Vec::new();
    for entry in &req.files {
        if is_pmx_entry(entry) {
            let rel = safe_rel_path(&entry.rel_path)?;
            pmx_items.push((rel, entry.source_path.clone()));
        }
    }
    if let Some(pmx_src) = &req.pmx_source_path {
        let file_name = pmx_src
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.pmx");
        let rel = safe_rel_path(file_name)?;
        if !pmx_items
            .iter()
            .any(|(_, p)| p == pmx_src)
        {
            pmx_items.push((rel, pmx_src.clone()));
        }
    }

    // Parse each PMX, stage it, and collect referenced textures preserving relative paths
    let mut missing_seen: HashSet<String> = HashSet::new();
    for (pmx_rel, pmx_src) in &pmx_items {
        if !pmx_src.exists() {
            return Err(ScannerPmxError::NotFound(pmx_src.clone()));
        }
        stage_unique(&mut staged, &mut staged_keys, pmx_rel.clone(), pmx_src.clone());

        let doc = parse_pmx_file(pmx_src)?;
        if primary_pmx_stats.is_none() {
            primary_pmx_stats = Some(doc.quick_stats());
        }

        let pmx_rel_dir = Path::new(pmx_rel)
            .parent()
            .map(|p| normalize_pmx_rel_path(&p.to_string_lossy()))
            .unwrap_or_default();
        let pmx_src_dir = pmx_src.parent();

        for tex_rel in doc.referenced_textures() {
            let combined_rel = if pmx_rel_dir.is_empty() {
                tex_rel.clone()
            } else {
                normalize_pmx_rel_path(&format!("{pmx_rel_dir}/{tex_rel}"))
            };

            // Prevent path escape outside package root
            let pkg_rel = match safe_rel_path(&combined_rel) {
                Ok(p) => p,
                Err(_) => match safe_rel_path(&tex_rel) {
                    Ok(p) => p,
                    Err(_) => {
                        if missing_seen.insert(tex_rel.to_lowercase()) {
                            missing_textures.push(tex_rel);
                        }
                        continue;
                    }
                },
            };

            // 1. Try matching explicit files list (exact combined_rel, then tex_rel, then filename)
            let resolved_src = explicit_by_rel
                .get(&pkg_rel.to_lowercase())
                .or_else(|| explicit_by_rel.get(&tex_rel.to_lowercase()))
                .map(|e| e.source_path.clone())
                .or_else(|| {
                    // 2. Resolve relative to PMX directory on disk (with case-insensitive fallback)
                    pmx_src_dir.and_then(|dir| resolve_path_case_insensitive(dir, &tex_rel))
                });

            if let Some(src) = resolved_src {
                if src.exists() {
                    stage_unique(&mut staged, &mut staged_keys, pkg_rel, src);
                    continue;
                }
            }

            if missing_seen.insert(pkg_rel.to_lowercase()) {
                missing_textures.push(pkg_rel);
            }
        }
    }

    // If not restricting to referenced textures (or if there were no PMX files), include other explicit texture files
    if !req.only_referenced_textures || pmx_items.is_empty() {
        for entry in &req.files {
            if is_texture_entry(entry) && entry.source_path.exists() {
                if let Ok(rel) = safe_rel_path(&entry.rel_path) {
                    stage_unique(&mut staged, &mut staged_keys, rel, entry.source_path.clone());
                }
            }
        }
    }

    // Include optional `.blend` files
    if req.include_blend {
        for entry in &req.files {
            if is_blend_entry(entry) && entry.source_path.exists() {
                if let Ok(rel) = safe_rel_path(&entry.rel_path) {
                    stage_unique(&mut staged, &mut staged_keys, rel, entry.source_path.clone());
                }
            }
        }
        if let Some(blend_src) = &req.blend_source_path {
            if !blend_src.exists() {
                return Err(ScannerPmxError::NotFound(blend_src.clone()));
            }
            let file_name = blend_src
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("model.blend");
            let rel = safe_rel_path(file_name)?;
            stage_unique(&mut staged, &mut staged_keys, rel, blend_src.clone());
        }
    }

    if staged.is_empty() {
        return Err(ScannerPmxError::Package(
            "No files matched for release packaging (provide pmx_source_path, blend_source_path, or files)"
                .to_string(),
        ));
    }

    // Sort staged files deterministically (PMX first, then alphabetical)
    staged.sort_by(|a, b| a.0.cmp(&b.0));

    let mut included_files: Vec<String> = staged.iter().map(|(r, _)| r.clone()).collect();
    let readme_content = if req.include_readme {
        let mut readme_files = included_files.clone();
        readme_files.push("README.txt".to_string());
        Some(generate_readme(
            req,
            primary_pmx_stats.as_ref(),
            &readme_files,
            &missing_textures,
        ))
    } else {
        None
    };

    if readme_content.is_some() {
        included_files.push("README.txt".to_string());
    }

    let mut total_bytes: u64 = 0;

    if req.create_zip {
        let zip_path = req.output_dir.join(format!("{pkg_name}.zip"));
        let zip_file =
            File::create(&zip_path).map_err(|e| ScannerPmxError::io_path(&zip_path, e))?;
        let mut zip = ZipWriter::new(zip_file);

        for (rel, src) in &staged {
            let entry_name = format!("{pkg_name}/{rel}");
            let method = choose_zip_compression(rel);
            let options = SimpleFileOptions::default().compression_method(method);
            zip.start_file(&entry_name, options)?;
            let data = fs::read(src).map_err(|e| ScannerPmxError::io_path(src, e))?;
            total_bytes += data.len() as u64;
            zip.write_all(&data)?;
        }

        if let Some(readme) = &readme_content {
            let entry_name = format!("{pkg_name}/README.txt");
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file(&entry_name, options)?;
            let bytes = readme.as_bytes();
            total_bytes += bytes.len() as u64;
            zip.write_all(bytes)?;
        }

        zip.finish()?;

        Ok(ReleasePackageResult {
            output_path: zip_path.clone(),
            folder_path: None,
            zip_path: Some(zip_path),
            included_files,
            missing_textures,
            total_bytes,
            pmx_stats: primary_pmx_stats,
            readme_generated: readme_content.is_some(),
        })
    } else {
        let folder_path = req.output_dir.join(&pkg_name);
        fs::create_dir_all(&folder_path)
            .map_err(|e| ScannerPmxError::io_path(&folder_path, e))?;

        for (rel, src) in &staged {
            let dst = folder_path.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| ScannerPmxError::io_path(parent, e))?;
            }
            let copied =
                fs::copy(src, &dst).map_err(|e| ScannerPmxError::io_path(&dst, e))?;
            total_bytes += copied;
        }

        if let Some(readme) = &readme_content {
            let readme_path = folder_path.join("README.txt");
            fs::write(&readme_path, readme.as_bytes())
                .map_err(|e| ScannerPmxError::io_path(&readme_path, e))?;
            total_bytes += readme.len() as u64;
        }

        Ok(ReleasePackageResult {
            output_path: folder_path.clone(),
            folder_path: Some(folder_path),
            zip_path: None,
            included_files,
            missing_textures,
            total_bytes,
            pmx_stats: primary_pmx_stats,
            readme_generated: readme_content.is_some(),
        })
    }
}

fn generate_readme(
    req: &ReleasePackageRequest,
    stats: Option<&PmxQuickStats>,
    included_files: &[String],
    missing_textures: &[String],
) -> String {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S");
    let mut s = String::new();
    s.push_str("============================================================\n");
    s.push_str(&format!("模型发布包 / Model Release Package\n"));
    s.push_str("============================================================\n");
    s.push_str(&format!("模型名称 / Model   : {}\n", req.model_name));
    s.push_str(&format!("版本号   / Version : {}\n", req.version_label));
    s.push_str(&format!("打包时间 / Exported: {}\n", now));
    s.push('\n');

    s.push_str("【更新说明 / Changelog】\n");
    if req.changelog.trim().is_empty() {
        s.push_str("（无）\n");
    } else {
        s.push_str(req.changelog.trim());
        s.push('\n');
    }
    s.push('\n');

    if let Some(st) = stats {
        s.push_str("【PMX 模型统计 / PMX Statistics】\n");
        if !st.model_name.is_empty() {
            s.push_str(&format!("PMX 内部名 : {}\n", st.model_name));
        }
        s.push_str(&format!("PMX 版本   : {:.1}\n", st.pmx_version));
        s.push_str(&format!("顶点数     : {}\n", st.vertex_count));
        s.push_str(&format!("三角面数   : {}\n", st.face_count));
        s.push_str(&format!("材质数     : {}\n", st.material_count));
        s.push_str(&format!("骨骼数     : {}\n", st.bone_count));
        s.push_str(&format!("表情数     : {}\n", st.morph_count));
        s.push_str(&format!("刚体数     : {}\n", st.rigid_body_count));
        s.push_str(&format!("Joint 关节 : {}\n", st.joint_count));
        s.push_str(&format!("引用贴图数 : {}\n", st.texture_count));
        s.push('\n');
    }

    s.push_str(&format!("【包含文件 / Included Files ({})】\n", included_files.len()));
    for f in included_files {
        s.push_str(&format!("  - {f}\n"));
    }

    if !missing_textures.is_empty() {
        s.push_str(&format!(
            "\n【警告：未找到的 PMX 引用贴图 / Missing Textures ({})】\n",
            missing_textures.len()
        ));
        for m in missing_textures {
            s.push_str(&format!("  ! {m}\n"));
        }
    }

    s
}

fn stage_unique(
    staged: &mut Vec<(String, PathBuf)>,
    seen: &mut HashSet<String>,
    rel: String,
    src: PathBuf,
) {
    if seen.insert(rel.to_lowercase()) {
        staged.push((rel, src));
    }
}

fn is_pmx_entry(e: &PackageFileEntry) -> bool {
    if e.role.as_deref() == Some("pmx") {
        return true;
    }
    e.rel_path.to_lowercase().ends_with(".pmx")
}

fn is_blend_entry(e: &PackageFileEntry) -> bool {
    if e.role.as_deref() == Some("blend") {
        return true;
    }
    e.rel_path.to_lowercase().ends_with(".blend")
}

fn is_texture_entry(e: &PackageFileEntry) -> bool {
    if e.role.as_deref() == Some("texture") {
        return true;
    }
    let lower = e.rel_path.to_lowercase();
    [
        ".png", ".tga", ".dds", ".bmp", ".jpg", ".jpeg", ".webp", ".spa", ".sph",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn choose_zip_compression(rel: &str) -> CompressionMethod {
    let lower = rel.to_lowercase();
    if [
        ".png", ".jpg", ".jpeg", ".webp", ".zip", ".7z", ".rar", ".gz",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

fn sanitize_package_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch.is_control() {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    out.trim_matches(|c| c == '.' || c == ' ').to_string()
}

fn safe_rel_path(raw: &str) -> Result<String> {
    let norm = normalize_pmx_rel_path(raw);
    if norm.is_empty() {
        return Err(ScannerPmxError::Package(format!(
            "Empty relative path in release package: {raw}"
        )));
    }
    let p = Path::new(&norm);
    for comp in p.components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(ScannerPmxError::Package(format!(
                    "Unsafe relative path in release package: {raw}"
                )));
            }
        }
    }
    Ok(norm)
}

/// Resolves a normalized relative path under `base_dir`, falling back to case-insensitive matching per segment.
pub(crate) fn resolve_path_case_insensitive(base_dir: &Path, norm_rel: &str) -> Option<PathBuf> {
    let direct = base_dir.join(norm_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if direct.exists() {
        return Some(direct);
    }
    let mut cur = base_dir.to_path_buf();
    for seg in norm_rel.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        let next = cur.join(seg);
        if next.exists() {
            cur = next;
            continue;
        }
        let target_lower = seg.to_lowercase();
        let mut matched = None;
        if let Ok(rd) = fs::read_dir(&cur) {
            for entry in rd.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    == target_lower
                {
                    matched = Some(entry.path());
                    break;
                }
            }
        }
        cur = matched?;
    }
    if cur.exists() {
        Some(cur)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pmx::test_helpers::build_sample_pmx;

    #[test]
    fn export_folder_and_zip_preserves_relative_textures_and_readme() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("work");
        let tex_dir = src_dir.join("tex");
        fs::create_dir_all(&tex_dir).unwrap();

        let pmx_bytes = build_sample_pmx(
            false,
            "安克雷奇_睡衣",
            &[r"tex\Body.png", r"tex\Missing.png"],
            &["センター", "上半身"],
            (0, 1, 0.5),
            1.0,
            0.9,
            true,
        );
        let pmx_path = src_dir.join("安克雷奇_睡衣.pmx");
        fs::write(&pmx_path, &pmx_bytes).unwrap();
        fs::write(tex_dir.join("Body.png"), b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
        fs::write(tex_dir.join("Unused.png"), b"should-not-be-included").unwrap();
        let blend_path = src_dir.join("安克雷奇_睡衣.blend");
        fs::write(&blend_path, b"BLENDER-v402").unwrap();

        let out_dir = tmp.path().join("releases");

        // 1. Folder release without blend
        let req_folder = ReleasePackageRequest {
            model_name: "安克雷奇_睡衣".to_string(),
            version_label: "v1.2".to_string(),
            changelog: "修复腰部穿模，优化裙摆刚体阻尼".to_string(),
            output_dir: out_dir.clone(),
            package_name: None,
            pmx_source_path: Some(pmx_path.clone()),
            blend_source_path: Some(blend_path.clone()),
            files: vec![],
            include_blend: false,
            include_readme: true,
            create_zip: false,
            only_referenced_textures: true,
        };
        let res_folder = export_release_package(&req_folder).unwrap();
        assert!(res_folder.folder_path.as_ref().unwrap().exists());
        assert!(res_folder.included_files.contains(&"安克雷奇_睡衣.pmx".to_string()));
        assert!(res_folder.included_files.contains(&"tex/Body.png".to_string()));
        assert!(!res_folder.included_files.contains(&"tex/Unused.png".to_string()));
        assert!(!res_folder.included_files.contains(&"安克雷奇_睡衣.blend".to_string()));
        assert_eq!(res_folder.missing_textures, vec!["tex/Missing.png"]);
        assert!(res_folder.readme_generated);
        let readme = fs::read_to_string(res_folder.folder_path.unwrap().join("README.txt")).unwrap();
        assert!(readme.contains("修复腰部穿模"));
        assert!(readme.contains("顶点数     : 3"));

        // 2. ZIP release with blend
        let req_zip = ReleasePackageRequest {
            include_blend: true,
            create_zip: true,
            ..req_folder
        };
        let res_zip = export_release_package(&req_zip).unwrap();
        let zip_path = res_zip.zip_path.unwrap();
        assert!(zip_path.exists());
        let file = File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            names.push(archive.by_index(i).unwrap().name().to_string());
        }
        assert!(names.iter().any(|n| n.ends_with("/安克雷奇_睡衣.pmx")));
        assert!(names.iter().any(|n| n.ends_with("/tex/Body.png")));
        assert!(names.iter().any(|n| n.ends_with("/安克雷奇_睡衣.blend")));
        assert!(names.iter().any(|n| n.ends_with("/README.txt")));
    }
}
