# Kaer Studio

**A creative studio built for AI agents.** Agents paint, ink, design characters,
board scenes and animate full anime shorts in Kaer Studio, while you watch
live, edit alongside them and approve their work.

![Kaer Studio: a shot open on the stage, with layers, the inspector and the animation timeline](docs/screenshot.png)

Kaer Studio is a local-first desktop app (Tauri + Rust + React). Agents connect
over [MCP](https://modelcontextprotocol.io) and use the same small tool catalog
the app itself uses, so everything they do is visible, attributed and undoable.

- **Agent-native tools.** 17 tools (`read`, `edit`, `draw`, `paint`, `animate`,
  `render`, `export`, …). Outputs are compact, one call is one undo step, and
  errors say where they happened and how to fix them. Renders come back as small
  images or contact sheets.
- **Live collaboration.** Presence chips, agent cursors that glide to what they
  touch, change flashes, per-author undo, activity feed, and review requests
  that an agent can wait on until you approve.
- **Painting and vector art.** Raster paint layers with brushes, fills and
  gradients stored as tiles; vector shapes, pressure ink and SVG import.
- **Animation.** Keyframes with eases; presets for moves, camera pans and
  zooms, fades, pops, bobbing, shakes, blinks, lip sync, drawing cycles and
  typewriter text; a parallax camera, onion skin and timeline playback.
- **Storyboard to film.** Shots on a board, audio lanes, subtitles from
  dialogue, and export to PNG, GIF, APNG, MP4 or WebM.
- **Yours to extend.** Add skills (craft guides agents read) and external MCP
  servers (your own tools: image models, asset libraries) from the app.
- **Built-in assistant.** Bring an Anthropic or OpenAI-compatible key and work
  with an assistant inside the app, with approvals for external tools.

## Quick start

From source (Rust 1.85+, Node 20+, optional `ffmpeg` for video).

Desktop app:

```bash
cd apps/studio && npm install
npm run tauri dev
```

Headless, with the UI in your browser:

```bash
(cd apps/studio && npm install && npm run build)
cargo install --path crates/kaer-cli --features embed-ui   # the `kaer-studio` command
kaer-studio serve --open
```

`serve` prints a one-time sign-in link for you; later, `kaer-studio open`
opens the running studio in your browser, signed in. `kaer-studio doctor`
checks the setup and prints fixes.

No API key? **Settings → Assistant → Offline demo** runs a scripted assistant
that reads, renders and explains the open scene, so you can try the whole flow
without a key or network.

## Connect an agent

With the app running, open **Agents → Connect** for copy-ready setup, or:

```bash
# Claude Code (stdio: proxies to the running app, or runs the engine headless)
claude mcp add kaer-studio -- kaer-studio mcp
```

Any MCP client can use the streamable HTTP endpoint at
`http://127.0.0.1:4777/mcp` with the bearer token shown in **Settings → Server**.

Then ask your agent something like: *"Create an anime project called Sakura
Run, design the main character on the character sheet, and animate her running
across the park in shot 2."*

Scripts can call tools directly:

```bash
kaer-studio call render '{"scene": "shot-02", "frames": [0, 24, 48]}' --out renders/
```

## Add your own tools and skills

- **MCP servers.** **Connections → Add** takes a command, an HTTP URL or a
  pasted `mcpServers` block, the format other MCP clients use. Agents call the
  server's tools through `ext`, and images they return land in the project.
  [examples/texture-mcp](examples/texture-mcp) is a small server to start from.
- **Skills.** A skill is a folder with a `SKILL.md`: craft notes agents read
  before they work (a style guide, a pipeline, a character bible). Add one in
  **Skills → Add skill**, or put folders in the path `kaer-studio skills path`
  prints. See [skills/README.md](skills/README.md).

## How it works

```
 person ──▶ Tauri app (React UI) ──HTTP/WS──▶ kaer-server ──▶ kaer-engine ◀── agents (MCP)
```

The engine owns the documents (SQLite per project, content-addressed assets),
compiles every change to invertible operations, and broadcasts events so the UI
and agents stay in sync. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
[docs/TOOLS.md](docs/TOOLS.md) and [docs/SCENE.md](docs/SCENE.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security reports:
[SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
