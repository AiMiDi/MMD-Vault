import {
  Blocks,
  Database,
  HardDrive,
  Info,
  Layers,
  Loader2,
  RefreshCw,
  Sparkles,
} from 'lucide-react';
import type { StorageStatsResponse } from '../types/models';
import { formatBytes, formatNumber } from '../utils/format';

interface StorageStatsViewProps {
  stats: StorageStatsResponse | null;
  loading: boolean;
  onRefresh: () => void;
}

export function StorageStatsView({
  stats,
  loading,
  onRefresh,
}: StorageStatsViewProps) {
  if (loading && !stats) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center gap-2.5 text-[#8892A6]">
        <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
        <span className="text-[13px]">正在汇总全库文件、分块去重与跨角色共享统计...</span>
      </div>
    );
  }

  if (!stats) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center gap-3 text-[#8892A6] p-6">
        <Database className="w-8 h-8 opacity-60" />
        <div className="text-[13px]">暂无存储统计数据（请确认后端支持 `/api/v2/storage/stats`）</div>
        <button
          type="button"
          onClick={onRefresh}
          className="h-8 px-3.5 rounded-lg bg-[#232A38] hover:bg-[#2C3547] text-[12px] text-white cursor-pointer"
        >
          重新加载
        </button>
      </div>
    );
  }

  const logical = Math.max(1, stats.totalLogicalBytes);
  const overallSavedBytes = Math.max(0, stats.totalLogicalBytes - stats.compressedPayloadBytes);
  const overallSavedPct =
    stats.totalLogicalBytes > 0
      ? ((overallSavedBytes / stats.totalLogicalBytes) * 100).toFixed(1)
      : '0.0';

  const funnelRows = [
    {
      label: '1. 原始逻辑总量',
      bytes: stats.totalLogicalBytes,
      color: 'bg-slate-400/75',
      note: `${formatNumber(stats.totalFiles)} 个版本文件记录`,
    },
    {
      label: '2. 各角色内部去重合计',
      bytes: stats.perCharacterUniqueSumBytes,
      color: 'bg-[#5E9BFF]',
      note: '按角色各自独立去重后相加',
    },
    {
      label: '3. 全库唯一文件量 (G1)',
      bytes: stats.globalUniqueFileBytes,
      color: 'bg-indigo-400',
      note: `${formatNumber(stats.uniqueFiles)} 个唯一文件 · 跨角色额外省 ${formatBytes(stats.crossCharacterSavedBytes)}`,
    },
    {
      label: '4. 分块后唯一块量 (G2)',
      bytes: stats.globalUniqueChunkBytes,
      color: 'bg-purple-400',
      note: `${formatNumber(stats.uniqueChunks)} 唯一块 / ${formatNumber(stats.totalChunks)} 引用（${stats.chunkedFiles} 分块文件 + ${stats.wholeBlobFiles} 整文件）`,
    },
    {
      label: '5. 压缩实占载荷',
      bytes: stats.compressedPayloadBytes,
      color: 'bg-emerald-400',
      note: `相对原始逻辑总量综合节省 ${overallSavedPct}% (${formatBytes(overallSavedBytes)})`,
    },
  ];

  return (
    <div
      data-testid="storage-stats-view"
      className="flex-1 min-h-0 overflow-y-auto bg-[#0F1115] p-5 space-y-5"
    >
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <h2 className="text-[16px] font-semibold text-[#F2F5FA] flex items-center gap-2">
            <Database className="w-4.5 h-4.5 text-emerald-400" />
            <span>全局存储与跨角色去重统计 (M3 / M3G)</span>
          </h2>
          <p className="text-[12px] text-[#8892A6]">
            区分原始逻辑量、角色内去重、跨角色共享、块级去重与数据库/缓存开销
          </p>
        </div>

        <button
          type="button"
          onClick={onRefresh}
          disabled={loading}
          className="h-8 px-3 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] disabled:opacity-50 border border-[#2C3547] text-[12px] text-[#DCE2EE] flex items-center gap-1.5 cursor-pointer"
        >
          <RefreshCw className={`w-3.5 h-3.5 text-[#5E9BFF] ${loading ? 'animate-spin' : ''}`} />
          <span>刷新统计</span>
        </button>
      </div>

      {/* Explicit Logical != Reclaimable Warning (§9.8) */}
      <div className="p-3.5 rounded-xl bg-[#131B2A] border border-[#2C3E60] text-[12px] text-[#B8CCF0] flex items-start gap-2.5 leading-relaxed">
        <Info className="w-4 h-4 text-[#5E9BFF] shrink-0 mt-0.5" />
        <div>
          <strong>口径说明（逻辑总量 ≠ 删除可释放空间）</strong>：同一文件或数据块在多个角色、分支与历史版本间共享时底层仅存一份。
          删除单个版本或分支不会立即释放共享对象，仅当所有引用均解除并执行 GC 后才会回收物理空间。
        </div>
      </div>

      {/* Top 4 Headline KPI Cards */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
        <div className="rounded-xl bg-[#141820] border border-[#242B3A] p-4 space-y-1">
          <div className="text-[11px] text-[#838EA3] flex items-center gap-1.5">
            <Layers className="w-3.5 h-3.5 text-[#5E9BFF]" />
            <span>原始逻辑总量</span>
          </div>
          <div className="font-mono-num text-[20px] font-bold text-[#F3F6FB]">
            {formatBytes(stats.totalLogicalBytes)}
          </div>
          <div className="text-[11px] font-mono-num text-[#7B8599]">
            {formatNumber(stats.totalFiles)} 个逻辑文件
          </div>
        </div>

        <div className="rounded-xl bg-[#141820] border border-[#242B3A] p-4 space-y-1">
          <div className="text-[11px] text-[#838EA3] flex items-center gap-1.5">
            <Sparkles className="w-3.5 h-3.5 text-indigo-400" />
            <span>跨角色额外节省</span>
          </div>
          <div
            data-testid="cross-character-saved"
            className="font-mono-num text-[20px] font-bold text-indigo-300"
          >
            {formatBytes(stats.crossCharacterSavedBytes)}
          </div>
          <div className="text-[11px] text-[#7B8599]">
            角色内唯一合计 − 全库唯一文件量
          </div>
        </div>

        <div className="rounded-xl bg-[#141820] border border-[#242B3A] p-4 space-y-1">
          <div className="text-[11px] text-[#838EA3] flex items-center gap-1.5">
            <Blocks className="w-3.5 h-3.5 text-emerald-400" />
            <span>压缩实占载荷</span>
          </div>
          <div className="font-mono-num text-[20px] font-bold text-emerald-300">
            {formatBytes(stats.compressedPayloadBytes)}
          </div>
          <div className="text-[11px] font-mono-num text-emerald-300/80">
            综合节省 {overallSavedPct}% · {formatNumber(stats.uniqueChunks)} 唯一块
          </div>
        </div>

        <div className="rounded-xl bg-[#141820] border border-[#242B3A] p-4 space-y-1">
          <div className="text-[11px] text-[#838EA3] flex items-center gap-1.5">
            <HardDrive className="w-3.5 h-3.5 text-amber-400" />
            <span>数据库与缓存占用</span>
          </div>
          <div className="font-mono-num text-[20px] font-bold text-[#F3F6FB]">
            {formatBytes(stats.dbAndIndexBytes + stats.cacheBytes)}
          </div>
          <div className="text-[11px] font-mono-num text-[#7B8599]">
            DB {formatBytes(stats.dbAndIndexBytes)} · 缓存 {formatBytes(stats.cacheBytes)}
            {stats.workspaceCopiesBytes > 0
              ? ` · 副本 ${formatBytes(stats.workspaceCopiesBytes)}`
              : ''}
          </div>
        </div>
      </div>

      {/* Layered Storage Reduction Funnel */}
      <div className="rounded-2xl bg-[#141820] border border-[#242B3A] p-4 space-y-3.5">
        <div className="text-[13px] font-semibold text-[#EFF3FA]">
          多层去重与压缩漏斗（口径清晰分离，不叠加百分比）
        </div>
        <div className="space-y-3">
          {funnelRows.map((row) => {
            const pct = Math.min(100, Math.max(2, (row.bytes / logical) * 100));
            return (
              <div key={row.label} className="space-y-1">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                  <span className="font-medium text-[#E5EBF7]">{row.label}</span>
                  <div className="flex items-center gap-2 font-mono-num">
                    <span className="text-[11px] text-[#7D879B]">{row.note}</span>
                    <span className="font-semibold text-[#F3F6FB] w-24 text-right">
                      {formatBytes(row.bytes)}
                    </span>
                  </div>
                </div>
                <div className="h-2 rounded-full bg-[#1C222E] overflow-hidden">
                  <div
                    className={`h-full rounded-full ${row.color} transition-all duration-300`}
                    style={{ width: `${pct}%` }}
                  />
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* Per-Character Breakdown Table */}
      <div className="rounded-2xl bg-[#141820] border border-[#242B3A] overflow-hidden">
        <div className="px-4 py-3 bg-[#171C26] border-b border-[#222938] flex items-center justify-between">
          <span className="text-[13px] font-semibold text-[#EFF3FA]">
            按角色分布明细 ({stats.perCharacter.length} 角色)
          </span>
          <span className="text-[11px] text-[#7D879B]">
            各角色唯一量之和 = {formatBytes(stats.perCharacterUniqueSumBytes)}
          </span>
        </div>
        {stats.perCharacter.length === 0 ? (
          <div className="py-8 text-center text-[12px] text-[#7D879B]">暂无角色维度存储数据</div>
        ) : (
          <table className="w-full text-left border-collapse text-[12px]">
            <thead>
              <tr className="bg-[#12161F] border-b border-[#202634] text-[11px] text-[#8892A6]">
                <th className="py-2.5 px-4 font-semibold">角色</th>
                <th className="py-2.5 px-4 font-semibold font-mono-num">变体数</th>
                <th className="py-2.5 px-4 font-semibold font-mono-num">文件记录数</th>
                <th className="py-2.5 px-4 font-semibold font-mono-num">原始逻辑量</th>
                <th className="py-2.5 px-4 font-semibold font-mono-num">角色内唯一量</th>
                <th className="py-2.5 px-4 font-semibold font-mono-num">估计实占载荷</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[#1D2330]">
              {stats.perCharacter.map((ch) => (
                <tr key={ch.characterName} className="hover:bg-[#171C26]">
                  <td className="py-2.5 px-4 font-medium text-[#EEF2F9]">{ch.characterName}</td>
                  <td className="py-2.5 px-4 font-mono-num text-[#AEB8CA]">{ch.variantCount}</td>
                  <td className="py-2.5 px-4 font-mono-num text-[#AEB8CA]">
                    {formatNumber(ch.fileCount)}
                  </td>
                  <td className="py-2.5 px-4 font-mono-num text-[#CBD3E1]">
                    {formatBytes(ch.logicalBytes)}
                  </td>
                  <td className="py-2.5 px-4 font-mono-num text-[#9EC3FF]">
                    {formatBytes(ch.uniqueBytes)}
                  </td>
                  <td className="py-2.5 px-4 font-mono-num text-emerald-300">
                    {formatBytes(ch.storedBytes)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
