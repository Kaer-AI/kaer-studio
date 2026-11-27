/** Settings → About: version, licence, credits, links. */
import { KaerMark } from "../../icons";
import { openExternal } from "../../lib/platform";
import { useServer } from "../../lib/store";

const CREDITS: ReadonlyArray<{ name: string; licence: string }> = [
  { name: "React", licence: "MIT" },
  { name: "Tauri", licence: "MIT / Apache-2.0" },
  { name: "resvg / usvg", licence: "MIT / Apache-2.0" },
  { name: "Inter", licence: "SIL OFL 1.1" },
  { name: "Instrument Serif", licence: "SIL OFL 1.1" },
  { name: "axum, tokio, serde", licence: "MIT" },
  { name: "SQLite (rusqlite)", licence: "Public domain / MIT" },
  { name: "ffmpeg (optional, not bundled)", licence: "LGPL / GPL" },
];

const LINKS: ReadonlyArray<{ label: string; href: string }> = [
  { label: "MIT licence", href: "https://opensource.org/license/mit" },
  { label: "Apache 2.0 licence", href: "https://www.apache.org/licenses/LICENSE-2.0" },
  { label: "Model Context Protocol", href: "https://modelcontextprotocol.io" },
];

/** About. */
export function AboutSection() {
  const version = useServer((s) => s.version);
  return (
    <div className="st-about">
      <div className="st-about__brand">
        <KaerMark size={32} />
        <div>
          <div className="st-about__name">Kaer Studio</div>
          <div className="st-muted">
            A creative studio built for AI agents · <span className="mono">{version ?? "–"}</span>
          </div>
        </div>
      </div>
      <p className="st-about__text">Open source under MIT OR Apache-2.0, at your option. Your projects stay on this machine; agents connect over 127.0.0.1.</p>
      <div className="st-about__links">
        {LINKS.map((l) => (
          <button key={l.href} type="button" className="st-link" onClick={() => openExternal(l.href)}>
            {l.label}
          </button>
        ))}
      </div>
      <h3 className="st-keys__title">Built with</h3>
      <dl className="st-credits">
        {CREDITS.map((c) => (
          <div key={c.name} className="st-credits__row">
            <dt>{c.name}</dt>
            <dd>{c.licence}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
