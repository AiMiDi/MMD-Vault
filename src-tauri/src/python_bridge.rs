use crate::defaults::discover_python_worker_dir;
use serde::{Deserialize, Serialize};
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
    slot_rules_json: Option<&Path>,
) -> Result<Value, String> {
    let mut args = vec![
        "index-blend".to_string(),
        "--blend".to_string(),
        blend_path.to_string_lossy().to_string(),
    ];
    if let Some(rules_path) = slot_rules_json {
        args.push("--slot-rules-json".to_string());
        args.push(rules_path.to_string_lossy().to_string());
    }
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlendExtractPhysicsSummary {
    #[serde(default)]
    pub extracted_physics_helper_count: u64,
    #[serde(default)]
    pub extracted_physics_helpers: Vec<String>,
}

pub fn parse_extract_physics_summary(val: &Value) -> BlendExtractPhysicsSummary {
    let helpers = val
        .get("extractedPhysicsHelpers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let count = val
        .get("extractedPhysicsHelperCount")
        .and_then(Value::as_u64)
        .unwrap_or(helpers.len() as u64);
    BlendExtractPhysicsSummary {
        extracted_physics_helper_count: count,
        extracted_physics_helpers: helpers,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlendAssemblePruneSummary {
    #[serde(default)]
    pub pruned_bone_count: u64,
    #[serde(default)]
    pub pruned_bone_names: Vec<String>,
    #[serde(default)]
    pub pruned_physics_helper_count: u64,
    #[serde(default)]
    pub pruned_physics_helper_names: Vec<String>,
}

pub fn parse_assemble_prune_summary(val: &Value) -> BlendAssemblePruneSummary {
    let pruned_bone_names = val
        .get("prunedBoneNames")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pruned_bone_count = val
        .get("prunedBoneCount")
        .and_then(Value::as_u64)
        .unwrap_or(pruned_bone_names.len() as u64);
    let pruned_physics_helper_names = val
        .get("prunedPhysicsHelperNames")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pruned_physics_helper_count = val
        .get("prunedPhysicsHelperCount")
        .and_then(Value::as_u64)
        .unwrap_or(pruned_physics_helper_names.len() as u64);
    BlendAssemblePruneSummary {
        pruned_bone_count,
        pruned_bone_names,
        pruned_physics_helper_count,
        pruned_physics_helper_names,
    }
}

/// M4/M7: Pass-1 extract + Pass-2 independent Blender re-open verification for L2 `.blend` parts.
/// Physics helpers are included by default; `--no-physics-helpers` is passed only when
/// `include_physics_helpers` is explicitly `false`.
pub fn run_python_extract_blend_part(
    python_exe: &str,
    blend_path: &Path,
    out_blend: &Path,
    objects: &[String],
    blender_exe: Option<&str>,
) -> Result<Value, String> {
    run_python_extract_blend_part_with_options(
        python_exe,
        blend_path,
        out_blend,
        objects,
        blender_exe,
        true,
    )
}

pub fn run_python_extract_blend_part_with_options(
    python_exe: &str,
    blend_path: &Path,
    out_blend: &Path,
    objects: &[String],
    blender_exe: Option<&str>,
    include_physics_helpers: bool,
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
    if !include_physics_helpers {
        args.push("--no-physics-helpers".to_string());
    }
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}

/// M8: Pass-1 assemble + Pass-2 independent Blender re-open & pose sanity verification for L3 `.blend` outfits.
#[allow(clippy::too_many_arguments)]
pub fn run_python_assemble_blend(
    python_exe: &str,
    base_blend: &Path,
    part_blends: &[std::path::PathBuf],
    out_blend: &Path,
    hide_base_objects: &[String],
    blender_exe: Option<&str>,
    recipe_json: Option<&Path>,
    hooks_dir: Option<&Path>,
    armature_merge_policy: Option<&str>,
    preserve_physics_helpers: bool,
    prune_unused_bones: bool,
    prune_orphan_physics_helpers: Option<bool>,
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
    if let Some(rp) = recipe_json {
        args.push("--recipe-json".to_string());
        args.push(rp.to_string_lossy().to_string());
    }
    if let Some(hd) = hooks_dir {
        args.push("--hooks-dir".to_string());
        args.push(hd.to_string_lossy().to_string());
    }
    if let Some(policy) = armature_merge_policy
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--armature-merge-policy".to_string());
        args.push(policy.to_string());
    }
    if preserve_physics_helpers {
        args.push("--preserve-physics-helpers".to_string());
    }
    if prune_unused_bones {
        args.push("--prune-unused-bones".to_string());
    }
    match prune_orphan_physics_helpers {
        Some(true) => args.push("--prune-orphan-physics".to_string()),
        Some(false) => args.push("--no-prune-orphan-physics".to_string()),
        None => {}
    }
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}

#[derive(Debug, Clone, Default)]
pub struct BlendVerifyOptions {
    pub expect_objects: Vec<String>,
    pub pose_bones: Vec<String>,
    pub recipe_json: Option<std::path::PathBuf>,
    pub hooks_dir: Option<std::path::PathBuf>,
    pub reference_blend: Option<std::path::PathBuf>,
    pub max_vertex_delta: Option<f64>,
    pub check_drivers: bool,
    pub check_shape_keys: bool,
    pub no_pose_check: bool,
}

/// Pass-2 standalone Blender `.blend` consistency verification (`verify-assembly`).
pub fn run_python_verify_assembly(
    python_exe: &str,
    blend_path: &Path,
    options: &BlendVerifyOptions,
    blender_exe: Option<&str>,
) -> Result<Value, String> {
    let mut args = vec![
        "verify-assembly".to_string(),
        "--blend".to_string(),
        blend_path.to_string_lossy().to_string(),
    ];
    if !options.expect_objects.is_empty() {
        args.push("--expect-objects".to_string());
        args.push(options.expect_objects.join(","));
    }
    if !options.pose_bones.is_empty() {
        args.push("--pose-bones".to_string());
        args.push(options.pose_bones.join(","));
    }
    if options.no_pose_check {
        args.push("--no-pose-check".to_string());
    }
    if let Some(ref rp) = options.recipe_json {
        args.push("--recipe-json".to_string());
        args.push(rp.to_string_lossy().to_string());
    }
    if let Some(ref hd) = options.hooks_dir {
        args.push("--hooks-dir".to_string());
        args.push(hd.to_string_lossy().to_string());
    }
    if let Some(ref ref_b) = options.reference_blend {
        args.push("--reference-blend".to_string());
        args.push(ref_b.to_string_lossy().to_string());
    }
    if let Some(tol) = options.max_vertex_delta {
        args.push("--max-vertex-delta".to_string());
        args.push(tol.to_string());
    }
    if !options.check_drivers {
        args.push("--no-check-drivers".to_string());
    }
    if !options.check_shape_keys {
        args.push("--no-check-shape-keys".to_string());
    }
    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--blender-exe".to_string());
        args.push(b.to_string());
    }
    run_python_worker_json(python_exe, &args)
}

/// Parses a `verify-assembly` JSON payload (or `assemble-blend`'s embedded `verification` object)
/// into `vault_core::AssemblyConsistencyReport`.
pub fn parse_consistency_report(
    val: &Value,
    default_blend_path: &Path,
) -> Option<vault_core::AssemblyConsistencyReport> {
    let obj = val.as_object()?;
    let mut normalized = obj.clone();

    if !normalized.contains_key("meshes") {
        if let Some(ms) = normalized.get("meshStats").cloned() {
            normalized.insert("meshes".to_string(), ms);
        }
    }
    if !normalized.contains_key("blendPath") {
        normalized.insert(
            "blendPath".to_string(),
            Value::String(default_blend_path.to_string_lossy().to_string()),
        );
    }
    if !normalized.contains_key("engine") {
        normalized.insert(
            "engine".to_string(),
            Value::String("blender-consistency-v1".to_string()),
        );
    }
    if !normalized.contains_key("passed") {
        let passed = normalized
            .get("ok")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        normalized.insert("passed".to_string(), Value::Bool(passed));
    }
    if !normalized.contains_key("schemaVersion") {
        normalized.insert("schemaVersion".to_string(), Value::from(1u32));
    }
    if normalized
        .get("referenceParity")
        .is_some_and(Value::is_null)
    {
        normalized.remove("referenceParity");
    }

    serde_json::from_value::<vault_core::AssemblyConsistencyReport>(Value::Object(normalized)).ok()
}
