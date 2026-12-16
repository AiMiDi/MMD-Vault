import { useMemo } from 'react';
import {
  Check,
  CloudOff,
  Copy,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  Lock,
  Plus,
  Star,
  Tag,
  Trash2,
} from 'lucide-react';
import type { AssetRef, GraphCommitNode, RefKind } from '../types/models';
import { formatBytes, formatExactTime, formatRelativeTime } from '../utils/format';

interface BranchGraphProps {
  commits: GraphCommitNode[];
  refs: AssetRef[];
  selectedCommitId: string | null;
  activeVersionId: string | null;
  compareMode: boolean;
  compareSelection: string[];
  v2Enabled: boolean;
  onSelectCommit: (commitId: string) => void;
  onToggleCompareSelection: (commitId: string) => void;
  onCreateBranchFromCommit: (commit: GraphCommitNode) => void;
  onDeleteRef?: (kind: RefKind, name: string) => void;
  onCopyCommitRef?: (commit: GraphCommitNode) => void;
  copiedCommitId?: string | null;
}

const LANE_COLORS = [
  '#4F8CFF', // lane 0: main (sapphire)
  '#34D399', // lane 1: experiment 1 (emerald)
  '#C084FC', // lane 2: experiment 2 (violet)
  '#F5B942', // lane 3: release / alt (amber)
  '#2DD4BF', // lane 4: teal
  '#F472B6', // lane 5: rose
];

function laneColor(lane: number): string {
  return LANE_COLORS[lane % LANE_COLORS.length];
}

export function BranchGraph({
  commits,
  refs,
  selectedCommitId,
  activeVersionId,
  compareMode,
  compareSelection,
  v2Enabled,
  onSelectCommit,
  onToggleCompareSelection,
  onCreateBranchFromCommit,
  onDeleteRef,
  onCopyCommitRef,
  copiedCommitId = null,
}: BranchGraphProps) {
  const mainHeadId = useMemo(
    () =>
      refs.find((r) => r.kind === 'branch' && r.name === 'main')?.targetVersionId ??
      activeVersionId ??
      commits[0]?.id ??
      null,
    [refs, activeVersionId, commits],
  );

  // Compute deterministic lane assignment + incoming/outgoing edge lanes per commit
  const layout = useMemo(() => {
    const branchToLane = new Map<string, number>();
    branchToLane.set('main', 0);
    let nextLane = 1;

    const getLaneForBranch = (branchName: string): number => {
      const key = branchName || 'main';
      if (branchToLane.has(key)) return branchToLane.get(key)!;
      const assigned = Math.min(nextLane, 4);
      nextLane += 1;
      branchToLane.set(key, assigned);
      return assigned;
    };

    const indexById = new Map<string, number>();
    const laneById = new Map<string, number>();

    commits.forEach((c, idx) => {
      indexById.set(c.id, idx);
      // Prefer lane 0 if main branch points here or branchName === 'main'
      const primaryBranch = c.branches.includes('main') ? 'main' : c.branchName || 'main';
      laneById.set(c.id, getLaneForBranch(primaryBranch));
    });

    // Determine which lanes have vertical pass-through bars at each row
    const rows = commits.map((c, idx) => {
      const lane = laneById.get(c.id) ?? 0;
      const parentIndices = c.parents
        .map((pid) => indexById.get(pid))
        .filter((v): v is number => v !== undefined);
      const parentLanes = c.parents
        .map((pid) => laneById.get(pid))
        .filter((v): v is number => v !== undefined);

      // Find children above that connect to this commit
      const incomingFromLanes: number[] = [];
      for (let prev = 0; prev < idx; prev += 1) {
        if (commits[prev].parents.includes(c.id)) {
          const pLane = laneById.get(commits[prev].id) ?? 0;
          if (!incomingFromLanes.includes(pLane)) incomingFromLanes.push(pLane);
        }
      }

      // Active pass-through lanes (any edge spanning strictly across idx)
      const passThroughLanes = new Set<number>();
      for (let top = 0; top < idx; top += 1) {
        const topLane = laneById.get(commits[top].id) ?? 0;
        for (const pid of commits[top].parents) {
          const bottom = indexById.get(pid);
          if (bottom !== undefined && bottom > idx) {
            passThroughLanes.add(topLane);
          }
        }
      }

      const refsOnCommit = refs.filter((r) => r.targetVersionId === c.id);

      return {
        commit: c,
        idx,
        lane,
        hasParentBelow: parentIndices.some((pIdx) => pIdx > idx),
        parentLanes,
        incomingFromLanes,
        passThroughLanes: Array.from(passThroughLanes),
        refsOnCommit,
      };
    });

    const maxLane = Math.max(0, ...rows.map((r) => r.lane));
    return { rows, laneCount: maxLane + 1 };
  }, [commits, refs]);

  const selectedCommit = useMemo(
    () => commits.find((c) => c.id === selectedCommitId) ?? commits[0] ?? null,
    [commits, selectedCommitId],
  );

  const isBrowsingHistory =
    Boolean(selectedCommit) &&
    Boolean(mainHeadId) &&
    selectedCommit!.id !== mainHeadId;

  const railWidth = Math.max(24, layout.laneCount * 16 + 10);

  return (
    <div className="space-y-2.5">
      {/* Read-only Historical Browse Notice + Prominent Branch CTA */}
      {selectedCommit && isBrowsingHistory && (
        <div
          data-testid="historical-readonly-banner"
          className="rounded-xl p-2.5 bg-[#152236] border border-[#4F8CFF]/45 space-y-2"
        >
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <div className="text-[11.5px] font-semibold text-[#9EC3FF] flex items-center gap-1.5">
                <GitCommitHorizontal className="w-3.5 h-3.5 shrink-0" />
                <span>浏览历史版本（只读）· {selectedCommit.versionLabel}</span>
              </div>
              <p className="text-[10.5px] text-[#95A7C4] mt-0.5 leading-snug">
                仅切换界面查看，不会改动本地工作目录，也不会倒退主分支。
              </p>
            </div>
          </div>
          {v2Enabled && (
            <button
              type="button"
              onClick={() => onCreateBranchFromCommit(selectedCommit)}
              className="w-full h-7.5 px-2.5 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-white text-[11.5px] font-semibold flex items-center justify-center gap-1.5 transition cursor-pointer"
            >
              <GitBranch className="w-3.5 h-3.5" />
              <span>从此版本开分支（0 字节新增）</span>
            </button>
          )}
        </div>
      )}

      {/* Commit DAG Rows */}
      <div className="space-y-1.5" role="list" aria-label="版本分支图">
        {layout.rows.map(
          ({
            commit,
            lane,
            hasParentBelow,
            parentLanes,
            incomingFromLanes,
            passThroughLanes,
            refsOnCommit,
          }) => {
            const isSelected = selectedCommit?.id === commit.id;
            const isMainHead = commit.id === mainHeadId;
            const isChecked = compareSelection.includes(commit.id);
            const isMerge = commit.parents.length > 1;
            const isSavePoint = commit.sourceType === 'savepoints';
            const color = laneColor(lane);
            const nodeX = lane * 16 + 12;

            // Merge refs with commit.branches/tags fallback if refs array is empty
            const branchRefs = refsOnCommit.filter((r) => r.kind === 'branch');
            const tagRefs = refsOnCommit.filter((r) => r.kind === 'tag');
            const fallbackBranches =
              branchRefs.length === 0 ? commit.branches : [];
            const fallbackTags = tagRefs.length === 0 ? commit.tags : [];

            return (
              <div
                key={commit.id}
                role="listitem"
                data-testid={`commit-node-${commit.id}`}
                className="flex items-stretch gap-1"
              >
                {/* SVG DAG Rail */}
                <div
                  className="shrink-0 relative select-none"
                  style={{ width: `${railWidth}px` }}
                  aria-hidden="true"
                >
                  <svg
                    className="w-full h-full overflow-visible"
                    viewBox={`0 0 ${railWidth} 100`}
                    preserveAspectRatio="none"
                  >
                    {/* Pass-through vertical lines for other active branches */}
                    {passThroughLanes.map((pLane) => {
                      const px = pLane * 16 + 12;
                      return (
                        <line
                          key={`pt-${pLane}`}
                          x1={px}
                          y1={0}
                          x2={px}
                          y2={100}
                          stroke={laneColor(pLane)}
                          strokeOpacity={0.4}
                          strokeWidth={1.8}
                          vectorEffect="non-scaling-stroke"
                        />
                      );
                    })}

                    {/* Incoming edges from children above */}
                    {incomingFromLanes.map((cLane) => {
                      const cx = cLane * 16 + 12;
                      if (cx === nodeX) {
                        return (
                          <line
                            key={`in-${cLane}`}
                            x1={nodeX}
                            y1={0}
                            x2={nodeX}
                            y2={28}
                            stroke={color}
                            strokeOpacity={0.75}
                            strokeWidth={2}
                            vectorEffect="non-scaling-stroke"
                          />
                        );
                      }
                      return (
                        <path
                          key={`in-${cLane}`}
                          d={`M ${cx} 0 C ${cx} 18, ${nodeX} 12, ${nodeX} 28`}
                          fill="none"
                          stroke={laneColor(cLane)}
                          strokeOpacity={0.75}
                          strokeWidth={1.8}
                          vectorEffect="non-scaling-stroke"
                        />
                      );
                    })}

                    {/* Outgoing edges to parent commits below (supports 2-parent merges!) */}
                    {hasParentBelow &&
                      parentLanes.map((pLane, pIdx) => {
                        const px = pLane * 16 + 12;
                        const edgeStroke = pIdx === 0 ? color : laneColor(pLane);
                        if (px === nodeX) {
                          return (
                            <line
                              key={`out-${pLane}-${pIdx}`}
                              x1={nodeX}
                              y1={28}
                              x2={nodeX}
                              y2={100}
                              stroke={edgeStroke}
                              strokeOpacity={0.75}
                              strokeWidth={2}
                              vectorEffect="non-scaling-stroke"
                            />
                          );
                        }
                        return (
                          <path
                            key={`out-${pLane}-${pIdx}`}
                            d={`M ${nodeX} 28 C ${nodeX} 68, ${px} 56, ${px} 100`}
                            fill="none"
                            stroke={edgeStroke}
                            strokeOpacity={0.8}
                            strokeWidth={1.8}
                            strokeDasharray={pIdx > 0 ? '4 2' : undefined}
                            vectorEffect="non-scaling-stroke"
                          />
                        );
                      })}
                  </svg>

                  {/* Node Circle Overlay (fixed aspect ratio so it never stretches vertically) */}
                  <div
                    className="absolute -translate-x-1/2 -translate-y-1/2 pointer-events-none flex items-center justify-center"
                    style={{ left: `${nodeX}px`, top: '20px' }}
                  >
                    <span
                      className={`block rounded-full transition-transform ${
                        isMerge
                          ? 'w-3.5 h-3.5 border-2 border-[#0F1115] ring-2'
                          : 'w-2.5 h-2.5 ring-4'
                      }`}
                      style={{
                        backgroundColor: commit.isRelease
                          ? '#F5B942'
                          : isSavePoint
                            ? '#2DD4BF'
                            : color,
                        boxShadow: isSelected
                          ? `0 0 0 3px rgba(79, 140, 255, 0.35)`
                          : `0 0 0 3px rgba(15, 17, 21, 0.9)`,
                      }}
                    />
                  </div>
                </div>

                {/* Interactive Commit Card */}
                <div
                  onClick={() => onSelectCommit(commit.id)}
                  className={`flex-1 min-w-0 rounded-xl p-2.5 border transition cursor-pointer ${
                    isSelected
                      ? 'bg-[#1D2535] border-[#4F8CFF]/65 shadow-[0_2px_12px_rgba(0,0,0,0.3)]'
                      : 'bg-[#11141B] border-[#212734] hover:border-[#323B4E] hover:bg-[#171C25]'
                  }`}
                >
                  {/* Top Row: label + refs + timestamp */}
                  <div className="flex items-start justify-between gap-1.5">
                    <div className="flex items-center gap-1 flex-wrap min-w-0">
                      {(compareMode || isChecked) && (
                        <input
                          type="checkbox"
                          checked={isChecked}
                          onClick={(e) => e.stopPropagation()}
                          onChange={() => onToggleCompareSelection(commit.id)}
                          className="w-3.5 h-3.5 accent-[#4F8CFF] rounded cursor-pointer"
                        />
                      )}
                      <span className="font-mono-num text-[12.5px] font-semibold text-[#F1F4FA]">
                        {commit.versionLabel}
                      </span>

                      {isMainHead && (
                        <span className="px-1.5 py-0.2 rounded bg-[#4F8CFF]/20 text-[#8CB8FF] text-[9.5px] font-semibold">
                          主线 HEAD
                        </span>
                      )}

                      {isMerge && (
                        <span
                          title={`双父合并提交 (${commit.parents.length} 个父节点)`}
                          className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-purple-500/20 border border-purple-400/35 text-purple-200 text-[9.5px] font-medium"
                        >
                          <GitMerge className="w-2.5 h-2.5" />
                          <span>合并</span>
                        </span>
                      )}

                      {commit.isRelease && (
                        <span className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-[#F5B942]/18 border border-[#F5B942]/40 text-[#FFD57A] text-[9.5px] font-semibold">
                          <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
                          <span>正式版</span>
                        </span>
                      )}

                      {isSavePoint && (
                        <span className="px-1.5 py-0.2 rounded bg-teal-500/18 border border-teal-400/35 text-teal-300 text-[9.5px] font-medium">
                          SavePoints
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      <span
                        className="text-[10px] text-[#7D879B] mt-0.5"
                        title={formatExactTime(commit.createdAt)}
                      >
                        {formatRelativeTime(commit.createdAt)}
                      </span>
                      {onCopyCommitRef && (
                        <button
                          type="button"
                          data-testid={`commit-copy-ref-${commit.id}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            onCopyCommitRef(commit);
                          }}
                          title="复制该版本 AI 引用"
                          aria-label={`复制版本 ${commit.versionLabel} AI 引用`}
                          className={`p-1 rounded transition cursor-pointer ${
                            copiedCommitId === commit.id
                              ? 'bg-emerald-500/20 text-emerald-300'
                              : 'hover:bg-[#232D42] text-[#7D889E] hover:text-[#CFE0FF]'
                          }`}
                        >
                          {copiedCommitId === commit.id ? (
                            <Check className="w-3 h-3" />
                          ) : (
                            <Copy className="w-3 h-3" />
                          )}
                        </button>
                      )}
                    </div>
                  </div>

                  {/* Branch & Tag Pointer Pins */}
                  {(branchRefs.length > 0 ||
                    tagRefs.length > 0 ||
                    fallbackBranches.length > 0 ||
                    fallbackTags.length > 0) && (
                    <div className="flex flex-wrap items-center gap-1 mt-1.5">
                      {branchRefs.map((ref) => (
                        <span
                          key={`br-${ref.name}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-[#182438] border border-[#324D7A] text-[#9CC2FF] text-[10px] font-mono-num"
                        >
                          <GitBranch className="w-2.5 h-2.5 shrink-0" />
                          <span className="truncate max-w-[120px]">{ref.name}</span>
                          {v2Enabled &&
                            onDeleteRef &&
                            !ref.isProtected &&
                            ref.name !== 'main' && (
                              <button
                                type="button"
                                title={`仅删除分支指针 ${ref.name}（保留提交与标签）`}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  onDeleteRef('branch', ref.name);
                                }}
                                className="hover:text-rose-300 transition cursor-pointer ml-0.5"
                              >
                                <Trash2 className="w-2.5 h-2.5" />
                              </button>
                            )}
                        </span>
                      ))}

                      {fallbackBranches.map((bName) => (
                        <span
                          key={`fbr-${bName}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-[#182438] border border-[#324D7A] text-[#9CC2FF] text-[10px] font-mono-num"
                        >
                          <GitBranch className="w-2.5 h-2.5 shrink-0" />
                          <span>{bName}</span>
                        </span>
                      ))}

                      {tagRefs.map((ref) => (
                        <span
                          key={`tg-${ref.name}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-amber-500/12 border border-amber-400/35 text-amber-200 text-[10px] font-mono-num"
                        >
                          {ref.isProtected ? (
                            <Lock className="w-2.5 h-2.5 shrink-0 text-amber-300" />
                          ) : (
                            <Tag className="w-2.5 h-2.5 shrink-0" />
                          )}
                          <span className="truncate max-w-[110px]">{ref.name}</span>
                        </span>
                      ))}

                      {fallbackTags.map((tName) => (
                        <span
                          key={`ftg-${tName}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-amber-500/12 border border-amber-400/35 text-amber-200 text-[10px] font-mono-num"
                        >
                          <Tag className="w-2.5 h-2.5 shrink-0" />
                          <span>{tName}</span>
                        </span>
                      ))}
                    </div>
                  )}

                  {/* Changelog Message */}
                  <p className="text-[11.5px] text-[#C6CFEA] mt-1 leading-snug line-clamp-2">
                    {commit.message || '（无版本备注）'}
                  </p>

                  {/* Footer: file count + stored size + offline availability + quick branch button */}
                  <div className="mt-1.5 flex items-center justify-between gap-2 text-[10px] font-mono-num text-[#778196]">
                    <span className="truncate">
                      {commit.fileCount} 文件 · 实占 {formatBytes(commit.totalStoredSize)}
                    </span>

                    <div className="flex items-center gap-1.5 shrink-0">
                      {commit.availability === 'source_offline' && (
                        <span
                          title="源工作目录离线，但仓库已归档，仍可直接下载此版本"
                          className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-sky-500/12 border border-sky-400/30 text-sky-300 text-[9.5px]"
                        >
                          <CloudOff className="w-2.5 h-2.5" />
                          <span>源离线·可下</span>
                        </span>
                      )}

                      {v2Enabled && isSelected && (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onCreateBranchFromCommit(commit);
                          }}
                          title="从该历史节点创建新分支或标签（不改动工作区）"
                          className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-[#21304A] hover:bg-[#2B3F61] text-[#9AC0FF] text-[10px] font-sans font-medium transition cursor-pointer"
                        >
                          <Plus className="w-2.5 h-2.5" />
                          <span>开分支</span>
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </div>
            );
          },
        )}
      </div>
    </div>
  );
}
