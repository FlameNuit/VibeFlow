# IMPLEMENTATION_TRACKER — VibeFlow

> **Fichier généré** par `scripts/gen_tracker.py` depuis `PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM/MATRICE_COUVERTURE_FONCTIONNELLE.md`
> et `scripts/tracker_state.json`. Pour changer un état : éditer `tracker_state.json` puis relancer `python scripts/gen_tracker.py`.

## Légende

- **États** : Non commencée · En analyse · Prête à développer · En développement · Implémentée (code présent, compilé) ·
  En test · Validée (test automatisé ou vérification réelle réussie, référencée dans la colonne Tests) ·
  Partiellement implémentée (la limite figure dans TECHNICAL_DEBT.md) · Bloquée · **Hors périmètre** (fonctionnalité de l'original
  retirée de VibeFlow par la spécification `04_EVOLUTIONS_VIBEFLOW.md` E2–E4 : rien à implémenter hormis le signalement des flows importés de ces types).
- **Priorité** : P0 = cœur utilisable (agentflows, exécution, credentials, chat, auth), P1 = rubriques secondaires, P2 = administration avancée, évaluation.
- **Tests** : nom du test automatisé (`crate::module::test`) ou de la vérification manuelle consignée dans `docs/TESTING.md`.

## Synthèse

| État | Nombre |
|---|---|
| Non commencée | 45 |
| En analyse | 0 |
| Prête à développer | 0 |
| En développement | 0 |
| Implémentée | 74 |
| En test | 0 |
| Validée | 218 |
| Partiellement implémentée | 22 |
| Bloquée | 0 |
| Hors périmètre | 32 |
| **Total** | **391** |

### 01 — Rubrique « Chatflows » (liste et cycle de vie des flows)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-01-01 | Rechercher | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |
| F-01-02 | Changer de vue | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |
| F-01-03 | Paginer | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |
| F-01-04 | Ouvrir | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |
| F-01-05 | Add New | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |
| F-01-06 | Menu ⋮ | `FONCTIONNALITES/01_CHATFLOWS.md` | vibeflow-ui::features::chatflows ; vibeflow-api::chatflows | — | Hors périmètre | — | CA-01-1..8 ; T-01-01..09 |

### 02 — Canevas Chatflow (éditeur de graphe V1, y compris Agentflow V1 multi-agents)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-02-01 | Glisser un nœud de la palette | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-02 | Relier une sortie à une entrée | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-03 | Touche **Delete** | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-04 | Clic sur un nœud | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-05 | Survol d'un nœud | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-06 | Aimant | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-07 | Grille | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-08 | Zoom | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-09 | Save | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-10 | Back ou navigation | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |
| F-02-11 | Load Chatflow | `FONCTIONNALITES/02_CANVAS_CHATFLOW.md` | vibeflow-canvas ; vibeflow-ui::features::canvas ; vibeflow-validation | — | Hors périmètre | — | CA-02-1..8 ; T-02-01..08 |

### 03 — Rubrique « Agentflows » (liste V1/V2) et canevas Agentflow V2

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-03-01 | Nouveau flow | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-02 | Déposer un 2ᵉ Start | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-03 | Déposer un nœud dans une Iteration | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-04 | Déposer une Iteration dans une Iteration | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-05 | Déposer Human Input dans une Iteration | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-06 | Relier deux nœuds | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-07 | Double-clic sur un nœud | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-08 | Coller (Ctrl+V) un JSON `{"nodes":[…],"edges":[…]}` | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-09 | Generate | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | vibeflow-api/tests/api/runs::an_agentflow_is_generated_then_saved_and_run, runs::generated_agents_receive_their_tools · docs/TESTING.md (navigateur) | CA-03-1..7 ; T-03-01..08 |
| F-03-10 | Validate | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Validée | vibeflow-api/tests/api/main.rs::agentflow_crud_and_prediction | CA-03-1..7 ; T-03-01..08 |
| F-03-11 | Interrupteur Schedule | `FONCTIONNALITES/03_AGENTFLOWS_V2_CANVAS.md` | vibeflow-canvas ; vibeflow-ui::features::agentflows ; vibeflow-engine::agentflow | P0 | Implémentée | — | CA-03-1..7 ; T-03-01..08 |

### 04 — Rubrique « Executions » (traces d'exécution Agentflow V2)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-04-01 | Apply | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Validée | docs/TESTING.md (navigateur) | CA-04-1..6 ; T-04-01..06 |
| F-04-02 | Reset | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Validée | docs/TESTING.md (navigateur) | CA-04-1..6 ; T-04-01..06 |
| F-04-03 | Sélection puis 🗑 | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Validée | docs/TESTING.md (navigateur) | CA-04-1..6 ; T-04-01..06 |
| F-04-04 | Share | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Validée | docs/TESTING.md (navigateur) | CA-04-1..6 ; T-04-01..06 |
| F-04-05 | Retrait du partage | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Validée | docs/TESTING.md (navigateur) | CA-04-1..6 ; T-04-01..06 |
| F-04-06 | Refresh | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Implémentée | — | CA-04-1..6 ; T-04-01..06 |
| F-04-07 | Proceed / Reject | `FONCTIONNALITES/04_EXECUTIONS.md` | vibeflow-ui::features::executions ; vibeflow-api::executions | P0 | Implémentée | — | CA-04-1..6 ; T-04-01..06 |

### 05 — Rubrique « Assistants » (Custom Assistant et OpenAI Assistant)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-05-01 | Save Assistant (Custom) | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |
| F-05-02 | Delete Assistant (Custom) | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |
| F-05-03 | Add (OpenAI) | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |
| F-05-04 | Upload de fichiers (OpenAI) | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |
| F-05-05 | Suppression d'un fichier | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |
| F-05-06 | Delete (OpenAI) | `FONCTIONNALITES/05_ASSISTANTS.md` | vibeflow-ui::features::assistants ; vibeflow-api::assistants ; vibeflow-nodes-llm | — | Hors périmètre | — | CA-05-1..6 ; T-05-01..06 |

### 06 — Rubrique « Marketplace » (templates communautaires et personnels)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-06-01 | Clic sur un template Chatflow, Agentflow ou AgentflowV2 | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Implémentée | — | CA-06-1..5 ; T-06-01..05 |
| F-06-02 | Use Template | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Validée | docs/TESTING.md (navigateur) | CA-06-1..5 ; T-06-01..05 |
| F-06-03 | Clic sur un template Tool | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Implémentée | — | CA-06-1..5 ; T-06-01..05 |
| F-06-04 | Delete (My Templates) | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Implémentée | — | CA-06-1..5 ; T-06-01..05 |
| F-06-05 | Save As Template (canevas) | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Validée | docs/TESTING.md (navigateur) | CA-06-1..5 ; T-06-01..05 |
| F-06-06 | Export as Template (outil) | `FONCTIONNALITES/06_MARKETPLACES_TEMPLATES.md` | vibeflow-ui::features::marketplaces ; vibeflow-api::marketplaces | P1 | Implémentée | — | CA-06-1..5 ; T-06-01..05 |

### 07 — Rubrique « Tools » (outils personnalisés, serveurs MCP personnalisés) et exposition des flows en serveur MCP

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-07-01 | Add | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |
| F-07-02 | Save | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Implémentée | — | CA-07-1..6 ; T-07-01..06 |
| F-07-03 | Delete | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Implémentée | — | CA-07-1..6 ; T-07-01..06 |
| F-07-04 | Liste | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |
| F-07-05 | MCP : créer | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | vibeflow-api/tests/api/main.rs::custom_mcp_server_used_by_an_agent · docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |
| F-07-06 | MCP : autoriser | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | vibeflow-api/tests/api/main.rs::custom_mcp_server_used_by_an_agent · docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |
| F-07-07 | MCP : outils | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | vibeflow-api/tests/api/main.rs::custom_mcp_server_used_by_an_agent · docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |
| F-07-08 | Flow → MCP | `FONCTIONNALITES/07_TOOLS_ET_MCP.md` | vibeflow-ui::features::tools ; vibeflow-api::tools ; vibeflow-nodes-mcp ; vibeflow-sandbox | P1 | Validée | vibeflow-api/tests/api/main.rs::agentflow_published_as_an_mcp_server · docs/TESTING.md (navigateur) | CA-07-1..6 ; T-07-01..06 |

### 08 — Rubrique « Credentials » (secrets des intégrations, OAuth2)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-08-01 | Add | `FONCTIONNALITES/08_CREDENTIALS.md` | vibeflow-ui::features::credentials ; vibeflow-api::credentials ; vibeflow-crypto | P0 | Validée | vibeflow-api/tests/api/main.rs::credentials_are_never_returned_in_clear | CA-08-1..6 ; T-08-01..05 |
| F-08-02 | Save (EDIT) | `FONCTIONNALITES/08_CREDENTIALS.md` | vibeflow-ui::features::credentials ; vibeflow-api::credentials ; vibeflow-crypto | P0 | Validée | vibeflow-api/tests/api/main.rs::credentials_are_never_returned_in_clear | CA-08-1..6 ; T-08-01..05 |
| F-08-03 | Reveal | `FONCTIONNALITES/08_CREDENTIALS.md` | vibeflow-ui::features::credentials ; vibeflow-api::credentials ; vibeflow-crypto | P0 | Validée | vibeflow-api/tests/api/connections::reveal_shows_the_address_and_never_the_secrets · docs/TESTING.md (navigateur) | CA-08-1..6 ; T-08-01..05 |
| F-08-04 | Delete | `FONCTIONNALITES/08_CREDENTIALS.md` | vibeflow-ui::features::credentials ; vibeflow-api::credentials ; vibeflow-crypto | P0 | Implémentée | — | CA-08-1..6 ; T-08-01..05 |
| F-08-05 | Authenticate (OAuth2) | `FONCTIONNALITES/08_CREDENTIALS.md` | vibeflow-ui::features::credentials ; vibeflow-api::credentials ; vibeflow-crypto | P0 | Validée | vibeflow-api/tests/api/connections::oauth2_authorization_renewal_and_use · docs/TESTING.md (navigateur) | CA-08-1..6 ; T-08-01..05 |

### 09 — Rubrique « Variables » (variables globales `$vars`)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-09-01 | Liste | `FONCTIONNALITES/09_VARIABLES.md` | vibeflow-ui::features::variables ; vibeflow-api::variables ; vibeflow-vars | P0 | Validée | docs/TESTING.md (navigateur) | CA-09-1..4 ; T-09-01..04 |
| F-09-02 | Créer | `FONCTIONNALITES/09_VARIABLES.md` | vibeflow-ui::features::variables ; vibeflow-api::variables ; vibeflow-vars | P0 | Validée | docs/TESTING.md (navigateur) | CA-09-1..4 ; T-09-01..04 |
| F-09-03 | Modifier | `FONCTIONNALITES/09_VARIABLES.md` | vibeflow-ui::features::variables ; vibeflow-api::variables ; vibeflow-vars | P0 | Implémentée | — | CA-09-1..4 ; T-09-01..04 |
| F-09-04 | Supprimer | `FONCTIONNALITES/09_VARIABLES.md` | vibeflow-ui::features::variables ; vibeflow-api::variables ; vibeflow-vars | P0 | Implémentée | — | CA-09-1..4 ; T-09-01..04 |

### 10 — Rubrique « API Keys » (clés d'API et de SDK)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-10-01 | Liste | `FONCTIONNALITES/10_API_KEYS.md` | vibeflow-ui::features::apikey ; vibeflow-auth::apikey | P1 | Validée | docs/TESTING.md (navigateur) | CA-10-1..5 ; T-10-01..04 |
| F-10-02 | Créer | `FONCTIONNALITES/10_API_KEYS.md` | vibeflow-ui::features::apikey ; vibeflow-auth::apikey | P1 | Validée | docs/TESTING.md (navigateur) | CA-10-1..5 ; T-10-01..04 |
| F-10-03 | Modifier | `FONCTIONNALITES/10_API_KEYS.md` | vibeflow-ui::features::apikey ; vibeflow-auth::apikey | P1 | Implémentée | — | CA-10-1..5 ; T-10-01..04 |
| F-10-04 | Supprimer | `FONCTIONNALITES/10_API_KEYS.md` | vibeflow-ui::features::apikey ; vibeflow-auth::apikey | P1 | Implémentée | — | CA-10-1..5 ; T-10-01..04 |

### 11 — Rubrique « Document Stores » (ingestion, découpage, upsert vectoriel, requêtes)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-11-01 | Créer | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Validée | vibeflow-api/tests/api/main.rs::document_store_from_the_loader_to_the_agent · docs/TESTING.md (navigateur) | CA-11-1..6 ; T-11-01..06 |
| F-11-02 | Renommer | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Implémentée | — | CA-11-1..6 ; T-11-01..06 |
| F-11-03 | Supprimer le store | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Validée | vibeflow-api/tests/api/main.rs::document_store_from_the_loader_to_the_agent · docs/TESTING.md (navigateur) | CA-11-1..6 ; T-11-01..06 |
| F-11-04 | Supprimer un loader | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Validée | vibeflow-api/tests/api/main.rs::document_store_files_and_ingestion_api | CA-11-1..6 ; T-11-01..06 |
| F-11-05 | Refresh | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Validée | vibeflow-api/tests/api/main.rs::document_store_files_and_ingestion_api | CA-11-1..6 ; T-11-01..06 |
| F-11-06 | Voir les chunks | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Validée | vibeflow-api/tests/api/main.rs::document_store_from_the_loader_to_the_agent · docs/TESTING.md (navigateur) | CA-11-1..6 ; T-11-01..06 |
| F-11-07 | Voir une config | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Implémentée | — | CA-11-1..6 ; T-11-01..06 |
| F-11-08 | Générer une description d'outil | `FONCTIONNALITES/11_DOCUMENT_STORES.md` | vibeflow-ui::features::docstore ; vibeflow-api::document_store ; vibeflow-engine::upsert | P1 | Partiellement implémentée | — | endpoint livré et testé (contract::links_settings_and_description_of_a_store) ; aucun bouton dans l'écran |

### 12 — Rubrique « Datasets » (jeux de test question / réponse attendue)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-12-01 | Liste | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-02 | Détail | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-03 | Créer | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-04 | Modifier | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-05 | Supprimer | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-06 | Ajouter une ligne | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-07 | Modifier une ligne | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-08 | Supprimer une ligne / plusieurs | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |
| F-12-09 | Réordonner | `FONCTIONNALITES/12_DATASETS.md` | vibeflow-ui::features::datasets ; vibeflow-api::datasets | P2 | Validée | vibeflow-api/tests/api/evaluations::datasets_are_imported_ordered_and_dated | CA-12-1..4 ; T-12-01..04 |

### 13 — Rubrique « Evaluators » (critères d'évaluation)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-13-01 | Liste | `FONCTIONNALITES/13_EVALUATORS.md` | vibeflow-ui::features::evaluators ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::evaluators_keep_the_fields_of_their_type | CA-13-1..4 ; T-13-01..03 |
| F-13-02 | Créer | `FONCTIONNALITES/13_EVALUATORS.md` | vibeflow-ui::features::evaluators ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::evaluators_keep_the_fields_of_their_type | CA-13-1..4 ; T-13-01..03 |
| F-13-03 | Modifier | `FONCTIONNALITES/13_EVALUATORS.md` | vibeflow-ui::features::evaluators ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::evaluators_keep_the_fields_of_their_type | CA-13-1..4 ; T-13-01..03 |
| F-13-04 | Supprimer | `FONCTIONNALITES/13_EVALUATORS.md` | vibeflow-ui::features::evaluators ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::evaluators_keep_the_fields_of_their_type | CA-13-1..4 ; T-13-01..03 |

### 14 — Rubrique « Evaluations » (exécution de jeux de test sur des flows)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-14-01 | Liste | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-02 | Créer | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-03 | Détail | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-04 | Obsolescence | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-05 | Re-run | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-06 | Versions | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |
| F-14-07 | Supprimer | `FONCTIONNALITES/14_EVALUATIONS.md` | vibeflow-ui::features::evaluations ; vibeflow-engine::evaluation | P2 | Validée | vibeflow-api/tests/api/evaluations::an_evaluation_runs_every_row_on_every_flow | CA-14-1..5 ; T-14-01..04 |

### 15 — Rubrique « SSO Config » (connexion par fournisseur d'identité)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-15-01 | Charger | `FONCTIONNALITES/15_SSO_CONFIG.md` | vibeflow-ui::features::sso ; vibeflow-auth::sso | P2 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider | CA-15-1..4 ; T-15-01..03 |
| F-15-02 | Tester | `FONCTIONNALITES/15_SSO_CONFIG.md` | vibeflow-ui::features::sso ; vibeflow-auth::sso | P2 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider · docs/TESTING.md (navigateur) | CA-15-1..4 ; T-15-01..03 |
| F-15-03 | Enregistrer | `FONCTIONNALITES/15_SSO_CONFIG.md` | vibeflow-ui::features::sso ; vibeflow-auth::sso | P2 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider · docs/TESTING.md (navigateur) | CA-15-1..4 ; T-15-01..03 |
| F-15-04 | Méthodes publiques | `FONCTIONNALITES/15_SSO_CONFIG.md` | vibeflow-ui::features::sso ; vibeflow-auth::sso | P2 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider | CA-15-1..4 ; T-15-01..03 |

### 16 — Rubrique « Roles » (rôles personnalisés et permissions)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-16-01 | Lister | `FONCTIONNALITES/16_ROLES.md` | vibeflow-ui::features::roles ; vibeflow-auth::rbac | P2 | Validée | vibeflow-api/tests/api/team::roles_follow_their_rules · docs/TESTING.md (navigateur) | CA-16-1..4 ; T-16-01..03 |
| F-16-02 | Créer | `FONCTIONNALITES/16_ROLES.md` | vibeflow-ui::features::roles ; vibeflow-auth::rbac | P2 | Validée | vibeflow-api/tests/api/team::roles_follow_their_rules · docs/TESTING.md (navigateur) | CA-16-1..4 ; T-16-01..03 |
| F-16-03 | Modifier | `FONCTIONNALITES/16_ROLES.md` | vibeflow-ui::features::roles ; vibeflow-auth::rbac | P2 | Validée | vibeflow-api/tests/api/team::roles_follow_their_rules, team::nobody_gives_more_than_they_have | CA-16-1..4 ; T-16-01..03 |
| F-16-04 | Supprimer | `FONCTIONNALITES/16_ROLES.md` | vibeflow-ui::features::roles ; vibeflow-auth::rbac | P2 | Validée | vibeflow-api/tests/api/team::roles_follow_their_rules | CA-16-1..4 ; T-16-01..03 |
| F-16-05 | Catalogue | `FONCTIONNALITES/16_ROLES.md` | vibeflow-ui::features::roles ; vibeflow-auth::rbac | P2 | Validée | vibeflow-api/tests/api/team::roles_follow_their_rules · docs/TESTING.md (navigateur) | CA-16-1..4 ; T-16-01..03 |

### 17 — Rubrique « Users » (gestion des utilisateurs de l'organisation)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-17-01 | Lister | `FONCTIONNALITES/17_USERS.md` | vibeflow-ui::features::users ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::an_invitation_opens_one_account_with_its_role · docs/TESTING.md (navigateur) | CA-17-1..4 ; T-17-01..03 |
| F-17-02 | Workspaces d'un utilisateur | `FONCTIONNALITES/17_USERS.md` | vibeflow-ui::features::users ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::an_invitation_opens_one_account_with_its_role · docs/TESTING.md (navigateur) | CA-17-1..4 ; T-17-01..03 |
| F-17-03 | Inviter | `FONCTIONNALITES/17_USERS.md` | vibeflow-ui::features::users ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::an_invitation_opens_one_account_with_its_role, team::an_invitation_sent_by_mail_is_not_shown_and_expires · docs/TESTING.md (navigateur) | CA-17-1..4 ; T-17-01..03 |
| F-17-04 | Changer de statut | `FONCTIONNALITES/17_USERS.md` | vibeflow-ui::features::users ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::disabled_and_removed_people_lose_their_access · docs/TESTING.md (navigateur) | CA-17-1..4 ; T-17-01..03 |
| F-17-05 | Retirer | `FONCTIONNALITES/17_USERS.md` | vibeflow-ui::features::users ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::disabled_and_removed_people_lose_their_access | CA-17-1..4 ; T-17-01..03 |

### 18 — Rubrique « Workspaces » (espaces de travail et membres)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-18-01 | Lister | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::nobody_gives_more_than_they_have · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |
| F-18-02 | Créer | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::workspaces_do_not_see_each_other · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |
| F-18-03 | Modifier | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::nobody_gives_more_than_they_have | CA-18-1..4 ; T-18-01..03 |
| F-18-04 | Supprimer | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::a_deleted_workspace_leaves_nothing | CA-18-1..4 ; T-18-01..03 |
| F-18-05 | Basculer | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::workspaces_do_not_see_each_other · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |
| F-18-06 | Membres | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::nobody_gives_more_than_they_have · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |
| F-18-07 | Ajouter un membre | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::an_invitation_opens_one_account_with_its_role · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |
| F-18-08 | Changer de rôle | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::nobody_gives_more_than_they_have | CA-18-1..4 ; T-18-01..03 |
| F-18-09 | Retirer | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::disabled_and_removed_people_lose_their_access | CA-18-1..4 ; T-18-01..03 |
| F-18-10 | Partage | `FONCTIONNALITES/18_WORKSPACES.md` | vibeflow-ui::features::workspaces ; vibeflow-auth::tenancy | P2 | Validée | vibeflow-api/tests/api/team::shared_items_are_used_but_not_changed · docs/TESTING.md (navigateur) | CA-18-1..4 ; T-18-01..03 |

### 19 — Rubrique « Login Activity » (journal des connexions)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-19-01 | Charger / filtrer / paginer | `FONCTIONNALITES/19_LOGIN_ACTIVITY.md` | vibeflow-ui::features::login_activity ; vibeflow-auth::audit | P2 | Implémentée | — | CA-19-1..4 ; T-19-01..03 |

### 20 — Rubrique « Logs » (consultation des journaux serveur)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-20-01 | Charger une période | `FONCTIONNALITES/20_LOGS_SERVEUR.md` | vibeflow-ui::features::logs ; vibeflow-telemetry | P2 | Implémentée | — | CA-20-1..3 ; T-20-01..03 |

### 21 — Rubrique « Account Settings » (profil, mot de passe, abonnement)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-21-01 | Charger le profil | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Implémentée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-02 | Profil | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Implémentée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-03 | Mot de passe | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway · docs/TESTING.md (navigateur) | CA-21-1..5 ; T-21-01..03 |
| F-21-04 | Confirmer le changement d'e-mail | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address · docs/TESTING.md (navigateur) | CA-21-1..5 ; T-21-01..03 |
| F-21-05 | Usage | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Non commencée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-06 | Sièges | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Non commencée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-07 | Plan | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Non commencée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-08 | Portail de facturation | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Non commencée | — | CA-21-1..5 ; T-21-01..03 |
| F-21-09 | Supprimer le compte | `FONCTIONNALITES/21_ACCOUNT_SETTINGS.md` | vibeflow-ui::features::account ; vibeflow-auth::account | P2 | Non commencée | — | CA-21-1..5 ; T-21-01..03 |

### 22 — Interface de chat interne (playground) et page chatbot publique

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-22-01 | Ouverture | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | docs/TESTING.md (navigateur) | CA-22-1..6 ; T-22-01..05 |
| F-22-02 | Stop | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | vibeflow-engine::tests::abort_terminates | CA-22-1..6 ; T-22-01..05 |
| F-22-03 | Pouce | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-22-1..6 ; T-22-01..05 |
| F-22-04 | Lead | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | vibeflow-api/tests/api/runs::contacts_are_kept_with_their_messages · docs/TESTING.md (navigateur) | CA-22-1..6 ; T-22-01..05 |
| F-22-05 | Action humaine | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | docs/TESTING.md (navigateur) | CA-22-1..6 ; T-22-01..05 |
| F-22-06 | Formulaire (Start V2 « form ») | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Implémentée | — | CA-22-1..6 ; T-22-01..05 |
| F-22-07 | Téléchargement de fichier annoté | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | vibeflow-api/tests/api/events::files_made_by_openai_are_downloaded · docs/TESTING.md (widget officiel) | CA-22-1..6 ; T-22-01..05 |
| F-22-08 | Fichier ou artefact de l'historique | `FONCTIONNALITES/22_CHAT_INTERFACE_PLAYGROUND.md` | vibeflow-ui::features::chat ; vibeflow-api-client::sse ; vibeflow-api::prediction | P0 | Validée | vibeflow-api/tests/api/runs::uploaded_files_follow_the_conversation · docs/TESTING.md (navigateur) | CA-22-1..6 ; T-22-01..05 |

### 23 — Configuration d'un flow (dialogue « Configuration »)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-23-01 | Rate Limit, Override Config | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/messages::only_the_parameters_turned_on_are_overridden · docs/TESTING.md (navigateur) | CA-23-1..5 ; T-23-01..04 |
| F-23-02 | Allowed Domains, Leads, Starter Prompts, Chat Feedback, File Upload, … | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/messages::the_settings_have_their_own_permission · docs/TESTING.md (navigateur) | CA-23-1..5 ; T-23-01..04 |
| F-23-03 | Follow-up Prompts | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/followups::questions_follow_the_answer | CA-23-1..5 ; T-23-01..04 |
| F-23-04 | Speech to Text / Text to Speech / Analytics | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/tts::answers_are_read_aloud | CA-23-1..5 ; T-23-01..04 |
| F-23-05 | MCP Server | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/main.rs::agentflow_published_as_an_mcp_server · docs/TESTING.md (navigateur) | CA-23-1..5 ; T-23-01..04 |
| F-23-06 | TTS (test) | `FONCTIONNALITES/23_CONFIGURATION_FLOW.md` | vibeflow-ui::features::settings ; vibeflow-api::chatflows | P1 | Validée | vibeflow-api/tests/api/tts::voices_tests_and_aborts | CA-23-1..5 ; T-23-01..04 |

### 24 — Partage, intégration (embed) et code d'appel API d'un flow

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-24-01 | Ouvrir | `FONCTIONNALITES/24_PARTAGE_EMBED_API.md` | vibeflow-ui::features::share ; vibeflow-api::public | P2 | Validée | docs/TESTING.md (navigateur) | CA-24-1..5 ; T-24-01..03 |
| F-24-02 | Associer une clé | `FONCTIONNALITES/24_PARTAGE_EMBED_API.md` | vibeflow-ui::features::share ; vibeflow-api::public | P2 | Validée | docs/TESTING.md (navigateur) | CA-24-1..5 ; T-24-01..03 |
| F-24-03 | Rendre public | `FONCTIONNALITES/24_PARTAGE_EMBED_API.md` | vibeflow-ui::features::share ; vibeflow-api::public | P2 | Validée | docs/TESTING.md (navigateur) | CA-24-1..5 ; T-24-01..03 |
| F-24-04 | Enregistrer le thème | `FONCTIONNALITES/24_PARTAGE_EMBED_API.md` | vibeflow-ui::features::share ; vibeflow-api::public | P2 | Validée | docs/TESTING.md (navigateur) | CA-24-1..5 ; T-24-01..03 |
| F-24-05 | Consommation | `FONCTIONNALITES/24_PARTAGE_EMBED_API.md` | vibeflow-ui::features::share ; vibeflow-api::public | P2 | Validée | vibeflow-api/tests/api/messages::the_widget_is_accepted_from_the_allowed_sites | CA-24-1..5 ; T-24-01..03 |

### 25 — Messages, statistiques, retours (feedback) et leads d'un flow

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-25-01 | Sessions et messages | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-02 | Messages d'une session | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-03 | Historique du chat interne | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Implémentée | — | CA-25-1..5 ; T-25-01..04 |
| F-25-04 | Statistiques | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-05 | Supprimer | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-06 | Exporter | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-07 | Interrompre | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-08 | Créer ou modifier un feedback | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted · docs/TESTING.md (navigateur) | CA-25-1..5 ; T-25-01..04 |
| F-25-09 | Lister les feedbacks | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/messages::messages_are_filtered_rated_exported_and_deleted | CA-25-1..5 ; T-25-01..04 |
| F-25-10 | Créer un lead | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/runs::contacts_are_kept_with_their_messages | CA-25-1..5 ; T-25-01..04 |
| F-25-11 | Lister les leads | `FONCTIONNALITES/25_MESSAGES_LEADS_FEEDBACK.md` | vibeflow-ui::features::messages ; vibeflow-api::chat_messages | P2 | Validée | vibeflow-api/tests/api/runs::contacts_are_kept_with_their_messages | CA-25-1..5 ; T-25-01..04 |

### 26 — Upsert vectoriel depuis un chatflow et historique des upserts

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-26-01 | Upsert (UI) | `FONCTIONNALITES/26_UPSERT_VECTEUR.md` | vibeflow-ui::features::upsert ; vibeflow-engine::upsert | — | Hors périmètre | — | CA-26-1..4 ; T-26-01..03 |
| F-26-02 | Upsert (API) | `FONCTIONNALITES/26_UPSERT_VECTEUR.md` | vibeflow-ui::features::upsert ; vibeflow-engine::upsert | — | Hors périmètre | — | CA-26-1..4 ; T-26-01..03 |
| F-26-03 | Historique | `FONCTIONNALITES/26_UPSERT_VECTEUR.md` | vibeflow-ui::features::upsert ; vibeflow-engine::upsert | — | Hors périmètre | — | CA-26-1..4 ; T-26-01..03 |
| F-26-04 | Purge | `FONCTIONNALITES/26_UPSERT_VECTEUR.md` | vibeflow-ui::features::upsert ; vibeflow-engine::upsert | — | Hors périmètre | — | CA-26-1..4 ; T-26-01..03 |

### 27 — Déclencheurs d'Agentflow : planification (Schedule) et Webhook

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-27-01 | Choisir « Schedule », puis Visual Picker ou Cron | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Validée | vibeflow-api::triggers::tests::visual_picker_to_cron | CA-27-1..8 ; T-27-01..09 |
| F-27-02 | Enregistrer le flow | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Validée | vibeflow-api/tests/api/main.rs::schedule_runs_when_due | CA-27-1..8 ; T-27-01..09 |
| F-27-03 | Basculer le switch | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Validée | vibeflow-api/tests/api/main.rs::schedule_runs_when_due | CA-27-1..8 ; T-27-01..09 |
| F-27-04 | Retirer le nœud Start planifié ou changer de type | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Implémentée | — | CA-27-1..8 ; T-27-01..09 |
| F-27-05 | Supprimer le flow | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Implémentée | — | CA-27-1..8 ; T-27-01..09 |
| F-27-06 | « Generate Secret » (webhook) | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Validée | vibeflow-api/tests/api/main.rs::webhook_validates_and_runs | CA-27-1..8 ; T-27-01..09 |
| F-27-07 | « Clear » | `FONCTIONNALITES/27_DECLENCHEURS_SCHEDULE_WEBHOOK.md` | vibeflow-engine::agentflow ; vibeflow-queue (planificateur) ; vibeflow-api::webhook | P1 | Implémentée | — | CA-27-1..8 ; T-27-01..09 |

### 28 — Pages d'authentification, configuration initiale et pages d'erreur

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-28-01 | Résolution de l'entrée | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-28-1..5 ; T-28-01..04 |
| F-28-02 | Configuration initiale | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-28-1..5 ; T-28-01..04 |
| F-28-03 | Connexion | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-28-1..5 ; T-28-01..04 |
| F-28-04 | Fournisseurs SSO disponibles | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider · docs/TESTING.md (navigateur) | CA-28-1..5 ; T-28-01..04 |
| F-28-05 | Connexion SSO | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/connections::sign_in_with_an_identity_provider · docs/TESTING.md (navigateur) | CA-28-1..5 ; T-28-01..04 |
| F-28-06 | Renvoyer la vérification | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address | CA-28-1..5 ; T-28-01..04 |
| F-28-07 | Vérifier l'e-mail | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address | CA-28-1..5 ; T-28-01..04 |
| F-28-08 | Confirmer le changement d'e-mail | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address · docs/TESTING.md (navigateur) | CA-28-1..5 ; T-28-01..04 |
| F-28-09 | Mot de passe oublié | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address · docs/TESTING.md (navigateur) | CA-28-1..5 ; T-28-01..04 |
| F-28-10 | Réinitialiser | `FONCTIONNALITES/28_AUTHENTIFICATION_PAGES.md` | vibeflow-ui::features::auth ; vibeflow-auth::account | P0 | Validée | vibeflow-api/tests/api/accounts::forgotten_password_verification_and_change_of_address | CA-28-1..5 ; T-28-01..04 |

### 29 — Rubrique « ChatBot » (VibeFlow, nouvelle)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-29-01 | **+ New Session** | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | docs/TESTING.md (navigateur) | CA-29-1..10 ; T-29-01..10 |
| F-29-02 | Ouvrir une session | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | docs/TESTING.md (navigateur) | CA-29-1..10 ; T-29-01..10 |
| F-29-03 | Renommer, supprimer, déplacer vers un Workspace, retirer d'un Workspa… | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Implémentée | — | CA-29-1..10 ; T-29-01..10 |
| F-29-04 | Rechercher | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Implémentée | — | CA-29-1..10 ; T-29-01..10 |
| F-29-05 | Choisir le workflow | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | docs/TESTING.md (navigateur) | CA-29-1..10 ; T-29-01..10 |
| F-29-06 | **Send** (`Enter`) | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/main.rs::chatbot_conversation_retry_and_cancel | CA-29-1..10 ; T-29-01..10 |
| F-29-07 | **Attachments** | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/runs::the_chatbot_accepts_images | CA-29-1..10 ; T-29-01..10 |
| F-29-08 | **Recorder** | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/stt::each_provider_is_spoken_to_in_its_format | CA-29-1..10 ; T-29-01..10 |
| F-29-09 | **Copy** (réponse) | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Implémentée | — | CA-29-1..10 ; T-29-01..10 |
| F-29-10 | **Retry** (message utilisateur) | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/main.rs::chatbot_conversation_retry_and_cancel | CA-29-1..10 ; T-29-01..10 |
| F-29-11 | **Retry as New Branch** | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/main.rs::chatbot_retry_as_a_new_branch | CA-29-1..10 ; T-29-01..10 |
| F-29-12 | **Stop** | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Validée | vibeflow-api/tests/api/main.rs::chatbot_conversation_retry_and_cancel | CA-29-1..10 ; T-29-01..10 |
| F-29-13 | Approve / Reject | `FONCTIONNALITES/29_CHATBOT.md` | vibeflow-ui::features::chatbot ; vibeflow-chatbot ; vibeflow-stt ; vibeflow-api::chatbot | P0 | Implémentée | — | CA-29-1..10 ; T-29-01..10 |

### 30 — Gestionnaire de skills (onglet « Skills » de Tools, section « Skills » du nœud Agent) — VibeFlow

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-30-01 | Lister | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |
| F-30-02 | Activer / désactiver | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |
| F-30-03 | Supprimer | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |
| F-30-04 | Importer | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Validée | vibeflow-api::skills::tests::* | CA-30-1..6 ; T-30-01..05 |
| F-30-05 | Exporter | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |
| F-30-06 | Restaurer les natifs | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |
| F-30-07 | Choisir des skills dans le nœud Agent | `FONCTIONNALITES/30_SKILLS.md` | vibeflow-ui::features::tools::skills ; vibeflow-skills | P1 | Implémentée | — | CA-30-1..6 ; T-30-01..05 |

### 31 — Rubrique « Notes » (VibeFlow, nouvelle)

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| F-31-01 | + Note / + Folder | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Validée | docs/TESTING.md (navigateur) | CA-31-1..6 ; T-31-01..05 |
| F-31-02 | Renommer (F2, double-clic, menu) | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Implémentée | — | CA-31-1..6 ; T-31-01..05 |
| F-31-03 | Supprimer | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Validée | vibeflow-api/tests/api/main.rs::notes_conflict_and_trash | CA-31-1..6 ; T-31-01..05 |
| F-31-04 | Glisser-déposer | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Implémentée | — | CA-31-1..6 ; T-31-01..05 |
| F-31-05 | Ouvrir | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Validée | docs/TESTING.md (navigateur) | CA-31-1..6 ; T-31-01..05 |
| F-31-06 | Épingler | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Implémentée | — | CA-31-1..6 ; T-31-01..05 |
| F-31-07 | Éditer | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Validée | vibeflow-api/tests/api/main.rs::notes_conflict_and_trash | CA-31-1..6 ; T-31-01..05 |
| F-31-08 | Rechercher | `FONCTIONNALITES/31_NOTES.md` | vibeflow-ui::features::notes ; vibeflow-notes | P1 | Validée | vibeflow-api::notes::tests::search_in_names_and_content | CA-31-1..6 ; T-31-01..05 |

### Mécanismes transverses

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| X-CA-API-1 | Les 244 endpoints du §8 existent avec la même méthode, le même chemin et les mêmes permis… | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Validée | vibeflow-api/tests/api/contract::every_endpoint_of_the_original_is_known, every_endpoint_asks_for_its_permission (écarts : VF-ADR-53) | CA-API-1 |
| X-CA-API-2 | Une requête non whitelistée sans clé ni cookie reçoit `401 {"error":"Unauthorized Access"… | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-API-2 |
| X-CA-API-3 | Une clé API valide est refusée sur `/api/v1/workspace` (liste noire) | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Validée | vibeflow-api/tests/api/accounts::an_api_key_never_reaches_the_administration | CA-API-3 |
| X-CA-API-4 | `/API/V1/chatflows` (casse différente) → 401 | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Implémentée | — | CA-API-4 |
| X-CA-API-5 | Erreur métier → corps `{statusCode, success:false, message, stack:{}}` | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Validée | vibeflow-api/tests/api/main.rs::agentflow_crud_and_prediction | CA-API-5 |
| X-CA-API-6 | Jeton expiré → `{message:'Token Expired', retry:true}` puis le refresh transparent foncti… | `ARCHITECTURE_TECHNIQUE/API_REST.md` | vibeflow-api | P0 | Implémentée | — | CA-API-6 |
| X-CA-AUTH-1 | Base OSS vide : `POST /auth/resolve` → `{redirectUrl:'/organization-setup'}` ; après insc… | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-AUTH-1 |
| X-CA-AUTH-2 | Login correct : cookies `token` et `refreshToken` httpOnly, corps sans `credential` | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-api/tests/api/main.rs::account_session_and_gateway | CA-AUTH-2 |
| X-CA-AUTH-3 | Mauvais mot de passe : 401 et LoginActivity `-2` | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | docs/TESTING.md (navigateur) | CA-AUTH-3 |
| X-CA-AUTH-4 | Jeton expiré : `{message:'Token Expired', retry:true}` ; refresh valide : nouveau `token`… | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Implémentée | — | CA-AUTH-4 |
| X-CA-AUTH-5 | Suppression de la session côté serveur : le JWT encore valide est refusé | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Implémentée | — | CA-AUTH-5 |
| X-CA-AUTH-6 | Membre sans `chatflows:delete` : DELETE `/chatflows/:id` → 403 ; owner : OK | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-api/tests/api/accounts::a_member_only_does_what_the_role_allows | CA-AUTH-6 |
| X-CA-AUTH-7 | OSS : `/api/v1/datasets` → 403 (feature) | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-api/tests/api/accounts::areas_outside_this_edition_are_closed | CA-AUTH-7 |
| X-CA-AUTH-8 | Mot de passe `abc` refusé avec la liste des règles manquantes | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-auth::tests::password_policy | CA-AUTH-8 |
| X-CA-AUTH-9 | Hachages bcrypt et scrypt d'une base Flowise existante validés par l'implémentation Rust | `ARCHITECTURE_TECHNIQUE/AUTHENTIFICATION_AUTORISATION.md` | vibeflow-auth | P0 | Validée | vibeflow-crypto::tests::hashes_of_the_original_libraries · vibeflow-api/tests/api/accounts::accounts_and_keys_of_an_original_database (hachages faits par bcryptjs 2.4.3 et Node, base synthétique) | CA-AUTH-9 |
| X-CA-RL-1 | 6ᵉ requête en 60 s sur un chatflow limité à 5/60 → 429 avec `limitMsg` | `ARCHITECTURE_TECHNIQUE/CACHE_QUOTAS_RATE_LIMIT.md` | vibeflow-cache | P2 | Validée | vibeflow-api/tests/api/messages::calls_over_the_limit_are_refused · docs/TESTING.md (navigateur) | CA-RL-1 |
| X-CA-RL-2 | Désactiver le limiteur → requêtes acceptées immédiatement sans redémarrage | `ARCHITECTURE_TECHNIQUE/CACHE_QUOTAS_RATE_LIMIT.md` | vibeflow-cache | P2 | Validée | vibeflow-api/tests/api/messages::calls_over_the_limit_are_refused | CA-RL-2 |
| X-CA-RL-3 | Mode queue, 2 replicas : la limite est globale (compteur Redis partagé) | `ARCHITECTURE_TECHNIQUE/CACHE_QUOTAS_RATE_LIMIT.md` | vibeflow-cache | P2 | Validée | vibeflow-api/tests/api/queue::limits_are_counted_once_for_all_the_servers | CA-RL-3 |
| X-CA-QU-1 | OSS : aucune erreur 402 quel que soit le volume | `ARCHITECTURE_TECHNIQUE/CACHE_QUOTAS_RATE_LIMIT.md` | vibeflow-cache | P2 | Implémentée | — | CA-QU-1 |
| X-CA-QU-2 | Cloud : compteur prédictions remis à zéro au changement de mois | `ARCHITECTURE_TECHNIQUE/CACHE_QUOTAS_RATE_LIMIT.md` | vibeflow-cache | P2 | Non commencée | — | CA-QU-2 |
| X-CA-SEC-1 | Un `encryptedData` produit par Flowise 3.1.4 est déchiffré à l'identique par Rust, et inv… | `ARCHITECTURE_TECHNIQUE/CHIFFREMENT_SECRETS.md` | vibeflow-crypto | P2 | Partiellement implémentée | — | format et vecteur OpenSSL testés ; aucune base d'origine disponible |
| X-CA-SEC-2 | `GET /credentials/:id` ne renvoie jamais un champ `password` en clair | `ARCHITECTURE_TECHNIQUE/CHIFFREMENT_SECRETS.md` | vibeflow-crypto | P2 | Validée | vibeflow-api/tests/api/main.rs::credentials_are_never_returned_in_clear | CA-SEC-2 |
| X-CA-SEC-3 | Une mise à jour d'un seul champ conserve les autres valeurs chiffrées | `ARCHITECTURE_TECHNIQUE/CHIFFREMENT_SECRETS.md` | vibeflow-crypto | P2 | Validée | vibeflow-api/tests/api/main.rs::credentials_are_never_returned_in_clear | CA-SEC-3 |
| X-CA-SEC-4 | Une valeur faible connue en env (`popcorn`, `flowise`, `AABBCCDD…`) est ignorée au profit… | `ARCHITECTURE_TECHNIQUE/CHIFFREMENT_SECRETS.md` | vibeflow-crypto | P2 | Implémentée | — | CA-SEC-4 |
| X-CA-SEC-5 | Premier démarrage sans clé : `~/.flowise/encryption.key` est créé ; au redémarrage la mêm… | `ARCHITECTURE_TECHNIQUE/CHIFFREMENT_SECRETS.md` | vibeflow-crypto | P2 | Validée | vibeflow-crypto::tests::key_files_are_persistent | CA-SEC-5 |
| X-CA-CLI-1 | `flowise start --PORT=4000` écoute sur 4000 même si `.env` contient `PORT=3000` | `ARCHITECTURE_TECHNIQUE/CLI_COMMANDES.md` | vibeflow-cli | P2 | Partiellement implémentée | — | `vibeflow start --port` |
| X-CA-CLI-2 | SIGTERM : arrêt propre < 30 s, code 0 ; blocage simulé : sortie forcée code 1 à 30 s | `ARCHITECTURE_TECHNIQUE/CLI_COMMANDES.md` | vibeflow-cli | P2 | Partiellement implémentée | — | arrêt propre en 5 s |
| X-CA-CLI-3 | `flowise user` liste les e-mails ; `--email x --password faible` échoue sur la politique … | `ARCHITECTURE_TECHNIQUE/CLI_COMMANDES.md` | vibeflow-cli | P2 | Non commencée | — | CA-CLI-3 |
| X-CA-CLI-4 | Une exception non capturée dans un nœud n'arrête pas le serveur | `ARCHITECTURE_TECHNIQUE/CLI_COMMANDES.md` | vibeflow-cli | P2 | Non commencée | — | CA-CLI-4 |
| X-CA-CFG-1 | Chaque variable listée au §2 est acceptée en env et en flag, avec le même défaut | `ARCHITECTURE_TECHNIQUE/CONFIGURATION_ENV.md` | vibeflow-config | P2 | Partiellement implémentée | — | variables des fonctions livrées |
| X-CA-CFG-2 | Les alias du §3 sont pris en compte | `ARCHITECTURE_TECHNIQUE/CONFIGURATION_ENV.md` | vibeflow-config | P2 | Validée | vibeflow-config::tests::aliases_and_cors | CA-CFG-2 |
| X-CA-CFG-3 | Un secret n'apparaît jamais dans un log, même en `LOG_LEVEL=debug` | `ARCHITECTURE_TECHNIQUE/CONFIGURATION_ENV.md` | vibeflow-config | P2 | Implémentée | — | CA-CFG-3 |
| X-CA-CFG-4 | Une configuration invalide fait échouer le démarrage avec un message nommant la variable | `ARCHITECTURE_TECHNIQUE/CONFIGURATION_ENV.md` | vibeflow-config | P2 | Validée | vibeflow-config::tests::invalid_values_name_the_variable | CA-CFG-4 |
| X-CA-Q-1 | `MODE=queue` : une prédiction non streamée renvoie le même JSON qu'en mode main | `ARCHITECTURE_TECHNIQUE/FILES_QUEUE_WORKERS.md` | vibeflow-queue | P2 | Validée | vibeflow-api/tests/api/queue::same_answers_as_a_single_process | CA-Q-1 |
| X-CA-Q-2 | Arrêt d'un worker pendant un job : job marqué échoué, l'API renvoie 500 avec message | `ARCHITECTURE_TECHNIQUE/FILES_QUEUE_WORKERS.md` | vibeflow-queue | P2 | Validée | vibeflow-queue::tests::a_worker_that_disappears · docs/TESTING.md (plusieurs processus) | CA-Q-2 |
| X-CA-Q-3 | `REMOVE_ON_COUNT=10` : au plus 10 jobs terminés conservés | `ARCHITECTURE_TECHNIQUE/FILES_QUEUE_WORKERS.md` | vibeflow-queue | P2 | Validée | vibeflow-queue::tests::finished_jobs_are_limited | CA-Q-3 |
| X-CA-Q-4 | Abort reçu par le worker qui exécute le job (et ignoré par les autres) | `ARCHITECTURE_TECHNIQUE/FILES_QUEUE_WORKERS.md` | vibeflow-queue | P2 | Validée | vibeflow-queue::tests::cancelled_before_and_during · vibeflow-api/tests/api/queue::a_run_is_stopped_from_another_server | CA-Q-4 |
| X-CA-Q-5 | Upsert document store exécuté par la file `upsertion` | `ARCHITECTURE_TECHNIQUE/FILES_QUEUE_WORKERS.md` | vibeflow-queue | P2 | Validée | vibeflow-api/tests/api/queue::documents_are_processed_by_a_worker | CA-Q-5 |
| X-ERR-01 | Route inconnue d'un service → JSON `{statusCode, success:false, message}` | `ARCHITECTURE_TECHNIQUE/GESTION_ERREURS.md` | vibeflow-api (AppError) | P2 | Implémentée | — | ERR-01 |
| X-ERR-02 | `NODE_ENV=production` → `stack` vide (`{}`) | `ARCHITECTURE_TECHNIQUE/GESTION_ERREURS.md` | vibeflow-api (AppError) | P2 | Implémentée | — | ERR-02 |
| X-ERR-03 | Prédiction en streaming qui échoue → événement `error` puis fin du flux, aucune réponse J… | `ARCHITECTURE_TECHNIQUE/GESTION_ERREURS.md` | vibeflow-api (AppError) | P2 | Implémentée | — | ERR-03 |
| X-ERR-04 | Panique dans un gestionnaire → 500, le serveur continue de répondre | `ARCHITECTURE_TECHNIQUE/GESTION_ERREURS.md` | vibeflow-api (AppError) | P2 | Implémentée | — | ERR-04 |
| X-CA-LOG-1 | Un POST `/api/v1/chatflows` crée une ligne `⬆️ POST /api/v1/chatflows` dans `server.log.<… | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Partiellement implémentée | — | fichier journalier, autre format |
| X-CA-LOG-2 | En debug, un body `{password:"x"}` est journalisé `********` | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Non commencée | — | CA-LOG-2 |
| X-CA-LOG-3 | `GET /api/v1/logs` sur 3 h renvoie les lignes des 3 fichiers horaires | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Non commencée | — | CA-LOG-3 |
| X-CA-MET-1 | `GET /api/v1/metrics` expose les 10 compteurs, `http_requests_total` s'incrémente | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Validée | vibeflow-api/tests/api/observe::metrics_count_the_requests_and_the_runs | CA-MET-1 |
| X-CA-MET-2 | Une prédiction en échec incrémente `*_prediction_* {status="failure"}` | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Validée | vibeflow-api/tests/api/observe::metrics_count_the_requests_and_the_runs | CA-MET-2 |
| X-CA-TEL-1 | Sans `POSTHOG_PUBLIC_API_KEY`, aucun appel réseau sortant de télémétrie | `ARCHITECTURE_TECHNIQUE/JOURNALISATION_METRIQUES_TELEMETRIE.md` | vibeflow-telemetry | P2 | Implémentée | — | CA-TEL-1 |
| X-CA-CF-1 | Un flux `ChatOpenAI → ConversationChain` + `BufferMemory` répond, persiste 2 `ChatMessage… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-1 |
| X-CA-CF-2 | Un flux sans nœud terminal valide renvoie 500 « Ending node must be either a Chain or Age… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-2 |
| X-CA-CF-3 | `overrideConfig` est ignoré tant que `apiConfig.overrideConfig.status` ≠ `true` ; une foi… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Validée | vibeflow-api::predict::tests::override_is_denied_by_default_and_filtered | CA-CF-3 |
| X-CA-CF-4 | `{{$vars.X}}` résout une variable `runtime` depuis l'environnement et une `static` depuis… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Implémentée | — | CA-CF-4 |
| X-CA-CF-5 | Un `If/Else` exclut toute la branche non retenue (y compris les nœuds connectés en aval). | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-5 |
| X-CA-CF-6 | Le streaming n'est accepté que si toutes les conditions du §3.12 sont réunies ; sinon la … | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-6 |
| X-CA-CF-7 | Un upload audio est transcrit et remplace la question. | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-7 |
| X-CA-CF-8 | Un upload `file:full` est préfixé `<doc name='…'>…</doc>` à la question. | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Validée | vibeflow-api/tests/api/runs::documents_are_read_and_stay_known · runs::workbooks_and_presentations_in_a_chat | CA-CF-8 |
| X-CA-CF-9 | Un cycle dans le graphe ne boucle pas plus de 3 fois. | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_CHATFLOW.md` | vibeflow-engine (parties partagées) | P2 | Non commencée | — | CA-CF-9 |
| X-CA-AF-1 | Un flux Start(chat) → LLM répond en streaming, crée une `Execution` `FINISHED` et deux `C… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::start_llm_streams_and_finishes | CA-AF-1 |
| X-CA-AF-2 | Condition à 2 branches : seule la branche remplie s'exécute ; si aucune n'est remplie, la… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::condition_else_branch_runs | CA-AF-2 |
| X-CA-AF-3 | Jointure : un nœud ayant deux prédécesseurs non conditionnels attend les deux ; avec deux… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::join_waits_for_both_branches | CA-AF-3 |
| X-CA-AF-4 | Loop : `maxLoopCount = 3` → 3 passages maximum puis `fallbackMessage`. | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::loop_stops_at_max_count | CA-AF-4 |
| X-CA-AF-5 | Human Input : la première requête renvoie `action` et une exécution `STOPPED` ; une secon… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::human_input_stops_then_resumes | CA-AF-5 |
| X-CA-AF-6 | Iteration sur `["a","b","c"]` : 3 exécutions enfants, `output.iterationResults.length == … | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::iteration_runs_children_per_item | CA-AF-6 |
| X-CA-AF-7 | `startPersistState` : l'état d'une exécution est relu à l'exécution suivante de la même s… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::persistent_state_is_reused | CA-AF-7 |
| X-CA-AF-8 | Appel de prédiction sur un flux `webhookTrigger` → 400 avec le message indiquant d'utilis… | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::webhook_flow_refuses_prediction | CA-AF-8 |
| X-CA-AF-9 | Abort pendant l'exécution → état `TERMINATED`, message « Flow execution was cancelled ». | `ARCHITECTURE_TECHNIQUE/MOTEUR_EXECUTION_AGENTFLOW_V2.md` | vibeflow-engine::agentflow | P2 | Validée | vibeflow-engine::tests::abort_terminates | CA-AF-9 |
| X-CA-MA-1 | Supervisor + 2 Workers : routage visible dans `agentReasoning` et `nextAgent`, arrêt sur … | `ARCHITECTURE_TECHNIQUE/MOTEUR_MULTIAGENTS_SEQUENTIAL.md` | — | — | Hors périmètre | — | CA-MA-1 |
| X-CA-MA-2 | Recursion Limit = 3 avec une boucle → erreur de limite de récursion propagée | `ARCHITECTURE_TECHNIQUE/MOTEUR_MULTIAGENTS_SEQUENTIAL.md` | — | — | Hors périmètre | — | CA-MA-2 |
| X-CA-SEQ-1 | Graphe sans End ni Loop → « Graph should have at least one End/Loop node » | `ARCHITECTURE_TECHNIQUE/MOTEUR_MULTIAGENTS_SEQUENTIAL.md` | — | — | Hors périmètre | — | CA-SEQ-1 |
| X-CA-SEQ-2 | Agent avec interruption : message « Do you want to proceed? » + action ; Approve reprend … | `ARCHITECTURE_TECHNIQUE/MOTEUR_MULTIAGENTS_SEQUENTIAL.md` | — | — | Hors périmètre | — | CA-SEQ-2 |
| X-CA-SEQ-3 | Condition à deux sorties : la branche choisie dépend de la fonction de condition | `ARCHITECTURE_TECHNIQUE/MOTEUR_MULTIAGENTS_SEQUENTIAL.md` | — | — | Hors périmètre | — | CA-SEQ-3 |
| X-CA-DB-1 | Démarrage sur une base SQLite Flowise 3.1.4 existante : aucune migration destructive, tou… | `ARCHITECTURE_TECHNIQUE/PERSISTANCE_BASE_DONNEES.md` | vibeflow-db | P0 | Validée | vibeflow-db::tests::takeover_of_an_original_database (base synthétique, rejouée depuis les migrations de l'original) | CA-DB-1 |
| X-CA-DB-2 | Démarrage sur base vide pour chacun des 4 moteurs : schéma identique (noms de tables et c… | `ARCHITECTURE_TECHNIQUE/PERSISTANCE_BASE_DONNEES.md` | vibeflow-db | P0 | Validée | vibeflow-db::server_tests::the_schema_is_the_same_everywhere (SQLite, PostgreSQL 17.9, MySQL 8.4.4, MariaDB 11.4.5) | CA-DB-2 |
| X-CA-DB-3 | Suppression d'un chatflow : chat_message, chat_message_feedback, upsert_history, planific… | `ARCHITECTURE_TECHNIQUE/PERSISTANCE_BASE_DONNEES.md` | vibeflow-db | P0 | Implémentée | — | CA-DB-3 |
| X-CA-DB-4 | `DATABASE_SSL_KEY_BASE64` fourni : connexion TLS avec la CA fournie ; `rejectUnauthorized… | `ARCHITECTURE_TECHNIQUE/PERSISTANCE_BASE_DONNEES.md` | vibeflow-db | P0 | Validée | vibeflow-db::server_tests::encrypted_connections (PostgreSQL 17.9, MySQL 8.4.4, MariaDB 11.4.5) | CA-DB-4 |
| X-CA-DB-5 | Une migration en échec annule seulement cette migration (`transaction: each`) et arrête l… | `ARCHITECTURE_TECHNIQUE/PERSISTANCE_BASE_DONNEES.md` | vibeflow-db | P0 | Validée | vibeflow-db::tests::a_failed_migration_undoes_itself_only | CA-DB-5 |
| X-EXT-01 | `DISABLED_NODES=openAI` → nœud absent de `GET /nodes` et refusé à l'exécution | `ARCHITECTURE_TECHNIQUE/PLUGINS_EXTENSIBILITE.md` | vibeflow-node-api | P2 | Non commencée | — | EXT-01 |
| X-EXT-02 | Nœud communautaire masqué sans `SHOW_COMMUNITY_NODES` | `ARCHITECTURE_TECHNIQUE/PLUGINS_EXTENSIBILITE.md` | vibeflow-node-api | P2 | Non commencée | — | EXT-02 |
| X-EXT-03 | `GET /nodes` du serveur Rust : mêmes `name`, `version`, `inputs` que l'original pour tous… | `ARCHITECTURE_TECHNIQUE/PLUGINS_EXTENSIBILITE.md` | vibeflow-node-api | P2 | Partiellement implémentée | — | nœuds du périmètre Agentflows V2 (VF-ADR-51) |
| X-EXT-04 | (phase 14) Plugin WASM d'exemple chargé depuis `PLUGINS_PATH`, exécuté sans accès réseau … | `ARCHITECTURE_TECHNIQUE/PLUGINS_EXTENSIBILITE.md` | vibeflow-node-api | P2 | Non commencée | — | EXT-04 |
| X-SEC-01 | Nœud HTTP vers `http://169.254.169.254/` → refusé ; vers un domaine qui se résout en `127… | `ARCHITECTURE_TECHNIQUE/SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox ; vibeflow-auth | P2 | Non commencée | — | SEC-01 |
| X-SEC-02 | Custom Function qui lit `process.env` ou ouvre un fichier → refusé | `ARCHITECTURE_TECHNIQUE/SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox ; vibeflow-auth | P2 | Implémentée | — | SEC-02 |
| X-SEC-03 | Route non publique sans session ni clé → 401 ; avec une clé d'un autre workspace → 404 ou… | `ARCHITECTURE_TECHNIQUE/SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox ; vibeflow-auth | P2 | Implémentée | — | SEC-03 |
| X-SEC-04 | `IFRAME_ORIGINS` non défini → `frame-ancestors 'self'` | `ARCHITECTURE_TECHNIQUE/SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox ; vibeflow-auth | P2 | Implémentée | — | SEC-04 |
| X-SEC-05 | Fuzzing des DTO (`cargo fuzz`) sur l'import et la prédiction | `ARCHITECTURE_TECHNIQUE/SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox ; vibeflow-auth | P2 | Non commencée | — | SEC-05 |
| X-CA-ST-1 | Un fichier uploadé dans le chat est lisible via `get-upload-file` et supprimé avec la con… | `ARCHITECTURE_TECHNIQUE/STOCKAGE_FICHIERS.md` | vibeflow-storage | P2 | Validée | vibeflow-api/tests/api/runs::uploaded_files_follow_the_conversation | CA-ST-1 |
| X-CA-ST-2 | Les 4 backends passent la même suite de tests d'intégration (MinIO, fake-gcs-server, Azur… | `ARCHITECTURE_TECHNIQUE/STOCKAGE_FICHIERS.md` | vibeflow-storage | P2 | Non commencée | — | CA-ST-2 |
| X-CA-ST-3 | Tous les vecteurs d'attaque §4 sont rejetés (`../`, `%2e%2e/`, `C:\`, `\\srv\`, `\0`) | `ARCHITECTURE_TECHNIQUE/STOCKAGE_FICHIERS.md` | vibeflow-storage | P2 | Implémentée | — | CA-ST-3 |
| X-CA-ST-4 | Un fichier legacy `<chatflowId>/<chatId>/x` est migré vers `<orgId>/<chatflowId>/<chatId>… | `ARCHITECTURE_TECHNIQUE/STOCKAGE_FICHIERS.md` | vibeflow-storage | P2 | Non commencée | — | CA-ST-4 |
| X-T-SSE-01 | POST streaming sur chatflow LLMChain | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Non commencée | — | T-SSE-01 |
| X-T-SSE-02 | Client fermé en cours | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Non commencée | — | T-SSE-02 |
| X-T-SSE-03 | Flux inactif 65 s | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Non commencée | — | T-SSE-03 |
| X-T-SSE-04 | Erreur clé API OpenAI 401 | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Non commencée | — | T-SSE-04 |
| X-T-SSE-05 | Mode queue, 2 replicas API | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Validée | vibeflow-queue::tests::jobs_events_and_errors · vibeflow-api/tests/api/queue::every_token_arrives_while_the_run_goes_on | T-SSE-05 |
| X-T-SSE-06 | Abort pendant génération | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P2 | Implémentée | — | T-SSE-06 |
| X-CA-SSE-1 | un client SDK existant (Flowise embed) affiche la réponse streamée d'un serveur Rust sans… | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P0 | Validée | docs/TESTING.md (flowise-embed 3.1.6 non modifié) · vibeflow-api/tests/api/runs::a_standard_client_reads_the_stream | CA-SSE-1 |
| X-CA-SSE-2 | les 26 événements du §3 sont émis avec le même nom et la même forme JSON. | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P0 | Validée | vibeflow-api/tests/api/events::every_event_has_the_shape_of_the_original (22 événements ; les 4 autres viennent des moteurs V1 retirés, VF-ADR-53) | CA-SSE-2 |
| X-CA-SSE-3 | en mode queue, un token produit par un worker arrive au client en < 100 ms (p95, réseau l… | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P0 | Validée | vibeflow-queue::tests::events_arrive_in_less_than_a_tenth_of_a_second · docs/TESTING.md (plusieurs processus) | CA-SSE-3 |
| X-CA-SSE-4 | un abort interrompt l'appel LLM en cours et émet `abort`. | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P0 | Implémentée | — | CA-SSE-4 |
| X-CA-SSE-5 | un écouteur webhook reçoit `listenerReady`, puis tous les événements de l'exécution obser… | `ARCHITECTURE_TECHNIQUE/STREAMING_SSE_EVENEMENTS.md` | vibeflow-api::sse ; vibeflow-api-client::sse | P0 | Validée | vibeflow-api/tests/api/runs::webhook_executions_are_observed_live · docs/TESTING.md (navigateur) | CA-SSE-5 |
| X-CA-NODE-1 | `GET /api/v1/nodes` renvoie un JSON dont les clés et valeurs de chaque descripteur sont i… | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Partiellement implémentée | — | nœuds du périmètre Agentflows V2 (VF-ADR-51) |
| X-CA-NODE-2 | Un flow exporté de Flowise 3.1.4 s'importe ; tous les handles et arêtes sont valides | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Partiellement implémentée | — | flows AgentflowV2 ; les modèles et outils hors catalogue échouent à l'exécution |
| X-CA-NODE-3 | `showHideInputs` Rust/WASM donne les mêmes `display` que la version JS sur un corpus de 5… | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Partiellement implémentée | — | règles testées sur des cas choisis, pas sur le corpus complet |
| X-CA-NODE-4 | `DISABLED_NODES=chatOpenAI` retire le nœud de la palette et de `/nodes` | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Non commencée | — | CA-NODE-4 |
| X-CA-NODE-5 | Un nœud de version supérieure déclenche l'alerte « outdated » ; « Sync » conserve credent… | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Implémentée | — | CA-NODE-5 |
| X-CA-NODE-6 | Une exception d'un `loadMethod` renvoie `[]` (et non un 500) | `ARCHITECTURE_TECHNIQUE/SYSTEME_NOEUDS_COMPOSANTS.md` | vibeflow-node-api ; vibeflow-nodes-* | P2 | Implémentée | — | CA-NODE-6 |
| X-CA-CC-1 | Ctrl+F sur une page de liste donne le focus à la recherche (pas la recherche du navigateu… | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Non commencée | — | CA-CC-1 |
| X-CA-CC-2 | `ItemCard` avec 5 nœuds : 3 vignettes et « + 2 More » | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Implémentée | — | CA-CC-2 |
| X-CA-CC-3 | Un `PermissionButton` sans permission n'est pas présent dans le DOM | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Non commencée | — | CA-CC-3 |
| X-CA-CC-4 | Pagination : changer la limite à 24 envoie `limit=24` et revient en page 1 ; libellé `24 … | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Non commencée | — | CA-CC-4 |
| X-CA-CC-5 | `confirm()` : Échap équivaut à Cancel | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Implémentée | — | CA-CC-5 |
| X-CA-CC-6 | Export d'un flow : fichier `<nom> Chatflow.json` sans aucun champ `password` ni credential | `COMPOSANTS_UI/COMPOSANTS_COMMUNS.md` | vibeflow-ui-kit | P2 | Implémentée | — | CA-CC-6 |
| X-CA-IN-1 | Chaque type du §4 est rendu avec le bon composant, et la valeur sérialisée dans `flowData… | `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-ui::components::inputs | P2 | Implémentée | — | CA-IN-1 |
| X-CA-IN-2 | Taper `{{` dans un champ `acceptVariable` V2 ouvre la liste du §5, filtrée par saisie | `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-ui::components::inputs | P2 | Validée | docs/TESTING.md (navigateur) | CA-IN-2 |
| X-CA-IN-3 | `asyncOptions` d'un nœud avec credential : la requête contient `credential` = id sélectio… | `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-ui::components::inputs | P2 | Implémentée | — | CA-IN-3 |
| X-CA-IN-4 | « - Create New - » sur une credential ouvre le dialogue de création ; à l'enregistrement … | `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-ui::components::inputs | P2 | Implémentée | — | CA-IN-4 |
| X-CA-IN-5 | Un paramètre `hide` devient invisible dès que la condition est vraie, et sa valeur est co… | `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-ui::components::inputs | P2 | Implémentée | — | CA-IN-5 |
| X-CA-DS-1 | Capture comparée (Flowise vs Rust) de la liste Chatflows en clair et en sombre : écart de… | `COMPOSANTS_UI/DESIGN_SYSTEME.md` | vibeflow-ui-kit (design_tokens) | P1 | Partiellement implémentée | — | identité visuelle propre, pas de comparaison au pixel |
| X-CA-DS-2 | La bascule du thème est persistée après rechargement | `COMPOSANTS_UI/DESIGN_SYSTEME.md` | vibeflow-ui-kit (design_tokens) | P1 | Implémentée | — | CA-DS-2 |
| X-CA-DS-3 | Hauteur de l'en-tête 80px, barre latérale 260px, contenu arrondi à 12px | `COMPOSANTS_UI/DESIGN_SYSTEME.md` | vibeflow-ui-kit (design_tokens) | P1 | Non commencée | — | CA-DS-3 |
| X-CA-DS-4 | Les 20 icônes du menu correspondent aux glyphes Tabler listés | `COMPOSANTS_UI/DESIGN_SYSTEME.md` | vibeflow-ui-kit (design_tokens) | P1 | Partiellement implémentée | — | icônes génériques (VF-ADR-07) |
| X-CA-STORE-1 | Rechargement après login : l'utilisateur, les permissions et les features sont restaurés … | `COMPOSANTS_UI/ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P2 | Non commencée | — | CA-STORE-1 |
| X-CA-STORE-2 | Logout : les clés localStorage du §3 (auth) sont supprimées | `COMPOSANTS_UI/ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P2 | Non commencée | — | CA-STORE-2 |
| X-CA-STORE-3 | `confirm()` renvoie `false` sur Cancel et `true` sur Confirm ; une seconde confirmation o… | `COMPOSANTS_UI/ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P2 | Implémentée | — | CA-STORE-3 |
| X-CA-STORE-4 | Suppression d'un nœud Iteration V2 : ses nœuds enfants et leurs arêtes sont supprimés | `COMPOSANTS_UI/ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P2 | Validée | vibeflow-flow-model::agentflow::tests::remove_iteration_children | CA-STORE-4 |
| X-CA-STORE-5 | Dupliquer un nœud `chatOpenAI_0` produit `chatOpenAI_1`, décalé de largeur + 50 px | `COMPOSANTS_UI/ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P2 | Implémentée | — | CA-STORE-5 |
| X-CA-NAV-1 | OSS : le menu affiche exactement les 10 entrées primaires ; Evaluations, Management et Ot… | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Partiellement implémentée | — | rubriques non livrées masquées |
| X-CA-NAV-2 | Enterprise : un membre sans `tools:view` ne voit pas Tools, et `/tools` → `/unauthorized` | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Non commencée | — | CA-NAV-2 |
| X-CA-NAV-3 | Non authentifié sur `/chatflows` → `/login` avec `state.path='/chatflows'` | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Validée | docs/TESTING.md (navigateur) | CA-NAV-3 |
| X-CA-NAV-4 | Largeur < 1200px : le tiroir est fermé au chargement ; un clic sur un élément le referme | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Non commencée | — | CA-NAV-4 |
| X-CA-NAV-5 | Réponse 429 avec `Retry-After: 30` → `/rate-limited` avec `retryAfter=30` | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Non commencée | — | CA-NAV-5 |
| X-CA-NAV-6 | Export avec toutes les cases cochées : le corps contient les 13 clés à `true` | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Partiellement implémentée | — | export du workspace |
| X-CA-NAV-7 | Le menu de profil masque Account Settings pour un utilisateur SSO | `COMPOSANTS_UI/NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P2 | Non commencée | — | CA-NAV-7 |
| X-CA-RAG-1 | Un PDF de 10 pages avec `pagesNumberMax = 3` donne 4 segments nommés selon §4.3 ; rejouer… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-rag::tests::segments_of_a_pdf | CA-RAG-1 |
| X-CA-RAG-2 | Les modes Summary et Extraction appellent le modèle choisi une fois par segment ; un modè… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search, interrupted_jobs_and_available_models | CA-RAG-2 |
| X-CA-RAG-3 | Le splitter d'un store VibeFlow est Markdown 4000/800 et non modifiable ; celui d'un stor… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search · docs/TESTING.md (navigateur) | CA-RAG-3 |
| X-CA-RAG-4 | Après « Upsert All Chunks », le vector store et le graphe contiennent les chunks de toute… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search | CA-RAG-4 |
| X-CA-RAG-5 | Une option de moteur de graphe injoignable est affichée « Unavailable » et ne peut pas êt… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::failures_are_shown ; vibeflow-kg::tests::an_engine_that_cannot_be_used_says_why · docs/TESTING.md (navigateur) | CA-RAG-5 |
| X-CA-RAG-6 | Une nouvelle version d'une source remplace sa contribution dans les deux index sans doubl… | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search · docs/TESTING.md (navigateur) | CA-RAG-6 |
| X-CA-RAG-7 | La suppression d'un store supprime vecteurs, graphe, index BM25 et fichiers de travail. | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search · docs/TESTING.md (navigateur) | CA-RAG-7 |
| X-CA-RAG-8 | La vue Graphe affiche au plus 300 nœuds au premier chargement, permet zoom, déplacement, … | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | docs/TESTING.md (navigateur) | CA-RAG-8 |
| X-CA-RAG-9 | Le Test RAG affiche chaque étape avec sa durée, les requêtes optimisée et originale, les … | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search · docs/TESTING.md (navigateur) | CA-RAG-9 |
| X-CA-RAG-10 | Avec le moteur de graphe arrêté, une recherche hybride renvoie des résultats sémantiques … | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::failures_are_shown | CA-RAG-10 |
| X-CA-RAG-11 | Cancel d'une tâche de construction en cours la fait passer `CANCELLING` puis `CANCELLED` … | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::jobs_are_paused_resumed_and_cancelled · docs/TESTING.md (navigateur) | CA-RAG-11 |
| X-CA-RAG-12 | Chaque résultat de recherche porte une provenance complète (§12). | `ARCHITECTURE_TECHNIQUE/RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` | vibeflow-rag ; vibeflow-kg ; vibeflow-graph-view | P2 | Validée | vibeflow-api/tests/api/hybrid::from_the_source_to_the_hybrid_search · docs/TESTING.md (navigateur) | CA-RAG-12 |
| X-CA-TOOL-1 | La liste Tools du nœud Agent ne contient aucun serveur MCP ; la section MCP Servers liste… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Implémentée | — | CA-TOOL-1 |
| X-CA-TOOL-2 | L'import de « Workplace Chat » place `slackMCP` dans `agentMcpServers` avec sa configurat… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-api/tests/api/mail::an_imported_agent_gets_its_mcp_servers_list | CA-TOOL-2 |
| X-CA-TOOL-3 | WRITE crée `a/b/c.txt` dans la racine ; WRITE vers `../x.txt` est refusé (« Path outside … | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-tools-native::tests::write_read_edit_delete, writes_stay_inside_the_workspace | CA-TOOL-3 |
| X-CA-TOOL-4 | EDIT `replace` d'un texte ambigu échoue sans modifier le fichier ; `rename` d'un dossier … | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-tools-native::tests::ambiguous_replace_is_refused | CA-TOOL-4 |
| X-CA-TOOL-5 | LS `-lh` et `-a`, GREP `-ri` et `ls | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-tools-native::tests::ls_and_grep | CA-TOOL-5 |
| X-CA-TOOL-6 | BASH exécute une commande dans le shell de l'hôte ; l'annulation de l'exécution tue le pr… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-tools-native::tests::bash_timeout_and_cancel | CA-TOOL-6 |
| X-CA-TOOL-7 | GIT `status`, `commit`, `log` réussissent ; `push`, `pull`, `merge`, `config` et `-c user… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Validée | vibeflow-tools-native::tests::git_allow_list | CA-TOOL-7 |
| X-CA-TOOL-8 | Serena, Playwright MCP et Chrome DevTools MCP s'affichent indisponibles sans leurs préreq… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Implémentée | — | CA-TOOL-8 |
| X-CA-TOOL-9 | Un outil personnalisé Rust compile, lit `$vars`, appelle une URL HTTP locale (`http://127… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Non commencée | — | CA-TOOL-9 |
| X-CA-TOOL-10 | Les 5 serveurs MCP réécrits en Rust exposent les mêmes noms d'outils et schémas que les p… | `ARCHITECTURE_TECHNIQUE/OUTILS_NATIFS_MCP_SKILLS.md` | vibeflow-tools-native ; vibeflow-mcp ; vibeflow-tool-runtime | P2 | Partiellement implémentée | — | Slack, Brave Search, PostgreSQL et Sequential Thinking (mail_tests, server_tests) ; noms et arguments comparés à la documentation des serveurs de référence, pas à leur `tools/list`. GitHub passe par son serveur hébergé, comme l'original (VF-ADR-43) |
| X-CA-PKG-1 | `cargo tauri build` produit un `.deb` et un `.AppImage` qui s'installent et s'ouvrent sur… | `ARCHITECTURE_TECHNIQUE/INSTALLATION_PAQUETS_DEPLOIEMENT.md` | vibeflow-desktop ; xtask dist | P1 | Partiellement implémentée | — | configuration et procédure écrites, jamais exécutées (TD-PKG-02) |
| X-CA-PKG-2 | Le `.dmg` universel s'installe et démarre sur macOS 13+ (Intel et Apple Silicon) ; signé … | `ARCHITECTURE_TECHNIQUE/INSTALLATION_PAQUETS_DEPLOIEMENT.md` | vibeflow-desktop ; xtask dist | P1 | Partiellement implémentée | — | configuration et procédure écrites, jamais exécutées (TD-PKG-02) |
| X-CA-PKG-3 | Le `.deb` serveur installe le service systemd, qui démarre au boot et conserve `/etc/vibe… | `ARCHITECTURE_TECHNIQUE/INSTALLATION_PAQUETS_DEPLOIEMENT.md` | vibeflow-desktop ; xtask dist | P1 | Partiellement implémentée | — | unité systemd écrite, jamais exécutée (TD-PKG-02) |
| X-CA-PKG-4 | La procédure VPS §6.2 suivie sur un serveur vierge donne une instance HTTPS fonctionnelle… | `ARCHITECTURE_TECHNIQUE/INSTALLATION_PAQUETS_DEPLOIEMENT.md` | vibeflow-desktop ; xtask dist | P1 | Partiellement implémentée | — | procédure écrite, jamais suivie (TD-PKG-02) |
| X-CA-PKG-5 | Le README du dépôt contient la présentation, l'installation, la construction des paquets … | `ARCHITECTURE_TECHNIQUE/INSTALLATION_PAQUETS_DEPLOIEMENT.md` | vibeflow-desktop ; xtask dist | P1 | Partiellement implémentée | — | README et docs/ |

### Capacités hors fiches

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| X-CAT-NODES | Catalogue des 310 nœuds (métadonnées, entrées, sorties, credentials) | `ARCHITECTURE_TECHNIQUE/CATALOGUE_NOEUDS.md, ANNEXES/noeuds.json` | vibeflow-nodes-* | P1 | Partiellement implémentée | — | 180 composants : 166 des 203 nœuds du périmètre Agentflows V2, 17 remplacés par une fonction de VibeFlow, 17 inaccessibles en V2, 3 services fermés (VF-ADR-51) |
| X-CAT-CRED | Catalogue des 113 credentials (champs) | `ARCHITECTURE_TECHNIQUE/CATALOGUE_CREDENTIALS.md, ANNEXES/credentials.json` | vibeflow-nodes-* (CredentialDef) | P1 | Partiellement implémentée | — | credentials des modèles et outils livrés |
| X-EXPORT | Export / import global du workspace | `ARCHITECTURE_TECHNIQUE/EXPORT_IMPORT.md` | vibeflow-api::export_import | P2 | Validée | vibeflow-api/tests/api/main.rs::export_then_import | CA-EXP-1..3 (VALIDATION) |
| X-EMBED | Widget de chat embarquable | `ARCHITECTURE_TECHNIQUE/EMBED_WIDGET.md` | compatibilité serveur ; vibeflow-embed-wasm (phase 14) | P2 | Validée | docs/TESTING.md (widget VibeFlow, puis widget officiel) | CA-EMB-1..2 (VALIDATION) |
| X-SDK | SDK @flowiseai/agentflow et @flowiseai/observe | `ARCHITECTURE_TECHNIQUE/PACKAGES_AGENTFLOW_OBSERVE.md` | vibeflow-embed-editor ; vibeflow-embed-observe | P2 | Non commencée | — | CA-SDK-1 (VALIDATION) |
| X-APIDOC | Documentation OpenAPI publique | `ARCHITECTURE_TECHNIQUE/API_DOCUMENTATION.md` | vibeflow-api (utoipa) | P2 | Non commencée | — | CA-APIDOC-1 (VALIDATION) |
| X-I18N | Internationalisation | `ARCHITECTURE_TECHNIQUE/INTERNATIONALISATION.md` | leptos_i18n (phase 14) | P2 | Non commencée | — | — |
| X-BILLING | Facturation Stripe, licence FlowiseAI (Cloud/Enterprise) | `03_LICENCE_ET_CONFORMITE.md` | — | P2 | Non commencée | — | — |
| X-TELEMETRY | Télémétrie produit PostHog (11 événements) et événements d'audit structurés | `JOURNALISATION_METRIQUES_TELEMETRIE.md §5` | vibeflow-telemetry (point d'extension, désactivé par défaut) | P2 | Non commencée | — | CA-TEL-1 |
| X-NIM | Conteneurs NVIDIA NIM locaux | `API_REST.md, COMPOSANTS_SAISIE_NOEUDS.md` | vibeflow-api::nvidia_nim | P2 | Non commencée | — | — |
| X-VF-THEME | Thème sombre par défaut (E1) | `04_EVOLUTIONS_VIBEFLOW.md §3.1, ETAT_GLOBAL_STORE.md` | vibeflow-ui::state | P0 | Validée | docs/TESTING.md (navigateur) | CA-VF-1 |
| X-VF-NORESTRICT | Agents et code utilisateur sans restriction d'accès (E5) | `04_EVOLUTIONS_VIBEFLOW.md §3.3, SECURITE.md` | vibeflow-http-guard ; vibeflow-sandbox | P0 | Implémentée | — | CA-VF-3 |
| X-VF-HOME | Page d'accueil ChatBot (E7) | `04_EVOLUTIONS_VIBEFLOW.md §3.5, NAVIGATION_ET_LAYOUT.md` | vibeflow-ui::app | P0 | Validée | docs/TESTING.md (navigateur) | CA-VF-4 |
| X-VF-MARKET | Marketplace local et modèle DEFAULT OLLAMA AGENT (E14) | `04_EVOLUTIONS_VIBEFLOW.md §3.12` | assets/marketplaces | P0 | Validée | docs/TESTING.md (navigateur) | CA-VF-6 |
| X-VF-SCOPE | Retrait des chatflows, agentflows V1, assistants et de 107 nœuds (E2–E4) | `04_EVOLUTIONS_VIBEFLOW.md §3.2` | — | P0 | Implémentée | — | CA-VF-2 |

### Version 2.0

| ID | Fonctionnalité | Document source | Module | Priorité | État | Tests | Validation |
|---|---|---|---|---|---|---|---|
| V2-TOOLS | Outils et outils personnalisés exclusivement en Rust | `ARCHITECTURE_DECISIONS.md` | vibeflow-tool-runtime ; vibeflow-tools-native | P0 | Validée | vibeflow-tool-runtime::tests::*, vibeflow-api/tests/api/main.rs::custom_tool_in_rust_and_custom_function, vibeflow-tools-native::tests::code_is_read_and_changed_by_symbol · docs/TESTING.md (navigateur) | VF-ADR-54 |
| V2-BROWSER | Navigateur intégré au ChatBot, ouvert par un serveur local, utilisable par les agents | `ARCHITECTURE_DECISIONS.md` | vibeflow-browser ; vibeflow-ui::pages::side | P0 | Validée | vibeflow-browser::tests::*, vibeflow-tools-native::tests::agents_test_a_page_in_the_integrated_browser · docs/TESTING.md (navigateur) | VF-ADR-55 |
| V2-FILES | Explorateur de fichiers et aperçus .md, .pdf, .docx, .pptx | `ARCHITECTURE_DECISIONS.md` | vibeflow-api::side_panel ; vibeflow-rag::preview | P0 | Validée | vibeflow-api/tests/api/panel::files_of_the_workspace_are_shown, vibeflow-rag::preview::tests::* · docs/TESTING.md (navigateur) | VF-ADR-56 |
| V2-TASKS | Task List : tâches, sous-tâches, vérification, reprise | `ARCHITECTURE_DECISIONS.md` | vibeflow-api::companions ; vibeflow-ui::tasks | P0 | Validée | vibeflow-api/tests/api/panel::an_agent_keeps_the_list_of_its_tasks · docs/TESTING.md (navigateur) | VF-ADR-57 |
| V2-FOLDERS | Dossiers de workflows, glisser-déposer, icônes PNG, liste du ChatBot | `ARCHITECTURE_DECISIONS.md` | vibeflow-api::folders ; vibeflow-ui::folders | P0 | Validée | vibeflow-api/tests/api/panel::workflows_are_classified_in_folders · docs/TESTING.md (navigateur) | VF-ADR-58 |
| V2-TABS | Plusieurs conversations du ChatBot en onglets | `ARCHITECTURE_DECISIONS.md` | vibeflow-ui::pages::chatbot | P0 | Validée | docs/TESTING.md (navigateur) | VF-ADR-58 |
