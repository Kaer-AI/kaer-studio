import { Fragment, useEffect } from "react";
import { plural, relativeTime } from "../lib/format";
import { openPalette, openSheet, useServer } from "../lib/store";
import { openProject, refreshState } from "../lib/sync";
import type { ProjectSummary } from "../lib/api";
import { MenuItem, MenuSection, MenuSeparator } from "../ui";

/** Names that more than one project has: those projects show their id too. */
export function sharedNames(projects: readonly ProjectSummary[]): Set<string> {
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const p of projects) (seen.has(p.name) ? twice : seen).add(p.name);
  return twice;
}

/** "3 scenes · 2h ago" (either part when known), after the id when another project has the same name. */
function projectHint(p: ProjectSummary, shared: ReadonlySet<string>): string | undefined {
  const parts = [shared.has(p.name) ? p.id : null, p.sceneCount != null ? plural(p.sceneCount, "scene") : null, p.updated != null ? relativeTime(p.updated) : null];
  return parts.filter(Boolean).join(" · ") || undefined;
}

const SHOWN = 12;

/** Menu content: recent projects (checked = current; the rest through ⌘K), New project, Delete project. Shared by the rail mark and the breadcrumb. */
export function ProjectMenuItems() {
  const projects = useServer((s) => s.projects);
  const current = useServer((s) => s.focus.project);
  const online = useServer((s) => s.status === "online");
  const shared = sharedNames(projects);
  // Scene edits do not resend the project list: re-read it as the menu opens so "updated" is current.
  useEffect(() => {
    void refreshState();
  }, []);
  return (
    <Fragment>
      {projects.length > 0 && (
        <MenuSection label="Projects">
          {projects.slice(0, SHOWN).map((p) => (
            <MenuItem key={p.id} checked={p.id === current} hint={projectHint(p, shared)} onSelect={() => void openProject(p.id)} textValue={p.name}>
              {p.name}
            </MenuItem>
          ))}
          {projects.length > SHOWN && (
            <MenuItem icon="search" shortcut="mod+k" onSelect={() => openPalette("project ")}>
              {`All ${projects.length} projects…`}
            </MenuItem>
          )}
        </MenuSection>
      )}
      {projects.length > 0 && <MenuSeparator />}
      <MenuItem icon="plus" shortcut="mod+shift+n" disabled={!online} onSelect={() => openSheet("create-project")}>
        New project…
      </MenuItem>
      {current && (
        <MenuItem icon="trash" danger disabled={!online} onSelect={() => openSheet("delete-project")}>
          Delete project…
        </MenuItem>
      )}
    </Fragment>
  );
}
