use crate::api_types::{
    BlobCheckRequest, BlobCheckResponse, RestoreVersionHttpRequest, SyncPullRequest,
    SyncPullResponse, SyncPushRequest, SyncPushResponse, SyncTestRequest, SyncTestResponse,
    VersionBundleResponse,
};
use crate::service::{ApiError, AppState};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vault_core::{
    LibraryTree, SyncReceiveVersionPayload, SyncReceiveVersionResult, SyncVersionFilePayload,
};

fn build_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to build HTTP client: {e}")))
}

fn resolve_remote_endpoint(
    state: &AppState,
    url_override: Option<&str>,
    token_override: Option<&str>,
) -> Result<(String, Option<String>), ApiError> {
    let settings = state.get_settings()?;
    let raw_url = url_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.remote_vault_url.trim());
    if raw_url.is_empty() {
        return Err(ApiError::bad_request(
            "未配置 NAS 远程服务地址 (remoteVaultUrl)，请先在设置中填写 NAS 地址。",
        ));
    }
    let base_url = raw_url.trim_end_matches('/').to_string();
    let token = token_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            let saved = settings.remote_api_token.trim();
            if saved.is_empty() {
                None
            } else {
                Some(saved.to_string())
            }
        });
    Ok((base_url, token))
}

fn apply_auth(req: reqwest::RequestBuilder, token: Option<&str>) -> reqwest::RequestBuilder {
    if let Some(tok) = token {
        req.header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"))
    } else {
        req
    }
}

/// Tests connectivity and optional API token auth against a remote NAS vault-server.
pub async fn test_nas_connection(
    state: Arc<AppState>,
    req: SyncTestRequest,
) -> Result<SyncTestResponse, ApiError> {
    let (base_url, token) = match resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            return Ok(SyncTestResponse {
                ok: false,
                latency_ms: 0,
                remote_stats: None,
                error: Some(e.message),
            });
        }
    };

    let client = build_http_client()?;
    let started = Instant::now();

    // 1. Check /api/health
    let health_resp = match client.get(format!("{base_url}/api/health")).send().await {
        Ok(r) => r,
        Err(e) => {
            return Ok(SyncTestResponse {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                remote_stats: None,
                error: Some(format!("无法连接到 NAS ({base_url}): {e}")),
            });
        }
    };
    if !health_resp.status().is_success() {
        return Ok(SyncTestResponse {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            remote_stats: None,
            error: Some(format!(
                "NAS 健康检查失败 (HTTP {})",
                health_resp.status().as_u16()
            )),
        });
    }

    // 2. Call authenticated /api/library to verify API token and fetch NAS vault stats
    let lib_resp = match apply_auth(
        client.get(format!("{base_url}/api/library")),
        token.as_deref(),
    )
    .send()
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return Ok(SyncTestResponse {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                remote_stats: None,
                error: Some(format!("读取 NAS 仓库统计失败: {e}")),
            });
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;

    if !lib_resp.status().is_success() {
        let code = lib_resp.status().as_u16();
        let detail = if code == 401 {
            "API 令牌验证失败 (HTTP 401)，请检查访问令牌。".to_string()
        } else {
            format!("NAS 接口返回错误 (HTTP {code})")
        };
        return Ok(SyncTestResponse {
            ok: false,
            latency_ms,
            remote_stats: None,
            error: Some(detail),
        });
    }

    let remote_stats = lib_resp
        .json::<LibraryTree>()
        .await
        .ok()
        .map(|tree| tree.stats);

    Ok(SyncTestResponse {
        ok: true,
        latency_ms,
        remote_stats,
        error: None,
    })
}

/// Pushes a local version snapshot to a remote NAS vault with Git-style BLAKE3 deduplication:
/// checks which blobs already exist on NAS, uploads ONLY missing blobs, then sends version metadata.
pub async fn push_version_to_nas(
    state: Arc<AppState>,
    req: SyncPushRequest,
) -> Result<SyncPushResponse, ApiError> {
    let (base_url, token) = resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
    )?;

    let version_id = req.version_id.clone();
    let state_for_bundle = Arc::clone(&state);
    let bundle = tokio::task::spawn_blocking(move || state_for_bundle.get_version_bundle(&version_id))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    // Collect unique blob hashes and map each hash -> raw_size
    let mut hash_raw_sizes: HashMap<String, u64> = HashMap::new();
    for f in &bundle.files {
        hash_raw_sizes
            .entry(f.blake3_hash.to_ascii_lowercase())
            .or_insert(f.raw_size);
    }
    let unique_hashes: Vec<String> = hash_raw_sizes.keys().cloned().collect();

    let client = build_http_client()?;

    // Step 1: Ask NAS which blobs it already stores
    let check_resp = apply_auth(
        client
            .post(format!("{base_url}/api/blobs/check"))
            .json(&BlobCheckRequest {
                hashes: unique_hashes,
            }),
        token.as_deref(),
    )
    .send()
    .await
    .map_err(|e| ApiError::internal(format!("NAS blob check failed: {e}")))?;

    if !check_resp.status().is_success() {
        let code = check_resp.status().as_u16();
        let text = check_resp.text().await.unwrap_or_default();
        return Err(ApiError::internal(format!(
            "NAS /api/blobs/check failed (HTTP {code}): {text}"
        )));
    }

    let check_body: BlobCheckResponse = check_resp
        .json()
        .await
        .map_err(|e| ApiError::internal(format!("Invalid /api/blobs/check response: {e}")))?;

    let existing_set: HashSet<String> = check_body
        .existing
        .iter()
        .map(|h| h.to_ascii_lowercase())
        .collect();
    let mut skipped_blobs: u64 = 0;
    let mut saved_bytes: u64 = 0;
    for h in &existing_set {
        skipped_blobs += 1;
        if let Some(sz) = hash_raw_sizes.get(h) {
            saved_bytes += *sz;
        }
    }

    // Step 2: Upload ONLY missing blobs
    let mut uploaded_blobs: u64 = 0;
    let mut uploaded_bytes: u64 = 0;

    for missing_hash in check_body.missing {
        let h = missing_hash.to_ascii_lowercase();
        let st = Arc::clone(&state);
        let h_clone = h.clone();
        let raw_bytes = tokio::task::spawn_blocking(move || st.read_blob_bytes(&h_clone))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;
        let byte_len = raw_bytes.len() as u64;

        let put_resp = apply_auth(
            client
                .put(format!("{base_url}/api/blobs/{h}"))
                .header("Content-Type", "application/octet-stream")
                .body(raw_bytes),
            token.as_deref(),
        )
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("Failed uploading blob {h} to NAS: {e}")))?;

        if !put_resp.status().is_success() {
            let code = put_resp.status().as_u16();
            let text = put_resp.text().await.unwrap_or_default();
            return Err(ApiError::internal(format!(
                "NAS PUT /api/blobs/{h} failed (HTTP {code}): {text}"
            )));
        }

        uploaded_blobs += 1;
        uploaded_bytes += byte_len;
    }

    // Step 3: Commit version manifest idempotently on NAS
    let payload = SyncReceiveVersionPayload {
        character_name: bundle.character.name,
        character_notes: bundle.character.notes,
        skin_name: bundle.skin.name,
        skin_description: bundle.skin.description,
        variant_name: bundle.variant.name,
        variant_work_dir: bundle.variant.work_dir,
        variant_tags: bundle.variant.tags,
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
            .iter()
            .map(|f| SyncVersionFilePayload {
                rel_path: f.rel_path.clone(),
                abs_source_path: f.abs_source_path.clone(),
                role: f.role,
                blake3_hash: f.blake3_hash.clone(),
                raw_size: f.raw_size,
                mtime: f.mtime,
            })
            .collect(),
    };

    let recv_resp = apply_auth(
        client
            .post(format!("{base_url}/api/sync/receive-version"))
            .json(&payload),
        token.as_deref(),
    )
    .send()
    .await
    .map_err(|e| ApiError::internal(format!("NAS receive-version failed: {e}")))?;

    if !recv_resp.status().is_success() {
        let code = recv_resp.status().as_u16();
        let text = recv_resp.text().await.unwrap_or_default();
        return Err(ApiError::internal(format!(
            "NAS POST /api/sync/receive-version failed (HTTP {code}): {text}"
        )));
    }

    let _res: SyncReceiveVersionResult = recv_resp
        .json()
        .await
        .map_err(|e| ApiError::internal(format!("Invalid receive-version response: {e}")))?;

    Ok(SyncPushResponse {
        version_id: bundle.version.id,
        total_files: bundle.files.len() as u64,
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
        saved_bytes,
    })
}

/// Pulls a version from a remote NAS vault into local CAS (downloading only missing blobs)
/// and optionally restores it to `targetDir` with automatic safety backup.
pub async fn pull_version_from_nas(
    state: Arc<AppState>,
    req: SyncPullRequest,
) -> Result<SyncPullResponse, ApiError> {
    let (base_url, token) = resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
    )?;

    let client = build_http_client()?;

    // Step 1: Fetch full version bundle from NAS
    let bundle_resp = apply_auth(
        client.get(format!("{base_url}/api/versions/{}", req.remote_version_id)),
        token.as_deref(),
    )
    .send()
    .await
    .map_err(|e| ApiError::internal(format!("Failed fetching remote version from NAS: {e}")))?;

    if !bundle_resp.status().is_success() {
        let code = bundle_resp.status().as_u16();
        let text = bundle_resp.text().await.unwrap_or_default();
        return Err(ApiError::internal(format!(
            "NAS GET /api/versions/{} failed (HTTP {code}): {text}",
            req.remote_version_id
        )));
    }

    let bundle: VersionBundleResponse = bundle_resp
        .json()
        .await
        .map_err(|e| ApiError::internal(format!("Invalid version bundle from NAS: {e}")))?;

    // Step 2: Check which blobs are already present locally
    let unique_hashes: Vec<String> = bundle
        .files
        .iter()
        .map(|f| f.blake3_hash.to_ascii_lowercase())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let st_check = Arc::clone(&state);
    let local_check = tokio::task::spawn_blocking(move || {
        st_check.check_blobs(BlobCheckRequest {
            hashes: unique_hashes,
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    let skipped_blobs = local_check.existing.len() as u64;
    let mut downloaded_blobs: u64 = 0;

    // Step 3: Download ONLY missing blobs and verify BLAKE3 integrity locally
    for missing_hash in local_check.missing {
        let blob_resp = apply_auth(
            client.get(format!("{base_url}/api/blobs/{missing_hash}")),
            token.as_deref(),
        )
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("Failed downloading blob {missing_hash}: {e}")))?;

        if !blob_resp.status().is_success() {
            let code = blob_resp.status().as_u16();
            return Err(ApiError::internal(format!(
                "NAS GET /api/blobs/{missing_hash} failed (HTTP {code})"
            )));
        }

        let bytes = blob_resp
            .bytes()
            .await
            .map_err(|e| ApiError::internal(format!("Failed reading blob {missing_hash}: {e}")))?;

        let st_put = Arc::clone(&state);
        let h_put = missing_hash.clone();
        tokio::task::spawn_blocking(move || st_put.put_verified_blob(&h_put, &bytes))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;

        downloaded_blobs += 1;
    }

    // Step 4: Record synced version idempotently in local SQLite DB
    let payload = SyncReceiveVersionPayload {
        character_name: bundle.character.name,
        character_notes: bundle.character.notes,
        skin_name: bundle.skin.name,
        skin_description: bundle.skin.description,
        variant_name: bundle.variant.name,
        variant_work_dir: req
            .target_dir
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(bundle.variant.work_dir),
        variant_tags: bundle.variant.tags,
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
            .map(|f| SyncVersionFilePayload {
                rel_path: f.rel_path,
                abs_source_path: f.abs_source_path,
                role: f.role,
                blake3_hash: f.blake3_hash,
                raw_size: f.raw_size,
                mtime: f.mtime,
            })
            .collect(),
    };

    let st_recv = Arc::clone(&state);
    let recv_res = tokio::task::spawn_blocking(move || st_recv.receive_synced_version(payload))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    // Step 5: Optionally restore files to `targetDir` with safety backup
    let mut restored_files: u64 = 0;
    let mut restored_dir: Option<String> = None;
    let mut safety_backup_version_id: Option<String> = None;

    if let Some(target_dir) = req.target_dir.filter(|s| !s.trim().is_empty()) {
        let st_rest = Arc::clone(&state);
        let vid = recv_res.version_id.clone();
        let backup = req.create_safety_backup;
        let report = tokio::task::spawn_blocking(move || {
            st_rest.restore_version(
                &vid,
                RestoreVersionHttpRequest {
                    create_safety_backup: Some(backup),
                    target_dir: Some(target_dir),
                    backup_message: Some("从 NAS 拉取版本前的自动安全备份".to_string()),
                },
            )
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
        restored_files = report.restored_files;
        restored_dir = Some(report.target_dir);
        safety_backup_version_id = report.safety_backup_version_id;
    }

    Ok(SyncPullResponse {
        version_id: recv_res.version_id,
        variant_id: recv_res.variant_id,
        downloaded_blobs,
        skipped_blobs,
        restored_files,
        target_dir: restored_dir,
        safety_backup_version_id,
    })
}
