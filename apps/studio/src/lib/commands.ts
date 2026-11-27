/**
 * Command registry for the command palette (⌘K). Areas register their own
 * commands while mounted; a command with a `shortcut` is also bound as a
 * global hotkey unless `bind: false`.
 *
 * ```ts
 * useCommand({ id: "studio.fit", title: "Zoom to fit", group: "View", shortcut: "shift+1", run: fit });
 * ```
 */
import { useEffect, useRef } from "react";
import type { IconName } from "../icons";
import { bindHotkey } from "./hotkeys";
import { createStore, useStore } from "./store";

/** A palette command. */
export interface Command {
  /** Unique id, namespaced by area: "studio.fit". Re-registering an id replaces it. */
  id: string;
  title: string;
  /** Group heading in the palette ("View", "Scene", "Export"). Default "Commands". */
  group?: string;
  /** Hotkey combo, e.g. "mod+shift+e" (shown as a Kbd and bound globally). */
  shortcut?: string;
  /** Extra search terms. */
  keywords?: string[];
  icon?: IconName;
  /** Short secondary text on the right of the row. */
  hint?: string;
  /** Hide the command when this returns false. */
  when?: () => boolean;
  run: () => void | Promise<void>;
  /** Bind `shortcut` as a global hotkey. Default true. */
  bind?: boolean;
}

/** The registered commands, in registration order. */
export const commandStore = createStore<readonly Command[]>([]);

const unbinders = new Map<string, () => void>();

/** Register a command; returns an unregister function. */
export function registerCommand(cmd: Command): () => void {
  unbinders.get(cmd.id)?.();
  commandStore.update((list) => [...list.filter((c) => c.id !== cmd.id), cmd]);
  const unbind = cmd.shortcut && cmd.bind !== false
    ? bindHotkey(cmd.shortcut, () => {
        if (cmd.when && !cmd.when()) return false;
        void cmd.run();
        return undefined;
      })
    : () => undefined;
  const off = () => {
    unbind();
    if (unbinders.get(cmd.id) === off) unbinders.delete(cmd.id);
    commandStore.update((list) => (list.includes(cmd) ? list.filter((c) => c !== cmd) : list));
  };
  unbinders.set(cmd.id, off);
  return off;
}

/** Run a registered command by id; resolves false when not found or hidden. */
export async function runCommand(id: string): Promise<boolean> {
  const cmd = commandStore.get().find((c) => c.id === id);
  if (!cmd || (cmd.when && !cmd.when())) return false;
  await cmd.run();
  return true;
}

/** React: all registered commands. */
export function useCommands(): readonly Command[] {
  return useStore(commandStore, (s) => s);
}

/**
 * React: register a command while mounted. `run` may change every render; the
 * latest one is called. Re-registers when id/title/group/shortcut change.
 */
export function useCommand(cmd: Command): void {
  const ref = useRef(cmd);
  ref.current = cmd;
  const { id, title, group, shortcut, icon, hint, bind } = cmd;
  const keywords = cmd.keywords?.join(" ");
  useEffect(
    () =>
      registerCommand({
        id,
        title,
        group,
        shortcut,
        icon,
        hint,
        bind,
        keywords: keywords ? keywords.split(" ") : undefined,
        when: () => (ref.current.when ? ref.current.when() : true),
        run: () => ref.current.run(),
      }),
    [id, title, group, shortcut, icon, hint, bind, keywords],
  );
}
