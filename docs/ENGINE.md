# Engine internals

`kaer-engine` is the application. Every surface — MCP agents, the CLI, the
built-in assistant and the app UI — calls the same entry point:

```rust
engine.call(&caller, "edit", args).await -> ToolOutput
```

This page is the contract between the engine's modules and the crates around it.

## Callers and sessions

```rust
pub enum CallerKind { Person, Agent, Assistant, Cli }
pub struct Caller { pub session: SessionId, pub name: String, pub kind: CallerKind }
```

- **Person** — the UI (`POST /api/call/:tool`). Author name "You". Its context is
  the *focus* (what the app has open, set by `POST /api/focus`).
- **Agent** — one per MCP session. Name from `X-Kaer-Agent` or the client's
  `clientInfo.name` ("Claude Code", "Cursor"…). Agents and CLI sessions take
  the agent colours in rotation after the first, which is the
  assistant's alone (`AGENT_COLORS`, docs/DESIGN.md). Its context starts at
  the person's focus and changes with `project`/`scene` `open`.
- **Assistant** — the built-in assistant, one session per thread, named
  "Assistant · <thread title>" (title cut to 32 chars) once the title is
  known; kind stays `assistant`.
- **Cli** — `kaer-studio call` (one-shot session).

A `Session` holds `{id, name, kind, color, state: joined|active|idle|left,
activity, project, scene, client, thread, joined_ms, last_seen_ms, calls}` (`thread`
for assistant sessions). Any tool call marks it `active` with an activity line
("editing shot-03", "rendering frames 0–72") and emits `session`; 30 s without
calls → `idle`, and an assistant session goes idle as soon as its run ends
(done, error or cancel); MCP `DELETE` or EOF → `left`.

Person-only actions (`PERSON_ACTIONS` in engine.rs; every other caller kind gets
`denied`): `project delete`; `review decide|comment|resolve|delete_comment`;
`skills update|delete|enable|disable|copy|import`;
`ext add|update|remove|enable|disable|restart|import|trust|untrust|log`. They are
not in the agent-facing schema, so the engine skips schema validation for them
and the handler validates their arguments. Settings, secrets and the token are
changed through HTTP routes that only the app UI (cookie) can reach.

## Projects and scenes in memory

```
Engine
 ├─ workspace: kaer_store::Workspace
 ├─ projects: Mutex<HashMap<ProjectId, Arc<ProjectState>>>   opened lazily, kept warm
 │    ProjectState { store: Arc<kaer_store::Project>, scenes: RwLock<HashMap<SceneId, Arc<SceneSlot>>>, assets: ProjectAssets }
 │    SceneSlot   { doc: RwLock<Arc<Scene>>, write: Mutex<()> }
 ├─ renderer: Arc<kaer_render::Renderer>     fonts load once in the background
 ├─ jobs: Arc<kaer_export::JobManager>
 ├─ skills: RwLock<kaer_skills::SkillRegistry>
 ├─ hub: Arc<kaer_mcp::Hub>
 ├─ sessions, focus, reviews (waiters), thumbs (LRU by scene+rev+size+frame)
 ├─ paint cache: LRU of decoded LayerPixels by (project, scene, node, cel, tileset hash)
 └─ events: tokio::sync::broadcast::Sender<Event>
```

Reads take an `Arc<Scene>` snapshot (no lock held while rendering). Writes hold
the scene's `write` mutex for compile → commit → swap only.

## The commit pipeline

Every mutating tool ends in one function:

```rust
fn commit(&self, caller, project, scene_id, expect_rev: Option<u64>, summary, build: impl FnOnce(&mut Scene) -> Result<Change>) -> Result<Committed>
```

1. Lock the scene's writer, take the current doc. If `expect_rev` is set and
   differs → `conflict` (`scene "shot-01" is at rev 44, not 41`, hint: read it
   again and retry with the new expect_rev).
2. Clone, run `build` (e.g. `kaer_core::edit::apply_edits`, paint tile ops,
   animate presets compiled to edits). Errors leave the scene untouched.
3. No-op changes don't commit (return the current rev with a note).
4. `rev += 1`, `store.commit(scene, NewTxn{author, kind, session, summary, ops, inverse})`
   — doc and txn in one SQLite transaction.
5. Swap the cached `Arc<Scene>`, drop the lock.
6. Emit `scene.changed {project, scene, rev, author, kind, session, color?,
   summary, focus?, nodes?, txn?}` (`?` fields may be absent: `color` for the
   person, `focus` and `nodes` when the change has none; `txn`, the history
   id, is optional in the event type, so readers must not require it) and
   update the caller's session activity. `focus` is in frame px (the
   camera and the node's top-level parallax applied) wherever it comes from:
   the edit compiler, `commit::frame_focus` for a world point (paint) or
   `commit::nodes_focus` for new nodes (draw, library).

Undo applies a txn's `inverse` as a new txn (`undo_of`), so history is
append-only and attributable. `history undo` without an id reverts the
caller's own last change in the scene (never one of its own undos). Undo and
redo refuse with `conflict` when later changes touched the same tiles, props
or nodes, naming them (hint: undo those first, newest first), unless
`force: true` goes ahead over them.

## Tool output

```rust
pub struct ToolOutput {
    pub text: String,          // short, for the model; first line is the gist
    pub data: serde_json::Value,     // structured result (MCP structuredContent)
    pub images: Vec<ImageOut>, // { mime, bytes } — PNG/JPEG renders
    pub error: Option<KaerError>,    // set ⇒ isError
}
```

Text conventions: lead with what happened and the new revision
(`rev 42 · created sky, sun · changed hana`), then warnings, then hints.
Errors render as `code at where: message — hint: …`. Warnings go through
`output::condense_warnings` (text and `data.warnings` alike): exact repeats
once with `(×N)` (`(N in all)` when ids repeat unevenly), the same note for
many ids folded into one line
(`1,200 nodes (streak-1 … streak-1200): …`), at most 10 lines, the last
then reading `+N more warnings`. Long lists end with a `… N more (listed a–b of N):
<tool> {…,"offset":N}` line naming the next call.

Mapping: MCP `CallToolResult { content: [text, image…], structuredContent: data,
isError }`; HTTP `{ok, text, data, images: [{mime, data(base64)}], error: {code, message, hint, at}}`.

## Events

`tokio::sync::broadcast` (capacity 1024). Serialized as JSON objects with a
`type` field, exactly as listed in docs/ARCHITECTURE.md. Slow WebSocket clients
that lag get a `resync` message and refetch state.

## Rendering paths

- **UI view** — `GET /api/scene` (`Engine::scene_view_with`): evaluate at
  `frame` → `scene_svg` with `/assets/…` + `/layers/…` hrefs and `node_attrs`
  → plus `Renderer::geometry` and `camera_at` (the camera at that frame).
  `camera=false` is the layout view: the camera is left out (world px,
  parallax ignored, as `render {camera: false}`); `GET /api/frames` takes the
  same flag (`Engine::frames_with`). `scene_view` and `frames` are the
  camera views.
- **Agent `render`** — evaluate → `Renderer::render` (kaer: hrefs) → PNG/JPEG,
  longest edge `size` (default 768). `frames` → parallel renders → contact sheet.
  `target` → region from geometry + padding. `onion` → previous/next keyed frames.
- **Thumbnails** — LRU by `(scene, rev, size, frame)`.
- **Exports** — `kaer_export::FrameSource` implemented per scene (evaluate +
  render) and composed for the film (concat + subtitles + audio) on the job manager.

`ProjectAssets` implements `kaer_render::AssetSource` over `kaer_store`.

## Paint

`paint` loads the target cel into `LayerPixels` (cached), applies clear →
gradient → fills → polygons → strokes (or the call's `order`), encodes the
dirty tiles, stores them as assets (`put_many`) and commits one `Op::Tiles`
per cel, so undo restores the old tile hashes. `key: true` adds the `cel`
track key (or the layer's `cel`) to the same commit. `sample: "merged"` fills read a render of the scene without the target
layer at layer resolution.

## Reviews

`review request` stores the review (with a render saved as an asset), emits
`review`, and with `wait` awaits a `tokio::sync::Notify` until the person
decides (`review decide` — person only) or the timeout passes.

## External tools and the assistant

- `ext` goes through `kaer_mcp::Hub` (connections from `connections.json`).
  Images in results become assets; `place` drops them into a scene.
- The assistant runs `kaer_agent::run` per thread on a tokio task with the
  engine catalog as tools and an executor that calls `engine.call` as an
  `Assistant` caller. `ext` calls to untrusted servers ask the person through
  an `assistant {event: "approval"}` event answered by
  `POST /api/assistant/approve`. Threads persist in the project database.
  Tool text over 24 KB is cut before it reaches the model, ending with `… cut
  N chars of M; for the rest, <paging hint>` (an `ext` tool: `<server>/<tool>
  returned M chars; ask it for less (a narrower query or a smaller page)`).
  OpenAI-compatible and local providers get a context budget of 3/5 of the
  model's window (known models or the provider's report, else 32,768 tokens).

## Concurrency and blocking

Tool handlers are synchronous and CPU-bound; `call` runs them on
`spawn_blocking`. Long waits (`job wait`, `review wait`) are async and never
hold a scene lock. Rendering for frames/exports uses rayon.
