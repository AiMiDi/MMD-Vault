import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Bone,
  Box,
  Camera,
  Columns2,
  Eye,
  EyeOff,
  Flame,
  Grid3X3,
  Layers,
  Loader2,
  Maximize2,
  Minimize2,
  Palette,
  PanelRightClose,
  PanelRightOpen,
  PenTool,
  RotateCcw,
  Shield,
} from 'lucide-react';
import type {
  CommitPreviewSourcesResponse,
  Preview3dMeshPayload,
  Preview3dResponse,
  PreviewLinkedShadowItem,
} from '../../types/models';
import { formatBytes, formatNumber } from '../../utils/format';
import type {
  CameraPresetCommand,
  CameraPresetView,
  CameraSyncPose,
  ShadingMode,
} from '../ModelViewer3D';
import { ModalShell } from './ModalShell';

const LazyModelViewer3D = lazy(() => import('../ModelViewer3D'));

export type PreviewSourceTab = 'blend_glb' | 'linked_shadow' | 'current_pmx';

interface Preview3DModalProps {
  open: boolean;
  onClose: () => void;
  titleSubtitle: string;
  data: Preview3dResponse | null;
  loading: boolean;
  error: string | null;
  previewSources?: CommitPreviewSourcesResponse | null;
  previewSourcesLoading?: boolean;
  activeSourceTab?: PreviewSourceTab;
  activeShadowId?: string | null;
  onSelectSourceTab?: (tab: PreviewSourceTab, shadow?: PreviewLinkedShadowItem) => void;
  onGenerateGlb?: (commitId: string, fileId?: string) => Promise<void>;
  generatingGlb?: boolean;
}

type ViewLayoutMode = 'single' | 'dual' | 'overlay';

const SHADING_OPTIONS: Array<{ key: ShadingMode; label: string; title: string }> = [
  { key: 'mmd', label: 'MMD 卡通', title: '启用贴图 + MMD Toon 阴影 + SPA/SPH 球面反射近似渲染' },
  { key: 'standard', label: '贴图标准', title: '启用标准 PBR 贴图渲染（无卡通阶梯化）' },
  { key: 'clay', label: '素模白模', title: '隐藏贴图，仅检视纯几何拓扑与平滑法线' },
];

const CAMERA_PRESETS: Array<{ key: CameraPresetView; label: string }> = [
  { key: 'front', label: '正面' },
  { key: 'back', label: '背面' },
  { key: 'left', label: '左侧' },
  { key: 'right', label: '右侧' },
  { key: 'reset', label: '重置' },
];

export function Preview3DModal({
  open,
  onClose,
  titleSubtitle,
  data,
  loading,
  error,
  previewSources = null,
  previewSourcesLoading = false,
  activeSourceTab,
  activeShadowId = null,
  onSelectSourceTab,
  onGenerateGlb,
  generatingGlb = false,
}: Preview3DModalProps) {
  const [layoutMode, setLayoutMode] = useState<ViewLayoutMode>('single');
  const [shadingMode, setShadingMode] = useState<ShadingMode>('mmd');
  const [showOutline, setShowOutline] = useState(false);
  const [wireframe, setWireframe] = useState(false);
  const [showBones, setShowBones] = useState(false);
  const [showRigidBodies, setShowRigidBodies] = useState(false);
  const [showHeatmap, setShowHeatmap] = useState(false);
  const [showMaterialPanel, setShowMaterialPanel] = useState(true);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [hiddenMaterials, setHiddenMaterials] = useState<Record<string, boolean>>({});
  const [cameraPreset, setCameraPreset] = useState<CameraPresetCommand | null>(null);
  const [syncedCameraA, setSyncedCameraA] = useState<CameraSyncPose | null>(null);
  const [syncedCameraB, setSyncedCameraB] = useState<CameraSyncPose | null>(null);
  const [glbMaterials, setGlbMaterials] = useState<string[]>([]);
  const [glbStats, setGlbStats] = useState<{ vertexCount: number; faceCount: number } | null>(null);

  const primaryBlend = useMemo(() => {
    if (!previewSources?.blendFiles.length) return null;
    return (
      previewSources.blendFiles.find((b) => b.isPrimary) ?? previewSources.blendFiles[0]
    );
  }, [previewSources]);

  const primaryShadow = useMemo(() => {
    if (!previewSources?.linkedShadows.length) return null;
    return (
      previewSources.linkedShadows.find((s) => s.compositionId === activeShadowId) ??
      previewSources.linkedShadows.find((s) => s.hasPmx) ??
      previewSources.linkedShadows[0]
    );
  }, [previewSources, activeShadowId]);

  const effectiveSourceTab: PreviewSourceTab | null = useMemo(() => {
    if (activeSourceTab) return activeSourceTab;
    if (!previewSources) return null;
    if (previewSources.pmxFiles.length > 0) return 'current_pmx';
    if (primaryBlend) return 'blend_glb';
    if (primaryShadow) return 'linked_shadow';
    return null;
  }, [activeSourceTab, previewSources, primaryBlend, primaryShadow]);

  const isViewingGlbTab = effectiveSourceTab === 'blend_glb';

  const glbMeshPayload: Preview3dMeshPayload | null = useMemo(() => {
    if (!isViewingGlbTab || !previewSources || !primaryBlend?.glbPreview) return null;
    const glb = primaryBlend.glbPreview;
    return {
      commitId: previewSources.commitId,
      versionLabel: previewSources.versionLabel,
      fileId: primaryBlend.fileId,
      fileName: primaryBlend.fileName,
      format: 'glb',
      vertexCount: glbStats?.vertexCount ?? glb.vertexCount,
      faceCount: glbStats?.faceCount ?? glb.faceCount,
      submeshes: [],
      bones: [],
      rigidBodies: [],
      glbUrl: glb.glbUrl,
    };
  }, [isViewingGlbTab, previewSources, primaryBlend, glbStats]);

  const activePrimaryMesh = glbMeshPayload ?? data?.primary ?? null;
  const hasCompare = Boolean(!isViewingGlbTab && data?.compare);
  const topologyMatched = Boolean(!isViewingGlbTab && data?.vertexDiff?.topologyMatched);

  useEffect(() => {
    if (!open) return;
    setLayoutMode(!isViewingGlbTab && data?.compare ? 'dual' : 'single');
    setShadingMode(isViewingGlbTab ? 'standard' : 'mmd');
    setShowOutline(false);
    setWireframe(false);
    setShowBones(false);
    setShowRigidBodies(false);
    setShowHeatmap(Boolean(!isViewingGlbTab && data?.compare && data?.vertexDiff?.topologyMatched));
    setShowMaterialPanel(true);
    setIsFullscreen(false);
    setHiddenMaterials({});
    setCameraPreset(null);
    setGlbMaterials([]);
    setGlbStats(null);
  }, [open, isViewingGlbTab, data?.primary.commitId, data?.compare?.commitId, data?.vertexDiff?.topologyMatched]);

  const materialList = useMemo(() => {
    if (isViewingGlbTab && glbMeshPayload) {
      return glbMaterials.map((name, idx) => ({
        materialIndex: idx,
        materialName: name,
        textureUrl: null as string | null,
        texturePath: null as string | null,
      }));
    }
    return data?.primary.submeshes ?? [];
  }, [isViewingGlbTab, glbMeshPayload, glbMaterials, data?.primary.submeshes]);

  const texturedMaterialCount = useMemo(
    () => (data?.primary.submeshes ?? []).filter((s) => Boolean(s.textureUrl)).length,
    [data?.primary.submeshes],
  );

  const toggleMaterial = (name: string) => {
    setHiddenMaterials((prev) => ({ ...prev, [name]: !prev[name] }));
  };

  const triggerCameraPreset = (view: CameraPresetView) => {
    setCameraPreset((prev) => ({ view, seq: (prev?.seq ?? 0) + 1 }));
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="3D 模型预览"
      subtitle={titleSubtitle}
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <Box className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      headerActions={
        <>
          <button
            type="button"
            onClick={() => setShowMaterialPanel((v) => !v)}
            title={showMaterialPanel ? '收起右侧材质与统计栏，扩大 3D 视口' : '展开右侧材质与统计栏'}
            className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer ${
              showMaterialPanel
                ? 'bg-[#1D2535] border-[#334463] text-[#B7D0FF]'
                : 'bg-[#141820] border-[#283042] text-[#9AA5B8] hover:text-white'
            }`}
          >
            {showMaterialPanel ? (
              <PanelRightClose className="w-3.5 h-3.5" />
            ) : (
              <PanelRightOpen className="w-3.5 h-3.5" />
            )}
            <span>{showMaterialPanel ? '收起材质栏' : '材质栏'}</span>
          </button>
          <button
            type="button"
            onClick={() => setIsFullscreen((f) => !f)}
            title={isFullscreen ? '退出全屏预览' : '切换全屏 3D 预览'}
            className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer ${
              isFullscreen
                ? 'bg-[#223250] border-[#4F8CFF]/60 text-[#A8CCFF]'
                : 'bg-[#141820] border-[#283042] text-[#CBD3E1] hover:text-white hover:border-[#394560]'
            }`}
          >
            {isFullscreen ? (
              <Minimize2 className="w-3.5 h-3.5" />
            ) : (
              <Maximize2 className="w-3.5 h-3.5" />
            )}
            <span>{isFullscreen ? '退出全屏' : '全屏'}</span>
          </button>
        </>
      }
      fullscreen={isFullscreen}
      dialogClassName="w-[95vw] max-w-[1720px] h-[90vh] max-h-[92vh]"
      bodyClassName="flex-1 min-h-0 flex flex-col overflow-hidden p-3.5"
      footer={
        <div className="w-full flex flex-wrap items-center justify-between gap-2">
          <span
            data-testid="preview3d-disclaimer"
            className="text-[11px] text-[#7E899E]"
          >
            支持 MMD 贴图、Toon、SPA/SPH 与描边近似预览；高级 MME 特效、驱动器与动态物理需在 MMD/PE 实测。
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
      <div className="flex-1 min-h-0 flex flex-col gap-2.5">
        {/* Headless-safe Source Switcher: 源 BL (GLB) <-> 关联 PMX 影子 <-> 当前 PMX */}
        {previewSources &&
          (previewSources.blendFiles.length > 0 ||
            previewSources.linkedShadows.length > 0 ||
            previewSources.pmxFiles.length > 0) && (
            <div
              data-testid="preview3d-source-switcher"
              className="shrink-0 flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-xl bg-[#10141E] border border-[#28334A]"
            >
              <div className="flex flex-wrap items-center gap-1.5">
                {primaryBlend && (
                  <button
                    type="button"
                    data-testid="source-tab-blend-glb"
                    onClick={() => onSelectSourceTab?.('blend_glb')}
                    className={`h-7 px-2.5 rounded-lg border text-[11.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer transition ${
                      effectiveSourceTab === 'blend_glb'
                        ? 'bg-cyan-500/20 border-cyan-400/55 text-cyan-100'
                        : 'bg-[#161C27] border-[#293246] text-[#A8B4CA] hover:text-white'
                    }`}
                  >
                    <span>源 BL (GLB)</span>
                    <span
                      className={`w-1.5 h-1.5 rounded-full ${
                        primaryBlend.glbPreview ? 'bg-emerald-400' : 'bg-amber-400'
                      }`}
                    />
                  </button>
                )}

                {previewSources.linkedShadows.length > 0 && (
                  <button
                    type="button"
                    data-testid="source-tab-linked-shadow"
                    onClick={() =>
                      onSelectSourceTab?.('linked_shadow', primaryShadow ?? undefined)
                    }
                    className={`h-7 px-2.5 rounded-lg border text-[11.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer transition ${
                      effectiveSourceTab === 'linked_shadow'
                        ? 'bg-violet-500/20 border-violet-400/55 text-violet-100'
                        : 'bg-[#161C27] border-[#293246] text-[#A8B4CA] hover:text-white'
                    }`}
                  >
                    <span>关联 PMX 影子</span>
                    {previewSources.linkedShadows.some(
                      (s) => s.driftStatus === 'base_updated',
                    ) && (
                      <span
                        title="源工程已更新·待重导 PMX"
                        className="w-1.5 h-1.5 rounded-full bg-amber-400"
                      />
                    )}
                  </button>
                )}

                {previewSources.pmxFiles.length > 0 && (
                  <button
                    type="button"
                    data-testid="source-tab-current-pmx"
                    onClick={() => onSelectSourceTab?.('current_pmx')}
                    className={`h-7 px-2.5 rounded-lg border text-[11.5px] font-medium inline-flex items-center gap-1.5 cursor-pointer transition ${
                      effectiveSourceTab === 'current_pmx'
                        ? 'bg-[#25324A] border-[#4F8CFF]/60 text-[#B8D3FF]'
                        : 'bg-[#161C27] border-[#293246] text-[#A8B4CA] hover:text-white'
                    }`}
                  >
                    <span>当前 PMX</span>
                  </button>
                )}
              </div>

              <div className="flex items-center gap-2 text-[11px]">
                {effectiveSourceTab === 'blend_glb' &&
                  primaryBlend?.glbPreview &&
                  previewSources.canGenerateGlbOnServer &&
                  onGenerateGlb && (
                    <button
                      type="button"
                      disabled={generatingGlb}
                      onClick={() =>
                        void onGenerateGlb(previewSources.commitId, primaryBlend.fileId)
                      }
                      className="h-6.5 px-2.5 rounded-md bg-[#182336] hover:bg-[#22324D] border border-cyan-500/35 text-cyan-200 inline-flex items-center gap-1 cursor-pointer disabled:opacity-45"
                    >
                      {generatingGlb && <Loader2 className="w-3 h-3 animate-spin" />}
                      <span>重新生成 GLB</span>
                    </button>
                  )}
                {effectiveSourceTab === 'blend_glb' && primaryBlend?.glbPreview && (
                  <span className="font-mono-num text-[#8794AB]">
                    GLB · {formatBytes(primaryBlend.glbPreview.fileSize)}
                  </span>
                )}
                {effectiveSourceTab === 'linked_shadow' && primaryShadow && (
                  <span className="font-mono-num text-violet-200">
                    {primaryShadow.assetName ? `${primaryShadow.assetName} · ` : ''}
                    {primaryShadow.branchName}
                    {primaryShadow.shadowVersionLabel ? ` (${primaryShadow.shadowVersionLabel})` : ''}
                  </span>
                )}
              </div>
            </div>
          )}

        {/* Control Toolbar Row 1: Layout + Shading Mode + Overlays */}
        <div className="shrink-0 flex flex-wrap items-center justify-between gap-2 p-2.5 rounded-xl bg-[#0F1218] border border-[#242B39]">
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

          {/* Shading Mode Switcher (MMD 卡通 | 贴图标准 | 素模白模) */}
          <div
            aria-label="着色模式切换"
            className="flex items-center gap-1 bg-[#161B24] p-1 rounded-lg border border-[#242B39]"
          >
            <Palette className="w-3.5 h-3.5 text-[#7EA8F8] ml-1.5 mr-0.5 shrink-0" />
            {SHADING_OPTIONS.map((opt) => (
              <button
                key={opt.key}
                type="button"
                title={opt.title}
                onClick={() => {
                  setShadingMode(opt.key);
                  if (showHeatmap) setShowHeatmap(false);
                }}
                className={`px-2.5 py-1 rounded text-[11.5px] font-medium cursor-pointer transition ${
                  shadingMode === opt.key && !showHeatmap
                    ? 'bg-[#25324A] text-[#9AC0FF]'
                    : 'text-[#8E98AC] hover:text-white'
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          {/* Overlay Toggles */}
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={shadingMode !== 'mmd' || showHeatmap}
              onClick={() => setShowOutline((o) => !o)}
              title="切换 MMD 卡通外轮廓描边（按 PMX 材质 edgeEnabled / edgeScale 渲染）"
              className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed ${
                showOutline && shadingMode === 'mmd' && !showHeatmap
                  ? 'bg-pink-500/20 border-pink-400/50 text-pink-200'
                  : 'bg-[#161B24] border-[#293142] text-[#A2ACB9]'
              }`}
            >
              <PenTool className="w-3.5 h-3.5" />
              <span>描边</span>
            </button>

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

        {/* Control Toolbar Row 2: Camera Presets & Texture Status */}
        <div className="shrink-0 flex flex-wrap items-center justify-between gap-2 px-3 py-1.5 rounded-xl bg-[#10131A] border border-[#222836]">
          <div aria-label="快捷视角切换" className="flex items-center gap-1.5">
            <span className="text-[11px] text-[#7D879B] flex items-center gap-1 mr-1">
              <Camera className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>视角</span>
            </span>
            {CAMERA_PRESETS.map((preset) => (
              <button
                key={preset.key}
                type="button"
                onClick={() => triggerCameraPreset(preset.key)}
                className={`h-6.5 px-2.5 rounded-md border text-[11px] font-medium flex items-center gap-1 transition cursor-pointer ${
                  cameraPreset?.view === preset.key
                    ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#9EC3FF]'
                    : 'bg-[#161B24] border-[#272F40] text-[#B6C0D2] hover:text-white hover:border-[#37435C]'
                }`}
              >
                {preset.key === 'reset' && <RotateCcw className="w-3 h-3" />}
                <span>{preset.label}</span>
              </button>
            ))}
          </div>

          {!isViewingGlbTab && data && (
            <div className="text-[11px] font-mono-num text-[#8792A7]">
              已匹配贴图材质 {texturedMaterialCount} / {data.primary.submeshes.length}
              <span className="mx-1.5 text-[#4B5467]">·</span>
              坐标系：PMX(LH) → Three.js(RH 正面朝前)
            </div>
          )}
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

        {loading || previewSourcesLoading ? (
          <div className="flex-1 flex flex-col items-center justify-center gap-2.5 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
            <span className="text-[12.5px]">
              {previewSourcesLoading
                ? '正在读取 3D 预览源与 GLB 缓存状态…'
                : '正在读取模型并在本机解析几何、材质和骨架…'}
            </span>
          </div>
        ) : isViewingGlbTab && primaryBlend && !primaryBlend.glbPreview ? (
          <div
            data-testid="preview3d-glb-missing-card"
            className="flex-1 flex flex-col items-center justify-center gap-3 rounded-xl bg-[#0F1218] border border-dashed border-[#2F3B52] p-6 text-center"
          >
            <Box className="w-8 h-8 text-cyan-400/80" />
            <div className="text-[14px] font-semibold text-[#E8EDF7]">
              尚未生成该 .blend 版本的 GLB 3D 预览
            </div>
            <div className="text-[12px] text-[#98A6BD] max-w-md leading-relaxed">
              {previewSources?.canGenerateGlbOnServer
                ? `可在当前桌面客户端一键生成轻量 GLB 预览侧车（${primaryBlend.fileName}），不会修改原 .blend 文件，推送 NAS 时将自动同步。`
                : '当前服务器/浏览器环境不运行 Blender。请在 Windows 客户端生成并推送 GLB 预览，或直接切换到关联 PMX 影子查看。'}
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
              {previewSources?.canGenerateGlbOnServer && onGenerateGlb && (
                <button
                  type="button"
                  data-testid="generate-blend-glb-btn"
                  disabled={generatingGlb}
                  onClick={() =>
                    void onGenerateGlb(previewSources.commitId, primaryBlend.fileId)
                  }
                  className="h-8.5 px-4 rounded-lg bg-cyan-600 hover:bg-cyan-500 disabled:opacity-45 text-[12.5px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                >
                  {generatingGlb && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
                  <span>
                    {generatingGlb ? '正在通过 Blender 生成 GLB...' : '生成 .blend 3D 预览 (GLB)'}
                  </span>
                </button>
              )}
              {primaryShadow && primaryShadow.hasPmx && (
                <button
                  type="button"
                  data-testid="switch-to-shadow-from-missing-glb"
                  onClick={() => onSelectSourceTab?.('linked_shadow', primaryShadow)}
                  className="h-8.5 px-4 rounded-lg bg-violet-600 hover:bg-violet-500 text-[12.5px] font-semibold text-white inline-flex items-center gap-1.5 cursor-pointer"
                >
                  <span>切换到关联 PMX 影子</span>
                </button>
              )}
            </div>
          </div>
        ) : activePrimaryMesh ? (
          <div className="flex-1 min-h-0 flex flex-col lg:flex-row gap-3 overflow-hidden">
            {/* Main 3D Viewport(s) */}
            <div className="flex-1 min-w-0 min-h-0 flex flex-col sm:flex-row gap-3">
              <Suspense
                fallback={
                  <div className="flex-1 min-h-[320px] h-full rounded-xl bg-[#0D1016] border border-[#242B39] flex items-center justify-center text-[12.5px] text-[#8892A6] gap-2">
                    <Loader2 className="w-4 h-4 animate-spin text-[#5E9BFF]" />
                    <span>正在加载 Three.js 3D 渲染器...</span>
                  </div>
                }
              >
                <LazyModelViewer3D
                  mesh={activePrimaryMesh}
                  overlayMesh={layoutMode === 'overlay' && !isViewingGlbTab ? data?.compare : null}
                  vertexDiff={isViewingGlbTab ? null : data?.vertexDiff}
                  wireframe={wireframe}
                  showBones={showBones}
                  showRigidBodies={showRigidBodies}
                  showHeatmap={showHeatmap && topologyMatched}
                  shadingMode={shadingMode}
                  showOutline={showOutline}
                  cameraPreset={cameraPreset}
                  hiddenMaterials={hiddenMaterials}
                  externalCamera={layoutMode === 'dual' && !isViewingGlbTab ? syncedCameraA : null}
                  onCameraChange={layoutMode === 'dual' && !isViewingGlbTab ? setSyncedCameraB : undefined}
                  onGlbMaterialsLoaded={isViewingGlbTab ? setGlbMaterials : undefined}
                  onGlbStatsLoaded={isViewingGlbTab ? setGlbStats : undefined}
                  label={`${activePrimaryMesh.versionLabel ?? '当前'} · ${activePrimaryMesh.fileName}`}
                />

                {layoutMode === 'dual' && !isViewingGlbTab && data?.compare && (
                  <LazyModelViewer3D
                    mesh={data.compare}
                    wireframe={wireframe}
                    showBones={showBones}
                    showRigidBodies={showRigidBodies}
                    showHeatmap={false}
                    shadingMode={shadingMode}
                    showOutline={showOutline}
                    cameraPreset={cameraPreset}
                    hiddenMaterials={hiddenMaterials}
                    externalCamera={syncedCameraB}
                    onCameraChange={setSyncedCameraA}
                    label={`${data.compare.versionLabel ?? '对比'} · ${data.compare.fileName}`}
                  />
                )}
              </Suspense>
            </div>

            {/* Right Material Visibility & Telemetry Sidebar (collapsible) */}
            {showMaterialPanel && (
              <div
                data-testid="preview3d-material-panel"
                className="w-full lg:w-[264px] shrink-0 rounded-xl bg-[#0F1218] border border-[#242B39] p-3 flex flex-col gap-3 min-h-0 max-h-[260px] lg:max-h-none"
              >
              <div className="space-y-1">
                <div className="text-[11.5px] font-semibold text-[#DDE4F0]">模型结构概览</div>
                <div className="text-[11px] font-mono-num text-[#8C96A8] space-y-0.5">
                  <div>
                    顶点：{formatNumber(activePrimaryMesh.vertexCount)} · 面：
                    {formatNumber(activePrimaryMesh.faceCount)}
                  </div>
                  <div>
                    材质：{materialList.length} · 骨骼：{activePrimaryMesh.bones.length} ·
                    刚体：{activePrimaryMesh.rigidBodies.length}
                  </div>
                </div>
              </div>

              {!isViewingGlbTab && data?.vertexDiff && data.vertexDiff.topologyMatched && (
                <div className="p-2 rounded-lg bg-[#161B24] border border-[#262E40] text-[11px] space-y-1">
                  <div className="font-semibold text-[#DCE2EE]">逐点变化分布</div>
                  <div className="flex items-center justify-between text-rose-300 font-mono-num">
                    <span>● 位置位移</span>
                    <span>{formatNumber(data.vertexDiff.positionChangedCount)}</span>
                  </div>
                  <div className="flex items-center justify-between text-amber-300 font-mono-num">
                    <span>● 权重变化</span>
                    <span>{formatNumber(data.vertexDiff.weightChangedCount)}</span>
                  </div>
                </div>
              )}

              <div className="flex-1 min-h-0 flex flex-col">
                <div className="flex items-center justify-between mb-1.5">
                  <span className="text-[11.5px] font-semibold text-[#DDE4F0]">
                    材质显隐 ({materialList.length})
                  </span>
                  {Object.values(hiddenMaterials).some(Boolean) && (
                    <button
                      type="button"
                      onClick={() => setHiddenMaterials({})}
                      className="text-[10.5px] text-[#7CA8FF] hover:underline cursor-pointer"
                    >
                      全部显示
                    </button>
                  )}
                </div>
                <div className="flex-1 overflow-y-auto space-y-1 pr-1">
                  {materialList.map((sub) => {
                    const hidden = Boolean(hiddenMaterials[sub.materialName]);
                    return (
                      <button
                        key={`${sub.materialIndex}-${sub.materialName}`}
                        type="button"
                        onClick={() => toggleMaterial(sub.materialName)}
                        className={`w-full px-2 py-1.5 rounded-lg border text-left flex items-center justify-between gap-2 text-[11.5px] transition cursor-pointer ${
                          hidden
                            ? 'bg-[#12151C] border-[#202633] text-[#667084] line-through'
                            : 'bg-[#161B24] border-[#262E3F] text-[#DCE2EE] hover:border-[#3A4660]'
                        }`}
                      >
                        <span className="flex items-center gap-1.5 min-w-0">
                          <span className="truncate font-mono-num">{sub.materialName}</span>
                          {sub.textureUrl && (
                            <span
                              title={sub.texturePath || '已绑定贴图'}
                              className="w-1.5 h-1.5 rounded-full bg-emerald-400 shrink-0"
                            />
                          )}
                        </span>
                        {hidden ? (
                          <EyeOff className="w-3.5 h-3.5 shrink-0 text-[#667084]" />
                        ) : (
                          <Eye className="w-3.5 h-3.5 shrink-0 text-[#7CA8FF]" />
                        )}
                      </button>
                    );
                  })}
                </div>
              </div>
              </div>
            )}
          </div>
        ) : (
          <div className="flex-1 flex items-center justify-center text-[12.5px] text-[#7D879B]">
            暂无可预览的 3D 几何数据
          </div>
        )}
      </div>
    </ModalShell>
  );
}
