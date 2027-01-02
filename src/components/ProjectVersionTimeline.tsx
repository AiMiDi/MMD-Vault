import { useEffect, useMemo, useState } from 'react';
import {
  Check,
  Download,
  GitBranch,
  GitCompareArrows,
  History,
  Loader2,
  Pencil,
  Plus,
  RotateCcw,
  Star,
  Tag,
  Trash2,
  X,
} from 'lucide-react';
import type {
  CreateProjectRefInput,
  ProjectFileDiffItem,
  ProjectRefDiffItem,
  ProjectRefKind,
  ProjectRefRecord,
  ProjectRevision,
  ProjectRevisionDiff,
  PruneProjectRevisionsInput,
  PruneProjectRevisionsResult,
  RollbackProjectRevisionInput,
  UpdateProjectRevisionInput,
} from '../types/projects';
import { formatBytes, formatRelativeTime, shortHash } from '../utils/format';

export interface ProjectVersionTimelineProps {
  projectSlug: string;
  activeBranch: string;
  currentRevisionNo: number;
  selectedRevisionNo?: number;
  revisions: ProjectRevision[];
  refs: ProjectRefRecord[];
  isDockerServer: boolean;
  diffResult: ProjectRevisionDiff | null;
  diffLoading: boolean;
  diffError: string | null;
  busy?: boolean;
  lastPruneResult?: PruneProjectRevisionsResult | null;
  onSelectRevision: (revisionNo: number) => void;
  onSwitchBranch: (branchName: string) => Promise<boolean | void> | void;
  onCreateRef: (input: CreateProjectRefInput) => Promise<boolean | void> | void;
  onDeleteRef: (kind: ProjectRefKind, name: string) => Promise<boolean | void> | void;
  onUpdateRevision: (
    revisionNo: number,
    input: UpdateProjectRevisionInput,
  ) => Promise<boolean | void> | void;
  onCompare: (fromRevisionNo: number, toRevisionNo: number) => Promise<boolean | void> | void;
  onClearCompare: () => void;
  onRollback: (input: RollbackProjectRevisionInput) => Promise<boolean | void> | void;
  onPrune: (input: PruneProjectRevisionsInput) => Promise<boolean | void> | void;
  onRestoreToDisk?: (revisionNo: number) => void;
}

const BRANCH_PALETTE = [
  '#5B9BFF', // main
  '#34D399', // branch 1
  '#C084FC', // branch 2
  '#FB923C', // branch 3
  '#22D3EE', // branch 4
  '#F472B6', // branch 5
  '#A3E635', // branch 6
];

const RELEASE_GOLD = '#F5B942';
const DIFF_BUCKET_INITIAL_LIMIT = 200;
const DIFF_BUCKET_LOAD_STEP = 500;

type DiffBucketKey = 'added' | 'modified' | 'removed';

const INITIAL_DIFF_BUCKET_LIMITS: Record<DiffBucketKey, number> = {
  added: DIFF_BUCKET_INITIAL_LIMIT,
  modified: DIFF_BUCKET_INITIAL_LIMIT,
  removed: DIFF_BUCKET_INITIAL_LIMIT,
};

interface ChangedFilesSummary {
  added: number;
  modified: number;
  removed: number;
  truncated: boolean;
  sampleCount: number;
}

type InlineFormState =
  | { revNo: number; mode: 'edit' | 'branch' | 'tag' | 'rollback' }
  | null;

function toNonNegativeInt(val: unknown, fallback: number): number {
  return typeof val === 'number' && Number.isFinite(val) && val >= 0
    ? Math.floor(val)
    : fallback;
}

function parseChangedFiles(raw: string | undefined): ChangedFilesSummary | null {
  if (!raw || !raw.trim()) return null;
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (!parsed || typeof parsed !== 'object') return null;
    const addedArrLen = Array.isArray(parsed.added) ? parsed.added.length : 0;
    const modifiedArrLen = Array.isArray(parsed.modified) ? parsed.modified.length : 0;
    const removedArrLen = Array.isArray(parsed.removed) ? parsed.removed.length : 0;
    const added = toNonNegativeInt(parsed.addedCount, addedArrLen);
    const modified = toNonNegativeInt(parsed.modifiedCount, modifiedArrLen);
    const removed = toNonNegativeInt(parsed.removedCount, removedArrLen);
    const truncated =
      parsed.truncated === true ||
      added > addedArrLen ||
      modified > modifiedArrLen ||
      removed > removedArrLen;
    const sampleCount = addedArrLen + modifiedArrLen + removedArrLen;
    if (added === 0 && modified === 0 && removed === 0) return null;
    return { added, modified, removed, truncated, sampleCount };
  } catch {
    return null;
  }
}

function formatSignedBytes(delta: number): string {
  if (!Number.isFinite(delta) || delta === 0) return '0 B';
  if (delta > 0) return `+${formatBytes(delta)}`;
  return `-${formatBytes(Math.abs(delta))}`;
}

function formatRefEndpoint(
  target?: string | null,
  branch?: string | null,
  commit?: string | null,
): string {
  const parts: string[] = [];
  if (target) parts.push(target);
  const sub: string[] = [];
  if (branch) sub.push(branch);
  if (commit) sub.push(shortHash(commit, 12));
  if (sub.length > 0) parts.push(`(${sub.join(' @ ')})`);
  return parts.length > 0 ? parts.join(' ') : '—';
}

function renderFileDiffRow(
  item: ProjectFileDiffItem,
  kind: 'added' | 'modified' | 'removed',
) {
  const style =
    kind === 'added'
      ? {
          marker: '+',
          rowCls: 'bg-emerald-500/8 border-emerald-400/20 text-emerald-100',
          badgeCls: 'text-emerald-300',
        }
      : kind === 'modified'
        ? {
            marker: '~',
            rowCls: 'bg-sky-500/8 border-sky-400/20 text-sky-100',
            badgeCls: 'text-sky-300',
          }
        : {
            marker: '-',
            rowCls: 'bg-rose-500/8 border-rose-400/20 text-rose-100',
            badgeCls: 'text-rose-300',
          };

  return (
    <div
      key={`${kind}:${item.relPath}`}
      data-testid={`diff-file-row-${kind}`}
      className={`px-2.5 py-1.5 rounded border flex flex-wrap items-center justify-between gap-2 text-[11px] font-mono-num ${style.rowCls}`}
    >
      <div className="flex items-center gap-2 min-w-0">
        <span className={`font-bold shrink-0 ${style.badgeCls}`}>{style.marker}</span>
        <span className="px-1.5 py-0.2 rounded bg-black/25 text-[9.5px] uppercase shrink-0">
          {item.fileRole || 'file'}
        </span>
        <span className="truncate" title={item.relPath}>
          {item.relPath}
        </span>
      </div>
      <div className="flex items-center gap-2 text-[10.5px] shrink-0 opacity-90">
        {kind === 'modified' && (
          <span>
            {formatBytes(item.oldSize ?? 0)} → {formatBytes(item.newSize ?? 0)}
          </span>
        )}
        {kind === 'added' && <span>{formatBytes(item.newSize ?? 0)}</span>}
        {kind === 'removed' && <span>{formatBytes(item.oldSize ?? 0)}</span>}
        {item.sizeDelta !== 0 && (
          <span
            className={
              item.sizeDelta > 0 ? 'text-amber-300' : 'text-emerald-300'
            }
          >
            ({formatSignedBytes(item.sizeDelta)})
          </span>
        )}
      </div>
    </div>
  );
}

function renderRefDiffRow(item: ProjectRefDiffItem) {
  const isAdded = item.change === 'added';
  const isRemoved = item.change === 'removed';
  const style = isAdded
    ? {
        marker: '+',
        label: '新增',
        rowCls: 'bg-emerald-500/8 border-emerald-400/20 text-emerald-100',
        badgeCls: 'text-emerald-300',
      }
    : isRemoved
      ? {
          marker: '-',
          label: '移除',
          rowCls: 'bg-rose-500/8 border-rose-400/20 text-rose-100',
          badgeCls: 'text-rose-300',
        }
      : {
          marker: '~',
          label: '变更',
          rowCls: 'bg-sky-500/8 border-sky-400/20 text-sky-100',
          badgeCls: 'text-sky-300',
        };

  return (
    <div
      key={`ref:${item.key}`}
      className={`px-2.5 py-1.5 rounded border flex flex-col gap-0.5 text-[11px] ${style.rowCls}`}
    >
      <div className="flex flex-wrap items-center gap-1.5">
        <span className={`font-mono-num font-bold ${style.badgeCls}`}>{style.marker}</span>
        <span className="px-1.5 py-0.2 rounded bg-black/25 font-mono-num text-[9.5px]">
          {item.refKind}
        </span>
        <span className="font-semibold text-white">
          {item.displayName || item.key}
        </span>
        {item.roleLabel && (
          <span className="text-[10px] opacity-80">({item.roleLabel})</span>
        )}
        <span className={`ml-auto text-[10px] ${style.badgeCls}`}>{style.label}</span>
      </div>
      <div className="font-mono-num text-[10px] opacity-90 pl-4">
        {isAdded && (
          <span>{formatRefEndpoint(item.newTarget, item.newBranch, item.newCommit)}</span>
        )}
        {isRemoved && (
          <span>{formatRefEndpoint(item.oldTarget, item.oldBranch, item.oldCommit)}</span>
        )}
        {!isAdded && !isRemoved && (
          <span>
            {formatRefEndpoint(item.oldTarget, item.oldBranch, item.oldCommit)}
            {' → '}
            {formatRefEndpoint(item.newTarget, item.newBranch, item.newCommit)}
          </span>
        )}
      </div>
    </div>
  );
}

export function ProjectVersionTimeline({
  projectSlug,
  activeBranch,
  currentRevisionNo,
  selectedRevisionNo,
  revisions,
  refs,
  isDockerServer,
  diffResult,
  diffLoading,
  diffError,
  busy = false,
  lastPruneResult = null,
  onSelectRevision,
  onSwitchBranch,
  onCreateRef,
  onDeleteRef,
  onUpdateRevision,
  onCompare,
  onClearCompare,
  onRollback,
  onPrune,
  onRestoreToDisk,
}: ProjectVersionTimelineProps) {
  const [branchFilter, setBranchFilter] = useState<string>('');
  const [compareSelection, setCompareSelection] = useState<number[]>([]);
  const [inlineForm, setInlineForm] = useState<InlineFormState>(null);

  // Inline edit state
  const [editLabel, setEditLabel] = useState('');
  const [editChangelog, setEditChangelog] = useState('');

  // Inline ref create state
  const [newRefName, setNewRefName] = useState('');
  const [newRefForce, setNewRefForce] = useState(false);

  // Inline rollback state
  const [rollbackRestoreRefs, setRollbackRestoreRefs] = useState(true);
  const [rollbackChangelog, setRollbackChangelog] = useState('');

  // Prune panel state
  const [showPrunePanel, setShowPrunePanel] = useState(false);
  const [keepLatestCount, setKeepLatestCount] = useState(5);

  const [formHint, setFormHint] = useState<string | null>(null);
  const [diffBucketLimitState, setDiffBucketLimitState] = useState<{
    slug: string;
    diff: ProjectRevisionDiff | null;
    limits: Record<DiffBucketKey, number>;
  }>({
    slug: projectSlug,
    diff: diffResult,
    limits: INITIAL_DIFF_BUCKET_LIMITS,
  });

  const effectiveDiffBucketLimits =
    diffBucketLimitState.slug === projectSlug && diffBucketLimitState.diff === diffResult
      ? diffBucketLimitState.limits
      : INITIAL_DIFF_BUCKET_LIMITS;

  useEffect(() => {
    setBranchFilter('');
    setCompareSelection([]);
    setInlineForm(null);
    setShowPrunePanel(false);
    setFormHint(null);
  }, [projectSlug]);

  const changedFilesByRevId = useMemo(() => {
    const map = new Map<string, ChangedFilesSummary | null>();
    for (const rev of revisions) {
      map.set(rev.id, parseChangedFiles(rev.changedFilesJson));
    }
    return map;
  }, [revisions]);

  useEffect(() => {
    const validSet = new Set(revisions.map((r) => r.revisionNo));
    setCompareSelection((prev) => {
      const next = prev.filter((no) => validSet.has(no));
      return next.length === prev.length ? prev : next;
    });
  }, [revisions]);

  const effectiveActiveBranch = activeBranch || 'main';

  // Build deterministic branch list & colors (liveBranches for switch gating, allBranches for filter/lanes)
  const { liveBranches, allBranches, branchColorMap, branchLaneMap } = useMemo(() => {
    const liveSet = new Set<string>();
    liveSet.add(effectiveActiveBranch);
    for (const r of refs) {
      if (r.kind === 'branch' && r.name) liveSet.add(r.name);
    }
    for (const rev of revisions) {
      for (const b of rev.branches ?? []) {
        if (b) liveSet.add(b);
      }
    }
    const sortBranches = (set: Set<string>) =>
      Array.from(set).sort((a, b) => {
        if (a === 'main') return -1;
        if (b === 'main') return 1;
        return a.localeCompare(b);
      });

    const allSet = new Set<string>(liveSet);
    for (const rev of revisions) {
      if (rev.branchName) allSet.add(rev.branchName);
    }
    const liveSorted = sortBranches(liveSet);
    const allSorted = sortBranches(allSet);
    const colors = new Map<string, string>();
    const lanes = new Map<string, number>();
    let colorIdx = 1;
    allSorted.forEach((b, idx) => {
      lanes.set(b, idx);
      if (b === 'main') {
        colors.set(b, BRANCH_PALETTE[0]);
      } else {
        colors.set(b, BRANCH_PALETTE[1 + ((colorIdx - 1) % (BRANCH_PALETTE.length - 1))]);
        colorIdx += 1;
      }
    });
    return {
      liveBranches: liveSorted,
      allBranches: allSorted,
      branchColorMap: colors,
      branchLaneMap: lanes,
    };
  }, [effectiveActiveBranch, refs, revisions]);

  useEffect(() => {
    if (branchFilter && !allBranches.includes(branchFilter)) {
      setBranchFilter('');
    }
  }, [branchFilter, allBranches]);

  // Index refs by targetRevisionNo while honoring revision.branches / revision.tags fallback
  const refRecordMap = useMemo(() => {
    const map = new Map<string, ProjectRefRecord>();
    for (const r of refs) {
      map.set(`${r.kind}:${r.name}`, r);
    }
    return map;
  }, [refs]);

  const sortedRevisions = useMemo(() => {
    const list = [...revisions].sort((a, b) => b.revisionNo - a.revisionNo);
    if (!branchFilter) return list;
    return list.filter((r) => {
      const b = r.branchName || 'main';
      return (
        b === branchFilter ||
        (r.branches ?? []).includes(branchFilter) ||
        refs.some(
          (rf) =>
            rf.kind === 'branch' &&
            rf.name === branchFilter &&
            rf.targetRevisionNo === r.revisionNo,
        )
      );
    });
  }, [revisions, branchFilter, refs]);

  const nextRevNo = useMemo(() => {
    const maxFromList = revisions.reduce((m, r) => Math.max(m, r.revisionNo), 0);
    return Math.max(currentRevisionNo, maxFromList, 0) + 1;
  }, [revisions, currentRevisionNo]);

  const laneCount = Math.min(Math.max(allBranches.length, 1), 6);
  const railWidth = 18 + (laneCount - 1) * 14;

  const getBranchColor = (branchName: string): string =>
    branchColorMap.get(branchName || 'main') ?? BRANCH_PALETTE[0];

  const getLaneX = (branchName: string): number => {
    const idx = branchLaneMap.get(branchName || 'main') ?? 0;
    const clamped = idx % laneCount;
    return 9 + clamped * 14;
  };

  const getRefsForRevision = (rev: ProjectRevision) => {
    const branchSet = new Set<string>(rev.branches ?? []);
    const tagSet = new Set<string>(rev.tags ?? []);
    for (const r of refs) {
      if (r.targetRevisionNo === rev.revisionNo || r.targetRevisionId === rev.id) {
        if (r.kind === 'branch') branchSet.add(r.name);
        if (r.kind === 'tag') tagSet.add(r.name);
      }
    }
    const branchNames = Array.from(branchSet).sort((a, b) => {
      if (a === 'main') return -1;
      if (b === 'main') return 1;
      return a.localeCompare(b);
    });
    const tagNames = Array.from(tagSet).sort((a, b) => a.localeCompare(b));
    return { branchNames, tagNames };
  };

  const handleToggleCompare = (revNo: number) => {
    setCompareSelection((prev) => {
      if (prev.includes(revNo)) {
        return prev.filter((no) => no !== revNo);
      }
      if (prev.length >= 2) {
        return [prev[1], revNo];
      }
      return [...prev, revNo];
    });
  };

  const sortedComparePair = useMemo<[number, number] | null>(() => {
    if (compareSelection.length !== 2) return null;
    const [a, b] = compareSelection;
    return a <= b ? [a, b] : [b, a];
  }, [compareSelection]);

  const openInlineForm = (rev: ProjectRevision, mode: 'edit' | 'branch' | 'tag' | 'rollback') => {
    setFormHint(null);
    if (inlineForm && inlineForm.revNo === rev.revisionNo && inlineForm.mode === mode) {
      setInlineForm(null);
      return;
    }
    if (mode === 'edit') {
      setEditLabel(rev.versionLabel || '');
      setEditChangelog(rev.changelog || '');
    } else if (mode === 'branch' || mode === 'tag') {
      setNewRefName('');
      setNewRefForce(false);
    } else if (mode === 'rollback') {
      setRollbackRestoreRefs(true);
      setRollbackChangelog('');
    }
    setInlineForm({ revNo: rev.revisionNo, mode });
  };

  const handleSubmitEdit = async (revNo: number) => {
    const res = await onUpdateRevision(revNo, {
      versionLabel: editLabel.trim(),
      changelog: editChangelog.trim(),
    });
    if (res !== false) {
      setInlineForm(null);
      setFormHint(null);
    }
  };

  const handleSubmitCreateRef = async (kind: ProjectRefKind, revNo: number) => {
    const name = newRefName.trim();
    if (!name) {
      setFormHint(kind === 'branch' ? '请输入分支名称' : '请输入标签名称');
      return;
    }
    const res = await onCreateRef({
      kind,
      name,
      targetRevisionNo: revNo,
      force: newRefForce || undefined,
    });
    if (res !== false) {
      setInlineForm(null);
      setNewRefName('');
      setNewRefForce(false);
      setFormHint(null);
    }
  };

  const handleSubmitRollback = async (revNo: number) => {
    const res = await onRollback({
      targetRevisionNo: revNo,
      branchName: effectiveActiveBranch,
      restoreReferences: rollbackRestoreRefs,
      changelog: rollbackChangelog.trim() || undefined,
    });
    if (res !== false) {
      setInlineForm(null);
      setRollbackChangelog('');
      setFormHint(null);
    }
  };

  const handleSubmitPrune = async () => {
    const keep = Math.max(1, Math.floor(Number(keepLatestCount) || 1));
    const res = await onPrune({ keepLatestPerBranch: keep });
    if (res !== false) {
      setShowPrunePanel(false);
    }
  };

  const totalFileDiffs = diffResult
    ? diffResult.addedFiles.length +
      diffResult.modifiedFiles.length +
      diffResult.removedFiles.length
    : 0;

  return (
    <section
      data-testid="project-version-timeline"
      className="rounded-xl bg-[#14171D] border border-[#242B38] p-4 space-y-3"
    >
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <History className="w-4 h-4 text-[#6EA8FF] shrink-0" />
          <h3 className="text-[13.5px] font-semibold text-white">版本历史与分支管理</h3>
          <span className="px-1.5 py-0.2 rounded bg-[#1B2332] border border-[#2D3A52] text-[10.5px] font-mono-num text-[#9EB7E5]">
            {revisions.length} 个修订
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {branchFilter &&
            branchFilter !== effectiveActiveBranch &&
            liveBranches.includes(branchFilter) && (
            <button
              type="button"
              data-testid="project-timeline-switch-branch-btn"
              disabled={busy}
              onClick={() => void onSwitchBranch(branchFilter)}
              className="h-7 px-2.5 rounded-lg bg-[#1E2A3F] hover:bg-[#293955] disabled:opacity-50 border border-[#344B70] text-[11px] font-medium text-[#CBE0FF] inline-flex items-center gap-1 cursor-pointer"
            >
              <GitBranch className="w-3 h-3" />
              <span>切换至 {branchFilter}</span>
            </button>
          )}
          <button
            type="button"
            data-testid="project-prune-toggle-btn"
            disabled={revisions.length === 0}
            onClick={() => setShowPrunePanel((v) => !v)}
            className="h-7 px-2.5 rounded-lg bg-[#1A202D] hover:bg-[#232C3E] disabled:opacity-45 border border-[#2C3548] text-[11px] font-medium text-[#C5D2E8] inline-flex items-center gap-1 cursor-pointer"
          >
            <Trash2 className="w-3 h-3" />
            <span>清理旧历史</span>
          </button>
        </div>
      </div>

      {/* Branch filter pills */}
      <div className="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          data-testid="project-branch-filter-all"
          onClick={() => setBranchFilter('')}
          className={`h-6 px-2.5 rounded-full border text-[10.5px] font-medium transition cursor-pointer ${
            branchFilter === ''
              ? 'bg-[#24324C] border-[#4F8CFF]/60 text-[#DCEBFF]'
              : 'bg-[#0F1218] border-[#252D3D] text-[#8F99AD] hover:text-white hover:border-[#374259]'
          }`}
        >
          全部分支
        </button>
        {allBranches.map((branch) => {
          const active = branchFilter === branch;
          const isCurrent = branch === effectiveActiveBranch;
          const color = getBranchColor(branch);
          return (
            <button
              key={branch}
              type="button"
              data-testid={`project-branch-filter-${branch}`}
              onClick={() => setBranchFilter(branch)}
              className={`h-6 px-2.5 rounded-full border text-[10.5px] font-mono-num inline-flex items-center gap-1.5 transition cursor-pointer ${
                active
                  ? 'bg-[#24324C] border-[#4F8CFF]/65 text-white'
                  : 'bg-[#0F1218] border-[#252D3D] text-[#B8C4DA] hover:text-white hover:border-[#374259]'
              }`}
            >
              <span
                className="w-2 h-2 rounded-full shrink-0"
                style={{ backgroundColor: color }}
              />
              <span>{branch}</span>
              {isCurrent && (
                <span className="text-[9.5px] font-sans text-emerald-300">当前</span>
              )}
            </button>
          );
        })}
      </div>

      {/* Prune Inline Panel */}
      {showPrunePanel && (
        <div
          data-testid="project-prune-panel"
          className="p-3 rounded-xl bg-[#0F1218] border border-amber-400/35 space-y-2 text-[11.5px]"
        >
          <div className="flex items-start justify-between gap-2">
            <div className="space-y-0.5">
              <div className="font-semibold text-amber-100">清理旧修订历史</div>
              <div className="text-[11px] text-[#9EB0CE]">
                各分支 HEAD、所有标签 (Tag) 与正式版 (Release) 修订始终受保护，不会被删除。
              </div>
            </div>
            <button
              type="button"
              aria-label="关闭清理面板"
              onClick={() => setShowPrunePanel(false)}
              className="text-[#8E98AD] hover:text-white cursor-pointer"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
          <div className="flex flex-wrap items-center gap-2.5">
            <label className="inline-flex items-center gap-2 text-[#CBD5E8]">
              <span>每分支保留最近</span>
              <input
                type="number"
                min={1}
                max={999}
                data-testid="project-prune-keep-input"
                value={keepLatestCount}
                onChange={(e) =>
                  setKeepLatestCount(Math.max(1, Number.parseInt(e.target.value, 10) || 1))
                }
                className="w-16 h-7 px-2 rounded-md bg-[#0B0E13] border border-[#2C374C] text-white font-mono-num text-center focus:outline-none focus:border-[#4F8CFF]"
              />
              <span>个修订</span>
            </label>
            <button
              type="button"
              data-testid="project-prune-confirm-btn"
              disabled={busy}
              onClick={() => void handleSubmitPrune()}
              className="h-7 px-3 rounded-md bg-amber-600 hover:bg-amber-500 disabled:opacity-50 text-[11.5px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
            >
              {busy ? <Loader2 className="w-3 h-3 animate-spin" /> : <Trash2 className="w-3 h-3" />}
              <span>执行清理</span>
            </button>
          </div>
        </div>
      )}

      {lastPruneResult && (
        <div
          data-testid="project-prune-result"
          className="px-3 py-2 rounded-lg bg-emerald-500/10 border border-emerald-400/30 text-[11px] text-emerald-100 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono-num"
        >
          <span>
            已清理 {lastPruneResult.deletedRevisionNos.length} 个修订
            {lastPruneResult.deletedRevisionNos.length > 0
              ? ` (${lastPruneResult.deletedRevisionNos.map((n) => `r${n}`).join(', ')})`
              : ''}
          </span>
          <span>跳过受保护 {lastPruneResult.skippedProtected.length} 项</span>
          <span>可回收对象 {lastPruneResult.freedBlobCandidates} 个</span>
        </div>
      )}

      {/* Compare Toolbar */}
      {(compareSelection.length > 0 || diffResult || diffLoading || diffError) && (
        <div
          data-testid="project-compare-toolbar"
          className="px-3 py-2 rounded-lg bg-[#101622] border border-[#2B3D5C] flex flex-wrap items-center justify-between gap-2 text-[11.5px]"
        >
          <div className="flex items-center gap-2 text-[#C8DCFF]">
            <GitCompareArrows className="w-3.5 h-3.5 text-[#6EA8FF] shrink-0" />
            {sortedComparePair ? (
              <span>
                已选择对比：
                <span className="font-mono-num font-semibold text-white ml-1">
                  r{sortedComparePair[0]} ↔ r{sortedComparePair[1]}
                </span>
              </span>
            ) : compareSelection.length === 1 ? (
              <span>
                已勾选 <span className="font-mono-num font-semibold text-white">r{compareSelection[0]}</span>，请再勾选 1 个修订进行对比
              </span>
            ) : (
              <span>版本差异对比结果</span>
            )}
          </div>
          <div className="flex items-center gap-1.5">
            {sortedComparePair && (
              <button
                type="button"
                data-testid="project-compare-run-btn"
                disabled={diffLoading}
                onClick={() => void onCompare(sortedComparePair[0], sortedComparePair[1])}
                className="h-7 px-3 rounded-md bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[11px] font-semibold text-white inline-flex items-center gap-1 cursor-pointer"
              >
                {diffLoading ? (
                  <Loader2 className="w-3 h-3 animate-spin" />
                ) : (
                  <GitCompareArrows className="w-3 h-3" />
                )}
                <span>对比 r{sortedComparePair[0]} ↔ r{sortedComparePair[1]}</span>
              </button>
            )}
            <button
              type="button"
              data-testid="project-compare-clear-btn"
              onClick={() => {
                setCompareSelection([]);
                onClearCompare();
              }}
              className="h-7 px-2.5 rounded-md bg-[#1A2232] hover:bg-[#232D42] border border-[#2E3C56] text-[11px] text-[#B8C4DA] cursor-pointer"
            >
              清除对比
            </button>
          </div>
        </div>
      )}

      {/* Inline Diff Panel */}
      {(diffLoading || diffError || diffResult) && (
        <div
          data-testid="project-diff-panel"
          className="rounded-xl bg-[#0D1118] border border-[#2E4161] p-3.5 space-y-3 text-[11.5px]"
        >
          {diffLoading ? (
            <div className="py-5 flex items-center justify-center gap-2 text-[#9EB7E5]">
              <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
              <span>正在计算修订差异…</span>
            </div>
          ) : diffError ? (
            <div className="p-2.5 rounded-lg bg-rose-500/12 border border-rose-400/35 text-rose-200">
              {diffError}
            </div>
          ) : diffResult ? (
            <>
              <div className="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-[#1E283A]">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-semibold text-white">版本差异</span>
                  <span className="font-mono-num text-[#BBD3FA]">
                    r{diffResult.fromRevisionNo}
                    {diffResult.fromBranch ? ` (${diffResult.fromBranch})` : ''}
                    {diffResult.fromLabel ? ` ${diffResult.fromLabel}` : ''}
                    {' → '}
                    r{diffResult.toRevisionNo}
                    {diffResult.toBranch ? ` (${diffResult.toBranch})` : ''}
                    {diffResult.toLabel ? ` ${diffResult.toLabel}` : ''}
                  </span>
                </div>
                <button
                  type="button"
                  aria-label="关闭差异面板"
                  onClick={onClearCompare}
                  className="text-[#8E98AD] hover:text-white cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>

              {/* Diff Summary Badges */}
              <div className="flex flex-wrap items-center gap-1.5 font-mono-num text-[10.5px]">
                <span className="px-2 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-400/35 text-emerald-200">
                  +新增 {diffResult.addedFiles.length}
                </span>
                <span className="px-2 py-0.5 rounded-full bg-sky-500/15 border border-sky-400/35 text-sky-200">
                  ~修改 {diffResult.modifiedFiles.length}
                </span>
                <span className="px-2 py-0.5 rounded-full bg-rose-500/15 border border-rose-400/35 text-rose-200">
                  -删除 {diffResult.removedFiles.length}
                </span>
                <span className="px-2 py-0.5 rounded-full bg-slate-500/15 border border-slate-400/30 text-slate-300">
                  未变 {diffResult.unchangedCount}
                </span>
                <span
                  className={`px-2 py-0.5 rounded-full border ${
                    diffResult.totalSizeDelta > 0
                      ? 'bg-amber-500/15 border-amber-400/35 text-amber-200'
                      : diffResult.totalSizeDelta < 0
                        ? 'bg-emerald-500/15 border-emerald-400/35 text-emerald-200'
                        : 'bg-slate-500/15 border-slate-400/30 text-slate-300'
                  }`}
                >
                  总体积变化 {formatSignedBytes(diffResult.totalSizeDelta)}
                </span>
              </div>

              {/* File Diffs */}
              <div className="space-y-1.5">
                <div className="text-[11px] font-semibold text-[#A8BAD9]">
                  文件差异 ({totalFileDiffs})
                </div>
                {totalFileDiffs === 0 ? (
                  <div className="py-2 px-3 rounded bg-[#111620] text-[#7D889E] text-[11px]">
                    两个修订的文件内容完全一致。
                  </div>
                ) : (
                  <div className="max-h-[220px] overflow-y-auto space-y-1 pr-0.5">
                    {([
                      { key: 'added' as const, label: '新增', items: diffResult.addedFiles },
                      { key: 'modified' as const, label: '修改', items: diffResult.modifiedFiles },
                      { key: 'removed' as const, label: '删除', items: diffResult.removedFiles },
                    ]).map(({ key, label, items }) => {
                      if (items.length === 0) return null;
                      const limit = effectiveDiffBucketLimits[key];
                      const remaining = items.length - limit;
                      const loadMoreCount = Math.min(DIFF_BUCKET_LOAD_STEP, remaining);
                      return (
                        <div key={key} className="space-y-1">
                          {items.slice(0, limit).map((f) => renderFileDiffRow(f, key))}
                          {remaining > 0 && (
                            <button
                              type="button"
                              data-testid={`diff-bucket-load-more-${key}`}
                              aria-label={`${label}：展开更多 (+${loadMoreCount}) · 剩余 ${remaining} 项`}
                              onClick={() =>
                                setDiffBucketLimitState((prev) => {
                                  const currentLimits =
                                    prev.slug === projectSlug && prev.diff === diffResult
                                      ? prev.limits
                                      : INITIAL_DIFF_BUCKET_LIMITS;
                                  return {
                                    slug: projectSlug,
                                    diff: diffResult,
                                    limits: {
                                      ...currentLimits,
                                      [key]: Math.min(
                                        items.length,
                                        currentLimits[key] + DIFF_BUCKET_LOAD_STEP,
                                      ),
                                    },
                                  };
                                })
                              }
                              className="w-full py-1.5 px-2.5 rounded border border-dashed border-[#334666] bg-[#111824] hover:bg-[#192336] text-[10.5px] font-mono-num text-[#BBD3FA] cursor-pointer"
                            >
                              {label} · 展开更多 (+{loadMoreCount}) · 剩余 {remaining} 项
                            </button>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>

              {/* Reference Diffs */}
              <div className="space-y-1.5">
                <div className="text-[11px] font-semibold text-[#A8BAD9]">
                  关联引用差异 ({diffResult.refDiffs.length})
                </div>
                {diffResult.refDiffs.length === 0 ? (
                  <div className="py-2 px-3 rounded bg-[#111620] text-[#7D889E] text-[11px]">
                    两个修订的关联引用快照无差异。
                  </div>
                ) : (
                  <div className="max-h-[200px] overflow-y-auto space-y-1 pr-0.5">
                    {diffResult.refDiffs.map((item) => renderRefDiffRow(item))}
                  </div>
                )}
              </div>
            </>
          ) : null}
        </div>
      )}

      {/* Branch Rail + Timeline List */}
      {sortedRevisions.length === 0 ? (
        <div className="py-8 text-center text-[12px] text-[#788296] rounded-lg bg-[#0F1218] border border-[#202735]">
          {revisions.length === 0
            ? '当前工程暂无快照修订记录。'
            : `分支 ${branchFilter} 下暂无修订记录。`}
        </div>
      ) : (
        <div className="space-y-1.5">
          {sortedRevisions.map((rev, idx) => {
            const branch = rev.branchName || 'main';
            const color = getBranchColor(branch);
            const laneX = getLaneX(branch);
            const isSelected = (selectedRevisionNo ?? currentRevisionNo) === rev.revisionNo;
            const isHead = rev.revisionNo === currentRevisionNo;
            const isCompared = compareSelection.includes(rev.revisionNo);
            const compareDisabled = !isCompared && compareSelection.length >= 2;
            const { branchNames, tagNames } = getRefsForRevision(rev);
            const changed = changedFilesByRevId.get(rev.id) ?? null;
            const rowForm = inlineForm?.revNo === rev.revisionNo ? inlineForm.mode : null;

            return (
              <div
                key={rev.id}
                data-testid={`project-rev-row-${rev.revisionNo}`}
                className={`relative rounded-xl border transition ${
                  isSelected
                    ? 'bg-[#192233] border-[#4F8CFF]/65'
                    : 'bg-[#0F1218] border-[#222938] hover:border-[#323E56] hover:bg-[#131822]'
                }`}
              >
                <div className="flex items-stretch">
                  {/* Visual Branch Rail */}
                  <div
                    aria-hidden="true"
                    className="relative shrink-0 select-none"
                    style={{ width: `${railWidth}px` }}
                  >
                    {/* Draw continuous faint lane tracks */}
                    {Array.from({ length: laneCount }).map((_, lIdx) => {
                      const x = 9 + lIdx * 14;
                      const bName = allBranches[lIdx];
                      const laneColor = bName ? getBranchColor(bName) : '#334155';
                      return (
                        <div
                          key={lIdx}
                          className="absolute"
                          style={{
                            left: `${x}px`,
                            top: idx === 0 ? '20px' : 0,
                            bottom: idx === sortedRevisions.length - 1 ? 'calc(100% - 20px)' : 0,
                            width: '2px',
                            marginLeft: '-1px',
                            backgroundColor: laneColor,
                            opacity: bName === branch ? 0.55 : 0.14,
                          }}
                        />
                      );
                    })}
                    {/* Commit dot */}
                    <div
                      className="absolute rounded-full border-2"
                      style={{
                        left: `${laneX}px`,
                        top: '15px',
                        width: rev.isRelease ? '12px' : '10px',
                        height: rev.isRelease ? '12px' : '10px',
                        marginLeft: rev.isRelease ? '-6px' : '-5px',
                        backgroundColor: rev.isRelease ? RELEASE_GOLD : color,
                        borderColor: isSelected ? '#FFFFFF' : '#0F1218',
                      }}
                    />
                  </div>

                  {/* Revision Card Content */}
                  <div className="flex-1 min-w-0 py-2.5 pr-3 pl-1 space-y-1.5">
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      {/* Viewing area + ref pills (native buttons, no nested interactive elements) */}
                      <div className="flex-1 min-w-[200px] space-y-1">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => onSelectRevision(rev.revisionNo)}
                            className="inline-flex flex-wrap items-center gap-1.5 text-left cursor-pointer focus:outline-none focus-visible:ring-1 focus-visible:ring-[#4F8CFF] rounded"
                          >
                            <span
                              className="px-1.5 py-0.2 rounded font-mono-num text-[11px] font-semibold border"
                              style={{
                                backgroundColor: `${color}20`,
                                borderColor: `${color}55`,
                                color: '#F1F5F9',
                              }}
                            >
                              r{rev.revisionNo}
                            </span>
                            {isHead && (
                              <span className="px-1.5 py-0.2 rounded bg-emerald-500/15 border border-emerald-400/40 text-[9.5px] font-mono-num font-semibold text-emerald-200">
                                HEAD
                              </span>
                            )}
                            {rev.versionLabel && (
                              <span className="px-1.5 py-0.2 rounded bg-[#232D42] border border-[#3B4C6B] text-[10px] font-mono-num text-[#DDEBFF]">
                                {rev.versionLabel}
                              </span>
                            )}
                            {rev.isRelease && (
                              <span
                                className="px-1.5 py-0.2 rounded bg-amber-500/18 border border-amber-400/45 text-[10px] font-medium text-amber-200 inline-flex items-center gap-0.5"
                              >
                                <Star className="w-2.5 h-2.5 fill-amber-300 text-amber-300" />
                                <span>正式版</span>
                              </span>
                            )}
                          </button>

                          {/* Branch head pills */}
                          {branchNames.map((bName) => {
                            const refRec = refRecordMap.get(`branch:${bName}`);
                            const bColor = getBranchColor(bName);
                            const canDelete =
                              bName !== 'main' &&
                              bName !== effectiveActiveBranch &&
                              !(refRec?.isProtected);
                            return (
                              <span
                                key={`b:${bName}`}
                                className="inline-flex items-center gap-1 px-1.5 py-0.2 rounded border text-[10px] font-mono-num text-white"
                                style={{
                                  backgroundColor: `${bColor}22`,
                                  borderColor: `${bColor}60`,
                                }}
                              >
                                <GitBranch className="w-2.5 h-2.5" style={{ color: bColor }} />
                                <span>{bName}</span>
                                {canDelete && (
                                  <button
                                    type="button"
                                    disabled={busy}
                                    aria-label={`删除分支 ${bName}`}
                                    data-testid={`project-ref-delete-branch-${bName}`}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      void onDeleteRef('branch', bName);
                                    }}
                                    className="ml-0.5 text-white/60 hover:text-rose-300 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
                                  >
                                    <X className="w-2.5 h-2.5" />
                                  </button>
                                )}
                              </span>
                            );
                          })}

                          {/* Tag pills */}
                          {tagNames.map((tName) => {
                            const refRec = refRecordMap.get(`tag:${tName}`);
                            const canDelete = !(refRec?.isProtected);
                            return (
                              <span
                                key={`t:${tName}`}
                                className="inline-flex items-center gap-1 px-1.5 py-0.2 rounded bg-violet-500/18 border border-violet-400/45 text-[10px] font-mono-num text-violet-100"
                              >
                                <Tag className="w-2.5 h-2.5 text-violet-300" />
                                <span>{tName}</span>
                                {canDelete && (
                                  <button
                                    type="button"
                                    disabled={busy}
                                    aria-label={`删除标签 ${tName}`}
                                    data-testid={`project-ref-delete-tag-${tName}`}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      void onDeleteRef('tag', tName);
                                    }}
                                    className="ml-0.5 text-violet-200/70 hover:text-rose-300 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
                                  >
                                    <X className="w-2.5 h-2.5" />
                                  </button>
                                )}
                              </span>
                            );
                          })}
                        </div>

                        <button
                          type="button"
                          onClick={() => onSelectRevision(rev.revisionNo)}
                          className="block w-full text-left space-y-1 cursor-pointer focus:outline-none focus-visible:ring-1 focus-visible:ring-[#4F8CFF] rounded"
                        >
                          <div className="text-[12px] text-[#DCE6F7]">
                            {rev.changelog || <span className="text-[#6F7B91]">无修订备注</span>}
                          </div>

                          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[10.5px] font-mono-num text-[#8593AC]">
                            <span>分支：{branch}</span>
                            {rev.sourceNode && <span>{rev.sourceNode}</span>}
                            <span>{formatRelativeTime(rev.createdAt)}</span>
                            <span>
                              {rev.fileCount} 文件 · {formatBytes(rev.totalBytes)}
                            </span>
                            {changed && (
                              <span className="inline-flex flex-wrap items-center gap-1.5">
                                {changed.added > 0 && (
                                  <span className="text-emerald-300">+{changed.added}</span>
                                )}
                                {changed.modified > 0 && (
                                  <span className="text-sky-300">~{changed.modified}</span>
                                )}
                                {changed.removed > 0 && (
                                  <span className="text-rose-300">-{changed.removed}</span>
                                )}
                                {changed.truncated && (
                                  <span
                                    data-testid={`project-rev-changed-truncated-${rev.revisionNo}`}
                                    className="font-sans text-[10px] text-amber-300/80"
                                  >
                                    {changed.sampleCount > 0
                                      ? `仅展示前 ${changed.sampleCount} 项变更示例`
                                      : '变更明细已截断'}
                                  </span>
                                )}
                              </span>
                            )}
                          </div>
                        </button>
                      </div>

                      {/* Action bar */}
                      <div className="flex flex-wrap items-center gap-1 shrink-0">
                        <label
                          title={
                            compareDisabled
                              ? '最多同时选择 2 个修订进行对比'
                              : `勾选 r${rev.revisionNo} 用于差异对比`
                          }
                          className={`h-6.5 px-1.5 rounded border inline-flex items-center gap-1 text-[10.5px] select-none ${
                            isCompared
                              ? 'bg-[#213557] border-[#4F8CFF]/65 text-[#CFE4FF] cursor-pointer'
                              : compareDisabled
                                ? 'bg-[#12161E] border-[#222938] text-[#5B6577] cursor-not-allowed'
                                : 'bg-[#12161E] border-[#283142] text-[#9AA9C4] hover:text-white cursor-pointer'
                          }`}
                        >
                          <input
                            type="checkbox"
                            data-testid={`project-rev-compare-${rev.revisionNo}`}
                            checked={isCompared}
                            disabled={compareDisabled}
                            onChange={() => handleToggleCompare(rev.revisionNo)}
                            className="w-3 h-3 rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF]"
                          />
                          <span>对比</span>
                        </label>

                        <button
                          type="button"
                          data-testid={`project-rev-release-${rev.revisionNo}`}
                          disabled={busy}
                          title={rev.isRelease ? '取消正式版标记' : '标记为正式版'}
                          onClick={() =>
                            void onUpdateRevision(rev.revisionNo, { isRelease: !rev.isRelease })
                          }
                          className={`h-6.5 w-6.5 rounded border inline-flex items-center justify-center cursor-pointer disabled:opacity-50 ${
                            rev.isRelease
                              ? 'bg-amber-500/20 border-amber-400/50 text-amber-300'
                              : 'bg-[#12161E] border-[#283142] text-[#8E9CB5] hover:text-amber-300 hover:border-amber-400/40'
                          }`}
                        >
                          <Star className={`w-3 h-3 ${rev.isRelease ? 'fill-amber-300' : ''}`} />
                        </button>

                        <button
                          type="button"
                          data-testid={`project-rev-edit-${rev.revisionNo}`}
                          title="编辑版本标签与备注"
                          onClick={() => openInlineForm(rev, 'edit')}
                          className={`h-6.5 w-6.5 rounded border inline-flex items-center justify-center cursor-pointer ${
                            rowForm === 'edit'
                              ? 'bg-[#213557] border-[#4F8CFF]/65 text-white'
                              : 'bg-[#12161E] border-[#283142] text-[#8E9CB5] hover:text-white'
                          }`}
                        >
                          <Pencil className="w-3 h-3" />
                        </button>

                        <button
                          type="button"
                          data-testid={`project-rev-branch-${rev.revisionNo}`}
                          title="从此修订创建分支"
                          onClick={() => openInlineForm(rev, 'branch')}
                          className={`h-6.5 w-6.5 rounded border inline-flex items-center justify-center cursor-pointer ${
                            rowForm === 'branch'
                              ? 'bg-[#213557] border-[#4F8CFF]/65 text-white'
                              : 'bg-[#12161E] border-[#283142] text-[#8E9CB5] hover:text-emerald-300'
                          }`}
                        >
                          <GitBranch className="w-3 h-3" />
                        </button>

                        <button
                          type="button"
                          data-testid={`project-rev-tag-${rev.revisionNo}`}
                          title="添加标签"
                          onClick={() => openInlineForm(rev, 'tag')}
                          className={`h-6.5 w-6.5 rounded border inline-flex items-center justify-center cursor-pointer ${
                            rowForm === 'tag'
                              ? 'bg-[#213557] border-[#4F8CFF]/65 text-white'
                              : 'bg-[#12161E] border-[#283142] text-[#8E9CB5] hover:text-violet-300'
                          }`}
                        >
                          <Tag className="w-3 h-3" />
                        </button>

                        <button
                          type="button"
                          data-testid={`project-rev-rollback-${rev.revisionNo}`}
                          title={`回滚至 r${rev.revisionNo}`}
                          onClick={() => openInlineForm(rev, 'rollback')}
                          className={`h-6.5 w-6.5 rounded border inline-flex items-center justify-center cursor-pointer ${
                            rowForm === 'rollback'
                              ? 'bg-amber-500/20 border-amber-400/55 text-amber-200'
                              : 'bg-[#12161E] border-[#283142] text-[#8E9CB5] hover:text-amber-200'
                          }`}
                        >
                          <RotateCcw className="w-3 h-3" />
                        </button>

                        {!isDockerServer && onRestoreToDisk && (
                          <button
                            type="button"
                            data-testid={`project-rev-restore-disk-${rev.revisionNo}`}
                            title="恢复此修订到本地目录"
                            onClick={() => onRestoreToDisk(rev.revisionNo)}
                            className="h-6.5 px-2 rounded border bg-[#12161E] border-[#283142] hover:border-emerald-400/45 text-[#9FD6B9] hover:text-emerald-200 inline-flex items-center gap-1 text-[10.5px] cursor-pointer"
                          >
                            <Download className="w-3 h-3" />
                            <span>恢复</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Inline Forms */}
                    {rowForm === 'edit' && (
                      <div className="p-2.5 rounded-lg bg-[#0B0E14] border border-[#2D3C57] space-y-2 text-[11px]">
                        <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                          <label className="space-y-0.5 text-[#9BA6BC]">
                            <span>版本标签 (versionLabel)</span>
                            <input
                              type="text"
                              data-testid="project-inline-edit-label"
                              value={editLabel}
                              onChange={(e) => setEditLabel(e.target.value)}
                              placeholder="例如：v1.0-rough"
                              className="w-full h-7 px-2 rounded bg-[#11151E] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                            />
                          </label>
                          <label className="space-y-0.5 text-[#9BA6BC]">
                            <span>修订备注 (changelog)</span>
                            <input
                              type="text"
                              data-testid="project-inline-edit-changelog"
                              value={editChangelog}
                              onChange={(e) => setEditChangelog(e.target.value)}
                              placeholder="说明本次快照的改动"
                              className="w-full h-7 px-2 rounded bg-[#11151E] border border-[#2C374C] text-white focus:outline-none focus:border-[#4F8CFF]"
                            />
                          </label>
                        </div>
                        <div className="flex justify-end gap-1.5">
                          <button
                            type="button"
                            onClick={() => setInlineForm(null)}
                            className="h-6.5 px-2.5 rounded bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            data-testid="project-inline-edit-save-btn"
                            disabled={busy}
                            onClick={() => void handleSubmitEdit(rev.revisionNo)}
                            className="h-6.5 px-2.5 rounded bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
                          >
                            <Check className="w-3 h-3" />
                            <span>保存</span>
                          </button>
                        </div>
                      </div>
                    )}

                    {(rowForm === 'branch' || rowForm === 'tag') && (
                      <div className="p-2.5 rounded-lg bg-[#0B0E14] border border-[#2D3C57] space-y-2 text-[11px]">
                        <div className="flex flex-wrap items-center gap-2">
                          <input
                            type="text"
                            data-testid={
                              rowForm === 'branch'
                                ? 'project-inline-branch-input'
                                : 'project-inline-tag-input'
                            }
                            value={newRefName}
                            onChange={(e) => {
                              setNewRefName(e.target.value);
                              setFormHint(null);
                            }}
                            placeholder={
                              rowForm === 'branch'
                                ? `从 r${rev.revisionNo} 创建分支，如 feat/lighting`
                                : `为 r${rev.revisionNo} 添加标签，如 release-1.0`
                            }
                            className="flex-1 min-w-[200px] h-7 px-2 rounded bg-[#11151E] border border-[#2C374C] text-white font-mono-num focus:outline-none focus:border-[#4F8CFF]"
                          />
                          <label className="inline-flex items-center gap-1 text-[#A8B7D0] cursor-pointer select-none">
                            <input
                              type="checkbox"
                              checked={newRefForce}
                              onChange={(e) => setNewRefForce(e.target.checked)}
                              className="rounded border-[#39455D] bg-[#0C0F14] text-[#4F8CFF]"
                            />
                            <span>强制覆盖同名</span>
                          </label>
                          <button
                            type="button"
                            onClick={() => {
                              setInlineForm(null);
                              setFormHint(null);
                            }}
                            className="h-7 px-2.5 rounded bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            data-testid={
                              rowForm === 'branch'
                                ? 'project-inline-branch-submit-btn'
                                : 'project-inline-tag-submit-btn'
                            }
                            disabled={busy}
                            onClick={() => void handleSubmitCreateRef(rowForm, rev.revisionNo)}
                            className="h-7 px-2.5 rounded bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
                          >
                            <Plus className="w-3 h-3" />
                            <span>{rowForm === 'branch' ? '创建分支' : '添加标签'}</span>
                          </button>
                        </div>
                        {formHint && <div className="text-rose-300 text-[10.5px]">{formHint}</div>}
                      </div>
                    )}

                    {rowForm === 'rollback' && (
                      <div className="p-2.5 rounded-lg bg-amber-500/10 border border-amber-400/35 space-y-2 text-[11px] text-amber-100">
                        <div>
                          确认将当前分支 <span className="font-mono-num font-semibold">{effectiveActiveBranch}</span> 回滚至{' '}
                          <span className="font-mono-num font-semibold">r{rev.revisionNo}</span>？将生成新修订{' '}
                          <span className="font-mono-num font-semibold">r{nextRevNo}</span>，不会破坏现有历史。
                        </div>
                        <div className="flex flex-wrap items-center gap-3">
                          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
                            <input
                              type="checkbox"
                              data-testid="project-inline-rollback-refs-checkbox"
                              checked={rollbackRestoreRefs}
                              onChange={(e) => setRollbackRestoreRefs(e.target.checked)}
                              className="rounded border-amber-400/60 bg-[#0C0F14] text-amber-500"
                            />
                            <span>同时恢复当时的关联引用</span>
                          </label>
                          <input
                            type="text"
                            data-testid="project-inline-rollback-changelog"
                            value={rollbackChangelog}
                            onChange={(e) => setRollbackChangelog(e.target.value)}
                            placeholder={`可选备注，默认：回滚至 r${rev.revisionNo}`}
                            className="flex-1 min-w-[180px] h-7 px-2 rounded bg-[#11151E] border border-[#3B3325] text-white focus:outline-none focus:border-amber-400"
                          />
                        </div>
                        <div className="flex justify-end gap-1.5">
                          <button
                            type="button"
                            onClick={() => setInlineForm(null)}
                            className="h-6.5 px-2.5 rounded bg-[#1B2230] border border-[#2C3649] text-[#B8C4DA] cursor-pointer"
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            data-testid="project-inline-rollback-confirm-btn"
                            disabled={busy}
                            onClick={() => void handleSubmitRollback(rev.revisionNo)}
                            className="h-6.5 px-3 rounded bg-amber-600 hover:bg-amber-500 disabled:opacity-50 text-white font-semibold inline-flex items-center gap-1 cursor-pointer"
                          >
                            <RotateCcw className="w-3 h-3" />
                            <span>确认回滚</span>
                          </button>
                        </div>
                      </div>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

export default ProjectVersionTimeline;
