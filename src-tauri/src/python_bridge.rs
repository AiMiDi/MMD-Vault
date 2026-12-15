use crate::defaults::discover_python_worker_dir;
use serde::Deserialize;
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

pub fn run_python_thumbnail(
    python_exe: &str,
    work_dir: &Path,
    out_png: &Path,
    blender_exe: Option<&str>,
    mode: &str,
) -> Result<PythonThumbOutput, String> {
    let py_dir = discover_python_worker_dir()
        .ok_or_else(|| "Python sidecar directory `python/model_vault_worker` not found".to_string())?;

    if let Some(parent) = out_png.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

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
        .args([
            "-m",
            "model_vault_worker",
            "thumb",
            "--work-dir",
            &work_dir.to_string_lossy(),
            "--out",
            &out_png.to_string_lossy(),
            "--mode",
            mode,
            "--width",
            "512",
            "--height",
            "512",
        ]);

    if let Some(b) = blender_exe.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["--blender-exe", b]);
    }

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

    // Parse last JSON line in case anything noisy printed earlier
    let json_line = stdout
        .lines()
        .rev()
        .find(|line| line.trim().starts_with('{'))
        .unwrap_or(&stdout);

    serde_json::from_str::<PythonThumbOutput>(json_line).map_err(|e| {
        format!(
            "Failed to parse Python worker JSON ({e}): stdout={stdout}, stderr={stderr}"
        )
    })
}
