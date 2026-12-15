import { useEffect, type ReactNode } from 'react';
import { X } from 'lucide-react';

interface ModalShellProps {
  open: boolean;
  onClose: () => void;
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  headerActions?: ReactNode;
  maxWidthClass?: string;
  dialogClassName?: string;
  bodyClassName?: string;
  fullscreen?: boolean;
  children: ReactNode;
  footer?: ReactNode;
}

export function ModalShell({
  open,
  onClose,
  title,
  subtitle,
  icon,
  headerActions,
  maxWidthClass = 'max-w-2xl',
  dialogClassName,
  bodyClassName,
  fullscreen = false,
  children,
  footer,
}: ModalShellProps) {
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  const dialogClasses = fullscreen
    ? 'w-screen h-screen max-w-none max-h-none rounded-none border-0'
    : dialogClassName
      ? `${dialogClassName} rounded-2xl border border-[#2C3445]`
      : `w-full ${maxWidthClass} max-h-[88vh] rounded-2xl border border-[#2C3445]`;

  return (
    <div
      className={`fixed inset-0 z-50 flex items-center justify-center bg-black/70 backdrop-blur-[3px] ${
        fullscreen ? 'p-0' : 'p-4'
      }`}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${dialogClasses} bg-[#151921] shadow-[0_24px_72px_rgba(0,0,0,0.72)] flex flex-col overflow-hidden animate-modal`}
      >
        <div className="px-5 py-3 border-b border-[#242A37] bg-[#181D26] flex items-center justify-between gap-3 shrink-0">
          <div className="flex items-center gap-2.5 min-w-0">
            {icon && <div className="shrink-0">{icon}</div>}
            <div className="min-w-0">
              <h3 className="text-[15px] font-semibold text-[#F2F5FA] truncate">{title}</h3>
              {subtitle && (
                <p className="text-[11.5px] text-[#8892A6] truncate mt-0.5">{subtitle}</p>
              )}
            </div>
          </div>
          <div className="flex items-center gap-1.5 shrink-0">
            {headerActions}
            <button
              type="button"
              onClick={onClose}
              aria-label="关闭"
              className="p-1.5 rounded-lg text-[#8A94A6] hover:text-white hover:bg-[#252C3B] transition cursor-pointer shrink-0"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        <div className={bodyClassName ?? 'flex-1 overflow-y-auto p-5'}>{children}</div>

        {footer && (
          <div className="px-5 py-3 border-t border-[#242A37] bg-[#12161D] flex items-center justify-end gap-2 shrink-0">
            {footer}
          </div>
        )}
      </div>
    </div>
  );
}
