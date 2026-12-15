import { AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';

export interface ToastMessage {
  id: string;
  kind: 'success' | 'error' | 'info';
  title: string;
  description?: string;
}

interface ToastHostProps {
  toasts: ToastMessage[];
  onDismiss: (id: string) => void;
}

export function ToastHost({ toasts, onDismiss }: ToastHostProps) {
  if (toasts.length === 0) return null;

  return (
    <div className="fixed bottom-14 right-4 z-50 flex flex-col gap-2 max-w-sm w-full pointer-events-none">
      {toasts.map((toast) => {
        const styles =
          toast.kind === 'success'
            ? 'border-emerald-500/40 bg-[#131C1A]/95 text-emerald-100'
            : toast.kind === 'error'
              ? 'border-rose-500/40 bg-[#1E1418]/95 text-rose-100'
              : 'border-[#4F8CFF]/40 bg-[#151B27]/95 text-[#E8EEF9]';
        const Icon =
          toast.kind === 'success'
            ? CheckCircle2
            : toast.kind === 'error'
              ? AlertTriangle
              : Info;
        const iconColor =
          toast.kind === 'success'
            ? 'text-emerald-400'
            : toast.kind === 'error'
              ? 'text-rose-400'
              : 'text-[#5E9BFF]';

        return (
          <div
            key={toast.id}
            className={`pointer-events-auto rounded-xl border px-3.5 py-2.5 shadow-2xl backdrop-blur-md flex items-start gap-2.5 animate-modal ${styles}`}
          >
            <Icon className={`w-4 h-4 shrink-0 mt-0.5 ${iconColor}`} />
            <div className="flex-1 min-w-0">
              <div className="text-[12.5px] font-semibold leading-snug">{toast.title}</div>
              {toast.description && (
                <div className="text-[11.5px] opacity-80 mt-0.5 break-words leading-snug">
                  {toast.description}
                </div>
              )}
            </div>
            <button
              type="button"
              onClick={() => onDismiss(toast.id)}
              className="p-0.5 rounded hover:bg-white/10 opacity-70 hover:opacity-100 transition cursor-pointer"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
