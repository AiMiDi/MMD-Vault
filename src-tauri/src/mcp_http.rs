use crate::service::{ApiError, AppState};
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
            let (resp_opt, sid) = dispatch_single_message(&state, msg.clone()).await;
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

    let (resp_opt, new_session) = dispatch_single_message(&state, payload).await;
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
            match call_mcp_tool(state, tool_name, args).await {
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
                Ok(val) => (Some(jsonrpc_ok(id, val)), None),
                Err(err) => (Some(jsonrpc_error(id, -32603, err.message)), None),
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
                Err((code, msg)) => (Some(jsonrpc_error(id, code, msg)), None),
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
                Err(err) => (Some(jsonrpc_error(id, -32603, err.message)), None),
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
// 25 URL MCP Tools (Skills Hub, Ratings/Iteration, Vault, Mirror & Tools)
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

async fn call_mcp_tool(
    state: &Arc<AppState>,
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
            Ok(v) => Ok(tool_ok_json(&v)),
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

        // tools/list includes all 3 new tools (total 25)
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
        assert_eq!(tools.len(), 25);
        for name in ["list_skill_updates", "rate_skill", "iterate_skill"] {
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
}
