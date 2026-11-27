/**
 * Edits run in the order people ask for them. Studio installs its paint queue
 * here (strokes, new cels, frame inserts), so an undo pressed right after a
 * stroke waits for that stroke to land and undoes it, not the change before.
 * Without Studio, steps still run one after another.
 */

/** Runs `fn` after everything asked for before it; later steps wait for it. */
export type Sequencer = <T>(fn: () => Promise<T>) => Promise<T>;

let chain: Promise<unknown> = Promise.resolve();

const fifo: Sequencer = (fn) => {
  const run = chain.then(fn);
  chain = run.catch(() => undefined);
  return run;
};

let current: Sequencer = fifo;

/** Install the sequencer edits go through (Studio's paint queue). */
export function setSequencer(s: Sequencer): void {
  current = s;
}

/** Run `fn` in order with the other edits asked for. */
export function inSequence<T>(fn: () => Promise<T>): Promise<T> {
  return current(fn);
}
