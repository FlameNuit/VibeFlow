#!/usr/bin/env python3
"""Génère IMPLEMENTATION_TRACKER.md à partir de la matrice de couverture des spécifications
et de l'état d'avancement tenu dans scripts/tracker_state.json.

Usage : python scripts/gen_tracker.py   (depuis la racine VibeFlow)

tracker_state.json :
  { "<ID ou préfixe terminé par *>": {"etat": "...", "tests": "...", "validation": "...", "module": "..."} }
Les clés exactes priment sur les préfixes ; les préfixes les plus longs priment.
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MATRICE = ROOT.parent / "PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM" / "MATRICE_COUVERTURE_FONCTIONNELLE.md"
STATE = ROOT / "scripts" / "tracker_state.json"
OUT = ROOT / "IMPLEMENTATION_TRACKER.md"

# Demandes de la version 2.0, absentes de la matrice de la 1.0.
V2 = [
    ("V2-TOOLS", "Outils et outils personnalisés exclusivement en Rust", "VF-ADR-54", "vibeflow-tool-runtime ; vibeflow-tools-native"),
    ("V2-BROWSER", "Navigateur intégré au ChatBot, ouvert par un serveur local, utilisable par les agents", "VF-ADR-55", "vibeflow-browser ; vibeflow-ui::pages::side"),
    ("V2-FILES", "Explorateur de fichiers et aperçus .md, .pdf, .docx, .pptx", "VF-ADR-56", "vibeflow-api::side_panel ; vibeflow-rag::preview"),
    ("V2-TASKS", "Task List : tâches, sous-tâches, vérification, reprise", "VF-ADR-57", "vibeflow-api::companions ; vibeflow-ui::tasks"),
    ("V2-FOLDERS", "Dossiers de workflows, glisser-déposer, icônes PNG, liste du ChatBot", "VF-ADR-58", "vibeflow-api::folders ; vibeflow-ui::folders"),
    ("V2-TABS", "Plusieurs conversations du ChatBot en onglets", "VF-ADR-58", "vibeflow-ui::pages::chatbot"),
]

ETATS = [
    "Non commencée", "En analyse", "Prête à développer", "En développement", "Implémentée",
    "En test", "Validée", "Partiellement implémentée", "Bloquée", "Hors périmètre",
]


def cells(line):
    return [c.strip() for c in line.strip().strip("|").split("|")]


def parse():
    text = MATRICE.read_text(encoding="utf-8").splitlines()
    rows, section, sec_module, sec_fiche, sec_valid, mode = [], "", "", "", "", None
    for line in text:
        if line.startswith("### "):
            section = line[4:].strip()
            mode = "F"
            continue
        if line.startswith("Édition"):
            m = re.search(r"Fiche : `([^`]+)`", line)
            sec_fiche = m.group(1) if m else ""
            m = re.search(r"Module Rust : (.*?) ·", line)
            sec_module = m.group(1).strip() if m else ""
            m = re.search(r"Validation : (.*)$", line)
            sec_valid = m.group(1).strip() if m else ""
            continue
        if line.startswith("## 4."):
            mode, section = "X", "Mécanismes transverses"
            continue
        if line.startswith("## 5."):
            mode, section = "C", "Capacités hors fiches"
            continue
        if line.startswith("## 6."):
            mode = None
            continue
        if not line.startswith("| ") or line.startswith("| ID") or line.startswith("|---"):
            continue
        c = cells(line)
        if not re.match(r"^[FX]-", c[0]):
            continue
        if mode == "F":
            rows.append(dict(id=c[0], nom=c[1], doc=sec_fiche, module=sec_module, statut=c[4], remarque=c[5] if len(c) > 5 else "", section=section, critere=sec_valid))
        elif mode == "X":
            rows.append(dict(id=c[0], nom=c[1], doc=c[2].strip("`"), module=c[3], critere=c[4], statut=c[5], remarque=c[6] if len(c) > 6 else "", section=section))
        elif mode == "C":
            rows.append(dict(id=c[0], nom=c[1], doc=c[4], module=c[5], critere=c[6], statut=c[7], remarque=c[8] if len(c) > 8 else "", section=section))
    return rows


def priorite(r):
    rid, sec = r["id"], r["section"]
    if r["statut"] == "Modifié intentionnellement" and "Retiré" in r["remarque"]:
        return "—"
    p0 = ("F-03", "F-04", "F-08", "F-09", "F-22", "F-28", "F-29", "X-CA-API", "X-CA-AUTH", "X-CA-ENG", "X-CA-SSE", "X-CA-DB", "X-CA-CRYPT", "X-VF", "V2")
    p1 = ("F-06", "F-07", "F-10", "F-11", "F-23", "F-27", "F-30", "F-31", "X-CA-PKG", "X-CA-UI", "X-CA-DS", "X-CAT")
    if rid.startswith(p0):
        return "P0"
    if rid.startswith(p1):
        return "P1"
    return "P2"


def default_state(r):
    if r["statut"] == "Modifié intentionnellement" and "Retiré" in r["remarque"]:
        return "Hors périmètre"
    return "Non commencée"


def main():
    rows = parse()
    if not rows:
        sys.exit("matrice introuvable ou vide : " + str(MATRICE))
    rows += [dict(id=i, nom=n, doc="ARCHITECTURE_DECISIONS.md", module=m, critere=a, statut="", remarque="", section="Version 2.0") for i, n, a, m in V2]
    state = json.loads(STATE.read_text(encoding="utf-8")) if STATE.exists() else {}
    exact = {k: v for k, v in state.items() if not k.endswith("*")}
    prefixes = sorted(((k[:-1], v) for k, v in state.items() if k.endswith("*")), key=lambda kv: -len(kv[0]))

    def lookup(rid):
        if rid in exact:
            return exact[rid]
        for p, v in prefixes:
            if rid.startswith(p):
                return v
        return {}

    counts = {e: 0 for e in ETATS}
    out = []
    current = None
    for r in rows:
        s = lookup(r["id"])
        etat = s.get("etat") or default_state(r)
        if etat not in ETATS:
            sys.exit(f"état inconnu pour {r['id']}: {etat}")
        counts[etat] += 1
        if r["section"] != current:
            current = r["section"]
            out.append(f"\n### {current}\n")
            out.append("| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |")
            out.append("|---|---|---|---|---|---|---|---|")
        nom = r["nom"].replace("|", "\\|")
        module = s.get("module") or r["module"]
        valid = s.get("validation") or r["critere"]
        tests = s.get("tests", "—")
        out.append(f"| {r['id']} | {nom} | `{r['doc']}` | {module} | {priorite(r)} | {etat} | {tests} | {valid} |")

    total = len(rows)
    head = [
        "# IMPLEMENTATION_TRACKER — VibeFlow",
        "",
        "> **Fichier généré** par `scripts/gen_tracker.py` depuis `PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM/MATRICE_COUVERTURE_FONCTIONNELLE.md`",
        "> et `scripts/tracker_state.json`. Pour changer un état : éditer `tracker_state.json` puis relancer `python scripts/gen_tracker.py`.",
        "",
        "## Légende",
        "",
        "- **États** : Non commencée · En analyse · Prête à développer · En développement · Implémentée (code présent, compilé) ·",
        "  En test · Validée (test automatisé ou vérification réelle réussie, référencée dans la colonne Tests) ·",
        "  Partiellement implémentée (la limite figure dans TECHNICAL_DEBT.md) · Bloquée · **Hors périmètre** (fonctionnalité de l'original",
        "  retirée de VibeFlow par la spécification `04_EVOLUTIONS_VIBEFLOW.md` E2–E4 : rien à implémenter hormis le signalement des flows importés de ces types).",
        "- **Priorité** : P0 = cœur utilisable (agentflows, exécution, credentials, chat, auth), P1 = rubriques secondaires, P2 = administration avancée, évaluation.",
        "- **Tests** : nom du test automatisé (`crate::module::test`) ou de la vérification manuelle consignée dans `docs/TESTING.md`.",
        "",
        "## Synthèse",
        "",
        "| État | Nombre |",
        "|---|---|",
    ]
    for e in ETATS:
        head.append(f"| {e} | {counts[e]} |")
    head.append(f"| **Total** | **{total}** |")
    OUT.write_text("\n".join(head + out) + "\n", encoding="utf-8")
    print(f"{total} entrées écrites dans {OUT.name}: " + ", ".join(f"{e}={n}" for e, n in counts.items() if n))


if __name__ == "__main__":
    main()
