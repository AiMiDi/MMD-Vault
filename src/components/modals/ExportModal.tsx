import { useEffect, useMemo, useState } from 'react';
import {
  CheckCircle2,
  FileArchive,
  FileText,
  FolderOpen,
  Loader2,
  PackageCheck,
} from 'lucide-react';
import type {
  ExportReleaseRequest,
  ExportReleaseResponse,
  VariantSummary,
  VersionFile,
  VersionRecord,
} from '../../types/models';
import { FILE_ROLE_META, formatBytes } from '../../utils/format';
import { ModalShell } from './ModalShell';

interface ExportModalProps {
  open: boolean;
  onClose: () => void;
  variant: VariantSummary | null;
  version: VersionRecord | null;
  files: VersionFile[];
  vaultRoot: string;
  submitting: boolean;
  result: ExportReleaseResponse | null;
  onSubmit: (req: ExportReleaseRequest) => Promise<void>;
  onOpenFolder: (path: string) => void;
}

export function ExportModal({
  open,
  onClose,
  variant,
  version,
  files,
  vaultRoot,
  submitting,
  result,
  onSubmit,
  onOpenFolder,
}: ExportModalProps) {
  const [outputDir, setOutputDir] = useState('');
  const [includeReadme, setIncludeReadme] = useState(true);
  const [asZip, setAsZip] = useState(true);
  const [includeBlend, setIncludeBlend] = useState(false);

  useEffect(() => {
    if (!open || !variant || !version) return;
    const base = vaultRoot.replace(/[\\/]+$/, '');
    const sep = base.startsWith('/') ? '/' : '\\';
    setOutputDir(base ? `${base}${sep}exports` : 'exports');
    setIncludeReadme(true);
    setAsZip(true);
    setIncludeBlend(false);
  }, [open, variant?.id, version?.id, vaultRoot]);

  const includedFiles = useMemo(() => {
    return files.filter((f) => {
      if (f.role === 'pmx' || f.role === 'texture') return true;
      if (includeBlend && f.role === 'blend') return true;
      return false;
    });
  }, [files, includeBlend]);

  const pmxCount = includedFiles.filter((f) => f.role === 'pmx').length;
  const texCount = includedFiles.filter((f) => f.role === 'texture').length;
  const totalBytes = includedFiles.reduce((s, f) => s + f.rawSize, 0);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!outputDir.trim()) return;
    await onSubmit({
      outputDir: outputDir.trim(),
      includeReadme,
      asZip,
      includeBlend,
    });
  };

  return (
    <ModalShell
      open={open && Boolean(variant) && Boolean(version)}
      onClose={onClose}
      title="导出发布包"
      subtitle={
        variant && version
          ? `${variant.name} · ${version.versionLabel}${version.isRelease ? ' (正式版)' : ''}`
          : undefined
      }
      icon={
        <div className="w-8 h-8 rounded-lg bg-amber-500/15 border border-amber-500/35 flex items-center justify-center">
          <PackageCheck className="w-4 h-4 text-amber-400" />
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
            关闭
          </button>
          <button
            type="submit"
            form="export-release-form"
            disabled={submitting || !outputDir.trim()}
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-50 text-[12.5px] font-semibold text-white flex items-center gap-1.5 transition cursor-pointer"
          >
            {submitting && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
            <span>{submitting ? '正在整理并打包...' : '开始导出发布包'}</span>
          </button>
        </>
      }
    >
      <form id="export-release-form" onSubmit={handleSubmit} className="space-y-4">
        {result && (
          <div className="p-3.5 rounded-xl bg-emerald-500/12 border border-emerald-500/35 flex items-start justify-between gap-3">
            <div className="flex items-start gap-2.5 min-w-0">
              <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
              <div className="min-w-0">
                <div className="text-[12.5px] font-semibold text-emerald-200">
                  发布包导出完成（{result.fileCount} 个文件 · {formatBytes(result.totalBytes)}）
                </div>
                <div className="text-[11px] font-mono-num text-emerald-100/80 break-all mt-0.5">
                  {result.outputPath}
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={() => onOpenFolder(result.outputPath)}
              className="shrink-0 h-7 px-2.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 text-emerald-200 text-[11.5px] flex items-center gap-1 cursor-pointer"
            >
              <FolderOpen className="w-3.5 h-3.5" />
              <span>打开</span>
            </button>
          </div>
        )}

        <div className="space-y-1.5">
          <label className="block text-[12px] font-medium text-[#C5CEDE]">输出目录路径</label>
          <input
            type="text"
            value={outputDir}
            onChange={(e) => setOutputDir(e.target.value)}
            placeholder="例如 F:\blender\.model-vault\exports（自动生成模型名_版本子目录或 ZIP）"
            className="w-full h-9 px-3 rounded-lg bg-[#0F1218] border border-[#2A3140] font-mono-num text-[12.5px] text-white focus:outline-none focus:border-[#4F8CFF]"
          />
        </div>

        <div className="space-y-2">
          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#242B39] cursor-pointer">
            <div className="flex items-center gap-2.5">
              <FileText className="w-4 h-4 text-[#5E9BFF]" />
              <div>
                <div className="text-[12.5px] font-medium text-[#E8EDF7]">
                  自动生成 README 说明
                </div>
                <div className="text-[11px] text-[#7D879B]">
                  包含模型名称、版本号、更新备注以及 PMX 顶点/骨骼/刚体统计信息
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              checked={includeReadme}
              onChange={(e) => setIncludeReadme(e.target.checked)}
              className="w-4 h-4 accent-[#4F8CFF] cursor-pointer"
            />
          </label>

          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#242B39] cursor-pointer">
            <div className="flex items-center gap-2.5">
              <FileArchive className="w-4 h-4 text-amber-400" />
              <div>
                <div className="text-[12.5px] font-medium text-[#E8EDF7]">打包为 ZIP</div>
                <div className="text-[11px] text-[#7D879B]">
                  保持 PMX 与贴图相对路径结构不变，生成单文件分发包
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              checked={asZip}
              onChange={(e) => setAsZip(e.target.checked)}
              className="w-4 h-4 accent-[#4F8CFF] cursor-pointer"
            />
          </label>

          <label className="flex items-center justify-between p-3 rounded-xl bg-[#10141C] border border-[#242B39] cursor-pointer">
            <div>
              <div className="text-[12.5px] font-medium text-[#E8EDF7]">
                附带 Blender (.blend) 工程源文件
              </div>
              <div className="text-[11px] text-[#7D879B]">
                默认仅导出 PMX 与关联贴图以保持配布包轻量干净
              </div>
            </div>
            <input
              type="checkbox"
              checked={includeBlend}
              onChange={(e) => setIncludeBlend(e.target.checked)}
              className="w-4 h-4 accent-[#4F8CFF] cursor-pointer"
            />
          </label>
        </div>

        {/* Included PMX + Textures Preview */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between text-[11.5px]">
            <span className="font-medium text-[#C5CEDE]">
              打包内容预览：{pmxCount} 个 PMX · {texCount} 张贴图
              {includeReadme ? ' · README.txt' : ''}
            </span>
            <span className="font-mono-num text-[#8792A7]">{formatBytes(totalBytes)}</span>
          </div>
          <div className="max-h-40 overflow-y-auto rounded-xl bg-[#0E1117] border border-[#232936] divide-y divide-[#1A1F29]">
            {includedFiles.length === 0 ? (
              <div className="p-4 text-center text-[12px] text-[#758094]">
                将自动从仓库提取该版本的 PMX 与引用贴图文件
              </div>
            ) : (
              includedFiles.map((f) => {
                const meta = FILE_ROLE_META[f.role];
                return (
                  <div
                    key={f.id}
                    className="px-3 py-1.5 flex items-center justify-between gap-2 text-[11.5px]"
                  >
                    <div className="flex items-center gap-2 min-w-0">
                      <span
                        className={`px-1.5 py-0.2 rounded border text-[9.5px] font-mono-num font-semibold shrink-0 ${meta.pillClass}`}
                      >
                        {meta.code}
                      </span>
                      <span className="truncate font-mono-num text-[#CBD3E1]">{f.relPath}</span>
                    </div>
                    <span className="font-mono-num text-[11px] text-[#7A8499] shrink-0">
                      {formatBytes(f.rawSize)}
                    </span>
                  </div>
                );
              })
            )}
          </div>
        </div>
      </form>
    </ModalShell>
  );
}
