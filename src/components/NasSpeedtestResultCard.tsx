import {
  Activity,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Gauge,
  Zap,
} from 'lucide-react';
import type {
  MirrorUploadMode,
  NasSpeedtestNetworkTier,
  NasSpeedtestResult,
} from '../types/collab';

const TIER_META: Record<
  NasSpeedtestNetworkTier,
  { label: string; badgeClass: string; desc: string }
> = {
  lan: {
    label: '局域网极速',
    badgeClass: 'bg-emerald-500/18 border-emerald-400/45 text-emerald-200',
    desc: '低延迟高带宽，推荐直传同步',
  },
  good: {
    label: '跨网良好',
    badgeClass: 'bg-sky-500/18 border-sky-400/45 text-sky-200',
    desc: '建议启用占位快照 + 后台增量同步',
  },
  remote_slow: {
    label: '跨网较慢',
    badgeClass: 'bg-amber-500/18 border-amber-400/45 text-amber-200',
    desc: '强烈建议先建占位快照，配合 Edge 镜像缓存',
  },
};

export interface NasSpeedtestResultCardProps {
  result: NasSpeedtestResult;
  onApplyRecommended?: (mode: MirrorUploadMode) => void;
  applyButtonLabel?: string;
  currentUploadMode?: MirrorUploadMode;
}

function formatRate(mbps: number | null | undefined, mbytesPerSec: number | null | undefined): {
  primary: string;
  secondary: string;
} {
  if (typeof mbytesPerSec === 'number' && Number.isFinite(mbytesPerSec)) {
    const mbpsVal =
      typeof mbps === 'number' && Number.isFinite(mbps)
        ? mbps
        : Number((mbytesPerSec * 8.388608).toFixed(2));
    return {
      primary: `${mbytesPerSec.toFixed(2)} MB/s`,
      secondary: `${mbpsVal.toFixed(1)} Mbps`,
    };
  }
  if (typeof mbps === 'number' && Number.isFinite(mbps)) {
    return {
      primary: `${(mbps / 8.388608).toFixed(2)} MB/s`,
      secondary: `${mbps.toFixed(1)} Mbps`,
    };
  }
  return {
    primary: '未测得',
    secondary: '—',
  };
}

export function NasSpeedtestResultCard({
  result,
  onApplyRecommended,
  applyButtonLabel = '应用推荐同步模式',
  currentUploadMode,
}: NasSpeedtestResultCardProps) {
  if (!result.ok) {
    return (
      <div
        data-testid="speedtest-result-error"
        className="rounded-lg bg-rose-500/10 border border-rose-500/35 px-3 py-2.5 text-[12px] text-rose-200 flex items-start gap-2"
      >
        <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
        <div className="leading-snug">
          测速失败：{result.error || '无法连接目标 NAS 测速接口'}
        </div>
      </div>
    );
  }

  const tier = TIER_META[result.networkTier] ?? TIER_META.remote_slow;
  const down = formatRate(result.downloadMbps, result.downloadMbytesPerSec);
  const up = formatRate(result.uploadMbps, result.uploadMbytesPerSec);
  const recLabel =
    result.recommendedUploadMode === 'direct'
      ? '直传模式 (direct)'
      : '先占位快照 + Edge 镜像缓存 (placeholder_first)';
  const alreadyApplied =
    currentUploadMode !== undefined && currentUploadMode === result.recommendedUploadMode;

  return (
    <div
      data-testid="speedtest-result-card"
      className="rounded-xl bg-[#101622] border border-[#2A3750] p-3 space-y-2.5 text-[12px]"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Gauge className="w-4 h-4 text-[#6EA5FF]" />
          <span className="font-semibold text-[#ECF2FC]">测速结果</span>
          <span
            data-testid="speedtest-tier-badge"
            className={`px-2 py-0.5 rounded-full border text-[10.5px] font-medium ${tier.badgeClass}`}
          >
            {tier.label}
          </span>
        </div>
        <span className="text-[11px] text-[#8E9BB4] truncate max-w-[260px]" title={result.targetUrl}>
          {tier.desc}
        </span>
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
        <div className="rounded-lg bg-[#0B0F17] border border-[#202A3E] p-2.5 space-y-0.5">
          <div className="text-[10.5px] text-[#7E8CA6] flex items-center gap-1">
            <Activity className="w-3 h-3 text-sky-400" />
            <span>延迟 RTT (min / avg / jitter)</span>
          </div>
          <div className="font-mono-num text-[13px] font-semibold text-white">
            {result.minMs.toFixed(1)} / {result.avgMs.toFixed(1)} / {result.jitterMs.toFixed(1)} ms
          </div>
          <div className="text-[10px] font-mono-num text-[#74829C]">
            峰值 {result.maxMs.toFixed(1)} ms · {result.samplesMs.length} 次探测
          </div>
        </div>

        <div className="rounded-lg bg-[#0B0F17] border border-[#202A3E] p-2.5 space-y-0.5">
          <div className="text-[10.5px] text-[#7E8CA6] flex items-center gap-1">
            <ArrowDown className="w-3 h-3 text-emerald-400" />
            <span>下载速度 (NAS → 本机)</span>
          </div>
          <div className="font-mono-num text-[13px] font-semibold text-emerald-300">
            {down.primary}
          </div>
          <div className="text-[10px] font-mono-num text-[#74829C]">{down.secondary}</div>
        </div>

        <div className="rounded-lg bg-[#0B0F17] border border-[#202A3E] p-2.5 space-y-0.5">
          <div className="text-[10.5px] text-[#7E8CA6] flex items-center gap-1">
            <ArrowUp className="w-3 h-3 text-amber-400" />
            <span>上传速度 (本机 → NAS)</span>
          </div>
          <div className="font-mono-num text-[13px] font-semibold text-amber-300">
            {up.primary}
          </div>
          <div className="text-[10px] font-mono-num text-[#74829C]">{up.secondary}</div>
        </div>
      </div>

      {result.note && (
        <div className="rounded-lg bg-amber-500/10 border border-amber-400/30 px-2.5 py-1.5 text-[11px] text-amber-200 flex items-start gap-1.5">
          <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5 text-amber-300" />
          <span>{result.note}</span>
        </div>
      )}

      {onApplyRecommended && (
        <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
          <div className="text-[11.5px] text-[#AEBBD4] flex items-center gap-1.5">
            <Zap className="w-3.5 h-3.5 text-[#6EA5FF] shrink-0" />
            <span>
              推荐模式：<strong className="text-white">{recLabel}</strong>
            </span>
          </div>
          <button
            type="button"
            data-testid="speedtest-apply-recommended-btn"
            onClick={() => onApplyRecommended(result.recommendedUploadMode)}
            disabled={alreadyApplied}
            className="h-7 px-2.5 rounded-lg bg-[#213352] hover:bg-[#2A426A] disabled:opacity-60 disabled:cursor-default border border-[#3B598C] text-[11.5px] font-medium text-[#C5DCFF] inline-flex items-center gap-1 cursor-pointer transition"
          >
            {alreadyApplied && <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400" />}
            <span>{alreadyApplied ? '已使用推荐模式' : applyButtonLabel}</span>
          </button>
        </div>
      )}
    </div>
  );
}
