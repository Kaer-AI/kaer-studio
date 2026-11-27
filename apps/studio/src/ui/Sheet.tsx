import { useId, useRef, type CSSProperties, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { useHotkeyScope } from "../lib/hotkeys";
import { IconButton } from "./Button";
import { Portal, useDismiss, useFocusTrap, usePresence } from "./floating";

/** Props for {@link Sheet}. */
export interface SheetProps {
  open: boolean;
  onClose: () => void;
  /** Instrument Serif title. */
  title: ReactNode;
  description?: ReactNode;
  /** Footer actions (right-aligned). */
  footer?: ReactNode;
  /** Muted text at the start of the footer. */
  footerNote?: ReactNode;
  /** Grain-gradient header. `true`, or a seed string to vary the art. Default true. */
  art?: boolean | string;
  /** sm 400, md 480 (default), lg 640. */
  size?: "sm" | "md" | "lg";
  /** Close when clicking the backdrop. Default true. */
  dismissible?: boolean;
  children?: ReactNode;
  className?: string;
}

const ART_PALETTES: Array<[string, string, string]> = [
  ["#0b9d89", "#f4c9a3", "#2b1d4d"],
  ["#2dd4bf", "#ffd27a", "#1d2433"],
  ["#0b9d89", "#c7b8ff", "#101820"],
  ["#14b8a6", "#ffb88c", "#3a1f4a"],
];

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i += 1) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0;
}

/** Deterministic art variables from a seed. */
function artStyle(seed: string): CSSProperties {
  const h = hash(seed);
  const [c1, c2, c3] = ART_PALETTES[h % ART_PALETTES.length];
  const pct = (shift: number, lo: number, span: number) => `${lo + ((h >>> shift) % span)}%`;
  return {
    "--art-c1": c1,
    "--art-c2": c2,
    "--art-c3": c3,
    "--art-x1": pct(3, 0, 30),
    "--art-y1": pct(7, 90, 40),
    "--art-x2": pct(11, 65, 30),
    "--art-y2": pct(15, -20, 30),
    "--art-x3": pct(19, 40, 30),
    "--art-y3": pct(23, 60, 40),
  } as CSSProperties;
}

/**
 * Centred modal with a grain-gradient art header and a serif title. Traps
 * focus, closes on Escape (and backdrop click), restores focus on close.
 * Put `data-autofocus` on the field that should get focus first.
 */
export function Sheet({ open, onClose, title, description, footer, footerNote, art = true, size = "md", dismissible = true, children, className }: SheetProps) {
  const { mounted, state } = usePresence(open, 140);
  const panel = useRef<HTMLDivElement | null>(null);
  const titleId = useId();
  const descId = useId();
  useFocusTrap(panel, open && mounted);
  useHotkeyScope("sheet", open, { exclusive: true });
  useDismiss(open, [() => panel.current], () => onClose(), { outside: dismissible });
  if (!mounted) return null;
  const seed = typeof art === "string" ? art : typeof title === "string" ? title : "kaer";
  return (
    <Portal>
      <div className="k-scrim" data-state={state}>
        <div
          ref={panel}
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          aria-describedby={description ? descId : undefined}
          className={cx("k-sheet", className)}
          data-size={size}
          tabIndex={-1}
        >
          {art && <div className="k-sheet__art" style={artStyle(seed)} aria-hidden="true" />}
          <IconButton
            icon="close"
            label="Close"
            shortcut="escape"
            size="sm"
            className="k-sheet__close"
            data-on-art={art ? "" : undefined}
            onClick={onClose}
            tooltipPlacement="left"
          />
          <div className="k-sheet__head">
            <h2 id={titleId} className="k-sheet__title">
              {title}
            </h2>
            {description && (
              <p id={descId} className="k-sheet__desc">
                {description}
              </p>
            )}
          </div>
          {children != null && <div className="k-sheet__body">{children}</div>}
          {(footer || footerNote) && (
            <div className="k-sheet__foot">
              {footerNote && <span className="k-sheet__foot-start">{footerNote}</span>}
              {footer}
            </div>
          )}
        </div>
      </div>
    </Portal>
  );
}
