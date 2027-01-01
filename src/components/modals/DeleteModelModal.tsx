import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  HardDrive,
  Loader2,
  Server,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import type { DeleteVariantResponse, VariantSummary } from '../../types/models';
import { ModalShell } from './ModalShell';

export interface DeleteModelModalProps {
  open: boolean;
  onClose: () => void;
  variant: VariantSummary | null;
  versionCount: number;
  sourceScopeLabel: string;
  isRemoteNas: boolean;
  onConfirmDelete: (variantId: string) => Promise<DeleteVariantResponse>;
}

export function DeleteModelModal({
  open,
  onClose,
  variant,
  versionCount,
  sourceScopeLabel,
  isRemoteNas,
  onConfirmDelete,
}: DeleteModelModalProps) {
  const [confirmed, setConfirmed] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setConfirmed(false);
      setDeleting(false);
      setError(null);
    }
  }, [open, variant?.id]);

  if (!open || !variant) return null;

  const requiresCheckbox = versionCount > 0;
  const canSubmit = !deleting && (!requiresCheckbox || confirmed);

  const handleClose = () => {
    if (deleting) return;
    onClose();
  };

  const handleConfirm = async () => {
    if (!canSubmit) return;
    setDeleting(true);
    setError(null);
    try {
      await onConfirmDelete(variant.id);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setDeleting(false);
    }
  };

  return (
    <ModalShell
      open={open}
      onClose={handleClose}
      title="删除模型"
      subtitle="从当前资产库永久移除模型记录及全部历史版本"
      icon={
        <div className="w-8 h-8 rounded-lg bg-rose-500/15 border border-rose-500/35 flex items-center justify-center">
          <Trash2 className="w-4 h-4 text-rose-300" />
        </div>
      }
      maxWidthClass="max-w-lg"
      footer={
        <>
          <button
            type="button"
            onClick={handleClose}
            disabled={deleting}
            className="h-8.5 px-3.5 rounded-lg bg-[#1D222E] hover:bg-[#252C3B] disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] text-[#CBD3E1] transition cursor-pointer"
          >
            取消
          </button>
          <button
            type="button"
            data-testid="delete-model-confirm-btn"
            onClick={() => void handleConfirm()}
            disabled={!canSubmit}
            className="h-8.5 px-4 rounded-lg bg-rose-500 hover:bg-rose-400 disabled:opacity-40 disabled:cursor-not-allowed text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {deleting ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <Trash2 className="w-3.5 h-3.5" />
            )}
            <span>{deleting ? '正在删除...' : '确认删除模型'}</span>
          </button>
        </>
      }
    >
      <div data-testid="delete-model-modal" className="space-y-4">
        {/* Model identity & version count */}
        <div className="rounded-xl bg-[#0F131A] border border-[#242B39] p-3.5 space-y-2">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <div className="text-[11px] text-[#7D889D]">待删除模型</div>
              <div className="text-[13.5px] font-semibold text-[#F1F4FA] mt-0.5 break-words">
                {variant.characterName} / {variant.skinName} / {variant.name}
              </div>
            </div>
            <span className="shrink-0 px-2 py-0.5 rounded-md bg-[#182030] border border-[#2B3750] text-[11px] font-mono-num text-[#B6C8EA]">
              共 {versionCount} 个历史版本
            </span>
          </div>

          <div
            className={`rounded-lg px-2.5 py-2 border flex items-start gap-2 text-[11.5px] leading-relaxed ${
              isRemoteNas
                ? 'bg-rose-500/12 border-rose-500/35 text-rose-100'
                : 'bg-sky-500/10 border-sky-400/30 text-sky-100'
            }`}
          >
            {isRemoteNas ? (
              <Server className="w-4 h-4 text-rose-300 shrink-0 mt-0.5" />
            ) : (
              <HardDrive className="w-4 h-4 text-sky-300 shrink-0 mt-0.5" />
            )}
            <div className="space-y-0.5">
              <div className="flex items-center gap-1.5 font-semibold">
                <span>作用域：{sourceScopeLabel}</span>
              </div>
              <p className="text-[11px] opacity-90">
                {isRemoteNas
                  ? '将从 NAS 主库永久移除该模型及其全部版本，其他边缘节点下次同步时将清理对应远端缓存。'
                  : '仅移除本机库记录与缓存。'}
              </p>
            </div>
          </div>
        </div>

        {/* Safety notice */}
        <div className="p-3 rounded-xl bg-[#10151F] border border-[#253147] text-[11.5px] text-[#B6C2D8] flex items-start gap-2.5 leading-relaxed">
          <ShieldCheck className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
          <div>
            仅删除资产库记录与未引用的仓库对象，
            <strong className="text-[#E6EEF9]">不会删除本地工作目录中的原始工程文件</strong>。
            若模型正被换装搭配、依赖关系、演出轨道或活动任务锁定，后端会自动拦截删除。
          </div>
        </div>

        {/* Confirmation gate when history versions exist */}
        {requiresCheckbox && (
          <label className="flex items-start gap-2.5 p-3 rounded-xl bg-rose-500/8 border border-rose-500/25 text-[12px] text-[#E6DCE0] cursor-pointer select-none">
            <input
              type="checkbox"
              data-testid="delete-model-confirm-checkbox"
              checked={confirmed}
              disabled={deleting}
              onChange={(e) => setConfirmed(e.target.checked)}
              className="mt-0.5 w-4 h-4 accent-rose-500 cursor-pointer disabled:cursor-not-allowed shrink-0"
            />
            <span className="leading-relaxed">
              我已确认从「{sourceScopeLabel}」永久删除该模型及全部 {versionCount} 个版本
            </span>
          </label>
        )}

        {/* Inline error alert */}
        {error && (
          <div
            data-testid="delete-model-error"
            role="alert"
            className="p-3 rounded-xl bg-rose-500/12 border border-rose-500/35 text-[12px] text-rose-200 flex items-start gap-2 leading-relaxed whitespace-pre-wrap break-words"
          >
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span>{error}</span>
          </div>
        )}
      </div>
    </ModalShell>
  );
}
