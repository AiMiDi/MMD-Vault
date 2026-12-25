import { useEffect, useState } from 'react';
import {
  ChevronLeft,
  ChevronRight,
  FlipHorizontal2,
  RotateCcw,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import {
  clampZoom,
  DEFAULT_ZOOM_PAN,
  ZoomPanImagePane,
  type ZoomPanState,
} from './ZoomPanImagePane';

export interface ModelPreviewLightboxProps {
  open: boolean;
  title: string;
  subtitle?: string;
  images: string[];
  initialIndex?: number;
  onClose: () => void;
}

export function ModelPreviewLightbox({
  open,
  title,
  subtitle,
  images,
  initialIndex = 0,
  onClose,
}: ModelPreviewLightboxProps) {
  const [activeIndex, setActiveIndex] = useState(0);
  const [view, setView] = useState<ZoomPanState>(DEFAULT_ZOOM_PAN);
  const [flippedH, setFlippedH] = useState(false);

  const safeIndex =
    images.length > 0 ? Math.min(Math.max(activeIndex, 0), images.length - 1) : 0;
  const activeUrl = images[safeIndex] ?? null;

  useEffect(() => {
    if (!open) return;
    const clamped =
      images.length > 0 ? Math.min(Math.max(initialIndex, 0), images.length - 1) : 0;
    setActiveIndex(clamped);
    setView(DEFAULT_ZOOM_PAN);
    setFlippedH(false);
  }, [open, initialIndex, images]);

  useEffect(() => {
    if (!open) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
        return;
      }
      if (e.key === '0') {
        e.preventDefault();
        setView(DEFAULT_ZOOM_PAN);
        return;
      }
      if (e.key === '+' || e.key === '=') {
        e.preventDefault();
        setView((prev) => ({ ...prev, zoom: clampZoom(prev.zoom * 1.25) }));
        return;
      }
      if (e.key === '-') {
        e.preventDefault();
        setView((prev) => ({ ...prev, zoom: clampZoom(prev.zoom / 1.25) }));
        return;
      }
      if (images.length > 1 && e.key === 'ArrowLeft') {
        e.preventDefault();
        setActiveIndex((prev) => (prev - 1 + images.length) % images.length);
        setView(DEFAULT_ZOOM_PAN);
        return;
      }
      if (images.length > 1 && e.key === 'ArrowRight') {
        e.preventDefault();
        setActiveIndex((prev) => (prev + 1) % images.length);
        setView(DEFAULT_ZOOM_PAN);
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [open, images.length, onClose]);

  if (!open || !activeUrl) return null;

  const zoomPct = Math.round(view.zoom * 100);

  const goPrev = () => {
    if (images.length <= 1) return;
    setActiveIndex((prev) => (prev - 1 + images.length) % images.length);
    setView(DEFAULT_ZOOM_PAN);
  };

  const goNext = () => {
    if (images.length <= 1) return;
    setActiveIndex((prev) => (prev + 1) % images.length);
    setView(DEFAULT_ZOOM_PAN);
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="预览图大图查看"
      data-testid="model-preview-lightbox"
      onClick={onClose}
      className="fixed inset-0 z-50 bg-[#07090E]/92 backdrop-blur-md flex flex-col select-none animate-modal"
    >
      {/* Top Studio Bar */}
      <div
        onClick={(e) => e.stopPropagation()}
        className="h-12 shrink-0 px-4 border-b border-white/10 bg-[#0E121A]/90 flex items-center justify-between gap-3"
      >
        <div className="flex items-center gap-2.5 min-w-0">
          <div className="min-w-0">
            <div className="text-[13.5px] font-semibold text-[#F1F5FC] truncate">{title}</div>
            {subtitle && (
              <div className="text-[11px] text-[#8B97AE] truncate leading-tight">{subtitle}</div>
            )}
          </div>
          {images.length > 1 && (
            <span className="px-2 py-0.5 rounded-md bg-[#1A2233] border border-white/10 text-[11px] font-mono-num text-[#B6C7E6] shrink-0">
              图 {safeIndex + 1} / {images.length}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <div className="flex items-center rounded-lg bg-[#151B26] border border-white/10 p-0.5">
            <button
              type="button"
              onClick={() => setView((prev) => ({ ...prev, zoom: clampZoom(prev.zoom / 1.25) }))}
              title="缩小 (-)"
              aria-label="缩小"
              className="h-7 w-7 rounded-md hover:bg-white/10 text-[#C2CCE0] hover:text-white flex items-center justify-center transition cursor-pointer"
            >
              <ZoomOut className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => setView(DEFAULT_ZOOM_PAN)}
              title="复位 100% (0)"
              aria-label="复位缩放"
              className="h-7 px-2 rounded-md hover:bg-white/10 text-[11px] font-mono-num text-[#DCE4F5] hover:text-white transition cursor-pointer"
            >
              {zoomPct}%
            </button>
            <button
              type="button"
              onClick={() => setView((prev) => ({ ...prev, zoom: clampZoom(prev.zoom * 1.25) }))}
              title="放大 (+)"
              aria-label="放大"
              className="h-7 w-7 rounded-md hover:bg-white/10 text-[#C2CCE0] hover:text-white flex items-center justify-center transition cursor-pointer"
            >
              <ZoomIn className="w-3.5 h-3.5" />
            </button>
          </div>

          <button
            type="button"
            onClick={() => setFlippedH((v) => !v)}
            aria-pressed={flippedH}
            title="水平镜像翻转"
            aria-label="水平镜像翻转"
            className={`h-8 px-2.5 rounded-lg border text-[11.5px] flex items-center gap-1 transition cursor-pointer ${
              flippedH
                ? 'bg-[#243757] border-[#4F8CFF]/60 text-[#B4D1FF]'
                : 'bg-[#151B26] hover:bg-[#1E2636] border-white/10 text-[#C2CCE0] hover:text-white'
            }`}
          >
            <FlipHorizontal2 className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">镜像</span>
          </button>

          <button
            type="button"
            onClick={() => {
              setView(DEFAULT_ZOOM_PAN);
              setFlippedH(false);
            }}
            title="复位视图"
            aria-label="复位视图"
            className="h-8 w-8 rounded-lg bg-[#151B26] hover:bg-[#1E2636] border border-white/10 text-[#C2CCE0] hover:text-white flex items-center justify-center transition cursor-pointer"
          >
            <RotateCcw className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onClose}
            aria-label="关闭大图预览"
            title="关闭 (Esc)"
            className="h-8 w-8 rounded-lg bg-[#1E2432] hover:bg-rose-500/25 border border-white/10 text-[#C2CCE0] hover:text-rose-200 flex items-center justify-center transition cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      </div>

      {/* Main Zoom/Pan Canvas */}
      <div
        onClick={(e) => e.stopPropagation()}
        className="relative flex-1 min-h-0 flex flex-col overflow-hidden"
      >
        <ZoomPanImagePane
          src={activeUrl}
          alt={`${title} 大图预览 ${safeIndex + 1}`}
          flippedH={flippedH}
          view={view}
          onChangeView={setView}
          viewportTestId="model-preview-lightbox-viewport"
          imageTestId="model-preview-lightbox-image"
        >
          {images.length > 1 && (
            <>
              <button
                type="button"
                onClick={goPrev}
                aria-label="上一张预览图"
                title="上一张 (←)"
                className="absolute left-4 top-1/2 -translate-y-1/2 z-20 w-10 h-10 rounded-full bg-[#0E121A]/80 hover:bg-[#1E2A40] border border-white/15 text-[#E8EFFA] flex items-center justify-center shadow-lg transition cursor-pointer"
              >
                <ChevronLeft className="w-5 h-5" />
              </button>
              <button
                type="button"
                onClick={goNext}
                aria-label="下一张预览图"
                title="下一张 (→)"
                className="absolute right-4 top-1/2 -translate-y-1/2 z-20 w-10 h-10 rounded-full bg-[#0E121A]/80 hover:bg-[#1E2A40] border border-white/15 text-[#E8EFFA] flex items-center justify-center shadow-lg transition cursor-pointer"
              >
                <ChevronRight className="w-5 h-5" />
              </button>
            </>
          )}
        </ZoomPanImagePane>

        {/* Bottom Filmstrip Tabs when 2+ images */}
        {images.length > 1 && (
          <div className="shrink-0 pb-3 pt-1 flex items-center justify-center gap-2">
            {images.map((url, idx) => (
              <button
                key={url}
                type="button"
                onClick={() => {
                  setActiveIndex(idx);
                  setView(DEFAULT_ZOOM_PAN);
                }}
                aria-label={`切换到图 ${idx + 1}`}
                className={`h-11 w-16 rounded-lg overflow-hidden border-2 transition cursor-pointer bg-[#0D1016] ${
                  idx === safeIndex
                    ? 'border-[#4F8CFF] shadow-[0_0_0_2px_rgba(79,140,255,0.28)]'
                    : 'border-white/15 opacity-60 hover:opacity-100'
                }`}
              >
                <img
                  src={url}
                  alt={`${title} 缩略图 ${idx + 1}`}
                  className="w-full h-full object-cover"
                />
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
