# Kaer Studio skills

Skills are craft knowledge for agents: how to paint, ink, design and rig
characters, board, time animation and ship a finished anime short with the
Kaer Studio tools. Agents read them with the `skills` tool:

```json
{ "action": "list" }

{ "action": "read", "name": "painting" }

{ "action": "file", "name": "line-art-and-color", "path": "references/cel-shading.md" }
```

## Layout

A skill is a folder whose name is the skill name (kebab-case, `[a-z0-9-]`, 1-64
characters):

```
my-skill/
  SKILL.md            front matter + markdown (required)
  references/*.md     longer reference material (optional)
  examples/*.json     ready-to-send tool arguments (optional)
```

`SKILL.md` starts with front matter:

```
---
name: my-skill
description: One line on what this teaches and when to use it (300 characters or less).
tags: [painting, lighting]
---
```

The front matter is a small YAML subset: `key: value`, quoted strings,
`[a, b]` or `- item` lists, and `|` / `>` blocks.

## Where skills live

| source | folder | notes |
|---|---|---|
| built-in | this folder, embedded in the app | read-only |
| user | `<config dir>/skills/` | yours, in every project |
| project | `<project>/skills/` | travels with the project |

On a name clash the project skill wins over the user skill, which wins over the
built-in one; the hidden copies are listed as shadowed. To change a built-in,
copy it to your user skills first and edit the copy;
delete the copy to get the original back. Any skill can be switched off.

## Adding your own

- Agents: `{ "action": "create", "name": "neon-signs", "description": "…", "body": "…markdown…" }`.
- People: drop a folder into one of the folders above, or import a folder from the app.

Write for an agent: what to do, in which order, with which tool calls, how to
check the result (render small, contact sheets, `grid: true`), and the usual
ways it goes wrong. Concrete numbers beat adjectives.

## JSON examples

Every fenced block marked `json` must be valid JSON: one tool-argument object,
or several objects separated by blank lines (each one a separate call). No
comments and no `…` placeholders inside JSON blocks; put explanations in the
prose around them. The test suite (`cargo test -p kaer-skills`) parses every
block, checks that each object is one tool's arguments (names and enum values
from the engine's tool catalog), checks op, preset, brush, ease and blend names,
and validates node properties against the scene model. Calls written in the
prose as `tool {…}` (placeholders allowed) or `tool action`, and every
`references/…` path, are checked too.
