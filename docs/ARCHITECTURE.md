# Architecture

Kaer Studio is a local-first creative studio built for AI agents. One Rust
**engine** owns the documents; agents (MCP / CLI), the built-in assistant and
the app UI all drive it through the **same tool catalog** (docs/TOOLS.md).

```
            ┌──────────── Tauri app (apps/studio) ────────────┐
 person ──▶ │ React UI  ──HTTP/WS──▶ kaer-server ──▶ kaer-engine │ ◀── agents (MCP over HTTP)
            └──────────────────────────────▲──────────────────┘
 agents (stdio) ──▶ kaer-studio mcp ───────┘ (proxies to the running app, or runs the engine headless)
 scripts ────────▶ kaer-studio call <tool> '<json>'
```

## Crates

| crate | role | depends on |
|---|---|---|
| `kaer-core` | Scene model, props table, primitive ops + inverses, edit compiler, target resolution, animation evaluation, outline. Pure, no IO. | — |
| `kaer-store` | Workspace + project folders, SQLite (WAL) for scenes / history / library / docs, content-addressed asset files. | core |
| `kaer-render` | Scene → SVG (for the UI and resvg), raster rendering via resvg, node geometry, contact sheets, paint engine (brushes, flood fill, tiles), ink outlines. | core |
| `kaer-export` | Frame pipelines and encoders (PNG/JPEG/WebP, GIF, APNG, ffmpeg MP4/WebM, frame folders, sprite sheets), film assembly with audio + subtitles, job manager. | core, render |
| `kaer-skills` | Skill registry: built-in (embedded from `/skills`), user and project skills; SKILL.md parsing; CRUD. | core |
| `kaer-mcp` | MCP protocol types, server (stdio + HTTP handler), client (stdio + streamable HTTP), connection hub for external servers. | — |
| `kaer-agent` | Built-in assistant loop: Anthropic + OpenAI-compatible providers, tool use with images, mock provider for tests/demo. | — |
| `kaer-engine` | The application: sessions, tool catalog + handlers, scene cache, events, jobs, reviews, hub + skills wiring, assistant service. | all above |
| `kaer-server` | axum HTTP: `/mcp`, `/api/*`, `/events` (WebSocket), `/assets`, `/layers`, static UI. | engine, mcp |
| `kaer-cli` | `kaer-studio` binary: `serve`, `open`, `mcp`, `call`, `render`, `export`, `skills`, `doctor`, `connect`. | engine, server, mcp |
| `apps/studio/src-tauri` | Desktop shell: starts engine + server in-process (or joins the workspace's running server), opens the UI window. | engine, server |

## Process model

- **One engine per workspace.** The server writes `<workspace>/.kaer/server.json`
  (0600: `pid`, `port`, `token`, `version`, `started_ms`) and the person's
  launch key to the config dir (`launch/<id>.json`). The app,
  `kaer-studio mcp`, `call` and `open` read it and join the running server; if
  none is alive, `call` runs the engine in-process for one call, and `mcp`
  runs it in-process and serves it (with `server.json`) while the session lasts,
  so the app and other commands join it instead of opening a second engine.
- **When the joined server exits** (its process is gone), a `kaer-studio mcp`
  proxy and the app move to the workspace's next live server, or one of them
  runs the engine itself and serves it: `<workspace>/.kaer/takeover.lock`
  (exclusive, with the holder's pid; broken when that pid is dead or the lock
  is 30 s old) makes it one. The proxy replays the client's `initialize`; the
  app reloads its window signed in.
- **Workspace** (default `~/Kaer Studio`, override `KAER_STUDIO_HOME`):
  ```
  <workspace>/<project-slug>/
    project.kaer        SQLite (WAL): meta, scenes, txns, checkpoints, library, assets, docs
    assets/ab/abcdef…   content-addressed files (blake3, 32 hex chars), immutable
    exports/            export outputs
    renders/            saved renders
    skills/             project skills
  <workspace>/.kaer/server.json
  <workspace>/.kaer/takeover.lock   while a process takes over the workspace
  <workspace>/.trash/
  ```
- **Config dir** (`KAER_STUDIO_CONFIG`, default OS app-config dir `ai.kaer.studio`):
  `settings.json`, `token`, `connections.json` (external MCP servers),
  `skills/` (user skills), `skills-state.json`, `secrets.json` (0600; provider keys),
  `launch/<id>.json` (0600 in a 0700 folder; `id` = blake3 of the canonical
  workspace root: the running server's `workspace`, `pid`, `port`,
  `started_ms` and the person's launch `key`, removed when it stops).

## Data flow of a change

1. A caller invokes a tool (`edit`, `paint`, …) with a `Caller` (session id, author name, kind).
2. The engine resolves project/scene, takes the scene's write lock, compiles
   the request to primitive ops (`kaer-core::ops::Op`), applies them to a copy,
   bumps `rev`, and commits **scene doc + txn (ops + inverse)** in one SQLite
   transaction.
3. It swaps the cached scene and broadcasts `scene.changed {project, scene, rev, author, kind, session, color?, summary, focus?, nodes?, txn?}`.
4. UIs refetch the scene view; agent cursors glide to `focus`.

Undo replays a txn's inverse as a new txn (so history is append-only and
attributable). Per-author undo: `history undo` reverts the caller's own last change.

## Paint layers

Raster layers are stored as 256×256 PNG tiles per cel (`Cel.tiles["tx,ty"] = hash`).
A stroke rewrites only the tiles it touched, so history stays small and undo is
a pointer swap. Composed layer images are cached by tile-set hash.

## Rendering

`kaer-render::svg::scene_svg` turns an evaluated scene (tracks applied at a
frame) into SVG. The UI displays that SVG directly (assets via `/assets/…`,
paint layers via `/layers/…`), so what you see is what exports. resvg rasterises
the same SVG (assets via a `kaer:` href resolver) for `render`, thumbnails and
exports. Node geometry (frame-space bounds, local→frame matrices) comes from the
usvg tree, keyed by `data-node` group ids.

## HTTP API (127.0.0.1 only)

Auth: `Authorization: Bearer <token>` (agents and scripts), or `?token=` on GET
media routes (`/assets`, `/layers`, `/files`, `/api/thumb`, `/events`); or the
`kaer_session_<port>` cookie (the person; one name per port, so studios on
different ports never overwrite each other's cookie), set only by
`GET /auth?code=…&next=/` with a one-time launch code: what `kaer-studio serve`
prints, the app's own window, and `kaer-studio open`. A process attaching to a
server it did not start (the app, `kaer-studio open`) trades the launch key
from the config dir for a code at `POST /auth/code` (header
`X-Kaer-Launch-Key`, not on the CORS allow-list), so the key never goes in a
URL. `/auth` and `/auth/code` never accept the bearer token, and the UI never
sends it. Origins other than the server's own, Tauri's, or the Vite dev server
are rejected.

Who is calling decides what is allowed: a cookie-authenticated request is **the
person** (author "You"); a bearer-token `/api/call` is a **CLI/script caller**
(`X-Kaer-Agent` names it), so agents holding the token never get person-only
actions. Person-only routes (settings, secrets, token, connect, assistant,
reveal, upload, focus) require the cookie.

| method | path | purpose |
|---|---|---|
| POST | `/mcp` | MCP Streamable HTTP (JSON responses). `Mcp-Session-Id` header. `X-Kaer-Agent` names the agent. |
| DELETE | `/mcp` | End an MCP session |
| POST | `/api/call/:tool` | Call a tool as the person (author "You"). Body = args. → `{ok, text, data, images:[{mime,data}], error}` |
| GET | `/api/state` | Workspace, projects, focus, sessions (presence), version, ffmpeg, settings, connections |
| POST | `/api/focus` | `{project, scene, frame}` — what the person is looking at (agents default to it) |
| GET | `/api/scene?project&scene&frame&camera` | `{scene, rev, svg, geom: {id: {bounds, ctm, parent_ctm}}, frame, camera_at: {x, y, zoom, rotate}}`; `camera=false` (or `0`) is the layout view: world px, no camera, parallax ignored (default `true`; other values → 400 `invalid_argument` at `camera`) |
| GET | `/api/frames?project&scene&from&to&camera` | `{frames: [svg…]}` for playback (`camera` as above) |
| GET | `/api/thumb?project&scene&size&frame` | PNG thumbnail (cached by rev) |
| GET | `/api/sample?project&scene&frame&x&y` | `{color}` eyedropper |
| GET | `/api/activity?project&limit&before` | Recent txns (no op payloads) → `{activity, next}`; pass `next` as `before` for the next page |
| GET | `/assets/:project/:hash` | Asset bytes (immutable cache) |
| GET | `/layers/:project/:scene/:node/:cel?v=` | Composed paint-layer PNG |
| GET | `/files?path=` | Export/render files inside the workspace |
| POST | `/api/upload?project&name` | Raw body upload → asset meta |
| POST | `/api/reveal` | `{path}` reveal in Finder/Explorer: inside the workspace (relative paths resolve there), or an absolute path in the user skills folder |
| GET/POST | `/api/settings` | Read / patch `settings.json` (person only) |
| GET/POST | `/api/secrets` | Which secrets are set / set one `{name, value}` (values are write-only) |
| POST | `/api/token/regenerate` | New bearer token (UI keeps working via a fresh cookie) |
| GET | `/api/connect` | `{url, port, mcp_url, token, stdio}` for the Agents → Connect screen (person only) |
| GET | `/api/assistant/threads?project` | Assistant threads (id, title, updated, model) |
| GET | `/api/assistant/threads/:id` | One thread with messages |
| POST | `/api/assistant/send` | `{thread?, project, scene, text, images?}` → `{thread}`; streams as `assistant` events |
| POST | `/api/assistant/cancel` | `{thread}` |
| POST | `/api/assistant/approve` | `{thread, call, decision: allow\|always\|deny}` |
| DELETE | `/api/assistant/threads/:id` | Delete a thread |
| GET | `/events` | WebSocket event stream |
| GET | `/auth?code=` | Signs the person in with a one-time launch code: sets the UI cookie, redirects to `next` (default `/`) |
| POST | `/auth/code` | Header `X-Kaer-Launch-Key: <key>` → `{code, url}`: a fresh one-time launch code and its `/auth` link (401 without the key) |
| GET | `/` | The UI (hashed build files under `/_app/`; unknown paths fall back to `index.html`) |

### Events (`/events`, JSON per message)

```
hello            {version, session}
scene.changed    {project, scene, rev, author, kind, session, color?, summary, focus?:[x,y], nodes?, txn?}   focus in frame px
scene.list       {project}                     scenes added/removed/reordered/renamed
project.changed  {project}                     meta, palettes, film, library
projects.changed {}
job              {id, kind, title, status, progress, message?, result?}
review           {project, id, status}
comment          {project, scene, id}
session          {id, name, kind, state: joined|active|idle|left, activity?, color?, project?, scene?, thread?}   thread: assistant sessions ("Assistant · <title>")
assistant        {thread, event: text|thinking|tool_call|tool_result|approval|usage|superseded|notice|done|error, …}
skills.changed   {}
connections      {id?, state}
focus            {project?, scene?, frame?, by}   an agent asks the UI to look somewhere
settings.changed {}
resync           {}                            the client lagged: refetch state
```

### Person-only tool actions

The UI uses the same tools with a few actions that agents may not call
(they fail with `denied`): `project {action:"delete"}`,
`review {action: "decide"|"comment"|"resolve"|"delete_comment"}`,
`skills {action: "update"|"delete"|"enable"|"disable"|"copy"|"import"}`,
`ext {action: "add"|"update"|"remove"|"enable"|"disable"|"restart"|"import"|"trust"|"untrust"|"log"}`.

## Security

- Server binds `127.0.0.1` only. Bearer token (32 random bytes, hex) stored in
  the config dir with 0600 permissions; regenerate from Settings. It makes a
  caller a script, never the person.
- The person signs in at `/auth` with a one-time launch code (24 h or until
  used): minted in the server process for its own window or printed link, or
  traded at `POST /auth/code` for the launch key (32 random bytes, new per
  server process) by other processes of the same user: the app attaching to a
  running server and `kaer-studio open` (`--print` prints the one-time link).
  The key is only in the config dir (`launch/<id>.json`, 0600), never in the
  workspace or a URL, so agents that read the workspace (and `server.json`,
  with the bearer token) cannot sign in as the person. Regenerating the token
  also rotates the key and the session cookie, and drops outstanding codes.
- Host header must be `127.0.0.1`/`localhost`; Origin (when present) must be the
  server itself, a Tauri origin, or a localhost dev origin — blocks DNS rebinding
  and drive-by pages.
- HTML pages carry a Content-Security-Policy: scripts only from the server
  itself (no inline script or eval), inline styles, images and media from the
  server or `data:`/`blob:`, and connections only to the server: `'self'`,
  `ws://127.0.0.1:<port>` and `ws://localhost:<port>` for `/events`, and the
  desktop shell's IPC (`ipc:`, `http://ipc.localhost`); no plugins, `<base>`,
  framing or form posts elsewhere. Media routes send `default-src 'none';
  sandbox`, so an uploaded SVG or HTML file never runs as a page.
- File access (`/files`, `library import path`, film audio) is limited to
  readable regular files; `/files` only serves paths inside the workspace, and
  reveal also accepts the user skills folder. Imports from disk resolve
  symlinks and refuse the workspace's `.kaer` folder and the config dir
  (`denied at path`).
- External MCP servers run with the person's privileges: they are added only by
  the person (UI or config file), never by agents. The built-in assistant asks
  before calling external tools unless the person marked a server as trusted.
- Provider API keys live in `secrets.json` (0600) and never leave the engine.

## Performance notes

- Scenes are cached in memory; writes are write-through.
- Fonts load once in the background at startup.
- Thumbnails and composed layers are LRU-cached by revision / tile hash.
- Exports render frames in parallel (rayon) in bounded chunks and stream them
  to encoders (ffmpeg via stdin pipe).
- The UI refetches a scene view on change (coalesced per animation frame); the
  view is one request containing SVG + geometry.
