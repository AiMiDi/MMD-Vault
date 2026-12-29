use model_manager_lib::defaults::{
    resolve_api_token, resolve_auth_enabled_override, resolve_bootstrap_auth_credentials,
    resolve_mirror_remote_token, resolve_mirror_remote_url, resolve_mirror_sync_interval_mins,
    resolve_node_name, resolve_static_dir,
};
use model_manager_lib::http_server::{serve_http_api, DEFAULT_API_HOST, DEFAULT_API_PORT};
use model_manager_lib::service::AppState;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    model_manager_lib::init_tracing();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "vault-server — Standalone / ARM64 NAS Headless Model Manager HTTP API\n\n\
             USAGE:\n  vault-server [OPTIONS]\n\n\
             OPTIONS:\n  \
               --host <HOST>             Bind host (default: 127.0.0.1 or MODEL_VAULT_HOST)\n  \
               --port <PORT>             Bind port (default: 17420 or MODEL_VAULT_PORT)\n  \
               --vault-root <DIR>        CAS & SQLite vault root (or MODEL_VAULT_VAULT_ROOT / MODEL_VAULT_ROOT)\n  \
               --workspace-root <DIR>    3D workspace directory (or MODEL_VAULT_WORKSPACE_ROOT / MODEL_VAULT_WORKSPACE)\n  \
               --static-dir <DIR>        Optional built frontend dist dir (or MODEL_VAULT_STATIC_DIR)\n  \
               --api-token <TOKEN>       Optional auth token (or MODEL_VAULT_API_TOKEN)\n  \
               --node-name <NAME>        Optional node name for edge mirror (or MODEL_VAULT_NODE_NAME)\n  \
               --mirror-remote-url <URL> Optional remote primary URL (or MODEL_VAULT_MIRROR_REMOTE_URL)\n  \
               --mirror-remote-token <T> Optional remote mirror token (or MODEL_VAULT_MIRROR_REMOTE_TOKEN)\n  \
               --mirror-sync-interval-mins <N> Optional scheduled sync interval minutes (or MODEL_VAULT_MIRROR_SYNC_INTERVAL_MINS)\n"
        );
        return;
    }

    let host = parse_flag(&args, "--host")
        .or_else(|| {
            std::env::var("MODEL_VAULT_HOST")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| DEFAULT_API_HOST.to_string());
    let port = parse_flag(&args, "--port")
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| {
            std::env::var("MODEL_VAULT_PORT")
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
        })
        .unwrap_or(DEFAULT_API_PORT);
    let vault_root = parse_flag(&args, "--vault-root").map(PathBuf::from);
    let workspace_root = parse_flag(&args, "--workspace-root").map(PathBuf::from);
    let static_dir = resolve_static_dir(parse_flag(&args, "--static-dir").map(PathBuf::from));
    let api_token = parse_flag(&args, "--api-token").or_else(resolve_api_token);
    let node_name = parse_flag(&args, "--node-name").or_else(resolve_node_name);
    let mirror_remote_url =
        parse_flag(&args, "--mirror-remote-url").or_else(resolve_mirror_remote_url);
    let mirror_remote_token =
        parse_flag(&args, "--mirror-remote-token").or_else(resolve_mirror_remote_token);
    let mirror_sync_interval_mins = parse_flag(&args, "--mirror-sync-interval-mins")
        .and_then(|s| s.parse::<u32>().ok())
        .or_else(resolve_mirror_sync_interval_mins);
    let mode = if Path::new("/.dockerenv").exists() {
        "docker"
    } else {
        "server"
    };
    let enforce_auth = resolve_auth_enabled_override().unwrap_or(mode == "docker");
    let bootstrap_admin = resolve_bootstrap_auth_credentials();

    let state = match AppState::initialize_with_auth_options(
        vault_root.as_deref(),
        workspace_root.as_deref(),
        api_token,
        mode,
        enforce_auth,
        bootstrap_admin,
    ) {
        Ok(s) => Arc::new(s),
        Err(err) => {
            eprintln!("Failed to initialize vault server: {err}");
            std::process::exit(1);
        }
    };

    if node_name.is_some()
        || mirror_remote_url.is_some()
        || mirror_remote_token.is_some()
        || mirror_sync_interval_mins.is_some()
    {
        if let Err(err) = state.apply_startup_mirror_overrides(
            node_name,
            mirror_remote_url,
            mirror_remote_token,
            mirror_sync_interval_mins,
        ) {
            tracing::warn!("Failed to apply startup mirror overrides: {}", err.message);
        }
    }

    if let Ok(settings) = state.get_settings() {
        let auth_status = state.get_auth_status(None, None, false).ok();
        tracing::info!(
            "Vault initialized | mode={} | auth_required={} | lan_bypass_enabled={} | needs_setup={} | env_api_token={} | vault_root={} | workspace_root={} | static_dir={:?}",
            mode,
            auth_status.as_ref().map(|a| a.auth_required).unwrap_or(enforce_auth),
            model_manager_lib::defaults::resolve_allow_lan_bypass(),
            auth_status.as_ref().map(|a| a.needs_setup).unwrap_or(false),
            state.api_token().is_some(),
            settings.vault_root,
            settings.workspace_root,
            static_dir
        );
    }

    if let Err(err) = serve_http_api(state, &host, port, static_dir).await {
        eprintln!("vault-server error: {err}");
        std::process::exit(1);
    }
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned();
        }
        if let Some(rest) = arg.strip_prefix(&format!("{flag}=")) {
            return Some(rest.to_string());
        }
    }
    None
}
