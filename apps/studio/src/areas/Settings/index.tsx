/**
 * Settings area: General, Assistant, Server, Rendering, Shortcuts, About.
 * `#/settings/<section>` scrolls to a section. Saves go through
 * POST /api/settings with optimistic UI and a toast.
 */
import { useEffect, useRef, useState } from "react";
import { navigate, useRoute } from "../../lib/router";
import { retryConnection } from "../../lib/sync";
import { Button, GridLoader, ScrollArea } from "../../ui";
import { AboutSection } from "./About";
import { useSecrets, useSettings } from "./model";
import { AssistantSection, GeneralSection, RenderingSection, ServerSection } from "./sections";
import { ShortcutsSection } from "./Shortcuts";
import "./settings.css";

const SECTIONS = [
  { id: "general", title: "General" },
  { id: "assistant", title: "Assistant" },
  { id: "server", title: "Server" },
  { id: "rendering", title: "Rendering" },
  { id: "shortcuts", title: "Shortcuts" },
  { id: "about", title: "About" },
] as const;

type SectionId = (typeof SECTIONS)[number]["id"];

/** Settings. */
export default function Settings() {
  const { path } = useRoute();
  const { settings, error, loading, online, load, save } = useSettings();
  const { secrets, reload: reloadSecrets } = useSecrets();
  const [active, setActive] = useState<SectionId>("general");
  const scroller = useRef<HTMLDivElement | null>(null);

  // Route → scroll to the section.
  useEffect(() => {
    const id = SECTIONS.find((s) => s.id === path[0])?.id;
    if (!id) return;
    setActive(id);
    const el = document.getElementById(`st-${id}`);
    el?.scrollIntoView({ block: "start" });
  }, [path]);

  // Scroll → highlight the last section whose heading has reached the top of
  // the view (the last one once the page can't scroll further).
  useEffect(() => {
    const root = scroller.current;
    if (!root) return undefined;
    let frame = 0;
    const update = () => {
      frame = 0;
      const box = root.getBoundingClientRect();
      const line = box.top + Math.min(120, box.height * 0.3);
      const tops = SECTIONS.map((s) => ({ id: s.id, top: document.getElementById(`st-${s.id}`)?.getBoundingClientRect().top ?? Infinity }));
      let id: SectionId = SECTIONS[0].id;
      for (const t of tops) if (t.top <= line) id = t.id;
      const last = tops[tops.length - 1];
      if (root.scrollTop > 0 && root.scrollTop + root.clientHeight >= root.scrollHeight - 2 && last.top < box.bottom) id = last.id;
      setActive(id);
    };
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    root.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      root.removeEventListener("scroll", onScroll);
      if (frame) cancelAnimationFrame(frame);
    };
  }, []);

  const props = { settings, save, online };

  return (
    <div className="st">
      <nav className="st-nav" aria-label="Settings sections">
        <h1 className="st-nav__title">Settings</h1>
        {SECTIONS.map((s) => (
          <button
            key={s.id}
            type="button"
            className="st-nav__item"
            aria-current={active === s.id ? "true" : undefined}
            onClick={() => {
              navigate("settings", [s.id]);
              document.getElementById(`st-${s.id}`)?.scrollIntoView({ block: "start" });
              setActive(s.id);
            }}
          >
            {s.title}
          </button>
        ))}
      </nav>
      <ScrollArea ref={scroller} className="st-body">
        <div className="st-inner">
          {!online ? (
            <div className="st-notice" role="status">
              <span>The studio server is unreachable. Theme and shortcuts still work; everything else needs the server.</span>
              <Button size="sm" variant="ghost" icon="refresh" onClick={retryConnection}>
                Retry
              </Button>
            </div>
          ) : error && !settings ? (
            <div className="st-notice" role="alert">
              <span>{error}</span>
              <Button size="sm" variant="ghost" icon="refresh" onClick={() => void load()}>
                Try again
              </Button>
            </div>
          ) : loading && !settings ? (
            <div className="st-notice" role="status">
              <GridLoader size={10} label="Loading settings" />
              <span>Loading settings…</span>
            </div>
          ) : null}

          <section id="st-general" className="st-section" aria-labelledby="st-general-h">
            <h2 id="st-general-h" className="st-section__title">
              General
            </h2>
            <GeneralSection {...props} />
          </section>
          <section id="st-assistant" className="st-section" aria-labelledby="st-assistant-h">
            <h2 id="st-assistant-h" className="st-section__title">
              Assistant
            </h2>
            <AssistantSection {...props} secrets={secrets} reloadSecrets={() => void reloadSecrets()} />
          </section>
          <section id="st-server" className="st-section" aria-labelledby="st-server-h">
            <h2 id="st-server-h" className="st-section__title">
              Server
            </h2>
            <ServerSection {...props} />
          </section>
          <section id="st-rendering" className="st-section" aria-labelledby="st-rendering-h">
            <h2 id="st-rendering-h" className="st-section__title">
              Rendering
            </h2>
            <RenderingSection {...props} />
          </section>
          <section id="st-shortcuts" className="st-section" aria-labelledby="st-shortcuts-h">
            <h2 id="st-shortcuts-h" className="st-section__title">
              Shortcuts
            </h2>
            <ShortcutsSection />
          </section>
          <section id="st-about" className="st-section" aria-labelledby="st-about-h">
            <h2 id="st-about-h" className="st-section__title">
              About
            </h2>
            <AboutSection />
          </section>
        </div>
      </ScrollArea>
    </div>
  );
}
