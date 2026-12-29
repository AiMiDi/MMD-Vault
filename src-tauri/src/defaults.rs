use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use vault_core::AppSettings;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPaths {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vault_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_root: Option<String>,
}

fn bootstrap_disabled() -> bool {
    cfg!(test)
        || env_first_non_empty(&["MODEL_VAULT_DISABLE_BOOTSTRAP"])
            .map(|raw| matches!(raw.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false)
}

/// Returns the per-user persistent bootstrap configuration file path used by the desktop app
/// to remember user-selected local `vaultRoot` / `workspaceRoot` across restarts.
pub fn bootstrap_config_path() -> Option<PathBuf> {
    if cfg!(windows) {
        env_first_non_empty(&["LOCALAPPDATA"])
            .map(|local| PathBuf::from(local).join("MMD-Vault-Manager").join("bootstrap.json"))
            .or_else(|| {
                env_first_non_empty(&["USERPROFILE"]).map(|profile| {
                    PathBuf::from(profile)
                        .join("AppData")
                        .join("Local")
                        .join("MMD-Vault-Manager")
                        .join("bootstrap.json")
                })
            })
    } else if let Some(xdg) = env_first_non_empty(&["XDG_CONFIG_HOME"]) {
        Some(PathBuf::from(xdg).join("mmd-vault-manager").join("bootstrap.json"))
    } else {
        env_first_non_empty(&["HOME"]).map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("mmd-vault-manager")
                .join("bootstrap.json")
        })
    }
}

pub(crate) fn load_bootstrap_paths_from(path: &Path) -> Option<(Option<String>, Option<String>)> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: BootstrapPaths = serde_json::from_str(&raw).ok()?;
    let vault_root = parsed
        .vault_root
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let workspace_root = parsed
        .workspace_root
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if vault_root.is_none() && workspace_root.is_none() {
        return None;
    }
    Some((vault_root, workspace_root))
}

pub(crate) fn save_bootstrap_paths_to(path: &Path, vault_root: &str, workspace_root: &str) -> Result<(), String> {
    let vr = vault_root.trim();
    let wr = workspace_root.trim();
    if vr.is_empty() && wr.is_empty() {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("Invalid bootstrap config path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create bootstrap dir '{}': {e}", parent.display()))?;
    let payload = BootstrapPaths {
        vault_root: if vr.is_empty() { None } else { Some(vr.to_string()) },
        workspace_root: if wr.is_empty() { None } else { Some(wr.to_string()) },
    };
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("Failed to serialize bootstrap paths: {e}"))?;
    let tmp_path = parent.join(format!(".bootstrap.json.tmp-{}", Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed writing bootstrap temp file: {e}"));
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed renaming bootstrap config '{}': {e}", path.display()));
    }
    Ok(())
}

/// Reads persisted `(vault_root, workspace_root)` from `bootstrap.json` unless disabled.
pub fn load_bootstrap_paths() -> Option<(Option<String>, Option<String>)> {
    if bootstrap_disabled() {
        return None;
    }
    let path = bootstrap_config_path()?;
    load_bootstrap_paths_from(&path)
}

/// Atomically persists desktop `(vault_root, workspace_root)` to `bootstrap.json` (non-fatal).
pub fn save_bootstrap_paths(vault_root: &str, workspace_root: &str) {
    if bootstrap_disabled() {
        return;
    }
    let Some(path) = bootstrap_config_path() else {
        tracing::warn!("Could not resolve bootstrap config path; skipping persistence");
        return;
    };
    if let Err(err) = save_bootstrap_paths_to(&path, vault_root, workspace_root) {
        tracing::warn!("Failed to persist desktop bootstrap paths: {err}");
    }
}

/// Returns the per-user persistent remote session cookie store path used by the desktop app
/// to remember per-origin `mv_session` cookies across restarts.
pub fn remote_sessions_path() -> Option<PathBuf> {
    if cfg!(windows) {
        env_first_non_empty(&["LOCALAPPDATA"])
            .map(|local| {
                PathBuf::from(local)
                    .join("MMD-Vault-Manager")
                    .join("remote-sessions.json")
            })
            .or_else(|| {
                env_first_non_empty(&["USERPROFILE"]).map(|profile| {
                    PathBuf::from(profile)
                        .join("AppData")
                        .join("Local")
                        .join("MMD-Vault-Manager")
                        .join("remote-sessions.json")
                })
            })
    } else if let Some(xdg) = env_first_non_empty(&["XDG_CONFIG_HOME"]) {
        Some(
            PathBuf::from(xdg)
                .join("mmd-vault-manager")
                .join("remote-sessions.json"),
        )
    } else {
        env_first_non_empty(&["HOME"]).map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("mmd-vault-manager")
                .join("remote-sessions.json")
        })
    }
}

/// Validates a remote `mv_session` cookie value strictly to prevent header/cookie injection
/// (rejects empty, oversized, non-ASCII, control chars incl. CR/LF/TAB, whitespace, `;`, `,`, `"`, `\`).
pub(crate) fn is_valid_session_cookie_value(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 2048
        && v.bytes()
            .all(|b| (0x21..=0x7E).contains(&b) && !matches!(b, b';' | b',' | b'"' | b'\\'))
}

pub(crate) fn load_remote_sessions_from(path: &Path) -> HashMap<String, String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(&raw) else {
        return HashMap::new();
    };
    parsed
        .into_iter()
        .filter_map(|(k, v)| {
            let kt = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kt.is_empty() || !is_valid_session_cookie_value(vt) {
                None
            } else {
                Some((kt, vt.to_string()))
            }
        })
        .collect()
}

pub(crate) fn save_remote_sessions_to(
    path: &Path,
    sessions: &HashMap<String, String>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Invalid remote sessions path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create remote sessions dir '{}': {e}", parent.display()))?;
    let cleaned: std::collections::BTreeMap<String, String> = sessions
        .iter()
        .filter_map(|(k, v)| {
            let kt = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kt.is_empty() || !is_valid_session_cookie_value(vt) {
                None
            } else {
                Some((kt, vt.to_string()))
            }
        })
        .collect();
    let bytes = serde_json::to_vec_pretty(&cleaned)
        .map_err(|e| format!("Failed to serialize remote sessions: {e}"))?;
    let tmp_path = parent.join(format!(".remote-sessions.json.tmp-{}", Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed writing remote sessions temp file: {e}"));
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed renaming remote sessions file '{}': {e}",
            path.display()
        ));
    }
    Ok(())
}

/// Reads persisted per-origin remote `mv_session` cookies from `remote-sessions.json` unless disabled.
pub fn load_remote_sessions() -> HashMap<String, String> {
    if bootstrap_disabled() {
        return HashMap::new();
    }
    let Some(path) = remote_sessions_path() else {
        return HashMap::new();
    };
    load_remote_sessions_from(&path)
}

/// Atomically persists per-origin remote `mv_session` cookies to `remote-sessions.json` (non-fatal).
pub fn save_remote_sessions(sessions: &HashMap<String, String>) {
    if bootstrap_disabled() {
        return;
    }
    let Some(path) = remote_sessions_path() else {
        tracing::warn!("Could not resolve remote sessions path; skipping persistence");
        return;
    };
    if let Err(err) = save_remote_sessions_to(&path, sessions) {
        tracing::warn!("Failed to persist desktop remote sessions: {err}");
    }
}

fn default_windows_vault_root() -> Option<String> {
    env_first_non_empty(&["LOCALAPPDATA"])
        .map(|local| PathBuf::from(local).join("MMD-Vault-Manager").join(".vault"))
        .or_else(|| {
            env_first_non_empty(&["USERPROFILE"]).map(|profile| {
                PathBuf::from(profile)
                    .join("AppData")
                    .join("Local")
                    .join("MMD-Vault-Manager")
                    .join(".vault")
            })
        })
        .map(|p| p.to_string_lossy().to_string())
}

fn default_windows_workspace_root() -> Option<String> {
    env_first_non_empty(&["USERPROFILE"])
        .map(|profile| PathBuf::from(profile).join("Documents").join("MMD-Vault"))
        .map(|p| p.to_string_lossy().to_string())
}

/// Reads the first non-empty environment variable from `names`.
pub fn env_first_non_empty(names: &[&str]) -> Option<String> {
    for name in names {
        if let Ok(val) = std::env::var(name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Auto-seeds default paths discovered on this machine (verified by workspace-discovery.md)
/// or headless Linux/ARM64 Docker container defaults, respecting environment overrides.
pub fn discover_default_settings(
    vault_root_override: Option<&Path>,
    workspace_root_override: Option<&Path>,
) -> AppSettings {
    let allow_bootstrap =
        !Path::new("/.dockerenv").exists() && !(cfg!(unix) && Path::new("/data").is_dir());
    let (boot_vault, boot_workspace) =
        if allow_bootstrap && (vault_root_override.is_none() || workspace_root_override.is_none()) {
            load_bootstrap_paths().unwrap_or((None, None))
        } else {
            (None, None)
        };

    let workspace_root = workspace_root_override
        .map(|p| p.to_string_lossy().to_string())
        .or_else(|| env_first_non_empty(&["MODEL_VAULT_WORKSPACE_ROOT", "MODEL_VAULT_WORKSPACE"]))
        .or(boot_workspace)
        .unwrap_or_else(|| {
            if cfg!(windows) && Path::new(r"F:\blender").is_dir() {
                r"F:\blender".to_string()
            } else if Path::new("/data/models").is_dir() {
                "/data/models".to_string()
            } else if cfg!(windows) {
                default_windows_workspace_root().unwrap_or_else(|| {
                    std::env::current_dir()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_else(|_| ".".to_string())
                })
            } else {
                std::env::current_dir()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| ".".to_string())
            }
        });

    let vault_root = vault_root_override
        .map(|p| p.to_string_lossy().to_string())
        .or_else(|| env_first_non_empty(&["MODEL_VAULT_VAULT_ROOT", "MODEL_VAULT_ROOT"]))
        .or(boot_vault)
        .unwrap_or_else(|| {
            if cfg!(windows) && Path::new(r"F:\blender\model-manager").is_dir() {
                r"F:\blender\model-manager\.vault".to_string()
            } else if Path::new("/data").is_dir() {
                "/data/vault".to_string()
            } else if cfg!(windows) {
                default_windows_vault_root().unwrap_or_else(|| {
                    std::env::temp_dir()
                        .join("MMD-Vault-Manager")
                        .join(".vault")
                        .to_string_lossy()
                        .to_string()
                })
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(".vault")
                    .to_string_lossy()
                    .to_string()
            }
        });

    let blender_path = if cfg!(windows) {
        first_existing(&[
            r"E:\Program Files\Blender Foundation\Blender 5.3\blender.exe",
            r"C:\Program Files\Blender Foundation\Blender 5.3\blender.exe",
            r"C:\Program Files\Blender Foundation\Blender 4.3\blender.exe",
            r"C:\Program Files\Blender Foundation\Blender 4.2\blender.exe",
        ])
    } else {
        first_existing(&["/usr/bin/blender", "/usr/local/bin/blender"])
    };

    let pmx_editor_path = if cfg!(windows) {
        first_existing(&[
            r"E:\Program Files\PmxEditor\PmxEditor_x64.exe",
            r"C:\Program Files\PmxEditor\PmxEditor_x64.exe",
            r"E:\PmxEditor\PmxEditor_x64.exe",
        ])
    } else {
        String::new()
    };

    let md_path = if cfg!(windows) {
        first_existing(&[
            r"E:\Program Files\Marvelous Designer Personal\MarvelousDesigner_Personal.exe",
            r"C:\Program Files\Marvelous Designer Personal\MarvelousDesigner_Personal.exe",
        ])
    } else {
        String::new()
    };

    let python_path = env_first_non_empty(&["MODEL_VAULT_PYTHON_PATH"]).unwrap_or_else(|| {
        if cfg!(windows) {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Ok(profile) = std::env::var("USERPROFILE") {
                let p = PathBuf::from(&profile);
                candidates.push(p.join("miniconda3").join("python.exe"));
                candidates.push(p.join("anaconda3").join("python.exe"));
            }
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                let p = PathBuf::from(&local_app).join("Programs").join("Python");
                candidates.push(p.join("Python313").join("python.exe"));
                candidates.push(p.join("Python312").join("python.exe"));
                candidates.push(p.join("Python311").join("python.exe"));
            }
            candidates
                .into_iter()
                .find(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "python".to_string())
        } else {
            let found = first_existing(&["/usr/bin/python3", "/usr/local/bin/python3"]);
            if found.is_empty() {
                "python3".to_string()
            } else {
                found
            }
        }
    });

    AppSettings {
        workspace_root,
        vault_root,
        blender_path,
        pmx_editor_path,
        md_path,
        python_path,
        auto_safety_backup: true,
        auto_generate_thumbnails: true,
        remote_vault_url: env_first_non_empty(&["MODEL_VAULT_REMOTE_URL"]).unwrap_or_default(),
        remote_api_token: env_first_non_empty(&["MODEL_VAULT_REMOTE_TOKEN"]).unwrap_or_default(),
        auto_push_to_nas: false,
        extra: Default::default(),
    }
}

/// Resolves the optional static frontend directory from CLI flag or `MODEL_VAULT_STATIC_DIR`.
pub fn resolve_static_dir(cli_override: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = cli_override {
        return Some(p);
    }
    if let Some(env_val) = env_first_non_empty(&["MODEL_VAULT_STATIC_DIR"]) {
        return Some(PathBuf::from(env_val));
    }
    let container_dist = PathBuf::from("/app/dist");
    if container_dist.join("index.html").is_file() {
        return Some(container_dist);
    }
    None
}

/// Resolves the optional API bearer/header token from CLI or `MODEL_VAULT_API_TOKEN`.
pub fn resolve_api_token() -> Option<String> {
    env_first_non_empty(&["MODEL_VAULT_API_TOKEN"])
}

/// Resolves an explicit `MODEL_VAULT_AUTH_ENABLED` override (`true`/`1`/`yes` or `false`/`0`/`no`).
pub fn resolve_auth_enabled_override() -> Option<bool> {
    let raw = env_first_non_empty(&["MODEL_VAULT_AUTH_ENABLED"])?;
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Resolves whether direct private LAN requests (without reverse-proxy headers) may bypass login.
/// Defaults to `true` so home LAN access works seamlessly while external / reverse-proxied traffic
/// always requires authentication.
pub fn resolve_allow_lan_bypass() -> bool {
    let Some(raw) = env_first_non_empty(&["MODEL_VAULT_ALLOW_LAN_BYPASS"]) else {
        return true;
    };
    !matches!(
        raw.to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// Resolves optional bootstrap/reset admin credentials from environment variables:
/// `MODEL_VAULT_AUTH_USER` (defaults to `"admin"`) and `MODEL_VAULT_AUTH_PASSWORD`.
pub fn resolve_bootstrap_auth_credentials() -> Option<(String, String)> {
    let password = env_first_non_empty(&["MODEL_VAULT_AUTH_PASSWORD"])?;
    let username =
        env_first_non_empty(&["MODEL_VAULT_AUTH_USER"]).unwrap_or_else(|| "admin".to_string());
    Some((username, password))
}

/// Resolves optional edge-mirror node display name from `MODEL_VAULT_NODE_NAME`.
pub fn resolve_node_name() -> Option<String> {
    env_first_non_empty(&["MODEL_VAULT_NODE_NAME"])
}

/// Resolves optional edge-mirror remote URL from `MODEL_VAULT_MIRROR_REMOTE_URL`.
pub fn resolve_mirror_remote_url() -> Option<String> {
    env_first_non_empty(&["MODEL_VAULT_MIRROR_REMOTE_URL"])
}

/// Resolves optional edge-mirror remote token from `MODEL_VAULT_MIRROR_REMOTE_TOKEN`.
pub fn resolve_mirror_remote_token() -> Option<String> {
    env_first_non_empty(&["MODEL_VAULT_MIRROR_REMOTE_TOKEN"])
}

/// Resolves optional edge-mirror scheduled sync interval (minutes) from `MODEL_VAULT_MIRROR_SYNC_INTERVAL_MINS`.
pub fn resolve_mirror_sync_interval_mins() -> Option<u32> {
    env_first_non_empty(&["MODEL_VAULT_MIRROR_SYNC_INTERVAL_MINS"])
        .and_then(|s| s.parse::<u32>().ok())
}

/// Locates the `python` sidecar package directory (`python/model_vault_worker`) relative to env/CWD/exe.
pub fn discover_python_worker_dir() -> Option<PathBuf> {
    if let Some(env_dir) = env_first_non_empty(&["MODEL_VAULT_PYTHON_DIR"]) {
        let p = PathBuf::from(env_dir);
        if p.join("model_vault_worker").is_dir() {
            return Some(p);
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("python"));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.join("python"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(5) {
            candidates.push(ancestor.join("python"));
        }
    }
    candidates.push(PathBuf::from("/app/python"));
    if cfg!(windows) {
        candidates.push(PathBuf::from(r"F:\blender\model-manager\python"));
    }

    for c in candidates {
        if c.join("model_vault_worker").is_dir() {
            return Some(c);
        }
    }
    None
}

fn first_existing(paths: &[&str]) -> String {
    for p in paths {
        if Path::new(p).is_file() {
            return (*p).to_string();
        }
    }
    String::new()
}
