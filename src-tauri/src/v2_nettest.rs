use crate::service::{ApiError, AppState};
use crate::sync_client::{
    apply_remote_auth, detect_cloudflare_access_block, is_cf_access_url, preview_utf8,
    RemoteAuthHeaders,
};
use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

pub const MIN_SPEEDTEST_BYTES: u64 = 64 * 1024;
pub const MAX_SPEEDTEST_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024;
pub const DEFAULT_UPLOAD_BYTES: u64 = 2 * 1024 * 1024;
pub const DEFAULT_PROBE_COUNT: u32 = 5;
const PATTERN_CHUNK_SIZE: usize = 64 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTestQuery {
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadTestResponse {
    pub received_bytes: u64,
    pub elapsed_ms: f64,
    pub mbps: f64,
    pub mbytes_per_sec: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedtestRequest {
    pub remote_url: Option<String>,
    pub api_token: Option<String>,
    pub cf_access_client_id: Option<String>,
    pub cf_access_client_secret: Option<String>,
    pub probe_count: Option<u32>,
    pub download_bytes: Option<u64>,
    pub upload_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTestMetrics {
    pub bytes: u64,
    pub elapsed_ms: f64,
    pub mbps: f64,
    pub mbytes_per_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedtestResponse {
    pub ok: bool,
    pub remote_url: String,
    pub error: Option<String>,
    pub probe_count: u32,
    pub failed_probes: u32,
    pub min_ms: f64,
    pub avg_ms: f64,
    pub max_ms: f64,
    pub jitter_ms: f64,
    pub samples_ms: Vec<f64>,
    pub bandwidth_supported: bool,
    pub bandwidth_note: Option<String>,
    pub download: Option<TransferTestMetrics>,
    pub upload: Option<TransferTestMetrics>,
    pub network_tier: String,
    pub recommended_upload_mode: String,
    pub recommendation_reason: String,
    pub tested_at: String,
}

/// Precomputed 64 KiB incompressible xorshift64* chunk (~64 KiB RAM total, zero disk I/O).
fn incompressible_pattern_chunk() -> &'static Bytes {
    static CHUNK: OnceLock<Bytes> = OnceLock::new();
    CHUNK.get_or_init(|| {
        let mut buf = Vec::with_capacity(PATTERN_CHUNK_SIZE);
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        while buf.len() < PATTERN_CHUNK_SIZE {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let val = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            buf.extend_from_slice(&val.to_le_bytes());
        }
        buf.truncate(PATTERN_CHUNK_SIZE);
        Bytes::from(buf)
    })
}

struct RepeatingPatternStream {
    remaining: u64,
}

impl Stream for RepeatingPatternStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.remaining == 0 {
            return Poll::Ready(None);
        }
        let chunk = incompressible_pattern_chunk();
        let take = self.remaining.min(chunk.len() as u64) as usize;
        self.remaining -= take as u64;
        let out = if take == chunk.len() {
            chunk.clone()
        } else {
            chunk.slice(0..take)
        };
        Poll::Ready(Some(Ok(out)))
    }
}

fn build_upload_payload(total_bytes: u64) -> Vec<u8> {
    let target = total_bytes as usize;
    let pattern = incompressible_pattern_chunk();
    let mut out = Vec::with_capacity(target);
    while out.len() < target {
        let take = (target - out.len()).min(pattern.len());
        out.extend_from_slice(&pattern[..take]);
    }
    out
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn compute_metrics(bytes: u64, elapsed: Duration) -> TransferTestMetrics {
    let secs = elapsed.as_secs_f64().max(0.000_001);
    let elapsed_ms = round2(elapsed.as_secs_f64() * 1000.0);
    let mbytes_per_sec = round2((bytes as f64 / (1024.0 * 1024.0)) / secs);
    let mbps = round2((bytes as f64 * 8.0 / 1_000_000.0) / secs);
    TransferTestMetrics {
        bytes,
        elapsed_ms,
        mbps,
        mbytes_per_sec,
    }
}

fn validate_remote_http_url(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(ApiError::bad_request(
            "未配置远端 NAS 服务地址 (remoteUrl)，请先填写 NAS 地址。",
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_scheme = lower.starts_with("http://") || lower.starts_with("https://");
    let has_host = trimmed
        .split_once("://")
        .map(|(_, rest)| {
            let host = rest.split('/').next().unwrap_or("").trim();
            !host.is_empty() && !host.chars().any(char::is_whitespace)
        })
        .unwrap_or(false);
    if !has_scheme || !has_host {
        return Err(ApiError::bad_request_code(
            "INVALID_REMOTE_URL",
            format!("远端 NAS 地址 (remoteUrl) 必须以 http:// 或 https:// 开头并包含有效主机名: '{trimmed}'"),
        ));
    }
    Ok(trimmed.to_string())
}

fn classify_network(
    avg_ms: f64,
    download: Option<&TransferTestMetrics>,
    upload: Option<&TransferTestMetrics>,
    bandwidth_supported: bool,
) -> (String, String, String) {
    if bandwidth_supported {
        if let (Some(dl), Some(ul)) = (download, upload) {
            let min_bw = dl.mbps.min(ul.mbps);
            if avg_ms <= 25.0 && min_bw >= 80.0 {
                return (
                    "lan".to_string(),
                    "direct".to_string(),
                    format!(
                        "内网/高速直连（延迟 {avg_ms:.1} ms，下行 {:.1} Mbps / 上行 {:.1} Mbps），推荐使用直传模式",
                        dl.mbps, ul.mbps
                    ),
                );
            }
            if avg_ms <= 120.0 && ul.mbps >= 15.0 {
                return (
                    "good".to_string(),
                    "placeholder_first".to_string(),
                    format!(
                        "良好远程网络（延迟 {avg_ms:.1} ms，下行 {:.1} Mbps / 上行 {:.1} Mbps），推荐先创建占位符再后台传输",
                        dl.mbps, ul.mbps
                    ),
                );
            }
            return (
                "remote_slow".to_string(),
                "placeholder_first".to_string(),
                format!(
                    "远程高延迟或上行较慢（延迟 {avg_ms:.1} ms，下行 {:.1} Mbps / 上行 {:.1} Mbps），强烈推荐先占位符后同步模式",
                    dl.mbps, ul.mbps
                ),
            );
        }
    }

    if avg_ms <= 25.0 {
        (
            "lan".to_string(),
            "direct".to_string(),
            format!("仅延迟探测结果：延迟极低（{avg_ms:.1} ms），可尝试直传模式"),
        )
    } else if avg_ms <= 120.0 {
        (
            "good".to_string(),
            "placeholder_first".to_string(),
            format!("仅延迟探测结果：延迟中等（{avg_ms:.1} ms），推荐先占位符后同步模式"),
        )
    } else {
        (
            "remote_slow".to_string(),
            "placeholder_first".to_string(),
            format!("仅延迟探测结果：延迟较高（{avg_ms:.1} ms），强烈推荐先占位符后同步模式"),
        )
    }
}

/// Normal routes (`GET /api/v2/net/download-test`, `POST /api/v2/mirror/speedtest`).
pub fn nettest_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v2/net/download-test", get(handle_download_test))
        .route("/api/v2/mirror/speedtest", post(handle_mirror_speedtest))
}

/// High-throughput upload test route mounted inside `blob_routes` (`DefaultBodyLimit::disable()`).
pub fn nettest_upload_routes() -> Router<Arc<AppState>> {
    Router::new().route("/api/v2/net/upload-test", post(handle_upload_test))
}

async fn handle_download_test(Query(query): Query<DownloadTestQuery>) -> Response {
    let bytes = query
        .bytes
        .unwrap_or(DEFAULT_DOWNLOAD_BYTES)
        .clamp(MIN_SPEEDTEST_BYTES, MAX_SPEEDTEST_BYTES);

    let body = Body::from_stream(RepeatingPatternStream { remaining: bytes });
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            ),
            (
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&bytes.to_string())
                    .unwrap_or_else(|_| HeaderValue::from_static("0")),
            ),
        ],
        body,
    )
        .into_response()
}

async fn handle_upload_test(headers: HeaderMap, body: Body) -> Result<Json<UploadTestResponse>, ApiError> {
    if let Some(cl) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        if cl > MAX_SPEEDTEST_BYTES {
            return Err(ApiError {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                message: format!(
                    "测速上传体积超过上限（最大 {} MiB，收到 {} 字节）",
                    MAX_SPEEDTEST_BYTES / (1024 * 1024),
                    cl
                ),
                error_code: Some("PAYLOAD_TOO_LARGE"),
                extra: None,
            });
        }
    }

    let started = Instant::now();
    let mut received_bytes: u64 = 0;
    let mut stream = std::pin::pin!(body.into_data_stream());
    while let Some(next) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match next {
            Ok(chunk) => {
                received_bytes = received_bytes.saturating_add(chunk.len() as u64);
                if received_bytes > MAX_SPEEDTEST_BYTES {
                    return Err(ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: format!(
                            "测速上传体积超过上限（最大 {} MiB）",
                            MAX_SPEEDTEST_BYTES / (1024 * 1024)
                        ),
                        error_code: Some("PAYLOAD_TOO_LARGE"),
                        extra: None,
                    });
                }
            }
            Err(err) => {
                return Err(ApiError::bad_request(format!(
                    "测速上传流读取失败: {err}"
                )));
            }
        }
    }

    let metrics = compute_metrics(received_bytes, started.elapsed());
    Ok(Json(UploadTestResponse {
        received_bytes,
        elapsed_ms: metrics.elapsed_ms,
        mbps: metrics.mbps,
        mbytes_per_sec: metrics.mbytes_per_sec,
    }))
}

fn resolve_speedtest_target(
    state: &AppState,
    req: &SpeedtestRequest,
) -> Result<(String, RemoteAuthHeaders), ApiError> {
    let settings = state.get_settings()?;
    let (mirror_url, mirror_token, mirror_cf_id, mirror_cf_secret) =
        crate::v2_mirror::load_mirror_remote_auth(state);

    let raw_url = req
        .remote_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let m = mirror_url.trim();
            if m.is_empty() { None } else { Some(m) }
        })
        .unwrap_or_else(|| settings.remote_vault_url.trim());
    let base_url = validate_remote_http_url(raw_url)?;

    let api_token = req
        .api_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or(mirror_token)
        .or_else(|| {
            let t = settings.remote_api_token.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        });

    let cf_access_client_id = req
        .cf_access_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or(mirror_cf_id)
        .or_else(|| {
            settings
                .extra
                .get("cfAccessClientId")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });

    let cf_access_client_secret = req
        .cf_access_client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("****"))
        .map(ToOwned::to_owned)
        .or(mirror_cf_secret)
        .or_else(|| {
            settings
                .extra
                .get("cfAccessClientSecret")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });

    Ok((
        base_url.clone(),
        RemoteAuthHeaders {
            api_token,
            cf_access_client_id,
            cf_access_client_secret,
            session_cookie: None,
        }
        .with_session_for_url(state, &base_url),
    ))
}

pub async fn run_nas_speedtest(
    state: Arc<AppState>,
    req: SpeedtestRequest,
) -> Result<SpeedtestResponse, ApiError> {
    let st_cfg = Arc::clone(&state);
    let req_clone = req.clone();
    let (base_url, auth) = tokio::task::spawn_blocking(move || resolve_speedtest_target(&st_cfg, &req_clone))
        .await
        .map_err(|e| ApiError::internal(format!("Speedtest config join error: {e}")))??;

    let probe_count = req.probe_count.unwrap_or(DEFAULT_PROBE_COUNT).clamp(1, 10);
    let download_bytes = req
        .download_bytes
        .unwrap_or(DEFAULT_DOWNLOAD_BYTES)
        .clamp(MIN_SPEEDTEST_BYTES, MAX_SPEEDTEST_BYTES);
    let upload_bytes = req
        .upload_bytes
        .unwrap_or(DEFAULT_UPLOAD_BYTES)
        .clamp(MIN_SPEEDTEST_BYTES, MAX_SPEEDTEST_BYTES);

    let client = reqwest::Client::builder()
        .redirect(crate::sync_client::same_origin_redirect_policy())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| ApiError::internal(format!("Speedtest HTTP client error: {e}")))?;

    // 1. RTT Probes (GET /api/health)
    let mut samples_ms = Vec::with_capacity(probe_count as usize);
    let mut failed_probes: u32 = 0;
    let mut last_probe_err: Option<String> = None;

    for _ in 0..probe_count {
        let t0 = Instant::now();
        let probe_res = apply_remote_auth(
            client
                .get(format!("{base_url}/api/health"))
                .timeout(Duration::from_secs(10)),
            &auth,
        )
        .send()
        .await;
        match probe_res {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let final_url = resp.url().to_string();
                let is_html = ct.to_ascii_lowercase().contains("text/html");
                if resp.status().is_success() && !is_html && !is_cf_access_url(&final_url) {
                    let elapsed = round2(t0.elapsed().as_secs_f64() * 1000.0);
                    // Drain tiny health body cleanly so connection is reused via keep-alive
                    let _ = resp.bytes().await;
                    samples_ms.push(elapsed);
                } else {
                    let preview = resp
                        .bytes()
                        .await
                        .map(|b| preview_utf8(&b, 4096))
                        .unwrap_or_default();
                    if let Some(cf_msg) =
                        detect_cloudflare_access_block(code, &ct, &final_url, &preview)
                    {
                        return Ok(SpeedtestResponse {
                            ok: false,
                            remote_url: base_url,
                            error: Some(cf_msg),
                            probe_count,
                            failed_probes: failed_probes + 1,
                            min_ms: 0.0,
                            avg_ms: 0.0,
                            max_ms: 0.0,
                            jitter_ms: 0.0,
                            samples_ms,
                            bandwidth_supported: false,
                            bandwidth_note: None,
                            download: None,
                            upload: None,
                            network_tier: "remote_slow".to_string(),
                            recommended_upload_mode: "placeholder_first".to_string(),
                            recommendation_reason:
                                "远端请求被 Cloudflare Access 拦截，请配置 Service Token 或 Bypass 策略"
                                    .to_string(),
                            tested_at: Utc::now().to_rfc3339(),
                        });
                    }
                    failed_probes += 1;
                    last_probe_err = Some(if is_html {
                        format!("远端返回 HTML 页面而非健康检查 JSON (HTTP {code})")
                    } else {
                        format!("HTTP {code}")
                    });
                }
            }
            Err(e) => {
                failed_probes += 1;
                last_probe_err = Some(e.to_string());
            }
        }
    }

    if samples_ms.is_empty() {
        return Ok(SpeedtestResponse {
            ok: false,
            remote_url: base_url,
            error: Some(format!(
                "无法探测远端 NAS 延迟: {}",
                last_probe_err.unwrap_or_else(|| "全部探测请求失败".to_string())
            )),
            probe_count,
            failed_probes,
            min_ms: 0.0,
            avg_ms: 0.0,
            max_ms: 0.0,
            jitter_ms: 0.0,
            samples_ms,
            bandwidth_supported: false,
            bandwidth_note: None,
            download: None,
            upload: None,
            network_tier: "remote_slow".to_string(),
            recommended_upload_mode: "placeholder_first".to_string(),
            recommendation_reason: "远端节点当前不可达，请检查地址、令牌或 Cloudflare Access 配置".to_string(),
            tested_at: Utc::now().to_rfc3339(),
        });
    }

    let min_ms = round2(samples_ms.iter().copied().fold(f64::INFINITY, f64::min));
    let max_ms = round2(samples_ms.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let avg_ms = round2(samples_ms.iter().sum::<f64>() / samples_ms.len() as f64);
    let jitter_ms = if samples_ms.len() >= 2 {
        let sum_diff: f64 = samples_ms
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .sum();
        round2(sum_diff / (samples_ms.len() - 1) as f64)
    } else {
        0.0
    };

    // 2. Download Bandwidth Test (GET /api/v2/net/download-test?bytes=...)
    let mut bandwidth_supported = true;
    let mut bandwidth_note: Option<String> = None;
    let mut download_metrics: Option<TransferTestMetrics> = None;
    let mut upload_metrics: Option<TransferTestMetrics> = None;
    let mut err_msg: Option<String> = None;

    let dl_started = Instant::now();
    match apply_remote_auth(
        client
            .get(format!("{base_url}/api/v2/net/download-test?bytes={download_bytes}"))
            .timeout(Duration::from_secs(60)),
        &auth,
    )
    .send()
    .await
    {
        Ok(mut resp) => {
            let code = resp.status().as_u16();
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let final_url = resp.url().to_string();
            let is_html = ct.to_ascii_lowercase().contains("text/html");
            if is_html || is_cf_access_url(&final_url) || matches!(code, 302 | 303 | 401 | 403) {
                let preview = resp
                    .bytes()
                    .await
                    .map(|b| preview_utf8(&b, 4096))
                    .unwrap_or_default();
                bandwidth_supported = false;
                if let Some(cf_msg) =
                    detect_cloudflare_access_block(code, &ct, &final_url, &preview)
                {
                    err_msg = Some(cf_msg);
                } else {
                    err_msg = Some(format!(
                        "带宽测速鉴权失败 (HTTP {code})，请检查 API 令牌或 Cloudflare Access 凭证"
                    ));
                }
            } else if matches!(code, 404 | 405 | 501) {
                bandwidth_supported = false;
                bandwidth_note = Some(format!(
                    "远端节点版本较旧，不支持带宽测速接口 (HTTP {code})，已降级为延迟探测"
                ));
            } else if !resp.status().is_success() {
                bandwidth_supported = false;
                bandwidth_note = Some(format!("下载测速失败 (HTTP {code})"));
            } else {
                const MAX_DOWNLOAD_READ_BYTES: u64 = MAX_SPEEDTEST_BYTES + 1_048_576;
                let mut total: u64 = 0;
                let mut exceeded = false;
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            total = total.saturating_add(chunk.len() as u64);
                            if total > MAX_DOWNLOAD_READ_BYTES {
                                exceeded = true;
                                bandwidth_supported = false;
                                err_msg = Some(format!(
                                    "远端下载测速响应超过安全上限（>{} MiB），已中止",
                                    MAX_DOWNLOAD_READ_BYTES / (1024 * 1024)
                                ));
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(e) => {
                            bandwidth_note = Some(format!("下载测速中断: {e}"));
                            break;
                        }
                    }
                }
                if !exceeded && total > 0 {
                    download_metrics = Some(compute_metrics(total, dl_started.elapsed()));
                }
            }
        }
        Err(e) => {
            bandwidth_supported = false;
            bandwidth_note = Some(format!("下载测速请求失败: {e}"));
        }
    }

    // 3. Upload Bandwidth Test (POST /api/v2/net/upload-test)
    if bandwidth_supported {
        let payload = build_upload_payload(upload_bytes);
        let ul_started = Instant::now();
        match apply_remote_auth(
            client
                .post(format!("{base_url}/api/v2/net/upload-test"))
                .header("Content-Type", "application/octet-stream")
                .body(payload)
                .timeout(Duration::from_secs(60)),
            &auth,
        )
        .send()
        .await
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let final_url = resp.url().to_string();
                let is_html = ct.to_ascii_lowercase().contains("text/html");
                if is_html || is_cf_access_url(&final_url) || matches!(code, 302 | 303 | 401 | 403) {
                    let preview = resp
                        .bytes()
                        .await
                        .map(|b| preview_utf8(&b, 4096))
                        .unwrap_or_default();
                    bandwidth_supported = false;
                    if let Some(cf_msg) =
                        detect_cloudflare_access_block(code, &ct, &final_url, &preview)
                    {
                        err_msg = Some(cf_msg);
                    } else {
                        err_msg = Some(format!(
                            "上传测速鉴权失败 (HTTP {code})，请检查 API 令牌或 Cloudflare Access 凭证"
                        ));
                    }
                } else if matches!(code, 404 | 405 | 501) {
                    bandwidth_supported = false;
                    bandwidth_note = Some(format!(
                        "远端节点版本较旧，不支持上传测速接口 (HTTP {code})，已降级为延迟探测"
                    ));
                } else if !resp.status().is_success() {
                    bandwidth_note = Some(format!("上传测速失败 (HTTP {code})"));
                } else {
                    let elapsed = ul_started.elapsed();
                    let server_received = resp
                        .json::<UploadTestResponse>()
                        .await
                        .ok()
                        .map(|r| r.received_bytes)
                        .unwrap_or(upload_bytes);
                    upload_metrics = Some(compute_metrics(server_received, elapsed));
                }
            }
            Err(e) => {
                bandwidth_note = Some(format!("上传测速请求失败: {e}"));
            }
        }
    }

    let (network_tier, recommended_upload_mode, recommendation_reason) = classify_network(
        avg_ms,
        download_metrics.as_ref(),
        upload_metrics.as_ref(),
        bandwidth_supported && download_metrics.is_some() && upload_metrics.is_some(),
    );

    Ok(SpeedtestResponse {
        ok: err_msg.is_none(),
        remote_url: base_url,
        error: err_msg,
        probe_count,
        failed_probes,
        min_ms,
        avg_ms,
        max_ms,
        jitter_ms,
        samples_ms,
        bandwidth_supported,
        bandwidth_note,
        download: download_metrics,
        upload: upload_metrics,
        network_tier,
        recommended_upload_mode,
        recommendation_reason,
        tested_at: Utc::now().to_rfc3339(),
    })
}

async fn handle_mirror_speedtest(
    State(state): State<Arc<AppState>>,
    body: Option<Json<SpeedtestRequest>>,
) -> Result<Json<SpeedtestResponse>, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let res = run_nas_speedtest(state, req).await?;
    Ok(Json(res))
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn pattern_chunk_is_deterministic_and_64k() {
        let a = incompressible_pattern_chunk();
        let b = incompressible_pattern_chunk();
        assert_eq!(a.len(), PATTERN_CHUNK_SIZE);
        assert_eq!(a.as_ref(), b.as_ref());
        // Not all zeros / trivial bytes
        assert!(a.iter().take(64).any(|&x| x != 0));
        assert!(a.windows(2).take(64).any(|w| w[0] != w[1]));
    }

    #[test]
    fn classifies_network_tiers_properly() {
        let fast_dl = TransferTestMetrics {
            bytes: 4_194_304,
            elapsed_ms: 100.0,
            mbps: 335.5,
            mbytes_per_sec: 40.0,
        };
        let fast_ul = TransferTestMetrics {
            bytes: 2_097_152,
            elapsed_ms: 100.0,
            mbps: 167.8,
            mbytes_per_sec: 20.0,
        };
        let (tier, mode, _) = classify_network(5.0, Some(&fast_dl), Some(&fast_ul), true);
        assert_eq!(tier, "lan");
        assert_eq!(mode, "direct");

        let mid_ul = TransferTestMetrics {
            bytes: 2_097_152,
            elapsed_ms: 500.0,
            mbps: 33.5,
            mbytes_per_sec: 4.0,
        };
        let (tier, mode, _) = classify_network(50.0, Some(&fast_dl), Some(&mid_ul), true);
        assert_eq!(tier, "good");
        assert_eq!(mode, "placeholder_first");

        let slow_ul = TransferTestMetrics {
            bytes: 2_097_152,
            elapsed_ms: 4000.0,
            mbps: 4.2,
            mbytes_per_sec: 0.5,
        };
        let (tier, mode, _) = classify_network(180.0, Some(&fast_dl), Some(&slow_ul), true);
        assert_eq!(tier, "remote_slow");
        assert_eq!(mode, "placeholder_first");
    }
}
