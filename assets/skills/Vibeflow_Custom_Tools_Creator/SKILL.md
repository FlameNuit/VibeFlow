---
name: Vibeflow_Custom_Tools_Creator
description: Create VibeFlow custom tools (JSON with a JavaScript function) ready to import in the Tools page. Use when an agent needs a capability that the native tools do not provide, such as calling a web API or transforming data.
license: Apache-2.0
version: 1.0.0
---

# VibeFlow custom tool creator

## Procedure

1. **Define the contract.** Name in `snake_case`, a description that says *when* the agent must call the tool, and the list of inputs.
2. **Write the function** following `references/tool-contract.md`.
3. **Check** the function against the list below.
4. **Deliver** a file named `<name>-CustomTool.json`.

## File format

```json
{
  "name": "get_weather",
  "description": "Get the current weather of a city. Use when the user asks about the weather.",
  "color": "#4f7cff",
  "iconSrc": "",
  "schema": "[{\"id\":0,\"property\":\"city\",\"type\":\"string\",\"description\":\"City name\",\"required\":true}]",
  "func": "const r = await fetch(`https://wttr.in/${encodeURIComponent($city)}?format=j1`);\nif (!r.ok) return `Error: HTTP ${r.status}`;\nreturn await r.text();"
}
```

`schema` is JSON **text**. Types: `string`, `number`, `boolean`, `date`.

## Checks

- The function returns a string (or a value that can be written as JSON) in every branch, errors included: an agent can correct itself only if it reads the error.
- Secrets come from `$vars.NAME`, never from the code.
- Optional inputs are tested before use: `typeof $unit !== 'undefined'`.
- Values placed in a URL go through `encodeURIComponent`.
- Long answers are reduced to the useful fields.

More examples: `references/examples/`.
