# Contract of a custom tool function

The code is a Rust file (edition 2024) with one entry point. It can have other functions, types and modules written in the same file.

```rust
use vibeflow::*;

pub fn run(input: &Input) -> Result<String> { … }
```

`run` returns a `String`, a `Json`, or a `Result` of one of them.

| Name | Content |
|---|---|
| `input.text("name")` | value of an input as text, empty when it is missing |
| `input.number("name")` | value as a number: `Option<f64>` |
| `input.flag("name")` | value as a boolean |
| `input.has("name")` | whether the input was given |
| `input.var("NAME")?` | variable of the workspace |
| `input.flow()["sessionId"].text()` | also `chatId`, `chatflowId`, `input`, `state` |
| `get(url)`, `post(url)`, `request("PUT", url)` | HTTP request: `.header(name, value)`, `.bearer(token)`, `.query(name, value)`, `.json(value)`, `.body(text)`, `.send()?` |
| answer | `.status`, `.ok()?` (error when it is not a success), `.json()?`, `.text()`, `.header(name)` |
| `json!({"a": 1})`, `Json::parse(text)?` | JSON values: `value["key"][0]`, `.text()`, `.items()`, `.fields()` |
| `encode(text)` | text placed in an address |
| `now_ms()`, `local_time("Europe/Paris", "%Y-%m-%d %H:%M")`, `sleep_ms(500)` | time |
| `log(text)` | line written in the server log |

The standard library of Rust is available. Not available: crates, `unsafe`, `include_str!`, file system, processes, environment variables. Give the agent the native tools Read, Write, Bash or Git for these needs.

The execution stops after the delay `SANDBOX_TIMEOUT` (milliseconds) of the server, or when the user presses Stop.
