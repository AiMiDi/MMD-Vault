import type { BranchDriftStatus, BranchRole } from '../types/models';

export function driftStatusMeta(
  status: BranchDriftStatus,
  branchRole?: BranchRole,
): {
  label: string;
  dotClass: string;
  badgeClass: string;
} {
  if (branchRole === 'export_shadow') {
    switch (status) {
      case 'up_to_date':
        return {
          label: '已与源工程对齐',
          dotClass: 'bg-emerald-400',
          badgeClass: 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300',
        };
      case 'base_updated':
        return {
          label: '源工程已更新·待重导 PMX',
          dotClass: 'bg-amber-400',
          badgeClass: 'bg-amber-500/15 border-amber-500/40 text-amber-200',
        };
      case 'upstream_missing':
        return {
          label: '源分支缺失',
          dotClass: 'bg-slate-400',
          badgeClass: 'bg-slate-500/20 border-slate-500/40 text-slate-300',
        };
      default:
        break;
    }
  }

  switch (status) {
    case 'up_to_date':
      return {
        label: '已同步',
        dotClass: 'bg-emerald-400',
        badgeClass: 'bg-emerald-500/15 border-emerald-500/35 text-emerald-300',
      };
    case 'base_updated':
      return {
        label: '素体已更新',
        dotClass: 'bg-amber-400',
        badgeClass: 'bg-amber-500/15 border-amber-500/40 text-amber-200',
      };
    case 'part_updated':
      return {
        label: '部件已更新',
        dotClass: 'bg-amber-400',
        badgeClass: 'bg-amber-500/15 border-amber-500/40 text-amber-200',
      };
    case 'both_updated':
      return {
        label: '素体与部件均更新',
        dotClass: 'bg-orange-400',
        badgeClass: 'bg-orange-500/15 border-orange-500/40 text-orange-200',
      };
    case 'conflict':
      return {
        label: '存在冲突',
        dotClass: 'bg-rose-400',
        badgeClass: 'bg-rose-500/15 border-rose-500/40 text-rose-200',
      };
    case 'needs_desktop_rebuild':
      return {
        label: '待桌面重建 .blend',
        dotClass: 'bg-cyan-400',
        badgeClass: 'bg-cyan-500/15 border-cyan-500/40 text-cyan-200',
      };
    case 'upstream_missing':
      return {
        label: '上游已移除',
        dotClass: 'bg-slate-400',
        badgeClass: 'bg-slate-500/20 border-slate-500/40 text-slate-300',
      };
    default:
      return {
        label: status,
        dotClass: 'bg-slate-400',
        badgeClass: 'bg-slate-500/20 border-slate-500/40 text-slate-300',
      };
  }
}
