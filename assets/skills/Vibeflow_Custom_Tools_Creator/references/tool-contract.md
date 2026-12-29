# Contract of a custom tool function

The code is the body of an asynchronous function: use `await` and `return` directly.

| Name | Content |
|---|---|
| `$<property>` | value of each input of the schema |
| `$flow` | `chatflowId`, `sessionId`, `chatId`, `input`, `state` |
| `$vars` | variables of the workspace (`$vars.MY_KEY`) |
| `fetch` | HTTP requests (also `require('node-fetch')` and `require('axios')`) |
| `console.log` | lines written in the server log |
| `setTimeout`, `URLSearchParams`, `Headers` | as in a browser |

Not available: file system, processes, environment variables, other npm modules. Give the agent the native tools Read, Write, Bash or Git for these needs.

The execution stops after the delay `SANDBOX_TIMEOUT` (milliseconds) of the server, or when the user presses Stop.
