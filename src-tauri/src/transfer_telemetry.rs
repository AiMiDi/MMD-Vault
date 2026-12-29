use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use vault_core::JobRecord;

const BUCKET_COUNT: usize = 20;
const BUCKET_MS: u64 = 100; // 20 x 100ms = 2.0s rolling window
const WINDOW_SECS: f64 = (BUCKET_COUNT as f64 * BUCKET_MS as f64) / 1000.0;
const MAX_RECENT_FINISHED: usize = 16;
const FINISHED_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
struct RollingRateMeter {
    buckets: [u64; BUCKET_COUNT],
    last_tick: u64,
}

impl RollingRateMeter {
    fn new(now_tick: u64) -> Self {
        Self {
            buckets: [0u64; BUCKET_COUNT],
            last_tick: now_tick,
        }
    }

    fn advance_to(&mut self, tick: u64) {
        if tick <= self.last_tick {
            return;
        }
        let delta = tick - self.last_tick;
        if delta >= BUCKET_COUNT as u64 {
            self.buckets = [0u64; BUCKET_COUNT];
        } else {
            for step in 1..=delta {
                let idx = ((self.last_tick + step) % BUCKET_COUNT as u64) as usize;
                self.buckets[idx] = 0;
            }
        }
        self.last_tick = tick;
    }

    fn record(&mut self, tick: u64, bytes: u64) {
        self.advance_to(tick);
        let idx = (tick % BUCKET_COUNT as u64) as usize;
        self.buckets[idx] = self.buckets[idx].saturating_add(bytes);
    }

    fn bytes_per_sec(&mut self, tick: u64) -> u64 {
        self.advance_to(tick);
        let total: u64 = self.buckets.iter().copied().sum();
        ((total as f64) / WINDOW_SECS).round() as u64
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTaskItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub direction: String, // "upload" | "download" | "sync" | "task"
    pub status: String,    // "running" | "succeeded" | "failed" | "cancelled"
    pub stage: String,
    pub message: String,
    pub progress: f64, // 0.0..=1.0 or -1.0 indeterminate
    pub transferred_bytes: u64,
    pub total_bytes: Option<u64>,
    pub upload_bytes_per_sec: u64,
    pub download_bytes_per_sec: u64,
    pub eta_seconds: Option<u64>,
    pub completed_items: Option<u64>,
    pub total_items: Option<u64>,
    pub started_at: String,
    pub updated_at: String,
    pub cancellable: bool,
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTransferStatus {
    pub upload_bytes_per_sec: u64,
    pub download_bytes_per_sec: u64,
    pub active_count: usize,
    pub tasks: Vec<TransferTaskItem>,
    pub server_time: String,
}

struct TaskEntry {
    item: TransferTaskItem,
    up_meter: RollingRateMeter,
    down_meter: RollingRateMeter,
    started_instant: Instant,
    finished_at: Option<Instant>,
    cancel_flag: Option<Arc<AtomicBool>>,
    cancel_notify: Option<Arc<Notify>>,
}

struct InnerState {
    origin: Instant,
    agg_upload: RollingRateMeter,
    agg_download: RollingRateMeter,
    tasks: HashMap<String, TaskEntry>,
}

impl InnerState {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            agg_upload: RollingRateMeter::new(0),
            agg_download: RollingRateMeter::new(0),
            tasks: HashMap::new(),
        }
    }

    fn current_tick(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64 / BUCKET_MS
    }

    fn prune_finished(&mut self) {
        let now = Instant::now();
        self.tasks.retain(|_, entry| match entry.finished_at {
            None => true,
            Some(fin) => now.saturating_duration_since(fin) <= FINISHED_TTL,
        });
        let mut finished: Vec<(String, Instant)> = self
            .tasks
            .iter()
            .filter_map(|(id, e)| e.finished_at.map(|fin| (id.clone(), fin)))
            .collect();
        if finished.len() > MAX_RECENT_FINISHED {
            finished.sort_by_key(|(_, fin)| *fin);
            let remove_cnt = finished.len() - MAX_RECENT_FINISHED;
            for (id, _) in finished.into_iter().take(remove_cnt) {
                self.tasks.remove(&id);
            }
        }
    }
}

pub struct TransferTelemetryHub {
    inner: Mutex<InnerState>,
}

impl Default for TransferTelemetryHub {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferTelemetryHub {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InnerState::new()),
        }
    }

    pub fn record_upload_bytes(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            guard.agg_upload.record(tick, bytes);
        }
    }

    pub fn record_download_bytes(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            guard.agg_download.record(tick, bytes);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_task(
        &self,
        id: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        direction: impl Into<String>,
        total_bytes: Option<u64>,
        total_items: Option<u64>,
        job_id: Option<String>,
        cancellable: bool,
    ) -> String {
        let task_id = id.into();
        let now_str = Utc::now().to_rfc3339();
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            let item = TransferTaskItem {
                id: task_id.clone(),
                kind: kind.into(),
                title: title.into(),
                direction: direction.into(),
                status: "running".to_string(),
                stage: "starting".to_string(),
                message: "准备中...".to_string(),
                progress: 0.0,
                transferred_bytes: 0,
                total_bytes,
                upload_bytes_per_sec: 0,
                download_bytes_per_sec: 0,
                eta_seconds: None,
                completed_items: total_items.map(|_| 0),
                total_items,
                started_at: now_str.clone(),
                updated_at: now_str,
                cancellable,
                job_id,
            };
            guard.tasks.insert(
                task_id.clone(),
                TaskEntry {
                    item,
                    up_meter: RollingRateMeter::new(tick),
                    down_meter: RollingRateMeter::new(tick),
                    started_instant: Instant::now(),
                    finished_at: None,
                    cancel_flag: None,
                    cancel_notify: None,
                },
            );
            guard.prune_finished();
        }
        task_id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_cancellable_task(
        &self,
        id: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        direction: impl Into<String>,
        total_bytes: Option<u64>,
        total_items: Option<u64>,
        job_id: Option<String>,
    ) -> (String, Arc<AtomicBool>) {
        let task_id = id.into();
        let flag = Arc::new(AtomicBool::new(false));
        let notify = Arc::new(Notify::new());
        let now_str = Utc::now().to_rfc3339();
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            let item = TransferTaskItem {
                id: task_id.clone(),
                kind: kind.into(),
                title: title.into(),
                direction: direction.into(),
                status: "running".to_string(),
                stage: "starting".to_string(),
                message: "准备中...".to_string(),
                progress: 0.0,
                transferred_bytes: 0,
                total_bytes,
                upload_bytes_per_sec: 0,
                download_bytes_per_sec: 0,
                eta_seconds: None,
                completed_items: total_items.map(|_| 0),
                total_items,
                started_at: now_str.clone(),
                updated_at: now_str,
                cancellable: true,
                job_id,
            };
            guard.tasks.insert(
                task_id.clone(),
                TaskEntry {
                    item,
                    up_meter: RollingRateMeter::new(tick),
                    down_meter: RollingRateMeter::new(tick),
                    started_instant: Instant::now(),
                    finished_at: None,
                    cancel_flag: Some(Arc::clone(&flag)),
                    cancel_notify: Some(Arc::clone(&notify)),
                },
            );
            guard.prune_finished();
        }
        (task_id, flag)
    }

    pub fn cancel_notify_for_task(&self, id: &str) -> Option<Arc<Notify>> {
        if let Ok(guard) = self.inner.lock() {
            return guard
                .tasks
                .get(id)
                .and_then(|e| e.cancel_notify.as_ref().map(Arc::clone));
        }
        None
    }

    pub fn job_id_for_task(&self, id: &str) -> Option<String> {
        if let Ok(guard) = self.inner.lock() {
            return guard.tasks.get(id).and_then(|e| e.item.job_id.clone());
        }
        None
    }

    pub fn cancel_task(&self, id: &str) -> bool {
        let notify_to_wake = {
            if let Ok(mut guard) = self.inner.lock() {
                if let Some(entry) = guard.tasks.get_mut(id) {
                    if entry.item.status == "running" {
                        if let Some(ref flag) = entry.cancel_flag {
                            flag.store(true, Ordering::SeqCst);
                            entry.item.stage = "cancelling".to_string();
                            entry.item.message = "正在取消任务...".to_string();
                            entry.item.updated_at = Utc::now().to_rfc3339();
                            entry.cancel_notify.as_ref().map(Arc::clone)
                        } else {
                            return false;
                        }
                    } else {
                        return false;
                    }
                } else {
                    return false;
                }
            } else {
                return false;
            }
        };
        if let Some(notify) = notify_to_wake {
            notify.notify_waiters();
        }
        true
    }

    pub fn is_task_cancelled(&self, id: &str) -> bool {
        if let Ok(guard) = self.inner.lock() {
            if let Some(entry) = guard.tasks.get(id) {
                if let Some(ref flag) = entry.cancel_flag {
                    return flag.load(Ordering::SeqCst);
                }
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_task(
        &self,
        id: &str,
        stage: Option<&str>,
        message: Option<&str>,
        progress: Option<f64>,
        transferred_bytes: Option<u64>,
        total_bytes: Option<Option<u64>>,
        completed_items: Option<u64>,
        total_items: Option<Option<u64>>,
    ) {
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            let Some(entry) = guard.tasks.get_mut(id) else {
                return;
            };
            if let Some(s) = stage {
                entry.item.stage = s.to_string();
            }
            if let Some(m) = message {
                entry.item.message = m.to_string();
            }
            if let Some(p) = progress {
                entry.item.progress = if p < 0.0 { -1.0 } else { p.clamp(0.0, 1.0) };
            }
            if let Some(tb) = transferred_bytes {
                entry.item.transferred_bytes = tb;
            }
            if let Some(tot) = total_bytes {
                entry.item.total_bytes = tot;
            }
            if let Some(ci) = completed_items {
                entry.item.completed_items = Some(ci);
            }
            if let Some(ti) = total_items {
                entry.item.total_items = ti;
            }
            let up = entry.up_meter.bytes_per_sec(tick);
            let down = entry.down_meter.bytes_per_sec(tick);
            entry.item.upload_bytes_per_sec = up;
            entry.item.download_bytes_per_sec = down;
            entry.item.eta_seconds = compute_eta(entry.item.transferred_bytes, entry.item.total_bytes, up.max(down));
            entry.item.updated_at = Utc::now().to_rfc3339();
        }
    }

    pub fn record_task_upload_bytes(&self, id: &str, bytes: u64) {
        if bytes == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            guard.agg_upload.record(tick, bytes);
            if let Some(entry) = guard.tasks.get_mut(id) {
                entry.up_meter.record(tick, bytes);
                entry.item.transferred_bytes = entry.item.transferred_bytes.saturating_add(bytes);
                let up = entry.up_meter.bytes_per_sec(tick);
                entry.item.upload_bytes_per_sec = up;
                entry.item.eta_seconds = compute_eta(
                    entry.item.transferred_bytes,
                    entry.item.total_bytes,
                    up,
                );
                entry.item.updated_at = Utc::now().to_rfc3339();
            }
        }
    }

    pub fn record_task_download_bytes(&self, id: &str, bytes: u64) {
        if bytes == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            guard.agg_download.record(tick, bytes);
            if let Some(entry) = guard.tasks.get_mut(id) {
                entry.down_meter.record(tick, bytes);
                entry.item.transferred_bytes = entry.item.transferred_bytes.saturating_add(bytes);
                let down = entry.down_meter.bytes_per_sec(tick);
                entry.item.download_bytes_per_sec = down;
                entry.item.eta_seconds = compute_eta(
                    entry.item.transferred_bytes,
                    entry.item.total_bytes,
                    down,
                );
                entry.item.updated_at = Utc::now().to_rfc3339();
            }
        }
    }

    pub fn finish_task(&self, id: &str, status: &str, message: impl Into<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            if let Some(entry) = guard.tasks.get_mut(id) {
                entry.item.status = status.to_string();
                entry.item.stage = status.to_string();
                entry.item.message = message.into();
                if status == "succeeded" {
                    entry.item.progress = 1.0;
                    if let Some(tot) = entry.item.total_bytes {
                        if entry.item.transferred_bytes < tot {
                            entry.item.transferred_bytes = tot;
                        }
                    }
                }
                entry.item.upload_bytes_per_sec = entry.up_meter.bytes_per_sec(tick);
                entry.item.download_bytes_per_sec = entry.down_meter.bytes_per_sec(tick);
                entry.item.eta_seconds = None;
                entry.item.cancellable = false;
                entry.item.updated_at = Utc::now().to_rfc3339();
                entry.finished_at = Some(Instant::now());
            }
            guard.prune_finished();
        }
    }

    pub fn snapshot_with_jobs(&self, db_jobs: &[JobRecord]) -> LiveTransferStatus {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let tick = guard.current_tick();
        guard.prune_finished();

        let agg_up = guard.agg_upload.bytes_per_sec(tick);
        let agg_down = guard.agg_download.bytes_per_sec(tick);

        let mut running_items: Vec<(Instant, TransferTaskItem)> = Vec::new();
        let mut finished_items: Vec<(Instant, TransferTaskItem)> = Vec::new();
        let mut represented_job_ids: HashSet<String> = HashSet::new();

        for entry in guard.tasks.values_mut() {
            entry.item.upload_bytes_per_sec = entry.up_meter.bytes_per_sec(tick);
            entry.item.download_bytes_per_sec = entry.down_meter.bytes_per_sec(tick);
            if entry.item.status == "running" {
                let rate = entry.item.upload_bytes_per_sec.max(entry.item.download_bytes_per_sec);
                entry.item.eta_seconds = compute_eta(entry.item.transferred_bytes, entry.item.total_bytes, rate);
                if let Some(ref jid) = entry.item.job_id {
                    represented_job_ids.insert(jid.clone());
                }
                running_items.push((entry.started_instant, entry.item.clone()));
            } else {
                entry.item.eta_seconds = None;
                if let Some(ref jid) = entry.item.job_id {
                    represented_job_ids.insert(jid.clone());
                }
                finished_items.push((entry.finished_at.unwrap_or(entry.started_instant), entry.item.clone()));
            }
        }

        running_items.sort_by(|a, b| b.0.cmp(&a.0));
        finished_items.sort_by(|a, b| b.0.cmp(&a.0));

        let mut tasks: Vec<TransferTaskItem> = running_items.into_iter().map(|(_, i)| i).collect();

        // Merge any running SQLite jobs not already tracked directly in memory
        for job in db_jobs {
            if job.status != "running" {
                continue;
            }
            if represented_job_ids.contains(&job.id) {
                continue;
            }
            let dir = match job.kind.as_str() {
                "nas_push" => "upload",
                "nas_pull" | "download" => "download",
                "mirror_sync" => "sync",
                _ => "task",
            };
            tasks.push(TransferTaskItem {
                id: format!("job:{}", job.id),
                kind: job.kind.clone(),
                title: if job.message.trim().is_empty() {
                    job.kind.clone()
                } else {
                    job.message.clone()
                },
                direction: dir.to_string(),
                status: "running".to_string(),
                stage: job.stage.clone(),
                message: job.message.clone(),
                progress: if job.progress < 0.0 {
                    -1.0
                } else {
                    job.progress.clamp(0.0, 1.0)
                },
                transferred_bytes: 0,
                total_bytes: None,
                upload_bytes_per_sec: 0,
                download_bytes_per_sec: 0,
                eta_seconds: None,
                completed_items: None,
                total_items: None,
                started_at: job.created_at.clone(),
                updated_at: job.updated_at.clone(),
                cancellable: true,
                job_id: Some(job.id.clone()),
            });
        }

        let active_count = tasks.iter().filter(|t| t.status == "running").count();
        tasks.extend(finished_items.into_iter().map(|(_, i)| i));

        LiveTransferStatus {
            upload_bytes_per_sec: agg_up,
            download_bytes_per_sec: agg_down,
            active_count,
            tasks,
            server_time: Utc::now().to_rfc3339(),
        }
    }
}

fn compute_eta(transferred: u64, total: Option<u64>, rate_bps: u64) -> Option<u64> {
    let total_b = total?;
    if rate_bps == 0 || transferred >= total_b {
        return None;
    }
    let remaining = total_b - transferred;
    Some(((remaining as f64) / (rate_bps as f64)).ceil() as u64)
}

/// Wraps any `std::io::Read` stream to record outgoing download bytes into `TransferTelemetryHub`
/// in real time as chunks are read by `body_from_blocking_reader`.
pub struct CountingDownloadReader<R> {
    inner: R,
    hub: Arc<TransferTelemetryHub>,
}

impl<R> CountingDownloadReader<R> {
    pub fn new(inner: R, hub: Arc<TransferTelemetryHub>) -> Self {
        Self { inner, hub }
    }
}

impl<R: Read> Read for CountingDownloadReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.hub.record_download_bytes(n as u64);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_rate_meter_accumulates_and_decays_to_zero() {
        let mut meter = RollingRateMeter::new(0);
        meter.record(0, 1_048_576);
        meter.record(5, 1_048_576);
        // 2 MiB inside 2.0s window => 1 MiB/s
        assert_eq!(meter.bytes_per_sec(10), 1_048_576);
        // At tick 20, bucket 0 expired => 1 MiB / 2s = 524_288 B/s
        assert_eq!(meter.bytes_per_sec(20), 524_288);
        // After full idle window (>=20 ticks past tick 5), decays cleanly to 0
        assert_eq!(meter.bytes_per_sec(30), 0);
    }

    #[test]
    fn task_lifecycle_and_job_merge_work() {
        let hub = TransferTelemetryHub::new();
        hub.start_task(
            "t1",
            "nas_push",
            "推送模型 A",
            "upload",
            Some(1024),
            Some(2),
            Some("job-1".to_string()),
            true,
        );
        hub.record_task_upload_bytes("t1", 512);
        hub.update_task("t1", Some("uploading"), Some("1/2"), Some(0.5), None, None, Some(1), None);

        let jobs = vec![
            JobRecord {
                id: "job-1".to_string(),
                kind: "nas_push".to_string(),
                input_hash: String::new(),
                status: "running".to_string(),
                progress: 0.5,
                stage: "uploading".to_string(),
                message: "duplicate should be skipped".to_string(),
                error_code: None,
                error_detail: None,
                result: None,
                artifact_path: None,
                created_at: Utc::now().to_rfc3339(),
                updated_at: Utc::now().to_rfc3339(),
            },
            JobRecord {
                id: "job-2".to_string(),
                kind: "verify_assembly".to_string(),
                input_hash: String::new(),
                status: "running".to_string(),
                progress: 0.25,
                stage: "verifying".to_string(),
                message: "校验装配".to_string(),
                error_code: None,
                error_detail: None,
                result: None,
                artifact_path: None,
                created_at: Utc::now().to_rfc3339(),
                updated_at: Utc::now().to_rfc3339(),
            },
        ];

        let snap = hub.snapshot_with_jobs(&jobs);
        assert_eq!(snap.active_count, 2);
        assert!(snap.upload_bytes_per_sec > 0);
        assert_eq!(snap.tasks.len(), 2);
        assert_eq!(snap.tasks[0].id, "t1");
        assert_eq!(snap.tasks[1].id, "job:job-2");

        hub.finish_task("t1", "succeeded", "完成");
        let after = hub.snapshot_with_jobs(&[]);
        assert_eq!(after.active_count, 0);
        assert_eq!(after.tasks[0].status, "succeeded");
        assert_eq!(after.tasks[0].progress, 1.0);
        assert!(!after.tasks[0].cancellable);
    }

    #[test]
    fn cancellable_task_flag_transitions_and_finishes_cleanly() {
        let hub = TransferTelemetryHub::new();
        let (task_id, flag) = hub.start_cancellable_task(
            "tool_upload:abc",
            "tool_upload",
            "打包入库：PE 插件",
            "upload",
            Some(4096),
            Some(4),
            None,
        );
        assert!(!flag.load(Ordering::SeqCst));
        assert!(!hub.is_task_cancelled(&task_id));
        assert!(!hub.cancel_task("nonexistent"));

        let snap_before = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap_before.active_count, 1);
        assert!(snap_before.tasks[0].cancellable);

        assert!(hub.cancel_task(&task_id));
        assert!(flag.load(Ordering::SeqCst));
        assert!(hub.is_task_cancelled(&task_id));

        let snap_cancelling = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap_cancelling.tasks[0].stage, "cancelling");
        assert_eq!(snap_cancelling.tasks[0].message, "正在取消任务...");

        hub.finish_task(&task_id, "cancelled", "已取消打包上传");
        assert!(!hub.cancel_task(&task_id));
        assert!(hub.is_task_cancelled(&task_id));

        let snap_after = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap_after.active_count, 0);
        assert_eq!(snap_after.tasks[0].status, "cancelled");
        assert!(!snap_after.tasks[0].cancellable);

        // Non-cancellable start_task remains unaffected
        hub.start_task("plain", "nas_push", "普通任务", "upload", None, None, None, true);
        assert!(!hub.cancel_task("plain"));
        assert!(!hub.is_task_cancelled("plain"));
    }
}
