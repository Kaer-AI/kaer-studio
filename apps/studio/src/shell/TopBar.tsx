import { Icon } from "../icons";
import { navigate, useRoute } from "../lib/router";
import { openPalette, useCurrentProject, useCurrentScene, useServer, useSessions } from "../lib/store";
import { openScene } from "../lib/sync";
import { Kbd, Menu, MenuItem, MenuSection, PresenceChip } from "../ui";
import { areaDef } from "./areas";
import { ExportMenu } from "./ExportMenu";
import { presenceOf } from "./presence";
import { ProjectMenuItems } from "./ProjectMenu";

const MAX_CHIPS = 3;

function SceneMenu() {
  const scene = useCurrentScene();
  const scenes = useServer((s) => s.scenes);
  const stills = scenes.filter((s) => s.kind === "still");
  const shots = scenes.filter((s) => s.kind === "shot");
  if (scenes.length === 0) return null;
  const row = (s: (typeof scenes)[number]) => (
    <MenuItem key={s.id} checked={s.id === scene?.id} hint={s.kind === "shot" && s.duration != null ? `${s.duration}f` : undefined} onSelect={() => void openScene(s.id)} textValue={s.name}>
      {s.name}
    </MenuItem>
  );
  return (
    <>
      <Icon name="chevron-right" size={14} className="topbar__sep" />
      <Menu
        label="Scenes"
        trigger={
          <button type="button" className="topbar__crumb">
            <span>{scene?.name ?? "Choose a scene"}</span>
            {scene && <span className="topbar__kind">{scene.kind}</span>}
          </button>
        }
      >
        {stills.length > 0 && <MenuSection label="Stills">{stills.map(row)}</MenuSection>}
        {shots.length > 0 && <MenuSection label="Shots">{shots.map(row)}</MenuSection>}
      </Menu>
    </>
  );
}

function Presence() {
  const sessions = presenceOf(useSessions());
  if (sessions.length === 0) return null;
  const shown = sessions.slice(0, MAX_CHIPS);
  const extra = sessions.length - shown.length;
  return (
    <div className="topbar__presence" aria-label={`${sessions.length} agent${sessions.length === 1 ? "" : "s"} connected`}>
      {shown.map((s) => (
        <PresenceChip key={s.id} name={s.name} color={s.color} state={s.state} activity={s.activity} compact={sessions.length > 2} onClick={() => navigate("agents")} />
      ))}
      {extra > 0 && <span className="topbar__more">+{extra}</span>}
    </div>
  );
}

/** 40 px top bar: breadcrumb, presence, ⌘K, Export. Empty space drags the window in Tauri. */
export function TopBar() {
  const { area } = useRoute();
  const def = areaDef(area);
  const project = useCurrentProject();
  return (
    <header className="topbar" data-tauri-drag-region="">
      <nav className="topbar__crumbs" aria-label="Breadcrumb">
        <Menu
          label="Projects"
          trigger={
            <button type="button" className="topbar__crumb" data-muted={project ? undefined : ""}>
              <span>{project?.name ?? "No project"}</span>
              <Icon name="chevron-down" size={14} />
            </button>
          }
        >
          <ProjectMenuItems />
        </Menu>
        {def.usesScene && project && <SceneMenu />}
        {!def.usesScene && (
          <>
            <Icon name="chevron-right" size={14} className="topbar__sep" />
            <span className="topbar__crumb topbar__crumb--static" data-muted="" aria-current="page">
              <span>{def.title}</span>
            </span>
          </>
        )}
      </nav>
      <div className="topbar__drag" data-tauri-drag-region="" />
      <Presence />
      <button type="button" className="topbar__search" onClick={() => openPalette()} aria-label="Search and commands">
        <Icon name="search" size={14} />
        <span>Search</span>
        <Kbd combo="mod+k" />
      </button>
      <ExportMenu />
    </header>
  );
}
