---
name: Vibeflow_Custom_Tools_Creator
description: Create VibeFlow custom tools (JSON with a Rust function) ready to import in the Tools page. Use when an agent needs a capability that the native tools do not provide, such as calling a web API or transforming data.
license: Apache-2.0
version: 2.0.0
---

# VibeFlow custom tool creator

Custom tools are written in Rust only. VibeFlow compiles them to WebAssembly when they are saved.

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
  "schema": "[{\"id\": 0, \"property\": \"city\", \"type\": \"string\", \"description\": \"City name\", \"required\": true}]",
  "func": "use vibeflow::*;\n\npub fn run(input: &Input) -> Result<String> {\n    let answer = get(&format!(\"https://wttr.in/{}\", encode(&input.text(\"city\"))))\n        .query(\"format\", \"j1\")\n        .send()?;\n    if answer.status != 200 {\n        return Ok(format!(\"Error: HTTP {}\", answer.status));\n    }\n    let now = &answer.json()?[\"current_condition\"][0];\n    Ok(format!(\"{} °C, {}\", now[\"temp_C\"].text(), now[\"weatherDesc\"][0][\"value\"].text()))\n}\n"
}
```

`schema` is JSON **text**. Types: `string`, `number`, `boolean`, `date`. `func` is the whole Rust file, as JSON text.

## Checks

- The file starts with `use vibeflow::*;` and has `pub fn run(input: &Input) -> Result<String>`.
- Errors are returned (`?` or `Err(...)`), never hidden: an agent can correct itself only if it reads the error. No `unwrap()` nor `panic!`.
- Secrets come from `input.var("NAME")?`, never from the code.
- Optional inputs are tested before use: `if input.has("unit")`.
- Values placed in the path of a URL go through `encode()`; parameters use `.query(name, value)`.
- Long answers are reduced to the useful fields.

More examples: `references/examples/`.
