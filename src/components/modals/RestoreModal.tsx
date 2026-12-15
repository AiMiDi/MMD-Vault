import { useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  FolderOutput,
  FolderPlus,
  Loader2,
  RotateCcw,
  ShieldCheck,
} from 'lucide-react';
import type {
  RestorePlanRequest,
  RestorePlanResponse,
  RestoreVersionRequest,
  VariantSummary,
  VersionRecord,
} from '../../types/models';
import { formatBytes, formatExactTime } from '../../utils/format';
import { ModalShell } from './ModalShell';

export interface RestoreSubmitPayload extends RestoreVersionRequest {
  planId?: string;
  inPlace: boolean;
  mode: 'new_dir' | 'in_place';
}

interface RestoreModalProps {
  open: boolean;
  onClose: () => void;
  variant: VariantSummary | null;
  assetId?: string;
  version: VersionRecord | null;
  defaultAutoBackup: boolean;
  v2Enabled?: boolean;
  submitting: boolean;
  onRequestPlan?: (req: RestorePlanRequest) => Promise<RestorePlanResponse>;
  onSubmit: (req: RestoreSubmitPayload) => Promise<void>;
}

export function RestoreModal({
  open,
  onClose,
  variant,
  assetId,
  version,
  defaultAutoBackup,
  v2Enabled = false,
  submitting,
  onRequestPlan,
  onSubmit,
}: RestoreModalProps) {
  // M2 default: restore to a new empty directory (never overwrite working dir by default!)
  const [inPlace, setInPlace] = useState(false);
  const [createSafetyBackup, setCreateSafetyBackup] = useState(true);
  const [newDirPath, setNewDirPath] = useState('');

  const [plan, setPlan] = useState<RestorePlanResponse | null>(null);
  const [planKey, setPlanKey] = useState<string | null>(null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const reqSeqRef = useRef(0);

  useEffect(() => {
    if (!open || !variant || !version) return;
    reqSeqRef.current += 1;
    setInPlace(false);
    setCreateSafetyBackup(true);
    const sep = variant.workDir.startsWith('/') ? '/' : '\\';
    const safeLabel = version.versionLabel.replace(/[<>:"/\\|?*]/g, '_');
    const base = variant.workDir.replace(/[\\/]+$/, '');
    setNewDirPath(base ? `${base}_restore_${safeLabel}` : `restore_${safeLabel}${sep}`);
    setPlan(null);
    setPlanKey(null);
    setPlanning(false);
    setPlanError(null);
  }, [open, variant?.id, version?.id, defaultAutoBackup]);

  const currentTargetDir = inPlace ? (variant?.workDir ?? '') : newDirPath.trim();
  const currentKey = `${version?.id ?? ''}|${inPlace ? 'in_place' : 'new_dir'}|${currentTargetDir}`;

  const fetchPlan = useCallback(async () => {
    if (!open || !variant || !version || !v2Enabled || !onRequestPlan) return;
    const targetDir = inPlace ? variant.workDir : newDirPath.trim();
    if (!targetDir) return;
    const seq = ++reqSeqRef.current;
    const expectedKey = `${version.id}|${inPlace ? 'in_place' : 'new_dir'}|${targetDir}`;
    setPlanning(true);
    setPlanError(null);
    try {
      const res = await onRequestPlan({
        assetId: assetId ?? variant.assetId ?? variant.id,
        commitId: version.id,
        targetDir,
        inPlace,
        createSafetyBackup: inPlace ? true : createSafetyBackup,
      });
      if (seq !== reqSeqRef.current) return;
      setPlan(res);
      setPlanKey(expectedKey);
    } catch (err) {
      if (seq !== reqSeqRef.current) return;
      setPlan(null);
      setPlanKey(null);
      setPlanError(err instanceof Error ? err.message : String(err));
    } finally {
      if (seq === reqSeqRef.current) {
        setPlanning(false);
      }
    }
  }, [
    open,
    variant,
    assetId,
    version,
    v2Enabled,
    onRequestPlan,
    inPlace,
    newDirPath,
    createSafetyBackup,
  ]);

  useEffect(() => {
    if (!open || !v2Enabled || !onRequestPlan) return;
    const timer = window.setTimeout(() => {
      void fetchPlan();
    }, 180);
    return () => window.clearTimeout(timer);
  }, [fetchPlan, open, v2Enabled, onRequestPlan]);

  const effectiveBackup = inPlace ? true : createSafetyBackup;
  const requiresFreshPlan = Boolean(v2Enabled && onRequestPlan);
  const planMatchesCurrent =
    !requiresFreshPlan ||
    (Boolean(plan) &&
      !planning &&
      plan!.isInPlace === inPlace &&
      planKey === currentKey);

  const handleSelectMode = (nextInPlace: boolean) => {
    if (nextInPlace === inPlace) return;
    reqSeqRef.current += 1;
    setInPlace(nextInPlace);
    if (nextInPlace) setCreateSafetyBackup(true);
    setPlan(null);
    setPlanKey(null);
    setPlanError(null);
  };

  const handleNewDirChange = (val: string) => {
    reqSeqRef.current += 1;
    setNewDirPath(val);
    setPlan(null);
    setPlanKey(null);
    setPlanError(null);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!planMatchesCurrent) return;
    const targetDir = inPlace ? null : newDirPath.trim() || null;
    await onSubmit({
      createSafetyBackup: effectiveBackup,
      targetDir,
      planId: plan?.planId,
      inPlace,
      mode: inPlace ? 'in_place' : 'new_dir',
    });
  };

  return (
    <ModalShell
      open={open && Boolean(variant) && Boolean(version)}
      onClose={onClose}
      title={`恢复版本到本地 · ${version?.versionLabel ?? ''}`}
      subtitle={variant ? `${variant.name} · ${formatExactTime(version?.createdAt)}` : undefined}
      icon={
        <div className="w-8 h-8 rounded-lg bg-amber-500/15 border border-amber-500/35 flex items-center justify-center">
          <RotateCcw className="w-4 h-4 text-amber-400" />
        </div>
      }
      maxWidthClass="max-w-xl"
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            disabled={submitting}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            取消
          </button>
          <button
            type="submit"
            form="restore-version-form"
            disabled={
              submitting ||
              planning ||
              (!inPlace && !newDirPath.trim()) ||
              !planMatchesCurrent
            }
            className={`h-8.5 px-4 rounded-lg disabled:opacity-50 disabled:cursor-not-allowed text-[12.5px] font-semibold flex items-center gap-1.5 transition cursor-pointer ${
              inPlace
                ? 'bg-amber-500 hover:bg-amber-400 text-[#11141A]'
                : 'bg-[#4F8CFF] hover:bg-[#6299FF] text-white'
            }`}
          >
            {(submitting || planning) && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>
              {submitting
                ? '正在校验并恢复文件...'
                : planning
                  ? '正在生成恢复计划...'
                  : inPlace
                    ? '先备份再原位恢复'
                    : '恢复到新建目录'}
            </span>
          </button>
        </>
      }
    >
      <form id="restore-version-form" onSubmit={handleSubmit} className="space-y-4">
        {/* Destination Choice (Default: New Empty Directory) */}
        <div className="space-y-2.5">
          <div className="text-[12px] font-medium text-[#C5CEDE] flex items-center gap-1.5">
            <FolderOutput className="w-3.5 h-3.5 text-[#5E9BFF]" />
            <span>恢复方式与影响范围（恢复不会移动主分支头）</span>
          </div>

          <label
            className={`flex items-start gap-2.5 p-3 rounded-xl border cursor-pointer transition ${
              !inPlace
                ? 'bg-[#142033] border-[#4F8CFF]/60'
                : 'bg-[#0F1218] border-[#242B39] hover:border-[#364054]'
            }`}
          >
            <input
              type="radio"
              name="restore-target"
              checked={!inPlace}
              onChange={() => handleSelectMode(false)}
              className="mt-0.5 accent-[#4F8CFF] cursor-pointer"
            />
            <div className="flex-1 min-w-0 space-y-2">
              <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-[#EDF2FA]">
                <FolderPlus className="w-3.5 h-3.5 text-[#5E9BFF]" />
                <span>恢复到新建独立目录（默认推荐，零覆盖风险）</span>
              </div>
              <p className="text-[11px] text-[#8E9BB2]">
                不触碰当前工作目录中的任何文件，适合检视旧版模型或并排对比。
              </p>
              {!inPlace && (
                <input
                  type="text"
                  value={newDirPath}
                  onChange={(e) => handleNewDirChange(e.target.value)}
                  placeholder="输入新建目标文件夹路径..."
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#0F1218] border border-[#2E3749] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                />
              )}
            </div>
          </label>

          <label
            className={`flex items-start gap-2.5 p-3 rounded-xl border cursor-pointer transition ${
              inPlace
                ? 'bg-[#241B12] border-amber-500/60'
                : 'bg-[#0F1218] border-[#242B39] hover:border-[#364054]'
            }`}
          >
            <input
              type="radio"
              name="restore-target"
              checked={inPlace}
              onChange={() => handleSelectMode(true)}
              className="mt-0.5 accent-amber-400 cursor-pointer"
            />
            <div className="min-w-0">
              <div className="text-[12.5px] font-semibold text-amber-200 flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5 text-amber-400" />
                <span>原位覆盖原工作目录（强制先生成安全备份）</span>
              </div>
              <div className="text-[11px] font-mono-num text-[#9BA5B8] break-all mt-0.5">
                {variant?.workDir}
              </div>
            </div>
          </label>
        </div>

        {/* Restore Plan Preview (v2) */}
        {v2Enabled && (
          <div className="rounded-xl bg-[#0F1218] border border-[#242B39] p-3.5 space-y-2">
            <div className="flex items-center justify-between text-[11.5px]">
              <span className="font-semibold text-[#DDE4F0]">恢复影响预览</span>
              {planning && (
                <span className="flex items-center gap-1 text-[#8892A6]">
                  <Loader2 className="w-3 h-3 animate-spin" />
                  <span>计算差异...</span>
                </span>
              )}
            </div>
            {planError ? (
              <div className="text-[11.5px] text-rose-300">{planError}</div>
            ) : plan && planMatchesCurrent ? (
              <>
                <div className="grid grid-cols-3 gap-2 text-center">
                  <div className="rounded-lg bg-[#161B24] py-1.5 px-2">
                    <div className="font-mono-num text-[13px] font-semibold text-emerald-300">
                      {plan.filesToWrite}
                    </div>
                    <div className="text-[10px] text-[#7D879B]">将写入文件</div>
                  </div>
                  <div className="rounded-lg bg-[#161B24] py-1.5 px-2">
                    <div
                      className={`font-mono-num text-[13px] font-semibold ${
                        plan.filesToOverwrite > 0 ? 'text-amber-300' : 'text-[#9BA5B8]'
                      }`}
                    >
                      {plan.filesToOverwrite}
                    </div>
                    <div className="text-[10px] text-[#7D879B]">将覆盖文件</div>
                  </div>
                  <div className="rounded-lg bg-[#161B24] py-1.5 px-2">
                    <div className="font-mono-num text-[13px] font-semibold text-[#9EC3FF]">
                      {formatBytes(plan.totalBytes)}
                    </div>
                    <div className="text-[10px] text-[#7D879B]">
                      保留未跟踪 {plan.untrackedPreserved}
                    </div>
                  </div>
                </div>
                {plan.warnings.length > 0 && (
                  <div className="text-[11.5px] text-amber-200/90 leading-snug pt-1">
                    {plan.warnings.join('；')}
                  </div>
                )}
              </>
            ) : (
              <div className="text-[11.5px] text-[#8892A6]">
                将还原 {version?.fileCount ?? 0} 个文件（共 {formatBytes(version?.totalRawSize)}），正在准备校验计划...
              </div>
            )}
          </div>
        )}

        {/* Mandatory Safety Backup Notice when In-Place */}
        {inPlace && (
          <label className="flex items-start gap-3 p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/35">
            <input
              type="checkbox"
              checked={true}
              readOnly
              className="mt-0.5 w-4 h-4 accent-emerald-400"
            />
            <div className="space-y-0.5">
              <div className="text-[12px] font-semibold text-emerald-200 flex items-center gap-1.5">
                <ShieldCheck className="w-4 h-4 text-emerald-400" />
                <span>原位恢复已强制开启安全备份与临时区哈希校验</span>
              </div>
              <p className="text-[11px] text-[#97A9B8] leading-relaxed">
                流程：临时目录重建 → 全量 BLAKE3 校验 → 创建{' '}
                <code className="font-mono-num text-emerald-300">safety-backup</code>{' '}
                快照 → 安全切换。若备份失败或目标文件被占用将自动中止，保留原工程不变。
              </p>
            </div>
          </label>
        )}
      </form>
    </ModalShell>
  );
}
