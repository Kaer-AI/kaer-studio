/**
 * Small, safe Markdown renderer for skills, assistant replies and docs.
 *
 * Supports headings, paragraphs, lists (nested, ordered/unordered), fenced
 * code with a copy button, inline code, bold / italic / strikethrough, links
 * (opened in the browser), autolinks, tables, blockquotes and rules. It builds
 * React elements only (no innerHTML), so any HTML in the source shows as text.
 */
import { useMemo, useState, type CSSProperties, type ReactNode } from "react";
import { cx } from "../lib/cx";
import { copyText, openExternal } from "../lib/platform";
import { IconButton } from "./Button";

/* ------------------------------------------------------------ block model */

type CellAlign = "left" | "center" | "right" | null;

/** Parsed block (exported for tests / custom renderers). */
export type MdBlock =
  | { t: "heading"; level: number; text: string }
  | { t: "paragraph"; text: string }
  | { t: "code"; lang: string; code: string }
  | { t: "list"; ordered: boolean; start: number; items: MdBlock[][] }
  | { t: "quote"; children: MdBlock[] }
  | { t: "table"; header: string[]; align: CellAlign[]; rows: string[][] }
  | { t: "hr" };

const RE_FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)?.*$/;
const RE_HEADING = /^ {0,3}(#{1,6})(?:\s+(.*?))?\s*#*\s*$/;
const RE_HR = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const RE_QUOTE = /^ {0,3}> ?(.*)$/;
const RE_LIST = /^( {0,12})([-*+]|\d{1,9}[.)])(?:\s+(.*))?$/;
const RE_TABLE_SEP = /^\s*\|?\s*:?-{1,}:?\s*(\|\s*:?-{1,}:?\s*)*\|?\s*$/;

/** Remove a leading `---` front-matter block. */
export function stripFrontMatter(src: string): string {
  const m = /^---\r?\n[\s\S]*?\r?\n---\s*(\r?\n|$)/.exec(src);
  return m ? src.slice(m[0].length) : src;
}

function splitRow(line: string): string[] {
  let s = line.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|") && !s.endsWith("\\|")) s = s.slice(0, -1);
  const cells: string[] = [];
  let cur = "";
  for (let i = 0; i < s.length; i += 1) {
    if (s[i] === "\\" && s[i + 1] === "|") {
      cur += "|";
      i += 1;
    } else if (s[i] === "|") {
      cells.push(cur.trim());
      cur = "";
    } else cur += s[i];
  }
  cells.push(cur.trim());
  return cells;
}

function isBlockStart(line: string, next: string | undefined): boolean {
  return (
    RE_FENCE.test(line) ||
    RE_HEADING.test(line) ||
    RE_HR.test(line) ||
    RE_QUOTE.test(line) ||
    RE_LIST.test(line) ||
    (line.includes("|") && next !== undefined && RE_TABLE_SEP.test(next) && next.includes("-"))
  );
}

/** Parse Markdown into blocks. */
export function parseMarkdown(src: string): MdBlock[] {
  const lines = src.replace(/\r\n?/g, "\n").replace(/\t/g, "    ").split("\n");
  return parseLines(lines, 0);
}

function parseLines(lines: string[], depth: number): MdBlock[] {
  const out: MdBlock[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i += 1;
      continue;
    }

    const fence = RE_FENCE.exec(line);
    if (fence) {
      const marker = fence[1];
      const body: string[] = [];
      i += 1;
      while (i < lines.length) {
        const l = lines[i];
        const close = new RegExp(`^ {0,3}${marker[0] === "`" ? "`" : "~"}{${marker.length},}\\s*$`);
        if (close.test(l)) {
          i += 1;
          break;
        }
        body.push(l);
        i += 1;
      }
      out.push({ t: "code", lang: fence[2] ?? "", code: body.join("\n") });
      continue;
    }

    const h = RE_HEADING.exec(line);
    if (h) {
      out.push({ t: "heading", level: h[1].length, text: h[2] ?? "" });
      i += 1;
      continue;
    }

    if (RE_HR.test(line)) {
      out.push({ t: "hr" });
      i += 1;
      continue;
    }

    if (RE_QUOTE.test(line)) {
      const body: string[] = [];
      while (i < lines.length && lines[i].trim() && RE_QUOTE.test(lines[i])) {
        body.push(RE_QUOTE.exec(lines[i])![1]);
        i += 1;
      }
      out.push({ t: "quote", children: depth > 8 ? [{ t: "paragraph", text: body.join("\n") }] : parseLines(body, depth + 1) });
      continue;
    }

    const next = lines[i + 1];
    if (line.includes("|") && next !== undefined && RE_TABLE_SEP.test(next) && next.includes("-")) {
      const header = splitRow(line);
      const align: CellAlign[] = splitRow(next).map((c) => {
        const l = c.startsWith(":");
        const r = c.endsWith(":");
        return l && r ? "center" : r ? "right" : l ? "left" : null;
      });
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
        const cells = splitRow(lines[i]);
        rows.push(header.map((_, k) => cells[k] ?? ""));
        i += 1;
      }
      out.push({ t: "table", header, align: header.map((_, k) => align[k] ?? null), rows });
      continue;
    }

    const li = RE_LIST.exec(line);
    if (li) {
      const parsed = parseList(lines, i, depth);
      out.push(parsed.block);
      i = parsed.end;
      continue;
    }

    // Paragraph.
    const para: string[] = [line];
    i += 1;
    while (i < lines.length && lines[i].trim() && !isBlockStart(lines[i], lines[i + 1])) {
      para.push(lines[i]);
      i += 1;
    }
    out.push({ t: "paragraph", text: para.map((l) => l.replace(/^\s+/, "")).join("\n") });
  }
  return out;
}

function parseList(lines: string[], from: number, depth: number): { block: MdBlock; end: number } {
  const first = RE_LIST.exec(lines[from])!;
  const indent = first[1].length;
  const ordered = /\d/.test(first[2]);
  const start = ordered ? parseInt(first[2], 10) : 1;
  const items: MdBlock[][] = [];
  let i = from;
  while (i < lines.length) {
    const m = RE_LIST.exec(lines[i]);
    if (!m || m[1].length !== indent || /\d/.test(m[2]) !== ordered) break;
    const contentIndent = m[1].length + m[2].length + 1;
    const body: string[] = [m[3] ?? ""];
    i += 1;
    while (i < lines.length) {
      const l = lines[i];
      if (!l.trim()) {
        // Blank line: continue the item only if the next line is indented into it.
        const n = lines[i + 1];
        if (n !== undefined && n.trim() && n.length - n.trimStart().length >= contentIndent) {
          body.push("");
          i += 1;
          continue;
        }
        break;
      }
      const lead = l.length - l.trimStart().length;
      const sib = RE_LIST.exec(l);
      if (sib && sib[1].length <= indent) break;
      if (lead < contentIndent && !sib && isBlockStart(l, lines[i + 1])) break;
      body.push(lead >= contentIndent ? l.slice(contentIndent) : l.trimStart());
      i += 1;
    }
    items.push(depth > 8 ? [{ t: "paragraph", text: body.join("\n") }] : parseLines(body, depth + 1));
    // Allow one blank line between items.
    if (i < lines.length && !lines[i].trim()) {
      const n = lines[i + 1];
      const nm = n !== undefined ? RE_LIST.exec(n) : null;
      if (nm && nm[1].length === indent) i += 1;
    }
  }
  return { block: { t: "list", ordered, start, items }, end: i };
}

/* ------------------------------------------------------------ inline */

const SAFE_URL = /^(https?:|mailto:)/i;

interface InlineCtx {
  onLink?: (href: string) => void;
}

function findClosing(s: string, from: number, delim: string): number {
  let i = from;
  while (i < s.length) {
    if (s[i] === "\\") {
      i += 2;
      continue;
    }
    if (s[i] === "`") {
      const run = /^`+/.exec(s.slice(i))![0];
      const end = s.indexOf(run, i + run.length);
      i = end < 0 ? i + run.length : end + run.length;
      continue;
    }
    if (s.startsWith(delim, i) && !/\s/.test(s[i - 1] ?? " ") && s[i + delim.length] !== delim[0]) return i;
    i += 1;
  }
  return -1;
}

function matchBracket(s: string, open: number): number {
  let depth = 0;
  for (let i = open; i < s.length; i += 1) {
    if (s[i] === "\\") {
      i += 1;
      continue;
    }
    if (s[i] === "[") depth += 1;
    else if (s[i] === "]") {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function linkNode(href: string, label: ReactNode, key: string, ctx: InlineCtx, title?: string): ReactNode {
  const safe = SAFE_URL.test(href);
  if (!safe && !ctx.onLink) return <span key={key}>{label}</span>;
  return (
    <a
      key={key}
      href={safe ? href : undefined}
      title={title ?? href}
      role={safe ? undefined : "link"}
      tabIndex={0}
      rel="noopener noreferrer"
      onClick={(e) => {
        e.preventDefault();
        if (ctx.onLink) ctx.onLink(href);
        else openExternal(href);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !safe) ctx.onLink?.(href);
      }}
    >
      {label}
    </a>
  );
}

/** Render inline Markdown to React nodes. */
export function renderInline(s: string, ctx: InlineCtx = {}, keyPrefix = "i"): ReactNode[] {
  const out: ReactNode[] = [];
  let buf = "";
  let k = 0;
  const key = () => `${keyPrefix}.${k++}`;
  const flush = () => {
    if (buf) out.push(buf);
    buf = "";
  };
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    const rest = s.slice(i);

    if (c === "\\" && i + 1 < s.length) {
      if (s[i + 1] === "\n") {
        flush();
        out.push(<br key={key()} />);
        i += 2;
        continue;
      }
      if (/[\\`*_{}[\]()#+\-.!|~<>]/.test(s[i + 1])) {
        buf += s[i + 1];
        i += 2;
        continue;
      }
    }

    if (c === "`") {
      const run = /^`+/.exec(rest)![0];
      const end = s.indexOf(run, i + run.length);
      if (end > 0) {
        flush();
        let code = s.slice(i + run.length, end).replace(/\n/g, " ");
        if (code.startsWith(" ") && code.endsWith(" ") && code.trim()) code = code.slice(1, -1);
        out.push(<code key={key()}>{code}</code>);
        i = end + run.length;
        continue;
      }
      buf += run;
      i += run.length;
      continue;
    }

    if (c === "[") {
      const close = matchBracket(s, i);
      if (close > 0 && s[close + 1] === "(") {
        const m = /^\(\s*<?([^\s)>]*)>?(?:\s+"([^"]*)")?\s*\)/.exec(s.slice(close + 1));
        if (m) {
          flush();
          const label = renderInline(s.slice(i + 1, close), ctx, `${keyPrefix}.${k}`);
          out.push(linkNode(m[1], label, key(), ctx, m[2]));
          i = close + 1 + m[0].length;
          continue;
        }
      }
    }

    if (c === "<") {
      const m = /^<((?:https?:\/\/|mailto:)[^\s>]+)>/i.exec(rest);
      if (m) {
        flush();
        out.push(linkNode(m[1], m[1], key(), ctx));
        i += m[0].length;
        continue;
      }
    }

    if ((c === "h" || c === "H") && /^https?:\/\//i.test(rest) && !/[\w/]/.test(s[i - 1] ?? " ")) {
      const m = /^https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"]/i.exec(rest);
      if (m) {
        flush();
        out.push(linkNode(m[0], m[0], key(), ctx));
        i += m[0].length;
        continue;
      }
    }

    if (c === "~" && s[i + 1] === "~") {
      const end = findClosing(s, i + 2, "~~");
      if (end > i + 2) {
        flush();
        out.push(<del key={key()}>{renderInline(s.slice(i + 2, end), ctx, `${keyPrefix}.${k}`)}</del>);
        i = end + 2;
        continue;
      }
    }

    if (c === "*" || c === "_") {
      const run = (new RegExp(`^\\${c}{1,3}`).exec(rest) ?? [c])[0];
      const prev = s[i - 1] ?? " ";
      const after = s[i + run.length] ?? " ";
      const canOpen = !/\s/.test(after) && (c === "*" || !/[\p{L}\p{N}]/u.test(prev));
      if (canOpen) {
        // Try the longest delimiter first, then shorter ones.
        let done = false;
        for (let n = run.length; n >= 1 && !done; n -= 1) {
          const delim = c.repeat(n);
          const end = findClosing(s, i + n, delim);
          if (end > i + n && (c === "*" || !/[\p{L}\p{N}]/u.test(s[end + n] ?? " "))) {
            flush();
            const inner = renderInline(s.slice(i + n, end), ctx, `${keyPrefix}.${k}`);
            const node = n === 3 ? <strong key={key()}><em>{inner}</em></strong> : n === 2 ? <strong key={key()}>{inner}</strong> : <em key={key()}>{inner}</em>;
            out.push(node);
            i = end + n;
            done = true;
          }
        }
        if (done) continue;
      }
      buf += run;
      i += run.length;
      continue;
    }

    if (c === "\n") {
      if (buf.endsWith("  ")) {
        buf = buf.replace(/ +$/, "");
        flush();
        out.push(<br key={key()} />);
      } else buf += " ";
      i += 1;
      continue;
    }

    buf += c;
    i += 1;
  }
  flush();
  return out;
}

/* ------------------------------------------------------------ rendering */

function CodeBlock({ lang, code }: { lang: string; code: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="k-md__code">
      <div className="k-md__code-head">
        <span>{lang || "text"}</span>
        <IconButton
          icon={copied ? "check" : "copy"}
          label={copied ? "Copied" : "Copy code"}
          size="sm"
          onClick={() => {
            void copyText(code).then((ok) => {
              if (!ok) return;
              setCopied(true);
              setTimeout(() => setCopied(false), 1400);
            });
          }}
        />
      </div>
      <pre>
        <code>{code}</code>
      </pre>
    </div>
  );
}

function renderBlocks(blocks: MdBlock[], ctx: InlineCtx, prefix: string): ReactNode[] {
  return blocks.map((b, n) => {
    const key = `${prefix}${n}`;
    switch (b.t) {
      case "heading": {
        const H = `h${b.level}` as "h1";
        return <H key={key}>{renderInline(b.text, ctx, key)}</H>;
      }
      case "paragraph":
        return <p key={key}>{renderInline(b.text, ctx, key)}</p>;
      case "code":
        return <CodeBlock key={key} lang={b.lang} code={b.code} />;
      case "hr":
        return <hr key={key} />;
      case "quote":
        return <blockquote key={key}>{renderBlocks(b.children, ctx, `${key}.`)}</blockquote>;
      case "list": {
        const items = b.items.map((item, j) => {
          // Tight items: a single paragraph renders without <p>.
          const tight = item.length >= 1 && item[0].t === "paragraph";
          return (
            <li key={j}>
              {tight ? renderInline((item[0] as { text: string }).text, ctx, `${key}.${j}`) : null}
              {renderBlocks(tight ? item.slice(1) : item, ctx, `${key}.${j}.`)}
            </li>
          );
        });
        return b.ordered ? (
          <ol key={key} start={b.start !== 1 ? b.start : undefined}>
            {items}
          </ol>
        ) : (
          <ul key={key}>{items}</ul>
        );
      }
      case "table":
        return (
          <div key={key} className="k-md__table">
            <table>
              <thead>
                <tr>
                  {b.header.map((h, j) => (
                    <th key={j} style={b.align[j] ? ({ textAlign: b.align[j] } as CSSProperties) : undefined}>
                      {renderInline(h, ctx, `${key}.h${j}`)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {b.rows.map((r, ri) => (
                  <tr key={ri}>
                    {r.map((cell, j) => (
                      <td key={j} style={b.align[j] ? ({ textAlign: b.align[j] } as CSSProperties) : undefined}>
                        {renderInline(cell, ctx, `${key}.${ri}.${j}`)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
    }
  });
}

/** Props for {@link Markdown}. */
export interface MarkdownProps {
  source: string;
  /** Hide a leading `---` front-matter block (SKILL.md). Default true. */
  hideFrontMatter?: boolean;
  /**
   * Handle link clicks. Without it, http(s)/mailto links open in the browser
   * and other links render as plain text. With it, every link calls it
   * (e.g. relative `references/x.md` inside a skill).
   */
  onLink?: (href: string) => void;
  /** 12 px text, tighter spacing (chat). */
  compact?: boolean;
  className?: string;
}

/** Render Markdown safely. */
export function Markdown({ source, hideFrontMatter = true, onLink, compact, className }: MarkdownProps) {
  const blocks = useMemo(() => parseMarkdown(hideFrontMatter ? stripFrontMatter(source) : source), [source, hideFrontMatter]);
  return (
    <div className={cx("k-md", className)} data-compact={compact ? "" : undefined}>
      {renderBlocks(blocks, { onLink }, "b")}
    </div>
  );
}
