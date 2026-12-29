import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  Check,
  CloudDownload,
  CloudOff,
  Copy,
  GitBranch,
  GitCommitHorizontal,
  GitMerge,
  Loader2,
  Lock,
  Plus,
  Star,
  Tag,
  Trash2,
} from 'lucide-react';
import type {
  AssetRef,
  BranchCompositionSummary,
  BranchDriftStatus,
  DependentBranchSummary,
  GraphCommitNode,
  RefKind,
} from '../types/models';
import { driftStatusMeta } from '../utils/branchDrift';
import { formatBytes, formatExactTime, formatRelativeTime } from '../utils/format';

interface BranchGraphProps {
  commits: GraphCommitNode[];
  refs: AssetRef[];
  branchCompositions?: BranchCompositionSummary[];
  dependentBranches?: DependentBranchSummary[];
  selectedCommitId: string | null;
  activeVersionId: string | null;
  compareMode: boolean;
  compareSelection: string[];
  v2Enabled: boolean;
  defaultShowShadows?: boolean;
  spacious?: boolean;
  onSelectCommit: (commitId: string) => void;
  onToggleCompareSelection: (commitId: string) => void;
  onCreateBranchFromCommit: (commit: GraphCommitNode) => void;
  onDeleteRef?: (kind: RefKind, name: string) => void;
  onCopyCommitRef?: (commit: GraphCommitNode) => void;
  onJumpToShadowAsset?: (shadow: DependentBranchSummary) => void;
  onHydrateCommit?: (commitId: string) => void;
  hydratingCommitId?: string | null;
  copiedCommitId?: string | null;
}

const BRANCH_PALETTE = [
  '#5B9BFF', // main: vivid sapphire
  '#34D399', // branch 1: emerald
  '#C084FC', // branch 2: luminous violet
  '#FB923C', // branch 3: tangerine (distinct from release gold)
  '#22D3EE', // branch 4: cyan
  '#F472B6', // branch 5: rose
  '#A3E635', // branch 6: lime
];

const PANEL_BG = '#14171D';
const RELEASE_GOLD = '#F5B942';
const SAVEPOINT_TEAL = '#2DD4BF';
const NODE_Y_OFFSET = 20;
const FALLBACK_ROW_HEIGHT = 96;
const FALLBACK_ROW_GAP = 8;

interface DagEdge {
  id: string;
  childIdx: number;
  parentIdx: number;
  childId: string;
  parentId: string;
  childLane: number;
  parentLane: number;
  railLane: number;
  curveAt: 'none' | 'top' | 'bottom';
  color: string;
  isMergeEdge: boolean;
}

interface DagRow {
  commit: GraphCommitNode;
  idx: number;
  lane: number;
  color: string;
  primaryBranch: string;
  refsOnCommit: AssetRef[];
  hasMissingParent: boolean;
}

interface BranchLegendItem {
  name: string;
  color: string;
  headCommitId: string;
  isMain: boolean;
}

interface RowMetric {
  top: number;
  height: number;
}

/**
 * Build a clean, deterministic, non-overlapping DAG layout:
 * - Lane 0 is strictly reserved for the primary spine (`main` first-parent lineage,
 *   or `commits[0]`'s first-parent lineage when filtered to a non-main branch).
 * - Other branches are dynamically assigned to active lanes with interval reservation
 *   so concurrent branches never collide and finished lanes are recycled cleanly.
 * - Every edge routes in a single continuous SVG coordinate space with C1-smooth curves.
 */
function buildDagLayout(
  commits: GraphCommitNode[],
  refs: AssetRef[],
  mainHeadId: string | null,
) {
  const indexById = new Map<string, number>();
  commits.forEach((c, idx) => indexById.set(c.id, idx));

  const refsByCommit = new Map<string, AssetRef[]>();
  for (const r of refs) {
    const list = refsByCommit.get(r.targetVersionId) ?? [];
    list.push(r);
    refsByCommit.set(r.targetVersionId, list);
  }

  // 1. Identify primary spine (lane 0)
  const mainLineage = new Set<string>();
  const spineStartId =
    (mainHeadId && indexById.has(mainHeadId) ? mainHeadId : null) ??
    commits.find((c) => c.branches.includes('main') || c.branchName === 'main')?.id ??
    commits[0]?.id ??
    null;

  if (spineStartId) {
    let cursor: string | undefined = spineStartId;
    const guard = new Set<string>();
    while (cursor && !guard.has(cursor)) {
      guard.add(cursor);
      const idx = indexById.get(cursor);
      if (idx === undefined) break;
      mainLineage.add(cursor);
      const nextParent = commits[idx].parents.find((pid) => {
        const pIdx = indexById.get(pid);
        return pIdx !== undefined && pIdx > idx;
      });
      cursor = nextParent;
    }
  }

  // 2. Deterministic branch -> color registry
  const branchColorMap = new Map<string, string>();
  branchColorMap.set('main', BRANCH_PALETTE[0]);
  let colorCursor = 1;

  const getColorForBranch = (branchName: string, laneHint: number): string => {
    const key = branchName || 'main';
    const existing = branchColorMap.get(key);
    if (existing) return existing;
    if (laneHint === 0) {
      branchColorMap.set(key, BRANCH_PALETTE[0]);
      return BRANCH_PALETTE[0];
    }
    const color = BRANCH_PALETTE[1 + ((colorCursor - 1) % (BRANCH_PALETTE.length - 1))];
    colorCursor += 1;
    branchColorMap.set(key, color);
    return color;
  };

  // 3. Active-lane allocation (top-to-bottom sweep)
  // laneExpected[k] = commitId currently traveling down lane k (or null if free)
  // laneBusyUntil[k] = max row index (exclusive of convergence row) for which lane k is reserved
  const laneExpected: Array<string | null> = [null];
  const laneBusyUntil: number[] = [-1];
  const laneByIdx: number[] = new Array(commits.length).fill(0);
  const edgeRailOverride = new Map<string, number>();

  const allocateFreeLane = (currentIdx: number): number => {
    for (let k = 1; k < laneExpected.length; k += 1) {
      if (laneExpected[k] === null && laneBusyUntil[k] < currentIdx) {
        return k;
      }
    }
    const next = laneExpected.length;
    laneExpected.push(null);
    laneBusyUntil.push(-1);
    return next;
  };

  commits.forEach((c, idx) => {
    let lane = 0;

    if (mainLineage.has(c.id)) {
      lane = 0;
    } else {
      // Check if an active lane is already expecting this commit
      const matchingLane = laneExpected.findIndex((target, k) => k >= 1 && target === c.id);
      if (matchingLane >= 1) {
        lane = matchingLane;
      } else {
        lane = allocateFreeLane(idx);
      }
    }

    laneByIdx[idx] = lane;

    // Release every lane that was converging onto this commit
    for (let k = 0; k < laneExpected.length; k += 1) {
      if (laneExpected[k] === c.id) {
        laneExpected[k] = null;
      }
    }

    // Reserve lanes for outgoing parent edges below this row
    const downwardParents = c.parents
      .map((pid, pOrder) => ({ pid, pIdx: indexById.get(pid), pOrder }))
      .filter((item): item is { pid: string; pIdx: number; pOrder: number } =>
        item.pIdx !== undefined && item.pIdx > idx,
      );

    downwardParents.forEach(({ pid, pIdx }, pos) => {
      const parentIsMain = mainLineage.has(pid);

      if (parentIsMain) {
        if (lane === 0) {
          laneExpected[0] = pid;
        } else {
          // Branch commit converging back to lane 0: keep its rail on `lane` until just before pIdx
          laneBusyUntil[lane] = Math.max(laneBusyUntil[lane], pIdx - 1);
          edgeRailOverride.set(`${c.id}->${pid}`, lane);
        }
        return;
      }

      // Parent is non-main: check if another lane already claimed it
      const existingOwner = laneExpected.findIndex((target, k) => k >= 1 && target === pid);
      if (existingOwner >= 1) {
        // Keep current lane busy through intermediate rows if branching off an existing lane
        if (lane !== existingOwner) {
          laneBusyUntil[lane] = Math.max(laneBusyUntil[lane], pIdx - 1);
          edgeRailOverride.set(`${c.id}->${pid}`, lane > existingOwner ? lane : existingOwner);
        }
        return;
      }

      // First parent of a non-main commit stays in the same lane (straight vertical rail)
      if (pos === 0 && lane >= 1) {
        laneExpected[lane] = pid;
        laneBusyUntil[lane] = Math.max(laneBusyUntil[lane], pIdx - 1);
      } else {
        // Merge parent (or branch from main) allocates a dedicated lane right now
        const newLane = allocateFreeLane(idx);
        laneExpected[newLane] = pid;
        laneBusyUntil[newLane] = Math.max(laneBusyUntil[newLane], pIdx - 1);
        edgeRailOverride.set(`${c.id}->${pid}`, newLane);
      }
    });
  });

  // 4. Build rows with resolved colors
  const rows: DagRow[] = commits.map((c, idx) => {
    const lane = laneByIdx[idx];
    const refsOnCommit = refsByCommit.get(c.id) ?? [];
    const branchRef = refsOnCommit.find((r) => r.kind === 'branch');
    const primaryBranch =
      c.branches.includes('main') || branchRef?.name === 'main'
        ? 'main'
        : branchRef?.name || c.branches[0] || c.branchName || 'main';
    const color = getColorForBranch(primaryBranch, lane);
    const hasMissingParent =
      c.parents.length > 0 && c.parents.every((pid) => !indexById.has(pid));

    return {
      commit: c,
      idx,
      lane,
      color,
      primaryBranch,
      refsOnCommit,
      hasMissingParent,
    };
  });

  // 5. Build continuous SVG edges
  const edges: DagEdge[] = [];
  rows.forEach((row) => {
    row.commit.parents.forEach((pid, pOrder) => {
      const parentIdx = indexById.get(pid);
      if (parentIdx === undefined) return;
      const parentRow = rows[parentIdx];
      const childLane = row.lane;
      const parentLane = parentRow.lane;
      const isMergeEdge = row.commit.parents.length > 1 && pOrder > 0;

      let railLane = childLane;
      let curveAt: 'none' | 'top' | 'bottom' = 'none';
      let edgeColor = row.color;

      if (childLane === parentLane) {
        railLane = childLane;
        curveAt = 'none';
        edgeColor = row.color;
      } else if (childLane > parentLane) {
        // Branch diverging from parent below -> drop along child's lane, curve smoothly into parent at bottom
        railLane = edgeRailOverride.get(`${row.commit.id}->${pid}`) ?? childLane;
        curveAt = 'bottom';
        edgeColor = row.color;
      } else {
        // Merge (or parent on outer lane) -> curve out at top into parent's lane, drop straight to parent
        railLane = edgeRailOverride.get(`${row.commit.id}->${pid}`) ?? parentLane;
        curveAt = 'top';
        edgeColor = parentRow.color;
      }

      edges.push({
        id: `${row.commit.id}__${pid}__${pOrder}`,
        childIdx: row.idx,
        parentIdx,
        childId: row.commit.id,
        parentId: pid,
        childLane,
        parentLane,
        railLane,
        curveAt,
        color: edgeColor,
        isMergeEdge,
      });
    });
  });

  // 6. Build branch legend (ordered: main first, then visible branch refs / commit branch heads)
  const legendMap = new Map<string, BranchLegendItem>();
  for (const r of refs) {
    if (r.kind !== 'branch') continue;
    const targetIdx = indexById.get(r.targetVersionId);
    if (targetIdx === undefined) continue;
    const lane = laneByIdx[targetIdx];
    legendMap.set(r.name, {
      name: r.name,
      color: getColorForBranch(r.name, lane),
      headCommitId: r.targetVersionId,
      isMain: r.name === 'main',
    });
  }
  for (const row of rows) {
    const bName = row.primaryBranch;
    if (!legendMap.has(bName)) {
      legendMap.set(bName, {
        name: bName,
        color: row.color,
        headCommitId: row.commit.id,
        isMain: bName === 'main',
      });
    }
  }
  const branchLegend = Array.from(legendMap.values()).sort((a, b) => {
    if (a.isMain) return -1;
    if (b.isMain) return 1;
    return 0;
  });

  const maxLane = Math.max(0, ...laneByIdx, ...edges.map((e) => e.railLane));
  return {
    rows,
    edges,
    branchLegend,
    branchColorMap,
    laneCount: maxLane + 1,
  };
}

/**
 * Generate a smooth, non-crossing SVG path for a DAG edge between exact pixel coordinates.
 */
function buildEdgePath(
  childX: number,
  childY: number,
  parentX: number,
  parentY: number,
  curveAt: 'none' | 'top' | 'bottom',
): string {
  if (curveAt === 'none' || Math.abs(childX - parentX) < 0.5) {
    return `M ${childX} ${childY} L ${parentX} ${parentY}`;
  }

  const dy = parentY - childY;
  if (dy <= 0) {
    // Safety fallback for non-topological ordering
    const midY = (childY + parentY) / 2;
    return `M ${childX} ${childY} C ${childX} ${midY}, ${parentX} ${midY}, ${parentX} ${parentY}`;
  }

  // Constant curve height ensures parallel outer lanes fan out without ever crossing inner lanes
  const turnH = Math.min(dy, 36);
  const ctrl = turnH * 0.56;

  if (curveAt === 'bottom') {
    const yTurn = parentY - turnH;
    const seg1 = yTurn > childY + 0.5 ? `L ${childX} ${yTurn} ` : '';
    return `M ${childX} ${childY} ${seg1}C ${childX} ${yTurn + ctrl}, ${parentX} ${parentY - ctrl}, ${parentX} ${parentY}`;
  }

  // curveAt === 'top'
  const yTurn = childY + turnH;
  const seg2 = parentY > yTurn + 0.5 ? ` L ${parentX} ${parentY}` : '';
  return `M ${childX} ${childY} C ${childX} ${childY + ctrl}, ${parentX} ${yTurn - ctrl}, ${parentX} ${yTurn}${seg2}`;
}

interface InlineShadowBadgeItem {
  key: string;
  label: string;
  driftStatus: BranchDriftStatus;
  tooltip: string;
  targetCommitId?: string | null;
  dependent?: DependentBranchSummary;
}

export function BranchGraph({
  commits,
  refs,
  branchCompositions = [],
  dependentBranches = [],
  selectedCommitId,
  activeVersionId,
  compareMode,
  compareSelection,
  v2Enabled,
  defaultShowShadows = false,
  spacious = false,
  onSelectCommit,
  onToggleCompareSelection,
  onCreateBranchFromCommit,
  onDeleteRef,
  onCopyCommitRef,
  onJumpToShadowAsset,
  onHydrateCommit,
  hydratingCommitId = null,
  copiedCommitId = null,
}: BranchGraphProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const rowRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const [metrics, setMetrics] = useState<RowMetric[]>([]);
  const [listHeight, setListHeight] = useState<number>(0);
  const [hoveredCommitId, setHoveredCommitId] = useState<string | null>(null);
  const [showShadows, setShowShadows] = useState<boolean>(defaultShowShadows);

  const shadowCompositions = useMemo(
    () => branchCompositions.filter((c) => c.branchRole === 'export_shadow'),
    [branchCompositions],
  );

  const shadowBranchNames = useMemo(
    () => new Set(shadowCompositions.map((c) => c.branchName)),
    [shadowCompositions],
  );

  const crossAssetShadowDependents = useMemo(() => {
    const localCompIds = new Set(shadowCompositions.map((c) => c.id));
    return dependentBranches.filter(
      (d) => d.branchRole === 'export_shadow' && !localCompIds.has(d.compositionId),
    );
  }, [dependentBranches, shadowCompositions]);

  const shadowCount = shadowCompositions.length + crossAssetShadowDependents.length;

  // Separate source tree commits from same-asset export_shadow commits when collapsed
  const { visibleCommits, visibleRefs, hasCollapsibleShadows } = useMemo(() => {
    if (shadowBranchNames.size === 0) {
      return { visibleCommits: commits, visibleRefs: refs, hasCollapsibleShadows: false };
    }
    const refBranchesByCommit = new Map<string, string[]>();
    for (const r of refs) {
      if (r.kind !== 'branch') continue;
      const list = refBranchesByCommit.get(r.targetVersionId) ?? [];
      list.push(r.name);
      refBranchesByCommit.set(r.targetVersionId, list);
    }

    const sourceOnlyCommits = commits.filter((c) => {
      const refBranches = refBranchesByCommit.get(c.id) ?? [];
      const hasNonShadowPin =
        refBranches.some((name) => !shadowBranchNames.has(name)) ||
        c.branches.some((name) => !shadowBranchNames.has(name));
      if (hasNonShadowPin) return true;
      return !shadowBranchNames.has(c.branchName);
    });

    const canCollapse = sourceOnlyCommits.length > 0 && sourceOnlyCommits.length < commits.length;
    if (showShadows || !canCollapse) {
      return { visibleCommits: commits, visibleRefs: refs, hasCollapsibleShadows: canCollapse };
    }

    const filteredRefs = refs.filter(
      (r) => !(r.kind === 'branch' && shadowBranchNames.has(r.name)),
    );
    return {
      visibleCommits: sourceOnlyCommits,
      visibleRefs: filteredRefs,
      hasCollapsibleShadows: canCollapse,
    };
  }, [commits, refs, shadowBranchNames, showShadows]);

  const inlineShadowsByCommit = useMemo(() => {
    const map = new Map<string, InlineShadowBadgeItem[]>();
    if (shadowCount === 0) return map;
    const visibleIdSet = new Set(visibleCommits.map((c) => c.id));

    const findFallbackSourceCommitId = (sourceBranchName: string): string | null => {
      const ref = refs.find((r) => r.kind === 'branch' && r.name === sourceBranchName);
      if (ref && visibleIdSet.has(ref.targetVersionId)) return ref.targetVersionId;
      const head = visibleCommits.find(
        (c) => c.branches.includes(sourceBranchName) || c.branchName === sourceBranchName,
      );
      return head?.id ?? visibleCommits[0]?.id ?? null;
    };

    const pushItem = (commitId: string | null, item: InlineShadowBadgeItem) => {
      if (!commitId) return;
      const list = map.get(commitId) ?? [];
      list.push(item);
      map.set(commitId, list);
    };

    // Only collapse local shadows into inline badges when shadow rails are hidden
    if (!showShadows) {
      for (const comp of shadowCompositions) {
        const targetId =
          (comp.lastSyncedBaseCommitId && visibleIdSet.has(comp.lastSyncedBaseCommitId)
            ? comp.lastSyncedBaseCommitId
            : null) ??
          (comp.baseHeadCommitId && visibleIdSet.has(comp.baseHeadCommitId)
            ? comp.baseHeadCommitId
            : null) ??
          findFallbackSourceCommitId(comp.baseBranchName);
        const driftMeta = driftStatusMeta(comp.driftStatus, 'export_shadow');
        pushItem(targetId, {
          key: `local-${comp.id}`,
          label: comp.branchName,
          driftStatus: comp.driftStatus,
          tooltip: `PMX 导出影子: ${comp.branchName} · ${driftMeta.label}（点击展开影子分支）`,
          targetCommitId: comp.branchHeadCommitId,
        });
      }
    }

    // Cross-asset PMX export shadows are always attached to their source commit/HEAD
    for (const dep of crossAssetShadowDependents) {
      const targetId =
        (dep.lastSyncedBaseCommitId && visibleIdSet.has(dep.lastSyncedBaseCommitId)
          ? dep.lastSyncedBaseCommitId
          : null) ?? findFallbackSourceCommitId(dep.baseBranchName);
      const driftMeta = driftStatusMeta(dep.driftStatus, 'export_shadow');
      const displayLabel = dep.assetName ? `${dep.assetName} · ${dep.branchName}` : dep.branchName;
      pushItem(targetId, {
        key: `dep-${dep.compositionId}`,
        label: displayLabel,
        driftStatus: dep.driftStatus,
        tooltip: `关联 PMX 导出影子: ${displayLabel} · ${driftMeta.label}`,
        dependent: dep,
      });
    }

    return map;
  }, [
    shadowCount,
    shadowCompositions,
    crossAssetShadowDependents,
    visibleCommits,
    refs,
    showShadows,
  ]);

  const mainHeadId = useMemo(
    () =>
      visibleRefs.find((r) => r.kind === 'branch' && r.name === 'main')?.targetVersionId ??
      activeVersionId ??
      visibleCommits[0]?.id ??
      null,
    [visibleRefs, activeVersionId, visibleCommits],
  );

  const layout = useMemo(
    () => buildDagLayout(visibleCommits, visibleRefs, mainHeadId),
    [visibleCommits, visibleRefs, mainHeadId],
  );

  const selectedCommit = useMemo(
    () =>
      visibleCommits.find((c) => c.id === selectedCommitId) ??
      commits.find((c) => c.id === selectedCommitId) ??
      visibleCommits[0] ??
      null,
    [visibleCommits, commits, selectedCommitId],
  );

  const isBrowsingHistory =
    Boolean(selectedCommit) &&
    Boolean(mainHeadId) &&
    selectedCommit!.id !== mainHeadId;

  // Compact lane pitch that adapts gracefully when many branches are open
  const laneGap = spacious
    ? layout.laneCount <= 5
      ? 20
      : layout.laneCount <= 8
        ? 16
        : 13
    : layout.laneCount <= 4
      ? 16
      : layout.laneCount <= 6
        ? 13
        : 11;
  const railPadLeft = spacious ? 14 : 11;
  const railPadRight = spacious ? 14 : 10;
  const railWidth = Math.max(spacious ? 34 : 26, railPadLeft + (layout.laneCount - 1) * laneGap + railPadRight);
  const laneToX = (lane: number) => railPadLeft + lane * laneGap;

  // Measure actual DOM row positions so the unified SVG aligns with cards to the exact pixel
  useLayoutEffect(() => {
    const container = listRef.current;
    if (!container) return;

    const measure = () => {
      const nextMetrics: RowMetric[] = layout.rows.map((row, idx) => {
        const el = rowRefs.current.get(row.commit.id);
        if (el && el.offsetHeight > 0) {
          return { top: el.offsetTop, height: el.offsetHeight };
        }
        return {
          top: idx * (FALLBACK_ROW_HEIGHT + FALLBACK_ROW_GAP),
          height: FALLBACK_ROW_HEIGHT,
        };
      });

      const lastMetric = nextMetrics[nextMetrics.length - 1];
      const rowsTotalHeight = lastMetric ? lastMetric.top + lastMetric.height : 0;
      const measuredTotal =
        rowsTotalHeight > 0
          ? rowsTotalHeight
          : container.scrollHeight > 0
            ? container.scrollHeight
            : 0;

      setMetrics((prev) => {
        if (
          prev.length === nextMetrics.length &&
          prev.every(
            (m, i) => m.top === nextMetrics[i].top && m.height === nextMetrics[i].height,
          )
        ) {
          return prev;
        }
        return nextMetrics;
      });
      setListHeight((prev) => (prev === measuredTotal ? prev : measuredTotal));
    };

    measure();

    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(measure);
    ro.observe(container);
    layout.rows.forEach((row) => {
      const el = rowRefs.current.get(row.commit.id);
      if (el) ro.observe(el);
    });
    return () => ro.disconnect();
  }, [layout.rows, compareMode, selectedCommit?.id, spacious]);

  const getRowMetric = (idx: number): RowMetric =>
    metrics[idx] ?? {
      top: idx * (FALLBACK_ROW_HEIGHT + FALLBACK_ROW_GAP),
      height: FALLBACK_ROW_HEIGHT,
    };

  const getNodeY = (idx: number): number => getRowMetric(idx).top + NODE_Y_OFFSET;

  const svgHeight =
    listHeight > 0
      ? listHeight
      : layout.rows.length > 0
        ? getRowMetric(layout.rows.length - 1).top + getRowMetric(layout.rows.length - 1).height
        : 0;

  const focusCommitId = hoveredCommitId ?? selectedCommit?.id ?? null;

  const compositionByBranch = useMemo(() => {
    const map = new Map<string, BranchCompositionSummary>();
    for (const c of branchCompositions) {
      map.set(c.branchName, c);
    }
    return map;
  }, [branchCompositions]);

  const driftDotColor = (status: BranchDriftStatus): string => {
    switch (status) {
      case 'conflict':
        return '#F43F5E';
      case 'needs_desktop_rebuild':
        return '#22D3EE';
      case 'base_updated':
      case 'part_updated':
      case 'both_updated':
        return '#F59E0B';
      case 'upstream_missing':
        return '#94A3B8';
      default:
        return '#34D399';
    }
  };

  const resolveBranchColor = (branchName: string, fallbackColor: string): string =>
    layout.branchColorMap.get(branchName) ?? fallbackColor;

  const handleJumpToBranch = (headCommitId: string) => {
    onSelectCommit(headCommitId);
    const rowEl = rowRefs.current.get(headCommitId);
    rowEl?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' });
  };

  // Sort edges: regular edges first, focused (selected/hovered) edges on top
  const { regularEdges, activeEdges } = useMemo(() => {
    const regular: DagEdge[] = [];
    const active: DagEdge[] = [];
    for (const edge of layout.edges) {
      if (focusCommitId && (edge.childId === focusCommitId || edge.parentId === focusCommitId)) {
        active.push(edge);
      } else {
        regular.push(edge);
      }
    }
    return { regularEdges: regular, activeEdges: active };
  }, [layout.edges, focusCommitId]);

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

      {/* Shadow Branch Visibility Toggle (Source Tree Focus by Default) */}
      {shadowCount > 0 && (
        <div className="flex items-center justify-between gap-2 pb-0.5">
          <span className="text-[10.5px] text-[#8E9AB0]">
            {showShadows && hasCollapsibleShadows
              ? '已展开源工程与 PMX 导出影子分支'
              : '默认聚焦 BL/MD 源工程树'}
          </span>
          <button
            type="button"
            data-testid="toggle-shadow-branches"
            onClick={() => setShowShadows((prev) => !prev)}
            className={`h-6 px-2 rounded-md border text-[10.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer ${
              showShadows
                ? 'bg-violet-500/20 border-violet-400/50 text-violet-200'
                : 'bg-[#141821] hover:bg-[#1C2230] border-[#2C3548] text-[#B8C4D9]'
            }`}
          >
            <span className="w-1.5 h-1.5 rounded-full bg-violet-400" />
            <span>
              {showShadows
                ? `隐藏 PMX 影子 (${shadowCount})`
                : `显示 PMX 影子 (${shadowCount})`}
            </span>
          </button>
        </div>
      )}

      {/* Compact Multi-Branch Color Legend + Quick Jump */}
      {layout.branchLegend.length > 1 && (
        <div
          data-testid="branch-graph-legend"
          className="flex flex-wrap items-center gap-1.5 pb-0.5"
        >
          {layout.branchLegend.map((item) => {
            const isActiveHead = selectedCommit?.id === item.headCommitId;
            const comp = compositionByBranch.get(item.name);
            const isShadow = comp?.branchRole === 'export_shadow';
            const driftMeta = comp ? driftStatusMeta(comp.driftStatus, comp.branchRole) : null;
            return (
              <button
                key={item.name}
                type="button"
                onClick={() => handleJumpToBranch(item.headCommitId)}
                title={
                  comp
                    ? isShadow
                      ? `PMX 导出影子 ${item.name} ← 源 ${comp.baseBranchName} (${driftMeta?.label ?? comp.driftStatus})`
                      : `派生分支 ${item.name} ← 跟踪 ${comp.baseBranchName} (${comp.driftStatus})`
                    : `定位到分支 ${item.name} 最新提交`
                }
                className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[10.5px] font-mono-num transition cursor-pointer"
                style={{
                  backgroundColor: isActiveHead ? `${item.color}26` : '#11141B',
                  border: `1px ${isShadow ? 'dashed' : 'solid'} ${isActiveHead ? `${item.color}88` : `${item.color}38`}`,
                  color: isActiveHead ? '#F4F7FC' : '#B9C4D8',
                }}
              >
                <span
                  className="w-2 h-2 rounded-full shrink-0"
                  style={{
                    backgroundColor: item.color,
                    boxShadow: `0 0 6px ${item.color}88`,
                  }}
                />
                <span className={`truncate ${spacious ? 'max-w-[220px]' : 'max-w-[100px]'}`}>
                  {item.name}
                </span>
                {comp && isShadow && (
                  <>
                    <span className="text-[9.5px] text-violet-300 font-sans">PMX 影子</span>
                    <span
                      className="w-1.5 h-1.5 rounded-full shrink-0"
                      style={{ backgroundColor: driftDotColor(comp.driftStatus) }}
                    />
                  </>
                )}
                {comp && !isShadow && (
                  <>
                    <span className="text-[9.5px] text-[#8EA6CA]">↳ {comp.baseBranchName}</span>
                    <span
                      className="w-1.5 h-1.5 rounded-full shrink-0"
                      style={{ backgroundColor: driftDotColor(comp.driftStatus) }}
                    />
                  </>
                )}
              </button>
            );
          })}
        </div>
      )}

      {/* Unified Continuous DAG Container */}
      <div
        ref={listRef}
        className="relative space-y-2"
        role="list"
        aria-label="版本分支图"
      >
        {/* Single Continuous SVG Rail Layer */}
        {layout.rows.length > 0 && svgHeight > 0 && (
          <svg
            data-testid="branch-graph-svg"
            className="absolute left-0 top-0 pointer-events-none select-none overflow-visible"
            width={railWidth}
            height={svgHeight}
            viewBox={`0 0 ${railWidth} ${svgHeight}`}
            aria-hidden="true"
          >
            <defs>
              {layout.rows
                .filter((r) => r.hasMissingParent)
                .map((r) => (
                  <linearGradient
                    key={`stub-grad-${r.commit.id}`}
                    id={`stub-grad-${r.idx}`}
                    x1="0"
                    y1="0"
                    x2="0"
                    y2="1"
                  >
                    <stop offset="0%" stopColor={r.color} stopOpacity={0.75} />
                    <stop offset="100%" stopColor={r.color} stopOpacity={0} />
                  </linearGradient>
                ))}
            </defs>

            {/* Layer 1: Regular (non-focused) edges */}
            {regularEdges.map((edge) => {
              const x1 = laneToX(edge.childLane);
              const y1 = getNodeY(edge.childIdx);
              const x2 = laneToX(edge.parentLane);
              const y2 = getNodeY(edge.parentIdx);
              const d = buildEdgePath(x1, y1, x2, y2, edge.curveAt);
              const isCurved = edge.curveAt !== 'none';
              const childRow = layout.rows[edge.childIdx];
              const isShadowEdge = Boolean(childRow && shadowBranchNames.has(childRow.primaryBranch));

              return (
                <g key={edge.id}>
                  {isCurved && (
                    <path
                      d={d}
                      fill="none"
                      stroke={PANEL_BG}
                      strokeWidth={4.6}
                      strokeLinecap="round"
                    />
                  )}
                  <path
                    d={d}
                    fill="none"
                    stroke={isShadowEdge ? '#A78BFA' : edge.color}
                    strokeOpacity={focusCommitId ? 0.45 : isShadowEdge ? 0.72 : 0.78}
                    strokeWidth={isShadowEdge ? 1.85 : 2}
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeDasharray={isShadowEdge ? '5 4' : edge.isMergeEdge ? '4 3' : undefined}
                    data-shadow-rail={isShadowEdge ? 'true' : undefined}
                    className="transition-[stroke-opacity] duration-150"
                  />
                </g>
              );
            })}

            {/* Layer 2: Highlighted edges connected to selected or hovered commit */}
            {activeEdges.map((edge) => {
              const x1 = laneToX(edge.childLane);
              const y1 = getNodeY(edge.childIdx);
              const x2 = laneToX(edge.parentLane);
              const y2 = getNodeY(edge.parentIdx);
              const d = buildEdgePath(x1, y1, x2, y2, edge.curveAt);
              const childRow = layout.rows[edge.childIdx];
              const isShadowEdge = Boolean(childRow && shadowBranchNames.has(childRow.primaryBranch));
              const activeStroke = isShadowEdge ? '#A78BFA' : edge.color;

              return (
                <g key={`active-${edge.id}`}>
                  <path
                    d={d}
                    fill="none"
                    stroke={PANEL_BG}
                    strokeWidth={5}
                    strokeLinecap="round"
                  />
                  <path
                    d={d}
                    fill="none"
                    stroke={activeStroke}
                    strokeOpacity={0.22}
                    strokeWidth={5.5}
                    strokeLinecap="round"
                  />
                  <path
                    d={d}
                    fill="none"
                    stroke={activeStroke}
                    strokeOpacity={1}
                    strokeWidth={2.35}
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeDasharray={isShadowEdge ? '5 4' : edge.isMergeEdge ? '4 3' : undefined}
                    data-shadow-rail={isShadowEdge ? 'true' : undefined}
                  />
                </g>
              );
            })}

            {/* Layer 3: Subtle fading stub when parent exists outside active branch filter */}
            {layout.rows
              .filter((r) => r.hasMissingParent)
              .map((r) => {
                const nx = laneToX(r.lane);
                const ny = getNodeY(r.idx);
                const stubEnd = Math.min(svgHeight, ny + 28);
                return (
                  <line
                    key={`stub-${r.commit.id}`}
                    x1={nx}
                    y1={ny}
                    x2={nx}
                    y2={stubEnd}
                    stroke={`url(#stub-grad-${r.idx})`}
                    strokeWidth={2}
                    strokeLinecap="round"
                    strokeDasharray="3 3"
                  />
                );
              })}

            {/* Layer 4: Crisp Commit Nodes in exact SVG coordinate space */}
            {layout.rows.map((row) => {
              const { commit, idx, lane, color, refsOnCommit } = row;
              const nx = laneToX(lane);
              const ny = getNodeY(idx);
              const isSelected = selectedCommit?.id === commit.id;
              const isHovered = hoveredCommitId === commit.id;
              const isMerge = commit.parents.length > 1;
              const isSavePoint = commit.sourceType === 'savepoints';
              const isBranchHead =
                refsOnCommit.some((r) => r.kind === 'branch') || commit.branches.length > 0;
              const nodeFill = commit.isRelease
                ? RELEASE_GOLD
                : isSavePoint
                  ? SAVEPOINT_TEAL
                  : color;

              return (
                <g key={`node-${commit.id}`} data-testid={`graph-node-dot-${commit.id}`}>
                  {/* Subtle halo for selected, hovered, or branch HEAD */}
                  {(isSelected || isHovered) && (
                    <circle
                      cx={nx}
                      cy={ny}
                      r={isSelected ? 9.5 : 8}
                      fill={nodeFill}
                      fillOpacity={isSelected ? 0.2 : 0.14}
                      stroke={nodeFill}
                      strokeOpacity={isSelected ? 0.65 : 0.38}
                      strokeWidth={1.2}
                    />
                  )}
                  {!isSelected && !isHovered && isBranchHead && (
                    <circle
                      cx={nx}
                      cy={ny}
                      r={7.5}
                      fill={nodeFill}
                      fillOpacity={0.14}
                    />
                  )}

                  {/* Background cutout so incoming/outgoing rails stop cleanly around the dot */}
                  <circle cx={nx} cy={ny} r={isMerge ? 7.2 : 6.2} fill={PANEL_BG} />

                  {/* Distinct node glyph per commit role */}
                  {isMerge ? (
                    <>
                      <circle
                        cx={nx}
                        cy={ny}
                        r={5.4}
                        fill={PANEL_BG}
                        stroke={nodeFill}
                        strokeWidth={2}
                      />
                      <circle cx={nx} cy={ny} r={2.2} fill={nodeFill} />
                    </>
                  ) : isSavePoint ? (
                    <rect
                      x={nx - 4.1}
                      y={ny - 4.1}
                      width={8.2}
                      height={8.2}
                      rx={1.5}
                      fill={nodeFill}
                      transform={`rotate(45 ${nx} ${ny})`}
                    />
                  ) : (
                    <>
                      <circle
                        cx={nx}
                        cy={ny}
                        r={isBranchHead || commit.isRelease ? 4.8 : 4.2}
                        fill={nodeFill}
                      />
                      {(isSelected || commit.isRelease) && (
                        <circle
                          cx={nx}
                          cy={ny}
                          r={1.7}
                          fill="#FFFDF7"
                          fillOpacity={commit.isRelease ? 0.85 : 0.7}
                        />
                      )}
                    </>
                  )}
                </g>
              );
            })}
          </svg>
        )}

        {/* Interactive Commit Cards */}
        {layout.rows.map(({ commit, color, primaryBranch, refsOnCommit }) => {
          const isSelected = selectedCommit?.id === commit.id;
          const isMainHead = commit.id === mainHeadId;
          const isChecked = compareSelection.includes(commit.id);
          const isMerge = commit.parents.length > 1;
          const isSavePoint = commit.sourceType === 'savepoints';
          const isShadowRow = shadowBranchNames.has(primaryBranch);
          const inlineShadows = inlineShadowsByCommit.get(commit.id) ?? [];

          // Merge refs with commit.branches/tags fallback if refs array is empty
          const branchRefs = refsOnCommit.filter((r) => r.kind === 'branch');
          const tagRefs = refsOnCommit.filter((r) => r.kind === 'tag');
          const fallbackBranches = branchRefs.length === 0 ? commit.branches : [];
          const fallbackTags = tagRefs.length === 0 ? commit.tags : [];

          return (
            <div
              key={commit.id}
              ref={(el) => {
                if (el) rowRefs.current.set(commit.id, el);
                else rowRefs.current.delete(commit.id);
              }}
              role="listitem"
              data-testid={`commit-node-${commit.id}`}
              onMouseEnter={() => setHoveredCommitId(commit.id)}
              onMouseLeave={() =>
                setHoveredCommitId((prev) => (prev === commit.id ? null : prev))
              }
              className="flex items-stretch"
            >
              {/* Rail spacer matching the unified SVG column width */}
              <div className="shrink-0" style={{ width: `${railWidth}px` }} aria-hidden="true" />

              {/* Interactive Commit Card */}
              <div
                onClick={() => onSelectCommit(commit.id)}
                className={`relative flex-1 min-w-0 rounded-xl border transition cursor-pointer overflow-hidden ${
                  spacious ? 'p-3' : 'p-2.5'
                } ${
                  isSelected
                    ? 'bg-[#1A2232] border-[#4F8CFF]/65 shadow-[0_4px_16px_rgba(0,0,0,0.34)]'
                    : isShadowRow
                      ? 'bg-[#14131E] border-dashed border-violet-500/40 hover:border-violet-400/65 hover:bg-[#191726]'
                      : 'bg-[#11141B] border-[#212734] hover:border-[#343E54] hover:bg-[#161B24]'
                }`}
              >
                {/* Subtle branch-colored left accent strip on selected commit */}
                {isSelected && (
                  <span
                    aria-hidden="true"
                    className="absolute left-0 top-2 bottom-2 w-[3px] rounded-r-full"
                    style={{ backgroundColor: commit.isRelease ? RELEASE_GOLD : color }}
                  />
                )}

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

                    {isMerge && !commit.sourceRef?.startsWith('branch_sync:') && (
                      <span
                        title={`双父合并提交 (${commit.parents.length} 个父节点)`}
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-purple-500/20 border border-purple-400/35 text-purple-200 text-[9.5px] font-medium"
                      >
                        <GitMerge className="w-2.5 h-2.5" />
                        <span>合并</span>
                      </span>
                    )}

                    {commit.sourceRef?.startsWith('branch_sync:') && (
                      <span
                        data-testid={`branch-sync-badge-${commit.id}`}
                        title={`上游素体同步来源：${commit.sourceRef}`}
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-emerald-500/20 border border-emerald-400/40 text-emerald-200 text-[9.5px] font-semibold"
                      >
                        <GitMerge className="w-2.5 h-2.5" />
                        <span>素体同步</span>
                      </span>
                    )}

                    {commit.isRelease && (
                      <span className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-[#F5B942]/18 border border-[#F5B942]/40 text-[#FFD57A] text-[9.5px] font-semibold">
                        <Star className="w-2.5 h-2.5 fill-[#F5B942] text-[#F5B942]" />
                        <span>正式版</span>
                      </span>
                    )}

                    {isShadowRow && (
                      <span
                        data-testid={`shadow-pill-${commit.id}`}
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-violet-500/18 border border-dashed border-violet-400/50 text-violet-200 text-[9.5px] font-semibold"
                      >
                        PMX 影子
                      </span>
                    )}

                    {isSavePoint && (
                      <span className="px-1.5 py-0.2 rounded bg-teal-500/18 border border-teal-400/35 text-teal-300 text-[9.5px] font-medium">
                        SavePoints
                      </span>
                    )}

                    {commit.syncState === 'placeholder' && (
                      <span
                        data-testid={`commit-sync-badge-${commit.id}`}
                        title={
                          commit.originNodeName || commit.originNodeId
                            ? `来源节点：${commit.originNodeName || commit.originNodeId}`
                            : '待上传占位提交'
                        }
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-amber-500/18 border border-amber-400/45 text-amber-200 text-[9.5px] font-semibold"
                      >
                        <span>
                          待上传占位 ({commit.uploadedFiles ?? 0}/{commit.totalFiles ?? commit.fileCount})
                        </span>
                      </span>
                    )}

                    {commit.syncState === 'uploading' && (() => {
                      const pct =
                        commit.totalBytes && commit.totalBytes > 0
                          ? Math.min(100, Math.round(((commit.uploadedBytes ?? 0) / commit.totalBytes) * 100))
                          : commit.totalFiles && commit.totalFiles > 0
                            ? Math.min(100, Math.round(((commit.uploadedFiles ?? 0) / commit.totalFiles) * 100))
                            : 0;
                      return (
                        <span
                          data-testid={`commit-sync-badge-${commit.id}`}
                          title={
                            commit.originNodeName || commit.originNodeId
                              ? `来源节点：${commit.originNodeName || commit.originNodeId}`
                              : '正在后台上传'
                          }
                          className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-sky-500/18 border border-sky-400/45 text-sky-200 text-[9.5px] font-semibold animate-pulse"
                        >
                          <span>上传中 {pct}%</span>
                        </span>
                      );
                    })()}

                    {commit.syncState === 'remote_stub' && (
                      <span
                        data-testid={`commit-sync-badge-${commit.id}`}
                        title={
                          commit.originNodeName || commit.originNodeId
                            ? `远端节点：${commit.originNodeName || commit.originNodeId}`
                            : '本地仅存远端元数据，尚未拉取文件本体'
                        }
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-violet-500/18 border border-violet-400/45 text-violet-200 text-[9.5px] font-semibold"
                      >
                        <span>远端元数据（未拉取本体）</span>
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

                {/* Branch & Tag Pointer Pins (color-matched to branch rail) */}
                {(branchRefs.length > 0 ||
                  tagRefs.length > 0 ||
                  fallbackBranches.length > 0 ||
                  fallbackTags.length > 0) && (
                  <div className="flex flex-wrap items-center gap-1 mt-1.5">
                    {branchRefs.map((ref) => {
                      const bColor = resolveBranchColor(ref.name, color);
                      const comp = compositionByBranch.get(ref.name);
                      return (
                        <span
                          key={`br-${ref.name}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[10px] font-mono-num"
                          style={{
                            backgroundColor: `${bColor}1A`,
                            border: `1px solid ${bColor}52`,
                            color: '#E6EEFA',
                          }}
                        >
                          <GitBranch
                            className="w-2.5 h-2.5 shrink-0"
                            style={{ color: bColor }}
                          />
                          <span className={`truncate ${spacious ? 'max-w-[260px]' : 'max-w-[120px]'}`}>
                            {ref.name}
                          </span>
                          {comp && comp.branchRole === 'export_shadow' ? (
                            <span
                              className="inline-flex items-center gap-1 pl-1 border-l border-white/15 text-[9.5px] text-violet-200"
                              title={`PMX 导出影子 · 源 ${comp.baseBranchName} (${driftStatusMeta(comp.driftStatus, 'export_shadow').label})`}
                            >
                              <span>PMX 影子</span>
                              <span
                                className="w-1.5 h-1.5 rounded-full shrink-0"
                                style={{ backgroundColor: driftDotColor(comp.driftStatus) }}
                              />
                            </span>
                          ) : comp ? (
                            <span
                              className="inline-flex items-center gap-1 pl-1 border-l border-white/15 text-[9.5px] text-[#B8CAE6]"
                              title={`派生 · 跟踪 ${comp.baseBranchName} (${comp.driftStatus})`}
                            >
                              <span>↳ {comp.baseBranchName}</span>
                              <span
                                className="w-1.5 h-1.5 rounded-full shrink-0"
                                style={{ backgroundColor: driftDotColor(comp.driftStatus) }}
                              />
                            </span>
                          ) : null}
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
                                className="text-[#8D99B0] hover:text-rose-300 transition cursor-pointer ml-0.5"
                              >
                                <Trash2 className="w-2.5 h-2.5" />
                              </button>
                            )}
                        </span>
                      );
                    })}

                    {fallbackBranches.map((bName) => {
                      const bColor = resolveBranchColor(bName, color);
                      return (
                        <span
                          key={`fbr-${bName}`}
                          className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-[10px] font-mono-num"
                          style={{
                            backgroundColor: `${bColor}1A`,
                            border: `1px solid ${bColor}52`,
                            color: '#E6EEFA',
                          }}
                        >
                          <GitBranch
                            className="w-2.5 h-2.5 shrink-0"
                            style={{ color: bColor }}
                          />
                          <span>{bName}</span>
                        </span>
                      );
                    })}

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
                        <span className={`truncate ${spacious ? 'max-w-[220px]' : 'max-w-[110px]'}`}>
                          {ref.name}
                        </span>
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
                <p
                  className={`text-[#C6CFEA] mt-1 leading-snug ${
                    spacious ? 'text-[12px] line-clamp-none' : 'text-[11.5px] line-clamp-2'
                  }`}
                >
                  {commit.message || '（无版本备注）'}
                </p>

                {/* Inline Collapsed PMX Export Shadow Badges */}
                {inlineShadows.length > 0 && (
                  <div
                    data-testid={`inline-shadows-${commit.id}`}
                    className="flex flex-wrap items-center gap-1 mt-1.5"
                  >
                    {inlineShadows.map((sh) => {
                      const isStale = sh.driftStatus === 'base_updated';
                      const dotColor = driftDotColor(sh.driftStatus);
                      return (
                        <button
                          key={sh.key}
                          type="button"
                          title={sh.tooltip}
                          onClick={(e) => {
                            e.stopPropagation();
                            if (sh.dependent) {
                              onJumpToShadowAsset?.(sh.dependent);
                            } else {
                              setShowShadows(true);
                              if (sh.targetCommitId) onSelectCommit(sh.targetCommitId);
                            }
                          }}
                          className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md border border-dashed text-[10px] font-mono-num transition cursor-pointer ${
                            isStale
                              ? 'bg-amber-500/12 hover:bg-amber-500/20 border-amber-400/50 text-amber-200'
                              : 'bg-violet-500/12 hover:bg-violet-500/22 border-violet-400/45 text-violet-200'
                          }`}
                        >
                          <span
                            className="w-1.5 h-1.5 rounded-full shrink-0"
                            style={{ backgroundColor: dotColor }}
                          />
                          <span className={`truncate ${spacious ? 'max-w-[360px]' : 'max-w-[190px]'}`}>
                            PMX 影子: {sh.label}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}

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

                    {commit.syncState === 'remote_stub' && onHydrateCommit && (
                      <button
                        type="button"
                        data-testid={`commit-hydrate-btn-${commit.id}`}
                        disabled={hydratingCommitId === commit.id}
                        onClick={(e) => {
                          e.stopPropagation();
                          onHydrateCommit(commit.id);
                        }}
                        title="按需从远端 NAS 拉取该提交的完整文件本体"
                        className="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-violet-600/85 hover:bg-violet-500 disabled:opacity-50 text-white text-[10px] font-sans font-medium transition cursor-pointer"
                      >
                        {hydratingCommitId === commit.id ? (
                          <Loader2 className="w-2.5 h-2.5 animate-spin" />
                        ) : (
                          <CloudDownload className="w-2.5 h-2.5" />
                        )}
                        <span>按需拉取本体 (Hydrate)</span>
                      </button>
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
        })}
      </div>
    </div>
  );
}
