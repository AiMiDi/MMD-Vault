import { useMemo, useState } from 'react';
import {
  Image as ImageIcon,
  Loader2,
  Maximize2,
  Search,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import { buildBlobUrl, buildRawFileUrl } from '../../api/vaultApi';
import type { TextureItem } from '../../types/models';
import {
  formatBytes,
  getBaseName,
  getFileExtension,
  shortHash,
} from '../../utils/format';
import { ModalShell } from './ModalShell';

interface TextureBrowserModalProps {
  open: boolean;
  onClose: () => void;
  titleSubtitle: string;
  textures: TextureItem[];
  loading: boolean;
}

function TexturePreviewTile({
  item,
  onClick,
}: {
  item: TextureItem;
  onClick: () => void;
}) {
  const [failed, setFailed] = useState(false);
  const src =
    !failed
      ? buildBlobUrl(item.blake3Hash) ?? buildRawFileUrl(item.absSourcePath)
      : null;
  const ext = item.format || getFileExtension(item.relPath) || 'IMG';

  return (
    <button
      type="button"
      onClick={onClick}
      className="group rounded-xl bg-[#10141B] border border-[#242B39] hover:border-[#4F8CFF]/60 overflow-hidden text-left flex flex-col transition cursor-pointer"
    >
      <div className="relative aspect-square bg-checkerboard flex items-center justify-center overflow-hidden">
        {src ? (
          <img
            src={src}
            alt={item.relPath}
            loading="lazy"
            onError={() => setFailed(true)}
            className="w-full h-full object-contain group-hover:scale-105 transition-transform duration-200"
          />
        ) : (
          <div className="flex flex-col items-center gap-1.5 text-[#788399]">
            <ImageIcon className="w-7 h-7 opacity-60" />
            <span className="font-mono-num text-[10.5px] px-1.5 py-0.5 rounded bg-black/40">
              {ext}
            </span>
          </div>
        )}
        <span className="absolute top-2 left-2 px-1.5 py-0.5 rounded bg-black/70 backdrop-blur-sm border border-white/10 font-mono-num text-[10px] font-semibold text-emerald-300">
          {ext}
        </span>
        <span className="absolute top-2 right-2 p-1 rounded bg-black/60 text-white/80 opacity-0 group-hover:opacity-100 transition">
          <Maximize2 className="w-3.5 h-3.5" />
        </span>
      </div>

      <div className="p-2.5 space-y-1">
        <div
          className="text-[12px] font-medium text-[#E8EDF7] truncate font-mono-num"
          title={item.relPath}
        >
          {getBaseName(item.relPath)}
        </div>
        <div className="flex items-center justify-between text-[10.5px] font-mono-num text-[#7E899E]">
          <span>
            {item.width && item.height ? `${item.width}×${item.height}` : '贴图文件'}
          </span>
          <span>{formatBytes(item.rawSize)}</span>
        </div>
      </div>
    </button>
  );
}

export function TextureBrowserModal({
  open,
  onClose,
  titleSubtitle,
  textures,
  loading,
}: TextureBrowserModalProps) {
  const [query, setQuery] = useState('');
  const [formatFilter, setFormatFilter] = useState<string>('ALL');
  const [lightboxItem, setLightboxItem] = useState<TextureItem | null>(null);
  const [zoom, setZoom] = useState<number>(1);

  const formats = useMemo(() => {
    const set = new Set<string>();
    for (const t of textures) {
      const f = (t.format || getFileExtension(t.relPath) || '').toUpperCase();
      if (f) set.add(f);
    }
    return Array.from(set).sort();
  }, [textures]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return textures.filter((t) => {
      const fmt = (t.format || getFileExtension(t.relPath)).toUpperCase();
      if (formatFilter !== 'ALL' && fmt !== formatFilter) return false;
      if (q && !t.relPath.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [textures, query, formatFilter]);

  const lightboxSrc = lightboxItem
    ? buildBlobUrl(lightboxItem.blake3Hash) ?? buildRawFileUrl(lightboxItem.absSourcePath)
    : null;

  return (
    <>
      <ModalShell
        open={open}
        onClose={() => {
          setLightboxItem(null);
          onClose();
        }}
        title="贴图浏览器"
        subtitle={`${titleSubtitle} · 共 ${textures.length} 张贴图`}
        icon={
          <div className="w-8 h-8 rounded-lg bg-emerald-500/15 border border-emerald-500/35 flex items-center justify-center">
            <ImageIcon className="w-4 h-4 text-emerald-400" />
          </div>
        }
        maxWidthClass="max-w-5xl"
        footer={
          <button
            type="button"
            onClick={onClose}
            className="h-8.5 px-4 rounded-lg bg-[#232A38] hover:bg-[#2B3446] text-[12.5px] font-medium text-white transition cursor-pointer"
          >
            关闭
          </button>
        }
      >
        <div className="space-y-4">
          {/* Search + Format Pills */}
          <div className="flex flex-wrap items-center gap-2.5">
            <div className="relative flex-1 min-w-[200px]">
              <Search className="w-3.5 h-3.5 text-[#788399] absolute left-3 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="筛选贴图文件名或路径（如 hair / albedo / spa）..."
                className="w-full h-8.5 pl-8.5 pr-3 rounded-lg bg-[#0F1218] border border-[#282F3E] text-[12.5px] text-white placeholder:text-[#667084] focus:outline-none focus:border-[#4F8CFF]"
              />
            </div>

            <div className="flex items-center gap-1 flex-wrap">
              <button
                type="button"
                onClick={() => setFormatFilter('ALL')}
                className={`px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer transition ${
                  formatFilter === 'ALL'
                    ? 'bg-[#25324A] text-[#94BCFF]'
                    : 'bg-[#10141B] text-[#8E98AC] hover:text-white'
                }`}
              >
                全部 ({textures.length})
              </button>
              {formats.map((fmt) => (
                <button
                  key={fmt}
                  type="button"
                  onClick={() => setFormatFilter(fmt)}
                  className={`px-2.5 py-1 rounded-lg text-[11px] font-mono-num font-medium cursor-pointer transition ${
                    formatFilter === fmt
                      ? 'bg-emerald-500/20 text-emerald-300'
                      : 'bg-[#10141B] text-[#8E98AC] hover:text-white'
                  }`}
                >
                  {fmt}
                </button>
              ))}
            </div>
          </div>

          {loading ? (
            <div className="py-16 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
              <Loader2 className="w-6 h-6 animate-spin text-emerald-400" />
              <span className="text-[12.5px]">正在读取版本关联贴图...</span>
            </div>
          ) : filtered.length === 0 ? (
            <div className="py-14 text-center text-[12.5px] text-[#7A8499]">
              未找到匹配的贴图文件
            </div>
          ) : (
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 gap-3">
              {filtered.map((tex) => (
                <TexturePreviewTile
                  key={`${tex.relPath}-${tex.blake3Hash ?? ''}`}
                  item={tex}
                  onClick={() => {
                    setZoom(1);
                    setLightboxItem(tex);
                  }}
                />
              ))}
            </div>
          )}
        </div>
      </ModalShell>

      {/* Lightbox Zoom Overlay */}
      {lightboxItem && (
        <div
          className="fixed inset-0 z-[60] bg-black/88 backdrop-blur-sm flex flex-col"
          onClick={() => setLightboxItem(null)}
        >
          <div
            className="h-12 px-4 bg-[#12161E]/95 border-b border-[#252C3B] flex items-center justify-between gap-3 shrink-0"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="min-w-0">
              <div className="text-[13px] font-semibold text-white font-mono-num truncate">
                {lightboxItem.relPath}
              </div>
              <div className="text-[11px] font-mono-num text-[#8B95A8]">
                {lightboxItem.width && lightboxItem.height
                  ? `${lightboxItem.width} × ${lightboxItem.height} · `
                  : ''}
                {formatBytes(lightboxItem.rawSize)} · BLAKE3 {shortHash(lightboxItem.blake3Hash, 12)}
              </div>
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={() => setZoom((z) => Math.max(0.5, Number((z - 0.25).toFixed(2))))}
                className="p-1.5 rounded-lg bg-[#1D2330] hover:bg-[#273042] text-white cursor-pointer"
                title="缩小"
              >
                <ZoomOut className="w-4 h-4" />
              </button>
              <span className="font-mono-num text-[11.5px] text-[#DCE2EE] w-12 text-center">
                {Math.round(zoom * 100)}%
              </span>
              <button
                type="button"
                onClick={() => setZoom((z) => Math.min(3, Number((z + 0.25).toFixed(2))))}
                className="p-1.5 rounded-lg bg-[#1D2330] hover:bg-[#273042] text-white cursor-pointer"
                title="放大"
              >
                <ZoomIn className="w-4 h-4" />
              </button>
              <button
                type="button"
                onClick={() => setLightboxItem(null)}
                className="ml-2 p-1.5 rounded-lg bg-[#1D2330] hover:bg-rose-500/30 text-white cursor-pointer"
                title="关闭预览"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          <div
            className="flex-1 overflow-auto flex items-center justify-center p-6"
            onClick={(e) => e.stopPropagation()}
          >
            {lightboxSrc ? (
              <div className="bg-checkerboard rounded-xl p-2 border border-white/10 shadow-2xl">
                <img
                  src={lightboxSrc}
                  alt={lightboxItem.relPath}
                  style={{ transform: `scale(${zoom})`, transformOrigin: 'center' }}
                  className="max-h-[75vh] max-w-[85vw] object-contain transition-transform duration-150"
                />
              </div>
            ) : (
              <div className="p-8 rounded-xl bg-[#161B24] border border-[#283042] text-center text-[#9BA5B8]">
                当前离线预览模式无本地贴图二进制流，连接后端后可直接查看原图。
              </div>
            )}
          </div>
        </div>
      )}
    </>
  );
}
