/**
 * Inline text editing on the stage: a plain-text editable box laid over the
 * text node (same matrix, font, size, weight, colour). Commits on blur or
 * ⌘/Ctrl+Enter, cancels on Escape.
 */
import { useEffect, useRef, type CSSProperties } from "react";
import { useStudio } from "../state";
import { cancelText, commitText } from "../tools/text";
import { mul, scaleFactor, toCss } from "./matrix";
import { useStage, viewMat } from "./store";

function family(font: string): string {
  return /(sans-serif|serif|monospace|cursive|fantasy|system-ui)\s*$/i.test(font) ? font : `${font}, sans-serif`;
}

/** The text editor overlay (renders nothing when no edit is open). */
export function TextEditor() {
  const t = useStage((s) => s.text);
  useStudio((s) => s.viewport);
  const ref = useRef<HTMLDivElement | null>(null);
  const closing = useRef(false);

  useEffect(() => {
    const el = ref.current;
    if (!t || !el) return;
    closing.current = false;
    el.textContent = t.text;
    el.focus({ preventScroll: true });
    const range = document.createRange();
    range.selectNodeContents(el);
    if (!t.node) range.collapse(false);
    const sel = window.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
    // Open once per edit session (t identity).
  }, [t]);

  if (!t) return null;
  const m = mul(viewMat(), t.mat);
  const inv = 1 / Math.max(1e-6, scaleFactor(m));
  const finish = () => {
    if (closing.current) return;
    closing.current = true;
    void commitText(ref.current?.innerText ?? "");
  };
  return (
    <div className="st-text" style={{ transform: toCss(m), "--inv": inv } as CSSProperties}>
      <div
        ref={ref}
        className="st-text__input"
        data-align={t.align}
        role="textbox"
        aria-label={t.node ? "Edit text" : "New text"}
        aria-multiline="true"
        contentEditable="plaintext-only"
        suppressContentEditableWarning
        spellCheck={false}
        style={{ fontFamily: family(t.font), fontSize: `${t.size}px`, fontWeight: t.weight, color: t.color, lineHeight: t.lineHeight }}
        onBlur={finish}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            finish();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            closing.current = true;
            cancelText();
          }
        }}
      />
    </div>
  );
}
