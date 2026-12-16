import {
  Activity,
  Box,
  Copy,
  Download,
  FolderOpen,
  GitBranch,
  Image as ImageIcon,
  PackageCheck,
  Scissors,
  Server,
  Sparkles,
} from 'lucide-react';
import type { ExternalApp, VariantSummary, VersionFile, VersionRecord } from '../types/models';

interface BottomDockProps {
  variant: VariantSummary | null;
  selectedVersion: VersionRecord | null;
  files: VersionFile[];
  canLaunchDesktop: boolean;
  v2Enabled: boolean;
  onLaunchApp: (app: ExternalApp, targetPath: string) => void;
  onCopyPath: (path: string) => void;
  onOpenTextures: () => void;
  onOpenExport: () => void;
  onOpenDownload?: () => void;
  onOpenCreateBranch?: () => void;
  onOpenCompatibility?: () => void;
  onOpenPreview3d?: () => void;
}

export function BottomDock({
  variant,
  selectedVersion,
  files,
  canLaunchDesktop,
  v2Enabled,
  onLaunchApp,
  onCopyPath,
  onOpenTextures,
  onOpenExport,
  onOpenDownload,
  onOpenCreateBranch,
  onOpenCompatibility,
  onOpenPreview3d,
}: BottomDockProps) {
  const blendFile = files.find((f) => f.role === 'blend');
  const pmxFile = files.find((f) => f.role === 'pmx');
  const mdFile = files.find((f) => f.role === 'md');
  const textureCount =
    files.filter((f) => f.role === 'texture').length ||
    (variant?.fileCounts.texture ?? 0);

  const hasBlend = Boolean(blendFile) || (variant?.fileCounts.blend ?? 0) > 0;
  const hasPmx = Boolean(pmxFile) || (variant?.fileCounts.pmx ?? 0) > 0;
  const hasMd = Boolean(mdFile) || (variant?.fileCounts.md ?? 0) > 0;
  const hasTextures = textureCount > 0;
  const hasVariant = Boolean(variant);

  const resolvePath = (file?: VersionFile) =>
    file?.absSourcePath || (variant && file ? `${variant.workDir}\\${file.relPath}` : variant?.workDir ?? '');

  const nasHint = '当前为 NAS 网页模式，请在本地电脑客户端启动本地 3D 软件';

  const actions = [
    ...(v2Enabled && onOpenCreateBranch
      ? [
          {
            key: 'branch',
            label: '开分支',
            icon: GitBranch,
            accent: 'text-[#5E9BFF]',
            enabled: hasVariant && Boolean(selectedVersion),
            tooltip: selectedVersion
              ? `从 ${selectedVersion.versionLabel} 创建轻量分支（0 字节新增）`
              : '请先选择已归档版本',
            onClick: onOpenCreateBranch,
          },
        ]
      : []),
    ...(v2Enabled && onOpenDownload
      ? [
          {
            key: 'download',
            label: '下载版本',
            icon: Download,
            accent: 'text-emerald-400',
            enabled: hasVariant && Boolean(selectedVersion),
            tooltip: selectedVersion
              ? `离线安全下载 ${selectedVersion.versionLabel}（单文件 / 依赖包 / ZIP64）`
              : '请先选择已归档版本',
            onClick: onOpenDownload,
          },
        ]
      : []),
    ...(v2Enabled && onOpenPreview3d
      ? [
          {
            key: 'preview3d',
            label: '3D 预览',
            icon: Box,
            accent: 'text-[#74A9FF]',
            enabled: hasVariant && Boolean(selectedVersion) && hasPmx,
            tooltip: hasPmx
              ? '启动交互式 Three.js 3D 视口（材质开关 / 线框 / 骨架 / 刚体）'
              : '当前变体未检测到 PMX 模型文件',
            onClick: onOpenPreview3d,
          },
        ]
      : []),
    ...(v2Enabled && onOpenCompatibility
      ? [
          {
            key: 'compat',
            label: '动作兼容',
            icon: Activity,
            accent: 'text-sky-400',
            enabled: hasVariant && Boolean(selectedVersion) && hasPmx,
            tooltip: hasPmx
              ? '检查 PMX 模型与 VMD/VPD 动作的骨骼及表情覆盖率（只读分析）'
              : '当前变体未检测到 PMX 模型文件',
            onClick: onOpenCompatibility,
          },
        ]
      : []),
    {
      key: 'blender',
      label: '打开 Blender',
      icon: Box,
      accent: 'text-orange-400',
      enabled: canLaunchDesktop && hasVariant && hasBlend,
      tooltip: !canLaunchDesktop
        ? nasHint
        : !hasVariant
          ? '请先选择一个模型变体'
          : hasBlend
            ? `使用 Blender 打开 ${blendFile?.relPath ?? '.blend 文件'}`
            : '当前变体未检测到 .blend 文件',
      onClick: () => onLaunchApp('blender', resolvePath(blendFile)),
    },
    {
      key: 'pmxeditor',
      label: '打开 PMXEditor',
      icon: Sparkles,
      accent: 'text-sky-400',
      enabled: canLaunchDesktop && hasVariant && hasPmx,
      tooltip: !canLaunchDesktop
        ? nasHint
        : !hasVariant
          ? '请先选择一个模型变体'
          : hasPmx
            ? `使用 PmxEditor 打开 ${pmxFile?.relPath ?? '.pmx 文件'}`
            : '当前变体未检测到 .pmx 文件',
      onClick: () => onLaunchApp('pmxeditor', resolvePath(pmxFile)),
    },
    {
      key: 'md',
      label: '打开 MD',
      icon: Scissors,
      accent: 'text-purple-400',
      enabled: canLaunchDesktop && hasVariant && hasMd,
      tooltip: !canLaunchDesktop
        ? nasHint
        : !hasVariant
          ? '请先选择一个模型变体'
          : hasMd
            ? `使用 Marvelous Designer 打开 ${mdFile?.relPath ?? '服装工程'}`
            : '当前变体未检测到 .zprj / .zpac 服装工程',
      onClick: () => onLaunchApp('md', resolvePath(mdFile)),
    },
    {
      key: 'textures',
      label: hasTextures ? `查看贴图 (${textureCount})` : '查看贴图',
      icon: ImageIcon,
      accent: 'text-emerald-400',
      enabled: hasVariant && hasTextures,
      tooltip: !hasVariant
        ? '请先选择一个模型变体'
        : hasTextures
          ? '浏览当前版本的全部关联贴图'
          : '当前变体未检测到贴图资源',
      onClick: onOpenTextures,
    },
    {
      key: 'export',
      label: '导出发布包',
      icon: PackageCheck,
      accent: 'text-amber-400',
      enabled: hasVariant && Boolean(selectedVersion),
      tooltip: !hasVariant
        ? '请先选择一个模型变体'
        : selectedVersion
          ? `导出 ${selectedVersion.versionLabel} 的干净发布包（含 PMX、贴图与说明）`
          : '请先创建一个版本快照后再导出发布包',
      onClick: onOpenExport,
    },
    {
      key: 'explorer',
      label: canLaunchDesktop ? '打开目录' : '复制路径',
      icon: canLaunchDesktop ? FolderOpen : Copy,
      accent: 'text-[#9BB8F0]',
      enabled: hasVariant && Boolean(variant?.workDir),
      tooltip: !variant?.workDir
        ? '请先选择一个模型变体'
        : canLaunchDesktop
          ? `在资源管理器打开 ${variant.workDir}`
          : `复制目录路径 ${variant.workDir}（NAS 网页模式）`,
      onClick: () => {
        if (!variant?.workDir) return;
        if (canLaunchDesktop) {
          onLaunchApp('explorer', variant.workDir);
        } else {
          onCopyPath(variant.workDir);
        }
      },
    },
  ];

  return (
    <footer className="h-[48px] shrink-0 bg-[#14171D] border-t border-[#242934] px-3.5 flex items-center justify-between gap-3 select-none">
      {/* Left Selection Status */}
      <div className="hidden lg:flex items-center gap-2 min-w-0 max-w-[340px]">
        {!canLaunchDesktop && (
          <span
            title="当前连接至 ARM64/Linux NAS 网页服务，支持版本浏览、贴图预览、差异对比与发布包导出"
            className="shrink-0 inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#1B263B] border border-[#344A75] text-[10.5px] font-medium text-[#9AC0FF]"
          >
            <Server className="w-3 h-3" />
            <span>NAS 网页模式</span>
          </span>
        )}
        <span
          className={`w-2 h-2 rounded-full shrink-0 ${
            hasVariant ? 'bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.65)]' : 'bg-[#4E5668]'
          }`}
        />
        {variant ? (
          <div className="truncate text-[12px] text-[#AEB7C7]">
            <span className="font-medium text-[#ECEEF2]">{variant.name}</span>
            {selectedVersion && (
              <span className="ml-1.5 font-mono-num text-[11px] text-[#7CA8FF]">
                {selectedVersion.versionLabel}
              </span>
            )}
          </div>
        ) : (
          <span className="text-[12px] text-[#6B7487]">未选择模型变体</span>
        )}
      </div>

      {/* Action Buttons */}
      <div className="flex-1 lg:flex-initial flex items-center justify-start gap-1.5 overflow-x-auto">
        {actions.filter(act => canLaunchDesktop || !['blender','pmxeditor','md'].includes(act.key)).map((act) => {
          const Icon = act.icon;
          return (
            <button
              key={act.key}
              type="button"
              disabled={!act.enabled}
              onClick={act.onClick}
              title={act.tooltip}
              className="h-8 px-3 rounded-lg bg-[#1A1F28] hover:bg-[#232A38] active:bg-[#283142] disabled:opacity-35 disabled:hover:bg-[#1A1F28] disabled:cursor-not-allowed border border-[#293040] text-[12px] font-medium text-[#DCE2EE] flex items-center gap-1.5 transition cursor-pointer shrink-0"
            >
              <Icon className={`w-3.5 h-3.5 ${act.enabled ? act.accent : 'text-[#677185]'}`} />
              <span>{act.label}</span>
            </button>
          );
        })}
      </div>
    </footer>
  );
}
