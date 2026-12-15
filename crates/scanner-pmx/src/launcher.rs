use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::error::{Result, ScannerPmxError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExternalApp {
    Blender,
    PmxEditor,
    MarvelousDesigner,
    Explorer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub app: ExternalApp,
    pub launched: bool,
    pub command_summary: String,
    pub pid: Option<u32>,
}

/// Launches Blender, PmxEditor, Marvelous Designer, or Windows Explorer cleanly on Windows
/// with full Unicode / CJK path support.
pub fn launch_external(
    app: ExternalApp,
    exe_path: Option<&Path>,
    file_path: &Path,
) -> Result<LaunchResult> {
    if !file_path.exists() {
        return Err(ScannerPmxError::NotFound(file_path.to_path_buf()));
    }

    match app {
        ExternalApp::Explorer => launch_explorer(file_path),
        ExternalApp::Blender | ExternalApp::PmxEditor | ExternalApp::MarvelousDesigner => {
            let exe = exe_path.ok_or_else(|| {
                ScannerPmxError::Launch(format!(
                    "Executable path is not configured for {:?}",
                    app
                ))
            })?;
            if !exe.exists() {
                return Err(ScannerPmxError::Launch(format!(
                    "Configured executable for {:?} does not exist: {}",
                    app,
                    exe.display()
                )));
            }
            launch_gui_app(app, exe, file_path)
        }
    }
}

fn normalize_windows_path_string(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    // Strip extended-length \\?\ prefix which explorer.exe does not accept cleanly
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn launch_explorer(target: &Path) -> Result<LaunchResult> {
    let win_path = normalize_windows_path_string(target);
    let mut cmd = Command::new("explorer.exe");

    let summary = if target.is_dir() {
        cmd.arg(&win_path);
        format!("explorer.exe \"{}\"", win_path)
    } else {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(format!("/select,\"{}\"", win_path));
        }
        #[cfg(not(windows))]
        {
            cmd.arg(format!("/select,{}", win_path));
        }
        format!("explorer.exe /select,\"{}\"", win_path)
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let child = cmd
        .spawn()
        .map_err(|e| ScannerPmxError::Launch(format!("Failed to launch explorer.exe: {e}")))?;

    Ok(LaunchResult {
        app: ExternalApp::Explorer,
        launched: true,
        command_summary: summary,
        pid: Some(child.id()),
    })
}

fn launch_gui_app(app: ExternalApp, exe_path: &Path, file_path: &Path) -> Result<LaunchResult> {
    let exe_str = normalize_windows_path_string(exe_path);
    let file_str = normalize_windows_path_string(file_path);

    let mut cmd = Command::new(exe_path);
    cmd.arg(&file_str);

    if let Some(exe_dir) = exe_path.parent() {
        if exe_dir.exists() {
            cmd.current_dir(exe_dir);
        }
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let child = cmd.spawn().map_err(|e| {
        ScannerPmxError::Launch(format!(
            "Failed to launch {:?} ({}): {e}",
            app,
            exe_path.display()
        ))
    })?;

    Ok(LaunchResult {
        app,
        launched: true,
        command_summary: format!("\"{}\" \"{}\"", exe_str, file_str),
        pid: Some(child.id()),
    })
}

/// Utility helper for tests and callers to preview the command that would be constructed.
pub fn build_explorer_target_arg(target: &Path) -> (PathBuf, String) {
    let win_path = normalize_windows_path_string(target);
    let arg = if target.is_dir() {
        format!("\"{}\"", win_path)
    } else {
        format!("/select,\"{}\"", win_path)
    };
    (PathBuf::from("explorer.exe"), arg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_cjk_windows_paths_for_explorer() {
        let dir = tempfile::tempdir().unwrap();
        let cjk_dir = dir.path().join("安克雷奇_睡衣");
        std::fs::create_dir_all(&cjk_dir).unwrap();
        let pmx_file = cjk_dir.join("安克雷奇 睡衣.pmx");
        std::fs::write(&pmx_file, b"test").unwrap();

        let (exe, arg_file) = build_explorer_target_arg(&pmx_file);
        assert_eq!(exe, PathBuf::from("explorer.exe"));
        assert!(arg_file.starts_with("/select,\""));
        assert!(arg_file.contains("安克雷奇_睡衣\\安克雷奇 睡衣.pmx"));

        let (_, arg_dir) = build_explorer_target_arg(&cjk_dir);
        assert!(!arg_dir.starts_with("/select,"));
        assert!(arg_dir.contains("安克雷奇_睡衣"));
    }

    #[test]
    fn rejects_missing_file_and_missing_exe() {
        let missing = Path::new(r"f:\blender\model-manager\__nonexistent_file_12345.pmx");
        let err = launch_external(ExternalApp::Explorer, None, missing).unwrap_err();
        assert!(matches!(err, ScannerPmxError::NotFound(_)));

        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("sample.blend");
        std::fs::write(&f, b"BLENDER").unwrap();
        let err2 = launch_external(ExternalApp::Blender, None, &f).unwrap_err();
        assert!(matches!(err2, ScannerPmxError::Launch(_)));
    }
}
