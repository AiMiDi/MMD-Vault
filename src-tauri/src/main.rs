#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use model_manager_lib::defaults::{resolve_api_token, resolve_static_dir};
use model_manager_lib::http_server::{serve_http_api, DEFAULT_API_HOST, DEFAULT_API_PORT};
use model_manager_lib::service::AppState;
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--print-build-info") {
        let defaults = model_manager_lib::defaults::discover_default_settings(None, None);
        println!(
            "version={} embeddedFrontend={} workspaceRoot={} vaultRoot={}",
            env!("CARGO_PKG_VERSION"),
            cfg!(not(dev)),
            defaults.workspace_root,
            defaults.vault_root
        );
        return;
    }
    let headless = args.iter().any(|a| a == "--headless");
    let vault_root = parse_flag(&args, "--vault-root").map(PathBuf::from);
    let workspace_root = parse_flag(&args, "--workspace-root").map(PathBuf::from);
    let static_dir = resolve_static_dir(parse_flag(&args, "--static-dir").map(PathBuf::from));
    let host = parse_flag(&args, "--host")
        .or_else(|| std::env::var("MODEL_VAULT_HOST").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| DEFAULT_API_HOST.to_string());
    let port = parse_flag(&args, "--port")
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| {
            std::env::var("MODEL_VAULT_PORT")
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
        })
        .unwrap_or(DEFAULT_API_PORT);

    if headless {
        model_manager_lib::init_tracing();
        let state = Arc::new(
            AppState::initialize_with_options(
                vault_root.as_deref(),
                workspace_root.as_deref(),
                resolve_api_token(),
                "server",
            )
            .expect("Failed to initialize AppState"),
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime");
        rt.block_on(async move {
            if let Err(err) = serve_http_api(state, &host, port, static_dir).await {
                eprintln!("Server error: {err}");
                std::process::exit(1);
            }
        });
    } else {
        model_manager_lib::run_tauri_desktop(vault_root, workspace_root);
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
