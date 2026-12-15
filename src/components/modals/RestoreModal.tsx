import { useEffect, useState } from 'react';
import { AlertTriangle, FolderOutput, Loader2, RotateCcw, ShieldCheck } from 'lucide-react';
import type {
  RestoreVersionRequest,
  VariantSummary,
  VersionRecord,
} from '../../types/models';
import { formatBytes, formatExactTime } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface RestoreModalProps {
  open: boolean;
  onClose: () => void;
  variant: VariantSummary | null;
  version: VersionRecord | null;
  defaultAutoBackup: boolean;
  submitting: boolean;
  onSubmit: (req: RestoreVersionRequest) => Promise<void>;
}

export function RestoreModal({
  open,
  onClose,
  variant,
  version,
  defaultAutoBackup,
  submitting,
  onSubmit,
}: RestoreModalProps) {
  const [createSafetyBackup, setCreateSafetyBackup] = useState(true);
  const [useCustomDir, setUseCustomDir] = useState(false);
  const [customDir, setCustomDir] = useState('');

  useEffect(() => {
    if (!open || !variant || !version) return;
    setCreateSafetyBackup(defaultAutoBackup);
    setUseCustomDir(false);
    setCustomDir(`${variant.workDir}_restore_${version.versionLabel}`);
  }, [open, variant?.id, version?.id, defaultAutoBackup]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    await onSubmit({
      createSafetyBackup,
      targetDir: useCustomDir ? customDir.trim() || null : null,
    });
  };

  return (
    <ModalShell
      open={open && Boolean(variant) && Boolean(version)}
      onClose={onClose}
      title={`安全恢复版本 ${version?.versionLabel ?? ''}`}
      subtitle={variant ? `${variant.name} · ${formatExactTime(version?.createdAt)}` : undefined}
      icon={
        <div className="w-8 h-8 rounded-lg bg-amber-500/15 border border-amber-500/35 flex items-center justify-center">
          <RotateCcw className="w-4 h-4 text-amber-400" />
        </div>
      }
      maxWidthClass="max-w-lg"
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
            disabled={submitting || (useCustomDir && !customDir.trim())}
            className="h-8.5 px-4 rounded-lg bg-amber-500 hover:bg-amber-400 disabled:opacity-50 text-[12.5px] font-semibold text-[#11141A] flex items-center gap-1.5 transition cursor-pointer"
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{submitting ? '正在恢复文件...' : '确认安全恢复'}</span>
          </button>
        </>
      }
    >
      <form id="restore-version-form" onSubmit={handleSubmit} className="space-y-4">
        {/* Warning Callout */}
        <div className="p-3.5 rounded-xl bg-amber-500/10 border border-amber-500/30 flex items-start gap-2.5">
          <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
          <div className="text-[12px] text-amber-100/90 leading-relaxed">
            即将把版本 <strong className="font-mono-num">{version?.versionLabel}</strong> 的{' '}
            <strong className="font-mono-num">{version?.fileCount ?? 0}</strong> 个文件（共{' '}
            <strong className="font-mono-num">{formatBytes(version?.totalRawSize)}</strong>）从去重仓库还原到目标目录。
            {!useCustomDir && '原工作目录中的同名文件将被替换为该版本内容。'}
          </div>
        </div>

        {/* Auto Safety Backup Toggle */}
        <label className="flex items-start gap-3 p-3.5 rounded-xl bg-[#10141C] border border-emerald-500/30 cursor-pointer hover:border-emerald-500/50 transition">
          <input
            type="checkbox"
            checked={createSafetyBackup}
            onChange={(e) => setCreateSafetyBackup(e.target.checked)}
            className="mt-0.5 w-4 h-4 accent-emerald-400 cursor-pointer"
          />
          <div className="space-y-0.5">
            <div className="text-[12.5px] font-semibold text-emerald-200 flex items-center gap-1.5">
              <ShieldCheck className="w-4 h-4 text-emerald-400" />
              <span>恢复前自动创建安全备份快照（强烈推荐）</span>
            </div>
            <p className="text-[11.5px] text-[#8E99AD] leading-relaxed">
              先将当前工作目录状态自动归档至 <code className="font-mono-num text-emerald-300">safety-backup</code> 分支，即使恢复误操作也能随时撤回。
            </p>
          </div>
        </label>

        {/* Restore Destination Choice */}
        <div className="space-y-2.5">
          <div className="text-[12px] font-medium text-[#C5CEDE] flex items-center gap-1.5">
            <FolderOutput className="w-3.5 h-3.5 text-[#5E9BFF]" />
            <span>恢复目标位置</span>
          </div>

          <label className="flex items-start gap-2.5 p-3 rounded-xl bg-[#0F1218] border border-[#242B39] cursor-pointer">
            <input
              type="radio"
              name="restore-target"
              checked={!useCustomDir}
              onChange={() => setUseCustomDir(false)}
              className="mt-0.5 accent-[#4F8CFF] cursor-pointer"
            />
            <div className="min-w-0">
              <div className="text-[12.5px] font-medium text-[#E8EDF7]">恢复到原工作目录</div>
              <div className="text-[11px] font-mono-num text-[#8792A7] break-all mt-0.5">
                {variant?.workDir}
              </div>
            </div>
          </label>

          <label className="flex items-start gap-2.5 p-3 rounded-xl bg-[#0F1218] border border-[#242B39] cursor-pointer">
            <input
              type="radio"
              name="restore-target"
              checked={useCustomDir}
              onChange={() => setUseCustomDir(true)}
              className="mt-0.5 accent-[#4F8CFF] cursor-pointer"
            />
            <div className="flex-1 min-w-0 space-y-2">
              <div className="text-[12.5px] font-medium text-[#E8EDF7]">恢复到自定义目录（不改动原工作区）</div>
              {useCustomDir && (
                <input
                  type="text"
                  value={customDir}
                  onChange={(e) => setCustomDir(e.target.value)}
                  placeholder="输入目标文件夹路径..."
                  className="w-full h-8.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2E3749] font-mono-num text-[12px] text-white focus:outline-none focus:border-[#4F8CFF]"
                />
              )}
            </div>
          </label>
        </div>
      </form>
    </ModalShell>
  );
}
