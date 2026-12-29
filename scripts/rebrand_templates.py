"""Removes the original product name and its remote icons from the marketplace templates
(Apache-2.0, see NOTICE). `FLOWISE_CREDENTIAL_ID` is kept: it is a technical key of the file format."""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "assets/marketplaces"
NAME = re.compile(r"Flowise(?!AI)|flowise(?=-callback)")


def clean(v):
    if isinstance(v, dict):
        return {k: "" if k == "iconSrc" and "github" in str(x).lower() else clean(x) for k, x in v.items()}
    if isinstance(v, list):
        return [clean(x) for x in v]
    if isinstance(v, str):
        return NAME.sub(lambda m: "VibeFlow" if m[0][0] == "F" else "vibeflow", v)
    return v


for f in ROOT.rglob("*.json"):
    before = json.loads(f.read_text(encoding="utf-8"))
    after = clean(before)
    if after != before:
        f.write_text(json.dumps(after, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
        print("updated", f.name)
