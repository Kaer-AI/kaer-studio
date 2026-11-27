# Texture MCP server (example)

A minimal [MCP](https://modelcontextprotocol.io) server that makes procedural
textures (paper, clouds, halftone, film grain) as PNG images. It shows how to
give Kaer Studio's agents your own tools: image generators, asset libraries,
style references, anything that speaks MCP.

Python 3.9+, standard library only.

## Connect it

In the app: **Connections → Add**, then on the **Command** tab:

| field | value |
|---|---|
| Command | `python3 /absolute/path/to/examples/texture-mcp/server.py` |
| Name | `textures` (left empty, it defaults to `texture-mcp`) |
| Trusted | on, if the assistant may call it without asking each time |

Or use the **Paste JSON** tab with the config block other MCP clients use:

```json
{"mcpServers": {"textures": {"command": "python3", "args": ["/absolute/path/to/examples/texture-mcp/server.py"]}}}
```

The row turns green once the server answers; click it to browse its tools.

## Use it from an agent

```json ext
{"action": "tools", "server": "textures"}
```
```json ext
{"action": "call", "server": "textures", "tool": "texture",
 "args": {"kind": "paper", "size": 512},
 "place": {"scene": "shot-01", "x": 0, "y": 0, "w": 1920}}
```

Images in tool results are saved as project assets; with `place` they land in
the scene as an image node. Set the node's `blend` to `multiply` or `overlay`
to use the texture as a paper or grain pass.

## Write your own

`server.py` is about 200 lines: read newline-delimited JSON-RPC from stdin,
answer `initialize`, `tools/list` and `tools/call`, and write one JSON reply per
line to stdout. Return images as `{"type": "image", "data": <base64>,
"mimeType": "image/png"}` content blocks. For anything larger, use an MCP SDK
in your language of choice.
