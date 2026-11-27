import { useEffect, useRef } from "react";
import { Icon } from "../icons";
import { dismissToast, useUi, type Toast } from "../lib/store";
import { Dot } from "./Badge";
import { Portal } from "./floating";

/** Renders `ui.toasts` bottom-centre. Mount once (the shell does). Use `toast()` from lib/store to show one. */
export function Toaster() {
  const toasts = useUi((u) => u.toasts);
  return (
    <Portal>
      <div className="k-toaster" role="region" aria-label="Notifications" aria-live="polite" data-dismiss-ignore="">
        {toasts.map((t) => (
          <ToastLine key={t.id} toast={t} />
        ))}
      </div>
    </Portal>
  );
}

function ToastLine({ toast: t }: { toast: Toast }) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const remaining = useRef(t.duration);
  const started = useRef(0);
  const start = () => {
    if (!t.duration) return;
    started.current = Date.now();
    timer.current = setTimeout(() => dismissToast(t.id), remaining.current);
  };
  const pause = () => {
    if (!timer.current) return;
    clearTimeout(timer.current);
    timer.current = null;
    remaining.current = Math.max(800, remaining.current - (Date.now() - started.current));
  };
  useEffect(() => {
    start();
    return pause;
    // Start once per toast; hover pauses and resumes.
  }, []);
  return (
    <div className="k-toast" role={t.tone === "danger" ? "alert" : "status"} onPointerEnter={pause} onPointerLeave={start}>
      {t.tone !== "neutral" && <Dot tone={t.tone} />}
      <span className="k-toast__msg">{t.message}</span>
      {t.action && (
        <button
          type="button"
          className="k-toast__action"
          onClick={() => {
            t.action?.run();
            dismissToast(t.id);
          }}
        >
          {t.action.label}
        </button>
      )}
      <button type="button" className="k-toast__close" aria-label="Dismiss" onClick={() => dismissToast(t.id)}>
        <Icon name="close" size={12} />
      </button>
    </div>
  );
}
