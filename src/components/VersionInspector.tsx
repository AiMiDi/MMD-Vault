import { useMemo, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  CloudUpload,
  Copy,
  Download,
  FolderOpen,
  GitBranch,
  GitCompareArrows,
  History,
  Loader2,
  Plus,
  RotateCcw,
  Star,
} from 'lucide-react';
import type {
  FileRole,
  VariantDetailResponse,
  VariantSummary,
  VersionFile,
  VersionRecord,
} from '../types/models';
import {
  FILE_ROLE_META,
  formatBytes,
  formatExactTime,
  formatRelativeTime,
  shortHash,
} from '../utils/format';

interface VersionInspectorProps {
  variant: VariantSummary | null;
  detail: VariantDetailResponse | null;
  loading: boolean;
  selectedVersionId: string | null;
  onSelectVersion: (versionId: string) => void;
  compareSelection: string[];
  onToggleCompareSelection: (versionId: string) => void;
  onClearCompareSelection: () => void;
  onOpenCompare: (fromId: string, toId: string) => void;
  onOpenRestore: (version: VersionRecord) => void;
  onToggleRelease: (version: VersionRecord) => void;
  onImportSavePoints: () => void;
  importingSavePoints: boolean;
  nasConfigured: boolean;
  pushingToNas: boolean;
  onPushToNas: (version: VersionRecord) => void;
  onOpenSnapshot: () => void;
  onOpenFolder: (path: string) => void;
  onCopyPath: (path: string) => void;
}

const FILE_GROUP_ORDER: FileRole[] = ['blend', 'pmx', 'texture', 'md', 'vmd', 'thumbnail', 'other'];

export function VersionInspector({
  variant,
  detail,
  loading,
  selectedVersionId,
  onSelectVersion,
  compareSelection,
  onToggleCompareSelection,
  onClearCompareSelection,
  onOpenCompare,
  onOpenRestore,
  onToggleRelease,
  onImportSavePoints,
  importingSavePoints,
  nasConfigured,
  pushingToNas,
  onPushToNas,
  onOpenSnapshot,
  onOpenFolder,
  onCopyPath,
}: VersionInspectorProps) {
  const [branchFilter, setBranchFilter] = useState<string>('ALL');
  const [compareMode, setCompareMode] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const [openGroups, setOpenGroups] = useState<Record<string, boolean>>({
    blend: true,
    pmx: true,
    texture: false,
    md: false,
    vmd: false,
  });

  const versions = detail?.versions ?? [];

  const branches = useMemo(() => {
    const set = new Set<string>();
    for (const v of versions) set.add(v.branchName || 'main');
    return Array.from(set);
  }, [versions]);

  const effectiveBranch =
    branchFilter !== 'ALL' && !branches.includes(branchFilter) ? 'ALL' : branchFilter;

  const visibleVersions = useMemo(
    () =>
      effectiveBranch === 'ALL'
        ? versions
        : versions.filter((v) => v.branchName === effectiveBranch),
    [versions, effectiveBranch],
  );

  const selectedVersion = useMemo(
    () =>
      versions.find((v) => v.id === selectedVersionId) ??
      versions.find((v) => v.id === detail?.variant.activeVersionId) ??
      versions[0] ??
      null,
    [versions, selectedVersionId, detail?.variant.activeVersionId],
  );

  const displayFiles: VersionFile[] = useMemo(() => {
    if (!detail) return [];
    if (detail.currentFiles.length > 0) return detail.currentFiles;
    return detail.workingFiles;
  }, [detail]);

  const groupedFiles = useMemo(() => {
    const map = new Map<FileRole, VersionFile[]>();
    for (const role of FILE_GROUP_ORDER) {
      map.set(role, []);
    }
    for (const file of displayFiles) {
      const bucket = map.get(file.role) ?? [];
      bucket.push(file);
      map.set(file.role, bucket);
    }
    return FILE_GROUP_ORDER.filter((role) => (map.get(role)?.length ?? 0) > 0).map((role) => ({
      role,
      files: map.get(role)!,
    }));
  }, [displayFiles]);

  const handleCopy = () => {
    if (!variant?.workDir) return;
    onCopyPath(variant.workDir);
    setCopiedPath(true);
    window.setTimeout(() => setCopiedPath(false), 1600);
  };

  const handleCompareButton = () => {
    if (compareSelection.length === 2) {
      onOpenCompare(compareSelection[0], compareSelection[1]);
      return;
    }
    if (versions.length < 2) return;
    const currentIdx = selectedVersion
      ? versions.findIndex((v) => v.id === selectedVersion.id)
      : 0;
    const target = versions[currentIdx >= 0 ? currentIdx : 0];
    const older =
      versions.find((v) => v.id === target.parentVersionId) ??
      versions[currentIdx + 1] ??
      versions[0 === currentIdx ? 1 : 0];
    if (target && older && target.id !== older.id) {
      onOpenCompare(older.id, target.id);
    }
  };

  const toggleGroup = (role: string) => {
    setOpenGroups((prev) => ({ ...prev, [role]: !prev[role] }));
  };

  if (!variant) {
    return (
      <aside className="w-[348px] shrink-0 bg-[#14171D] border-l border-[#242934] flex flex-col items-center justify-center p-6 text-center">
        <div className="w-12 h-12 rounded-2xl bg-[#1A1F29] border border-[#283040] flex items-center justify-center mb-3">
          <History className="w-6 h-6 text-[#647087]" />
        </div>
        <div className="text-[13.5px] font-medium text-[#D2D9E6]">版本历史与详情面板</div>
        <p className="text-[12px] text-[#757F94] mt-1.5 leading-relaxed">
          在中间模型网格点击任意变体，即可查看版本时间线、PMX 指标、关联文件及差异对比。
        </p>
      </aside>
    );
  }

  const savePointsAvailable = detail?.savePoints.length ?? variant.savePointsCount ?? 0;

  return (
    <aside className="w-[348px] shrink-0 bg-[#14171D] border-l border-[#242934] flex flex-col overflow-hidden">
      {/* Selected Variant Header */}
      <div className="p-3.5 border-b border-[#222733] space-y-2.5 bg-[#161A22]">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="text-[11px] text-[#7D889D] truncate">
              {variant.characterName} / {variant.skinName}
            </div>
            <h2
              className="text-[14.5px] font-semibold text-[#F3F6FB] truncate mt-0.5"
              title={variant.name}
            >
              {variant.name}
            </h2>
          </div>
          {selectedVersion?.isRelease && (
            <span className="shrink-0 inline-flex items-center gap-1 px-2 py-0.5 rounded-md bg-[#F5B942]/15 border border-[#F5B942]/40 text-[#FFD57A] text-[10.5px] font-semibold">
              <Star className="w-3 h-3 fill-[#F5B942] text-[#F5B942]" />
              正式版
            </span>
          )}
        </div>

        {/* Work Directory Row */}
        <div className="flex items-center gap-1.5 bg-[#0F1218] border border-[#242A36] rounded-lg px-2.5 py-1.5">
          <span
            className="flex-1 min-w-0 text-[11px] font-mono-num text-[#9BA5B8] truncate"
            title={variant.workDir}
          >
            {variant.workDir || '未绑定工作目录'}
          </span>
          <button
            type="button"
            onClick={handleCopy}
            title="复制工作目录路径"
            className="p-1 rounded hover:bg-[#1E2431] text-[#8A94A6] hover:text-white transition cursor-pointer shrink-0"
          >
            {copiedPath ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" />
            ) : (
              <Copy className="w-3.5 h-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={() => onOpenFolder(variant.workDir)}
            title="在资源管理器中打开目录"
            className="p-1 rounded hover:bg-[#1E2431] text-[#8A94A6] hover:text-white transition cursor-pointer shrink-0"
          >
            <FolderOpen className="w-3.5 h-3.5" />
          </button>
        </div>

        {/* Branch Selector & Multi-select Compare Toggle */}
        <div className="flex items-center justify-between gap-2">
          <label className="flex items-center gap-1.5 bg-[#10131A] border border-[#262D3B] rounded-lg px-2 h-7 text-[11.5px] text-[#C8D1E2] flex-1 min-w-0">
            <GitBranch className="w-3.5 h-3.5 text-[#5E9BFF] shrink-0" />
            <select
              value={effectiveBranch}
              onChange={(e) => setBranchFilter(e.target.value)}
              className="bg-transparent w-full focus:outline-none truncate cursor-pointer"
            >
              <option value="ALL" className="bg-[#161A22]">
                全部分支 ({versions.length})
              </option>
              {branches.map((b) => (
                <option key={b} value={b} className="bg-[#161A22]">
                  {b}
                </option>
              ))}
            </select>
          </label>

          <button
            type="button"
            onClick={() => {
              if (compareMode) {
                setCompareMode(false);
                onClearCompareSelection();
              } else {
                setCompareMode(true);
              }
            }}
            className={`h-7 px-2.5 rounded-lg border text-[11px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0 ${
              compareMode || compareSelection.length > 0
                ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#8FB7FF]'
                : 'bg-[#10131A] border-[#262D3B] text-[#9BA5B8] hover:text-white'
            }`}
          >
            <GitCompareArrows className="w-3.5 h-3.5" />
            <span>{compareMode ? '退出勾选' : '多选对比'}</span>
          </button>
        </div>

        {/* Dual-select Compare Bar */}
        {(compareMode || compareSelection.length > 0) && (
          <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[#1B263B] border border-[#4F8CFF]/35 text-[11px]">
            <span className="text-[#B8D0FF] truncate">
              {compareSelection.length === 0
                ? '请勾选任意 2 个版本进行对比'
                : compareSelection.length === 1
                  ? `已选 1 个，再选 1 个版本即可对比`
                  : `已选 2 个版本，点击开始对比`}
            </span>
            <div className="flex items-center gap-1 shrink-0">
              {compareSelection.length === 2 && (
                <button
                  type="button"
                  onClick={() => onOpenCompare(compareSelection[0], compareSelection[1])}
                  className="px-2 py-0.5 rounded bg-[#4F8CFF] hover:bg-[#6299FF] text-white font-semibold cursor-pointer"
                >
                  开始对比
                </button>
              )}
              {compareSelection.length > 0 && (
                <button
                  type="button"
                  onClick={onClearCompareSelection}
                  className="px-1.5 py-0.5 rounded bg-white/10 hover:bg-white/15 text-[#DCE2EE] cursor-pointer"
                >
                  清空
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {/* Main Scrollable Timeline + Associated Files */}
      <div className="flex-1 overflow-y-auto">
        {loading ? (
          <div className="py-12 flex flex-col items-center justify-center gap-2 text-[#808B9F]">
            <Loader2 className="w-5 h-5 animate-spin text-[#5E9BFF]" />
            <span className="text-[12px]">正在加载版本历史与文件清单...</span>
          </div>
        ) : (
          <>
            {/* Version Timeline Section */}
            <div className="p-3.5">
              <div className="flex items-center justify-between mb-2.5">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-[#6E788C]">
                  版本时间线 ({visibleVersions.length})
                </span>
                {selectedVersion && (
                  <span className="text-[11px] font-mono-num text-[#7E899E]">
                    当前查看 {selectedVersion.versionLabel}
                  </span>
                )}
              </div>

              {visibleVersions.length === 0 ? (
                <div className="rounded-xl bg-[#101319] border border-dashed border-[#2A3140] p-4 text-center space-y-2.5">
                  <div className="text-[12.5px] font-medium text-[#C8D0DF]">
                    该变体尚无快照版本
                  </div>
                  <p className="text-[11.5px] text-[#788296] leading-relaxed">
                    立即创建首个去重快照，之后每次修改贴图或调校 PMX 物理都能一键回溯与对比。
                  </p>
                  <button
                    type="button"
                    onClick={onOpenSnapshot}
                    className="h-7 px-3 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] text-[11.5px] font-semibold text-white inline-flex items-center gap-1 transition cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    <span>创建首个快照</span>
                  </button>
                </div>
              ) : (
                <div className="relative space-y-2">
                  {/* Vertical connecting line */}
                  <div className="absolute left-[11px] top-3 bottom-3 w-[1.5px] bg-[#252C3A]" />

                  {visibleVersions.map((ver) => {
                    const isSelected = selectedVersion?.id === ver.id;
                    const isActive = detail?.variant.activeVersionId === ver.id;
                    const isChecked = compareSelection.includes(ver.id);
                    const isSavePoint = ver.sourceType === 'savepoints';

                    const dotClass = ver.isRelease
                      ? 'bg-[#F5B942] ring-[#F5B942]/30'
                      : isSavePoint
                        ? 'bg-teal-400 ring-teal-400/30'
                        : isActive
                          ? 'bg-[#4F8CFF] ring-[#4F8CFF]/35'
                          : ver.branchName !== 'main'
                            ? 'bg-purple-400 ring-purple-400/30'
                            : 'bg-[#6F7B91] ring-[#6F7B91]/20';

                    return (
                      <div key={ver.id} className="relative pl-6">
                        {/* Timeline node dot */}
                        <span
                          className={`absolute left-[6.5px] top-3.5 w-[10px] h-[10px] rounded-full ring-4 ${dotClass}`}
                        />

                        <div
                          onClick={() => onSelectVersion(ver.id)}
                          className={`rounded-xl p-2.5 border transition cursor-pointer ${
                            isSelected
                              ? 'bg-[#1D2535] border-[#4F8CFF]/60 shadow-[0_2px_12px_rgba(0,0,0,0.28)]'
                              : 'bg-[#11141B] border-[#212734] hover:border-[#323B4E] hover:bg-[#171C25]'
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                              {(compareMode || isChecked) && (
                                <input
                                  type="checkbox"
                                  checked={isChecked}
                                  onClick={(e) => e.stopPropagation()}
                                  onChange={() => onToggleCompareSelection(ver.id)}
                                  className="w-3.5 h-3.5 accent-[#4F8CFF] rounded cursor-pointer"
                                />
                              )}
                              <span className="font-mono-num text-[12.5px] font-semibold text-[#F1F4FA]">
                                {ver.versionLabel}
                              </span>
                              {isActive && (
                                <span className="px-1.5 py-0.2 rounded bg-[#4F8CFF]/20 text-[#8CB8FF] text-[10px] font-medium">
                                  当前
                                </span>
                              )}
                              {ver.isRelease && (
                                <span className="px-1.5 py-0.2 rounded bg-[#F5B942]/18 border border-[#F5B942]/35 text-[#FFD57A] text-[10px] font-semibold">
                                  正式版
                                </span>
                              )}
                              {isSavePoint && (
                                <span className="px-1.5 py-0.2 rounded bg-teal-500/18 border border-teal-400/35 text-teal-300 text-[10px] font-medium">
                                  SavePoints
                                </span>
                              )}
                              {ver.branchName && ver.branchName !== 'main' && (
                                <span className="px-1.5 py-0.2 rounded bg-purple-500/15 text-purple-300 text-[10px] font-mono-num">
                                  {ver.branchName}
                                </span>
                              )}
                            </div>

                            <span
                              className="text-[10.5px] text-[#7D879B] shrink-0"
                              title={formatExactTime(ver.createdAt)}
                            >
                              {formatRelativeTime(ver.createdAt)}
                            </span>
                          </div>

                          <p className="text-[12px] text-[#C6CFEA] mt-1 leading-snug line-clamp-2">
                            {ver.message || '（无版本备注）'}
                          </p>

                          <div className="mt-1.5 flex items-center justify-between text-[10.5px] font-mono-num text-[#778196]">
                            <span>
                              {ver.fileCount} 文件 · 实占 {formatBytes(ver.totalStoredSize)}
                            </span>
                            <span title="创建时间">{formatExactTime(ver.createdAt).slice(5)}</span>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            {/* Associated Files Collapsible Accordion */}
            <div className="px-3.5 pb-4 pt-2 border-t border-[#202531]">
              <div className="flex items-center justify-between mb-2">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-[#6E788C]">
                  关联文件清单 ({displayFiles.length})
                </span>
                <span className="text-[10.5px] text-[#727C90]">
                  {detail && detail.currentFiles.length > 0 ? '快照文件' : '工作区文件'}
                </span>
              </div>

              {groupedFiles.length === 0 ? (
                <div className="text-[11.5px] text-[#6E778B] py-2">暂无可显示的关联文件</div>
              ) : (
                <div className="space-y-1.5">
                  {groupedFiles.map(({ role, files }) => {
                    const meta = FILE_ROLE_META[role];
                    const isOpen = Boolean(openGroups[role]);
                    const totalSize = files.reduce((s, f) => s + f.rawSize, 0);

                    return (
                      <div
                        key={role}
                        className="rounded-lg bg-[#101319] border border-[#212734] overflow-hidden"
                      >
                        <button
                          type="button"
                          onClick={() => toggleGroup(role)}
                          className="w-full px-2.5 py-2 flex items-center justify-between hover:bg-[#161B24] transition cursor-pointer"
                        >
                          <span className="flex items-center gap-2 min-w-0">
                            {isOpen ? (
                              <ChevronDown className="w-3.5 h-3.5 text-[#778296]" />
                            ) : (
                              <ChevronRight className="w-3.5 h-3.5 text-[#778296]" />
                            )}
                            <span
                              className="w-2 h-2 rounded-full shrink-0"
                              style={{ backgroundColor: meta.dotColor }}
                            />
                            <span className="text-[12px] font-medium text-[#DCE2EE] truncate">
                              {meta.groupTitle}
                            </span>
                            <span className="font-mono-num text-[10.5px] text-[#7D879B]">
                              {files.length}
                            </span>
                          </span>
                          <span className="font-mono-num text-[10.5px] text-[#7D879B] shrink-0">
                            {formatBytes(totalSize)}
                          </span>
                        </button>

                        {isOpen && (
                          <div className="border-t border-[#1D222E] divide-y divide-[#1A1F29]">
                            {files.map((file) => (
                              <div
                                key={file.id}
                                className="px-3 py-1.5 flex items-center justify-between gap-2 hover:bg-[#151A22]"
                              >
                                <span
                                  className="text-[11.5px] text-[#BDC6D6] truncate font-mono-num"
                                  title={file.relPath}
                                >
                                  {file.relPath}
                                </span>
                                <span className="flex items-center gap-2 shrink-0 text-[10.5px] font-mono-num text-[#747E92]">
                                  <span>{formatBytes(file.rawSize)}</span>
                                  {file.blake3Hash && (
                                    <span
                                      title={`BLAKE3: ${file.blake3Hash}`}
                                      className="px-1 py-0.2 rounded bg-[#1B202B] text-[#8E9BB0]"
                                    >
                                      {shortHash(file.blake3Hash, 7)}
                                    </span>
                                  )}
                                </span>
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </>
        )}
      </div>

      {/* Bottom Version Actions Grid */}
      <div className="p-3 border-t border-[#222733] bg-[#11141A] grid grid-cols-2 gap-1.5">
        <button
          type="button"
          disabled={versions.length < 2 && compareSelection.length < 2}
          onClick={handleCompareButton}
          title={
            compareSelection.length === 2
              ? '对比勾选的两个版本'
              : versions.length >= 2
                ? '对比当前选中版本与上一版本的 PMX 及文件差异'
                : '至少需要 2 个版本才能进行差异对比'
          }
          className="h-8 px-2.5 rounded-lg bg-[#1A202C] hover:bg-[#232B3B] disabled:opacity-40 disabled:cursor-not-allowed border border-[#2B3446] text-[12px] font-medium text-[#DCE3F0] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <GitCompareArrows className="w-3.5 h-3.5 text-[#5E9BFF]" />
          <span>对比</span>
        </button>

        <button
          type="button"
          disabled={!selectedVersion}
          onClick={() => selectedVersion && onOpenRestore(selectedVersion)}
          title="将选中的版本安全恢复到工作目录（自动先创建备份快照）"
          className="h-8 px-2.5 rounded-lg bg-[#1A202C] hover:bg-[#232B3B] disabled:opacity-40 disabled:cursor-not-allowed border border-[#2B3446] text-[12px] font-medium text-[#DCE3F0] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <RotateCcw className="w-3.5 h-3.5 text-amber-400" />
          <span>恢复</span>
        </button>

        <button
          type="button"
          disabled={!selectedVersion}
          onClick={() => selectedVersion && onToggleRelease(selectedVersion)}
          className={`h-8 px-2.5 rounded-lg disabled:opacity-40 disabled:cursor-not-allowed border text-[12px] font-medium flex items-center justify-center gap-1.5 transition cursor-pointer ${
            selectedVersion?.isRelease
              ? 'bg-[#F5B942]/15 hover:bg-[#F5B942]/22 border-[#F5B942]/40 text-[#FFD57A]'
              : 'bg-[#1A202C] hover:bg-[#232B3B] border-[#2B3446] text-[#DCE3F0]'
          }`}
        >
          <Star
            className={`w-3.5 h-3.5 ${
              selectedVersion?.isRelease ? 'fill-[#F5B942] text-[#F5B942]' : 'text-[#F5B942]'
            }`}
          />
          <span>{selectedVersion?.isRelease ? '取消正式版' : '设为正式版'}</span>
        </button>

        <button
          type="button"
          disabled={importingSavePoints}
          onClick={onImportSavePoints}
          title={
            savePointsAvailable > 0
              ? `检测到 ${savePointsAvailable} 条 SavePoints 记录，点击导入到版本历史`
              : '扫描并导入该变体目录下的 SavePoints 历史存档'
          }
          className="h-8 px-2.5 rounded-lg bg-[#1A202C] hover:bg-[#232B3B] disabled:opacity-45 border border-[#2B3446] text-[12px] font-medium text-[#DCE3F0] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          {importingSavePoints ? (
            <Loader2 className="w-3.5 h-3.5 animate-spin text-teal-400" />
          ) : (
            <Download className="w-3.5 h-3.5 text-teal-400" />
          )}
          <span className="truncate">
            导入 SavePoints{savePointsAvailable > 0 ? ` (${savePointsAvailable})` : ''}
          </span>
        </button>

        {nasConfigured && (
          <button
            type="button"
            disabled={!selectedVersion || pushingToNas}
            onClick={() => selectedVersion && onPushToNas(selectedVersion)}
            title={
              selectedVersion
                ? `将版本 ${selectedVersion.versionLabel} 增量去重推送至 NAS 远程历史仓库`
                : '请先创建并选择一个版本快照'
            }
            className="col-span-2 h-8 px-3 rounded-lg bg-[#18253B] hover:bg-[#203250] disabled:opacity-40 disabled:cursor-not-allowed border border-[#355080] text-[12px] font-medium text-[#A9CAFF] flex items-center justify-center gap-1.5 transition cursor-pointer"
          >
            {pushingToNas ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin text-[#5E9BFF]" />
            ) : (
              <CloudUpload className="w-3.5 h-3.5 text-[#5E9BFF]" />
            )}
            <span>
              {pushingToNas
                ? '正在去重推送至 NAS...'
                : `推送 ${selectedVersion?.versionLabel ?? ''} 到 NAS`}
            </span>
          </button>
        )}
      </div>
    </aside>
  );
}
