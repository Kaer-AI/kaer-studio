# Contributing

Thanks for helping build Kaer Studio. Bug reports, skills, docs and code are
all welcome.

## Layout

| path | what |
|---|---|
| `crates/kaer-core` | scene model, ops + inverses, edit compiler, animation, outline (pure) |
| `crates/kaer-store` | workspace, SQLite project files, content-addressed assets, config |
| `crates/kaer-render` | scene → SVG, resvg rasteriser, geometry, paint engine, ink |
| `crates/kaer-export` | encoders (PNG/JPEG/WebP/GIF/APNG/ffmpeg), film assembly, jobs |
| `crates/kaer-skills` | skill registry and SKILL.md parsing |
| `crates/kaer-mcp` | MCP server (stdio + HTTP), client, connection hub |
| `crates/kaer-agent` | built-in assistant loop and providers |
| `crates/kaer-engine` | the application: sessions, the 17 tools, events, caches |
| `crates/kaer-server` | local HTTP + WebSocket server |
| `crates/kaer-cli` | the `kaer-studio` binary |
| `apps/studio` | React UI; `apps/studio/src-tauri` is the desktop shell |
| `skills/` | built-in skills (craft guides for agents) |
| `examples/` | small companions, e.g. `texture-mcp`, a stdlib MCP server to connect as your own tool |
| `docs/` | architecture, scene model, tools, design, UI behaviour |

Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[docs/TOOLS.md](docs/TOOLS.md).

## Development

Requirements: Rust 1.85+, Node 20+, and for video export `ffmpeg` on your PATH.
On Linux, Tauri needs the WebKitGTK development packages
([Tauri prerequisites](https://tauri.app/start/prerequisites/)).

```bash
cargo test --workspace            # engine, server, CLI
cargo clippy --workspace --all-targets
cd apps/studio && npm ci && npm run typecheck && npm test
```

Run the studio from source:

```bash
cargo run -p kaer-studio-cli -- serve          # engine + server on :4777
cd apps/studio && npm run dev                  # UI on http://localhost:1420
```

The dev UI proxies every server path, so sign it in with the link `serve`
prints (or `cargo run -p kaer-studio-cli -- open --print`) after changing
`127.0.0.1:4777` to `localhost:1420`.

or the desktop app: `cd apps/studio && npm run tauri dev`.

## Guidelines

- **Agents are the primary users.** Tool output is short and dense: what
  happened and the new revision first, ids the agent needs next, warnings, hints.
  Every error names where (`at`) and how to fix it (`hint`). Batch operations
  and keep one call = one undo step.
- **One entry point.** The UI, MCP agents, the CLI and the assistant all call
  `Engine::call`. New behaviour belongs in a tool, not in a UI-only path.
- **Keep the model pure.** `kaer-core` does no IO; it is where scene semantics
  live and are tested.
- **Deterministic and fast.** Stable ids and ordering, no quadratic scans, no
  blocking on async executors, caches keyed by revision.
- **UI.** Follow [docs/DESIGN.md](docs/DESIGN.md): tokens, not literal colours;
  compact, keyboard-first, both themes; every state designed.
- Add tests with your change: unit tests next to the code, integration tests in
  `crates/*/tests`.

## Skills

A skill is a folder with a `SKILL.md` (see [skills/README.md](skills/README.md)).
Good skills are concrete: the tool calls to make, in order, with the
arguments that work, plus how to check the result with `render`.

## License

By contributing you agree that your contributions are licensed under either
of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at the user's option.
