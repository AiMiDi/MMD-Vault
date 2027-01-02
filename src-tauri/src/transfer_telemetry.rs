use axum::body::Bytes;
use chrono::Utc;
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use vault_core::JobRecord;

const UPLOAD_STREAM_CHUNK_BYTES: usize = 32 * 1024;
const UPLOAD_READER_CHUNK_BYTES: usize = 64 * 1024;
const UPLOAD_READER_CHANNEL_CAPACITY: usize = 4; // Max ~256 KiB buffered in RAM per upload stream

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

    pub fn adjust_task_total_bytes(&self, id: &str, delta: i64) {
        if delta == 0 {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            if let Some(entry) = guard.tasks.get_mut(id) {
                if let Some(cur) = entry.item.total_bytes {
                    let next = if delta >= 0 {
                        cur.saturating_add(delta as u64)
                    } else {
                        cur.saturating_sub(delta.unsigned_abs())
                    };
                    entry.item.total_bytes = Some(next);
                    let up = entry.up_meter.bytes_per_sec(tick);
                    let down = entry.down_meter.bytes_per_sec(tick);
                    entry.item.upload_bytes_per_sec = up;
                    entry.item.download_bytes_per_sec = down;
                    entry.item.eta_seconds = if entry.item.status == "running" {
                        compute_eta(entry.item.transferred_bytes, entry.item.total_bytes, up.max(down))
                    } else {
                        None
                    };
                    entry.item.updated_at = Utc::now().to_rfc3339();
                }
            }
        }
    }

    pub fn task_upload_speed(&self, id: &str) -> u64 {
        if let Ok(mut guard) = self.inner.lock() {
            let tick = guard.current_tick();
            if let Some(entry) = guard.tasks.get_mut(id) {
                return entry.up_meter.bytes_per_sec(tick);
            }
        }
        0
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

/// Computes the signed byte delta `actual - expected`, clamped cleanly to `i64::MIN..=i64::MAX`.
pub fn wire_size_delta(actual: u64, expected: u64) -> i64 {
    (actual as i128)
        .saturating_sub(expected as i128)
        .clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// Zero-copy chunked upload stream that records outgoing bytes into `TransferTelemetryHub`
/// only as each 32 KiB slice is actually pulled by the HTTP transport.
pub struct CountingUploadStream {
    remaining: Bytes,
    hub: Arc<TransferTelemetryHub>,
    task_id: Option<String>,
    sent: Arc<AtomicU64>,
}

impl CountingUploadStream {
    pub fn new(
        bytes: impl Into<Bytes>,
        hub: Arc<TransferTelemetryHub>,
        task_id: Option<String>,
    ) -> Self {
        Self::new_tracked(bytes, hub, task_id, Arc::new(AtomicU64::new(0)))
    }

    pub fn new_tracked(
        bytes: impl Into<Bytes>,
        hub: Arc<TransferTelemetryHub>,
        task_id: Option<String>,
        sent: Arc<AtomicU64>,
    ) -> Self {
        Self {
            remaining: bytes.into(),
            hub,
            task_id,
            sent,
        }
    }
}

impl Stream for CountingUploadStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.remaining.is_empty() {
            return Poll::Ready(None);
        }
        let take = this.remaining.len().min(UPLOAD_STREAM_CHUNK_BYTES);
        let chunk = this.remaining.split_to(take);
        let chunk_len = chunk.len() as u64;
        if let Some(ref tid) = this.task_id {
            this.hub.record_task_upload_bytes(tid, chunk_len);
        } else {
            this.hub.record_upload_bytes(chunk_len);
        }
        this.sent.fetch_add(chunk_len, Ordering::Relaxed);
        Poll::Ready(Some(Ok(chunk)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.remaining.len();
        let chunks = if len == 0 {
            0
        } else {
            (len + UPLOAD_STREAM_CHUNK_BYTES - 1) / UPLOAD_STREAM_CHUNK_BYTES
        };
        (chunks, Some(chunks))
    }
}

/// Attaches `bytes` to a `reqwest::RequestBuilder` with an explicit `Content-Length` header
/// (preventing chunked encoding) and streams it via `CountingUploadStream`, returning a shared
/// counter of the exact wire bytes actually pulled by the HTTP transport before completion or abort.
pub fn with_counting_upload_body_tracked(
    builder: reqwest::RequestBuilder,
    bytes: impl Into<Bytes>,
    hub: Arc<TransferTelemetryHub>,
    task_id: Option<String>,
) -> (reqwest::RequestBuilder, Arc<AtomicU64>) {
    let data: Bytes = bytes.into();
    let len = data.len() as u64;
    let sent = Arc::new(AtomicU64::new(0));
    let builder = builder.header(reqwest::header::CONTENT_LENGTH, len);
    let builder = if len == 0 {
        builder.body(reqwest::Body::default())
    } else {
        builder.body(reqwest::Body::wrap_stream(
            CountingUploadStream::new_tracked(data, hub, task_id, Arc::clone(&sent)),
        ))
    };
    (builder, sent)
}

/// Bounded-memory upload stream backed by a blocking `std::io::Read` source.
/// Upload telemetry and `sent` counters advance inside `poll_next` only as hyper
/// consumes each chunk, never ahead of transport consumption.
pub struct CountingUploadReaderStream {
    rx: tokio::sync::mpsc::Receiver<io::Result<Bytes>>,
    hub: Arc<TransferTelemetryHub>,
    task_id: Option<String>,
    sent: Arc<AtomicU64>,
}

impl Stream for CountingUploadReaderStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.rx.poll_recv(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                let chunk_len = chunk.len() as u64;
                if chunk_len > 0 {
                    if let Some(ref tid) = this.task_id {
                        this.hub.record_task_upload_bytes(tid, chunk_len);
                    } else {
                        this.hub.record_upload_bytes(chunk_len);
                    }
                    this.sent.fetch_add(chunk_len, Ordering::Relaxed);
                }
                Poll::Ready(Some(Ok(chunk)))
            }
            other => other,
        }
    }
}

/// Attaches a blocking `std::io::Read` source to a `reqwest::RequestBuilder` with an
/// explicit `Content-Length` header and bounded ~256 KiB channel buffering.
/// Never sends more than `content_len` bytes, and fails loudly with `UnexpectedEof`
/// if the reader terminates early.
pub fn with_counting_upload_reader_tracked<R>(
    builder: reqwest::RequestBuilder,
    mut reader: R,
    content_len: u64,
    hub: Arc<TransferTelemetryHub>,
    task_id: Option<String>,
) -> (reqwest::RequestBuilder, Arc<AtomicU64>)
where
    R: std::io::Read + Send + 'static,
{
    let sent = Arc::new(AtomicU64::new(0));
    let builder = builder.header(reqwest::header::CONTENT_LENGTH, content_len);
    if content_len == 0 {
        return (builder.body(reqwest::Body::default()), sent);
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Bytes>>(UPLOAD_READER_CHANNEL_CAPACITY);
    tokio::task::spawn_blocking(move || {
        let mut buf = vec![0u8; UPLOAD_READER_CHUNK_BYTES];
        let mut remaining = content_len;
        while remaining > 0 {
            let to_read = remaining.min(buf.len() as u64) as usize;
            match reader.read(&mut buf[..to_read]) {
                Ok(0) => {
                    let _ = tx.blocking_send(Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!(
                            "Upload reader ended early with {remaining} of {content_len} bytes remaining"
                        ),
                    )));
                    break;
                }
                Ok(n) => {
                    remaining -= n as u64;
                    let chunk = Bytes::copy_from_slice(&buf[..n]);
                    if tx.blocking_send(Ok(chunk)).is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    let _ = tx.blocking_send(Err(err));
                    break;
                }
            }
        }
    });

    let stream = CountingUploadReaderStream {
        rx,
        hub,
        task_id,
        sent: Arc::clone(&sent),
    };
    (builder.body(reqwest::Body::wrap_stream(stream)), sent)
}

/// Attaches `bytes` to a `reqwest::RequestBuilder` with an explicit `Content-Length` header
/// (preventing chunked encoding) and streams it via `CountingUploadStream` so upload telemetry
/// tracks real wire consumption rather than pre-flight buffer sizes.
pub fn with_counting_upload_body(
    builder: reqwest::RequestBuilder,
    bytes: impl Into<Bytes>,
    hub: Arc<TransferTelemetryHub>,
    task_id: Option<String>,
) -> reqwest::RequestBuilder {
    with_counting_upload_body_tracked(builder, bytes, hub, task_id).0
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

    #[tokio::test]
    async fn counting_upload_stream_yields_32kib_slices_and_stops_on_drop() {
        let hub = Arc::new(TransferTelemetryHub::new());
        hub.start_task(
            "up-1",
            "nas_push",
            "Streaming upload",
            "upload",
            Some(UPLOAD_STREAM_CHUNK_BYTES as u64 * 2 + 100),
            None,
            None,
            false,
        );

        let payload = vec![0xABu8; UPLOAD_STREAM_CHUNK_BYTES * 2 + 100];
        let mut stream = CountingUploadStream::new(
            payload.clone(),
            Arc::clone(&hub),
            Some("up-1".to_string()),
        );
        assert_eq!(stream.size_hint(), (3, Some(3)));

        // Nothing recorded before the first poll
        assert_eq!(hub.snapshot_with_jobs(&[]).tasks[0].transferred_bytes, 0);
        assert_eq!(hub.snapshot_with_jobs(&[]).upload_bytes_per_sec, 0);

        let c1 = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(c1.len(), UPLOAD_STREAM_CHUNK_BYTES);
        assert_eq!(
            hub.snapshot_with_jobs(&[]).tasks[0].transferred_bytes,
            UPLOAD_STREAM_CHUNK_BYTES as u64
        );
        assert_eq!(stream.size_hint(), (2, Some(2)));

        let c2 = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(c2.len(), UPLOAD_STREAM_CHUNK_BYTES);
        assert_eq!(
            hub.snapshot_with_jobs(&[]).tasks[0].transferred_bytes,
            (UPLOAD_STREAM_CHUNK_BYTES * 2) as u64
        );

        let c3 = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(c3.len(), 100);
        assert_eq!(
            hub.snapshot_with_jobs(&[]).tasks[0].transferred_bytes,
            payload.len() as u64
        );
        assert_eq!(stream.size_hint(), (0, Some(0)));
        assert!(
            std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
                .await
                .is_none()
        );

        // Dropping mid-stream stops recording unpulled bytes
        let hub_drop = Arc::new(TransferTelemetryHub::new());
        let mut drop_stream = CountingUploadStream::new(
            vec![0xCDu8; UPLOAD_STREAM_CHUNK_BYTES * 3 + 50],
            Arc::clone(&hub_drop),
            None,
        );
        let first = std::future::poll_fn(|cx| Pin::new(&mut drop_stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.len(), UPLOAD_STREAM_CHUNK_BYTES);
        drop(drop_stream);
        let expected_bps = ((UPLOAD_STREAM_CHUNK_BYTES as f64) / WINDOW_SECS).round() as u64;
        assert_eq!(hub_drop.snapshot_with_jobs(&[]).upload_bytes_per_sec, expected_bps);
    }

    #[tokio::test]
    async fn counting_upload_stream_empty_bytes_yields_none_and_records_zero() {
        let hub = Arc::new(TransferTelemetryHub::new());
        hub.start_task(
            "empty-up",
            "nas_push",
            "Empty upload",
            "upload",
            Some(0),
            None,
            None,
            false,
        );
        let mut stream = CountingUploadStream::new(
            Bytes::new(),
            Arc::clone(&hub),
            Some("empty-up".to_string()),
        );
        assert_eq!(stream.size_hint(), (0, Some(0)));
        assert!(
            std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
                .await
                .is_none()
        );
        let snap = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap.upload_bytes_per_sec, 0);
        assert_eq!(snap.tasks[0].transferred_bytes, 0);
    }

    #[test]
    fn adjust_task_total_bytes_and_task_upload_speed_handle_bounds() {
        let hub = TransferTelemetryHub::new();
        hub.start_task(
            "t-total",
            "nas_push",
            "Total adjust",
            "upload",
            Some(10_000),
            None,
            None,
            false,
        );
        hub.record_task_upload_bytes("t-total", 2_000);
        let speed = hub.task_upload_speed("t-total");
        assert_eq!(speed, 1_000);
        assert_eq!(hub.task_upload_speed("missing"), 0);

        hub.adjust_task_total_bytes("t-total", 4_000);
        let snap1 = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap1.tasks[0].total_bytes, Some(14_000));
        assert_eq!(snap1.tasks[0].eta_seconds, Some(12));

        hub.adjust_task_total_bytes("t-total", -6_000);
        let snap2 = hub.snapshot_with_jobs(&[]);
        assert_eq!(snap2.tasks[0].total_bytes, Some(8_000));
        assert_eq!(snap2.tasks[0].eta_seconds, Some(6));

        // Saturating lower and upper bounds
        hub.adjust_task_total_bytes("t-total", i64::MIN);
        assert_eq!(hub.snapshot_with_jobs(&[]).tasks[0].total_bytes, Some(0));
        assert_eq!(hub.snapshot_with_jobs(&[]).tasks[0].eta_seconds, None);

        hub.adjust_task_total_bytes("t-total", i64::MAX);
        hub.adjust_task_total_bytes("t-total", i64::MAX);
        hub.adjust_task_total_bytes("t-total", 10);
        assert_eq!(
            hub.snapshot_with_jobs(&[]).tasks[0].total_bytes,
            Some(u64::MAX)
        );

        // None total_bytes stays None
        hub.start_task("t-none", "nas_push", "No total", "upload", None, None, None, false);
        hub.adjust_task_total_bytes("t-none", 500);
        let none_item = hub
            .snapshot_with_jobs(&[])
            .tasks
            .into_iter()
            .find(|t| t.id == "t-none")
            .unwrap();
        assert_eq!(none_item.total_bytes, None);
    }

    #[test]
    fn wire_size_delta_clamps_extreme_u64_differences() {
        assert_eq!(wire_size_delta(150, 100), 50);
        assert_eq!(wire_size_delta(100, 150), -50);
        assert_eq!(wire_size_delta(42, 42), 0);
        assert_eq!(wire_size_delta(u64::MAX, 0), i64::MAX);
        assert_eq!(wire_size_delta(0, u64::MAX), i64::MIN);
        assert_eq!(wire_size_delta(u64::MAX, u64::MAX), 0);
    }

    #[tokio::test]
    async fn tracked_upload_body_records_partial_sent_bytes_on_early_404() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Raw server reads only HTTP headers and replies 404 immediately with Connection: close
        // without draining the large request body.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::with_capacity(4096);
            let mut tmp = [0u8; 1024];
            loop {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                )
                .await;
            let _ = sock.flush().await;
            // Keep socket open without reading the body until client observes 404,
            // avoiding Windows TCP RST on unread buffered bytes.
            let _ = done_rx.await;
        });

        let hub = Arc::new(TransferTelemetryHub::new());
        let task_id = "early-404-task".to_string();
        let est_wire: u64 = 3 * 1024 * 1024;
        let payload = vec![0x5Au8; 4 * 1024 * 1024];
        let payload_len = payload.len() as u64;
        hub.start_task(
            &task_id,
            "nas_push",
            "Early reject test",
            "upload",
            Some(est_wire),
            Some(1),
            None,
            false,
        );
        hub.adjust_task_total_bytes(&task_id, wire_size_delta(payload_len, est_wire));

        let client = reqwest::Client::new();
        let (req, sent_wire) = with_counting_upload_body_tracked(
            client
                .post(format!("http://{addr}/api/blobs/upload-bundle"))
                .header("Content-Type", "application/zip"),
            payload,
            Arc::clone(&hub),
            Some(task_id.clone()),
        );
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
        drop(resp);
        let _ = done_tx.send(());

        let actual_sent = sent_wire.load(Ordering::Relaxed);
        assert!(
            actual_sent < payload_len,
            "expected early 404 to abort before draining body: actual_sent={actual_sent}, payload_len={payload_len}"
        );

        // Reconcile total_bytes as fallback branches do.
        hub.adjust_task_total_bytes(
            &task_id,
            wire_size_delta(est_wire.saturating_add(actual_sent), payload_len),
        );
        // Simulate fallback completing with exact est_wire bytes sent.
        hub.record_task_upload_bytes(&task_id, est_wire);
        hub.finish_task(&task_id, "succeeded", "done");

        let snap = hub.snapshot_with_jobs(&[]);
        let task = snap.tasks.iter().find(|t| t.id == task_id).unwrap();
        assert_eq!(task.transferred_bytes, actual_sent + est_wire);
        assert_eq!(task.total_bytes, Some(actual_sent + est_wire));

        let _ = srv.await;
    }

    #[tokio::test]
    async fn tracked_upload_reader_streams_exact_length_with_content_length_header() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let payload_len = (UPLOAD_READER_CHUNK_BYTES * 4 + 1234) as u64; // > 256 KiB
        let payload: Vec<u8> = (0..payload_len).map(|i| (i % 251) as u8).collect();
        let expected_payload = payload.clone();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = sock.read(&mut tmp).await.unwrap();
                assert!(n > 0, "unexpected client EOF before headers");
                raw.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let headers = String::from_utf8_lossy(&raw[..header_end]).to_ascii_lowercase();
            let expected_hdr = format!("content-length: {payload_len}");
            assert!(
                headers.contains(&expected_hdr),
                "missing exact Content-Length header: {headers}"
            );
            let mut body = raw[header_end..].to_vec();
            while (body.len() as u64) < payload_len {
                let n = sock.read(&mut tmp).await.unwrap();
                assert!(n > 0, "unexpected EOF while reading body");
                body.extend_from_slice(&tmp[..n]);
            }
            assert_eq!(body, expected_payload);
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
            let _ = sock.flush().await;
        });

        let hub = Arc::new(TransferTelemetryHub::new());
        let task_id = "reader-exact-task".to_string();
        hub.start_task(
            &task_id,
            "nas_push",
            "Reader exact upload",
            "upload",
            Some(payload_len),
            Some(1),
            None,
            false,
        );

        let client = reqwest::Client::new();
        let (req, sent_wire) = with_counting_upload_reader_tracked(
            client.put(format!("http://{addr}/api/blobs/test")),
            io::Cursor::new(payload),
            payload_len,
            Arc::clone(&hub),
            Some(task_id.clone()),
        );
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(sent_wire.load(Ordering::Relaxed), payload_len);
        let snap = hub.snapshot_with_jobs(&[]);
        let task = snap.tasks.iter().find(|t| t.id == task_id).unwrap();
        assert_eq!(task.transferred_bytes, payload_len);

        // Zero-length reader returns empty body cleanly
        let (zero_req, zero_sent) = with_counting_upload_reader_tracked(
            client.put("http://127.0.0.1:1/unused"),
            io::Cursor::new(Vec::<u8>::new()),
            0,
            Arc::clone(&hub),
            None,
        );
        let built = zero_req.build().unwrap();
        assert_eq!(
            built
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            "0"
        );
        assert_eq!(zero_sent.load(Ordering::Relaxed), 0);

        srv.await.unwrap();
    }

    #[tokio::test]
    async fn tracked_upload_reader_stops_on_early_404_and_tracks_partial_sent() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        struct InfiniteDropReader {
            dropped: Arc<AtomicBool>,
        }
        impl Read for InfiniteDropReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                buf.fill(0x3C);
                Ok(buf.len())
            }
        }
        impl Drop for InfiniteDropReader {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::SeqCst);
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::with_capacity(4096);
            let mut tmp = [0u8; 1024];
            loop {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                )
                .await;
            let _ = sock.flush().await;
            let _ = done_rx.await;
        });

        let dropped = Arc::new(AtomicBool::new(false));
        let content_len = 8 * 1024 * 1024u64;
        let hub = Arc::new(TransferTelemetryHub::new());
        let client = reqwest::Client::new();
        let (req, sent_wire) = with_counting_upload_reader_tracked(
            client.post(format!("http://{addr}/api/blobs/upload-bundle")),
            InfiniteDropReader {
                dropped: Arc::clone(&dropped),
            },
            content_len,
            Arc::clone(&hub),
            Some("reader-404-task".to_string()),
        );
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
        drop(resp);
        let _ = done_tx.send(());

        let actual_sent = sent_wire.load(Ordering::Relaxed);
        assert!(
            actual_sent < content_len,
            "expected early 404 to stop upload reader before EOF: actual_sent={actual_sent}"
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while !dropped.load(Ordering::SeqCst) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(dropped.load(Ordering::SeqCst), "blocking reader should exit promptly on drop");

        let _ = srv.await;
    }

    #[tokio::test]
    async fn tracked_upload_reader_truncated_source_returns_unexpected_eof() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let declared_len = (UPLOAD_READER_CHUNK_BYTES * 2) as u64;
        let actual_bytes = vec![0x7Eu8; UPLOAD_READER_CHUNK_BYTES / 2];

        let hub = Arc::new(TransferTelemetryHub::new());
        let mut stream = {
            let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Bytes>>(UPLOAD_READER_CHANNEL_CAPACITY);
            let mut reader = io::Cursor::new(actual_bytes.clone());
            tokio::task::spawn_blocking(move || {
                let mut buf = vec![0u8; UPLOAD_READER_CHUNK_BYTES];
                let mut remaining = declared_len;
                while remaining > 0 {
                    let to_read = remaining.min(buf.len() as u64) as usize;
                    match std::io::Read::read(&mut reader, &mut buf[..to_read]) {
                        Ok(0) => {
                            let _ = tx.blocking_send(Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "premature eof",
                            )));
                            break;
                        }
                        Ok(n) => {
                            remaining -= n as u64;
                            if tx.blocking_send(Ok(Bytes::copy_from_slice(&buf[..n]))).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.blocking_send(Err(e));
                            break;
                        }
                    }
                }
            });
            CountingUploadReaderStream {
                rx,
                hub: Arc::clone(&hub),
                task_id: None,
                sent: Arc::new(AtomicU64::new(0)),
            }
        };
        let first = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.len(), actual_bytes.len());
        let err = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

        // End-to-end HTTP call also fails loudly instead of hanging
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            while let Ok(n) = sock.read(&mut buf).await {
                if n == 0 {
                    break;
                }
            }
            let _ = sock.shutdown().await;
        });

        let client = reqwest::Client::new();
        let (req, sent_wire) = with_counting_upload_reader_tracked(
            client.put(format!("http://{addr}/api/blobs/truncated")),
            io::Cursor::new(actual_bytes.clone()),
            declared_len,
            hub,
            None,
        );
        let send_res = tokio::time::timeout(Duration::from_secs(5), req.send())
            .await
            .expect("truncated reader must fail instead of hanging");
        assert!(send_res.is_err(), "expected HTTP upload failure on truncated reader");
        assert!(sent_wire.load(Ordering::Relaxed) <= actual_bytes.len() as u64);

        let _ = srv.await;
    }
}
