import type { FileRole, VersionRecord } from '../types/models';

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || Number.isNaN(bytes) || bytes < 0) return '0 B';
  if (bytes === 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let idx = 0;
  let value = bytes;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const decimals = idx === 0 ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(decimals)} ${units[idx]}`;
}

export function formatCompactCount(count: number | null | undefined): string {
  if (count == null || Number.isNaN(count)) return '0';
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(2)}M`;
  if (count >= 10_000) return `${(count / 1_000).toFixed(1)}k`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}k`;
  return count.toLocaleString('en-US');
}

export function formatNumber(count: number | null | undefined): string {
  if (count == null || Number.isNaN(count)) return '0';
  return count.toLocaleString('en-US');
}

export function formatDedupPercent(ratio: number | null | undefined): string {
  if (ratio == null || Number.isNaN(ratio) || ratio <= 0) return '0%';
  const pct = ratio > 1 ? ratio : ratio * 100;
  return `${Math.round(Math.min(99.9, Math.max(0, pct)))}%`;
}

export function formatRelativeTime(iso: string | null | undefined): string {
  if (!iso) return '未知时间';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const diffSec = Math.floor((Date.now() - date.getTime()) / 1000);
  if (diffSec < 60) return '刚刚';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour} 小时前`;
  const diffDay = Math.floor(diffHour / 24);
  if (diffDay < 30) return `${diffDay} 天前`;
  const diffMonth = Math.floor(diffDay / 30);
  if (diffMonth < 12) return `${diffMonth} 个月前`;
  return `${Math.floor(diffMonth / 12)} 年前`;
}

export function formatExactTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export function shortHash(hash: string | null | undefined, len = 8): string {
  if (!hash) return '—';
  return hash.slice(0, len);
}

export function suggestNextVersionLabel(versions: VersionRecord[], branchName = 'main'): string {
  const branchVersions = versions.filter((v) => v.branchName === branchName);
  const source = branchVersions.length > 0 ? branchVersions : versions;
  let maxMajor = 1;
  let maxMinor = 0;
  let found = false;

  for (const v of source) {
    const match = /^v?(\d+)\.(\d+)/i.exec(v.versionLabel.trim());
    if (match) {
      const maj = Number.parseInt(match[1], 10);
      const min = Number.parseInt(match[2], 10);
      if (!found || maj > maxMajor || (maj === maxMajor && min > maxMinor)) {
        maxMajor = maj;
        maxMinor = min;
        found = true;
      }
    }
  }

  return found ? `v${maxMajor}.${maxMinor + 1}` : 'v1.0';
}

export interface RoleMeta {
  code: string;
  label: string;
  groupTitle: string;
  pillClass: string;
  dotColor: string;
}

export const FILE_ROLE_META: Record<FileRole, RoleMeta> = {
  blend: {
    code: 'BL',
    label: 'Blender',
    groupTitle: 'Blender (.blend)',
    pillClass: 'bg-orange-500/15 text-orange-300 border-orange-500/30',
    dotColor: '#F97316',
  },
  pmx: {
    code: 'PMX',
    label: 'PMX',
    groupTitle: 'PMX (.pmx)',
    pillClass: 'bg-sky-500/15 text-sky-300 border-sky-500/30',
    dotColor: '#38BDF8',
  },
  texture: {
    code: 'TEX',
    label: '贴图',
    groupTitle: '贴图',
    pillClass: 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30',
    dotColor: '#34D399',
  },
  md: {
    code: 'MD',
    label: 'MD 工程',
    groupTitle: 'MD 工程 (.zprj/.zpac)',
    pillClass: 'bg-purple-500/15 text-purple-300 border-purple-500/30',
    dotColor: '#C084FC',
  },
  vmd: {
    code: 'VMD',
    label: '动作',
    groupTitle: '动作 (.vmd)',
    pillClass: 'bg-pink-500/15 text-pink-300 border-pink-500/30',
    dotColor: '#F472B6',
  },
  thumbnail: {
    code: 'IMG',
    label: '预览图',
    groupTitle: '预览图',
    pillClass: 'bg-amber-500/15 text-amber-300 border-amber-500/30',
    dotColor: '#FBBF24',
  },
  other: {
    code: 'FILE',
    label: '其他',
    groupTitle: '其他文件',
    pillClass: 'bg-slate-500/15 text-slate-300 border-slate-500/30',
    dotColor: '#94A3B8',
  },
};

export function getFileExtension(path: string): string {
  const idx = path.lastIndexOf('.');
  if (idx === -1) return '';
  return path.slice(idx + 1).toUpperCase();
}

export function getBaseName(path: string): string {
  const normalized = path.replace(/\\/g, '/');
  const idx = normalized.lastIndexOf('/');
  return idx === -1 ? normalized : normalized.slice(idx + 1);
}

export const PRESET_ASSET_KINDS: Array<{ key: string; label: string }> = [
  { key: 'model', label: '模型' },
  { key: 'reference', label: '参考图' },
  { key: 'part', label: '部件' },
  { key: 'motion', label: '动作' },
  { key: 'audio', label: '音频' },
  { key: 'scene', label: '场景' },
  { key: 'outfit', label: '搭配' },
];

export const REFERENCE_TYPE_OPTIONS: Array<{
  key: 'turnaround' | 'concept' | 'outfit' | 'hair' | 'face' | 'prop' | 'other';
  label: string;
  badgeClass: string;
}> = [
  {
    key: 'turnaround',
    label: '三视图',
    badgeClass: 'bg-sky-500/18 text-sky-300 border-sky-400/35',
  },
  {
    key: 'concept',
    label: '角色设定',
    badgeClass: 'bg-violet-500/18 text-violet-300 border-violet-400/35',
  },
  {
    key: 'outfit',
    label: '服装细节',
    badgeClass: 'bg-amber-500/18 text-amber-300 border-amber-400/35',
  },
  {
    key: 'hair',
    label: '发型参考',
    badgeClass: 'bg-pink-500/18 text-pink-300 border-pink-400/35',
  },
  {
    key: 'face',
    label: '五官表情',
    badgeClass: 'bg-rose-500/18 text-rose-300 border-rose-400/35',
  },
  {
    key: 'prop',
    label: '道具配饰',
    badgeClass: 'bg-emerald-500/18 text-emerald-300 border-emerald-400/35',
  },
  {
    key: 'other',
    label: '其他',
    badgeClass: 'bg-slate-500/18 text-slate-300 border-slate-400/35',
  },
];

export type ReferenceTypeLabelMap = Partial<Record<string, string>>;

export function getReferenceTypeOptions(labelOverrides?: ReferenceTypeLabelMap | null) {
  return REFERENCE_TYPE_OPTIONS.map((item) => {
    const custom = labelOverrides?.[item.key]?.trim();
    return {
      ...item,
      defaultLabel: item.label,
      label: custom || item.label,
    };
  });
}

export function referenceTypeMeta(
  refType: string | null | undefined,
  labelOverrides?: ReferenceTypeLabelMap | null,
) {
  const key = (refType || 'concept').trim().toLowerCase();
  const base =
    REFERENCE_TYPE_OPTIONS.find((item) => item.key === key) ?? {
      key: 'other' as const,
      label: key || '其他',
      badgeClass: 'bg-slate-500/18 text-slate-300 border-slate-400/35',
    };
  const custom = labelOverrides?.[base.key]?.trim();
  return {
    ...base,
    defaultLabel: base.label,
    label: custom || base.label,
  };
}

export function assetKindLabel(kind: string | null | undefined): string {
  const k = (kind || 'model').trim();
  const preset = PRESET_ASSET_KINDS.find((p) => p.key === k);
  return preset ? preset.label : k;
}

export const CATEGORY_COLOR_PRESETS = [
  '#38bdf8',
  '#34d399',
  '#f59e0b',
  '#a78bfa',
  '#f472b6',
  '#fb7185',
  '#60a5fa',
  '#2dd4bf',
];
