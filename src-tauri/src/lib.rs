pub mod api_types;
pub mod auth_http;
pub mod defaults;
pub mod desktop_updater;
pub mod http_server;
pub mod image_meta;
pub mod mcp_http;
pub mod python_bridge;
pub mod security;
pub mod service;
pub mod sync_client;
pub mod transfer_telemetry;
pub mod v2_airef;
pub mod v2_assemblies;
pub mod v2_branch_compose;
pub mod v2_downloads;
pub mod v2_jobs;
pub mod v2_m4l;
pub mod v2_media;
pub mod v2_mirror;
pub mod v2_nettest;
pub mod v2_parts;
pub mod v2_preview3d;
pub mod v2_projects;
pub mod v2_references;
pub mod v2_releases;
pub mod v2_skills;
pub mod v2_streaming;
pub mod v2_tools;
pub mod v2_workspace_service;

#[cfg(feature = "desktop")]
pub mod tauri_commands;

use crate::http_server::{DEFAULT_API_HOST, DEFAULT_API_PORT};

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

pub fn resolve_api_host_port() -> (String, u16) {
    let host = std::env::var("MODEL_VAULT_HOST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API_HOST.to_string());
    let port = std::env::var("MODEL_VAULT_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(DEFAULT_API_PORT);
    (host, port)
}

/// Runs the Tauri v2 desktop application alongside the embedded Axum HTTP API on 127.0.0.1:17420.
#[cfg(feature = "desktop")]
pub fn run_tauri_desktop(
    vault_root_override: Option<std::path::PathBuf>,
    workspace_root_override: Option<std::path::PathBuf>,
) {
    use crate::defaults::resolve_api_token;
    use crate::http_server::{bind_http_listener, serve_http_on_listener};
    use crate::service::AppState;
    use std::sync::Arc;

    init_tracing();
    tracing::info!(
        "Starting Model Manager desktop app | embedded_frontend={}",
        cfg!(not(dev))
    );

    let state = Arc::new(
        AppState::initialize_with_options(
            vault_root_override.as_deref(),
            workspace_root_override.as_deref(),
            resolve_api_token(),
            "desktop",
        )
        .expect("Failed to initialize Model Manager AppState"),
    );

    let (host, port) = resolve_api_host_port();
    let ready_host = host.clone();
    let http_state = Arc::clone(&state);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u16, String>>(1);

    // Spawn embedded Axum HTTP server on a background Tokio thread (serves dev UI, raw files, blobs & MCP)
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime for embedded HTTP API");
        rt.block_on(async move {
            match bind_http_listener(&host, port, true).await {
                Ok((listener, actual_port)) => {
                    http_state.set_actual_http_port(actual_port);
                    if actual_port != port {
                        tracing::warn!(
                            "Desktop embedded HTTP API switched from {host}:{port} to {host}:{actual_port}"
                        );
                    }
                    let _ = ready_tx.send(Ok(actual_port));
                    if let Err(err) = serve_http_on_listener(listener, http_state, None).await {
                        tracing::error!("Embedded HTTP API failed: {err}");
                    }
                }
                Err(err) => {
                    tracing::error!("Embedded HTTP API failed to bind: {err}");
                    let _ = ready_tx.send(Err(err));
                }
            }
        });
    });

    match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(actual_port)) => {
            tracing::info!("Desktop embedded HTTP API ready on {ready_host}:{actual_port}");
        }
        Ok(Err(err)) => {
            tracing::error!("Desktop embedded HTTP API bind failed: {err}");
        }
        Err(err) => {
            tracing::error!("Timed out waiting for desktop embedded HTTP API startup: {err}");
        }
    }

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            tauri_commands::get_library_tree,
            tauri_commands::scan_workspace,
            tauri_commands::get_variant_detail,
            tauri_commands::create_version,
            tauri_commands::restore_version,
            tauri_commands::set_version_release,
            tauri_commands::compare_versions,
            tauri_commands::get_version_textures,
            tauri_commands::import_savepoints,
            tauri_commands::launch_external_app,
            tauri_commands::export_release_package,
            tauri_commands::get_settings,
            tauri_commands::update_settings,
            tauri_commands::verify_vault,
            tauri_commands::generate_thumbnails,
            tauri_commands::test_nas_connection,
            tauri_commands::run_nas_speedtest_v2,
            tauri_commands::push_version_to_nas,
            tauri_commands::start_push_version_to_nas,
            tauri_commands::pull_version_from_nas,
            tauri_commands::update_variant,
            tauri_commands::delete_variant,
            tauri_commands::prune_empty_variants,
            tauri_commands::get_capabilities_v2,
            tauri_commands::list_assets_v2,
            tauri_commands::get_asset_v2,
            tauri_commands::get_asset_graph,
            tauri_commands::get_asset_graph_v2,
            tauri_commands::create_ref_v2,
            tauri_commands::delete_ref_v2,
            tauri_commands::create_commit_v2,
            tauri_commands::preview_merge_v2,
            tauri_commands::commit_merge_v2,
            tauri_commands::get_commit_manifest_v2,
            tauri_commands::create_download_plan_v2,
            tauri_commands::execute_download_v2,
            tauri_commands::create_restore_plan_v2,
            tauri_commands::execute_restore_v2,
            tauri_commands::list_workspaces_v2,
            tauri_commands::bind_or_fetch_workspace_v2,
            tauri_commands::get_workspace_status_v2,
            tauri_commands::refresh_workspace_v2,
            tauri_commands::plan_workspace_action_v2,
            tauri_commands::apply_workspace_plan_v2,
            tauri_commands::submit_workspace_changes_v2,
            tauri_commands::sync_workspace_outbox_v2,
            tauri_commands::list_shelves_v2,
            tauri_commands::create_shelf_v2,
            tauri_commands::apply_shelf_v2,
            tauri_commands::get_storage_stats_v2,
            tauri_commands::estimate_storage_v2,
            tauri_commands::gc_vault_v2,
            tauri_commands::delete_versions_v2,
            tauri_commands::resolve_ai_ref_v2,
            tauri_commands::preview_compatibility_v2,
            tauri_commands::get_file_analysis_v2,
            tauri_commands::get_part_slots_v2,
            tauri_commands::save_part_slots_v2,
            tauri_commands::verify_commit_assembly_v2,
            tauri_commands::index_parts_v2,
            tauri_commands::search_parts_v2,
            tauri_commands::update_part_binding_v2,
            tauri_commands::extract_part_v2,
            tauri_commands::get_media_tracks_v2,
            tauri_commands::preview_audio_pairings_v2,
            tauri_commands::save_media_tracks_v2,
            tauri_commands::get_audio_info_v2,
            tauri_commands::get_preview_3d_v2,
            tauri_commands::get_commit_preview_sources_v2,
            tauri_commands::generate_commit_preview_glb_v2,
            tauri_commands::resolve_assembly_v2,
            tauri_commands::save_assembly_v2,
            tauri_commands::build_assembly_v2,
            tauri_commands::create_adaptation_v2,
            tauri_commands::list_jobs_v2,
            tauri_commands::get_job_v2,
            tauri_commands::cancel_job_v2,
            tauri_commands::list_saved_assemblies_v2,
            tauri_commands::list_branch_compositions_v2,
            tauri_commands::upsert_branch_composition_v2,
            tauri_commands::delete_branch_composition_v2,
            tauri_commands::preview_branch_sync_v2,
            tauri_commands::execute_branch_sync_v2,
            tauri_commands::propagate_branch_sync_v2,
            tauri_commands::mark_shadow_synced_v2,
            tauri_commands::list_categories_v2,
            tauri_commands::create_category_v2,
            tauri_commands::update_category_v2,
            tauri_commands::delete_category_v2,
            tauri_commands::set_asset_categories_v2,
            tauri_commands::batch_assign_category_v2,
            tauri_commands::list_references_v2,
            tauri_commands::get_reference_type_labels_v2,
            tauri_commands::update_reference_type_labels_v2,
            tauri_commands::create_reference_v2,
            tauri_commands::upload_reference_image_v2,
            tauri_commands::update_reference_v2,
            tauri_commands::delete_reference_v2,
            tauri_commands::delete_reference_image_v2,
            tauri_commands::list_reference_versions_v2,
            tauri_commands::get_reference_version_v2,
            tauri_commands::create_reference_version_v2,
            tauri_commands::update_reference_version_v2,
            tauri_commands::restore_reference_version_v2,
            tauri_commands::get_local_api_base_url,
            tauri_commands::cancel_transfer_task,
            tauri_commands::check_desktop_update,
            tauri_commands::get_desktop_update_status,
            tauri_commands::start_desktop_self_update,
            tauri_commands::get_live_transfer_status,
            tauri_commands::detect_local_software_paths,
            tauri_commands::pin_and_cache_to_local,
            tauri_commands::get_mirror_config_v2,
            tauri_commands::save_mirror_config_v2,
            tauri_commands::get_mirror_status_v2,
            tauri_commands::trigger_mirror_sync_v2,
            tauri_commands::hydrate_mirror_commit_v2,
            tauri_commands::evict_mirror_cache_v2,
            tauri_commands::list_local_tool_bundles_v2,
            tauri_commands::get_local_tool_bundle_v2,
            tauri_commands::delete_local_tool_bundle_v2,
            tauri_commands::discover_local_tool_sources_v2,
            tauri_commands::pack_and_upload_tool_bundle_v2,
            tauri_commands::preview_tool_bundle_align_v2,
            tauri_commands::apply_tool_bundle_align_v2,
            tauri_commands::list_local_projects_v2,
            tauri_commands::get_local_project_v2,
            tauri_commands::save_local_project_meta_v2,
            tauri_commands::delete_local_project_v2,
            tauri_commands::upsert_local_project_reference_v2,
            tauri_commands::delete_local_project_reference_v2,
            tauri_commands::check_local_project_dependencies_v2,
            tauri_commands::pack_and_upload_project_v2,
            tauri_commands::preview_project_restore_v2,
            tauri_commands::apply_project_restore_v2,
            tauri_commands::compare_local_project_revisions_v2,
            tauri_commands::create_local_project_ref_v2,
            tauri_commands::delete_local_project_ref_v2,
            tauri_commands::switch_local_project_branch_v2,
            tauri_commands::update_local_project_revision_v2,
            tauri_commands::rollback_local_project_revision_v2,
            tauri_commands::prune_local_project_revisions_v2,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::AppState;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{json, Value};
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use tempfile::TempDir;
    use tower::ServiceExt;

    /// Builds a valid minimal PMX 2.0 binary file (UTF-8 encoding) with configurable rigid body mass & texture.
    fn build_synthetic_pmx(tex_name: &str, rb_mass: f32, extra_bone: bool) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, "TestModel");
        write_str(&mut buf, "TestModelEn");
        write_str(&mut buf, "Comment");
        write_str(&mut buf, "CommentEn");

        buf.extend_from_slice(&3i32.to_le_bytes());
        for i in 0..3 {
            let x = i as f32;
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.push(0);
            buf.push(0);
            buf.extend_from_slice(&1.0f32.to_le_bytes());
        }

        buf.extend_from_slice(&3i32.to_le_bytes());
        for idx in [0u16, 1u16, 2u16] {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, tex_name);

        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "BodyMat");
        write_str(&mut buf, "BodyMat");
        for _ in 0..4 {
            buf.extend_from_slice(&1.0f32.to_le_bytes());
        }
        for _ in 0..3 {
            buf.extend_from_slice(&0.5f32.to_le_bytes());
        }
        buf.extend_from_slice(&5.0f32.to_le_bytes());
        for _ in 0..3 {
            buf.extend_from_slice(&0.2f32.to_le_bytes());
        }
        buf.push(0);
        for _ in 0..4 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }
        buf.extend_from_slice(&1.0f32.to_le_bytes());
        buf.push(0);
        buf.push(0xFF);
        buf.push(0);
        buf.push(1);
        buf.push(0);
        write_str(&mut buf, "");
        buf.extend_from_slice(&3i32.to_le_bytes());

        let bone_count = if extra_bone { 2i32 } else { 1i32 };
        buf.extend_from_slice(&bone_count.to_le_bytes());
        for bi in 0..bone_count {
            write_str(&mut buf, if bi == 0 { "センター" } else { "腰" });
            write_str(&mut buf, if bi == 0 { "Center" } else { "Waist" });
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.push(if bi == 0 { 0xFF } else { 0 });
            buf.extend_from_slice(&0i32.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
        }

        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());

        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "スカート刚体");
        write_str(&mut buf, "SkirtRB");
        buf.push(0);
        buf.push(2);
        buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
        buf.push(0);
        for v in [0.5f32, 0.5, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(&rb_mass.to_le_bytes());
        buf.extend_from_slice(&0.5f32.to_le_bytes());
        buf.extend_from_slice(&0.5f32.to_le_bytes());
        buf.extend_from_slice(&0.0f32.to_le_bytes());
        buf.extend_from_slice(&0.5f32.to_le_bytes());
        buf.push(1);

        buf.extend_from_slice(&0i32.to_le_bytes());
        buf
    }

    fn minimal_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&0u32.to_be_bytes());
        png
    }

    #[tokio::test]
    async fn headless_rejects_preview_work_before_file_access() {
        for mode in ["docker", "server", "nas"] {
            let tmp = TempDir::new().unwrap();
            let root = tmp.path().join("vault");
            let ws = tmp.path().join("models");
            fs::create_dir_all(&ws).unwrap();
            let state = AppState::initialize_with_options(Some(&root), Some(&ws), None, mode).unwrap();
            let app = http_server::build_router(Arc::new(state), None);
            let (_, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
            assert_eq!(caps["clientPreviewOnly"], true);
            let (s, _) = json_request(&app, "GET", "/api/v2/commits/missing/preview-3d?compareCommitId=b", None).await;
            assert_eq!(s, StatusCode::FORBIDDEN);
            let (s, _) = json_request(&app, "POST", "/api/thumbnails/generate", Some(json!({"force":true}))).await;
            assert_eq!(s, StatusCode::FORBIDDEN);
            let (s, _) = json_request(
                &app, "GET", "/api/v2/commits/missing/files/missing/audio-info", None,
            ).await;
            assert_eq!(s, StatusCode::FORBIDDEN);
            let (s, _) = json_request(
                &app, "POST", "/api/v2/media/pairings/preview",
                Some(json!({"commitId": "missing", "extraAudioCommitIds": []})),
            ).await;
            assert_eq!(s, StatusCode::FORBIDDEN);
            assert!(!root.join("cache/previews").exists());
        }
    }

    async fn json_request(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req_builder = Request::builder().method(method).uri(uri);
        let body_bytes = if let Some(v) = body {
            req_builder = req_builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v).unwrap())
        } else {
            Body::empty()
        };
        let resp = app
            .clone()
            .oneshot(req_builder.body(body_bytes).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::String(
                String::from_utf8_lossy(&bytes).to_string(),
            ))
        };
        (status, val)
    }

    #[tokio::test]
    async fn full_http_api_lifecycle_scan_snapshot_dedup_compare_restore_export_security() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let variant_dir = workspace.join("纳西莫夫睡衣_PMX");
        let tex_dir = variant_dir.join("TEX");
        fs::create_dir_all(&tex_dir).unwrap();

        fs::write(tex_dir.join("body.png"), minimal_png_bytes(512, 512)).unwrap();
        fs::write(
            variant_dir.join("Nakhimov.pmx"),
            build_synthetic_pmx("TEX/body.png", 1.0, false),
        )
        .unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(state, None);

        // 1. Scan workspace
        let (st, scan_res) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK, "scan failed: {scan_res}");
        assert_eq!(scan_res["variantsFound"].as_u64().unwrap(), 1);

        // 2. Get library tree
        let (st, lib_res) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        let variant_id = lib_res["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        // 3. Create snapshot v1.0
        let (st, v1) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "初版", "branchName": "main", "isRelease": false })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "v1 failed: {v1}");
        assert_eq!(v1["versionLabel"], "v1.0");
        assert_eq!(v1["pmxStats"]["boneCount"], 1);
        let v1_id = v1["id"].as_str().unwrap().to_string();

        // 4. Modify PMX (add bone + change rigid body mass) while texture stays identical -> v1.1
        fs::write(
            variant_dir.join("Nakhimov.pmx"),
            build_synthetic_pmx("TEX/body.png", 2.5, true),
        )
        .unwrap();

        let (st, v2) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "腰部刚体优化", "branchName": "main", "isRelease": true })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "v2 failed: {v2}");
        assert_eq!(v2["versionLabel"], "v1.1");
        assert_eq!(v2["isRelease"], true);
        let v2_id = v2["id"].as_str().unwrap().to_string();

        // 5. Modify texture on disk to 2048x2048 AFTER v2 snapshot -> historical v2 textures MUST still report 512x512 from CAS!
        fs::write(tex_dir.join("body.png"), minimal_png_bytes(2048, 2048)).unwrap();
        let (st, tex_list) = json_request(
            &app,
            "GET",
            &format!("/api/versions/{v2_id}/textures"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let arr = tex_list.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["width"], 512);
        assert_eq!(arr[0]["height"], 512);
        assert_eq!(arr[0]["format"], "PNG");
        let tex_hash = arr[0]["blake3Hash"].as_str().unwrap().to_string();

        // 6. Compare v1.0 -> v1.1 (must include real PMX structural diff!)
        let (st, cmp) = json_request(
            &app,
            "POST",
            "/api/versions/compare",
            Some(json!({ "fromVersionId": v1_id, "toVersionId": v2_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "compare failed: {cmp}");
        assert_eq!(cmp["pmxDiff"]["bones"]["before"], 1);
        assert_eq!(cmp["pmxDiff"]["bones"]["after"], 2);
        assert_eq!(cmp["pmxDiff"]["bones"]["delta"], 1);
        assert_eq!(
            cmp["pmxDiff"]["modifiedRigidBodyParams"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(cmp["summary"]["modified"], 1);
        assert_eq!(cmp["summary"]["unchanged"], 1);

        // 7. Serve blob via /api/blobs/:hash
        let blob_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{tex_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_resp.status(), StatusCode::OK);
        assert_eq!(blob_resp.headers().get("content-type").unwrap(), "image/png");

        // 8. Safe restore to custom temp dir
        let restore_dir = tmp.path().join("restored");
        let (st, rest) = json_request(
            &app,
            "POST",
            &format!("/api/versions/{v1_id}/restore"),
            Some(json!({
                "createSafetyBackup": false,
                "targetDir": restore_dir.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "restore failed: {rest}");
        assert_eq!(rest["restoredFiles"], 2);
        assert!(restore_dir.join("Nakhimov.pmx").is_file());
        assert!(restore_dir.join("TEX/body.png").is_file());

        // 9. Export release package (ZIP)
        let export_dir = tmp.path().join("exports");
        let (st, exp) = json_request(
            &app,
            "POST",
            &format!("/api/versions/{v2_id}/export"),
            Some(json!({
                "outputDir": export_dir.to_string_lossy(),
                "includeReadme": true,
                "asZip": true,
                "includeBlend": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "export failed: {exp}");
        assert_eq!(exp["isZip"], true);
        assert!(Path::new(exp["outputPath"].as_str().unwrap()).is_file());

        // 10. Verify vault integrity
        let (st, ver) = json_request(&app, "POST", "/api/vault/verify", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ver["ok"], true);
        assert_eq!(ver["checkedBlobs"], 3);

        // 11. Security: raw file outside workspace/vault must return 403 Forbidden
        let secret_file = tmp.path().join("outside_secret.txt");
        fs::write(&secret_file, b"top-secret").unwrap();
        let raw_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/files/raw?path={}",
                        secret_file.to_string_lossy().replace('\\', "%5C")
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(raw_bad.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn container_root_variant_skips_child_variants_and_ignored_wildcards() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");

        let root_dir = workspace.join("舟畔共明月");
        let child_dir = root_dir.join("安克雷奇_舟畔共明月_正式版1");
        let ignored_archive = root_dir.join("旧版压缩包");
        let ignored_test = root_dir.join("物理_复测");
        fs::create_dir_all(&child_dir).unwrap();
        fs::create_dir_all(&ignored_archive).unwrap();
        fs::create_dir_all(&ignored_test).unwrap();

        fs::write(root_dir.join("root_scene.blend"), b"BLENDER_ROOT").unwrap();
        fs::write(
            child_dir.join("Anchorage_Moon_v1.pmx"),
            build_synthetic_pmx("tex/a.png", 1.0, false),
        )
        .unwrap();
        fs::write(ignored_archive.join("archived.blend"), b"IGNORED").unwrap();
        fs::write(ignored_test.join("retest.pmx"), b"IGNORED").unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(state, None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);

        let (_, lib) = json_request(&app, "GET", "/api/library", None).await;
        let variants = lib["characters"][0]["skins"][0]["variants"]
            .as_array()
            .unwrap();
        let root_var = variants
            .iter()
            .find(|v| v["workDir"].as_str().unwrap().ends_with("舟畔共明月"))
            .expect("container root variant must exist");
        let root_id = root_var["id"].as_str().unwrap();

        let (st, detail) = json_request(&app, "GET", &format!("/api/variants/{root_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        let working = detail["workingFiles"].as_array().unwrap();
        // Must ONLY contain root_scene.blend — must NOT leak child variant PMX or ignored wildcard dirs!
        assert_eq!(working.len(), 1, "unexpected leaked working files: {working:?}");
        assert_eq!(working[0]["relPath"], "root_scene.blend");
    }

    #[tokio::test]
    async fn pc_to_nas_dedup_sync_push_pull_and_api_token_auth() {
        let tmp = TempDir::new().unwrap();
        let nas_token = "arm64-nas-secret-2026";

        // 1. Start in-process NAS server (with API token auth enabled)
        let nas_vault = tmp.path().join("nas_vault");
        let nas_models = tmp.path().join("nas_models");
        fs::create_dir_all(&nas_models).unwrap();
        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&nas_vault),
                Some(&nas_models),
                Some(nas_token.to_string()),
                "docker",
            )
            .unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);
        let nas_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_addr = nas_listener.local_addr().unwrap();
        let nas_url = format!("http://{nas_addr}");
        let nas_handle = tokio::spawn(async move {
            let _ = axum::serve(nas_listener, nas_router).await;
        });

        // Verify NAS /api/health is accessible without token, while /api/library returns 401 without token
        let client = reqwest::Client::new();
        let health = client
            .get(format!("{nas_url}/api/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), reqwest::StatusCode::OK);
        let health_json: Value = health.json().await.unwrap();
        assert_eq!(health_json["authRequired"], true);
        assert_eq!(health_json["mode"], "docker");

        let unauth = client
            .get(format!("{nas_url}/api/library"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 2. Initialize PC server with a local editable model workspace
        let pc_vault = tmp.path().join("pc_vault");
        let pc_workspace = tmp.path().join("pc_workspace");
        let pc_model_dir = pc_workspace.join("纳西莫夫睡衣_PMX");
        let pc_tex_dir = pc_model_dir.join("TEX");
        fs::create_dir_all(&pc_tex_dir).unwrap();

        let shared_tex = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6, 7, 8];
        fs::write(pc_tex_dir.join("body.png"), &shared_tex).unwrap();
        fs::write(
            pc_model_dir.join("Nakhimov.pmx"),
            build_synthetic_pmx("TEX/body.png", 1.0, false),
        )
        .unwrap();

        let pc_state = Arc::new(AppState::initialize(Some(&pc_vault), Some(&pc_workspace)).unwrap());
        let pc_app = http_server::build_router(Arc::clone(&pc_state), None);

        // Test NAS connection with wrong token -> ok: false
        let (st, bad_test) = json_request(
            &pc_app,
            "POST",
            "/api/sync/test",
            Some(json!({ "remoteUrl": nas_url, "apiToken": "wrong-token" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(bad_test["ok"], false);

        // Test NAS connection with correct token -> ok: true
        let (st, ok_test) = json_request(
            &pc_app,
            "POST",
            "/api/sync/test",
            Some(json!({ "remoteUrl": nas_url, "apiToken": nas_token })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ok_test["ok"], true);
        assert!(ok_test["remoteStats"].is_object());

        // Scan + create v1.0 on PC
        let (st, _) = json_request(&pc_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, lib) = json_request(&pc_app, "GET", "/api/library", None).await;
        let variant_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (st, v1) = json_request(
            &pc_app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "初版推送", "branchName": "main", "isRelease": false })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v1_id = v1["id"].as_str().unwrap().to_string();

        // Push v1.0 to NAS -> uploads both blobs (PMX + texture), skips 0
        let (st, push1) = json_request(
            &pc_app,
            "POST",
            "/api/sync/push",
            Some(json!({
                "versionId": v1_id,
                "remoteUrl": nas_url,
                "apiToken": nas_token
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "push1 failed: {push1}");
        assert_eq!(push1["totalFiles"], 2);
        assert_eq!(push1["uploadedBlobs"], 2);
        assert_eq!(push1["skippedBlobs"], 0);

        // Edit ONLY the PMX on PC (texture untouched!) and snapshot v1.1
        let pmx_v2_bytes = build_synthetic_pmx("TEX/body.png", 3.0, true);
        fs::write(pc_model_dir.join("Nakhimov.pmx"), &pmx_v2_bytes).unwrap();
        let (st, v2) = json_request(
            &pc_app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "腰部物理二版", "branchName": "main", "isRelease": true })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v2_id = v2["id"].as_str().unwrap().to_string();

        // Push v1.1 to NAS -> MUST upload ONLY 1 blob (PMX) and SKIP 1 blob (unchanged texture)!
        let (st, push2) = json_request(
            &pc_app,
            "POST",
            "/api/sync/push",
            Some(json!({
                "versionId": v2_id,
                "remoteUrl": nas_url,
                "apiToken": nas_token
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "push2 failed: {push2}");
        assert_eq!(push2["uploadedBlobs"], 1);
        assert_eq!(push2["skippedBlobs"], 1);
        assert_eq!(push2["savedBytes"].as_u64().unwrap(), shared_tex.len() as u64);

        // 3. Spin up a 2nd fresh PC (empty vault) and PULL v1.1 from NAS into a local restore dir!
        let pc2_vault = tmp.path().join("pc2_vault");
        let pc2_work = tmp.path().join("pc2_work");
        fs::create_dir_all(&pc2_work).unwrap();
        let pc2_state = Arc::new(AppState::initialize(Some(&pc2_vault), Some(&pc2_work)).unwrap());
        let pc2_app = http_server::build_router(pc2_state, None);

        let pull_target = pc2_work.join("pulled_model");
        let (st, pull_res) = json_request(
            &pc2_app,
            "POST",
            "/api/sync/pull",
            Some(json!({
                "remoteVersionId": v2_id,
                "remoteUrl": nas_url,
                "apiToken": nas_token,
                "targetDir": pull_target.to_string_lossy(),
                "createSafetyBackup": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pull failed: {pull_res}");
        assert_eq!(pull_res["versionId"], v2_id);
        assert_eq!(pull_res["downloadedBlobs"], 2);
        assert_eq!(pull_res["skippedBlobs"], 0);
        assert_eq!(pull_res["restoredFiles"], 2);
        assert_eq!(fs::read(pull_target.join("Nakhimov.pmx")).unwrap(), pmx_v2_bytes);
        assert_eq!(fs::read(pull_target.join("TEX/body.png")).unwrap(), shared_tex);

        // Pulling v1.0 onto PC2 now skips the already-downloaded shared texture!
        let pull_v1_target = pc2_work.join("pulled_v1");
        let (st, pull_v1) = json_request(
            &pc2_app,
            "POST",
            "/api/sync/pull",
            Some(json!({
                "remoteVersionId": v1_id,
                "remoteUrl": nas_url,
                "apiToken": nas_token,
                "targetDir": pull_v1_target.to_string_lossy(),
                "createSafetyBackup": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pull_v1["downloadedBlobs"], 1);
        assert_eq!(pull_v1["skippedBlobs"], 1);
        assert_eq!(pull_v1["restoredFiles"], 2);

        nas_handle.abort();
    }

    #[tokio::test]
    async fn variant_organize_thumbnail_upload_delete_conflict_and_prune_empty() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let var1_dir = workspace.join("纳西莫夫睡衣_PMX");
        let var2_dir = workspace.join("纳西莫夫赛车服_PMX");
        fs::create_dir_all(&var1_dir).unwrap();
        fs::create_dir_all(&var2_dir).unwrap();
        fs::write(
            var1_dir.join("Nakhimov.pmx"),
            build_synthetic_pmx("TEX/a.png", 1.0, false),
        )
        .unwrap();
        fs::write(
            var2_dir.join("Racing.pmx"),
            build_synthetic_pmx("TEX/b.png", 1.0, false),
        )
        .unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(state, None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, lib) = json_request(&app, "GET", "/api/library", None).await;
        let skins = lib["characters"][0]["skins"].as_array().unwrap();
        let v1_id = skins[0]["variants"][0]["id"].as_str().unwrap().to_string();
        let v2_id = skins[1]["variants"][0]["id"].as_str().unwrap().to_string();

        // Snapshot v1 so it has 1 version while v2 remains empty (0 versions)
        let (st, _) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{v1_id}/versions"),
            Some(json!({ "message": "init" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        // 1. PATCH /api/variants/:id -> move & rename variant
        let (st, updated) = json_request(
            &app,
            "PATCH",
            &format!("/api/variants/{v1_id}"),
            Some(json!({
                "name": "纳西莫夫睡衣精修",
                "characterName": "纳西莫夫",
                "skinName": "睡衣合集",
                "tags": ["正式版", "物理优化"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "patch failed: {updated}");
        assert_eq!(updated["name"], "纳西莫夫睡衣精修");
        assert_eq!(updated["skinName"], "睡衣合集");

        // 2. PUT /api/variants/:id/thumbnail -> upload raw PNG bytes
        let png = minimal_png_bytes(512, 512);
        let thumb_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/variants/{v1_id}/thumbnail"))
                    .header("content-type", "image/png")
                    .body(Body::from(png.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(thumb_resp.status(), StatusCode::OK);
        let thumb_bytes = thumb_resp.into_body().collect().await.unwrap().to_bytes();
        let thumb_json: Value = serde_json::from_slice(&thumb_bytes).unwrap();
        assert_eq!(thumb_json["variantId"], v1_id);
        assert_eq!(thumb_json["sizeBytes"], png.len() as u64);
        assert!(Path::new(thumb_json["thumbnailPath"].as_str().unwrap()).is_file());

        // 3. DELETE /api/variants/:id without force -> 409 Conflict for v1 (has 1 version)
        let (st, _) = json_request(&app, "DELETE", &format!("/api/variants/{v1_id}"), None).await;
        assert_eq!(st, StatusCode::CONFLICT);

        // 4. POST /api/variants/prune-empty -> deletes empty v2 and now-empty skins, keeps v1!
        let (st, pruned) = json_request(&app, "POST", "/api/variants/prune-empty", None).await;
        assert_eq!(st, StatusCode::OK, "prune failed: {pruned}");
        assert_eq!(pruned["prunedVariants"], 1);
        assert!(pruned["prunedSkins"].as_u64().unwrap() >= 1);

        // 5. DELETE /api/variants/:id?force=true -> succeeds even with versions
        let (st, del_ok) = json_request(
            &app,
            "DELETE",
            &format!("/api/variants/{v1_id}?force=true"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "force delete failed: {del_ok}");
        assert_eq!(del_ok["deleted"], true);
        let _ = v2_id;
    }

    #[tokio::test]
    async fn m1_m2_v2_branch_head_moved_merge_offline_range_zip64_and_safe_restore() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let model_dir = workspace.join("纳西莫夫睡衣_PMX");
        let tex_dir = model_dir.join("TEX");
        fs::create_dir_all(&tex_dir).unwrap();

        let pmx_a = build_synthetic_pmx("TEX/body.png", 1.0, false);
        let tex_a = minimal_png_bytes(512, 512);
        fs::write(model_dir.join("模型_长上衣.pmx"), &pmx_a).unwrap();
        fs::write(tex_dir.join("body.png"), &tex_a).unwrap();
        fs::write(model_dir.join("说明.txt"), b"v1_note").unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(state, None);

        // 1. Capabilities probe
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["apiVersion"], 2);
        assert_eq!(caps["supportsBranchGraph"], true);
        assert_eq!(caps["supportsZip64"], true);
        assert_eq!(caps["supportsRangeDownload"], true);

        // 2. Scan & resolve asset via /api/v2/assets
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        let asset_id = assets[0]["id"].as_str().unwrap().to_string();

        // 3. Commit A on main
        let (st, ca) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": "",
                "idempotencyKey": "idem-a",
                "versionLabel": "v2.0",
                "message": "A 初版",
                "isRelease": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "commit A failed: {ca}");
        let commit_a = ca["commit"]["id"].as_str().unwrap().to_string();

        // 4. Commit B on main (update 说明.txt)
        fs::write(model_dir.join("说明.txt"), b"v2_main_note").unwrap();
        let (st, cb) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": commit_a,
                "versionLabel": "v2.1",
                "message": "B 主线更新说明"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "commit B failed: {cb}");
        let commit_b = cb["commit"]["id"].as_str().unwrap().to_string();

        // 5. Stale expectedHeadId (= A) MUST return HTTP 409 with errorCode == "HEAD_MOVED"
        let (st, conflict) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": commit_a,
                "message": "stale write"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "expected 409: {conflict}");
        assert_eq!(conflict["errorCode"], "HEAD_MOVED");
        assert_eq!(conflict["expectedHeadId"], commit_a);
        assert_eq!(conflict["actualHeadId"], commit_b);

        // 6. Create branch `实验/发片优化` from historical commit A (0 extra bytes!)
        let (st, exp_ref) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/refs"),
            Some(json!({
                "kind": "branch",
                "name": "实验/发片优化",
                "fromCommitId": commit_a
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create branch failed: {exp_ref}");
        assert_eq!(exp_ref["targetVersionId"], commit_a);

        // Commit D on `实验/发片优化` (modifies PMX only, keeps 说明.txt == v1_note)
        let pmx_d = build_synthetic_pmx("TEX/body.png", 3.2, true);
        fs::write(model_dir.join("模型_长上衣.pmx"), &pmx_d).unwrap();
        fs::write(model_dir.join("说明.txt"), b"v1_note").unwrap();
        let (st, cd) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "实验/发片优化",
                "expectedHeadId": commit_a,
                "versionLabel": "v2.0-exp1",
                "message": "D 实验发片"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "commit D failed: {cd}");
        let commit_d = cd["commit"]["id"].as_str().unwrap().to_string();
        assert_eq!(cd["commit"]["parents"][0], commit_a);

        // 7. 3-Way Merge preview + 2-parent merge commit into main
        let (st, mp) = json_request(
            &app,
            "POST",
            "/api/v2/merges/preview",
            Some(json!({
                "assetId": asset_id,
                "sourceRefOrCommit": "实验/发片优化",
                "targetBranch": "main"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "merge preview failed: {mp}");
        assert_eq!(mp["canAutoMerge"], true);
        assert_eq!(mp["baseCommitId"], commit_a);
        assert_eq!(mp["targetHeadId"], commit_b);
        assert!(mp["sourceLabel"].is_string());
        assert!(mp["targetLabel"].is_string());

        let (st, mc) = json_request(
            &app,
            "POST",
            "/api/v2/merges/commit",
            Some(json!({
                "assetId": asset_id,
                "sourceRefOrCommit": "实验/发片优化",
                "targetBranch": "main",
                "expectedTargetHeadId": commit_b
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "merge commit failed: {mc}");
        assert_eq!(mc["commit"]["parents"].as_array().unwrap().len(), 2);
        assert_eq!(mc["parents"].as_array().unwrap().len(), 2);
        assert_eq!(mc["versionId"], mc["commit"]["id"]);
        assert_eq!(mc["targetBranch"], "main");

        // Delete experimental branch containing `/` using JS encodeURIComponent style (`%2F`) -> succeeds, commits preserved!
        let (st, del_ref) = json_request(
            &app,
            "DELETE",
            &format!("/api/v2/assets/{asset_id}/refs/branch/%E5%AE%9E%E9%AA%8C%2F%E5%8F%91%E7%89%87%E4%BC%98%E5%8C%96"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "delete ref failed: {del_ref}");

        // 8. DELETE THE ENTIRE SOURCE WORKSPACE DIR OFFLINE!
        fs::remove_dir_all(&workspace).unwrap();

        // 9. Offline commit manifest + HTTP Range 206 single-file download of Commit A!
        let (st, manifest_a) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_a}/manifest"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(manifest_a["allAvailableInVault"], true);
        let pmx_file_id = manifest_a["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "模型_长上衣.pmx")
            .unwrap()["fileId"]
            .as_str()
            .unwrap()
            .to_string();

        let range_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/commits/{commit_a}/files/{pmx_file_id}/content"))
                    .header("range", "bytes=0-15")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert!(range_resp
            .headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("filename*=UTF-8''"));
        let partial_bytes = range_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&partial_bytes[..], &pmx_a[0..16]);

        // 10. Download Plan (ZIP64 full_project) + Execute + HTTP Range 206 + verify ZIP contents offline!
        let (st, plan) = json_request(
            &app,
            "POST",
            "/api/v2/downloads/plan",
            Some(json!({
                "items": [{ "assetId": asset_id, "commitId": commit_d }],
                "scope": "full_project",
                "format": "zip",
                "includeManifest": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "download plan failed: {plan}");
        assert_eq!(plan["canExecute"], true);
        assert_eq!(plan["totalFiles"], 3);
        assert!(plan["entries"][0]["relPath"].is_string());
        let plan_id = plan["planId"].as_str().unwrap().to_string();

        let (st, dl) = json_request(
            &app,
            "POST",
            "/api/v2/downloads",
            Some(json!({ "planId": plan_id })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "execute download failed: {dl}");
        let dl_url = dl["downloadUrl"].as_str().unwrap().to_string();

        // Range 206 check on ZIP64 download
        let zip_range = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&dl_url)
                    .header("range", "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(zip_range.status(), StatusCode::PARTIAL_CONTENT);
        let magic = zip_range.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&magic[..], b"PK\x03\x04");

        // Full ZIP download & verify Chinese filename + PMX bytes + manifest.json
        let zip_full = app
            .clone()
            .oneshot(Request::builder().uri(&dl_url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(zip_full.status(), StatusCode::OK);
        let zip_bytes = zip_full.into_body().collect().await.unwrap().to_bytes();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
        assert!(archive.by_name("manifest.json").is_ok());
        {
            let mut zf = archive.by_name("模型_长上衣.pmx").unwrap();
            let mut extracted = Vec::new();
            std::io::Read::read_to_end(&mut zf, &mut extracted).unwrap();
            assert_eq!(extracted, pmx_d);
        }

        // 11. Safe Restore Plan + Execute into new empty directory (offline!) & in-place safety backup check!
        let restore_new = tmp.path().join("restored_empty");
        let (st, rplan) = json_request(
            &app,
            "POST",
            "/api/v2/restores/plan",
            Some(json!({
                "assetId": asset_id,
                "commitId": commit_a,
                "targetDir": restore_new.to_string_lossy(),
                "mode": "new_dir",
                "createSafetyBackup": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "restore plan failed: {rplan}");
        assert_eq!(rplan["canExecute"], true);
        assert_eq!(rplan["isNewDir"], true);
        assert_eq!(rplan["isInPlace"], false);
        assert_eq!(rplan["filesToWrite"], 3);
        assert_eq!(rplan["untrackedPreserved"], 0);
        assert_eq!(rplan["entries"].as_array().unwrap().len(), 3);

        let (st, rexec) = json_request(
            &app,
            "POST",
            "/api/v2/restores",
            Some(json!({ "planId": rplan["planId"] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "restore exec failed: {rexec}");
        assert_eq!(rexec["verifiedBlake3"], true);
        assert_eq!(fs::read(restore_new.join("模型_长上衣.pmx")).unwrap(), pmx_a);

        // Also test frontend boolean `inPlace: true` restore plan!
        let (st, rplan_inplace) = json_request(
            &app,
            "POST",
            "/api/v2/restores/plan",
            Some(json!({
                "assetId": asset_id,
                "commitId": commit_d,
                "targetDir": restore_new.to_string_lossy(),
                "inPlace": true,
                "createSafetyBackup": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "inPlace restore plan failed: {rplan_inplace}");
        assert_eq!(rplan_inplace["isInPlace"], true);
        assert_eq!(rplan_inplace["requiresSafetyBackup"], true);
        assert_eq!(rplan_inplace["filesToOverwrite"], 1);

        // In-place restore without safety backup into non-empty dir MUST be rejected!
        let (st, bad_inplace) = json_request(
            &app,
            "POST",
            "/api/v2/restores",
            Some(json!({
                "assetId": asset_id,
                "commitId": commit_d,
                "targetDir": restore_new.to_string_lossy(),
                "mode": "in_place",
                "createSafetyBackup": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400: {bad_inplace}");

        // In-place restore WITH safety backup succeeds and creates safety-backup snapshot!
        let (st, ok_inplace) = json_request(
            &app,
            "POST",
            "/api/v2/restores",
            Some(json!({
                "assetId": asset_id,
                "commitId": commit_d,
                "targetDir": restore_new.to_string_lossy(),
                "mode": "in_place",
                "createSafetyBackup": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "in_place restore failed: {ok_inplace}");
        assert!(ok_inplace["safetyBackupVersionId"].is_string());
        assert_eq!(fs::read(restore_new.join("模型_长上衣.pmx")).unwrap(), pmx_d);
    }

    fn build_synthetic_vmd(bone_names: &[&str], camera_frames: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut header = [0u8; 30];
        let magic = b"Vocaloid Motion Data 0002";
        header[..magic.len()].copy_from_slice(magic);
        buf.extend_from_slice(&header);
        let mut model = [0u8; 20];
        let mname = if camera_frames > 0 && bone_names.is_empty() {
            b"Camera/Light" as &[u8]
        } else {
            b"TestModel" as &[u8]
        };
        model[..mname.len()].copy_from_slice(mname);
        buf.extend_from_slice(&model);

        // Bone keyframes (111 bytes each)
        buf.extend_from_slice(&(bone_names.len() as u32).to_le_bytes());
        for (idx, bname) in bone_names.iter().enumerate() {
            let mut raw = [0u8; 15];
            let sjis: &[u8] = match *bname {
                "センター" => &[0x83, 0x5A, 0x83, 0x93, 0x83, 0x5E, 0x81, 0x5B],
                "腰" => &[0x8D, 0x98],
                other => other.as_bytes(),
            };
            let n = sjis.len().min(15);
            raw[..n].copy_from_slice(&sjis[..n]);
            buf.extend_from_slice(&raw);
            buf.extend_from_slice(&((idx as u32) * 10).to_le_bytes()); // frame
            buf.extend_from_slice(&[0u8; 28]); // pos + rot
            buf.extend_from_slice(&[0u8; 64]); // interp
        }
        // Morph keyframes = 0
        buf.extend_from_slice(&0u32.to_le_bytes());
        // Camera keyframes (61 bytes each)
        buf.extend_from_slice(&camera_frames.to_le_bytes());
        for f in 0..camera_frames {
            buf.extend_from_slice(&(f * 5).to_le_bytes());
            buf.extend_from_slice(&[0u8; 57]);
        }
        // Light = 0, Shadow = 0, IK = 0
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf
    }

    #[tokio::test]
    async fn m2w_dual_server_pc_nas_outbox_parent_order_head_moved_and_release_cycle() {
        let tmp = TempDir::new().unwrap();
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        let pc_vault = tmp.path().join("pc_vault");
        let pc_ws = tmp.path().join("pc_ws");
        let managed_dir = tmp.path().join("ssd_managed_copy");
        fs::create_dir_all(&nas_ws).unwrap();
        let seed_model = pc_ws.join("安克雷奇").join("睡衣").join("偏肩长上衣");
        fs::create_dir_all(seed_model.join("TEX")).unwrap();

        let pmx1 = build_synthetic_pmx("TEX/body.png", 1.0, false);
        fs::write(seed_model.join("AC_Sleep.pmx"), &pmx1).unwrap();
        fs::write(seed_model.join("TEX/body.png"), minimal_png_bytes(64, 64)).unwrap();

        // Start a real isolated mock NAS HTTP server on ephemeral 127.0.0.1:0!
        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_ws), None, "nas").unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_addr = listener.local_addr().unwrap();
        let nas_url = format!("http://{nas_addr}");
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_router).await;
        });

        // Local PC AppState pointing remoteVaultUrl -> mock NAS!
        let pc_state = Arc::new(
            AppState::initialize_with_options(Some(&pc_vault), Some(&pc_ws), None, "desktop")
                .unwrap(),
        );
        let mut settings = pc_state.get_settings().unwrap();
        settings.remote_vault_url = nas_url.clone();
        pc_state.update_settings(settings).unwrap();
        let pc_app = http_server::build_router(Arc::clone(&pc_state), None);

        // Verify capabilities v2 flags on PC vs NAS!
        let (st, pc_caps) = json_request(&pc_app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pc_caps["chunkedRead"], true);
        assert_eq!(pc_caps["chunkedWrite"], true);
        assert_eq!(pc_caps["workspaceWrite"], cfg!(windows));

        let client = reqwest::Client::new();
        let nas_caps: Value = client
            .get(format!("{nas_url}/api/v2/capabilities"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(nas_caps["workspaceWrite"], false, "NAS mode MUST report workspaceWrite=false!");

        // Scan + create initial Commit 1 on PC
        let (st, _) = json_request(&pc_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, assets) = json_request(&pc_app, "GET", "/api/v2/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        let asset_id = assets[0]["id"].as_str().unwrap().to_string();

        let (st, c1) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": "",
                "versionLabel": "v1.0",
                "message": "Initial C1"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let c1_id = c1["commit"]["id"].as_str().unwrap().to_string();

        // Sync C1 to mock NAS first via v2 sync bundle so NAS has baseline C1
        let bundle1 = pc_state
            .build_v2_sync_bundle(&c1_id, "main", Some(String::new()), Some("seed-c1".into()))
            .unwrap();
        let prep1: Value = client
            .post(format!("{nas_url}/api/v2/sync/prepare"))
            .json(&json!({
                "assetId": bundle1.asset_id,
                "branchName": "main",
                "expectedHeadId": "",
                "files": bundle1.prepare_files
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        for chash in prep1["missingChunks"].as_array().unwrap() {
            let h = chash.as_str().unwrap();
            let raw = pc_state.read_chunk_raw_v2(h).unwrap();
            let r = client
                .put(format!("{nas_url}/api/v2/chunks/{h}"))
                .body(raw)
                .send()
                .await
                .unwrap();
            assert!(r.status().is_success());
        }
        for fhash in prep1["missingFiles"].as_array().unwrap() {
            let h = fhash.as_str().unwrap();
            if bundle1.chunked_file_hashes.contains(h) {
                continue;
            }
            let raw = pc_state.read_archived_file_bytes_v2(h).unwrap();
            let r = client
                .put(format!("{nas_url}/api/blobs/{h}"))
                .body(raw)
                .send()
                .await
                .unwrap();
            assert!(r.status().is_success());
        }
        let fin1 = client
            .post(format!("{nas_url}/api/v2/sync/finalize"))
            .json(&bundle1.finalize_payload)
            .send()
            .await
            .unwrap();
        assert_eq!(fin1.status(), StatusCode::CREATED);

        // 1. Bind an existing unmanaged dir first (creates ws_1) -> then attach managed dir in a DIFFERENT parent via explicit workspaceId!
        let unmanaged_dir = tmp.path().join("unmanaged_root_a").join("orig_bind");
        fs::create_dir_all(&unmanaged_dir).unwrap();
        fs::write(unmanaged_dir.join("AC_Sleep.pmx"), &pmx1).unwrap();

        let (st, bound) = json_request(
            &pc_app,
            "POST",
            "/api/v2/workspaces",
            Some(json!({
                "assetId": asset_id,
                "branchName": "main",
                "commitId": c1_id,
                "localDir": unmanaged_dir.to_string_lossy(),
                "managed": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "bind failed: {bound}");
        let ws_id = bound["workspace"]["id"].as_str().unwrap().to_string();

        // Bogus workspaceId MUST return 404!
        let (st, _) = json_request(
            &pc_app,
            "POST",
            "/api/v2/workspaces",
            Some(json!({
                "workspaceId": "nonexistent-ws-id",
                "assetId": asset_id,
                "branchName": "main",
                "commitId": c1_id,
                "localDir": managed_dir.to_string_lossy(),
                "managed": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        // Fetch managed copy under a DIFFERENT parent directory passing explicit `workspaceId: ws_id`!
        let (st, fetched) = json_request(
            &pc_app,
            "POST",
            "/api/v2/workspaces",
            Some(json!({
                "workspaceId": ws_id,
                "assetId": asset_id,
                "branchName": "main",
                "commitId": c1_id,
                "localDir": managed_dir.to_string_lossy(),
                "managed": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "fetch failed: {fetched}");
        assert_eq!(
            fetched["workspace"]["id"].as_str().unwrap(),
            ws_id,
            "POST /api/v2/workspaces MUST attach to requested workspaceId!"
        );
        let copy_id = fetched["copy"]["id"].as_str().unwrap().to_string();

        // Verify GET /api/v2/workspaces/{ws_id}/status returns BOTH copies AND accurate online NAS probe!
        let (st, ws_status_online) = json_request(
            &pc_app,
            "GET",
            &format!("/api/v2/workspaces/{ws_id}/status"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "ws status failed: {ws_status_online}");
        assert_eq!(ws_status_online["copies"].as_array().unwrap().len(), 2);
        assert_eq!(ws_status_online["nasReachable"], true);
        assert_eq!(ws_status_online["copies"][0]["lastRemoteHead"], c1_id);

        // Offline double-commit (Commit 2 -> Commit 3) with pushToNas=false!
        fs::write(
            managed_dir.join("AC_Sleep.pmx"),
            build_synthetic_pmx("TEX/body.png", 2.0, false),
        )
        .unwrap();
        let (st, sub2) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/submit"),
            Some(json!({
                "copyId": copy_id,
                "branchName": "main",
                "message": "Offline Commit 2",
                "versionLabel": "v1.1",
                "selectedPaths": ["AC_Sleep.pmx"],
                "idempotencyKey": "offline-c2-key",
                "pushToNas": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "sub2 failed: {sub2}");
        assert_eq!(sub2["outboxStatus"], "pending");

        // Re-submitting exact same idempotencyKey replays without duplicate commit!
        let (st, sub2_replay) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/submit"),
            Some(json!({
                "copyId": copy_id,
                "branchName": "main",
                "message": "Offline Commit 2",
                "versionLabel": "v1.1",
                "selectedPaths": ["AC_Sleep.pmx"],
                "idempotencyKey": "offline-c2-key",
                "pushToNas": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(sub2_replay["idempotentReplay"], true);
        assert_eq!(sub2_replay["commitId"], sub2["commitId"]);

        fs::write(
            managed_dir.join("AC_Sleep.pmx"),
            build_synthetic_pmx("TEX/body.png", 3.0, true),
        )
        .unwrap();
        let (st, sub3) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/submit"),
            Some(json!({
                "copyId": copy_id,
                "branchName": "main",
                "message": "Offline Commit 3",
                "versionLabel": "v1.2",
                "selectedPaths": ["AC_Sleep.pmx"],
                "idempotencyKey": "offline-c3-key",
                "pushToNas": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "sub3 failed: {sub3}");
        let c3_id = sub3["commitId"].as_str().unwrap().to_string();

        // Drain outbox using ONLY `workspaceId` (NO `copyId` in body!) -> both Commit 2 & Commit 3 push in parent order!
        let (st, sync_res) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/outbox/sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "outbox sync by workspaceId failed: {sync_res}");
        assert_eq!(sync_res["confirmed"], 2);
        assert_eq!(sync_res["stoppedOnConflict"], false);

        // Full Release Space cycle verified against live mock NAS!
        let (st, rel_plan) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/plan"),
            Some(json!({
                "copyId": copy_id,
                "action": "release"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "release plan failed: {rel_plan}");
        assert_eq!(rel_plan["nasCommitVerified"], true);
        assert_eq!(rel_plan["canExecute"], true);
        assert!(rel_plan["netBytesToFree"].as_u64().unwrap() > 0);

        let (st, rel_apply) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/apply"),
            Some(json!({ "planId": rel_plan["planId"] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "release apply failed: {rel_apply}");
        assert_eq!(rel_apply["appliedFiles"], 2);
        assert!(!managed_dir.join("AC_Sleep.pmx").exists());

        // Re-fetch from CAS & verify exact byte match with Commit 3!
        let (st, fetch_plan) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/plan"),
            Some(json!({
                "copyId": copy_id,
                "action": "fetch",
                "targetCommitId": c3_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/apply"),
            Some(json!({ "planId": fetch_plan["planId"] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            fs::read(managed_dir.join("AC_Sleep.pmx")).unwrap(),
            build_synthetic_pmx("TEX/body.png", 3.0, true)
        );

        // Shut down mock NAS -> verify GET /api/v2/workspaces/{ws_id}/status & /refresh accurately detect NAS offline!
        nas_task.abort();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let (st, ws_status_offline) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/workspaces/{ws_id}/refresh"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "offline refresh failed: {ws_status_offline}");
        assert_eq!(
            ws_status_offline["nasReachable"], false,
            "Configured NAS offline MUST report nasReachable=false!"
        );
        assert_eq!(ws_status_offline["copies"][0]["status"], "offline");
    }

    #[tokio::test]
    async fn m3_m3g_m4l_streaming_chunked_range_storage_stats_and_pmx_vmd_compat() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let dir_a = workspace.join("安克雷奇").join("睡衣").join("长上衣");
        fs::create_dir_all(dir_a.join("TEX")).unwrap();

        let pmx = build_synthetic_pmx("TEX/body.png", 1.5, true);
        let vmd_motion = build_synthetic_vmd(&["センター", "腰", "不存在的骨骼"], 0);
        let vmd_cam = build_synthetic_vmd(&[], 4);
        let mut multi_frame_blend = Vec::new();
        for f in 0..3u8 {
            let raw = vec![f + 7; 48 * 1024];
            let h = vault_core::CasStore::hash_bytes(&raw);
            let enc = vault_chunks::encode_raw_chunk(h, &raw, true, 3).unwrap();
            multi_frame_blend.extend_from_slice(&enc.payload);
        }

        fs::write(dir_a.join("model.pmx"), &pmx).unwrap();
        fs::write(dir_a.join("TEX/body.png"), minimal_png_bytes(32, 32)).unwrap();
        fs::write(dir_a.join("dance.vmd"), &vmd_motion).unwrap();
        fs::write(dir_a.join("camera.vmd"), &vmd_cam).unwrap();
        fs::write(dir_a.join("scene.blend"), &multi_frame_blend).unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 1. Direct Chunk API check / verified PUT / corrupt reject / GET
        let sample_chunk = b"HELLO_M3_CHUNK_DATA_PAYLOAD".to_vec();
        let sample_hash = vault_core::CasStore::hash_bytes(&sample_chunk);
        let (st, chk) = json_request(
            &app,
            "POST",
            "/api/v2/chunks/check",
            Some(json!({ "hashes": [sample_hash] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(chk["missing"][0], sample_hash);

        let bad_put = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{sample_hash}"))
                    .body(Body::from("CORRUPTED_BYTES"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_put.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let ok_put = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{sample_hash}"))
                    .body(Body::from(sample_chunk.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_put.status(), StatusCode::OK);

        let get_chunk = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/chunks/{sample_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_chunk.status(), StatusCode::OK);
        assert_eq!(
            get_chunk.into_body().collect().await.unwrap().to_bytes(),
            sample_chunk
        );

        // 2. Scan + Commit (triggers Zstd frame splitting on scene.blend!)
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        let asset_id = assets[0]["id"].as_str().unwrap().to_string();

        let (st, c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": "",
                "versionLabel": "v1.0",
                "message": "M3+M4L sample"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let commit_id = c1["commit"]["id"].as_str().unwrap().to_string();

        // 3. Streaming full-GET & Range 206 on chunked scene.blend!
        let (st, manifest) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let find_fid = |name: &str| {
            manifest["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["relPath"] == name)
                .unwrap()["fileId"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let blend_fid = find_fid("scene.blend");
        let pmx_fid = find_fid("model.pmx");
        let dance_fid = find_fid("dance.vmd");
        let cam_fid = find_fid("camera.vmd");

        let stream_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/commits/{commit_id}/files/{blend_fid}/content"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stream_resp.status(), StatusCode::OK);
        let full_blend = stream_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(full_blend.as_ref(), multi_frame_blend.as_slice());

        // 4. Storage stats & estimate & GC dry-run!
        let (st, stats) = json_request(&app, "GET", "/api/v2/storage/stats", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(stats["chunkedFiles"].as_u64().unwrap() >= 1);
        assert!(stats["uniqueChunks"].as_u64().unwrap() >= 3);
        assert!(stats["perCharacter"].as_array().unwrap().len() >= 1);

        let (st, est) = json_request(
            &app,
            "POST",
            "/api/v2/storage/estimate",
            Some(json!({ "commitIds": [commit_id] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(est["estimatedNewBytes"], 0);

        let (st, gc_dry) = json_request(
            &app,
            "POST",
            "/api/v2/vault/gc",
            Some(json!({ "dryRun": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(gc_dry["dryRun"], true);

        // 5. M4L File Analysis (cache hit on 2nd call) + PMX+VMD Compatibility (motion + pure-camera)!
        let (st, a1) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_id}/files/{pmx_fid}/analysis"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "analysis failed: {a1}");
        assert_eq!(a1["cacheHit"], false);
        assert_eq!(a1["missingTexturesInCommit"].as_array().unwrap().len(), 0);

        let (st, a2) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_id}/files/{pmx_fid}/analysis"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(a2["cacheHit"], true);

        let (st, compat) = json_request(
            &app,
            "POST",
            "/api/v2/compatibility/preview",
            Some(json!({
                "pmxCommitId": commit_id,
                "pmxFileId": pmx_fid,
                "vmdCommitId": commit_id,
                "vmdFileId": dance_fid
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "compat failed: {compat}");
        assert_eq!(compat["physicsVerified"], false);
        assert_eq!(compat["notApplicable"], false);
        assert_eq!(compat["matchedBonesCount"], 2);
        assert_eq!(compat["missingBones"].as_array().unwrap().len(), 1);

        let (st, cam_compat) = json_request(
            &app,
            "POST",
            "/api/v2/compatibility/preview",
            Some(json!({
                "pmxCommitId": commit_id,
                "pmxFileId": pmx_fid,
                "vmdCommitId": commit_id,
                "vmdFileId": cam_fid
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "camera compat failed: {cam_compat}");
        assert_eq!(cam_compat["isCameraOnly"], true);
        assert_eq!(cam_compat["notApplicable"], true);
        assert_eq!(cam_compat["physicsVerified"], false);
    }

    /// Builds a valid multi-material PMX 2.0 binary (UTF-8) with configurable materials,
    /// optional vertex offset (for topology-matched heatmap tests), and optional extra vertex.
    fn build_multi_material_pmx(
        mat_names: &[(&str, &str)],
        pos_offset_x: f32,
        extra_vertex: bool,
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, "MultiMatModel");
        write_str(&mut buf, "MultiMatModelEn");
        write_str(&mut buf, "Test");
        write_str(&mut buf, "Test");

        let mut vert_count = (mat_names.len() * 3) as i32;
        if extra_vertex {
            vert_count += 3;
        }
        buf.extend_from_slice(&vert_count.to_le_bytes());
        for mi in 0..mat_names.len() {
            let base_y = (mi as f32) * 2.0;
            let pts = [
                [pos_offset_x, base_y, 0.0f32],
                [pos_offset_x + 1.0, base_y, 0.0],
                [pos_offset_x, base_y + 1.0, 0.0],
            ];
            for p in pts {
                for v in p {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
                for n in [0.0f32, 0.0, 1.0] {
                    buf.extend_from_slice(&n.to_le_bytes());
                }
                for uv in [0.0f32, 0.0] {
                    buf.extend_from_slice(&uv.to_le_bytes());
                }
                buf.push(0); // BDEF1
                buf.push(0); // bone 0
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
        }
        if extra_vertex {
            for p in [[5.0f32, 0.0, 0.0], [6.0, 0.0, 0.0], [5.0, 1.0, 0.0]] {
                for v in p {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
                for n in [0.0f32, 0.0, 1.0] {
                    buf.extend_from_slice(&n.to_le_bytes());
                }
                for uv in [0.0f32, 0.0] {
                    buf.extend_from_slice(&uv.to_le_bytes());
                }
                buf.push(0);
                buf.push(0);
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
        }

        buf.extend_from_slice(&vert_count.to_le_bytes());
        for i in 0..(vert_count as u16) {
            buf.extend_from_slice(&i.to_le_bytes());
        }

        // Textures: 1 per material
        buf.extend_from_slice(&(mat_names.len() as i32).to_le_bytes());
        for (_, tex) in mat_names {
            write_str(&mut buf, tex);
        }

        // Materials
        buf.extend_from_slice(&(mat_names.len() as i32).to_le_bytes());
        for (idx, (mname, _)) in mat_names.iter().enumerate() {
            write_str(&mut buf, mname);
            write_str(&mut buf, mname);
            for _ in 0..4 {
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
            for _ in 0..3 {
                buf.extend_from_slice(&0.5f32.to_le_bytes());
            }
            buf.extend_from_slice(&5.0f32.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.2f32.to_le_bytes());
            }
            buf.push(0);
            for _ in 0..4 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.push(idx as u8);
            buf.push(0xFF);
            buf.push(0);
            buf.push(1);
            buf.push(0);
            write_str(&mut buf, "");
            let fcnt = if extra_vertex && idx + 1 == mat_names.len() {
                6i32
            } else {
                3i32
            };
            buf.extend_from_slice(&fcnt.to_le_bytes());
        }

        // 2 bones: センター + 上半身
        buf.extend_from_slice(&2i32.to_le_bytes());
        for (bi, (jp, en, y)) in [
            ("センター", "Center", 0.0f32),
            ("上半身", "UpperBody", 1.0f32),
        ]
        .iter()
        .enumerate()
        {
            write_str(&mut buf, jp);
            write_str(&mut buf, en);
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&y.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.push(if bi == 0 { 0xFF } else { 0 });
            buf.extend_from_slice(&0i32.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
        }

        // 0 morphs, 0 display frames, 1 rigid body, 0 joints
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "体RB");
        write_str(&mut buf, "BodyRB");
        buf.push(0);
        buf.push(1);
        buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
        buf.push(0);
        for v in [0.5f32, 0.5, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1.0f32, 0.5, 0.5, 0.0, 0.5] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.push(0);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf
    }

    fn build_synthetic_wav(sample_rate: u32, duration_ms: u32, freq_amp: i16, list_tag: &str) -> Vec<u8> {
        let num_samples = (sample_rate as u64 * duration_ms as u64 / 1000) as usize;
        let data_bytes_len = (num_samples * 2) as u32;
        let list_payload = list_tag.as_bytes();
        let list_padded = list_payload.len() + (list_payload.len() & 1);
        let riff_size = 4 + (8 + 16) + (8 + list_padded as u32) + (8 + data_bytes_len);

        let mut buf = Vec::with_capacity((riff_size + 8) as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        // fmt chunk (PCM 16-bit mono)
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&1u16.to_le_bytes()); // mono
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        // LIST metadata chunk
        buf.extend_from_slice(b"LIST");
        buf.extend_from_slice(&(list_payload.len() as u32).to_le_bytes());
        buf.extend_from_slice(list_payload);
        if list_payload.len() & 1 == 1 {
            buf.push(0);
        }
        // data chunk
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes_len.to_le_bytes());
        for i in 0..num_samples {
            let s: i16 = if (i / 10) % 2 == 0 { freq_amp } else { -freq_amp };
            buf.extend_from_slice(&s.to_le_bytes());
        }
        buf
    }

    #[tokio::test]
    async fn wave3_m4_parts_index_binding_preservation_l2_extract_and_m6_preview3d_diff() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let model_dir = workspace.join("安克雷奇").join("睡衣").join("套装");
        fs::create_dir_all(model_dir.join("TEX")).unwrap();

        let mats = [("BodySkin", "TEX/body.png"), ("DressTop", "TEX/dress.png")];
        fs::write(model_dir.join("TEX/body.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(model_dir.join("TEX/dress.png"), minimal_png_bytes(128, 128)).unwrap();
        fs::write(
            model_dir.join("AC_Outfit.pmx"),
            build_multi_material_pmx(&mats, 0.0, false),
        )
        .unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // Capabilities must advertise all Wave 3 features
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["supportsPartsIndex"], true);
        assert_eq!(caps["supportsMediaStudio"], true);
        assert_eq!(caps["supports3dPreview"], true);
        assert_eq!(caps["supportsOutfitAssembly"], true);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let asset_id = assets[0]["id"].as_str().unwrap().to_string();

        // Commit v1.0, v1.1 (same topology, shifted X), v1.2 (different topology +3 verts)
        let (st, c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": "", "message": "v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let c1_id = c1["commit"]["id"].as_str().unwrap().to_string();

        fs::write(
            model_dir.join("AC_Outfit.pmx"),
            build_multi_material_pmx(&mats, 0.25, false),
        )
        .unwrap();
        let (st, c2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": c1_id, "message": "v1.1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let c2_id = c2["commit"]["id"].as_str().unwrap().to_string();

        fs::write(
            model_dir.join("AC_Outfit.pmx"),
            build_multi_material_pmx(&mats, 0.25, true),
        )
        .unwrap();
        let (st, c3) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": c2_id, "message": "v1.2" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let c3_id = c3["commit"]["id"].as_str().unwrap().to_string();

        // 1. M4 Index Parts on v1.0
        let (st, idx1) = json_request(
            &app,
            "POST",
            "/api/v2/parts/index",
            Some(json!({ "commitId": c1_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "parts index failed: {idx1}");
        assert_eq!(idx1["indexedCount"], 2);
        let dress_part = idx1["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "DressTop")
            .expect("DressTop candidate must exist");
        let dress_part_id = dress_part["id"].as_str().unwrap().to_string();

        // 2. Manual binding override
        let (st, bound) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/parts/{dress_part_id}/binding"),
            Some(json!({
                "displayName": "安克雷奇睡衣上衣",
                "slot": "top",
                "tags": ["手工确认", "核心部件"],
                "reviewState": "confirmed"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "binding failed: {bound}");
        assert_eq!(bound["displayName"], "安克雷奇睡衣上衣");
        assert_eq!(bound["reviewState"], "confirmed");

        // 3. Re-index on v1.1 -> manual binding MUST be preserved!
        let (st, idx2) = json_request(
            &app,
            "POST",
            "/api/v2/parts/index",
            Some(json!({ "commitId": c2_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(idx2["preservedBindings"].as_u64().unwrap() >= 1);

        let (st, found) = json_request(&app, "GET", "/api/v2/parts?q=安克雷奇睡衣上衣&slot=top", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(!found.as_array().unwrap().is_empty());

        // 4. L2 Part Extraction -> creates standalone `part` asset without polluting `/api/library`, readable offline!
        let (st, ext) = json_request(
            &app,
            "POST",
            &format!("/api/v2/parts/{dress_part_id}/extract"),
            Some(json!({ "partName": "睡衣上衣_L2" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "extract failed: {ext}");
        assert_eq!(ext["level"], "L2");
        let part_commit_id = ext["commitId"].as_str().unwrap().to_string();

        // Delete original workspace dir to prove 100% offline durability!
        fs::remove_dir_all(&workspace).unwrap();

        let (st, lib_tree) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            lib_tree["characters"].as_array().unwrap().len(),
            1,
            "Extracted L2 part must NOT create a fake character in /api/library"
        );

        let (st, part_manifest) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{part_commit_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(part_manifest["allAvailableInVault"], true);
        let pfiles = part_manifest["files"].as_array().unwrap();
        assert!(pfiles.iter().any(|f| f["relPath"] == "睡衣上衣_L2.pmx"));
        assert!(pfiles.iter().any(|f| f["relPath"] == "TEX/dress.png"));

        // 5. M6 3D Preview + Topology-Matched Vertex Diff Mask (v1.0 vs v1.1)
        let (st, p3d_match) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{c1_id}/preview-3d?compareCommitId={c2_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "preview-3d matched failed: {p3d_match}");
        assert_eq!(p3d_match["primary"]["format"], "pmx");
        assert_eq!(p3d_match["primary"]["submeshes"].as_array().unwrap().len(), 2);
        assert!(!p3d_match["primary"]["bones"].as_array().unwrap().is_empty());
        assert_eq!(p3d_match["primary"]["rigidBodies"].as_array().unwrap().len(), 1);
        assert_eq!(p3d_match["vertexDiff"]["topologyMatched"], true);
        assert!(p3d_match["vertexDiff"]["positionChangedCount"].as_u64().unwrap() > 0);
        let total_sub_verts: usize = p3d_match["primary"]["submeshes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["positions"].as_array().unwrap().len() / 3)
            .sum();
        assert_eq!(
            p3d_match["vertexDiff"]["vertexMask"].as_array().unwrap().len(),
            total_sub_verts
        );

        // 6. M6 3D Preview + Topology-Mismatched Guard (v1.0 vs v1.2)
        let (st, p3d_mismatch) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{c1_id}/preview-3d?compareCommitId={c3_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(p3d_mismatch["vertexDiff"]["topologyMatched"], false);
        assert!(p3d_mismatch["vertexDiff"]["vertexMask"].as_array().unwrap().is_empty());
        assert!(p3d_mismatch["vertexDiff"]["reason"].as_str().is_some());
    }

    #[tokio::test]
    async fn wave3_m5_media_wav_pairing_zero_reupload_and_standalone_media_scan() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let motion_dir = workspace.join("极乐净土_动作包");
        let audio_dir = workspace.join("极乐净土_重制音源");
        fs::create_dir_all(&motion_dir).unwrap();
        fs::create_dir_all(&audio_dir).unwrap();

        fs::write(
            motion_dir.join("dance.vmd"),
            build_synthetic_vmd(&["センター", "上半身"], 0),
        )
        .unwrap();
        // Two WAVs with the EXACT SAME filename (`bgm.wav`) in separate motion & audio dirs with DIFFERENT bytes!
        fs::write(
            motion_dir.join("bgm.wav"),
            build_synthetic_wav(44100, 1000, 12000, "INFO_VER_A"),
        )
        .unwrap();
        fs::write(
            audio_dir.join("bgm.wav"),
            build_synthetic_wav(44100, 1500, 22000, "INFO_VER_B"),
        )
        .unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 1. Scan workspace -> standalone motion/audio dirs MUST NOT invent fake characters in `/api/library`!
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, lib_tree) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            lib_tree["characters"].as_array().unwrap().len(),
            0,
            "Standalone motion/audio dirs must not create fake characters"
        );

        let (st, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        let media_asset = assets
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["kind"] == "motion")
            .expect("Standalone motion asset must be registered");
        let media_asset_id = media_asset["id"].as_str().unwrap().to_string();

        let audio_asset = assets
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["kind"] == "audio")
            .expect("Standalone audio asset must be registered");
        let audio_asset_id = audio_asset["id"].as_str().unwrap().to_string();

        // Commit BOTH standalone media assets
        let (st, c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{media_asset_id}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": "", "message": "初版动作包" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "motion commit failed: {c1}");
        let c1_id = c1["commit"]["id"].as_str().unwrap().to_string();

        let (st, c_aud) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{audio_asset_id}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": "", "message": "重制音源" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "audio commit failed: {c_aud}");
        let c_aud_id = c_aud["commit"]["id"].as_str().unwrap().to_string();

        let (_, manifest) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{c1_id}/manifest"),
            None,
        )
        .await;
        let wav_a = manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "bgm.wav")
            .unwrap();
        let wav_a_id = wav_a["fileId"].as_str().unwrap().to_string();

        // A NAS serves a usable index without decoding media or computing waveform peaks.
        {
            let server = AppState::initialize_with_options(
                Some(&vault_root), Some(&workspace), None, "docker",
            ).unwrap();
            let index = server.get_media_tracks_v2(&c1_id).unwrap();
            let index = serde_json::to_value(index).unwrap();
            assert_eq!(index["audioInfos"], json!([]));
            assert_eq!(index["pairings"], json!([]));
            let tracks = index["tracks"].as_array().unwrap();
            assert!(tracks.iter().any(|t| t["trackKind"] == "audio"));
            assert!(tracks.iter().any(|t| t["trackKind"] == "motion"));
            for track in tracks {
                assert!(track["fileId"].is_string());
                assert!(track["frameMax"].is_null());
                assert!(track["keyframeCount"].is_null());
            }
        }

        // 2. WAV Audio Info endpoint
        let (st, ainfo) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{c1_id}/files/{wav_a_id}/audio-info"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "audio-info failed: {ainfo}");
        assert_eq!(ainfo["sampleRate"], 44100);
        assert_eq!(ainfo["channels"], 1);
        assert_eq!(ainfo["durationUs"], 1_000_000);
        assert_eq!(ainfo["waveformPeaks"].as_array().unwrap().len(), 128);
        assert!(ainfo["riffChunks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "LIST"));

        // 3. Pairing preview distinguishes same-name different-content WAVs across commits by blake3Hash!
        let (st, pairings) = json_request(
            &app,
            "POST",
            "/api/v2/media/pairings/preview",
            Some(json!({ "commitId": c1_id, "extraAudioCommitIds": [c_aud_id] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pairings failed: {pairings}");
        let parr = pairings.as_array().unwrap();
        assert_eq!(parr.len(), 2, "Expected both bgm.wav candidates: {parr:?}");
        assert_ne!(parr[0]["wavBlake3Hash"], parr[1]["wavBlake3Hash"]);
        assert_eq!(parr[0]["sameNameConflict"], true);

        // 4. Save Media Tracks with integer microsecond offsetUs -> 0 WAV blob re-upload!
        let (_, stats_before) = json_request(&app, "GET", "/api/library", None).await;
        let blobs_before = stats_before["stats"]["totalBlobs"].as_u64().unwrap();

        let (st, saved) = json_request(
            &app,
            "POST",
            &format!("/api/v2/media/{media_asset_id}/tracks"),
            Some(json!({
                "baseCommitId": c1_id,
                "message": "调整音画偏移 -125ms",
                "tracks": [
                    {
                        "id": "t-audio",
                        "trackKind": "audio",
                        "trackName": "BGM A",
                        "targetAssetId": media_asset_id,
                        "targetCommitId": c1_id,
                        "fileId": wav_a_id,
                        "offsetUs": -125000,
                        "fpsNum": 30,
                        "fpsDen": 1,
                        "speed": 1.0,
                        "loopFlag": false
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "save tracks failed: {saved}");
        assert_eq!(saved["reusedAudioBlob"], true);

        let (_, stats_after) = json_request(&app, "GET", "/api/library", None).await;
        let blobs_after = stats_after["stats"]["totalBlobs"].as_u64().unwrap();
        assert_eq!(
            blobs_after,
            blobs_before + 1,
            "Only media_tracks.json should add a blob; WAV must be zero-copy reused"
        );

        let (st, tracks_resp) = json_request(
            &app,
            "GET",
            &format!("/api/v2/media/{media_asset_id}/tracks"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(tracks_resp["tracks"][0]["offsetUs"], -125000);
    }

    #[tokio::test]
    async fn wave3_m7_m8_m9_outfit_non_drift_l3_pmx_verify_jobs_adaptations_and_categories() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");

        let body_dir = workspace.join("安克雷奇").join("素体").join("原头素体");
        let dress_dir = workspace.join("纳西莫夫").join("礼服").join("礼服上衣");
        fs::create_dir_all(body_dir.join("TEX")).unwrap();
        fs::create_dir_all(dress_dir.join("TEX")).unwrap();

        // Both use TEX/shared.png with DIFFERENT content bytes -> tests PATH_COLLISION detection & safe rewrite!
        fs::write(body_dir.join("TEX/shared.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(
            body_dir.join("Body.pmx"),
            build_multi_material_pmx(&[("BodyMat", "TEX/shared.png")], 0.0, false),
        )
        .unwrap();

        fs::write(dress_dir.join("TEX/shared.png"), minimal_png_bytes(256, 256)).unwrap();
        fs::write(
            dress_dir.join("Dress.pmx"),
            build_multi_material_pmx(&[("DressMat", "TEX/shared.png")], 2.0, false),
        )
        .unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let arr = assets.as_array().unwrap();
        let body_asset = arr
            .iter()
            .find(|a| a["characterName"] == "安克雷奇")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let dress_asset = arr
            .iter()
            .find(|a| a["characterName"] == "纳西莫夫")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (_, c_body) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{body_asset}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": "", "message": "body v1" })),
        )
        .await;
        let c_body_id = c_body["commit"]["id"].as_str().unwrap().to_string();

        let (_, c_dress_v1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{dress_asset}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": "", "message": "dress v1" })),
        )
        .await;
        let c_dress_v1_id = c_dress_v1["commit"]["id"].as_str().unwrap().to_string();

        // 1. M7 Resolve Assembly -> detects CROSS_CHARACTER_PARTS + PATH_COLLISION!
        let (st, resolved) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/resolve",
            Some(json!({
                "name": "跨角色混搭方案",
                "slots": [
                    { "slot": "body", "assetId": body_asset, "commitId": c_body_id },
                    { "slot": "outfit", "assetId": dress_asset, "commitId": c_dress_v1_id }
                ],
                "requestedOutputs": ["sources", "pmx"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "resolve failed: {resolved}");
        let issue_codes: Vec<&str> = resolved["compatibility"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|i| i["code"].as_str())
            .collect();
        assert!(issue_codes.contains(&"CROSS_CHARACTER_PARTS"));
        assert!(issue_codes.contains(&"PATH_COLLISION"));
        assert!(resolved["allowedOutputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == "pmx"));

        // 2. Save Locked Outfit -> then upgrade dress to v1.1 (6 verts!) -> saved outfit MUST NOT drift!
        let (st, saved_outfit) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/save",
            Some(json!({
                "kind": "outfit",
                "name": "安克雷奇混搭礼服",
                "slots": [
                    { "slot": "body", "assetId": body_asset, "commitId": c_body_id },
                    { "slot": "outfit", "assetId": dress_asset, "commitId": c_dress_v1_id }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "save outfit failed: {saved_outfit}");
        let outfit_commit_id = saved_outfit["commitId"].as_str().unwrap().to_string();

        // Upgrade dress to v1.1 with extra vertices
        fs::write(
            dress_dir.join("Dress.pmx"),
            build_multi_material_pmx(&[("DressMat", "TEX/shared.png")], 2.0, true),
        )
        .unwrap();
        let (st, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{dress_asset}/commits"),
            Some(json!({ "branchName": "main", "expectedHeadId": c_dress_v1_id, "message": "dress v1.1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        // 3. Build L2 Sources ZIP from saved outfit
        let (st, src_build) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "outfitCommitId": outfit_commit_id,
                "targetFormat": "sources"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "sources build failed: {src_build}");
        assert_eq!(src_build["status"], "succeeded");
        let src_dl_url = src_build["downloadUrl"].as_str().unwrap();
        let dl_resp = app
            .clone()
            .oneshot(Request::builder().uri(src_dl_url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);

        // 4. Build L3 Verified PMX from saved outfit -> vertexCount MUST be 3 + 3 = 6 (NOT 3 + 6 = 9 -> zero drift!)
        let (st, pmx_build) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "outfitCommitId": outfit_commit_id,
                "targetFormat": "pmx",
                "saveAsAssetName": "安克雷奇礼服_L3成品"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "pmx build failed: {pmx_build}");
        assert_eq!(pmx_build["status"], "succeeded");
        assert_eq!(pmx_build["verificationReport"]["ok"], true);
        assert_eq!(
            pmx_build["verificationReport"]["vertexCount"], 6,
            "Saved outfit must stay locked to dress v1.0 (3+3=6 verts) after dress upgrades to v1.1!"
        );
        assert!(pmx_build["outputCommitId"].as_str().is_some());

        let job_id = pmx_build["jobId"].as_str().unwrap().to_string();
        let (st, job_rec) = json_request(&app, "GET", &format!("/api/v2/jobs/{job_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(job_rec["status"], "succeeded");
        let (st, jobs_list) = json_request(&app, "GET", "/api/v2/jobs", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(jobs_list.as_array().unwrap().len() >= 2);

        // 5. M9 Create Cross-Character Adaptation Branch
        let (st, adapt) = json_request(
            &app,
            "POST",
            "/api/v2/adaptations",
            Some(json!({
                "sourceAssetId": dress_asset,
                "sourceCommitId": c_dress_v1_id,
                "targetCharacter": "安克雷奇",
                "notes": "胸围与肩宽体型适配"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "adaptation failed: {adapt}");
        assert_eq!(adapt["origin"], "adaptation");

        // 6. Custom Library Groups / Categories (#108) full HTTP E2E!
        let (st, cat_parent) = json_request(
            &app,
            "POST",
            "/api/v2/categories",
            Some(json!({ "name": "精选礼服库", "kind": "custom", "color": "#f472b6", "icon": "sparkles" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create parent cat failed: {cat_parent}");
        let cat_parent_id = cat_parent["id"].as_str().unwrap().to_string();

        let (st, cat_child) = json_request(
            &app,
            "POST",
            "/api/v2/categories",
            Some(json!({ "name": "碧蓝晚礼服", "parentId": cat_parent_id, "color": "#38bdf8" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let cat_child_id = cat_child["id"].as_str().unwrap().to_string();

        // Cycle prevention -> 400
        let (st, _) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/categories/{cat_parent_id}"),
            Some(json!({ "parentId": cat_child_id })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // Assign multi-category + custom asset kind
        let (st, assigned) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{body_asset}/categories"),
            Some(json!({
                "categoryIds": [cat_parent_id, cat_child_id],
                "assetKind": "精修素体"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "assign categories failed: {assigned}");
        assert_eq!(assigned["assetKind"], "精修素体");
        assert_eq!(assigned["categoryIds"].as_array().unwrap().len(), 2);

        // Batch assign dress_asset into cat_child
        let (st, batch) = json_request(
            &app,
            "POST",
            "/api/v2/categories/batch-assign",
            Some(json!({
                "assetIds": [dress_asset],
                "categoryId": cat_child_id,
                "mode": "add"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(batch["updatedCount"], 1);

        // Delete parent category -> child reparents to root, ZERO assets or versions deleted!
        let (st, del_cat) = json_request(
            &app,
            "DELETE",
            &format!("/api/v2/categories/{cat_parent_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(del_cat["deleted"], true);

        let (st, cats_after) = json_request(&app, "GET", "/api/v2/categories", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(cats_after["categories"].as_array().unwrap().len(), 1);
        assert_eq!(cats_after["categories"][0]["id"], cat_child_id);
        assert!(cats_after["categories"][0]["parentId"].is_null());
        assert_eq!(cats_after["categories"][0]["assetCount"], 2);
        assert_eq!(cats_after["assetKinds"][&body_asset], "精修素体");

        // Verify assets & versions still 100% intact
        let (st, body_after) = json_request(&app, "GET", &format!("/api/v2/assets/{body_asset}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body_after["versionCount"], 1);
        assert_eq!(body_after["categoryIds"], json!([cat_child_id]));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_large_blob_and_chunk_uploads_do_not_block_library() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let char_dir = workspace.join("安克雷奇").join("默认").join("测试版");
        fs::create_dir_all(char_dir.join("TEX")).unwrap();
        fs::write(
            char_dir.join("model.pmx"),
            build_synthetic_pmx("TEX/body.png", 1.0, false),
        )
        .unwrap();
        fs::write(char_dir.join("TEX/body.png"), minimal_png_bytes(64, 64)).unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        // Seed one scanned character + version so GET /api/library executes real SQLite tree queries
        state
            .scan_workspace(crate::api_types::ScanWorkspaceRequest::default())
            .unwrap();
        let tree = state.get_library_tree().unwrap();
        assert_eq!(tree.characters.len(), 1);
        let variant_id = tree.characters[0].skins[0].variants[0].id.clone();
        state
            .create_version(
                &variant_id,
                crate::api_types::CreateVersionHttpRequest {
                    message: Some("seed snapshot".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();

        let router = http_server::build_router(Arc::clone(&state), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap();

        // Build 4 distinct 10 MiB payloads (semi-compressible so Zstd exercises real CPU + disk writes)
        let make_payload = |seed: u8, len: usize| -> (Vec<u8>, String) {
            let mut buf = vec![0u8; len];
            let mut x: u64 = 0x9e37_79b9_7f4a_7c15 ^ (seed as u64);
            for chunk in buf.chunks_mut(64) {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let pat = (x >> 32) as u32;
                let bytes = pat.to_le_bytes();
                for (i, b) in chunk.iter_mut().enumerate() {
                    // Mix pseudo-random prefix with compressible tail so Zstd compresses hard
                    *b = if i < 24 { bytes[i % 4] ^ (i as u8) } else { seed.wrapping_add((i % 7) as u8) };
                }
            }
            let hash = vault_core::CasStore::hash_bytes(&buf);
            (buf, hash)
        };

        let payloads: Vec<(bool, Vec<u8>, String)> = vec![
            (false, make_payload(1, 10 * 1024 * 1024)),
            (false, make_payload(2, 10 * 1024 * 1024)),
            (true, make_payload(3, 8 * 1024 * 1024)),
            (true, make_payload(4, 8 * 1024 * 1024)),
        ]
        .into_iter()
        .map(|(is_chunk, (bytes, hash))| (is_chunk, bytes, hash))
        .collect();

        let upload_done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut upload_handles = Vec::new();
        for (is_chunk, bytes, hash) in payloads {
            let c = client.clone();
            let url = if is_chunk {
                format!("{base_url}/api/v2/chunks/{hash}")
            } else {
                format!("{base_url}/api/blobs/{hash}")
            };
            let done_flag = Arc::clone(&upload_done);
            upload_handles.push(tokio::spawn(async move {
                let resp = c.put(&url).body(bytes).send().await.unwrap();
                assert_eq!(
                    resp.status(),
                    reqwest::StatusCode::OK,
                    "Upload to {url} failed"
                );
                let body: Value = resp.json().await.unwrap();
                if is_chunk {
                    assert_eq!(body["chunkHash"], hash);
                } else {
                    assert_eq!(body["blake3Hash"], hash);
                }
                done_flag.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }));
        }

        // Concurrently fire a vault integrity verification too!
        let verify_client = client.clone();
        let verify_url = format!("{base_url}/api/vault/verify");
        let verify_handle = tokio::spawn(async move {
            let resp = verify_client.post(&verify_url).send().await.unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::OK);
            let body: Value = resp.json().await.unwrap();
            assert_eq!(body["ok"], true);
        });

        // Poll GET /api/library repeatedly WHILE uploads & verify are running!
        let lib_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .unwrap();
        let mut max_lib_ms: u128 = 0;
        let mut completed_while_uploading: usize = 0;
        for _ in 0..10 {
            let t0 = std::time::Instant::now();
            let resp = lib_client
                .get(format!("{base_url}/api/library"))
                .send()
                .await
                .expect("GET /api/library timed out under concurrent upload load!");
            let elapsed_ms = t0.elapsed().as_millis();
            max_lib_ms = max_lib_ms.max(elapsed_ms);
            assert_eq!(resp.status(), reqwest::StatusCode::OK);
            let lib_json: Value = resp.json().await.unwrap();
            assert_eq!(lib_json["characters"].as_array().unwrap().len(), 1);
            if upload_done.load(std::sync::atomic::Ordering::SeqCst) < 4 {
                completed_while_uploading += 1;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        for h in upload_handles {
            h.await.unwrap();
        }
        verify_handle.await.unwrap();
        server_task.abort();

        assert!(
            max_lib_ms < 500,
            "GET /api/library took {max_lib_ms}ms under concurrent 10 MiB blob/chunk uploads (expected < 500ms)!"
        );
        assert!(
            completed_while_uploading > 0,
            "Expected GET /api/library calls to complete concurrently while uploads were in flight"
        );
    }

    /// Builds a minimal PMX 2.0 binary with albedo, SPA sphere map (mode 2), custom toon BMP,
    /// double-sided (0x01) + edge enabled (0x10) flags for testing #156/#157 MMD shader payloads.
    fn build_mmd_textured_pmx() -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]); // utf8, add_uv=0, vert_idx=2, others=1

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, "MMDShaded");
        write_str(&mut buf, "MMDShadedEn");
        write_str(&mut buf, "Comment");
        write_str(&mut buf, "CommentEn");

        // 3 vertices
        buf.extend_from_slice(&3i32.to_le_bytes());
        for i in 0..3 {
            let x = i as f32;
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&(-0.5f32).to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&(-1.0f32).to_le_bytes());
            buf.extend_from_slice(&0.25f32.to_le_bytes());
            buf.extend_from_slice(&0.75f32.to_le_bytes());
            buf.push(0); // BDEF1
            buf.push(0); // bone 0
            buf.extend_from_slice(&1.0f32.to_le_bytes());
        }

        // 3 indices (1 triangle)
        buf.extend_from_slice(&3i32.to_le_bytes());
        for idx in [0u16, 1u16, 2u16] {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        // 3 textures: 0=albedo, 1=spa sphere, 2=custom toon
        buf.extend_from_slice(&3i32.to_le_bytes());
        write_str(&mut buf, r"TEX\body.png");
        write_str(&mut buf, r"TEX\hair.spa");
        write_str(&mut buf, r"TEX\toon01.bmp");

        // 1 material with full MMD shader fields
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "HairMat");
        write_str(&mut buf, "HairMatEn");
        for v in [0.9f32, 0.8, 0.7, 1.0] {
            buf.extend_from_slice(&v.to_le_bytes()); // diffuse
        }
        for v in [0.6f32, 0.5, 0.4] {
            buf.extend_from_slice(&v.to_le_bytes()); // specular
        }
        buf.extend_from_slice(&12.5f32.to_le_bytes()); // specular_strength
        for v in [0.3f32, 0.25, 0.2] {
            buf.extend_from_slice(&v.to_le_bytes()); // ambient
        }
        buf.push(0x01 | 0x10); // draw_flags: double-sided + edge enabled
        for v in [0.1f32, 0.1, 0.15, 0.9] {
            buf.extend_from_slice(&v.to_le_bytes()); // edge_color
        }
        buf.extend_from_slice(&1.25f32.to_le_bytes()); // edge_scale
        buf.push(0); // texture_index = 0
        buf.push(1); // sphere_texture_index = 1
        buf.push(2); // sphere_mode = 2 (Add/.spa)
        buf.push(0); // toon_flag = 0 (custom texture)
        buf.push(2); // toon_index = 2 (TEX/toon01.bmp)
        write_str(&mut buf, "memo");
        buf.extend_from_slice(&3i32.to_le_bytes()); // surface_count

        // 1 bone
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "センター");
        write_str(&mut buf, "Center");
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }
        buf.push(0xFF);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        // 0 morphs, 0 display frames, 0 rigid bodies, 0 joints
        for _ in 0..4 {
            buf.extend_from_slice(&0i32.to_le_bytes());
        }
        buf
    }

    fn minimal_bmp_bytes() -> Vec<u8> {
        let mut bmp = vec![0u8; 58];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1i32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn dual_thumbnails_mmd_textured_preview_zstd_codec_and_async_m3_push() {
        let tmp = TempDir::new().unwrap();
        let pc_vault = tmp.path().join("pc_vault");
        let pc_ws = tmp.path().join("pc_ws");
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        fs::create_dir_all(&nas_ws).unwrap();

        let char_dir = pc_ws.join("安克雷奇").join("晚礼服").join("主版");
        fs::create_dir_all(char_dir.join("TEX")).unwrap();
        fs::create_dir_all(char_dir.join("preview")).unwrap();

        let pmx_bytes = build_mmd_textured_pmx();
        let body_png_v1 = minimal_png_bytes(64, 64);
        let hair_spa_bmp = minimal_bmp_bytes();
        let toon_bmp = minimal_bmp_bytes();
        let preview_render_a = minimal_png_bytes(128, 128);
        let preview_render_b = minimal_png_bytes(256, 256);

        // Multi-frame Zstd .blend triggers M3 chunked storage!
        let mut blend_v1 = Vec::new();
        for f in 0..3u8 {
            let raw = vec![f + 11; 48 * 1024];
            let h = vault_core::CasStore::hash_bytes(&raw);
            let enc = vault_chunks::encode_raw_chunk(h, &raw, true, 3).unwrap();
            blend_v1.extend_from_slice(&enc.payload);
        }

        fs::write(char_dir.join("model.pmx"), &pmx_bytes).unwrap();
        fs::write(char_dir.join("TEX/body.png"), &body_png_v1).unwrap();
        fs::write(char_dir.join("TEX/hair.spa"), &hair_spa_bmp).unwrap();
        fs::write(char_dir.join("TEX/toon01.bmp"), &toon_bmp).unwrap();
        fs::write(char_dir.join("preview/render_front.png"), &preview_render_a).unwrap();
        fs::write(char_dir.join("preview/render_back.png"), &preview_render_b).unwrap();
        fs::write(char_dir.join("scene.blend"), &blend_v1).unwrap();

        let pc_state = Arc::new(
            AppState::initialize_with_options(Some(&pc_vault), Some(&pc_ws), None, "desktop")
                .unwrap(),
        );
        let pc_app = http_server::build_router(Arc::clone(&pc_state), None);

        // Start real mock NAS server
        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&nas_vault),
                Some(&nas_ws),
                Some("secret-tok".to_string()),
                "docker",
            )
            .unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);
        let nas_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_addr = nas_listener.local_addr().unwrap();
        let nas_url = format!("http://{nas_addr}");
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(nas_listener, nas_router).await;
        });

        // 1. Scan & create M3 v2 commit
        let (st, _) = json_request(&pc_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, lib0) = json_request(&pc_app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        let variant_id = lib0["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (st, c1) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/assets/{variant_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": "",
                "versionLabel": "v1.0",
                "message": "MMD textured + chunked blend"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "commit 1 failed: {c1}");
        let c1_id = c1["commit"]["id"].as_str().unwrap().to_string();

        // 2. Dual Preview Images (#157-1): upload slot 0 & slot 1, verify previewImages, delete slot 1 -> fallback to archived thumbnail blob!
        let up0 = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/variants/{variant_id}/thumbnail?slot=0"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(minimal_png_bytes(100, 100)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up0.status(), StatusCode::OK);
        let up0_json: Value = serde_json::from_slice(
            &up0.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(up0_json["slot"], 0);
        assert!(up0_json["previewImages"].as_array().unwrap().len() >= 1);

        let up1 = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/variants/{variant_id}/thumbnail?slot=1"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(minimal_png_bytes(120, 120)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(up1.status(), StatusCode::OK);
        let up1_json: Value = serde_json::from_slice(
            &up1.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(up1_json["slot"], 1);
        assert_eq!(up1_json["previewImages"].as_array().unwrap().len(), 2);
        assert!(up1_json["thumbnailPath"].as_str().unwrap().contains("_2.png"));

        let (st, asset_rec) =
            json_request(&pc_app, "GET", &format!("/api/v2/assets/{variant_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(asset_rec["secondaryThumbnailPath"].as_str().is_some());
        assert_eq!(asset_rec["previewImages"].as_array().unwrap().len(), 2);

        // Delete slot 1 -> secondaryThumbnailPath becomes null, previewImages auto-fills slot 2 from archived thumbnail blob!
        let (st, del1) = json_request(
            &pc_app,
            "DELETE",
            &format!("/api/variants/{variant_id}/thumbnail?slot=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(del1["deleted"], true);
        let imgs_after_del = del1["previewImages"].as_array().unwrap();
        assert_eq!(imgs_after_del.len(), 2);
        assert!(
            imgs_after_del[1].as_str().unwrap().starts_with("/api/blobs/"),
            "Expected archived thumbnail CAS blob fallback in previewImages[1]: {del1}"
        );

        // 3. MMD Textured 3D Preview (#157-2) + BMP/SPA MIME sniffing + Cache-Control
        let (st, p3d) = json_request(
            &pc_app,
            "GET",
            &format!("/api/v2/commits/{c1_id}/preview-3d"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "preview-3d failed: {p3d}");
        let sub0 = &p3d["primary"]["submeshes"][0];
        assert_eq!(sub0["doubleSided"], true);
        assert_eq!(sub0["edgeEnabled"], true);
        assert_eq!(sub0["sphereMode"], 2);
        assert_eq!(sub0["isSharedToon"], false);
        assert_eq!(sub0["sharedToonIndex"], -1);
        assert!((sub0["specularPower"].as_f64().unwrap() - 12.5).abs() < 0.01);

        let tex_url = sub0["textureUrl"].as_str().expect("textureUrl missing");
        let sph_url = sub0["sphereTextureUrl"]
            .as_str()
            .expect("sphereTextureUrl missing");
        let toon_url = sub0["toonTextureUrl"]
            .as_str()
            .expect("toonTextureUrl missing");
        assert!(tex_url.starts_with("/api/blobs/"));
        assert!(sph_url.starts_with("/api/blobs/"));
        assert!(toon_url.starts_with("/api/blobs/"));

        // Fetch SPA (BMP) blob and verify Content-Type + immutable cache header
        let spa_resp = pc_app
            .clone()
            .oneshot(Request::builder().uri(sph_url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(spa_resp.status(), StatusCode::OK);
        assert_eq!(
            spa_resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "image/bmp"
        );
        assert!(spa_resp
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("immutable"));

        // Update ONLY TEX/body.png in commit 2 (same PMX hash!) -> preview-3d MUST resolve new textureUrl despite PMX cache!
        let body_png_v2 = minimal_png_bytes(96, 96);
        fs::write(char_dir.join("TEX/body.png"), &body_png_v2).unwrap();
        // Also change 1 frame of blend_v1 -> blend_v2 to test M3 chunked dedup on push!
        let mut blend_v2 = Vec::new();
        for f in 0..3u8 {
            let raw = vec![if f == 2 { 99 } else { f + 11 }; 48 * 1024];
            let h = vault_core::CasStore::hash_bytes(&raw);
            let enc = vault_chunks::encode_raw_chunk(h, &raw, true, 3).unwrap();
            blend_v2.extend_from_slice(&enc.payload);
        }
        fs::write(char_dir.join("scene.blend"), &blend_v2).unwrap();

        let (st, c2) = json_request(
            &pc_app,
            "POST",
            &format!("/api/v2/assets/{variant_id}/commits"),
            Some(json!({
                "branchName": "main",
                "expectedHeadId": c1_id,
                "versionLabel": "v1.1",
                "message": "Updated texture + 1 blend frame"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "commit 2 failed: {c2}");
        let c2_id = c2["commit"]["id"].as_str().unwrap().to_string();

        let (st, p3d_v2) = json_request(
            &pc_app,
            "GET",
            &format!("/api/v2/commits/{c2_id}/preview-3d"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let tex_url_v2 = p3d_v2["primary"]["submeshes"][0]["textureUrl"]
            .as_str()
            .unwrap();
        assert_ne!(
            tex_url, tex_url_v2,
            "Texture-only commit MUST resolve updated CAS blob URL even with cached PMX geometry!"
        );

        // 4. Direct X-Vault-Codec: zstd verification & corruption rejection (#159-1)
        let raw_payload = vec![0x42u8; 64 * 1024];
        let raw_hash = vault_core::CasStore::hash_bytes(&raw_payload);
        let zstd_payload = vault_chunks::encode_raw_chunk(raw_hash.clone(), &raw_payload, true, 3)
            .unwrap()
            .payload;

        // Corrupt zstd chunk -> MUST be rejected (422)
        let bad_zstd_chunk = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{raw_hash}"))
                    .header("X-Vault-Codec", "zstd")
                    .header("X-Vault-Raw-Size", raw_payload.len().to_string())
                    .body(Body::from(b"NOT_VALID_ZSTD_BYTES".to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_zstd_chunk.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // Wrong raw size header on blob -> MUST be rejected (400)
        let bad_size_blob = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{raw_hash}"))
                    .header("X-Vault-Codec", "zstd")
                    .header("X-Vault-Raw-Size", "12345")
                    .body(Body::from(zstd_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_size_blob.status(), StatusCode::BAD_REQUEST);

        // Valid pre-compressed zstd chunk -> 200 OK and reads back exact uncompressed bytes!
        let ok_zstd_chunk = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{raw_hash}"))
                    .header("X-Vault-Codec", "zstd")
                    .header("X-Vault-Raw-Size", raw_payload.len().to_string())
                    .body(Body::from(zstd_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_zstd_chunk.status(), StatusCode::OK);
        let read_back = pc_state.read_chunk_raw_v2(&raw_hash).unwrap();
        assert_eq!(read_back, raw_payload);

        // Valid pre-compressed zstd blob -> 200 OK and reads back exact uncompressed bytes!
        let ok_zstd_blob = pc_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{raw_hash}"))
                    .header("X-Vault-Codec", "zstd")
                    .header("X-Vault-Raw-Size", raw_payload.len().to_string())
                    .body(Body::from(zstd_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_zstd_blob.status(), StatusCode::OK);
        assert_eq!(pc_state.read_blob_bytes(&raw_hash).unwrap(), raw_payload);

        // 5. Async NAS Push (#159-2): push Commit 1 then Commit 2 via POST /api/sync/push-async & poll /api/v2/jobs/:id!
        let (st, job1_start) = json_request(
            &pc_app,
            "POST",
            "/api/sync/push-async",
            Some(json!({
                "versionId": c1_id,
                "remoteUrl": nas_url,
                "apiToken": "secret-tok"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED, "push-async 1 failed: {job1_start}");
        let job1_id = job1_start["jobId"].as_str().unwrap().to_string();

        let mut job1_final = Value::Null;
        for _ in 0..80 {
            let (st, j) =
                json_request(&pc_app, "GET", &format!("/api/v2/jobs/{job1_id}"), None).await;
            assert_eq!(st, StatusCode::OK);
            let status = j["status"].as_str().unwrap_or("");
            if status == "succeeded" || status == "failed" || status == "cancelled" {
                job1_final = j;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(
            job1_final["status"], "succeeded",
            "Async push job 1 did not succeed: {job1_final}"
        );
        assert_eq!(job1_final["progress"], 1.0);
        assert_eq!(job1_final["result"]["phase"], "done");
        assert!(job1_final["result"]["result"]["uploadedBlobs"].as_u64().unwrap() > 0);

        // Push Commit 2 -> M3 chunked dedup skips shared chunks + unchanged textures!
        let (st, job2_start) = json_request(
            &pc_app,
            "POST",
            "/api/sync/push-async",
            Some(json!({
                "versionId": c2_id,
                "remoteUrl": nas_url,
                "apiToken": "secret-tok"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
        let job2_id = job2_start["jobId"].as_str().unwrap().to_string();

        let mut job2_final = Value::Null;
        for _ in 0..80 {
            let (st, j) =
                json_request(&pc_app, "GET", &format!("/api/v2/jobs/{job2_id}"), None).await;
            assert_eq!(st, StatusCode::OK);
            let status = j["status"].as_str().unwrap_or("");
            if status == "succeeded" || status == "failed" || status == "cancelled" {
                job2_final = j;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(
            job2_final["status"], "succeeded",
            "Async push job 2 did not succeed: {job2_final}"
        );
        assert!(
            job2_final["result"]["skippedItems"].as_u64().unwrap() >= 4,
            "Expected M3 chunked push to skip unchanged chunks & textures: {job2_final}"
        );
        assert!(
            job2_final["result"]["savedBytes"].as_u64().unwrap() > 0,
            "Expected positive savedBytes from M3 dedup: {job2_final}"
        );

        // Verify NAS actually stored Commit 2 cleanly
        let nas_tree = nas_state.get_library_tree().unwrap();
        assert_eq!(nas_tree.characters.len(), 1);
        assert_eq!(nas_tree.characters[0].skins[0].variants[0].version_count, 2);

        nas_task.abort();
    }

    #[tokio::test]
    async fn reference_library_crud_dedup_filtering_history_and_source_dir_import() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let local_refs = tmp.path().join("local_turnaround");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&local_refs).unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 1. Capabilities advertises supportsReferences = true
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["supportsReferences"], true);

        // Create a custom category for reference sheets
        let (st, cat) = json_request(
            &app,
            "POST",
            "/api/v2/categories",
            Some(json!({ "name": "原画三视图", "kind": "reference", "color": "#f472b6" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let cat_id = cat["id"].as_str().unwrap().to_string();

        // 2. Create empty shell reference set (browser/MCP workflow)
        let (st, created) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "安克雷奇 睡衣三视图",
                "characterName": "安克雷奇",
                "refType": "turnaround",
                "tags": ["三视图", "睡衣"],
                "notes": "主设正面与侧面比例参考",
                "categoryIds": [cat_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create ref failed: {created}");
        let ref_id = created["assetId"].as_str().unwrap().to_string();
        assert_eq!(created["refType"], "turnaround");
        assert_eq!(created["characterName"], "安克雷奇");
        assert_eq!(created["imageCount"], 0);
        assert_eq!(created["categoryIds"], json!([cat_id]));

        // Must NOT create fake characters in /api/library, while /api/v2/assets exposes kind='reference' & real characterName!
        let (st, lib) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(lib["characters"].as_array().unwrap().len(), 0);

        let (st, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(st, StatusCode::OK);
        let ref_asset = assets
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == ref_id)
            .expect("reference asset missing from /api/v2/assets");
        assert_eq!(ref_asset["kind"], "reference");
        assert_eq!(ref_asset["characterName"], "安克雷奇");

        // 3. Upload 2 distinct PNG sheets -> previewImages.len() == 2 + probed dimensions!
        let img1 = minimal_png_bytes(1024, 1536);
        let img2 = minimal_png_bytes(2048, 1536);
        let img3 = minimal_png_bytes(1200, 1200);

        let r1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/references/{ref_id}/images?fileName=front.png"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(img1.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::CREATED);
        let r1_json: Value =
            serde_json::from_slice(&r1.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(r1_json["imageCount"], 1);
        assert_eq!(r1_json["previewImages"].as_array().unwrap().len(), 1);
        assert_eq!(r1_json["images"][0]["width"], 1024);
        assert_eq!(r1_json["images"][0]["height"], 1536);
        assert_eq!(r1_json["images"][0]["format"], "PNG");
        let img1_url = r1_json["images"][0]["url"].as_str().unwrap().to_string();
        assert!(img1_url.starts_with("/api/blobs/"));

        let r2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/references/{ref_id}/images?fileName=side_back.png"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(img2.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::CREATED);
        let r2_json: Value =
            serde_json::from_slice(&r2.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(r2_json["imageCount"], 2);
        assert_eq!(r2_json["versionCount"], 2);
        assert_eq!(r2_json["previewImages"].as_array().unwrap().len(), 2);

        // 4. Duplicate image upload (same bytes as img1) -> deduplicated without inflating imageCount/versionCount!
        let r_dup = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/references/{ref_id}/images?fileName=front_copy.png"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(img1.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_dup.status(), StatusCode::CREATED);
        let r_dup_json: Value =
            serde_json::from_slice(&r_dup.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(r_dup_json["imageCount"], 2);
        assert_eq!(r_dup_json["versionCount"], 2);

        // 5. Same filename (`front.png`) with DIFFERENT bytes -> disambiguated to `front_2.png`!
        let r3 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/references/{ref_id}/images?fileName=front.png"))
                    .header("Content-Type", "image/png")
                    .body(Body::from(img3))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::CREATED);
        let r3_json: Value =
            serde_json::from_slice(&r3.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(r3_json["imageCount"], 3);
        let file_to_delete = r3_json["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["fileName"] == "front_2.png")
            .expect("Expected filename collision disambiguation to front_2.png")["fileId"]
            .as_str()
            .unwrap()
            .to_string();

        // 6. Create second reference set from local `sourceDir` (lock-free CAS staging)
        fs::write(local_refs.join("outfit_a.png"), minimal_png_bytes(800, 600)).unwrap();
        fs::write(local_refs.join("outfit_b.bmp"), minimal_bmp_bytes()).unwrap();
        let (st, dir_ref) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "纳西莫夫 服装细节",
                "characterName": "纳西莫夫",
                "refType": "outfit",
                "tags": ["礼服"],
                "sourceDir": local_refs.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "sourceDir ref failed: {dir_ref}");
        assert_eq!(dir_ref["imageCount"], 2);
        assert_eq!(dir_ref["previewImages"].as_array().unwrap().len(), 2);

        // 7. Filter GET /api/v2/references by character, refType, q, tag, categoryId
        let (st, list_all) = json_request(&app, "GET", "/api/v2/references", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_all["total"], 2);
        assert!(list_all["characters"].as_array().unwrap().len() >= 2);
        assert!(list_all["refTypes"].as_array().unwrap().len() == 2);

        let (st, list_filtered) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references?refType=turnaround&categoryId={cat_id}&q=front"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_filtered["total"], 1);
        assert_eq!(list_filtered["references"][0]["assetId"], ref_id);

        // 8. PATCH /api/v2/references/:id updates metadata cleanly
        let (st, patched) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/references/{ref_id}"),
            Some(json!({
                "title": "安克雷奇 睡衣精修三视图",
                "refType": "hair",
                "tags": ["三视图", "精修"],
                "notes": "已补充后发细节"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "patch ref failed: {patched}");
        assert_eq!(patched["title"], "安克雷奇 睡衣精修三视图");
        assert_eq!(patched["refType"], "hair");
        assert_eq!(patched["notes"], "已补充后发细节");
        assert_eq!(patched["tags"], json!(["三视图", "精修"]));

        // 9. DELETE /api/v2/references/:id/images/:fileId records a new commit preserving history!
        let (st, after_del) = json_request(
            &app,
            "DELETE",
            &format!("/api/v2/references/{ref_id}/images/{file_to_delete}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "delete ref image failed: {after_del}");
        assert_eq!(after_del["imageCount"], 2);
        assert_eq!(after_del["versionCount"], 4);
        assert_eq!(after_del["previewImages"].as_array().unwrap().len(), 2);

        // 10. Serve blob URL directly -> 200 OK image/png
        let blob_resp = app
            .clone()
            .oneshot(Request::builder().uri(&img1_url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(blob_resp.status(), StatusCode::OK);
        assert_eq!(
            blob_resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "image/png"
        );

        // Delete the populated set with its history while keeping the other set and its shared blob.
        let (st, deleted) = json_request(
            &app, "DELETE", &format!("/api/v2/references/{ref_id}"), None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "delete set failed: {deleted}");
        assert_eq!(deleted["deleted"], true);
        let (st, list) = json_request(&app, "GET", "/api/v2/references", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list["total"], 1);
        assert_ne!(list["references"][0]["assetId"], ref_id);
        let (st, _) = json_request(
            &app, "DELETE", &format!("/api/v2/references/{ref_id}"), None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn reference_versions_skin_subclassification_replace_and_non_destructive_rollback() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let work_root = tmp.path().join("models");
        fs::create_dir_all(&work_root).unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&work_root)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        let make_png = |w: u32, h: u32, marker: u8| -> Vec<u8> {
            let mut b = Vec::new();
            b.extend_from_slice(b"\x89PNG\r\n\x1a\n");
            b.extend_from_slice(&13u32.to_be_bytes());
            b.extend_from_slice(b"IHDR");
            b.extend_from_slice(&w.to_be_bytes());
            b.extend_from_slice(&h.to_be_bytes());
            b.extend_from_slice(&[8, 6, 0, 0, 0]);
            b.extend_from_slice(&[0, 0, 0, marker]);
            b
        };
        let front_v1 = make_png(1024, 1024, 11);
        let side_v1 = make_png(1024, 1024, 22);
        let front_v2 = make_png(2048, 1536, 33);

        // 1. Create 3 reference sets under same character with different skins + unassigned skin
        let (st, ref_pajama) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "安克雷奇 睡衣三视图",
                "characterName": "安克雷奇",
                "skinName": "睡衣",
                "refType": "turnaround",
                "tags": ["三视图"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create pajama ref failed: {ref_pajama}");
        assert_eq!(ref_pajama["skinName"], "睡衣");
        let ref_id = ref_pajama["assetId"].as_str().unwrap().to_string();

        let (st, ref_wedding) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "安克雷奇 婚纱设定",
                "characterName": "安克雷奇",
                "skinName": "婚纱",
                "refType": "outfit"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let wedding_id = ref_wedding["assetId"].as_str().unwrap().to_string();

        let (st, ref_unassigned) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "安克雷奇 通用脸部参考",
                "characterName": "安克雷奇",
                "refType": "face"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(ref_unassigned["skinName"], "");
        let unassigned_id = ref_unassigned["assetId"].as_str().unwrap().to_string();

        // 2. Verify skin facets (`skins`, `skinsByCharacter`) & `skin` / `__none__` filtering
        let (st, list_all) = json_request(&app, "GET", "/api/v2/references", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_all["total"], 3);
        assert_eq!(list_all["skins"], json!(["婚纱", "睡衣"]));
        assert_eq!(
            list_all["skinsByCharacter"]["安克雷奇"],
            json!(["婚纱", "睡衣"])
        );

        let (st, list_pajama) = json_request(
            &app,
            "GET",
            "/api/v2/references?character=%E5%AE%89%E5%85%8B%E9%9B%B7%E5%A5%87&skin=%E7%9D%A1%E8%A1%A3",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_pajama["total"], 1);
        assert_eq!(list_pajama["references"][0]["assetId"], ref_id);
        // Facet tree remains populated even when filtered!
        assert_eq!(
            list_pajama["skinsByCharacter"]["安克雷奇"],
            json!(["婚纱", "睡衣"])
        );

        let (st, list_none_skin) = json_request(
            &app,
            "GET",
            "/api/v2/references?character=%E5%AE%89%E5%85%8B%E9%9B%B7%E5%A5%87&skin=__none__",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_none_skin["total"], 1);
        assert_eq!(list_none_skin["references"][0]["assetId"], unassigned_id);

        // PATCH updates skinName cleanly
        let (st, patched) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/references/{unassigned_id}"),
            Some(json!({ "skinName": "默认皮肤" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(patched["skinName"], "默认皮肤");

        // 3. Upload v1 images (`front.png`, `side.png`)
        let upload_img = |uri: String, bytes: Vec<u8>| {
            let app = app.clone();
            async move {
                let req = Request::builder()
                    .method("POST")
                    .uri(&uri)
                    .header("content-type", "image/png")
                    .body(Body::from(bytes))
                    .unwrap();
                let resp = app.oneshot(req).await.unwrap();
                let status = resp.status();
                let raw = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                (status, val)
            }
        };

        let (st, up1) = upload_img(
            format!("/api/v2/references/{ref_id}/images?fileName=front.png&versionLabel=v1.0&message=v1_front"),
            front_v1.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "up1 failed: {up1}");
        let front_v1_hash = up1["images"][0]["blake3Hash"].as_str().unwrap().to_string();

        let (st, up2) = upload_img(
            format!("/api/v2/references/{ref_id}/images?fileName=side.png&versionLabel=v1.1&message=v1_side"),
            side_v1.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "up2 failed: {up2}");
        assert_eq!(up2["imageCount"], 2);
        let ver_v1_1_id = up2["activeVersionId"].as_str().unwrap().to_string();

        // 4. Replace `front.png` in-place via `replaceExisting=true` -> creates v2.0 WITHOUT losing v1.1!
        let (st, up_replace) = upload_img(
            format!(
                "/api/v2/references/{ref_id}/images?fileName=front.png&replaceExisting=true&versionLabel=v2.0&message=redraw_front"
            ),
            front_v2.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "replace upload failed: {up_replace}");
        assert_eq!(up_replace["imageCount"], 2);
        assert_eq!(up_replace["activeVersionLabel"], "v2.0");
        let replaced_front = up_replace["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|img| img["fileName"] == "front.png")
            .expect("front.png should be replaced in place without _2 suffix");
        assert_eq!(replaced_front["width"], 2048);
        assert_eq!(replaced_front["height"], 1536);
        let front_v2_hash = replaced_front["blake3Hash"].as_str().unwrap().to_string();
        assert_ne!(front_v2_hash, front_v1_hash);

        // 5. GET /api/v2/references/:id/versions returns newest-first timeline
        let (st, ver_list) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references/{ref_id}/versions"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "list versions failed: {ver_list}");
        assert_eq!(ver_list["skinName"], "睡衣");
        assert_eq!(ver_list["activeVersionLabel"], "v2.0");
        let versions_arr = ver_list["versions"].as_array().unwrap();
        assert_eq!(versions_arr.len(), 3);
        assert_eq!(versions_arr[0]["versionLabel"], "v2.0");
        assert_eq!(versions_arr[0]["isCurrent"], true);
        assert_eq!(versions_arr[1]["versionId"], ver_v1_1_id);
        assert_eq!(versions_arr[1]["isCurrent"], false);

        // 6. GET /api/v2/references/:id/versions/:versionId inspects v1.1 historical bytes cleanly
        let (st, hist_detail) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references/{ref_id}/versions/{ver_v1_1_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "get version detail failed: {hist_detail}");
        assert_eq!(hist_detail["isCurrent"], false);
        assert_eq!(hist_detail["imageCount"], 2);
        let hist_front = hist_detail["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|img| img["fileName"] == "front.png")
            .unwrap();
        assert_eq!(hist_front["blake3Hash"], front_v1_hash);
        assert_eq!(hist_front["width"], 1024);
        assert_eq!(hist_front["height"], 1024);

        // Cross-asset version lookup MUST return 404
        let (st, _) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references/{wedding_id}/versions/{ver_v1_1_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        // 7. POST /api/v2/references/:id/versions creates explicit release snapshot
        let (st, snap) = json_request(
            &app,
            "POST",
            &format!("/api/v2/references/{ref_id}/versions"),
            Some(json!({
                "versionLabel": "v2.0-final",
                "message": "定稿快照",
                "isRelease": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create snapshot failed: {snap}");
        assert_eq!(snap["activeVersionLabel"], "v2.0-final");
        assert_eq!(snap["versionCount"], 4);

        // 8. PATCH /api/v2/references/:id/versions/:versionId updates annotation & release flag
        let (st, patched_ver) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/references/{ref_id}/versions/{ver_v1_1_id}"),
            Some(json!({
                "versionLabel": "v1.1-baseline",
                "message": "初版三视图基线",
                "isRelease": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "patch version failed: {patched_ver}");
        assert_eq!(patched_ver["versionLabel"], "v1.1-baseline");
        assert_eq!(patched_ver["message"], "初版三视图基线");
        assert_eq!(patched_ver["isRelease"], true);

        // 9. POST /api/v2/references/:id/versions/:versionId/restore performs non-destructive rollback
        let (st, restored) = json_request(
            &app,
            "POST",
            &format!("/api/v2/references/{ref_id}/versions/{ver_v1_1_id}/restore"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "restore version failed: {restored}");
        assert_eq!(restored["versionCount"], 5);
        assert_eq!(restored["imageCount"], 2);
        let restored_front = restored["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|img| img["fileName"] == "front.png")
            .unwrap();
        assert_eq!(restored_front["blake3Hash"], front_v1_hash);
        assert_eq!(restored_front["width"], 1024);
        assert_eq!(
            restored["coverUrl"],
            format!("/api/blobs/{front_v1_hash}")
        );

        // All 5 versions remain in history and newest restore commit carries default restore message
        let (st, final_vers) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references/{ref_id}/versions"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let final_arr = final_vers["versions"].as_array().unwrap();
        assert_eq!(final_arr.len(), 5);
        assert_eq!(final_arr[0]["isCurrent"], true);
        assert_eq!(final_arr[0]["message"], "恢复自版本 v1.1-baseline");
        assert!(final_arr.iter().any(|v| v["versionLabel"] == "v2.0-final" && v["isRelease"] == true));
    }

    #[tokio::test]
    async fn http_reference_image_removal_history_prune_and_local_copy_independence() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let local_downloads = tmp.path().join("local_downloads").join("J7");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&local_downloads).unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        // Two distinct PNG payloads: one exclusive to J7 (removed later), one shared across two sets
        let mut img_excl = minimal_png_bytes(800, 600);
        img_excl.extend_from_slice(b"J7_EXCLUSIVE_REMOVED_IMAGE_PAYLOAD_1234567890");
        let mut img_shared = minimal_png_bytes(1024, 1024);
        img_shared.extend_from_slice(b"SHARED_ACROSS_SETS_IMAGE_PAYLOAD_ABCDEFGHIJ");

        // Simulate two independent local download copies outside vault (like the real J7 clue)
        let local_copy_1 = local_downloads.join("copy1_excl.png");
        let local_copy_2 = local_downloads.join("copy2_excl.png");
        fs::write(&local_copy_1, &img_excl).unwrap();
        fs::write(&local_copy_2, &img_excl).unwrap();

        // Create Reference Set A ("J7") and Reference Set B ("OtherSet")
        let (st, ref_a) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({ "title": "J7 参考图", "characterName": "J7", "skinName": "原皮", "refType": "concept" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let ref_a_id = ref_a["assetId"].as_str().unwrap().to_string();

        let (st, ref_b) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({ "title": "其他图集", "characterName": "Other", "skinName": "原皮", "refType": "concept" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let ref_b_id = ref_b["assetId"].as_str().unwrap().to_string();

        let upload_img = |uri: String, bytes: Vec<u8>| {
            let app_clone = app.clone();
            async move {
                let resp = app_clone
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri(&uri)
                            .header("content-type", "image/png")
                            .body(Body::from(bytes))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = resp.status();
                let b = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
                (status, val)
            }
        };

        // Upload img_excl (v1.0) and img_shared (v1.1) to J7; upload img_shared to OtherSet
        let (st, a_v1) = upload_img(
            format!("/api/v2/references/{ref_a_id}/images?fileName=excl.png&versionLabel=v1.0"),
            img_excl.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v1_0_id = a_v1["activeVersionId"].as_str().unwrap().to_string();
        let excl_hash = a_v1["images"][0]["blake3Hash"].as_str().unwrap().to_string();

        let (st, a_v2) = upload_img(
            format!("/api/v2/references/{ref_a_id}/images?fileName=shared.png&versionLabel=v1.1"),
            img_shared.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v1_1_id = a_v2["activeVersionId"].as_str().unwrap().to_string();
        let excl_file_id_in_v1_1 = a_v2["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|im| im["fileName"] == "excl.png")
            .unwrap()["fileId"]
            .as_str()
            .unwrap()
            .to_string();
        let shared_hash = a_v2["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|im| im["fileName"] == "shared.png")
            .unwrap()["blake3Hash"]
            .as_str()
            .unwrap()
            .to_string();

        let (st, _b_v1) = upload_img(
            format!("/api/v2/references/{ref_b_id}/images?fileName=shared.png"),
            img_shared.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        // Remove excl.png from J7 -> creates v1.2; current view hides excl.png, historical blob & local copies remain
        let (st, a_after_rm) = json_request(
            &app,
            "DELETE",
            &format!("/api/v2/references/{ref_a_id}/images/{excl_file_id_in_v1_1}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "remove image failed: {a_after_rm}");
        assert_eq!(a_after_rm["imageCount"], 1);
        let v1_2_id = a_after_rm["activeVersionId"].as_str().unwrap().to_string();

        // Confirm historical excl.png blob is still reachable before history prune
        let blob_before = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{excl_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_before.status(), StatusCode::OK);

        // Dry-run history delete targeting all 3 versions -> protects v1.2 (current/HEAD), marks v1.0 & v1.1 deletable
        let (st, dry) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{ref_a_id}/versions/delete"),
            Some(json!({
                "versionIds": [v1_0_id, v1_1_id, v1_2_id],
                "dryRun": true,
                "runGc": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "dry run failed: {dry}");
        assert_eq!(dry["protected"].as_array().unwrap().len(), 1);
        assert_eq!(dry["protected"][0]["versionId"], v1_2_id);
        assert_eq!(dry["deletable"].as_array().unwrap().len(), 2);
        assert!(dry["estimatedReclaimableBytes"].as_u64().unwrap() > 0);
        assert!(dry["sharedProtectedFiles"].as_u64().unwrap() >= 1);

        // Attempting real delete including v1.2 MUST return 409 PROTECTED_VERSION
        let (st, err_resp) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{ref_a_id}/versions/delete"),
            Some(json!({
                "versionIds": [v1_0_id, v1_2_id],
                "dryRun": false,
                "runGc": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(err_resp["errorCode"], "PROTECTED_VERSION");

        // Real delete of old history versions [v1.0, v1.1] -> reclaims exclusive excl.png, protects shared.png & local copies!
        let (st, del_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{ref_a_id}/versions/delete"),
            Some(json!({
                "versionIds": [v1_0_id, v1_1_id],
                "dryRun": false,
                "runGc": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "real history delete failed: {del_res}");
        assert_eq!(del_res["deletedVersionIds"].as_array().unwrap().len(), 2);
        assert!(del_res["removedBlobs"].as_u64().unwrap() >= 1);
        assert!(del_res["reclaimedBytes"].as_u64().unwrap() > 0);

        // excl.png blob is now gone (404), shared.png is still 200, AND both local download copies remain intact!
        let blob_after = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{excl_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_after.status(), StatusCode::NOT_FOUND);

        let shared_after = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{shared_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(shared_after.status(), StatusCode::OK);
        assert_eq!(fs::read(&local_copy_1).unwrap(), img_excl);
        assert_eq!(fs::read(&local_copy_2).unwrap(), img_excl);

        // Deleting refA immediately sweeps only exclusive blobs (shared.png protected by refB)
        let (st, _) = json_request(&app, "DELETE", &format!("/api/v2/references/{ref_a_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        let shared_still_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{shared_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(shared_still_ok.status(), StatusCode::OK);

        // Deleting refB immediately sweeps shared.png too (0 blobs remaining)
        let (st, _) = json_request(&app, "DELETE", &format!("/api/v2/references/{ref_b_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        let shared_gone = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{shared_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(shared_gone.status(), StatusCode::NOT_FOUND);
        let (st, verify) = json_request(&app, "POST", "/api/vault/verify", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(verify["ok"], true);
        assert_eq!(verify["checkedBlobs"], 0);
    }

    #[tokio::test]
    async fn http_ai_ref_resolve_compact_and_legacy_formats() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let var_dir = workspace.join("安克雷奇_睡衣");
        fs::create_dir_all(&var_dir).unwrap();
        fs::write(var_dir.join("model.pmx"), build_synthetic_pmx("body.png", 1.0, false)).unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        // Seed model variant with 2 versions
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, lib) = json_request(&app, "GET", "/api/library", None).await;
        let variant_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, mv1) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "初版", "versionLabel": "v1.0" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let mv1_id = mv1["id"].as_str().unwrap().to_string();

        // Seed reference set with 2 versions
        let (st, ref_set) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({ "title": "安克雷奇三视图", "characterName": "安克雷奇", "skinName": "睡衣", "refType": "turnaround" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let ref_id = ref_set["assetId"].as_str().unwrap().to_string();

        let upload_img = |uri: String, bytes: Vec<u8>| {
            let app_clone = app.clone();
            async move {
                let resp = app_clone
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri(&uri)
                            .header("content-type", "image/png")
                            .body(Body::from(bytes))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = resp.status();
                let b = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
                (status, val)
            }
        };

        let mut png1 = minimal_png_bytes(1024, 1024);
        png1.extend_from_slice(b"FRONT_V1");
        let mut png2 = minimal_png_bytes(1280, 720);
        png2.extend_from_slice(b"SIDE_V2");

        let (st, up1) = upload_img(
            format!("/api/v2/references/{ref_id}/images?fileName=front.png&versionLabel=v1.0"),
            png1,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let rv1_id = up1["activeVersionId"].as_str().unwrap().to_string();
        let rf1_id = up1["images"][0]["fileId"].as_str().unwrap().to_string();
        let rf1_hash = up1["images"][0]["blake3Hash"].as_str().unwrap().to_string();

        let (st, up2) = upload_img(
            format!("/api/v2/references/{ref_id}/images?fileName=side.png&versionLabel=v1.1"),
            png2,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let side_file = up2["images"]
            .as_array()
            .unwrap()
            .iter()
            .find(|im| im["fileName"] == "side.png")
            .unwrap();
        let side_file_id = side_file["fileId"].as_str().unwrap().to_string();
        let side_hash = side_file["blake3Hash"].as_str().unwrap().to_string();

        let ref_short = &ref_id[..8];
        let rv1_short = &rv1_id[..8];
        let rf1_short = &rf1_id[..8];
        let side_short = &side_file_id[..8];
        let var_short = &variant_id[..8];
        let mv1_short = &mv1_id[..8];

        // 1. Compact current reference image ref vs legacy reference image ref
        let compact_cur = format!("mmd-vault://r/{ref_short}/{side_short} | 安克雷奇三视图/side.png");
        let legacy_cur = format!(
            "mmd-vault://reference/{ref_id}/{side_file_id} | 安克雷奇三视图/side.png [character=安克雷奇, skin=睡衣, refType=turnaround, assetId={ref_id}, fileId={side_file_id}, blake3={side_hash}]"
        );
        assert!(compact_cur.len() * 2 < legacy_cur.len(), "compact ref must be < 50% of legacy ref length");

        let (st1, res_compact) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": compact_cur })),
        )
        .await;
        let (st2, res_legacy) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": legacy_cur })),
        )
        .await;
        assert_eq!(st1, StatusCode::OK, "compact resolve failed: {res_compact}");
        assert_eq!(st2, StatusCode::OK, "legacy resolve failed: {res_legacy}");
        assert_eq!(res_compact["isLegacyFormat"], false);
        assert_eq!(res_legacy["isLegacyFormat"], true);
        assert_eq!(res_compact["assetId"], ref_id);
        assert_eq!(res_legacy["assetId"], ref_id);
        assert_eq!(res_compact["fileId"], side_file_id);
        assert_eq!(res_legacy["fileId"], side_file_id);
        assert_eq!(res_compact["blake3Hash"], side_hash);
        assert_eq!(res_legacy["blake3Hash"], side_hash);
        assert_eq!(res_compact["url"], format!("/api/blobs/{side_hash}"));
        assert_eq!(res_legacy["url"], format!("/api/blobs/{side_hash}"));

        // 2. Historical reference image ref (compact @ver8 vs legacy @v1.0 [versionId=...])
        let compact_hist = format!("mmd-vault://r/{ref_short}@{rv1_short}/{rf1_short} | 安克雷奇三视图@v1.0/front.png");
        let legacy_hist = format!(
            "mmd-vault://reference/{ref_id}@v1.0/{rf1_id} | 安克雷奇三视图/front.png [character=安克雷奇, skin=睡衣, refType=turnaround, assetId={ref_id}, versionId={rv1_id}, fileId={rf1_id}, blake3={rf1_hash}]"
        );
        let (st3, r_ch) = json_request(&app, "POST", "/api/v2/refs/resolve", Some(json!({ "ref": compact_hist }))).await;
        let (st4, r_lh) = json_request(&app, "POST", "/api/v2/refs/resolve", Some(json!({ "ref": legacy_hist }))).await;
        assert_eq!(st3, StatusCode::OK);
        assert_eq!(st4, StatusCode::OK);
        assert_eq!(r_ch["versionId"], rv1_id);
        assert_eq!(r_lh["versionId"], rv1_id);
        assert_eq!(r_ch["fileId"], rf1_id);
        assert_eq!(r_lh["fileId"], rf1_id);
        assert_eq!(r_ch["blake3Hash"], rf1_hash);
        assert_eq!(r_lh["blake3Hash"], rf1_hash);

        // 3. Resilient fallback: unversioned ref pointing to rf1_id from v1.0 still resolves after v1.1 was created!
        let stale_unversioned = format!("mmd-vault://r/{ref_short}/{rf1_short}");
        let (st_fb, r_fb) = json_request(
            &app,
            "GET",
            &format!("/api/v2/refs/resolve?ref={}", stale_unversioned.replace("://", "%3A%2F%2F").replace('/', "%2F")),
            None,
        )
        .await;
        assert_eq!(st_fb, StatusCode::OK, "cross-version fallback failed: {r_fb}");
        assert_eq!(r_fb["versionId"], rv1_id);
        assert_eq!(r_fb["fileId"], rf1_id);
        assert_eq!(r_fb["blake3Hash"], rf1_hash);

        // 4. Compact & legacy model asset and version refs
        let (st_a1, r_a1) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": format!("mmd-vault://a/{var_short} | 安克雷奇/睡衣 (v1.0)") })),
        )
        .await;
        let (st_a2, r_a2) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": format!("mmd-vault://asset/{variant_id} | 安克雷奇 / 睡衣 [kind=model, version=v1.0, versionId={mv1_id}]") })),
        )
        .await;
        assert_eq!(st_a1, StatusCode::OK);
        assert_eq!(st_a2, StatusCode::OK);
        assert_eq!(r_a1["assetId"], r_a2["assetId"]);

        let (st_v1, r_v1) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": format!("mmd-vault://v/{var_short}@{mv1_short} | 安克雷奇/睡衣@v1.0") })),
        )
        .await;
        let (st_v2, r_v2) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": format!("mmd-vault://version/{variant_id}@v1.0 | 安克雷奇 / 睡衣 [variantId={variant_id}, versionId={mv1_id}]") })),
        )
        .await;
        assert_eq!(st_v1, StatusCode::OK);
        assert_eq!(st_v2, StatusCode::OK);
        assert_eq!(r_v1["versionId"], mv1_id);
        assert_eq!(r_v2["versionId"], mv1_id);
    }

    #[tokio::test]
    async fn http_concurrent_upload_protected_from_delete_and_gc_and_legacy_asset_ref_after_prune() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        let var_dir = workspace.join("信浓_赛车服");
        fs::create_dir_all(&var_dir).unwrap();

        let pmx_v1 = build_synthetic_pmx("tex/a.png", 1.0, false);
        let pmx_v2 = build_synthetic_pmx("tex/a.png", 2.0, true);
        let pmx_v1_hash = vault_core::CasStore::hash_bytes(&pmx_v1);
        fs::write(var_dir.join("shinano.pmx"), &pmx_v1).unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        // Create v1.0 & v1.1 on variant
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, lib) = json_request(&app, "GET", "/api/library", None).await;
        let variant_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (st, v1) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "v1", "versionLabel": "v1.0" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v1_id = v1["id"].as_str().unwrap().to_string();

        fs::write(var_dir.join("shinano.pmx"), &pmx_v2).unwrap();
        let (st, v2) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "v2", "versionLabel": "v1.1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v2_id = v2["id"].as_str().unwrap().to_string();

        // 1. Client A starts multi-step sync: uploads a fresh blob + fresh chunk AND checks existing pmx_v1_hash
        let inflight_blob = b"INFLIGHT_HTTP_SYNC_BLOB_DATA_2026".to_vec();
        let inflight_blob_hash = vault_core::CasStore::hash_bytes(&inflight_blob);
        let put_blob_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{inflight_blob_hash}"))
                    .body(Body::from(inflight_blob.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_blob_resp.status(), StatusCode::OK);

        let inflight_chunk = b"INFLIGHT_HTTP_SYNC_CHUNK_DATA_2026".to_vec();
        let inflight_chunk_hash = vault_core::CasStore::hash_bytes(&inflight_chunk);
        let put_chunk_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/chunks/{inflight_chunk_hash}"))
                    .body(Body::from(inflight_chunk.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_chunk_resp.status(), StatusCode::OK);

        // Client A probes pmx_v1_hash via /api/blobs/check -> NAS reports existing AND pins it!
        let (st, chk) = json_request(
            &app,
            "POST",
            "/api/blobs/check",
            Some(json!({ "hashes": [pmx_v1_hash] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(chk["existing"].as_array().unwrap().len(), 1);

        // 2. Client B deletes old history v1.0 AND runs full GC while Client A hasn't committed yet!
        let (st, del) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{variant_id}/versions/delete"),
            Some(json!({ "versionIds": [v1_id], "dryRun": false, "runGc": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "delete v1 failed: {del}");
        assert_eq!(del["deletedVersionIds"], json!([v1_id]));

        let (st, gc) = json_request(
            &app,
            "POST",
            "/api/v2/vault/gc",
            Some(json!({ "dryRun": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "gc failed: {gc}");

        // 3. ALL 3 in-flight / checked objects MUST still be intact!
        let r_b = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{inflight_blob_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_b.status(), StatusCode::OK, "in-flight uploaded blob must survive concurrent delete/GC");

        let r_c = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/chunks/{inflight_chunk_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_c.status(), StatusCode::OK, "in-flight uploaded chunk must survive concurrent delete/GC");

        let r_p = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{pmx_v1_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_p.status(), StatusCode::OK, "check_blobs-pinned hash must survive concurrent delete/GC");

        // 4. Client A completes sync/receive-version using both inflight_blob_hash and pmx_v1_hash!
        let synced_ver_id = uuid::Uuid::new_v4().to_string();
        let (st, recv) = json_request(
            &app,
            "POST",
            "/api/sync/receive-version",
            Some(json!({
                "characterName": "SyncedChar",
                "skinName": "SyncedSkin",
                "variantName": "SyncedVar",
                "workDir": "/synced/var",
                "versionId": synced_ver_id,
                "branchName": "main",
                "versionLabel": "v1.0",
                "message": "concurrent upload finalized safely",
                "isRelease": false,
                "sourceType": "snapshot",
                "files": [
                    { "relPath": "new.txt", "absSourcePath": "", "role": "other", "blake3Hash": inflight_blob_hash, "rawSize": inflight_blob.len() },
                    { "relPath": "reused.pmx", "absSourcePath": "", "role": "pmx", "blake3Hash": pmx_v1_hash, "rawSize": pmx_v1.len() }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "receive-version after concurrent delete/GC failed: {recv}");

        // 5. Legacy `mmd-vault://asset/<uuid> | ... [versionId=<pruned_v1_id>]` gracefully falls back to active v1.1!
        let legacy_asset_ref_with_pruned_ver = format!(
            "mmd-vault://asset/{variant_id} | 信浓 / 赛车服 / 信浓_赛车服 [kind=model, version=v1.0, versionId={v1_id}, dir=/old]"
        );
        let (st, resolved_legacy) = json_request(
            &app,
            "POST",
            "/api/v2/refs/resolve",
            Some(json!({ "ref": legacy_asset_ref_with_pruned_ver })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "legacy asset ref fallback failed: {resolved_legacy}");
        assert_eq!(resolved_legacy["assetId"], variant_id);
        assert_eq!(resolved_legacy["versionId"], v2_id);
        assert_eq!(resolved_legacy["isLegacyFormat"], true);

        // 6. Verify vault integrity AND verify restarting/upgrading AppState does NOT auto-delete anything!
        let (st, ver_before) = json_request(&app, "POST", "/api/vault/verify", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ver_before["ok"], true);
        let blobs_before = ver_before["checkedBlobs"].as_u64().unwrap();
        assert!(blobs_before >= 3);

        drop(app);
        drop(state);

        let reopened_state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let reopened_app = http_server::build_router(reopened_state, None);
        let (st, ver_after) = json_request(&reopened_app, "POST", "/api/vault/verify", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ver_after["ok"], true);
        assert_eq!(ver_after["checkedBlobs"].as_u64().unwrap(), blobs_before);
    }

    #[tokio::test]
    async fn reference_type_labels_rename_preserves_refs_filtering_settings_and_restart_persistence() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 1. Default reference type labels include outfit -> 服装细节
        let (st, initial_labels) =
            json_request(&app, "GET", "/api/v2/references/type-labels", None).await;
        assert_eq!(st, StatusCode::OK, "get type-labels failed: {initial_labels}");
        assert_eq!(initial_labels["labels"]["outfit"], "服装细节");
        assert_eq!(initial_labels["defaults"]["outfit"], "服装细节");

        // 2. Create custom category + existing outfit & turnaround reference sets + upload image
        let (st, cat) = json_request(
            &app,
            "POST",
            "/api/v2/categories",
            Some(json!({ "name": "原分组", "color": "#38bdf8" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create category failed: {cat}");
        let cat_id = cat["id"].as_str().unwrap().to_string();

        let (st, outfit_ref) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "信浓礼服实拍",
                "characterName": "信浓",
                "skinName": "礼服",
                "refType": "outfit",
                "tags": ["比例", "涂装"],
                "categoryIds": [cat_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create outfit ref failed: {outfit_ref}");
        let outfit_id = outfit_ref["assetId"].as_str().unwrap().to_string();

        let upload_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/references/{outfit_id}/images?fileName=figure_front.png"))
                    .body(Body::from(minimal_png_bytes(64, 64)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::CREATED);

        let (st, turn_ref) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "信浓三视图",
                "characterName": "信浓",
                "refType": "turnaround"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create turnaround ref failed: {turn_ref}");

        // 3. Reject empty, unknown, and duplicate label updates
        let (st, _) = json_request(
            &app,
            "PUT",
            "/api/v2/references/type-labels",
            Some(json!({ "labels": { "outfit": "   " } })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, _) = json_request(
            &app,
            "PUT",
            "/api/v2/references/type-labels",
            Some(json!({ "labels": { "unknown_key": "测试" } })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, _) = json_request(
            &app,
            "PUT",
            "/api/v2/references/type-labels",
            Some(json!({ "labels": { "outfit": "三视图" } })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);

        // 4. Rename "outfit" ("服装细节") -> "手办参考"
        let (st, updated_labels) = json_request(
            &app,
            "PUT",
            "/api/v2/references/type-labels",
            Some(json!({ "labels": { "outfit": "手办参考" } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "rename type-labels failed: {updated_labels}");
        assert_eq!(updated_labels["labels"]["outfit"], "手办参考");
        assert_eq!(updated_labels["defaults"]["outfit"], "服装细节");
        assert_eq!(updated_labels["labels"]["turnaround"], "三视图");

        // 5. Existing reference set keeps canonical refType="outfit", images, and categoryIds
        let (st, list_all) = json_request(&app, "GET", "/api/v2/references", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(list_all["refTypeLabels"]["outfit"], "手办参考");
        let existing = list_all["references"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["assetId"] == outfit_id)
            .expect("existing outfit ref must remain listed");
        assert_eq!(existing["refType"], "outfit");
        assert_eq!(existing["imageCount"], 1);
        assert_eq!(existing["categoryIds"], json!([cat_id]));

        // 6. Filtering by canonical key, renamed display name, and keyword search all match
        let (st, by_key) =
            json_request(&app, "GET", "/api/v2/references?refType=outfit", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(by_key["references"].as_array().unwrap().len(), 1);
        assert_eq!(by_key["references"][0]["assetId"], outfit_id);

        let (st, by_renamed_label) = json_request(
            &app,
            "GET",
            "/api/v2/references?refType=%E6%89%8B%E5%8A%9E%E5%8F%82%E8%80%83",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(by_renamed_label["references"].as_array().unwrap().len(), 1);
        assert_eq!(by_renamed_label["references"][0]["assetId"], outfit_id);

        let (st, by_query) = json_request(
            &app,
            "GET",
            "/api/v2/references?q=%E6%89%8B%E5%8A%9E%E5%8F%82%E8%80%83",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(by_query["references"].as_array().unwrap().len(), 1);
        assert_eq!(by_query["references"][0]["assetId"], outfit_id);

        // 7. Creating a new reference using the renamed label normalizes to canonical "outfit"
        let (st, new_figure_ref) = json_request(
            &app,
            "POST",
            "/api/v2/references",
            Some(json!({
                "title": "信浓手办背面",
                "characterName": "信浓",
                "refType": "手办参考"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create with renamed label failed: {new_figure_ref}");
        assert_eq!(new_figure_ref["refType"], "outfit");

        // 8. Renaming custom group preserves associations and categoryId filter
        let (st, renamed_cat) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/categories/{cat_id}"),
            Some(json!({ "name": "手办专项组" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "rename category failed: {renamed_cat}");
        assert_eq!(renamed_cat["name"], "手办专项组");

        let (st, by_cat) = json_request(
            &app,
            "GET",
            &format!("/api/v2/references?categoryId={cat_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(by_cat["references"].as_array().unwrap().len(), 1);
        assert_eq!(by_cat["references"][0]["assetId"], outfit_id);

        // 9. Saving general AppSettings must NOT overwrite referenceTypeLabels
        let (st, current_settings) = json_request(&app, "GET", "/api/settings", None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = json_request(&app, "PUT", "/api/settings", Some(current_settings)).await;
        assert_eq!(st, StatusCode::OK);

        let (st, labels_after_settings) =
            json_request(&app, "GET", "/api/v2/references/type-labels", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(labels_after_settings["labels"]["outfit"], "手办参考");

        // 10. Simulate server restart / page reload -> custom label and associations persist
        drop(app);
        drop(state);

        let reopened_state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        let reopened_app = http_server::build_router(reopened_state, None);

        let (st, persisted_labels) =
            json_request(&reopened_app, "GET", "/api/v2/references/type-labels", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(persisted_labels["labels"]["outfit"], "手办参考");

        let (st, persisted_list) =
            json_request(&reopened_app, "GET", "/api/v2/references?refType=outfit", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(persisted_list["refTypeLabels"]["outfit"], "手办参考");
        assert_eq!(persisted_list["references"].as_array().unwrap().len(), 2);

        // 11. Restoring back to default removes override cleanly
        let (st, reset_labels) = json_request(
            &reopened_app,
            "PUT",
            "/api/v2/references/type-labels",
            Some(json!({ "labels": { "outfit": "服装细节" } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(reset_labels["labels"]["outfit"], "服装细节");
    }

    #[tokio::test]
    async fn web_auth_setup_cookie_session_csrf_rate_limit_api_token_and_ipv6_bind() {
        // 1. Verify IPv4 & IPv6 bind address parsing (including dual-stack "::" and "[::]")
        assert_eq!(
            http_server::parse_bind_socket_addr("0.0.0.0", 17420)
                .unwrap()
                .to_string(),
            "0.0.0.0:17420"
        );
        assert_eq!(
            http_server::parse_bind_socket_addr("::", 17420)
                .unwrap()
                .to_string(),
            "[::]:17420"
        );
        assert_eq!(
            http_server::parse_bind_socket_addr("[::]", 17420)
                .unwrap()
                .to_string(),
            "[::]:17420"
        );
        assert_eq!(
            http_server::parse_bind_socket_addr("::1", 17420)
                .unwrap()
                .to_string(),
            "[::1]:17420"
        );

        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let env_token = "env-bootstrap-secret-2026";
        let state = Arc::new(
            AppState::initialize_with_auth_options(
                Some(&vault_root),
                Some(&workspace),
                Some(env_token.to_string()),
                "docker",
                true,
                None,
            )
            .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 2. First boot in docker mode requires setup; protected API returns 401 AUTH_SETUP_REQUIRED
        let (st, auth_st) = json_request(&app, "GET", "/api/auth/status", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(auth_st["authRequired"], true);
        assert_eq!(auth_st["authenticated"], false);
        assert_eq!(auth_st["needsSetup"], true);
        assert_eq!(auth_st["setupRequiresApiToken"], true);

        let (st, unauth_lib) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(unauth_lib["errorCode"], "AUTH_SETUP_REQUIRED");

        // Health remains accessible for Docker HEALTHCHECK
        let (st, _) = json_request(&app, "GET", "/api/health", None).await;
        assert_eq!(st, StatusCode::OK);

        // 3. Setup rejects wrong env token & short passwords
        let (st, _) = json_request(
            &app,
            "POST",
            "/api/auth/setup",
            Some(json!({
                "username": "aimidi",
                "password": "StrongPassword#1",
                "apiToken": "wrong-token"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let (st, _) = json_request(
            &app,
            "POST",
            "/api/auth/setup",
            Some(json!({
                "username": "aimidi",
                "password": "short",
                "apiToken": env_token
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // 4. Valid setup over HTTPS reverse proxy issues HttpOnly + SameSite=Lax + Secure cookie
        let setup_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/setup")
                    .header("content-type", "application/json")
                    .header("x-forwarded-proto", "https")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "username": "aimidi",
                            "password": "StrongPassword#1",
                            "apiToken": env_token,
                            "rememberMe": true
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);
        let set_cookie = setup_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("mv_session="));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Lax"));
        assert!(set_cookie.contains("Secure"));
        let session_cookie_pair = set_cookie.split(';').next().unwrap().to_string();

        // Duplicate setup is permanently blocked (409)
        let (st, _) = json_request(
            &app,
            "POST",
            "/api/auth/setup",
            Some(json!({
                "username": "hacker",
                "password": "AnotherPassword#2",
                "apiToken": env_token
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);

        // 5. Session cookie authenticates API requests
        let lib_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header(axum::http::header::COOKIE, &session_cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lib_ok.status(), StatusCode::OK);

        // 6. Cross-origin cookie mutation is blocked (CSRF defense)
        let csrf_blocked = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/api-token/rotate")
                    .header("content-type", "application/json")
                    .header(axum::http::header::COOKIE, &session_cookie_pair)
                    .header(axum::http::header::HOST, "vault.example.com")
                    .header(axum::http::header::ORIGIN, "https://evil.example.net")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(csrf_blocked.status(), StatusCode::FORBIDDEN);

        // Same-origin cookie mutation succeeds and generates a DB API token
        let rotate_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/api-token/rotate")
                    .header("content-type", "application/json")
                    .header(axum::http::header::COOKIE, &session_cookie_pair)
                    .header(axum::http::header::HOST, "vault.example.com")
                    .header(axum::http::header::ORIGIN, "https://vault.example.com")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rotate_resp.status(), StatusCode::OK);
        let rotate_body = axum::body::to_bytes(rotate_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let rotate_json: serde_json::Value = serde_json::from_slice(&rotate_body).unwrap();
        let db_api_token = rotate_json["token"].as_str().unwrap().to_string();
        assert!(db_api_token.starts_with("mv_"));

        // 7. DB API token works via X-Vault-Token, and GET/PUT /api/settings never leaks/clobbers auth secrets
        let settings_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/settings")
                    .header("x-vault-token", &db_api_token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(settings_resp.status(), StatusCode::OK);
        let settings_bytes = axum::body::to_bytes(settings_resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let settings_str = String::from_utf8(settings_bytes.to_vec()).unwrap();
        assert!(!settings_str.contains("authAdminConfig"));
        assert!(!settings_str.contains("authSessions"));
        assert!(!settings_str.contains("authApiToken"));

        let put_settings = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header("content-type", "application/json")
                    .header("x-vault-token", &db_api_token)
                    .body(Body::from(settings_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_settings.status(), StatusCode::OK);

        // 8. Password change revokes old session cookie and issues a fresh one
        let pw_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/password")
                    .header("content-type", "application/json")
                    .header(axum::http::header::COOKIE, &session_cookie_pair)
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "currentPassword": "StrongPassword#1",
                            "newPassword": "UpdatedPassword#2"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pw_resp.status(), StatusCode::OK);
        let new_cookie_pair = pw_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        // Old cookie is now rejected
        let old_cookie_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header(axum::http::header::COOKIE, &session_cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(old_cookie_resp.status(), StatusCode::UNAUTHORIZED);

        // New cookie works
        let new_cookie_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header(axum::http::header::COOKIE, &new_cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(new_cookie_resp.status(), StatusCode::OK);

        // 9. Brute-force rate limiter locks IPv6 client after 5 failed login attempts
        for attempt in 1..=5 {
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/auth/login")
                        .header("content-type", "application/json")
                        .header("x-real-ip", "2408:8207:1234::99")
                        .body(Body::from(
                            serde_json::to_vec(&json!({
                                "username": "aimidi",
                                "password": "WrongPassword999"
                            }))
                            .unwrap(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            if attempt < 5 {
                assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
            } else {
                assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
            }
        }

        // 10. Logout revokes active session
        let logout_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/logout")
                    .header("content-type", "application/json")
                    .header(axum::http::header::COOKIE, &new_cookie_pair)
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), StatusCode::OK);
        assert!(logout_resp
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));

        let after_logout = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header(axum::http::header::COOKIE, &new_cookie_pair)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

        // 11. Restart persistence: new password & DB API token still work after AppState reopen
        drop(app);
        drop(state);

        let reopened = Arc::new(
            AppState::initialize_with_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "docker",
                true,
                None,
            )
            .unwrap(),
        );
        let reopened_app = http_server::build_router(Arc::clone(&reopened), None);

        let (st, relogin) = json_request(
            &reopened_app,
            "POST",
            "/api/auth/login",
            Some(json!({ "username": "aimidi", "password": "UpdatedPassword#2" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "relogin after restart failed: {relogin}");
        assert_eq!(relogin["status"]["authenticated"], true);
        assert_eq!(relogin["status"]["username"], "aimidi");

        let db_tok_after_restart = reopened_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header("x-vault-token", &db_api_token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(db_tok_after_restart.status(), StatusCode::OK);

        // 12. Env emergency password reset works cleanly
        drop(reopened_app);
        drop(reopened);
        let recovered = Arc::new(
            AppState::initialize_with_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "docker",
                true,
                Some(("admin".to_string(), "RecoveredPass#2026".to_string())),
            )
            .unwrap(),
        );
        let recovered_app = http_server::build_router(recovered, None);
        let (st, rec_login) = json_request(
            &recovered_app,
            "POST",
            "/api/auth/login",
            Some(json!({ "username": "admin", "password": "RecoveredPass#2026" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "env recovery login failed: {rec_login}");

        // 13. LAN direct bypass vs reverse-proxy / public IPv6 anti-spoof protection
        let lan_peer = axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [192, 168, 31, 50],
            54321,
        )));
        let mapped_lan_peer = axum::extract::ConnectInfo(std::net::SocketAddr::new(
            "::ffff:192.168.31.88".parse().unwrap(),
            54322,
        ));
        let public_ipv6_peer = axum::extract::ConnectInfo(std::net::SocketAddr::new(
            "2408:8207:1234::99".parse().unwrap(),
            54323,
        ));
        let loopback_peer = axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            54324,
        )));

        // Direct LAN (192.168.31.50, no proxy headers) -> bypassed cleanly
        let lan_ok = recovered_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .extension(lan_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_ok.status(), StatusCode::OK);

        let lan_status_resp = recovered_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/auth/status")
                    .extension(lan_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_status_resp.status(), StatusCode::OK);
        let lan_status: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(lan_status_resp.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(lan_status["authenticated"], true);
        assert_eq!(lan_status["authMethod"], "lan_bypass");
        assert_eq!(lan_status["lanBypass"], true);

        // IPv4-mapped IPv6 LAN client on dual-stack socket -> bypassed cleanly
        let mapped_ok = recovered_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .extension(mapped_lan_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mapped_ok.status(), StatusCode::OK);

        // Direct public IPv6 client (no proxy headers) -> MUST return 401
        let pub_v6_blocked = recovered_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .extension(public_ipv6_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pub_v6_blocked.status(), StatusCode::UNAUTHORIZED);

        // Localhost reverse proxy (127.0.0.1) WITH X-Forwarded-For (even spoofed 192.168.1.1!) -> MUST return 401
        let proxy_spoof_blocked = recovered_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .header("x-forwarded-for", "192.168.1.1")
                    .extension(loopback_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(proxy_spoof_blocked.status(), StatusCode::UNAUTHORIZED);

        // When allow_lan_bypass = false, even direct LAN must authenticate
        let strict_state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "docker",
                true,
                false,
                None,
            )
            .unwrap(),
        );
        let strict_app = http_server::build_router(strict_state, None);
        let strict_lan_blocked = strict_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/library")
                    .extension(lan_peer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(strict_lan_blocked.status(), StatusCode::UNAUTHORIZED);
    }

    fn build_two_part_synthetic_pmx(body_x_offset: f32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, "TwoPartModel");
        write_str(&mut buf, "TwoPartModelEn");
        write_str(&mut buf, "Test");
        write_str(&mut buf, "TestEn");

        // 6 vertices: 0..3 body, 3..6 hair
        buf.extend_from_slice(&6i32.to_le_bytes());
        let coords = [
            [body_x_offset, 0.0, 0.0],
            [body_x_offset + 1.0, 0.0, 0.0],
            [body_x_offset, 1.0, 0.0],
            [0.0, 2.0, 0.0],
            [1.0, 2.0, 0.0],
            [0.0, 3.0, 0.0],
        ];
        for c in coords {
            for v in c {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.push(0); // BDEF1
            buf.push(0); // bone 0
            buf.extend_from_slice(&1.0f32.to_le_bytes());
        }

        // 6 indices (2 triangles)
        buf.extend_from_slice(&6i32.to_le_bytes());
        for idx in [0u16, 1, 2, 3, 4, 5] {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        // 2 textures
        buf.extend_from_slice(&2i32.to_le_bytes());
        write_str(&mut buf, "TEX/body.png");
        write_str(&mut buf, "TEX/hair.png");

        // 2 materials: body + hair
        buf.extend_from_slice(&2i32.to_le_bytes());
        for (name, tex_idx) in [("体_Body", 0u8), ("髪_Hair", 1u8)] {
            write_str(&mut buf, name);
            write_str(&mut buf, name);
            for _ in 0..4 {
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
            for _ in 0..3 {
                buf.extend_from_slice(&0.5f32.to_le_bytes());
            }
            buf.extend_from_slice(&5.0f32.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.2f32.to_le_bytes());
            }
            buf.push(0);
            for _ in 0..4 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.push(tex_idx);
            buf.push(0xFF);
            buf.push(0);
            buf.push(1);
            buf.push(0);
            write_str(&mut buf, "");
            buf.extend_from_slice(&3i32.to_le_bytes());
        }

        // 1 bone
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "センター");
        write_str(&mut buf, "Center");
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }
        buf.push(0xFF);
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        // 0 morphs, 0 frames, 0 rigid bodies, 0 joints
        for _ in 0..4 {
            buf.extend_from_slice(&0i32.to_le_bytes());
        }
        buf
    }

    #[tokio::test]
    async fn branch_compose_l1_auto_extract_pmx_sync_drift_auto_propagate_and_dag() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let variant_dir = workspace.join("测试素体_PMX");
        let tex_dir = variant_dir.join("TEX");
        fs::create_dir_all(&tex_dir).unwrap();
        fs::write(tex_dir.join("body.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(tex_dir.join("hair.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(variant_dir.join("Base.pmx"), build_two_part_synthetic_pmx(0.0)).unwrap();
        fs::write(variant_dir.join("notes.txt"), "base-v1").unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        let (s, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(caps["supportsBranchCompose"], true);

        let (s, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK);

        let (s, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(s, StatusCode::OK);
        let asset_id = assets.as_array().unwrap()[0]["id"].as_str().unwrap().to_string();

        // Snapshot main v1
        let (s, v1_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "message": "素体 v1",
                "autoIndexParts": true
            })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "commit v1 failed: {v1_res}");
        let v1_id = v1_res["commit"]["id"].as_str().unwrap().to_string();

        // Verify autoIndexParts populated part occurrences on main v1
        let (s, parts) = json_request(&app, "GET", "/api/v2/parts", None).await;
        assert_eq!(s, StatusCode::OK);
        let parts_arr = parts.as_array().unwrap();
        assert!(!parts_arr.is_empty(), "expected indexed parts from autoIndexParts");
        let hair_occ = parts_arr
            .iter()
            .find(|p| p["slot"] == "hair" || p["name"].as_str().unwrap_or("").contains("Hair"))
            .expect("expected hair part occurrence");
        let hair_occ_id = hair_occ["occurrenceId"].as_str().unwrap().to_string();

        // Bind derived branch `hair/披发` with L1 auto-extract + initial sync + autoSync=true
        let (s, comp_hair) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "hair/披发",
                "baseBranchName": "main",
                "composeMode": "auto",
                "autoSync": true,
                "preserveLocalOverlays": true,
                "createBranchFromBase": true,
                "autoExtractL1": true,
                "runInitialSync": true,
                "slots": [{
                    "slot": "hair",
                    "sourceKind": "part_occurrence",
                    "partOccurrenceId": hair_occ_id,
                    "stripBaseMaterials": ["髪_Hair"],
                    "trackingMode": "follow_branch"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "upsert hair comp failed: {comp_hair}");
        let hair_comp_id = comp_hair["id"].as_str().unwrap().to_string();
        assert_eq!(comp_hair["slots"][0]["sourceKind"], "part_asset");
        assert_eq!(comp_hair["initialSync"]["status"], "synced");
        assert_eq!(comp_hair["initialSync"]["effectiveComposeMode"], "pmx_assemble");
        let hair_sync1_id = comp_hair["initialSync"]["commit"]["id"].as_str().unwrap().to_string();
        assert!(comp_hair["initialSync"]["commit"]["sourceRef"]
            .as_str()
            .unwrap()
            .starts_with("branch_sync:main@"));

        // Re-parse synced PMX from CAS to prove binary integrity
        let (s, hair_manifest) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{hair_sync1_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let pmx_file_id = hair_manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "Base.pmx")
            .unwrap()["fileId"]
            .as_str()
            .unwrap()
            .to_string();
        let pmx_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v2/commits/{hair_sync1_id}/files/{pmx_file_id}/content"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pmx_resp.status(), StatusCode::OK);
        let pmx_bytes = pmx_resp.into_body().collect().await.unwrap().to_bytes();
        assert!(scanner_pmx::pmx::parse_pmx_bytes(&pmx_bytes).is_ok());

        // Bind a second branch `outfit/长上衣` with autoSync=false (manual batch propagate test)
        let extracted_hair_asset_id = comp_hair["slots"][0]["targetAssetId"].as_str().unwrap().to_string();
        let (s, comp_outfit) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "outfit/长上衣",
                "baseBranchName": "main",
                "composeMode": "file_overlay",
                "autoSync": false,
                "preserveLocalOverlays": true,
                "createBranchFromBase": true,
                "runInitialSync": true,
                "slots": [{
                    "slot": "hair",
                    "sourceKind": "part_asset",
                    "targetAssetId": extracted_hair_asset_id,
                    "targetBranchName": "main",
                    "trackingMode": "follow_branch"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "upsert outfit comp failed: {comp_outfit}");
        assert_eq!(comp_outfit["initialSync"]["status"], "synced");

        // Advance `main` (素体 v1 -> v2) with autoPropagateDependents=true
        fs::write(variant_dir.join("Base.pmx"), build_two_part_synthetic_pmx(2.0)).unwrap();
        fs::write(variant_dir.join("notes.txt"), "base-v2").unwrap();
        let (s, v2_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "message": "素体 v2",
                "autoPropagateDependents": true
            })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "commit v2 failed: {v2_res}");
        let v2_id = v2_res["commit"]["id"].as_str().unwrap().to_string();
        assert_ne!(v1_id, v2_id);
        assert_eq!(v2_res["propagationSummary"]["syncedCount"], 1);
        assert_eq!(v2_res["propagationSummary"]["skippedCount"], 1);

        // Check live graph enrichment & 2-parent DAG on auto-propagated `hair/披发`
        let (s, graph) = json_request(&app, "GET", &format!("/api/v2/assets/{asset_id}/graph"), None).await;
        assert_eq!(s, StatusCode::OK);
        let comps = graph["branchCompositions"].as_array().unwrap();
        let hair_g = comps.iter().find(|c| c["branchName"] == "hair/披发").unwrap();
        let outfit_g = comps.iter().find(|c| c["branchName"] == "outfit/长上衣").unwrap();
        assert_eq!(hair_g["driftStatus"], "up_to_date");
        assert_eq!(outfit_g["driftStatus"], "base_updated");

        let hair_v2_id = hair_g["branchHeadCommitId"].as_str().unwrap();
        let hair_v2_node = graph["commits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == hair_v2_id)
            .unwrap();
        let parents = hair_v2_node["parents"].as_array().unwrap();
        assert_eq!(parents.len(), 2, "expected 2-parent DAG [prev_branch_head, new_base_commit]: {parents:?}");
        assert!(parents.iter().any(|p| p == &hair_sync1_id));
        assert!(parents.iter().any(|p| p == &v2_id));

        // Batch propagate remaining manual branch `outfit/长上衣`
        let (s, prop_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/propagate-sync"),
            Some(json!({ "baseBranchName": "main" })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "propagate-sync failed: {prop_res}");
        assert_eq!(prop_res["syncedCount"], 1);

        // Verify list endpoint & metadata-only delete preserves branch ref
        let (s, list_res) = json_request(
            &app,
            "GET",
            &format!("/api/v2/assets/{asset_id}/branch-compositions"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(list_res["compositions"].as_array().unwrap().len(), 2);

        let (s, del_res) = json_request(
            &app,
            "DELETE",
            &format!("/api/v2/assets/{asset_id}/branch-compositions/{hair_comp_id}"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(del_res["deleted"], true);

        let (s, graph_after) = json_request(&app, "GET", &format!("/api/v2/assets/{asset_id}/graph"), None).await;
        assert_eq!(s, StatusCode::OK);
        assert!(graph_after["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "hair/披发"));
    }

    #[tokio::test]
    async fn branch_compose_conflict_preview_resolution_and_saved_assemblies() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let variant_dir = workspace.join("冲突角色_PMX");
        fs::create_dir_all(variant_dir.join("TEX")).unwrap();
        fs::write(variant_dir.join("TEX/body.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(variant_dir.join("Base.pmx"), build_synthetic_pmx("TEX/body.png", 1.0, false)).unwrap();
        fs::write(variant_dir.join("shared.txt"), "v1").unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        let (s, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let asset_id = assets.as_array().unwrap()[0]["id"].as_str().unwrap().to_string();

        let (s, v1_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let v1_id = v1_res["commit"]["id"].as_str().unwrap().to_string();

        // Save an outfit assembly and verify GET /api/v2/assemblies
        let (s, saved_asm) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/save",
            Some(json!({
                "kind": "outfit",
                "name": "测试锁定套装",
                "slots": [{
                    "slot": "body",
                    "assetId": asset_id,
                    "commitId": v1_id
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "save assembly failed: {saved_asm}");

        let (s, assemblies) = json_request(&app, "GET", "/api/v2/assemblies", None).await;
        assert_eq!(s, StatusCode::OK);
        let asm_list = assemblies.as_array().unwrap();
        assert_eq!(asm_list.len(), 1);
        assert_eq!(asm_list[0]["name"], "测试锁定套装");
        assert_eq!(asm_list[0]["slots"].as_array().unwrap().len(), 1);

        // Bind derived branch `outfit/冲突测试` with autoSync=true
        let (s, comp) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "outfit/冲突测试",
                "baseBranchName": "main",
                "composeMode": "file_overlay",
                "autoSync": true,
                "preserveLocalOverlays": true,
                "createBranchFromBase": true,
                "runInitialSync": true,
                "slots": []
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let comp_id = comp["id"].as_str().unwrap().to_string();

        // Modify shared.txt on derivative branch
        fs::write(variant_dir.join("shared.txt"), "branch-edit").unwrap();
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "outfit/冲突测试", "message": "branch edit" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);

        // Modify shared.txt on main -> base commit MUST succeed (non-fatal) and mark dependent conflict!
        fs::write(variant_dir.join("shared.txt"), "base-v2").unwrap();
        let (s, main_v2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "main v2" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        assert_eq!(main_v2["propagationSummary"]["conflictCount"], 1);

        // Preview conflict
        let (s, preview) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(preview["canSync"], false);
        assert_eq!(preview["driftStatus"], "conflict");
        assert_eq!(preview["conflicts"][0]["relPath"], "shared.txt");
        assert_eq!(preview["conflicts"][0]["kind"], "modify_modify");

        // Sync without resolution stays conflict
        let (s, unresolved) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(unresolved["status"], "conflict");
        assert_eq!(unresolved["conflictCount"], 1);

        // Resolve choosing "branch"
        let (s, resolved_branch) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/sync"),
            Some(json!({ "resolutions": { "shared.txt": "branch" } })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(resolved_branch["status"], "synced");
        let cid_b = resolved_branch["commit"]["id"].as_str().unwrap();
        let (_, m_b) = json_request(&app, "GET", &format!("/api/v2/commits/{cid_b}/manifest"), None).await;
        let fid_b = m_b["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "shared.txt")
            .unwrap()["fileId"]
            .as_str()
            .unwrap()
            .to_string();
        let resp_b = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v2/commits/{cid_b}/files/{fid_b}/content"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes_b = resp_b.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes_b.as_ref(), b"branch-edit");

        // Trigger a second conflict and resolve choosing "base"
        fs::write(variant_dir.join("shared.txt"), "branch-edit-2").unwrap();
        let _ = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "outfit/冲突测试", "message": "branch edit 2" })),
        )
        .await;
        fs::write(variant_dir.join("shared.txt"), "base-v3").unwrap();
        let _ = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "main v3" })),
        )
        .await;
        let (s, resolved_base) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/sync"),
            Some(json!({ "resolutions": { "shared.txt": "base" } })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(resolved_base["status"], "synced");
        let cid_base = resolved_base["commit"]["id"].as_str().unwrap();
        let (_, m_base) = json_request(&app, "GET", &format!("/api/v2/commits/{cid_base}/manifest"), None).await;
        let fid_base = m_base["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "shared.txt")
            .unwrap()["fileId"]
            .as_str()
            .unwrap()
            .to_string();
        let resp_base = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v2/commits/{cid_base}/files/{fid_base}/content"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes_base = resp_base.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes_base.as_ref(), b"base-v3");
    }

    #[tokio::test]
    async fn branch_compose_headless_blend_degradation() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");
        let base_dir = workspace.join("素体角色_PMX");
        let part_dir = workspace.join("发饰部件_PMX");
        fs::create_dir_all(base_dir.join("TEX")).unwrap();
        fs::create_dir_all(part_dir.join("TEX")).unwrap();
        fs::write(base_dir.join("TEX/body.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(base_dir.join("Base.pmx"), build_synthetic_pmx("TEX/body.png", 1.0, false)).unwrap();
        fs::write(base_dir.join("Base.blend"), b"BLENDER-v400-dummy-base").unwrap();

        fs::write(part_dir.join("TEX/hair.png"), minimal_png_bytes(64, 64)).unwrap();
        fs::write(part_dir.join("Part.pmx"), build_synthetic_pmx("TEX/hair.png", 1.0, false)).unwrap();
        fs::write(part_dir.join("Part.blend"), b"BLENDER-v400-dummy-part").unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        // Ensure blender_path is empty so host behaves as headless NAS without Blender
        {
            let mut s = state.get_settings().unwrap();
            s.blender_path = String::new();
            let _ = state.update_settings(s).unwrap();
        }
        let app = http_server::build_router(Arc::clone(&state), None);

        let (s, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let arr = assets.as_array().unwrap();
        let base_id = arr
            .iter()
            .find(|a| a["name"].as_str().unwrap().contains("素体"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let part_id = arr
            .iter()
            .find(|a| a["name"].as_str().unwrap().contains("发饰"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{base_id}/commits"),
            Some(json!({ "branchName": "main", "message": "base v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{part_id}/commits"),
            Some(json!({ "branchName": "main", "message": "part v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);

        // Explicit blend_assemble on headless host -> requiresDesktopRebuild=true, no commit created
        let (s, comp_blend) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{base_id}/branch-compositions"),
            Some(json!({
                "branchName": "blend/only",
                "baseBranchName": "main",
                "composeMode": "blend_assemble",
                "createBranchFromBase": true,
                "runInitialSync": false,
                "slots": [{
                    "slot": "hair",
                    "sourceKind": "part_asset",
                    "targetAssetId": part_id,
                    "targetBranchName": "main"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let comp_blend_id = comp_blend["id"].as_str().unwrap().to_string();

        let (s, preview_b) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_blend_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(preview_b["requiresDesktopRebuild"], true);
        assert_eq!(preview_b["canSync"], false);
        assert!(preview_b["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("BLEND_NEEDS_DESKTOP_REBUILD")));

        let (s, sync_b) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_blend_id}/sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(sync_b["status"], "needs_desktop_rebuild");
        assert_eq!(sync_b["requiresDesktopRebuild"], true);
        assert!(sync_b["commit"].is_null());

        // Auto mode with both .pmx and .blend on headless host -> syncs PMX + emits warning!
        let (s, comp_auto) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{base_id}/branch-compositions"),
            Some(json!({
                "branchName": "blend/auto",
                "baseBranchName": "main",
                "composeMode": "auto",
                "createBranchFromBase": true,
                "runInitialSync": true,
                "slots": [{
                    "slot": "hair",
                    "sourceKind": "part_asset",
                    "targetAssetId": part_id,
                    "targetBranchName": "main"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "auto blend+pmx failed: {comp_auto}");
        assert_eq!(comp_auto["initialSync"]["status"], "synced");
        assert_eq!(comp_auto["initialSync"]["effectiveComposeMode"], "pmx_assemble");
        assert!(comp_auto["initialSync"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("BLEND_NEEDS_DESKTOP_REBUILD")));
    }

    #[tokio::test]
    async fn branch_compose_subdir_pmx_textures_and_ci_dedup() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");

        // Subdirectory base PMX (`PMX/Base.pmx` references `TEX/body.png` & `TEX/hair.png`),
        // while files on disk use lowercase `PMX/tex/...` to test case-insensitive dedup.
        let base_dir = workspace.join("子目录素体_PMX");
        let base_pmx_dir = base_dir.join("PMX");
        let base_tex_dir = base_pmx_dir.join("tex");
        fs::create_dir_all(&base_tex_dir).unwrap();
        let body_v1 = minimal_png_bytes(64, 64);
        let body_v2 = minimal_png_bytes(96, 96);
        let base_hair = minimal_png_bytes(32, 32);
        fs::write(base_tex_dir.join("body.png"), &body_v1).unwrap();
        fs::write(base_tex_dir.join("hair.png"), &base_hair).unwrap();
        fs::write(
            base_pmx_dir.join("Base.pmx"),
            build_two_part_synthetic_pmx(0.0),
        )
        .unwrap();

        // Addon part with colliding `TEX/hair.png` (triggers rewrite to `parts/hair_1/TEX/hair.png`),
        // a unique unrewritten `TEX/ribbon.png`, and a case-variant `TEX/body.png` for file_overlay test.
        let addon_dir = workspace.join("子目录发件_Addon");
        let addon_tex_dir = addon_dir.join("TEX");
        fs::create_dir_all(&addon_tex_dir).unwrap();
        let addon_hair = minimal_png_bytes(48, 48);
        let addon_ribbon = minimal_png_bytes(16, 16);
        let addon_body_override = minimal_png_bytes(80, 80);
        fs::write(addon_tex_dir.join("hair.png"), &addon_hair).unwrap();
        fs::write(addon_tex_dir.join("ribbon.png"), &addon_ribbon).unwrap();
        fs::write(addon_tex_dir.join("body.png"), &addon_body_override).unwrap();
        let build_two_tex_addon_pmx = |tex_a: &str, tex_b: &str| -> Vec<u8> {
            let mut buf = Vec::new();
            buf.extend_from_slice(b"PMX ");
            buf.extend_from_slice(&2.0f32.to_le_bytes());
            buf.push(8);
            buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);
            let write_str = |b: &mut Vec<u8>, s: &str| {
                let bytes = s.as_bytes();
                b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
                b.extend_from_slice(bytes);
            };
            write_str(&mut buf, "AddonHair");
            write_str(&mut buf, "AddonHairEn");
            write_str(&mut buf, "Test");
            write_str(&mut buf, "TestEn");
            buf.extend_from_slice(&6i32.to_le_bytes());
            for c in [
                [0.0f32, 2.0, 0.0],
                [1.0, 2.0, 0.0],
                [0.0, 3.0, 0.0],
                [0.0, 3.0, 0.0],
                [1.0, 3.0, 0.0],
                [0.0, 4.0, 0.0],
            ] {
                for v in c {
                    buf.extend_from_slice(&v.to_le_bytes());
                }
                for n in [0.0f32, 0.0, 1.0, 0.0, 0.0] {
                    buf.extend_from_slice(&n.to_le_bytes());
                }
                buf.push(0); // BDEF1
                buf.push(0); // bone 0
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
            buf.extend_from_slice(&6i32.to_le_bytes());
            for idx in [0u16, 1, 2, 3, 4, 5] {
                buf.extend_from_slice(&idx.to_le_bytes());
            }
            buf.extend_from_slice(&2i32.to_le_bytes());
            write_str(&mut buf, tex_a);
            write_str(&mut buf, tex_b);
            buf.extend_from_slice(&2i32.to_le_bytes());
            for (name, tex_idx) in [("発_AddonHair", 0u8), ("リボン_Ribbon", 1u8)] {
                write_str(&mut buf, name);
                write_str(&mut buf, name);
                for _ in 0..4 {
                    buf.extend_from_slice(&1.0f32.to_le_bytes());
                }
                for _ in 0..3 {
                    buf.extend_from_slice(&0.5f32.to_le_bytes());
                }
                buf.extend_from_slice(&5.0f32.to_le_bytes());
                for _ in 0..3 {
                    buf.extend_from_slice(&0.2f32.to_le_bytes());
                }
                buf.push(0);
                for _ in 0..4 {
                    buf.extend_from_slice(&0.0f32.to_le_bytes());
                }
                buf.extend_from_slice(&1.0f32.to_le_bytes());
                buf.push(tex_idx);
                buf.push(0xFF);
                buf.push(0);
                buf.push(1);
                buf.push(0);
                write_str(&mut buf, "");
                buf.extend_from_slice(&3i32.to_le_bytes());
            }
            buf.extend_from_slice(&1i32.to_le_bytes());
            write_str(&mut buf, "センター");
            write_str(&mut buf, "Center");
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.push(0xFF);
            buf.extend_from_slice(&0i32.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            for _ in 0..4 {
                buf.extend_from_slice(&0i32.to_le_bytes());
            }
            buf
        };
        fs::write(
            addon_dir.join("HairAddon.pmx"),
            build_two_tex_addon_pmx("TEX/hair.png", "TEX/ribbon.png"),
        )
        .unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        let (s, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK);
        let (s, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(s, StatusCode::OK);
        let arr = assets.as_array().unwrap();
        let base_id = arr
            .iter()
            .find(|a| a["name"] == "子目录素体_PMX")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let addon_id = arr
            .iter()
            .find(|a| a["name"] == "子目录发件_Addon")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{base_id}/commits"),
            Some(json!({ "branchName": "main", "message": "base v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{addon_id}/commits"),
            Some(json!({ "branchName": "main", "message": "addon v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);

        // 1. PmxAssemble into derived branch `hair/subdir`
        let (s, comp) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{base_id}/branch-compositions"),
            Some(json!({
                "branchName": "hair/subdir",
                "baseBranchName": "main",
                "composeMode": "pmx_assemble",
                "autoSync": false,
                "preserveLocalOverlays": true,
                "createBranchFromBase": true,
                "runInitialSync": true,
                "slots": [{
                    "slot": "hair",
                    "sourceKind": "part_asset",
                    "targetAssetId": addon_id,
                    "targetBranchName": "main",
                    "stripBaseMaterials": ["髪_Hair"],
                    "trackingMode": "follow_branch"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "upsert subdir comp failed: {comp}");
        let comp_id = comp["id"].as_str().unwrap().to_string();
        assert_eq!(comp["initialSync"]["status"], "synced");
        let sync1_id = comp["initialSync"]["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (s, manifest1) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{sync1_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let files1 = manifest1["files"].as_array().unwrap();
        let mut seen_ci = std::collections::HashSet::new();
        for f in files1 {
            let rel = f["relPath"].as_str().unwrap();
            assert!(
                seen_ci.insert(rel.to_ascii_lowercase()),
                "duplicate case-insensitive path in commit manifest: {rel}"
            );
            assert!(
                !rel.to_ascii_lowercase().starts_with("tex/")
                    && !rel.to_ascii_lowercase().starts_with("parts/"),
                "texture leaked to commit root instead of PMX/ subdirectory: {rel}"
            );
        }

        // Verify assembled PMX references all resolve under `PMX/`
        let pmx_entry = files1
            .iter()
            .find(|f| f["relPath"] == "PMX/Base.pmx")
            .expect("assembled PMX missing at PMX/Base.pmx");
        let pmx_file_id = pmx_entry["fileId"].as_str().unwrap();
        let pmx_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v2/commits/{sync1_id}/files/{pmx_file_id}/content"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pmx_resp.status(), StatusCode::OK);
        let pmx_bytes = pmx_resp.into_body().collect().await.unwrap().to_bytes();
        let parsed = scanner_pmx::pmx::parse_pmx_bytes(&pmx_bytes).unwrap();
        for tex_ref in parsed.referenced_textures() {
            let expected_ci = format!(
                "pmx/{}",
                scanner_pmx::pmx::normalize_pmx_rel_path(&tex_ref).to_ascii_lowercase()
            );
            assert!(
                seen_ci.contains(&expected_ci),
                "missing prefixed texture '{expected_ci}' for PMX ref '{tex_ref}'"
            );
        }
        assert!(seen_ci.contains("pmx/parts/hair_1/tex/hair.png"));
        assert!(seen_ci.contains("pmx/tex/ribbon.png"));

        // 2. Immediate preview-sync must report up_to_date with zero false overlay conflicts
        let (s, prev_idle) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(prev_idle["driftStatus"], "up_to_date");
        assert!(prev_idle["conflicts"].as_array().unwrap().is_empty());

        // 3. Advance base `PMX/tex/body.png` to v2 and re-sync: must NOT conflict or keep stale v1
        fs::write(base_tex_dir.join("body.png"), &body_v2).unwrap();
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{base_id}/commits"),
            Some(json!({ "branchName": "main", "message": "base v2" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);

        let (s, prev_v2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(
            prev_v2["driftStatus"], "base_updated",
            "expected clean base_updated, got: {prev_v2}"
        );
        assert!(prev_v2["conflicts"].as_array().unwrap().is_empty());

        let (s, sync2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(sync2["status"], "synced");
        let sync2_id = sync2["commit"]["id"].as_str().unwrap();
        let (s, manifest2) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{sync2_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let files2 = manifest2["files"].as_array().unwrap();
        let mut seen_ci2 = std::collections::HashSet::new();
        for f in files2 {
            let rel = f["relPath"].as_str().unwrap();
            assert!(
                seen_ci2.insert(rel.to_ascii_lowercase()),
                "duplicate case-insensitive path after re-sync: {rel}"
            );
            assert!(
                !rel.to_ascii_lowercase().starts_with("tex/")
                    && !rel.to_ascii_lowercase().starts_with("parts/"),
                "texture leaked to commit root after re-sync: {rel}"
            );
        }
        let synced_body = files2
            .iter()
            .find(|f| f["relPath"].as_str().unwrap().eq_ignore_ascii_case("PMX/TEX/body.png"))
            .expect("PMX/TEX/body.png missing after re-sync");
        let synced_body_fid = synced_body["fileId"].as_str().unwrap();
        let synced_body_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v2/commits/{sync2_id}/files/{synced_body_fid}/content"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(synced_body_resp.status(), StatusCode::OK);
        let synced_body_bytes = synced_body_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&synced_body_bytes[..], &body_v2[..]);

        // 4. FileOverlay case-insensitive collision: addon `TEX/body.png` must replace base `tex/body.png`
        let overlay_base_dir = workspace.join("覆盖素体_Overlay");
        fs::create_dir_all(overlay_base_dir.join("tex")).unwrap();
        fs::write(overlay_base_dir.join("tex").join("body.png"), &body_v1).unwrap();
        fs::write(
            overlay_base_dir.join("Overlay.pmx"),
            build_synthetic_pmx("tex/body.png", 1.0, false),
        )
        .unwrap();
        let (s, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK);
        let (s, assets2) = json_request(&app, "GET", "/api/v2/assets", None).await;
        assert_eq!(s, StatusCode::OK);
        let overlay_base_id = assets2
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "覆盖素体_Overlay")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (s, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{overlay_base_id}/commits"),
            Some(json!({ "branchName": "main", "message": "overlay base v1" })),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED);

        let (s, comp_ov) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{overlay_base_id}/branch-compositions"),
            Some(json!({
                "branchName": "overlay/ci",
                "baseBranchName": "main",
                "composeMode": "file_overlay",
                "createBranchFromBase": true,
                "runInitialSync": true,
                "slots": [{
                    "slot": "body_override",
                    "sourceKind": "part_asset",
                    "targetAssetId": addon_id,
                    "targetBranchName": "main",
                    "trackingMode": "follow_branch"
                }]
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "file_overlay upsert failed: {comp_ov}");
        assert_eq!(comp_ov["initialSync"]["status"], "synced");
        let ov_commit_id = comp_ov["initialSync"]["commit"]["id"].as_str().unwrap();
        let (s, ov_manifest) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{ov_commit_id}/manifest"),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let ov_files = ov_manifest["files"].as_array().unwrap();
        let mut ov_seen_ci = std::collections::HashSet::new();
        for f in ov_files {
            let rel = f["relPath"].as_str().unwrap();
            assert!(
                ov_seen_ci.insert(rel.to_ascii_lowercase()),
                "duplicate case-insensitive path in file_overlay manifest: {rel}"
            );
        }
        let ov_body = ov_files
            .iter()
            .find(|f| f["relPath"].as_str().unwrap().eq_ignore_ascii_case("TEX/body.png"))
            .expect("TEX/body.png missing in file_overlay manifest");
        assert_eq!(ov_body["relPath"], "TEX/body.png");
        let ov_body_fid = ov_body["fileId"].as_str().unwrap();
        let ov_body_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v2/commits/{ov_commit_id}/files/{ov_body_fid}/content"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ov_body_resp.status(), StatusCode::OK);
        let ov_body_bytes = ov_body_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&ov_body_bytes[..], &addon_body_override[..]);
    }

    #[tokio::test]
    async fn export_shadow_guards_mark_synced_and_commit_hooks() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");

        let src_dir = workspace.join("信浓_源工程_BL");
        let pmx_dir = workspace.join("信浓_导出_PMX");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&pmx_dir).unwrap();

        fs::write(src_dir.join("shinano.blend"), b"BLEND_V1_DATA").unwrap();
        fs::write(
            pmx_dir.join("Shinano.pmx"),
            build_synthetic_pmx("tex/a.png", 1.0, false),
        )
        .unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(state, None);

        // Capabilities expose new flags
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["supportsExportShadow"], true);
        assert_eq!(caps["supportsGlbPreviewSidecar"], true);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let arr = assets.as_array().unwrap();
        let src_asset_id = arr
            .iter()
            .find(|a| a["name"] == "信浓_源工程_BL")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let pmx_asset_id = arr
            .iter()
            .find(|a| a["name"] == "信浓_导出_PMX")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Commit source v1.0 & shadow PMX v1.0
        let (st, src_c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{src_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "BL v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "src_c1 failed: {src_c1}");
        let src_c1_id = src_c1["commit"]["id"].as_str().unwrap().to_string();

        let (st, pmx_c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{pmx_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "PMX v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "pmx_c1 failed: {pmx_c1}");
        let pmx_c1_id = pmx_c1["commit"]["id"].as_str().unwrap().to_string();

        // Same-asset main composition MUST remain rejected
        let (st, _) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{src_asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "main",
                "baseAssetId": src_asset_id,
                "baseBranchName": "main",
                "branchRole": "export_shadow"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // Cross-asset export_shadow on branchName="main" MUST succeed, forcing autoSync=false & skipping runInitialSync
        let (st, comp_res) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{pmx_asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "main",
                "baseAssetId": src_asset_id,
                "baseBranchName": "main",
                "branchRole": "export_shadow",
                "sourceCommitId": src_c1_id,
                "autoSync": true,
                "runInitialSync": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "export_shadow upsert failed: {comp_res}");
        let comp_id = comp_res["id"].as_str().unwrap().to_string();
        assert_eq!(comp_res["branchRole"], "export_shadow");
        assert_eq!(comp_res["autoSync"], false);
        assert!(comp_res["initialSync"].is_null());
        assert_eq!(comp_res["lastSyncedBaseCommitId"], src_c1_id);
        assert_eq!(comp_res["lastSyncedBranchCommitId"], pmx_c1_id);
        assert_eq!(comp_res["driftStatus"], "up_to_date");

        // Advance source BL to v1.1 -> shadow drifts to base_updated
        fs::write(src_dir.join("shinano.blend"), b"BLEND_V2_DATA_UPDATED").unwrap();
        let (st, src_c2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{src_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "BL v2" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let src_c2_id = src_c2["commit"]["id"].as_str().unwrap().to_string();

        // preview-sync returns canSync=false + warning
        let (st, prev) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(prev["canSync"], false);
        assert_eq!(prev["driftStatus"], "base_updated");
        assert!(!prev["warnings"].as_array().unwrap().is_empty());

        // sync returns 400 EXPORT_SHADOW_MANUAL_ONLY
        let (st, sync_err) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400: {sync_err}");
        assert_eq!(sync_err["errorCode"], "EXPORT_SHADOW_MANUAL_ONLY");

        // propagate-sync ALWAYS skips export_shadow even with onlyAutoSync=false
        let (st, prop) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{src_asset_id}/propagate-sync"),
            Some(json!({ "baseBranchName": "main", "onlyAutoSync": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(prop["skippedCount"], 1);
        assert_eq!(prop["syncedCount"], 0);
        let outcome = &prop["outcomes"][0];
        assert_eq!(outcome["status"], "skipped");
        assert_eq!(
            outcome["message"],
            "PMX 导出影子分支禁止自动覆盖（源工程已更新·待重导 PMX）"
        );

        // PE tuning commit on shadow WITHOUT markShadowSynced MUST NOT advance lastSyncedBaseCommitId
        fs::write(
            pmx_dir.join("Shinano.pmx"),
            build_synthetic_pmx("tex/a.png", 2.0, false),
        )
        .unwrap();
        let (st, pmx_c2) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{pmx_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "PE 物理调优" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pmx_c2_id = pmx_c2["commit"]["id"].as_str().unwrap().to_string();

        let (st, list_after_pe) = json_request(
            &app,
            "GET",
            &format!("/api/v2/assets/{pmx_asset_id}/branch-compositions"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let shadow_summary = &list_after_pe["compositions"][0];
        assert_eq!(shadow_summary["lastSyncedBaseCommitId"], src_c1_id);
        assert_eq!(shadow_summary["driftStatus"], "base_updated");

        // Explicit mark-synced aligns shadow HEAD -> source HEAD
        let (st, marked) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{comp_id}/mark-synced"),
            Some(json!({ "message": "手动登记对齐 BL v2" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mark-synced failed: {marked}");
        assert_eq!(marked["lastSyncedBaseCommitId"], src_c2_id);
        assert_eq!(marked["lastSyncedBranchCommitId"], pmx_c2_id);
        assert_eq!(marked["driftStatus"], "up_to_date");

        // Source BL v3 -> shadow commit WITH markShadowSynced=true auto-aligns!
        fs::write(src_dir.join("shinano.blend"), b"BLEND_V3_DATA").unwrap();
        let (st, src_c3) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{src_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "BL v3" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let src_c3_id = src_c3["commit"]["id"].as_str().unwrap().to_string();

        fs::write(
            pmx_dir.join("Shinano.pmx"),
            build_synthetic_pmx("tex/a.png", 3.0, true),
        )
        .unwrap();
        let (st, pmx_c3) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{pmx_asset_id}/commits"),
            Some(json!({
                "branchName": "main",
                "message": "重导 PMX v3",
                "markShadowSynced": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pmx_c3_id = pmx_c3["commit"]["id"].as_str().unwrap().to_string();

        let (st, list_after_v3) = json_request(
            &app,
            "GET",
            &format!("/api/v2/assets/{pmx_asset_id}/branch-compositions"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let shadow_v3 = &list_after_v3["compositions"][0];
        assert_eq!(shadow_v3["lastSyncedBaseCommitId"], src_c3_id);
        assert_eq!(shadow_v3["lastSyncedBranchCommitId"], pmx_c3_id);
        assert_eq!(shadow_v3["driftStatus"], "up_to_date");

        // preview-sources verifies linkedShadows & upstreamSource links
        let (st, src_ps) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{src_c3_id}/preview-sources"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "preview-sources failed: {src_ps}");
        assert_eq!(src_ps["linkedShadows"].as_array().unwrap().len(), 1);
        assert_eq!(src_ps["linkedShadows"][0]["isSyncedToThisCommit"], true);
        assert_eq!(src_ps["linkedShadows"][0]["hasPmx"], true);

        let (st, sh_ps) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{pmx_c3_id}/preview-sources"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(sh_ps["upstreamSource"]["sourceCommitId"], src_c3_id);
        assert_eq!(sh_ps["upstreamSource"]["hasCachedGlb"], false);
    }

    #[tokio::test]
    async fn headless_glb_sidecar_upload_validation_preview_sources_and_403_guard() {
        assert_eq!(image_meta::content_type_for_path("model.glb"), "model/gltf-binary");
        assert_eq!(image_meta::sniff_content_type(b"glTF\x02\x00\x00\x00"), "model/gltf-binary");

        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("models");
        let model_dir = workspace.join("安克雷奇_BL");
        fs::create_dir_all(&model_dir).unwrap();
        let blend_bytes = b"BLENDER-v402TEST_PAYLOAD".to_vec();
        fs::write(model_dir.join("anchorage.blend"), &blend_bytes).unwrap();
        let source_hash = vault_core::CasStore::hash_bytes(&blend_bytes);

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = http_server::build_router(state, None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let asset_id = assets[0]["id"].as_str().unwrap().to_string();
        let (st, c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "BL v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let commit_id = c1["commit"]["id"].as_str().unwrap().to_string();

        // Headless POST preview-glb MUST return 403 Forbidden
        let (st, _) = json_request(
            &app,
            "POST",
            &format!("/api/v2/commits/{commit_id}/preview-glb"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);

        // Headless GET preview-sources MUST succeed (200 OK) with canGenerateGlbOnServer=false
        let (st, ps0) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_id}/preview-sources"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ps0["canGenerateGlbOnServer"], false);
        assert_eq!(ps0["blendFiles"].as_array().unwrap().len(), 1);
        assert!(ps0["blendFiles"][0]["glbPreview"].is_null());

        // GET missing sidecar -> 404
        let (st, _) = json_request(
            &app,
            "GET",
            &format!("/api/v2/previews/glb/{source_hash}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        // PUT invalid source hash -> 400
        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v2/previews/glb/not-a-hash")
                    .body(Body::from(b"glTF\x02\x00\x00\x00".as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        // PUT non-glTF magic -> 400
        let bad_magic = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/previews/glb/{source_hash}"))
                    .body(Body::from(b"NOT_A_GLB_FILE".as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_magic.status(), StatusCode::BAD_REQUEST);

        // PUT wrong X-Vault-Glb-Hash -> 400
        let glb_bytes = b"glTF\x02\x00\x00\x00DUMMY_GLB_BODY_12345".to_vec();
        let glb_hash = vault_core::CasStore::hash_bytes(&glb_bytes);
        let bad_hash = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/previews/glb/{source_hash}"))
                    .header("x-vault-glb-hash", "0".repeat(64))
                    .body(Body::from(glb_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_hash.status(), StatusCode::BAD_REQUEST);

        // PUT valid GLB sidecar -> 200 OK (existed: false)
        let put_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/previews/glb/{source_hash}"))
                    .header("x-vault-glb-hash", &glb_hash)
                    .header("x-vault-vertex-count", "42000")
                    .header("x-vault-face-count", "38000")
                    .header("x-vault-generator", "blender-5.3.1-preview-v2")
                    .body(Body::from(glb_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_ok.status(), StatusCode::OK);
        let put_json: Value =
            serde_json::from_slice(&put_ok.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(put_json["sourceBlake3Hash"], source_hash);
        assert_eq!(put_json["glbBlake3Hash"], glb_hash);
        assert_eq!(put_json["glbUrl"], format!("/api/blobs/{glb_hash}"));
        assert_eq!(put_json["vertexCount"], 42000);
        assert_eq!(put_json["faceCount"], 38000);
        assert_eq!(put_json["generator"], "blender-5.3.1-preview-v2");
        assert_eq!(put_json["existed"], false);

        // Duplicate PUT -> existed: true, query-param fallback works
        let put_dup = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!(
                        "/api/v2/previews/glb/{source_hash}?vertexCount=42001&faceCount=38001&generator=query-gen"
                    ))
                    .body(Body::from(glb_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_dup.status(), StatusCode::OK);
        let dup_json: Value =
            serde_json::from_slice(&put_dup.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(dup_json["existed"], true);
        assert_eq!(dup_json["vertexCount"], 42001);
        assert_eq!(dup_json["generator"], "query-gen");

        // GET /api/v2/previews/glb/:source_hash returns 200 OK
        let (st, get_json) = json_request(
            &app,
            "GET",
            &format!("/api/v2/previews/glb/{source_hash}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(get_json["glbBlake3Hash"], glb_hash);

        // GET /api/blobs/:glb_hash returns model/gltf-binary
        let blob_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/blobs/{glb_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_resp.status(), StatusCode::OK);
        assert_eq!(
            blob_resp.headers().get("content-type").unwrap(),
            "model/gltf-binary"
        );
        assert_eq!(
            blob_resp.into_body().collect().await.unwrap().to_bytes().as_ref(),
            glb_bytes.as_slice()
        );

        // GET preview-sources on headless now includes populated glbPreview!
        let (st, ps1) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{commit_id}/preview-sources"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            ps1["blendFiles"][0]["glbPreview"]["glbUrl"],
            format!("/api/blobs/{glb_hash}")
        );
        assert_eq!(ps1["blendFiles"][0]["glbPreview"]["availableInVault"], true);
    }

    #[tokio::test]
    async fn nas_sync_push_and_pull_transfers_glb_sidecar_non_fatally() {
        let tmp = TempDir::new().unwrap();

        // Start in-process headless NAS
        let nas_vault = tmp.path().join("nas_vault");
        let nas_models = tmp.path().join("nas_models");
        fs::create_dir_all(&nas_models).unwrap();
        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_models), None, "docker")
                .unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);
        let nas_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_addr = nas_listener.local_addr().unwrap();
        let nas_url = format!("http://{nas_addr}");
        let nas_handle = tokio::spawn(async move {
            let _ = axum::serve(nas_listener, nas_router).await;
        });

        // PC1 with a `.blend` commit and a local GLB preview sidecar
        let pc1_vault = tmp.path().join("pc1_vault");
        let pc1_ws = tmp.path().join("pc1_ws");
        let model_dir = pc1_ws.join("大凤_BL");
        fs::create_dir_all(&model_dir).unwrap();
        let blend_bytes = b"BLENDER-v402_TAIHOU_SYNC_TEST".to_vec();
        fs::write(model_dir.join("taihou.blend"), &blend_bytes).unwrap();
        let source_hash = vault_core::CasStore::hash_bytes(&blend_bytes);

        let pc1_state = Arc::new(AppState::initialize(Some(&pc1_vault), Some(&pc1_ws)).unwrap());
        let pc1_app = http_server::build_router(Arc::clone(&pc1_state), None);

        let (st, _) = json_request(&pc1_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, lib) = json_request(&pc1_app, "GET", "/api/library", None).await;
        let variant_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, v1) = json_request(
            &pc1_app,
            "POST",
            &format!("/api/variants/{variant_id}/versions"),
            Some(json!({ "message": "BL v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let v1_id = v1["id"].as_str().unwrap().to_string();

        // Register local GLB sidecar via HTTP PUT
        let glb_bytes = b"glTF\x02\x00\x00\x00TAIHOU_GLB_PREVIEW".to_vec();
        let glb_hash = vault_core::CasStore::hash_bytes(&glb_bytes);
        let put_pc1 = pc1_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v2/previews/glb/{source_hash}"))
                    .header("x-vault-glb-hash", &glb_hash)
                    .header("x-vault-vertex-count", "1234")
                    .header("x-vault-face-count", "567")
                    .header("x-vault-generator", "blender-5.3.1-preview-v2")
                    .body(Body::from(glb_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_pc1.status(), StatusCode::OK);

        // Push v1 from PC1 -> NAS (must auto-sync GLB sidecar!)
        let (st, push_res) = json_request(
            &pc1_app,
            "POST",
            "/api/sync/push",
            Some(json!({ "versionId": v1_id, "remoteUrl": nas_url })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "push failed: {push_res}");

        let nas_client = reqwest::Client::new();
        let nas_glb_meta = nas_client
            .get(format!("{nas_url}/api/v2/previews/glb/{source_hash}"))
            .send()
            .await
            .unwrap();
        assert_eq!(nas_glb_meta.status(), reqwest::StatusCode::OK);
        let nas_glb_json: Value = nas_glb_meta.json().await.unwrap();
        assert_eq!(nas_glb_json["glbBlake3Hash"], glb_hash);

        // PC2 pulls v1 from NAS (must auto-pull GLB sidecar!)
        let pc2_vault = tmp.path().join("pc2_vault");
        let pc2_ws = tmp.path().join("pc2_ws");
        fs::create_dir_all(&pc2_ws).unwrap();
        let pc2_state = Arc::new(AppState::initialize(Some(&pc2_vault), Some(&pc2_ws)).unwrap());
        let pc2_app = http_server::build_router(pc2_state, None);

        let (st, pull_res) = json_request(
            &pc2_app,
            "POST",
            "/api/sync/pull",
            Some(json!({
                "remoteVersionId": v1_id,
                "remoteUrl": nas_url,
                "createSafetyBackup": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pull failed: {pull_res}");

        let (st, pc2_glb_meta) = json_request(
            &pc2_app,
            "GET",
            &format!("/api/v2/previews/glb/{source_hash}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "PC2 missing pulled GLB sidecar");
        assert_eq!(pc2_glb_meta["glbBlake3Hash"], glb_hash);
        assert_eq!(pc2_glb_meta["vertexCount"], 1234);

        nas_handle.abort();
    }

    #[tokio::test]
    async fn export_shadow_no_self_dependency_and_no_cross_asset_blend_clone() {
        let tmp = TempDir::new().unwrap();
        let workspace = tmp.path().join("workspace");
        let vault_root = tmp.path().join("vault");

        let src_dir = workspace.join("黑太子_源工程_BL");
        let empty_pmx_dir = workspace.join("黑太子_导出_PMX");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&empty_pmx_dir).unwrap();

        fs::write(src_dir.join("black_prince.blend"), b"BLEND_SOURCE_ONLY").unwrap();
        fs::write(
            empty_pmx_dir.join("BlackPrince.pmx"),
            build_synthetic_pmx("tex/bp.png", 1.0, false),
        )
        .unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&workspace)).unwrap());
        let app = http_server::build_router(Arc::clone(&state), None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, assets) = json_request(&app, "GET", "/api/v2/assets", None).await;
        let arr = assets.as_array().unwrap();
        let src_asset_id = arr
            .iter()
            .find(|a| a["name"] == "黑太子_源工程_BL")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let pmx_asset_id = arr
            .iter()
            .find(|a| a["name"] == "黑太子_导出_PMX")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Commit source BL v1.0
        let (st, src_c1) = json_request(
            &app,
            "POST",
            &format!("/api/v2/assets/{src_asset_id}/commits"),
            Some(json!({ "branchName": "main", "message": "BL v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let src_c1_id = src_c1["commit"]["id"].as_str().unwrap().to_string();

        // 1. Same-asset export_shadow created from baseCommit MUST NOT write a self-referential exported_from dep
        let (st, same_comp) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{src_asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "pmx/main",
                "baseAssetId": src_asset_id,
                "baseBranchName": "main",
                "branchRole": "export_shadow",
                "createBranchFromBase": true,
                "fromCommitId": src_c1_id,
                "sourceCommitId": src_c1_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "same-asset shadow upsert failed: {same_comp}");
        let same_comp_id = same_comp["id"].as_str().unwrap().to_string();

        {
            let eng = vault_core::VaultEngine::open(&vault_root).unwrap();
            let deps = eng.db().list_commit_dependencies(&src_c1_id).unwrap();
            assert!(
                deps.iter()
                    .all(|d| !(d.role == "exported_from" && d.target_commit_id == src_c1_id)),
                "self-referential exported_from dep must never be created: {deps:?}"
            );
        }

        // mark-synced rejecting same commit ID with 400 Bad Request
        let (st, mark_same_err) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{same_comp_id}/mark-synced"),
            Some(json!({
                "sourceCommitId": src_c1_id,
                "shadowCommitId": src_c1_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400 for same commit: {mark_same_err}");

        // Source commit preview-sources must NOT report self-pointing upstreamSource or phantom dep:* linkedShadow
        let (st, src_ps) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{src_c1_id}/preview-sources"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(src_ps["upstreamSource"].is_null());
        for ls in src_ps["linkedShadows"].as_array().unwrap() {
            assert!(
                !ls["compositionId"].as_str().unwrap().starts_with("dep:"),
                "unexpected phantom dep linkedShadow: {ls}"
            );
        }

        // 2. Cross-asset export_shadow with createBranchFromBase=true MUST NOT clone upstream .blend files onto PMX asset
        let (st, cross_comp) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{pmx_asset_id}/branch-compositions"),
            Some(json!({
                "branchName": "pmx/from-bl",
                "baseAssetId": src_asset_id,
                "baseBranchName": "main",
                "branchRole": "export_shadow",
                "createBranchFromBase": true,
                "sourceCommitId": src_c1_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "cross-asset shadow upsert failed: {cross_comp}");

        let (st, pmx_graph) = json_request(
            &app,
            "GET",
            &format!("/api/v2/assets/{pmx_asset_id}/graph"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            pmx_graph["commits"].as_array().unwrap().len(),
            0,
            "cross-asset export_shadow must NOT clone upstream .blend files as a commit: {pmx_graph}"
        );
    }

    /// Builds a valid 2-material minimal PMX 2.0 binary file for part extraction & exact_restore tests.
    fn build_two_material_pmx(tex_body: &str, tex_hair: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"PMX ");
        buf.extend_from_slice(&2.0f32.to_le_bytes());
        buf.push(8);
        // UTF-8, 0 add_uv, vert_idx=2, tex_idx=1, mat_idx=1, bone_idx=1, morph_idx=1, rb_idx=1
        buf.extend_from_slice(&[1, 0, 2, 1, 1, 1, 1, 1]);

        let write_str = |b: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            b.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            b.extend_from_slice(bytes);
        };

        write_str(&mut buf, "OrigModelJP");
        write_str(&mut buf, "OrigModelEN");
        write_str(&mut buf, "OrigCommentJP");
        write_str(&mut buf, "OrigCommentEN");

        // 6 vertices (3 for BodyMat, 3 for HairMat)
        buf.extend_from_slice(&6i32.to_le_bytes());
        for i in 0..6 {
            let x = (i % 3) as f32;
            let y = if i >= 3 { 1.5f32 } else { 0.0f32 };
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&y.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.push(0); // BDEF1
            buf.push(0); // bone 0
            buf.extend_from_slice(&1.0f32.to_le_bytes()); // edge scale
        }

        // 6 indices (2 triangles)
        buf.extend_from_slice(&6i32.to_le_bytes());
        for idx in [0u16, 1, 2, 3, 4, 5] {
            buf.extend_from_slice(&idx.to_le_bytes());
        }

        // 2 textures
        buf.extend_from_slice(&2i32.to_le_bytes());
        write_str(&mut buf, tex_body);
        write_str(&mut buf, tex_hair);

        // 2 materials
        buf.extend_from_slice(&2i32.to_le_bytes());
        for (mi, name) in [(0u8, "BodyMat"), (1u8, "HairMat")] {
            write_str(&mut buf, name);
            write_str(&mut buf, name);
            for _ in 0..4 {
                buf.extend_from_slice(&1.0f32.to_le_bytes());
            }
            for _ in 0..3 {
                buf.extend_from_slice(&0.5f32.to_le_bytes());
            }
            buf.extend_from_slice(&5.0f32.to_le_bytes());
            for _ in 0..3 {
                buf.extend_from_slice(&0.2f32.to_le_bytes());
            }
            buf.push(0);
            for _ in 0..4 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            buf.extend_from_slice(&1.0f32.to_le_bytes());
            buf.push(mi); // tex idx
            buf.push(0xFF); // sphere idx
            buf.push(0); // sphere mode
            buf.push(1); // shared toon flag
            buf.push(0); // shared toon idx
            write_str(&mut buf, ""); // memo
            buf.extend_from_slice(&3i32.to_le_bytes()); // surface count
        }

        // 1 bone
        buf.extend_from_slice(&1i32.to_le_bytes());
        write_str(&mut buf, "センター");
        write_str(&mut buf, "Center");
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }
        buf.push(0xFF); // parent none
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        for _ in 0..3 {
            buf.extend_from_slice(&0.0f32.to_le_bytes());
        }

        // 0 morphs, 0 display frames, 0 rigid bodies, 0 joints
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf
    }

    #[tokio::test]
    async fn part_slot_registry_validation_custom_slot_and_protected_settings() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let ws = tmp.path().join("ws");
        fs::create_dir_all(&ws).unwrap();

        let state = AppState::initialize_with_options(Some(&vault_root), Some(&ws), None, "desktop")
            .unwrap();
        let app = http_server::build_router(Arc::new(state), None);

        // 1. Capabilities advertise all 4 new flags
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["supportsCustomPartSlots"], true);
        assert_eq!(caps["supportsAssemblyRecipes"], true);
        assert_eq!(caps["supportsExactPmxRestore"], true);
        assert_eq!(caps["supportsCompositionSync"], true);

        // 2. Default registry contains 11 built-ins including `head`
        let (st, reg) = json_request(&app, "GET", "/api/v2/parts/slots", None).await;
        assert_eq!(st, StatusCode::OK);
        let slots = reg["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 11);
        assert!(slots.iter().any(|s| s["key"] == "head" && s["builtin"] == true));

        // 3. Invalid slot key rejected with 400 INVALID_SLOT_KEY
        let (st, err) = json_request(
            &app,
            "PUT",
            "/api/v2/parts/slots",
            Some(json!({
                "slots": [{
                    "key": "../bad!",
                    "label": "Bad",
                    "role": "multi",
                    "keywords": ["bad"],
                    "defaultDrawOrder": 95,
                    "builtin": false
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400: {err}");
        assert_eq!(err["errorCode"], "INVALID_SLOT_KEY");

        // 4. Add custom `ears` slot and verify persistence
        let mut custom_slots = slots.clone();
        custom_slots.push(json!({
            "key": "ears",
            "label": "兽耳",
            "role": "multi",
            "keywords": ["neko_ear", "兽耳"],
            "defaultDrawOrder": 75,
            "builtin": false
        }));
        let (st, saved) = json_request(
            &app,
            "PUT",
            "/api/v2/parts/slots",
            Some(json!({ "slots": custom_slots })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "save slots failed: {saved}");
        assert!(saved["slots"].as_array().unwrap().iter().any(|s| s["key"] == "ears" && s["builtin"] == false));

        // 5. Protected setting guard prevents generic settings overwrite
        assert!(vault_core::VaultDb::is_protected_internal_setting_key(
            vault_core::VaultDb::PART_SLOT_REGISTRY_SETTING_KEY
        ));
        let (st, cur_settings) = json_request(&app, "GET", "/api/settings", None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = json_request(&app, "PUT", "/api/settings", Some(cur_settings)).await;
        assert_eq!(st, StatusCode::OK);

        let (st, reg_after) = json_request(&app, "GET", "/api/v2/parts/slots", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(reg_after["slots"].as_array().unwrap().iter().any(|s| s["key"] == "ears"));
    }

    #[tokio::test]
    async fn pmx_extract_exact_restore_and_free_compose_recipe() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let ws = tmp.path().join("ws");
        let model_dir = ws.join("TestChar_Base_PMX");
        fs::create_dir_all(&model_dir).unwrap();

        let mut source = scanner_pmx::pmx_codec::parse_full_pmx_bytes(
            &build_two_material_pmx("body.png", "hair.png"),
        )
        .unwrap();
        // Listed but not used by a material, unlike an ordinary loose sidecar.
        source.textures.push("hair_flow.png".into());
        let src_pmx = scanner_pmx::pmx_codec::write_full_pmx_bytes(&source).unwrap();
        let src_pmx_blake3 = vault_core::CasStore::hash_bytes(&src_pmx);
        fs::write(model_dir.join("model.pmx"), &src_pmx).unwrap();
        fs::write(model_dir.join("body.png"), minimal_png_bytes(4, 4)).unwrap();
        fs::write(model_dir.join("hair.png"), minimal_png_bytes(4, 4)).unwrap();
        fs::write(model_dir.join("hair_flow.png"), minimal_png_bytes(2, 2)).unwrap();

        let state = AppState::initialize_with_options(Some(&vault_root), Some(&ws), None, "desktop")
            .unwrap();
        let app = http_server::build_router(Arc::new(state), None);

        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, lib) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        let var_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (st, snap) = json_request(
            &app,
            "POST",
            &format!("/api/variants/{var_id}/versions"),
            Some(json!({ "message": "source v1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let src_commit_id = snap["id"].as_str().unwrap().to_string();

        // Index parts
        let (st, idx_res) = json_request(
            &app,
            "POST",
            "/api/v2/parts/index",
            Some(json!({ "commitId": src_commit_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "index failed: {idx_res}");
        let parts = idx_res["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "expected 2 parts: {parts:?}");

        let mut extracted_slots = Vec::new();
        for p in parts {
            let pid = p["id"].as_str().unwrap();
            let slot_name = p["slot"].as_str().unwrap().to_string();
            let (st, ext) = json_request(
                &app,
                "POST",
                &format!("/api/v2/parts/{pid}/extract"),
                Some(json!({})),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "extract failed: {ext}");
            let part_cid = ext["commitId"].as_str().unwrap().to_string();
            let part_aid = ext["partAssetId"].as_str().unwrap().to_string();

            // Verify pmx_exact_restore_manifest.json was emitted alongside part_manifest.json
            let (st, manifest) = json_request(
                &app,
                "GET",
                &format!("/api/v2/commits/{part_cid}/manifest"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let files = manifest["files"].as_array().unwrap();
            assert!(
                files.iter().any(|f| f["relPath"] == "pmx_exact_restore_manifest.json"),
                "missing pmx_exact_restore_manifest.json in {files:?}"
            );

            extracted_slots.push(json!({
                "slot": slot_name,
                "assetId": part_aid,
                "commitId": part_cid,
            }));
        }

        // Exact restore assembly -> byte-identical BLAKE3!
        let (st, exact_build) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "resolveRequest": {
                    "name": "ExactOut",
                    "slots": extracted_slots,
                    "requestedOutputs": ["pmx"]
                },
                "targetFormat": "pmx",
                "saveAsAssetName": "ExactOutSaved",
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "exact_restore",
                    "baseSlot": "body",
                    "strictExactRestore": true
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "exact build failed: {exact_build}");
        assert_eq!(exact_build["status"], "succeeded", "{exact_build}");
        assert_eq!(exact_build["exactRestoreAttempted"], true);
        assert_eq!(exact_build["exactRestoreVerified"], true, "{exact_build}");
        assert_eq!(exact_build["sourceBlake3"].as_str(), Some(src_pmx_blake3.as_str()));
        assert_eq!(exact_build["outputBlake3"].as_str(), Some(src_pmx_blake3.as_str()));
        assert!(exact_build["preservedExtraAssets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "hair_flow.png"));

        // Free compose assembly with custom materialDrawOrder, modelInfo & extraAssetPaths
        let (st, free_build) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "resolveRequest": {
                    "name": "FreeOut",
                    "slots": extracted_slots,
                    "requestedOutputs": ["pmx"]
                },
                "targetFormat": "pmx",
                "saveAsAssetName": "FreeOutSaved",
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "free_compose",
                    "baseSlot": "body",
                    "pmx": {
                        "materialDrawOrder": ["HairMat", "BodyMat"],
                        "modelInfo": {
                            "preserveFromBase": false,
                            "nameJp": "CustomJP",
                            "nameEn": "CustomEN"
                        },
                        "extraAssetPaths": ["hair_flow.png"]
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "free build failed: {free_build}");
        assert_eq!(free_build["status"], "succeeded", "{free_build}");
        let free_cid = free_build["outputCommitId"].as_str().unwrap().to_string();

        let eng = vault_core::VaultEngine::open(&vault_root).unwrap();
        let free_files = eng.db().list_version_files(&free_cid).unwrap();
        assert!(
            free_files.iter().any(|f| f.rel_path.eq_ignore_ascii_case("hair_flow.png")),
            "hair_flow.png must be bundled zero-copy in free_compose output"
        );
        let pmx_vf = free_files
            .iter()
            .find(|f| f.role == vault_core::FileRole::Pmx)
            .unwrap();
        let doc = scanner_pmx::pmx_codec::parse_full_pmx_bytes(
            &eng.read_blob(&pmx_vf.blake3_hash).unwrap(),
        )
        .unwrap();
        assert_eq!(doc.model_info.name_jp, "CustomJP");
        assert_eq!(doc.model_info.name_en, "CustomEN");
        assert_eq!(doc.materials[0].name_jp, "HairMat");
        assert_eq!(doc.materials[1].name_jp, "BodyMat");
    }

    #[tokio::test]
    async fn sync_compositions_idempotent_push_pull_and_drift_status() {
        let tmp = TempDir::new().unwrap();
        let pc_vault = tmp.path().join("pc_vault");
        let pc_ws = tmp.path().join("pc_ws");
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        let model_dir = pc_ws.join("CharA_Outfit_PMX");
        fs::create_dir_all(&model_dir).unwrap();
        fs::create_dir_all(&nas_ws).unwrap();
        fs::write(model_dir.join("base.pmx"), build_synthetic_pmx("tex.png", 1.0, false)).unwrap();
        fs::write(model_dir.join("tex.png"), minimal_png_bytes(4, 4)).unwrap();

        let pc_state = Arc::new(
            AppState::initialize_with_options(Some(&pc_vault), Some(&pc_ws), None, "desktop")
                .unwrap(),
        );
        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_ws), None, "nas")
                .unwrap(),
        );
        let pc_app = http_server::build_router(Arc::clone(&pc_state), None);
        let nas_app = http_server::build_router(Arc::clone(&nas_state), None);

        // Scan & commit c1 on PC
        let (st, _) = json_request(&pc_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, lib) = json_request(&pc_app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        let var_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, c1) = json_request(
            &pc_app,
            "POST",
            &format!("/api/variants/{var_id}/versions"),
            Some(json!({ "message": "base c1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let c1_id = c1["id"].as_str().unwrap().to_string();

        // Create derived branch + composition with recipe on PC
        let (st, comp) = json_request(
            &pc_app,
            "PUT",
            &format!("/api/v2/assets/{var_id}/branch-compositions"),
            Some(json!({
                "branchName": "variant-a",
                "baseAssetId": var_id,
                "baseBranchName": "main",
                "branchRole": "source",
                "composeMode": "file_overlay",
                "createBranchFromBase": true,
                "fromCommitId": c1_id,
                "runInitialSync": true,
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "file_overlay",
                    "baseSlot": "body",
                    "strictExactRestore": false
                },
                "slots": []
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pc upsert comp failed: {comp}");
        let bc1_id = comp["initialSync"]["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Seed c1 and bc1 blobs & manifests onto NAS (mirroring a completed push)
        let mut nas_var_id = String::new();
        for cid in [&c1_id, &bc1_id] {
            let bundle = pc_state.get_version_bundle(cid).unwrap();
            for f in &bundle.files {
                let bytes = pc_state.read_blob_bytes(&f.blake3_hash).unwrap();
                nas_state.put_verified_blob(&f.blake3_hash, &bytes).unwrap();
            }
            let payload = vault_core::SyncReceiveVersionPayload {
                character_name: bundle.character.name,
                character_notes: bundle.character.notes,
                skin_name: bundle.skin.name,
                skin_description: bundle.skin.description,
                variant_name: bundle.variant.name,
                variant_work_dir: bundle.variant.work_dir,
                variant_tags: bundle.variant.tags,
                asset_kind: bundle.asset_kind.clone(),
                thumbnail_path: bundle.version.thumbnail_path.or(bundle.variant.thumbnail_path),
                version_id: bundle.version.id.clone(),
                parent_version_id: bundle.version.parent_version_id,
                branch_name: bundle.version.branch_name,
                version_label: bundle.version.version_label,
                message: bundle.version.message,
                is_release: bundle.version.is_release,
                source_type: bundle.version.source_type,
                source_ref: bundle.version.source_ref,
                pmx_stats: bundle.version.pmx_stats,
                created_at: Some(bundle.version.created_at),
                files: bundle
                    .files
                    .into_iter()
                    .map(|f| vault_core::SyncVersionFilePayload {
                        rel_path: f.rel_path,
                        abs_source_path: f.abs_source_path,
                        role: f.role,
                        blake3_hash: f.blake3_hash,
                        raw_size: f.raw_size,
                        mtime: f.mtime,
                    })
                    .collect(),
            };
            nas_var_id = nas_state.receive_synced_version(payload).unwrap().variant_id;
        }
        assert_ne!(
            nas_var_id, var_id,
            "verifies AssetSyncRef resolves across divergent PC/NAS variant UUIDs"
        );

        // Push compositions twice to NAS to verify idempotency
        let push_req = pc_state
            .build_sync_compositions_push_request(&var_id, &bc1_id)
            .unwrap();
        let push_json = serde_json::to_value(&push_req).unwrap();
        for _ in 0..2 {
            let (st, resp) =
                json_request(&nas_app, "POST", "/api/v2/sync/compositions", Some(push_json.clone()))
                    .await;
            assert_eq!(st, StatusCode::OK, "sync compositions failed: {resp}");
            assert_eq!(resp["syncedCompositions"], 1, "{resp}");
            assert!(resp["syncedDependencies"].as_u64().unwrap() >= 1, "{resp}");
        }

        // Verify NAS reports `up_to_date` (NOT stale "base_updated"!) and preserves recipe
        let (st, nas_list) = json_request(
            &nas_app,
            "GET",
            &format!("/api/v2/assets/{nas_var_id}/branch-compositions"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{nas_list}");
        let nas_comps = nas_list["compositions"].as_array().unwrap();
        assert_eq!(nas_comps.len(), 1);
        assert_eq!(nas_comps[0]["driftStatus"], "up_to_date", "{nas_comps:?}");
        assert_eq!(nas_comps[0]["lastSyncedBaseCommitId"].as_str(), Some(c1_id.as_str()));
        assert_eq!(nas_comps[0]["lastSyncedBranchCommitId"].as_str(), Some(bc1_id.as_str()));
        assert_eq!(nas_comps[0]["recipe"]["mode"], "file_overlay");

        // Verify GET /api/v2/sync/compositions/:asset_id returns the full bundle
        let (st, pulled) = json_request(
            &nas_app,
            "GET",
            &format!("/api/v2/sync/compositions/{nas_var_id}?commitId={bc1_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pulled}");
        assert_eq!(pulled["compositions"].as_array().unwrap().len(), 1);
        assert!(pulled["dependencies"].as_array().unwrap().len() >= 1);
    }

    #[tokio::test]
    async fn verify_assembly_headless_guard_and_hook_traversal_rejection() {
        let tmp = TempDir::new().unwrap();
        let nas_root = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        let desk_root = tmp.path().join("desk_vault");
        let desk_ws = tmp.path().join("desk_ws");
        fs::create_dir_all(&nas_ws).unwrap();
        fs::create_dir_all(&desk_ws).unwrap();

        let nas_state =
            AppState::initialize_with_options(Some(&nas_root), Some(&nas_ws), None, "nas").unwrap();
        let desk_state =
            AppState::initialize_with_options(Some(&desk_root), Some(&desk_ws), None, "desktop")
                .unwrap();
        let nas_app = http_server::build_router(Arc::new(nas_state), None);
        let desk_app = http_server::build_router(Arc::new(desk_state), None);

        // 1. Headless NAS rejects verify-assembly with 403 Forbidden
        let (st, _) = json_request(
            &nas_app,
            "POST",
            "/api/v2/commits/missing/verify-assembly",
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);

        // 2. Headless NAS rejects custom hooks on build_assembly with 400 HOOKS_DESKTOP_ONLY
        let (st, err) = json_request(
            &nas_app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "resolveRequest": {
                    "name": "TestHook",
                    "slots": [{ "slot": "body", "assetId": "a1", "commitId": "c1" }],
                    "requestedOutputs": ["blend"]
                },
                "targetFormat": "blend",
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "free_compose",
                    "baseSlot": "body",
                    "hooks": { "preMerge": "safe.py" }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "HOOKS_DESKTOP_ONLY");

        // 3. Desktop mode rejects path-traversal hook filenames with 400 INVALID_HOOK_NAME
        for bad_hook in ["../evil.py", "sub/evil.py", "C:\\evil.py", "evil.sh"] {
            let (st, err) = json_request(
                &desk_app,
                "POST",
                "/api/v2/assemblies/build",
                Some(json!({
                    "resolveRequest": {
                        "name": "BadHook",
                        "slots": [{ "slot": "body", "assetId": "a1", "commitId": "c1" }],
                        "requestedOutputs": ["blend"]
                    },
                    "targetFormat": "blend",
                    "recipe": {
                        "schemaVersion": 1,
                        "mode": "free_compose",
                        "baseSlot": "body",
                        "hooks": { "preMerge": bad_hook }
                    }
                })),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "hook {bad_hook}: {err}");
            assert_eq!(err["errorCode"], "INVALID_HOOK_NAME", "hook {bad_hook}: {err}");
        }
    }

    #[tokio::test]
    async fn wave_b_review_regressions_hooks_ref_path_multifolder_overlay_and_settings() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let ws = tmp.path().join("ws");
        let outside_dir = tmp.path().join("outside");
        fs::create_dir_all(&outside_dir).unwrap();
        let outside_blend = outside_dir.join("secret.blend");
        fs::write(&outside_blend, b"BLENDER").unwrap();

        // Multi-folder PMX variant: PMX inside `01_PMX/04_Sleep/`, sibling texture in `02_Other/`
        let model_dir = ws.join("MultiFolder_Sleep_PMX");
        let pmx_sub = model_dir.join("01_PMX").join("04_Sleep");
        let sibling_sub = model_dir.join("02_Other");
        fs::create_dir_all(&pmx_sub).unwrap();
        fs::create_dir_all(&sibling_sub).unwrap();
        let src_pmx = build_two_material_pmx("body.png", "hair.png");
        fs::write(pmx_sub.join("AC_Sleep.pmx"), &src_pmx).unwrap();
        fs::write(pmx_sub.join("body.png"), minimal_png_bytes(4, 4)).unwrap();
        fs::write(pmx_sub.join("hair.png"), minimal_png_bytes(4, 4)).unwrap();
        fs::write(pmx_sub.join("local_sidecar.png"), minimal_png_bytes(2, 2)).unwrap();
        fs::write(sibling_sub.join("sibling_unrelated.png"), minimal_png_bytes(2, 2)).unwrap();
        let valid_ws_blend = model_dir.join("valid_ref.blend");
        fs::write(&valid_ws_blend, b"BLENDER").unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&ws), None, "desktop")
                .unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // 1. Scan & create a true multi-folder commit containing BOTH `01_PMX/04_Sleep/*` AND `02_Other/sibling_unrelated.png`
        let (st, _) = json_request(&app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (st, lib) = json_request(&app, "GET", "/api/library", None).await;
        assert_eq!(st, StatusCode::OK);
        let var_id = lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let src_cid = {
            let eng = vault_core::VaultEngine::open(&vault_root).unwrap();
            let png4 = minimal_png_bytes(4, 4);
            let png2 = minimal_png_bytes(2, 2);
            let cres = eng
                .create_commit_from_entries(
                    &var_id,
                    "main",
                    &[],
                    None,
                    "multi v1",
                    false,
                    Some("test"),
                    vec![
                        vault_core::SynthesizedCommitEntry {
                            rel_path: "01_PMX/04_Sleep/AC_Sleep.pmx".to_string(),
                            role: vault_core::FileRole::Pmx,
                            source: vault_core::CommitEntrySource::RawBytes { bytes: src_pmx.clone() },
                        },
                        vault_core::SynthesizedCommitEntry {
                            rel_path: "01_PMX/04_Sleep/body.png".to_string(),
                            role: vault_core::FileRole::Texture,
                            source: vault_core::CommitEntrySource::RawBytes { bytes: png4.clone() },
                        },
                        vault_core::SynthesizedCommitEntry {
                            rel_path: "01_PMX/04_Sleep/hair.png".to_string(),
                            role: vault_core::FileRole::Texture,
                            source: vault_core::CommitEntrySource::RawBytes { bytes: png4 },
                        },
                        vault_core::SynthesizedCommitEntry {
                            rel_path: "01_PMX/04_Sleep/local_sidecar.png".to_string(),
                            role: vault_core::FileRole::Texture,
                            source: vault_core::CommitEntrySource::RawBytes { bytes: png2.clone() },
                        },
                        vault_core::SynthesizedCommitEntry {
                            rel_path: "02_Other/sibling_unrelated.png".to_string(),
                            role: vault_core::FileRole::Texture,
                            source: vault_core::CommitEntrySource::RawBytes { bytes: png2 },
                        },
                    ],
                )
                .unwrap();
            cres.commit.id
        };

        // 2. PUT /api/settings must strip protected internal keys from returned & cached extra
        let (st, mut cur_settings) = json_request(&app, "GET", "/api/settings", None).await;
        assert_eq!(st, StatusCode::OK);
        cur_settings["extra"] = json!({
            "part_slot_registry": "[]",
            "userNote": "keep"
        });
        let (st, updated_settings) =
            json_request(&app, "PUT", "/api/settings", Some(cur_settings)).await;
        assert_eq!(st, StatusCode::OK);
        assert!(updated_settings["extra"].get("part_slot_registry").is_none());
        assert_eq!(updated_settings["extra"]["userNote"], "keep");

        // 3. Invalid hook rejected with 400 INVALID_HOOK_NAME on upsert/save/build(sources)/sync
        let (st, err) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{var_id}/branch-compositions"),
            Some(json!({
                "branchName": "bad-hook-br",
                "baseAssetId": var_id,
                "baseBranchName": "main",
                "branchRole": "source",
                "composeMode": "auto",
                "runInitialSync": false,
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "free_compose",
                    "baseSlot": "body",
                    "hooks": { "preMerge": "../evil.py" }
                },
                "slots": []
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "INVALID_HOOK_NAME");

        let (st, err) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/save",
            Some(json!({
                "kind": "outfit",
                "name": "BadHookOutfit",
                "slots": [{ "slot": "body", "assetId": var_id, "commitId": src_cid }],
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "free_compose",
                    "baseSlot": "body",
                    "hooks": { "postMerge": "../evil.py" }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "INVALID_HOOK_NAME");

        let (st, err) = json_request(
            &app,
            "POST",
            "/api/v2/assemblies/build",
            Some(json!({
                "resolveRequest": {
                    "name": "BadSourcesHook",
                    "slots": [{ "slot": "body", "assetId": var_id, "commitId": src_cid }],
                    "requestedOutputs": ["sources"]
                },
                "targetFormat": "sources",
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "free_compose",
                    "baseSlot": "body",
                    "hooks": { "postVerify": "../evil.py" }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "INVALID_HOOK_NAME");

        let (st, err) = json_request(
            &app,
            "POST",
            "/api/v2/sync/compositions",
            Some(json!({
                "compositions": [{
                    "asset": { "assetId": var_id, "assetName": "A", "assetKind": "model" },
                    "branchName": "sync-bad-hook",
                    "baseAsset": { "assetId": var_id, "assetName": "A", "assetKind": "model" },
                    "baseBranchName": "main",
                    "branchRole": "source",
                    "composeMode": "auto",
                    "recipe": {
                        "schemaVersion": 1,
                        "mode": "free_compose",
                        "baseSlot": "body",
                        "hooks": { "preMerge": "sub/evil.py" }
                    },
                    "slots": []
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "INVALID_HOOK_NAME");

        // 4. referenceBlendPath security validation (outside-root / UNC rejected, valid workspace path accepted)
        {
            let eng = vault_core::VaultEngine::open(&vault_root).unwrap();
            let s = state.get_settings().unwrap();
            assert!(crate::v2_assemblies::validate_allowed_reference_blend_path(
                &eng,
                &s,
                &outside_blend.to_string_lossy()
            )
            .is_err());
            assert!(crate::v2_assemblies::validate_allowed_reference_blend_path(
                &eng,
                &s,
                "\\\\evil-host\\share\\ref.blend"
            )
            .is_err());
            assert!(crate::v2_assemblies::validate_allowed_reference_blend_path(
                &eng,
                &s,
                &valid_ws_blend.to_string_lossy()
            )
            .is_ok());
        }
        let parsed_req: crate::api_types::VerifyCommitAssemblyRequest = serde_json::from_value(
            json!({ "referenceBlendPath": valid_ws_blend.to_string_lossy() }),
        )
        .unwrap();
        assert!(parsed_req.reference_blend_path.is_some());

        // 5. Multi-folder PMX extract excludes sibling_unrelated.png while retaining local_sidecar.png
        let (st, idx) = json_request(
            &app,
            "POST",
            "/api/v2/parts/index",
            Some(json!({ "commitId": src_cid })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{idx}");
        let parts = idx["parts"].as_array().unwrap();
        let first_pid = parts[0]["id"].as_str().unwrap().to_string();

        // Invalid slot key rejected on PATCH /api/v2/parts/:id/binding
        let (st, err) = json_request(
            &app,
            "PATCH",
            &format!("/api/v2/parts/{first_pid}/binding"),
            Some(json!({ "slot": "../bad!" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["errorCode"], "INVALID_SLOT_KEY");

        let (st, ext) = json_request(
            &app,
            "POST",
            &format!("/api/v2/parts/{first_pid}/extract"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{ext}");
        let part_aid = ext["partAssetId"].as_str().unwrap().to_string();
        let part_cid = ext["commitId"].as_str().unwrap().to_string();
        let (st, pman) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{part_cid}/manifest"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let pfiles = pman["files"].as_array().unwrap();
        assert!(pfiles.iter().any(|f| f["relPath"] == "local_sidecar.png"));
        assert!(
            !pfiles
                .iter()
                .any(|f| f["relPath"].as_str().unwrap_or("").contains("sibling_unrelated")),
            "sibling-folder texture leaked into L2 part commit: {pfiles:?}"
        );

        // 6. Branch sync with pmx_assemble MUST exclude pmx_exact_restore_manifest.json from derived commit
        let (st, comp_pmx) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{var_id}/branch-compositions"),
            Some(json!({
                "branchName": "sync-no-manifest",
                "baseAssetId": var_id,
                "baseBranchName": "main",
                "branchRole": "source",
                "composeMode": "pmx_assemble",
                "createBranchFromBase": true,
                "fromCommitId": src_cid,
                "runInitialSync": true,
                "slots": [{
                    "slot": "hair",
                    "ordinal": 0,
                    "sourceKind": "part_asset",
                    "targetAssetId": part_aid,
                    "targetBranchName": "main",
                    "trackingMode": "follow_branch",
                    "enabled": true
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{comp_pmx}");
        let synced_cid = comp_pmx["initialSync"]["commit"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, sman) = json_request(
            &app,
            "GET",
            &format!("/api/v2/commits/{synced_cid}/manifest"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let sfiles = sman["files"].as_array().unwrap();
        assert!(
            !sfiles
                .iter()
                .any(|f| f["relPath"] == "pmx_exact_restore_manifest.json"),
            "pmx_exact_restore_manifest.json leaked into assembled branch commit: {sfiles:?}"
        );

        // 7. recipe.mode == "file_overlay" resolves effectiveComposeMode == "file_overlay" when composeMode is auto
        let (st, comp_ov) = json_request(
            &app,
            "PUT",
            &format!("/api/v2/assets/{var_id}/branch-compositions"),
            Some(json!({
                "branchName": "ov-recipe",
                "baseAssetId": var_id,
                "baseBranchName": "main",
                "branchRole": "source",
                "composeMode": "auto",
                "createBranchFromBase": true,
                "fromCommitId": src_cid,
                "runInitialSync": false,
                "recipe": {
                    "schemaVersion": 1,
                    "mode": "file_overlay",
                    "baseSlot": "body"
                },
                "slots": [{
                    "slot": "hair",
                    "ordinal": 0,
                    "sourceKind": "part_asset",
                    "targetAssetId": part_aid,
                    "targetBranchName": "main",
                    "trackingMode": "follow_branch",
                    "enabled": true
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{comp_ov}");
        let ov_comp_id = comp_ov["id"].as_str().unwrap().to_string();
        let (st, prev_ov) = json_request(
            &app,
            "POST",
            &format!("/api/v2/branch-compositions/{ov_comp_id}/preview-sync"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prev_ov}");
        assert_eq!(prev_ov["effectiveComposeMode"], "file_overlay", "{prev_ov}");

        // 8. Desktop verify-assembly on PMX-only commit succeeds via pure-Rust pmx-consistency-v1 fallback
        let (st, pmx_verify) = json_request(
            &app,
            "POST",
            &format!("/api/v2/commits/{src_cid}/verify-assembly"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pmx_verify}");
        assert_eq!(pmx_verify["engine"], "pmx-consistency-v1");
        assert_eq!(pmx_verify["passed"], true);
    }

    #[tokio::test]
    async fn skill_and_lesson_hub_http_api_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                None,
                "server",
                false,
                false,
                None,
            )
            .unwrap(),
        );
        let app = http_server::build_router(state, None);

        // 1. Push skill bundle (SKILL.md + references/guide.md + binary file)
        let skill_md = "---\nname: PMX Rigging Helper\ndescription: 角色物理刚体与骨骼绑定排查指南\ntags: [pmx, rigging, 物理刚体]\n---\n# PMX Rigging Helper\nUse this workflow for skirt rigidbody and bone checks.\n";
        let guide_md = "# Detailed Guide\nInspect J-point offsets and damping before exporting.\n";
        let binary_payload: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x00, 0x01, 0xFE, 0xFF, 0x42];
        let binary_b64 = crate::v2_skills::encode_base64(&binary_payload);

        let (st, push_res) = json_request(
            &app,
            "POST",
            "/api/v2/skills/sync/push",
            Some(json!({
                "sourceNode": "pc-workstation",
                "skills": [{
                    "slug": "pmx-rigging-helper",
                    "scope": "blender-workspace",
                    "changelog": "initial bundle",
                    "files": [
                        { "relPath": "SKILL.md", "contentText": skill_md },
                        { "relPath": "references/guide.md", "contentText": guide_md },
                        { "relPath": "assets/icon.bin", "contentBase64": binary_b64, "mimeType": "application/octet-stream", "isText": false }
                    ]
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "skill push failed: {push_res}");
        let res0 = &push_res["results"][0];
        assert_eq!(res0["slug"], "pmx-rigging-helper");
        assert_eq!(res0["status"], "pushed");
        assert_eq!(res0["revisionNo"], 1);
        assert_eq!(res0["fileCount"], 3);

        // 2. Verify FTS5 English search and CJK search on GET /api/v2/skills
        let (st, en_list) =
            json_request(&app, "GET", "/api/v2/skills?q=rigidbody&scope=blender-workspace", None)
                .await;
        assert_eq!(st, StatusCode::OK, "{en_list}");
        assert_eq!(en_list["total"], 1);
        assert_eq!(en_list["skills"][0]["slug"], "pmx-rigging-helper");

        let (st, cjk_list) = json_request(
            &app,
            "GET",
            "/api/v2/skills?q=%E7%89%A9%E7%90%86%E5%88%9A%E4%BD%93&scope=blender-workspace",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cjk_list}");
        assert_eq!(cjk_list["total"], 1);
        assert_eq!(cjk_list["skills"][0]["slug"], "pmx-rigging-helper");

        // 3. Verify GET /api/v2/skills/:slug
        let (st, detail) =
            json_request(&app, "GET", "/api/v2/skills/pmx-rigging-helper", None).await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(detail["skill"]["slug"], "pmx-rigging-helper");
        assert_eq!(detail["skill"]["currentRevisionNo"], 1);
        assert!(detail["skillMd"].as_str().unwrap().contains("skirt rigidbody"));
        assert_eq!(detail["files"].as_array().unwrap().len(), 3);
        let bin_hash = detail["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["relPath"] == "assets/icon.bin")
            .unwrap()["blake3Hash"]
            .as_str()
            .unwrap()
            .to_string();

        // 4. Verify GET /api/v2/skills/:slug/file?path=... for text & binary files
        let guide_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/skills/pmx-rigging-helper/file?path=references/guide.md")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(guide_resp.status(), StatusCode::OK);
        assert_eq!(
            guide_resp.headers().get("x-skill-revision-no").unwrap(),
            "1"
        );
        let guide_bytes = guide_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(guide_bytes.as_ref(), guide_md.as_bytes());

        let bin_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/skills/pmx-rigging-helper/file?path=assets/icon.bin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bin_resp.status(), StatusCode::OK);
        let got_bin = bin_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(got_bin.as_ref(), binary_payload.as_slice());

        // 5. Path traversal rejected with 400
        let (st, trav_err) = json_request(
            &app,
            "GET",
            "/api/v2/skills/pmx-rigging-helper/file?path=../outside.txt",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "traversal must return 400: {trav_err}");

        // 6. expectedRevisionNo mismatch returns 409 SKILL_CONFLICT
        let (st, conflict_res) = json_request(
            &app,
            "POST",
            "/api/v2/skills/sync/push",
            Some(json!({
                "skills": [{
                    "slug": "pmx-rigging-helper",
                    "scope": "blender-workspace",
                    "expectedRevisionNo": 99,
                    "files": [
                        { "relPath": "SKILL.md", "contentText": "# Changed\n" }
                    ]
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "expected 409 conflict: {conflict_res}");
        assert_eq!(conflict_res["errorCode"], "SKILL_CONFLICT");
        assert_eq!(conflict_res["currentRevisionNo"], 1);

        // 7. POST /api/v2/skill-lessons: memory (active immediately) vs rule (pending candidate -> approve -> searchable with hitCount)
        let (st, mem_res) = json_request(
            &app,
            "POST",
            "/api/v2/skill-lessons",
            Some(json!({
                "title": "Skirt collider bounce",
                "problem": "Skirt rigid body explodes when mass=0 with Bearer sk-secret1234567890abcdef",
                "solution": "Set angular damping to 0.85 and verify J-point limits",
                "tags": ["pmx", "physics"],
                "scope": "blender-workspace",
                "tier": "memory"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "memory lesson failed: {mem_res}");
        assert_eq!(mem_res["writtenDirectly"], true);
        assert!(mem_res["lesson"]["id"].is_string());
        assert!(
            !mem_res["lesson"]["problem"]
                .as_str()
                .unwrap()
                .contains("sk-secret1234567890abcdef"),
            "secret must be redacted in stored lesson"
        );

        let (st, rule_res) = json_request(
            &app,
            "POST",
            "/api/v2/skill-lessons",
            Some(json!({
                "title": "PMX 头发贴图色彩规范",
                "problem": "导出 PMX 后头发出现明显色块断层",
                "solution": "按发束整理 UV 并关闭错误的高光法线叠加",
                "errorSignature": "HAIR_BANDING_ARTIFACT",
                "tags": ["pmx", "头发"],
                "scope": "blender-workspace",
                "tier": "rule"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "rule candidate failed: {rule_res}");
        assert_eq!(rule_res["writtenDirectly"], false);
        assert!(rule_res["lesson"].is_null());
        let cand_id = rule_res["candidate"]["id"].as_str().unwrap().to_string();
        assert_eq!(rule_res["candidate"]["status"], "pending");

        let (st, cands) = json_request(
            &app,
            "GET",
            "/api/v2/skill-lessons/candidates?scope=blender-workspace&status=pending",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cands}");
        assert_eq!(cands["total"], 1);
        assert_eq!(cands["candidates"][0]["id"], cand_id);

        let (st, rev_res) = json_request(
            &app,
            "POST",
            &format!("/api/v2/skill-lessons/candidates/{cand_id}/review"),
            Some(json!({
                "action": "approve",
                "targetTier": "rule",
                "note": "verified in production",
                "actorNode": "pc-workstation"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "approve candidate failed: {rev_res}");
        assert_eq!(rev_res["candidate"]["status"], "approved_rule");
        let promoted_id = rev_res["lesson"]["id"].as_str().unwrap().to_string();

        // Search promoted rule lesson twice and verify hitCount increments
        let (st, search1) = json_request(
            &app,
            "GET",
            "/api/v2/skill-lessons?q=HAIR_BANDING_ARTIFACT&scope=blender-workspace",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{search1}");
        assert_eq!(search1["total"], 1);
        assert_eq!(search1["lessons"][0]["id"], promoted_id);
        let hits1 = search1["lessons"][0]["hitCount"].as_u64().unwrap();
        assert!(hits1 >= 1, "hitCount should increment on search: {search1}");

        let (st, search2) = json_request(
            &app,
            "GET",
            "/api/v2/skill-lessons?q=HAIR_BANDING_ARTIFACT&scope=blender-workspace",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{search2}");
        let hits2 = search2["lessons"][0]["hitCount"].as_u64().unwrap();
        assert_eq!(hits2, hits1 + 1, "hitCount must increment on second search");

        // 8. GET /api/v2/skill-lessons/budget
        let (st, budget) = json_request(
            &app,
            "GET",
            "/api/v2/skill-lessons/budget?scope=blender-workspace",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{budget}");
        assert_eq!(budget["fileByteLimit"], 24_000);
        assert_eq!(budget["aggregateTokenLimit"], 20_000);
        assert!(budget["totalEstimatedTokens"].as_u64().unwrap() > 0);
        assert!(!budget["items"].as_array().unwrap().is_empty());

        // 9. GC MUST protect skill blobs!
        let (st, gc_res) = json_request(
            &app,
            "POST",
            "/api/v2/vault/gc",
            Some(json!({ "dryRun": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "GC failed: {gc_res}");
        assert_eq!(gc_res["removedBlobs"], 0, "GC must not remove skill blobs: {gc_res}");

        let blob_after_gc = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{bin_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_after_gc.status(), StatusCode::OK);
        assert_eq!(
            blob_after_gc.into_body().collect().await.unwrap().to_bytes().as_ref(),
            binary_payload.as_slice()
        );
    }

    #[tokio::test]
    async fn native_streamable_http_mcp_auth_cors_tools_resources_prompts() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let token = "mcp-secret-token-2026";

        let state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&vault_root),
                Some(&workspace),
                Some(token.to_string()),
                "docker",
                true,
                false,
                None,
            )
            .unwrap(),
        );
        let app = http_server::build_router(state, None);

        // Verify capabilities advertise all 4 new flags (public endpoint)
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK, "{caps}");
        assert_eq!(caps["supportsSkillHub"], true);
        assert_eq!(caps["supportsRemoteMcp"], true);
        assert_eq!(caps["supportsPlaceholderCommits"], true);
        assert_eq!(caps["supportsEdgeMirror"], true);

        let init_payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "integration-test", "version": "1.0.0" }
            }
        });

        // 1. Both /mcp and /api/mcp MUST enforce 401 without token
        for ep in ["/mcp", "/api/mcp"] {
            let unauth = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(ep)
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&init_payload).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                unauth.status(),
                StatusCode::UNAUTHORIZED,
                "{ep} must reject unauthenticated requests"
            );
        }

        // 2. Verify auth via Bearer, X-Vault-Token, and ?token= on /mcp & /api/mcp
        let init_bearer = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("origin", "http://localhost:5173")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&init_payload).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(init_bearer.status(), StatusCode::OK);
        let session_id = init_bearer
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .expect("initialize must return Mcp-Session-Id header")
            .to_string();
        assert!(!session_id.is_empty());

        let expose_hdr = init_bearer
            .headers()
            .get("access-control-expose-headers")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        assert!(
            expose_hdr.contains("mcp-session-id"),
            "CORS must expose mcp-session-id, got '{expose_hdr}'"
        );
        let init_body: Value = serde_json::from_slice(
            &init_bearer.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(init_body["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init_body["result"]["serverInfo"]["name"], "model-vault-mcp");

        // X-Vault-Token on /api/mcp
        let xvt_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/mcp")
                    .header("x-vault-token", token)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 2,
                            "method": "ping"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(xvt_resp.status(), StatusCode::OK);

        // ?token= query auth on /mcp
        let qtok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/mcp?token={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "id": 3,
                            "method": "ping"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(qtok_resp.status(), StatusCode::OK);

        // 3. notifications/initialized returns 202 Accepted
        let notif_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("authorization", format!("Bearer {token}"))
                    .header("mcp-session-id", &session_id)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/initialized"
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(notif_resp.status(), StatusCode::ACCEPTED);

        let mcp_call = |rpc_body: Value| {
            let router = app.clone();
            let sid = session_id.clone();
            async move {
                let resp = router
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/mcp")
                            .header("authorization", format!("Bearer {token}"))
                            .header("mcp-session-id", sid)
                            .header("content-type", "application/json")
                            .body(Body::from(serde_json::to_vec(&rpc_body).unwrap()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = resp.status();
                let bytes = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&bytes).unwrap();
                (status, val)
            }
        };

        // 4. tools/list returns all 30 frozen tools (20 core + 2 read-only tool bundle tools + 3 skill rating/update/iterate tools + 5 project tools)
        let (st, tools_list) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/list",
            "params": {}
        }))
        .await;
        assert_eq!(st, StatusCode::OK);
        let tools = tools_list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 30, "expected exactly 30 MCP tools, got {}", tools.len());
        for required_tool in ["compare_project_revisions", "manage_project_version"] {
            assert!(
                tools.iter().any(|t| t["name"] == required_tool),
                "missing expected MCP tool {required_tool}"
            );
        }

        // Seed a skill via tools/call skills_upsert so resources/prompts/skills_* have data
        let (st, upsert_res) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "skills_upsert",
                "arguments": {
                    "slug": "mcp-test-skill",
                    "scope": "global",
                    "skillMd": "---\nname: MCP Test Skill\ndescription: Native HTTP MCP verification skill\n---\n# MCP Test Skill\nFollow these steps carefully.\n",
                    "changelog": "seed from mcp"
                }
            }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{upsert_res}");
        assert_ne!(upsert_res["result"]["isError"], true, "{upsert_res}");

        // 5. tools/call: skills_list, skills_get, record_lesson, search_lessons, vault_health, mirror_status
        let (st, sl) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": { "name": "skills_list", "arguments": { "query": "verification" } }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{sl}");
        assert_eq!(sl["result"]["structuredContent"]["total"], 1);

        let (st, sg) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": { "name": "skills_get", "arguments": { "slug": "mcp-test-skill" } }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{sg}");
        assert_eq!(
            sg["result"]["structuredContent"]["skill"]["slug"],
            "mcp-test-skill"
        );

        let (st, rl) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "record_lesson",
                "arguments": {
                    "title": "MCP Keepalive Lesson",
                    "problem": "SSE stream disconnects behind proxy",
                    "solution": "Emit periodic SSE comment pings every 25s",
                    "tier": "memory"
                }
            }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{rl}");
        assert_eq!(rl["result"]["structuredContent"]["writtenDirectly"], true);

        let (st, srch) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": { "name": "search_lessons", "arguments": { "query": "Keepalive" } }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{srch}");
        assert_eq!(srch["result"]["structuredContent"]["total"], 1);

        let (st, vh) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": { "name": "vault_health", "arguments": {} }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{vh}");
        assert_eq!(vh["result"]["structuredContent"]["ok"], true);

        let (st, ms) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": { "name": "mirror_status", "arguments": {} }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{ms}");
        assert!(ms["result"]["structuredContent"]["nodeId"].is_string());

        // 6. resources/list + resources/read (skill://<slug>/SKILL.md)
        let (st, rlist) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "resources/list",
            "params": {}
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{rlist}");
        let resources = rlist["result"]["resources"].as_array().unwrap();
        assert!(resources
            .iter()
            .any(|r| r["uri"] == "skill://mcp-test-skill/SKILL.md"));

        let (st, rread) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "resources/read",
            "params": { "uri": "skill://mcp-test-skill/SKILL.md" }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{rread}");
        assert!(rread["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Follow these steps carefully."));

        // 7. prompts/get (use_skill)
        let (st, pget) = mcp_call(json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "prompts/get",
            "params": {
                "name": "use_skill",
                "arguments": { "slug": "mcp-test-skill" }
            }
        }))
        .await;
        assert_eq!(st, StatusCode::OK, "{pget}");
        assert!(pget["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("MCP Test Skill"));

        // 8. DELETE /mcp returns 204 No Content
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/mcp")
                    .header("authorization", format!("Bearer {token}"))
                    .header("mcp-session-id", &session_id)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn placeholder_commits_and_edge_mirror_sync_end_to_end() {
        let tmp = TempDir::new().unwrap();
        let b_token = "primary-nas-token-2026";

        // Start ephemeral Primary NAS server B (with API token auth)
        let b_vault = tmp.path().join("b_vault");
        let b_work = tmp.path().join("b_work");
        fs::create_dir_all(&b_work).unwrap();
        let b_state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&b_vault),
                Some(&b_work),
                Some(b_token.to_string()),
                "docker",
                true,
                false,
                None,
            )
            .unwrap(),
        );
        let b_router = http_server::build_router(Arc::clone(&b_state), None);
        let b_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b_url = format!("http://{}", b_listener.local_addr().unwrap());
        let b_handle = tokio::spawn(async move {
            let _ = axum::serve(b_listener, b_router).await;
        });

        let client = reqwest::Client::new();

        // ---------------------------------------------------------------------
        // Part 1: Explicit Placeholder -> 409 COMMIT_INCOMPLETE -> GC protection -> Finalize -> Download
        // ---------------------------------------------------------------------
        let pmx_bytes = build_synthetic_pmx("TEX/skirt.png", 1.5, false);
        let tex_bytes = minimal_png_bytes(256, 256);
        let pmx_hash = vault_core::CasStore::hash_bytes(&pmx_bytes);
        let tex_hash = vault_core::CasStore::hash_bytes(&tex_bytes);
        let ph_commit_id = uuid::Uuid::new_v4().to_string();

        let ph_resp = client
            .post(format!("{b_url}/api/v2/sync/placeholder"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "commitId": ph_commit_id,
                "characterName": "MirrorChar",
                "skinName": "DefaultSkin",
                "variantName": "PlaceholderModel",
                "variantWorkDir": "MirrorChar_PMX",
                "branchName": "main",
                "parentCommitIds": [],
                "versionLabel": "v1.0",
                "message": "placeholder test commit",
                "isRelease": false,
                "originNodeId": "node-a-pc",
                "originNodeName": "Studio-PC-A",
                "advanceBranchRef": true,
                "files": [
                    { "relPath": "Model.pmx", "blake3Hash": pmx_hash, "rawSize": pmx_bytes.len(), "role": "pmx", "layout": "whole_blob" },
                    { "relPath": "TEX/skirt.png", "blake3Hash": tex_hash, "rawSize": tex_bytes.len(), "role": "texture", "layout": "whole_blob" }
                ]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ph_resp.status(), reqwest::StatusCode::OK);
        let ph_json: Value = ph_resp.json().await.unwrap();
        assert_eq!(ph_json["syncState"], "placeholder");
        let b_asset_id = ph_json["assetId"].as_str().unwrap().to_string();

        // Placeholder is visible in GET /api/v2/sync/placeholders
        let ph_list: Value = client
            .get(format!("{b_url}/api/v2/sync/placeholders"))
            .header("x-vault-token", b_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(ph_list["placeholders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["commitId"] == ph_commit_id && p["syncState"] == "placeholder"));

        // Download plan on placeholder commit MUST return 409 COMMIT_INCOMPLETE
        let dl_plan_bad = client
            .post(format!("{b_url}/api/v2/downloads/plan"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "items": [{ "assetId": b_asset_id, "commitId": ph_commit_id }],
                "scope": "full_project",
                "format": "zip"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(dl_plan_bad.status(), reqwest::StatusCode::CONFLICT);
        let dl_plan_bad_json: Value = dl_plan_bad.json().await.unwrap();
        assert_eq!(dl_plan_bad_json["errorCode"], "COMMIT_INCOMPLETE");

        // Blob read on unuploaded placeholder blob MUST return 409 COMMIT_INCOMPLETE
        let blob_bad = client
            .get(format!("{b_url}/api/blobs/{pmx_hash}"))
            .header("x-vault-token", b_token)
            .send()
            .await
            .unwrap();
        assert_eq!(blob_bad.status(), reqwest::StatusCode::CONFLICT);
        let blob_bad_json: Value = blob_bad.json().await.unwrap();
        assert_eq!(blob_bad_json["errorCode"], "COMMIT_INCOMPLETE");

        // Upload ONE partial blob (pmx) and update placeholder progress -> uploading
        let put_pmx = client
            .put(format!("{b_url}/api/blobs/{pmx_hash}"))
            .header("x-vault-token", b_token)
            .body(pmx_bytes.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(put_pmx.status(), reqwest::StatusCode::OK);

        let prog_resp = client
            .post(format!("{b_url}/api/v2/sync/placeholder/{ph_commit_id}/progress"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "uploadedFiles": 1,
                "uploadedBytes": pmx_bytes.len(),
                "uploadedPaths": ["Model.pmx"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(prog_resp.status(), reqwest::StatusCode::OK);
        let prog_json: Value = prog_resp.json().await.unwrap();
        assert_eq!(prog_json["syncState"], "uploading");

        // Run GC on B -> MUST protect placeholder commit & partial uploaded blob!
        let gc_b: Value = client
            .post(format!("{b_url}/api/v2/vault/gc"))
            .header("x-vault-token", b_token)
            .json(&json!({ "dryRun": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(gc_b["removedBlobs"], 0, "GC must protect placeholder partial blobs: {gc_b}");

        // Upload second blob (texture) and finalize atomically -> promotes to complete
        let put_tex = client
            .put(format!("{b_url}/api/blobs/{tex_hash}"))
            .header("x-vault-token", b_token)
            .body(tex_bytes.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(put_tex.status(), reqwest::StatusCode::OK);

        let fin_resp = client
            .post(format!("{b_url}/api/v2/sync/finalize"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "assetId": b_asset_id,
                "branchName": "main",
                "commitId": ph_commit_id,
                "parentCommitIds": [],
                "versionLabel": "v1.0",
                "message": "placeholder test commit",
                "isRelease": false,
                "characterName": "MirrorChar",
                "skinName": "DefaultSkin",
                "variantName": "PlaceholderModel",
                "variantWorkDir": "MirrorChar_PMX",
                "files": [
                    { "relPath": "Model.pmx", "role": "pmx", "fileHash": pmx_hash, "rawSize": pmx_bytes.len(), "layoutKind": "whole_blob" },
                    { "relPath": "TEX/skirt.png", "role": "texture", "fileHash": tex_hash, "rawSize": tex_bytes.len(), "layoutKind": "whole_blob" }
                ]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(fin_resp.status(), reqwest::StatusCode::CREATED);

        // Verify commit is now complete and downloadable on B
        let dl_plan_ok = client
            .post(format!("{b_url}/api/v2/downloads/plan"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "items": [{ "assetId": b_asset_id, "commitId": ph_commit_id }],
                "scope": "full_project",
                "format": "zip"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(dl_plan_ok.status(), reqwest::StatusCode::OK);
        let dl_plan_ok_json: Value = dl_plan_ok.json().await.unwrap();
        assert_eq!(dl_plan_ok_json["canExecute"], true);

        // Also test Server A pushing a second version with uploadMode = "placeholder_then_sync"
        let a_vault = tmp.path().join("a_vault");
        let a_work = tmp.path().join("a_work");
        let a_model_dir = a_work.join("NodeA_Model_PMX");
        fs::create_dir_all(&a_model_dir).unwrap();
        let a_pmx = build_synthetic_pmx("face.png", 2.0, true);
        let a_tex = minimal_png_bytes(128, 128);
        fs::write(a_model_dir.join("NodeA.pmx"), &a_pmx).unwrap();
        fs::write(a_model_dir.join("face.png"), &a_tex).unwrap();

        let a_state = Arc::new(AppState::initialize(Some(&a_vault), Some(&a_work)).unwrap());
        let a_app = http_server::build_router(Arc::clone(&a_state), None);

        let (st, _) = json_request(
            &a_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "Node-A-PC",
                "uploadMode": "placeholder_then_sync"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, _) = json_request(&a_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, a_lib) = json_request(&a_app, "GET", "/api/library", None).await;
        let a_var_id = a_lib["characters"][0]["skins"][0]["variants"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, a_ver) = json_request(
            &a_app,
            "POST",
            &format!("/api/variants/{a_var_id}/versions"),
            Some(json!({ "message": "from node A", "branchName": "main", "isRelease": false })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let a_commit_id = a_ver["id"].as_str().unwrap().to_string();

        let (st, a_push) = json_request(
            &a_app,
            "POST",
            "/api/sync/push",
            Some(json!({
                "versionId": a_commit_id,
                "remoteUrl": b_url,
                "apiToken": b_token
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "Node A push failed: {a_push}");
        assert_eq!(a_push["uploadedBlobs"], 2);

        // Seed a skill on Primary Server B so Edge Mirror C pulls it too
        let b_skill_resp = client
            .post(format!("{b_url}/api/v2/skills/sync/push"))
            .header("x-vault-token", b_token)
            .json(&json!({
                "sourceNode": "primary-nas-b",
                "skills": [{
                    "slug": "nas-shared-skill",
                    "scope": "global",
                    "files": [
                        { "relPath": "SKILL.md", "contentText": "---\nname: NAS Shared Skill\ndescription: Synced to edge mirrors\n---\n# NAS Shared Skill\n" }
                    ]
                }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(b_skill_resp.status(), reqwest::StatusCode::OK);

        // ---------------------------------------------------------------------
        // Part 2: Edge Mirror Node C <-> Primary Server B
        // ---------------------------------------------------------------------
        let c_vault = tmp.path().join("c_vault");
        let c_work = tmp.path().join("c_work");
        fs::create_dir_all(&c_work).unwrap();
        let c_state = Arc::new(AppState::initialize(Some(&c_vault), Some(&c_work)).unwrap());
        let c_app = http_server::build_router(Arc::clone(&c_state), None);

        // Configure C as edge_mirror pointing to B
        let (st, cfg_put) = json_request(
            &c_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "Edge-Node-C",
                "mode": "edge_mirror",
                "enabled": true,
                "remoteUrl": b_url,
                "remoteToken": b_token,
                "syncIntervalMins": 0,
                "maxCacheBytes": 1073741824u64,
                "autoHydrateOnDemand": false,
                "syncSkills": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mirror config put failed: {cfg_put}");
        assert_eq!(cfg_put["remoteToken"], "");
        assert_eq!(cfg_put["remoteTokenSet"], true);
        assert_eq!(cfg_put["remoteTokenMask"], "****2026");

        // Blank PUT preserves stored token
        let (st, cfg_preserve) = json_request(
            &c_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "Edge-Node-C-Renamed",
                "remoteToken": ""
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cfg_preserve}");
        assert_eq!(cfg_preserve["remoteToken"], "");
        assert_eq!(cfg_preserve["remoteTokenSet"], true);
        assert_eq!(cfg_preserve["remoteTokenMask"], "****2026");

        // GET /api/v2/mirror/config masks remoteToken
        let (st, cfg_get) = json_request(&c_app, "GET", "/api/v2/mirror/config", None).await;
        assert_eq!(st, StatusCode::OK, "{cfg_get}");
        assert_eq!(cfg_get["remoteToken"], "");
        assert_eq!(cfg_get["remoteTokenSet"], true);
        assert_eq!(cfg_get["remoteTokenMask"], "****2026");

        // Pull metadata + remote_stub commits + skills from B
        let (st, sync_res) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({
                "direction": "pull",
                "includeSkills": true,
                "hydratePinned": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mirror pull failed: {sync_res}");
        assert!(sync_res["pulledCommits"].as_u64().unwrap() >= 2, "{sync_res}");
        assert_eq!(sync_res["pulledSkills"], 1, "{sync_res}");

        // Verify C received the skill from B
        let (st, c_skills) = json_request(&c_app, "GET", "/api/v2/skills", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(c_skills["skills"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["slug"] == "nas-shared-skill"));

        // Verify C's asset graph shows ph_commit_id as remote_stub
        let (_, c_assets) = json_request(&c_app, "GET", "/api/v2/assets", None).await;
        let c_mirror_asset = c_assets
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "PlaceholderModel" || a["id"] == b_asset_id)
            .expect("edge mirror C must have synced asset from B");
        let c_asset_id = c_mirror_asset["id"].as_str().unwrap().to_string();

        let (st, c_graph) = json_request(
            &c_app,
            "GET",
            &format!("/api/v2/assets/{c_asset_id}/graph"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{c_graph}");
        let stub_node = c_graph["commits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == ph_commit_id)
            .expect("ph_commit_id must appear in C graph");
        assert_eq!(stub_node["syncState"], "remote_stub");

        // Downloading remote_stub on C MUST return 409 REMOTE_STUB_NOT_HYDRATED
        let (st, c_dl_err) = json_request(
            &c_app,
            "POST",
            "/api/v2/downloads/plan",
            Some(json!({
                "items": [{ "assetId": c_asset_id, "commitId": ph_commit_id }],
                "scope": "full_project",
                "format": "zip"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{c_dl_err}");
        assert_eq!(c_dl_err["errorCode"], "REMOTE_STUB_NOT_HYDRATED");

        // Blob read on unhydrated remote_stub returns 409 REMOTE_STUB_NOT_HYDRATED
        let (st, c_blob_err) =
            json_request(&c_app, "GET", &format!("/api/blobs/{pmx_hash}"), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{c_blob_err}");
        assert_eq!(c_blob_err["errorCode"], "REMOTE_STUB_NOT_HYDRATED");

        // Hydrate ph_commit_id on C via POST /api/v2/mirror/hydrate/:commit_id
        let (st, hyd_res) = json_request(
            &c_app,
            "POST",
            &format!("/api/v2/mirror/hydrate/{ph_commit_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "hydrate failed: {hyd_res}");
        assert_eq!(hyd_res["syncState"], "complete");
        assert_eq!(hyd_res["hydratedFiles"], 2);

        // Now blob read & download plan succeed on C with exact bytes!
        let c_pmx_resp = c_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{pmx_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(c_pmx_resp.status(), StatusCode::OK);
        assert_eq!(
            c_pmx_resp.into_body().collect().await.unwrap().to_bytes().as_ref(),
            pmx_bytes.as_slice()
        );

        // Create a local-origin commit on C so we can prove eviction protects local & skill blobs
        let c_local_dir = c_work.join("LocalOnly_C_PMX");
        fs::create_dir_all(&c_local_dir).unwrap();
        let c_local_bytes = build_synthetic_pmx("local_c.png", 0.9, false);
        let c_local_hash = vault_core::CasStore::hash_bytes(&c_local_bytes);
        fs::write(c_local_dir.join("LocalC.pmx"), &c_local_bytes).unwrap();
        let (st, _) = json_request(&c_app, "POST", "/api/scan", Some(json!({}))).await;
        assert_eq!(st, StatusCode::OK);
        let (_, c_lib) = json_request(&c_app, "GET", "/api/library", None).await;
        let c_local_var = c_lib["characters"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|ch| ch["skins"].as_array().unwrap().iter())
            .flat_map(|sk| sk["variants"].as_array().unwrap().iter())
            .find(|v| v["workDir"].as_str().unwrap_or("").contains("LocalOnly_C_PMX"))
            .expect("local variant on C must exist")["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, _) = json_request(
            &c_app,
            "POST",
            &format!("/api/variants/{c_local_var}/versions"),
            Some(json!({ "message": "local C commit", "branchName": "main", "isRelease": false })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        // Evict unpinned remote cached blobs on C (targetBytes = 0)
        let (st, evict_res) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/evict",
            Some(json!({ "targetBytes": 0, "dryRun": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "evict failed: {evict_res}");
        assert!(evict_res["evictedBlobs"].as_u64().unwrap() >= 2, "{evict_res}");
        assert!(evict_res["demotedCommits"].as_u64().unwrap() >= 1, "{evict_res}");

        // Remote commit is demoted back to remote_stub -> 409 REMOTE_STUB_NOT_HYDRATED
        let (st, after_evict_err) =
            json_request(&c_app, "GET", &format!("/api/blobs/{pmx_hash}"), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{after_evict_err}");
        assert_eq!(after_evict_err["errorCode"], "REMOTE_STUB_NOT_HYDRATED");

        // Local-origin blob and synced skill remain safe & readable!
        let c_local_blob = c_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{c_local_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(c_local_blob.status(), StatusCode::OK);
        let (st, c_skill_after) =
            json_request(&c_app, "GET", "/api/v2/skills/nas-shared-skill", None).await;
        assert_eq!(st, StatusCode::OK, "{c_skill_after}");

        // Enable autoHydrateOnDemand -> accessing demoted blob transparently re-hydrates and serves 200 OK!
        let (st, _) = json_request(
            &c_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({ "autoHydrateOnDemand": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let auto_hyd_resp = c_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/blobs/{pmx_hash}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_hyd_resp.status(), StatusCode::OK);
        assert_eq!(
            auto_hyd_resp.into_body().collect().await.unwrap().to_bytes().as_ref(),
            pmx_bytes.as_slice()
        );

        b_handle.abort();
    }

    #[tokio::test]
    async fn review_regressions_mirror_prefs_bidirectional_skills_delta_evict_and_url_guard() {
        let tmp = TempDir::new().unwrap();
        let primary_token = "primary-review-token-2026";

        // Start ephemeral Primary NAS server (B)
        let b_vault = tmp.path().join("primary_vault");
        let b_work = tmp.path().join("primary_work");
        fs::create_dir_all(&b_work).unwrap();
        let b_state = Arc::new(
            AppState::initialize_with_full_auth_options(
                Some(&b_vault),
                Some(&b_work),
                Some(primary_token.to_string()),
                "docker",
                true,
                false,
                None,
            )
            .unwrap(),
        );
        let b_router = http_server::build_router(Arc::clone(&b_state), None);
        let b_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b_url = format!("http://{}", b_listener.local_addr().unwrap());
        let b_handle = tokio::spawn(async move {
            let _ = axum::serve(b_listener, b_router).await;
        });

        // Start Edge Mirror node (C)
        let c_vault = tmp.path().join("edge_vault");
        let c_work = tmp.path().join("edge_work");
        fs::create_dir_all(&c_work).unwrap();
        let c_state = Arc::new(AppState::initialize(Some(&c_vault), Some(&c_work)).unwrap());
        let c_app = http_server::build_router(Arc::clone(&c_state), None);
        let client = reqwest::Client::new();

        // (e) Invalid remoteUrl schemes MUST return 400 INVALID_REMOTE_URL
        for bad_url in [
            "ftp://192.168.1.10/vault",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://",
        ] {
            let (st, err_body) = json_request(
                &c_app,
                "PUT",
                "/api/v2/mirror/config",
                Some(json!({ "remoteUrl": bad_url })),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "bad url {bad_url}: {err_body}");
            assert_eq!(err_body["errorCode"], "INVALID_REMOTE_URL", "{err_body}");
        }

        // Configure Edge Mirror C validly + set edge_mirror_prefs fields (pinnedCharacters + uploadMode)
        let (st, _) = json_request(
            &c_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "Edge-Review-C",
                "mode": "edge_mirror",
                "enabled": true,
                "remoteUrl": b_url,
                "remoteToken": primary_token,
                "syncIntervalMins": 0,
                "maxCacheBytes": 1073741824u64,
                "autoHydrateOnDemand": false,
                "syncSkills": true,
                "uploadMode": "placeholder_first",
                "pinnedCharacters": ["PinnedHero"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        // (a) PUT /api/settings MUST NOT leak or clobber edge_mirror_prefs!
        let (st, mut settings_json) = json_request(&c_app, "GET", "/api/settings", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            settings_json
                .get("extra")
                .and_then(|e| e.get("edge_mirror_prefs"))
                .is_none(),
            "edge_mirror_prefs must not leak into AppSettings.extra: {settings_json}"
        );
        settings_json["extra"] = json!({ "edge_mirror_prefs": "{\"pinnedCharacters\":[]}" });
        let (st, _) = json_request(&c_app, "PUT", "/api/settings", Some(settings_json)).await;
        assert_eq!(st, StatusCode::OK);

        let (st, mirror_cfg_after) = json_request(&c_app, "GET", "/api/v2/mirror/config", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(mirror_cfg_after["uploadMode"], "placeholder_first");
        assert_eq!(mirror_cfg_after["pinnedCharacters"], json!(["PinnedHero"]));

        // (b) Bidirectional mirror sync: Primary skill r1 -> Edge pulls r1 -> Primary updates to r2 ->
        // Edge runs direction="both" -> Primary MUST stay at r2 (NOT overwritten by stale Edge r1!) and Edge gets r2!
        let push_r1 = client
            .post(format!("{b_url}/api/v2/skills/sync/push"))
            .header("x-vault-token", primary_token)
            .json(&json!({
                "sourceNode": "primary-b",
                "skills": [{
                    "slug": "bidir-skill",
                    "scope": "global",
                    "files": [
                        { "relPath": "SKILL.md", "contentText": "---\nname: Bidir Skill\ndescription: v1\n---\n# Version 1\n" }
                    ]
                }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(push_r1.status(), reqwest::StatusCode::OK);

        // Edge C pulls r1
        let (st, sync1) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({ "direction": "both", "includeSkills": true, "hydratePinned": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sync1}");
        assert_eq!(sync1["pulledSkills"], 1);
        assert_eq!(sync1["pushedSkills"], 0);

        // Primary updates skill to r2
        let push_r2 = client
            .post(format!("{b_url}/api/v2/skills/sync/push"))
            .header("x-vault-token", primary_token)
            .json(&json!({
                "sourceNode": "primary-b",
                "skills": [{
                    "slug": "bidir-skill",
                    "scope": "global",
                    "expectedRevisionNo": 1,
                    "files": [
                        { "relPath": "SKILL.md", "contentText": "---\nname: Bidir Skill\ndescription: v2\n---\n# Version 2 Authoritative\n" }
                    ]
                }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(push_r2.status(), reqwest::StatusCode::OK);

        // Edge (still on r1) runs bidirectional sync -> MUST NOT push stale r1; MUST pull r2!
        let (st, sync2) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({ "direction": "both", "includeSkills": true, "hydratePinned": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sync2}");
        assert_eq!(sync2["pushedSkills"], 0, "stale Edge r1 must not push over Primary r2: {sync2}");
        assert_eq!(sync2["pulledSkills"], 1, "Edge must pull Primary r2: {sync2}");

        // Verify Primary is STILL at r2 (not reverted to r3!) and Edge now has Version 2 Authoritative
        let primary_skill_after: Value = client
            .get(format!("{b_url}/api/v2/skills/bidir-skill"))
            .header("x-vault-token", primary_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(primary_skill_after["skill"]["currentRevisionNo"], 2);
        assert!(primary_skill_after["skillMd"]
            .as_str()
            .unwrap()
            .contains("Version 2 Authoritative"));

        let (st, edge_skill_after) =
            json_request(&c_app, "GET", "/api/v2/skills/bidir-skill", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(edge_skill_after["skillMd"]
            .as_str()
            .unwrap()
            .contains("Version 2 Authoritative"));

        // (c) Incremental catalog-delta?since= preserves ancestor character/asset & authoritative branch ref!
        // Create 2 characters on Primary B: PinnedHero (v1.0) and EvictableChar (v1.0)
        let create_remote_commit = |char_name: &str, var_name: &str, label: &str, asset_id_opt: Option<&str>, parent_opt: Option<&str>, pmx_data: &[u8]| {
            let cli = client.clone();
            let base = b_url.clone();
            let tok = primary_token.to_string();
            let ch = char_name.to_string();
            let vn = var_name.to_string();
            let lbl = label.to_string();
            let aid_o = asset_id_opt.map(ToOwned::to_owned);
            let par_o = parent_opt.map(ToOwned::to_owned);
            let bytes = pmx_data.to_vec();
            async move {
                let h = vault_core::CasStore::hash_bytes(&bytes);
                let cid = uuid::Uuid::new_v4().to_string();
                let put_r = cli
                    .put(format!("{base}/api/blobs/{h}"))
                    .header("x-vault-token", &tok)
                    .body(bytes.clone())
                    .send()
                    .await
                    .unwrap();
                assert_eq!(put_r.status(), reqwest::StatusCode::OK);
                let mut payload = json!({
                    "branchName": "main",
                    "commitId": cid,
                    "parentCommitIds": par_o.into_iter().collect::<Vec<_>>(),
                    "versionLabel": lbl,
                    "message": format!("{ch} {lbl}"),
                    "isRelease": false,
                    "characterName": ch,
                    "skinName": "Default",
                    "variantName": vn,
                    "variantWorkDir": format!("{ch}_{vn}_PMX"),
                    "files": [{
                        "relPath": "Model.pmx",
                        "role": "pmx",
                        "fileHash": h,
                        "rawSize": bytes.len(),
                        "layoutKind": "whole_blob"
                    }]
                });
                if let Some(aid) = aid_o {
                    payload["assetId"] = json!(aid);
                }
                let fin_r = cli
                    .post(format!("{base}/api/v2/sync/finalize"))
                    .header("x-vault-token", &tok)
                    .json(&payload)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(fin_r.status(), reqwest::StatusCode::CREATED);
                let fin_j: Value = fin_r.json().await.unwrap();
                (cid, fin_j["assetId"].as_str().unwrap().to_string(), h)
            }
        };

        let pinned_v1_bytes = build_synthetic_pmx("pinned_v1.png", 1.1, false);
        let (pinned_c1, pinned_aid, pinned_h1) = create_remote_commit(
            "PinnedHero",
            "MainPMX",
            "v1.0",
            None,
            None,
            &pinned_v1_bytes,
        )
        .await;
        let evict_v1_bytes = build_synthetic_pmx("evict_v1.png", 1.2, false);
        let (evict_c1, evict_aid, evict_h1) = create_remote_commit(
            "EvictableChar",
            "TempPMX",
            "v1.0",
            None,
            None,
            &evict_v1_bytes,
        )
        .await;

        // First pull on Edge C (sets last_catalog_delta_at cursor and hydrates PinnedHero!)
        let (st, pull1) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({ "direction": "pull", "includeSkills": false, "hydratePinned": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pull1}");
        assert!(pull1["pulledCommits"].as_u64().unwrap() >= 2, "{pull1}");
        assert_eq!(pull1["hydratedCommits"], 1, "PinnedHero v1 should auto-hydrate: {pull1}");

        // Now add v1.1 on existing PinnedHero variant WITHOUT touching characters.updated_at
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        let pinned_v2_bytes = build_synthetic_pmx("pinned_v2.png", 2.2, true);
        let (pinned_c2, _, pinned_h2) = create_remote_commit(
            "PinnedHero",
            "MainPMX",
            "v1.1",
            Some(&pinned_aid),
            Some(&pinned_c1),
            &pinned_v2_bytes,
        )
        .await;

        // Second incremental pull (uses ?since= cursor!): MUST preserve PinnedHero ancestor (NO "未分类") and advance main ref to pinned_c2!
        let (st, pull2) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({ "direction": "pull", "includeSkills": false, "hydratePinned": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pull2}");
        assert!(pull2["pulledCommits"].as_u64().unwrap() >= 1, "{pull2}");

        let (_, c_lib_after) = json_request(&c_app, "GET", "/api/library", None).await;
        let char_names: Vec<String> = c_lib_after["characters"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["name"].as_str().map(ToOwned::to_owned))
            .collect();
        assert!(
            !char_names.iter().any(|n| n == "未分类"),
            "incremental catalog-delta must not corrupt hierarchy into 未分类: {char_names:?}"
        );
        assert!(char_names.iter().any(|n| n == "PinnedHero"));

        // Resolve Edge C's local asset IDs for PinnedHero (MainPMX) and EvictableChar (TempPMX)
        let (_, c_assets_after) = json_request(&c_app, "GET", "/api/v2/assets", None).await;
        let c_pinned_aid = c_assets_after
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "MainPMX")
            .expect("MainPMX asset must exist on Edge C")["id"]
            .as_str()
            .unwrap()
            .to_string();
        let c_evict_aid = c_assets_after
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == "TempPMX")
            .expect("TempPMX asset must exist on Edge C")["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Verify authoritative branch ref on Edge C points to pinned_c2
        let (st, pinned_graph) = json_request(
            &c_app,
            "GET",
            &format!("/api/v2/assets/{c_pinned_aid}/graph"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pinned_graph}");
        let main_ref = pinned_graph["refs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "branch" && r["name"] == "main")
            .expect("main branch ref must exist on Edge C");
        assert_eq!(
            main_ref["targetVersionId"], pinned_c2,
            "authoritative branch ref must point to v1.1 ({pinned_c2}): {pinned_graph}"
        );

        // (d) Hydrate EvictableChar too, then run mirror evict(targetBytes=0):
        // EvictableChar MUST be evicted & demoted, while PinnedHero (pinned via pinnedCharacters) MUST stay complete!
        let (st, hyd_evict) = json_request(
            &c_app,
            "POST",
            &format!("/api/v2/mirror/hydrate/{evict_c1}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{hyd_evict}");
        assert_eq!(hyd_evict["syncState"], "complete");

        let (st, evict_res) = json_request(
            &c_app,
            "POST",
            "/api/v2/mirror/evict",
            Some(json!({ "targetBytes": 0, "dryRun": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{evict_res}");
        assert_eq!(evict_res["evictedBlobs"], 1, "only EvictableChar blob should be evicted: {evict_res}");
        assert_eq!(evict_res["demotedCommits"], 1, "{evict_res}");

        // EvictableChar blob is now demoted -> 409 REMOTE_STUB_NOT_HYDRATED
        let (st, ev_err) =
            json_request(&c_app, "GET", &format!("/api/blobs/{evict_h1}"), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{ev_err}");
        assert_eq!(ev_err["errorCode"], "REMOTE_STUB_NOT_HYDRATED");

        // PinnedHero v1 & v1.1 blobs MUST still be 200 OK (protected by pinnedCharacters!)
        for (h, expected) in [(&pinned_h1, &pinned_v1_bytes), (&pinned_h2, &pinned_v2_bytes)] {
            let resp = c_app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/blobs/{h}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "pinned character blob {h} must survive evict");
            assert_eq!(
                resp.into_body().collect().await.unwrap().to_bytes().as_ref(),
                expected.as_slice()
            );
        }

        // (f) Bonus: enable autoHydrateOnDemand -> POST /api/v2/downloads/plan on demoted EvictableChar auto-hydrates transparently!
        let (st, _) = json_request(
            &c_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({ "autoHydrateOnDemand": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, auto_plan) = json_request(
            &c_app,
            "POST",
            "/api/v2/downloads/plan",
            Some(json!({
                "items": [{ "assetId": c_evict_aid, "commitId": evict_c1 }],
                "scope": "full_project",
                "format": "zip"
            })),
        )
        .await;
        let _ = evict_aid;
        assert_eq!(st, StatusCode::OK, "downloads/plan should auto-hydrate remote_stub: {auto_plan}");
        assert_eq!(auto_plan["canExecute"], true);

        b_handle.abort();
    }

    #[tokio::test]
    async fn client_releases_local_listing_streaming_and_traversal_guard() {
        let tmp = TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let ws = tmp.path().join("models");
        let rel_dir = vault_root.join("releases");
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&rel_dir).unwrap();

        let setup_bytes: Vec<u8> = (0..128_000usize).map(|i| (i % 251) as u8).collect();
        fs::write(rel_dir.join("MMD-Vault-Manager_0.1.0_x64-setup.exe"), &setup_bytes).unwrap();
        fs::write(rel_dir.join("SHA256SUMS.txt"), b"abc123  MMD-Vault-Manager_0.1.0_x64-setup.exe\n").unwrap();
        // Skipped files/dirs: dotfile, disallowed extension, subdirectory
        fs::write(rel_dir.join(".hidden.exe"), b"hidden").unwrap();
        fs::write(rel_dir.join("script.bat"), b"echo no").unwrap();
        fs::create_dir_all(rel_dir.join("nested.exe")).unwrap();
        fs::write(vault_root.join("secret.exe"), b"OUTSIDE").unwrap();

        let state = Arc::new(AppState::initialize(Some(&vault_root), Some(&ws)).unwrap());
        let app = http_server::build_router(state, None);

        // 1. Capabilities flag
        let (st, caps) = json_request(&app, "GET", "/api/v2/capabilities", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(caps["supportsClientReleases"], true);
        assert_eq!(caps["supportsNetSpeedtest"], true);

        // 2. Listing endpoint (HTTP 200 even if GitHub unreachable)
        let (st, list) = json_request(&app, "GET", "/api/v2/client-releases", None).await;
        assert_eq!(st, StatusCode::OK, "client-releases failed: {list}");
        let local_files = list["localFiles"].as_array().unwrap();
        assert_eq!(local_files.len(), 2, "unexpected local files: {local_files:?}");
        assert_eq!(local_files[0]["fileName"], "MMD-Vault-Manager_0.1.0_x64-setup.exe");
        assert_eq!(local_files[0]["kind"], "installer_nsis");
        assert_eq!(local_files[0]["platform"], "windows");
        assert_eq!(local_files[0]["sizeBytes"], setup_bytes.len() as u64);
        assert_eq!(local_files[1]["fileName"], "SHA256SUMS.txt");
        assert_eq!(local_files[1]["kind"], "checksum");
        assert_eq!(list["recommendedSource"], "local");
        assert_eq!(
            list["recommendedDownloadUrl"],
            "/api/v2/client-releases/local/MMD-Vault-Manager_0.1.0_x64-setup.exe"
        );

        // 3. Streaming download exact bytes + attachment headers
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/client-releases/local/MMD-Vault-Manager_0.1.0_x64-setup.exe")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get("content-type").unwrap(),
            "application/octet-stream"
        );
        let disp = resp
            .headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(disp.starts_with("attachment"), "expected attachment disposition: {disp}");
        let body_bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body_bytes.as_ref(), setup_bytes.as_slice());

        // 4. Path-traversal & invalid extension rejections
        for bad_uri in [
            "/api/v2/client-releases/local/..",
            "/api/v2/client-releases/local/..%2Fsecret.exe",
            "/api/v2/client-releases/local/..%5Csecret.exe",
            "/api/v2/client-releases/local/.hidden.exe",
            "/api/v2/client-releases/local/script.bat",
            "/api/v2/client-releases/local/nested.exe",
            "/api/v2/client-releases/local/missing.exe",
        ] {
            let r = app
                .clone()
                .oneshot(Request::builder().uri(bad_uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert!(
                r.status() == StatusCode::BAD_REQUEST || r.status() == StatusCode::NOT_FOUND,
                "expected 400/404 for {bad_uri}, got {}",
                r.status()
            );
        }
    }

    #[tokio::test]
    async fn nettest_download_upload_and_end_to_end_speedtest_with_cf_access_headers() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = TempDir::new().unwrap();

        // 1. Remote NAS server wrapped with a middleware that verifies CF Access headers were forwarded!
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        fs::create_dir_all(&nas_ws).unwrap();
        let nas_token = "speedtest-token-2026";
        let expected_cf_id = "cf-id-abc.access";
        let expected_cf_secret = "cf-secret-xyz-9999";

        let nas_state = Arc::new(
            AppState::initialize_with_options(
                Some(&nas_vault),
                Some(&nas_ws),
                Some(nas_token.to_string()),
                "docker",
            )
            .unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);

        // Direct test of GET /api/v2/net/download-test & POST /api/v2/net/upload-test on router
        let dl_resp = nas_router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/net/download-test?bytes=262144")
                    .header("X-Vault-Token", nas_token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);
        assert_eq!(
            dl_resp.headers().get("content-type").unwrap(),
            "application/octet-stream"
        );
        assert_eq!(
            dl_resp.headers().get("cache-control").unwrap(),
            "no-store"
        );
        assert_eq!(
            dl_resp.headers().get("content-length").unwrap(),
            "262144"
        );
        let dl_bytes = dl_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(dl_bytes.len(), 262_144);

        let ul_payload = vec![0x5Au8; 131_072];
        let ul_resp = nas_router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/net/upload-test")
                    .header("X-Vault-Token", nas_token)
                    .header("Content-Type", "application/octet-stream")
                    .body(Body::from(ul_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ul_resp.status(), StatusCode::OK);
        let ul_json: Value = serde_json::from_slice(
            &ul_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(ul_json["receivedBytes"], 131_072);
        assert!(ul_json["mbps"].as_f64().unwrap() >= 0.0);

        // Over 16 MiB Content-Length MUST return 413 PAYLOAD_TOO_LARGE
        let too_big = nas_router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/net/upload-test")
                    .header("X-Vault-Token", nas_token)
                    .header("Content-Length", (16 * 1024 * 1024 + 1).to_string())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);

        // Wrap remote NAS router with CF Access header gate to prove edge client forwards headers on ALL calls
        let cf_hits = Arc::new(AtomicUsize::new(0));
        let cf_hits_mw = Arc::clone(&cf_hits);
        let gated_router = nas_router.layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let hits = Arc::clone(&cf_hits_mw);
                async move {
                    let id_ok = req
                        .headers()
                        .get("cf-access-client-id")
                        .and_then(|v| v.to_str().ok())
                        == Some(expected_cf_id);
                    let sec_ok = req
                        .headers()
                        .get("cf-access-client-secret")
                        .and_then(|v| v.to_str().ok())
                        == Some(expected_cf_secret);
                    if !id_ok || !sec_ok {
                        return axum::http::Response::builder()
                            .status(StatusCode::FORBIDDEN)
                            .body(Body::from("missing cf access headers"))
                            .unwrap();
                    }
                    hits.fetch_add(1, Ordering::Relaxed);
                    next.run(req).await
                }
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, gated_router).await;
        });

        // 2. Edge / Desktop server testing mirror config CF Access masking, preservation, and end-to-end speedtest
        let edge_vault = tmp.path().join("edge_vault");
        let edge_ws = tmp.path().join("edge_ws");
        fs::create_dir_all(&edge_ws).unwrap();
        let edge_state = Arc::new(AppState::initialize(Some(&edge_vault), Some(&edge_ws)).unwrap());
        let edge_app = http_server::build_router(Arc::clone(&edge_state), None);

        // Save mirror config with CF Access credentials -> secret masked in response
        let (st, m_saved) = json_request(
            &edge_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "remoteUrl": nas_url,
                "remoteToken": nas_token,
                "cfAccessClientId": expected_cf_id,
                "cfAccessClientSecret": expected_cf_secret,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{m_saved}");
        assert_eq!(m_saved["cfAccessClientId"], expected_cf_id);
        assert_eq!(m_saved["cfAccessClientSecret"], "");
        assert_eq!(m_saved["hasCfAccessSecret"], true);
        assert_eq!(m_saved["cfAccessConfigured"], true);
        assert_eq!(m_saved["cfAccessClientSecretMask"], "****9999");

        // Blank PUT MUST preserve existing CF Access secret
        let (st, m_preserved) = json_request(
            &edge_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "cfAccessClientSecret": "",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{m_preserved}");
        assert_eq!(m_preserved["hasCfAccessSecret"], true);
        assert_eq!(m_preserved["cfAccessConfigured"], true);

        // Test /api/sync/test forwards CF Access headers from mirror fallback
        let (st, sync_test) = json_request(
            &edge_app,
            "POST",
            "/api/sync/test",
            Some(json!({
                "remoteUrl": nas_url,
                "apiToken": nas_token,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sync_test}");
        assert_eq!(sync_test["ok"], true, "sync/test should pass CF Access gate: {sync_test}");

        // End-to-end POST /api/v2/mirror/speedtest using saved mirror config + CF Access headers
        let hits_before = cf_hits.load(Ordering::Relaxed);
        let (st, speed) = json_request(
            &edge_app,
            "POST",
            "/api/v2/mirror/speedtest",
            Some(json!({
                "probeCount": 3,
                "downloadBytes": 262144,
                "uploadBytes": 131072,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "speedtest failed: {speed}");
        assert_eq!(speed["ok"], true, "{speed}");
        assert_eq!(speed["probeCount"], 3);
        assert_eq!(speed["failedProbes"], 0);
        assert_eq!(speed["samplesMs"].as_array().unwrap().len(), 3);
        assert!(speed["minMs"].as_f64().unwrap() >= 0.0);
        assert!(speed["avgMs"].as_f64().unwrap() >= speed["minMs"].as_f64().unwrap());
        assert!(speed["maxMs"].as_f64().unwrap() >= speed["avgMs"].as_f64().unwrap());
        assert!(speed["jitterMs"].as_f64().unwrap() >= 0.0);
        assert_eq!(speed["bandwidthSupported"], true);
        assert_eq!(speed["download"]["bytes"], 262_144);
        assert_eq!(speed["upload"]["bytes"], 131_072);
        assert!(
            matches!(
                speed["networkTier"].as_str(),
                Some("lan" | "good" | "remote_slow")
            ),
            "invalid networkTier: {speed}"
        );
        assert!(
            matches!(
                speed["recommendedUploadMode"].as_str(),
                Some("direct" | "placeholder_first")
            ),
            "invalid recommendedUploadMode: {speed}"
        );
        // 3 health probes + 1 download + 1 upload = 5 requests all carrying CF Access headers!
        assert_eq!(cf_hits.load(Ordering::Relaxed) - hits_before, 5);

        // clearCfAccessSecret: true clears the stored mirror secret
        let (st, m_cleared) = json_request(
            &edge_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "clearCfAccessSecret": true,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{m_cleared}");
        assert_eq!(m_cleared["hasCfAccessSecret"], false);
        assert_eq!(m_cleared["cfAccessConfigured"], false);

        nas_handle.abort();
    }

    #[test]
    fn detect_cloudflare_access_block_identifies_login_pages_and_avoids_false_positives() {
        use crate::sync_client::detect_cloudflare_access_block;

        let msg_url = detect_cloudflare_access_block(
            200,
            "text/html; charset=utf-8",
            "https://myteam.cloudflareaccess.com/cdn-cgi/access/login/nas.example.com",
            "<html><body>Sign in</body></html>",
        )
        .expect("should detect cloudflareaccess.com redirect URL");
        assert!(msg_url.contains("CF-Access-Client-Id"));
        assert!(msg_url.contains("CF-Access-Client-Secret"));
        assert!(msg_url.contains("/api/*"));

        let msg_body = detect_cloudflare_access_block(
            403,
            "text/html",
            "https://nas.example.com/api/library",
            "<!DOCTYPE html><html><head><title>Cloudflare Access</title></head><body>One-Time Pin</body></html>",
        )
        .expect("should detect CF Access HTML body");
        assert!(msg_body.contains("Cloudflare Access"));

        assert!(detect_cloudflare_access_block(
            200,
            "application/json",
            "https://nas.example.com/api/health",
            r#"{"ok":true}"#,
        )
        .is_none());

        assert!(detect_cloudflare_access_block(
            401,
            "application/json",
            "https://nas.example.com/api/library",
            r#"{"error":"Unauthorized"}"#,
        )
        .is_none());

        assert!(detect_cloudflare_access_block(
            404,
            "text/html",
            "https://nas.example.com/missing",
            "<html><head><title>404 Not Found</title></head><body>nginx cf-ray: 12345</body></html>",
        )
        .is_none());

        let generic_login = detect_cloudflare_access_block(
            401,
            "text/html",
            "https://nas.example.com/api/library",
            "<html><body><form action=\"/login\">Sign in</form></body></html>",
        )
        .expect("generic HTML login should be flagged");
        assert!(generic_login.contains("HTML 登录页面"));
        assert!(!generic_login.contains("被 Cloudflare Access 登录页拦截"));
    }

    #[test]
    fn bootstrap_paths_roundtrip_atomic_file_only() {
        let tmp = TempDir::new().unwrap();
        let boot_file = tmp.path().join("nested").join("bootstrap.json");
        let v1 = tmp.path().join("vault-a").to_string_lossy().to_string();
        let w1 = tmp.path().join("ws-a").to_string_lossy().to_string();
        let v2 = tmp.path().join("vault-b").to_string_lossy().to_string();
        let w2 = tmp.path().join("ws-b").to_string_lossy().to_string();

        defaults::save_bootstrap_paths_to(&boot_file, &v1, &w1).unwrap();
        assert_eq!(
            defaults::load_bootstrap_paths_from(&boot_file),
            Some((Some(v1.clone()), Some(w1.clone())))
        );

        defaults::save_bootstrap_paths_to(&boot_file, &v2, &w2).unwrap();
        assert_eq!(
            defaults::load_bootstrap_paths_from(&boot_file),
            Some((Some(v2.clone()), Some(w2.clone())))
        );

        let discovered =
            defaults::discover_default_settings(Some(std::path::Path::new(&v1)), Some(std::path::Path::new(&w1)));
        assert_eq!(discovered.vault_root, v1);
        assert_eq!(discovered.workspace_root, w1);

        if let Some(p) = defaults::bootstrap_config_path() {
            assert_eq!(p.file_name().and_then(|s| s.to_str()), Some("bootstrap.json"));
        }
    }

    #[tokio::test]
    async fn desktop_remote_proxy_forwards_auth_blocks_docker_validates_paths_and_detects_cf_access() {
        use axum::extract::Query;
        use axum::http::HeaderMap;
        use axum::routing::{get, post};

        let mock_remote = axum::Router::new()
            .route(
                "/api/echo-headers",
                get(|headers: HeaderMap, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    let h = |k: &str| {
                        headers
                            .get(k)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string()
                    };
                    axum::Json(json!({
                        "xVaultToken": h("x-vault-token"),
                        "authorization": h("authorization"),
                        "cfAccessClientId": h("cf-access-client-id"),
                        "cfAccessClientSecret": h("cf-access-client-secret"),
                        "foo": q.get("foo").cloned().unwrap_or_default(),
                    }))
                }),
            )
            .route(
                "/api/echo-body",
                post(|axum::Json(body): axum::Json<Value>| async move {
                    axum::Json(json!({ "echoed": body }))
                }),
            )
            .route(
                "/api/cf-blocked",
                get(|| async move {
                    axum::http::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/html; charset=utf-8")
                        .body(Body::from(
                            "<!DOCTYPE html><html><head><title>Cloudflare Access</title></head><body><form>Sign in to access</form></body></html>",
                        ))
                        .unwrap()
                }),
            )
            .route(
                "/api/blobs/deadbeef",
                get(|| async move {
                    axum::http::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/octet-stream")
                        .header("content-length", "6")
                        .body(Body::from(vec![1u8, 2, 3, 4, 5, 6]))
                        .unwrap()
                }),
            )
            .route(
                "/api/blobs/cf-redirect",
                get(|| async move {
                    axum::http::Response::builder()
                        .status(StatusCode::FOUND)
                        .header("location", "https://myteam.cloudflareaccess.com/cdn-cgi/access/login/nas.example.com")
                        .body(Body::empty())
                        .unwrap()
                }),
            )
            .route(
                "/api/blobs/evil-redirect",
                get(|| async move {
                    axum::http::Response::builder()
                        .status(StatusCode::FOUND)
                        .header("location", "https://evil.example.com/capture")
                        .body(Body::empty())
                        .unwrap()
                }),
            )
            .route(
                "/api/blobs/cf-html",
                get(|| async move {
                    axum::http::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/html; charset=utf-8")
                        .body(Body::from("<!DOCTYPE html><html><head><title>Cloudflare Access</title></head><body>One-Time Pin</body></html>"))
                        .unwrap()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let remote_url = format!("http://{}", listener.local_addr().unwrap());
        let remote_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_remote).await;
        });

        let tmp = TempDir::new().unwrap();

        // Desktop app configured with remoteUrl + tokens + CF Access credentials
        let desk_vault = tmp.path().join("desk_vault");
        let desk_ws = tmp.path().join("desk_ws");
        fs::create_dir_all(&desk_ws).unwrap();
        let desk_state = Arc::new(
            AppState::initialize_with_options(
                Some(&desk_vault),
                Some(&desk_ws),
                None,
                "desktop",
            )
            .unwrap(),
        );
        let mut settings = desk_state.get_settings().unwrap();
        settings.remote_vault_url = remote_url.clone();
        settings.remote_api_token = "saved-token-123".to_string();
        settings
            .extra
            .insert("cfAccessClientId".to_string(), "saved-cf-id.access".to_string());
        settings
            .extra
            .insert("cfAccessClientSecret".to_string(), "saved-cf-secret".to_string());
        desk_state.update_settings(settings).unwrap();
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // GET forwarded with saved auth headers + query string
        let (st, echo) = json_request(
            &desk_app,
            "GET",
            "/api/v2/remote-proxy/api/echo-headers?foo=bar",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{echo}");
        assert_eq!(echo["xVaultToken"], "saved-token-123");
        assert_eq!(echo["authorization"], "Bearer saved-token-123");
        assert_eq!(echo["cfAccessClientId"], "saved-cf-id.access");
        assert_eq!(echo["cfAccessClientSecret"], "saved-cf-secret");
        assert_eq!(echo["foo"], "bar");

        // Incoming WebView headers override saved credentials
        let override_resp = desk_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/remote-proxy/api/echo-headers?foo=ov")
                    .header("X-Vault-Token", "override-tok")
                    .header("CF-Access-Client-Id", "override-id.access")
                    .header("CF-Access-Client-Secret", "override-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(override_resp.status(), StatusCode::OK);
        let ov_json: Value = serde_json::from_slice(
            &override_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(ov_json["xVaultToken"], "override-tok");
        assert_eq!(ov_json["cfAccessClientId"], "override-id.access");
        assert_eq!(ov_json["cfAccessClientSecret"], "override-secret");
        assert_eq!(ov_json["foo"], "ov");

        // POST JSON forwarded cleanly
        let (st, post_echo) = json_request(
            &desk_app,
            "POST",
            "/api/v2/remote-proxy/api/echo-body",
            Some(json!({ "hello": "nas" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{post_echo}");
        assert_eq!(post_echo["echoed"]["hello"], "nas");

        // Binary blob streamed through cleanly with Content-Length preserved
        let blob_resp = desk_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/remote-proxy/api/blobs/deadbeef")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(blob_resp.status(), StatusCode::OK);
        assert_eq!(
            blob_resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok()),
            Some("6")
        );
        let blob_bytes = blob_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(blob_bytes.as_ref(), &[1u8, 2, 3, 4, 5, 6]);

        // 302 -> cloudflareaccess.com on binary blob MUST return 401 CF_ACCESS_REQUIRED (never leak headers)
        let (st, cf_redir) = json_request(
            &desk_app,
            "GET",
            "/api/v2/remote-proxy/api/blobs/cf-redirect",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{cf_redir}");
        assert_eq!(cf_redir["errorCode"], "CF_ACCESS_REQUIRED");

        // 302 -> cross-origin non-CF MUST return 502 UPSTREAM_CROSS_ORIGIN_REDIRECT
        let (st, evil_redir) = json_request(
            &desk_app,
            "GET",
            "/api/v2/remote-proxy/api/blobs/evil-redirect",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{evil_redir}");
        assert_eq!(evil_redir["errorCode"], "UPSTREAM_CROSS_ORIGIN_REDIRECT");

        // HTTP 200 CF Access HTML on binary blob MUST return 401 CF_ACCESS_REQUIRED (no corrupted blob)
        let (st, cf_blob_html) = json_request(
            &desk_app,
            "GET",
            "/api/v2/remote-proxy/api/blobs/cf-html",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{cf_blob_html}");
        assert_eq!(cf_blob_html["errorCode"], "CF_ACCESS_REQUIRED");

        // CF Access HTML login page converted into clean 401 CF_ACCESS_REQUIRED JSON
        let (st, cf_err) = json_request(
            &desk_app,
            "GET",
            "/api/v2/remote-proxy/api/cf-blocked",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{cf_err}");
        assert_eq!(cf_err["errorCode"], "CF_ACCESS_REQUIRED");
        assert!(cf_err["error"].as_str().unwrap_or("").contains("CF-Access-Client-Id"));

        // Invalid & double-encoded traversal / recursion paths rejected with 400 INVALID_PROXY_PATH
        for bad_uri in [
            "/api/v2/remote-proxy/evil/path",
            "/api/v2/remote-proxy/api/%2e%2e/secret",
            "/api/v2/remote-proxy/api/%252e./secret",
            "/api/v2/remote-proxy/api/.%252e/secret",
            "/api/v2/remote-proxy/api/v2/remote-proxy/api/health",
            "/api/v2/remote-proxy/http://169.254.169.254/latest/meta-data",
        ] {
            let (st, err) = json_request(&desk_app, "GET", bad_uri, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400 for {bad_uri}: {err}");
            assert_eq!(err["errorCode"], "INVALID_PROXY_PATH", "{bad_uri}: {err}");
        }

        // Mirror token fallback works when settings.remote_api_token is empty
        let fb_vault = tmp.path().join("fb_vault");
        let fb_ws = tmp.path().join("fb_ws");
        fs::create_dir_all(&fb_ws).unwrap();
        let fb_state = Arc::new(
            AppState::initialize_with_options(Some(&fb_vault), Some(&fb_ws), None, "desktop")
                .unwrap(),
        );
        let fb_app = http_server::build_router(Arc::clone(&fb_state), None);
        let (st, _) = json_request(
            &fb_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "enabled": false,
                "remoteUrl": remote_url,
                "remoteToken": "mirror-only-token",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, fb_echo) = json_request(
            &fb_app,
            "GET",
            "/api/v2/remote-proxy/api/echo-headers",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{fb_echo}");
        assert_eq!(fb_echo["xVaultToken"], "mirror-only-token");

        // Unreachable upstream returns 502 UPSTREAM_UNAVAILABLE (not 500)
        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);
        let (st, _) = json_request(
            &fb_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "enabled": false,
                "remoteUrl": format!("http://127.0.0.1:{dead_port}"),
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, down_err) = json_request(
            &fb_app,
            "GET",
            "/api/v2/remote-proxy/api/health",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{down_err}");
        assert_eq!(down_err["errorCode"], "UPSTREAM_UNAVAILABLE");

        // Docker/server mode MUST forbid remote-proxy (403) and block localhost self-sync
        let docker_vault = tmp.path().join("docker_vault");
        let docker_ws = tmp.path().join("docker_ws");
        fs::create_dir_all(&docker_ws).unwrap();
        let docker_state = Arc::new(
            AppState::initialize_with_options(
                Some(&docker_vault),
                Some(&docker_ws),
                None,
                "docker",
            )
            .unwrap(),
        );
        let docker_app = http_server::build_router(Arc::clone(&docker_state), None);

        let (st, forb) = json_request(
            &docker_app,
            "GET",
            "/api/v2/remote-proxy/api/echo-headers",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{forb}");

        let (st, self_sync) = json_request(
            &docker_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "enabled": true,
                "remoteUrl": format!("http://127.0.0.1:{}", http_server::DEFAULT_API_PORT),
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{self_sync}");
        assert_eq!(self_sync["errorCode"], "SELF_SYNC_BLOCKED");

        remote_handle.abort();
    }

    #[tokio::test]
    async fn mirror_status_exposes_paths_and_sync_materializes_skills_into_local_ai_dirs() {
        let tmp = TempDir::new().unwrap();

        // 1. Primary NAS server hosting one skill
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        fs::create_dir_all(&nas_ws).unwrap();
        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_ws), None, "server")
                .unwrap(),
        );
        let nas_router = http_server::build_router(Arc::clone(&nas_state), None);

        let skill_md = "---\nname: demo-skill\ndescription: Remote synced skill\n---\n# Demo Skill\nHello Remote PC!\n";
        let guide_md = "# Guide\nExact guide content.\n";
        let (st, put_sk) = json_request(
            &nas_router,
            "PUT",
            "/api/v2/skills/demo-skill",
            Some(json!({
                "scope": "workspace",
                "files": [
                    { "relPath": "SKILL.md", "contentText": skill_md, "isText": true },
                    { "relPath": "references/guide.md", "contentText": guide_md, "isText": true }
                ]
            })),
        )
        .await;
        assert!(st.is_success(), "create skill failed ({st}): {put_sk}");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_url = format!("http://{}", listener.local_addr().unwrap());
        let nas_serve_router = nas_router.clone();
        let nas_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, nas_serve_router).await;
        });

        // 2. Desktop Remote PC
        let desk_vault = tmp.path().join("desk_vault");
        let desk_ws = tmp.path().join("desk_ws");
        fs::create_dir_all(&desk_ws).unwrap();
        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&desk_vault), Some(&desk_ws), None, "desktop")
                .unwrap(),
        );
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        let (st, cfg_res) = json_request(
            &desk_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "enabled": false,
                "remoteUrl": nas_url,
                "syncSkills": true,
                "skillSyncTargets": [
                    { "id": "antigravity", "enabled": true },
                    { "id": "codex", "enabled": true },
                    { "id": "claude", "enabled": false }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cfg_res}");

        let (st, status_json) = json_request(&desk_app, "GET", "/api/v2/mirror/status", None).await;
        assert_eq!(st, StatusCode::OK, "{status_json}");
        assert_eq!(status_json["vaultRoot"], desk_vault.to_string_lossy().to_string());
        assert_eq!(status_json["workspaceRoot"], desk_ws.to_string_lossy().to_string());
        assert_eq!(status_json["runtimeMode"], "desktop");
        let target_dirs: Vec<String> = status_json["skillTargetDirs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect();
        assert_eq!(target_dirs.len(), 2, "expected 2 enabled target dirs: {target_dirs:?}");
        assert!(target_dirs.iter().any(|d| d.ends_with(".agents\\skills") || d.ends_with(".agents/skills")));
        assert!(target_dirs.iter().any(|d| d.ends_with(".codex\\skills") || d.ends_with(".codex/skills")));

        let (st, sync_res) = json_request(
            &desk_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({
                "direction": "pull",
                "includeSkills": true,
                "hydratePinned": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sync_res}");
        assert_eq!(sync_res["ok"], true, "{sync_res}");
        assert_eq!(sync_res["pulledSkills"], 1, "{sync_res}");
        assert_eq!(sync_res["materializedSkills"], 1, "{sync_res}");
        assert_eq!(sync_res["materializedDirs"].as_array().unwrap().len(), 2, "{sync_res}");

        let ag_skill = desk_ws.join(".agents").join("skills").join("demo-skill").join("SKILL.md");
        let ag_guide = desk_ws.join(".agents").join("skills").join("demo-skill").join("references").join("guide.md");
        let codex_skill = desk_ws.join(".codex").join("skills").join("demo-skill").join("SKILL.md");
        let claude_dir = desk_ws.join(".claude").join("skills");

        assert_eq!(fs::read_to_string(&ag_skill).unwrap(), skill_md);
        assert_eq!(fs::read_to_string(&ag_guide).unwrap(), guide_md);
        assert_eq!(fs::read_to_string(&codex_skill).unwrap(), skill_md);
        assert!(!claude_dir.exists(), "disabled claude target must not be created");

        // Update skill on NAS removing references/guide.md -> pull sync MUST prune stale file & empty dir
        let skill_md_v2 = "---\nname: demo-skill\ndescription: Remote synced skill v2\n---\n# Demo Skill v2\n";
        let (st, put_sk_v2) = json_request(
            &nas_router,
            "PUT",
            "/api/v2/skills/demo-skill",
            Some(json!({
                "scope": "workspace",
                "files": [
                    { "relPath": "SKILL.md", "contentText": skill_md_v2, "isText": true }
                ]
            })),
        )
        .await;
        assert!(st.is_success(), "update skill v2 failed ({st}): {put_sk_v2}");
        let (st, sync_v2) = json_request(
            &desk_app,
            "POST",
            "/api/v2/mirror/sync",
            Some(json!({
                "direction": "pull",
                "includeSkills": true,
                "hydratePinned": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{sync_v2}");
        assert_eq!(fs::read_to_string(&ag_skill).unwrap(), skill_md_v2);
        assert!(!ag_guide.exists(), "stale references/guide.md must be pruned");
        assert!(!ag_guide.parent().unwrap().exists(), "empty stale subdir must be pruned");

        // Verify /api/health exposes build fingerprint & desktop update HTTP routes enforce desktop-only
        let (st, health_json) = json_request(&desk_app, "GET", "/api/health", None).await;
        assert_eq!(st, StatusCode::OK, "{health_json}");
        assert!(health_json["buildCommit"].is_string());
        assert!(health_json["buildCommitFull"].is_string());
        assert!(health_json["buildTime"].is_string());
        let (st, upd_status) =
            json_request(&desk_app, "GET", "/api/v2/desktop/update/status", None).await;
        assert_eq!(st, StatusCode::OK, "{upd_status}");
        assert!(upd_status["stage"].is_string());
        let (st, nas_forb) =
            json_request(&nas_router, "GET", "/api/v2/desktop/update/status", None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{nas_forb}");

        nas_handle.abort();
    }

    #[tokio::test]
    async fn live_transfers_local_env_detect_and_vault_root_switch_preserve_all_settings() {
        let tmp = TempDir::new().unwrap();
        let vault_a = tmp.path().join("vault_a");
        let vault_b = tmp.path().join("vault_b");
        let ws = tmp.path().join("ws");
        fs::create_dir_all(&ws).unwrap();

        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&vault_a), Some(&ws), None, "desktop").unwrap(),
        );
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // 1. Live transfers endpoint works and records bytes
        desk_state.transfers.record_upload_bytes(4096);
        desk_state.transfers.record_download_bytes(8192);
        let (st, live) = json_request(&desk_app, "GET", "/api/v2/transfers/live", None).await;
        assert_eq!(st, StatusCode::OK, "{live}");
        assert!(live["uploadBytesPerSec"].as_u64().unwrap() > 0);
        assert!(live["downloadBytesPerSec"].as_u64().unwrap() > 0);
        assert!(live["tasks"].is_array());
        assert!(live["serverTime"].is_string());

        // 2. Switching vault_root preserves ALL software paths, flags, and remote credentials
        let fake_blender = ws.join("blender.exe");
        let fake_pmx = ws.join("PmxEditor_x64.exe");
        let fake_md = ws.join("MarvelousDesigner_Personal.exe");
        let fake_py = ws.join("python.exe");
        for f in [&fake_blender, &fake_pmx, &fake_md, &fake_py] {
            fs::write(f, b"MZtest").unwrap();
        }
        let mut new_s = desk_state.get_settings().unwrap();
        new_s.vault_root = vault_b.to_string_lossy().to_string();
        new_s.workspace_root = ws.to_string_lossy().to_string();
        new_s.blender_path = fake_blender.to_string_lossy().to_string();
        new_s.pmx_editor_path = fake_pmx.to_string_lossy().to_string();
        new_s.md_path = fake_md.to_string_lossy().to_string();
        new_s.python_path = fake_py.to_string_lossy().to_string();
        new_s.auto_safety_backup = false;
        new_s.auto_generate_thumbnails = false;
        new_s.remote_vault_url = "https://nas.example.com".to_string();
        new_s.remote_api_token = "tok-xyz".to_string();
        new_s.auto_push_to_nas = true;
        new_s
            .extra
            .insert("cfAccessClientId".to_string(), "cf-id.access".to_string());
        desk_state.update_settings(new_s).unwrap();

        // Re-open vault_b directly from disk to verify everything was persisted cleanly
        let reopened = vault_core::VaultEngine::open(&vault_b).unwrap();
        let def = defaults::discover_default_settings(Some(&vault_b), Some(&ws));
        let loaded = reopened.db().load_app_settings(&def).unwrap();
        assert_eq!(loaded.vault_root, vault_b.to_string_lossy().to_string());
        assert_eq!(loaded.workspace_root, ws.to_string_lossy().to_string());
        assert_eq!(loaded.blender_path, fake_blender.to_string_lossy().to_string());
        assert_eq!(loaded.pmx_editor_path, fake_pmx.to_string_lossy().to_string());
        assert_eq!(loaded.md_path, fake_md.to_string_lossy().to_string());
        assert_eq!(loaded.python_path, fake_py.to_string_lossy().to_string());
        assert!(!loaded.auto_safety_backup);
        assert!(!loaded.auto_generate_thumbnails);
        assert_eq!(loaded.remote_vault_url, "https://nas.example.com");
        assert_eq!(loaded.remote_api_token, "tok-xyz");
        assert!(loaded.auto_push_to_nas);
        assert_eq!(
            loaded.extra.get("cfAccessClientId").map(String::as_str),
            Some("cf-id.access")
        );

        // 3. GET /api/v2/mirror/status exposes localEnv with *_exists flags
        let (st, m_status) = json_request(&desk_app, "GET", "/api/v2/mirror/status", None).await;
        assert_eq!(st, StatusCode::OK, "{m_status}");
        let env = &m_status["localEnv"];
        assert_eq!(env["vaultRoot"], vault_b.to_string_lossy().to_string());
        assert_eq!(env["vaultRootExists"], true);
        assert_eq!(env["workspaceRootExists"], true);
        assert_eq!(env["blenderExists"], true);
        assert_eq!(env["pmxEditorExists"], true);
        assert_eq!(env["mdExists"], true);
        assert_eq!(env["pythonExists"], true);
        assert_eq!(env["autoSafetyBackup"], false);
        assert_eq!(env["autoGenerateThumbnails"], false);

        // 4. POST /api/v2/mirror/detect-local-env succeeds on desktop, 403 on docker
        let (st, detected) =
            json_request(&desk_app, "POST", "/api/v2/mirror/detect-local-env", None).await;
        assert_eq!(st, StatusCode::OK, "{detected}");
        assert_eq!(detected["blenderPath"], fake_blender.to_string_lossy().to_string());
        assert_eq!(detected["pmxEditorPath"], fake_pmx.to_string_lossy().to_string());

        let docker_vault = tmp.path().join("docker_vault");
        let docker_ws = tmp.path().join("docker_ws");
        fs::create_dir_all(&docker_ws).unwrap();
        let docker_state = Arc::new(
            AppState::initialize_with_options(Some(&docker_vault), Some(&docker_ws), None, "docker")
                .unwrap(),
        );
        let docker_app = http_server::build_router(Arc::clone(&docker_state), None);
        let (st, forb) =
            json_request(&docker_app, "POST", "/api/v2/mirror/detect-local-env", None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{forb}");
    }

    #[tokio::test]
    async fn remote_proxy_captures_forwards_isolates_and_clears_mv_session_cookie() {
        let tmp = TempDir::new().unwrap();
        let desk_vault = tmp.path().join("desk_vault");
        let desk_ws = tmp.path().join("desk_ws");
        fs::create_dir_all(&desk_ws).unwrap();

        // Start mock upstream origin A that sets mv_session on login, requires it on /api/protected, and clears on logout
        let app_a = axum::Router::new()
            .route(
                "/api/auth/login",
                axum::routing::post(|| async {
                    axum::response::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .header(
                            "set-cookie",
                            "mv_session=sess-tok-origin-a-0123456789abcdef; Path=/; HttpOnly; SameSite=Lax",
                        )
                        .body(Body::from(r#"{"ok":true}"#))
                        .unwrap()
                }),
            )
            .route(
                "/api/auth/logout",
                axum::routing::post(|| async {
                    axum::response::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .header("set-cookie", "mv_session=; Max-Age=0; Path=/")
                        .body(Body::from(r#"{"ok":true}"#))
                        .unwrap()
                }),
            )
            .route(
                "/api/protected",
                axum::routing::get(|headers: axum::http::HeaderMap| async move {
                    let cookie = headers
                        .get(axum::http::header::COOKIE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if cookie.contains("mv_session=sess-tok-origin-a-0123456789abcdef") {
                        (StatusCode::OK, axum::Json(json!({ "ok": true, "cookie": cookie })))
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            axum::Json(json!({ "ok": false, "error": "unauthorized" })),
                        )
                    }
                }),
            );
        let listener_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        let url_a = format!("http://{addr_a}");
        let srv_a = tokio::spawn(async move {
            let _ = axum::serve(listener_a, app_a).await;
        });

        // Start mock upstream origin B to verify cookie is NEVER sent to a different origin
        let app_b = axum::Router::new().route(
            "/api/check-cookie",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                let has_cookie = headers.get(axum::http::header::COOKIE).is_some();
                axum::Json(json!({ "hasCookie": has_cookie }))
            }),
        );
        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        let url_b = format!("http://{addr_b}");
        let srv_b = tokio::spawn(async move {
            let _ = axum::serve(listener_b, app_b).await;
        });

        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&desk_vault), Some(&desk_ws), None, "desktop")
                .unwrap(),
        );
        let mut s = desk_state.get_settings().unwrap();
        s.remote_vault_url = url_a.clone();
        desk_state.update_settings(s).unwrap();
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // 1. Login via remote-proxy -> captures mv_session AND strips Set-Cookie from WebView response
        let login_resp = desk_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v2/remote-proxy/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"pw"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(login_resp.status(), StatusCode::OK);
        assert!(
            login_resp.headers().get("set-cookie").is_none(),
            "remote-proxy must strip Set-Cookie from WebView response"
        );
        assert_eq!(
            desk_state.get_remote_session_cookie(&url_a).as_deref(),
            Some("sess-tok-origin-a-0123456789abcdef")
        );

        // 2. Subsequent request to origin A forwards Cookie: mv_session=...
        let (st, prot) =
            json_request(&desk_app, "GET", "/api/v2/remote-proxy/api/protected", None).await;
        assert_eq!(st, StatusCode::OK, "{prot}");
        assert_eq!(prot["ok"], true);

        // 3. Switch remote_vault_url to origin B -> cookie from origin A MUST NOT leak to origin B
        let mut s2 = desk_state.get_settings().unwrap();
        s2.remote_vault_url = url_b.clone();
        desk_state.update_settings(s2).unwrap();
        assert!(desk_state.get_remote_session_cookie(&url_b).is_none());
        let (st, chk_b) =
            json_request(&desk_app, "GET", "/api/v2/remote-proxy/api/check-cookie", None).await;
        assert_eq!(st, StatusCode::OK, "{chk_b}");
        assert_eq!(chk_b["hasCookie"], false);

        // 4. Switch back to origin A and logout -> clears stored session cookie
        let mut s3 = desk_state.get_settings().unwrap();
        s3.remote_vault_url = url_a.clone();
        desk_state.update_settings(s3).unwrap();
        let (st, _) =
            json_request(&desk_app, "POST", "/api/v2/remote-proxy/api/auth/logout", Some(json!({})))
                .await;
        assert_eq!(st, StatusCode::OK);
        assert!(desk_state.get_remote_session_cookie(&url_a).is_none());

        // 5. After logout, /api/protected returns 401
        let (st, _) =
            json_request(&desk_app, "GET", "/api/v2/remote-proxy/api/protected", None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // 6. Test defaults helper atomic save/load round-trip
        let sess_file = tmp.path().join("remote-sessions.json");
        let mut map = std::collections::HashMap::new();
        map.insert("http://127.0.0.1:17420".to_string(), "tok123".to_string());
        defaults::save_remote_sessions_to(&sess_file, &map).unwrap();
        let loaded = defaults::load_remote_sessions_from(&sess_file);
        assert_eq!(loaded.get("http://127.0.0.1:17420").map(String::as_str), Some("tok123"));

        // 7. Cookie value sanitization rejects CR/LF, semicolon, tab, comma, quotes, backslash
        let bad_values = [
            "",
            "abc\r\nEvil: 1",
            "abc; other=1",
            "abc\tdef",
            "abc def",
            "abc,def",
            "abc\"def",
            "abc\\def",
            "非ASCII",
        ];
        for bad in bad_values {
            assert!(
                !defaults::is_valid_session_cookie_value(bad),
                "expected invalid cookie value to be rejected: {bad:?}"
            );
            desk_state.set_remote_session_cookie("https://bad.example", bad);
            assert!(desk_state.get_remote_session_cookie("https://bad.example").is_none());

            let bad_req = sync_client::apply_remote_auth(
                reqwest::Client::new().get("https://bad.example/api/health"),
                &sync_client::RemoteAuthHeaders {
                    session_cookie: Some(bad.to_string()),
                    ..Default::default()
                },
            )
            .build()
            .unwrap();
            assert!(
                bad_req.headers().get(reqwest::header::COOKIE).is_none(),
                "apply_remote_auth must not attach invalid cookie value: {bad:?}"
            );
        }
        let poisoned_file = tmp.path().join("poisoned-sessions.json");
        let poisoned_json = json!({
            "https://good.example": "valid-token_123.abc-XYZ",
            "https://crlf.example": "abc\r\nEvil: 1",
            "https://semi.example": "abc; other=1",
            "https://tab.example": "abc\tdef"
        });
        fs::write(&poisoned_file, serde_json::to_vec(&poisoned_json).unwrap()).unwrap();
        let filtered = defaults::load_remote_sessions_from(&poisoned_file);
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered.get("https://good.example").map(String::as_str),
            Some("valid-token_123.abc-XYZ")
        );

        srv_a.abort();
        srv_b.abort();
    }

    #[tokio::test]
    async fn mirror_config_inherits_settings_and_session_and_syncs_back_without_wiping_token() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path().join("vault");
        let ws = tmp.path().join("ws");
        fs::create_dir_all(&ws).unwrap();

        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&vault), Some(&ws), None, "desktop").unwrap(),
        );
        let mut s = desk_state.get_settings().unwrap();
        s.remote_vault_url = "https://nas.demo.example".to_string();
        s.remote_api_token = "secret-inherited-token".to_string();
        desk_state.update_settings(s).unwrap();
        desk_state.set_remote_session_cookie("https://nas.demo.example", "sess-demo-val");

        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // GET /api/v2/mirror/config inherits remote_vault_url, remote_api_token, and mv_session
        let (st, mcfg) = json_request(&desk_app, "GET", "/api/v2/mirror/config", None).await;
        assert_eq!(st, StatusCode::OK, "{mcfg}");
        assert_eq!(mcfg["remoteUrl"], "");
        assert_eq!(mcfg["effectiveRemoteUrl"], "https://nas.demo.example");
        assert_eq!(mcfg["remoteTokenSet"], false);
        assert_eq!(mcfg["inheritedRemoteTokenSet"], true);
        assert_eq!(mcfg["remoteSessionActive"], true);

        // PUT /api/v2/mirror/config omitting remoteToken MUST NOT wipe settings.remote_api_token
        let (st, put_res) = json_request(
            &desk_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "My-PC",
                "remoteUrl": "https://nas2.demo.example",
                "cfAccessClientId": "cf-id-123"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{put_res}");
        assert_eq!(put_res["effectiveRemoteUrl"], "https://nas2.demo.example");
        assert_eq!(put_res["inheritedRemoteTokenSet"], true);
        assert_eq!(put_res["remoteSessionActive"], false);
        let updated_s = desk_state.get_settings().unwrap();
        assert_eq!(updated_s.remote_vault_url, "https://nas2.demo.example");
        assert_eq!(updated_s.remote_api_token, "secret-inherited-token");
        assert_eq!(
            updated_s.extra.get("cfAccessClientId").map(String::as_str),
            Some("cf-id-123")
        );
    }

    #[tokio::test]
    async fn vault_root_switch_migrates_edge_mirror_config_and_prefs() {
        let tmp = TempDir::new().unwrap();
        let vault_a = tmp.path().join("vault_a");
        let vault_b = tmp.path().join("vault_b");
        let ws = tmp.path().join("ws");
        fs::create_dir_all(&ws).unwrap();

        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&vault_a), Some(&ws), None, "desktop").unwrap(),
        );
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // Configure mirror config & prefs in vault_a
        let (st, _) = json_request(
            &desk_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "nodeName": "Studio-Desktop",
                "remoteUrl": "https://nas.migrate.example",
                "enabled": true,
                "pinnedCharacters": ["安克雷奇"],
                "pinnedAssetIds": ["asset-123"],
                "uploadMode": "placeholder_first"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        // Switch vault_root to fresh empty vault_b
        let mut s = desk_state.get_settings().unwrap();
        s.vault_root = vault_b.to_string_lossy().to_string();
        desk_state.update_settings(s).unwrap();

        // Mirror config & prefs must be preserved in vault_b!
        let (st, mcfg) = json_request(&desk_app, "GET", "/api/v2/mirror/config", None).await;
        assert_eq!(st, StatusCode::OK, "{mcfg}");
        assert_eq!(mcfg["nodeName"], "Studio-Desktop");
        assert_eq!(mcfg["remoteUrl"], "https://nas.migrate.example");
        assert_eq!(mcfg["enabled"], true);
        assert_eq!(mcfg["pinnedCharacters"], json!(["安克雷奇"]));
        assert_eq!(mcfg["pinnedAssetIds"], json!(["asset-123"]));
        assert_eq!(mcfg["uploadMode"], "placeholder_first");
    }

    #[tokio::test]
    async fn pin_cache_endpoint_pins_unpins_and_blocks_docker() {
        let tmp = TempDir::new().unwrap();
        let desk_vault = tmp.path().join("desk_vault");
        let desk_ws = tmp.path().join("desk_ws");
        fs::create_dir_all(&desk_ws).unwrap();
        let desk_state = Arc::new(
            AppState::initialize_with_options(Some(&desk_vault), Some(&desk_ws), None, "desktop")
                .unwrap(),
        );
        let desk_app = http_server::build_router(Arc::clone(&desk_state), None);

        // 1. Docker mode rejects with 403 FORBIDDEN
        let docker_vault = tmp.path().join("docker_vault");
        let docker_ws = tmp.path().join("docker_ws");
        fs::create_dir_all(&docker_ws).unwrap();
        let docker_state = Arc::new(
            AppState::initialize_with_options(Some(&docker_vault), Some(&docker_ws), None, "docker")
                .unwrap(),
        );
        let docker_app = http_server::build_router(Arc::clone(&docker_state), None);
        let (st, forb) = json_request(
            &docker_app,
            "POST",
            "/api/v2/mirror/pin-cache",
            Some(json!({ "action": "pin", "characterNames": ["纳西莫夫"] })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{forb}");

        // 2. Pin without remote URL saves pin list & returns queued: false
        let (st, pinned) = json_request(
            &desk_app,
            "POST",
            "/api/v2/mirror/pin-cache",
            Some(json!({
                "action": "pin",
                "characterNames": ["纳西莫夫", "纳西莫夫", "安克雷奇"],
                "assetIds": ["asset-a", "asset-a", "asset-b"],
                "hydrateNow": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pinned}");
        assert_eq!(pinned["ok"], true);
        assert_eq!(pinned["action"], "pin");
        assert_eq!(pinned["queued"], false);
        assert!(pinned["taskId"].is_null());
        assert_eq!(pinned["pinnedCharacters"], json!(["纳西莫夫", "安克雷奇"]));
        assert_eq!(pinned["pinnedAssetIds"], json!(["asset-a", "asset-b"]));

        // 3. Unpin removes matching items from pin lists & prefs.pinnedTargets
        let (st, _) = json_request(
            &desk_app,
            "PUT",
            "/api/v2/mirror/config",
            Some(json!({
                "pinnedTargets": [
                    { "kind": "character", "name": "纳西莫夫" },
                    { "kind": "asset", "assetId": "asset-a" },
                    { "kind": "asset", "assetId": "asset-b" }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, unpinned) = json_request(
            &desk_app,
            "POST",
            "/api/v2/mirror/pin-cache",
            Some(json!({
                "action": "unpin",
                "characterNames": ["纳西莫夫"],
                "assetIds": ["asset-a"]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{unpinned}");
        assert_eq!(unpinned["ok"], true);
        assert_eq!(unpinned["action"], "unpin");
        assert_eq!(unpinned["pinnedCharacters"], json!(["安克雷奇"]));
        assert_eq!(unpinned["pinnedAssetIds"], json!(["asset-b"]));

        let (st, mcfg) = json_request(&desk_app, "GET", "/api/v2/mirror/config", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            mcfg["pinnedTargets"],
            json!([{ "kind": "asset", "assetId": "asset-b" }])
        );
    }

    #[tokio::test]
    async fn tool_bundles_http_crud_streaming_errors_and_mcp() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("vault");
        let ws = tmp.path().join("models");
        fs::create_dir_all(&ws).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&root), Some(&ws), None, "docker").unwrap(),
        );
        let app = http_server::build_router(Arc::clone(&state), None);

        // Seed two blobs directly into CAS + SQLite
        let payload_a = b"pmx-plugin-dll-v1".to_vec();
        let payload_b = b"pmx-config-xml-v1".to_vec();
        let (hash_a, hash_b) = {
            let cas = state.cas_snapshot().unwrap();
            let info_a = cas.put_bytes(&payload_a, Some("a.dll")).unwrap();
            let info_b = cas.put_bytes(&payload_b, Some("b.xml")).unwrap();
            let eng = state.lock_engine().unwrap();
            eng.db()
                .ensure_blob_present(
                    &info_a.blake3_hash,
                    info_a.raw_size,
                    info_a.stored_size,
                    info_a.compression,
                )
                .unwrap();
            eng.db()
                .ensure_blob_present(
                    &info_b.blake3_hash,
                    info_b.raw_size,
                    info_b.stored_size,
                    info_b.compression,
                )
                .unwrap();
            (info_a.blake3_hash, info_b.blake3_hash)
        };

        // Missing blob -> 422 UNPROCESSABLE_ENTITY
        let missing_hash = "0".repeat(64);
        let (st, err_missing) = json_request(
            &app,
            "PUT",
            "/api/v2/tools/pe-plugins",
            Some(json!({
                "name": "PE Plugins",
                "kind": "pmxeditor_plugins",
                "targetApp": "PmxEditor",
                "files": [{
                    "relPath": "_plugin/missing.dll",
                    "blake3Hash": missing_hash,
                    "rawSize": 4,
                    "isExecutable": false
                }]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{err_missing}");

        // Slug mismatch -> 400 BAD_REQUEST
        let (st, _) = json_request(
            &app,
            "PUT",
            "/api/v2/tools/pe-plugins",
            Some(json!({
                "slug": "other-slug",
                "name": "PE Plugins",
                "kind": "pmxeditor_plugins",
                "targetApp": "PmxEditor",
                "files": []
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // PUT r1 (slug omitted in body -> populated from URL path)
        let (st, r1) = json_request(
            &app,
            "PUT",
            "/api/v2/tools/pe-plugins",
            Some(json!({
                "name": "PE Plugins",
                "kind": "pmxeditor_plugins",
                "targetApp": "PmxEditor",
                "targetVersion": "0.2.7.3",
                "changelog": "initial pack",
                "files": [
                    { "relPath": "_plugin/a.dll", "blake3Hash": hash_a, "rawSize": payload_a.len(), "isExecutable": false },
                    { "relPath": "pe.xml", "blake3Hash": hash_b, "rawSize": payload_b.len(), "isExecutable": false }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{r1}");
        assert_eq!(r1["bundle"]["slug"], "pe-plugins");
        assert_eq!(r1["bundle"]["currentRevisionNo"], 1);
        assert_eq!(r1["files"].as_array().unwrap().len(), 2);

        // Optimistic lock conflict -> 409 CONFLICT
        let (st, conflict) = json_request(
            &app,
            "PUT",
            "/api/v2/tools/pe-plugins",
            Some(json!({
                "name": "PE Plugins",
                "kind": "pmxeditor_plugins",
                "targetApp": "PmxEditor",
                "expectedRevisionNo": 99,
                "files": [
                    { "relPath": "_plugin/a.dll", "blake3Hash": hash_a, "rawSize": payload_a.len(), "isExecutable": false }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{conflict}");

        // GET list & detail
        let (st, list) = json_request(&app, "GET", "/api/v2/tools?kind=pmxeditor_plugins", None).await;
        assert_eq!(st, StatusCode::OK, "{list}");
        assert_eq!(list["total"], 1);
        assert_eq!(list["bundles"][0]["slug"], "pe-plugins");

        let (st, detail) = json_request(&app, "GET", "/api/v2/tools/pe-plugins?revisionNo=1", None).await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(detail["bundle"]["currentRevisionNo"], 1);

        // GET raw file stream (pinned revision -> private immutable cache) + verify bytes
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/tools/pe-plugins/files/_plugin/a.dll?revisionNo=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(axum::http::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("private, max-age=31536000, immutable")
        );
        let body_bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&body_bytes[..], payload_a.as_slice());

        // GET raw file stream (mutable latest revision -> private, no-cache)
        let resp_latest = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v2/tools/pe-plugins/files/_plugin/a.dll")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_latest.status(), StatusCode::OK);
        assert_eq!(
            resp_latest
                .headers()
                .get(axum::http::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("private, no-cache")
        );

        // MCP read-only tools: list_tool_bundles & get_tool_bundle
        let (st, mcp_list) = json_request(
            &app,
            "POST",
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "list_tool_bundles", "arguments": { "kind": "pmxeditor_plugins" } }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mcp_list}");
        assert_ne!(mcp_list["result"]["isError"], true, "{mcp_list}");
        assert_eq!(mcp_list["result"]["structuredContent"]["total"], 1);

        let (st, mcp_get) = json_request(
            &app,
            "POST",
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "get_tool_bundle", "arguments": { "slug": "pe-plugins", "revisionNo": 1 } }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mcp_get}");
        assert_ne!(mcp_get["result"]["isError"], true, "{mcp_get}");
        assert_eq!(
            mcp_get["result"]["structuredContent"]["bundle"]["slug"],
            "pe-plugins"
        );

        // MCP get_tool_bundle rejects invalid revisionNo (0 or non-integer) with -32602
        for bad_rev in [json!(0), json!("latest"), json!(-1)] {
            let (st, mcp_bad) = json_request(
                &app,
                "POST",
                "/mcp",
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": 9,
                    "method": "tools/call",
                    "params": { "name": "get_tool_bundle", "arguments": { "slug": "pe-plugins", "revisionNo": bad_rev } }
                })),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{mcp_bad}");
            assert_eq!(mcp_bad["error"]["code"], -32602, "{mcp_bad}");
        }

        // Local routes blocked on Docker runtime -> 403
        for path in [
            "/api/v2/tools/local/discover",
            "/api/v2/tools/local/pack-and-upload",
            "/api/v2/tools/local/preview-align",
            "/api/v2/tools/local/apply-align",
        ] {
            let (st, body) = json_request(
                &app,
                "POST",
                path,
                Some(json!({
                    "slug": "pe-plugins",
                    "name": "PE",
                    "kind": "pmxeditor_plugins",
                    "targetApp": "PmxEditor",
                    "sourceDir": tmp.path().to_string_lossy(),
                    "targetDir": tmp.path().to_string_lossy()
                })),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 on {path}, got {body}");
        }

        // DELETE -> 200 ok, then 404 on repeat
        let (st, del) = json_request(&app, "DELETE", "/api/v2/tools/pe-plugins", None).await;
        assert_eq!(st, StatusCode::OK, "{del}");
        assert_eq!(del["ok"], true);
        assert_eq!(del["slug"], "pe-plugins");
        let (st, _) = json_request(&app, "DELETE", "/api/v2/tools/pe-plugins", None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
    }

    #[test]
    fn tool_bundles_local_discovery_sorts_versions_and_counts_plugins() {
        let tmp = TempDir::new().unwrap();
        let pe_root = tmp.path().join("PmxEditor");
        fs::create_dir_all(pe_root.join("_plugin").join("User")).unwrap();
        fs::create_dir_all(pe_root.join("_data")).unwrap();
        fs::create_dir_all(pe_root.join("PmxAgent")).unwrap();
        fs::create_dir_all(pe_root.join("Backup")).unwrap();
        fs::write(pe_root.join("PmxEditor_x64.exe"), b"exe").unwrap();
        fs::write(pe_root.join("PmxEditor.config"), b"cfg").unwrap();
        fs::write(pe_root.join("_plugin").join("User").join("A.dll"), b"dll").unwrap();
        fs::write(pe_root.join("_plugin").join("User").join("B.cs"), b"cs").unwrap();
        fs::write(pe_root.join("_data").join("preset.txt"), b"txt").unwrap();
        fs::write(pe_root.join("PmxAgent").join("agent.py"), b"py").unwrap();
        fs::write(pe_root.join("Backup").join("old.pmx"), b"skip").unwrap();
        fs::write(pe_root.join("debug.log"), b"skip").unwrap();

        let blender_root = tmp.path().join("Blender");
        for ver in ["3.6", "5.3", "4.2"] {
            let vdir = blender_root.join(ver);
            fs::create_dir_all(vdir.join("scripts").join("addons").join("__pycache__")).unwrap();
            fs::create_dir_all(vdir.join("extensions").join("user_default").join(".blender_ext")).unwrap();
            fs::create_dir_all(vdir.join("config")).unwrap();
            fs::write(vdir.join("scripts").join("addons").join("my_addon.py"), b"pass").unwrap();
            fs::write(vdir.join("scripts").join("addons").join("junk.pyc"), b"pyc").unwrap();
            fs::create_dir_all(vdir.join("extensions").join("user_default").join("blender_mmd_tool")).unwrap();
            if ver == "5.3" {
                fs::write(vdir.join("config").join("userpref.blend"), b"pref").unwrap();
            }
        }
        fs::create_dir_all(blender_root.join("not-a-version")).unwrap();

        let res = v2_tools::discover_local_tool_sources_from(
            Some(pe_root.join("PmxEditor_x64.exe").to_string_lossy().as_ref()),
            Some(&blender_root),
        );
        assert!(res.pmx_editor.detected);
        assert!(res.pmx_editor.has_plugin_dir);
        assert!(res.pmx_editor.has_data_dir);
        assert!(res.pmx_editor.has_pmx_agent);
        assert_eq!(res.pmx_editor.plugin_count, 2);
        // full: exe + config + A.dll + B.cs + preset.txt + agent.py = 6 (Backup & debug.log skipped)
        assert_eq!(res.pmx_editor.estimated_full_files, 6);
        // plugins: config + A.dll + B.cs + preset.txt + agent.py = 5
        assert_eq!(res.pmx_editor.estimated_plugin_files, 5);

        let versions: Vec<&str> = res
            .blender_versions
            .iter()
            .map(|v| v.version.as_str())
            .collect();
        assert_eq!(versions, vec!["5.3", "4.2", "3.6"]);
        let v53 = &res.blender_versions[0];
        assert_eq!(v53.addon_items.len(), 1);
        assert_eq!(v53.addon_items[0].rel_path, "scripts/addons/my_addon.py");
        assert_eq!(v53.addon_items[0].kind, "addon");
        assert_eq!(v53.extension_items.len(), 1);
        assert_eq!(
            v53.extension_items[0].rel_path,
            "extensions/user_default/blender_mmd_tool"
        );
        assert_eq!(v53.extension_items[0].kind, "extension");
        assert!(v53.has_userpref);
        assert!(!v53.has_startup);
    }

    #[tokio::test]
    async fn tool_bundles_pack_incremental_nas_push_align_backup_and_offline_fallback() {
        let tmp = TempDir::new().unwrap();

        // Start mock NAS server
        let nas_vault = tmp.path().join("nas_vault");
        let nas_ws = tmp.path().join("nas_ws");
        fs::create_dir_all(&nas_ws).unwrap();
        let nas_state = Arc::new(
            AppState::initialize_with_options(Some(&nas_vault), Some(&nas_ws), Some("tok-tools".to_string()), "docker")
                .unwrap(),
        );
        let nas_app = http_server::build_router(Arc::clone(&nas_state), None);
        let nas_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let nas_addr = nas_listener.local_addr().unwrap();
        let nas_url = format!("http://{nas_addr}");
        let nas_task = tokio::spawn(async move {
            let _ = axum::serve(nas_listener, nas_app).await;
        });

        // Client desktop node A pointing to mock NAS
        let client_vault = tmp.path().join("client_vault");
        let client_ws = tmp.path().join("client_ws");
        fs::create_dir_all(&client_ws).unwrap();
        let client_state = Arc::new(
            AppState::initialize_with_options(Some(&client_vault), Some(&client_ws), None, "desktop")
                .unwrap(),
        );
        let mut s = client_state.get_settings().unwrap();
        s.remote_vault_url = nas_url.clone();
        s.remote_api_token = "tok-tools".to_string();
        client_state.update_settings(s).unwrap();

        // Prepare synthetic Blender 5.3 source directory
        let blender_src = tmp.path().join("blender_src");
        fs::create_dir_all(blender_src.join("scripts").join("addons").join("keep_addon")).unwrap();
        fs::create_dir_all(blender_src.join("scripts").join("addons").join("skip_addon")).unwrap();
        fs::create_dir_all(blender_src.join("extensions").join("user_default").join("ext_a")).unwrap();
        fs::create_dir_all(blender_src.join("config")).unwrap();
        fs::write(
            blender_src.join("scripts").join("addons").join("keep_addon").join("__init__.py"),
            b"print('keep v1')",
        )
        .unwrap();
        fs::write(
            blender_src.join("scripts").join("addons").join("keep_addon").join("temp.log"),
            b"ignore me",
        )
        .unwrap();
        fs::write(
            blender_src.join("scripts").join("addons").join("skip_addon").join("__init__.py"),
            b"print('skip')",
        )
        .unwrap();
        fs::write(
            blender_src.join("extensions").join("user_default").join("ext_a").join("mod.py"),
            b"EXT = 1",
        )
        .unwrap();
        fs::write(
            blender_src.join("config").join("userpref.blend"),
            b"USERPREF_BIN",
        )
        .unwrap();

        // Pack & upload v1 (selective items, no config)
        let r1 = v2_tools::pack_and_upload_tool_bundle(
            Arc::clone(&client_state),
            v2_tools::PackUploadToolRequest {
                slug: "blender-5-3-addons".to_string(),
                name: "Blender 5.3 插件".to_string(),
                kind: "blender_addons".to_string(),
                target_app: "Blender".to_string(),
                target_version: Some("5.3".to_string()),
                description: None,
                changelog: Some("r1".to_string()),
                source_dir: blender_src.to_string_lossy().to_string(),
                selected_items: Some(vec![
                    "scripts/addons/keep_addon".to_string(),
                    "extensions/user_default/ext_a".to_string(),
                ]),
                include_blender_config: Some(false),
                push_to_nas: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(r1.ok);
        assert!(r1.remote_synced, "err={:?}", r1.remote_error);
        assert_eq!(r1.local_bundle.bundle.current_revision_no, 1);
        assert_eq!(r1.local_bundle.bundle.file_count, 2);
        assert_eq!(r1.uploaded_blobs, 2);
        assert_eq!(r1.skipped_blobs, 0);

        // Traversal attempt in selectedItems must be rejected
        let bad_sel = v2_tools::pack_and_upload_tool_bundle(
            Arc::clone(&client_state),
            v2_tools::PackUploadToolRequest {
                slug: "blender-5-3-addons".to_string(),
                name: "Bad".to_string(),
                kind: "blender_addons".to_string(),
                target_app: "Blender".to_string(),
                target_version: None,
                description: None,
                changelog: None,
                source_dir: blender_src.to_string_lossy().to_string(),
                selected_items: Some(vec!["../escape".to_string()]),
                include_blender_config: Some(false),
                push_to_nas: Some(false),
            },
        )
        .await;
        assert!(bad_sel.is_err());

        // Modify only keep_addon and upload v2 -> ext_a blob must be SKIPPED!
        fs::write(
            blender_src.join("scripts").join("addons").join("keep_addon").join("__init__.py"),
            b"print('keep v2 changed')",
        )
        .unwrap();
        let r2 = v2_tools::pack_and_upload_tool_bundle(
            Arc::clone(&client_state),
            v2_tools::PackUploadToolRequest {
                slug: "blender-5-3-addons".to_string(),
                name: "Blender 5.3 插件".to_string(),
                kind: "blender_addons".to_string(),
                target_app: "Blender".to_string(),
                target_version: Some("5.3".to_string()),
                description: None,
                changelog: Some("r2".to_string()),
                source_dir: blender_src.to_string_lossy().to_string(),
                selected_items: Some(vec![
                    "scripts/addons/keep_addon".to_string(),
                    "extensions/user_default/ext_a".to_string(),
                ]),
                include_blender_config: Some(false),
                push_to_nas: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(r2.remote_synced, "err={:?}", r2.remote_error);
        assert_eq!(r2.local_bundle.bundle.current_revision_no, 2);
        assert_eq!(r2.uploaded_blobs, 1, "only changed blob should upload");
        assert_eq!(r2.skipped_blobs, 1, "unchanged blob must be skipped");

        // Fresh desktop node B (empty local vault) aligns from NAS onto target_dir
        let node_b_vault = tmp.path().join("node_b_vault");
        let node_b_ws = tmp.path().join("node_b_ws");
        fs::create_dir_all(&node_b_ws).unwrap();
        let node_b_state = Arc::new(
            AppState::initialize_with_options(Some(&node_b_vault), Some(&node_b_ws), None, "desktop")
                .unwrap(),
        );
        let mut sb = node_b_state.get_settings().unwrap();
        sb.remote_vault_url = nas_url.clone();
        sb.remote_api_token = "tok-tools".to_string();
        sb.pmx_editor_path = String::new();
        node_b_state.update_settings(sb).unwrap();

        let target_dir = tmp.path().join("blender_target");
        fs::create_dir_all(target_dir.join("scripts").join("addons").join("keep_addon")).unwrap();
        fs::create_dir_all(target_dir.join("scripts").join("addons").join("extra_local")).unwrap();
        fs::create_dir_all(target_dir.join("config")).unwrap();
        fs::write(
            target_dir.join("scripts").join("addons").join("keep_addon").join("__init__.py"),
            b"OLD_LOCAL_VERSION",
        )
        .unwrap();
        fs::write(
            target_dir.join("scripts").join("addons").join("extra_local").join("mine.py"),
            b"LOCAL_ONLY",
        )
        .unwrap();
        fs::write(
            target_dir.join("config").join("unrelated.txt"),
            b"MUST_NOT_BE_FLAGGED",
        )
        .unwrap();

        let preview = v2_tools::preview_tool_bundle_align(
            Arc::clone(&node_b_state),
            v2_tools::ToolAlignRequest {
                slug: "blender-5-3-addons".to_string(),
                revision_no: None,
                target_dir: target_dir.to_string_lossy().to_string(),
                source: Some("auto".to_string()),
                exact_mirror: Some(false),
                backup_before_overwrite: Some(true),
            },
        )
        .await
        .unwrap();
        assert_eq!(preview.source_used, "nas");
        assert_eq!(preview.revision_no, 2);
        assert_eq!(preview.to_add_count, 1);
        assert_eq!(preview.to_update_count, 1);
        assert_eq!(preview.unchanged_count, 0);
        assert_eq!(preview.local_only_count, 1);
        assert_eq!(
            preview.sample_local_only,
            vec!["scripts/addons/extra_local/mine.py".to_string()]
        );

        let applied = v2_tools::apply_tool_bundle_align(
            Arc::clone(&node_b_state),
            v2_tools::ToolAlignRequest {
                slug: "blender-5-3-addons".to_string(),
                revision_no: None,
                target_dir: target_dir.to_string_lossy().to_string(),
                source: Some("nas".to_string()),
                exact_mirror: Some(true),
                backup_before_overwrite: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(applied.ok);
        assert_eq!(applied.added_files, 1);
        assert_eq!(applied.updated_files, 1);
        assert_eq!(applied.removed_files, 1);
        assert_eq!(applied.downloaded_blobs, 2);
        let backup_dir = std::path::PathBuf::from(applied.backup_dir.expect("backup dir expected"));
        assert_eq!(
            fs::read(
                backup_dir
                    .join("scripts")
                    .join("addons")
                    .join("keep_addon")
                    .join("__init__.py")
            )
            .unwrap(),
            b"OLD_LOCAL_VERSION"
        );
        assert_eq!(
            fs::read(
                target_dir
                    .join("scripts")
                    .join("addons")
                    .join("keep_addon")
                    .join("__init__.py")
            )
            .unwrap(),
            b"print('keep v2 changed')"
        );
        assert!(!target_dir.join("scripts").join("addons").join("extra_local").join("mine.py").exists());
        assert!(target_dir.join("config").join("unrelated.txt").exists());

        // Test pmxeditor_full auto-configures settings.pmx_editor_path when empty
        let pe_src = tmp.path().join("pe_full_src");
        fs::create_dir_all(&pe_src).unwrap();
        fs::write(pe_src.join("PmxEditor_x64.exe"), b"PE_EXE_BYTES").unwrap();
        let pe_pack = v2_tools::pack_and_upload_tool_bundle(
            Arc::clone(&node_b_state),
            v2_tools::PackUploadToolRequest {
                slug: "pmxeditor-full".to_string(),
                name: "PE Full".to_string(),
                kind: "pmxeditor_full".to_string(),
                target_app: "PmxEditor".to_string(),
                target_version: None,
                description: None,
                changelog: None,
                source_dir: pe_src.to_string_lossy().to_string(),
                selected_items: None,
                include_blender_config: None,
                push_to_nas: Some(false),
            },
        )
        .await
        .unwrap();
        assert!(pe_pack.ok);
        let pe_dest = tmp.path().join("pe_full_dest");
        let pe_align = v2_tools::apply_tool_bundle_align(
            Arc::clone(&node_b_state),
            v2_tools::ToolAlignRequest {
                slug: "pmxeditor-full".to_string(),
                revision_no: None,
                target_dir: pe_dest.to_string_lossy().to_string(),
                source: Some("local".to_string()),
                exact_mirror: Some(false),
                backup_before_overwrite: Some(true),
            },
        )
        .await
        .unwrap();
        let expected_exe = pe_dest.join("PmxEditor_x64.exe").to_string_lossy().to_string();
        assert_eq!(pe_align.auto_configured_exe_path.as_deref(), Some(expected_exe.as_str()));
        assert_eq!(node_b_state.get_settings().unwrap().pmx_editor_path, expected_exe);

        // Shut down mock NAS to verify offline fallback keeps local bundle intact
        nas_task.abort();
        let offline = v2_tools::pack_and_upload_tool_bundle(
            Arc::clone(&client_state),
            v2_tools::PackUploadToolRequest {
                slug: "custom-offline-tool".to_string(),
                name: "Offline Tool".to_string(),
                kind: "custom_tool".to_string(),
                target_app: "Custom".to_string(),
                target_version: None,
                description: None,
                changelog: None,
                source_dir: pe_src.to_string_lossy().to_string(),
                selected_items: None,
                include_blender_config: None,
                push_to_nas: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(offline.ok);
        assert!(!offline.remote_synced);
        assert!(offline.remote_error.is_some());
        assert_eq!(offline.local_bundle.bundle.current_revision_no, 1);
    }

    #[tokio::test]
    async fn tool_bundles_dangerous_roots_and_tampered_remote_blob_fail_closed() {
        for bad in [
            r"C:\Windows\.",
            r"C://Windows",
            r"\\?\C:\Windows",
            r"C:\Windows\System32",
            r"/etc/.",
            r"//etc",
            r"/etc/systemd",
            r"C:\",
            r"/",
            r"\\?\C:\safe",
            r"\\server\share\dir",
            r"C:\Users",
            r"/home",
            r"/tmp",
            r"/var",
        ] {
            assert!(
                v2_tools::normalize_and_check_safe_dir_str(bad, "targetDir").is_err(),
                "expected dangerous path to be rejected: {bad}"
            );
        }
        for ok_path in [
            r"C:\Users\alice\AppData\Roaming\Blender Foundation\Blender\5.3",
            r"C:\Program Files\PmxEditor",
            r"/home/alice/.config/blender/5.3",
            r"/tmp/mv-tools-ok",
            r"/var/lib/mv-tools-ok",
        ] {
            assert!(
                v2_tools::normalize_and_check_safe_dir_str(ok_path, "targetDir").is_ok(),
                "expected valid path to be allowed: {ok_path}"
            );
        }

        // Mock malicious NAS serving (a) wrong BLAKE3 same-size bytes and (b) oversized stream
        let expected_content = b"LEGIT-PAYLOAD-1234";
        let expected_hash = vault_core::CasStore::hash_bytes(expected_content);
        let expected_len = expected_content.len() as u64;
        let expected_hash_a = expected_hash.clone();
        let bad_blob_mode = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mode_clone = Arc::clone(&bad_blob_mode);

        let fake_nas = axum::Router::new()
            .route(
                "/api/v2/tools/:slug",
                axum::routing::get(move || {
                    let h = expected_hash_a.clone();
                    async move {
                        axum::Json(json!({
                            "bundle": {
                                "slug": "tampered-tool",
                                "name": "Tampered",
                                "kind": "custom_tool",
                                "targetApp": "Custom",
                                "targetVersion": "",
                                "description": "",
                                "currentRevisionId": "r1",
                                "currentRevisionNo": 1,
                                "contentHash": "a".repeat(64),
                                "fileCount": 1,
                                "totalBytes": expected_len,
                                "sourceNode": "evil-nas",
                                "defaultInstallSubdir": "",
                                "metadata": {},
                                "createdAt": "2026-01-01T00:00:00Z",
                                "updatedAt": "2026-01-01T00:00:00Z",
                                "deletedAt": null
                            },
                            "files": [{
                                "relPath": "tool.bin",
                                "blake3Hash": h,
                                "rawSize": expected_len,
                                "isExecutable": false
                            }],
                            "revisions": [{
                                "id": "r1",
                                "bundleSlug": "tampered-tool",
                                "revisionNo": 1,
                                "parentRevisionId": null,
                                "contentHash": "a".repeat(64),
                                "changelog": "",
                                "sourceNode": "evil-nas",
                                "fileCount": 1,
                                "totalBytes": expected_len,
                                "createdAt": "2026-01-01T00:00:00Z"
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/api/blobs/:hash",
                axum::routing::get(move || {
                    let oversized = mode_clone.load(std::sync::atomic::Ordering::SeqCst);
                    async move {
                        if oversized {
                            // Exceeds expected_len to trigger early abort in chunk loop
                            vec![b'X'; 4096]
                        } else {
                            // Same size as expected_content, wrong BLAKE3
                            b"EVIL!!PAYLOAD-1234".to_vec()
                        }
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, fake_nas).await;
        });

        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let ws_dir = tmp.path().join("ws");
        let target_dir = tmp.path().join("target");
        fs::create_dir_all(&ws_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("tool.bin"), b"ORIGINAL-INTACT").unwrap();

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_dir), Some(&ws_dir), None, "desktop")
                .unwrap(),
        );
        let mut settings = state.get_settings().unwrap();
        settings.remote_vault_url = format!("http://{addr}");
        state.update_settings(settings).unwrap();

        // Case 1: wrong BLAKE3 same-size payload
        let res1 = v2_tools::apply_tool_bundle_align(
            Arc::clone(&state),
            v2_tools::ToolAlignRequest {
                slug: "tampered-tool".to_string(),
                revision_no: None,
                target_dir: target_dir.to_string_lossy().to_string(),
                source: Some("nas".to_string()),
                exact_mirror: Some(true),
                backup_before_overwrite: Some(true),
            },
        )
        .await;
        assert!(res1.is_err(), "wrong BLAKE3 blob must fail closed");
        assert_eq!(fs::read(target_dir.join("tool.bin")).unwrap(), b"ORIGINAL-INTACT");
        assert_eq!(fs::read_dir(&target_dir).unwrap().count(), 1, "no backup dir should be created");

        // Case 2: oversized payload aborts early before modifying target
        bad_blob_mode.store(true, std::sync::atomic::Ordering::SeqCst);
        let res2 = v2_tools::apply_tool_bundle_align(
            Arc::clone(&state),
            v2_tools::ToolAlignRequest {
                slug: "tampered-tool".to_string(),
                revision_no: None,
                target_dir: target_dir.to_string_lossy().to_string(),
                source: Some("nas".to_string()),
                exact_mirror: Some(true),
                backup_before_overwrite: Some(true),
            },
        )
        .await;
        assert!(res2.is_err(), "oversized blob must fail closed");
        assert_eq!(fs::read(target_dir.join("tool.bin")).unwrap(), b"ORIGINAL-INTACT");
        assert_eq!(fs::read_dir(&target_dir).unwrap().count(), 1, "no backup dir should be created");

        srv.abort();
    }

    #[tokio::test]
    async fn check_blobs_removes_corrupt_untracked_zst_orphan_and_allows_clean_reupload() {
        use vault_core::{CasStore, CompressionKind, VaultDb, VaultError};

        // Unit checks on `is_corruption_verify_error` error classification
        assert!(service::is_corruption_verify_error(
            &VaultError::IntegrityMismatch {
                hash: "aa".repeat(32),
                actual: "bb".repeat(32),
            }
        ));
        assert!(service::is_corruption_verify_error(&VaultError::Io(
            std::io::Error::new(std::io::ErrorKind::InvalidData, "bad frame")
        )));
        assert!(service::is_corruption_verify_error(&VaultError::Io(
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "truncated zst")
        )));
        assert!(service::is_corruption_verify_error(&VaultError::Io(
            std::io::Error::new(std::io::ErrorKind::Other, "Unknown frame descriptor")
        )));
        for excluded in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::NotFound,
            std::io::ErrorKind::WouldBlock,
            std::io::ErrorKind::Interrupted,
        ] {
            assert!(
                !service::is_corruption_verify_error(&VaultError::Io(std::io::Error::new(
                    excluded,
                    "transient"
                ))),
                "expected {excluded:?} to NOT be treated as corruption"
            );
        }
        assert!(!service::is_corruption_verify_error(&VaultError::Io(
            std::io::Error::from_raw_os_error(5)
        )));
        assert!(!service::is_corruption_verify_error(&VaultError::BlobMissing {
            hash: "aa".repeat(32),
            path: std::path::PathBuf::from("missing.zst"),
        }));

        let tmp = TempDir::new().unwrap();
        let vault_dir = tmp.path().join("vault");
        let ws_dir = tmp.path().join("ws");
        let helper_vault = tmp.path().join("helper_vault");
        fs::create_dir_all(&ws_dir).unwrap();

        // Produce genuine `.zst` bytes via vault-core without adding zstd as a src-tauri dep
        let helper_cas = CasStore::new(&helper_vault).unwrap();
        let encode_zst = |raw: &[u8]| -> Vec<u8> {
            let info = helper_cas.put_bytes(raw, Some("data.bin")).unwrap();
            assert_eq!(info.compression, CompressionKind::Zstd);
            let (bytes, comp) = helper_cas
                .read_raw_blob_on_disk(&info.blake3_hash)
                .unwrap()
                .unwrap();
            assert_eq!(comp, CompressionKind::Zstd);
            bytes
        };

        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_dir), Some(&ws_dir), None, "desktop")
                .unwrap(),
        );
        let cas = state.cas_snapshot().unwrap();
        let app = http_server::build_router(Arc::clone(&state), None);
        let db_has_blob = |h: &str| -> bool {
            let db = VaultDb::open(&cas.db_path()).unwrap();
            db.get_blob(h).unwrap().is_some()
        };

        // 1) Corrupt invalid-zstd orphan (no SQLite row, not pinned)
        let raw_a = b"corrupt zstd orphan recovery payload A ".repeat(64);
        let hash_a = CasStore::hash_bytes(&raw_a);
        let path_a = cas.blob_path(&hash_a, CompressionKind::Zstd).unwrap();
        fs::create_dir_all(path_a.parent().unwrap()).unwrap();
        fs::write(&path_a, b"not-a-valid-zstd-frame").unwrap();

        // 2) Valid zstd frame that decompresses to wrong bytes (IntegrityMismatch, no SQLite row)
        let raw_b = b"corrupt integrity mismatch orphan payload B ".repeat(64);
        let hash_b = CasStore::hash_bytes(&raw_b);
        let zst_b = encode_zst(&raw_b);
        let wrong_zst_b = encode_zst(&b"wrong-content-for-hash-b ".repeat(32));
        let path_b = cas.blob_path(&hash_b, CompressionKind::Zstd).unwrap();
        fs::create_dir_all(path_b.parent().unwrap()).unwrap();
        fs::write(&path_b, &wrong_zst_b).unwrap();

        // 3) Pinned corrupt orphan (must NEVER be deleted while pinned)
        let raw_pinned = b"pinned corrupt orphan payload ".repeat(64);
        let hash_pinned = CasStore::hash_bytes(&raw_pinned);
        let path_pinned = cas.blob_path(&hash_pinned, CompressionKind::Zstd).unwrap();
        fs::create_dir_all(path_pinned.parent().unwrap()).unwrap();
        fs::write(&path_pinned, b"pinned-bad-zst").unwrap();
        state.pin_cas_hashes([hash_pinned.as_str()]);

        // 4) Valid untracked orphan (must be recovered into SQLite and reported existing)
        let raw_valid = b"valid untracked orphan payload ".repeat(64);
        let hash_valid = CasStore::hash_bytes(&raw_valid);
        let zst_valid = encode_zst(&raw_valid);
        let path_valid = cas.blob_path(&hash_valid, CompressionKind::Zstd).unwrap();
        fs::create_dir_all(path_valid.parent().unwrap()).unwrap();
        fs::write(&path_valid, &zst_valid).unwrap();

        // Run check_blobs
        let resp = state
            .check_blobs(api_types::BlobCheckRequest {
                hashes: vec![
                    hash_a.clone(),
                    hash_b.clone(),
                    hash_pinned.clone(),
                    hash_valid.clone(),
                ],
            })
            .unwrap();

        assert!(resp.missing.contains(&hash_a), "hash_a must be missing");
        assert!(resp.missing.contains(&hash_b), "hash_b must be missing");
        assert!(resp.missing.contains(&hash_pinned), "hash_pinned must be missing");
        assert!(resp.existing.contains(&hash_valid), "hash_valid must be existing");
        assert!(!path_a.exists(), "corrupt orphan zst path_a must be deleted");
        assert!(!path_b.exists(), "integrity-mismatch orphan path_b must be deleted");
        assert!(
            path_pinned.exists(),
            "pinned orphan path_pinned must NOT be deleted while actively pinned"
        );
        assert!(path_valid.exists(), "valid orphan path_valid must remain on disk");
        assert!(!db_has_blob(&hash_a));
        assert!(!db_has_blob(&hash_b));
        assert!(db_has_blob(&hash_valid));

        // Re-upload hash_a via raw HTTP PUT /api/blobs/:hash
        let put_a = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{hash_a}"))
                    .header("x-vault-raw-size", raw_a.len().to_string())
                    .body(Body::from(raw_a.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_a.status(), StatusCode::OK);
        let body_a: Value = serde_json::from_slice(
            &put_a.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(
            body_a["existed"], false,
            "put_a must write fresh blob, not dedup corrupt orphan: {body_a}"
        );
        assert_eq!(body_a["blake3Hash"], hash_a);
        assert_eq!(body_a["rawSize"], raw_a.len() as u64);
        assert_eq!(
            cas.verify_blob(&hash_a, CompressionKind::Zstd).unwrap(),
            raw_a.len() as u64
        );
        assert!(db_has_blob(&hash_a));

        // Re-upload hash_b via precompressed Zstd HTTP PUT /api/blobs/:hash
        let put_b = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/blobs/{hash_b}"))
                    .header("x-vault-codec", "zstd")
                    .header("x-vault-raw-size", raw_b.len().to_string())
                    .body(Body::from(zst_b))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_b.status(), StatusCode::OK);
        let body_b: Value = serde_json::from_slice(
            &put_b.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(
            body_b["existed"], false,
            "put_b must write fresh blob, not dedup corrupt orphan: {body_b}"
        );
        assert_eq!(body_b["blake3Hash"], hash_b);
        assert_eq!(body_b["rawSize"], raw_b.len() as u64);
        assert_eq!(
            cas.verify_blob(&hash_b, CompressionKind::Zstd).unwrap(),
            raw_b.len() as u64
        );
        assert!(db_has_blob(&hash_b));

        // Re-running check_blobs now reports both recovered blobs as existing
        let resp2 = state
            .check_blobs(api_types::BlobCheckRequest {
                hashes: vec![hash_a.clone(), hash_b.clone()],
            })
            .unwrap();
        assert!(resp2.missing.is_empty());
        assert!(resp2.existing.contains(&hash_a));
        assert!(resp2.existing.contains(&hash_b));
    }
}
