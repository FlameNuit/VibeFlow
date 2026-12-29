"""Prices of the chat models, per token, for the costs of the evaluations.

Source: packages/components/models.json of Flowise 3.1.4 (Apache 2.0, see NOTICE).
Usage: python scripts/gen_prices.py <path of models.json>
Output: assets/models/prices.json = {provider node: {model: [input cost, output cost]}}.
"""
import json
import sys
from pathlib import Path

src = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
out = {}
for provider in src.get("chat", []):
    models = {}
    for m in provider.get("models", []):
        i, o = m.get("input_cost"), m.get("output_cost")
        if isinstance(i, (int, float)) and isinstance(o, (int, float)):
            models[m["name"]] = [i, o]
    if models:
        out[provider["name"]] = models
dest = Path(__file__).resolve().parent.parent / "assets" / "models" / "prices.json"
dest.write_text(json.dumps(out, indent=1, sort_keys=True) + "\n", encoding="utf-8")
print(len(out), "providers,", sum(len(v) for v in out.values()), "models ->", dest)
