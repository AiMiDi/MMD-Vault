import { useEffect, useRef, useState, type ReactNode } from 'react';

export interface ZoomPanState {
  zoom: number;
  panX: number;
  panY: number;
}

export const DEFAULT_ZOOM_PAN: ZoomPanState = { zoom: 1, panX: 0, panY: 0 };
export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 6;

export function clampZoom(zoom: number): number {
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
}

interface ZoomPanImagePaneProps {
  src: string;
  alt: string;
  flippedH: boolean;
  view: ZoomPanState;
  onChangeView: (updater: ZoomPanState | ((prev: ZoomPanState) => ZoomPanState)) => void;
  viewportTestId?: string;
  imageTestId?: string;
  showHint?: boolean;
  children?: ReactNode;
}

/**
 * PureRef / Eagle-inspired interactive image viewport:
 * - Non-passive wheel zoom (25%–600%), cursor-anchored around the pointer
 * - Left-button drag panning with pointer capture (mirror-safe transform order)
 * - Double-click instant reset to 100% centered
 */
export function ZoomPanImagePane({
  src,
  alt,
  flippedH,
  view,
  onChangeView,
  viewportTestId,
  imageTestId,
  showHint = true,
  children,
}: ZoomPanImagePaneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<ZoomPanState>(view);
  viewRef.current = view;

  const [dragging, setDragging] = useState(false);
  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    startPanX: number;
    startPanY: number;
  } | null>(null);

  // Attach non-passive wheel listener so container scrolling is cleanly prevented
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;

    const handleWheel = (e: WheelEvent) => {
      if (e.deltaY === 0) return;
      e.preventDefault();
      e.stopPropagation();

      const rect = el.getBoundingClientRect();
      const hasRect = rect.width > 0 && rect.height > 0;
      const mouseOffsetX = hasRect ? e.clientX - (rect.left + rect.width / 2) : 0;
      const mouseOffsetY = hasRect ? e.clientY - (rect.top + rect.height / 2) : 0;

      // Smooth multiplicative zoom (~1.25x per standard 100px mouse wheel notch, silky on trackpads)
      const clampedDelta = Math.min(140, Math.abs(e.deltaY));
      const factor = Math.exp(-Math.sign(e.deltaY) * clampedDelta * 0.0022);

      onChangeView((prev) => {
        const nextZoom = clampZoom(prev.zoom * factor);
        if (Math.abs(nextZoom - prev.zoom) < 1e-4) return prev;
        const ratio = nextZoom / prev.zoom;
        const nextPanX = mouseOffsetX - (mouseOffsetX - prev.panX) * ratio;
        const nextPanY = mouseOffsetY - (mouseOffsetY - prev.panY) * ratio;
        return { zoom: nextZoom, panX: nextPanX, panY: nextPanY };
      });
    };

    el.addEventListener('wheel', handleWheel, { passive: false });
    return () => el.removeEventListener('wheel', handleWheel);
  }, [onChangeView]);

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('button, a, input, select, textarea')) return;

    e.preventDefault();
    dragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      startPanX: viewRef.current.panX,
      startPanY: viewRef.current.panY,
    };
    setDragging(true);
    try {
      e.currentTarget.setPointerCapture?.(e.pointerId);
    } catch {
      // Ignore synthetic events in jsdom without active pointer capture
    }
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    const nextPanX = drag.startPanX + (e.clientX - drag.startX);
    const nextPanY = drag.startPanY + (e.clientY - drag.startY);
    onChangeView((prev) => ({ ...prev, panX: nextPanX, panY: nextPanY }));
  };

  const endDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setDragging(false);
    try {
      if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
        e.currentTarget.releasePointerCapture?.(e.pointerId);
      }
    } catch {
      // Ignore release errors
    }
  };

  const handleDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement | null;
    if (target?.closest('button, a, input, select, textarea')) return;
    onChangeView(DEFAULT_ZOOM_PAN);
  };

  const zoomPct = Math.round(view.zoom * 100);

  return (
    <div
      ref={containerRef}
      data-testid={viewportTestId}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onDoubleClick={handleDoubleClick}
      style={{ touchAction: 'none' }}
      className={`relative w-full h-full flex-1 min-h-0 overflow-hidden flex items-center justify-center p-4 select-none ${
        dragging ? 'cursor-grabbing' : 'cursor-grab'
      }`}
    >
      <img
        src={src}
        alt={alt}
        draggable={false}
        data-testid={imageTestId}
        data-flipped={flippedH ? 'true' : 'false'}
        data-zoom={zoomPct}
        data-pan-x={Math.round(view.panX)}
        data-pan-y={Math.round(view.panY)}
        style={{
          transform: `translate3d(${view.panX}px, ${view.panY}px, 0) scale(${view.zoom}) scaleX(${flippedH ? -1 : 1})`,
          transformOrigin: 'center center',
        }}
        className={`max-w-full max-h-full object-contain select-none pointer-events-none ${
          dragging ? 'transition-none' : 'transition-transform duration-75'
        }`}
      />

      {children}

      {showHint && (
        <div className="pointer-events-none absolute bottom-2.5 left-1/2 -translate-x-1/2 z-10 px-2.5 py-0.5 rounded-full bg-[#0B0E14]/75 border border-white/10 text-[10.5px] text-[#98A6BE] backdrop-blur-sm whitespace-nowrap">
          滚轮缩放 · 拖拽移动 · 双击或按 0 复位
        </div>
      )}
    </div>
  );
}
