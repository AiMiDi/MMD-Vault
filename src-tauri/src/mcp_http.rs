use crate::service::{ApiError, AppState};
use crate::sync_client::RemoteAuthHeaders;
use crate::v2_parts::SearchPartsQuery;
use crate::v2_references::ListReferencesQuery;
use crate::v2_skills::{
    compute_budget_sync, create_skill_rating_sync, encode_base64, get_skill_detail_sync,
    get_skills_manifest_sync, iterate_skill_sync, list_candidates_sync, list_lessons_sync,
    list_skill_updates_sync, list_skills_sync, read_skill_file_sync, record_lesson_sync,
    review_candidate_sync, run_blocking_skill, upsert_skill_detail_sync,
    CreateSkillRatingHttpRequest, IterateSkillPatchFile, IterateSkillRequest,
    RecordLessonHttpRequest, ReviewCandidateHttpRequest, UpsertSkillHttpRequest,
};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use futures_core::Stream;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::time::{interval_at, Instant as TokioInstant, Interval};
use uuid::Uuid;

const MCP_DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const MCP_COMPAT_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_SESSION_HEADER: &str = "mcp-session-id";
const MCP_SESSION_TTL: Duration = Duration::from_secs(2 * 60 * 60);
const MCP_MAX_SESSIONS: usize = 256;
const MCP_BODY_LIMIT: usize = 16 * 1024 * 1024;
const MCP_SSE_KEEPALIVE_SECS: u64 = 25;
const MCP_HOP_HEADER: &str = "x-vault-mcp-hop";
const MCP_UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MCP_UPSTREAM_TIMEOUT: Duration = Duration::from_secs(20);
const MCP_UPSTREAM_MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MCP_WRITE_THROUGH_ABORT_PREFIX: &str = "边缘节点写穿主 NAS 失败，已中止以防数据冲突";

// -----------------------------------------------------------------------------
// Edge-Mirror MCP Acceleration & Anti-Loop Forwarding Helpers
// -----------------------------------------------------------------------------

fn has_mcp_hop_header(headers: &HeaderMap) -> bool {
    headers
        .get_all(MCP_HOP_HEADER)
        .iter()
        .any(|v| v.to_str().ok().map(|s| !s.trim().is_empty()).unwrap_or(false))
}

fn is_self_loopback_origin(url: &str, self_port: u16) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let default_port = if scheme == "https" { 443 } else { 80 };
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        match after_bracket.split_once(']') {
            Some((ipv6, tail)) => {
                let p = tail
                    .strip_prefix(':')
                    .and_then(|ps| ps.parse::<u16>().ok())
                    .unwrap_or(default_port);
                (ipv6.to_ascii_lowercase(), p)
            }
            None => return false,
        }
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        if let Ok(p) = ps.parse::<u16>() {
            (h.to_ascii_lowercase(), p)
        } else {
            (authority.to_ascii_lowercase(), default_port)
        }
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    let is_loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "0.0.0.0");
    is_loopback && port == self_port
}

fn resolve_mcp_edge_upstream(
    state: &AppState,
    headers: &HeaderMap,
) -> Option<(String, RemoteAuthHeaders)> {
    if state.runtime_mode() == "docker" {
        return None;
    }
    // Anti-loop guard: never forward a request that already hopped from another MCP node.
    if has_mcp_hop_header(headers) {
        return None;
    }
    let cfg = state.lock_engine().ok()?.get_edge_mirror_config().ok()?;
    if !matches!(cfg.mode, vault_core::EdgeMirrorMode::EdgeMirror) {
        return None;
    }
    let (base_url, auth, _node) = crate::v2_mirror::resolve_remote_tool_endpoint(state);
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if is_self_loopback_origin(trimmed, state.actual_http_port()) {
        return None;
    }
    Some((trimmed.to_string(), auth))
}

fn mcp_upstream_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(crate::sync_client::same_origin_redirect_policy())
                .connect_timeout(MCP_UPSTREAM_CONNECT_TIMEOUT)
                .timeout(MCP_UPSTREAM_TIMEOUT)
                .build()
                .map_err(|e| format!("初始化边缘回源 HTTP 客户端失败: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

async fn forward_mcp_jsonrpc_to_upstream(
    base_url: &str,
    auth: &RemoteAuthHeaders,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let url = format!("{}/mcp", base_url.trim_end_matches('/'));
    if crate::sync_client::is_cf_access_url(&url) {
        return Err(
            "远端 MCP 地址指向 Cloudflare Access 登录页，请配置正确的 NAS 地址与 Service Token。"
                .to_string(),
        );
    }
    let client = mcp_upstream_client()?;
    let payload = json!({
        "jsonrpc": "2.0",
        "id": Uuid::new_v4().to_string(),
        "method": method,
        "params": params,
    });
    let req = crate::sync_client::apply_remote_auth(
        client
            .post(&url)
            .header(MCP_HOP_HEADER, "1")
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&payload),
        auth,
    );
    let mut resp = req
        .send()
        .await
        .map_err(|e| format!("连接主 NAS MCP 失败: {e}"))?;

    let status = resp.status();
    let final_url = resp.url().as_str().to_string();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    if crate::sync_client::is_cf_access_url(&final_url) {
        return Err(
            "远端 MCP 请求被重定向到 Cloudflare Access 登录页，请配置 CF-Access Service Token。"
                .to_string(),
        );
    }

    if let Some(cl) = resp.content_length() {
        if cl > MCP_UPSTREAM_MAX_RESPONSE_BYTES as u64 {
            return Err(format!(
                "远端 MCP 响应体超过上限 ({cl} bytes > {MCP_UPSTREAM_MAX_RESPONSE_BYTES} bytes)"
            ));
        }
    }

    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取主 NAS MCP 响应失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > MCP_UPSTREAM_MAX_RESPONSE_BYTES {
            return Err(format!(
                "远端 MCP 响应体超过上限 ({MCP_UPSTREAM_MAX_RESPONSE_BYTES} bytes)"
            ));
        }
        buf.extend_from_slice(&chunk);
    }

    let preview = crate::sync_client::preview_utf8(&buf, 4096);
    if let Some(cf_msg) = crate::sync_client::detect_cloudflare_access_block(
        status.as_u16(),
        &content_type,
        &final_url,
        &preview,
    ) {
        return Err(cf_msg);
    }

    if !status.is_success() {
        let snippet = preview.trim();
        return Err(if snippet.is_empty() {
            format!("主 NAS MCP 返回 HTTP {}", status.as_u16())
        } else {
            format!("主 NAS MCP 返回 HTTP {}: {snippet}", status.as_u16())
        });
    }

    let body_val: Value = serde_json::from_slice(&buf)
        .map_err(|e| format!("解析主 NAS MCP JSON-RPC 响应失败: {e}"))?;
    if let Some(err_obj) = body_val.get("error").filter(|v| !v.is_null()) {
        let msg = err_obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("未知远端 JSON-RPC 错误");
        return Err(msg.to_string());
    }
    body_val
        .get("result")
        .cloned()
        .ok_or_else(|| "主 NAS MCP 响应缺少 result 字段".to_string())
}

fn is_tool_result_error(val: &Value) -> bool {
    val.get("isError").and_then(Value::as_bool).unwrap_or(false)
}

fn is_catalog_read_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "list_skill_updates"
            | "skills_list"
            | "skills_manifest"
            | "list_tool_bundles"
            | "list_projects"
            | "vault_list_assets"
            | "vault_search_parts"
            | "vault_list_references"
            | "search_lessons"
            | "list_lesson_candidates"
    )
}

fn is_empty_catalog_tool_result(tool_name: &str, val: &Value) -> bool {
    // Only allow fallback for the 10 read-only catalog tools; node-local operational
    // tools (mirror_trigger_sync, mirror_status, vault_health, etc.) must NEVER forward.
    if !is_catalog_read_tool(tool_name) {
        return false;
    }
    if is_tool_result_error(val) {
        return true;
    }
    let sc = val.get("structuredContent");
    match tool_name {
        "list_skill_updates" => sc
            .and_then(|v| v.get("totalSkills"))
            .and_then(Value::as_u64)
            == Some(0),
        "skills_list" => sc
            .map(|v| {
                v.get("total").and_then(Value::as_u64) == Some(0)
                    || v.get("skills")
                        .and_then(Value::as_array)
                        .map(Vec::is_empty)
                        .unwrap_or(false)
            })
            .unwrap_or(false),
        "skills_manifest" => sc
            .and_then(|v| v.get("skills"))
            .and_then(Value::as_array)
            .map(Vec::is_empty)
            .unwrap_or(false),
        "list_tool_bundles" => {
            if let Some(v) = sc {
                v.get("total").and_then(Value::as_u64) == Some(0)
                    || v.get("bundles")
                        .and_then(Value::as_array)
                        .map(Vec::is_empty)
                        .unwrap_or(false)
                    || v.get("items")
                        .and_then(Value::as_array)
                        .map(Vec::is_empty)
                        .unwrap_or(false)
            } else if let Some(text) = val
                .get("content")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)
            {
                serde_json::from_str::<Value>(text)
                    .ok()
                    .and_then(|parsed| parsed.as_array().map(Vec::is_empty))
                    .unwrap_or(false)
            } else {
                false
            }
        }
        "list_projects" => sc
            .map(|v| {
                v.get("total").and_then(Value::as_u64) == Some(0)
                    || v.get("projects")
                        .and_then(Value::as_array)
                        .map(Vec::is_empty)
                        .unwrap_or(false)
            })
            .unwrap_or(false),
        "vault_list_assets" | "vault_search_parts" | "vault_list_references"
        | "search_lessons" | "list_lesson_candidates" => sc
            .and_then(|v| v.get("total"))
            .and_then(Value::as_u64)
            == Some(0),
        _ => false,
    }
}

fn is_single_item_miss_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "skills_get"
            | "skills_read_file"
            | "vault_get_asset_graph"
            | "vault_get_commit_manifest"
            | "vault_resolve_ref"
            | "get_tool_bundle"
            | "get_project"
            | "compare_project_revisions"
    )
}

fn is_write_through_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "record_lesson"
            | "rate_skill"
            | "iterate_skill"
            | "review_lesson_candidate"
            | "skills_upsert"
            | "upsert_project_reference"
            | "manage_project_version"
    )
}

fn validate_write_tool_args(tool_name: &str, args: &Value) -> Result<(), (i32, String)> {
    match tool_name {
        "record_lesson" => {
            let _ = req_str_arg(args, "title")?;
            let _ = req_str_arg(args, "problem")?;
            let _ = req_str_arg(args, "solution")?;
        }
        "rate_skill" => {
            let _ = req_str_arg(args, "slug")?;
            let score_u64 = args
                .get("score")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    (-32602, "Missing or invalid required argument 'score'".to_string())
                })?;
            if !(1..=5).contains(&score_u64) {
                return Err((-32602, "Invalid 'score': expected integer 1..=5".to_string()));
            }
            if let Some(v) = args.get("revisionNo").filter(|v| !v.is_null()) {
                if !matches!(v.as_u64(), Some(n) if n >= 1) {
                    return Err((
                        -32602,
                        "Invalid 'revisionNo': expected integer >= 1".to_string(),
                    ));
                }
            }
        }
        "iterate_skill" => {
            let _ = req_str_arg(args, "slug")?;
            let _ = req_str_arg(args, "changelog")?;
            if let Some(v) = args.get("expectedRevisionNo").filter(|v| !v.is_null()) {
                if !matches!(v.as_u64(), Some(n) if n >= 1) {
                    return Err((
                        -32602,
                        "Invalid 'expectedRevisionNo': expected integer >= 1".to_string(),
                    ));
                }
            }
            match args.get("patchFiles") {
                None | Some(Value::Null) => {}
                Some(Value::Array(arr)) => {
                    for item in arr {
                        let _ = req_str_arg(item, "relPath")?;
                        if item.get("content").and_then(Value::as_str).is_none() {
                            return Err((
                                -32602,
                                "patchFiles item missing string 'content'".to_string(),
                            ));
                        }
                    }
                }
                Some(_) => {
                    return Err((-32602, "Invalid 'patchFiles': expected array".to_string()));
                }
            }
        }
        "review_lesson_candidate" => {
            let _ = req_str_arg(args, "candidateId")?;
            let _ = req_str_arg(args, "action")?;
        }
        "skills_upsert" => {
            let _ = req_str_arg(args, "slug")?;
            let _ = req_str_arg(args, "skillMd")?;
        }
        "upsert_project_reference" => {
            let slug = req_str_arg(args, "projectSlug")?;
            if !vault_core::is_valid_project_slug(&slug) {
                return Err((-32602, format!("Invalid 'projectSlug': '{slug}'")));
            }
            let _ = req_str_arg(args, "refKind")?;
            if let Some(tt) = args.get("targetType").filter(|v| !v.is_null()) {
                let s = tt.as_str().ok_or_else(|| {
                    (-32602, "Invalid 'targetType': expected string".to_string())
                })?;
                if !vault_core::is_valid_project_ref_target_type(s.trim()) {
                    return Err((
                        -32602,
                        format!(
                            "Invalid 'targetType': '{s}' (expected one of {})",
                            vault_core::PROJECT_REF_TARGET_TYPES.join(", ")
                        ),
                    ));
                }
            }
            if let Some(id_val) = args.get("id").filter(|v| !v.is_null()) {
                if !id_val.is_string() {
                    return Err((-32602, "Invalid 'id': expected string".to_string()));
                }
            }
            if let Some(req_val) = args.get("required").filter(|v| !v.is_null()) {
                if !req_val.is_boolean() {
                    return Err((-32602, "Invalid 'required': expected boolean".to_string()));
                }
            }
        }
        "manage_project_version" => {
            let _ = parse_manage_project_version_args(args)?;
        }
        _ => {}
    }
    Ok(())
}

fn attach_mirror_edge_accel_info(
    state: &AppState,
    upstream: Option<&(String, RemoteAuthHeaders)>,
    val: &mut Value,
) {
    let Some(map) = val.as_object_mut() else {
        return;
    };
    let local_mcp_url = format!("http://127.0.0.1:{}/mcp", state.actual_http_port());
    if let Some((remote_base, _)) = upstream {
        map.insert(
            "mcpEdgeAcceleration".to_string(),
            json!({
                "enabled": true,
                "localMcpUrl": local_mcp_url,
                "remoteMcpUrl": format!("{}/mcp", remote_base.trim_end_matches('/')),
            }),
        );
    } else if state.runtime_mode() != "docker" {
        map.insert(
            "mcpEdgeAcceleration".to_string(),
            json!({
                "enabled": false,
                "localMcpUrl": local_mcp_url,
                "remoteMcpUrl": Value::Null,
            }),
        );
    }
}

fn annotate_local_offline_fallback(tool_res: Value, upstream_err: &str) -> Value {
    if is_tool_result_error(&tool_res) {
        return tool_res;
    }
    if let Some(mut obj) = tool_res.get("structuredContent").cloned() {
        if let Some(map) = obj.as_object_mut() {
            map.insert("servedBy".to_string(), json!("local_offline_fallback"));
            map.insert("upstreamError".to_string(), json!(upstream_err));
            return tool_ok_json(&obj);
        }
    }
    tool_res
}

// -----------------------------------------------------------------------------
// Bounded In-Memory Session Store (safe for 1 GiB RAM NAS)
// -----------------------------------------------------------------------------

fn session_store() -> &'static RwLock<HashMap<String, Instant>> {
    static STORE: OnceLock<RwLock<HashMap<String, Instant>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn create_mcp_session() -> String {
    let sid = Uuid::new_v4().to_string();
    let now = Instant::now();
    if let Ok(mut map) = session_store().write() {
        map.retain(|_, last_seen| now.duration_since(*last_seen) < MCP_SESSION_TTL);
        while map.len() >= MCP_MAX_SESSIONS {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, ts)| *ts)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            } else {
                break;
            }
        }
        map.insert(sid.clone(), now);
    }
    sid
}

fn touch_mcp_session(headers: &HeaderMap) -> Option<String> {
    let sid = headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let now = Instant::now();
    if let Ok(mut map) = session_store().write() {
        map.retain(|_, last_seen| now.duration_since(*last_seen) < MCP_SESSION_TTL);
        if let Some(ts) = map.get_mut(&sid) {
            *ts = now;
        }
    }
    Some(sid)
}

fn delete_mcp_session(headers: &HeaderMap) {
    let Some(sid) = headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    if let Ok(mut map) = session_store().write() {
        map.remove(sid);
    }
}

// -----------------------------------------------------------------------------
// Axum Router (mounted on BOTH /mcp and /api/mcp)
// -----------------------------------------------------------------------------

pub fn mcp_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/mcp",
            post(handle_mcp_post)
                .get(handle_mcp_get)
                .delete(handle_mcp_delete),
        )
        .route(
            "/api/mcp",
            post(handle_mcp_post)
                .get(handle_mcp_get)
                .delete(handle_mcp_delete),
        )
        .layer(DefaultBodyLimit::max(MCP_BODY_LIMIT))
}

struct SseKeepaliveStream {
    sent_initial: bool,
    ticker: Interval,
}

impl Stream for SseKeepaliveStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if !self.sent_initial {
            self.sent_initial = true;
            return Poll::Ready(Some(Ok(Bytes::from_static(b": connected\n\n"))));
        }
        match self.ticker.poll_tick(cx) {
            Poll::Ready(_) => Poll::Ready(Some(Ok(Bytes::from_static(b": ping\n\n")))),
            Poll::Pending => Poll::Pending,
        }
    }
}

async fn handle_mcp_get(headers: HeaderMap) -> Response {
    let wants_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(false);
    if !wants_sse {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "POST, DELETE")],
            "Use POST for JSON-RPC requests or Accept: text/event-stream for SSE keepalive",
        )
            .into_response();
    }

    let _ = touch_mcp_session(&headers);
    let period = Duration::from_secs(MCP_SSE_KEEPALIVE_SECS);
    let mut ticker = interval_at(TokioInstant::now() + period, period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let stream = SseKeepaliveStream {
        sent_initial: false,
        ticker,
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|e| ApiError::internal(format!("SSE error: {e}")).into_response())
}

async fn handle_mcp_delete(headers: HeaderMap) -> Response {
    delete_mcp_session(&headers);
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_mcp_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return jsonrpc_response(
                jsonrpc_error(Value::Null, -32700, format!("Parse error: {err}")),
                None,
            );
        }
    };

    let existing_session = touch_mcp_session(&headers);
    let upstream = resolve_mcp_edge_upstream(&state, &headers);

    if let Some(batch) = payload.as_array() {
        if batch.is_empty() {
            return jsonrpc_response(
                jsonrpc_error(Value::Null, -32600, "Invalid Request: empty batch"),
                existing_session.as_deref(),
            );
        }
        let mut out_items = Vec::new();
        let mut issued_session: Option<String> = existing_session;
        for msg in batch {
            let (resp_opt, sid) =
                dispatch_single_message(&state, upstream.as_ref(), msg.clone()).await;
            if sid.is_some() {
                issued_session = sid;
            }
            if let Some(resp) = resp_opt {
                out_items.push(resp);
            }
        }
        if out_items.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return jsonrpc_response(Value::Array(out_items), issued_session.as_deref());
    }

    let (resp_opt, new_session) =
        dispatch_single_message(&state, upstream.as_ref(), payload).await;
    match resp_opt {
        Some(resp) => {
            let sid = new_session.as_deref().or(existing_session.as_deref());
            jsonrpc_response(resp, sid)
        }
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn jsonrpc_response(body: Value, session_id: Option<&str>) -> Response {
    let encoded = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(sid) = session_id {
        if let Ok(val) = HeaderValue::from_str(sid) {
            builder = builder.header(MCP_SESSION_HEADER, val);
        }
    }
    builder
        .body(Body::from(encoded))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

async fn dispatch_single_message(
    state: &Arc<AppState>,
    upstream: Option<&(String, RemoteAuthHeaders)>,
    msg: Value,
) -> (Option<Value>, Option<String>) {
    let Some(obj) = msg.as_object() else {
        return (
            Some(jsonrpc_error(Value::Null, -32600, "Invalid Request")),
            None,
        );
    };

    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) if !m.is_empty() => m,
        _ => {
            return (
                Some(jsonrpc_error(
                    obj.get("id").cloned().unwrap_or(Value::Null),
                    -32600,
                    "Invalid Request: missing method",
                )),
                None,
            );
        }
    };

    let id_opt = obj.get("id").cloned();
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no `id` or `notifications/*`) -> 202 Accepted with no body
    if id_opt.is_none() || method.starts_with("notifications/") {
        return (None, None);
    }
    let id = id_opt.unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_DEFAULT_PROTOCOL_VERSION);
            let negotiated = if requested == MCP_COMPAT_PROTOCOL_VERSION {
                MCP_COMPAT_PROTOCOL_VERSION
            } else {
                MCP_DEFAULT_PROTOCOL_VERSION
            };
            let sid = create_mcp_session();
            let result = json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false },
                },
                "serverInfo": {
                    "name": "model-vault-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "Model Vault native Streamable HTTP MCP server providing SQL Skill Hub, Auto-Skill Lessons, Vault Asset/Part/Reference inspection, and Edge Mirror control.",
            });
            (Some(jsonrpc_ok(id, result)), Some(sid))
        }
        "ping" => (Some(jsonrpc_ok(id, json!({}))), None),
        "tools/list" => (
            Some(jsonrpc_ok(id, json!({ "tools": frozen_tool_definitions() }))),
            None,
        ),
        "tools/call" => {
            let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
                return (
                    Some(jsonrpc_error(id, -32602, "Missing required param 'name'")),
                    None,
                );
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_mcp_tool(state, upstream, tool_name, args).await {
                Ok(tool_res) => (Some(jsonrpc_ok(id, tool_res)), None),
                Err((code, msg)) => (Some(jsonrpc_error(id, code, msg)), None),
            }
        }
        "resources/list" => {
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let skills = list_skills_sync(&st, None, None, false, None)?;
                let resources: Vec<Value> = skills
                    .into_iter()
                    .map(|s| {
                        json!({
                            "uri": format!("skill://{}/SKILL.md", s.slug),
                            "name": s.name,
                            "description": s.description,
                            "mimeType": "text/markdown",
                        })
                    })
                    .collect();
                Ok(json!({ "resources": resources }))
            })
            .await;
            match res {
                Ok(val) => {
                    let local_empty = val
                        .get("resources")
                        .and_then(Value::as_array)
                        .map(Vec::is_empty)
                        .unwrap_or(false);
                    if local_empty {
                        if let Some((base_url, auth)) = upstream {
                            if let Ok(remote_val) = forward_mcp_jsonrpc_to_upstream(
                                base_url,
                                auth,
                                "resources/list",
                                json!({}),
                            )
                            .await
                            {
                                return (Some(jsonrpc_ok(id, remote_val)), None);
                            }
                        }
                    }
                    (Some(jsonrpc_ok(id, val)), None)
                }
                Err(err) => {
                    if let Some((base_url, auth)) = upstream {
                        if let Ok(remote_val) = forward_mcp_jsonrpc_to_upstream(
                            base_url,
                            auth,
                            "resources/list",
                            json!({}),
                        )
                        .await
                        {
                            return (Some(jsonrpc_ok(id, remote_val)), None);
                        }
                    }
                    (Some(jsonrpc_error(id, -32603, err.message)), None)
                }
            }
        }
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return (
                    Some(jsonrpc_error(id, -32602, "Missing required param 'uri'")),
                    None,
                );
            };
            match read_skill_resource(state, uri).await {
                Ok(val) => (Some(jsonrpc_ok(id, val)), None),
                Err((code, msg)) => {
                    if uri.starts_with("skill://") && code != -32602 {
                        if let Some((base_url, auth)) = upstream {
                            if let Ok(remote_val) = forward_mcp_jsonrpc_to_upstream(
                                base_url,
                                auth,
                                "resources/read",
                                json!({ "uri": uri }),
                            )
                            .await
                            {
                                return (Some(jsonrpc_ok(id, remote_val)), None);
                            }
                        }
                    }
                    (Some(jsonrpc_error(id, code, msg)), None)
                }
            }
        }
        "prompts/list" => (
            Some(jsonrpc_ok(
                id,
                json!({
                    "prompts": [
                        {
                            "name": "use_skill",
                            "description": "加载指定 Skill 的完整 SKILL.md 指导与文件清单",
                            "arguments": [
                                {
                                    "name": "slug",
                                    "description": "技能 slug（例如 model-vault、tressform）",
                                    "required": true
                                }
                            ]
                        }
                    ]
                }),
            )),
            None,
        ),
        "prompts/get" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if name != "use_skill" {
                return (
                    Some(jsonrpc_error(
                        id,
                        -32602,
                        format!("Unknown prompt: {name}"),
                    )),
                    None,
                );
            }
            let slug = params
                .get("arguments")
                .and_then(|a| a.get("slug"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            if slug.is_empty() {
                return (
                    Some(jsonrpc_error(
                        id,
                        -32602,
                        "Prompt 'use_skill' requires argument 'slug'",
                    )),
                    None,
                );
            }
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let detail = get_skill_detail_sync(&st, &slug, None, false)?;
                let mut file_lines = String::new();
                for f in &detail.files {
                    file_lines.push_str(&format!("- `{}` ({} bytes)\n", f.rel_path, f.raw_size));
                }
                let text = format!(
                    "# Skill: {} (`{}`)\nScope: {} | Revision: r{}\n\n{}\n\n## Companion Files\n{}",
                    detail.skill.name,
                    detail.skill.slug,
                    detail.skill.scope,
                    detail.skill.current_revision_no,
                    detail.skill_md.trim_end(),
                    if file_lines.is_empty() {
                        "(none)\n".to_string()
                    } else {
                        file_lines
                    }
                );
                Ok(json!({
                    "description": detail.skill.description,
                    "messages": [
                        {
                            "role": "user",
                            "content": {
                                "type": "text",
                                "text": text,
                            }
                        }
                    ]
                }))
            })
            .await;
            match res {
                Ok(val) => (Some(jsonrpc_ok(id, val)), None),
                Err(err) => {
                    if let Some((base_url, auth)) = upstream {
                        if let Ok(remote_val) = forward_mcp_jsonrpc_to_upstream(
                            base_url,
                            auth,
                            "prompts/get",
                            params.clone(),
                        )
                        .await
                        {
                            return (Some(jsonrpc_ok(id, remote_val)), None);
                        }
                    }
                    (Some(jsonrpc_error(id, -32603, err.message)), None)
                }
            }
        }
        other => (
            Some(jsonrpc_error(
                id,
                -32601,
                format!("Method not found: {other}"),
            )),
            None,
        ),
    }
}

async fn read_skill_resource(state: &Arc<AppState>, uri: &str) -> Result<Value, (i32, String)> {
    let Some(rest) = uri.strip_prefix("skill://") else {
        return Err((-32602, format!("Unsupported resource URI scheme: {uri}")));
    };
    let (slug, rel_path) = rest.split_once('/').ok_or_else(|| {
        (
            -32602,
            format!("Invalid skill resource URI '{uri}' (expected skill://<slug>/<rel_path>)"),
        )
    })?;
    let slug_owned = slug.trim().to_string();
    let rel_owned = rel_path.trim().to_string();
    let uri_owned = uri.to_string();
    let st = Arc::clone(state);
    let (rec, bytes) = run_blocking_skill(move || {
        let (rec, bytes, _, _) = read_skill_file_sync(&st, &slug_owned, &rel_owned, None)?;
        Ok((rec, bytes))
    })
    .await
    .map_err(|e| (-32603, e.message))?;

    if rec.is_text {
        if let Ok(text) = String::from_utf8(bytes.clone()) {
            return Ok(json!({
                "contents": [{
                    "uri": uri_owned,
                    "mimeType": rec.mime_type,
                    "text": text,
                }]
            }));
        }
    }
    Ok(json!({
        "contents": [{
            "uri": uri_owned,
            "mimeType": rec.mime_type,
            "blob": encode_base64(&bytes),
        }]
    }))
}

// -----------------------------------------------------------------------------
// 30 URL MCP Tools (Skills Hub, Ratings/Iteration, Vault, Mirror, Tools & Projects)
// -----------------------------------------------------------------------------

fn frozen_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "skills_list",
            "description": "搜索并列出 NAS SQLite 中的技能（支持 FTS5 + 中文混合检索）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键词（支持中文和英文）" },
                    "scope": { "type": "string", "description": "作用域过滤（如 blender-workspace、global）" },
                    "includeDeleted": { "type": "boolean", "description": "是否包含已软删除的技能" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "skills_get",
            "description": "获取指定技能的 SKILL.md 正文、文件列表与修订历史",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "技能 slug" }
                },
                "required": ["slug"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "skills_read_file",
            "description": "读取技能包内指定相对路径文件（references/、scripts/ 等）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "技能 slug" },
                    "path": { "type": "string", "description": "技能包内相对路径" }
                },
                "required": ["slug", "path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "skills_upsert",
            "description": "新增或更新技能并生成新修订版本（支持乐观并发检查）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "技能 slug" },
                    "scope": { "type": "string", "description": "作用域" },
                    "skillMd": { "type": "string", "description": "完整的 SKILL.md 内容" },
                    "changelog": { "type": "string", "description": "修订说明" },
                    "expectedRevisionNo": { "type": "integer", "description": "期望当前修订号（乐观并发检查）" },
                    "force": { "type": "boolean", "description": "强制覆盖并发检查" }
                },
                "required": ["slug", "skillMd"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "skills_manifest",
            "description": "获取技能包内容哈希与文件清单，用于多端增量同步",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "description": "作用域过滤" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "search_lessons",
            "description": "按问题/报错签名混合检索历史经验（自动递增 hitCount）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键词或报错签名" },
                    "scope": { "type": "string", "description": "作用域" },
                    "tier": { "type": "string", "enum": ["memory", "rule", "skill"] },
                    "includeGlobal": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "record_lesson",
            "description": "记录经验：memory 直入库，rule/skill 自动进入待审核候选队列",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "problem": { "type": "string" },
                    "solution": { "type": "string" },
                    "errorSignature": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "scope": { "type": "string" },
                    "tier": { "type": "string", "enum": ["memory", "rule", "skill"] }
                },
                "required": ["title", "problem", "solution"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_lesson_candidates",
            "description": "列出待审核或已处理的经验候选条目",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["pending", "approved_memory", "approved_rule", "approved_skill", "rejected", "all"]
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "review_lesson_candidate",
            "description": "批准或忽略经验候选（可指定目标层级）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "candidateId": { "type": "string" },
                    "action": { "type": "string", "enum": ["approve", "reject"] },
                    "targetTier": { "type": "string", "enum": ["memory", "rule", "skill"] },
                    "note": { "type": "string" }
                },
                "required": ["candidateId", "action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_repo_rules_budget",
            "description": "统计技能与规则的字节数与 CJK 感知 Token 预算",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_health",
            "description": "查询模型仓库服务健康度与运行模式",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_list_assets",
            "description": "列出角色/皮肤/服装资产清单",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_get_asset_graph",
            "description": "获取资产分支 DAG 与提交同步状态",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "assetId": { "type": "string" }
                },
                "required": ["assetId"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_get_commit_manifest",
            "description": "获取提交文件清单与 BLAKE3 校验信息",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "commitId": { "type": "string" }
                },
                "required": ["commitId"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_resolve_ref",
            "description": "解析 mv://... AI 引用到具体资产/版本/文件",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string" }
                },
                "required": ["ref"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_search_parts",
            "description": "按槽位/关键词检索已索引的模型部件",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "slot": { "type": "string" },
                    "assetId": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_list_references",
            "description": "检索角色设定图与三视图参考库",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "character": { "type": "string" },
                    "skin": { "type": "string" },
                    "refType": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vault_list_placeholders",
            "description": "查看正在上传中的占位快照队列",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "mirror_status",
            "description": "查看多地边缘镜像节点状态与缓存占用",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "mirror_trigger_sync",
            "description": "手动触发双向元数据/技能/固定资产同步",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["both", "push", "pull"] },
                    "includeSkills": { "type": "boolean" },
                    "hydratePinned": { "type": "boolean" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_tool_bundles",
            "description": "列出已归档的 PmxEditor / Blender 工具与插件套件",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["pmxeditor_full", "pmxeditor_plugins", "blender_addons", "custom_tool"],
                        "description": "按套件类型过滤"
                    },
                    "includeDeleted": {
                        "type": "boolean",
                        "description": "是否包含已删除的套件"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_tool_bundle",
            "description": "获取指定工具/插件套件的详情、文件清单与修订历史",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "工具套件 slug" },
                    "revisionNo": { "type": "integer", "minimum": 1, "description": "可选：查看指定修订号" }
                },
                "required": ["slug"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_skill_updates",
            "description": "获取近期技能更新动态与低分待迭代技能列表（紧凑 Token 输出）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "description": "可选：按作用域过滤" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "返回条数上限（默认 20）" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "rate_skill",
            "description": "使用技能后提交 1-5 星质量评分与客观反馈，用于标记低分待迭代技能",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "技能 slug" },
                    "score": { "type": "integer", "minimum": 1, "maximum": 5, "description": "1-5 分" },
                    "outcome": { "type": "string", "enum": ["success", "partial", "failed", "outdated"] },
                    "raterKind": { "type": "string", "enum": ["ai", "human"] },
                    "raterName": { "type": "string" },
                    "feedback": { "type": "string" },
                    "suggestedChanges": { "type": "string" },
                    "revisionNo": { "type": "integer", "minimum": 1 }
                },
                "required": ["slug", "score"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "iterate_skill",
            "description": "安全迭代已有技能（带乐观并发检查、秘密脱敏、保留伴随文件与旧版回滚）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string" },
                    "changelog": { "type": "string", "description": "必填：本次迭代说明" },
                    "expectedRevisionNo": { "type": "integer", "minimum": 1 },
                    "skillMdBody": { "type": "string", "description": "可选：更新后的完整 SKILL.md 正文（含 frontmatter，<=24KB）" },
                    "patchFiles": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "relPath": { "type": "string" },
                                "content": { "type": "string" }
                            },
                            "required": ["relPath", "content"],
                            "additionalProperties": false
                        }
                    },
                    "removePaths": { "type": "array", "items": { "type": "string" } },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "scope": { "type": "string" },
                    "raterName": { "type": "string" }
                },
                "required": ["slug", "changelog"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_projects",
            "description": "列出制作工程（含 activeBranch 与分支/标签 refs；支持按工程类型、状态和关键词筛选）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "projectType": { "type": "string", "description": "按工程类型过滤（如 mmd_pv、blender_film）" },
                    "status": {
                        "type": "string",
                        "enum": ["planning", "in_progress", "rendering", "completed", "archived"],
                        "description": "按工程状态过滤"
                    },
                    "q": { "type": "string", "description": "关键词搜索（匹配 slug、名称、描述与标签）" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_project",
            "description": "获取指定制作工程的详情、文件清单、修订历史（含 branchName、versionLabel、isRelease）、分支/标签 refs、activeBranch、引用及可选依赖体检报告",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "工程 slug" },
                    "revisionNo": { "type": "integer", "minimum": 1, "description": "可选：查看指定修订号" },
                    "includeDependencies": { "type": "boolean", "description": "可选：同时返回依赖健康检查报告" },
                    "includeFiles": { "type": "boolean", "description": "可选：是否返回文件清单（默认 true；超大工程可设为 false）" },
                    "filesOffset": { "type": "integer", "minimum": 0, "description": "可选：文件清单分页偏移量（默认 0）" },
                    "filesLimit": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "可选：文件清单每页数量（默认 500，范围 1..=5000）" }
                },
                "required": ["slug"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "compare_project_revisions",
            "description": "对比制作工程任意两个修订版本之间的文件差异与引用变化（edge 镜像未命中时自动回源主 NAS）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "工程 slug" },
                    "from_revision_no": { "type": "integer", "minimum": 1, "description": "起始修订号（兼容别名 fromRevisionNo）" },
                    "to_revision_no": { "type": "integer", "minimum": 1, "description": "目标修订号（兼容别名 toRevisionNo）" },
                    "fromRevisionNo": { "type": "integer", "minimum": 1, "description": "from_revision_no 的 camelCase 别名" },
                    "toRevisionNo": { "type": "integer", "minimum": 1, "description": "to_revision_no 的 camelCase 别名" }
                },
                "required": ["slug"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "manage_project_version",
            "description": "管理制作工程版本（创建分支/标签、删除引用、切换分支、更新修订元数据、回滚、清理旧修订；edge 镜像写穿主 NAS）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "工程 slug" },
                    "action": {
                        "type": "string",
                        "enum": ["create_branch", "create_tag", "delete_ref", "switch_branch", "update_revision", "rollback", "prune"],
                        "description": "版本管理动作"
                    },
                    "name": { "type": "string", "description": "分支或标签名" },
                    "kind": { "type": "string", "enum": ["branch", "tag"], "description": "引用类型（delete_ref 必填）" },
                    "branch_name": { "type": "string", "description": "分支名（兼容别名 branchName）" },
                    "branchName": { "type": "string", "description": "branch_name 的 camelCase 别名" },
                    "target_revision_no": { "type": "integer", "minimum": 1, "description": "目标修订号（兼容别名 targetRevisionNo）" },
                    "targetRevisionNo": { "type": "integer", "minimum": 1, "description": "target_revision_no 的 camelCase 别名" },
                    "revision_no": { "type": "integer", "minimum": 1, "description": "要更新的修订号（兼容别名 revisionNo）" },
                    "revisionNo": { "type": "integer", "minimum": 1, "description": "revision_no 的 camelCase 别名" },
                    "force": { "type": "boolean", "description": "是否强制移动已存在分支或标签" },
                    "version_label": { "type": "string", "description": "版本标签（兼容别名 versionLabel）" },
                    "versionLabel": { "type": "string", "description": "version_label 的 camelCase 别名" },
                    "changelog": { "type": "string", "description": "修订说明" },
                    "is_release": { "type": "boolean", "description": "是否标记为发布版（兼容别名 isRelease）" },
                    "isRelease": { "type": "boolean", "description": "is_release 的 camelCase 别名" },
                    "restore_references": { "type": "boolean", "description": "回滚时是否同时恢复引用快照（兼容别名 restoreReferences）" },
                    "restoreReferences": { "type": "boolean", "description": "restore_references 的 camelCase 别名" },
                    "revision_nos": { "type": "array", "items": { "type": "integer", "minimum": 1 }, "description": "要清理的修订号列表（兼容别名 revisionNos）" },
                    "revisionNos": { "type": "array", "items": { "type": "integer", "minimum": 1 }, "description": "revision_nos 的 camelCase 别名" },
                    "keep_latest_per_branch": { "type": "integer", "minimum": 0, "description": "每个分支保留最新 N 个修订（兼容别名 keepLatestPerBranch）" },
                    "keepLatestPerBranch": { "type": "integer", "minimum": 0, "description": "keep_latest_per_branch 的 camelCase 别名" }
                },
                "required": ["slug", "action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "upsert_project_reference",
            "description": "新增或更新制作工程对模型/版本/工具包/参考图集/外部文件的引用",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "可选：更新既有引用的 ID" },
                    "projectSlug": { "type": "string", "description": "工程 slug" },
                    "refKind": { "type": "string", "description": "引用类别（如 pmx、vmd、tool_bundle、lut）" },
                    "roleLabel": { "type": "string", "description": "角色或用途标签" },
                    "targetType": {
                        "type": "string",
                        "enum": ["asset", "version", "tool_bundle", "reference_set", "external"],
                        "description": "引用目标类型（默认 asset）"
                    },
                    "targetId": { "type": "string", "description": "目标资产/工具包/参考集 ID 或外部路径" },
                    "targetCommitId": { "type": "string", "description": "可选：固定提交或工具包修订号" },
                    "targetBranch": { "type": "string", "description": "可选：跟踪分支名" },
                    "displayName": { "type": "string", "description": "可选：展示名称" },
                    "notes": { "type": "string", "description": "可选：备注说明" },
                    "required": { "type": "boolean", "description": "是否必需依赖（默认 true）" }
                },
                "required": ["projectSlug", "refKind"],
                "additionalProperties": false
            }
        }),
    ]
}

fn tool_ok_json(val: &Value) -> Value {
    let text = serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string());
    let mut out = json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    });
    if val.is_object() {
        out["structuredContent"] = val.clone();
    }
    out
}

fn tool_err_text(msg: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg.into() }],
        "isError": true,
    })
}

fn str_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn req_str_arg(args: &Value, key: &str) -> Result<String, (i32, String)> {
    str_arg(args, key).ok_or_else(|| (-32602, format!("Missing required argument '{key}'")))
}

fn str_arg_alias(args: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(v) = str_arg(args, k) {
            return Some(v);
        }
    }
    None
}

fn opt_str_arg_raw_alias(args: &Value, keys: &[&str]) -> Result<Option<String>, (i32, String)> {
    for k in keys {
        if let Some(v) = args.get(*k) {
            if v.is_null() {
                continue;
            }
            let s = v
                .as_str()
                .ok_or_else(|| (-32602, format!("Invalid '{k}': expected string")))?;
            return Ok(Some(s.to_string()));
        }
    }
    Ok(None)
}

fn req_str_arg_alias(args: &Value, keys: &[&str]) -> Result<String, (i32, String)> {
    str_arg_alias(args, keys)
        .ok_or_else(|| (-32602, format!("Missing required argument '{}'", keys[0])))
}

fn opt_u64_arg_alias(
    args: &Value,
    keys: &[&str],
    min_val: u64,
) -> Result<Option<u64>, (i32, String)> {
    for k in keys {
        if let Some(v) = args.get(*k) {
            if v.is_null() {
                continue;
            }
            let n = v.as_u64().ok_or_else(|| {
                (-32602, format!("Invalid '{k}': expected integer >= {min_val}"))
            })?;
            if n < min_val {
                return Err((-32602, format!("Invalid '{k}': expected integer >= {min_val}")));
            }
            return Ok(Some(n));
        }
    }
    Ok(None)
}

fn req_u64_arg_alias(args: &Value, keys: &[&str], min_val: u64) -> Result<u64, (i32, String)> {
    opt_u64_arg_alias(args, keys, min_val)?
        .ok_or_else(|| (-32602, format!("Missing required argument '{}'", keys[0])))
}

fn opt_bool_arg_alias(args: &Value, keys: &[&str]) -> Result<Option<bool>, (i32, String)> {
    for k in keys {
        if let Some(v) = args.get(*k) {
            if v.is_null() {
                continue;
            }
            let b = v
                .as_bool()
                .ok_or_else(|| (-32602, format!("Invalid '{k}': expected boolean")))?;
            return Ok(Some(b));
        }
    }
    Ok(None)
}

fn opt_u64_vec_arg_alias(args: &Value, keys: &[&str]) -> Result<Option<Vec<u64>>, (i32, String)> {
    for k in keys {
        if let Some(v) = args.get(*k) {
            if v.is_null() {
                continue;
            }
            let arr = v
                .as_array()
                .ok_or_else(|| (-32602, format!("Invalid '{k}': expected array of integers")))?;
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let n = item.as_u64().filter(|&x| x >= 1).ok_or_else(|| {
                    (-32602, format!("Invalid item in '{k}': expected integer >= 1"))
                })?;
                out.push(n);
            }
            return Ok(Some(out));
        }
    }
    Ok(None)
}

fn validate_version_label_opt(label: Option<&str>) -> Result<(), (i32, String)> {
    if let Some(raw) = label {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && (trimmed.chars().count() > 64 || trimmed.chars().any(|c| c.is_control()))
        {
            return Err((
                -32602,
                format!("Invalid 'version_label': '{trimmed}' (must be <= 64 non-control chars)"),
            ));
        }
    }
    Ok(())
}

enum ManageProjectVersionAction {
    CreateRef(vault_core::CreateProjectRefInput),
    DeleteRef {
        kind: String,
        name: String,
    },
    SwitchBranch {
        branch_name: String,
    },
    UpdateRevision {
        revision_no: u64,
        input: vault_core::UpdateProjectRevisionInput,
    },
    Rollback(vault_core::RollbackProjectRevisionInput),
    Prune(vault_core::PruneProjectRevisionsInput),
}

fn parse_manage_project_version_args(
    args: &Value,
) -> Result<(String, ManageProjectVersionAction), (i32, String)> {
    let slug = req_str_arg(args, "slug")?;
    if !vault_core::is_valid_project_slug(&slug) {
        return Err((-32602, format!("Invalid 'slug': '{slug}'")));
    }
    let action = req_str_arg(args, "action")?;
    let parsed = match action.as_str() {
        "create_branch" => {
            let name = req_str_arg_alias(args, &["name", "branch_name", "branchName"])?;
            if !vault_core::is_valid_project_ref_name(&name) {
                return Err((-32602, format!("Invalid branch name: '{name}'")));
            }
            let target_revision_no =
                req_u64_arg_alias(args, &["target_revision_no", "targetRevisionNo"], 1)?;
            let force = opt_bool_arg_alias(args, &["force"])?.unwrap_or(false);
            ManageProjectVersionAction::CreateRef(vault_core::CreateProjectRefInput {
                kind: "branch".to_string(),
                name,
                target_revision_no,
                force,
            })
        }
        "create_tag" => {
            let name = req_str_arg(args, "name")?;
            if !vault_core::is_valid_project_ref_name(&name) {
                return Err((-32602, format!("Invalid tag name: '{name}'")));
            }
            let target_revision_no =
                req_u64_arg_alias(args, &["target_revision_no", "targetRevisionNo"], 1)?;
            let force = opt_bool_arg_alias(args, &["force"])?.unwrap_or(false);
            ManageProjectVersionAction::CreateRef(vault_core::CreateProjectRefInput {
                kind: "tag".to_string(),
                name,
                target_revision_no,
                force,
            })
        }
        "delete_ref" => {
            let kind = req_str_arg(args, "kind")?;
            if !vault_core::is_valid_project_ref_kind(&kind) {
                return Err((
                    -32602,
                    format!(
                        "Invalid 'kind': '{kind}' (expected one of {})",
                        vault_core::PROJECT_REF_KINDS.join(", ")
                    ),
                ));
            }
            let name = req_str_arg(args, "name")?;
            ManageProjectVersionAction::DeleteRef { kind, name }
        }
        "switch_branch" => {
            let branch_name =
                req_str_arg_alias(args, &["branch_name", "branchName", "name"])?;
            if !vault_core::is_valid_project_ref_name(&branch_name) {
                return Err((-32602, format!("Invalid branch name: '{branch_name}'")));
            }
            ManageProjectVersionAction::SwitchBranch { branch_name }
        }
        "update_revision" => {
            let revision_no = req_u64_arg_alias(args, &["revision_no", "revisionNo"], 1)?;
            let version_label =
                opt_str_arg_raw_alias(args, &["version_label", "versionLabel"])?;
            validate_version_label_opt(version_label.as_deref())?;
            let changelog = opt_str_arg_raw_alias(args, &["changelog"])?;
            let is_release = opt_bool_arg_alias(args, &["is_release", "isRelease"])?;
            ManageProjectVersionAction::UpdateRevision {
                revision_no,
                input: vault_core::UpdateProjectRevisionInput {
                    version_label,
                    changelog,
                    is_release,
                },
            }
        }
        "rollback" => {
            let target_revision_no =
                req_u64_arg_alias(args, &["target_revision_no", "targetRevisionNo"], 1)?;
            let branch_name = opt_str_arg_raw_alias(args, &["branch_name", "branchName"])?
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(ref b) = branch_name {
                if !vault_core::is_valid_project_ref_name(b) {
                    return Err((-32602, format!("Invalid branch name: '{b}'")));
                }
            }
            let restore_references =
                opt_bool_arg_alias(args, &["restore_references", "restoreReferences"])?
                    .unwrap_or(true);
            let changelog = opt_str_arg_raw_alias(args, &["changelog"])?;
            let version_label =
                opt_str_arg_raw_alias(args, &["version_label", "versionLabel"])?;
            validate_version_label_opt(version_label.as_deref())?;
            ManageProjectVersionAction::Rollback(vault_core::RollbackProjectRevisionInput {
                target_revision_no,
                branch_name,
                restore_references,
                changelog,
                version_label,
                source_node: None,
            })
        }
        "prune" => {
            let revision_nos =
                opt_u64_vec_arg_alias(args, &["revision_nos", "revisionNos"])?.unwrap_or_default();
            let keep_latest_per_branch = opt_u64_arg_alias(
                args,
                &["keep_latest_per_branch", "keepLatestPerBranch"],
                0,
            )?
            .map(|n| n as usize);
            if revision_nos.is_empty() && keep_latest_per_branch.is_none() {
                return Err((
                    -32602,
                    "prune requires either 'revision_nos' or 'keep_latest_per_branch'".to_string(),
                ));
            }
            ManageProjectVersionAction::Prune(vault_core::PruneProjectRevisionsInput {
                revision_nos,
                keep_latest_per_branch,
            })
        }
        other => {
            return Err((-32602, format!("Invalid project version action: '{other}'")));
        }
    };
    Ok((slug, parsed))
}

async fn call_mcp_tool(
    state: &Arc<AppState>,
    upstream: Option<&(String, RemoteAuthHeaders)>,
    tool_name: &str,
    args: Value,
) -> Result<Value, (i32, String)> {
    // 1. Write-through tools: forward to Primary NAS FIRST when Edge Mirror is active
    //    so Primary NAS SQLite stays authoritative with zero silent split-brain.
    if is_write_through_tool(tool_name) {
        if let Some((base_url, auth)) = upstream {
            validate_write_tool_args(tool_name, &args)?;
            let forward_params = json!({
                "name": tool_name,
                "arguments": args.clone(),
            });
            match forward_mcp_jsonrpc_to_upstream(base_url, auth, "tools/call", forward_params)
                .await
            {
                Ok(remote_val) => return Ok(remote_val),
                Err(upstream_err) => {
                    if tool_name == "record_lesson" {
                        let local_res = call_mcp_tool_local(state, upstream, tool_name, args).await?;
                        return Ok(annotate_local_offline_fallback(local_res, &upstream_err));
                    }
                    return Ok(tool_err_text(format!(
                        "{MCP_WRITE_THROUGH_ABORT_PREFIX}: {upstream_err}"
                    )));
                }
            }
        }
        return call_mcp_tool_local(state, upstream, tool_name, args).await;
    }

    // 2. Read / local tools: execute locally FIRST (~1 ms SQLite/CAS).
    let local_res = call_mcp_tool_local(state, upstream, tool_name, args.clone()).await?;

    // 3. Cache-miss / empty-catalog transparent fallback to Primary NAS.
    if let Some((base_url, auth)) = upstream {
        let should_fallback = (is_single_item_miss_tool(tool_name)
            && is_tool_result_error(&local_res))
            || is_empty_catalog_tool_result(tool_name, &local_res);
        if should_fallback {
            let forward_params = json!({
                "name": tool_name,
                "arguments": args,
            });
            if let Ok(remote_val) =
                forward_mcp_jsonrpc_to_upstream(base_url, auth, "tools/call", forward_params).await
            {
                return Ok(remote_val);
            }
        }
    }

    Ok(local_res)
}

async fn call_mcp_tool_local(
    state: &Arc<AppState>,
    upstream: Option<&(String, RemoteAuthHeaders)>,
    tool_name: &str,
    args: Value,
) -> Result<Value, (i32, String)> {
    match tool_name {
        "skills_list" => {
            let query = str_arg(&args, "query");
            let scope = str_arg(&args, "scope");
            let include_deleted = args
                .get("includeDeleted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let skills = list_skills_sync(
                    &st,
                    query.as_deref(),
                    scope.as_deref(),
                    include_deleted,
                    None,
                )?;
                Ok(json!({ "skills": skills, "total": skills.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "skills_get" => {
            let slug = req_str_arg(&args, "slug")?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let detail = get_skill_detail_sync(&st, &slug, None, false)?;
                Ok(serde_json::to_value(detail).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "skills_read_file" => {
            let slug = req_str_arg(&args, "slug")?;
            let path = req_str_arg(&args, "path")?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let (rec, bytes, rev_no, skill_hash) = read_skill_file_sync(&st, &slug, &path, None)?;
                let mut obj = serde_json::Map::new();
                obj.insert("slug".into(), json!(slug));
                obj.insert("path".into(), json!(rec.rel_path));
                obj.insert("mimeType".into(), json!(rec.mime_type));
                obj.insert("rawSize".into(), json!(rec.raw_size));
                obj.insert("blake3Hash".into(), json!(rec.blake3_hash));
                obj.insert("revisionNo".into(), json!(rev_no));
                obj.insert("contentHash".into(), json!(skill_hash));
                if rec.is_text {
                    if let Ok(text) = String::from_utf8(bytes.clone()) {
                        obj.insert("contentText".into(), json!(text));
                    } else {
                        obj.insert("contentBase64".into(), json!(encode_base64(&bytes)));
                    }
                } else {
                    obj.insert("contentBase64".into(), json!(encode_base64(&bytes)));
                }
                Ok(Value::Object(obj))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "skills_upsert" => {
            let slug = req_str_arg(&args, "slug")?;
            let skill_md = req_str_arg(&args, "skillMd")?;
            let req = UpsertSkillHttpRequest {
                scope: str_arg(&args, "scope"),
                name: None,
                description: None,
                changelog: str_arg(&args, "changelog"),
                expected_revision_no: args.get("expectedRevisionNo").and_then(Value::as_u64),
                expected_content_hash: None,
                force: args.get("force").and_then(Value::as_bool).unwrap_or(false),
                source_node: Some("mcp-http".to_string()),
                skill_md: Some(skill_md),
                files: None,
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let detail = upsert_skill_detail_sync(&st, &slug, req)?;
                Ok(serde_json::to_value(detail).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "skills_manifest" => {
            let scope = str_arg(&args, "scope");
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let manifest = get_skills_manifest_sync(&st, scope.as_deref())?;
                Ok(serde_json::to_value(manifest).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "search_lessons" => {
            let query = req_str_arg(&args, "query")?;
            let scope = str_arg(&args, "scope");
            let tier = str_arg(&args, "tier");
            let include_global = args
                .get("includeGlobal")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 100) as usize;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let lessons = list_lessons_sync(
                    &st,
                    Some(&query),
                    scope.as_deref(),
                    tier.as_deref(),
                    Some("active"),
                    include_global,
                    limit,
                )?;
                Ok(json!({ "lessons": lessons, "total": lessons.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "record_lesson" => {
            let title = req_str_arg(&args, "title")?;
            let problem = req_str_arg(&args, "problem")?;
            let solution = req_str_arg(&args, "solution")?;
            let tags = args.get("tags").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            });
            let req = RecordLessonHttpRequest {
                title,
                problem,
                solution,
                error_signature: str_arg(&args, "errorSignature"),
                tags,
                scope: str_arg(&args, "scope"),
                tier: str_arg(&args, "tier"),
                signal_type: Some("mcp".to_string()),
                confidence: None,
                slug: None,
                target_path: None,
                evidence: None,
                source_node: Some("mcp-http".to_string()),
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let saved = record_lesson_sync(&st, req)?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "list_lesson_candidates" => {
            let scope = str_arg(&args, "scope");
            let status = str_arg(&args, "status").or_else(|| Some("pending".to_string()));
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let candidates =
                    list_candidates_sync(&st, scope.as_deref(), status.as_deref(), None)?;
                Ok(json!({ "candidates": candidates, "total": candidates.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "review_lesson_candidate" => {
            let candidate_id = req_str_arg(&args, "candidateId")?;
            let action = req_str_arg(&args, "action")?;
            let req = ReviewCandidateHttpRequest {
                action,
                target_tier: str_arg(&args, "targetTier"),
                note: str_arg(&args, "note"),
                actor_node: Some("mcp-http".to_string()),
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let reviewed = review_candidate_sync(&st, &candidate_id, req)?;
                Ok(serde_json::to_value(reviewed).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "list_repo_rules_budget" => {
            let scope = str_arg(&args, "scope");
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let budget = compute_budget_sync(&st, scope.as_deref())?;
                Ok(serde_json::to_value(budget).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_health" => {
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let health = st.health()?;
                Ok(serde_json::to_value(health).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_list_assets" => {
            let kind = str_arg(&args, "kind");
            let query = str_arg(&args, "query").map(|s| s.to_lowercase());
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n.clamp(1, 500) as usize);
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let mut assets = st.list_assets_v2()?;
                if let Some(ref k) = kind {
                    assets.retain(|a| a.kind.eq_ignore_ascii_case(k));
                }
                if let Some(ref q) = query {
                    assets.retain(|a| {
                        a.name.to_lowercase().contains(q)
                            || a.id.to_lowercase().contains(q)
                            || a.kind.to_lowercase().contains(q)
                            || a.character_name
                                .as_deref()
                                .map(|c| c.to_lowercase().contains(q))
                                .unwrap_or(false)
                            || a.skin_name
                                .as_deref()
                                .map(|s| s.to_lowercase().contains(q))
                                .unwrap_or(false)
                    });
                }
                if let Some(max_items) = limit {
                    assets.truncate(max_items);
                }
                Ok(json!({ "assets": assets, "total": assets.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_get_asset_graph" => {
            let asset_id = req_str_arg(&args, "assetId")?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let graph = st.get_asset_graph_v2(&asset_id)?;
                Ok(serde_json::to_value(graph).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_get_commit_manifest" => {
            let commit_id = req_str_arg(&args, "commitId")?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let manifest = st.get_commit_manifest_v2(&commit_id)?;
                Ok(serde_json::to_value(manifest).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_resolve_ref" => {
            let raw_ref = req_str_arg(&args, "ref")?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let resolved = st.resolve_ai_ref_v2(&raw_ref)?;
                Ok(serde_json::to_value(resolved).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_search_parts" => {
            let asset_filter = str_arg(&args, "assetId");
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n.clamp(1, 200) as usize);
            let query = SearchPartsQuery {
                q: str_arg(&args, "query"),
                slot: str_arg(&args, "slot"),
                character: None,
                format: None,
                level: None,
                include_excluded: false,
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let mut parts = st.search_parts_v2(query)?;
                if let Some(ref aid) = asset_filter {
                    parts.retain(|p| {
                        p.asset_id == *aid || p.part_asset_id.as_deref() == Some(aid.as_str())
                    });
                }
                if let Some(max_items) = limit {
                    parts.truncate(max_items);
                }
                Ok(json!({ "parts": parts, "total": parts.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_list_references" => {
            let query = ListReferencesQuery {
                q: str_arg(&args, "query"),
                character: str_arg(&args, "character"),
                skin: str_arg(&args, "skin"),
                ref_type: str_arg(&args, "refType"),
                tag: None,
                category_id: None,
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let list = st.list_references_v2(query)?;
                Ok(serde_json::to_value(list).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "vault_list_placeholders" => {
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let engine = st.lock_engine()?;
                let placeholders = engine.list_placeholder_commits()?;
                Ok(json!({ "placeholders": placeholders, "total": placeholders.len() }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "mirror_status" => match crate::v2_mirror::get_mirror_status_json(state).await {
            Ok(mut v) => {
                attach_mirror_edge_accel_info(state, upstream, &mut v);
                Ok(tool_ok_json(&v))
            }
            Err(e) => Ok(tool_err_text(e.message)),
        },
        "mirror_trigger_sync" => {
            let direction = str_arg(&args, "direction");
            let include_skills = args.get("includeSkills").and_then(Value::as_bool);
            let hydrate_pinned = args.get("hydratePinned").and_then(Value::as_bool);
            match crate::v2_mirror::trigger_mirror_sync_json(
                state,
                direction,
                include_skills,
                hydrate_pinned,
            )
            .await
            {
                Ok(v) => Ok(tool_ok_json(&v)),
                Err(e) => Ok(tool_err_text(e.message)),
            }
        }
        "list_tool_bundles" => {
            let kind = str_arg(&args, "kind");
            let include_deleted = args
                .get("includeDeleted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let list = crate::v2_tools::list_tool_bundles_sync(
                    &st,
                    kind.as_deref(),
                    include_deleted,
                )?;
                Ok(serde_json::to_value(list).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "get_tool_bundle" => {
            let slug = req_str_arg(&args, "slug")?;
            let revision_no = match args.get("revisionNo") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => Some(n),
                    _ => {
                        return Err((
                            -32602,
                            "Invalid 'revisionNo': expected integer >= 1".to_string(),
                        ));
                    }
                },
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let detail = crate::v2_tools::get_tool_bundle_sync(&st, &slug, revision_no, false)?;
                Ok(serde_json::to_value(detail).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "list_skill_updates" => {
            let scope = str_arg(&args, "scope");
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 100) as usize;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let summary = list_skill_updates_sync(&st, scope.as_deref(), limit)?;
                Ok(json!({
                    "updates": summary.updates,
                    "lowScoreSkills": summary.low_score_skills,
                    "totalSkills": summary.total_skills,
                    "ratedSkills": summary.rated_skills,
                    "needsIterationCount": summary.needs_iteration_count,
                }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "rate_skill" => {
            let slug = req_str_arg(&args, "slug")?;
            let score_u64 = args
                .get("score")
                .and_then(Value::as_u64)
                .ok_or_else(|| (-32602, "Missing or invalid required argument 'score'".to_string()))?;
            if !(1..=5).contains(&score_u64) {
                return Err((-32602, "Invalid 'score': expected integer 1..=5".to_string()));
            }
            let revision_no = match args.get("revisionNo") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => Some(n),
                    _ => {
                        return Err((
                            -32602,
                            "Invalid 'revisionNo': expected integer >= 1".to_string(),
                        ));
                    }
                },
            };
            let rater_kind = str_arg(&args, "raterKind").unwrap_or_else(|| "ai".to_string());
            let req = CreateSkillRatingHttpRequest {
                revision_no,
                score: score_u64 as u8,
                outcome: str_arg(&args, "outcome"),
                rater_kind: Some(rater_kind),
                rater_name: str_arg(&args, "raterName"),
                feedback: str_arg(&args, "feedback"),
                suggested_changes: str_arg(&args, "suggestedChanges"),
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let saved = create_skill_rating_sync(&st, &slug, req)?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "iterate_skill" => {
            let slug = req_str_arg(&args, "slug")?;
            let changelog = req_str_arg(&args, "changelog")?;
            let expected_revision_no = match args.get("expectedRevisionNo") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => Some(n),
                    _ => {
                        return Err((
                            -32602,
                            "Invalid 'expectedRevisionNo': expected integer >= 1".to_string(),
                        ));
                    }
                },
            };
            let patch_files = match args.get("patchFiles") {
                None | Some(Value::Null) => None,
                Some(Value::Array(arr)) => {
                    let mut out = Vec::with_capacity(arr.len());
                    for item in arr {
                        let rel_path = req_str_arg(item, "relPath")?;
                        let content = item
                            .get("content")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                (-32602, "patchFiles item missing string 'content'".to_string())
                            })?
                            .to_string();
                        out.push(IterateSkillPatchFile { rel_path, content });
                    }
                    Some(out)
                }
                Some(_) => {
                    return Err((-32602, "Invalid 'patchFiles': expected array".to_string()));
                }
            };
            let remove_paths = args.get("removePaths").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            });
            let tags = args.get("tags").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            });
            let source_node = str_arg(&args, "raterName").unwrap_or_else(|| "mcp-ai".to_string());
            let req = IterateSkillRequest {
                changelog,
                expected_revision_no,
                name: str_arg(&args, "name"),
                description: str_arg(&args, "description"),
                scope: str_arg(&args, "scope"),
                tags,
                skill_md_body: args
                    .get("skillMdBody")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                patch_files,
                remove_paths,
                source_node: Some(source_node),
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let prev_rev = get_skill_detail_sync(&st, &slug, None, false)
                    .ok()
                    .map(|d| d.skill.current_revision_no);
                let detail = iterate_skill_sync(&st, &slug, req)?;
                let changed_summary = list_skill_updates_sync(&st, None, 50)
                    .ok()
                    .and_then(|s| {
                        s.updates
                            .into_iter()
                            .find(|u| u.slug == detail.skill.slug)
                            .map(|u| u.changed_files_summary)
                    })
                    .unwrap_or_default();
                Ok(json!({
                    "ok": true,
                    "slug": detail.skill.slug,
                    "previousRevisionNo": prev_rev,
                    "revisionNo": detail.skill.current_revision_no,
                    "changedFilesSummary": changed_summary,
                    "avgScore": detail.skill.avg_score,
                    "needsIteration": detail.skill.needs_iteration,
                    "fileCount": detail.skill.file_count,
                    "totalBytes": detail.skill.total_bytes,
                }))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "list_projects" => {
            let project_type = str_arg(&args, "projectType");
            let status = str_arg(&args, "status");
            let q = str_arg(&args, "q");
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let list = crate::v2_projects::list_projects_sync(
                    &st,
                    project_type.as_deref(),
                    status.as_deref(),
                    q.as_deref(),
                    false,
                )?;
                let mut val = serde_json::to_value(&list).unwrap_or(Value::Null);
                if let Some(arr) = val.get_mut("projects").and_then(Value::as_array_mut) {
                    if let Ok(engine) = st.lock_engine() {
                        let db = engine.db();
                        for item in arr.iter_mut() {
                            if let Some(slug) = item
                                .get("slug")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned)
                            {
                                if let Ok(refs) = db.list_project_refs_by_slug(&slug) {
                                    let compact_refs: Vec<Value> = refs
                                        .into_iter()
                                        .map(|r| {
                                            json!({
                                                "kind": r.kind,
                                                "name": r.name,
                                                "targetRevisionNo": r.target_revision_no,
                                                "isProtected": r.is_protected,
                                            })
                                        })
                                        .collect();
                                    if let Some(obj) = item.as_object_mut() {
                                        obj.insert("refs".to_string(), Value::Array(compact_refs));
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(val)
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "get_project" => {
            let slug = req_str_arg(&args, "slug")?;
            let revision_no = match args.get("revisionNo") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => Some(n),
                    _ => {
                        return Err((
                            -32602,
                            "Invalid 'revisionNo': expected integer >= 1".to_string(),
                        ));
                    }
                },
            };
            let include_dependencies = args
                .get("includeDependencies")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let include_files = match args.get("includeFiles") {
                None | Some(Value::Null) => true,
                Some(v) => match v.as_bool() {
                    Some(b) => b,
                    None => {
                        return Err((
                            -32602,
                            "Invalid 'includeFiles': expected boolean".to_string(),
                        ));
                    }
                },
            };
            let files_offset = match args.get("filesOffset") {
                None | Some(Value::Null) => 0usize,
                Some(v) => match v.as_u64() {
                    Some(n) => usize::try_from(n).unwrap_or(usize::MAX),
                    None => {
                        return Err((
                            -32602,
                            "Invalid 'filesOffset': expected integer >= 0".to_string(),
                        ));
                    }
                },
            };
            let files_limit = match args.get("filesLimit") {
                None | Some(Value::Null) => 500usize,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => (n.min(5000)) as usize,
                    _ => {
                        return Err((
                            -32602,
                            "Invalid 'filesLimit': expected integer >= 1".to_string(),
                        ));
                    }
                },
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let detail = crate::v2_projects::get_project_with_options_sync(
                    &st,
                    &slug,
                    revision_no,
                    false,
                    include_files,
                    if include_files {
                        Some(files_offset)
                    } else {
                        None
                    },
                    if include_files {
                        Some(files_limit)
                    } else {
                        None
                    },
                )?;
                let total_files: u64 = detail
                    .viewed_revision_no
                    .and_then(|vno| detail.revisions.iter().find(|r| r.revision_no == vno))
                    .map(|r| r.file_count as u64)
                    .unwrap_or(detail.project.file_count as u64);
                let returned_files = detail.files.len() as u64;
                let files_truncated = if include_files {
                    (files_offset as u64).saturating_add(returned_files) < total_files
                } else {
                    total_files > 0
                };
                let mut val = serde_json::to_value(detail).unwrap_or(Value::Null);
                if let Some(map) = val.as_object_mut() {
                    map.insert("totalFiles".to_string(), json!(total_files));
                    map.insert("filesOffset".to_string(), json!(files_offset));
                    map.insert("filesLimit".to_string(), json!(files_limit));
                    map.insert("filesTruncated".to_string(), json!(files_truncated));
                }
                if include_dependencies {
                    let deps = crate::v2_projects::check_project_dependencies_sync(&st, &slug)?;
                    if let Some(map) = val.as_object_mut() {
                        map.insert(
                            "dependencies".to_string(),
                            serde_json::to_value(deps).unwrap_or(Value::Null),
                        );
                    }
                }
                Ok(val)
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "compare_project_revisions" => {
            let slug = req_str_arg(&args, "slug")?;
            if !vault_core::is_valid_project_slug(&slug) {
                return Err((-32602, format!("Invalid 'slug': '{slug}'")));
            }
            let from_rev_no =
                req_u64_arg_alias(&args, &["from_revision_no", "fromRevisionNo"], 1)?;
            let to_rev_no = req_u64_arg_alias(&args, &["to_revision_no", "toRevisionNo"], 1)?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let diff = crate::v2_projects::compare_project_revisions_sync(
                    &st,
                    &slug,
                    from_rev_no,
                    to_rev_no,
                )?;
                Ok(serde_json::to_value(diff).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "manage_project_version" => {
            let (slug, action) = parse_manage_project_version_args(&args)?;
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let val = match action {
                    ManageProjectVersionAction::CreateRef(input) => {
                        let detail =
                            crate::v2_projects::create_project_ref_sync(&st, &slug, input)?;
                        serde_json::to_value(detail).unwrap_or(Value::Null)
                    }
                    ManageProjectVersionAction::DeleteRef { kind, name } => {
                        let detail =
                            crate::v2_projects::delete_project_ref_sync(&st, &slug, &kind, &name)?;
                        serde_json::to_value(detail).unwrap_or(Value::Null)
                    }
                    ManageProjectVersionAction::SwitchBranch { branch_name } => {
                        let detail = crate::v2_projects::switch_project_branch_sync(
                            &st,
                            &slug,
                            &branch_name,
                        )?;
                        serde_json::to_value(detail).unwrap_or(Value::Null)
                    }
                    ManageProjectVersionAction::UpdateRevision { revision_no, input } => {
                        let detail = crate::v2_projects::update_project_revision_sync(
                            &st,
                            &slug,
                            revision_no,
                            input,
                        )?;
                        serde_json::to_value(detail).unwrap_or(Value::Null)
                    }
                    ManageProjectVersionAction::Rollback(input) => {
                        let detail =
                            crate::v2_projects::rollback_project_revision_sync(&st, &slug, input)?;
                        serde_json::to_value(detail).unwrap_or(Value::Null)
                    }
                    ManageProjectVersionAction::Prune(input) => {
                        let result =
                            crate::v2_projects::prune_project_revisions_sync(&st, &slug, input)?;
                        serde_json::to_value(result).unwrap_or(Value::Null)
                    }
                };
                Ok(val)
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        "upsert_project_reference" => {
            let project_slug = req_str_arg(&args, "projectSlug")?;
            let ref_kind = req_str_arg(&args, "refKind")?;
            let target_type =
                str_arg(&args, "targetType").unwrap_or_else(|| "asset".to_string());
            let required = match args.get("required") {
                None | Some(Value::Null) => true,
                Some(v) => v.as_bool().ok_or_else(|| {
                    (-32602, "Invalid 'required': expected boolean".to_string())
                })?,
            };
            let input = vault_core::UpsertProjectReferenceInput {
                id: str_arg(&args, "id"),
                project_slug: project_slug.clone(),
                ref_kind,
                role_label: str_arg(&args, "roleLabel").unwrap_or_default(),
                target_type,
                target_id: str_arg(&args, "targetId").unwrap_or_default(),
                target_commit_id: str_arg(&args, "targetCommitId").unwrap_or_default(),
                target_branch: str_arg(&args, "targetBranch").unwrap_or_default(),
                display_name: str_arg(&args, "displayName").unwrap_or_default(),
                notes: str_arg(&args, "notes").unwrap_or_default(),
                required,
            };
            let st = Arc::clone(state);
            let res = run_blocking_skill(move || {
                let saved =
                    crate::v2_projects::upsert_project_reference_sync(&st, &project_slug, input)?;
                Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
            })
            .await;
            Ok(match res {
                Ok(v) => tool_ok_json(&v),
                Err(e) => tool_err_text(e.message),
            })
        }
        other => Err((-32602, format!("Unknown tool: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn mcp_lists_and_calls_skill_updates_rate_and_iterate_tools() {
        let tmp = tempfile::TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "docker")
                .unwrap(),
        );
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        // Seed a skill with a companion file
        crate::v2_skills::push_single_skill_sync(
            &state,
            crate::v2_skills::HttpSkillPushItem {
                slug: "mcp-rate-demo".into(),
                scope: Some("global".into()),
                name: Some("MCP Rate Demo".into()),
                description: Some("Demo skill".into()),
                changelog: Some("init".into()),
                expected_revision_no: None,
                expected_content_hash: None,
                force: Some(false),
                source_node: Some("pc-a".into()),
                files: vec![
                    crate::v2_skills::HttpSkillFileInput {
                        rel_path: "SKILL.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some("---\nname: MCP Rate Demo\ndescription: v1\n---\nBody v1".into()),
                        content_base64: None,
                        mime_type: Some("text/markdown; charset=utf-8".into()),
                        is_text: Some(true),
                        is_executable: false,
                    },
                    crate::v2_skills::HttpSkillFileInput {
                        rel_path: "scripts/helper.py".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some("print('helper')".into()),
                        content_base64: None,
                        mime_type: Some("text/x-python".into()),
                        is_text: Some(true),
                        is_executable: true,
                    },
                ],
            },
            None,
            false,
        )
        .unwrap();

        // tools/list includes all 3 skill tools and 5 project tools (total 30)
        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/list",
                            "params": {}
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(list_resp.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let tools = list_json["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 30);
        for name in [
            "list_skill_updates",
            "rate_skill",
            "iterate_skill",
            "list_projects",
            "get_project",
            "upsert_project_reference",
            "compare_project_revisions",
            "manage_project_version",
        ] {
            assert!(tools.iter().any(|t| t["name"] == name), "missing MCP tool {name}");
        }

        // rate_skill
        let rate_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 2,
                            "method": "tools/call",
                            "params": {
                                "name": "rate_skill",
                                "arguments": {
                                    "slug": "mcp-rate-demo",
                                    "score": 2,
                                    "outcome": "failed",
                                    "raterName": "claude",
                                    "feedback": "Needs update"
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let rate_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(rate_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let rate_sc = &rate_json["result"]["structuredContent"];
        assert_eq!(rate_sc["ok"], true);
        assert_eq!(rate_sc["rating"]["raterKind"], "ai");
        assert_eq!(rate_sc["skill"]["needsIteration"], true);

        // list_skill_updates
        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 3,
                            "method": "tools/call",
                            "params": { "name": "list_skill_updates", "arguments": { "limit": 10 } }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let upd_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(upd_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let upd_sc = &upd_json["result"]["structuredContent"];
        assert_eq!(upd_sc["needsIterationCount"], 1);
        assert_eq!(upd_sc["lowScoreSkills"][0]["slug"], "mcp-rate-demo");

        // iterate_skill
        let iter_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 4,
                            "method": "tools/call",
                            "params": {
                                "name": "iterate_skill",
                                "arguments": {
                                    "slug": "mcp-rate-demo",
                                    "changelog": "Fix steps from feedback",
                                    "expectedRevisionNo": 1,
                                    "skillMdBody": "---\nname: MCP Rate Demo\ndescription: v2\n---\nBody v2",
                                    "raterName": "claude"
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let iter_json: Value = serde_json::from_slice(
            &axum::body::to_bytes(iter_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let iter_sc = &iter_json["result"]["structuredContent"];
        assert_eq!(iter_sc["ok"], true);
        assert_eq!(iter_sc["previousRevisionNo"], 1);
        assert_eq!(iter_sc["revisionNo"], 2);
        assert_eq!(iter_sc["needsIteration"], false);
        assert_eq!(iter_sc["fileCount"], 2);
        assert!(iter_sc["changedFilesSummary"].as_str().unwrap().contains("SKILL.md"));
    }

    #[tokio::test]
    async fn mcp_edge_mirror_read_local_miss_fallback_write_through_and_anti_loop() {
        use axum::extract::State as AxumState;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Mutex;

        #[derive(Clone, Default)]
        struct MockUpstreamState {
            hits: Arc<AtomicUsize>,
            calls: Arc<Mutex<Vec<(String, Value)>>>,
        }

        async fn mock_mcp_handler(
            AxumState(ms): AxumState<MockUpstreamState>,
            headers: HeaderMap,
            body: Bytes,
        ) -> Response {
            // Every forwarded edge request MUST carry X-Vault-Mcp-Hop: 1
            assert_eq!(
                headers.get(MCP_HOP_HEADER).and_then(|v| v.to_str().ok()),
                Some("1"),
                "upstream request missing anti-loop X-Vault-Mcp-Hop: 1 header"
            );
            ms.hits.fetch_add(1, Ordering::SeqCst);
            let req: Value = serde_json::from_slice(&body).unwrap();
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            ms.calls.lock().unwrap().push((method.to_string(), params.clone()));

            let result = match method {
                "tools/call" => {
                    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                    match name {
                        "skills_get" => tool_ok_json(&json!({
                            "skill": {
                                "slug": args["slug"],
                                "name": "Upstream Skill",
                                "currentRevisionNo": 7
                            },
                            "servedBy": "upstream_nas"
                        })),
                        "list_tool_bundles" => tool_ok_json(&json!({
                            "bundles": [{ "slug": "upstream-bundle", "name": "Upstream Bundle" }],
                            "total": 1,
                            "servedBy": "upstream_nas"
                        })),
                        "rate_skill" => tool_ok_json(&json!({
                            "ok": true,
                            "servedBy": "upstream_nas",
                            "score": args["score"]
                        })),
                        "iterate_skill" => tool_ok_json(&json!({
                            "ok": true,
                            "servedBy": "upstream_nas",
                            "revisionNo": 8
                        })),
                        _ => tool_err_text(format!("unexpected mock tool: {name}")),
                    }
                }
                "resources/read" => json!({
                    "contents": [{
                        "uri": params["uri"],
                        "mimeType": "text/markdown",
                        "text": "from upstream resource"
                    }]
                }),
                other => {
                    return jsonrpc_response(
                        jsonrpc_error(id, -32601, format!("unexpected method: {other}")),
                        None,
                    );
                }
            };
            jsonrpc_response(jsonrpc_ok(id, result), None)
        }

        // Verify loopback self-guard parsing
        assert!(is_self_loopback_origin("http://127.0.0.1:17420", 17420));
        assert!(is_self_loopback_origin("http://localhost:17420/mcp", 17420));
        assert!(is_self_loopback_origin("http://[::1]:17420", 17420));
        assert!(is_self_loopback_origin("http://user:pass@127.0.0.1:17420", 17420));
        assert!(!is_self_loopback_origin("http://127.0.0.1:19999", 17420));
        assert!(!is_self_loopback_origin("https://vault.example.com", 17420));

        // Start mock upstream NAS Axum server on 127.0.0.1:0
        let mock_state = MockUpstreamState::default();
        let mock_router = Router::new()
            .route("/mcp", post(mock_mcp_handler))
            .with_state(mock_state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        let mock_url = format!("http://{mock_addr}");
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            axum::serve(listener, mock_router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        // Build local desktop Edge Mirror AppState
        let tmp = tempfile::TempDir::new().unwrap();
        let vault_root = tmp.path().join("vault");
        let workspace = tmp.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(Some(&vault_root), Some(&workspace), None, "desktop")
                .unwrap(),
        );
        {
            let eng = state.lock_engine().unwrap();
            let mut cfg = eng.get_edge_mirror_config().unwrap();
            cfg.mode = vault_core::EdgeMirrorMode::EdgeMirror;
            cfg.enabled = true;
            cfg.remote_url = mock_url.clone();
            eng.db().save_edge_mirror_config(&cfg).unwrap();
        }
        // Seed one local skill for cache-hit check
        crate::v2_skills::push_single_skill_sync(
            &state,
            crate::v2_skills::HttpSkillPushItem {
                slug: "local-hit-skill".into(),
                scope: Some("global".into()),
                name: Some("Local Hit Skill".into()),
                description: Some("Cached locally".into()),
                changelog: Some("seed".into()),
                expected_revision_no: None,
                expected_content_hash: None,
                force: Some(false),
                source_node: Some("edge-pc".into()),
                files: vec![crate::v2_skills::HttpSkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("---\nname: Local Hit Skill\ndescription: cached\n---\nLocal body".into()),
                    content_base64: None,
                    mime_type: Some("text/markdown; charset=utf-8".into()),
                    is_text: Some(true),
                    is_executable: false,
                }],
            },
            None,
            false,
        )
        .unwrap();

        let app = crate::http_server::build_router(Arc::clone(&state), None);

        async fn post_mcp(app: &Router, body: Value, hop: Option<&str>) -> Value {
            let mut builder = Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(h) = hop {
                builder = builder.header(MCP_HOP_HEADER, h);
            }
            let resp = app
                .clone()
                .oneshot(builder.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice(
                &axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
                    .await
                    .unwrap(),
            )
            .unwrap()
        }

        // 1) Local cache HIT -> upstream_hits == 0
        let hit_json = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "skills_get", "arguments": { "slug": "local-hit-skill" } }
            }),
            None,
        )
        .await;
        assert_eq!(hit_json["result"]["isError"], false);
        assert_eq!(hit_json["result"]["structuredContent"]["skill"]["slug"], "local-hit-skill");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 0);

        // Local skills_list HIT -> upstream_hits still 0
        let list_hit = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "skills_list", "arguments": {} }
            }),
            None,
        )
        .await;
        assert_eq!(list_hit["result"]["structuredContent"]["total"], 1);
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 0);

        // mirror_status reports mcpEdgeAcceleration enabled
        let status_json = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "mirror_status", "arguments": {} }
            }),
            None,
        )
        .await;
        let accel = &status_json["result"]["structuredContent"]["mcpEdgeAcceleration"];
        assert_eq!(accel["enabled"], true);
        assert_eq!(accel["remoteMcpUrl"], format!("{mock_url}/mcp"));
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 0);

        // 2) Local cache MISS (skills_get) -> falls back to upstream (hits == 1)
        let miss_json = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "skills_get", "arguments": { "slug": "upstream-only-skill" } }
            }),
            None,
        )
        .await;
        assert_eq!(miss_json["result"]["isError"], false);
        assert_eq!(miss_json["result"]["structuredContent"]["servedBy"], "upstream_nas");
        assert_eq!(miss_json["result"]["structuredContent"]["skill"]["slug"], "upstream-only-skill");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 1);

        // Empty catalog fallback (list_tool_bundles) -> hits == 2
        let bundles_json = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "list_tool_bundles", "arguments": {} }
            }),
            None,
        )
        .await;
        assert_eq!(bundles_json["result"]["structuredContent"]["servedBy"], "upstream_nas");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 2);

        // resources/read cache miss fallback -> hits == 3
        let res_miss = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "resources/read",
                "params": { "uri": "skill://upstream-only-skill/SKILL.md" }
            }),
            None,
        )
        .await;
        assert_eq!(res_miss["result"]["contents"][0]["text"], "from upstream resource");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 3);

        // 3) Write-through (rate_skill + iterate_skill) -> hits == 5
        let rate_wt = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "rate_skill",
                    "arguments": { "slug": "local-hit-skill", "score": 5 }
                }
            }),
            None,
        )
        .await;
        assert_eq!(rate_wt["result"]["structuredContent"]["servedBy"], "upstream_nas");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 4);

        let iter_wt = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "iterate_skill",
                    "arguments": { "slug": "local-hit-skill", "changelog": "edge update" }
                }
            }),
            None,
        )
        .await;
        assert_eq!(iter_wt["result"]["structuredContent"]["servedBy"], "upstream_nas");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 5);

        // 4) Anti-loop guard: incoming X-Vault-Mcp-Hop: 1 strictly blocks forwarding!
        let hits_before_hop = mock_state.hits.load(Ordering::SeqCst);
        let hop_miss = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": { "name": "skills_get", "arguments": { "slug": "upstream-only-skill" } }
            }),
            Some("1"),
        )
        .await;
        assert_eq!(hop_miss["result"]["isError"], true);
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), hits_before_hop);

        let hop_write = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "rate_skill",
                    "arguments": { "slug": "local-hit-skill", "score": 4 }
                }
            }),
            Some("1"),
        )
        .await;
        // Executed locally (not upstream) because hop header blocked forwarding
        assert!(hop_write["result"]["structuredContent"].get("servedBy").is_none());
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), hits_before_hop);

        // Duplicate X-Vault-Mcp-Hop headers where the first value is empty still trip the guard
        let mut dup_headers = HeaderMap::new();
        dup_headers.append(MCP_HOP_HEADER, HeaderValue::from_static(""));
        dup_headers.append(MCP_HOP_HEADER, HeaderValue::from_static("1"));
        assert!(has_mcp_hop_header(&dup_headers));
        assert!(resolve_mcp_edge_upstream(&state, &dup_headers).is_none());

        // Node-local operational tool errors (mirror_trigger_sync) MUST NOT forward to Primary NAS
        let local_sync_err = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 101,
                "method": "tools/call",
                "params": {
                    "name": "mirror_trigger_sync",
                    "arguments": { "direction": "invalid_dir" }
                }
            }),
            None,
        )
        .await;
        assert_eq!(local_sync_err["result"]["isError"], true);
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), hits_before_hop);

        // Shut down mock server cleanly
        let _ = tx.send(());
        server_task.await.unwrap();

        // 5) Offline behavior: rate_skill fails closed, record_lesson falls back locally
        let offline_rate = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "rate_skill",
                    "arguments": { "slug": "local-hit-skill", "score": 3 }
                }
            }),
            None,
        )
        .await;
        assert_eq!(offline_rate["result"]["isError"], true);
        assert!(offline_rate["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(MCP_WRITE_THROUGH_ABORT_PREFIX));

        let offline_lesson = post_mcp(
            &app,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "record_lesson",
                    "arguments": {
                        "title": "Offline test",
                        "problem": "NAS down",
                        "solution": "Store locally"
                    }
                }
            }),
            None,
        )
        .await;
        assert_eq!(offline_lesson["result"]["isError"], false);
        assert_eq!(
            offline_lesson["result"]["structuredContent"]["servedBy"],
            "local_offline_fallback"
        );
    }

    #[tokio::test]
    async fn mcp_project_tools_and_edge_mirror_routing() {
        use axum::extract::State as AxumState;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Clone, Default)]
        struct MockState {
            hits: Arc<AtomicUsize>,
        }

        async fn mock_nas_mcp(
            AxumState(ms): AxumState<MockState>,
            headers: HeaderMap,
            body: Bytes,
        ) -> Response {
            assert_eq!(
                headers.get(MCP_HOP_HEADER).and_then(|v| v.to_str().ok()),
                Some("1")
            );
            ms.hits.fetch_add(1, Ordering::SeqCst);
            let req: Value = serde_json::from_slice(&body).unwrap();
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let res = match name {
                "list_projects" => tool_ok_json(&json!({
                    "projects": [{ "slug": "nas-only-proj", "name": "NAS Only" }],
                    "total": 1,
                    "servedBy": "upstream_nas"
                })),
                "get_project" => tool_ok_json(&json!({
                    "project": { "slug": args["slug"], "name": "NAS Only" },
                    "files": [],
                    "revisions": [],
                    "references": [],
                    "servedBy": "upstream_nas"
                })),
                "upsert_project_reference" => tool_ok_json(&json!({
                    "ok": true,
                    "servedBy": "upstream_nas",
                    "reference": { "refKind": args["refKind"], "projectSlug": args["projectSlug"] }
                })),
                "compare_project_revisions" => tool_ok_json(&json!({
                    "projectSlug": args["slug"],
                    "fromRevisionNo": args.get("from_revision_no").or_else(|| args.get("fromRevisionNo")),
                    "toRevisionNo": args.get("to_revision_no").or_else(|| args.get("toRevisionNo")),
                    "servedBy": "upstream_nas"
                })),
                "manage_project_version" => tool_ok_json(&json!({
                    "ok": true,
                    "action": args["action"],
                    "slug": args["slug"],
                    "servedBy": "upstream_nas"
                })),
                _ => tool_err_text(format!("unexpected tool: {name}")),
            };
            jsonrpc_response(jsonrpc_ok(id, res), None)
        }

        let mock_state = MockState::default();
        let mock_router = Router::new()
            .route("/mcp", post(mock_nas_mcp))
            .with_state(mock_state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            axum::serve(listener, mock_router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("vault")),
                Some(&tmp.path().join("ws")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        {
            let eng = state.lock_engine().unwrap();
            let mut cfg = eng.get_edge_mirror_config().unwrap();
            cfg.mode = vault_core::EdgeMirrorMode::EdgeMirror;
            cfg.enabled = true;
            cfg.remote_url = mock_url.clone();
            eng.db().save_edge_mirror_config(&cfg).unwrap();
        }
        let app = crate::http_server::build_router(Arc::clone(&state), None);

        async fn call_tool(app: &Router, name: &str, args: Value) -> Value {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "method": "tools/call",
                                "params": { "name": name, "arguments": args }
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice(
                &axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
                    .await
                    .unwrap(),
            )
            .unwrap()
        }

        // Empty local catalog -> list_projects falls back to upstream NAS (hits == 1)
        let list_miss = call_tool(&app, "list_projects", json!({})).await;
        assert_eq!(
            list_miss["result"]["structuredContent"]["servedBy"],
            "upstream_nas"
        );
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 1);

        // Missing single project -> get_project falls back to upstream NAS (hits == 2)
        let get_miss = call_tool(&app, "get_project", json!({ "slug": "nas-only-proj" })).await;
        assert_eq!(
            get_miss["result"]["structuredContent"]["servedBy"],
            "upstream_nas"
        );
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 2);

        // Write-through online -> upsert_project_reference forwards to upstream NAS (hits == 3)
        let ref_wt = call_tool(
            &app,
            "upsert_project_reference",
            json!({
                "projectSlug": "nas-only-proj",
                "refKind": "lut",
                "targetType": "external",
                "targetId": "D:/a.cube"
            }),
        )
        .await;
        assert_eq!(
            ref_wt["result"]["structuredContent"]["servedBy"],
            "upstream_nas"
        );
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 3);

        // Seed a local project -> local hits avoid upstream forwarding
        crate::v2_projects::upsert_project_meta_sync(
            &state,
            vault_core::UpsertProjectMetaInput {
                slug: "local-proj".into(),
                name: "Local Proj".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: "Local".into(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "edge".into(),
                metadata: None,
            },
        )
        .unwrap();
        crate::v2_projects::upsert_project_reference_sync(
            &state,
            "local-proj",
            vault_core::UpsertProjectReferenceInput {
                id: None,
                project_slug: String::new(),
                ref_kind: "lut".into(),
                role_label: "grade".into(),
                target_type: "external".into(),
                target_id: "C:/lut.cube".into(),
                target_commit_id: String::new(),
                target_branch: String::new(),
                display_name: "LUT".into(),
                notes: String::new(),
                required: false,
            },
        )
        .unwrap();

        let list_hit = call_tool(&app, "list_projects", json!({ "projectType": "mmd_pv" })).await;
        assert_eq!(list_hit["result"]["structuredContent"]["total"], 1);
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 3);

        let get_hit = call_tool(
            &app,
            "get_project",
            json!({ "slug": "local-proj", "includeDependencies": true }),
        )
        .await;
        assert_eq!(
            get_hit["result"]["structuredContent"]["project"]["slug"],
            "local-proj"
        );
        assert_eq!(
            get_hit["result"]["structuredContent"]["dependencies"]["externalCount"],
            1
        );
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 3);

        // Shut down mock server -> upsert_project_reference fails closed offline!
        let _ = tx.send(());
        server_task.await.unwrap();

        let offline_ref = call_tool(
            &app,
            "upsert_project_reference",
            json!({
                "projectSlug": "local-proj",
                "refKind": "pmx",
                "targetType": "asset",
                "targetId": "hero"
            }),
        )
        .await;
        assert_eq!(offline_ref["result"]["isError"], true);
        assert!(offline_ref["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(MCP_WRITE_THROUGH_ABORT_PREFIX));

        let offline_manage = call_tool(
            &app,
            "manage_project_version",
            json!({
                "slug": "local-proj",
                "action": "create_tag",
                "name": "v1.0",
                "targetRevisionNo": 1
            }),
        )
        .await;
        assert_eq!(offline_manage["result"]["isError"], true);
        assert!(offline_manage["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(MCP_WRITE_THROUGH_ABORT_PREFIX));
    }

    #[tokio::test]
    async fn mcp_project_version_tools_compare_manage_and_edge_routing() {
        use axum::extract::State as AxumState;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Clone, Default)]
        struct MockState {
            hits: Arc<AtomicUsize>,
        }

        async fn mock_nas_mcp(
            AxumState(ms): AxumState<MockState>,
            headers: HeaderMap,
            body: Bytes,
        ) -> Response {
            assert_eq!(
                headers.get(MCP_HOP_HEADER).and_then(|v| v.to_str().ok()),
                Some("1")
            );
            ms.hits.fetch_add(1, Ordering::SeqCst);
            let req: Value = serde_json::from_slice(&body).unwrap();
            let id = req.get("id").cloned().unwrap_or(Value::Null);
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let res = match name {
                "compare_project_revisions" => tool_ok_json(&json!({
                    "projectSlug": args["slug"],
                    "fromRevisionNo": args.get("from_revision_no").or_else(|| args.get("fromRevisionNo")),
                    "toRevisionNo": args.get("to_revision_no").or_else(|| args.get("toRevisionNo")),
                    "servedBy": "upstream_nas"
                })),
                "manage_project_version" => tool_ok_json(&json!({
                    "ok": true,
                    "action": args["action"],
                    "slug": args["slug"],
                    "servedBy": "upstream_nas"
                })),
                _ => tool_err_text(format!("unexpected tool: {name}")),
            };
            jsonrpc_response(jsonrpc_ok(id, res), None)
        }

        async fn call_tool(app: &Router, name: &str, args: Value) -> Value {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "method": "tools/call",
                                "params": { "name": name, "arguments": args }
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice(
                &axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
                    .await
                    .unwrap(),
            )
            .unwrap()
        }

        // Part A: standalone local execution of all 7 manage_project_version actions + compare + enriched list/get
        let tmp = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("vault_local")),
                Some(&tmp.path().join("ws_local")),
                None,
                "docker",
            )
            .unwrap(),
        );
        let b1 = b"SCENE_V1";
        let b2 = b"SCENE_V2_MOD";
        let h1 = vault_core::CasStore::hash_bytes(b1);
        let h2 = vault_core::CasStore::hash_bytes(b2);
        state.put_verified_blob(&h1, b1).unwrap();
        state.put_verified_blob(&h2, b2).unwrap();
        {
            let eng = state.lock_engine().unwrap();
            eng.upsert_project_revision(vault_core::UpsertProjectRevisionInput {
                slug: "ver-mcp".into(),
                name: "Version MCP".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: String::new(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "nas".into(),
                metadata: None,
                changelog: "init".into(),
                expected_revision_no: None,
                files: vec![vault_core::ProjectFileRefInput {
                    rel_path: "main.pmm".into(),
                    blake3_hash: h1.clone(),
                    raw_size: b1.len() as u64,
                    file_role: None,
                    is_executable: false,
                }],
                references: None,
                branch_name: Some("main".into()),
                parent_revision_no: None,
                version_label: Some("v1.0".into()),
                is_release: Some(true),
                force_new_revision: false,
            })
            .unwrap();
            eng.upsert_project_revision(vault_core::UpsertProjectRevisionInput {
                slug: "ver-mcp".into(),
                name: "Version MCP".into(),
                project_type: "mmd_pv".into(),
                status: "in_progress".into(),
                description: String::new(),
                tags: vec![],
                local_dir: String::new(),
                cover_path: String::new(),
                source_node: "nas".into(),
                metadata: None,
                changelog: "edit".into(),
                expected_revision_no: None,
                files: vec![vault_core::ProjectFileRefInput {
                    rel_path: "main.pmm".into(),
                    blake3_hash: h2.clone(),
                    raw_size: b2.len() as u64,
                    file_role: None,
                    is_executable: false,
                }],
                references: None,
                branch_name: None,
                parent_revision_no: None,
                version_label: None,
                is_release: None,
                force_new_revision: false,
            })
            .unwrap();
        }
        let local_app = crate::http_server::build_router(Arc::clone(&state), None);

        // create_branch & create_tag
        let br = call_tool(
            &local_app,
            "manage_project_version",
            json!({
                "slug": "ver-mcp",
                "action": "create_branch",
                "name": "feat/cam",
                "targetRevisionNo": 1
            }),
        )
        .await;
        assert_eq!(br["result"]["isError"], false);

        let tg = call_tool(
            &local_app,
            "manage_project_version",
            json!({
                "slug": "ver-mcp",
                "action": "create_tag",
                "name": "v1.0-tag",
                "target_revision_no": 1
            }),
        )
        .await;
        assert_eq!(tg["result"]["isError"], false);

        // enriched list_projects & get_project
        let lp = call_tool(&local_app, "list_projects", json!({})).await;
        assert_eq!(lp["result"]["structuredContent"]["projects"][0]["activeBranch"], "main");
        assert!(lp["result"]["structuredContent"]["projects"][0]["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "branch" && r["name"] == "feat/cam"));

        let gp = call_tool(&local_app, "get_project", json!({ "slug": "ver-mcp" })).await;
        let gp_sc = &gp["result"]["structuredContent"];
        assert_eq!(gp_sc["project"]["activeBranch"], "main");
        assert!(gp_sc["refs"].as_array().unwrap().len() >= 3);
        let r1 = gp_sc["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["revisionNo"] == 1)
            .unwrap();
        assert_eq!(r1["branchName"], "main");
        assert_eq!(r1["versionLabel"], "v1.0");
        assert_eq!(r1["isRelease"], true);

        // compare_project_revisions with both snake_case and camelCase
        let cmp_snake = call_tool(
            &local_app,
            "compare_project_revisions",
            json!({ "slug": "ver-mcp", "from_revision_no": 1, "to_revision_no": 2 }),
        )
        .await;
        assert_eq!(cmp_snake["result"]["isError"], false);
        assert_eq!(
            cmp_snake["result"]["structuredContent"]["modifiedFiles"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let cmp_camel = call_tool(
            &local_app,
            "compare_project_revisions",
            json!({ "slug": "ver-mcp", "fromRevisionNo": 1, "toRevisionNo": 2 }),
        )
        .await;
        assert_eq!(cmp_camel["result"]["isError"], false);
        assert_eq!(
            cmp_camel["result"]["structuredContent"]["fromLabel"],
            "v1.0"
        );

        // switch_branch -> feat/cam, update_revision -> r2, rollback -> main to r1 (creates r3)
        let sw = call_tool(
            &local_app,
            "manage_project_version",
            json!({ "slug": "ver-mcp", "action": "switch_branch", "branchName": "feat/cam" }),
        )
        .await;
        assert_eq!(sw["result"]["structuredContent"]["project"]["activeBranch"], "feat/cam");

        let upd = call_tool(
            &local_app,
            "manage_project_version",
            json!({
                "slug": "ver-mcp",
                "action": "update_revision",
                "revisionNo": 2,
                "versionLabel": "v1.1-wip",
                "changelog": "updated notes",
                "isRelease": false
            }),
        )
        .await;
        assert_eq!(upd["result"]["isError"], false);

        let rb = call_tool(
            &local_app,
            "manage_project_version",
            json!({
                "slug": "ver-mcp",
                "action": "rollback",
                "targetRevisionNo": 1,
                "branchName": "main",
                "restoreReferences": true,
                "versionLabel": "v1.0-rb"
            }),
        )
        .await;
        assert_eq!(rb["result"]["structuredContent"]["project"]["currentRevisionNo"], 3);

        // delete_ref feat/cam (active is now main!)
        let dr = call_tool(
            &local_app,
            "manage_project_version",
            json!({ "slug": "ver-mcp", "action": "delete_ref", "kind": "branch", "name": "feat/cam" }),
        )
        .await;
        assert_eq!(dr["result"]["isError"], false);

        // prune r2 (unreferenced non-release) + try pruning r1 (protected release/tag)
        let pr = call_tool(
            &local_app,
            "manage_project_version",
            json!({ "slug": "ver-mcp", "action": "prune", "revisionNos": [1, 2] }),
        )
        .await;
        assert_eq!(pr["result"]["isError"], false);
        assert_eq!(
            pr["result"]["structuredContent"]["deletedRevisionNos"],
            json!([2])
        );
        assert!(!pr["result"]["structuredContent"]["skippedProtected"]
            .as_array()
            .unwrap()
            .is_empty());

        // Part B: Edge-mirror routing (compare fallback on miss + manage write-through online/offline)
        let mock_state = MockState::default();
        let mock_router = Router::new()
            .route("/mcp", post(mock_nas_mcp))
            .with_state(mock_state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let server_task = tokio::spawn(async move {
            axum::serve(listener, mock_router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });

        let edge_state = Arc::new(
            AppState::initialize_with_options(
                Some(&tmp.path().join("vault_edge")),
                Some(&tmp.path().join("ws_edge")),
                None,
                "desktop",
            )
            .unwrap(),
        );
        {
            let eng = edge_state.lock_engine().unwrap();
            let mut cfg = eng.get_edge_mirror_config().unwrap();
            cfg.mode = vault_core::EdgeMirrorMode::EdgeMirror;
            cfg.enabled = true;
            cfg.remote_url = mock_url;
            eng.db().save_edge_mirror_config(&cfg).unwrap();
        }
        let edge_app = crate::http_server::build_router(Arc::clone(&edge_state), None);

        // Miss locally -> compare_project_revisions falls back to Primary NAS (hits == 1)
        let cmp_miss = call_tool(
            &edge_app,
            "compare_project_revisions",
            json!({ "slug": "nas-proj", "fromRevisionNo": 1, "toRevisionNo": 3 }),
        )
        .await;
        assert_eq!(
            cmp_miss["result"]["structuredContent"]["servedBy"],
            "upstream_nas"
        );
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 1);

        // manage_project_version writes through to Primary NAS first (hits == 2)
        let wt = call_tool(
            &edge_app,
            "manage_project_version",
            json!({
                "slug": "nas-proj",
                "action": "create_branch",
                "name": "feat/lighting",
                "targetRevisionNo": 2
            }),
        )
        .await;
        assert_eq!(wt["result"]["structuredContent"]["servedBy"], "upstream_nas");
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 2);

        // Invalid args rejected with JSON-RPC -32602 without forwarding to Primary NAS
        let bad = call_tool(
            &edge_app,
            "manage_project_version",
            json!({ "slug": "nas-proj", "action": "delete_ref", "name": "oops" }),
        )
        .await;
        assert_eq!(bad["error"]["code"], -32602);
        let bad_rb_branch_type = call_tool(
            &edge_app,
            "manage_project_version",
            json!({ "slug": "nas-proj", "action": "rollback", "targetRevisionNo": 1, "branchName": 123 }),
        )
        .await;
        assert_eq!(bad_rb_branch_type["error"]["code"], -32602);
        let bad_rb_branch_name = call_tool(
            &edge_app,
            "manage_project_version",
            json!({ "slug": "nas-proj", "action": "rollback", "targetRevisionNo": 1, "branchName": "../evil" }),
        )
        .await;
        assert_eq!(bad_rb_branch_name["error"]["code"], -32602);
        let bad_label = call_tool(
            &edge_app,
            "manage_project_version",
            json!({ "slug": "nas-proj", "action": "update_revision", "revisionNo": 1, "versionLabel": "bad\nlabel" }),
        )
        .await;
        assert_eq!(bad_label["error"]["code"], -32602);
        let bad_cmp_slug = call_tool(
            &edge_app,
            "compare_project_revisions",
            json!({ "slug": "BAD SLUG", "fromRevisionNo": 1, "toRevisionNo": 2 }),
        )
        .await;
        assert_eq!(bad_cmp_slug["error"]["code"], -32602);
        assert_eq!(mock_state.hits.load(Ordering::SeqCst), 2);

        // Offline write-through fails closed
        let _ = tx.send(());
        server_task.await.unwrap();

        let offline = call_tool(
            &edge_app,
            "manage_project_version",
            json!({ "slug": "nas-proj", "action": "switch_branch", "branchName": "main" }),
        )
        .await;
        assert_eq!(offline["result"]["isError"], true);
        assert!(offline["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(MCP_WRITE_THROUGH_ABORT_PREFIX));
    }
}
