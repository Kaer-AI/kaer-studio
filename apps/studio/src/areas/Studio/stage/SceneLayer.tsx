/**
 * The scene layers of the stage, driven imperatively (no React re-render on
 * pan, zoom or hover):
 * - artboard backing + hairline edge and the dot grid offset;
 * - the scene SVG, double-buffered so a new view replaces the old one only
 *   once its images (assets, paint layers) have loaded — no flash;
 * - during playback, the prefetched frame SVG instead of the view;
 * - onion skin: previous / next frames at low opacity.
 */
import { memo, useEffect, useRef, useState } from "react";
import { getFrames } from "../../../lib/api";
import { app } from "../../../lib/store";
import { onionGhosts } from "../layers/cels";
import { studio, useStudio, type StudioState } from "../state";
import { paintTarget } from "../tools/actions";
import { artboard, autoFit, dom, fitBox, fitViewport, patchStage, setViewport, stage, viewport } from "./store";
import { frameSignature } from "./frameSig";
import { layoutScene, live, mountScene, setHidden, tintScene, type SceneDom } from "./svgDom";

/** Onion ghost colours: earlier drawing red, later drawing green (the light-table convention). */
const ONION_PREV = [0.9, 0.22, 0.24] as const;
const ONION_NEXT = [0.12, 0.62, 0.36] as const;

/** The SVG the stage should show now (playback frame or the view). */
function currentSvg(s: StudioState): { svg: string; rev: number; playback: boolean } | null {
  const view = s.view;
  if (!view) return null;
  const pbScene = s.playback.key ? s.playback.key.split("@")[0] : null;
  if (s.timeline.playing && view.scene.kind === "shot" && s.playback.frames && pbScene !== null && pbScene === s.viewKey) {
    const i = s.frame - s.playback.from;
    const f = s.playback.frames[i];
    if (typeof f === "string" && f) return { svg: f, rev: view.rev, playback: true };
  }
  return { svg: view.svg, rev: view.rev, playback: false };
}

/** Resolve when every <image> in the SVG has loaded or failed (bounded by `ms`). */
function imagesReady(root: SVGSVGElement, ms: number): Promise<void> {
  const imgs = Array.from(root.querySelectorAll("image"));
  if (imgs.length === 0 || ms <= 0) return Promise.resolve();
  return new Promise((resolve) => {
    let left = imgs.length;
    const timer = window.setTimeout(resolve, ms);
    const one = () => {
      left -= 1;
      if (left <= 0) {
        window.clearTimeout(timer);
        resolve();
      }
    };
    for (const img of imgs) {
      img.addEventListener("load", one, { once: true });
      img.addEventListener("error", one, { once: true });
    }
  });
}

let shownSeq = 0;

/** Scene SVG + artboard. */
export const SceneLayer = memo(function SceneLayer({ onError }: { onError: (msg: string | null) => void }) {
  const hostA = useRef<HTMLDivElement | null>(null);
  const hostB = useRef<HTMLDivElement | null>(null);
  const backing = useRef<HTMLDivElement | null>(null);
  const edge = useRef<HTMLDivElement | null>(null);
  const guides = useStudio((s) => s.guides);
  const errRef = useRef(onError);
  errRef.current = onError;

  useEffect(() => {
    const hosts = [hostA.current!, hostB.current!];
    hosts[1].style.visibility = "hidden";
    let front = 0;
    let frontDom: SceneDom | null = null;
    let backDom: SceneDom | null = null;
    let lastSvg = "";
    /** Rev of the newest view drawing `lastSvg`. */
    let lastRev = -1;
    /** `lastSvg` is still waiting for its images (not on screen yet). */
    let mounting = false;
    let token = 0;

    const layout = () => {
      const v = viewport();
      const size = stage.get().size;
      const board = artboard();
      for (const d of [frontDom, backDom]) if (d) layoutScene(d, v, size);
      const place = (el: HTMLDivElement | null) => {
        if (!el) return;
        el.style.transform = `translate3d(${v.x}px, ${v.y}px, 0)`;
        el.style.width = `${board.w * v.zoom}px`;
        el.style.height = `${board.h * v.zoom}px`;
      };
      place(backing.current);
      place(edge.current);
      if (dom.root) dom.root.style.backgroundPosition = `${v.x}px ${v.y}px`;
    };

    const sync = () => {
      const cur = currentSvg(studio.get());
      if (!cur) {
        if (lastSvg) {
          hosts.forEach((h) => h.replaceChildren());
          frontDom = null;
          backDom = null;
          live.scene = null;
          lastSvg = "";
          lastRev = -1;
          mounting = false;
          patchStage({ shown: null });
        }
        return;
      }
      if (cur.svg === lastSvg) {
        // A newer rev that draws the same picture (an edit on another frame, a
        // new empty cel off screen) is on screen already, or will be once the
        // mount in flight lands: waiters for that rev must not time out.
        if (cur.rev !== lastRev) {
          lastRev = cur.rev;
          if (!mounting) patchStage({ shown: { rev: cur.rev, seq: ++shownSeq } });
        }
        return;
      }
      lastSvg = cur.svg;
      lastRev = cur.rev;
      const mine = ++token;
      const back = hosts[1 - front];
      let d: SceneDom;
      try {
        // Per-host id prefix: both buffers can be in the page at once.
        d = mountScene(back, cur.svg, front === 0 ? "sb-" : "sa-");
      } catch (e) {
        mounting = false;
        errRef.current(e instanceof Error ? e.message : String(e));
        return;
      }
      errRef.current(null);
      backDom = d;
      back.style.visibility = "hidden";
      layoutScene(d, viewport(), stage.get().size);
      mounting = true;
      void imagesReady(d.root, cur.playback ? 0 : 1500).then(() => {
        if (mine !== token) return;
        mounting = false;
        back.style.visibility = "";
        hosts[front].replaceChildren();
        hosts[front].style.visibility = "hidden";
        front = 1 - front;
        frontDom = d;
        backDom = null;
        live.scene = d;
        const t = stage.get().text;
        if (t?.node) setHidden(d, t.node, true);
        patchStage({ shown: { rev: lastRev, seq: ++shownSeq } });
      });
    };

    const ensureViewport = () => {
      const s = studio.get();
      const size = stage.get().size;
      if (s.view && size.w > 0 && size.h > 0 && s.viewport === null) setViewport(fitViewport(size, fitBox(s.view)), true);
    };

    let lastV = studio.get().viewport;
    let lastView = studio.get().view;
    let lastPlay = studio.get().playback;
    let lastFrame = studio.get().frame;
    let lastPlaying = studio.get().timeline.playing;
    const offStudio = studio.subscribe(() => {
      const s = studio.get();
      if (s.view !== lastView || s.playback !== lastPlay || s.frame !== lastFrame || s.timeline.playing !== lastPlaying) {
        const viewChanged = s.view !== lastView;
        // Camera ↔ Layout view: the stage's space changed, so the old viewport means nothing there.
        const spaceChanged = !!s.view && !!lastView && !!s.view.layout !== !!lastView.layout;
        lastView = s.view;
        if (spaceChanged && stage.get().size.w > 0) setViewport(fitViewport(stage.get().size, fitBox(s.view)), true);
        lastPlay = s.playback;
        lastFrame = s.frame;
        lastPlaying = s.timeline.playing;
        sync();
        if (viewChanged) layout();
      }
      if (studio.get().viewport === null) ensureViewport();
      const v = studio.get().viewport;
      if (v !== lastV) {
        lastV = v;
        layout();
      }
    });
    let lastSize = stage.get().size;
    const offStage = stage.subscribe(() => {
      const size = stage.get().size;
      if (size === lastSize) return;
      lastSize = size;
      if (autoFit.on && studio.get().view) setViewport(fitViewport(size), true);
      else ensureViewport();
      layout();
    });
    ensureViewport();
    sync();
    layout();
    return () => {
      offStudio();
      offStage();
      token += 1;
      live.scene = null;
      patchStage({ shown: null });
    };
  }, []);

  return (
    <>
      <div ref={backing} className="st-artboard" aria-hidden="true" />
      <div ref={hostA} className="st-scene" />
      <div ref={hostB} className="st-scene" />
      <div ref={edge} className="st-artboard-edge" data-guides={guides ? "" : undefined} aria-hidden="true" />
    </>
  );
});

/* ------------------------------------------------------------ onion skin */

/** Most ghosts per side (the settings offer 1–3). */
const ONION_MAX = 3;
/** Each ghost farther from the playhead fades: nearest, second, third. */
const ONION_FALLOFF = [1, 0.55, 0.3] as const;
/** Ghost frames kept for stepping back and forth (per project/scene@rev). */
const ONION_CACHE = 24;

function clampInt(v: unknown, lo: number, hi: number, dflt: number): number {
  return typeof v === "number" && Number.isFinite(v) ? Math.max(lo, Math.min(hi, Math.round(v))) : dflt;
}

/**
 * Ghosts while onion skin is on (shots, not playing): up to three drawings
 * either side of the selected paint layer when its cel is keyed, else the
 * frames either side; earlier ones tinted red, later ones green, fading with
 * distance. With layers selected only those are ghosted (a still background
 * is not tinted over the frame), and a ghost that draws them as the frame on
 * screen does is left out (a still layer gets no tint). Frames already fetched
 * at this revision are reused, fetched in runs of neighbouring frames.
 */
export const OnionLayer = memo(function OnionLayer() {
  const slots = useRef<{ prev: (HTMLDivElement | null)[]; next: (HTMLDivElement | null)[] }>({ prev: [], next: [] });
  const [under, setUnder] = useState(true);
  const opacity = useStudio((s) => {
    const o = s.timeline.onionOpacity;
    return typeof o === "number" && Number.isFinite(o) ? Math.max(0.1, Math.min(0.8, o)) : 0.32;
  });

  useEffect(() => {
    let doms: SceneDom[] = [];
    let key = "";
    let timer: number | undefined;
    let ctrl: AbortController | null = null;
    const cache = new Map<string, string>();

    const layout = () => {
      const v = viewport();
      const size = stage.get().size;
      for (const d of doms) layoutScene(d, v, size);
    };
    const clear = () => {
      for (const el of [...slots.current.prev, ...slots.current.next]) {
        el?.replaceChildren();
        if (el) el.style.opacity = "";
      }
      doms = [];
    };
    const load = () => {
      const s = studio.get();
      const view = s.view;
      const focus = app.get().server.focus;
      const on = !!view && view.scene.kind === "shot" && s.timeline.onion && !s.timeline.playing && !!focus.project && !!focus.scene;
      if (!on || !view) {
        if (key) {
          key = "";
          clear();
        }
        return;
      }
      setUnder(!view.scene.background || view.scene.background === "transparent" || view.scene.background === "none");
      const last = Math.max(0, (view.scene.duration || 1) - 1);
      const target = paintTarget();
      const before = clampInt(s.timeline.onionBefore, 1, ONION_MAX, 1);
      const after = clampInt(s.timeline.onionAfter, 0, ONION_MAX, 1);
      const ghost = onionGhosts(view.scene, target ? view.scene.nodes[target] : null, s.frame, last, before, after);
      // With layers selected, ghosts show only them: the rest would tint what does not move.
      const only = new Set(app.get().ui.selection.filter((id) => !!view.scene.nodes[id]));
      const at = `${focus.project}/${focus.scene}@${view.rev}${view.layout ? "#layout" : ""}`;
      const here = s.frame;
      const k = `${at}:${here}:${ghost.prev.join(",")}:${ghost.next.join(",")}:${[...only].sort().join(",")}`;
      if (k === key) return;
      key = k;
      // Frames of an older revision are stale.
      for (const ck of [...cache.keys()]) if (!ck.startsWith(`${at}:`)) cache.delete(ck);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        ctrl?.abort();
        const c = new AbortController();
        ctrl = c;
        // Missing frames in runs of neighbours, one request per run (frames either side are usually adjacent).
        // The frame on screen too: ghosts that match it are left out.
        const missing = [...new Set([...ghost.prev, ...ghost.next, here])].filter((f) => !cache.has(`${at}:${f}`)).sort((a, b) => a - b);
        const runs: [number, number][] = [];
        for (const f of missing) {
          const r = runs[runs.length - 1];
          if (r && f === r[1] + 1) r[1] = f;
          else runs.push([f, f]);
        }
        const fetched = Promise.all(
          runs.map(([from, to]) =>
            getFrames(focus.project!, focus.scene!, from, to, { signal: c.signal, camera: !view.layout }).then((fs) => {
              fs.forEach((svg, i) => {
                if (typeof svg === "string") cache.set(`${at}:${from + i}`, svg);
              });
            }),
          ),
        );
        const svgOf = (f: number): string | null => cache.get(`${at}:${f}`) ?? null;
        fetched
          .then(() => {
            const shown = svgOf(here);
            const sig = shown === null ? null : frameSignature(shown, only);
            const keep = (svg: string | null) => (svg !== null && sig !== null && frameSignature(svg, only) === sig ? null : svg);
            const out = [ghost.prev.map(svgOf).map(keep), ghost.next.map(svgOf).map(keep)] as const;
            while (cache.size > ONION_CACHE) cache.delete(cache.keys().next().value as string);
            return out;
          })
          .then(([ps, ns]) => {
            if (c.signal.aborted || key !== k) return;
            clear();
            try {
              const mount = (side: "prev" | "next", svgs: (string | null)[], rgb: readonly [number, number, number], tag: string) =>
                svgs.forEach((svg, i) => {
                  const el = slots.current[side][i];
                  if (!svg || !el) return;
                  const d = mountScene(el, svg, `${tag}${i}-`, true, only);
                  tintScene(d, rgb, `${tag}${i}-tint`);
                  el.style.opacity = String(ONION_FALLOFF[i] ?? 0.3);
                  doms.push(d);
                });
              mount("prev", ps, ONION_PREV, "onp");
              mount("next", ns, ONION_NEXT, "onn");
            } catch {
              clear();
            }
            layout();
          })
          .catch(() => {
            /* onion is best-effort */
          });
      }, 120);
    };

    let lastV = studio.get().viewport;
    const off = studio.subscribe(() => {
      const s = studio.get();
      if (s.viewport !== lastV) {
        lastV = s.viewport;
        layout();
      }
      load();
    });
    // Selecting another paint layer changes which drawings are ghosted.
    const offApp = app.subscribe(load);
    let lastSize = stage.get().size;
    const offStage = stage.subscribe(() => {
      const size = stage.get().size;
      if (size === lastSize) return;
      lastSize = size;
      layout();
    });
    load();
    return () => {
      off();
      offApp();
      offStage();
      window.clearTimeout(timer);
      ctrl?.abort();
    };
  }, []);

  // Nearest ghosts last in the DOM (on top); the whole layer a bit stronger under a transparent frame.
  const order = Array.from({ length: ONION_MAX }, (_, i) => ONION_MAX - 1 - i);
  return (
    <div className="st-onion" data-under={under ? "" : undefined} style={{ opacity: under ? Math.min(1, opacity * 1.25) : opacity }} aria-hidden="true">
      {order.map((i) => (
        <div key={`p${i}`} ref={(el) => void (slots.current.prev[i] = el)} className="st-onion__frame" data-side="prev" />
      ))}
      {order.map((i) => (
        <div key={`n${i}`} ref={(el) => void (slots.current.next[i] = el)} className="st-onion__frame" data-side="next" />
      ))}
    </div>
  );
});
