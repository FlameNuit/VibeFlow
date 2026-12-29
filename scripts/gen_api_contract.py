#!/usr/bin/env python3
"""Builds crates/server/vibeflow-api/tests/api/endpoints.tsv: the endpoints of the original API
(API_REST.md §8) and what VibeFlow does with each of them. Read by `tests/api/contract.rs`.

Columns: method, path (without /api/v1), permissions (`a,b` = one of them), access, expectation.
  access       public | session (no API key) | any
  expectation  kept    the endpoint exists and asks for the permission
               id      called without its identifier: 412
               closed  known, refused: 403
               removed element that VibeFlow removes: 404

Usage: python scripts/gen_api_contract.py   (from the VibeFlow root)
"""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC = ROOT.parent / "PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM" / "ARCHITECTURE_TECHNIQUE" / "API_REST.md"
OUT = ROOT / "crates" / "server" / "vibeflow-api" / "tests" / "api" / "endpoints.tsv"

# 04 §2: the routes of the assistants, of the chatflows V1 and of their nodes answer 404.
REMOVED = ("/assistants", "/openai-assistants", "/openai-realtime", "/vector/", "/load-prompt", "/prompts-list", "/pricing")
KEPT = ("/openai-assistants-file/download",)
CLOSED = ("/nvidia-nim", "/account/billing", "/account/delete", "/organization/additional-seats", "/organization/update-additional-seats",
          "/organization/customer-default-source", "/organization/plan-proration", "/organization/update-subscription-plan")
# One organization per installation.
CLOSED_EXACT = {("POST", "/organization")}
# Creations: the identifier that the original accepts in the path is of no use.
CREATIONS = {"/chatmessage", "/datasets/set", "/datasets/rows", "/evaluators"}


def main():
    text = SPEC.read_text(encoding="utf-8").split("## 8.")[1].split("## 9.")[0]
    rows, seen = [], set()
    for line in text.split("\n"):
        m = re.match(r"\| (GET|POST|PUT|DELETE|PATCH|ALL) \| (.*?) \| (.*?) \| (.*?) \| (.*?) \|\s*$", line.replace("\\|", "¦"))
        if not m:
            continue
        method, paths, guard, _, access = m.groups()
        paths = [p.replace("/api/v1", "").rstrip("/") for p in re.findall(r"`([^`]+)`", paths)]
        guard = re.sub(r"checkFeatureByPlan\('[^']*'\)", "", guard)
        permissions = ",".join(dict.fromkeys(re.findall(r"\b[a-zA-Z]+:[a-z-]+\b", guard)))
        access = "public" if "public" in access else "session" if "interdite" in access else "any"
        for p in paths:
            if p.startswith(CLOSED) or (method, p) in CLOSED_EXACT:
                what = "closed"
            elif p.startswith(REMOVED) and not p.startswith(KEPT):
                what = "removed"
            elif method == "POST" and p in CREATIONS:
                what = "kept"
            elif len(paths) > 1 and p == paths[0] and paths[1].startswith(p + "/") and ":" in paths[1]:
                what = "id"
            else:
                what = "kept"
            key = (method, p)
            # The list, or the creation, that comes first has the same path without identifier.
            if key in seen:
                continue
            seen.add(key)
            rows.append([method, p, permissions, access, what])
    OUT.write_text("\n".join("\t".join(r) for r in rows) + "\n", encoding="utf-8", newline="\n")
    print(len(rows), "endpoints:", {w: sum(r[4] == w for r in rows) for w in ("kept", "id", "closed", "removed")})


main()
