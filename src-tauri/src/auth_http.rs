use crate::service::{ApiError, AppState};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vault_core::auth::{SESSION_TTL_DAYS_REMEMBER, SESSION_TTL_DAYS_SHORT};

pub const SESSION_COOKIE_NAME: &str = "mv_session";

const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
const LOGIN_LOCKOUT: Duration = Duration::from_secs(15 * 60);
const LOGIN_MAX_FAILURES: u32 = 5;
const MAX_TRACKED_RATE_LIMIT_KEYS: usize = 2048;

#[derive(Debug, Clone)]
struct ThrottleEntry {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct AuthRateLimiter {
    entries: Mutex<HashMap<String, ThrottleEntry>>,
}

impl AuthRateLimiter {
    pub fn check_locked(&self, client_key: &str) -> Option<u64> {
        let mut guard = self.entries.lock().ok()?;
        let now = Instant::now();
        let entry = guard.get_mut(client_key)?;
        if let Some(until) = entry.locked_until {
            if until > now {
                return Some(until.duration_since(now).as_secs().max(1));
            }
            entry.locked_until = None;
            entry.failures = 0;
            entry.window_start = now;
        }
        None
    }

    pub fn record_failure(&self, client_key: &str) -> Option<u64> {
        let Ok(mut guard) = self.entries.lock() else {
            return None;
        };
        let now = Instant::now();
        if guard.len() >= MAX_TRACKED_RATE_LIMIT_KEYS {
            guard.retain(|_, v| {
                v.locked_until.map(|u| u > now).unwrap_or(false)
                    || now.duration_since(v.window_start) < LOGIN_WINDOW
            });
            if guard.len() >= MAX_TRACKED_RATE_LIMIT_KEYS {
                guard.clear();
            }
        }
        let entry = guard
            .entry(client_key.to_string())
            .or_insert_with(|| ThrottleEntry {
                failures: 0,
                window_start: now,
                locked_until: None,
            });
        if now.duration_since(entry.window_start) > LOGIN_WINDOW {
            entry.failures = 0;
            entry.window_start = now;
        }
        entry.failures += 1;
        if entry.failures >= LOGIN_MAX_FAILURES {
            let until = now + LOGIN_LOCKOUT;
            entry.locked_until = Some(until);
            return Some(LOGIN_LOCKOUT.as_secs());
        }
        None
    }

    pub fn record_success(&self, client_key: &str) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.remove(client_key);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusResponse {
    pub auth_required: bool,
    pub authenticated: bool,
    pub auth_method: String,
    pub lan_bypass: bool,
    pub needs_setup: bool,
    pub setup_requires_api_token: bool,
    pub username: Option<String>,
    pub has_password_account: bool,
    pub has_api_token: bool,
    pub has_env_api_token: bool,
    pub has_db_api_token: bool,
    pub db_api_token_prefix: Option<String>,
    pub active_sessions: usize,
    pub mode: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSetupRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default = "default_true")]
    pub remember_me: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthLoginRequest {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default = "default_true")]
    pub remember_me: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthChangePasswordRequest {
    #[serde(default)]
    pub current_password: Option<String>,
    pub new_password: String,
    #[serde(default)]
    pub new_username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthRotateApiTokenResponse {
    pub token: String,
    pub prefix: String,
    pub created_at: String,
    pub has_env_api_token: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthActionResponse {
    pub ok: bool,
    pub message: String,
    pub status: AuthStatusResponse,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestAuthKind {
    Open,
    LanBypass,
    Session(String),
    ApiToken,
}

/// Returns true ONLY for loopback, RFC1918 private IPv4, IPv4 link-local,
/// IPv6 loopback (`::1`), IPv6 ULA (`fc00::/7`), or IPv6 link-local (`fe80::/10`).
/// Properly unwraps IPv4-mapped IPv6 (`::ffff:192.168.x.x`) on dual-stack sockets.
pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_loopback() || mapped.is_private() || mapped.is_link_local();
            }
            if v6.is_loopback() {
                return true;
            }
            let seg0 = v6.segments()[0];
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            is_ula || is_link_local
        }
    }
}

fn has_reverse_proxy_headers(headers: &HeaderMap) -> bool {
    const PROXY_HEADERS: &[&str] = &[
        "x-forwarded-for",
        "x-real-ip",
        "x-forwarded-proto",
        "x-forwarded-host",
        "x-forwarded-ssl",
        "forwarded",
        "cf-connecting-ip",
    ];
    PROXY_HEADERS.iter().any(|name| headers.contains_key(*name))
}

/// Strict anti-spoof LAN detector:
/// - Requires a known TCP peer IP (fails closed when absent).
/// - Peer IP must be a private/loopback/link-local LAN address.
/// - Request MUST NOT carry any reverse-proxy forwarding headers (so external traffic
///   proxied via local Lucky/Caddy/Nginx on `127.0.0.1` ALWAYS requires authentication,
///   even if an attacker spoofs `X-Forwarded-For: 192.168.1.1`).
pub fn is_direct_lan_request(peer_ip: Option<IpAddr>, headers: &HeaderMap) -> bool {
    let Some(ip) = peer_ip else {
        return false;
    };
    if has_reverse_proxy_headers(headers) {
        return false;
    }
    is_lan_ip(ip)
}

pub fn extract_query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("token=") {
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

pub fn extract_api_token_from_headers(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    headers
        .get("x-vault-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| extract_query_token(query))
}

pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for raw_header in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = raw_header.to_str() else {
            continue;
        };
        for segment in cookie_str.split(';') {
            let trimmed = segment.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
                let clean = val.trim();
                if !clean.is_empty() {
                    return Some(clean.to_string());
                }
            }
        }
    }
    None
}

pub fn is_secure_request(headers: &HeaderMap) -> bool {
    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        if proto
            .split(',')
            .next()
            .map(|p| p.trim().eq_ignore_ascii_case("https"))
            .unwrap_or(false)
        {
            return true;
        }
    }
    if let Some(ssl) = headers
        .get("x-forwarded-ssl")
        .and_then(|v| v.to_str().ok())
    {
        if ssl.trim().eq_ignore_ascii_case("on") {
            return true;
        }
    }
    if let Some(fwd) = headers.get("forwarded").and_then(|v| v.to_str().ok()) {
        if fwd.to_ascii_lowercase().contains("proto=https") {
            return true;
        }
    }
    false
}

pub fn build_session_cookie_header(
    raw_token: &str,
    remember_me: bool,
    secure: bool,
) -> Option<HeaderValue> {
    let max_age = if remember_me {
        SESSION_TTL_DAYS_REMEMBER * 86_400
    } else {
        SESSION_TTL_DAYS_SHORT * 86_400
    };
    let secure_part = if secure { "; Secure" } else { "" };
    let val = format!(
        "{SESSION_COOKIE_NAME}={raw_token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure_part}"
    );
    HeaderValue::from_str(&val).ok()
}

pub fn build_clear_session_cookie_header(secure: bool) -> HeaderValue {
    let secure_part = if secure { "; Secure" } else { "" };
    let val =
        format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_part}");
    HeaderValue::from_str(&val)
        .unwrap_or_else(|_| HeaderValue::from_static("mv_session=; Path=/; HttpOnly; Max-Age=0"))
}

pub fn extract_client_ip_key(headers: &HeaderMap) -> String {
    for name in ["cf-connecting-ip", "x-real-ip", "x-forwarded-for"] {
        if let Some(raw) = headers.get(name).and_then(|v| v.to_str().ok()) {
            if let Some(first) = raw.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
                return first.chars().take(96).collect();
            }
        }
    }
    "direct".to_string()
}

pub fn extract_user_agent(headers: &HeaderMap) -> String {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Browser")
        .to_string()
}

fn origin_authority(origin: &str) -> Option<&str> {
    let trimmed = origin.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    Some(rest.split('/').next().unwrap_or(rest))
}

fn request_host_authority(headers: &HeaderMap) -> Option<String> {
    if let Some(xfh) = headers
        .get("x-forwarded-host")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(xfh.to_string());
    }
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Blocks cross-site POST/PUT/PATCH/DELETE requests authenticated solely via cookie.
pub fn verify_same_origin_for_cookie_mutation(headers: &HeaderMap) -> bool {
    let Some(origin_raw) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let trimmed_origin = origin_raw.trim();
    if trimmed_origin.is_empty() {
        return true;
    }
    if trimmed_origin.eq_ignore_ascii_case("null") {
        return false;
    }
    let Some(origin_host) = origin_authority(trimmed_origin) else {
        return false;
    };
    let Some(req_host) = request_host_authority(headers) else {
        return false;
    };
    origin_host.eq_ignore_ascii_case(&req_host)
}

fn is_public_auth_path(path: &str) -> bool {
    matches!(
        path,
        "/api/health"
            | "/api/v2/capabilities"
            | "/api/auth/status"
            | "/api/auth/setup"
            | "/api/auth/login"
            | "/api/auth/logout"
    )
}

fn is_unsafe_http_method(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

pub async fn vault_auth_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    let is_protected_path =
        path.starts_with("/api/") || path == "/mcp" || path.starts_with("/mcp/");
    if req.method() == Method::OPTIONS || !is_protected_path || is_public_auth_path(path) {
        return next.run(req).await;
    }

    let api_token = extract_api_token_from_headers(req.headers(), req.uri().query());
    let session_cookie = extract_session_cookie(req.headers());
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    let is_direct_lan = is_direct_lan_request(peer_ip, req.headers());
    let method = req.method().clone();
    let headers_snapshot = req.headers().clone();

    let auth_res = match state.try_authorize_request_cached(
        session_cookie.as_deref(),
        api_token.as_deref(),
        is_direct_lan,
    ) {
        Some(res) => Ok(res),
        None => {
            let state_bg = Arc::clone(&state);
            tokio::task::spawn_blocking(move || {
                state_bg.authorize_request(
                    session_cookie.as_deref(),
                    api_token.as_deref(),
                    is_direct_lan,
                )
            })
            .await
        }
    };

    match auth_res {
        Ok(Ok(RequestAuthKind::Open))
        | Ok(Ok(RequestAuthKind::LanBypass))
        | Ok(Ok(RequestAuthKind::ApiToken)) => next.run(req).await,
        Ok(Ok(RequestAuthKind::Session(_))) => {
            if is_unsafe_http_method(&method)
                && !verify_same_origin_for_cookie_mutation(&headers_snapshot)
            {
                return ApiError::forbidden("跨站请求已被安全策略拦截，请从同源页面操作")
                    .into_response();
            }
            next.run(req).await
        }
        Ok(Err(err)) => err.into_response(),
        Err(join_err) => ApiError::internal(format!("Auth task join error: {join_err}"))
            .into_response(),
    }
}

pub async fn handle_auth_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    req: Request,
) -> Result<impl IntoResponse, ApiError> {
    let session_cookie = extract_session_cookie(&headers);
    let api_token = extract_api_token_from_headers(&headers, req.uri().query());
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    let is_direct_lan = is_direct_lan_request(peer_ip, &headers);
    let status = tokio::task::spawn_blocking(move || {
        state.get_auth_status(
            session_cookie.as_deref(),
            api_token.as_deref(),
            is_direct_lan,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;
    Ok(Json(status))
}

pub async fn handle_auth_setup(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<AuthSetupRequest>,
) -> Result<Response, ApiError> {
    let secure = is_secure_request(&headers);
    let ua = extract_user_agent(&headers);
    let remember = body.remember_me;
    let (raw_session, status) =
        tokio::task::spawn_blocking(move || state.setup_admin_account(body, &ua))
            .await
            .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;

    let mut resp = Json(AuthActionResponse {
        ok: true,
        message: "管理员账号初始化完成并已自动登录".to_string(),
        status,
    })
    .into_response();
    if let Some(cookie) = build_session_cookie_header(&raw_session, remember, secure) {
        resp.headers_mut().append(header::SET_COOKIE, cookie);
    }
    Ok(resp)
}

pub async fn handle_auth_login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<AuthLoginRequest>,
) -> Result<Response, ApiError> {
    let client_key = extract_client_ip_key(&headers);
    let secure = is_secure_request(&headers);
    let ua = extract_user_agent(&headers);
    let remember = body.remember_me;
    let (raw_session, status) =
        tokio::task::spawn_blocking(move || state.login_with_credentials(body, &client_key, &ua))
            .await
            .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;

    let mut resp = Json(AuthActionResponse {
        ok: true,
        message: "登录成功".to_string(),
        status,
    })
    .into_response();
    if let Some(cookie) = build_session_cookie_header(&raw_session, remember, secure) {
        resp.headers_mut().append(header::SET_COOKIE, cookie);
    }
    Ok(resp)
}

pub async fn handle_auth_logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let secure = is_secure_request(&headers);
    let session_cookie = extract_session_cookie(&headers);
    let status = tokio::task::spawn_blocking(move || state.logout_session(session_cookie.as_deref()))
        .await
        .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;

    let mut resp = Json(AuthActionResponse {
        ok: true,
        message: "已退出登录".to_string(),
        status,
    })
    .into_response();
    resp.headers_mut().append(
        header::SET_COOKIE,
        build_clear_session_cookie_header(secure),
    );
    Ok(resp)
}

pub async fn handle_auth_change_password(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<AuthChangePasswordRequest>,
) -> Result<Response, ApiError> {
    let secure = is_secure_request(&headers);
    let ua = extract_user_agent(&headers);
    let session_cookie = extract_session_cookie(&headers);
    let (new_session_opt, status) = tokio::task::spawn_blocking(move || {
        state.change_admin_password(body, session_cookie.as_deref(), &ua)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;

    let mut resp = Json(AuthActionResponse {
        ok: true,
        message: "管理员密码已更新，其他设备会话已自动下线".to_string(),
        status,
    })
    .into_response();
    if let Some(raw_session) = new_session_opt {
        if let Some(cookie) = build_session_cookie_header(&raw_session, true, secure) {
            resp.headers_mut().append(header::SET_COOKIE, cookie);
        }
    }
    Ok(resp)
}

pub async fn handle_auth_rotate_api_token(
    State(state): State<Arc<AppState>>,
) -> Result<impl IntoResponse, ApiError> {
    let res = tokio::task::spawn_blocking(move || state.rotate_db_api_token())
        .await
        .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;
    Ok(Json(res))
}

pub async fn handle_auth_revoke_api_token(
    State(state): State<Arc<AppState>>,
    req: Request,
) -> Result<impl IntoResponse, ApiError> {
    let session_cookie = extract_session_cookie(req.headers());
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    let is_direct_lan = is_direct_lan_request(peer_ip, req.headers());
    let status = tokio::task::spawn_blocking(move || {
        state.revoke_db_api_token(session_cookie.as_deref(), is_direct_lan)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;
    Ok(Json(AuthActionResponse {
        ok: true,
        message: "已撤销数据库 API Token".to_string(),
        status,
    }))
}

pub async fn handle_auth_revoke_other_sessions(
    State(state): State<Arc<AppState>>,
    req: Request,
) -> Result<impl IntoResponse, ApiError> {
    let session_cookie = extract_session_cookie(req.headers());
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    let is_direct_lan = is_direct_lan_request(peer_ip, req.headers());
    let (revoked, status) = tokio::task::spawn_blocking(move || {
        state.revoke_other_sessions(session_cookie.as_deref(), is_direct_lan)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Auth task join error: {e}")))??;
    Ok(Json(AuthActionResponse {
        ok: true,
        message: format!("已强制下线 {revoked} 个其他设备会话"),
        status,
    }))
}
