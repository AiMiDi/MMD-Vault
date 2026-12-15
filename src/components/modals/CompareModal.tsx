import { useEffect, useState } from 'react';
import {
  ArrowLeftRight,
  Box,
  FileDiff,
  GitCompareArrows,
  Layers,
  Loader2,
  SlidersHorizontal,
} from 'lucide-react';
import type {
  DiffMetric,
  RigidBodyParamChange,
  VersionCompareResponse,
  VersionRecord,
} from '../../types/models';
import { FILE_ROLE_META, formatBytes, formatNumber, shortHash } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface CompareModalProps {
  open: boolean;
  onClose: () => void;
  variantName: string;
  versions: VersionRecord[];
  fromVersionId: string;
  toVersionId: string;
  onChangePair: (fromId: string, toId: string) => void;
  compareResult: VersionCompareResponse | null;
  loading: boolean;
  error: string | null;
  onOpenPreview3dCompare?: (fromId: string, toId: string) => void;
}

function DeltaPill({ metric }: { metric: DiffMetric }) {
  if (metric.delta === 0) {
    return (
      <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-slate-500/12 text-[#8E98AB] text-[11.5px] font-mono-num">
        无变化
      </span>
    );
  }
  const positive = metric.delta > 0;
  return (
    <span
      className={`inline-flex items-center px-2 py-0.5 rounded-md text-[11.5px] font-mono-num font-semibold ${
        positive
          ? 'bg-emerald-500/15 text-emerald-300 border border-emerald-500/30'
          : 'bg-rose-500/15 text-rose-300 border border-rose-500/30'
      }`}
    >
      {positive ? `+${formatNumber(metric.delta)}` : formatNumber(metric.delta)}
    </span>
  );
}

export function CompareModal({
  open,
  onClose,
  variantName,
  versions,
  fromVersionId,
  toVersionId,
  onChangePair,
  compareResult,
  loading,
  error,
  onOpenPreview3dCompare,
}: CompareModalProps) {
  const [activeTab, setActiveTab] = useState<'pmx' | 'files'>('pmx');
  const [onlyChangedFiles, setOnlyChangedFiles] = useState(true);

  useEffect(() => {
    if (open) setActiveTab('pmx');
  }, [open]);

  const pmxDiff = compareResult?.pmxDiff ?? null;
  const fromVer =
    compareResult?.fromVersion ?? versions.find((v) => v.id === fromVersionId) ?? null;
  const toVer =
    compareResult?.toVersion ?? versions.find((v) => v.id === toVersionId) ?? null;

  const visibleFileDiffs = (compareResult?.fileDiffs ?? []).filter((f) =>
    onlyChangedFiles ? f.status !== 'unchanged' : true,
  );

  const textureBeforeCount = pmxDiff?.textures?.before ?? fromVer?.pmxStats?.textureCount ?? 0;
  const textureAfterCount = pmxDiff?.textures?.after ?? toVer?.pmxStats?.textureCount ?? 0;
  const texAdded = pmxDiff?.addedTextures.length ?? 0;
  const texRemoved = pmxDiff?.removedTextures.length ?? 0;
  const texModified = pmxDiff?.modifiedTextures.length ?? 0;

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="PMX 与版本差异对比"
      subtitle={variantName}
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          <GitCompareArrows className="w-4 h-4 text-[#5E9BFF]" />
        </div>
      }
      maxWidthClass="max-w-4xl"
      footer={
        <div className="flex items-center gap-2">
          {onOpenPreview3dCompare && fromVersionId && toVersionId && fromVersionId !== toVersionId && (
            <button
              type="button"
              onClick={() => onOpenPreview3dCompare(fromVersionId, toVersionId)}
              className="h-8.5 px-3.5 rounded-lg bg-[#1A2842] hover:bg-[#233659] border border-[#3B5E99] text-[12.5px] font-medium text-[#A9CCFF] flex items-center gap-1.5 transition cursor-pointer"
            >
              <Box className="w-3.5 h-3.5 text-[#6AA3FF]" />
              <span>3D 同步对比</span>
            </button>
          )}
          <button
            type="button"
            onClick={onClose}
            className="h-8.5 px-4 rounded-lg bg-[#232A38] hover:bg-[#2B3446] text-[12.5px] font-medium text-white transition cursor-pointer"
          >
            关闭
          </button>
        </div>
      }
    >
      <div className="space-y-4">
        {/* Side-by-side Version Selector */}
        <div className="p-3 rounded-xl bg-[#0F1218] border border-[#252C3A] flex flex-wrap sm:flex-nowrap items-center gap-2.5">
          <div className="flex-1 min-w-[180px]">
            <div className="text-[10.5px] text-[#7A8499] mb-1">基准版本 A（旧）</div>
            <select
              value={fromVersionId}
              onChange={(e) => onChangePair(e.target.value, toVersionId)}
              className="w-full h-8.5 px-2.5 rounded-lg bg-[#171B24] border border-[#2C3446] text-[12.5px] text-[#ECEEF2] focus:outline-none focus:border-[#4F8CFF] cursor-pointer"
            >
              {versions.map((v) => (
                <option key={v.id} value={v.id} className="bg-[#171B24]">
                  {v.versionLabel} ({v.branchName}) — {v.message.slice(0, 26)}
                </option>
              ))}
            </select>
          </div>

          <button
            type="button"
            onClick={() => onChangePair(toVersionId, fromVersionId)}
            title="交换对比方向"
            className="mt-4 p-2 rounded-lg bg-[#1B212E] hover:bg-[#252D3E] border border-[#2C3548] text-[#9EB2D8] hover:text-white transition cursor-pointer shrink-0"
          >
            <ArrowLeftRight className="w-4 h-4" />
          </button>

          <div className="flex-1 min-w-[180px]">
            <div className="text-[10.5px] text-[#7A8499] mb-1">目标版本 B（新）</div>
            <select
              value={toVersionId}
              onChange={(e) => onChangePair(fromVersionId, e.target.value)}
              className="w-full h-8.5 px-2.5 rounded-lg bg-[#171B24] border border-[#2C3446] text-[12.5px] text-[#ECEEF2] focus:outline-none focus:border-[#4F8CFF] cursor-pointer"
            >
              {versions.map((v) => (
                <option key={v.id} value={v.id} className="bg-[#171B24]">
                  {v.versionLabel} ({v.branchName}) — {v.message.slice(0, 26)}
                </option>
              ))}
            </select>
          </div>
        </div>

        {/* Tabs */}
        <div className="flex items-center justify-between border-b border-[#242A37]">
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => setActiveTab('pmx')}
              className={`px-3.5 py-2 text-[12.5px] font-medium border-b-2 transition flex items-center gap-1.5 cursor-pointer ${
                activeTab === 'pmx'
                  ? 'border-[#4F8CFF] text-[#9BC0FF]'
                  : 'border-transparent text-[#8892A6] hover:text-[#DCE2EE]'
              }`}
            >
              <Layers className="w-3.5 h-3.5" />
              <span>PMX 结构差异</span>
            </button>
            <button
              type="button"
              onClick={() => setActiveTab('files')}
              className={`px-3.5 py-2 text-[12.5px] font-medium border-b-2 transition flex items-center gap-1.5 cursor-pointer ${
                activeTab === 'files'
                  ? 'border-[#4F8CFF] text-[#9BC0FF]'
                  : 'border-transparent text-[#8892A6] hover:text-[#DCE2EE]'
              }`}
            >
              <FileDiff className="w-3.5 h-3.5" />
              <span>
                文件与贴图变更 (
                {(compareResult?.summary.added ?? 0) +
                  (compareResult?.summary.removed ?? 0) +
                  (compareResult?.summary.modified ?? 0)}
                )
              </span>
            </button>
          </div>

          {activeTab === 'files' && (
            <label className="flex items-center gap-1.5 text-[11.5px] text-[#97A2B6] pb-1 cursor-pointer">
              <input
                type="checkbox"
                checked={onlyChangedFiles}
                onChange={(e) => setOnlyChangedFiles(e.target.checked)}
                className="accent-[#4F8CFF] cursor-pointer"
              />
              <span>仅显示有变更文件</span>
            </label>
          )}
        </div>

        {/* Body */}
        {loading ? (
          <div className="py-16 flex flex-col items-center justify-center gap-2.5 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
            <span className="text-[12.5px]">正在解析 PMX 二进制结构并计算 BLAKE3 差异...</span>
          </div>
        ) : error ? (
          <div className="p-4 rounded-xl bg-rose-500/10 border border-rose-500/30 text-rose-200 text-[12.5px]">
            对比失败：{error}
          </div>
        ) : activeTab === 'pmx' ? (
          pmxDiff ? (
            <div className="space-y-4">
              {/* Exact PMX Comparison Table */}
              <div className="rounded-xl overflow-hidden border border-[#262D3B] bg-[#0F1218]">
                <table className="w-full text-left border-collapse">
                  <thead>
                    <tr className="bg-[#171C25] border-b border-[#252C3A] text-[11.5px] text-[#8D97AA]">
                      <th className="py-2.5 px-4 font-semibold">项目</th>
                      <th className="py-2.5 px-4 font-semibold font-mono-num">
                        版本 A ({fromVer?.versionLabel ?? 'A'})
                      </th>
                      <th className="py-2.5 px-4 font-semibold font-mono-num">
                        版本 B ({toVer?.versionLabel ?? 'B'})
                      </th>
                      <th className="py-2.5 px-4 font-semibold">变化</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[#1D222E] text-[12.5px]">
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">顶点</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {formatNumber(pmxDiff.vertices.before)}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {formatNumber(pmxDiff.vertices.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        <DeltaPill metric={pmxDiff.vertices} />
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">材质</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {formatNumber(pmxDiff.materials.before)}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {formatNumber(pmxDiff.materials.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        <DeltaPill metric={pmxDiff.materials} />
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">骨骼</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {formatNumber(pmxDiff.bones.before)}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {formatNumber(pmxDiff.bones.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        <DeltaPill metric={pmxDiff.bones} />
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">刚体</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {formatNumber(pmxDiff.rigidBodies.before)}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {formatNumber(pmxDiff.rigidBodies.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        <DeltaPill metric={pmxDiff.rigidBodies} />
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">Joint</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {formatNumber(pmxDiff.joints.before)}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {formatNumber(pmxDiff.joints.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        <DeltaPill metric={pmxDiff.joints} />
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">权重</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#8A94A6]">按顶点绑定比对</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#8A94A6]">
                        表情 {formatNumber(pmxDiff.morphs.before)} →{' '}
                        {formatNumber(pmxDiff.morphs.after)}
                      </td>
                      <td className="py-2.5 px-4">
                        {pmxDiff.modifiedWeightVertices > 0 ? (
                          <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-amber-500/15 border border-amber-500/35 text-amber-300 text-[11.5px] font-mono-num font-semibold">
                            {formatNumber(pmxDiff.modifiedWeightVertices)} 个顶点修改
                          </span>
                        ) : (
                          <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-slate-500/12 text-[#8E98AB] text-[11.5px]">
                            无变化
                          </span>
                        )}
                      </td>
                    </tr>
                    <tr className="hover:bg-[#141922]">
                      <td className="py-2.5 px-4 font-medium text-[#E8ECF5]">贴图</td>
                      <td className="py-2.5 px-4 font-mono-num text-[#B5C0D3]">
                        {textureBeforeCount > 0 ? `${textureBeforeCount} 张` : '—'}
                      </td>
                      <td className="py-2.5 px-4 font-mono-num text-[#E8ECF5]">
                        {textureAfterCount > 0 ? `${textureAfterCount} 张` : '—'}
                      </td>
                      <td className="py-2.5 px-4">
                        {texModified === 0 && texAdded === 0 && texRemoved === 0 ? (
                          <span className="inline-flex items-center px-2 py-0.5 rounded-md bg-slate-500/12 text-[#8E98AB] text-[11.5px]">
                            无变化
                          </span>
                        ) : (
                          <div className="flex flex-wrap items-center gap-1.5">
                            {texModified > 0 && (
                              <span className="px-2 py-0.5 rounded-md bg-amber-500/15 border border-amber-500/35 text-amber-300 text-[11.5px] font-mono-num font-semibold">
                                {texModified} 张修改
                              </span>
                            )}
                            {texAdded > 0 && (
                              <span className="px-2 py-0.5 rounded-md bg-emerald-500/15 border border-emerald-500/30 text-emerald-300 text-[11.5px] font-mono-num font-semibold">
                                +{texAdded} 新增
                              </span>
                            )}
                            {texRemoved > 0 && (
                              <span className="px-2 py-0.5 rounded-md bg-rose-500/15 border border-rose-500/30 text-rose-300 text-[11.5px] font-mono-num font-semibold">
                                -{texRemoved} 移除
                              </span>
                            )}
                          </div>
                        )}
                      </td>
                    </tr>
                  </tbody>
                </table>
              </div>

              {/* Added/Removed Bones & Rigid Bodies */}
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2">
                  <div className="text-[12px] font-semibold text-[#DDE4F0]">
                    骨骼增删明细 (+{pmxDiff.addedBones.length} / -{pmxDiff.removedBones.length})
                  </div>
                  {pmxDiff.addedBones.length === 0 && pmxDiff.removedBones.length === 0 ? (
                    <div className="text-[11.5px] text-[#758094]">骨骼列表无增删变化</div>
                  ) : (
                    <div className="max-h-36 overflow-y-auto flex flex-wrap gap-1.5">
                      {pmxDiff.addedBones.map((b) => (
                        <span
                          key={`add-b-${b}`}
                          className="px-2 py-0.5 rounded bg-emerald-500/12 border border-emerald-500/30 text-emerald-300 text-[11px] font-mono-num"
                        >
                          + {b}
                        </span>
                      ))}
                      {pmxDiff.removedBones.map((b) => (
                        <span
                          key={`rem-b-${b}`}
                          className="px-2 py-0.5 rounded bg-rose-500/12 border border-rose-500/30 text-rose-300 text-[11px] font-mono-num"
                        >
                          - {b}
                        </span>
                      ))}
                    </div>
                  )}
                </div>

                <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2">
                  <div className="text-[12px] font-semibold text-[#DDE4F0]">
                    刚体增删明细 (+{pmxDiff.addedRigidBodies.length} / -
                    {pmxDiff.removedRigidBodies.length})
                  </div>
                  {pmxDiff.addedRigidBodies.length === 0 &&
                  pmxDiff.removedRigidBodies.length === 0 ? (
                    <div className="text-[11.5px] text-[#758094]">刚体列表无增删变化</div>
                  ) : (
                    <div className="max-h-36 overflow-y-auto flex flex-wrap gap-1.5">
                      {pmxDiff.addedRigidBodies.map((rb) => (
                        <span
                          key={`add-rb-${rb}`}
                          className="px-2 py-0.5 rounded bg-emerald-500/12 border border-emerald-500/30 text-emerald-300 text-[11px] font-mono-num"
                        >
                          + {rb}
                        </span>
                      ))}
                      {pmxDiff.removedRigidBodies.map((rb) => (
                        <span
                          key={`rem-rb-${rb}`}
                          className="px-2 py-0.5 rounded bg-rose-500/12 border border-rose-500/30 text-rose-300 text-[11px] font-mono-num"
                        >
                          - {rb}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              </div>

              {/* Modified Rigid Body Physics Parameters */}
              <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2.5">
                <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[#DDE4F0]">
                  <SlidersHorizontal className="w-3.5 h-3.5 text-amber-400" />
                  <span>
                    刚体物理参数变更 ({pmxDiff.modifiedRigidBodyParams.length} 项)
                  </span>
                </div>

                {pmxDiff.modifiedRigidBodyParams.length === 0 ? (
                  <div className="text-[11.5px] text-[#758094]">
                    同名刚体的质量、阻尼、碰撞组及摩擦系数均未发生变化
                  </div>
                ) : (
                  <div className="max-h-44 overflow-y-auto space-y-2">
                    {pmxDiff.modifiedRigidBodyParams.map((item) => (
                      <div
                        key={item.name}
                        className="rounded-lg bg-[#151A23] border border-[#232A38] px-3 py-2 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-1.5"
                      >
                        <span className="text-[12px] font-medium text-[#E8EDF7] font-mono-num">
                          {item.name}
                        </span>
                        <div className="flex flex-wrap gap-1.5">
                          {item.changes.map((chg, idx) => {
                            if (typeof chg === 'string') {
                              return (
                                <span
                                  key={idx}
                                  className="px-2 py-0.5 rounded bg-amber-500/12 border border-amber-500/30 text-amber-200 text-[11px] font-mono-num"
                                >
                                  {chg}
                                </span>
                              );
                            }
                            const c = chg as RigidBodyParamChange;
                            return (
                              <span
                                key={idx}
                                className="px-2 py-0.5 rounded bg-amber-500/12 border border-amber-500/30 text-amber-200 text-[11px] font-mono-num"
                              >
                                {c.field}: <span className="opacity-70">{c.before}</span> →{' '}
                                <strong className="text-amber-300">{c.after}</strong>
                              </span>
                            );
                          })}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>
          ) : (
            <div className="py-10 text-center rounded-xl bg-[#0F1218] border border-[#242A36] space-y-1.5">
              <div className="text-[13px] font-medium text-[#CBD3E1]">
                所选版本中未同时包含可解析的 .pmx 文件
              </div>
              <p className="text-[12px] text-[#7C869B]">
                请切换至「文件与贴图变更」标签页查看 BLAKE3 文件级差异。
              </p>
            </div>
          )
        ) : (
          /* File & Texture Diff Tab */
          <div className="rounded-xl overflow-hidden border border-[#262D3B] bg-[#0F1218]">
            {visibleFileDiffs.length === 0 ? (
              <div className="py-10 text-center text-[12.5px] text-[#7D879B]">
                两个版本间没有文件差异
              </div>
            ) : (
              <div className="max-h-[420px] overflow-y-auto divide-y divide-[#1D222E]">
                {visibleFileDiffs.map((fd) => {
                  const roleMeta = FILE_ROLE_META[fd.role];
                  const statusBadge =
                    fd.status === 'added'
                      ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30'
                      : fd.status === 'removed'
                        ? 'bg-rose-500/15 text-rose-300 border-rose-500/30'
                        : fd.status === 'modified'
                          ? 'bg-amber-500/15 text-amber-300 border-amber-500/30'
                          : 'bg-slate-500/12 text-[#8E98AB] border-slate-500/20';
                  const statusLabel =
                    fd.status === 'added'
                      ? '新增'
                      : fd.status === 'removed'
                        ? '移除'
                        : fd.status === 'modified'
                          ? '修改'
                          : '未变';

                  return (
                    <div
                      key={`${fd.status}-${fd.relPath}`}
                      className="px-3.5 py-2.5 flex items-center justify-between gap-3 hover:bg-[#151A23]"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <span
                          className={`px-1.5 py-0.5 rounded border text-[10px] font-semibold shrink-0 ${statusBadge}`}
                        >
                          {statusLabel}
                        </span>
                        <span
                          className={`px-1.5 py-0.5 rounded border text-[10px] font-mono-num font-semibold shrink-0 ${roleMeta.pillClass}`}
                        >
                          {roleMeta.code}
                        </span>
                        <span
                          className="text-[12px] font-mono-num text-[#DCE3F0] truncate"
                          title={fd.relPath}
                        >
                          {fd.relPath}
                        </span>
                      </div>
                      <div className="flex items-center gap-3 shrink-0 text-[11px] font-mono-num text-[#8792A7]">
                        <span>
                          {fd.beforeSize != null ? formatBytes(fd.beforeSize) : '—'} →{' '}
                          {fd.afterSize != null ? formatBytes(fd.afterSize) : '—'}
                        </span>
                        <span className="hidden sm:inline text-[#6E788C]">
                          {shortHash(fd.beforeHash, 6)} → {shortHash(fd.afterHash, 6)}
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </ModalShell>
  );
}
