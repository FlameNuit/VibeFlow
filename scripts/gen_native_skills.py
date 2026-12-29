"""Generates the reference files of the native VibeFlow skills from the node catalogue and the
marketplace templates. Run after `gen_node_catalog.py`."""
import json
import shutil
from pathlib import Path

ASSETS = Path(__file__).resolve().parent.parent / "assets"


def describe(params, depth=0):
    lines = []
    for p in params:
        bits = [f"`{p['name']}` ({p['type']})"]
        if not p.get("optional"):
            bits.append("required")
        options = [o["name"] if isinstance(o, dict) else o for o in p.get("options") or []]
        if options and len(options) <= 12:
            bits.append("values: " + ", ".join(f"`{o}`" for o in options))
        if p.get("default") not in (None, "") and len(str(p["default"])) < 60:
            bits.append(f"default `{p['default']}`")
        text = f"{'  ' * depth}- {', '.join(bits)}: {p['label']}"
        if p.get("description"):
            text += ". " + " ".join(p["description"].split())[:200]
        lines.append(text)
        lines += describe(p.get("array") or [], depth + 1)
    return lines


nodes = json.loads((ASSETS / "nodes/catalog.json").read_text(encoding="utf-8"))["nodes"]
out = ["# Agent Flows nodes", "", "Generated from the catalogue. Dynamic lists (models, tools, flows) are filled in by VibeFlow."]
for n in nodes:
    if n["category"] == "Agent Flows":
        out += ["", f"## {n['label']} — `{n['name']}`", "", n.get("description", ""), ""] + describe(n["inputs"])
for category in ("Chat Models", "Tools"):
    out += ["", f"## {category} (names accepted by the model or tool inputs)", ""]
    out += [f"- `{n['name']}`: {n['label']}. {n.get('description', '')}" for n in nodes if n["category"] == category and not n["name"].startswith("vibeflowMock")]
workflows = ASSETS / "skills/Vibeflow_Workflows_Creator/references"
(workflows / "nodes.md").write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")

for source, target in [("agentflowsv2", workflows / "templates"), ("tools", ASSETS / "skills/Vibeflow_Custom_Tools_Creator/references/examples")]:
    shutil.rmtree(target, ignore_errors=True)
    shutil.copytree(ASSETS / "marketplaces" / source, target)
print("nodes.md:", len(out), "lines")
