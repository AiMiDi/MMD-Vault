import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Bone,
  Box,
  Columns2,
  Eye,
  EyeOff,
  Flame,
  Grid3X3,
  Layers,
  Loader2,
  Shield,
} from 'lucide-react';
import type { Preview3dResponse } from '../../types/models';
import { formatNumber } from '../../utils/format';
import type { CameraSyncPose } from '../ModelViewer3D';
import { ModalShell } from './ModalShell';

const LazyModelViewer3D = lazy(() => import('../ModelViewer3D'));

interface Preview3DModalProps {
  open: boolean;
  onClose: () => void;
  titleSubtitle: string;
  data: Preview3dResponse | null;
  loading: boolean;
  error: string | null;
}

type ViewLayoutMode = 'single' | 'dual' | 'overlay';

export function Preview3DModal({
  open,
  onClose,
  titleSubtitle,
  data,
  loading,
  error,
}: Preview3DModalProps) {
  const [layoutMode, setLayoutMode] = useState<ViewLayoutMode>('single');
  const [wireframe, setWireframe] = useState(false);
  const [showBones, setShowBones] = useState(false);
  const [showRigidBodies, setShowRigidBodies] = useState(false);
  const [showHeatmap, setShowHeatmap] = useState(false);
  const [hiddenMaterials, setHiddenMaterials] = useState<Record<string, boolean>>({});
  const [syncedCameraA, setSyncedCameraA] = useState<CameraSyncPose | null>(null);
  const [syncedCameraB, setSyncedCameraB] = useState<CameraSyncPose | null>(null);

  const hasCompare = Boolean(data?.compare);
  const topologyMatched = Boolean(data?.vertexDiff?.topologyMatched);

  useEffect(() => {
    if (!open) return;
    setLayoutMode(data?.compare ? 'dual' : 'single');
    setWireframe(false);
    setShowBones(false);
    setShowRigidBodies(false);
    setShowHeatmap(Boolean(data?.compare && data?.vertexDiff?.topologyMatched));
    setHiddenMaterials({});
  }, [open, data?.primary.commitId, data?.compare?.commitId, data?.vertexDiff?.topologyMatched]);

  const materialNames = useMemo(
    () => (data?.primary.submeshes ?? []).map((s) => s.materialName),
    [data?.primary.submeshes],
  );

  const toggleMaterial = (name: string) => {
    setHiddenMaterials((prev) => ({ ...prev, [name]: !prev[name] }));
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="3D 模型交互预览与同步对比 (M6)"
      subtitle={titleSubtitle}
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <Box className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      maxWidthClass="max-w-6xl"
      footer={
        <div className="w-full flex flex-wrap items-center justify-between gap-2">
          <span
            data-testid="preview3d-disclaimer"
            className="text-[11px] text-[#7E899E]"
          >
            {data?.disclaimer ??
              '预览器未复现 MMD 专属着色器、Blender 驱动与物理求解，物理效果请以实测为准。'}
          </span>
          <button
            type="button"
            onClick={onClose}
            className="h-8.5 px-4 rounded-lg bg-[#232A38] hover:bg-[#2B3446] text-[12.5px] font-medium text-white cursor-pointer"
          >
            关闭
          </button>
        </div>
      }
    >
      <div className="space-y-3.5">
        {/* Control Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2 p-2.5 rounded-xl bg-[#0F1218] border border-[#242B39]">
          {/* View Mode Switch */}
          <div className="flex items-center gap-1 bg-[#161B24] p-1 rounded-lg border border-[#242B39]">
            <button
              type="button"
              onClick={() => setLayoutMode('single')}
              className={`px-2.5 py-1 rounded text-[11.5px] font-medium cursor-pointer ${
                layoutMode === 'single'
                  ? 'bg-[#25324A] text-[#9AC0FF]'
                  : 'text-[#8E98AC] hover:text-white'
              }`}
            >
              单视角
            </button>
            <button
              type="button"
              disabled={!hasCompare}
              onClick={() => setLayoutMode('dual')}
              className={`px-2.5 py-1 rounded text-[11.5px] font-medium flex items-center gap-1 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed ${
                layoutMode === 'dual'
                  ? 'bg-[#25324A] text-[#9AC0FF]'
                  : 'text-[#8E98AC] hover:text-white'
              }`}
            >
              <Columns2 className="w-3.5 h-3.5" />
              <span>左右同步对比</span>
            </button>
            <button
              type="button"
              disabled={!hasCompare}
              onClick={() => setLayoutMode('overlay')}
              className={`px-2.5 py-1 rounded text-[11.5px] font-medium flex items-center gap-1 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed ${
                layoutMode === 'overlay'
                  ? 'bg-[#25324A] text-[#9AC0FF]'
                  : 'text-[#8E98AC] hover:text-white'
              }`}
            >
              <Layers className="w-3.5 h-3.5" />
              <span>半透明叠加</span>
            </button>
          </div>

          {/* Overlay Toggles */}
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => setWireframe((w) => !w)}
              className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 cursor-pointer ${
                wireframe
                  ? 'bg-[#22304A] border-[#4F8CFF]/60 text-[#9AC0FF]'
                  : 'bg-[#161B24] border-[#293142] text-[#A2ACB9]'
              }`}
            >
              <Grid3X3 className="w-3.5 h-3.5" />
              <span>线框</span>
            </button>

            <button
              type="button"
              onClick={() => setShowBones((b) => !b)}
              className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 cursor-pointer ${
                showBones
                  ? 'bg-sky-500/20 border-sky-400/50 text-sky-200'
                  : 'bg-[#161B24] border-[#293142] text-[#A2ACB9]'
              }`}
            >
              <Bone className="w-3.5 h-3.5" />
              <span>骨骼</span>
            </button>

            <button
              type="button"
              onClick={() => setShowRigidBodies((r) => !r)}
              className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 cursor-pointer ${
                showRigidBodies
                  ? 'bg-purple-500/20 border-purple-400/50 text-purple-200'
                  : 'bg-[#161B24] border-[#293142] text-[#A2ACB9]'
              }`}
            >
              <Shield className="w-3.5 h-3.5" />
              <span>刚体</span>
            </button>

            <button
              type="button"
              disabled={!hasCompare || !topologyMatched}
              onClick={() => setShowHeatmap((h) => !h)}
              title={
                !hasCompare
                  ? '仅在双版本对比模式下可用'
                  : !topologyMatched
                    ? '两版本拓扑不一致，已禁用逐点差异热力图'
                    : '按权重变化（琥珀色）与位移变化（玫红色）着色顶点'
              }
              className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed ${
                showHeatmap && topologyMatched
                  ? 'bg-rose-500/20 border-rose-400/50 text-rose-200'
                  : 'bg-[#161B24] border-[#293142] text-[#A2ACB9]'
              }`}
            >
              <Flame className="w-3.5 h-3.5" />
              <span>差异热力图</span>
            </button>
          </div>
        </div>

        {/* Topology Mismatch Guard Banner (§7) */}
        {data?.vertexDiff && !data.vertexDiff.topologyMatched && (
          <div
            data-testid="preview3d-topology-mismatch"
            className="p-3 rounded-xl bg-amber-500/12 border border-amber-500/40 text-[12px] text-amber-100 flex items-start gap-2"
          >
            <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
            <div>
              <strong>拓扑不一致 — 已禁用逐点差异着色</strong>：
              {data.vertexDiff.reason ||
                '两个版本的顶点数量或拓扑结构不同，无法可靠建立逐点对应关系，请改用左右同步视角或 PMX 结构差异表进行比对。'}
            </div>
          </div>
        )}

        {error && (
          <div className="p-4 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12.5px] text-rose-200">
            加载 3D 预览失败：{error}
          </div>
        )}

        {loading ? (
          <div className="py-20 flex flex-col items-center justify-center gap-2.5 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
            <span className="text-[12.5px]">正在提取 PMX 几何、骨架与刚体 3D 预览数据...</span>
          </div>
        ) : data ? (
          <div className="flex flex-col lg:flex-row gap-3.5">
            {/* Main 3D Viewport(s) */}
            <div className="flex-1 min-w-0 flex flex-col sm:flex-row gap-3">
              <Suspense
                fallback={
                  <div className="flex-1 min-h-[360px] rounded-xl bg-[#0D1016] border border-[#242B39] flex items-center justify-center text-[#8892A6] gap-2">
                    <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
                    <span>正在按需加载 Three.js 渲染器...</span>
                  </div>
                }
              >
                <LazyModelViewer3D
                  mesh={data.primary}
                  overlayMesh={layoutMode === 'overlay' ? data.compare : null}
                  vertexDiff={data.vertexDiff}
                  wireframe={wireframe}
                  showBones={showBones}
                  showRigidBodies={showRigidBodies}
                  showHeatmap={showHeatmap}
                  hiddenMaterials={hiddenMaterials}
                  externalCamera={layoutMode === 'dual' ? syncedCameraA : null}
                  onCameraChange={layoutMode === 'dual' ? setSyncedCameraB : undefined}
                  label={`${data.primary.versionLabel ?? '主版本'} · ${data.primary.fileName}`}
                />

                {layoutMode === 'dual' && data.compare && (
                  <LazyModelViewer3D
                    mesh={data.compare}
                    wireframe={wireframe}
                    showBones={showBones}
                    showRigidBodies={showRigidBodies}
                    showHeatmap={false}
                    hiddenMaterials={hiddenMaterials}
                    externalCamera={syncedCameraB}
                    onCameraChange={setSyncedCameraA}
                    label={`对比版 ${data.compare.versionLabel ?? ''} · ${data.compare.fileName}`}
                  />
                )}
              </Suspense>
            </div>

            {/* Right Material/Part Toggle & Diff Stats Rail */}
            <div className="w-full lg:w-[230px] shrink-0 rounded-xl bg-[#0F1218] border border-[#242B39] p-3 space-y-3 flex flex-col">
              <div className="text-[11.5px] font-semibold text-[#DDE4F0]">
                材质/部件显示开关 ({materialNames.length})
              </div>
              <div className="flex-1 max-h-56 overflow-y-auto space-y-1">
                {materialNames.map((name) => {
                  const hidden = Boolean(hiddenMaterials[name]);
                  return (
                    <button
                      key={name}
                      type="button"
                      onClick={() => toggleMaterial(name)}
                      className={`w-full px-2 py-1.5 rounded-lg flex items-center justify-between gap-2 text-[11.5px] font-mono-num cursor-pointer transition ${
                        hidden
                          ? 'bg-[#12151C] text-[#636D80] line-through'
                          : 'bg-[#171C26] text-[#DCE2EE] hover:bg-[#1E2533]'
                      }`}
                    >
                      <span className="truncate">{name}</span>
                      {hidden ? (
                        <EyeOff className="w-3.5 h-3.5 shrink-0" />
                      ) : (
                        <Eye className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
                      )}
                    </button>
                  );
                })}
              </div>

              {data.vertexDiff && data.vertexDiff.topologyMatched && (
                <div className="pt-2.5 border-t border-[#202634] space-y-1 text-[11px] font-mono-num">
                  <div className="text-[#CBD3E1] font-sans font-semibold text-[11.5px]">
                    顶点差异统计
                  </div>
                  <div className="flex justify-between text-rose-300">
                    <span>位置变动顶点</span>
                    <span>{formatNumber(data.vertexDiff.positionChangedCount)}</span>
                  </div>
                  <div className="flex justify-between text-amber-300">
                    <span>权重变动顶点</span>
                    <span>{formatNumber(data.vertexDiff.weightChangedCount)}</span>
                  </div>
                </div>
              )}
            </div>
          </div>
        ) : null}
      </div>
    </ModalShell>
  );
}
