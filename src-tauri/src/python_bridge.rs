use crate::defaults::discover_python_worker_dir;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PythonThumbOutput {
    pub ok: bool,
    #[serde(default)]
    pub source: String,
    pub source_path: Option<String>,
    pub output_path: Option<String>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    pub error: Option<String>,
}

fn run_python_worker_json(python_exe: &str, args: &[String]) -> Result<Value, String> {
    let py_dir = discover_python_worker_dir()
        .ok_or_else(|| "Python sidecar directory `python/model_vault_worker` not found".to_string())?;

    let exe = if python_exe.trim().is_empty() {
        "python"
    } else {
        python_exe.trim()
    };

    let mut cmd = Command::new(exe);
    cmd.env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1")
        .env("PYTHONPATH", &py_dir)
        .current_dir(&py_dir)
        .args(["-m", "model_vault_worker"])
        .args(args);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to invoke Python worker ({exe}): {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if stdout.is_empty() {
        return Err(format!(
            "Python worker produced no stdout (exit {:?}): {}",
            output.status.code(),
            stderr
        ));
    }

    let json_line = stdout
        .lines()
        .rev()
        .find(|line| line.trim().starts_with('{'))
        .unwrap_or(&stdout);

    serde_json::from_str::<Value>(json_line).map_err(|e| {
        format!(
            "Failed to parse Python worker JSON ({e}): stdout={stdout}, stderr={stderr}"
        )
    })
}

pub fn run_python_thumbnail(
    python_exe: &str,
    work_dir: &Path,
    out_png: &Path,
    blender_exe: Option<&str>,
    mode: &str,
) -> Result<PythonThumbOutput, String> {
    if let Some(parent) = out_png.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut args = vec![
        "thumb".to_string(),
        "--work-dir".to_string(),
        work_dir.to_string_lossy().to_string(),
        "--out".to_string(),
        out_png.to_string_lossy().to_string(),
        "--mode".to_string(),
        mode.to_string(),
        "--width".to_string(),
        "512".to_string(),
        "--height".to_string(),
        "512".to_string(),
    ];

    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }

    let val = run_python_worker_json(python_exe, &args)?;
    serde_json::from_value::<PythonThumbOutput>(val)
        .map_err(|e| format!("Failed to decode PythonThumbOutput: {e}"))
}

/// M4: Read-only Blender `.blend` part & dependency indexer (`--factory-startup --disable-autoexec`).
pub fn run_python_index_blend(
    python_exe: &str,
    blend_path: &Path,
    blender_exe: Option<&str>,
) -> Result<Value, String> {
    let mut args = vec![
        "index-blend".to_string(),
        "--blend".to_string(),
        blend_path.to_string_lossy().to_string(),
    ];
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}

#[derive(Debug, Clone)]
pub struct GlbExportOptions {
    pub max_texture_size: u32,
    pub image_format: String,
    pub image_quality: u8,
    pub max_subsurf_level: i32,
}

impl Default for GlbExportOptions {
    fn default() -> Self {
        Self {
            max_texture_size: 1024,
            image_format: "WEBP".to_string(),
            image_quality: 82,
            max_subsurf_level: 1,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PythonGlbExportOutput {
    pub ok: bool,
    #[serde(default)]
    pub generator: String,
    #[serde(default)]
    pub vertex_count: u64,
    #[serde(default)]
    pub face_count: u64,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub max_texture_size: u32,
    #[serde(default)]
    pub image_format: String,
    #[serde(default)]
    pub downscaled_image_count: u64,
    pub error: Option<String>,
}

/// M6: Read-only display-only GLB preview exporter for `.blend` files (draco=false).
pub fn run_python_export_glb(
    python_exe: &str,
    blend_path: &Path,
    out_glb: &Path,
    objects: &[String],
    blender_exe: Option<&str>,
    options: &GlbExportOptions,
) -> Result<PythonGlbExportOutput, String> {
    if let Some(parent) = out_glb.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let image_format = match options.image_format.trim().to_ascii_uppercase().as_str() {
        "AUTO" | "JPEG" | "WEBP" | "NONE" => options.image_format.trim().to_ascii_uppercase(),
        _ => "WEBP".to_string(),
    };
    let mut args = vec![
        "export-glb".to_string(),
        "--blend".to_string(),
        blend_path.to_string_lossy().to_string(),
        "--out".to_string(),
        out_glb.to_string_lossy().to_string(),
        "--max-texture-size".to_string(),
        options.max_texture_size.to_string(),
        "--image-format".to_string(),
        image_format,
        "--image-quality".to_string(),
        options.image_quality.clamp(1, 100).to_string(),
        "--max-subsurf-level".to_string(),
        options.max_subsurf_level.to_string(),
    ];
    if !objects.is_empty() {
        args.push("--objects".to_string());
        args.push(objects.join(","));
    }
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    let val = run_python_worker_json(python_exe, &args)?;
    serde_json::from_value::<PythonGlbExportOutput>(val)
        .map_err(|e| format!("Failed to decode PythonGlbExportOutput: {e}"))
}

/// M4/M7: Pass-1 extract + Pass-2 independent Blender re-open verification for L2 `.blend` parts.
pub fn run_python_extract_blend_part(
    python_exe: &str,
    blend_path: &Path,
    out_blend: &Path,
    objects: &[String],
    blender_exe: Option<&str>,
) -> Result<Value, String> {
    if let Some(parent) = out_blend.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut args = vec![
        "extract-blend-part".to_string(),
        "--blend".to_string(),
        blend_path.to_string_lossy().to_string(),
        "--out".to_string(),
        out_blend.to_string_lossy().to_string(),
        "--objects".to_string(),
        objects.join(","),
    ];
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}

/// M8: Pass-1 assemble + Pass-2 independent Blender re-open & pose sanity verification for L3 `.blend` outfits.
pub fn run_python_assemble_blend(
    python_exe: &str,
    base_blend: &Path,
    part_blends: &[std::path::PathBuf],
    out_blend: &Path,
    hide_base_objects: &[String],
    blender_exe: Option<&str>,
) -> Result<Value, String> {
    if let Some(parent) = out_blend.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut args = vec![
        "assemble-blend".to_string(),
        "--base".to_string(),
        base_blend.to_string_lossy().to_string(),
    ];
    for p in part_blends {
        args.push("--part".to_string());
        args.push(p.to_string_lossy().to_string());
    }
    args.push("--out".to_string());
    args.push(out_blend.to_string_lossy().to_string());
    if !hide_base_objects.is_empty() {
        args.push("--hide-base-objects".to_string());
        args.push(hide_base_objects.join(","));
    }
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}
