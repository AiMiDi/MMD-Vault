use crate::service::ApiError;
use chrono::{Duration, Utc};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Mutex;
use uuid::Uuid;
use vault_core::{JobRecord, LeaseRecord, VaultEngine};

/// Tracks cooperative cancellation flags for running Wave 3 jobs (assembly builds, exports, indexing).
#[derive(Default)]
pub struct JobCancelRegistry {
    cancelled: Mutex<HashSet<String>>,
}

impl JobCancelRegistry {
    pub fn request_cancel(&self, job_id: &str) {
        if let Ok(mut g) = self.cancelled.lock() {
            g.insert(job_id.to_string());
        }
    }

    pub fn is_cancelled(&self, job_id: &str) -> bool {
        self.cancelled
            .lock()
            .map(|g| g.contains(job_id))
            .unwrap_or(false)
    }

    pub fn clear(&self, job_id: &str) {
        if let Ok(mut g) = self.cancelled.lock() {
            g.remove(job_id);
        }
    }
}

pub fn start_job(
    engine: &VaultEngine,
    kind: &str,
    input_hash: &str,
    stage: &str,
    message: &str,
    leased_commits: &[String],
) -> Result<JobRecord, ApiError> {
    let now = Utc::now();
    let now_str = now.to_rfc3339();
    let job = JobRecord {
        id: Uuid::new_v4().to_string(),
        kind: kind.to_string(),
        input_hash: input_hash.to_string(),
        status: "running".to_string(),
        progress: 0.1,
        stage: stage.to_string(),
        message: message.to_string(),
        error_code: None,
        error_detail: None,
        result: None,
        artifact_path: None,
        created_at: now_str.clone(),
        updated_at: now_str.clone(),
    };
    engine.db().insert_job(&job)?;

    let expires_at = (now + Duration::minutes(30)).to_rfc3339();
    for cid in leased_commits {
        let _ = engine.db().insert_lease(&LeaseRecord {
            id: Uuid::new_v4().to_string(),
            job_id: job.id.clone(),
            commit_id: Some(cid.clone()),
            file_hash: None,
            expires_at: expires_at.clone(),
            created_at: now_str.clone(),
        });
    }
    Ok(job)
}

pub fn complete_job(
    engine: &VaultEngine,
    mut job: JobRecord,
    message: &str,
    result: Option<Value>,
    artifact_path: Option<String>,
) -> Result<JobRecord, ApiError> {
    job.status = "succeeded".to_string();
    job.progress = 1.0;
    job.stage = "completed".to_string();
    job.message = message.to_string();
    job.result = result;
    job.artifact_path = artifact_path;
    job.updated_at = Utc::now().to_rfc3339();
    engine.db().update_job(&job)?;
    let _ = engine.db().delete_leases_for_job(&job.id);
    Ok(job)
}

pub fn fail_job(
    engine: &VaultEngine,
    mut job: JobRecord,
    error_code: &str,
    error_detail: &str,
) -> Result<JobRecord, ApiError> {
    job.status = "failed".to_string();
    job.stage = "failed".to_string();
    job.message = error_detail.to_string();
    job.error_code = Some(error_code.to_string());
    job.error_detail = Some(error_detail.to_string());
    job.updated_at = Utc::now().to_rfc3339();
    engine.db().update_job(&job)?;
    let _ = engine.db().delete_leases_for_job(&job.id);
    Ok(job)
}

pub fn cancel_job_record(
    engine: &VaultEngine,
    cancel_reg: &JobCancelRegistry,
    job_id: &str,
) -> Result<JobRecord, ApiError> {
    cancel_reg.request_cancel(job_id);
    let mut job = engine.db().get_job(job_id)?;
    if job.status != "succeeded" && job.status != "failed" {
        job.status = "cancelled".to_string();
        job.stage = "cancelled".to_string();
        job.message = "用户已取消该任务".to_string();
        job.updated_at = Utc::now().to_rfc3339();
        engine.db().update_job(&job)?;
        let _ = engine.db().delete_leases_for_job(&job.id);
    }
    Ok(job)
}
