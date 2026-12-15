pub mod api_types;
pub mod defaults;
pub mod http_server;
pub mod image_meta;
pub mod python_bridge;
pub mod security;
pub mod service;
pub mod sync_client;
pub mod v2_downloads;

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
    use crate::http_server::serve_http_api;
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
    let http_state = Arc::clone(&state);

    // Spawn embedded Axum HTTP server on a background Tokio thread (serves dev UI, raw files, blobs & MCP)
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to start Tokio runtime for embedded HTTP API");
        rt.block_on(async move {
            if let Err(err) = serve_http_api(http_state, &host, port, None).await {
                tracing::error!("Embedded HTTP API failed: {err}");
            }
        });
    });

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
            tauri_commands::push_version_to_nas,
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
}
