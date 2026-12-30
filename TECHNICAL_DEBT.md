# TECHNICAL_DEBT — VibeFlow

Ce fichier liste ce que cette version **ne fait pas**, ou fait partiellement, par rapport aux spécifications
`PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM`. Rien n'est simulé dans l'application : une fonction absente est soit masquée,
soit désactivée avec un message, soit refusée avec une erreur explicite.

Priorité : **P0** = nécessaire à la parité du cœur · **P1** = rubrique secondaire · **P2** = confort ou administration avancée.

## Données et persistance

| ID | Manque | Comportement actuel | Priorité | Piste |
|---|---|---|---|---|
| TD-DB-01 | PostgreSQL, MySQL et MariaDB : une seule version essayée de chacun (17.9, 8.4.4, 11.4.5) ; reprise d'une vraie base Flowise sur un serveur non essayée (VF-ADR-48) | Fonctionnent, TLS compris ; une base Flowise synthétique est copiée | P2 | `VIBEFLOW_TEST_DATABASES` et `VIBEFLOW_TEST_DATABASE` rejouent les essais sur un autre serveur (docs/TESTING.md) |
| TD-DB-03 | Reprise d'une base Flowise plus ancienne que la 3.1.4 | Refusée avec un message, sans rien modifier : ouvrez-la d'abord une fois avec Flowise 3.1.4 | P2 | |
| TD-DB-02 | Transactions multi-tables | Chaque écriture est atomique, un import ou une suppression en cascade ne l'est pas | P1 | Exposer `Db::transaction` |
| TD-FILE-01 | Stockage S3, GCS, Azure | Disque local uniquement | P2 | |

## Modèles et moteur

| ID | Manque | Comportement actuel | Priorité | Piste |
|---|---|---|---|---|
| TD-LLM-01 | Modèles de chat et embeddings : aucun appel aux vrais Cohere, HuggingFace, Cloudflare, Baidu, NeMo, Watsonx, Vertex AI, Bedrock, Jina, Voyage, Mistral, Together et Azure ; embeddings Nova et TwelveLabs de Bedrock ; clés AWS ou Google de la machine ; modèles LLM simples (Replicate…) et LlamaIndex, absents | 29 modèles de chat et 16 embeddings (VF-ADR-37). Les services ajoutés le 22 décembre sont essayés avec de faux services locaux ; seule la signature AWS est comparée à un exemple publié par AWS. Pour Watsonx, la forme des événements en flux et le format des embeddings viennent du code d'autres clients, pas de la documentation d'IBM. Même réserve pour l'adresse des embeddings HuggingFace sans endpoint | P1 | Essais avec de vraies clés |
| TD-ENG-02 | Modules npm dans le JavaScript utilisateur, outils personnalisés en Rust/wasm | QuickJS embarqué : `fetch`, `axios` et `node-fetch` seulement. Le template « SQL Agent » (typeorm, pg) échoue donc avec une erreur claire | P1 | Outils `wasm32-wasip2` prévus par E-tools |
| TD-ENG-03 | Outils intégrés de Gemini et d'Anthropic (recherche web, exécution de code…) ; ceux d'OpenAI jamais essayés avec le vrai service | Agent + ChatOpenAI : recherche web, Code Interpreter et images, par l'API Responses (VF-ADR-53). Les autres sont absents des réglages | P1 | Même modèle que `vibeflow-llm::responses` |
| TD-API-01 | Adresses de l'original : comptes, rôles et organisation fermés aux clés API, quelques lectures publiques qui demandent une session, une seule organisation, limites d'usage non gérées (VF-ADR-53) | Choix de sécurité, listés dans le test `contract` | P2 | |
| TD-ENG-04 | Mode queue (VF-ADR-52) : essayé seulement avec Redis 8.12.2 (version communautaire pour Windows), jamais sur plusieurs machines ni avec un dossier partagé en réseau ; pas de Redis Cluster ; un processus qui tourne en arrière-plan pour un agent, et les fichiers locaux d'un espace de projet, restent sur la machine du worker | Essayé avec 2 serveurs et 2 workers sur un PC, avec mot de passe et TLS | P2 | Essayer deux machines, PostgreSQL et Redis 6.2 ou 7 |
| TD-GEN-01 | Generate : le résultat dépend du modèle choisi | Deux corrections automatiques, puis un message ; les petits modèles locaux échouent souvent | P2 | |
| TD-CRON-01 | `L` (dernier jour du mois) dans les planifications | Refusé avec un message | P2 | |
| TD-IMG-01 | Fichiers joints : anciens formats .xls et .ppt ; images vers un sous-flow ou venant d'un outil | Anciens formats d'Office et documents protégés par mot de passe : refusés avec un message. Les pages scannées vont au modèle dessinées (20 pages au plus dans un chat), s'il lit les images. Le texte des graphiques, des SmartArt et des images n'est pas lu. « Execute Flow » ne transmet que le texte de la question. Une image rendue par un outil ou un serveur MCP n'est pas montrée au modèle. Gemini et Ollama refusent une image donnée par son adresse. Le réglage « One document per page / per file » de l'original est absent : dans un chat, le texte est toujours donné en entier. ChatOpenAI Custom et LocalAI n'ont pas « Allow Image Uploads », comme dans l'original | P2 | Lecteurs de TD-RAG-01 ; ajouter `images` à l'appel de sous-flow |
| TD-STT-01 | Reconnaissance vocale : pas de moteur local `whisper-rs` (chaîne C++ et modèle à télécharger) ; aucun appel aux vrais OpenAI, Assembly AI, LocalAI, Azure ni Groq ; pas de moteur par défaut du ChatBot réglable par l'administrateur (VF-ADR-33) | Les 5 services d'origine, vérifiés contre de faux services locaux ; sans fournisseur allumé, le bouton Recorder est désactivé (« No speech-to-text engine configured ») | P2 | |
| TD-TTS-01 | Synthèse vocale : aucun appel aux vrais OpenAI TTS ni Eleven Labs ; pas de lecture automatique dans la page ChatBot ; lecteur audio du navigateur au lieu de la forme d'onde (VF-ADR-34) | Les 2 services d'origine, vérifiés contre de faux services locaux ; bouton haut-parleur sur chaque réponse, lecture automatique dans le chat du canevas ; les événements `tts_*` sont aussi envoyés dans le flux de `/prediction` | P2 | |

## Connaissances, outils, MCP

| ID | Manque | Comportement actuel | Priorité | Piste |
|---|---|---|---|---|
| TD-RAG-01 | Chargeurs de documents : aucun essai avec les vrais services ; anciens formats .doc, .xls et .ppt, .xlsb | 39 chargeurs (VF-ADR-38 et 51). Playwright et Puppeteer demandent un navigateur installé. Les services sont vérifiés contre de faux services locaux. À confirmer avec un compte réel : champs des réponses de Spider et d'Oxylabs, en-tête de clé et éléments d'Unstructured, bases Notion à plusieurs sources (refusées par la version d'API utilisée). Les anciens formats d'Office se lisent avec Unstructured. Les pages scannées, ou toutes avec « Use page images », vont dessinées au modèle de résumé ou d'extraction (200 pages au plus) | P2 | `vibeflow-rag/src/services`, `formats.rs` |
| TD-RAG-02 | Recherche MMR ; interroger une collection remplie par un autre outil | Dix-sept bases externes et l'index local (VF-ADR-24 et 51). Kendra et Zep : services fermés. Faiss et « In-Memory » sont remplacés par l'index local | P2 | Un fichier par base dans `vibeflow-vectorstores/src` |
| TD-RAG-08 | Bases externes contrôlées avec un faux serveur seulement : Elasticsearch, Milvus, OpenSearch, Pinecone, Qdrant, Weaviate, Astra, Couchbase, Meilisearch, MongoDB Atlas, Redis, SingleStore, Supabase, Upstash, Vectara ; requêtes SQL de Postgres jamais exécutées | Seul Chroma a été essayé sur un vrai serveur. Tests prêts pour Qdrant et Postgres : `real_qdrant`, `real_postgres` | P1 | `vibeflow-vectorstores/src/tests.rs` |
| TD-RAG-09 | Weaviate : la recherche passe par GraphQL, que Weaviate Cloud doit retirer le 1er mai 2027 | Fonctionne avec les serveurs actuels | P2 | `vibeflow-vectorstores/src/weaviate.rs`, API « near-vector » |
| TD-RAG-03 | Stores hybrides (E8) : PDF scannés, lecture des images par un modèle, confusions de l'OCR qui demandent un dictionnaire (`rn` / `m`), segments enregistrés comme PDF | Un PDF scanné est refusé avec un message ; les segments sont gardés en Markdown avec leurs pages ; les confusions sont laissées telles quelles | P2 | `vibeflow-rag/src/{clean,segment}.rs` |
| TD-RAG-04 | Document Stores dans l'export du workspace ; description d'outil proposée par le modèle | Ignorés à l'import avec un message ; bouton absent | P2 | |
| TD-RAG-05 | Moteur de graphe LadybugDB (bibliothèque native à télécharger) ; Neo4j jamais essayé sur un vrai serveur | LadybugDB affiché « Unavailable », non sélectionnable ; l'adaptateur Neo4j a un test, ignoré sans serveur | P2 | `vibeflow-kg/src/engines.rs` ; test `neo4j_keeps_the_graph` |
| TD-RAG-06 | Embeddings et reranking locaux intégrés (`fastembed`) | Les modèles sont téléchargés à l'exécution : non inclus. Ollama donne des embeddings locaux ; le reranking passe par un fournisseur ou par un modèle de langage | P2 | |
| TD-RAG-07 | Reprise des segments inchangés quand une source change | Toute la nouvelle version est de nouveau résumée, vectorisée et lue pour le graphe, comme le décrit la spécification ; coûteux avec un modèle lent | P2 | Empreinte par segment dans `document_store_segment` ; `docstore/pipeline.rs`, `divide` |
| TD-MCP-01 | Ressources, prompts et OAuth de MCP ; outil `brave_answers` | Les outils de tous les serveurs d'origine sont disponibles (VF-ADR-43). Un serveur qui exige une connexion OAuth demande un jeton  ; Serena, Playwright et Chrome DevTools sont intégrés (VF-ADR-54) | P2 | |
| TD-TOOL-01 | Outils tiers jamais essayés avec un vrai compte ; services absents de l'original | Tous les outils d'origine utilisables en V2 sont repris (VF-ADR-51). Pour les autres services, les requêtes HTTP et les outils JavaScript les remplacent en partie. Recherche web, WolframAlpha, Arxiv, Web Scraper et JSON Path Extractor sont livrés, essayés avec de faux services locaux seulement (VF-ADR-36). Gmail, Slack, Outlook, Teams, Google Agenda, Drive, Docs et Sheets, Jira et Stripe aussi (VF-ADR-39 à 42), OpenAPI Toolkit (VF-ADR-44), Web Browser (VF-ADR-45, sans JavaScript), Code Interpreter (VF-ADR-46, sans les fichiers du chat) et Composio (VF-ADR-47), DynamoDB et SNS (VF-ADR-51), sans envoi de pièces jointes ni de fichiers binaires | P1 | `vibeflow-tools-native/src/web.rs` pour les services à clé, `account.rs` pour un nœud à plusieurs actions |
| TD-OAUTH-01 | Outils qui utilisent les credentials OAuth2 | Utilisés par le nœud HTTP, les chargeurs Google, Gmail, Google Agenda, Drive, Docs et Sheets, Slack, Outlook et Teams. Jamais essayés avec un vrai compte ; Slack demande une adresse de retour en https ; Google coupe après 7 jours la connexion d'une application en test ; Microsoft `http://localhost` ou https | P1 | Voir TD-TOOL-01 |
| TD-TOOL-02 | Outils en Rust : crates externes, compilation sans `rustc` installé | Bibliothèque standard et SDK `vibeflow` seulement ; sans Rust, l'enregistrement répond par la marche à suivre | P2 | `vibeflow-tool-runtime` |
| TD-BROW-01 | Navigateur intégré en mode queue ; téléchargements et choix de fichiers dans la page | Le navigateur vit dans le programme qui exécute l'agent : avec des workers séparés, le panneau du serveur ne le montre pas. Essayé sous Windows seulement | P1 | `vibeflow-browser` |
| TD-FILE-01 | Aperçu fidèle de Word et PowerPoint | Texte, styles, tableaux, images et places ; graphiques, SmartArt, images EMF et WMF absents | P2 | `vibeflow-rag/src/preview.rs` |
| TD-SKILL-01 | Sandbox des scripts de skills | Les scripts s'exécutent avec l'outil Bash, avec les droits du compte | P1 | Voir `docs/DEPLOIEMENT_WEB.md` |

## Interface

| ID | Manque | Comportement actuel | Priorité |
|---|---|---|---|
| TD-CHAT-01 | Titre de session proposé par le modèle, politique de contexte ; suppression d'une seule branche | « Retry as New Branch » livré (VF-ADR-35) ; le titre vient de la première question | P1 |
| TD-CHAT-02 | Flux SSE du monitoring et des notes | Interrogation toutes les 3 s ; bouton Refresh | P2 |
| TD-CANVAS-01 | Widget de chat : une seule bulle par page ; thème changeable après l'affichage seulement par un nouvel appel de `init` | Bulle, pleine page, thème et code à copier livrés (VF-ADR-50) | P2 |
| TD-NOTES-01 | Notes proposées aux agents, graphe des liens | Les liens `[[Note]]` fonctionnent | P2 |
| TD-UI-01 | Éditeur de code (coloration, complétion) | Zone de texte à chasse fixe | P2 |
| TD-UI-02 | Interface traduite | Anglais uniquement, comme l'original | P2 |

## Administration et qualité

| ID | Manque | Comportement actuel | Priorité |
|---|---|---|---|
| TD-ADM-01 | Compléments des utilisateurs et rôles | Plusieurs organisations, quotas de sièges et suppression définitive d'un compte absents. Les boutons d'écriture principaux sont masqués selon le rôle ; certains boutons secondaires restent visibles et le serveur répond « Forbidden ». Deux onglets partagent la même session, donc le même workspace | P2 |
| TD-ADM-03 | Connexion SSO depuis l'application de bureau | La page du fournisseur s'ouvre dans le navigateur, où la connexion n'aboutit pas ; elle fonctionne en mode web | P2 |
| TD-ADM-02 | Envoi des invitations | Testé avec un faux serveur SMTP seulement. L'échec d'un envoi est écrit dans le journal, pas affiché | P2 |
| TD-EVAL-01 | Compléments des évaluations | Agentflows seulement (règle VibeFlow). Une évaluation lancée ne peut pas être arrêtée, sauf en la supprimant (elle s'arrête à la ligne suivante) ; un arrêt du serveur la marque `error` en gardant les totaux des lignes faites. La note par un modèle n'a pas de délai maximal : un petit modèle local qui réfléchit avant de répondre a mis environ 15 minutes par réponse. Les messages et exécutions qu'elle crée restent après sa suppression (messages masqués des conversations, exécutions visibles dans Executions). Prix connus pour 15 fournisseurs de `models.json` seulement ; un modèle local n'a pas de coût. La liste de l'original n'est pas rafraîchie seule ; la page de résultats l'est pendant l'exécution | P2 |
| TD-OBS-01 | Traceurs et métriques : envois jamais faits vers les services réels (LangSmith, Langfuse, Lunary, LangWatch, Arize, Phoenix, Opik, collecteur OpenTelemetry) ; Arize en OTLP HTTP et non gRPC ; durée d'un outil = celle de son agent ; `overrideConfig.analytics` non lu ; gRPC vers une adresse `https` non essayé (VF-ADR-31) | Formats vérifiés contre des serveurs locaux ; un envoi en échec est écrit dans le journal | P2 |
| TD-FUP-01 | Follow-up Prompts : aucun appel fait aux vrais Anthropic, Azure OpenAI, Gemini, Groq, Mistral, OpenAI ni Ollama ; un échec de génération ne fait pas échouer la prédiction, contrairement à l'original (VF-ADR-32) | Format vérifié contre un faux Ollama local ; l'échec est écrit dans le journal et la réponse part sans relances | P2 |
| TD-TEST-01 | Tests automatisés de l'interface et de l'application de bureau ; tests des formats Anthropic et Gemini ; comparaison au corpus complet de l'original | Parcours manuels (`docs/TESTING.md`) ; seul le format OpenAI est testé | P1 |
| TD-DATA-01 | Cohabitation avec une autre application du même nom | L'application installée écrit dans `%APPDATA%\VibeFlow`, à côté des fichiers éventuels d'un autre programme VibeFlow, sans les toucher ; `--data-dir` choisit un autre dossier | P2 |
| TD-PKG-01 | Signature des programmes Windows | SmartScreen peut afficher un avertissement | P1 |
| TD-PKG-02 | Paquets Linux et macOS | Procédures écrites, **jamais exécutées** | P1 |

## Écart de ressources

Le logo fourni le 21 décembre 2026 dans `ressources_docs/assets` remplace le logo provisoire dessiné au début
(`public/logo.svg`, supprimé). `vibeflow.png` est copié dans `assets/brand/` ; `scripts/gen_icons.py` en tire le logo
de l'interface (`public/logo.png`), le favicon, les icônes de l'application de bureau et celle de l'installateur. Le
`vibeflow.ico` fourni n'est pas utilisé : il ne contient qu'une image de 256×155, non carrée. Les icônes sont faites
à partir du PNG, centré sur un carré transparent. Deux petits points isolés sous le dessin sont retirés.
