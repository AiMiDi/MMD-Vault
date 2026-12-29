use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::versioning::normalize_rel_path;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

pub const SKILL_FILE_BYTE_LIMIT: u64 = 24_000;
pub const SKILL_AGGREGATE_TOKEN_LIMIT: u64 = 20_000;
pub const SKILL_BUDGET_WARN_RATIO: f64 = 0.80;
const MAX_RATING_TEXT_CHARS: usize = 4_000;
const MAX_RATER_NAME_CHARS: usize = 128;
const VALID_RATING_OUTCOMES: &[&str] = &["success", "partial", "failed", "outdated"];
const VALID_RATER_KINDS: &[&str] = &["ai", "human"];

// -----------------------------------------------------------------------------
// Enums & Core Models (camelCase JSON, snake_case enums per frozen spec #191)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonTier {
    Memory,
    Rule,
    Skill,
}

impl LessonTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            LessonTier::Memory => "memory",
            LessonTier::Rule => "rule",
            LessonTier::Skill => "skill",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "rule" => LessonTier::Rule,
            "skill" => LessonTier::Skill,
            _ => LessonTier::Memory,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonStatus {
    Active,
    Archived,
    Superseded,
}

impl LessonStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            LessonStatus::Active => "active",
            LessonStatus::Archived => "archived",
            LessonStatus::Superseded => "superseded",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "archived" => LessonStatus::Archived,
            "superseded" => LessonStatus::Superseded,
            _ => LessonStatus::Active,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonCandidateStatus {
    Pending,
    ApprovedMemory,
    ApprovedRule,
    ApprovedSkill,
    Rejected,
}

impl LessonCandidateStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            LessonCandidateStatus::Pending => "pending",
            LessonCandidateStatus::ApprovedMemory => "approved_memory",
            LessonCandidateStatus::ApprovedRule => "approved_rule",
            LessonCandidateStatus::ApprovedSkill => "approved_skill",
            LessonCandidateStatus::Rejected => "rejected",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "approved_memory" => LessonCandidateStatus::ApprovedMemory,
            "approved_rule" => LessonCandidateStatus::ApprovedRule,
            "approved_skill" => LessonCandidateStatus::ApprovedSkill,
            "rejected" => LessonCandidateStatus::Rejected,
            _ => LessonCandidateStatus::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SkillMatchType {
    #[serde(rename = "fts")]
    Fts,
    #[serde(rename = "like")]
    Like,
    #[serde(rename = "fts+like")]
    FtsAndLike,
}

impl SkillMatchType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SkillMatchType::Fts => "fts",
            SkillMatchType::Like => "like",
            SkillMatchType::FtsAndLike => "fts+like",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub scope: String,
    pub current_revision_id: Option<String>,
    pub current_revision_no: u64,
    pub content_hash: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub tags: Vec<String>,
    pub frontmatter: serde_json::Value,
    pub source_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_type: Option<SkillMatchType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(default)]
    pub avg_score: f64,
    #[serde(default)]
    pub rating_count: u64,
    #[serde(default)]
    pub latest_revision_avg_score: f64,
    #[serde(default)]
    pub latest_revision_rating_count: u64,
    #[serde(default)]
    pub needs_iteration: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRevisionRecord {
    pub id: String,
    pub skill_slug: String,
    pub revision_no: u64,
    pub parent_revision_id: Option<String>,
    pub content_hash: String,
    pub changelog: String,
    pub source_node: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRevisionFileRecord {
    pub revision_id: String,
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub mime_type: String,
    pub is_text: bool,
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetail {
    pub skill: SkillSummary,
    pub skill_md: String,
    pub files: Vec<SkillRevisionFileRecord>,
    pub revisions: Vec<SkillRevisionRecord>,
    #[serde(default)]
    pub recent_ratings: Vec<SkillRatingRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRatingRecord {
    pub id: String,
    pub skill_slug: String,
    pub revision_no: u64,
    pub score: u8,
    pub outcome: String,
    pub rater_kind: String,
    pub rater_name: String,
    pub feedback: String,
    pub suggested_changes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillRatingInput {
    pub slug: String,
    #[serde(default)]
    pub revision_no: Option<u64>,
    pub score: u8,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub rater_kind: Option<String>,
    #[serde(default)]
    pub rater_name: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub suggested_changes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillUpdateItem {
    pub slug: String,
    pub name: String,
    pub scope: String,
    pub revision_no: u64,
    pub previous_revision_no: Option<u64>,
    pub changelog: String,
    pub changed_files_summary: String,
    pub added_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub removed_files: Vec<String>,
    pub source_node: String,
    pub updated_at: String,
    pub avg_score: f64,
    pub rating_count: u64,
    pub needs_iteration: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LowScoreSkillItem {
    pub slug: String,
    pub name: String,
    pub scope: String,
    pub revision_no: u64,
    pub avg_score: f64,
    pub rating_count: u64,
    pub latest_outcome: String,
    pub latest_feedback: String,
    pub suggested_changes: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillUpdatesSummary {
    pub updates: Vec<SkillUpdateItem>,
    pub low_score_skills: Vec<LowScoreSkillItem>,
    pub total_skills: u64,
    pub rated_skills: u64,
    pub needs_iteration_count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ChangedFilesDiff {
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    modified: Vec<String>,
    #[serde(default)]
    removed: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
struct SkillRatingAggregate {
    avg_score: f64,
    rating_count: u64,
    latest_revision_avg_score: f64,
    latest_revision_rating_count: u64,
    needs_iteration: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillManifestFileEntry {
    pub rel_path: String,
    pub blake3_hash: String,
    pub raw_size: u64,
    pub mime_type: String,
    pub is_text: bool,
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillManifestEntry {
    pub slug: String,
    pub scope: String,
    pub current_revision_no: u64,
    pub content_hash: String,
    pub updated_at: String,
    pub files: Vec<SkillManifestFileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillManifestResponse {
    pub generated_at: String,
    pub skills: Vec<SkillManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillLessonRecord {
    pub id: String,
    pub scope: String,
    pub tier: LessonTier,
    pub slug: String,
    pub title: String,
    pub problem: String,
    pub error_signature: String,
    pub solution: String,
    pub tags: Vec<String>,
    pub target_path: String,
    pub content_hash: String,
    pub source_candidate_id: Option<String>,
    pub source_node: String,
    pub hit_count: u64,
    pub last_hit_at: Option<String>,
    pub status: LessonStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_type: Option<SkillMatchType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillLessonCandidateRecord {
    pub id: String,
    pub scope: String,
    pub signal_type: String,
    pub recommended_tier: LessonTier,
    pub confidence: f64,
    pub fingerprint: String,
    pub title: String,
    pub problem_summary: String,
    pub error_signature: String,
    pub resolution_summary: String,
    pub tags: Vec<String>,
    pub draft_markdown: String,
    pub evidence: serde_json::Value,
    pub status: LessonCandidateStatus,
    pub occurrence_count: u64,
    pub source_node: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillAuditLogRecord {
    pub id: i64,
    pub scope: String,
    pub action: String,
    pub target_slug: String,
    pub actor_node: String,
    pub detail: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillBudgetItem {
    pub kind: String,
    pub slug: String,
    pub title: String,
    pub bytes: u64,
    pub estimated_tokens: u64,
    #[serde(default)]
    pub on_demand_bytes: u64,
    #[serde(default)]
    pub on_demand_tokens: u64,
    pub over_file_limit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillBudgetSummary {
    pub scope: String,
    pub file_byte_limit: u64,
    pub aggregate_token_limit: u64,
    pub warn_ratio: f64,
    pub total_bytes: u64,
    pub total_estimated_tokens: u64,
    #[serde(default)]
    pub on_demand_total_bytes: u64,
    #[serde(default)]
    pub on_demand_total_tokens: u64,
    pub warn: bool,
    pub over_budget: bool,
    pub items: Vec<SkillBudgetItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillFileInput {
    pub rel_path: String,
    #[serde(default)]
    pub blake3_hash: Option<String>,
    #[serde(default)]
    pub raw_size: Option<u64>,
    #[serde(default)]
    pub content_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub is_text: Option<bool>,
    #[serde(default)]
    pub is_executable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSkillRevisionInput {
    pub slug: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub expected_revision_no: Option<u64>,
    #[serde(default)]
    pub expected_content_hash: Option<String>,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub source_node: Option<String>,
    #[serde(default)]
    pub files: Vec<SkillFileInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillPushStatus {
    Pushed,
    Unchanged,
    NeedsBlobs,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPushResult {
    pub slug: String,
    pub status: SkillPushStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_id: Option<String>,
    pub revision_no: u64,
    pub content_hash: String,
    pub file_count: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub missing_blobs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillConflictInfo {
    pub slug: String,
    pub current_revision_no: u64,
    pub current_content_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordLessonInput {
    pub title: String,
    pub problem: String,
    pub solution: String,
    #[serde(default)]
    pub error_signature: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default = "default_memory_tier")]
    pub tier: LessonTier,
    #[serde(default)]
    pub signal_type: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub target_path: String,
    #[serde(default)]
    pub evidence: Option<serde_json::Value>,
    #[serde(default)]
    pub source_node: String,
}

fn default_memory_tier() -> LessonTier {
    LessonTier::Memory
}

fn default_confidence() -> f64 {
    0.8
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordLessonResult {
    pub written_directly: bool,
    pub written_to_disk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<SkillLessonRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<SkillLessonCandidateRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonReviewAction {
    Approve,
    Reject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLessonCandidateInput {
    pub action: LessonReviewAction,
    #[serde(default)]
    pub target_tier: Option<LessonTier>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub actor_node: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLessonCandidateResult {
    pub candidate: SkillLessonCandidateRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<SkillLessonRecord>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedFrontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub frontmatter_json: serde_json::Value,
    pub body: String,
}

// -----------------------------------------------------------------------------
// Pure Helpers
// -----------------------------------------------------------------------------

/// Validates skill slug against `^[a-z0-9][a-z0-9-]{1,62}$`.
pub fn is_valid_skill_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    if bytes.len() < 2 || bytes.len() > 63 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub fn contains_cjk(text: &str) -> bool {
    text.chars().any(is_cjk_char)
}

#[inline]
fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

/// CJK-aware token estimation: `ceil(cjk_chars / 1.5 + non_cjk_chars / 4.0)`.
pub fn estimate_cjk_tokens(text: &str) -> u64 {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if is_cjk_char(ch) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    if cjk == 0 && other == 0 {
        return 0;
    }
    ((cjk as f64 / 1.5) + (other as f64 / 4.0)).ceil() as u64
}

pub fn estimate_tokens(text: &str) -> u64 {
    estimate_cjk_tokens(text)
}

/// Deterministic content hash across sorted `(rel_path, blake3_hash, raw_size)` entries.
pub fn compute_skill_content_hash(files: &[(String, String, u64)]) -> String {
    let mut sorted: Vec<(&str, &str, u64)> = files
        .iter()
        .map(|(p, h, sz)| (p.as_str(), h.as_str(), *sz))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = blake3::Hasher::new();
    for (rel_path, blake3_hash, raw_size) in sorted {
        hasher.update(rel_path.as_bytes());
        hasher.update(b"\0");
        hasher.update(blake3_hash.to_ascii_lowercase().as_bytes());
        hasher.update(b"\0");
        hasher.update(raw_size.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

/// Deterministic deduplication fingerprint for lesson candidates within a scope.
pub fn compute_lesson_fingerprint(
    scope: &str,
    tier: LessonTier,
    title: &str,
    error_signature: &str,
    problem: &str,
) -> String {
    let normalize = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut hasher = blake3::Hasher::new();
    hasher.update(normalize(scope).as_bytes());
    hasher.update(b"\0");
    hasher.update(tier.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(normalize(title).as_bytes());
    hasher.update(b"\0");
    let sig = normalize(error_signature);
    if !sig.is_empty() {
        hasher.update(sig.as_bytes());
    } else {
        hasher.update(normalize(problem).as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

/// Parses structured conflict info from `VaultError::Conflict("SKILL_CONFLICT:...")`.
pub fn parse_skill_conflict_error(err: &VaultError) -> Option<SkillConflictInfo> {
    if let VaultError::Conflict(msg) = err {
        if let Some(rest) = msg.strip_prefix("SKILL_CONFLICT:") {
            let mut parts = rest.splitn(3, ':');
            let slug = parts.next()?.to_string();
            let current_revision_no = parts.next()?.parse::<u64>().ok()?;
            let current_content_hash = parts.next()?.to_string();
            return Some(SkillConflictInfo {
                slug,
                current_revision_no,
                current_content_hash,
            });
        }
    }
    None
}

/// Scrubs common API keys, Bearer tokens, vault tokens, passwords, JWTs, and PEM private keys.
pub fn redact_secrets(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }

    // 1. PEM private key blocks
    let mut stage1 = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start_idx) = rest.find("-----BEGIN ") {
        stage1.push_str(&rest[..start_idx]);
        let after_begin = &rest[start_idx..];
        let header_end = after_begin.find("-----");
        let is_private_key = header_end
            .and_then(|_| after_begin.lines().next())
            .map(|line| line.contains("PRIVATE KEY"))
            .unwrap_or(false);
        if is_private_key {
            if let Some(end_marker) = after_begin.find("-----END ") {
                let tail = &after_begin[end_marker..];
                let block_end = tail
                    .find('\n')
                    .map(|nl| end_marker + nl)
                    .unwrap_or(after_begin.len());
                stage1.push_str("[REDACTED]");
                rest = &after_begin[block_end..];
                continue;
            }
            stage1.push_str("[REDACTED]");
            rest = "";
            break;
        }
        stage1.push_str("-----BEGIN ");
        rest = &after_begin["-----BEGIN ".len()..];
    }
    stage1.push_str(rest);

    // 2. Line-by-line header & key-value redaction
    let mut out_lines = Vec::new();
    for line in stage1.split('\n') {
        let mut s = redact_header_value_ci(line, "x-vault-token", ":");
        s = redact_header_value_ci(&s, "authorization", ":");
        s = redact_bearer_tokens(&s);
        s = redact_kv_secrets(&s);
        s = redact_prefixed_tokens(&s);
        out_lines.push(s);
    }
    out_lines.join("\n")
}

fn redact_header_value_ci(line: &str, header: &str, sep: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let needle = format!("{header}{sep}");
    if let Some(pos) = lower.find(&needle) {
        let prefix_end = pos + needle.len();
        let after = &line[prefix_end..];
        let ws_len = after.len() - after.trim_start().len();
        let value_start = prefix_end + ws_len;
        let val = &line[value_start..];
        if header == "authorization" && val.to_ascii_lowercase().starts_with("bearer ") {
            // Let `redact_bearer_tokens` preserve `Bearer [REDACTED]`.
            return line.to_string();
        }
        if val.starts_with("[REDACTED]") || val.trim().is_empty() {
            return line.to_string();
        }
        let mut end = value_start;
        for (i, ch) in val.char_indices() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']') {
                break;
            }
            end = value_start + i + ch.len_utf8();
        }
        if end > value_start {
            return format!("{}[REDACTED]{}", &line[..value_start], &line[end..]);
        }
    }
    line.to_string()
}

fn redact_bearer_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut idx = 0usize;
    let lower = line.to_ascii_lowercase();
    while idx < line.len() {
        let Some(rel) = lower[idx..].find("bearer ") else {
            out.push_str(&line[idx..]);
            break;
        };
        let pos = idx + rel;
        let tok_start = pos + 7;
        // Require word boundary before `bearer `
        let boundary_ok = pos == 0
            || !line[..pos]
                .chars()
                .next_back()
                .map(|c| c.is_ascii_alphanumeric() || c == '_')
                .unwrap_or(false);
        if !boundary_ok {
            out.push_str(&line[idx..tok_start]);
            idx = tok_start;
            continue;
        }
        let after = &line[tok_start..];
        let mut tok_len = 0usize;
        for (i, ch) in after.char_indices() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']' | '}') {
                break;
            }
            tok_len = i + ch.len_utf8();
        }
        let tok = &after[..tok_len];
        out.push_str(&line[idx..tok_start]);
        if !tok.is_empty() && tok != "[REDACTED]" {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(tok);
        }
        idx = tok_start + tok_len;
    }
    out
}

fn redact_kv_secrets(line: &str) -> String {
    const SECRET_KEYS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "auth_token",
        "client_secret",
        "private_key",
    ];
    let mut result = line.to_string();
    for key in SECRET_KEYS {
        let mut search_from = 0usize;
        loop {
            let lower = result.to_ascii_lowercase();
            let Some(rel) = lower[search_from..].find(key) else {
                break;
            };
            let start = search_from + rel;
            let end_key = start + key.len();
            let prev_ok = start == 0
                || !result[..start]
                    .chars()
                    .next_back()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_')
                    .unwrap_or(false);
            if !prev_ok || end_key >= result.len() {
                search_from = end_key;
                continue;
            }
            let after_key = &result[end_key..];
            let trimmed_after = after_key.trim_start_matches(['"', '\'', ' ', '\t']);
            let sep_offset = after_key.len() - trimmed_after.len();
            let Some(sep_char) = trimmed_after.chars().next() else {
                break;
            };
            if sep_char != '=' && sep_char != ':' {
                search_from = end_key;
                continue;
            }
            let val_area_start = end_key + sep_offset + sep_char.len_utf8();
            let val_area = &result[val_area_start..];
            let ws_len = val_area.len() - val_area.trim_start().len();
            let val_start = val_area_start + ws_len;
            let mut val_slice = &result[val_start..];
            let quote = val_slice
                .chars()
                .next()
                .filter(|c| *c == '"' || *c == '\'');
            let (inner_start, inner_end) = if let Some(q) = quote {
                val_slice = &val_slice[q.len_utf8()..];
                let end_q = val_slice.find(q).unwrap_or(val_slice.len());
                (val_start + q.len_utf8(), val_start + q.len_utf8() + end_q)
            } else {
                let mut end = 0usize;
                for (i, ch) in val_slice.char_indices() {
                    if ch.is_whitespace() || matches!(ch, ',' | ';' | ')' | ']' | '}') {
                        break;
                    }
                    end = i + ch.len_utf8();
                }
                (val_start, val_start + end)
            };
            let current_val = &result[inner_start..inner_end];
            if current_val.len() >= 4 && current_val != "[REDACTED]" {
                let replacement = "[REDACTED]";
                result = format!(
                    "{}{}{}",
                    &result[..inner_start],
                    replacement,
                    &result[inner_end..]
                );
                search_from = inner_start + replacement.len();
            } else {
                search_from = inner_end.max(end_key + 1);
            }
        }
    }
    result
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

fn redact_prefixed_tokens(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let boundary = i == 0 || !is_token_char(bytes[i - 1]);
        if boundary {
            let slice = &line[i..];
            let matched = is_known_secret_prefix(slice);
            if let Some(tok_len) = matched {
                out.push_str("[REDACTED]");
                i += tok_len;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_known_secret_prefix(s: &str) -> Option<usize> {
    let prefixes: &[(&str, usize)] = &[
        ("github_pat_", 20),
        ("sk-ant-", 16),
        ("sk-proj-", 16),
        ("sk-", 16),
        ("ghp_", 16),
        ("gho_", 16),
        ("ghu_", 16),
        ("ghs_", 16),
        ("ghr_", 16),
        ("AIza", 20),
        ("xoxb-", 16),
        ("xoxp-", 16),
        ("AKIA", 16),
    ];
    for (prefix, min_len) in prefixes {
        if s.starts_with(prefix) {
            let tok_len = s
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
                .count();
            if tok_len >= *min_len {
                return Some(tok_len);
            }
        }
    }
    // JWT token: eyJ... . ... . ...
    if s.starts_with("eyJ") {
        let tok_len = s.bytes().take_while(|b| is_token_char(*b)).count();
        let candidate = &s[..tok_len];
        if tok_len >= 30 && candidate.bytes().filter(|b| *b == b'.').count() == 2 {
            return Some(tok_len);
        }
    }
    None
}

/// Parses optional YAML frontmatter (`--- ... ---`) from a `SKILL.md` file.
pub fn parse_skill_frontmatter(markdown: &str) -> ParsedFrontmatter {
    let trimmed = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    let mut map = serde_json::Map::new();
    let mut body = trimmed.to_string();

    if let Some(after_open) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    {
        let close_pos = after_open
            .find("\n---\n")
            .map(|i| (i, 5))
            .or_else(|| after_open.find("\n---\r\n").map(|i| (i, 6)))
            .or_else(|| {
                if after_open.ends_with("\n---") {
                    Some((after_open.len() - 4, 4))
                } else {
                    None
                }
            });
        if let Some((end_idx, delim_len)) = close_pos {
            let fm_text = &after_open[..end_idx];
            body = after_open[end_idx + delim_len..].trim_start().to_string();
            let mut in_tags_list = false;
            for raw_line in fm_text.lines() {
                let line = raw_line.trim_end();
                if line.trim().is_empty() || line.trim_start().starts_with('#') {
                    continue;
                }
                if in_tags_list {
                    let t = line.trim_start();
                    if let Some(item) = t.strip_prefix("- ") {
                        let cleaned = unquote_yaml(item.trim());
                        if !cleaned.is_empty() {
                            tags.push(cleaned);
                        }
                        continue;
                    } else {
                        in_tags_list = false;
                    }
                }
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    let val_raw = v.trim();
                    match key {
                        "name" => {
                            let val = unquote_yaml(val_raw);
                            if !val.is_empty() {
                                map.insert(key.to_string(), serde_json::Value::String(val.clone()));
                                name = Some(val);
                            }
                        }
                        "description" => {
                            let val = unquote_yaml(val_raw);
                            if !val.is_empty() {
                                map.insert(key.to_string(), serde_json::Value::String(val.clone()));
                                description = Some(val);
                            }
                        }
                        "tags" => {
                            if val_raw.is_empty() {
                                in_tags_list = true;
                            } else if val_raw.starts_with('[') && val_raw.ends_with(']') {
                                let inner = &val_raw[1..val_raw.len() - 1];
                                for part in inner.split(',') {
                                    let cleaned = unquote_yaml(part.trim());
                                    if !cleaned.is_empty() {
                                        tags.push(cleaned);
                                    }
                                }
                            } else {
                                for part in val_raw.split(',') {
                                    let cleaned = unquote_yaml(part.trim());
                                    if !cleaned.is_empty() {
                                        tags.push(cleaned);
                                    }
                                }
                            }
                        }
                        _ => {
                            let val = unquote_yaml(val_raw);
                            if !key.is_empty() {
                                map.insert(key.to_string(), serde_json::Value::String(val));
                            }
                        }
                    }
                }
            }
            if !tags.is_empty() {
                map.insert(
                    "tags".to_string(),
                    serde_json::Value::Array(
                        tags.iter()
                            .map(|t| serde_json::Value::String(t.clone()))
                            .collect(),
                    ),
                );
            }
        }
    }

    ParsedFrontmatter {
        name,
        description,
        tags,
        frontmatter_json: serde_json::Value::Object(map),
        body,
    }
}

fn unquote_yaml(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

pub fn guess_mime_type(rel_path: &str, is_text: bool) -> String {
    let ext = std::path::Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "txt" | "log" | "cfg" | "ini" => "text/plain; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "yaml" | "yml" => "application/yaml; charset=utf-8",
        "toml" => "application/toml; charset=utf-8",
        "py" => "text/x-python; charset=utf-8",
        "sh" => "text/x-shellscript; charset=utf-8",
        "ps1" => "text/plain; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "ts" => "text/typescript; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ if is_text => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn looks_text_path(rel_path: &str) -> bool {
    let ext = std::path::Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "md" | "markdown"
            | "txt"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "py"
            | "sh"
            | "ps1"
            | "bat"
            | "cmd"
            | "js"
            | "mjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "css"
            | "html"
            | "xml"
            | "csv"
            | "ini"
            | "cfg"
            | "svg"
    )
}

fn escape_like_pattern(token: &str) -> String {
    let mut out = String::with_capacity(token.len() + 4);
    out.push('%');
    for ch in token.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

fn build_fts_query(query: &str) -> Option<String> {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|t| !t.is_empty() && !contains_cjk(t))
        .map(|t| {
            let escaped = t.replace('"', "\"\"");
            format!("\"{escaped}\"*")
        })
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

fn tokenize_search_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in query.split_whitespace() {
        let t = raw.trim();
        if !t.is_empty() {
            tokens.push(t.to_lowercase());
        }
    }
    if tokens.is_empty() && !query.trim().is_empty() {
        tokens.push(query.trim().to_lowercase());
    }
    tokens
}

fn round_2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

fn apply_rating_aggregate(summary: &mut SkillSummary, agg: SkillRatingAggregate) {
    summary.avg_score = agg.avg_score;
    summary.rating_count = agg.rating_count;
    summary.latest_revision_avg_score = agg.latest_revision_avg_score;
    summary.latest_revision_rating_count = agg.latest_revision_rating_count;
    summary.needs_iteration = agg.needs_iteration;
}

fn compute_changed_files_diff(
    parent_files: Option<&[(String, String)]>,
    current_files: &[(String, String)],
) -> ChangedFilesDiff {
    let Some(parent) = parent_files else {
        let mut added: Vec<String> = current_files.iter().map(|(p, _)| p.clone()).collect();
        added.sort();
        return ChangedFilesDiff {
            added,
            modified: Vec::new(),
            removed: Vec::new(),
        };
    };

    let parent_map: HashMap<&str, &str> =
        parent.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();
    let cur_map: HashMap<&str, &str> = current_files
        .iter()
        .map(|(p, h)| (p.as_str(), h.as_str()))
        .collect();

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut removed = Vec::new();

    for (path, cur_hash) in &cur_map {
        match parent_map.get(path) {
            None => added.push((*path).to_string()),
            Some(parent_hash) => {
                if !cur_hash.eq_ignore_ascii_case(parent_hash) {
                    modified.push((*path).to_string());
                }
            }
        }
    }
    for path in parent_map.keys() {
        if !cur_map.contains_key(path) {
            removed.push((*path).to_string());
        }
    }
    added.sort();
    modified.sort();
    removed.sort();
    ChangedFilesDiff {
        added,
        modified,
        removed,
    }
}

fn format_changed_files_summary(
    is_initial: bool,
    total_files: u64,
    diff: &ChangedFilesDiff,
) -> String {
    if is_initial {
        return format!("首次入库 ({total_files} 文件)");
    }
    let a = diff.added.len();
    let m = diff.modified.len();
    let r = diff.removed.len();
    let total_changed = a + m + r;
    let counts = format!("(+{a} ~{m} -{r})");
    if total_changed == 0 {
        return format!("无文件变更 {counts}");
    }
    let verb = if a > 0 {
        "新增"
    } else if m > 0 {
        "修改"
    } else {
        "删除"
    };
    if total_changed > 3 {
        let first = diff
            .added
            .first()
            .or_else(|| diff.modified.first())
            .or_else(|| diff.removed.first())
            .map(String::as_str)
            .unwrap_or("");
        return format!("{verb} {first} 等 {counts}");
    }
    let non_empty_buckets = (a > 0) as u8 + (m > 0) as u8 + (r > 0) as u8;
    if non_empty_buckets == 1 {
        let list = if a > 0 {
            &diff.added
        } else if m > 0 {
            &diff.modified
        } else {
            &diff.removed
        };
        format!("{verb} {} {counts}", list.join(", "))
    } else {
        let mut parts = Vec::new();
        if !diff.added.is_empty() {
            parts.push(format!("新增 {}", diff.added.join(", ")));
        }
        if !diff.modified.is_empty() {
            parts.push(format!("修改 {}", diff.modified.join(", ")));
        }
        if !diff.removed.is_empty() {
            parts.push(format!("删除 {}", diff.removed.join(", ")));
        }
        format!("{} {counts}", parts.join(", "))
    }
}

fn load_revision_file_hashes(
    conn: &rusqlite::Connection,
    revision_id: &str,
) -> VaultResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT rel_path, blake3_hash FROM skill_revision_files WHERE revision_id = ?1 ORDER BY rel_path ASC",
    )?;
    let rows = stmt.query_map(params![revision_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.collect::<Result<_, _>>().map_err(Into::into)
}

fn norm_scope(scope: Option<&str>) -> String {
    let s = scope.map(str::trim).unwrap_or("");
    if s.is_empty() {
        "global".to_string()
    } else {
        s.to_string()
    }
}

// -----------------------------------------------------------------------------
// Skills & Revisions CRUD / Search / Manifest
// -----------------------------------------------------------------------------

pub fn upsert_skill_revision(
    db: &VaultDb,
    cas: &CasStore,
    input: UpsertSkillRevisionInput,
) -> VaultResult<SkillPushResult> {
    let slug = input.slug.trim().to_string();
    if !is_valid_skill_slug(&slug) {
        return Err(VaultError::InvalidArgument(format!(
            "Invalid skill slug '{slug}': must match ^[a-z0-9][a-z0-9-]{{1,62}}$"
        )));
    }
    let scope = norm_scope(input.scope.as_deref());
    let source_node = input.source_node.unwrap_or_default();
    let changelog = input.changelog.unwrap_or_default();

    if input.files.is_empty() {
        return Err(VaultError::InvalidArgument(format!(
            "Skill '{slug}' must include at least one file"
        )));
    }

    // Check existing skill head and optimistic conflict guard
    let existing = db.get_skill_summary(&slug, true)?;
    let (current_rev_id, current_rev_no, current_hash) = match &existing {
        Some(s) => (
            s.current_revision_id.clone(),
            s.current_revision_no,
            s.content_hash.clone(),
        ),
        None => (None, 0, String::new()),
    };

    if !input.force {
        if let Some(exp_rev) = input.expected_revision_no {
            if exp_rev != current_rev_no {
                return Err(VaultError::Conflict(format!(
                    "SKILL_CONFLICT:{slug}:{current_rev_no}:{current_hash}"
                )));
            }
        }
        if let Some(ref exp_hash) = input.expected_content_hash {
            let exp_norm = exp_hash.trim().to_ascii_lowercase();
            if !exp_norm.is_empty() && exp_norm != current_hash.to_ascii_lowercase() {
                return Err(VaultError::Conflict(format!(
                    "SKILL_CONFLICT:{slug}:{current_rev_no}:{current_hash}"
                )));
            }
        }
    }

    // Resolve files: inline content -> CAS + DB, hash-only -> check CAS presence
    struct PreparedFile {
        rel_path: String,
        blake3_hash: String,
        raw_size: u64,
        mime_type: String,
        is_text: bool,
        is_executable: bool,
    }

    let mut prepared_by_path: BTreeMap<String, PreparedFile> = BTreeMap::new();
    let mut missing_blobs: Vec<String> = Vec::new();
    let mut missing_seen: HashSet<String> = HashSet::new();
    let mut skill_md_raw: Option<String> = None;

    for f in input.files {
        let rel_path = normalize_rel_path(&f.rel_path)?;
        let inline_bytes: Option<Vec<u8>> = if let Some(bytes) = f.content_bytes {
            Some(bytes)
        } else {
            f.content_text.map(|t| t.into_bytes())
        };

        let (blake3_hash, raw_size, is_text) = if let Some(bytes) = inline_bytes {
            if rel_path.eq_ignore_ascii_case("SKILL.md") {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    skill_md_raw = Some(text.to_string());
                }
            }
            let info = cas.put_bytes(&bytes, Some(&rel_path))?;
            db.ensure_blob_present(
                &info.blake3_hash,
                info.raw_size,
                info.stored_size,
                info.compression,
            )?;
            let is_txt = f
                .is_text
                .unwrap_or_else(|| looks_text_path(&rel_path) || std::str::from_utf8(&bytes).is_ok());
            (info.blake3_hash, info.raw_size, is_txt)
        } else if let Some(ref hash_raw) = f.blake3_hash {
            let h = hash_raw.trim().to_ascii_lowercase();
            let exists_on_disk = cas.locate_existing_blob(&h)?.is_some();
            if !exists_on_disk {
                if missing_seen.insert(h.clone()) {
                    missing_blobs.push(h);
                }
                continue;
            }
            let (path_on_disk, comp, stored_size) = cas.locate_existing_blob(&h)?.unwrap();
            let size = if let Some(rs) = f.raw_size {
                rs
            } else if let Some(b) = db.get_blob(&h)? {
                b.raw_size
            } else {
                let raw = cas.read_blob_bytes(&h, Some(comp))?;
                let _ = path_on_disk;
                raw.len() as u64
            };
            db.ensure_blob_present(&h, size, stored_size, comp)?;
            if rel_path.eq_ignore_ascii_case("SKILL.md") && skill_md_raw.is_none() {
                if let Ok(raw) = cas.read_blob_bytes(&h, Some(comp)) {
                    if let Ok(text) = std::str::from_utf8(&raw) {
                        skill_md_raw = Some(text.to_string());
                    }
                }
            }
            let is_txt = f.is_text.unwrap_or_else(|| looks_text_path(&rel_path));
            (h, size, is_txt)
        } else {
            return Err(VaultError::InvalidArgument(format!(
                "Skill file '{rel_path}' in '{slug}' must supply contentText, contentBytes, or blake3Hash"
            )));
        };

        let mime_type = f
            .mime_type
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| guess_mime_type(&rel_path, is_text));

        prepared_by_path.insert(
            rel_path.clone(),
            PreparedFile {
                rel_path,
                blake3_hash,
                raw_size,
                mime_type,
                is_text,
                is_executable: f.is_executable,
            },
        );
    }

    if !missing_blobs.is_empty() {
        return Ok(SkillPushResult {
            slug,
            status: SkillPushStatus::NeedsBlobs,
            revision_id: current_rev_id,
            revision_no: current_rev_no,
            content_hash: current_hash,
            file_count: 0,
            total_bytes: 0,
            missing_blobs,
        });
    }

    let prepared: Vec<PreparedFile> = prepared_by_path.into_values().collect();
    let hash_inputs: Vec<(String, String, u64)> = prepared
        .iter()
        .map(|f| (f.rel_path.clone(), f.blake3_hash.clone(), f.raw_size))
        .collect();
    let content_hash = compute_skill_content_hash(&hash_inputs);
    let file_count = prepared.len() as u64;
    let total_bytes: u64 = prepared.iter().map(|f| f.raw_size).sum();

    let parsed = skill_md_raw
        .as_deref()
        .map(parse_skill_frontmatter)
        .unwrap_or_default();
    let name = input
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(parsed.name)
        .unwrap_or_else(|| slug.clone());
    let description = input
        .description
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(parsed.description)
        .unwrap_or_default();

    // Short-circuit unchanged active skill (no duplicate revision created)
    if let Some(ref s) = existing {
        if s.deleted_at.is_none()
            && s.content_hash == content_hash
            && s.scope == scope
            && s.name == name
            && s.description == description
        {
            return Ok(SkillPushResult {
                slug,
                status: SkillPushStatus::Unchanged,
                revision_id: s.current_revision_id.clone(),
                revision_no: s.current_revision_no,
                content_hash,
                file_count: s.file_count,
                total_bytes: s.total_bytes,
                missing_blobs: Vec::new(),
            });
        }
    }

    let tags = parsed.tags;
    let tags_json = serde_json::to_string(&tags)?;
    let tags_text = tags.join(" ");
    let frontmatter_json = serde_json::to_string(&parsed.frontmatter_json)?;
    let skill_md_body = parsed.body;

    let now = Utc::now().to_rfc3339();
    let next_rev_no = current_rev_no + 1;
    let rev_id = Uuid::new_v4().to_string();
    let parent_rev_id = current_rev_id;
    let created_at = existing
        .as_ref()
        .map(|s| s.created_at.clone())
        .unwrap_or_else(|| now.clone());

    let current_file_hashes: Vec<(String, String)> = prepared
        .iter()
        .map(|f| (f.rel_path.clone(), f.blake3_hash.clone()))
        .collect();

    let conn = db.connection();
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let tx_res: VaultResult<()> = (|| {
        let parent_file_hashes = match parent_rev_id.as_deref() {
            Some(pid) => Some(load_revision_file_hashes(conn, pid)?),
            None => None,
        };
        let changed_files_diff =
            compute_changed_files_diff(parent_file_hashes.as_deref(), &current_file_hashes);
        let changed_files_json = serde_json::to_string(&changed_files_diff)?;

        conn.execute(
            "INSERT INTO skills (
                slug, name, description, scope, current_revision_id, current_revision_no,
                content_hash, file_count, total_bytes, frontmatter_json, tags_json, tags_text,
                skill_md_body, source_node, created_at, updated_at, deleted_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL)
             ON CONFLICT(slug) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                scope = excluded.scope,
                current_revision_id = excluded.current_revision_id,
                current_revision_no = excluded.current_revision_no,
                content_hash = excluded.content_hash,
                file_count = excluded.file_count,
                total_bytes = excluded.total_bytes,
                frontmatter_json = excluded.frontmatter_json,
                tags_json = excluded.tags_json,
                tags_text = excluded.tags_text,
                skill_md_body = excluded.skill_md_body,
                source_node = excluded.source_node,
                updated_at = excluded.updated_at,
                deleted_at = NULL",
            params![
                slug,
                name,
                description,
                scope,
                rev_id,
                next_rev_no as i64,
                content_hash,
                file_count as i64,
                total_bytes as i64,
                frontmatter_json,
                tags_json,
                tags_text,
                skill_md_body,
                source_node,
                created_at,
                now,
            ],
        )?;

        conn.execute(
            "INSERT INTO skill_revisions (
                id, skill_slug, revision_no, parent_revision_id, content_hash,
                changelog, source_node, file_count, total_bytes, changed_files_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                rev_id,
                slug,
                next_rev_no as i64,
                parent_rev_id,
                content_hash,
                changelog,
                source_node,
                file_count as i64,
                total_bytes as i64,
                changed_files_json,
                now,
            ],
        )?;

        for pf in &prepared {
            conn.execute(
                "INSERT INTO skill_revision_files (
                    revision_id, rel_path, blake3_hash, raw_size, mime_type, is_text, is_executable
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    rev_id,
                    pf.rel_path,
                    pf.blake3_hash,
                    pf.raw_size as i64,
                    pf.mime_type,
                    if pf.is_text { 1 } else { 0 },
                    if pf.is_executable { 1 } else { 0 },
                ],
            )?;
        }

        let detail = serde_json::json!({
            "revisionNo": next_rev_no,
            "contentHash": content_hash,
            "fileCount": file_count,
            "totalBytes": total_bytes,
            "changelog": redact_secrets(&changelog),
        });
        insert_skill_audit_row(conn, &scope, "skill_upsert", &slug, &source_node, &detail, &now)?;
        Ok(())
    })();

    if let Err(err) = tx_res {
        let _ = conn.execute_batch("ROLLBACK");
        return Err(err);
    }
    conn.execute_batch("COMMIT")?;

    Ok(SkillPushResult {
        slug,
        status: SkillPushStatus::Pushed,
        revision_id: Some(rev_id),
        revision_no: next_rev_no,
        content_hash,
        file_count,
        total_bytes,
        missing_blobs: Vec::new(),
    })
}

pub fn read_skill_file_bytes(
    db: &VaultDb,
    cas: &CasStore,
    slug: &str,
    rel_path: &str,
) -> VaultResult<(SkillRevisionFileRecord, Vec<u8>)> {
    let clean_path = normalize_rel_path(rel_path)?;
    let rec = db
        .get_skill_file_record(slug, &clean_path)?
        .ok_or_else(|| {
            VaultError::NotFound(format!("File '{clean_path}' not found in skill '{slug}'"))
        })?;
    let comp = db.get_blob(&rec.blake3_hash)?.map(|b| b.compression);
    let bytes = cas.read_blob_bytes(&rec.blake3_hash, comp)?;
    Ok((rec, bytes))
}

pub fn get_skill_detail(
    db: &VaultDb,
    cas: &CasStore,
    slug: &str,
    include_deleted: bool,
) -> VaultResult<SkillDetail> {
    let skill = db
        .get_skill_summary(slug, include_deleted)?
        .ok_or_else(|| VaultError::NotFound(format!("Skill not found: {slug}")))?;
    let files = match &skill.current_revision_id {
        Some(rev_id) => db.list_skill_revision_files(rev_id)?,
        None => Vec::new(),
    };
    let revisions = db.list_skill_revisions(slug)?;
    let recent_ratings = db.list_skill_ratings(slug, None, 20)?;
    let skill_md = files
        .iter()
        .find(|f| f.rel_path.eq_ignore_ascii_case("SKILL.md"))
        .and_then(|f| {
            let comp = db.get_blob(&f.blake3_hash).ok().flatten().map(|b| b.compression);
            cas.read_blob_bytes(&f.blake3_hash, comp).ok()
        })
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();

    Ok(SkillDetail {
        skill,
        skill_md,
        files,
        revisions,
        recent_ratings,
    })
}

fn insert_skill_audit_row(
    conn: &rusqlite::Connection,
    scope: &str,
    action: &str,
    target_slug: &str,
    actor_node: &str,
    detail: &serde_json::Value,
    created_at: &str,
) -> VaultResult<()> {
    let redacted_detail = redact_secrets(&serde_json::to_string(detail)?);
    conn.execute(
        "INSERT INTO skill_audit_log (scope, action, target_slug, actor_node, detail_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![scope, action, target_slug, actor_node, redacted_detail, created_at],
    )?;
    Ok(())
}

impl VaultDb {
    fn load_skill_rating_aggregates(
        &self,
        slug_filter: Option<&str>,
    ) -> VaultResult<HashMap<String, SkillRatingAggregate>> {
        let mut out = HashMap::new();
        let mapper = |row: &rusqlite::Row<'_>| {
            let slug: String = row.get(0)?;
            let total_count = row.get::<_, i64>(1)?.max(0) as u64;
            let total_avg: Option<f64> = row.get(2)?;
            let latest_count = row.get::<_, i64>(3)?.max(0) as u64;
            let latest_avg: Option<f64> = row.get(4)?;
            let latest_flagged = row.get::<_, Option<i64>>(5)?.unwrap_or(0);

            let avg_score = if total_count > 0 {
                round_2(total_avg.unwrap_or(0.0))
            } else {
                0.0
            };
            let latest_revision_avg_score = if latest_count > 0 {
                round_2(latest_avg.unwrap_or(0.0))
            } else {
                0.0
            };
            let needs_iteration =
                (latest_count > 0 && latest_revision_avg_score < 3.5) || latest_flagged != 0;

            Ok((
                slug,
                SkillRatingAggregate {
                    avg_score,
                    rating_count: total_count,
                    latest_revision_avg_score,
                    latest_revision_rating_count: latest_count,
                    needs_iteration,
                },
            ))
        };

        if let Some(slug) = slug_filter {
            let mut stmt = self.connection().prepare(
                "SELECT
                     r.skill_slug,
                     COUNT(*),
                     AVG(r.score),
                     SUM(CASE WHEN r.revision_no = s.current_revision_no THEN 1 ELSE 0 END),
                     AVG(CASE WHEN r.revision_no = s.current_revision_no THEN r.score ELSE NULL END),
                     MAX(CASE WHEN r.revision_no = s.current_revision_no
                               AND (r.score <= 2 OR r.outcome IN ('failed', 'outdated'))
                          THEN 1 ELSE 0 END)
                 FROM skill_ratings r
                 JOIN skills s ON s.slug = r.skill_slug
                 WHERE r.skill_slug = ?1
                 GROUP BY r.skill_slug",
            )?;
            let rows = stmt.query_map(params![slug], mapper)?;
            for row in rows {
                let (k, v) = row?;
                out.insert(k, v);
            }
        } else {
            let mut stmt = self.connection().prepare(
                "SELECT
                     r.skill_slug,
                     COUNT(*),
                     AVG(r.score),
                     SUM(CASE WHEN r.revision_no = s.current_revision_no THEN 1 ELSE 0 END),
                     AVG(CASE WHEN r.revision_no = s.current_revision_no THEN r.score ELSE NULL END),
                     MAX(CASE WHEN r.revision_no = s.current_revision_no
                               AND (r.score <= 2 OR r.outcome IN ('failed', 'outdated'))
                          THEN 1 ELSE 0 END)
                 FROM skill_ratings r
                 JOIN skills s ON s.slug = r.skill_slug
                 GROUP BY r.skill_slug",
            )?;
            let rows = stmt.query_map([], mapper)?;
            for row in rows {
                let (k, v) = row?;
                out.insert(k, v);
            }
        }
        Ok(out)
    }

    pub fn get_skill_summary(
        &self,
        slug: &str,
        include_deleted: bool,
    ) -> VaultResult<Option<SkillSummary>> {
        let sql = if include_deleted {
            "SELECT slug, name, description, scope, current_revision_id, current_revision_no,
                    content_hash, file_count, total_bytes, frontmatter_json, tags_json,
                    source_node, created_at, updated_at, deleted_at
             FROM skills WHERE slug = ?1"
        } else {
            "SELECT slug, name, description, scope, current_revision_id, current_revision_no,
                    content_hash, file_count, total_bytes, frontmatter_json, tags_json,
                    source_node, created_at, updated_at, deleted_at
             FROM skills WHERE slug = ?1 AND deleted_at IS NULL"
        };
        let Some(mut summary) = self
            .connection()
            .query_row(sql, params![slug], map_skill_summary)
            .optional()?
        else {
            return Ok(None);
        };
        if let Some(agg) = self
            .load_skill_rating_aggregates(Some(&summary.slug))?
            .remove(&summary.slug)
        {
            apply_rating_aggregate(&mut summary, agg);
        }
        Ok(Some(summary))
    }

    pub fn list_skills(
        &self,
        query: Option<&str>,
        scope: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<SkillSummary>> {
        let q = query.map(str::trim).unwrap_or("");
        if !q.is_empty() {
            return self.search_skills(q, scope, include_deleted);
        }

        let mut sql = String::from(
            "SELECT slug, name, description, scope, current_revision_id, current_revision_no,
                    content_hash, file_count, total_bytes, frontmatter_json, tags_json,
                    source_node, created_at, updated_at, deleted_at
             FROM skills WHERE 1=1",
        );
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        let scope_clean = scope.map(str::trim).filter(|s| !s.is_empty());
        if scope_clean.is_some() {
            sql.push_str(" AND (scope = ?1 OR scope = 'global')");
        }
        sql.push_str(" ORDER BY updated_at DESC, slug ASC");

        let mut stmt = self.connection().prepare(&sql)?;
        let mut rows: Vec<SkillSummary> = if let Some(sc) = scope_clean {
            stmt.query_map(params![sc], map_skill_summary)?
                .collect::<Result<_, _>>()?
        } else {
            stmt.query_map([], map_skill_summary)?
                .collect::<Result<_, _>>()?
        };
        drop(stmt);

        if !rows.is_empty() {
            let aggs = self.load_skill_rating_aggregates(None)?;
            for s in &mut rows {
                if let Some(agg) = aggs.get(&s.slug) {
                    apply_rating_aggregate(s, *agg);
                }
            }
        }
        Ok(rows)
    }

    /// Hybrid FTS5 + CJK-weighted LIKE search across `skills_fts` & `skills`.
    pub fn search_skills(
        &self,
        query: &str,
        scope: Option<&str>,
        include_deleted: bool,
    ) -> VaultResult<Vec<SkillSummary>> {
        let q = query.trim();
        if q.is_empty() {
            return self.list_skills(None, scope, include_deleted);
        }
        let requested_scope = scope.map(str::trim).filter(|s| !s.is_empty());
        let has_cjk = contains_cjk(q);

        let mut fts_scores: HashMap<String, f64> = HashMap::new();
        let mut by_slug: HashMap<String, SkillSummary> = HashMap::new();

        // 1. FTS5 search for non-CJK tokens
        if let Some(fts_query) = build_fts_query(q) {
            let mut sql = String::from(
                "SELECT s.slug, s.name, s.description, s.scope, s.current_revision_id, s.current_revision_no,
                        s.content_hash, s.file_count, s.total_bytes, s.frontmatter_json, s.tags_json,
                        s.source_node, s.created_at, s.updated_at, s.deleted_at,
                        bm25(skills_fts, 4.0, 6.0, 3.0, 2.0, 1.0) AS rank_score
                 FROM skills_fts
                 JOIN skills s ON s.rowid = skills_fts.rowid
                 WHERE skills_fts MATCH ?1",
            );
            if !include_deleted {
                sql.push_str(" AND s.deleted_at IS NULL");
            }
            if requested_scope.is_some() {
                sql.push_str(" AND (s.scope = ?2 OR s.scope = 'global')");
            }
            sql.push_str(" ORDER BY rank_score ASC LIMIT 100");

            if let Ok(mut stmt) = self.connection().prepare(&sql) {
                let mapper = |row: &rusqlite::Row<'_>| {
                    let summary = map_skill_summary(row)?;
                    let bm25: f64 = row.get(15)?;
                    Ok((summary, bm25))
                };
                let res = if let Some(sc) = requested_scope {
                    stmt.query_map(params![fts_query, sc], mapper)
                } else {
                    stmt.query_map(params![fts_query], mapper)
                };
                if let Ok(rows) = res {
                    for row in rows.flatten() {
                        let (s, bm25) = row;
                        // SQLite bm25 is negative (more negative = better match)
                        let score = (-bm25).max(0.1) + 1.0;
                        fts_scores.insert(s.slug.clone(), score);
                        by_slug.insert(s.slug.clone(), s);
                    }
                }
            }
        }

        // 2. Weighted LIKE fallback when CJK is present OR FTS returned 0 hits
        let mut like_scores: HashMap<String, f64> = HashMap::new();
        if has_cjk || fts_scores.is_empty() {
            let tokens = tokenize_search_query(q);
            let mut sql = String::from(
                "SELECT slug, name, description, scope, current_revision_id, current_revision_no,
                        content_hash, file_count, total_bytes, frontmatter_json, tags_json,
                        source_node, created_at, updated_at, deleted_at, skill_md_body, tags_text
                 FROM skills WHERE 1=1",
            );
            let mut sql_params: Vec<String> = Vec::new();
            if !include_deleted {
                sql.push_str(" AND deleted_at IS NULL");
            }
            if let Some(sc) = requested_scope {
                sql.push_str(&format!(" AND (scope = ?{} OR scope = 'global')", sql_params.len() + 1));
                sql_params.push(sc.to_string());
            }
            if !tokens.is_empty() {
                sql.push_str(" AND (");
                for (idx, tok) in tokens.iter().enumerate() {
                    if idx > 0 {
                        sql.push_str(" OR ");
                    }
                    let p = sql_params.len() + 1;
                    sql_params.push(escape_like_pattern(tok));
                    sql.push_str(&format!(
                        "(LOWER(name) LIKE ?{p} ESCAPE '\\' OR LOWER(slug) LIKE ?{p} ESCAPE '\\' \
                         OR LOWER(description) LIKE ?{p} ESCAPE '\\' OR LOWER(tags_text) LIKE ?{p} ESCAPE '\\' \
                         OR LOWER(skill_md_body) LIKE ?{p} ESCAPE '\\')"
                    ));
                }
                sql.push(')');
            }
            let mut stmt = self.connection().prepare(&sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                sql_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let candidates: Vec<(SkillSummary, String, String)> = stmt
                .query_map(param_refs.as_slice(), |row| {
                    Ok((
                        map_skill_summary(row)?,
                        row.get::<_, String>(15)?,
                        row.get::<_, String>(16)?,
                    ))
                })?
                .collect::<Result<_, _>>()?;

            for (s, body, tags_text) in candidates {
                let name_l = s.name.to_lowercase();
                let slug_l = s.slug.to_lowercase();
                let desc_l = s.description.to_lowercase();
                let tags_l = tags_text.to_lowercase();
                let body_l = body.to_lowercase();

                let mut score = 0.0f64;
                for tok in &tokens {
                    if name_l.contains(tok) {
                        score += 6.0;
                    }
                    if slug_l.contains(tok) {
                        score += 4.0;
                    }
                    if desc_l.contains(tok) {
                        score += 3.0;
                    }
                    if tags_l.contains(tok) {
                        score += 2.0;
                    }
                    if body_l.contains(tok) {
                        score += 1.0;
                    }
                }
                if score > 0.0 {
                    like_scores.insert(s.slug.clone(), score);
                    by_slug.entry(s.slug.clone()).or_insert(s);
                }
            }
        }

        // 3. Merge scores with +1000.0 exact scope boost
        let aggs = if !by_slug.is_empty() {
            self.load_skill_rating_aggregates(None)?
        } else {
            HashMap::new()
        };
        let mut results: Vec<SkillSummary> = Vec::with_capacity(by_slug.len());
        for (slug, mut summary) in by_slug {
            let fts_s = fts_scores.get(&slug).copied();
            let like_s = like_scores.get(&slug).copied();
            let (match_type, mut total_score) = match (fts_s, like_s) {
                (Some(a), Some(b)) => (SkillMatchType::FtsAndLike, a + b),
                (Some(a), None) => (SkillMatchType::Fts, a),
                (None, Some(b)) => (SkillMatchType::Like, b),
                (None, None) => continue,
            };
            if let Some(req_sc) = requested_scope {
                if summary.scope == req_sc {
                    total_score += 1000.0;
                }
            }
            summary.match_type = Some(match_type);
            summary.score = Some(total_score);
            if let Some(agg) = aggs.get(&slug) {
                apply_rating_aggregate(&mut summary, *agg);
            }
            results.push(summary);
        }

        results.sort_by(|a, b| {
            b.score
                .unwrap_or(0.0)
                .partial_cmp(&a.score.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.slug.cmp(&b.slug))
        });
        Ok(results)
    }

    pub fn list_skill_revisions(&self, slug: &str) -> VaultResult<Vec<SkillRevisionRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT id, skill_slug, revision_no, parent_revision_id, content_hash,
                    changelog, source_node, file_count, total_bytes, created_at
             FROM skill_revisions WHERE skill_slug = ?1 ORDER BY revision_no DESC",
        )?;
        let rows = stmt.query_map(params![slug], |row| {
            Ok(SkillRevisionRecord {
                id: row.get(0)?,
                skill_slug: row.get(1)?,
                revision_no: row.get::<_, i64>(2)?.max(0) as u64,
                parent_revision_id: row.get(3)?,
                content_hash: row.get(4)?,
                changelog: row.get(5)?,
                source_node: row.get(6)?,
                file_count: row.get::<_, i64>(7)?.max(0) as u64,
                total_bytes: row.get::<_, i64>(8)?.max(0) as u64,
                created_at: row.get(9)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn list_skill_revision_files(
        &self,
        revision_id: &str,
    ) -> VaultResult<Vec<SkillRevisionFileRecord>> {
        let mut stmt = self.connection().prepare(
            "SELECT revision_id, rel_path, blake3_hash, raw_size, mime_type, is_text, is_executable
             FROM skill_revision_files WHERE revision_id = ?1 ORDER BY rel_path ASC",
        )?;
        let rows = stmt.query_map(params![revision_id], |row| {
            Ok(SkillRevisionFileRecord {
                revision_id: row.get(0)?,
                rel_path: row.get(1)?,
                blake3_hash: row.get(2)?,
                raw_size: row.get::<_, i64>(3)?.max(0) as u64,
                mime_type: row.get(4)?,
                is_text: row.get::<_, i64>(5)? != 0,
                is_executable: row.get::<_, i64>(6)? != 0,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn get_skill_file_record(
        &self,
        slug: &str,
        rel_path: &str,
    ) -> VaultResult<Option<SkillRevisionFileRecord>> {
        let clean = normalize_rel_path(rel_path)?;
        self.connection()
            .query_row(
                "SELECT srf.revision_id, srf.rel_path, srf.blake3_hash, srf.raw_size,
                        srf.mime_type, srf.is_text, srf.is_executable
                 FROM skill_revision_files srf
                 JOIN skills s ON s.current_revision_id = srf.revision_id
                 WHERE s.slug = ?1 AND s.deleted_at IS NULL AND srf.rel_path = ?2",
                params![slug, clean],
                |row| {
                    Ok(SkillRevisionFileRecord {
                        revision_id: row.get(0)?,
                        rel_path: row.get(1)?,
                        blake3_hash: row.get(2)?,
                        raw_size: row.get::<_, i64>(3)?.max(0) as u64,
                        mime_type: row.get(4)?,
                        is_text: row.get::<_, i64>(5)? != 0,
                        is_executable: row.get::<_, i64>(6)? != 0,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn soft_delete_skill(&self, slug: &str, actor_node: &str) -> VaultResult<String> {
        let existing = self
            .get_skill_summary(slug, false)?
            .ok_or_else(|| VaultError::NotFound(format!("Skill not found: {slug}")))?;
        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        conn.execute(
            "UPDATE skills SET deleted_at = ?1, updated_at = ?1 WHERE slug = ?2",
            params![now, slug],
        )?;
        let detail = serde_json::json!({ "deletedAt": now });
        insert_skill_audit_row(
            conn,
            &existing.scope,
            "skill_soft_delete",
            slug,
            actor_node,
            &detail,
            &now,
        )?;
        Ok(now)
    }

    pub fn get_skills_manifest(&self, scope: Option<&str>) -> VaultResult<SkillManifestResponse> {
        let skills = self.list_skills(None, scope, false)?;
        let mut entries = Vec::with_capacity(skills.len());
        for s in skills {
            let files = match &s.current_revision_id {
                Some(rev_id) => self
                    .list_skill_revision_files(rev_id)?
                    .into_iter()
                    .map(|f| SkillManifestFileEntry {
                        rel_path: f.rel_path,
                        blake3_hash: f.blake3_hash,
                        raw_size: f.raw_size,
                        mime_type: f.mime_type,
                        is_text: f.is_text,
                        is_executable: f.is_executable,
                    })
                    .collect(),
                None => Vec::new(),
            };
            entries.push(SkillManifestEntry {
                slug: s.slug,
                scope: s.scope,
                current_revision_no: s.current_revision_no,
                content_hash: s.content_hash,
                updated_at: s.updated_at,
                files,
            });
        }
        Ok(SkillManifestResponse {
            generated_at: Utc::now().to_rfc3339(),
            skills: entries,
        })
    }

    pub fn list_all_skill_protected_blob_hashes(&self) -> VaultResult<HashSet<String>> {
        let mut stmt = self
            .connection()
            .prepare("SELECT DISTINCT blake3_hash FROM skill_revision_files")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for r in rows {
            set.insert(r?);
        }
        Ok(set)
    }

    // -------------------------------------------------------------------------
    // Skill Quality Ratings & Compact Recently-Updated Skills Feed
    // -------------------------------------------------------------------------

    pub fn create_skill_rating(
        &self,
        input: CreateSkillRatingInput,
    ) -> VaultResult<SkillRatingRecord> {
        let slug = input.slug.trim().to_string();
        let skill = self
            .get_skill_summary(&slug, false)?
            .ok_or_else(|| VaultError::NotFound(format!("Skill not found: {slug}")))?;

        if !(1..=5).contains(&input.score) {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid rating score {}: must be between 1 and 5",
                input.score
            )));
        }

        let outcome = input
            .outcome
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "success".to_string());
        if !VALID_RATING_OUTCOMES.contains(&outcome.as_str()) {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid rating outcome '{outcome}': must be one of success, partial, failed, outdated"
            )));
        }

        let rater_kind = input
            .rater_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "ai".to_string());
        if !VALID_RATER_KINDS.contains(&rater_kind.as_str()) {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid raterKind '{rater_kind}': must be 'ai' or 'human'"
            )));
        }

        let revision_no = input.revision_no.unwrap_or(skill.current_revision_no);
        if revision_no == 0 {
            return Err(VaultError::InvalidArgument(
                "Invalid revisionNo 0: must be >= 1".to_string(),
            ));
        }
        if revision_no > skill.current_revision_no {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid revisionNo {revision_no}: exceeds current revision r{}",
                skill.current_revision_no
            )));
        }

        let rater_name = truncate_chars(
            input.rater_name.as_deref().map(str::trim).unwrap_or(""),
            MAX_RATER_NAME_CHARS,
        );
        let feedback_redacted = redact_secrets(
            input.feedback.as_deref().map(str::trim).unwrap_or(""),
        );
        let feedback = truncate_chars(&feedback_redacted, MAX_RATING_TEXT_CHARS);
        let suggested_redacted = redact_secrets(
            input
                .suggested_changes
                .as_deref()
                .map(str::trim)
                .unwrap_or(""),
        );
        let suggested_changes = truncate_chars(&suggested_redacted, MAX_RATING_TEXT_CHARS);

        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().to_rfc3339();

        let conn = self.connection();
        conn.execute(
            "INSERT INTO skill_ratings (
                id, skill_slug, revision_no, score, outcome, rater_kind,
                rater_name, feedback, suggested_changes, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                slug,
                revision_no as i64,
                input.score as i64,
                outcome,
                rater_kind,
                rater_name,
                feedback,
                suggested_changes,
                created_at,
            ],
        )?;
        let detail = serde_json::json!({
            "ratingId": id,
            "revisionNo": revision_no,
            "score": input.score,
            "outcome": outcome,
            "raterKind": rater_kind,
        });
        insert_skill_audit_row(
            conn,
            &skill.scope,
            "skill_rated",
            &slug,
            &rater_name,
            &detail,
            &created_at,
        )?;

        Ok(SkillRatingRecord {
            id,
            skill_slug: slug,
            revision_no,
            score: input.score,
            outcome,
            rater_kind,
            rater_name,
            feedback,
            suggested_changes,
            created_at,
        })
    }

    pub fn list_skill_ratings(
        &self,
        slug: &str,
        revision_no: Option<u64>,
        limit: usize,
    ) -> VaultResult<Vec<SkillRatingRecord>> {
        let slug_clean = slug.trim();
        let max_rows = limit.clamp(1, 200) as i64;
        if let Some(rev) = revision_no {
            let mut stmt = self.connection().prepare(
                "SELECT id, skill_slug, revision_no, score, outcome, rater_kind,
                        rater_name, feedback, suggested_changes, created_at
                 FROM skill_ratings
                 WHERE skill_slug = ?1 AND revision_no = ?2
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![slug_clean, rev as i64, max_rows], map_skill_rating)?;
            rows.collect::<Result<_, _>>().map_err(Into::into)
        } else {
            let mut stmt = self.connection().prepare(
                "SELECT id, skill_slug, revision_no, score, outcome, rater_kind,
                        rater_name, feedback, suggested_changes, created_at
                 FROM skill_ratings
                 WHERE skill_slug = ?1
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![slug_clean, max_rows], map_skill_rating)?;
            rows.collect::<Result<_, _>>().map_err(Into::into)
        }
    }

    pub fn list_skill_updates(
        &self,
        scope_filter: Option<&str>,
        limit: usize,
    ) -> VaultResult<SkillUpdatesSummary> {
        let all_skills = self.list_skills(None, scope_filter, false)?;
        let total_skills = all_skills.len() as u64;
        let rated_skills = all_skills.iter().filter(|s| s.rating_count > 0).count() as u64;
        let needs_iteration_count = all_skills.iter().filter(|s| s.needs_iteration).count() as u64;

        let max_updates = limit.clamp(1, 200);
        let selected_skills: Vec<&SkillSummary> = all_skills.iter().take(max_updates).collect();

        // Batch-load current revision metadata + parent revision number for selected skills
        struct RevMeta {
            parent_revision_id: Option<String>,
            previous_revision_no: Option<u64>,
            changelog: String,
            source_node: String,
            changed_files_json: String,
        }

        let rev_ids: Vec<String> = selected_skills
            .iter()
            .filter_map(|s| s.current_revision_id.clone())
            .collect();
        let mut rev_meta_by_id: HashMap<String, RevMeta> = HashMap::new();
        if !rev_ids.is_empty() {
            let placeholders = (1..=rev_ids.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT r.id, r.parent_revision_id, p.revision_no, r.changelog, r.source_node, r.changed_files_json
                 FROM skill_revisions r
                 LEFT JOIN skill_revisions p ON p.id = r.parent_revision_id
                 WHERE r.id IN ({placeholders})"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                rev_ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(param_refs.as_slice(), |row| {
                let id: String = row.get(0)?;
                let parent_revision_id: Option<String> = row.get(1)?;
                let previous_revision_no: Option<i64> = row.get(2)?;
                let changelog: String = row.get(3)?;
                let source_node: String = row.get(4)?;
                let changed_files_json: String = row.get(5)?;
                Ok((
                    id,
                    RevMeta {
                        parent_revision_id,
                        previous_revision_no: previous_revision_no.map(|n| n.max(0) as u64),
                        changelog,
                        source_node,
                        changed_files_json,
                    },
                ))
            })?;
            for row in rows {
                let (id, meta) = row?;
                rev_meta_by_id.insert(id, meta);
            }
        }

        // Batch-load file hashes only for legacy revisions missing valid changed_files_json
        let mut legacy_rev_ids: HashSet<String> = HashSet::new();
        for rev_id in &rev_ids {
            if let Some(meta) = rev_meta_by_id.get(rev_id) {
                let has_valid_json = !meta.changed_files_json.trim().is_empty()
                    && serde_json::from_str::<ChangedFilesDiff>(&meta.changed_files_json).is_ok();
                if !has_valid_json {
                    legacy_rev_ids.insert(rev_id.clone());
                    if let Some(ref pid) = meta.parent_revision_id {
                        legacy_rev_ids.insert(pid.clone());
                    }
                }
            }
        }

        let mut legacy_files_by_rev: HashMap<String, Vec<(String, String)>> = HashMap::new();
        if !legacy_rev_ids.is_empty() {
            let ids_vec: Vec<String> = legacy_rev_ids.into_iter().collect();
            let placeholders = (1..=ids_vec.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT revision_id, rel_path, blake3_hash
                 FROM skill_revision_files
                 WHERE revision_id IN ({placeholders})
                 ORDER BY revision_id ASC, rel_path ASC"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                ids_vec.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(param_refs.as_slice(), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (rid, rel_path, hash) = row?;
                legacy_files_by_rev
                    .entry(rid)
                    .or_default()
                    .push((rel_path, hash));
            }
        }

        let mut updates = Vec::with_capacity(selected_skills.len());
        for s in selected_skills {
            let (previous_revision_no, changelog, source_node, is_initial, diff) =
                match s.current_revision_id.as_deref().and_then(|id| rev_meta_by_id.get(id)) {
                    Some(meta) => {
                        let rev_id = s.current_revision_id.as_deref().unwrap_or("");
                        let parsed_diff = if !meta.changed_files_json.trim().is_empty() {
                            serde_json::from_str::<ChangedFilesDiff>(&meta.changed_files_json).ok()
                        } else {
                            None
                        };
                        let diff = parsed_diff.unwrap_or_else(|| {
                            let cur_files = legacy_files_by_rev
                                .get(rev_id)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            let parent_files = meta
                                .parent_revision_id
                                .as_deref()
                                .and_then(|pid| legacy_files_by_rev.get(pid))
                                .map(Vec::as_slice);
                            compute_changed_files_diff(parent_files, cur_files)
                        });
                        let src = if meta.source_node.is_empty() {
                            s.source_node.clone()
                        } else {
                            meta.source_node.clone()
                        };
                        (
                            meta.previous_revision_no,
                            meta.changelog.clone(),
                            src,
                            meta.parent_revision_id.is_none(),
                            diff,
                        )
                    }
                    None => (
                        None,
                        String::new(),
                        s.source_node.clone(),
                        true,
                        ChangedFilesDiff::default(),
                    ),
                };

            let changed_files_summary =
                format_changed_files_summary(is_initial, s.file_count, &diff);

            updates.push(SkillUpdateItem {
                slug: s.slug.clone(),
                name: s.name.clone(),
                scope: s.scope.clone(),
                revision_no: s.current_revision_no,
                previous_revision_no,
                changelog,
                changed_files_summary,
                added_files: diff.added,
                modified_files: diff.modified,
                removed_files: diff.removed,
                source_node,
                updated_at: s.updated_at.clone(),
                avg_score: s.avg_score,
                rating_count: s.rating_count,
                needs_iteration: s.needs_iteration,
            });
        }

        // Batch-load latest ratings for low-score / needs_iteration skills
        let flagged_skills: Vec<&SkillSummary> =
            all_skills.iter().filter(|s| s.needs_iteration).collect();
        let mut latest_feedback_by_slug: HashMap<String, (String, String, String)> = HashMap::new();
        if !flagged_skills.is_empty() {
            let slugs: Vec<String> = flagged_skills.iter().map(|s| s.slug.clone()).collect();
            let placeholders = (1..=slugs.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT r.skill_slug, r.outcome, r.feedback, r.suggested_changes
                 FROM skill_ratings r
                 JOIN skills s ON s.slug = r.skill_slug
                 WHERE r.revision_no = s.current_revision_no
                   AND r.skill_slug IN ({placeholders})
                 ORDER BY r.created_at DESC, r.rowid DESC"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                slugs.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(param_refs.as_slice(), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (slug, outcome, feedback, suggested_changes) = row?;
                let entry = latest_feedback_by_slug
                    .entry(slug)
                    .or_insert_with(|| (outcome, feedback, String::new()));
                if entry.2.is_empty() && !suggested_changes.trim().is_empty() {
                    entry.2 = suggested_changes;
                }
            }
        }

        let mut low_score_skills: Vec<LowScoreSkillItem> = flagged_skills
            .into_iter()
            .map(|s| {
                let (latest_outcome, latest_feedback, suggested_changes) = latest_feedback_by_slug
                    .remove(&s.slug)
                    .unwrap_or_else(|| (String::new(), String::new(), String::new()));
                LowScoreSkillItem {
                    slug: s.slug.clone(),
                    name: s.name.clone(),
                    scope: s.scope.clone(),
                    revision_no: s.current_revision_no,
                    avg_score: s.latest_revision_avg_score,
                    rating_count: s.latest_revision_rating_count,
                    latest_outcome,
                    latest_feedback,
                    suggested_changes,
                    updated_at: s.updated_at.clone(),
                }
            })
            .collect();
        low_score_skills.sort_by(|a, b| {
            a.avg_score
                .partial_cmp(&b.avg_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.slug.cmp(&b.slug))
        });

        Ok(SkillUpdatesSummary {
            updates,
            low_score_skills,
            total_skills,
            rated_skills,
            needs_iteration_count,
        })
    }

    // -------------------------------------------------------------------------
    // Lessons & Candidates
    // -------------------------------------------------------------------------

    pub fn record_lesson(&self, input: RecordLessonInput) -> VaultResult<RecordLessonResult> {
        let scope = norm_scope(input.scope.as_deref());
        let title = redact_secrets(input.title.trim());
        let problem = redact_secrets(input.problem.trim());
        let solution = redact_secrets(input.solution.trim());
        let error_signature = redact_secrets(input.error_signature.trim());
        let source_node = input.source_node.trim().to_string();
        if title.is_empty() || problem.is_empty() || solution.is_empty() {
            return Err(VaultError::InvalidArgument(
                "Lesson title, problem, and solution are required".to_string(),
            ));
        }

        let tags: Vec<String> = input
            .tags
            .into_iter()
            .map(|t| redact_secrets(t.trim()))
            .filter(|t| !t.is_empty())
            .collect();
        let tags_json = serde_json::to_string(&tags)?;
        let tags_text = tags.join(" ");
        let now = Utc::now().to_rfc3339();

        if input.tier == LessonTier::Memory {
            let id = Uuid::new_v4().to_string();
            let content_hash = blake3::hash(
                format!("{scope}\0memory\0{title}\0{problem}\0{error_signature}\0{solution}")
                    .as_bytes(),
            )
            .to_hex()
            .to_string();
            let conn = self.connection();
            conn.execute(
                "INSERT INTO skill_lessons (
                    id, scope, tier, slug, title, problem, error_signature, solution,
                    tags_json, tags_text, target_path, content_hash, source_candidate_id,
                    source_node, hit_count, last_hit_at, status, created_at, updated_at
                 ) VALUES (?1, ?2, 'memory', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, 0, NULL, 'active', ?13, ?13)",
                params![
                    id,
                    scope,
                    input.slug.trim(),
                    title,
                    problem,
                    error_signature,
                    solution,
                    tags_json,
                    tags_text,
                    input.target_path.trim(),
                    content_hash,
                    source_node,
                    now,
                ],
            )?;
            let detail = serde_json::json!({ "lessonId": id, "tier": "memory", "title": title });
            insert_skill_audit_row(
                conn,
                &scope,
                "lesson_recorded_memory",
                input.slug.trim(),
                &source_node,
                &detail,
                &now,
            )?;
            let lesson = self.get_skill_lesson(&id)?.ok_or_else(|| {
                VaultError::NotFound(format!("Inserted lesson missing: {id}"))
            })?;
            return Ok(RecordLessonResult {
                written_directly: true,
                written_to_disk: false,
                lesson: Some(lesson),
                candidate: None,
            });
        }

        // `rule` / `skill` -> deduplicated pending candidate (increments occurrence_count)
        let fingerprint =
            compute_lesson_fingerprint(&scope, input.tier, &title, &error_signature, &problem);
        let signal_type = if input.signal_type.trim().is_empty() {
            "manual".to_string()
        } else {
            input.signal_type.trim().to_string()
        };
        let draft_md = format!(
            "## {title}\n\n- **Scope**: `{scope}`\n- **Tier**: `{}`\n{}\n### Problem\n{problem}\n\n### Solution\n{solution}\n",
            input.tier.as_str(),
            if error_signature.is_empty() {
                String::new()
            } else {
                format!("- **Error**: `{error_signature}`\n")
            }
        );
        let evidence_raw = input
            .evidence
            .unwrap_or_else(|| serde_json::json!({}));
        let evidence_json = redact_secrets(&serde_json::to_string(&evidence_raw)?);
        let cand_id = Uuid::new_v4().to_string();
        let confidence = input.confidence.clamp(0.0, 1.0);

        let conn = self.connection();
        conn.execute(
            "INSERT INTO skill_lesson_candidates (
                id, scope, signal_type, recommended_tier, confidence, fingerprint,
                title, problem_summary, error_signature, resolution_summary,
                tags_json, draft_markdown, evidence_json, status, occurrence_count,
                source_node, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'pending', 1, ?14, ?15, ?15)
             ON CONFLICT(scope, fingerprint) DO UPDATE SET
                occurrence_count = skill_lesson_candidates.occurrence_count + 1,
                confidence = MAX(skill_lesson_candidates.confidence, excluded.confidence),
                updated_at = excluded.updated_at",
            params![
                cand_id,
                scope,
                signal_type,
                input.tier.as_str(),
                confidence,
                fingerprint,
                title,
                problem,
                error_signature,
                solution,
                tags_json,
                draft_md,
                evidence_json,
                source_node,
                now,
            ],
        )?;
        let candidate: SkillLessonCandidateRecord = conn.query_row(
            "SELECT id, scope, signal_type, recommended_tier, confidence, fingerprint,
                    title, problem_summary, error_signature, resolution_summary,
                    tags_json, draft_markdown, evidence_json, status, occurrence_count,
                    source_node, created_at, updated_at
             FROM skill_lesson_candidates WHERE scope = ?1 AND fingerprint = ?2",
            params![scope, fingerprint],
            map_lesson_candidate,
        )?;
        let detail = serde_json::json!({
            "candidateId": candidate.id,
            "recommendedTier": input.tier.as_str(),
            "occurrenceCount": candidate.occurrence_count,
        });
        insert_skill_audit_row(
            conn,
            &scope,
            "lesson_candidate_upserted",
            "",
            &source_node,
            &detail,
            &now,
        )?;

        Ok(RecordLessonResult {
            written_directly: false,
            written_to_disk: false,
            lesson: None,
            candidate: Some(candidate),
        })
    }

    pub fn get_skill_lesson(&self, id: &str) -> VaultResult<Option<SkillLessonRecord>> {
        self.connection()
            .query_row(
                "SELECT id, scope, tier, slug, title, problem, error_signature, solution,
                        tags_json, target_path, content_hash, source_candidate_id,
                        source_node, hit_count, last_hit_at, status, created_at, updated_at
                 FROM skill_lessons WHERE id = ?1",
                params![id],
                map_lesson_record,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_skill_lessons(
        &self,
        query: Option<&str>,
        scope: Option<&str>,
        tier: Option<LessonTier>,
        status: Option<LessonStatus>,
        include_global: bool,
        limit: usize,
    ) -> VaultResult<Vec<SkillLessonRecord>> {
        let q = query.map(str::trim).unwrap_or("");
        if !q.is_empty() {
            return self.search_skill_lessons(q, scope, tier, status, include_global, limit);
        }
        let max_rows = limit.clamp(1, 200) as i64;
        let scope_clean = scope.map(str::trim).filter(|s| !s.is_empty());
        let mut sql = String::from(
            "SELECT id, scope, tier, slug, title, problem, error_signature, solution,
                    tags_json, target_path, content_hash, source_candidate_id,
                    source_node, hit_count, last_hit_at, status, created_at, updated_at
             FROM skill_lessons WHERE 1=1",
        );
        let mut sql_params: Vec<String> = Vec::new();
        if let Some(sc) = scope_clean {
            let p = sql_params.len() + 1;
            sql_params.push(sc.to_string());
            if include_global && sc != "global" {
                sql.push_str(&format!(" AND (scope = ?{p} OR scope = 'global')"));
            } else {
                sql.push_str(&format!(" AND scope = ?{p}"));
            }
        }
        if let Some(t) = tier {
            let p = sql_params.len() + 1;
            sql_params.push(t.as_str().to_string());
            sql.push_str(&format!(" AND tier = ?{p}"));
        }
        if let Some(st) = status {
            let p = sql_params.len() + 1;
            sql_params.push(st.as_str().to_string());
            sql.push_str(&format!(" AND status = ?{p}"));
        }
        sql.push_str(&format!(" ORDER BY updated_at DESC LIMIT {max_rows}"));

        let mut stmt = self.connection().prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> =
            sql_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(param_refs.as_slice(), map_lesson_record)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Hybrid FTS5 + CJK-weighted LIKE search over `skill_lessons` with hit tracking.
    pub fn search_skill_lessons(
        &self,
        query: &str,
        scope: Option<&str>,
        tier: Option<LessonTier>,
        status: Option<LessonStatus>,
        include_global: bool,
        limit: usize,
    ) -> VaultResult<Vec<SkillLessonRecord>> {
        let q = query.trim();
        let max_rows = limit.clamp(1, 200);
        if q.is_empty() {
            return self.list_skill_lessons(None, scope, tier, status, include_global, max_rows);
        }
        let requested_scope = scope.map(str::trim).filter(|s| !s.is_empty());
        let status_filter = status.unwrap_or(LessonStatus::Active);
        let has_cjk = contains_cjk(q);

        let mut fts_scores: HashMap<String, f64> = HashMap::new();
        let mut by_id: HashMap<String, SkillLessonRecord> = HashMap::new();

        // 1. FTS5 search
        if let Some(fts_query) = build_fts_query(q) {
            let mut fts_params: Vec<String> =
                vec![fts_query, status_filter.as_str().to_string()];
            let mut sql = String::from(
                "SELECT l.id, l.scope, l.tier, l.slug, l.title, l.problem, l.error_signature, l.solution,
                        l.tags_json, l.target_path, l.content_hash, l.source_candidate_id,
                        l.source_node, l.hit_count, l.last_hit_at, l.status, l.created_at, l.updated_at,
                        bm25(skill_lessons_fts, 6.0, 2.0, 3.0, 1.0, 2.0) AS rank_score
                 FROM skill_lessons_fts
                 JOIN skill_lessons l ON l.rowid = skill_lessons_fts.rowid
                 WHERE skill_lessons_fts MATCH ?1 AND l.status = ?2",
            );
            if let Some(sc) = requested_scope {
                let p = fts_params.len() + 1;
                fts_params.push(sc.to_string());
                if include_global && sc != "global" {
                    sql.push_str(&format!(" AND (l.scope = ?{p} OR l.scope = 'global')"));
                } else {
                    sql.push_str(&format!(" AND l.scope = ?{p}"));
                }
            }
            if let Some(t) = tier {
                let p = fts_params.len() + 1;
                fts_params.push(t.as_str().to_string());
                sql.push_str(&format!(" AND l.tier = ?{p}"));
            }
            sql.push_str(" ORDER BY rank_score ASC LIMIT 100");
            if let Ok(mut stmt) = self.connection().prepare(&sql) {
                let param_refs: Vec<&dyn rusqlite::ToSql> =
                    fts_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
                if let Ok(rows) = stmt.query_map(param_refs.as_slice(), |row| {
                    let rec = map_lesson_record(row)?;
                    let bm25: f64 = row.get(18)?;
                    Ok((rec, bm25))
                }) {
                    for row in rows.flatten() {
                        let (rec, bm25) = row;
                        let score = (-bm25).max(0.1) + 1.0;
                        fts_scores.insert(rec.id.clone(), score);
                        by_id.insert(rec.id.clone(), rec);
                    }
                }
            }
        }

        // 2. Weighted LIKE fallback for CJK queries or empty FTS results
        let mut like_scores: HashMap<String, f64> = HashMap::new();
        if has_cjk || fts_scores.is_empty() {
            let tokens = tokenize_search_query(q);
            let mut like_params: Vec<String> = vec![status_filter.as_str().to_string()];
            let mut sql = String::from(
                "SELECT id, scope, tier, slug, title, problem, error_signature, solution,
                        tags_json, target_path, content_hash, source_candidate_id,
                        source_node, hit_count, last_hit_at, status, created_at, updated_at, tags_text
                 FROM skill_lessons
                 WHERE status = ?1",
            );
            if let Some(sc) = requested_scope {
                let p = like_params.len() + 1;
                like_params.push(sc.to_string());
                if include_global && sc != "global" {
                    sql.push_str(&format!(" AND (scope = ?{p} OR scope = 'global')"));
                } else {
                    sql.push_str(&format!(" AND scope = ?{p}"));
                }
            }
            if let Some(t) = tier {
                let p = like_params.len() + 1;
                like_params.push(t.as_str().to_string());
                sql.push_str(&format!(" AND tier = ?{p}"));
            }
            if !tokens.is_empty() {
                sql.push_str(" AND (");
                for (idx, tok) in tokens.iter().enumerate() {
                    if idx > 0 {
                        sql.push_str(" OR ");
                    }
                    let p = like_params.len() + 1;
                    like_params.push(escape_like_pattern(tok));
                    sql.push_str(&format!(
                        "(LOWER(title) LIKE ?{p} ESCAPE '\\' OR LOWER(slug) LIKE ?{p} ESCAPE '\\' \
                         OR LOWER(error_signature) LIKE ?{p} ESCAPE '\\' OR LOWER(problem) LIKE ?{p} ESCAPE '\\' \
                         OR LOWER(tags_text) LIKE ?{p} ESCAPE '\\' OR LOWER(solution) LIKE ?{p} ESCAPE '\\')"
                    ));
                }
                sql.push(')');
            }
            let mut stmt = self.connection().prepare(&sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                like_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            let rows: Vec<(SkillLessonRecord, String)> = stmt
                .query_map(param_refs.as_slice(), |row| {
                    Ok((map_lesson_record(row)?, row.get::<_, String>(18)?))
                })?
                .collect::<Result<_, _>>()?;

            for (rec, tags_text) in rows {
                let title_l = rec.title.to_lowercase();
                let slug_l = rec.slug.to_lowercase();
                let err_l = rec.error_signature.to_lowercase();
                let prob_l = rec.problem.to_lowercase();
                let tags_l = tags_text.to_lowercase();
                let sol_l = rec.solution.to_lowercase();

                let mut score = 0.0f64;
                for tok in &tokens {
                    if title_l.contains(tok) {
                        score += 6.0;
                    }
                    if slug_l.contains(tok) {
                        score += 4.0;
                    }
                    if err_l.contains(tok) {
                        score += 3.0;
                    }
                    if prob_l.contains(tok) {
                        score += 2.0;
                    }
                    if tags_l.contains(tok) {
                        score += 2.0;
                    }
                    if sol_l.contains(tok) {
                        score += 1.0;
                    }
                }
                if score > 0.0 {
                    like_scores.insert(rec.id.clone(), score);
                    by_id.entry(rec.id.clone()).or_insert(rec);
                }
            }
        }

        let mut results: Vec<SkillLessonRecord> = Vec::with_capacity(by_id.len());
        for (id, mut rec) in by_id {
            let fts_s = fts_scores.get(&id).copied();
            let like_s = like_scores.get(&id).copied();
            let (match_type, mut score) = match (fts_s, like_s) {
                (Some(a), Some(b)) => (SkillMatchType::FtsAndLike, a + b),
                (Some(a), None) => (SkillMatchType::Fts, a),
                (None, Some(b)) => (SkillMatchType::Like, b),
                (None, None) => continue,
            };
            if let Some(req_sc) = requested_scope {
                if rec.scope == req_sc {
                    score += 1000.0;
                }
            }
            rec.match_type = Some(match_type);
            rec.score = Some(score);
            results.push(rec);
        }

        results.sort_by(|a, b| {
            b.score
                .unwrap_or(0.0)
                .partial_cmp(&a.score.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.hit_count.cmp(&a.hit_count))
        });
        results.truncate(max_rows);

        // Increment hit_count & last_hit_at for returned IDs in one transaction
        if !results.is_empty() {
            let now = Utc::now().to_rfc3339();
            let conn = self.connection();
            if conn.execute_batch("BEGIN IMMEDIATE").is_ok() {
                for r in &mut results {
                    if conn
                        .execute(
                            "UPDATE skill_lessons SET hit_count = hit_count + 1, last_hit_at = ?1 WHERE id = ?2",
                            params![now, r.id],
                        )
                        .is_ok()
                    {
                        r.hit_count += 1;
                        r.last_hit_at = Some(now.clone());
                    }
                }
                let _ = conn.execute_batch("COMMIT");
            }
        }

        Ok(results)
    }

    pub fn list_lesson_candidates(
        &self,
        scope: Option<&str>,
        status: Option<LessonCandidateStatus>,
    ) -> VaultResult<Vec<SkillLessonCandidateRecord>> {
        let mut sql = String::from(
            "SELECT id, scope, signal_type, recommended_tier, confidence, fingerprint,
                    title, problem_summary, error_signature, resolution_summary,
                    tags_json, draft_markdown, evidence_json, status, occurrence_count,
                    source_node, created_at, updated_at
             FROM skill_lesson_candidates WHERE 1=1",
        );
        let mut sql_params: Vec<String> = Vec::new();
        if let Some(sc) = scope.map(str::trim).filter(|s| !s.is_empty()) {
            let p = sql_params.len() + 1;
            sql_params.push(sc.to_string());
            sql.push_str(&format!(" AND scope = ?{p}"));
        }
        if let Some(st) = status {
            let p = sql_params.len() + 1;
            sql_params.push(st.as_str().to_string());
            sql.push_str(&format!(" AND status = ?{p}"));
        }
        sql.push_str(" ORDER BY occurrence_count DESC, updated_at DESC");
        let mut stmt = self.connection().prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> =
            sql_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(param_refs.as_slice(), map_lesson_candidate)?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub fn review_lesson_candidate(
        &self,
        candidate_id: &str,
        input: ReviewLessonCandidateInput,
    ) -> VaultResult<ReviewLessonCandidateResult> {
        let conn = self.connection();
        let existing: SkillLessonCandidateRecord = conn
            .query_row(
                "SELECT id, scope, signal_type, recommended_tier, confidence, fingerprint,
                        title, problem_summary, error_signature, resolution_summary,
                        tags_json, draft_markdown, evidence_json, status, occurrence_count,
                        source_node, created_at, updated_at
                 FROM skill_lesson_candidates WHERE id = ?1",
                params![candidate_id],
                map_lesson_candidate,
            )
            .optional()?
            .ok_or_else(|| {
                VaultError::NotFound(format!("Lesson candidate not found: {candidate_id}"))
            })?;

        // Idempotent handling for already-reviewed candidates (prevents duplicate skill_lessons rows)
        if existing.status != LessonCandidateStatus::Pending {
            let existing_lesson = if matches!(
                existing.status,
                LessonCandidateStatus::ApprovedMemory
                    | LessonCandidateStatus::ApprovedRule
                    | LessonCandidateStatus::ApprovedSkill
            ) {
                conn.query_row(
                    "SELECT id, scope, tier, slug, title, problem, error_signature, solution,
                            tags_json, target_path, content_hash, source_candidate_id,
                            source_node, hit_count, last_hit_at, status, created_at, updated_at
                     FROM skill_lessons
                     WHERE source_candidate_id = ?1
                     ORDER BY created_at DESC LIMIT 1",
                    params![candidate_id],
                    map_lesson_record,
                )
                .optional()?
            } else {
                None
            };
            return Ok(ReviewLessonCandidateResult {
                candidate: existing,
                lesson: existing_lesson,
            });
        }

        let now = Utc::now().to_rfc3339();
        let note = redact_secrets(input.note.trim());
        let actor_node = input.actor_node.trim();

        match input.action {
            LessonReviewAction::Reject => {
                conn.execute(
                    "UPDATE skill_lesson_candidates SET status = 'rejected', updated_at = ?1 WHERE id = ?2",
                    params![now, candidate_id],
                )?;
                let detail = serde_json::json!({
                    "candidateId": candidate_id,
                    "action": "reject",
                    "note": note,
                });
                insert_skill_audit_row(
                    conn,
                    &existing.scope,
                    "lesson_candidate_rejected",
                    "",
                    actor_node,
                    &detail,
                    &now,
                )?;
                let mut updated = existing;
                updated.status = LessonCandidateStatus::Rejected;
                updated.updated_at = now;
                Ok(ReviewLessonCandidateResult {
                    candidate: updated,
                    lesson: None,
                })
            }
            LessonReviewAction::Approve => {
                let tier = input.target_tier.unwrap_or(existing.recommended_tier);
                let new_status = match tier {
                    LessonTier::Memory => LessonCandidateStatus::ApprovedMemory,
                    LessonTier::Rule => LessonCandidateStatus::ApprovedRule,
                    LessonTier::Skill => LessonCandidateStatus::ApprovedSkill,
                };
                let lesson_id = Uuid::new_v4().to_string();
                let tags_json = serde_json::to_string(&existing.tags)?;
                let tags_text = existing.tags.join(" ");
                let content_hash = blake3::hash(
                    format!(
                        "{}\0{}\0{}\0{}\0{}\0{}",
                        existing.scope,
                        tier.as_str(),
                        existing.title,
                        existing.problem_summary,
                        existing.error_signature,
                        existing.resolution_summary
                    )
                    .as_bytes(),
                )
                .to_hex()
                .to_string();

                conn.execute_batch("BEGIN IMMEDIATE")?;
                let tx_res: VaultResult<()> = (|| {
                    conn.execute(
                        "UPDATE skill_lesson_candidates SET status = ?1, updated_at = ?2 WHERE id = ?3",
                        params![new_status.as_str(), now, candidate_id],
                    )?;
                    conn.execute(
                        "INSERT INTO skill_lessons (
                            id, scope, tier, slug, title, problem, error_signature, solution,
                            tags_json, tags_text, target_path, content_hash, source_candidate_id,
                            source_node, hit_count, last_hit_at, status, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, '', ?10, ?11, ?12, 0, NULL, 'active', ?13, ?13)",
                        params![
                            lesson_id,
                            existing.scope,
                            tier.as_str(),
                            existing.title,
                            existing.problem_summary,
                            existing.error_signature,
                            existing.resolution_summary,
                            tags_json,
                            tags_text,
                            content_hash,
                            candidate_id,
                            if actor_node.is_empty() {
                                existing.source_node.as_str()
                            } else {
                                actor_node
                            },
                            now,
                        ],
                    )?;
                    let detail = serde_json::json!({
                        "candidateId": candidate_id,
                        "lessonId": lesson_id,
                        "action": "approve",
                        "targetTier": tier.as_str(),
                        "note": note,
                    });
                    insert_skill_audit_row(
                        conn,
                        &existing.scope,
                        "lesson_candidate_approved",
                        "",
                        actor_node,
                        &detail,
                        &now,
                    )?;
                    Ok(())
                })();
                if let Err(err) = tx_res {
                    let _ = conn.execute_batch("ROLLBACK");
                    return Err(err);
                }
                conn.execute_batch("COMMIT")?;

                let mut updated = existing;
                updated.status = new_status;
                updated.updated_at = now;
                let lesson = self.get_skill_lesson(&lesson_id)?;
                Ok(ReviewLessonCandidateResult {
                    candidate: updated,
                    lesson,
                })
            }
        }
    }

    pub fn list_skill_audit_logs(&self, limit: usize) -> VaultResult<Vec<SkillAuditLogRecord>> {
        let max_rows = limit.clamp(1, 500) as i64;
        let mut stmt = self.connection().prepare(
            "SELECT id, scope, action, target_slug, actor_node, detail_json, created_at
             FROM skill_audit_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![max_rows], |row| {
            let detail_str: String = row.get(5)?;
            let detail = serde_json::from_str(&detail_str).unwrap_or_else(|_| serde_json::json!({}));
            Ok(SkillAuditLogRecord {
                id: row.get(0)?,
                scope: row.get(1)?,
                action: row.get(2)?,
                target_slug: row.get(3)?,
                actor_node: row.get(4)?,
                detail,
                created_at: row.get(6)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Computes CJK-aware always-loaded token budget (skill frontmatter indexes,
    /// always-on workspace rules, and active `rule` lessons) plus on-demand skill body totals.
    pub fn compute_skill_budget(&self, scope: Option<&str>) -> VaultResult<SkillBudgetSummary> {
        let scope_label = norm_scope(scope);
        let scope_clean = scope.map(str::trim).filter(|s| !s.is_empty());

        let mut items: Vec<SkillBudgetItem> = Vec::new();
        let mut total_bytes: u64 = 0;
        let mut total_tokens: u64 = 0;
        let mut on_demand_total_bytes: u64 = 0;
        let mut on_demand_total_tokens: u64 = 0;

        // Active skills
        let mut sql_skills = String::from(
            "SELECT slug, name, description, skill_md_body, scope FROM skills WHERE deleted_at IS NULL",
        );
        let mut skill_params: Vec<String> = Vec::new();
        if let Some(sc) = scope_clean {
            skill_params.push(sc.to_string());
            sql_skills.push_str(" AND (scope = ?1 OR scope = 'global' OR scope = 'always')");
        }
        sql_skills.push_str(" ORDER BY slug ASC");
        let mut stmt = self.connection().prepare(&sql_skills)?;
        let skill_param_refs: Vec<&dyn rusqlite::ToSql> =
            skill_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let skill_rows: Vec<(String, String, String, String, String)> = stmt
            .query_map(skill_param_refs.as_slice(), |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        for (slug, name, desc, body, skill_scope) in skill_rows {
            let is_always_loaded = slug == "workspace-agents-md" || skill_scope == "always";
            let (bytes, tokens, item_on_demand_bytes, item_on_demand_tokens, full_body_bytes) =
                if is_always_loaded {
                    let full = if body.is_empty() { &desc } else { &body };
                    let full_bytes = full.len() as u64;
                    let full_tokens = estimate_cjk_tokens(full);
                    (full_bytes, full_tokens, 0, 0, full_bytes)
                } else {
                    let index_text = if desc.trim().is_empty() {
                        name.clone()
                    } else {
                        format!("{name}: {desc}")
                    };
                    let body_bytes = body.len() as u64;
                    let body_tokens = estimate_cjk_tokens(&body);
                    (
                        index_text.len() as u64,
                        estimate_cjk_tokens(&index_text),
                        body_bytes,
                        body_tokens,
                        body_bytes,
                    )
                };
            total_bytes += bytes;
            total_tokens += tokens;
            on_demand_total_bytes += item_on_demand_bytes;
            on_demand_total_tokens += item_on_demand_tokens;
            items.push(SkillBudgetItem {
                kind: "skill".to_string(),
                slug,
                title: name,
                bytes,
                estimated_tokens: tokens,
                on_demand_bytes: item_on_demand_bytes,
                on_demand_tokens: item_on_demand_tokens,
                over_file_limit: full_body_bytes > SKILL_FILE_BYTE_LIMIT,
            });
        }

        // Active rule lessons
        let mut sql_rules = String::from(
            "SELECT id, slug, title, problem, solution FROM skill_lessons WHERE status = 'active' AND tier = 'rule'",
        );
        let mut rule_params: Vec<String> = Vec::new();
        if let Some(sc) = scope_clean {
            rule_params.push(sc.to_string());
            sql_rules.push_str(" AND (scope = ?1 OR scope = 'global')");
        }
        sql_rules.push_str(" ORDER BY created_at ASC");
        let mut stmt = self.connection().prepare(&sql_rules)?;
        let rule_param_refs: Vec<&dyn rusqlite::ToSql> =
            rule_params.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let rule_rows: Vec<(String, String, String, String, String)> = stmt
            .query_map(rule_param_refs.as_slice(), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        for (id, slug, title, problem, solution) in rule_rows {
            let combined = format!("{title}\n{problem}\n{solution}");
            let bytes = combined.len() as u64;
            let tokens = estimate_cjk_tokens(&combined);
            total_bytes += bytes;
            total_tokens += tokens;
            items.push(SkillBudgetItem {
                kind: "rule".to_string(),
                slug: if slug.is_empty() { id } else { slug },
                title,
                bytes,
                estimated_tokens: tokens,
                on_demand_bytes: 0,
                on_demand_tokens: 0,
                over_file_limit: bytes > SKILL_FILE_BYTE_LIMIT,
            });
        }

        let warn_threshold = (SKILL_AGGREGATE_TOKEN_LIMIT as f64 * SKILL_BUDGET_WARN_RATIO).ceil() as u64;
        Ok(SkillBudgetSummary {
            scope: scope_label,
            file_byte_limit: SKILL_FILE_BYTE_LIMIT,
            aggregate_token_limit: SKILL_AGGREGATE_TOKEN_LIMIT,
            warn_ratio: SKILL_BUDGET_WARN_RATIO,
            total_bytes,
            total_estimated_tokens: total_tokens,
            on_demand_total_bytes,
            on_demand_total_tokens,
            warn: total_tokens >= warn_threshold,
            over_budget: total_tokens > SKILL_AGGREGATE_TOKEN_LIMIT,
            items,
        })
    }
}

fn map_skill_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SkillSummary> {
    let fm_str: String = row.get(9)?;
    let tags_str: String = row.get(10)?;
    let frontmatter = serde_json::from_str(&fm_str).unwrap_or_else(|_| serde_json::json!({}));
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    Ok(SkillSummary {
        slug: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        scope: row.get(3)?,
        current_revision_id: row.get(4)?,
        current_revision_no: row.get::<_, i64>(5)?.max(0) as u64,
        content_hash: row.get(6)?,
        file_count: row.get::<_, i64>(7)?.max(0) as u64,
        total_bytes: row.get::<_, i64>(8)?.max(0) as u64,
        tags,
        frontmatter,
        source_node: row.get(11)?,
        match_type: None,
        score: None,
        avg_score: 0.0,
        rating_count: 0,
        latest_revision_avg_score: 0.0,
        latest_revision_rating_count: 0,
        needs_iteration: false,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        deleted_at: row.get(14)?,
    })
}

fn map_skill_rating(row: &rusqlite::Row<'_>) -> rusqlite::Result<SkillRatingRecord> {
    Ok(SkillRatingRecord {
        id: row.get(0)?,
        skill_slug: row.get(1)?,
        revision_no: row.get::<_, i64>(2)?.max(0) as u64,
        score: row.get::<_, i64>(3)?.clamp(1, 5) as u8,
        outcome: row.get(4)?,
        rater_kind: row.get(5)?,
        rater_name: row.get(6)?,
        feedback: row.get(7)?,
        suggested_changes: row.get(8)?,
        created_at: row.get(9)?,
    })
}

fn map_lesson_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SkillLessonRecord> {
    let tier_str: String = row.get(2)?;
    let tags_str: String = row.get(8)?;
    let status_str: String = row.get(15)?;
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    Ok(SkillLessonRecord {
        id: row.get(0)?,
        scope: row.get(1)?,
        tier: LessonTier::from_db_str(&tier_str),
        slug: row.get(3)?,
        title: row.get(4)?,
        problem: row.get(5)?,
        error_signature: row.get(6)?,
        solution: row.get(7)?,
        tags,
        target_path: row.get(9)?,
        content_hash: row.get(10)?,
        source_candidate_id: row.get(11)?,
        source_node: row.get(12)?,
        hit_count: row.get::<_, i64>(13)?.max(0) as u64,
        last_hit_at: row.get(14)?,
        status: LessonStatus::from_db_str(&status_str),
        match_type: None,
        score: None,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

fn map_lesson_candidate(row: &rusqlite::Row<'_>) -> rusqlite::Result<SkillLessonCandidateRecord> {
    let tier_str: String = row.get(3)?;
    let tags_str: String = row.get(10)?;
    let evidence_str: String = row.get(12)?;
    let status_str: String = row.get(13)?;
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    let evidence = serde_json::from_str(&evidence_str).unwrap_or_else(|_| serde_json::json!({}));
    Ok(SkillLessonCandidateRecord {
        id: row.get(0)?,
        scope: row.get(1)?,
        signal_type: row.get(2)?,
        recommended_tier: LessonTier::from_db_str(&tier_str),
        confidence: row.get(4)?,
        fingerprint: row.get(5)?,
        title: row.get(6)?,
        problem_summary: row.get(7)?,
        error_signature: row.get(8)?,
        resolution_summary: row.get(9)?,
        tags,
        draft_markdown: row.get(11)?,
        evidence,
        status: LessonCandidateStatus::from_db_str(&status_str),
        occurrence_count: row.get::<_, i64>(14)?.max(0) as u64,
        source_node: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultEngine;
    use tempfile::tempdir;

    #[test]
    fn slug_validation_and_helpers() {
        assert!(is_valid_skill_slug("blender-character-workflow"));
        assert!(is_valid_skill_slug("tressform"));
        assert!(is_valid_skill_slug("a1"));
        assert!(!is_valid_skill_slug("a"));
        assert!(!is_valid_skill_slug("-bad"));
        assert!(!is_valid_skill_slug("BadUpper"));
        assert!(!is_valid_skill_slug("has_underscore"));
        assert!(!is_valid_skill_slug("has space"));
        assert!(!is_valid_skill_slug(&"a".repeat(64)));

        let h1 = compute_skill_content_hash(&[
            ("b.py".into(), "222".into(), 20),
            ("a.md".into(), "111".into(), 10),
        ]);
        let h2 = compute_skill_content_hash(&[
            ("a.md".into(), "111".into(), 10),
            ("b.py".into(), "222".into(), 20),
        ]);
        assert_eq!(h1, h2);

        assert_eq!(estimate_cjk_tokens(""), 0);
        assert_eq!(estimate_cjk_tokens("abcd"), 1);
        assert_eq!(estimate_cjk_tokens("你好世界"), 3);
        assert!(estimate_cjk_tokens("骨骼权重 bone weight") > 4);
    }

    #[test]
    fn redact_secrets_scrubs_common_credentials() {
        let input = "key=sk-1234567890abcdefghijklmnop\n\
            anth=sk-ant-api03-1234567890abcdef\n\
            gh=ghp_1234567890abcdefghij\n\
            goog=AIzaSyA1234567890abcdef12345\n\
            Authorization: Bearer my.secret.bearer-token\n\
            X-Vault-Token: super-secret-vault-token\n\
            password=\"my_super_password\"\n\
            jwt=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepart12345\n\
            -----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA...\n-----END RSA PRIVATE KEY-----\n";
        let out = redact_secrets(input);
        assert!(!out.contains("sk-1234567890"));
        assert!(!out.contains("sk-ant-api03"));
        assert!(!out.contains("ghp_1234567890"));
        assert!(!out.contains("AIzaSyA1234567890"));
        assert!(!out.contains("my.secret.bearer-token"));
        assert!(!out.contains("super-secret-vault-token"));
        assert!(!out.contains("my_super_password"));
        assert!(!out.contains("signaturepart12345"));
        assert!(!out.contains("MIIEowIBAAKCAQEA"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("X-Vault-Token: [REDACTED]"));
    }

    #[test]
    fn skill_revision_conflict_guard_and_needs_blobs() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let md_v1 = "---\nname: Tressform\ndescription: 风格化头发建模\ntags: [hair, blender]\n---\n\n# Body\nUse curve ribbons for anime hair.";
        let res1 = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "tressform".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: Some("init".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: Some("workstation".into()),
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(md_v1.into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(res1.status, SkillPushStatus::Pushed);
        assert_eq!(res1.revision_no, 1);

        // Identical push is unchanged
        let res_same = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "tressform".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: None,
                expected_revision_no: Some(1),
                expected_content_hash: Some(res1.content_hash.clone()),
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(md_v1.into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(res_same.status, SkillPushStatus::Unchanged);
        assert_eq!(res_same.revision_no, 1);

        // Missing blob returns needs_blobs without advancing revision
        let fake_hash = "0".repeat(64);
        let res_missing = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "tressform".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: None,
                expected_revision_no: Some(1),
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "scripts/tool.bin".into(),
                    blake3_hash: Some(fake_hash.clone()),
                    raw_size: Some(12),
                    content_text: None,
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(false),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(res_missing.status, SkillPushStatus::NeedsBlobs);
        assert_eq!(res_missing.missing_blobs, vec![fake_hash]);

        // Stale expected_revision_no triggers structured SKILL_CONFLICT
        let err = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "tressform".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: None,
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(format!("{md_v1}\nExtra line")),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap_err();
        let conflict = parse_skill_conflict_error(&err).expect("expected SkillConflictInfo");
        assert_eq!(conflict.slug, "tressform");
        assert_eq!(conflict.current_revision_no, 1);
        assert_eq!(conflict.current_content_hash, res1.content_hash);

        // force: true overrides conflict guard
        let res_force = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "tressform".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: Some("force update".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: true,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(format!("{md_v1}\nForced")),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(res_force.status, SkillPushStatus::Pushed);
        assert_eq!(res_force.revision_no, 2);

        // Manifest & read file & soft delete
        let manifest = engine.get_skills_manifest(Some("blender-workspace")).unwrap();
        assert_eq!(manifest.skills.len(), 1);
        let (rec, bytes) = engine.read_skill_file_bytes("tressform", "SKILL.md").unwrap();
        assert!(rec.is_text);
        assert!(String::from_utf8(bytes).unwrap().contains("Forced"));

        engine.soft_delete_skill("tressform", "node-a").unwrap();
        assert!(engine.list_skills(None, None, false).unwrap().is_empty());
        assert_eq!(engine.list_skills(None, None, true).unwrap().len(), 1);
    }

    #[test]
    fn hybrid_search_fts_and_cjk_plus_scope_boost_and_lesson_lifecycle() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "global-rig".into(),
                scope: Some("global".into()),
                name: Some("Rigging Guide".into()),
                description: Some("Blender IK bone setup".into()),
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# Rig\nArmature IK helper bones".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();

        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "local-rig".into(),
                scope: Some("project-alpha".into()),
                name: Some("角色绑定指南".into()),
                description: Some("膝盖折痕权重修复".into()),
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# 绑定\nArmature IK knee crease fix".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();

        // English FTS search with scope boost
        let eng_hits = engine
            .search_skills("armature", Some("project-alpha"), false)
            .unwrap();
        assert_eq!(eng_hits.len(), 2);
        assert_eq!(eng_hits[0].slug, "local-rig");
        assert_eq!(eng_hits[0].match_type, Some(SkillMatchType::Fts));
        assert!(eng_hits[0].score.unwrap() >= 1000.0);

        // CJK LIKE search
        let cjk_hits = engine
            .search_skills("膝盖", Some("project-alpha"), false)
            .unwrap();
        assert_eq!(cjk_hits.len(), 1);
        assert_eq!(cjk_hits[0].slug, "local-rig");
        assert_eq!(cjk_hits[0].match_type, Some(SkillMatchType::Like));

        // Direct memory lesson (with secret redaction)
        let mem = engine
            .record_lesson(RecordLessonInput {
                title: "Blender API note".into(),
                problem: "Failed with Bearer abcdef123456".into(),
                solution: "Use sk-1234567890abcdefghij safe env".into(),
                error_signature: "AttributeError".into(),
                tags: vec!["blender".into()],
                scope: Some("project-alpha".into()),
                tier: LessonTier::Memory,
                signal_type: String::new(),
                confidence: 0.9,
                slug: String::new(),
                target_path: String::new(),
                evidence: None,
                source_node: "node-1".into(),
            })
            .unwrap();
        assert!(mem.written_directly);
        let l = mem.lesson.unwrap();
        assert!(!l.problem.contains("abcdef123456"));
        assert!(!l.solution.contains("sk-1234567890"));

        // Search lessons increments hit_count
        let found = engine
            .search_skill_lessons("AttributeError", Some("project-alpha"), None, None, true, 10)
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].hit_count, 1);
        assert!(found[0].last_hit_at.is_some());

        // Rule lesson -> pending candidate, dedup increments occurrence_count
        let c1 = engine
            .record_lesson(RecordLessonInput {
                title: "裙摆刚体穿模规避".into(),
                problem: "高速旋转时碰撞组错位".into(),
                solution: "统一分组并限制关节角度".into(),
                error_signature: "PMX_JOINT_FLIP".into(),
                tags: vec!["pmx".into()],
                scope: Some("project-alpha".into()),
                tier: LessonTier::Rule,
                signal_type: "manual".into(),
                confidence: 0.7,
                slug: String::new(),
                target_path: String::new(),
                evidence: None,
                source_node: "node-1".into(),
            })
            .unwrap();
        assert!(!c1.written_directly);
        let cand_id = c1.candidate.unwrap().id;
        let c2 = engine
            .record_lesson(RecordLessonInput {
                title: "裙摆刚体穿模规避".into(),
                problem: "高速旋转时碰撞组错位".into(),
                solution: "统一分组并限制关节角度".into(),
                error_signature: "PMX_JOINT_FLIP".into(),
                tags: vec!["pmx".into()],
                scope: Some("project-alpha".into()),
                tier: LessonTier::Rule,
                signal_type: "manual".into(),
                confidence: 0.95,
                slug: String::new(),
                target_path: String::new(),
                evidence: None,
                source_node: "node-2".into(),
            })
            .unwrap();
        assert_eq!(c2.candidate.as_ref().unwrap().id, cand_id);
        assert_eq!(c2.candidate.as_ref().unwrap().occurrence_count, 2);

        // Approve candidate -> promotes to active rule lesson & shows in CJK budget
        let approved = engine
            .review_lesson_candidate(
                &cand_id,
                ReviewLessonCandidateInput {
                    action: LessonReviewAction::Approve,
                    target_tier: Some(LessonTier::Rule),
                    note: "verified".into(),
                    actor_node: "lead".into(),
                },
            )
            .unwrap();
        assert_eq!(approved.candidate.status, LessonCandidateStatus::ApprovedRule);
        assert!(approved.lesson.is_some());

        let cjk_lesson_hits = engine
            .search_skill_lessons("穿模", Some("project-alpha"), Some(LessonTier::Rule), None, true, 10)
            .unwrap();
        assert_eq!(cjk_lesson_hits.len(), 1);
        assert_eq!(cjk_lesson_hits[0].match_type, Some(SkillMatchType::Like));

        let budget = engine.compute_skill_budget(Some("project-alpha")).unwrap();
        assert_eq!(budget.file_byte_limit, SKILL_FILE_BYTE_LIMIT);
        assert_eq!(budget.aggregate_token_limit, SKILL_AGGREGATE_TOKEN_LIMIT);
        assert!(budget.total_estimated_tokens > 0);
        assert!(!budget.over_budget);
        assert!(!engine.list_skill_audit_logs(20).unwrap().is_empty());
    }

    #[test]
    fn skill_blobs_are_protected_from_gc_and_sweep() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let pushed = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "protected-skill".into(),
                scope: Some("global".into()),
                name: Some("Protected".into()),
                description: None,
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# Important skill body that must survive GC".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(pushed.status, SkillPushStatus::Pushed);

        let gc_report = engine.gc_v2_with_pins(false, &HashSet::new()).unwrap();
        assert!(
            gc_report
                .retained_reasons
                .iter()
                .any(|r| r.contains("技能库附件保护")),
            "expected skill GC protection reason, got {:?}",
            gc_report.retained_reasons
        );
        let sweep_report = engine.sweep_unreferenced_storage().unwrap();
        assert_eq!(sweep_report.removed_blobs, 0);

        let (_, bytes) = engine
            .read_skill_file_bytes("protected-skill", "SKILL.md")
            .unwrap();
        assert!(String::from_utf8(bytes).unwrap().contains("must survive GC"));
    }

    #[test]
    fn review_lesson_candidate_is_idempotent_and_scopes_with_quotes_are_bound_safely() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let tricky_scope = "proj'alpha\" OR 1=1 --";
        let rec = engine
            .record_lesson(RecordLessonInput {
                title: "Idempotent rule".into(),
                problem: "Duplicate insert on repeat review".into(),
                solution: "Return existing lesson".into(),
                error_signature: "DUP_REVIEW".into(),
                tags: vec!["qa".into()],
                scope: Some(tricky_scope.into()),
                tier: LessonTier::Rule,
                signal_type: "manual".into(),
                confidence: 0.9,
                slug: String::new(),
                target_path: String::new(),
                evidence: None,
                source_node: "node-a".into(),
            })
            .unwrap();
        let cand_id = rec.candidate.unwrap().id;

        let first = engine
            .review_lesson_candidate(
                &cand_id,
                ReviewLessonCandidateInput {
                    action: LessonReviewAction::Approve,
                    target_tier: Some(LessonTier::Rule),
                    note: "first approve".into(),
                    actor_node: "lead".into(),
                },
            )
            .unwrap();
        let first_lesson_id = first.lesson.as_ref().unwrap().id.clone();

        // Repeat approve and reject attempts must stay idempotent without inserting duplicates
        let second = engine
            .review_lesson_candidate(
                &cand_id,
                ReviewLessonCandidateInput {
                    action: LessonReviewAction::Approve,
                    target_tier: Some(LessonTier::Skill),
                    note: "repeat approve".into(),
                    actor_node: "lead".into(),
                },
            )
            .unwrap();
        assert_eq!(second.candidate.status, LessonCandidateStatus::ApprovedRule);
        assert_eq!(second.lesson.as_ref().unwrap().id, first_lesson_id);

        let third = engine
            .review_lesson_candidate(
                &cand_id,
                ReviewLessonCandidateInput {
                    action: LessonReviewAction::Reject,
                    target_tier: None,
                    note: "too late".into(),
                    actor_node: "lead".into(),
                },
            )
            .unwrap();
        assert_eq!(third.candidate.status, LessonCandidateStatus::ApprovedRule);
        assert_eq!(third.lesson.as_ref().unwrap().id, first_lesson_id);

        // Parameterized queries safely handle quotes in scope
        let listed = engine
            .list_skill_lessons(None, Some(tricky_scope), Some(LessonTier::Rule), None, false, 10)
            .unwrap();
        assert_eq!(listed.len(), 1);
        let searched = engine
            .search_skill_lessons("DUP_REVIEW", Some(tricky_scope), Some(LessonTier::Rule), None, false, 10)
            .unwrap();
        assert_eq!(searched.len(), 1);
        let cands = engine
            .list_lesson_candidates(Some(tricky_scope), Some(LessonCandidateStatus::ApprovedRule))
            .unwrap();
        assert_eq!(cands.len(), 1);
        let budget = engine.compute_skill_budget(Some(tricky_scope)).unwrap();
        assert_eq!(budget.items.len(), 1);
    }

    #[test]
    fn compute_skill_budget_separates_always_loaded_and_on_demand_context() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let body_4k = "a".repeat(4096);
        let mut expected_on_demand_bytes = 0u64;
        let mut expected_on_demand_tokens = 0u64;
        let mut expected_always_bytes = 0u64;
        let mut expected_always_tokens = 0u64;

        // 10 large on-demand skills (4 KB body each, short description)
        for i in 0..10 {
            let slug = format!("on-demand-skill-{i:02}");
            let name = format!("Skill {i:02}");
            let desc = format!("Short description {i:02}");
            let md = format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body_4k}");
            engine
                .upsert_skill_revision(UpsertSkillRevisionInput {
                    slug,
                    scope: Some("blender-workspace".into()),
                    name: None,
                    description: None,
                    changelog: None,
                    expected_revision_no: None,
                    expected_content_hash: None,
                    force: false,
                    source_node: None,
                    files: vec![SkillFileInput {
                        rel_path: "SKILL.md".into(),
                        blake3_hash: None,
                        raw_size: None,
                        content_text: Some(md),
                        content_bytes: None,
                        mime_type: None,
                        is_text: Some(true),
                        is_executable: false,
                    }],
                })
                .unwrap();
            let index = format!("{name}: {desc}");
            expected_always_bytes += index.len() as u64;
            expected_always_tokens += estimate_cjk_tokens(&index);
            expected_on_demand_bytes += body_4k.len() as u64;
            expected_on_demand_tokens += estimate_cjk_tokens(&body_4k);
        }

        // 1 oversized >24 KB on-demand SKILL.md (must still flag over_file_limit)
        let oversized_body = "x".repeat(SKILL_FILE_BYTE_LIMIT as usize + 1000);
        let oversized_index = "Oversized Skill: Huge body loaded on demand";
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "oversized-skill".into(),
                scope: Some("global".into()),
                name: None,
                description: None,
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(format!(
                        "---\nname: Oversized Skill\ndescription: Huge body loaded on demand\n---\n\n{oversized_body}"
                    )),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        expected_always_bytes += oversized_index.len() as u64;
        expected_always_tokens += estimate_cjk_tokens(oversized_index);
        expected_on_demand_bytes += oversized_body.len() as u64;
        expected_on_demand_tokens += estimate_cjk_tokens(&oversized_body);

        // On-demand budget alone must stay small and not trigger over_budget
        let on_demand_only = engine
            .compute_skill_budget(Some("blender-workspace"))
            .unwrap();
        assert!(!on_demand_only.warn);
        assert!(!on_demand_only.over_budget);
        assert_eq!(on_demand_only.total_bytes, expected_always_bytes);
        assert_eq!(on_demand_only.total_estimated_tokens, expected_always_tokens);
        assert_eq!(on_demand_only.on_demand_total_bytes, expected_on_demand_bytes);
        assert_eq!(
            on_demand_only.on_demand_total_tokens,
            expected_on_demand_tokens
        );
        assert!(on_demand_only.total_estimated_tokens < 500);

        let oversized_item = on_demand_only
            .items
            .iter()
            .find(|it| it.slug == "oversized-skill")
            .unwrap();
        assert!(oversized_item.over_file_limit);
        assert_eq!(oversized_item.bytes, oversized_index.len() as u64);
        assert_eq!(oversized_item.on_demand_bytes, oversized_body.len() as u64);
        assert_eq!(
            oversized_item.on_demand_tokens,
            estimate_cjk_tokens(&oversized_body)
        );
        for i in 0..10 {
            let item = on_demand_only
                .items
                .iter()
                .find(|it| it.slug == format!("on-demand-skill-{i:02}"))
                .unwrap();
            assert!(!item.over_file_limit);
        }

        // Always-loaded workspace-agents-md skill counts full body toward total_estimated_tokens
        let agents_body = "始终加载的工作区规则内容。\n".repeat(40);
        let agents_body_trimmed = agents_body.trim_end().to_string();
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "workspace-agents-md".into(),
                scope: Some("blender-workspace".into()),
                name: None,
                description: None,
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(format!(
                        "---\nname: AGENTS.md\ndescription: Workspace rules\n---\n\n{agents_body_trimmed}"
                    )),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        expected_always_bytes += agents_body_trimmed.len() as u64;
        expected_always_tokens += estimate_cjk_tokens(&agents_body_trimmed);

        // scope == "always" skill is always included and counts full body toward always-loaded budget
        let always_scope_body = "Always-on cross-workspace rule body.";
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "team-always-rule".into(),
                scope: Some("always".into()),
                name: Some("Team Always Rule".into()),
                description: Some("Always loaded".into()),
                changelog: None,
                expected_revision_no: None,
                expected_content_hash: None,
                force: false,
                source_node: None,
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some(always_scope_body.into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        expected_always_bytes += always_scope_body.len() as u64;
        expected_always_tokens += estimate_cjk_tokens(always_scope_body);

        // Active rule lesson counts full content toward always-loaded budget
        let rule_title = "导出前检查骨骼命名";
        let rule_problem = "日文骨名缺失导致 MMD 足 IK 失效";
        let rule_solution = "运行骨名映射校验脚本并重新导出 PMX";
        let cand = engine
            .record_lesson(RecordLessonInput {
                title: rule_title.into(),
                problem: rule_problem.into(),
                solution: rule_solution.into(),
                error_signature: "MISSING_JP_BONE".into(),
                tags: vec!["pmx".into()],
                scope: Some("blender-workspace".into()),
                tier: LessonTier::Rule,
                signal_type: "manual".into(),
                confidence: 0.95,
                slug: String::new(),
                target_path: String::new(),
                evidence: None,
                source_node: "node-a".into(),
            })
            .unwrap()
            .candidate
            .unwrap();
        engine
            .review_lesson_candidate(
                &cand.id,
                ReviewLessonCandidateInput {
                    action: LessonReviewAction::Approve,
                    target_tier: Some(LessonTier::Rule),
                    note: "approved".into(),
                    actor_node: "lead".into(),
                },
            )
            .unwrap();
        let rule_combined = format!("{rule_title}\n{rule_problem}\n{rule_solution}");
        expected_always_bytes += rule_combined.len() as u64;
        expected_always_tokens += estimate_cjk_tokens(&rule_combined);

        let full_budget = engine
            .compute_skill_budget(Some("blender-workspace"))
            .unwrap();
        assert!(!full_budget.over_budget);
        assert_eq!(full_budget.total_bytes, expected_always_bytes);
        assert_eq!(full_budget.total_estimated_tokens, expected_always_tokens);
        assert_eq!(full_budget.on_demand_total_bytes, expected_on_demand_bytes);
        assert_eq!(
            full_budget.on_demand_total_tokens,
            expected_on_demand_tokens
        );

        let agents_item = full_budget
            .items
            .iter()
            .find(|it| it.slug == "workspace-agents-md")
            .unwrap();
        assert_eq!(agents_item.bytes, agents_body_trimmed.len() as u64);
        assert_eq!(
            agents_item.estimated_tokens,
            estimate_cjk_tokens(&agents_body_trimmed)
        );
        assert_eq!(agents_item.on_demand_bytes, 0);
        assert_eq!(agents_item.on_demand_tokens, 0);

        let always_item = full_budget
            .items
            .iter()
            .find(|it| it.slug == "team-always-rule")
            .unwrap();
        assert_eq!(always_item.bytes, always_scope_body.len() as u64);
        assert_eq!(always_item.on_demand_bytes, 0);
        assert_eq!(always_item.on_demand_tokens, 0);

        let rule_item = full_budget
            .items
            .iter()
            .find(|it| it.kind == "rule")
            .unwrap();
        assert_eq!(rule_item.bytes, rule_combined.len() as u64);
        assert_eq!(rule_item.estimated_tokens, estimate_cjk_tokens(&rule_combined));
        assert_eq!(rule_item.on_demand_bytes, 0);
        assert_eq!(rule_item.on_demand_tokens, 0);

        // Verify camelCase JSON fields expected by the frontend
        let json = serde_json::to_value(&full_budget).unwrap();
        assert_eq!(
            json["onDemandTotalBytes"].as_u64(),
            Some(expected_on_demand_bytes)
        );
        assert_eq!(
            json["onDemandTotalTokens"].as_u64(),
            Some(expected_on_demand_tokens)
        );
        assert!(json["items"][0].get("onDemandBytes").is_some());
        assert!(json["items"][0].get("onDemandTokens").is_some());
    }

    #[test]
    fn skill_rating_validation_redaction_and_iteration_clearing() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let r1 = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "rated-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Rated Skill".into()),
                description: Some("Initial skill description".into()),
                changelog: Some("init".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: Some("pc-1".into()),
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# v1\nInitial content".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(r1.revision_no, 1);

        // Validation errors: missing skill, score out of range, bad outcome, bad rater_kind, rev 0
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "no-such-skill".into(),
                revision_no: None,
                score: 5,
                outcome: None,
                rater_kind: None,
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::NotFound(_))
        ));
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: None,
                score: 0,
                outcome: None,
                rater_kind: None,
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::InvalidArgument(_))
        ));
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: None,
                score: 6,
                outcome: None,
                rater_kind: None,
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::InvalidArgument(_))
        ));
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: None,
                score: 4,
                outcome: Some("bogus".into()),
                rater_kind: None,
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::InvalidArgument(_))
        ));
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: None,
                score: 4,
                outcome: None,
                rater_kind: Some("robot".into()),
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::InvalidArgument(_))
        ));
        assert!(matches!(
            engine.create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: Some(0),
                score: 4,
                outcome: None,
                rater_kind: None,
                rater_name: None,
                feedback: None,
                suggested_changes: None,
            }),
            Err(VaultError::InvalidArgument(_))
        ));

        // Low score rating with secrets in feedback/suggested_changes & oversized fields
        let long_name = "编".repeat(160);
        let long_tail = "x".repeat(4500);
        let rating1 = engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: None,
                score: 2,
                outcome: Some("failed".into()),
                rater_kind: Some("ai".into()),
                rater_name: Some(long_name),
                feedback: Some(format!("Failed with sk-1234567890abcdefghijklmnop {long_tail}")),
                suggested_changes: Some(
                    "Fix API usage, remove Bearer secret-bearer-token-999".into(),
                ),
            })
            .unwrap();
        assert_eq!(rating1.revision_no, 1);
        assert_eq!(rating1.rater_name.chars().count(), 128);
        assert_eq!(rating1.feedback.chars().count(), 4000);
        assert!(!rating1.feedback.contains("sk-1234567890"));
        assert!(!rating1.suggested_changes.contains("secret-bearer-token-999"));
        assert!(rating1.feedback.contains("[REDACTED]"));
        assert!(rating1.suggested_changes.contains("Bearer [REDACTED]"));

        // Verify list/search/detail aggregate scoring & needs_iteration == true
        let listed = engine
            .list_skills(None, Some("blender-workspace"), false)
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].avg_score, 2.0);
        assert_eq!(listed[0].rating_count, 1);
        assert_eq!(listed[0].latest_revision_avg_score, 2.0);
        assert_eq!(listed[0].latest_revision_rating_count, 1);
        assert!(listed[0].needs_iteration);

        let searched = engine
            .search_skills("rated", Some("blender-workspace"), false)
            .unwrap();
        assert_eq!(searched[0].avg_score, 2.0);
        assert!(searched[0].needs_iteration);

        // Even high average on r1 stays flagged if a rating is score <= 2 or outdated
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: Some(1),
                score: 5,
                outcome: Some("success".into()),
                rater_kind: Some("human".into()),
                rater_name: Some("reviewer".into()),
                feedback: Some("Mostly fine".into()),
                suggested_changes: None,
            })
            .unwrap();
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: Some(1),
                score: 5,
                outcome: Some("success".into()),
                rater_kind: Some("human".into()),
                rater_name: Some("reviewer".into()),
                feedback: Some("Still good".into()),
                suggested_changes: None,
            })
            .unwrap();
        let detail_r1 = engine.get_skill_detail("rated-skill", false).unwrap();
        assert_eq!(detail_r1.skill.avg_score, 4.0);
        assert_eq!(detail_r1.skill.rating_count, 3);
        assert_eq!(detail_r1.skill.latest_revision_avg_score, 4.0);
        assert!(detail_r1.skill.needs_iteration);
        assert_eq!(detail_r1.recent_ratings.len(), 3);
        assert_eq!(detail_r1.recent_ratings[0].rater_kind, "human");

        // `outdated` outcome alone with score 4 must also set needs_iteration = true
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "outdated-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Outdated Skill".into()),
                description: Some("Docs drift".into()),
                changelog: Some("init".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: Some("pc-1".into()),
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# outdated".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "outdated-skill".into(),
                revision_no: None,
                score: 4,
                outcome: Some("outdated".into()),
                rater_kind: Some("ai".into()),
                rater_name: Some("auditor".into()),
                feedback: Some("Blender API changed".into()),
                suggested_changes: Some("Update bpy flag name".into()),
            })
            .unwrap();
        let outdated_detail = engine.get_skill_detail("outdated-skill", false).unwrap();
        assert!(outdated_detail.skill.needs_iteration);

        // Iterating rated-skill r1 -> r2 clears needs_iteration immediately on fresh unrated r2
        let r2 = engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "rated-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Rated Skill".into()),
                description: Some("Updated skill".into()),
                changelog: Some("fix api".into()),
                expected_revision_no: Some(1),
                expected_content_hash: None,
                force: false,
                source_node: Some("pc-2".into()),
                files: vec![SkillFileInput {
                    rel_path: "SKILL.md".into(),
                    blake3_hash: None,
                    raw_size: None,
                    content_text: Some("# v2\nFixed content".into()),
                    content_bytes: None,
                    mime_type: None,
                    is_text: Some(true),
                    is_executable: false,
                }],
            })
            .unwrap();
        assert_eq!(r2.revision_no, 2);

        let detail_r2_unrated = engine.get_skill_detail("rated-skill", false).unwrap();
        assert_eq!(detail_r2_unrated.skill.rating_count, 3);
        assert_eq!(detail_r2_unrated.skill.avg_score, 4.0);
        assert_eq!(detail_r2_unrated.skill.latest_revision_rating_count, 0);
        assert_eq!(detail_r2_unrated.skill.latest_revision_avg_score, 0.0);
        assert!(!detail_r2_unrated.skill.needs_iteration);

        // Good rating on r2 keeps needs_iteration == false
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "rated-skill".into(),
                revision_no: Some(2),
                score: 5,
                outcome: Some("success".into()),
                rater_kind: Some("ai".into()),
                rater_name: Some("tester".into()),
                feedback: Some("Clean fix".into()),
                suggested_changes: None,
            })
            .unwrap();
        let detail_r2_rated = engine.get_skill_detail("rated-skill", false).unwrap();
        assert_eq!(detail_r2_rated.skill.rating_count, 4);
        assert_eq!(detail_r2_rated.skill.avg_score, 4.25);
        assert_eq!(detail_r2_rated.skill.latest_revision_avg_score, 5.0);
        assert_eq!(detail_r2_rated.skill.latest_revision_rating_count, 1);
        assert!(!detail_r2_rated.skill.needs_iteration);

        // Filtering ratings by revision_no returns only matching rows
        let r1_ratings = engine.list_skill_ratings("rated-skill", Some(1), 20).unwrap();
        assert_eq!(r1_ratings.len(), 3);
        let r2_ratings = engine.list_skill_ratings("rated-skill", Some(2), 20).unwrap();
        assert_eq!(r2_ratings.len(), 1);
    }

    #[test]
    fn list_skill_updates_diff_summaries_legacy_fallback_and_low_scores() {
        let dir = tempdir().unwrap();
        let engine = VaultEngine::open(dir.path()).unwrap();

        let text_file = |rel: &str, body: &str| SkillFileInput {
            rel_path: rel.into(),
            blake3_hash: None,
            raw_size: None,
            content_text: Some(body.into()),
            content_bytes: None,
            mime_type: None,
            is_text: Some(true),
            is_executable: false,
        };

        // 1. Initial skill (5 files)
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "alpha-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Alpha".into()),
                description: Some("First skill".into()),
                changelog: Some("initial import".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: Some("node-a".into()),
                files: vec![
                    text_file("SKILL.md", "# Alpha v1"),
                    text_file("references/a.md", "ref a"),
                    text_file("references/b.md", "ref b"),
                    text_file("references/c.md", "ref c"),
                    text_file("references/old.md", "old"),
                ],
            })
            .unwrap();

        let init_summary = engine
            .list_skill_updates(Some("blender-workspace"), 10)
            .unwrap();
        assert_eq!(init_summary.total_skills, 1);
        assert_eq!(init_summary.rated_skills, 0);
        assert_eq!(init_summary.needs_iteration_count, 0);
        let u0 = &init_summary.updates[0];
        assert_eq!(u0.revision_no, 1);
        assert_eq!(u0.previous_revision_no, None);
        assert_eq!(u0.added_files.len(), 5);
        assert!(u0.modified_files.is_empty());
        assert!(u0.removed_files.is_empty());
        assert_eq!(u0.changed_files_summary, "首次入库 (5 文件)");

        // 2. r2 modifies SKILL.md & references/a.md (keeps b, c, old)
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "alpha-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Alpha".into()),
                description: Some("First skill".into()),
                changelog: Some("tighten docs".into()),
                expected_revision_no: Some(1),
                expected_content_hash: None,
                force: false,
                source_node: Some("node-b".into()),
                files: vec![
                    text_file("SKILL.md", "# Alpha v2"),
                    text_file("references/a.md", "ref a updated"),
                    text_file("references/b.md", "ref b"),
                    text_file("references/c.md", "ref c"),
                    text_file("references/old.md", "old"),
                ],
            })
            .unwrap();

        let r2_summary = engine
            .list_skill_updates(Some("blender-workspace"), 10)
            .unwrap();
        let u2 = &r2_summary.updates[0];
        assert_eq!(u2.revision_no, 2);
        assert_eq!(u2.previous_revision_no, Some(1));
        assert!(u2.added_files.is_empty());
        assert_eq!(u2.modified_files, vec!["SKILL.md", "references/a.md"]);
        assert!(u2.removed_files.is_empty());
        assert_eq!(
            u2.changed_files_summary,
            "修改 SKILL.md, references/a.md (+0 ~2 -0)"
        );
        assert_eq!(u2.source_node, "node-b");

        // 3. Simulate legacy revision by clearing changed_files_json; diff must compute on the fly
        engine
            .db()
            .connection()
            .execute(
                "UPDATE skill_revisions SET changed_files_json = '' WHERE skill_slug = 'alpha-skill' AND revision_no = 2",
                [],
            )
            .unwrap();
        let legacy_summary = engine
            .list_skill_updates(Some("blender-workspace"), 10)
            .unwrap();
        let u2_legacy = &legacy_summary.updates[0];
        assert_eq!(u2_legacy.modified_files, vec!["SKILL.md", "references/a.md"]);
        assert_eq!(
            u2_legacy.changed_files_summary,
            "修改 SKILL.md, references/a.md (+0 ~2 -0)"
        );

        // 4. r3 adds 3 files, modifies 1, removes 1 (> 3 total changed -> capped summary)
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "alpha-skill".into(),
                scope: Some("blender-workspace".into()),
                name: Some("Alpha".into()),
                description: Some("First skill".into()),
                changelog: Some("major expansion".into()),
                expected_revision_no: Some(2),
                expected_content_hash: None,
                force: false,
                source_node: Some("node-c".into()),
                files: vec![
                    text_file("SKILL.md", "# Alpha v3"),
                    text_file("a.md", "new a"),
                    text_file("d.md", "new d"),
                    text_file("e.md", "new e"),
                    text_file("references/a.md", "ref a updated"),
                    text_file("references/b.md", "ref b"),
                    text_file("references/c.md", "ref c"),
                ],
            })
            .unwrap();

        // Add low-score rating on alpha-skill r3 (suggested changes on earlier rating preserved)
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "alpha-skill".into(),
                revision_no: Some(3),
                score: 2,
                outcome: Some("partial".into()),
                rater_kind: Some("ai".into()),
                rater_name: Some("eval-bot".into()),
                feedback: Some("Too verbose".into()),
                suggested_changes: Some("Split references into smaller files".into()),
            })
            .unwrap();
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "alpha-skill".into(),
                revision_no: Some(3),
                score: 3,
                outcome: Some("partial".into()),
                rater_kind: Some("human".into()),
                rater_name: Some("alice".into()),
                feedback: Some("Still needs cleanup".into()),
                suggested_changes: None,
            })
            .unwrap();

        // Add a global skill rated 5 (should count in scope query, not in low_score_skills)
        engine
            .upsert_skill_revision(UpsertSkillRevisionInput {
                slug: "beta-global".into(),
                scope: Some("global".into()),
                name: Some("Beta".into()),
                description: Some("Healthy skill".into()),
                changelog: Some("init".into()),
                expected_revision_no: Some(0),
                expected_content_hash: None,
                force: false,
                source_node: Some("node-g".into()),
                files: vec![text_file("SKILL.md", "# Beta")],
            })
            .unwrap();
        engine
            .create_skill_rating(CreateSkillRatingInput {
                slug: "beta-global".into(),
                revision_no: None,
                score: 5,
                outcome: Some("success".into()),
                rater_kind: Some("human".into()),
                rater_name: Some("bob".into()),
                feedback: Some("Great".into()),
                suggested_changes: None,
            })
            .unwrap();

        let final_summary = engine
            .list_skill_updates(Some("blender-workspace"), 10)
            .unwrap();
        assert_eq!(final_summary.total_skills, 2);
        assert_eq!(final_summary.rated_skills, 2);
        assert_eq!(final_summary.needs_iteration_count, 1);

        let alpha_u = final_summary
            .updates
            .iter()
            .find(|u| u.slug == "alpha-skill")
            .unwrap();
        assert_eq!(alpha_u.revision_no, 3);
        assert_eq!(alpha_u.previous_revision_no, Some(2));
        assert_eq!(alpha_u.added_files, vec!["a.md", "d.md", "e.md"]);
        assert_eq!(alpha_u.modified_files, vec!["SKILL.md"]);
        assert_eq!(alpha_u.removed_files, vec!["references/old.md"]);
        assert_eq!(alpha_u.changed_files_summary, "新增 a.md 等 (+3 ~1 -1)");
        assert_eq!(alpha_u.avg_score, 2.5);
        assert_eq!(alpha_u.rating_count, 2);
        assert!(alpha_u.needs_iteration);

        assert_eq!(final_summary.low_score_skills.len(), 1);
        let low = &final_summary.low_score_skills[0];
        assert_eq!(low.slug, "alpha-skill");
        assert_eq!(low.revision_no, 3);
        assert_eq!(low.avg_score, 2.5);
        assert_eq!(low.rating_count, 2);
        assert_eq!(low.latest_outcome, "partial");
        assert_eq!(low.latest_feedback, "Still needs cleanup");
        assert_eq!(
            low.suggested_changes,
            "Split references into smaller files"
        );

        // Verify camelCase serialization matches contract
        let json = serde_json::to_value(&final_summary).unwrap();
        assert!(json.get("lowScoreSkills").is_some());
        assert!(json.get("totalSkills").is_some());
        assert!(json.get("ratedSkills").is_some());
        assert!(json.get("needsIterationCount").is_some());
        assert!(json["updates"][0].get("changedFilesSummary").is_some());
        assert!(json["updates"][0].get("previousRevisionNo").is_some());
        assert!(json["lowScoreSkills"][0].get("latestOutcome").is_some());
        assert!(json["lowScoreSkills"][0].get("latestFeedback").is_some());
        assert!(json["lowScoreSkills"][0].get("suggestedChanges").is_some());
    }
}
