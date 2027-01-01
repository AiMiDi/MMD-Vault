use crate::api_types::{
    BlobCheckRequest, BlobCheckResponse, BlobPreviewGlbDto, RestoreVersionHttpRequest,
    StartAsyncPushResponse, SyncPullRequest, SyncPullResponse, SyncPushRequest, SyncPushResponse,
    SyncTestRequest, SyncTestResponse, VersionBundleResponse,
};
use crate::service::{ApiError, AppState};
use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use vault_core::{
    CompressionKind, FileRole, LibraryTree, SyncReceiveVersionPayload, SyncReceiveVersionResult,
    SyncVersionFilePayload,
};
use zip::{ZipArchive, ZipWriter};

const MAX_CONCURRENT_UPLOADS: usize = 4;
const SMALL_BLOB_PACK_THRESHOLD: u64 = 4 * 1024 * 1024;
const SMALL_BLOB_PACK_MIN_COUNT: usize = 3;
const SMALL_BLOB_PACK_BATCH_MAX_BYTES: u64 = 32 * 1024 * 1024;
const SMALL_BLOB_PACK_BATCH_MAX_FILES: usize = 1024;
const SMALL_BLOB_DL_BATCH_MAX_HASHES: usize = 1024;
const SMALL_BLOB_DL_MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;
const SMALL_BLOB_DL_MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const SMALL_BLOB_DL_MAX_TOTAL_EXTRACTED_BYTES: u64 = 64 * 1024 * 1024;

struct SyncTempFileGuard(std::path::PathBuf);

impl Drop for SyncTempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn wait_for_job_cancel(state: Arc<AppState>, job_id: Option<String>) {
    let Some(jid) = job_id else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if state.is_job_cancelled(&jid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Packs and uploads small whole blobs (`<= 4 MiB`, when count >= 3) as bounded Deflated ZIP
/// batches to `POST /api/blobs/upload-bundle` (note: `reqwest/stream` is absent in locked
/// `Cargo.toml`, so batches stay `<= 32 MiB` raw and `.send()` races cancellation via `select!`).
/// Returns `(remaining_single_items, cancelled)`.
#[allow(clippy::too_many_arguments)]
async fn upload_small_blob_batches(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    items: Vec<UploadWorkItem>,
    est_blob_wire: &HashMap<String, u64>,
    job_id: Option<&str>,
    upload_started: Instant,
    telemetry: &mut PushTelemetry,
    mut placeholder_ctx: Option<&mut PlaceholderProgressCtx>,
    transfer_task_id: Option<&str>,
) -> Result<(Vec<UploadWorkItem>, bool), ApiError> {
    let mut small_blobs: Vec<UploadWorkItem> = Vec::new();
    let mut single_items: Vec<UploadWorkItem> = Vec::new();

    for item in items {
        match &item {
            UploadWorkItem::Blob { raw_size, .. }
                if *raw_size > 0 && *raw_size <= SMALL_BLOB_PACK_THRESHOLD =>
            {
                small_blobs.push(item);
            }
            _ => single_items.push(item),
        }
    }

    if small_blobs.len() < SMALL_BLOB_PACK_MIN_COUNT {
        single_items.extend(small_blobs);
        return Ok((single_items, false));
    }

    let mut batches: Vec<Vec<UploadWorkItem>> = Vec::new();
    let mut cur_batch: Vec<UploadWorkItem> = Vec::new();
    let mut cur_bytes: u64 = 0;
    for item in small_blobs {
        let sz = match &item {
            UploadWorkItem::Blob { raw_size, .. } => *raw_size,
            UploadWorkItem::Chunk { raw_size, .. } => *raw_size,
        };
        if !cur_batch.is_empty()
            && (cur_batch.len() >= SMALL_BLOB_PACK_BATCH_MAX_FILES
                || cur_bytes.saturating_add(sz) > SMALL_BLOB_PACK_BATCH_MAX_BYTES)
        {
            batches.push(std::mem::take(&mut cur_batch));
            cur_bytes = 0;
        }
        cur_bytes = cur_bytes.saturating_add(sz);
        cur_batch.push(item);
    }
    if !cur_batch.is_empty() {
        batches.push(cur_batch);
    }

    let mut batch_iter = batches.into_iter();
    while let Some(batch) = batch_iter.next() {
        if let Some(jid) = job_id {
            if state.is_job_cancelled(jid) {
                return Ok((Vec::new(), true));
            }
        }

        let batch_count = batch.len() as u64;
        let batch_raw_bytes: u64 = batch
            .iter()
            .map(|it| match it {
                UploadWorkItem::Blob { raw_size, .. } => *raw_size,
                UploadWorkItem::Chunk { raw_size, .. } => *raw_size,
            })
            .sum();
        let batch_est_wire: u64 = batch
            .iter()
            .map(|it| match it {
                UploadWorkItem::Blob { hash, raw_size, .. } => {
                    est_blob_wire.get(hash).copied().unwrap_or(*raw_size)
                }
                UploadWorkItem::Chunk { raw_size, .. } => *raw_size,
            })
            .sum();
        let batch_entries: Vec<(String, String)> = batch
            .iter()
            .filter_map(|it| match it {
                UploadWorkItem::Blob { hash, label, .. } => Some((hash.clone(), label.clone())),
                UploadWorkItem::Chunk { .. } => None,
            })
            .collect();

        let st_pack = Arc::clone(state);
        let jid_pack = job_id.map(ToOwned::to_owned);
        let pack_res =
            tokio::task::spawn_blocking(move || -> Result<Option<(Vec<u8>, bool)>, ApiError> {
                let _io_read = st_pack.acquire_storage_read()?;
                let cas = st_pack.cas_snapshot()?;
                let staging_dir = cas.staging_dir();
                std::fs::create_dir_all(&staging_dir)
                    .map_err(|e| ApiError::internal(format!("Create staging dir failed: {e}")))?;
                let tmp_zip = staging_dir.join(format!(
                    ".tmp-push-blob-bundle-{}.zip",
                    uuid::Uuid::new_v4()
                ));
                let _guard = SyncTempFileGuard(tmp_zip.clone());

                let out_file = std::fs::File::create(&tmp_zip).map_err(|e| {
                    ApiError::internal(format!("Create push blob bundle temp zip failed: {e}"))
                })?;
                let mut zip = ZipWriter::new(BufWriter::with_capacity(128 * 1024, out_file));
                let mut has_zstd_entry = false;

                for (hash, _label) in &batch_entries {
                    if let Some(ref jid) = jid_pack {
                        if st_pack.is_job_cancelled(jid) {
                            return Ok(None);
                        }
                    }
                    let handle = st_pack.open_blob_handle(hash)?;
                    let emitted_zstd = crate::http_server::write_blob_handle_to_zip(
                        &mut zip, &cas, hash, &handle, true,
                    )?;
                    has_zstd_entry |= emitted_zstd;
                }

                let mut writer = zip.finish().map_err(|e| {
                    ApiError::internal(format!("Push blob bundle ZIP finish failed: {e}"))
                })?;
                writer.flush().map_err(|e| {
                    ApiError::internal(format!("Push blob bundle ZIP flush failed: {e}"))
                })?;
                drop(writer);

                let bytes = std::fs::read(&tmp_zip).map_err(|e| {
                    ApiError::internal(format!("Read push blob bundle temp zip failed: {e}"))
                })?;
                Ok(Some((bytes, has_zstd_entry)))
            })
            .await
            .map_err(|e| ApiError::internal(format!("Push blob bundle pack join error: {e}")))??;

        let Some((zip_bytes, has_zstd_entry)) = pack_res else {
            return Ok((Vec::new(), true));
        };

        let zip_len = zip_bytes.len() as u64;
        if let Some(tid) = transfer_task_id {
            state.transfers.adjust_task_total_bytes(
                tid,
                crate::transfer_telemetry::wire_size_delta(zip_len, batch_est_wire),
            );
        }

        let (req_builder, sent_wire) = crate::transfer_telemetry::with_counting_upload_body_tracked(
            apply_auth(
                client
                    .post(format!("{base_url}/api/blobs/upload-bundle"))
                    .header("Content-Type", "application/zip"),
                auth,
            ),
            zip_bytes,
            Arc::clone(&state.transfers),
            transfer_task_id.map(ToOwned::to_owned),
        );
        let send_fut = req_builder.send();

        let resp_res = tokio::select! {
            r = send_fut => r,
            _ = wait_for_job_cancel(Arc::clone(state), job_id.map(ToOwned::to_owned)) => {
                return Ok((Vec::new(), true));
            }
        };

        let resp = resp_res.map_err(|e| {
            ApiError::internal(format!("Failed uploading blob bundle to NAS: {e}"))
        })?;
        let status = resp.status();
        let code = status.as_u16();
        if matches!(code, 404 | 405 | 501) {
            // Older NAS without /api/blobs/upload-bundle: seamlessly fall back to concurrent PUT.
            drop(resp);
            if let Some(tid) = transfer_task_id {
                let actual_sent = sent_wire.load(std::sync::atomic::Ordering::Relaxed);
                state.transfers.adjust_task_total_bytes(
                    tid,
                    crate::transfer_telemetry::wire_size_delta(
                        batch_est_wire.saturating_add(actual_sent),
                        zip_len,
                    ),
                );
            }
            single_items.extend(batch);
            for rest in batch_iter {
                single_items.extend(rest);
            }
            return Ok((single_items, false));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            // Graceful fallback if an older NAS rejects `.zst` bundle entry names with HTTP 400.
            let is_legacy_zst_reject = has_zstd_entry
                && code == 400
                && text.contains(".zst")
                && (text.contains("Invalid blake3 hash entry name")
                    || text.contains("Invalid blob hash entry name"));
            if is_legacy_zst_reject {
                if let Some(tid) = transfer_task_id {
                    let actual_sent = sent_wire.load(std::sync::atomic::Ordering::Relaxed);
                    state.transfers.adjust_task_total_bytes(
                        tid,
                        crate::transfer_telemetry::wire_size_delta(
                            batch_est_wire.saturating_add(actual_sent),
                            zip_len,
                        ),
                    );
                }
                single_items.extend(batch);
                for rest in batch_iter {
                    single_items.extend(rest);
                }
                return Ok((single_items, false));
            }
            return Err(ApiError::internal(format!(
                "NAS POST /api/blobs/upload-bundle failed (HTTP {code}): {text}"
            )));
        }

        telemetry.uploaded_items += batch_count;
        telemetry.uploaded_bytes += batch_raw_bytes;
        telemetry.wire_uploaded_bytes = telemetry.wire_uploaded_bytes.saturating_add(zip_len);
        telemetry.current_item = format!("批量上传 {batch_count} 个小文件");
        telemetry.speed_bytes_per_sec = live_upload_speed_bps(
            state,
            transfer_task_id,
            telemetry.wire_uploaded_bytes,
            upload_started,
        );
        if let Some(tid) = transfer_task_id {
            let item_prog = if telemetry.total_items > 0 {
                (telemetry.uploaded_items as f64 / telemetry.total_items as f64).min(1.0)
            } else {
                1.0
            };
            state.transfers.update_task(
                tid,
                Some("uploading"),
                Some(&format!(
                    "已打包上传 {}/{} 项 · {}",
                    telemetry.uploaded_items, telemetry.total_items, telemetry.current_item
                )),
                Some(0.08 + 0.84 * item_prog),
                None,
                None,
                Some(telemetry.uploaded_items),
                Some(Some(telemetry.total_items)),
            );
        }
        let frac = if telemetry.total_items > 0 {
            telemetry.uploaded_items as f64 / telemetry.total_items as f64
        } else {
            1.0
        };
        let msg = format!(
            "批量上传中 {}/{} 项 · {:.1} MB/s",
            telemetry.uploaded_items,
            telemetry.total_items,
            telemetry.speed_bytes_per_sec as f64 / (1024.0 * 1024.0)
        );
        report_push_progress(
            state,
            job_id,
            0.08 + 0.84 * frac,
            "uploading",
            msg,
            telemetry,
        )
        .await;

        if let Some(ref mut pctx) = placeholder_ctx {
            let is_last = telemetry.uploaded_items >= telemetry.total_items;
            if is_last || pctx.last_report.elapsed() >= Duration::from_secs(2) {
                pctx.last_report = Instant::now();
                let approx_files = if telemetry.total_items > 0 {
                    ((telemetry.uploaded_items as f64 / telemetry.total_items as f64)
                        * pctx.total_files as f64)
                        .round() as u64
                } else {
                    pctx.total_files
                };
                let approx_bytes = telemetry
                    .uploaded_bytes
                    .saturating_add(telemetry.saved_bytes)
                    .min(pctx.total_bytes);
                let _ = apply_auth(
                    client
                        .post(format!(
                            "{base_url}/api/v2/sync/placeholder/{}/progress",
                            pctx.commit_id
                        ))
                        .timeout(Duration::from_secs(8))
                        .json(&serde_json::json!({
                            "uploadedFiles": approx_files.min(pctx.total_files),
                            "uploadedBytes": approx_bytes,
                            "statusNote": telemetry.current_item,
                        })),
                    auth,
                )
                .send()
                .await;
            }
        }
    }

    Ok((single_items, false))
}

/// Fetches small missing whole blobs (`<= 4 MiB`, when count >= 3) in Deflated ZIP batches via
/// `POST /api/blobs/download-bundle`, enforcing strict zip-bomb bounds and fail-closed BLAKE3
/// verification. Returns `(downloaded_count, downloaded_bytes, remaining_single_hashes)`.
async fn download_blob_bundles_into_cas(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    missing_blobs: Vec<(String, u64)>,
    transfer_task_id: Option<&str>,
) -> Result<(u64, u64, Vec<String>), ApiError> {
    let mut dedup: HashMap<String, u64> = HashMap::new();
    for (hash, sz) in missing_blobs {
        let h = hash.trim().to_ascii_lowercase();
        if !crate::v2_preview3d::is_valid_blake3_hex(&h) {
            continue;
        }
        dedup
            .entry(h)
            .and_modify(|cur| {
                if sz > *cur {
                    *cur = sz;
                }
            })
            .or_insert(sz);
    }

    let mut small_candidates: Vec<(String, u64)> = Vec::new();
    let mut remaining_single: Vec<String> = Vec::new();
    for (h, sz) in dedup {
        if sz > 0 && sz <= SMALL_BLOB_PACK_THRESHOLD {
            small_candidates.push((h, sz));
        } else {
            remaining_single.push(h);
        }
    }

    if small_candidates.len() < SMALL_BLOB_PACK_MIN_COUNT {
        remaining_single.extend(small_candidates.into_iter().map(|(h, _)| h));
        return Ok((0, 0, remaining_single));
    }

    small_candidates.sort_by(|a, b| a.0.cmp(&b.0));
    let mut batches: Vec<Vec<(String, u64)>> = Vec::new();
    let mut cur_batch: Vec<(String, u64)> = Vec::new();
    let mut cur_bytes: u64 = 0;
    for (h, sz) in small_candidates {
        if !cur_batch.is_empty()
            && (cur_batch.len() >= SMALL_BLOB_DL_BATCH_MAX_HASHES
                || cur_bytes.saturating_add(sz) > SMALL_BLOB_PACK_BATCH_MAX_BYTES)
        {
            batches.push(std::mem::take(&mut cur_batch));
            cur_bytes = 0;
        }
        cur_bytes = cur_bytes.saturating_add(sz);
        cur_batch.push((h, sz));
    }
    if !cur_batch.is_empty() {
        batches.push(cur_batch);
    }

    let staging_dir = {
        let st = Arc::clone(state);
        tokio::task::spawn_blocking(move || Ok::<_, ApiError>(st.cas_snapshot()?.staging_dir()))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??
    };

    let mut downloaded_count: u64 = 0;
    let mut downloaded_bytes: u64 = 0;
    let mut batch_iter = batches.into_iter();
    while let Some(batch) = batch_iter.next() {
        let size_map: HashMap<String, u64> = batch.iter().cloned().collect();
        let req_hashes: Vec<String> = batch.iter().map(|(h, _)| h.clone()).collect();
        let mut resp = match apply_auth(
            client
                .post(format!("{base_url}/api/blobs/download-bundle"))
                .header(crate::http_server::ACCEPT_ZSTD_BUNDLE_HEADER, "1")
                .json(&serde_json::json!({ "hashes": req_hashes, "acceptZstdEntries": true })),
            auth,
        )
        .send()
        .await
        {
            Ok(r) => r,
            Err(_) => {
                remaining_single.extend(batch.into_iter().map(|(h, _)| h));
                for rest in batch_iter {
                    remaining_single.extend(rest.into_iter().map(|(h, _)| h));
                }
                break;
            }
        };

        let code = resp.status().as_u16();
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if matches!(code, 404 | 405 | 501)
            || !resp.status().is_success()
            || ct.to_ascii_lowercase().contains("text/html")
            || is_cf_access_url(resp.url().as_str())
        {
            remaining_single.extend(batch.into_iter().map(|(h, _)| h));
            for rest in batch_iter {
                remaining_single.extend(rest.into_iter().map(|(h, _)| h));
            }
            break;
        }

        if std::fs::create_dir_all(&staging_dir).is_err() {
            remaining_single.extend(batch.into_iter().map(|(h, _)| h));
            continue;
        }
        let tmp_zip = staging_dir.join(format!(
            ".tmp-dl-blob-bundle-{}.zip",
            uuid::Uuid::new_v4()
        ));
        let tmp_guard = SyncTempFileGuard(tmp_zip.clone());
        let mut zip_writer = match std::fs::File::create(&tmp_zip) {
            Ok(f) => BufWriter::with_capacity(128 * 1024, f),
            Err(_) => {
                remaining_single.extend(batch.into_iter().map(|(h, _)| h));
                continue;
            }
        };
        let mut zip_len: u64 = 0;
        let mut stream_ok = true;
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    zip_len = zip_len.saturating_add(chunk.len() as u64);
                    if zip_len > SMALL_BLOB_DL_MAX_ZIP_BYTES {
                        stream_ok = false;
                        break;
                    }
                    if let Some(tid) = transfer_task_id {
                        state
                            .transfers
                            .record_task_download_bytes(tid, chunk.len() as u64);
                    } else {
                        state.transfers.record_download_bytes(chunk.len() as u64);
                    }
                    if zip_writer.write_all(&chunk).is_err() {
                        stream_ok = false;
                        break;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    stream_ok = false;
                    break;
                }
            }
        }
        if !stream_ok || zip_writer.flush().is_err() {
            drop(zip_writer);
            drop(tmp_guard);
            remaining_single.extend(batch.into_iter().map(|(h, _)| h));
            continue;
        }
        drop(zip_writer);

        let st_ext = Arc::clone(state);
        let zip_path_ext = tmp_zip.clone();
        let stg_ext = staging_dir.clone();
        let expected_set: HashSet<String> = req_hashes.iter().cloned().collect();
        let expected_sizes = size_map.clone();
        let (verified, omitted) = tokio::task::spawn_blocking(move || {
            extract_verified_blob_bundle_zip(
                &st_ext,
                &zip_path_ext,
                &stg_ext,
                expected_set,
                &expected_sizes,
            )
        })
        .await
        .map_err(|e| ApiError::internal(format!("Blob bundle extract join error: {e}")))??;
        drop(tmp_guard);

        for h in verified {
            downloaded_count += 1;
            downloaded_bytes = downloaded_bytes.saturating_add(size_map.get(&h).copied().unwrap_or(0));
        }
        remaining_single.extend(omitted);
    }

    Ok((downloaded_count, downloaded_bytes, remaining_single))
}

fn extract_verified_blob_bundle_zip(
    state: &AppState,
    zip_path: &std::path::Path,
    staging_dir: &std::path::Path,
    mut expected_set: HashSet<String>,
    expected_sizes: &HashMap<String, u64>,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let file = std::fs::File::open(zip_path)
        .map_err(|e| ApiError::internal(format!("Open downloaded blob bundle failed: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| ApiError::internal(format!("Parse downloaded blob bundle ZIP failed: {e}")))?;

    let mut verified: Vec<String> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    let mut total_extracted: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];

    for idx in 0..archive.len() {
        if expected_set.is_empty() {
            break;
        }
        let remaining = SMALL_BLOB_DL_MAX_TOTAL_EXTRACTED_BYTES.saturating_sub(total_extracted);
        if remaining == 0 {
            break;
        }
        let entry = match archive.by_index(idx) {
            Ok(e) => e,
            Err(_) => continue,
        };
        if entry.is_dir() {
            continue;
        }
        let Some((name, is_zstd)) =
            crate::http_server::parse_bundle_entry_hash(entry.name(), false)
        else {
            continue;
        };
        if !expected_set.remove(&name) {
            continue;
        }
        let expected_raw_size = expected_sizes.get(&name).copied().filter(|&sz| sz > 0);

        let entry_cap = remaining.min(SMALL_BLOB_DL_MAX_ENTRY_BYTES);
        let read_limit = entry_cap.saturating_add(1);
        let part_path =
            staging_dir.join(format!(".tmp-dl-unpack-{}.part", uuid::Uuid::new_v4()));
        let part_guard = SyncTempFileGuard(part_path.clone());
        let mut part_file = BufWriter::with_capacity(
            64 * 1024,
            std::fs::File::create(&part_path)
                .map_err(|e| ApiError::internal(format!("Create blob unpack temp file failed: {e}")))?,
        );

        let mut limited = entry.take(read_limit);
        let mut entry_bytes: u64 = 0;
        let mut oversize = false;
        loop {
            let n = limited.read(&mut buf).map_err(|e| {
                ApiError::internal(format!("Decompress blob bundle entry '{name}' failed: {e}"))
            })?;
            if n == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(n as u64);
            total_extracted = total_extracted.saturating_add(n as u64);
            if entry_bytes > entry_cap || total_extracted > SMALL_BLOB_DL_MAX_TOTAL_EXTRACTED_BYTES {
                oversize = true;
                break;
            }
            part_file
                .write_all(&buf[..n])
                .map_err(|e| ApiError::internal(format!("Write blob unpack temp file failed: {e}")))?;
        }
        part_file
            .flush()
            .map_err(|e| ApiError::internal(format!("Flush blob unpack temp file failed: {e}")))?;
        drop(part_file);

        if oversize {
            // Track in separate `omitted` vec so `expected_set` shrinks monotonically (no re-read of duplicates).
            omitted.push(name);
            drop(part_guard);
            if total_extracted >= SMALL_BLOB_DL_MAX_TOTAL_EXTRACTED_BYTES {
                break;
            }
            continue;
        }

        // Fail-closed BLAKE3 verification before committing into local CAS.
        state.put_verified_blob_file_with_codec(&name, &part_path, is_zstd, expected_raw_size)?;
        drop(part_guard);
        verified.push(name);
    }

    omitted.extend(expected_set);
    omitted.sort();
    Ok((verified, omitted))
}

/// Redirect policy that follows up to 5 same-origin redirects and stops on cross-origin
/// or Cloudflare Access redirects so custom auth headers and session cookies never leak.
pub(crate) fn same_origin_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.stop();
        }
        let next_url = attempt.url().as_str();
        if is_cf_access_url(next_url) {
            return attempt.stop();
        }
        let Some(prev) = attempt.previous().last() else {
            return attempt.stop();
        };
        let prev_origin = crate::v2_mirror::normalize_origin_key(prev.as_str());
        let next_origin = crate::v2_mirror::normalize_origin_key(next_url);
        if prev_origin.is_some() && prev_origin == next_origin {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

fn build_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .redirect(same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| ApiError::internal(format!("Failed to build HTTP client: {e}")))
}

/// Shared authentication headers for remote NAS vault-server requests (including optional
/// Cloudflare Access Service Token headers and desktop per-origin `mv_session` cookie).
#[derive(Debug, Clone, Default)]
pub struct RemoteAuthHeaders {
    pub api_token: Option<String>,
    pub cf_access_client_id: Option<String>,
    pub cf_access_client_secret: Option<String>,
    pub session_cookie: Option<String>,
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn clean_secret_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("****"))
        .map(ToOwned::to_owned)
}

impl RemoteAuthHeaders {
    pub fn with_token_only(api_token: Option<&str>) -> Self {
        Self {
            api_token: clean_opt(api_token),
            cf_access_client_id: None,
            cf_access_client_secret: None,
            session_cookie: None,
        }
    }

    pub fn with_session_for_url(mut self, state: &AppState, target_url: &str) -> Self {
        self.session_cookie = state.get_remote_session_cookie(target_url);
        self
    }

    pub fn from_settings(
        settings: &vault_core::AppSettings,
        api_token_override: Option<&str>,
        cf_id_override: Option<&str>,
        cf_secret_override: Option<&str>,
    ) -> Self {
        let api_token = clean_opt(api_token_override)
            .or_else(|| clean_opt(Some(&settings.remote_api_token)));
        let cf_access_client_id = clean_opt(cf_id_override).or_else(|| {
            settings
                .extra
                .get("cfAccessClientId")
                .and_then(|s| clean_opt(Some(s)))
        });
        let cf_access_client_secret = clean_secret_opt(cf_secret_override).or_else(|| {
            settings
                .extra
                .get("cfAccessClientSecret")
                .and_then(|s| clean_secret_opt(Some(s)))
        });
        Self {
            api_token,
            cf_access_client_id,
            cf_access_client_secret,
            session_cookie: None,
        }
    }

    pub fn from_state_with_overrides(
        state: &AppState,
        api_token_override: Option<&str>,
        cf_id_override: Option<&str>,
        cf_secret_override: Option<&str>,
    ) -> Result<Self, ApiError> {
        let settings = state.get_settings()?;
        let (_, mirror_token, mirror_cf_id, mirror_cf_secret) =
            crate::v2_mirror::load_mirror_remote_auth(state);
        let api_token = clean_opt(api_token_override)
            .or_else(|| clean_opt(Some(&settings.remote_api_token)))
            .or(mirror_token);
        let cf_access_client_id = clean_opt(cf_id_override)
            .or_else(|| {
                settings
                    .extra
                    .get("cfAccessClientId")
                    .and_then(|s| clean_opt(Some(s)))
            })
            .or(mirror_cf_id);
        let cf_access_client_secret = clean_secret_opt(cf_secret_override)
            .or_else(|| {
                settings
                    .extra
                    .get("cfAccessClientSecret")
                    .and_then(|s| clean_secret_opt(Some(s)))
            })
            .or(mirror_cf_secret);
        Ok(Self {
            api_token,
            cf_access_client_id,
            cf_access_client_secret,
            session_cookie: None,
        })
    }
}

pub fn apply_remote_auth(
    mut req: reqwest::RequestBuilder,
    auth: &RemoteAuthHeaders,
) -> reqwest::RequestBuilder {
    if let Some(tok) = auth
        .api_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        req = req
            .header("X-Vault-Token", tok)
            .header("Authorization", format!("Bearer {tok}"));
    }
    if let Some(id) = auth
        .cf_access_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        req = req.header("CF-Access-Client-Id", id);
    }
    if let Some(secret) = auth
        .cf_access_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        req = req.header("CF-Access-Client-Secret", secret);
    }
    if let Some(cookie) = auth
        .session_cookie
        .as_deref()
        .map(str::trim)
        .filter(|s| crate::defaults::is_valid_session_cookie_value(s))
    {
        req = req.header(reqwest::header::COOKIE, format!("mv_session={cookie}"));
    }
    req
}

fn resolve_remote_endpoint(
    state: &AppState,
    url_override: Option<&str>,
    token_override: Option<&str>,
    cf_id_override: Option<&str>,
    cf_secret_override: Option<&str>,
) -> Result<(String, RemoteAuthHeaders), ApiError> {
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
    let (_, _, mirror_cf_id, mirror_cf_secret) =
        crate::v2_mirror::load_mirror_remote_auth(state);
    let mut auth = RemoteAuthHeaders::from_settings(
        &settings,
        token_override,
        cf_id_override,
        cf_secret_override,
    )
    .with_session_for_url(state, &base_url);
    if auth.cf_access_client_id.is_none() {
        auth.cf_access_client_id = mirror_cf_id;
    }
    if auth.cf_access_client_secret.is_none() {
        auth.cf_access_client_secret = mirror_cf_secret;
    }
    Ok((base_url, auth))
}

fn apply_auth(req: reqwest::RequestBuilder, auth: &RemoteAuthHeaders) -> reqwest::RequestBuilder {
    apply_remote_auth(req, auth)
}

/// Truncates arbitrary bytes to a safe byte boundary before UTF-8 lossy decoding,
/// avoiding decoding multi-megabyte binary payloads just to inspect a short preview.
pub(crate) fn preview_utf8(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    String::from_utf8_lossy(slice).into_owned()
}

/// Returns true when a URL belongs to Cloudflare Access login/intercept infrastructure.
pub(crate) fn is_cf_access_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("cloudflareaccess.com")
        || lower.contains("/cdn-cgi/access/login")
        || lower.contains("/cdn-cgi/access/")
}

/// Detects when an upstream HTTP response was intercepted by Cloudflare Access
/// (redirected to `*.cloudflareaccess.com` / `/cdn-cgi/access/login`, or returned
/// an HTML login page where a JSON API response was expected).
pub fn detect_cloudflare_access_block(
    status: u16,
    content_type: &str,
    final_url: &str,
    body_preview: &str,
) -> Option<String> {
    let ct = content_type.to_ascii_lowercase();
    let body = body_preview.to_ascii_lowercase();
    let trimmed_body = body.trim_start();

    let url_is_cf_access = is_cf_access_url(final_url);

    let looks_like_html = ct.contains("text/html")
        || ct.contains("application/xhtml+xml")
        || trimmed_body.starts_with("<!doctype html")
        || trimmed_body.starts_with("<html");

    let body_has_cf_marker = body.contains("cloudflareaccess.com")
        || body.contains("cdn-cgi/access")
        || body.contains("cloudflare access")
        || body.contains("cf-access-");

    let cf_specific_login = looks_like_html
        && (body.contains("one-time pin")
            || body.contains("zero trust")
            || body.contains("access login")
            || body.contains("sign in to access"));

    if url_is_cf_access || (looks_like_html && body_has_cf_marker) || cf_specific_login {
        return Some(format!(
            "检测到远端请求被 Cloudflare Access 登录页拦截 (HTTP {status})。请在连接/镜像设置中配置 Service Token 的 CF-Access-Client-Id 与 CF-Access-Client-Secret，或在 Cloudflare Zero Trust 控制台为 /api/* 与 /mcp 路径配置 Bypass / Service Auth 策略。"
        ));
    }

    let generic_html_login = looks_like_html
        && matches!(status, 200 | 302 | 303 | 401 | 403)
        && body.contains("<form")
        && (body.contains("sign in")
            || body.contains("login")
            || body.contains("type=\"password\"")
            || body.contains("email address"));

    if generic_html_login {
        return Some(format!(
            "检测到远端接口返回了 HTML 登录页面 (HTTP {status}) 而非 API 响应。若前方部署了 Cloudflare Access，请配置 CF-Access-Client-Id 与 CF-Access-Client-Secret 或为 /api/* 与 /mcp 配置 Bypass；若为其他反向代理鉴权，请检查代理规则。"
        ));
    }
    None
}

fn response_content_type(resp: &reqwest::Response) -> String {
    resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

/// Tests connectivity and optional API token auth against a remote NAS vault-server.
pub async fn test_nas_connection(
    state: Arc<AppState>,
    req: SyncTestRequest,
) -> Result<SyncTestResponse, ApiError> {
    let (base_url, auth) = match resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
        req.cf_access_client_id.as_deref(),
        req.cf_access_client_secret.as_deref(),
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

    // 1. Check /api/health (includes optional Cloudflare Access headers)
    let health_resp = match apply_auth(client.get(format!("{base_url}/api/health")), &auth)
        .send()
        .await
    {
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
    let health_status = health_resp.status().as_u16();
    let health_ct = response_content_type(&health_resp);
    let health_url = health_resp.url().to_string();
    if !health_resp.status().is_success()
        || health_ct.to_ascii_lowercase().contains("text/html")
        || is_cf_access_url(&health_url)
    {
        let preview = health_resp
            .bytes()
            .await
            .map(|b| preview_utf8(&b, 4096))
            .unwrap_or_default();
        if let Some(cf_msg) =
            detect_cloudflare_access_block(health_status, &health_ct, &health_url, &preview)
        {
            return Ok(SyncTestResponse {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                remote_stats: None,
                error: Some(cf_msg),
            });
        }
        return Ok(SyncTestResponse {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            remote_stats: None,
            error: Some(format!(
                "NAS 健康检查失败 (HTTP {health_status})"
            )),
        });
    }

    // 2. Call authenticated /api/library to verify API token and fetch NAS vault stats
    let lib_resp = match apply_auth(
        client.get(format!("{base_url}/api/library")),
        &auth,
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
    let lib_status = lib_resp.status().as_u16();
    let lib_ct = response_content_type(&lib_resp);
    let lib_url = lib_resp.url().to_string();

    if !lib_resp.status().is_success()
        || lib_ct.to_ascii_lowercase().contains("text/html")
        || is_cf_access_url(&lib_url)
    {
        let preview = lib_resp
            .bytes()
            .await
            .map(|b| preview_utf8(&b, 4096))
            .unwrap_or_default();
        if let Some(cf_msg) =
            detect_cloudflare_access_block(lib_status, &lib_ct, &lib_url, &preview)
        {
            return Ok(SyncTestResponse {
                ok: false,
                latency_ms,
                remote_stats: None,
                error: Some(cf_msg),
            });
        }
        let detail = if lib_status == 401 {
            "API 令牌验证失败 (HTTP 401)，请检查访问令牌。".to_string()
        } else {
            format!("NAS 接口返回错误 (HTTP {lib_status})")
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

#[derive(Debug, Clone)]
enum UploadWorkItem {
    Chunk {
        hash: String,
        raw_size: u64,
        label: String,
    },
    Blob {
        hash: String,
        raw_size: u64,
        label: String,
        allow_zstd_codec: bool,
    },
}

#[derive(Debug, Clone)]
struct PushTelemetry {
    phase: &'static str,
    uploaded_items: u64,
    total_items: u64,
    skipped_items: u64,
    uploaded_bytes: u64,
    wire_uploaded_bytes: u64,
    total_upload_bytes: u64,
    saved_bytes: u64,
    speed_bytes_per_sec: u64,
    current_item: String,
}

fn estimate_upload_item_wire_bytes(cas: &vault_core::CasStore, item: &UploadWorkItem) -> u64 {
    match item {
        UploadWorkItem::Chunk { hash, raw_size, .. } => cas
            .locate_existing_chunk(hash)
            .ok()
            .flatten()
            .map(|(_path, _codec, stored_size)| stored_size)
            .unwrap_or(*raw_size),
        UploadWorkItem::Blob {
            hash,
            raw_size,
            allow_zstd_codec,
            ..
        } => {
            if *allow_zstd_codec {
                cas.locate_existing_blob(hash)
                    .ok()
                    .flatten()
                    .map(|(_path, _comp, stored_size)| stored_size)
                    .unwrap_or(*raw_size)
            } else {
                *raw_size
            }
        }
    }
}

fn live_upload_speed_bps(
    state: &AppState,
    transfer_task_id: Option<&str>,
    wire_uploaded_bytes: u64,
    upload_started: Instant,
) -> u64 {
    let elapsed = upload_started.elapsed().as_secs_f64().max(0.001);
    let fallback_rate = (wire_uploaded_bytes as f64 / elapsed) as u64;
    transfer_task_id
        .map(|tid| state.transfers.task_upload_speed(tid))
        .filter(|&rate| rate > 0)
        .unwrap_or(fallback_rate)
}

impl PushTelemetry {
    fn to_json(&self, final_result: Option<&SyncPushResponse>) -> serde_json::Value {
        let mut obj = serde_json::json!({
            "phase": self.phase,
            "uploadedItems": self.uploaded_items,
            "totalItems": self.total_items,
            "skippedItems": self.skipped_items,
            "uploadedBytes": self.uploaded_bytes,
            "wireUploadedBytes": self.wire_uploaded_bytes,
            "totalUploadBytes": self.total_upload_bytes,
            "savedBytes": self.saved_bytes,
            "speedBytesPerSec": self.speed_bytes_per_sec,
            "currentItem": self.current_item,
        });
        if let Some(res) = final_result {
            if let Some(map) = obj.as_object_mut() {
                if let Ok(v) = serde_json::to_value(res) {
                    map.insert("result".to_string(), v);
                }
            }
        }
        obj
    }
}

async fn report_push_progress(
    state: &Arc<AppState>,
    job_id: Option<&str>,
    progress: f64,
    stage: &str,
    message: String,
    telemetry: &PushTelemetry,
) {
    let Some(jid) = job_id else {
        return;
    };
    let st = Arc::clone(state);
    let jid_owned = jid.to_string();
    let stage_owned = stage.to_string();
    let payload = telemetry.to_json(None);
    let _ = tokio::task::spawn_blocking(move || {
        st.update_nas_push_job_progress(&jid_owned, progress, &stage_owned, &message, Some(payload))
    })
    .await;
}

async fn probe_remote_supports_chunked_write(
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
) -> bool {
    let Ok(resp) = apply_auth(
        client
            .get(format!("{base_url}/api/v2/capabilities"))
            .timeout(Duration::from_secs(5)),
        auth,
    )
    .send()
    .await
    else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return false;
    };
    val.get("chunkedWrite")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
struct PlaceholderProgressCtx {
    commit_id: String,
    last_report: Instant,
    total_files: u64,
    total_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HydrateCommitResult {
    pub commit_id: String,
    pub hydrated_files: u64,
    pub downloaded_blobs: u64,
    pub downloaded_chunks: u64,
    pub downloaded_bytes: u64,
    pub sync_state: String,
}

fn should_use_placeholder_upload(state: &AppState) -> (bool, String, String) {
    let Ok(engine) = state.lock_engine() else {
        return (false, String::new(), String::new());
    };
    let cfg = engine.get_edge_mirror_config().unwrap_or_default();
    let prefs_mode = engine
        .db()
        .get_setting("edge_mirror_prefs")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| {
            v.get("uploadMode")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_ascii_lowercase())
        });
    let enabled = matches!(
        prefs_mode.as_deref(),
        Some("placeholder_then_sync") | Some("placeholder_first")
    );
    (enabled, cfg.node_id, cfg.node_name)
}

async fn upload_items_concurrently(
    state: Arc<AppState>,
    client: reqwest::Client,
    base_url: String,
    auth: RemoteAuthHeaders,
    items: Vec<UploadWorkItem>,
    job_id: Option<String>,
    telemetry: &mut PushTelemetry,
    mut placeholder_ctx: Option<&mut PlaceholderProgressCtx>,
    transfer_task_id: Option<&str>,
) -> Result<(u64, u64, bool), ApiError> {
    if items.is_empty() {
        return Ok((0, 0, false));
    }

    let upload_started = Instant::now();
    let st_est = Arc::clone(&state);
    let items_for_est = items.clone();
    let (estimated_wire_total, est_wire_by_item, est_blob_wire) = tokio::task::spawn_blocking(
        move || -> Result<(u64, HashMap<(bool, String), u64>, HashMap<String, u64>), ApiError> {
            let cas = st_est.cas_snapshot()?;
            let mut total: u64 = 0;
            let mut by_item: HashMap<(bool, String), u64> =
                HashMap::with_capacity(items_for_est.len());
            let mut by_blob: HashMap<String, u64> = HashMap::new();
            for it in &items_for_est {
                let est = estimate_upload_item_wire_bytes(&cas, it);
                total = total.saturating_add(est);
                match it {
                    UploadWorkItem::Chunk { hash, .. } => {
                        by_item.insert((true, hash.clone()), est);
                    }
                    UploadWorkItem::Blob { hash, .. } => {
                        by_item.insert((false, hash.clone()), est);
                        by_blob.insert(hash.clone(), est);
                    }
                }
            }
            Ok((total, by_item, by_blob))
        },
    )
    .await
    .map_err(|e| ApiError::internal(format!("Estimate upload wire size join error: {e}")))??;

    if let Some(tid) = transfer_task_id {
        state.transfers.update_task(
            tid,
            None,
            None,
            None,
            None,
            Some(Some(estimated_wire_total)),
            Some(0),
            Some(Some(telemetry.total_items)),
        );
    }

    let (items, cancelled) = upload_small_blob_batches(
        &state,
        &client,
        &base_url,
        &auth,
        items,
        &est_blob_wire,
        job_id.as_deref(),
        upload_started,
        telemetry,
        placeholder_ctx.as_deref_mut(),
        transfer_task_id,
    )
    .await?;
    if cancelled {
        return Ok((telemetry.uploaded_items, telemetry.uploaded_bytes, true));
    }

    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_UPLOADS));
    let mut join_set: JoinSet<Result<(u64, u64, String), ApiError>> = JoinSet::new();

    for item in items {
        if let Some(ref jid) = job_id {
            if state.is_job_cancelled(jid) {
                join_set.abort_all();
                return Ok((telemetry.uploaded_items, telemetry.uploaded_bytes, true));
            }
        }
        let permit = Arc::clone(&sem)
            .acquire_owned()
            .await
            .map_err(|_| ApiError::internal("Upload semaphore closed"))?;
        let st = Arc::clone(&state);
        let cli = client.clone();
        let url_base = base_url.clone();
        let task_auth = auth.clone();
        let jid_for_task = job_id.clone();
        let tid_for_task = transfer_task_id.map(ToOwned::to_owned);
        let est_wire = match &item {
            UploadWorkItem::Chunk { hash, raw_size, .. } => est_wire_by_item
                .get(&(true, hash.clone()))
                .copied()
                .unwrap_or(*raw_size),
            UploadWorkItem::Blob { hash, raw_size, .. } => est_wire_by_item
                .get(&(false, hash.clone()))
                .copied()
                .unwrap_or(*raw_size),
        };

        join_set.spawn(async move {
            let _permit = permit;
            if let Some(ref jid) = jid_for_task {
                if st.is_job_cancelled(jid) {
                    return Err(ApiError::conflict("CANCELLED"));
                }
            }

            match item {
                UploadWorkItem::Chunk {
                    hash,
                    raw_size,
                    label,
                } => {
                    let h_read = hash.clone();
                    let st_read = Arc::clone(&st);
                    let (payload, is_zstd) = tokio::task::spawn_blocking(move || {
                        if let Some((raw_disk, CompressionKind::Zstd)) =
                            st_read.read_raw_chunk_on_disk(&h_read)?
                        {
                            Ok::<(Vec<u8>, bool), ApiError>((raw_disk, true))
                        } else {
                            let plain = st_read.read_chunk_raw_v2(&h_read)?;
                            Ok((plain, false))
                        }
                    })
                    .await
                    .map_err(|e| ApiError::internal(e.to_string()))??;

                    let wire_len = payload.len() as u64;
                    if wire_len != est_wire {
                        if let Some(ref tid) = tid_for_task {
                            st.transfers.adjust_task_total_bytes(
                                tid,
                                crate::transfer_telemetry::wire_size_delta(wire_len, est_wire),
                            );
                        }
                    }
                    let mut req_builder = cli
                        .put(format!("{url_base}/api/v2/chunks/{hash}"))
                        .header("Content-Type", "application/octet-stream");
                    if is_zstd {
                        req_builder = req_builder
                            .header("X-Vault-Codec", "zstd")
                            .header("X-Vault-Raw-Size", raw_size.to_string());
                    }
                    let resp = crate::transfer_telemetry::with_counting_upload_body(
                        apply_auth(req_builder, &task_auth),
                        payload,
                        Arc::clone(&st.transfers),
                        tid_for_task.clone(),
                    )
                    .send()
                    .await
                    .map_err(|e| {
                        ApiError::internal(format!("Failed uploading chunk {hash} to NAS: {e}"))
                    })?;

                    if !resp.status().is_success() {
                        let code = resp.status().as_u16();
                        let text = resp.text().await.unwrap_or_default();
                        return Err(ApiError::internal(format!(
                            "NAS PUT /api/v2/chunks/{hash} failed (HTTP {code}): {text}"
                        )));
                    }
                    let reported_len = if raw_size > 0 { raw_size } else { wire_len };
                    Ok((reported_len, wire_len, label))
                }
                UploadWorkItem::Blob {
                    hash,
                    raw_size,
                    label,
                    allow_zstd_codec,
                } => {
                    let h_read = hash.clone();
                    let st_read = Arc::clone(&st);
                    let (payload, is_zstd) = tokio::task::spawn_blocking(move || {
                        if allow_zstd_codec {
                            if let Some((raw_disk, CompressionKind::Zstd)) =
                                st_read.read_raw_blob_on_disk(&h_read)?
                            {
                                return Ok::<(Vec<u8>, bool), ApiError>((raw_disk, true));
                            }
                        }
                        let plain = st_read.read_blob_bytes(&h_read)?;
                        Ok((plain, false))
                    })
                    .await
                    .map_err(|e| ApiError::internal(e.to_string()))??;

                    let wire_len = payload.len() as u64;
                    let reported_len = if raw_size > 0 { raw_size } else { wire_len };
                    if wire_len != est_wire {
                        if let Some(ref tid) = tid_for_task {
                            st.transfers.adjust_task_total_bytes(
                                tid,
                                crate::transfer_telemetry::wire_size_delta(wire_len, est_wire),
                            );
                        }
                    }
                    let mut req_builder = cli
                        .put(format!("{url_base}/api/blobs/{hash}"))
                        .header("Content-Type", "application/octet-stream");
                    if is_zstd {
                        req_builder = req_builder
                            .header("X-Vault-Codec", "zstd")
                            .header("X-Vault-Raw-Size", reported_len.to_string());
                    }
                    let resp = crate::transfer_telemetry::with_counting_upload_body(
                        apply_auth(req_builder, &task_auth),
                        payload,
                        Arc::clone(&st.transfers),
                        tid_for_task.clone(),
                    )
                    .send()
                    .await
                    .map_err(|e| {
                        ApiError::internal(format!("Failed uploading blob {hash} to NAS: {e}"))
                    })?;

                    if !resp.status().is_success() {
                        let code = resp.status().as_u16();
                        let text = resp.text().await.unwrap_or_default();
                        return Err(ApiError::internal(format!(
                            "NAS PUT /api/blobs/{hash} failed (HTTP {code}): {text}"
                        )));
                    }
                    Ok((reported_len, wire_len, label))
                }
            }
        });
    }

    while let Some(res) = join_set.join_next().await {
        if let Some(ref jid) = job_id {
            if state.is_job_cancelled(jid) {
                join_set.abort_all();
                return Ok((telemetry.uploaded_items, telemetry.uploaded_bytes, true));
            }
        }
        let item_res = res.map_err(|e| ApiError::internal(format!("Upload task join error: {e}")))?;
        match item_res {
            Ok((bytes_done, wire_done, label)) => {
                telemetry.uploaded_items += 1;
                telemetry.uploaded_bytes += bytes_done;
                telemetry.wire_uploaded_bytes =
                    telemetry.wire_uploaded_bytes.saturating_add(wire_done);
                telemetry.current_item = label;
                telemetry.speed_bytes_per_sec = live_upload_speed_bps(
                    &state,
                    transfer_task_id,
                    telemetry.wire_uploaded_bytes,
                    upload_started,
                );
                if let Some(tid) = transfer_task_id {
                    let item_prog = if telemetry.total_items > 0 {
                        (telemetry.uploaded_items as f64 / telemetry.total_items as f64).min(1.0)
                    } else {
                        1.0
                    };
                    state.transfers.update_task(
                        tid,
                        Some("uploading"),
                        Some(&format!(
                            "上传中 {}/{} 项 · {}",
                            telemetry.uploaded_items, telemetry.total_items, telemetry.current_item
                        )),
                        Some(0.08 + 0.84 * item_prog),
                        None,
                        None,
                        Some(telemetry.uploaded_items),
                        Some(Some(telemetry.total_items)),
                    );
                }

                let frac = if telemetry.total_items > 0 {
                    telemetry.uploaded_items as f64 / telemetry.total_items as f64
                } else {
                    1.0
                };
                let progress = 0.08 + 0.84 * frac;
                let msg = format!(
                    "并发上传中 {}/{} 项 · {:.1} MB/s",
                    telemetry.uploaded_items,
                    telemetry.total_items,
                    telemetry.speed_bytes_per_sec as f64 / (1024.0 * 1024.0)
                );
                report_push_progress(&state, job_id.as_deref(), progress, "uploading", msg, telemetry)
                    .await;

                if let Some(ref mut pctx) = placeholder_ctx {
                    let is_last = telemetry.uploaded_items >= telemetry.total_items;
                    if is_last || pctx.last_report.elapsed() >= Duration::from_secs(2) {
                        pctx.last_report = Instant::now();
                        let approx_files = if telemetry.total_items > 0 {
                            ((telemetry.uploaded_items as f64 / telemetry.total_items as f64)
                                * pctx.total_files as f64)
                                .round() as u64
                        } else {
                            pctx.total_files
                        };
                        let approx_bytes = telemetry
                            .uploaded_bytes
                            .saturating_add(telemetry.saved_bytes)
                            .min(pctx.total_bytes);
                        let _ = apply_auth(
                            client
                                .post(format!(
                                    "{base_url}/api/v2/sync/placeholder/{}/progress",
                                    pctx.commit_id
                                ))
                                .timeout(Duration::from_secs(8))
                                .json(&serde_json::json!({
                                    "uploadedFiles": approx_files.min(pctx.total_files),
                                    "uploadedBytes": approx_bytes,
                                    "statusNote": telemetry.current_item,
                                })),
                            &auth,
                        )
                        .send()
                        .await;
                    }
                }
            }
            Err(err) => {
                if err.message == "CANCELLED" {
                    join_set.abort_all();
                    return Ok((telemetry.uploaded_items, telemetry.uploaded_bytes, true));
                }
                join_set.abort_all();
                return Err(err);
            }
        }
    }

    Ok((telemetry.uploaded_items, telemetry.uploaded_bytes, false))
}

async fn execute_push_version_to_nas(
    state: Arc<AppState>,
    req: SyncPushRequest,
    job_id: Option<String>,
) -> Result<SyncPushResponse, ApiError> {
    let (base_url, auth) = resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
        None,
        None,
    )?;

    let version_id = req.version_id.clone();
    let state_for_bundle = Arc::clone(&state);
    let bundle = tokio::task::spawn_blocking(move || state_for_bundle.get_version_bundle(&version_id))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    let tid = format!("nas-push-{}", uuid::Uuid::new_v4());
    let title = format!("推送版本 {} → NAS", bundle.version.version_label);
    state.transfers.start_task(
        &tid,
        "nas_push",
        title,
        "upload",
        None,
        Some(bundle.files.len() as u64),
        job_id.clone(),
        job_id.is_some(),
    );
    let res = execute_push_version_to_nas_inner(state.clone(), bundle, base_url, auth, job_id, &tid).await;
    match &res {
        Ok(r) => state.transfers.finish_task(
            &tid,
            "succeeded",
            format!("已推送 {} 项（跳过 {} 项）", r.uploaded_blobs, r.skipped_blobs),
        ),
        Err(e) => {
            let st = if e.message.contains("取消") || e.message == "CANCELLED" {
                "cancelled"
            } else {
                "failed"
            };
            state.transfers.finish_task(&tid, st, &e.message);
        }
    }
    res
}

async fn execute_push_version_to_nas_inner(
    state: Arc<AppState>,
    bundle: VersionBundleResponse,
    base_url: String,
    auth: RemoteAuthHeaders,
    job_id: Option<String>,
    transfer_task_id: &str,
) -> Result<SyncPushResponse, ApiError> {
    let client = build_http_client()?;
    let supports_chunked_write =
        probe_remote_supports_chunked_write(&client, &base_url, &auth).await;

    if supports_chunked_write {
        // M3 Chunked Push path: sync/prepare -> 4-way concurrent chunk/blob upload (X-Vault-Codec: zstd) -> sync/finalize!
        let st_v2 = Arc::clone(&state);
        let ver_id_v2 = bundle.version.id.clone();
        let branch_v2 = bundle.version.branch_name.clone();
        let idem_key = format!("nas-push-{}", bundle.version.id);
        let mut v2_bundle = tokio::task::spawn_blocking(move || {
            st_v2.build_v2_sync_bundle(&ver_id_v2, &branch_v2, None, Some(idem_key))
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

        let mut telemetry = PushTelemetry {
            phase: "prepare",
            uploaded_items: 0,
            total_items: 0,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: 0,
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };
        report_push_progress(
            &state,
            job_id.as_deref(),
            0.05,
            "prepare",
            "正在与 NAS 校验分块去重清单...".to_string(),
            &telemetry,
        )
        .await;

        let prep_resp = apply_auth(
            client
                .post(format!("{base_url}/api/v2/sync/prepare"))
                .json(&serde_json::json!({
                    "assetId": v2_bundle.asset_id,
                    "branchName": v2_bundle.branch_name,
                    "files": v2_bundle.prepare_files,
                })),
            &auth,
        )
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("NAS /api/v2/sync/prepare failed: {e}")))?;

        if !prep_resp.status().is_success() {
            let code = prep_resp.status().as_u16();
            let text = prep_resp.text().await.unwrap_or_default();
            return Err(ApiError::internal(format!(
                "NAS POST /api/v2/sync/prepare failed (HTTP {code}): {text}"
            )));
        }

        let prep_json: serde_json::Value = prep_resp
            .json()
            .await
            .map_err(|e| ApiError::internal(format!("Invalid /api/v2/sync/prepare response: {e}")))?;

        let existing_chunks: Vec<String> = prep_json
            .get("existingChunks")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        let missing_chunks: Vec<String> = prep_json
            .get("missingChunks")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        let existing_files: Vec<String> = prep_json
            .get("existingFiles")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        let missing_files: Vec<String> = prep_json
            .get("missingFiles")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();

        let mut work_items: Vec<UploadWorkItem> = Vec::new();
        for ch in missing_chunks {
            let raw_size = v2_bundle.chunk_raw_sizes.get(&ch).copied().unwrap_or(0);
            let label = v2_bundle
                .label_by_hash
                .get(&ch)
                .cloned()
                .unwrap_or_else(|| ch.clone());
            work_items.push(UploadWorkItem::Chunk {
                hash: ch,
                raw_size,
                label,
            });
        }
        for fh in missing_files {
            if v2_bundle.chunked_file_hashes.contains(&fh) {
                continue;
            }
            let raw_size = v2_bundle.file_raw_sizes.get(&fh).copied().unwrap_or(0);
            let label = v2_bundle
                .label_by_hash
                .get(&fh)
                .cloned()
                .unwrap_or_else(|| fh.clone());
            work_items.push(UploadWorkItem::Blob {
                hash: fh,
                raw_size,
                label,
                allow_zstd_codec: true,
            });
        }

        let mut skipped_items: u64 = 0;
        let mut saved_bytes: u64 = 0;
        for ch in &existing_chunks {
            skipped_items += 1;
            saved_bytes += v2_bundle.chunk_raw_sizes.get(ch).copied().unwrap_or(0);
        }
        for fh in &existing_files {
            if !v2_bundle.chunked_file_hashes.contains(fh) {
                skipped_items += 1;
                saved_bytes += v2_bundle.file_raw_sizes.get(fh).copied().unwrap_or(0);
            }
        }

        let total_upload_bytes: u64 = work_items
            .iter()
            .map(|w| match w {
                UploadWorkItem::Chunk { raw_size, .. } | UploadWorkItem::Blob { raw_size, .. } => {
                    *raw_size
                }
            })
            .sum();

        telemetry.phase = "uploading";
        telemetry.total_items = work_items.len() as u64;
        telemetry.skipped_items = skipped_items;
        telemetry.total_upload_bytes = total_upload_bytes;
        telemetry.saved_bytes = saved_bytes;

        report_push_progress(
            &state,
            job_id.as_deref(),
            0.08,
            "uploading",
            format!(
                "待上传 {} 项（已去重跳过 {} 项）",
                telemetry.total_items, telemetry.skipped_items
            ),
            &telemetry,
        )
        .await;

        // Preserve parent ancestry only for parent commits already present on remote NAS (avoids 422 on out-of-order single-version push)
        let mut remote_existing_parents = Vec::new();
        for pid in &v2_bundle.parent_commit_ids {
            if let Ok(r) = apply_auth(
                client
                    .get(format!("{base_url}/api/v2/commits/{pid}/manifest"))
                    .timeout(Duration::from_secs(5)),
                &auth,
            )
            .send()
            .await
            {
                if r.status().is_success() {
                    remote_existing_parents.push(pid.clone());
                }
            }
        }
        if let Some(obj) = v2_bundle.finalize_payload.as_object_mut() {
            obj.insert(
                "parentCommitIds".to_string(),
                serde_json::json!(remote_existing_parents),
            );
        }

        // Optional placeholder-first registration so remote NAS shows snapshot immediately before chunks finish
        let st_ph_cfg = Arc::clone(&state);
        let (use_placeholder, origin_node_id, origin_node_name) =
            tokio::task::spawn_blocking(move || should_use_placeholder_upload(&st_ph_cfg))
                .await
                .unwrap_or((false, String::new(), String::new()));

        let mut placeholder_ctx: Option<PlaceholderProgressCtx> = None;
        if use_placeholder {
            let ph_files: Vec<serde_json::Value> = v2_bundle
                .finalize_payload
                .get("files")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|f| {
                            serde_json::json!({
                                "relPath": f.get("relPath").cloned().unwrap_or(serde_json::Value::String(String::new())),
                                "blake3Hash": f.get("fileHash").cloned().unwrap_or(serde_json::Value::String(String::new())),
                                "rawSize": f.get("rawSize").cloned().unwrap_or(serde_json::json!(0)),
                                "role": f.get("role").cloned().unwrap_or(serde_json::json!("other")),
                                "layout": f.get("layoutKind").cloned().unwrap_or(serde_json::json!("whole_blob")),
                                "chunks": f.get("chunks").cloned().unwrap_or(serde_json::json!([])),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let total_ph_bytes: u64 = ph_files
                .iter()
                .filter_map(|f| f.get("rawSize").and_then(|v| v.as_u64()))
                .sum();
            let ph_body = serde_json::json!({
                "commitId": bundle.version.id,
                "assetId": v2_bundle.asset_id,
                "characterName": bundle.character.name,
                "skinName": bundle.skin.name,
                "variantName": bundle.variant.name,
                "variantWorkDir": bundle.variant.work_dir,
                "assetKind": bundle.asset_kind,
                "variantTags": bundle.variant.tags,
                "branchName": v2_bundle.branch_name,
                "parentCommitIds": remote_existing_parents,
                "versionLabel": bundle.version.version_label,
                "message": bundle.version.message,
                "isRelease": bundle.version.is_release,
                "thumbnailPath": bundle.version.thumbnail_path.clone().or_else(|| bundle.variant.thumbnail_path.clone()),
                "pmxStats": bundle.version.pmx_stats,
                "originNodeId": origin_node_id,
                "originNodeName": origin_node_name,
                "advanceBranchRef": true,
                "files": ph_files,
            });
            match apply_auth(
                client
                    .post(format!("{base_url}/api/v2/sync/placeholder"))
                    .timeout(Duration::from_secs(15))
                    .json(&ph_body),
                &auth,
            )
            .send()
            .await
            {
                Ok(r) if r.status().is_success() => {
                    placeholder_ctx = Some(PlaceholderProgressCtx {
                        commit_id: bundle.version.id.clone(),
                        last_report: Instant::now(),
                        total_files: v2_bundle.total_files,
                        total_bytes: total_ph_bytes,
                    });
                }
                Ok(r) => {
                    let code = r.status().as_u16();
                    if !matches!(code, 404 | 405 | 501) {
                        tracing::warn!(
                            "Non-fatal: NAS POST /api/v2/sync/placeholder returned HTTP {code}"
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!("Non-fatal: NAS placeholder register failed: {e}");
                }
            }
        }

        let (uploaded_items, uploaded_bytes, cancelled) = upload_items_concurrently(
            Arc::clone(&state),
            client.clone(),
            base_url.clone(),
            auth.clone(),
            work_items,
            job_id.clone(),
            &mut telemetry,
            placeholder_ctx.as_mut(),
            Some(transfer_task_id),
        )
        .await?;

        if cancelled {
            if let Some(ref jid) = job_id {
                let st_c = Arc::clone(&state);
                let jid_c = jid.clone();
                let payload = telemetry.to_json(None);
                let _ = tokio::task::spawn_blocking(move || {
                    st_c.mark_nas_push_job_cancelled(&jid_c, "用户已取消 NAS 推送任务", Some(payload))
                })
                .await;
            }
            return Err(ApiError::conflict("用户已取消 NAS 推送任务"));
        }

        telemetry.phase = "finalizing";
        report_push_progress(
            &state,
            job_id.as_deref(),
            0.94,
            "finalizing",
            "正在提交远端版本清单与校验完整性...".to_string(),
            &telemetry,
        )
        .await;

        let fin_resp = apply_auth(
            client
                .post(format!("{base_url}/api/v2/sync/finalize"))
                .json(&v2_bundle.finalize_payload),
            &auth,
        )
        .send()
        .await
        .map_err(|e| ApiError::internal(format!("NAS /api/v2/sync/finalize failed: {e}")))?;

        if !fin_resp.status().is_success() {
            let code = fin_resp.status().as_u16();
            let text = fin_resp.text().await.unwrap_or_default();
            return Err(ApiError::internal(format!(
                "NAS POST /api/v2/sync/finalize failed (HTTP {code}): {text}"
            )));
        }

        let remote_asset_id = fin_resp
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| {
                v.get("assetId")
                    .and_then(|s| s.as_str())
                    .map(ToOwned::to_owned)
            });

        // Non-fatal: sync CAS-backed .blend GLB preview sidecars after version commit
        sync_push_blend_preview_glbs(&state, &client, &base_url, &auth, &bundle.version.id).await;

        // Non-fatal: sync branch compositions, assembly slots & dependencies for this asset/commit
        sync_push_compositions(
            &state,
            &client,
            &base_url,
            &auth,
            &bundle.variant.id,
            &bundle.version.id,
            remote_asset_id.as_deref(),
        )
        .await;

        let push_res = SyncPushResponse {
            version_id: bundle.version.id,
            total_files: v2_bundle.total_files,
            uploaded_blobs: uploaded_items,
            skipped_blobs: skipped_items,
            uploaded_bytes,
            saved_bytes,
        };

        telemetry.phase = "done";
        if let Some(ref jid) = job_id {
            let st_done = Arc::clone(&state);
            let jid_done = jid.clone();
            let final_json = telemetry.to_json(Some(&push_res));
            let msg = format!(
                "已推送至 NAS（上传 {} 项，去重跳过 {} 项）",
                push_res.uploaded_blobs, push_res.skipped_blobs
            );
            let _ = tokio::task::spawn_blocking(move || {
                st_done.complete_nas_push_job(&jid_done, &msg, final_json)
            })
            .await;
        }
        return Ok(push_res);
    }

    // Legacy v1 fallback path (still uses 4-way concurrent upload + live progress telemetry!)
    let mut hash_raw_sizes: HashMap<String, u64> = HashMap::new();
    let mut label_by_hash: HashMap<String, String> = HashMap::new();
    for f in &bundle.files {
        let h = f.blake3_hash.to_ascii_lowercase();
        hash_raw_sizes.entry(h.clone()).or_insert(f.raw_size);
        label_by_hash.entry(h).or_insert_with(|| f.rel_path.clone());
    }
    let unique_hashes: Vec<String> = hash_raw_sizes.keys().cloned().collect();

    let mut telemetry = PushTelemetry {
        phase: "prepare",
        uploaded_items: 0,
        total_items: 0,
        skipped_items: 0,
        uploaded_bytes: 0,
        wire_uploaded_bytes: 0,
        total_upload_bytes: 0,
        saved_bytes: 0,
        speed_bytes_per_sec: 0,
        current_item: String::new(),
    };
    report_push_progress(
        &state,
        job_id.as_deref(),
        0.05,
        "prepare",
        "正在向 NAS 校验缺失文件...".to_string(),
        &telemetry,
    )
    .await;

    // Step 1: Ask NAS which blobs it already stores
    let check_resp = apply_auth(
        client
            .post(format!("{base_url}/api/blobs/check"))
            .json(&BlobCheckRequest {
                hashes: unique_hashes,
            }),
        &auth,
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

    // Step 2: Upload ONLY missing blobs concurrently (4-way)
    let work_items: Vec<UploadWorkItem> = check_body
        .missing
        .into_iter()
        .map(|h| {
            let hl = h.to_ascii_lowercase();
            let raw_size = hash_raw_sizes.get(&hl).copied().unwrap_or(0);
            let label = label_by_hash.get(&hl).cloned().unwrap_or_else(|| hl.clone());
            UploadWorkItem::Blob {
                hash: hl,
                raw_size,
                label,
                allow_zstd_codec: false,
            }
        })
        .collect();

    let total_upload_bytes: u64 = work_items
        .iter()
        .map(|w| match w {
            UploadWorkItem::Blob { raw_size, .. } | UploadWorkItem::Chunk { raw_size, .. } => {
                *raw_size
            }
        })
        .sum();

    telemetry.phase = "uploading";
    telemetry.total_items = work_items.len() as u64;
    telemetry.skipped_items = skipped_blobs;
    telemetry.total_upload_bytes = total_upload_bytes;
    telemetry.saved_bytes = saved_bytes;

    let (uploaded_blobs, uploaded_bytes, cancelled) = upload_items_concurrently(
        Arc::clone(&state),
        client.clone(),
        base_url.clone(),
        auth.clone(),
        work_items,
        job_id.clone(),
        &mut telemetry,
        None,
        Some(transfer_task_id),
    )
    .await?;

    if cancelled {
        if let Some(ref jid) = job_id {
            let st_c = Arc::clone(&state);
            let jid_c = jid.clone();
            let payload = telemetry.to_json(None);
            let _ = tokio::task::spawn_blocking(move || {
                st_c.mark_nas_push_job_cancelled(&jid_c, "用户已取消 NAS 推送任务", Some(payload))
            })
            .await;
        }
        return Err(ApiError::conflict("用户已取消 NAS 推送任务"));
    }

    // Step 3: Commit version manifest idempotently on NAS
    telemetry.phase = "finalizing";
    report_push_progress(
        &state,
        job_id.as_deref(),
        0.94,
        "finalizing",
        "正在写入远端版本清单...".to_string(),
        &telemetry,
    )
    .await;

    let payload = SyncReceiveVersionPayload {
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
        &auth,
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

    let recv_result: SyncReceiveVersionResult = recv_resp
        .json()
        .await
        .map_err(|e| ApiError::internal(format!("Invalid receive-version response: {e}")))?;

    // Non-fatal: sync CAS-backed .blend GLB preview sidecars after version commit
    sync_push_blend_preview_glbs(&state, &client, &base_url, &auth, &bundle.version.id).await;

    // Non-fatal: sync branch compositions, assembly slots & dependencies for this asset/commit
    sync_push_compositions(
        &state,
        &client,
        &base_url,
        &auth,
        &bundle.variant.id,
        &bundle.version.id,
        Some(recv_result.variant_id.as_str()),
    )
    .await;

    let push_res = SyncPushResponse {
        version_id: bundle.version.id,
        total_files: bundle.files.len() as u64,
        uploaded_blobs,
        skipped_blobs,
        uploaded_bytes,
        saved_bytes,
    };

    telemetry.phase = "done";
    if let Some(ref jid) = job_id {
        let st_done = Arc::clone(&state);
        let jid_done = jid.clone();
        let final_json = telemetry.to_json(Some(&push_res));
        let msg = format!(
            "已推送至 NAS（上传 {} 个对象，去重跳过 {} 个）",
            push_res.uploaded_blobs, push_res.skipped_blobs
        );
        let _ = tokio::task::spawn_blocking(move || {
            st_done.complete_nas_push_job(&jid_done, &msg, final_json)
        })
        .await;
    }

    Ok(push_res)
}

/// Pushes a local version snapshot to a remote NAS vault (auto-upgrading to M3 chunked push,
/// 4-way concurrent uploads, and `X-Vault-Codec: zstd` passthrough when supported by remote).
pub async fn push_version_to_nas(
    state: Arc<AppState>,
    req: SyncPushRequest,
) -> Result<SyncPushResponse, ApiError> {
    execute_push_version_to_nas(state, req, None).await
}

/// Starts an asynchronous NAS push job with real-time progress & cancellation tracking via `/api/v2/jobs/:id`.
pub async fn start_push_version_to_nas_async(
    state: Arc<AppState>,
    req: SyncPushRequest,
) -> Result<StartAsyncPushResponse, ApiError> {
    // Validate remote endpoint & local version upfront so callers get immediate 400/404 if misconfigured
    let _ = resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
        None,
        None,
    )?;
    let vid = req.version_id.clone();
    let st_check = Arc::clone(&state);
    let job = tokio::task::spawn_blocking(move || {
        let _ = st_check.get_version_bundle(&vid)?;
        st_check.create_nas_push_job(&vid)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    let job_id = job.id.clone();
    let bg_job_id = job_id.clone();
    let bg_state = Arc::clone(&state);
    tokio::spawn(async move {
        if let Err(err) =
            execute_push_version_to_nas(Arc::clone(&bg_state), req, Some(bg_job_id.clone())).await
        {
            if !bg_state.is_job_cancelled(&bg_job_id) {
                let code = err.error_code.unwrap_or("NAS_PUSH_FAILED").to_string();
                let detail = err.message;
                let st_fail = Arc::clone(&bg_state);
                let jid_fail = bg_job_id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    st_fail.fail_nas_push_job(&jid_fail, &code, &detail)
                })
                .await;
            }
        }
    });

    Ok(StartAsyncPushResponse { job_id })
}

/// Pulls a version from a remote NAS vault into local CAS (downloading only missing blobs)
/// and optionally restores it to `targetDir` with automatic safety backup.
pub async fn pull_version_from_nas(
    state: Arc<AppState>,
    req: SyncPullRequest,
) -> Result<SyncPullResponse, ApiError> {
    let (base_url, auth) = resolve_remote_endpoint(
        &state,
        req.remote_url.as_deref(),
        req.api_token.as_deref(),
        None,
        None,
    )?;

    let client = build_http_client()?;

    // Step 1: Fetch full version bundle from NAS
    let bundle_resp = apply_auth(
        client.get(format!("{base_url}/api/versions/{}", req.remote_version_id)),
        &auth,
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
    let pull_tid = format!("nas-pull-{}", uuid::Uuid::new_v4());
    let total_missing = local_check.missing.len() as u64;
    struct PullTaskGuard {
        transfers: Arc<crate::transfer_telemetry::TransferTelemetryHub>,
        id: String,
        active: bool,
    }
    impl Drop for PullTaskGuard {
        fn drop(&mut self) {
            if self.active {
                self.transfers.finish_task(&self.id, "failed", "从 NAS 拉取中断或失败");
            }
        }
    }
    state.transfers.start_task(
        &pull_tid,
        "nas_pull",
        format!("从 NAS 拉取版本 {}", bundle.version.version_label),
        "download",
        None,
        Some(total_missing),
        None,
        false,
    );
    let mut pull_guard = PullTaskGuard {
        transfers: Arc::clone(&state.transfers),
        id: pull_tid.clone(),
        active: true,
    };

    // Step 3: Download ONLY missing blobs (packed Deflated ZIP batches for small blobs <= 4 MiB,
    // streaming GET fallback for large blobs / omitted entries / older servers) and verify BLAKE3.
    let mut blob_size_hints: HashMap<String, u64> = HashMap::new();
    for f in &bundle.files {
        let h = f.blake3_hash.to_ascii_lowercase();
        blob_size_hints
            .entry(h)
            .and_modify(|cur| {
                if f.raw_size > *cur {
                    *cur = f.raw_size;
                }
            })
            .or_insert(f.raw_size);
    }
    let missing_with_sizes: Vec<(String, u64)> = local_check
        .missing
        .into_iter()
        .map(|h| {
            let sz = blob_size_hints.get(&h).copied().unwrap_or(0);
            (h, sz)
        })
        .collect();
    let (bundle_count, _bundle_bytes, remaining_missing) = match download_blob_bundles_into_cas(
        &state,
        &client,
        &base_url,
        &auth,
        missing_with_sizes,
        Some(&pull_tid),
    )
    .await
    {
        Ok(res) => res,
        Err(e) => {
            state.transfers.finish_task(&pull_tid, "failed", &e.message);
            pull_guard.active = false;
            return Err(e);
        }
    };
    downloaded_blobs += bundle_count;
    if bundle_count > 0 {
        state.transfers.update_task(
            &pull_tid,
            Some("downloading"),
            Some(&format!("已批量拉取 {downloaded_blobs}/{total_missing} 个对象")),
            Some(if total_missing > 0 {
                downloaded_blobs as f64 / total_missing as f64
            } else {
                1.0
            }),
            None,
            None,
            Some(downloaded_blobs),
            Some(Some(total_missing)),
        );
    }

    for missing_hash in remaining_missing {
        let blob_resp = match apply_auth(
            client.get(format!("{base_url}/api/blobs/{missing_hash}")),
            &auth,
        )
        .send()
        .await
        {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("Failed downloading blob {missing_hash}: {e}");
                state.transfers.finish_task(&pull_tid, "failed", &msg);
                pull_guard.active = false;
                return Err(ApiError::internal(msg));
            }
        };

        if !blob_resp.status().is_success() {
            let code = blob_resp.status().as_u16();
            let msg = format!("NAS GET /api/blobs/{missing_hash} failed (HTTP {code})");
            state.transfers.finish_task(&pull_tid, "failed", &msg);
            pull_guard.active = false;
            return Err(ApiError::internal(msg));
        }

        let bytes = match blob_resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("Failed reading blob {missing_hash}: {e}");
                state.transfers.finish_task(&pull_tid, "failed", &msg);
                pull_guard.active = false;
                return Err(ApiError::internal(msg));
            }
        };
        state.transfers.record_task_download_bytes(&pull_tid, bytes.len() as u64);

        let st_put = Arc::clone(&state);
        let h_put = missing_hash.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || st_put.put_verified_blob(&h_put, &bytes))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))
            .and_then(|r| r)
        {
            state.transfers.finish_task(&pull_tid, "failed", &e.message);
            pull_guard.active = false;
            return Err(e);
        }

        downloaded_blobs += 1;
        state.transfers.update_task(
            &pull_tid,
            Some("downloading"),
            Some(&format!("下载对象 {downloaded_blobs}/{total_missing}")),
            Some(if total_missing > 0 {
                downloaded_blobs as f64 / total_missing as f64
            } else {
                1.0
            }),
            None,
            None,
            Some(downloaded_blobs),
            Some(Some(total_missing)),
        );
    }
    pull_guard.active = false;
    state.transfers.finish_task(
        &pull_tid,
        "succeeded",
        format!("已拉取 {downloaded_blobs} 个对象（跳过 {skipped_blobs} 个）"),
    );

    // Step 4: Record synced version idempotently in local SQLite DB
    let blend_hashes: Vec<String> = bundle
        .files
        .iter()
        .filter(|f| f.role == FileRole::Blend)
        .map(|f| f.blake3_hash.to_ascii_lowercase())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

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

    // Step 4b (non-fatal): pull CAS-backed GLB preview sidecars for any `.blend` files in this version
    sync_pull_blend_preview_glbs(&state, &client, &base_url, &auth, &blend_hashes).await;

    // Step 4c (non-fatal): pull branch compositions, assembly slots & dependencies
    sync_pull_compositions(
        &state,
        &client,
        &base_url,
        &auth,
        &bundle.variant.id,
        &bundle.version.id,
    )
    .await;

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

async fn sync_push_blend_preview_glbs(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    version_id: &str,
) {
    let st = Arc::clone(state);
    let vid = version_id.to_string();
    let local_sidecars = match tokio::task::spawn_blocking(move || {
        st.list_local_blend_preview_glbs_for_version(&vid)
    })
    .await
    {
        Ok(Ok(list)) => list,
        Ok(Err(e)) => {
            tracing::warn!("Non-fatal: failed listing local GLB sidecars for {version_id}: {}", e.message);
            return;
        }
        Err(e) => {
            tracing::warn!("Non-fatal: GLB sidecar list join error for {version_id}: {e}");
            return;
        }
    };

    for rec in local_sidecars {
        let probe = apply_auth(
            client
                .get(format!("{base_url}/api/v2/previews/glb/{}", rec.source_blake3_hash))
                .timeout(Duration::from_secs(15)),
            auth,
        )
        .send()
        .await;
        if let Ok(resp) = probe {
            if resp.status().is_success() {
                if let Ok(dto) = resp.json::<BlobPreviewGlbDto>().await {
                    if dto
                        .glb_blake3_hash
                        .eq_ignore_ascii_case(&rec.glb_blake3_hash)
                    {
                        continue;
                    }
                }
            }
        }

        let st_read = Arc::clone(state);
        let glb_hash = rec.glb_blake3_hash.clone();
        let glb_bytes = match tokio::task::spawn_blocking(move || st_read.read_blob_bytes(&glb_hash))
            .await
        {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => {
                tracing::warn!(
                    "Non-fatal: failed reading local GLB blob {} for push: {}",
                    rec.glb_blake3_hash,
                    e.message
                );
                continue;
            }
            Err(e) => {
                tracing::warn!("Non-fatal: GLB read join error: {e}");
                continue;
            }
        };

        let mut req_builder = client
            .put(format!("{base_url}/api/v2/previews/glb/{}", rec.source_blake3_hash))
            .header("Content-Type", "model/gltf-binary")
            .header("X-Vault-Glb-Hash", &rec.glb_blake3_hash)
            .header("X-Vault-Vertex-Count", rec.vertex_count.to_string())
            .header("X-Vault-Face-Count", rec.face_count.to_string())
            .timeout(Duration::from_secs(120));
        if !rec.generator.trim().is_empty() {
            req_builder = req_builder.header("X-Vault-Generator", rec.generator.trim());
        }
        match crate::transfer_telemetry::with_counting_upload_body(
            apply_auth(req_builder, auth),
            glb_bytes,
            Arc::clone(&state.transfers),
            None,
        )
        .send()
        .await
        {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) => {
                tracing::warn!(
                    "Non-fatal: NAS PUT /api/v2/previews/glb/{} returned HTTP {}",
                    rec.source_blake3_hash,
                    resp.status().as_u16()
                );
            }
            Err(e) => {
                tracing::warn!(
                    "Non-fatal: failed uploading GLB sidecar for {} to NAS: {e}",
                    rec.source_blake3_hash
                );
            }
        }
    }
}

async fn sync_pull_blend_preview_glbs(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    blend_hashes: &[String],
) {
    for source_hash in blend_hashes {
        let probe = match apply_auth(
            client
                .get(format!("{base_url}/api/v2/previews/glb/{source_hash}"))
                .timeout(Duration::from_secs(15)),
            auth,
        )
        .send()
        .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => continue,
        };
        let dto = match probe.json::<BlobPreviewGlbDto>().await {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("Non-fatal: invalid GLB sidecar JSON for {source_hash}: {e}");
                continue;
            }
        };
        let glb_hash = dto.glb_blake3_hash.trim().to_ascii_lowercase();
        if !crate::v2_preview3d::is_valid_blake3_hex(&glb_hash) {
            continue;
        }
        if dto.file_size > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES {
            tracing::warn!(
                "Non-fatal: remote GLB sidecar {glb_hash} for {source_hash} exceeds 128 MiB cap ({} bytes), skipping pull",
                dto.file_size
            );
            continue;
        }

        // Skip downloading if we already have the exact GLB sidecar & blob locally
        let st_chk = Arc::clone(state);
        let src_chk = source_hash.clone();
        let glb_chk = glb_hash.clone();
        let already_present = tokio::task::spawn_blocking(move || {
            let local_sidecar = st_chk.get_blob_preview_glb_v2(&src_chk).ok();
            let matches_hash = local_sidecar
                .as_ref()
                .map(|s| s.glb_blake3_hash.eq_ignore_ascii_case(&glb_chk))
                .unwrap_or(false);
            let blob_ok = st_chk
                .check_blobs(BlobCheckRequest {
                    hashes: vec![glb_chk],
                })
                .map(|r| !r.existing.is_empty())
                .unwrap_or(false);
            (matches_hash && blob_ok, blob_ok)
        })
        .await
        .unwrap_or((false, false));

        if already_present.0 {
            continue;
        }

        let file_size = if !already_present.1 {
            let blob_resp = match apply_auth(
                client
                    .get(format!("{base_url}/api/blobs/{glb_hash}"))
                    .timeout(Duration::from_secs(120)),
                auth,
            )
            .send()
            .await
            {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    tracing::warn!(
                        "Non-fatal: NAS GET /api/blobs/{glb_hash} for GLB sidecar returned HTTP {}",
                        r.status().as_u16()
                    );
                    continue;
                }
                Err(e) => {
                    tracing::warn!("Non-fatal: failed downloading GLB blob {glb_hash}: {e}");
                    continue;
                }
            };
            if let Some(cl) = blob_resp.content_length() {
                if cl > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES {
                    tracing::warn!(
                        "Non-fatal: GLB blob {glb_hash} Content-Length exceeds 128 MiB cap ({cl} bytes), skipping pull"
                    );
                    continue;
                }
            }
            let bytes = match blob_resp.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!("Non-fatal: failed reading GLB blob {glb_hash}: {e}");
                    continue;
                }
            };
            if (bytes.len() as u64) > crate::v2_preview3d::MAX_PREVIEW_GLB_BYTES {
                tracing::warn!(
                    "Non-fatal: downloaded GLB sidecar {glb_hash} exceeds 128 MiB cap ({} bytes), skipping pull",
                    bytes.len()
                );
                continue;
            }
            if bytes.len() < 4 || &bytes[0..4] != b"glTF" {
                tracing::warn!("Non-fatal: downloaded GLB sidecar {glb_hash} has invalid magic");
                continue;
            }
            let sz = bytes.len() as u64;
            let st_put = Arc::clone(state);
            let h_put = glb_hash.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || st_put.put_verified_blob(&h_put, &bytes))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))
                .and_then(|r| r)
            {
                tracing::warn!("Non-fatal: failed storing pulled GLB blob {glb_hash}: {}", e.message);
                continue;
            }
            sz
        } else {
            dto.file_size
        };

        let st_rec = Arc::clone(state);
        let src_rec = source_hash.clone();
        let glb_rec = glb_hash.clone();
        let gen_rec = dto.generator.clone();
        let vc = dto.vertex_count;
        let fc = dto.face_count;
        if let Err(e) = tokio::task::spawn_blocking(move || {
            st_rec.record_synced_blob_preview_glb(&src_rec, &glb_rec, vc, fc, file_size, &gen_rec)
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
        .and_then(|r| r)
        {
            tracing::warn!(
                "Non-fatal: failed recording pulled GLB sidecar for {source_hash}: {}",
                e.message
            );
        }
    }
}

fn part_slots_need_sync(slots: &[vault_core::PartSlotDefinition]) -> bool {
    if slots.is_empty() {
        return false;
    }
    if slots.iter().any(|s| !s.builtin) {
        return true;
    }
    let defaults = vault_core::default_part_slot_definitions();
    slots != defaults.as_slice()
}

async fn sync_push_compositions(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    local_asset_id: &str,
    version_id: &str,
    remote_asset_id_hint: Option<&str>,
) {
    let st = Arc::clone(state);
    let aid = local_asset_id.to_string();
    let vid = version_id.to_string();
    let req_payload = match tokio::task::spawn_blocking(move || {
        st.build_sync_compositions_push_request(&aid, &vid)
    })
    .await
    {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            tracing::warn!(
                "Non-fatal: failed building composition sync payload for {local_asset_id}/{version_id}: {}",
                e.message
            );
            return;
        }
        Err(e) => {
            tracing::warn!("Non-fatal: composition sync build join error: {e}");
            return;
        }
    };

    if req_payload.compositions.is_empty()
        && req_payload.assembly_slots.is_empty()
        && req_payload.dependencies.is_empty()
        && !part_slots_need_sync(&req_payload.part_slots)
    {
        return;
    }

    let mut payload = req_payload;
    if let Some(rem_aid) = remote_asset_id_hint.filter(|s| !s.trim().is_empty()) {
        for c in &mut payload.compositions {
            if c.asset.asset_id == local_asset_id {
                c.asset.asset_id = rem_aid.to_string();
            }
            if c.base_asset.asset_id == local_asset_id {
                c.base_asset.asset_id = rem_aid.to_string();
            }
        }
    }

    match apply_auth(
        client
            .post(format!("{base_url}/api/v2/sync/compositions"))
            .timeout(Duration::from_secs(30))
            .json(&payload),
        auth,
    )
    .send()
    .await
    {
        Ok(resp) if resp.status().is_success() => {}
        Ok(resp) => {
            let code = resp.status().as_u16();
            if matches!(code, 404 | 405 | 501) {
                tracing::warn!(
                    "Non-fatal: remote NAS does not support /api/v2/sync/compositions (HTTP {code}); skipping composition sync"
                );
            } else {
                tracing::warn!(
                    "Non-fatal: NAS POST /api/v2/sync/compositions returned HTTP {code}"
                );
            }
        }
        Err(e) => {
            tracing::warn!(
                "Non-fatal: failed pushing compositions for {local_asset_id}/{version_id} to NAS: {e}"
            );
        }
    }
}

async fn sync_pull_compositions(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    base_url: &str,
    auth: &RemoteAuthHeaders,
    remote_asset_id: &str,
    version_id: &str,
) {
    let url = format!("{base_url}/api/v2/sync/compositions/{remote_asset_id}?commitId={version_id}");
    let resp = match apply_auth(client.get(url).timeout(Duration::from_secs(30)), auth)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            let code = r.status().as_u16();
            if !matches!(code, 404 | 405 | 501) {
                tracing::warn!(
                    "Non-fatal: NAS GET /api/v2/sync/compositions/{remote_asset_id} returned HTTP {code}"
                );
            }
            return;
        }
        Err(e) => {
            tracing::warn!(
                "Non-fatal: failed pulling compositions for {remote_asset_id}/{version_id}: {e}"
            );
            return;
        }
    };

    let bundle = match resp
        .json::<crate::api_types::SyncCompositionsBundleResponse>()
        .await
    {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(
                "Non-fatal: invalid composition sync bundle JSON for {remote_asset_id}: {e}"
            );
            return;
        }
    };

    if bundle.compositions.is_empty()
        && bundle.assembly_slots.is_empty()
        && bundle.dependencies.is_empty()
        && !part_slots_need_sync(&bundle.part_slots)
    {
        return;
    }

    let req = crate::api_types::SyncCompositionsRequest {
        compositions: bundle.compositions,
        assembly_slots: bundle.assembly_slots,
        dependencies: bundle.dependencies,
        part_slots: bundle.part_slots,
        force_overwrite: false,
    };

    let st = Arc::clone(state);
    if let Err(e) = tokio::task::spawn_blocking(move || st.import_synced_compositions(req))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
        .and_then(|r| r)
    {
        tracing::warn!(
            "Non-fatal: failed importing pulled compositions for {remote_asset_id}/{version_id}: {}",
            e.message
        );
    }
}

/// Chunk-aware on-demand hydration of a `remote_stub` commit from a remote primary vault.
/// Downloads missing chunks via `GET /api/v2/chunks/:hash` and whole blobs via `GET /api/blobs/:hash`
/// into local CAS with BLAKE3 verification, registers `blobs`/`chunks`/`file_chunks`, promotes
/// the commit to `complete`, and updates `blob_access_lru`.
pub async fn hydrate_single_commit_from_remote(
    state: &Arc<AppState>,
    remote_url: &str,
    remote_token: Option<&str>,
    commit_id: &str,
) -> Result<HydrateCommitResult, ApiError> {
    let auth = RemoteAuthHeaders::from_state_with_overrides(state, remote_token, None, None)?
        .with_session_for_url(state, remote_url);
    hydrate_single_commit_from_remote_with_auth(state, remote_url, &auth, commit_id).await
}

pub async fn hydrate_single_commit_from_remote_with_auth(
    state: &Arc<AppState>,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    commit_id: &str,
) -> Result<HydrateCommitResult, ApiError> {
    hydrate_single_commit_from_remote_with_auth_opt(state, remote_url, auth, commit_id, None).await
}

pub(crate) async fn hydrate_single_commit_from_remote_with_auth_opt(
    state: &Arc<AppState>,
    remote_url: &str,
    auth: &RemoteAuthHeaders,
    commit_id: &str,
    external_task_id: Option<&str>,
) -> Result<HydrateCommitResult, ApiError> {
    let base_url = remote_url.trim().trim_end_matches('/').to_string();
    if base_url.is_empty() {
        return Err(ApiError::bad_request(
            "未配置远端镜像主节点地址 (remoteUrl)，无法拉取提交本体。",
        ));
    }
    let cid = commit_id.trim().to_string();
    if cid.is_empty() {
        return Err(ApiError::bad_request("commitId 不能为空"));
    }
    let auth_owned = auth.clone();

    let st_init = Arc::clone(state);
    let cid_init = cid.clone();
    let (already_complete, file_count_done, pending_files) =
        tokio::task::spawn_blocking(move || {
            let engine = st_init.lock_engine()?;
            let ver = engine.db().get_version(&cid_init)?;
            if ver.sync_state == vault_core::CommitSyncState::Complete {
                return Ok::<_, ApiError>((true, ver.file_count, Vec::new()));
            }
            let pending = engine.list_pending_commit_files(&cid_init)?;
            Ok((false, ver.file_count, pending))
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    if already_complete {
        return Ok(HydrateCommitResult {
            commit_id: cid,
            hydrated_files: file_count_done,
            downloaded_blobs: 0,
            downloaded_chunks: 0,
            downloaded_bytes: 0,
            sync_state: "complete".to_string(),
        });
    }

    let client = build_http_client()?;

    let mut missing_chunks: HashSet<String> = HashSet::new();
    let mut missing_blobs: HashSet<String> = HashSet::new();
    let mut chunk_sizes: HashMap<String, u64> = HashMap::new();
    let mut blob_sizes: HashMap<String, u64> = HashMap::new();
    let mut all_blob_hashes: Vec<String> = Vec::new();
    let cas = state.cas_snapshot()?;

    for pf in &pending_files {
        let bh = pf.blake3_hash.trim().to_ascii_lowercase();
        if !bh.is_empty() {
            all_blob_hashes.push(bh.clone());
            blob_sizes.entry(bh.clone()).or_insert(pf.raw_size);
        }
        match pf.layout {
            vault_core::LayoutKind::Chunked if !pf.chunks.is_empty() => {
                for c in &pf.chunks {
                    let ch = c.chunk_hash.trim().to_ascii_lowercase();
                    chunk_sizes.entry(ch.clone()).or_insert(c.raw_size);
                    if cas.locate_existing_chunk(&ch).ok().flatten().is_none() {
                        missing_chunks.insert(ch);
                    }
                }
            }
            _ => {
                if !bh.is_empty() && cas.locate_existing_blob(&bh).ok().flatten().is_none() {
                    missing_blobs.insert(bh);
                }
            }
        }
    }

    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_UPLOADS));
    let mut downloaded_chunks: u64 = 0;
    let mut downloaded_blobs: u64 = 0;
    let mut downloaded_bytes: u64 = 0;
    let hydrate_total_items = (missing_chunks.len() + missing_blobs.len()) as u64;
    let hydrate_total_bytes: u64 = missing_chunks
        .iter()
        .map(|h| chunk_sizes.get(h).copied().unwrap_or(0))
        .sum::<u64>()
        + missing_blobs
            .iter()
            .map(|h| blob_sizes.get(h).copied().unwrap_or(0))
            .sum::<u64>();
    let hydrate_tid = external_task_id
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("hydrate-{cid}-{}", uuid::Uuid::new_v4()));
    let owns_task = external_task_id.is_none();
    struct HydrateTaskGuard {
        transfers: Arc<crate::transfer_telemetry::TransferTelemetryHub>,
        id: String,
        active: bool,
    }
    impl Drop for HydrateTaskGuard {
        fn drop(&mut self) {
            if self.active {
                self.transfers.finish_task(&self.id, "failed", "按需拉取中断或失败");
            }
        }
    }
    let mut hydrate_guard = HydrateTaskGuard {
        transfers: Arc::clone(&state.transfers),
        id: hydrate_tid.clone(),
        active: false,
    };
    if owns_task && hydrate_total_items > 0 {
        state.transfers.start_task(
            &hydrate_tid,
            "mirror_hydrate",
            format!("按需拉取提交 {}", &cid[..cid.len().min(8)]),
            "download",
            if hydrate_total_bytes > 0 {
                Some(hydrate_total_bytes)
            } else {
                None
            },
            Some(hydrate_total_items),
            None,
            false,
        );
        hydrate_guard.active = true;
    }

    if !missing_chunks.is_empty() {
        let mut js: JoinSet<Result<u64, ApiError>> = JoinSet::new();
        for ch in missing_chunks {
            let permit = Arc::clone(&sem)
                .acquire_owned()
                .await
                .map_err(|_| ApiError::internal("Hydrate semaphore closed"))?;
            let cli = client.clone();
            let url_base = base_url.clone();
            let task_auth = auth_owned.clone();
            let st_put = Arc::clone(state);
            let raw_hint = chunk_sizes.get(&ch).copied().unwrap_or(0);
            let hydrate_tid_c = hydrate_tid.clone();
            js.spawn(async move {
                let _permit = permit;
                let resp = apply_auth(
                    cli.get(format!("{url_base}/api/v2/chunks/{ch}")),
                    &task_auth,
                )
                .send()
                .await
                .map_err(|e| ApiError::internal(format!("Hydrate chunk {ch} failed: {e}")))?;
                if !resp.status().is_success() {
                    let code = resp.status().as_u16();
                    return Err(ApiError::internal(format!(
                        "Remote GET /api/v2/chunks/{ch} failed (HTTP {code})"
                    )));
                }
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| ApiError::internal(format!("Read chunk {ch} failed: {e}")))?;
                st_put.transfers.record_task_download_bytes(&hydrate_tid_c, bytes.len() as u64);
                let sz = if raw_hint > 0 { raw_hint } else { bytes.len() as u64 };
                let ch_clone = ch.clone();
                tokio::task::spawn_blocking(move || {
                    st_put.put_verified_chunk_v2(&ch_clone, &bytes, true)
                })
                .await
                .map_err(|e| ApiError::internal(e.to_string()))??;
                Ok(sz)
            });
        }
        while let Some(res) = js.join_next().await {
            let sz = res.map_err(|e| ApiError::internal(e.to_string()))??;
            downloaded_chunks += 1;
            downloaded_bytes += sz;
        }
    }

    if !missing_blobs.is_empty() {
        let missing_with_sizes: Vec<(String, u64)> = missing_blobs
            .into_iter()
            .map(|h| {
                let sz = blob_sizes.get(&h).copied().unwrap_or(0);
                (h, sz)
            })
            .collect();
        let (bundle_count, bundle_bytes, remaining_blobs) = download_blob_bundles_into_cas(
            state,
            &client,
            &base_url,
            &auth_owned,
            missing_with_sizes,
            Some(&hydrate_tid),
        )
        .await?;
        downloaded_blobs += bundle_count;
        downloaded_bytes += bundle_bytes;

        struct HydrateTempFileGuard(std::path::PathBuf);
        impl Drop for HydrateTempFileGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let staging_dir = cas.staging_dir();
        let mut js: JoinSet<Result<u64, ApiError>> = JoinSet::new();
        for bh in remaining_blobs {
            let permit = Arc::clone(&sem)
                .acquire_owned()
                .await
                .map_err(|_| ApiError::internal("Hydrate semaphore closed"))?;
            let cli = client.clone();
            let url_base = base_url.clone();
            let task_auth = auth_owned.clone();
            let st_put = Arc::clone(state);
            let raw_hint = blob_sizes.get(&bh).copied().unwrap_or(0);
            let stg_dir = staging_dir.clone();
            let hydrate_tid_b = hydrate_tid.clone();
            js.spawn(async move {
                let _permit = permit;
                let mut resp = apply_auth(
                    cli.get(format!("{url_base}/api/blobs/{bh}")),
                    &task_auth,
                )
                .send()
                .await
                .map_err(|e| ApiError::internal(format!("Hydrate blob {bh} failed: {e}")))?;
                if !resp.status().is_success() {
                    let code = resp.status().as_u16();
                    return Err(ApiError::internal(format!(
                        "Remote GET /api/blobs/{bh} failed (HTTP {code})"
                    )));
                }

                // Stream whole-blob response directly into cas.staging_dir() via bounded channel
                // (~256 KiB peak RAM even for multi-GB .blend files on 1 GiB ARM64 NAS).
                let tmp_path = stg_dir.join(format!(
                    ".tmp-hydrate-blob-{}.part",
                    uuid::Uuid::new_v4()
                ));
                let tmp_guard = Arc::new(HydrateTempFileGuard(tmp_path.clone()));
                let (tx, mut rx) = tokio::sync::mpsc::channel::<axum::body::Bytes>(4);
                let writer_path = tmp_path.clone();
                let writer_guard = Arc::clone(&tmp_guard);
                let writer_task = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
                    use std::io::Write;
                    let _guard = writer_guard;
                    if let Some(parent) = writer_path.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| ApiError::internal(e.to_string()))?;
                    }
                    let file = std::fs::File::create(&writer_path).map_err(|e| {
                        ApiError::internal(format!("Create hydrate temp file failed: {e}"))
                    })?;
                    let mut writer = std::io::BufWriter::with_capacity(128 * 1024, file);
                    while let Some(chunk) = rx.blocking_recv() {
                        writer.write_all(&chunk).map_err(|e| {
                            ApiError::internal(format!("Write hydrate temp file failed: {e}"))
                        })?;
                    }
                    writer.flush().map_err(|e| {
                        ApiError::internal(format!("Flush hydrate temp file failed: {e}"))
                    })?;
                    Ok(())
                });

                let mut downloaded_len: u64 = 0;
                let mut stream_err: Option<ApiError> = None;
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            let clen = chunk.len() as u64;
                            downloaded_len = downloaded_len.saturating_add(clen);
                            st_put.transfers.record_task_download_bytes(&hydrate_tid_b, clen);
                            if !chunk.is_empty() && tx.send(chunk).await.is_err() {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(err) => {
                            stream_err = Some(ApiError::internal(format!(
                                "Stream hydrate blob {bh} failed: {err}"
                            )));
                            break;
                        }
                    }
                }
                drop(tx);
                let writer_res = writer_task
                    .await
                    .map_err(|e| ApiError::internal(format!("Hydrate writer join error: {e}")))?;
                if let Some(err) = stream_err {
                    return Err(err);
                }
                writer_res?;

                let sz = if raw_hint > 0 { raw_hint } else { downloaded_len };
                let bh_clone = bh.clone();
                let put_path = tmp_path.clone();
                let _keep_guard = tmp_guard;
                tokio::task::spawn_blocking(move || {
                    st_put.put_verified_blob_file_with_codec(&bh_clone, &put_path, false, None)
                })
                .await
                .map_err(|e| ApiError::internal(e.to_string()))??;
                Ok(sz)
            });
        }
        while let Some(res) = js.join_next().await {
            let sz = res.map_err(|e| ApiError::internal(e.to_string()))??;
            downloaded_blobs += 1;
            downloaded_bytes += sz;
        }
    }

    let st_fin = Arc::clone(state);
    let cid_fin = cid.clone();
    let promoted = tokio::task::spawn_blocking(move || {
        let engine = st_fin.lock_engine()?;
        let cas_local = engine.cas();
        for pf in &pending_files {
            match pf.layout {
                vault_core::LayoutKind::Chunked if !pf.chunks.is_empty() => {
                    let mut rows = Vec::with_capacity(pf.chunks.len());
                    for c in &pf.chunks {
                        let ch = c.chunk_hash.trim().to_ascii_lowercase();
                        let (_p, codec, stored_sz) = cas_local
                            .locate_existing_chunk(&ch)?
                            .ok_or_else(|| {
                                ApiError::missing_dependency(vec![format!("chunk:{ch}")])
                            })?;
                        rows.push((c.ordinal, c.offset, ch, c.raw_size, stored_sz, codec));
                    }
                    engine.db().record_chunked_file_layout(
                        &pf.blake3_hash,
                        pf.raw_size,
                        "fastcdc-v1",
                        &rows,
                    )?;
                }
                _ => {
                    let bh = pf.blake3_hash.trim().to_ascii_lowercase();
                    if let Some((_p, comp, stored_sz)) = cas_local.locate_existing_blob(&bh)? {
                        let _ = engine
                            .db()
                            .ensure_blob_present(&bh, pf.raw_size, stored_sz, comp);
                    }
                }
            }
        }
        let ver = engine.promote_remote_stub_commit(&cid_fin)?;
        for bh in &all_blob_hashes {
            let _ = engine.db().touch_blob_lru(bh, None);
        }
        Ok::<_, ApiError>(ver)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    if hydrate_guard.active {
        hydrate_guard.active = false;
        state.transfers.finish_task(
            &hydrate_tid,
            "succeeded",
            format!("已拉取 {downloaded_chunks} 块 / {downloaded_blobs} 文件"),
        );
    }

    Ok(HydrateCommitResult {
        commit_id: promoted.id,
        hydrated_files: promoted.file_count,
        downloaded_blobs,
        downloaded_chunks,
        downloaded_bytes,
        sync_state: promoted.sync_state.as_str().to_string(),
    })
}

#[cfg(test)]
mod sync_gap_tests {
    use super::*;
    use crate::api_types::{SyncCompositionsRequest, SyncPullRequest, SyncPushRequest};
    use crate::http_server;
    use crate::v2_workspace_service::{
        check_sync_finalize_idempotent, handle_sync_finalize_core, SyncFinalizeRequest,
    };
    use tempfile::TempDir;
    use vault_core::{PartSlotDefinition, PartSlotRole, VaultEngine};

    async fn spawn_test_server(state: Arc<AppState>) -> (String, tokio::task::JoinHandle<()>) {
        let app = http_server::build_router(state, None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    fn custom_slot(key: &str, label: &str, role: PartSlotRole, keywords: &[&str], order: i32) -> PartSlotDefinition {
        PartSlotDefinition {
            key: key.to_string(),
            label: label.to_string(),
            role,
            keywords: keywords.iter().map(|s| (*s).to_string()).collect(),
            default_draw_order: order,
            builtin: false,
        }
    }

    fn setup_part_instance(
        root: &std::path::Path,
        role: &str,
        extra_slot: PartSlotDefinition,
        extra_head_kw: Option<&str>,
    ) -> (Arc<AppState>, Option<(String, String)>) {
        let vault_dir = root.join("vault");
        let ws_dir = root.join("ws");
        std::fs::create_dir_all(&ws_dir).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_dir), Some(&ws_dir), None, role)
                .unwrap(),
        );
        let eng = VaultEngine::open(&vault_dir).unwrap();
        let mut slots = eng.db().get_part_slot_registry().unwrap();
        if let Some(kw) = extra_head_kw {
            let head = slots.iter_mut().find(|s| s.key == "head").unwrap();
            head.keywords.push(kw.to_string());
        }
        slots.push(extra_slot);
        eng.db().save_part_slot_registry(&slots).unwrap();

        let created = if role == "desktop" {
            drop(eng);
            let model_dir = ws_dir.join("CharP_Mask_Part");
            std::fs::create_dir_all(&model_dir).unwrap();
            std::fs::write(model_dir.join("mask.blend"), b"BLENDER-v402dummy-part-data").unwrap();
            std::fs::write(model_dir.join("mask.txt"), b"eyemask part data").unwrap();
            let _ = state
                .scan_workspace(crate::api_types::ScanWorkspaceRequest {
                    workspace_root: None,
                })
                .unwrap();
            let tree = state.get_library_tree().unwrap();
            let var_id = tree.characters[0].skins[0].variants[0].id.clone();
            let ver = state
                .create_version(
                    &var_id,
                    crate::api_types::CreateVersionHttpRequest {
                        version_label: Some("v1".to_string()),
                        branch_name: Some("main".to_string()),
                        message: Some("initial part".to_string()),
                        is_release: Some(false),
                        parent_version_id: None,
                        auto_propagate_dependents: None,
                        auto_index_parts: Some(false),
                        mark_shadow_synced: None,
                        synced_source_commit_id: None,
                        generate_glb_preview: Some(false),
                    },
                )
                .unwrap();
            let eng2 = VaultEngine::open(&vault_dir).unwrap();
            let (asset_id, _) = eng2.db().resolve_asset_ids(&var_id).unwrap();
            eng2.db().set_asset_kind(&asset_id, "part").unwrap();
            eng2.db()
                .update_variant_metadata(
                    &var_id,
                    vault_core::UpdateVariantInput {
                        name: None,
                        character_name: None,
                        skin_name: None,
                        work_dir: None,
                        tags: Some(vec!["part".to_string(), "slot:eyemask".to_string()]),
                    },
                )
                .unwrap();
            Some((asset_id, ver.id))
        } else {
            None
        };
        (state, created)
    }

    #[test]
    fn part_slots_need_sync_detects_defaults_and_changes() {
        let defaults = vault_core::default_part_slot_definitions();
        assert!(!part_slots_need_sync(&[]));
        assert!(!part_slots_need_sync(&defaults));

        let mut with_custom = defaults.clone();
        with_custom.push(custom_slot("eyemask", "眼罩", PartSlotRole::Exclusive, &["eyemask"], 90));
        assert!(part_slots_need_sync(&with_custom));

        let mut with_kw = defaults;
        with_kw.iter_mut().find(|s| s.key == "head").unwrap().keywords.push("visor".to_string());
        assert!(part_slots_need_sync(&with_kw));
    }

    #[tokio::test]
    async fn push_and_pull_preserve_part_kind_and_merge_custom_slots_without_compositions() {
        let tmp = TempDir::new().unwrap();
        let (a_state, a_ids) = setup_part_instance(
            &tmp.path().join("inst_a"),
            "desktop",
            custom_slot("eyemask", "眼罩", PartSlotRole::Exclusive, &["eyemask", "眼罩"], 85),
            Some("facemask"),
        );
        let (a_asset_id, a_ver_id) = a_ids.unwrap();

        let (b_state, _) = setup_part_instance(
            &tmp.path().join("inst_b"),
            "nas",
            custom_slot("wings", "翅膀", PartSlotRole::Multi, &["wings", "翅膀"], 120),
            None,
        );
        let (b_url, b_srv) = spawn_test_server(Arc::clone(&b_state)).await;

        // Verify get_version_bundle & build_v2_sync_bundle carry asset_kind="part" and variantTags
        let bundle = a_state.get_version_bundle(&a_ver_id).unwrap();
        assert_eq!(bundle.asset_kind.as_deref(), Some("part"));
        let v2_bundle = a_state
            .build_v2_sync_bundle(&a_ver_id, "main", None, Some("idem-part-1".to_string()))
            .unwrap();
        assert_eq!(v2_bundle.finalize_payload["assetKind"], "part");
        assert_eq!(
            v2_bundle.finalize_payload["variantTags"],
            serde_json::json!(["part", "slot:eyemask"])
        );

        // Push A -> B (0 compositions! exercises v2 chunked push + sync_push_compositions)
        let _push_res = push_version_to_nas(
            Arc::clone(&a_state),
            SyncPushRequest {
                version_id: a_ver_id.clone(),
                remote_url: Some(b_url.clone()),
                api_token: None,
            },
        )
        .await
        .unwrap();

        let b_eng = VaultEngine::open(&tmp.path().join("inst_b").join("vault")).unwrap();
        let b_ver = b_eng.db().get_version(&a_ver_id).unwrap();
        let (b_asset_id, _) = b_eng.db().resolve_asset_ids(&b_ver.variant_id).unwrap();
        assert_eq!(b_eng.db().get_asset_record(&b_asset_id).unwrap().kind, "part");
        let b_summary = b_eng.db().get_variant_summary(&b_ver.variant_id).unwrap();
        assert!(b_summary.tags.contains(&"slot:eyemask".to_string()));

        // Verify B merged eyemask + facemask while preserving wings
        let b_slots = b_eng.db().get_part_slot_registry().unwrap();
        assert!(b_slots.iter().any(|s| s.key == "eyemask" && !s.builtin));
        assert!(b_slots.iter().any(|s| s.key == "wings" && !s.builtin));
        assert!(b_slots
            .iter()
            .find(|s| s.key == "head")
            .unwrap()
            .keywords
            .contains(&"facemask".to_string()));

        // Idempotent replay of sync_compositions yields 0 synced_part_slots
        let replay_comp_req = a_state
            .build_sync_compositions_push_request(&a_asset_id, &a_ver_id)
            .unwrap();
        let replay_comp_resp = b_state
            .import_synced_compositions(replay_comp_req)
            .unwrap();
        assert_eq!(replay_comp_resp.synced_part_slots, 0);

        // force_overwrite replaces keywords instead of union-merging
        let overwrite_resp = b_state
            .import_synced_compositions(SyncCompositionsRequest {
                part_slots: vec![custom_slot(
                    "eyemask",
                    "新眼罩",
                    PartSlotRole::Exclusive,
                    &["blindfold"],
                    86,
                )],
                force_overwrite: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(overwrite_resp.synced_part_slots, 1);
        let b_eyemask = b_eng
            .db()
            .get_part_slot_registry()
            .unwrap()
            .into_iter()
            .find(|s| s.key == "eyemask")
            .unwrap();
        assert_eq!(b_eyemask.label, "新眼罩");
        assert_eq!(b_eyemask.keywords, vec!["blindfold".to_string()]);
        assert_eq!(b_eyemask.default_draw_order, 86);

        // Self-heal on idempotent replay: downgrade B's asset to "model", verify BOTH replay paths heal back to "part"
        b_eng.db().set_asset_kind(&b_asset_id, "model").unwrap();
        let fin_by_idem: SyncFinalizeRequest = serde_json::from_value(v2_bundle.finalize_payload.clone()).unwrap();
        let replay1 = check_sync_finalize_idempotent(&b_eng, &fin_by_idem)
            .unwrap()
            .expect("should replay by idempotency key");
        assert!(replay1.idempotent_replay);
        assert_eq!(b_eng.db().get_asset_record(&b_asset_id).unwrap().kind, "part");

        b_eng.db().set_asset_kind(&b_asset_id, "model").unwrap();
        let mut fin_by_commit = fin_by_idem.clone();
        fin_by_commit.idempotency_key = None;
        let replay2 = check_sync_finalize_idempotent(&b_eng, &fin_by_commit)
            .unwrap()
            .expect("should replay by commit_id");
        assert!(replay2.idempotent_replay);
        assert_eq!(b_eng.db().get_asset_record(&b_asset_id).unwrap().kind, "part");

        // NON-BLOCKING-2 regression: non-replay sync finalize must NOT downgrade "part" -> "model"
        // or accept an invalid assetKind
        let mut fin_downgrade: SyncFinalizeRequest =
            serde_json::from_value(v2_bundle.finalize_payload.clone()).unwrap();
        fin_downgrade.commit_id = "commit-nonreplay-model".to_string();
        fin_downgrade.idempotency_key = Some("idem-nonreplay-model".to_string());
        fin_downgrade.parent_commit_ids = vec![a_ver_id.clone()];
        fin_downgrade.asset_kind = Some("model".to_string());
        let res_downgrade = handle_sync_finalize_core(&b_eng, fin_downgrade).unwrap();
        assert!(!res_downgrade.idempotent_replay);
        assert_eq!(b_eng.db().get_asset_record(&b_asset_id).unwrap().kind, "part");

        let mut fin_invalid: SyncFinalizeRequest =
            serde_json::from_value(v2_bundle.finalize_payload.clone()).unwrap();
        fin_invalid.commit_id = "commit-nonreplay-invalid".to_string();
        fin_invalid.idempotency_key = Some("idem-nonreplay-invalid".to_string());
        fin_invalid.parent_commit_ids = vec!["commit-nonreplay-model".to_string()];
        fin_invalid.asset_kind = Some("bogus_kind".to_string());
        let res_invalid = handle_sync_finalize_core(&b_eng, fin_invalid).unwrap();
        assert!(!res_invalid.idempotent_replay);
        assert_eq!(b_eng.db().get_asset_record(&b_asset_id).unwrap().kind, "part");

        // NON-BLOCKING-3 regression: union overflow on near-limit `accessory` slot caps at
        // MAX_PART_SLOT_KEYWORDS (64) with warning instead of rejecting entire sync batch
        let mut b_slots_before = b_eng.db().get_part_slot_registry().unwrap();
        let acc_mut = b_slots_before
            .iter_mut()
            .find(|s| s.key == "accessory")
            .unwrap();
        let base_acc_len = acc_mut.keywords.len();
        assert!(base_acc_len < vault_core::MAX_PART_SLOT_KEYWORDS);
        for i in 0..4 {
            acc_mut.keywords.push(format!("local_acc_{i}"));
        }
        b_eng.db().save_part_slot_registry(&b_slots_before).unwrap();
        let mut incoming_acc = vault_core::default_part_slot_definitions()
            .into_iter()
            .find(|s| s.key == "accessory")
            .unwrap();
        for i in 0..(vault_core::MAX_PART_SLOT_KEYWORDS - base_acc_len + 2) {
            incoming_acc.keywords.push(format!("remote_acc_{i}"));
        }
        let overflow_resp = b_state
            .import_synced_compositions(SyncCompositionsRequest {
                part_slots: vec![
                    incoming_acc,
                    custom_slot("cape", "披风", PartSlotRole::Multi, &["cape", "披风"], 140),
                ],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(overflow_resp.synced_part_slots, 2);
        assert!(
            overflow_resp
                .warnings
                .iter()
                .any(|w| w.contains("accessory") && w.contains("64")),
            "expected cap warning, got {:?}",
            overflow_resp.warnings
        );
        let b_slots_after = b_eng.db().get_part_slot_registry().unwrap();
        assert!(b_slots_after.iter().any(|s| s.key == "cape" && !s.builtin));
        let acc_after = b_slots_after
            .iter()
            .find(|s| s.key == "accessory")
            .unwrap();
        assert_eq!(acc_after.keywords.len(), vault_core::MAX_PART_SLOT_KEYWORDS);
        drop(b_eng);

        // Pull A -> C (fresh instance with custom slot `halo` and 0 compositions)
        let (a_url, a_srv) = spawn_test_server(Arc::clone(&a_state)).await;
        let c_root = tmp.path().join("inst_c");
        let (c_state, _) = setup_part_instance(
            &c_root,
            "nas",
            custom_slot("halo", "光环", PartSlotRole::Multi, &["halo"], 130),
            None,
        );
        let _pull_res = pull_version_from_nas(
            Arc::clone(&c_state),
            SyncPullRequest {
                remote_version_id: a_ver_id.clone(),
                target_dir: None,
                create_safety_backup: false,
                remote_url: Some(a_url),
                api_token: None,
            },
        )
        .await
        .unwrap();

        let c_eng = VaultEngine::open(&c_root.join("vault")).unwrap();
        let c_ver = c_eng.db().get_version(&a_ver_id).unwrap();
        let (c_asset_id, _) = c_eng.db().resolve_asset_ids(&c_ver.variant_id).unwrap();
        assert_eq!(c_eng.db().get_asset_record(&c_asset_id).unwrap().kind, "part");
        let c_slots = c_eng.db().get_part_slot_registry().unwrap();
        assert!(c_slots.iter().any(|s| s.key == "eyemask" && !s.builtin));
        assert!(c_slots.iter().any(|s| s.key == "halo" && !s.builtin));
        assert!(c_slots
            .iter()
            .find(|s| s.key == "head")
            .unwrap()
            .keywords
            .contains(&"facemask".to_string()));

        // Cleanly stop ephemeral servers
        let _ = b_url;
        b_srv.abort();
        a_srv.abort();
    }

    #[tokio::test]
    async fn small_blob_packed_upload_and_download_roundtrip_and_fallback() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = tempfile::TempDir::new().unwrap();
        let (src_state, _) = setup_part_instance(
            &tmp.path().join("src"),
            "pc",
            custom_slot("halo", "光环", PartSlotRole::Multi, &["halo"], 130),
            None,
        );
        let (srv_state, _) = setup_part_instance(
            &tmp.path().join("srv"),
            "nas",
            custom_slot("halo", "光环", PartSlotRole::Multi, &["halo"], 130),
            None,
        );
        let (dst_state, _) = setup_part_instance(
            &tmp.path().join("dst"),
            "edge",
            custom_slot("halo", "光环", PartSlotRole::Multi, &["halo"], 130),
            None,
        );

        let blobs: Vec<(String, Vec<u8>)> = (0..4u8)
            .map(|i| {
                let data = format!("small blob payload #{i} ").repeat(30).into_bytes();
                let h = vault_core::CasStore::hash_bytes(&data);
                src_state.put_verified_blob(&h, &data).unwrap();
                (h, data)
            })
            .collect();

        let up_bundle_hits = Arc::new(AtomicUsize::new(0));
        let dl_bundle_hits = Arc::new(AtomicUsize::new(0));
        let up_h = Arc::clone(&up_bundle_hits);
        let dl_h = Arc::clone(&dl_bundle_hits);

        let app = crate::http_server::build_router(Arc::clone(&srv_state), None).layer(
            axum::middleware::from_fn(
                move |req: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
                    let up_h = Arc::clone(&up_h);
                    let dl_h = Arc::clone(&dl_h);
                    async move {
                        match req.uri().path() {
                            "/api/blobs/upload-bundle" => {
                                up_h.fetch_add(1, Ordering::Relaxed);
                            }
                            "/api/blobs/download-bundle" => {
                                dl_h.fetch_add(1, Ordering::Relaxed);
                            }
                            _ => {}
                        }
                        next.run(req).await
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base_url = format!("http://{addr}");

        let client = build_http_client().unwrap();
        let auth = RemoteAuthHeaders::default();
        let items: Vec<UploadWorkItem> = blobs
            .iter()
            .map(|(h, data)| UploadWorkItem::Blob {
                hash: h.clone(),
                raw_size: data.len() as u64,
                label: format!("blob-{h}"),
                allow_zstd_codec: true,
            })
            .collect();
        let mut telemetry = PushTelemetry {
            phase: "uploading",
            uploaded_items: 0,
            total_items: items.len() as u64,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: blobs.iter().map(|(_, d)| d.len() as u64).sum(),
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };

        let empty_est = HashMap::new();
        let (remaining_up, cancelled) = upload_small_blob_batches(
            &src_state,
            &client,
            &base_url,
            &auth,
            items,
            &empty_est,
            None,
            Instant::now(),
            &mut telemetry,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!cancelled);
        assert!(remaining_up.is_empty());
        assert_eq!(up_bundle_hits.load(Ordering::Relaxed), 1);
        assert_eq!(telemetry.uploaded_items, 4);

        // Download into dst via packed bundle (3+ small blobs) while leaving 1 large blob in remaining
        let large_hash = "f".repeat(64);
        let mut req_dl: Vec<(String, u64)> = blobs
            .iter()
            .map(|(h, d)| (h.clone(), d.len() as u64))
            .collect();
        req_dl.push((large_hash.clone(), SMALL_BLOB_PACK_THRESHOLD + 1));

        let (dl_cnt, _dl_bytes, rem_dl) = download_blob_bundles_into_cas(
            &dst_state,
            &client,
            &base_url,
            &auth,
            req_dl,
            None,
        )
        .await
        .unwrap();
        assert_eq!(dl_cnt, 4);
        assert_eq!(dl_bundle_hits.load(Ordering::Relaxed), 1);
        assert_eq!(rem_dl, vec![large_hash]);

        for (h, expected) in &blobs {
            let got = dst_state.read_blob_bytes(h).unwrap();
            assert_eq!(&got, expected);
        }

        // Verify 404 fallback returns all small blobs back to single-item queue
        let srv_404 = axum::Router::new()
            .route(
                "/api/blobs/upload-bundle",
                axum::routing::post(|| async { axum::http::StatusCode::NOT_FOUND }),
            )
            .route(
                "/api/blobs/download-bundle",
                axum::routing::post(|| async { axum::http::StatusCode::NOT_FOUND }),
            );
        let l404 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a404 = l404.local_addr().unwrap();
        let h404 = tokio::spawn(async move {
            let _ = axum::serve(l404, srv_404).await;
        });
        let u404 = format!("http://{a404}");
        let items_fb: Vec<UploadWorkItem> = blobs
            .iter()
            .map(|(h, d)| UploadWorkItem::Blob {
                hash: h.clone(),
                raw_size: d.len() as u64,
                label: h.clone(),
                allow_zstd_codec: true,
            })
            .collect();
        let (rem_fb, cancel_fb) = upload_small_blob_batches(
            &src_state,
            &client,
            &u404,
            &auth,
            items_fb,
            &empty_est,
            None,
            Instant::now(),
            &mut telemetry,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!cancel_fb);
        assert_eq!(rem_fb.len(), 4);

        let dl_fb_req: Vec<(String, u64)> = blobs
            .iter()
            .map(|(h, d)| (h.clone(), d.len() as u64))
            .collect();
        let (dl_fb_cnt, _, dl_fb_rem) = download_blob_bundles_into_cas(
            &dst_state,
            &client,
            &u404,
            &auth,
            dl_fb_req,
            None,
        )
        .await
        .unwrap();
        assert_eq!(dl_fb_cnt, 0);
        assert_eq!(dl_fb_rem.len(), 4);

        // Verify legacy NAS HTTP 400 rejecting `.zst` entry name falls back cleanly to direct PUT list
        let srv_legacy_400 = axum::Router::new().route(
            "/api/blobs/upload-bundle",
            axum::routing::post(|| async {
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    "Invalid blake3 hash entry name in blob bundle: 'abc.zst'",
                )
            }),
        );
        let l400 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a400 = l400.local_addr().unwrap();
        let h400 = tokio::spawn(async move {
            let _ = axum::serve(l400, srv_legacy_400).await;
        });
        let items_400: Vec<UploadWorkItem> = blobs
            .iter()
            .map(|(h, d)| UploadWorkItem::Blob {
                hash: h.clone(),
                raw_size: d.len() as u64,
                label: h.clone(),
                allow_zstd_codec: true,
            })
            .collect();
        let (rem_400, cancel_400) = upload_small_blob_batches(
            &src_state,
            &client,
            &format!("http://{a400}"),
            &auth,
            items_400,
            &empty_est,
            None,
            Instant::now(),
            &mut telemetry,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!cancel_400);
        assert_eq!(rem_400.len(), 4);

        h400.abort();
        h404.abort();
        srv_handle.abort();
    }

    #[tokio::test]
    async fn compressed_upload_records_exact_wire_bytes_without_inflation_or_double_count() {
        use std::sync::atomic::{AtomicU64, Ordering};

        let tmp = tempfile::TempDir::new().unwrap();
        let (src_state, _) = setup_part_instance(
            &tmp.path().join("src"),
            "pc",
            custom_slot("halo", "光环", PartSlotRole::Multi, &["halo"], 130),
            None,
        );

        let wire_put_bytes = Arc::new(AtomicU64::new(0));
        let wire_bundle_bytes = Arc::new(AtomicU64::new(0));
        let cl_mismatch = Arc::new(AtomicU64::new(0));

        let wp = Arc::clone(&wire_put_bytes);
        let wb = Arc::clone(&wire_bundle_bytes);
        let cm1 = Arc::clone(&cl_mismatch);
        let cm2 = Arc::clone(&cl_mismatch);
        let ok_app = axum::Router::new()
            .route(
                "/api/blobs/:hash",
                axum::routing::put(
                    move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
                        let wp = Arc::clone(&wp);
                        let cm = Arc::clone(&cm1);
                        async move {
                            let expected_cl = headers
                                .get(axum::http::header::CONTENT_LENGTH)
                                .and_then(|v| v.to_str().ok())
                                .and_then(|s| s.parse::<usize>().ok());
                            if expected_cl != Some(body.len()) {
                                cm.fetch_add(1, Ordering::Relaxed);
                            }
                            wp.fetch_add(body.len() as u64, Ordering::Relaxed);
                            axum::http::StatusCode::OK
                        }
                    },
                ),
            )
            .route(
                "/api/blobs/upload-bundle",
                axum::routing::post(
                    move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
                        let wb = Arc::clone(&wb);
                        let cm = Arc::clone(&cm2);
                        async move {
                            let expected_cl = headers
                                .get(axum::http::header::CONTENT_LENGTH)
                                .and_then(|v| v.to_str().ok())
                                .and_then(|s| s.parse::<usize>().ok());
                            if expected_cl != Some(body.len()) {
                                cm.fetch_add(1, Ordering::Relaxed);
                            }
                            wb.fetch_add(body.len() as u64, Ordering::Relaxed);
                            axum::http::StatusCode::OK
                        }
                    },
                ),
            );
        let ok_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_url = format!("http://{}", ok_listener.local_addr().unwrap());
        let ok_srv = tokio::spawn(async move {
            let _ = axum::serve(ok_listener, ok_app).await;
        });

        let client = build_http_client().unwrap();
        let auth = RemoteAuthHeaders::default();

        // Part A: Single highly compressible .zst blob upload
        let single_raw = vec![b'A'; 256 * 1024];
        let single_hash = vault_core::CasStore::hash_bytes(&single_raw);
        src_state.put_verified_blob(&single_hash, &single_raw).unwrap();
        let (_p, comp, single_stored_sz) = src_state
            .cas_snapshot()
            .unwrap()
            .locate_existing_blob(&single_hash)
            .unwrap()
            .expect("single blob stored in CAS");
        assert_eq!(comp, CompressionKind::Zstd);
        assert!(single_stored_sz < (single_raw.len() as u64) / 10);

        let tid_single = "test-wire-single";
        src_state.transfers.start_task(
            tid_single,
            "nas_push",
            "test single",
            "upload",
            None,
            Some(1),
            None,
            false,
        );
        let mut tel_single = PushTelemetry {
            phase: "uploading",
            uploaded_items: 0,
            total_items: 1,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: single_raw.len() as u64,
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };
        let (up_cnt, up_raw, cancelled) = upload_items_concurrently(
            Arc::clone(&src_state),
            client.clone(),
            ok_url.clone(),
            auth.clone(),
            vec![UploadWorkItem::Blob {
                hash: single_hash,
                raw_size: single_raw.len() as u64,
                label: "single.bin".to_string(),
                allow_zstd_codec: true,
            }],
            None,
            &mut tel_single,
            None,
            Some(tid_single),
        )
        .await
        .unwrap();
        assert!(!cancelled);
        assert_eq!(up_cnt, 1);
        assert_eq!(up_raw, single_raw.len() as u64);
        assert_eq!(tel_single.uploaded_bytes, single_raw.len() as u64);
        assert_eq!(wire_put_bytes.load(Ordering::Relaxed), single_stored_sz);
        assert_eq!(tel_single.wire_uploaded_bytes, single_stored_sz);
        assert_eq!(
            tel_single
                .to_json(None)
                .get("wireUploadedBytes")
                .and_then(|v| v.as_u64()),
            Some(single_stored_sz)
        );
        assert_eq!(cl_mismatch.load(Ordering::Relaxed), 0);

        let snap_single = src_state.transfers.snapshot_with_jobs(&[]);
        let task_single = snap_single
            .tasks
            .iter()
            .find(|t| t.id == tid_single)
            .expect("single task present");
        assert_eq!(task_single.transferred_bytes, single_stored_sz);
        assert_eq!(task_single.total_bytes, Some(single_stored_sz));

        // Part B: Batch of 4 highly compressible small .zst blobs packed into ZIP bundle
        let bundle_blobs: Vec<(String, Vec<u8>)> = (0..4u8)
            .map(|i| {
                let raw = vec![b'B' + i; 64 * 1024];
                let h = vault_core::CasStore::hash_bytes(&raw);
                src_state.put_verified_blob(&h, &raw).unwrap();
                (h, raw)
            })
            .collect();
        let total_bundle_raw: u64 = bundle_blobs.iter().map(|(_, b)| b.len() as u64).sum();
        let bundle_items: Vec<UploadWorkItem> = bundle_blobs
            .iter()
            .map(|(h, b)| UploadWorkItem::Blob {
                hash: h.clone(),
                raw_size: b.len() as u64,
                label: format!("b-{h}.bin"),
                allow_zstd_codec: true,
            })
            .collect();

        let tid_bundle = "test-wire-bundle";
        src_state.transfers.start_task(
            tid_bundle,
            "nas_push",
            "test bundle",
            "upload",
            None,
            Some(bundle_items.len() as u64),
            None,
            false,
        );
        let mut tel_bundle = PushTelemetry {
            phase: "uploading",
            uploaded_items: 0,
            total_items: bundle_items.len() as u64,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: total_bundle_raw,
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };
        let (up_cnt, up_raw, cancelled) = upload_items_concurrently(
            Arc::clone(&src_state),
            client.clone(),
            ok_url,
            auth.clone(),
            bundle_items.clone(),
            None,
            &mut tel_bundle,
            None,
            Some(tid_bundle),
        )
        .await
        .unwrap();
        assert!(!cancelled);
        assert_eq!(up_cnt, 4);
        assert_eq!(up_raw, total_bundle_raw);
        assert_eq!(tel_bundle.uploaded_bytes, total_bundle_raw);
        let actual_zip_wire = wire_bundle_bytes.load(Ordering::Relaxed);
        assert!(actual_zip_wire > 0 && actual_zip_wire < total_bundle_raw / 10);
        assert_eq!(tel_bundle.wire_uploaded_bytes, actual_zip_wire);
        assert_eq!(cl_mismatch.load(Ordering::Relaxed), 0);

        let snap_bundle = src_state.transfers.snapshot_with_jobs(&[]);
        let task_bundle = snap_bundle
            .tasks
            .iter()
            .find(|t| t.id == tid_bundle)
            .expect("bundle task present");
        assert_eq!(task_bundle.transferred_bytes, actual_zip_wire);
        assert_eq!(task_bundle.total_bytes, Some(actual_zip_wire));

        // Part C: 404 fallback on upload-bundle reconciles total_bytes so transferred_bytes <= total_bytes
        let fb_bundle_wire = Arc::new(AtomicU64::new(0));
        let fb_put_wire = Arc::new(AtomicU64::new(0));
        let fbw = Arc::clone(&fb_bundle_wire);
        let fpw = Arc::clone(&fb_put_wire);
        let fb_app = axum::Router::new()
            .route(
                "/api/blobs/upload-bundle",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let fbw = Arc::clone(&fbw);
                    async move {
                        fbw.fetch_add(body.len() as u64, Ordering::Relaxed);
                        axum::http::StatusCode::NOT_FOUND
                    }
                }),
            )
            .route(
                "/api/blobs/:hash",
                axum::routing::put(move |body: axum::body::Bytes| {
                    let fpw = Arc::clone(&fpw);
                    async move {
                        fpw.fetch_add(body.len() as u64, Ordering::Relaxed);
                        axum::http::StatusCode::OK
                    }
                }),
            );
        let fb_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fb_url = format!("http://{}", fb_listener.local_addr().unwrap());
        let fb_srv = tokio::spawn(async move {
            let _ = axum::serve(fb_listener, fb_app).await;
        });

        let tid_fb = "test-wire-fallback";
        src_state.transfers.start_task(
            tid_fb,
            "nas_push",
            "test fallback",
            "upload",
            None,
            Some(bundle_items.len() as u64),
            None,
            false,
        );
        let mut tel_fb = PushTelemetry {
            phase: "uploading",
            uploaded_items: 0,
            total_items: bundle_items.len() as u64,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: total_bundle_raw,
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };
        let (fb_cnt, fb_raw, fb_cancelled) = upload_items_concurrently(
            Arc::clone(&src_state),
            client.clone(),
            fb_url,
            auth.clone(),
            bundle_items,
            None,
            &mut tel_fb,
            None,
            Some(tid_fb),
        )
        .await
        .unwrap();
        assert!(!fb_cancelled);
        assert_eq!(fb_cnt, 4);
        assert_eq!(fb_raw, total_bundle_raw);
        let fb_bundle_actual = fb_bundle_wire.load(Ordering::Relaxed);
        let fb_put_actual = fb_put_wire.load(Ordering::Relaxed);
        assert!(fb_put_actual > 0 && fb_put_actual < total_bundle_raw / 10);

        let snap_fb = src_state.transfers.snapshot_with_jobs(&[]);
        let task_fb = snap_fb
            .tasks
            .iter()
            .find(|t| t.id == tid_fb)
            .expect("fallback task present");
        let fb_tot = task_fb.total_bytes.expect("fallback total_bytes present");
        assert!(task_fb.transferred_bytes <= fb_tot);
        assert_eq!(task_fb.transferred_bytes, fb_bundle_actual + fb_put_actual);

        // Part D: Early-rejecting 404 server that does NOT drain a large (> 256 KiB) ZIP body
        let large_blobs: Vec<(String, Vec<u8>)> = (0..4u32)
            .map(|i| {
                let mut state_rng: u64 = 0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1);
                let mut raw = vec![0u8; 1024 * 1024];
                for chunk in raw.chunks_exact_mut(8) {
                    state_rng ^= state_rng << 13;
                    state_rng ^= state_rng >> 7;
                    state_rng ^= state_rng << 17;
                    chunk.copy_from_slice(&state_rng.to_le_bytes());
                }
                let h = vault_core::CasStore::hash_bytes(&raw);
                src_state.put_verified_blob(&h, &raw).unwrap();
                (h, raw)
            })
            .collect();
        let large_total_raw: u64 = large_blobs.iter().map(|(_, b)| b.len() as u64).sum();
        let large_items: Vec<UploadWorkItem> = large_blobs
            .iter()
            .map(|(h, b)| UploadWorkItem::Blob {
                hash: h.clone(),
                raw_size: b.len() as u64,
                label: format!("large-{h}.bin"),
                allow_zstd_codec: true,
            })
            .collect();
        let large_est_wire: u64 = {
            let cas = src_state.cas_snapshot().unwrap();
            large_items
                .iter()
                .map(|it| estimate_upload_item_wire_bytes(&cas, it))
                .sum()
        };

        let early_zip_cl = Arc::new(AtomicU64::new(0));
        let early_put_wire = Arc::new(AtomicU64::new(0));
        let early_done = Arc::new(tokio::sync::Notify::new());
        let ez = Arc::clone(&early_zip_cl);
        let ep = Arc::clone(&early_put_wire);
        let ed = Arc::clone(&early_done);
        let early_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let early_url = format!("http://{}", early_listener.local_addr().unwrap());
        let early_srv = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            loop {
                let Ok((mut sock, _)) = early_listener.accept().await else {
                    break;
                };
                let ez = Arc::clone(&ez);
                let ep = Arc::clone(&ep);
                let ed = Arc::clone(&ed);
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(4096);
                    let mut tmp = [0u8; 4096];
                    let hdr_end = loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
                    let first_line = hdr_str.lines().next().unwrap_or("");
                    let cl: u64 = hdr_str
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<u64>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if first_line.starts_with("POST /api/blobs/upload-bundle") {
                        ez.store(cl, Ordering::Relaxed);
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                            )
                            .await;
                        let _ = sock.flush().await;
                        // Keep socket open without reading the body until client finishes,
                        // avoiding Windows TCP RST on unread buffered bytes.
                        ed.notified().await;
                    } else if first_line.starts_with("PUT /api/blobs/") {
                        let mut got = (buf.len() - hdr_end) as u64;
                        while got < cl {
                            let n = sock.read(&mut tmp).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            got += n as u64;
                        }
                        ep.fetch_add(got, Ordering::Relaxed);
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                            .await;
                        let _ = sock.flush().await;
                        let _ = sock.shutdown().await;
                    }
                });
            }
        });

        let tid_early = "test-wire-early-404-fallback";
        src_state.transfers.start_task(
            tid_early,
            "nas_push",
            "test early 404 fallback",
            "upload",
            Some(large_est_wire),
            Some(large_items.len() as u64),
            None,
            false,
        );
        let mut tel_early = PushTelemetry {
            phase: "uploading",
            uploaded_items: 0,
            total_items: large_items.len() as u64,
            skipped_items: 0,
            uploaded_bytes: 0,
            wire_uploaded_bytes: 0,
            total_upload_bytes: large_total_raw,
            saved_bytes: 0,
            speed_bytes_per_sec: 0,
            current_item: String::new(),
        };
        let (ec, er, ecancel) = upload_items_concurrently(
            Arc::clone(&src_state),
            client,
            early_url,
            auth,
            large_items,
            None,
            &mut tel_early,
            None,
            Some(tid_early),
        )
        .await
        .unwrap();
        early_done.notify_waiters();
        assert!(!ecancel);
        assert_eq!(ec, 4);
        assert_eq!(er, large_total_raw);
        let zip_declared_len = early_zip_cl.load(Ordering::Relaxed);
        let put_actual = early_put_wire.load(Ordering::Relaxed);
        assert!(zip_declared_len > 256 * 1024);
        assert_eq!(put_actual, large_est_wire);

        let before_finish = src_state
            .transfers
            .snapshot_with_jobs(&[])
            .tasks
            .into_iter()
            .find(|t| t.id == tid_early)
            .expect("early 404 task present");
        let early_bundle_sent = before_finish.transferred_bytes.saturating_sub(put_actual);
        assert!(
            early_bundle_sent < zip_declared_len,
            "expected early 404 to stop before full ZIP: sent={early_bundle_sent}, zip_len={zip_declared_len}"
        );
        assert_eq!(before_finish.total_bytes, Some(before_finish.transferred_bytes));

        src_state
            .transfers
            .finish_task(tid_early, "succeeded", "done");
        let after_finish = src_state
            .transfers
            .snapshot_with_jobs(&[])
            .tasks
            .into_iter()
            .find(|t| t.id == tid_early)
            .expect("early 404 task present after finish");
        assert_eq!(after_finish.transferred_bytes, before_finish.transferred_bytes);
        assert_eq!(after_finish.total_bytes, Some(after_finish.transferred_bytes));

        early_srv.abort();
        fb_srv.abort();
        ok_srv.abort();
    }
}
