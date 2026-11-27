/**
 * App-wide commands: area navigation (⌘1–7, ⌘,), new project / scene / shot,
 * export, undo / redo, theme, connect an agent, settings sections.
 * Areas add their own with `useCommand` / `registerCommand`.
 */
import { call, connectInfo, type SceneSummary } from "../lib/api";
import { registerCommand } from "../lib/commands";
import { copyText } from "../lib/platform";
import { navigate } from "../lib/router";
import { app, openSheet, toast } from "../lib/store";
import { loadScenes, openScene, retryConnection } from "../lib/sync";
import { AREA_DEFS } from "./areas";
import { chooseTheme, toggleTheme } from "./attention";
import { firstLine, isRecord, str, toastError } from "./feedback";
import { historyStep } from "./history";

let registered = false;

const online = () => app.get().server.status === "online";
const hasProject = () => online() && !!app.get().server.focus.project;
const hasScene = () => hasProject() && !!app.get().server.focus.scene;
const currentScene = (): SceneSummary | null => {
  const s = app.get().server;
  return s.scenes.find((x) => x.id === s.focus.scene) ?? null;
};

/** `scene {action:"create", kind}` in the focused project, then open it in Studio. */
export async function createScene(kind: "still" | "shot"): Promise<void> {
  const { focus, scenes } = app.get().server;
  if (!focus.project) return;
  const n = scenes.filter((s) => s.kind === kind).length + 1;
  const name = kind === "shot" ? `Shot ${String(n).padStart(2, "0")}` : `Still ${n}`;
  try {
    const r = await call("scene", { action: "create", project: focus.project, kind, name, ...(focus.scene ? { after: focus.scene } : {}) });
    const d = isRecord(r.data) ? r.data : {};
    const nested = isRecord(d.scene) ? d.scene : null;
    const id = str(d.id) ?? (nested ? str(nested.id) : undefined);
    await loadScenes(focus.project);
    if (id) await openScene(id);
    navigate("studio");
    toast(firstLine(r.text, `Created ${name}`), { tone: "ok" });
  } catch (err) {
    toastError(err, "Could not create the scene");
  }
}

async function exportNow(label: string, args: Record<string, unknown>): Promise<void> {
  const { focus } = app.get().server;
  if (!focus.project) return;
  try {
    await call("export", { project: focus.project, ...args });
    toast(`Export queued: ${label}`, { tone: "accent", action: { label: "View", run: () => navigate("renders") } });
  } catch (err) {
    toastError(err, "Export failed");
  }
}

/** Copy the Claude Code `claude mcp add …` line for this studio. */
export async function copyClaudeSetup(): Promise<void> {
  try {
    const info = await connectInfo();
    const line = `claude mcp add --transport http kaer-studio ${info.mcp_url} --header "Authorization: Bearer ${info.token}"`;
    const ok = await copyText(line);
    toast(ok ? "Copied the Claude Code setup command" : "Copy failed", { tone: ok ? "ok" : "danger" });
  } catch (err) {
    toastError(err, "Could not read the connection details");
  }
}

const SETTINGS_SECTIONS: ReadonlyArray<{ id: string; title: string }> = [
  { id: "general", title: "General" },
  { id: "assistant", title: "Assistant" },
  { id: "server", title: "Server" },
  { id: "rendering", title: "Rendering" },
  { id: "shortcuts", title: "Shortcuts" },
  { id: "about", title: "About" },
];

/** Register the built-in commands once. */
export function registerCoreCommands(): void {
  if (registered) return;
  registered = true;
  for (const a of AREA_DEFS) {
    if (!a.rail) continue;
    registerCommand({ id: `go.${a.id}`, title: a.title, group: "Go to", icon: a.icon, shortcut: a.shortcut, keywords: ["go", "area", a.id], run: () => navigate(a.id) });
  }

  registerCommand({ id: "project.new", title: "New project…", group: "Project", icon: "plus", shortcut: "mod+shift+n", when: online, run: () => openSheet("create-project") });
  registerCommand({ id: "scene.new-still", title: "New still", group: "Project", icon: "image", keywords: ["scene", "create", "add"], when: hasProject, run: () => createScene("still") });
  registerCommand({ id: "scene.new-shot", title: "New shot", group: "Project", icon: "film", keywords: ["scene", "create", "add", "animation"], when: hasProject, run: () => createScene("shot") });
  registerCommand({
    id: "project.delete",
    title: "Delete project…",
    group: "Project",
    icon: "trash",
    keywords: ["remove", "trash"],
    when: hasProject,
    run: () => openSheet("delete-project"),
  });

  registerCommand({ id: "history.undo", title: "Undo my last change", group: "Edit", icon: "undo", shortcut: "mod+z", bind: false, when: hasScene, run: () => historyStep("undo") });
  registerCommand({ id: "history.redo", title: "Redo", group: "Edit", icon: "redo", shortcut: "mod+shift+z", bind: false, when: hasScene, run: () => historyStep("redo") });

  registerCommand({
    id: "export.image",
    title: "Export scene as PNG",
    group: "Export",
    icon: "export",
    keywords: ["image", "still", "render"],
    when: hasScene,
    run: () => exportNow("Image", { scene: app.get().server.focus.scene, kind: "image", format: "png" }),
  });
  registerCommand({
    id: "export.gif",
    title: "Export shot as GIF",
    group: "Export",
    icon: "export",
    keywords: ["animation", "loop"],
    when: () => hasScene() && currentScene()?.kind === "shot",
    run: () => exportNow("GIF", { scene: app.get().server.focus.scene, kind: "gif", loop: true }),
  });
  registerCommand({
    id: "export.video",
    title: "Export shot as MP4",
    group: "Export",
    icon: "export",
    keywords: ["video", "movie", "ffmpeg"],
    when: () => hasScene() && currentScene()?.kind === "shot" && app.get().server.ffmpeg.available,
    run: () => exportNow("Video", { scene: app.get().server.focus.scene, kind: "video", format: "mp4" }),
  });
  registerCommand({
    id: "export.film",
    title: "Export film",
    group: "Export",
    icon: "film",
    keywords: ["movie", "all shots"],
    when: hasProject,
    run: () => exportNow("Film", { kind: "film", format: app.get().server.ffmpeg.available ? "mp4" : "gif" }),
  });

  registerCommand({ id: "agents.connect", title: "Connect an agent…", group: "Agents", icon: "plug", keywords: ["mcp", "claude", "cursor", "codex", "setup"], run: () => navigate("agents", ["connect"]) });
  registerCommand({ id: "agents.copy-claude", title: "Copy Claude Code setup command", group: "Agents", icon: "terminal", keywords: ["mcp", "claude", "connect"], when: online, run: copyClaudeSetup });
  registerCommand({ id: "agents.reviews", title: "Review requests", group: "Agents", icon: "review", keywords: ["approve", "feedback"], run: () => navigate("agents", ["reviews"]) });
  registerCommand({ id: "agents.activity", title: "Activity", group: "Agents", icon: "history", keywords: ["changes", "feed", "log"], run: () => navigate("agents", ["activity"]) });
  registerCommand({ id: "skills.new", title: "New skill…", group: "Skills", icon: "plus", keywords: ["create", "craft"], when: online, run: () => navigate("skills", ["new"]) });
  registerCommand({ id: "connections.add", title: "Add connection…", group: "Connections", icon: "plug", keywords: ["mcp", "server", "external", "tool"], when: online, run: () => navigate("connections", ["add"]) });

  registerCommand({ id: "theme.toggle", title: "Toggle theme", group: "Appearance", icon: "sun", keywords: ["theme", "dark", "light", "appearance"], run: toggleTheme });
  registerCommand({ id: "theme.system", title: "Theme: System", group: "Appearance", icon: "monitor", keywords: ["theme", "auto"], run: () => chooseTheme("system") });
  registerCommand({ id: "theme.light", title: "Theme: Light", group: "Appearance", icon: "sun", keywords: ["theme"], run: () => chooseTheme("light") });
  registerCommand({ id: "theme.dark", title: "Theme: Dark", group: "Appearance", icon: "moon", keywords: ["theme", "graphite"], run: () => chooseTheme("dark") });

  for (const s of SETTINGS_SECTIONS) {
    registerCommand({ id: `settings.${s.id}`, title: `Settings: ${s.title}`, group: "Settings", icon: "settings", keywords: ["preferences", s.id], run: () => navigate("settings", [s.id]) });
  }

  registerCommand({ id: "server.retry", title: "Reconnect to server", group: "Server", icon: "refresh", when: () => app.get().server.status !== "online", run: retryConnection });
  registerCommand({ id: "dev.kitchen", title: "Kitchen (UI primitives)", group: "Developer", icon: "grid", keywords: ["design", "components", "dev"], run: () => navigate("kitchen") });
}
