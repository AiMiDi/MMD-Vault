import { useEffect, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  Camera,
  CheckCircle2,
  Loader2,
  ShieldAlert,
  Sparkles,
  XCircle,
} from 'lucide-react';
import type {
  CommitManifestFile,
  CompatibilityPreviewRequest,
  CompatibilityPreviewResponse,
} from '../../types/models';
import { formatNumber } from '../../utils/format';
import { ModalShell } from './ModalShell';

export interface CompatFileChoice {
  commitId: string;
  versionLabel: string;
  fileId: string;
  relPath: string;
  assetName: string;
}

interface CompatibilityModalProps {
  open: boolean;
  onClose: () => void;
  pmxChoices: CompatFileChoice[];
  vmdChoices: CompatFileChoice[];
  initialPmx?: CompatFileChoice | null;
  initialVmd?: CompatFileChoice | null;
  initialResult?: CompatibilityPreviewResponse | null;
  onPreview: (req: CompatibilityPreviewRequest) => Promise<CompatibilityPreviewResponse>;
}

export function buildChoicesFromManifest(
  assetName: string,
  commitId: string,
  versionLabel: string,
  files: CommitManifestFile[],
): { pmx: CompatFileChoice[]; vmd: CompatFileChoice[] } {
  const pmx: CompatFileChoice[] = [];
  const vmd: CompatFileChoice[] = [];
  for (const f of files) {
    if (f.role === 'pmx') {
      pmx.push({ commitId, versionLabel, fileId: f.fileId, relPath: f.relPath, assetName });
    } else if (f.role === 'vmd') {
      vmd.push({ commitId, versionLabel, fileId: f.fileId, relPath: f.relPath, assetName });
    }
  }
  return { pmx, vmd };
}

export function CompatibilityModal({
  open,
  onClose,
  pmxChoices,
  vmdChoices,
  initialPmx,
  initialVmd,
  initialResult = null,
  onPreview,
}: CompatibilityModalProps) {
  const [selectedPmxKey, setSelectedPmxKey] = useState('');
  const [selectedVmdKey, setSelectedVmdKey] = useState('');
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<CompatibilityPreviewResponse | null>(initialResult);
  const [activeTab, setActiveTab] = useState<'missing' | 'warnings' | 'matched'>('missing');

  const keyOf = (c: CompatFileChoice) => `${c.commitId}::${c.fileId}`;

  useEffect(() => {
    if (!open) return;
    const defaultPmx = initialPmx ?? pmxChoices[0] ?? null;
    const defaultVmd = initialVmd ?? vmdChoices[0] ?? null;
    setSelectedPmxKey(defaultPmx ? keyOf(defaultPmx) : '');
    setSelectedVmdKey(defaultVmd ? keyOf(defaultVmd) : '');
    setError(null);
    setResult(initialResult ?? null);
    setActiveTab('missing');
  }, [open, initialPmx?.fileId, initialVmd?.fileId, pmxChoices.length, vmdChoices.length]);

  const selectedPmx = pmxChoices.find((c) => keyOf(c) === selectedPmxKey) ?? null;
  const selectedVmd = vmdChoices.find((c) => keyOf(c) === selectedVmdKey) ?? null;

  const runCheck = async () => {
    if (!selectedPmx || !selectedVmd) return;
    setLoading(true);
    setError(null);
    try {
      const res = await onPreview({
        pmxCommitId: selectedPmx.commitId,
        pmxFileId: selectedPmx.fileId,
        vmdCommitId: selectedVmd.commitId,
        vmdFileId: selectedVmd.fileId,
      });
      setResult(res);
      if (res.missingBones.length === 0 && res.missingMorphs.length === 0) {
        setActiveTab(res.warnings.length > 0 ? 'warnings' : 'matched');
      } else {
        setActiveTab('missing');
      }
    } catch (err) {
      setResult(null);
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (!open || initialResult || !selectedPmx || !selectedVmd) return;
    void runCheck();
  }, [open, selectedPmxKey, selectedVmdKey]);

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      title="PMX + VMD 动作兼容性预览 (M4L)"
      subtitle="只读结构分析：比对骨骼与表情轨道覆盖率、别名与 Shift-JIS 截断警告"
      icon={
        <div className="w-8 h-8 rounded-lg bg-sky-500/15 border border-sky-500/35 flex items-center justify-center">
          <Activity className="w-4 h-4 text-sky-400" />
        </div>
      }
      maxWidthClass="max-w-4xl"
      footer={
        <>
          <button
            type="button"
            onClick={() => void runCheck()}
            disabled={loading || !selectedPmx || !selectedVmd}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D273B] hover:bg-[#263450] disabled:opacity-45 border border-[#344A75] text-[12px] font-medium text-[#A9CAFF] flex items-center gap-1.5 cursor-pointer"
          >
            {loading && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>重新检测</span>
          </button>
          <button
            type="button"
            onClick={onClose}
            className="h-8.5 px-4 rounded-lg bg-[#232A38] hover:bg-[#2B3446] text-[12.5px] font-medium text-white cursor-pointer"
          >
            关闭
          </button>
        </>
      }
    >
      <div className="space-y-4">
        {/* Permanent Disclaimer Badge (§6.4) */}
        <div
          data-testid="compat-physics-disclaimer"
          className="px-3.5 py-2.5 rounded-xl bg-amber-500/10 border border-amber-500/35 text-[12px] text-amber-100 flex flex-wrap items-center justify-between gap-2"
        >
          <span className="flex items-center gap-2 font-medium">
            <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0" />
            <span>仅名称覆盖检查 · 物理与穿模需独立验收</span>
          </span>
          {result && (
            <span className="font-mono-num text-[11px] px-2 py-0.5 rounded bg-black/30 border border-amber-400/25 text-amber-200">
              引擎：{result.analyzerEngine}
              {result.parserBuild ? ` (${result.parserBuild})` : ''}
            </span>
          )}
        </div>

        {/* PMX & VMD Selectors */}
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 p-3 rounded-xl bg-[#0F1218] border border-[#242B39]">
          <div className="space-y-1">
            <label className="block text-[11px] text-[#838EA3]">目标模型 (PMX)</label>
            <select
              value={selectedPmxKey}
              onChange={(e) => setSelectedPmxKey(e.target.value)}
              className="w-full h-8.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2C3446] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
            >
              {pmxChoices.length === 0 ? (
                <option value="">当前版本暂无已归档 PMX 文件</option>
              ) : (
                pmxChoices.map((c) => (
                  <option key={keyOf(c)} value={keyOf(c)} className="bg-[#161B24]">
                    [{c.versionLabel}] {c.relPath}
                  </option>
                ))
              )}
            </select>
          </div>

          <div className="space-y-1">
            <label className="block text-[11px] text-[#838EA3]">测试动作 (VMD / VPD)</label>
            <select
              value={selectedVmdKey}
              onChange={(e) => setSelectedVmdKey(e.target.value)}
              className="w-full h-8.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2C3446] text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
            >
              {vmdChoices.length === 0 ? (
                <option value="">当前版本暂无已归档 VMD / VPD 文件</option>
              ) : (
                vmdChoices.map((c) => (
                  <option key={keyOf(c)} value={keyOf(c)} className="bg-[#161B24]">
                    [{c.versionLabel}] {c.relPath}
                  </option>
                ))
              )}
            </select>
          </div>
        </div>

        {error && (
          <div className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2">
            <ShieldAlert className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>兼容性分析失败：{error}</span>
          </div>
        )}

        {loading ? (
          <div className="py-12 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-sky-400" />
            <span className="text-[12.5px]">正在解析 PMX 骨骼/表情表与 VMD 轨道...</span>
          </div>
        ) : result ? (
          result.isCameraOnly || result.notApplicable ? (
            /* Pure Camera VMD: Not Applicable */
            <div
              data-testid="compat-camera-not-applicable"
              className="p-6 rounded-2xl bg-[#101520] border border-[#2A3B59] text-center space-y-2.5"
            >
              <div className="w-11 h-11 mx-auto rounded-xl bg-sky-500/15 border border-sky-400/35 flex items-center justify-center">
                <Camera className="w-5 h-5 text-sky-300" />
              </div>
              <div className="text-[14.5px] font-semibold text-[#EDF2FA]">
                纯镜头动作：不适用
              </div>
              <p className="text-[12px] text-[#96A5BF] max-w-md mx-auto leading-relaxed">
                {result.notApplicableReason ||
                  '该 VMD 文件仅包含镜头/灯光轨道，不含角色骨骼或表情关键帧，无需与模型骨骼表进行覆盖率比对。'}
              </p>
              <div className="text-[11.5px] font-mono-num text-[#7E8EA8]">
                {result.vmdFileName} · 末帧索引 {formatNumber(result.maxFrame)}
              </div>
            </div>
          ) : (
            <div className="space-y-4" data-testid="compat-result-panel">
              {/* Coverage KPI Strip */}
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                <div className="rounded-xl bg-[#10141B] border border-[#242B39] p-3.5 space-y-1.5">
                  <div className="flex items-center justify-between text-[11.5px] text-[#8B96AA]">
                    <span>骨骼名称覆盖率</span>
                    <span className="font-mono-num text-[#CBD3E1]">
                      {result.matchedBonesCount} / {result.totalVmdBones} 轨道
                    </span>
                  </div>
                  <div className="font-mono-num text-[22px] font-bold text-sky-300">
                    {result.boneCoveragePct.toFixed(1)}%
                  </div>
                  <div className="h-1.5 rounded-full bg-[#1C2230] overflow-hidden">
                    <div
                      className="h-full bg-sky-400 rounded-full"
                      style={{ width: `${Math.min(100, Math.max(0, result.boneCoveragePct))}%` }}
                    />
                  </div>
                  <div className="text-[10.5px] font-mono-num text-[#798499]">
                    骨骼关键帧总数：{formatNumber(result.totalBoneKeyframes)}
                  </div>
                </div>

                <div className="rounded-xl bg-[#10141B] border border-[#242B39] p-3.5 space-y-1.5">
                  <div className="flex items-center justify-between text-[11.5px] text-[#8B96AA]">
                    <span>表情名称覆盖率</span>
                    <span className="font-mono-num text-[#CBD3E1]">
                      {result.matchedMorphsCount} / {result.totalVmdMorphs} 轨道
                    </span>
                  </div>
                  <div className="font-mono-num text-[22px] font-bold text-emerald-300">
                    {result.morphCoveragePct.toFixed(1)}%
                  </div>
                  <div className="h-1.5 rounded-full bg-[#1C2230] overflow-hidden">
                    <div
                      className="h-full bg-emerald-400 rounded-full"
                      style={{ width: `${Math.min(100, Math.max(0, result.morphCoveragePct))}%` }}
                    />
                  </div>
                  <div className="text-[10.5px] font-mono-num text-[#798499]">
                    表情关键帧总数：{formatNumber(result.totalMorphKeyframes)}
                  </div>
                </div>

                <div className="rounded-xl bg-[#10141B] border border-[#242B39] p-3.5 space-y-1.5">
                  <div className="text-[11.5px] text-[#8B96AA]">动作摘要与状态</div>
                  <div className="font-mono-num text-[20px] font-bold text-[#EFF3FA]">
                    末帧 {formatNumber(result.maxFrame)}
                  </div>
                  <div className="flex flex-wrap gap-1.5 pt-1">
                    {result.isPose && (
                      <span className="px-1.5 py-0.5 rounded bg-purple-500/15 text-purple-200 text-[10.5px]">
                        VPD 静态姿势
                      </span>
                    )}
                    <span className="px-1.5 py-0.5 rounded bg-rose-500/15 text-rose-200 text-[10.5px] font-mono-num">
                      缺失 {result.missingBones.length + result.missingMorphs.length}
                    </span>
                    <span className="px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-200 text-[10.5px] font-mono-num">
                      警告 {result.warnings.length}
                    </span>
                  </div>
                </div>
              </div>

              {/* Discrepancy Notes (if dual Rust + libMMD cross-check flagged diffs) */}
              {result.discrepancyNotes.length > 0 && (
                <div className="p-3 rounded-xl bg-rose-500/10 border border-rose-500/35 text-[11.5px] text-rose-200 space-y-1">
                  <div className="font-semibold">Rust 与 libMMD 解析差异提示：</div>
                  <ul className="list-disc pl-5 space-y-0.5">
                    {result.discrepancyNotes.map((note, idx) => (
                      <li key={idx}>{note}</li>
                    ))}
                  </ul>
                </div>
              )}

              {/* Detail Tabs */}
              <div className="flex items-center gap-1 border-b border-[#242A37]">
                <button
                  type="button"
                  onClick={() => setActiveTab('missing')}
                  className={`px-3.5 py-2 text-[12px] font-medium border-b-2 transition cursor-pointer ${
                    activeTab === 'missing'
                      ? 'border-rose-400 text-rose-200'
                      : 'border-transparent text-[#8892A6] hover:text-white'
                  }`}
                >
                  缺失骨骼/表情 ({result.missingBones.length + result.missingMorphs.length})
                </button>
                <button
                  type="button"
                  onClick={() => setActiveTab('warnings')}
                  className={`px-3.5 py-2 text-[12px] font-medium border-b-2 transition cursor-pointer ${
                    activeTab === 'warnings'
                      ? 'border-amber-400 text-amber-200'
                      : 'border-transparent text-[#8892A6] hover:text-white'
                  }`}
                >
                  别名 / Shift-JIS 截断与歧义 ({result.warnings.length})
                </button>
                <button
                  type="button"
                  onClick={() => setActiveTab('matched')}
                  className={`px-3.5 py-2 text-[12px] font-medium border-b-2 transition cursor-pointer ${
                    activeTab === 'matched'
                      ? 'border-emerald-400 text-emerald-200'
                      : 'border-transparent text-[#8892A6] hover:text-white'
                  }`}
                >
                  已匹配轨道 ({result.matchedBones.length + result.matchedMorphs.length})
                </button>
              </div>

              {activeTab === 'missing' && (
                <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                  <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2">
                    <div className="text-[12px] font-semibold text-[#E5EBF7] flex items-center gap-1.5">
                      <XCircle className="w-3.5 h-3.5 text-rose-400" />
                      <span>缺失骨骼 ({result.missingBones.length})</span>
                    </div>
                    {result.missingBones.length === 0 ? (
                      <div className="text-[11.5px] text-emerald-300 flex items-center gap-1">
                        <CheckCircle2 className="w-3.5 h-3.5" />
                        <span>全部动作骨骼名称均在模型中找到</span>
                      </div>
                    ) : (
                      <div className="flex flex-wrap gap-1.5 max-h-40 overflow-y-auto">
                        {result.missingBones.map((b) => (
                          <span
                            key={b}
                            className="px-2 py-0.5 rounded bg-rose-500/12 border border-rose-500/35 text-rose-200 font-mono-num text-[11px]"
                          >
                            {b}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>

                  <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2">
                    <div className="text-[12px] font-semibold text-[#E5EBF7] flex items-center gap-1.5">
                      <XCircle className="w-3.5 h-3.5 text-rose-400" />
                      <span>缺失表情 ({result.missingMorphs.length})</span>
                    </div>
                    {result.missingMorphs.length === 0 ? (
                      <div className="text-[11.5px] text-emerald-300 flex items-center gap-1">
                        <CheckCircle2 className="w-3.5 h-3.5" />
                        <span>全部表情轨道均在模型中找到</span>
                      </div>
                    ) : (
                      <div className="flex flex-wrap gap-1.5 max-h-40 overflow-y-auto">
                        {result.missingMorphs.map((m) => (
                          <span
                            key={m}
                            className="px-2 py-0.5 rounded bg-rose-500/12 border border-rose-500/35 text-rose-200 font-mono-num text-[11px]"
                          >
                            {m}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              )}

              {activeTab === 'warnings' && (
                <div className="rounded-xl bg-[#0F1218] border border-[#242B39] divide-y divide-[#1D2330] max-h-56 overflow-y-auto">
                  {result.warnings.length === 0 ? (
                    <div className="py-8 text-center text-[12px] text-[#7D879B]">
                      未检测到 Shift-JIS 截断、重名歧义或编码警告
                    </div>
                  ) : (
                    result.warnings.map((w, idx) => (
                      <div key={`${w.name}-${idx}`} className="p-3 space-y-0.5">
                        <div className="flex items-center gap-2 text-[12px]">
                          <span className="px-1.5 py-0.2 rounded bg-amber-500/15 border border-amber-400/35 text-amber-200 text-[10px] font-semibold">
                            {w.kind === 'sjis_truncation'
                              ? 'Shift-JIS 截断'
                              : w.kind === 'duplicate_name'
                                ? '重名歧义'
                                : w.kind === 'alias_candidate'
                                  ? '别名匹配'
                                  : '提示'}
                          </span>
                          <span className="font-mono-num font-medium text-[#EEF2F9]">
                            {w.name}
                          </span>
                        </div>
                        <div className="text-[11.5px] text-[#9BA5B8]">{w.detail}</div>
                      </div>
                    ))
                  )}
                </div>
              )}

              {activeTab === 'matched' && (
                <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 max-h-56 overflow-y-auto space-y-3">
                  <div>
                    <div className="text-[11.5px] font-semibold text-[#C8D1E2] mb-1.5 flex items-center gap-1">
                      <Sparkles className="w-3.5 h-3.5 text-sky-400" />
                      <span>已匹配骨骼 ({result.matchedBones.length})</span>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {result.matchedBones.map((b) => (
                        <span
                          key={b.name}
                          className={`px-2 py-0.5 rounded border font-mono-num text-[11px] ${
                            b.matchedBy === 'exact'
                              ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-200'
                              : 'bg-sky-500/10 border-sky-500/30 text-sky-200'
                          }`}
                        >
                          {b.name}
                          {b.targetName && b.targetName !== b.name ? ` → ${b.targetName}` : ''}
                        </span>
                      ))}
                    </div>
                  </div>

                  {result.matchedMorphs.length > 0 && (
                    <div>
                      <div className="text-[11.5px] font-semibold text-[#C8D1E2] mb-1.5">
                        已匹配表情 ({result.matchedMorphs.length})
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {result.matchedMorphs.map((m) => (
                          <span
                            key={m.name}
                            className="px-2 py-0.5 rounded bg-emerald-500/10 border border-emerald-500/30 text-emerald-200 font-mono-num text-[11px]"
                          >
                            {m.name}
                          </span>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          )
        ) : (
          <div className="py-10 text-center text-[12.5px] text-[#7D879B]">
            请选择一份 PMX 模型与一份 VMD/VPD 动作以开始兼容性预览。
          </div>
        )}
      </div>
    </ModalShell>
  );
}
