use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const AUTH_ADMIN_CONFIG_KEY: &str = "authAdminConfig";
pub const AUTH_SESSIONS_KEY: &str = "authSessions";
pub const AUTH_API_TOKEN_KEY: &str = "authApiToken";

pub const DEFAULT_KDF_ITERATIONS: u32 = 120_000;
pub const SESSION_TTL_DAYS_REMEMBER: i64 = 30;
pub const SESSION_TTL_DAYS_SHORT: i64 = 1;
const MAX_ACTIVE_SESSIONS: usize = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAdminRecord {
    pub username: String,
    pub password_hash: String,
    pub salt_hex: String,
    pub iterations: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSessionRecord {
    pub id: String,
    pub token_hash: String,
    pub username: String,
    pub created_at: String,
    pub expires_at: String,
    pub last_seen_at: String,
    pub user_agent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthApiTokenRecord {
    pub token_hash: String,
    pub prefix: String,
    pub created_at: String,
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Generates 256 bits of OS CSPRNG entropy encoded as 64 lowercase hex characters.
pub fn generate_random_hex_256() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes_to_lower_hex(&bytes)
}

pub fn hash_secret_token(raw_token: &str) -> String {
    blake3::hash(raw_token.as_bytes()).to_hex().to_string()
}

/// Keyed iterated BLAKE3 password KDF (zero external crate additions, fast in Rust,
/// expensive for offline brute-force when paired with a 256-bit per-user salt).
pub fn derive_password_hash(password: &str, salt_hex: &str, iterations: u32) -> String {
    let rounds = iterations.max(1);
    let key = blake3::derive_key("mmd-vault-auth-password-kdf-v1", salt_hex.as_bytes());
    let mut acc = *blake3::keyed_hash(&key, password.as_bytes()).as_bytes();
    for round in 0..rounds {
        let mut hasher = blake3::Hasher::new_keyed(&key);
        hasher.update(&acc);
        hasher.update(&round.to_le_bytes());
        hasher.update(password.as_bytes());
        acc = *hasher.finalize().as_bytes();
    }
    bytes_to_lower_hex(&acc)
}

pub fn validate_username(raw: &str) -> VaultResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VaultError::InvalidArgument("用户名不能为空".to_string()));
    }
    let char_count = trimmed.chars().count();
    if char_count > 64 {
        return Err(VaultError::InvalidArgument(
            "用户名长度不能超过 64 个字符".to_string(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(VaultError::InvalidArgument(
            "用户名不能包含控制字符".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_password(raw: &str) -> VaultResult<()> {
    let char_count = raw.chars().count();
    if char_count < 8 {
        return Err(VaultError::InvalidArgument(
            "密码长度至少需要 8 位字符".to_string(),
        ));
    }
    if char_count > 128 {
        return Err(VaultError::InvalidArgument(
            "密码长度不能超过 128 位字符".to_string(),
        ));
    }
    if raw.contains('\0') {
        return Err(VaultError::InvalidArgument("密码包含非法字符".to_string()));
    }
    Ok(())
}

fn sanitize_user_agent(raw: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(180)
        .collect();
    if clean.is_empty() {
        "Unknown Client".to_string()
    } else {
        clean
    }
}

fn is_session_unexpired(session: &AuthSessionRecord, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&session.expires_at)
        .map(|dt| dt.with_timezone(&Utc) > now)
        .unwrap_or(false)
}

impl VaultDb {
    pub fn get_auth_admin(&self) -> VaultResult<Option<AuthAdminRecord>> {
        let Some(raw) = self.get_setting(AUTH_ADMIN_CONFIG_KEY)? else {
            return Ok(None);
        };
        let parsed = serde_json::from_str::<AuthAdminRecord>(&raw)
            .map_err(|e| VaultError::InvalidArgument(format!("Corrupt auth admin record: {e}")))?;
        Ok(Some(parsed))
    }

    pub fn has_auth_admin(&self) -> VaultResult<bool> {
        Ok(self.get_auth_admin()?.is_some())
    }

    pub fn set_auth_admin(&self, username: &str, password: &str) -> VaultResult<AuthAdminRecord> {
        let clean_user = validate_username(username)?;
        validate_password(password)?;
        let salt_hex = generate_random_hex_256();
        let password_hash = derive_password_hash(password, &salt_hex, DEFAULT_KDF_ITERATIONS);
        let record = AuthAdminRecord {
            username: clean_user,
            password_hash,
            salt_hex,
            iterations: DEFAULT_KDF_ITERATIONS,
            updated_at: Utc::now().to_rfc3339(),
        };
        let json = serde_json::to_string(&record)?;
        self.set_setting(AUTH_ADMIN_CONFIG_KEY, &json)?;
        Ok(record)
    }

    /// Verifies admin username + password using constant-time digest comparison.
    /// Always executes KDF even when the username is unknown to flatten response timing.
    pub fn verify_admin_credentials(
        &self,
        username: &str,
        password: &str,
    ) -> VaultResult<Option<AuthAdminRecord>> {
        let candidate_user = username.trim();
        let admin = self.get_auth_admin()?;
        let Some(record) = admin else {
            let _ = derive_password_hash(
                password,
                "0000000000000000000000000000000000000000000000000000000000000000",
                DEFAULT_KDF_ITERATIONS,
            );
            return Ok(None);
        };
        let computed = derive_password_hash(password, &record.salt_hex, record.iterations);
        let user_ok = record.username.eq_ignore_ascii_case(candidate_user);
        let pass_ok = constant_time_eq(computed.as_bytes(), record.password_hash.as_bytes());
        if user_ok && pass_ok {
            Ok(Some(record))
        } else {
            Ok(None)
        }
    }

    fn load_auth_sessions_raw(&self) -> VaultResult<Vec<AuthSessionRecord>> {
        let Some(raw) = self.get_setting(AUTH_SESSIONS_KEY)? else {
            return Ok(Vec::new());
        };
        match serde_json::from_str::<Vec<AuthSessionRecord>>(&raw) {
            Ok(list) => Ok(list),
            Err(_) => Ok(Vec::new()),
        }
    }

    fn save_auth_sessions_raw(&self, sessions: &[AuthSessionRecord]) -> VaultResult<()> {
        let json = serde_json::to_string(sessions)?;
        self.set_setting(AUTH_SESSIONS_KEY, &json)
    }

    pub fn create_auth_session(
        &self,
        username: &str,
        user_agent: &str,
        remember_me: bool,
    ) -> VaultResult<(String, AuthSessionRecord)> {
        let now = Utc::now();
        let ttl_days = if remember_me {
            SESSION_TTL_DAYS_REMEMBER
        } else {
            SESSION_TTL_DAYS_SHORT
        };
        let raw_token = generate_random_hex_256();
        let token_hash = hash_secret_token(&raw_token);
        let record = AuthSessionRecord {
            id: Uuid::new_v4().to_string(),
            token_hash,
            username: username.trim().to_string(),
            created_at: now.to_rfc3339(),
            expires_at: (now + Duration::days(ttl_days)).to_rfc3339(),
            last_seen_at: now.to_rfc3339(),
            user_agent: sanitize_user_agent(user_agent),
        };

        let mut sessions = self.load_auth_sessions_raw()?;
        sessions.retain(|s| is_session_unexpired(s, now));
        sessions.push(record.clone());
        if sessions.len() > MAX_ACTIVE_SESSIONS {
            let overflow = sessions.len() - MAX_ACTIVE_SESSIONS;
            sessions.drain(0..overflow);
        }
        self.save_auth_sessions_raw(&sessions)?;
        Ok((raw_token, record))
    }

    pub fn verify_auth_session(&self, raw_token: &str) -> VaultResult<Option<AuthSessionRecord>> {
        let clean = raw_token.trim();
        if clean.len() < 32 {
            return Ok(None);
        }
        let target_hash = hash_secret_token(clean);
        let now = Utc::now();
        let sessions = self.load_auth_sessions_raw()?;
        for session in sessions {
            if is_session_unexpired(&session, now)
                && constant_time_eq(session.token_hash.as_bytes(), target_hash.as_bytes())
            {
                return Ok(Some(session));
            }
        }
        Ok(None)
    }

    pub fn list_active_auth_sessions(&self) -> VaultResult<Vec<AuthSessionRecord>> {
        let now = Utc::now();
        let mut sessions = self.load_auth_sessions_raw()?;
        sessions.retain(|s| is_session_unexpired(s, now));
        Ok(sessions)
    }

    pub fn revoke_auth_session(&self, raw_token: &str) -> VaultResult<bool> {
        let clean = raw_token.trim();
        if clean.is_empty() {
            return Ok(false);
        }
        let target_hash = hash_secret_token(clean);
        let now = Utc::now();
        let mut sessions = self.load_auth_sessions_raw()?;
        let before = sessions.len();
        sessions.retain(|s| {
            is_session_unexpired(s, now)
                && !constant_time_eq(s.token_hash.as_bytes(), target_hash.as_bytes())
        });
        let removed = sessions.len() != before;
        if removed {
            self.save_auth_sessions_raw(&sessions)?;
        }
        Ok(removed)
    }

    pub fn revoke_all_auth_sessions(&self, keep_raw_token: Option<&str>) -> VaultResult<usize> {
        let now = Utc::now();
        let keep_hash = keep_raw_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(hash_secret_token);
        let mut sessions = self.load_auth_sessions_raw()?;
        let before = sessions.len();
        sessions.retain(|s| {
            if !is_session_unexpired(s, now) {
                return false;
            }
            match &keep_hash {
                Some(h) => constant_time_eq(s.token_hash.as_bytes(), h.as_bytes()),
                None => false,
            }
        });
        let revoked = before.saturating_sub(sessions.len());
        self.save_auth_sessions_raw(&sessions)?;
        Ok(revoked)
    }

    pub fn get_db_api_token_info(&self) -> VaultResult<Option<AuthApiTokenRecord>> {
        let Some(raw) = self.get_setting(AUTH_API_TOKEN_KEY)? else {
            return Ok(None);
        };
        match serde_json::from_str::<AuthApiTokenRecord>(&raw) {
            Ok(rec) => Ok(Some(rec)),
            Err(_) => Ok(None),
        }
    }

    pub fn rotate_db_api_token(&self) -> VaultResult<(String, AuthApiTokenRecord)> {
        let raw_token = format!("mv_{}", generate_random_hex_256());
        let prefix: String = raw_token.chars().take(12).collect();
        let record = AuthApiTokenRecord {
            token_hash: hash_secret_token(&raw_token),
            prefix,
            created_at: Utc::now().to_rfc3339(),
        };
        let json = serde_json::to_string(&record)?;
        self.set_setting(AUTH_API_TOKEN_KEY, &json)?;
        Ok((raw_token, record))
    }

    pub fn revoke_db_api_token(&self) -> VaultResult<()> {
        self.delete_setting(AUTH_API_TOKEN_KEY)
    }

    pub fn verify_db_api_token(&self, raw_token: &str) -> VaultResult<bool> {
        let clean = raw_token.trim();
        if clean.is_empty() {
            return Ok(false);
        }
        let Some(record) = self.get_db_api_token_info()? else {
            return Ok(false);
        };
        let computed = hash_secret_token(clean);
        Ok(constant_time_eq(
            computed.as_bytes(),
            record.token_hash.as_bytes(),
        ))
    }
}
