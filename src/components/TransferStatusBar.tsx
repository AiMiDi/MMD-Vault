import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import {
  Activity,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Loader2,
  RefreshCw,
  X,
  XCircle,
} from 'lucide-react';
import { collabApi } from '../api/collabApi';
import type { LiveTransferStatus, TransferDirection, TransferTaskItem } from '../types/collab';
import { formatBytes } from '../utils/format';

export interface TransferStatusBarProps {
  enabled?: boolean;
  onCancelJob?: (jobId: string) => Promise<void> | void;
  onStatusUpdate?: (status: LiveTransferStatus) => void;
}

const EMPTY_STATUS: LiveTransferStatus = {
  uploadBytesPerSec: 0,
  downloadBytesPerSec: 0,
  activeCount: 0,
  tasks: [],
  serverTime: '',
};

export function formatSpeed(bytesPerSec: number | null | undefined): string {
  if (!bytesPerSec || !Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return '0 B/s';
  }
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatMbps(bytesPerSec: number | null | undefined): string {
  if (!bytesPerSec || !Number.isFinite(bytesPerSec) || bytesPerSec <= 0) {
    return '0.0 Mbps';
  }
  return `${((bytesPerSec * 8) / 1_000_000).toFixed(1)} Mbps`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return '';
  if (seconds < 60) return `剩余约 ${Math.round(seconds)}s`;
  const m = Math.floor(seconds / 60);
  const s = Math.round(seconds % 60);
  return `剩余约 ${m}m ${s}s`;
}

function directionMeta(direction: TransferDirection): { label: string; cls: string } {
  switch (direction) {
    case 'upload':
      return {
        label: '上传',
        cls: 'bg-emerald-500/15 border-emerald-400/40 text-emerald-200',
      };
    case 'download':
      return {
        label: '下载',
        cls: 'bg-sky-500/15 border-sky-400/40 text-sky-200',
      };
    case 'sync':
      return {
        label: '同步',
        cls: 'bg-violet-500/15 border-violet-400/40 text-violet-200',
      };
    default:
      return {
        label: '后台任务',
        cls: 'bg-slate-500/15 border-slate-400/35 text-slate-200',
      };
  }
}

export function TransferStatusBar({
  enabled = true,
  onCancelJob,
  onStatusUpdate,
}: TransferStatusBarProps) {
  const [open, setOpen] = useState(false);
  const [popoverPos, setPopoverPos] = useState<{ top: number; right: number; maxHeight: number }>({
    top: 68,
    right: 12,
    maxHeight: 520,
  });
  const [status, setStatus] = useState<LiveTransferStatus>(EMPTY_STATUS);
  const [cancelingTaskId, setCancelingTaskId] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  const containerRef = useRef<HTMLDivElement>(null);
  const triggerBtnRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const onStatusUpdateRef = useRef(onStatusUpdate);
  onStatusUpdateRef.current = onStatusUpdate;
  const timerRef = useRef<number | null>(null);
  const statusRef = useRef(status);
  statusRef.current = status;
  const openRef = useRef(open);
  openRef.current = open;
  const mountedRef = useRef(true);

  const fetchStatus = useCallback(async (manual = false) => {
    if (!enabled) return;
    if (manual) setRefreshing(true);
    try {
      const next = await collabApi.getLiveTransferStatus();
      if (!mountedRef.current) return;
      setStatus(next);
      onStatusUpdateRef.current?.(next);
    } catch {
      // Fail silently when offline or unsupported; never spam toast errors
    } finally {
      if (manual && mountedRef.current) {
        setRefreshing(false);
      }
    }
  }, [enabled]);

  useEffect(() => {
    mountedRef.current = true;
    if (!enabled) return () => {
      mountedRef.current = false;
    };

    const scheduleNext = () => {
      if (!mountedRef.current) return;
      const cur = statusRef.current;
      const isActive =
        openRef.current ||
        cur.activeCount > 0 ||
        cur.uploadBytesPerSec > 0 ||
        cur.downloadBytesPerSec > 0;
      const delayMs = isActive ? 1000 : 3500;
      timerRef.current = window.setTimeout(async () => {
        if (typeof document !== 'undefined' && document.hidden) {
          scheduleNext();
          return;
        }
        await fetchStatus(false);
        scheduleNext();
      }, delayMs);
    };

    void fetchStatus(false).then(() => scheduleNext());

    const handleVisibility = () => {
      if (typeof document !== 'undefined' && !document.hidden) {
        void fetchStatus(false);
      }
    };
    document.addEventListener('visibilitychange', handleVisibility);

    return () => {
      mountedRef.current = false;
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
      document.removeEventListener('visibilitychange', handleVisibility);
    };
  }, [enabled, fetchStatus]);

  const updatePopoverPosition = useCallback(() => {
    const btn = triggerBtnRef.current;
    if (!btn || typeof window === 'undefined') return;
    const rect = btn.getBoundingClientRect();
    const estimatedWidth = Math.min(370, Math.max(0, window.innerWidth - 24));
    const maxRight = Math.max(12, window.innerWidth - estimatedWidth - 12);
    const right = Math.min(Math.max(12, window.innerWidth - rect.right), maxRight);
    const top = Math.max(12, Math.min(rect.bottom + 8, Math.max(12, window.innerHeight - 160)));
    const maxHeight = Math.max(140, Math.min(window.innerHeight - 80, window.innerHeight - top - 12));
    setPopoverPos((prev) =>
      prev.top === top && prev.right === right && prev.maxHeight === maxHeight
        ? prev
        : { top, right, maxHeight },
    );
  }, []);

  useEffect(() => {
    if (!open) return;
    updatePopoverPosition();
    const handleClickOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        (containerRef.current && containerRef.current.contains(target)) ||
        (popoverRef.current && popoverRef.current.contains(target))
      ) {
        return;
      }
      setOpen(false);
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', handleClickOutside);
    document.addEventListener('keydown', handleKeyDown);
    window.addEventListener('resize', updatePopoverPosition);
    window.addEventListener('scroll', updatePopoverPosition, true);
    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
      document.removeEventListener('keydown', handleKeyDown);
      window.removeEventListener('resize', updatePopoverPosition);
      window.removeEventListener('scroll', updatePopoverPosition, true);
    };
  }, [open, updatePopoverPosition]);

  const handleCancel = async (task: TransferTaskItem) => {
    if (!task.cancellable || cancelingTaskId) return;
    const cancelKey = task.jobId ?? task.id;
    setCancelingTaskId(cancelKey);
    try {
      if (task.jobId && onCancelJob) {
        await onCancelJob(task.jobId);
      } else {
        await collabApi.cancelTransferTask(task.id);
      }
      await fetchStatus(false);
    } catch {
      // Keep UI responsive; avoid unhandled rejection on transient cancel failures
    } finally {
      if (mountedRef.current) {
        setCancelingTaskId(null);
      }
    }
  };

  if (!enabled) return null;

  const hasUp = status.uploadBytesPerSec > 0;
  const hasDown = status.downloadBytesPerSec > 0;
  const primaryActive = status.tasks.find((t) => t.status === 'running');
  const pillProgressPct =
    primaryActive && primaryActive.progress >= 0
      ? Math.max(0, Math.min(100, primaryActive.progress * 100))
      : null;

  return (
    <div ref={containerRef} className="relative shrink-0" data-testid="transfer-status-bar">
      <button
        ref={triggerBtnRef}
        type="button"
        data-testid="transfer-status-pill"
        onClick={() => {
          const nextOpen = !open;
          if (nextOpen) {
            updatePopoverPosition();
            void fetchStatus(false);
          }
          setOpen(nextOpen);
        }}
        title="查看实时上传/下载速度与后台任务进度"
        className={`relative overflow-hidden h-8 px-2.5 rounded-lg border text-[11px] font-mono-num flex items-center gap-2 transition cursor-pointer whitespace-nowrap ${
          status.activeCount > 0
            ? 'bg-[#172338] hover:bg-[#1E2E4A] border-[#38578A] text-[#E4EEFF]'
            : 'bg-[#171C24] hover:bg-[#1E2531] border-[#283142] text-[#A8B4C9]'
        }`}
      >
        <span
          data-testid="transfer-upload-speed"
          className={`inline-flex items-center gap-0.5 ${
            hasUp ? 'text-emerald-300 font-semibold' : 'text-[#7F8B9F]'
          }`}
        >
          <ArrowUp className="w-3 h-3 shrink-0" />
          <span>{formatSpeed(status.uploadBytesPerSec)}</span>
        </span>
        <span
          data-testid="transfer-download-speed"
          className={`inline-flex items-center gap-0.5 ${
            hasDown ? 'text-sky-300 font-semibold' : 'text-[#7F8B9F]'
          }`}
        >
          <ArrowDown className="w-3 h-3 shrink-0" />
          <span>{formatSpeed(status.downloadBytesPerSec)}</span>
        </span>
        {status.activeCount > 0 && (
          <span
            data-testid="transfer-active-badge"
            className="px-1.5 py-0.2 rounded-full bg-sky-500/25 border border-sky-400/40 text-[10px] font-semibold text-sky-200 inline-flex items-center gap-1"
          >
            <Loader2 className="w-2.5 h-2.5 animate-spin" />
            <span>{status.activeCount} 任务</span>
          </span>
        )}

        {status.activeCount > 0 && (
          <span className="absolute left-0 right-0 bottom-0 h-[2px] bg-[#0F1624]">
            <span
              data-testid="transfer-pill-progress"
              className={`block h-full bg-[#4F8CFF] transition-all duration-200 ${
                pillProgressPct === null ? 'w-1/2 animate-pulse' : ''
              }`}
              style={pillProgressPct !== null ? { width: `${pillProgressPct}%` } : undefined}
            />
          </span>
        )}
      </button>

      {open &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            ref={popoverRef}
            data-testid="transfer-popover"
            style={{
              top: popoverPos.top,
              right: popoverPos.right,
              maxHeight: popoverPos.maxHeight,
            }}
            className="fixed w-[370px] max-w-[calc(100vw-24px)] max-h-[calc(100vh-80px)] flex flex-col rounded-xl bg-[#131720] border border-[#2B3548] shadow-[0_18px_48px_rgba(0,0,0,0.62)] z-[9999] overflow-hidden"
          >
            {/* Header */}
            <div className="shrink-0 px-3.5 py-2.5 border-b border-[#222A3A] bg-[#161B26] flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-[12.5px] font-semibold text-[#EFF3FA]">
              <Activity className="w-4 h-4 text-[#6EA8FF]" />
              <span>实时传输与任务进度</span>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                aria-label="刷新传输状态"
                onClick={() => void fetchStatus(true)}
                className="p-1 rounded hover:bg-[#232C3F] text-[#96A4BE] hover:text-white cursor-pointer"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${refreshing ? 'animate-spin' : ''}`} />
              </button>
              <button
                type="button"
                aria-label="关闭面板"
                onClick={() => setOpen(false)}
                className="p-1 rounded hover:bg-[#232C3F] text-[#96A4BE] hover:text-white cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>

          {/* Aggregate Speeds */}
          <div className="shrink-0 px-3.5 py-2.5 border-b border-[#202736] grid grid-cols-2 gap-2.5 bg-[#0F131B]">
            <div className="rounded-lg bg-[#141A25] border border-[#222B3C] px-2.5 py-2 space-y-0.5">
              <div className="text-[10.5px] text-[#8390A8] flex items-center gap-1">
                <ArrowUp className="w-3 h-3 text-emerald-400" />
                <span>上传速度</span>
              </div>
              <div className="font-mono-num text-[13px] font-semibold text-emerald-300">
                {formatSpeed(status.uploadBytesPerSec)}
              </div>
              <div className="font-mono-num text-[10px] text-[#7D8A9F]">
                {formatMbps(status.uploadBytesPerSec)}
              </div>
            </div>
            <div className="rounded-lg bg-[#141A25] border border-[#222B3C] px-2.5 py-2 space-y-0.5">
              <div className="text-[10.5px] text-[#8390A8] flex items-center gap-1">
                <ArrowDown className="w-3 h-3 text-sky-400" />
                <span>下载速度</span>
              </div>
              <div className="font-mono-num text-[13px] font-semibold text-sky-300">
                {formatSpeed(status.downloadBytesPerSec)}
              </div>
              <div className="font-mono-num text-[10px] text-[#7D8A9F]">
                {formatMbps(status.downloadBytesPerSec)}
              </div>
            </div>
          </div>

          {/* Task List */}
          <div className="flex-1 min-h-0 max-h-[340px] overflow-y-auto p-3 space-y-2">
            {status.tasks.length === 0 ? (
              <div
                data-testid="transfer-empty-state"
                className="py-6 text-center text-[12px] text-[#7B869C]"
              >
                当前无进行中或近期的传输任务
              </div>
            ) : (
              status.tasks.map((task) => {
                const dm = directionMeta(task.direction);
                const isRunning = task.status === 'running';
                const indeterminate = isRunning && task.progress < 0;
                const pct =
                  task.progress >= 0
                    ? Math.max(0, Math.min(100, Math.round(task.progress * 100)))
                    : null;
                const speed =
                  task.direction === 'upload'
                    ? task.uploadBytesPerSec
                    : task.direction === 'download'
                      ? task.downloadBytesPerSec
                      : Math.max(task.uploadBytesPerSec, task.downloadBytesPerSec);
                const eta = formatEta(task.etaSeconds);

                return (
                  <div
                    key={task.id}
                    data-testid={`transfer-task-${task.id}`}
                    className="rounded-lg bg-[#0F131B] border border-[#242D40] p-2.5 space-y-1.5"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center gap-1.5">
                          <span
                            className={`px-1.5 py-0.2 rounded border text-[9.5px] font-medium shrink-0 ${dm.cls}`}
                          >
                            {dm.label}
                          </span>
                          <span className="text-[12px] font-medium text-[#EBF0FA] truncate">
                            {task.title}
                          </span>
                        </div>
                        <div className="text-[10.5px] text-[#8B97AE] truncate">
                          {task.stage}
                          {task.message ? ` · ${task.message}` : ''}
                        </div>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        {task.status === 'succeeded' ? (
                          <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400" />
                        ) : task.status === 'failed' || task.status === 'cancelled' ? (
                          <XCircle className="w-3.5 h-3.5 text-rose-400" />
                        ) : pct !== null ? (
                          <span className="font-mono-num text-[11px] font-semibold text-[#9EC4FF]">
                            {pct}%
                          </span>
                        ) : null}
                        {isRunning && task.cancellable && (
                          <button
                            type="button"
                            data-testid={`transfer-cancel-${task.id}`}
                            disabled={cancelingTaskId === (task.jobId ?? task.id)}
                            onClick={() => void handleCancel(task)}
                            className="h-5 px-1.5 rounded bg-rose-500/15 hover:bg-rose-500/25 disabled:opacity-50 border border-rose-400/35 text-[10px] text-rose-200 cursor-pointer"
                          >
                            {cancelingTaskId === (task.jobId ?? task.id) ? '取消中' : '取消'}
                          </button>
                        )}
                      </div>
                    </div>

                    {isRunning && (
                      <div className="h-1.5 rounded-full bg-[#1B2231] overflow-hidden">
                        <div
                          className={`h-full transition-all duration-200 ${
                            indeterminate
                              ? 'w-2/5 bg-sky-400 animate-pulse'
                              : task.direction === 'upload'
                                ? 'bg-emerald-400'
                                : 'bg-[#4F8CFF]'
                          }`}
                          style={!indeterminate && pct !== null ? { width: `${pct}%` } : undefined}
                        />
                      </div>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-1 text-[10px] font-mono-num text-[#8794AC]">
                      <span>
                        {task.totalBytes
                          ? `${formatBytes(task.transferredBytes)} / ${formatBytes(task.totalBytes)}`
                          : task.transferredBytes > 0
                            ? formatBytes(task.transferredBytes)
                            : ''}
                        {task.totalItems != null && task.completedItems != null
                          ? `${task.totalBytes || task.transferredBytes > 0 ? ' · ' : ''}${task.completedItems} / ${task.totalItems} 项`
                          : ''}
                      </span>
                      <span>
                        {isRunning && speed > 0 ? formatSpeed(speed) : ''}
                        {isRunning && speed > 0 && eta ? ' · ' : ''}
                        {isRunning ? eta : ''}
                      </span>
                    </div>
                  </div>
                );
              })
            )}
          </div>
          </div>,
          document.body,
        )}
    </div>
  );
}
