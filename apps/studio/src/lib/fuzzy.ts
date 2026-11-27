/**
 * Small fuzzy matcher for the command palette and pickers. Characters of the
 * query must appear in order; contiguous runs, word starts and early matches
 * score higher.
 */

/** A match score (higher is better) and the matched character indexes. */
export interface FuzzyMatch {
  score: number;
  indexes: number[];
}

const isBoundary = (text: string, i: number) => i === 0 || /[\s\-_/.:>]/.test(text[i - 1]) || (text[i] >= "A" && text[i] <= "Z" && text[i - 1] >= "a" && text[i - 1] <= "z");

/** Score `text` against `query`; null when it does not match. Empty query matches everything with score 0. */
export function fuzzyMatch(query: string, text: string): FuzzyMatch | null {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 0, indexes: [] };
  const t = text.toLowerCase();
  // Fast path: substring.
  const sub = t.indexOf(q);
  if (sub >= 0) {
    const indexes = Array.from({ length: q.length }, (_, k) => sub + k);
    return { score: 100 + (isBoundary(text, sub) ? 40 : 0) - sub * 0.5 + (q.length === t.length ? 50 : 0), indexes };
  }
  const indexes: number[] = [];
  let score = 0;
  let ti = 0;
  let prev = -2;
  for (let qi = 0; qi < q.length; qi += 1) {
    const ch = q[qi];
    if (ch === " ") continue;
    let found = -1;
    // Prefer a word-boundary occurrence ahead, else the next occurrence.
    for (let k = ti; k < t.length; k += 1) {
      if (t[k] === ch && isBoundary(text, k)) {
        found = k;
        break;
      }
    }
    const next = t.indexOf(ch, ti);
    if (next < 0) return null;
    if (found < 0 || (next === prev + 1)) found = next;
    score += found === prev + 1 ? 8 : 1;
    if (isBoundary(text, found)) score += 10;
    score -= Math.min(found - ti, 10) * 0.3;
    indexes.push(found);
    prev = found;
    ti = found + 1;
  }
  return { score, indexes };
}

/** The best match of `query` over `keys`; the first key (title) carries the highlight, later keys score a bit lower. */
function bestOver(keys: readonly string[], query: string): FuzzyMatch | null {
  let best: FuzzyMatch | null = null;
  for (const [i, k] of keys.entries()) {
    const m = fuzzyMatch(query, k);
    if (!m) continue;
    const scored = i === 0 ? m : { score: m.score - 5, indexes: [] };
    if (!best || scored.score > best.score) best = scored;
  }
  return best;
}

/**
 * Every word of a multi-word query matches some key, in any order ("project
 * moonlit" finds the project titled Moonlit Ferry through its "project"
 * keyword): the words' average score, less a little, so a clean match of the
 * whole query in one key ranks first; the title highlights the words found
 * in it.
 */
function everyWord(keys: readonly string[], words: readonly string[]): FuzzyMatch | null {
  let sum = 0;
  const indexes = new Set<number>();
  for (const w of words) {
    const m = bestOver(keys, w);
    if (!m) return null;
    sum += m.score;
    for (const i of m.indexes) indexes.add(i);
  }
  return { score: sum / words.length - 10, indexes: [...indexes].sort((x, y) => x - y) };
}

/**
 * Filter and rank items by the best match over their keys: the whole query
 * against one key, else (several words) each word against any key. Stable
 * for equal scores (keeps input order).
 */
export function fuzzyFilter<T>(items: readonly T[], query: string, keys: (item: T) => string[]): Array<{ item: T; match: FuzzyMatch }> {
  const words = query.trim().split(/\s+/).filter(Boolean);
  const out: Array<{ item: T; match: FuzzyMatch; order: number }> = [];
  items.forEach((item, order) => {
    const ks = keys(item);
    const best = bestOver(ks, query) ?? (words.length > 1 ? everyWord(ks, words) : null);
    if (best) out.push({ item, match: best, order });
  });
  out.sort((a, b) => b.match.score - a.match.score || a.order - b.order);
  return out.map(({ item, match }) => ({ item, match }));
}
