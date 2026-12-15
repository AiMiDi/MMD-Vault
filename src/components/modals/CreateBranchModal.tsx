import { useEffect, useState } from 'react';
import { GitBranch, Loader2, Lock, ShieldCheck, Tag } from 'lucide-react';
import type { CreateRefRequest, GraphCommitNode, RefKind } from '../../types/models';
import { formatExactTime } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface CreateBranchModalProps {
  open: boolean;
  onClose: () => void;
  assetName: string;
  baseCommit: GraphCommitNode | null;
  existingNames?: string[];
  submitting: boolean;
  onSubmit: (req: CreateRefRequest) => Promise<void>;
}

export function CreateBranchModal({
  open,
  onClose,
  assetName,
  baseCommit,
  existingNames = [],
  submitting,
  onSubmit,
}: CreateBranchModalProps) {
  const [kind, setKind] = useState<RefKind>('branch');
  const [name, setName] = useState('');
  const [isProtected, setIsProtected] = useState(false);
  const [validationError, setValidationError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !baseCommit) return;
    setKind('branch');
    setName('');
    setIsProtected(false);
    setValidationError(null);
  }, [open, baseCommit?.id]);

  const trimmedName = name.trim();

  const validate = (val: string): string | null => {
    if (!val) return '请输入分支或标签名称';
    if (val.includes('..') || val.startsWith('/') || val.endsWith('/') || val.includes('\\')) {
      return '名称不能包含 ..、反斜杠或首尾斜杠';
    }
    if (existingNames.includes(val)) {
      return `已存在同名${kind === 'branch' ? '分支' : '标签'}「${val}」`;
    }
    return null;
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!baseCommit) return;
    const err = validate(trimmedName);
    if (err) {
      setValidationError(err);
      return;
    }
    setValidationError(null);
    await onSubmit({
      kind,
      name: trimmedName,
      fromCommitId: baseCommit.id,
      isProtected: kind === 'tag' ? isProtected : false,
    });
  };

  return (
    <ModalShell
      open={open && Boolean(baseCommit)}
      onClose={onClose}
      title={kind === 'branch' ? '从此版本开分支' : '为此版本打固定标签'}
      subtitle={
        baseCommit
          ? `${assetName} · 基线 ${baseCommit.versionLabel} (${formatExactTime(baseCommit.createdAt)})`
          : undefined
      }
      icon={
        <div className="w-8 h-8 rounded-lg bg-[#4F8CFF]/15 border border-[#4F8CFF]/35 flex items-center justify-center">
          {kind === 'branch' ? (
            <GitBranch className="w-4 h-4 text-[#5E9BFF]" />
          ) : (
            <Tag className="w-4 h-4 text-amber-400" />
          )}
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
            form="create-ref-form"
            disabled={submitting || !trimmedName}
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>
              {submitting
                ? '正在写入指针...'
                : kind === 'branch'
                  ? '创建分支指针'
                  : '创建固定标签'}
            </span>
          </button>
        </>
      }
    >
      <form id="create-ref-form" onSubmit={handleSubmit} className="space-y-4">
        {/* Zero-byte guarantee callout */}
        <div className="p-3 rounded-xl bg-emerald-500/10 border border-emerald-500/30 flex items-start gap-2.5">
          <ShieldCheck className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
          <div className="text-[12px] text-emerald-100/90 leading-relaxed">
            <strong>0 字节新增 · 不改动工作目录</strong>：仅在仓库中插入指向{' '}
            <code className="font-mono-num text-emerald-300">{baseCommit?.versionLabel}</code>{' '}
            的轻量引用指针，主分支保持原状，不会复制模型文件或覆写本地工程。
          </div>
        </div>

        {/* Kind Selector */}
        <div className="grid grid-cols-2 gap-2">
          <button
            type="button"
            onClick={() => setKind('branch')}
            className={`p-3 rounded-xl border text-left transition cursor-pointer ${
              kind === 'branch'
                ? 'bg-[#1A2538] border-[#4F8CFF] text-white'
                : 'bg-[#0F1218] border-[#252C3A] text-[#9BA5B8] hover:border-[#364054]'
            }`}
          >
            <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
              <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>实验分支 (Branch)</span>
            </div>
            <div className="text-[11px] opacity-75 mt-1">
              可继续提交新版本并独立演进，互不影响主线
            </div>
          </button>

          <button
            type="button"
            onClick={() => setKind('tag')}
            className={`p-3 rounded-xl border text-left transition cursor-pointer ${
              kind === 'tag'
                ? 'bg-[#262015] border-[#F5B942] text-white'
                : 'bg-[#0F1218] border-[#252C3A] text-[#9BA5B8] hover:border-[#364054]'
            }`}
          >
            <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
              <Tag className="w-3.5 h-3.5 text-amber-400" />
              <span>固定标签 (Tag)</span>
            </div>
            <div className="text-[11px] opacity-75 mt-1">
              永久锁定当前提交节点，便于正式版配布与回溯
            </div>
          </button>
        </div>

        {/* Name Input */}
        <div className="space-y-1.5">
          <label className="block text-[12px] font-medium text-[#C5CEDE]">
            {kind === 'branch' ? '新分支名称' : '标签名称'}
          </label>
          <input
            type="text"
            autoFocus
            value={name}
            onChange={(e) => {
              setName(e.target.value);
              if (validationError) setValidationError(null);
            }}
            placeholder={
              kind === 'branch' ? '例如：实验/发片优化 或 实验/腰部联动' : '例如：正式版-v1.4'
            }
            className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
          />
          {validationError && (
            <p className="text-[11.5px] text-rose-400">{validationError}</p>
          )}
          <div className="flex flex-wrap gap-1.5 pt-0.5">
            {(kind === 'branch'
              ? ['实验/发片优化', '实验/腰部联动', '实验/无褶影']
              : [`正式版-${baseCommit?.versionLabel ?? 'v1.0'}`, '里程碑-配布基准']
            ).map((preset) => (
              <button
                key={preset}
                type="button"
                onClick={() => {
                  setName(preset);
                  setValidationError(null);
                }}
                className="px-2 py-0.5 rounded bg-[#181D27] hover:bg-[#232A38] border border-[#2A3140] text-[11px] text-[#A9B4C9] cursor-pointer"
              >
                {preset}
              </button>
            ))}
          </div>
        </div>

        {kind === 'tag' && (
          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#252C3A] cursor-pointer">
            <div className="flex items-center gap-2">
              <Lock className="w-4 h-4 text-amber-400" />
              <div>
                <div className="text-[12.5px] font-medium text-[#E8EDF7]">设为受保护标签</div>
                <div className="text-[11px] text-[#7D879B]">
                  受保护标签禁止误删，且删除分支时该提交保持永久可达
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              checked={isProtected}
              onChange={(e) => setIsProtected(e.target.checked)}
              className="w-4 h-4 accent-[#F5B942] cursor-pointer"
            />
          </label>
        )}
      </form>
    </ModalShell>
  );
}
