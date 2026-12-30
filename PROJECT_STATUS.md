# État du projet VibeFlow

Mis à jour le 30 décembre 2026. Version 2.0.0.

Dépôt : <https://github.com/FlameNuit/VibeFlow>. Releases : 1.0 (étiquette `v1.0`, paquets numérotés 0.1.0) et 2.0 (étiquette `v2.0`).

## En bref

VibeFlow est **utilisable sous Windows 11** pour créer, exécuter et publier des agentflows. Il **n'est pas encore à parité complète** avec
Flowise 3.1.4 : le suivi compte 391 exigences.

| État | Nombre |
|---|---|
| Validée (test automatisé ou vérification dans l'application) | 218 |
| Implémentée, sans test dédié | 74 |
| Partiellement implémentée | 22 |
| Non commencée (aucune de priorité P0) | 45 |
| Hors périmètre, retirées par les évolutions VibeFlow | 32 |

Le détail est dans [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md), les manques dans [TECHNICAL_DEBT.md](TECHNICAL_DEBT.md).

## Ce qui fonctionne

- **Nouveau dans la 2.0** : outils personnalisés en Rust compilés en WebAssembly (VF-ADR-54), navigateur intégré (VF-ADR-55), explorateur de fichiers avec aperçus Markdown,
  PDF, Word et PowerPoint (VF-ADR-56), Task List (VF-ADR-57), dossiers de workflows et onglets du ChatBot (VF-ADR-58).
- Éditeur de graphe, 15 types de nœuds d'agentflow, validation, exécution tracée, validation humaine, boucles, itérations, sous-flows.
- Outils des agents : 39 natifs, dont Gmail (24 actions, VF-ADR-39), Outlook (20) et Teams (29, VF-ADR-40), Google Agenda (13), Drive (14), Docs (9) et Sheets (10, VF-ADR-41), Jira (17) et Stripe (20, VF-ADR-42), OpenAPI Toolkit (VF-ADR-44), Web Browser (VF-ADR-45), Code Interpreter (E2B, VF-ADR-46), Composio (VF-ADR-47), et 12 de recherche et de lecture du web (essayés avec de faux services locaux seulement).
- Modèles : 29 modèles de chat et 16 embeddings. Les 8 modèles et 12 embeddings ajoutés le 22 décembre (AWS Bedrock, Vertex AI, Watsonx, Cohere, HuggingFace…) sont essayés avec de faux services locaux seulement (VF-ADR-37, TD-LLM-01).
- ChatBot, déclencheurs (chat, formulaire, webhook, planification, API), clés API, variables, credentials chiffrés.
- Configuration d'un agentflow en 13 rubriques : limite d'appels, domaines, contacts, prompts, feedback, voix, fichiers, traceurs, réécriture des réponses
  en JavaScript, serveur MCP, valeurs modifiables par l'API ; partage du chatbot et exemples de code dans le dialogue de l'API (VF-ADR-49).
- Mode queue : plusieurs serveurs et workers reliés par Redis, page « Queues » pour les administrateurs (VF-ADR-52). Essayé avec
  Redis 8.12.2 sur un seul PC.
- Widget de chat pour d'autres sites : bulle ou pleine page, thème, conditions à accepter, domaines autorisés ; apparence du chatbot public dans
  « Share Chatbot » (VF-ADR-50). Essayé avec Chromium seulement.
- API d'origine : chaque adresse de Flowise 3.1.4 existe, ou est fermée ou retirée par choix ; le widget officiel `flowise-embed` 3.1.6 fonctionne sans
  modification (VF-ADR-53). Essayé avec Chromium et de faux fournisseurs locaux.
- Outils intégrés d'OpenAI dans un agent (recherche web, Code Interpreter, images) et téléchargement des fichiers produits. Vrai service non appelé.
- View Messages : conversations filtrées par date, source et feedback, statistiques, trace, export, suppression ; View Leads.
- Génération d'un agentflow par un modèle, écoute en direct des webhooks, formulaire de contact, fichiers des conversations.
- Credentials OAuth2 (autorisation, renouvellement), connexion SSO, e-mails de compte (contrôlés avec de faux services locaux).
- Données dans SQLite, PostgreSQL, MySQL ou MariaDB, connexion TLS, copie d'une base entière d'un moteur à l'autre (VF-ADR-48).
  Essayées sur de vrais serveurs PostgreSQL 17.9, MySQL 8.4.4 et MariaDB 11.4.5.
- Reprise d'une base SQLite Flowise 3.1.4 (contrôlée sur une base synthétique).
- Document Stores : 39 chargeurs (fichiers, pages web, y compris dans un navigateur, Notion, Confluence, Jira, GitHub, Google Drive, S3…), 6 découpages, index local, recherche, API d'ingestion.
- Document Stores hybrides : résumé ou extraction par modèle, graphe de connaissances (redb, Grafeo, Neo4j), vue Graphe, recherche par vecteurs,
  mots et graphe avec reranking, « Test RAG », tâches avec pause et annulation. Essayés avec un faux modèle, pas avec un vrai.
- 17 bases vectorielles externes ([guide](docs/BASES_VECTORIELLES.md)) : Astra, Chroma, Couchbase, Elasticsearch, Meilisearch, Milvus, MongoDB Atlas, OpenSearch,
  Pinecone, Postgres (pgvector), Qdrant, Redis, SingleStore, Supabase, Upstash, Vectara, Weaviate. **Seul Chroma a
  été essayé sur un vrai serveur** ; les requêtes de Postgres n'ont jamais été exécutées (TD-RAG-08).
- Utilisateurs, rôles, invitations et workspaces multiples, partage de credentials et de templates entre workspaces.
- Documents joints au chat (PDF, y compris scannés, DOCX, XLSX, PPTX, textes) : texte extrait, gardé pour toute la conversation, types choisis dans la configuration.
- Pages de PDF dessinées (`hayro`, en Rust) pour les modèles qui lisent les images : pages scannées, et toutes les pages avec « Use page images » dans un Document Store.
- Datasets, Evaluators et Evaluations (fiches 12 à 14) : exécution dans le serveur, sur les agentflows, métriques par nœud, coûts, versions, obsolescence (VF-ADR-30).
- Speech to Text : question enregistrée au micro et transcrite par un des 5 services d'origine, réglage Configuration → Speech to Text, bouton micro dans le chat du canevas et Recorder dans le ChatBot ; pas de moteur local (VF-ADR-33, TD-STT-01).
- Text to Speech : réponses lues par OpenAI TTS ou Eleven Labs TTS, réglage Configuration → Text to Speech (voix, essai, lecture automatique), bouton haut-parleur sur chaque réponse du chat du canevas et du ChatBot, arrêt en cours de lecture ; vrais services non appelés (VF-ADR-34, TD-TTS-01).
- Retry as New Branch : une question du ChatBot est relancée dans une nouvelle branche qui garde les échanges précédents et sa propre mémoire ; sélecteur « < 1/2 > » entre les branches (VF-ADR-35).
- Follow-up Prompts : questions de relance après chaque réponse, 7 fournisseurs, réglage dans la configuration, puces dans le chat du canevas et le ChatBot (VF-ADR-32).
- Traceurs et métriques : 7 services de traces par agentflow (Configuration → Analytics), LangSmith global par variables, Prometheus et OpenTelemetry (VF-ADR-31) ; formats vérifiés contre des serveurs locaux seulement.
- Images jointes dans le ChatBot, le chat de test, le chat public et l'API, envoyées aux modèles dont « Allow Image Uploads » est activé.
- Outils natifs, outils personnalisés en Rust, skills, serveurs MCP utilisés et publiés, dont Slack, Brave Search, PostgreSQL et Sequential Thinking (outils intégrés) et GitHub, Browserless, Pipedream et Teradata (serveurs hébergés). Vrais services non appelés.
- Templates, notes, import et export, journal des connexions, journaux.
- Trois modes : application de bureau, serveur local (`http://127.0.0.1:3011`), serveur web.

## Paquets Windows produits et testés

| Fichier de `dist\windows` | Taille | Contrôle |
|---|---|---|
| `VibeFlow-0.1.0-windows-x64-setup.exe` | 44,8 Mo | installation, lancement, désinstallation (29 décembre) |
| `VibeFlow-0.1.0-windows-x64-portable.zip` | 68,8 Mo | lancement, données dans `data` (29 décembre) |

Résultats : [docs/TESTING.md](docs/TESTING.md). Les programmes ne sont pas signés (TD-PKG-01). Les paquets Linux et macOS sont décrits, **jamais
construits** (TD-PKG-02).

## Principaux manques

1. P0 : toutes les exigences sont faites ; certaines n'ont pas de test dédié (voir le suivi). Le mode queue n'a jamais tourné sur plusieurs machines (TD-ENG-04).
2. P1 : bases vectorielles à essayer sur de vrais serveurs (TD-RAG-08), intégrations tierces (TD-TOOL-01).
3. Catalogue : complet pour Agentflows V2, avec 180 composants. Sur les 203 nœuds d'origine de ce périmètre, 166 sont repris, 17 remplacés par une
   fonction de VibeFlow, 17 inaccessibles dans la V2 et 3 dépendent de services fermés. Les 107 autres nœuds de l'original servent l'ancien
   canevas, retiré par la spécification (VF-ADR-51).

## Reprendre le travail

1. Lire [ARCHITECTURE_DECISIONS.md](ARCHITECTURE_DECISIONS.md) et les spécifications `PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM`
   (`04_EVOLUTIONS_VIBEFLOW.md` l'emporte sur le reste). Ne jamais lire `packages/server/src/enterprise` de l'original.
2. `cargo test --workspace --exclude vibeflow-desktop`, puis `scripts\build.ps1` et `scripts\test_packages.ps1`.
3. Après une fonction : ajouter son test, la déclarer dans `scripts/gen_tracker_state.py` (ou `scripts/verified_in_app.txt` après une
   vérification dans l'application), puis relancer `python scripts\gen_tracker_state.py; python scripts\gen_tracker.py`.
4. Le catalogue des nœuds est produit par `scripts/gen_node_catalog.py` ; ne pas modifier `assets/nodes/catalog.json` à la main.

Consigne de l'utilisateur : **pas de construction complète ni de paquets avant la fin de l'application**, sauf demande explicite (faite le 21
et le 29 décembre). D'ici là, seulement `cargo check`, des
tests ciblés (`cargo test -p vibeflow-api --test api -- hybrid`) et `trunk build` en débogage.

Pièges connus : une construction complète dure deux heures et demie (interface, serveur, bureau, paquets), plus 1 h 10 pour compiler tous les tests ; le tout a pris environ 10 Go de disque le 29 décembre ; un fichier `.pdb` abîmé après un arrêt brutal (LNK1285) se supprime dans
`target\debug\deps` ; dans Leptos, un signal créé dans un gestionnaire d'événement disparaît avec son élément (utiliser `Keep`).
