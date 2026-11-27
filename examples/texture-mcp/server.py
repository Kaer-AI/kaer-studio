#!/usr/bin/env python3
"""A tiny MCP server (stdio) that makes procedural textures as PNG images.

It is an example of a tool you can connect to Kaer Studio under
Connections → Add (command: python3 /path/to/this/server.py).
Agents then use it with the `ext` tool, for example:

    ext {"action": "call", "server": "textures", "tool": "texture",
         "args": {"kind": "paper", "size": 512},
         "place": {"scene": "shot-01", "x": 0, "y": 0, "w": 1920}}

Standard library only. Messages are newline-delimited JSON-RPC 2.0, as the
MCP stdio transport specifies.
"""

import base64
import json
import math
import random
import struct
import sys
import zlib

PROTOCOL = "2025-06-18"
KINDS = ("paper", "clouds", "halftone", "grain")

TOOL = {
    "name": "texture",
    "title": "Procedural texture",
    "description": (
        "Make a seamless-looking procedural texture as a PNG: paper (warm fibrous "
        "paper), clouds (soft value noise), halftone (dot screen), grain (film grain "
        "on transparent). Use it as an overlay layer (blend multiply or overlay)."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {
            "kind": {"type": "string", "enum": list(KINDS), "description": "texture kind"},
            "size": {"type": "integer", "minimum": 64, "maximum": 1024, "description": "edge in px (default 512)"},
            "color": {"type": "string", "description": "tint as #rrggbb (default depends on kind)"},
            "seed": {"type": "integer", "description": "random seed (default 1)"},
        },
        "required": ["kind"],
        "additionalProperties": False,
    },
}


def png(width, height, rows):
    """Encode RGBA rows (bytes of width*4) as a PNG."""
    raw = b"".join(b"\x00" + row for row in rows)

    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")


def hex_rgb(value, default):
    text = (value or default).lstrip("#")
    if len(text) != 6:
        raise ValueError(f"color must be #rrggbb, got {value!r}")
    return tuple(int(text[i : i + 2], 16) for i in (0, 2, 4))


def value_noise(size, cells, rng):
    """Smooth value noise in 0..1, tiling at `cells` lattice cells per edge."""
    lattice = [[rng.random() for _ in range(cells)] for _ in range(cells)]
    out = []
    step = cells / size
    for y in range(size):
        fy = y * step
        y0 = int(fy) % cells
        y1 = (y0 + 1) % cells
        ty = fy - int(fy)
        ty = ty * ty * (3 - 2 * ty)
        row = []
        for x in range(size):
            fx = x * step
            x0 = int(fx) % cells
            x1 = (x0 + 1) % cells
            tx = fx - int(fx)
            tx = tx * tx * (3 - 2 * tx)
            a = lattice[y0][x0] + (lattice[y0][x1] - lattice[y0][x0]) * tx
            b = lattice[y1][x0] + (lattice[y1][x1] - lattice[y1][x0]) * tx
            row.append(a + (b - a) * ty)
        out.append(row)
    return out


def make(kind, size, color, seed):
    rng = random.Random(seed)
    rows = []
    if kind == "paper":
        r, g, b = hex_rgb(color, "#f3ead8")
        coarse = value_noise(size, 8, rng)
        fine = value_noise(size, 64, rng)
        for y in range(size):
            row = bytearray()
            for x in range(size):
                v = 0.86 + 0.08 * coarse[y][x] + 0.06 * fine[y][x] + rng.uniform(-0.03, 0.03)
                row += bytes((min(255, int(r * v)), min(255, int(g * v)), min(255, int(b * v)), 255))
            rows.append(bytes(row))
    elif kind == "clouds":
        r, g, b = hex_rgb(color, "#ffffff")
        octaves = [(value_noise(size, c, rng), w) for c, w in ((4, 0.55), (8, 0.27), (16, 0.12), (32, 0.06))]
        for y in range(size):
            row = bytearray()
            for x in range(size):
                v = sum(n[y][x] * w for n, w in octaves)
                alpha = max(0.0, min(1.0, (v - 0.45) * 2.6))
                row += bytes((r, g, b, int(alpha * 255)))
            rows.append(bytes(row))
    elif kind == "halftone":
        r, g, b = hex_rgb(color, "#1d1b2b")
        cell = max(6, size // 48)
        for y in range(size):
            row = bytearray()
            for x in range(size):
                cx = (x % cell) - cell / 2
                cy = (y % cell) - cell / 2
                radius = cell * 0.5 * (0.25 + 0.65 * (y / size))
                inside = math.hypot(cx, cy) <= radius
                row += bytes((r, g, b, 255 if inside else 0))
            rows.append(bytes(row))
    else:  # grain
        r, g, b = hex_rgb(color, "#000000")
        for _ in range(size):
            row = bytearray()
            for _ in range(size):
                row += bytes((r, g, b, int(max(0.0, rng.gauss(0.0, 0.5)) * 90)))
            rows.append(bytes(row))
    return png(size, size, rows)


def call(args):
    kind = args.get("kind")
    if kind not in KINDS:
        raise ValueError(f"kind must be one of {', '.join(KINDS)}")
    size = int(args.get("size", 512))
    if not 64 <= size <= 1024:
        raise ValueError("size must be between 64 and 1024")
    data = make(kind, size, args.get("color"), int(args.get("seed", 1)))
    return {
        "content": [
            {"type": "image", "data": base64.b64encode(data).decode("ascii"), "mimeType": "image/png"},
            {"type": "text", "text": f"{kind} texture, {size}x{size} px PNG"},
        ]
    }


def handle(msg):
    method = msg.get("method")
    if method == "initialize":
        return {
            "protocolVersion": msg.get("params", {}).get("protocolVersion", PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "textures", "version": "0.1.0"},
        }
    if method == "ping":
        return {}
    if method == "tools/list":
        return {"tools": [TOOL]}
    if method == "tools/call":
        params = msg.get("params", {})
        if params.get("name") != "texture":
            raise LookupError(f"unknown tool {params.get('name')!r}")
        try:
            return call(params.get("arguments") or {})
        except ValueError as err:
            return {"content": [{"type": "text", "text": str(err)}], "isError": True}
    raise LookupError(f"method not found: {method}")


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        if "id" not in msg:
            continue  # notifications need no answer
        try:
            reply = {"jsonrpc": "2.0", "id": msg["id"], "result": handle(msg)}
        except LookupError as err:
            reply = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": str(err)}}
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()


if __name__ == "__main__":
    main()
