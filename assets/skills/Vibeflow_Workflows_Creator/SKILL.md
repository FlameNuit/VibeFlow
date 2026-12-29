---
name: Vibeflow_Workflows_Creator
description: Create or modify VibeFlow agentflows (Agentflow V2 JSON files ready to import). Use when the user asks for a workflow, an agentflow, an agent with tools, a router, a supervisor with workers, a human approval step, a loop or an iteration in VibeFlow.
license: Apache-2.0
version: 1.0.0
---

# VibeFlow workflow creator

Produce one JSON document `{"nodes": [...], "edges": [...]}` that VibeFlow imports without any change.

## Procedure

1. **Clarify the goal.** Find out what starts the flow (chat, form, webhook, schedule), what it must return and which tools or services it needs. Ask only what blocks the design.
2. **Choose the closest template** in `references/templates/` and start from it:
   - one agent with tools: `DEFAULT OLLAMA AGENT.json`
   - routing to specialised agents: `Agents Handoff.json`
   - supervisor and workers: `Supervisor Worker.json`
   - human approval: `Human In The Loop.json`
   - HTTP API: `Interacting With API.json`
   - list processing: `Iterations.json`
   - structured data: `Structured Output.json`
3. **Assemble the nodes.** Read `references/nodes.md` for the inputs of each node. Copy `inputParams` and `outputAnchors` from a template node of the same type, never invent them.
4. **Check** the rules below, then validate with `POST /api/v1/agentflowv2-generator/validate` (body: the JSON document). An empty array means that the flow is valid; fix every reported issue.
5. **Deliver** the JSON file and list what the user still has to fill in: model, credentials, URLs.

## Rules

- Exactly one `startAgentflow` node, named `startAgentflow_0`.
- Node identifiers: `<node name>_<number>`, unique. `data.id` equals `id`.
- Edge: `source`, `target`, `sourceHandle` = `<source id>-output-<output name>`, `targetHandle` = `<target id>`, `type` = `agentFlow`.
- Condition nodes have one numbered output per branch: `<id>-output-0`, `<id>-output-1`… The last one is the « else » branch.
- No cycle between nodes: to go back, use a `loopAgentflow` node whose `loopBackToNode` is `<node id>-<label>`.
- Nodes placed inside an iteration have `parentNode` = the iteration id, `extent` = `parent`. No Start, Human Input nor nested Iteration inside.
- Variables in text inputs: `{{question}}`, `{{$form.name}}`, `{{$flow.state.key}}`, `{{$vars.NAME}}`, `{{<node id>}}` for the output of a node, `{{$iteration}}` inside an iteration.
- A state key must be declared in `startState` of the Start node before a node updates it.
- Never write an API key or a password in the file: credentials are selected in VibeFlow.
