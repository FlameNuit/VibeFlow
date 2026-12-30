# ARCHITECTURE_DECISIONS — VibeFlow

Registre des décisions d'architecture prises pendant l'implémentation. Les décisions de la spécification
(`PLAN_REIMPLEMENTATION_FLOWISE_RUST_WASM/ARCHITECTURE_TECHNIQUE/BACKEND_RUST.md` §ADR, `02_STACK_TECHNOLOGIQUE.md`)
restent la référence ; ce fichier consigne les **précisions** et **écarts** décidés en cours de route, avec leur justification.

Format : `VF-ADR-nn — titre` · Statut (Acceptée / Remplacée / Proposée) · Contexte · Décision · Conséquences.

---

## VF-ADR-01 — Workspace Cargo par familles de crates

**Statut** : Acceptée.
**Contexte** : la spec (BACKEND_RUST.md) prévoit ~40 crates `vibeflow-*`. Créer toutes les coquilles vides dès le départ
gonfle le workspace et viole la règle 13 (pas de sur-architecture).
**Décision** : `crates/{core,backend,engine,server,frontend,apps}/vibeflow-*`, `members = ["crates/*/*"]`. Un crate n'est créé
que lorsqu'il porte du code réel. Les dépendances internes sont déclarées dans `[workspace.dependencies]`.
**Conséquences** : tout dossier sous `crates/*/*` doit contenir un `Cargo.toml` et `src/` (sinon `cargo` échoue).

## VF-ADR-02 — Fusions de crates prévus par la spec

**Statut** : Acceptée.
**Décision** :
- `vibeflow-validation` est un module de `vibeflow-flow-model` (`validation.rs`) : la validation n'opère que sur le modèle
  de flow et partage ses types ; un crate séparé n'apporte rien.
- Les règles d'affichage `show/hide` (`display.rs`) et l'initialisation des nœuds Agentflow (`agentflow.rs`) sont dans
  `vibeflow-flow-model` car **partagées backend + frontend WASM** (même code exécuté des deux côtés).
- `vibeflow-api-client` est un module du frontend (`vibeflow-ui::api`), pas un crate.
- Les nœuds Agentflow V2 (15) sont regroupés dans `vibeflow-nodes-agentflow` ; les familles de nœuds LangChain retirées
  (E2–E4) ne sont pas créées.

## VF-ADR-03 — SQLite d'abord, schéma identique, requêtes sqlx à l'exécution

**Statut** : Acceptée.
**Contexte** : la spec exige le même schéma (32 tables, noms de colonnes identiques) sur SQLite/PostgreSQL/MySQL/MariaDB.
**Décision** : SQLite (fichier `database.sqlite` dans `DATABASE_PATH`, défaut `~/.vibeflow`) est implémenté et testé en premier.
Requêtes `sqlx::query`/`query_as` **à l'exécution** (pas de macros vérifiées à la compilation, qui exigeraient une base au build).
Migrations embarquées (`sqlx::migrate!`).
**Conséquences** : PostgreSQL/MySQL listés dans `TECHNICAL_DEBT.md` (TD-DB-01).

## VF-ADR-04 — Fournisseur LLM « mock » déterministe pour les tests

**Statut** : Acceptée.
**Contexte** : les tests d'exécution de bout en bout ne doivent pas dépendre d'un réseau ni d'une clé.
**Décision** : `vibeflow-llm` expose un fournisseur `vibeflowMockChat` (réponse écho, appels d'outils déclenchés par
`use tool <nom>`, sortie structurée d'exemple, streaming mot à mot) et `vibeflowMockEmbeddings` (trigrammes hachés).
Ils ne sont **jamais** présentés comme de vrais modèles : nom explicite « VibeFlow Mock Chat (tests) » dans la palette.
**Conséquences** : la règle 2 (pas de données fictives) est respectée : le mock est un outil de test déclaré, pas une simulation
de fonctionnalité.

## VF-ADR-05 — Adaptateurs LLM HTTP natifs (pas de SDK tiers)

**Statut** : Acceptée.
**Décision** : `vibeflow-llm` parle directement HTTP (reqwest + rustls) aux API : OpenAI-compatible (OpenAI, Azure, OpenRouter,
Deepseek, Groq, Mistral, Together, Fireworks, xAI, Cerebras, SambaNova, NVIDIA NIM, LiteLLM, LocalAI, Perplexity, CometAPI,
Alibaba), Ollama (`/api/chat` NDJSON), Anthropic (`/v1/messages` SSE), Google Gemini (`streamGenerateContent?alt=sse`).
Les crates SDK Rust existants sont soit non maintenus, soit incomplets (outils + streaming + thinking).
**Conséquences** : ~1 500 lignes maintenues ici ; les autres fournisseurs du catalogue (Bedrock, Vertex, Cohere…) renvoient
l'erreur explicite « Node X not yet supported in this build » (TD-LLM-01).

## VF-ADR-06 — Port par défaut 3011 et trois modes de déploiement

**Statut** : Acceptée.
**Contexte** : la mission impose `http://127.0.0.1:3011` pour le mode Web local ; l'original utilise 3000.
**Décision** : `PORT` par défaut = 3011, `HOST` par défaut = `127.0.0.1` (mode local). Le mode serveur se configure par
`HOST=0.0.0.0` + variables de sécurité. Le mode Desktop démarre le même serveur embarqué sur un port libre de 127.0.0.1
et l'affiche dans une WebView.

## VF-ADR-07 — Identité visuelle propre, icônes génériques

**Statut** : Acceptée (R6, R7).
**Contexte** : `ressources_docs/assets` (ressources graphiques attendues par la mission) **n'existe pas** dans le dépôt fourni.
**Décision** : logo VibeFlow original (SVG dessiné pour le projet, déclinaisons PNG/ICO générées par `scripts/gen_icons.py`).
Les icônes de nœuds/fournisseurs sont génériques (Tabler Icons, MIT) — aucune marque tierce n'est embarquée.

## VF-ADR-08 — Plateforme auto-hébergée unique

**Statut** : Acceptée (R4, 03_LICENCE §R2).
**Décision** : VibeFlow n'a qu'une édition. Les fonctions « enterprise » de l'original (rôles, utilisateurs, workspaces, SSO,
login activity, logs) sont **réécrites en salle blanche** à partir des fiches fonctionnelles uniquement ; le code sous
`packages/server/src/enterprise/**` n'est pas consulté. `GET /api/v1/settings` renvoie `PLATFORM_TYPE = "enterprise"` afin que
l'interface affiche ces rubriques, sans licence ni facturation (X-BILLING exclu).

## VF-ADR-09 — Exécution du JavaScript utilisateur (Custom Function, Execute Flow script)

**Statut** : Remplacée par VF-ADR-12.

## VF-ADR-10 — Frontend Leptos CSR servi par le serveur

**Statut** : Acceptée.
**Décision** : Leptos 0.8 en mode CSR, construit par `trunk` en `dist/`, embarqué dans le binaire serveur (`rust-embed`) ;
le serveur sert `index.html` pour toute route non-API (SPA). Le canevas est un composant SVG/HTML maison (pas de React Flow).
Aucun secret n'est transmis au WASM : les credentials sont renvoyés masqués (`REDACTED_CREDENTIAL_VALUE`).

## VF-ADR-11 — Suivi d'implémentation généré

**Statut** : Acceptée.
**Décision** : `IMPLEMENTATION_TRACKER.md` est généré par `scripts/gen_tracker.py` à partir de la matrice de couverture de la spec
(385 entrées) et de `scripts/tracker_state.json` (état réel). Un état « Hors périmètre » est ajouté aux états imposés pour les
fonctionnalités retirées par la spec (E2–E4) afin de ne pas les compter comme « Non commencées ».

## VF-ADR-12 — JavaScript utilisateur dans QuickJS

**Statut** : Acceptée, remplace VF-ADR-09 et le choix `deno_core` de la spec.
**Décision** : `vibeflow-js` exécute les outils personnalisés et les fonctions dans QuickJS (`rquickjs` 0.15, MIT), un moteur neuf par
exécution : 256 Mo de mémoire, 1 Mo de pile, délai maximal et annulation par interruption. `fetch` et `axios` passent par le client HTTP
de VibeFlow ; aucun accès aux fichiers ni aux variables d'environnement.
**Raison** : V8 ajoute environ 40 Mo et une compilation lourde ; les fonctions visées sont courtes.
**Conséquence** : pas de modules npm (TD-ENG-02).

## VF-ADR-13 — Une seule crate d'interface

**Statut** : Acceptée, complète VF-ADR-02.
**Décision** : `vibeflow-ui` contient les composants, le canevas et les pages ; `vibeflow-ui-kit` et `vibeflow-canvas` ne sont pas créées.
**Raison** : un seul consommateur. Le modèle de graphe partagé avec le serveur est déjà dans `vibeflow-flow-model`.

## VF-ADR-14 — Application de bureau : fenêtre web sur le serveur embarqué

**Statut** : Acceptée (ADR-18 de la spec).
**Décision** : `vibeflow-desktop` (Tauri 2) démarre le serveur dans son processus, sur `127.0.0.1`, puis ouvre une fenêtre sur son adresse.
Aucune commande Tauri n'est exposée à la page : l'interface est exactement celle du mode web. Le port est réutilisé d'un lancement à l'autre,
car le stockage du navigateur (thème, brouillons) est lié à l'adresse. Les autres sites s'ouvrent dans le navigateur.
Fermer la fenêtre laisse les planifications actives ; « Quit » dans la zone de notification arrête le programme.
**Windows** : l'installateur est un script NSIS du projet (`packaging/windows/installer.nsi`), sans l'outil `tauri-cli`, car il livre
aussi `vibeflow.exe` et s'installe sans droits d'administrateur.

## VF-ADR-15 — Client MCP du projet

**Statut** : Acceptée (variante prévue par la spec à la place de `rmcp`).
**Décision** : `vibeflow-mcp` implémente la partie cliente de MCP 2025-06-18 utile aux agents (initialisation, liste et appel d'outils) sur
stdio, Streamable HTTP et HTTP+SSE. Le point d'accès `POST /api/v1/mcp/:id` qui publie un agentflow est sans session, dans `vibeflow-api`.
**Raison** : trois transports et trois méthodes tiennent en peu de code, sans nouvelle dépendance ; les délais, la taille des réponses et
l'arrêt des processus (Windows compris) restent maîtrisés.
**Conséquence** : ressources, prompts, sampling et OAuth de MCP ne sont pas pris en charge (TD-MCP-01).

## VF-ADR-16 — Document Stores : index local dans la base

**Statut** : Acceptée.
**Décision** : les vecteurs sont dans la table `document_store_vector` ; la recherche calcule le cosinus sur tout le store, gardé en mémoire
après la première requête. L'index compare l'empreinte des chunks : seuls les nouveaux sont envoyés au modèle, comme avec un record manager.
**Raison** : fonctionne sans service à installer, dans les trois modes ; exact, et rapide jusqu'à quelques dizaines de milliers de chunks.
**Conséquences** : les bases vectorielles externes et le graphe de connaissances (E8) ont été ajoutés ensuite (VF-ADR-21 à 24). Le splitter
reste au choix de l'utilisateur, comme pour un store d'origine. Un échec d'upsert ne laisse plus le store en `UPSERTING`.
**Dépendances ajoutées** : `pdf-extract` 0.12 (MIT), `quick-xml` 0.42 (MIT), `csv` 1.4 (MIT), `scraper` 0.29 (ISC).

## VF-ADR-17 — Reprise d'une base Flowise 3.1.4

**Statut** : Acceptée.
**Décision** : au démarrage, une base SQLite d'origine (tables `migrations` et `chat_flow`) est reconnue. VibeFlow en garde une copie
(`database.sqlite.before-vibeflow`), puis ajoute les tables et colonnes qui lui manquent, sans en retirer. Une base antérieure à la dernière
migration de la 3.1.4 est refusée sans être modifiée. `encryption.key` doit être copiée avec la base.
**Vérification** : le test rejoue les migrations publiques de l'original sur une base synthétique (`scripts/gen_original_schema.py`). Les
tables du dossier `enterprise` viennent des annexes de la spécification, pas du code. **Aucune base réelle n'a été ouverte.**

## VF-ADR-18 — OAuth2 des credentials

**Statut** : Acceptée. Trois écarts de sécurité avec l'original.
**Décision** : le `state` est une valeur aléatoire à usage unique, et non l'identifiant du credential ; PKCE est toujours utilisé ; la route de
renouvellement exige une session. Le jeton est renouvelé avant usage quand il expire dans la minute. Les adresses doivent être en HTTPS, sur un
domaine connu (`OAUTH2_ALLOWED_TOKEN_DOMAINS`, `OAUTH2_SECURITY_CHECK`).
**Conséquence** : les outils Gmail, Slack… n'existant pas encore, le nœud HTTP accepte ces credentials et envoie le jeton en « Bearer ».

## VF-ADR-19 — E-mails de compte et SSO

**Statut** : Acceptée ; écrit à partir des seules spécifications (règle R2).
**Décision** : les jetons des e-mails sont stockés sous forme d'empreinte SHA-256. « Forgot password » répond la même chose que l'adresse soit
connue ou non, avec dix demandes par adresse en quinze minutes. Les liens utilisent `APP_URL`, jamais l'en-tête Host. Le SSO est disponible sans
licence ; il ne crée jamais de compte, n'accepte qu'une adresse vérifiée par le fournisseur et refuse les locataires Microsoft partagés.
**Écart** : un refus 403 ouvre la page `/unauthorized` au chargement d'une page seulement ; pour une action, le message reste sur place, afin de
ne pas perdre un travail non enregistré.
**Dépendance ajoutée** : `lettre` 0.11 (MIT).

## VF-ADR-20 — Génération d'un agentflow

**Statut** : Acceptée.
**Décision** : le modèle répond par un graphe compact (types, réglages, liens). Le serveur construit les nœuds depuis le catalogue, écarte les
réglages inconnus, refuse les liens invalides, place les nœuds, puis demande au plus deux corrections. Une seconde question choisit les outils
des agents ; ceux qui modifient des fichiers ou exécutent des commandes demandent toujours une validation humaine. Le skill
`Vibeflow_Workflows_Creator` sert d'instruction quand il est activé.

## VF-ADR-21 — Document Stores hybrides (E8) : pipeline et tâches

**Statut** : Acceptée.
**Décision** : un nouveau store a `pipelineVersion = 2` ; un store existant garde la version 1 et son écran. La version 2 découpe la source en
segments, les résume, les extrait ou les nettoie, écrit un fichier Markdown par segment, puis le découpe avec un réglage fixe (Markdown,
4000/800). L'identifiant d'un segment ou d'un chunk vient de la source, de sa version et de sa place : rejouer une version ne rappelle pas le modèle
pour les segments déjà faits. Une source modifiée devient une nouvelle version, retraitée en entier (TD-RAG-07). Les traitements longs sont des tâches enregistrées en base : une seule à la fois par store, avec progression, pause, reprise et
annulation. Une tâche coupée par un arrêt du serveur est marquée en échec au démarrage suivant.
**Recherche** : trois listes (vecteurs, BM25 avec `tantivy`, graphe) fusionnées par RRF, puis un reranking facultatif. Une étape indisponible
ajoute un avertissement et la recherche continue avec les autres.
**Dépendances ajoutées** : `tantivy` 0.27 (MIT), `lopdf` 0.42 (MIT), `unicode-normalization` 0.1 (MIT ou Apache-2.0).

## VF-ADR-22 — Graphe de connaissances : le moteur conserve, VibeFlow calcule

**Statut** : Acceptée.
**Décision** : le graphe d'un store est chargé en mémoire (`petgraph`), où se font la fusion des entités, la provenance, les recherches et les
parcours. Un moteur ne fait que le conserver : redb (défaut, fichier local), Grafeo (fichier local) ou Neo4j (serveur). Tous donnent donc les
mêmes résultats, ce qu'un jeu de tests commun contrôle. Chaque nœud et chaque relation garde la liste des chunks d'où il vient ; supprimer une
source retire sa seule contribution.
**Écarts** : LadybugDB demande une bibliothèque native à télécharger ; il est affiché « Unavailable » et ne peut pas être choisi (TD-RAG-05).
Grafeo est fixé à 0.5.42, dernière version compatible avec Rust 1.88.
**Dépendances ajoutées** : `redb` 2.6 (MIT ou Apache-2.0), `petgraph` 0.8 (MIT ou Apache-2.0), `grafeo` 0.5.42 (Apache-2.0), `neo4rs` 0.8 (MIT).

## VF-ADR-23 — Vue Graphe dans un second module WASM

**Statut** : Acceptée.
**Décision** : le dessin (`vibeflow-graph-view`, `egui_graphs` sur un canvas WebGL) est un module WASM à part, chargé à la première ouverture de
la vue. La page garde les données, les filtres et les panneaux ; le module dessine et signale le nœud choisi.
**Raison** : `egui` et ses polices alourdiraient le chargement de toutes les pages.
**Conséquences** : 300 nœuds au premier chargement, puis la suite à la demande. Au-delà de 5 000 nœuds, les
positions restent fixes et seules les relations du nœud choisi sont tracées ; la simulation s'arrête aussi dès qu'une étape dépasse 60 ms.
**Dépendances ajoutées** : `eframe` 0.33 et `egui_graphs` 0.29 (MIT ; `eframe` aussi Apache-2.0), dernières versions compatibles avec Rust 1.88.

## VF-ADR-24 — Bases vectorielles externes : la base garde les vecteurs, VibeFlow garde la liste

**Statut** : Acceptée.
**Décision** : `vibeflow-vectorstores` écrit, supprime et cherche dans dix-sept bases derrière une interface commune (les neuf dernières : VF-ADR-51) : Chroma, Elasticsearch, Milvus,
OpenSearch, Pinecone, Postgres (pgvector), Qdrant et Weaviate. La table `document_store_vector` garde une ligne par chunk écrit, sans son
vecteur. Elle joue le rôle du record manager d'origine : seuls les chunks nouveaux ou modifiés sont envoyés, et les anciens sont supprimés. Il n'y a
donc pas de nœud « Record Manager » à régler. La base rend des identifiants ; le texte et la provenance viennent toujours de VibeFlow, si bien
que la recherche hybride, les citations et le graphe fonctionnent de la même façon.
**Partage d'une collection** : chaque point porte l'identifiant de son store (`vibeflow_store`) et chaque recherche filtre dessus.
**Pannes** : l'identifiant d'un point est calculé, une écriture peut donc être rejouée. Un loader est supprimé même si la base ne répond pas ; ses
chunks ne sont plus trouvés, et l'upsert suivant les retire de la base. Une collection effacée par un tiers est réécrite. Un changement de
collection supprime les vecteurs de l'ancienne, ou signale qu'ils y restent.
**Écarts avec l'original** : la dimension est déduite du modèle ; le cosinus est la distance par défaut partout (L2 à l'origine pour
Elasticsearch et OpenSearch) ; les redirections HTTP sont refusées, car elles transmettraient la clé ; Pinecone demande un index déjà créé ; une
collection remplie par un autre outil ne peut pas être interrogée. Absents : MMR, certificats client de Milvus, gRPC de Weaviate, « File
Upload » et « Additional Configuration » de Postgres.
**Raison** : des appels HTTP directs évitent huit bibliothèques clientes. Seule PostgreSQL demande un pilote.
**Dépendances ajoutées** : aucune nouvelle bibliothèque, la partie PostgreSQL de `sqlx` 0.8 (MIT ou Apache-2.0) est activée.

## VF-ADR-25 — Utilisateurs, rôles et workspaces : personne ne donne plus de droits qu'il n'en a

**Statut** : Acceptée. Écrit d'après les spécifications seulement (règle R2).
**Décision** : les droits sont relus dans la base à chaque requête (`auth.rs::load_user`). Un changement de rôle, un retrait ou une désactivation
s'applique donc à la requête suivante, sans attendre une nouvelle connexion. Le propriétaire de l'organisation a tous les droits et appartient à
tous les workspaces partagés. Les autres personnes :

- n'agissent que dans leurs workspaces, les autres répondant 404 ;
- ne créent, ne modifient, ne donnent et ne retirent que des rôles dont elles ont elles-mêmes toutes les permissions ;
- ne peuvent agir ni sur le propriétaire ni sur leur propre compte.

**Rôles généraux** : `owner`, `member` et `personal workspace` ne se modifient pas. Les deux derniers ne donnent jamais de droit
d'administration (utilisateurs, rôles, SSO, journaux, workspaces), même si une base existante les y inscrit.
**Invitations** : seul le condensé du jeton est enregistré. Le lien sert une fois, expire, et ne permet pas de changer le mot de passe d'un compte déjà
ouvert. Sans serveur SMTP, il est montré une seule fois à la personne qui invite ; avec SMTP, il n'est pas montré.
**Workspaces personnels** : personne d'autre n'y entre, pas même le propriétaire de l'organisation.
**Partage** : un credential ou un template partagé est utilisable ailleurs, mais ne se lit, ne se modifie et ne se supprime que chez lui.
**Suppression d'un workspace** : refusée pour « Default Workspace », pour le workspace ouvert et tant qu'un autre membre y reste. Elle efface les
données et les fichiers de VibeFlow, jamais les dossiers de travail de l'utilisateur.

**Écarts avec l'original** :

| Original | VibeFlow | Raison |
|---|---|---|
| Supprimer un rôle attribué retire aussi les personnes | refusé (409) | pas de perte d'accès silencieuse |
| « Inactive » envoie un état que le serveur refuse | accepté, et ferme toutes les sessions | défaut de l'original |
| Un compte invité reçoit toujours un workspace personnel | case à cocher, décochée | un agentflow peut exécuter des commandes sur le serveur |
| Nom de rôle en double possible | refusé, sans tenir compte des majuscules | évite de donner le mauvais rôle |
| `workspace:view` montre tous les workspaces | seulement ceux de la personne | cloisonnement |

**Limite** : les workspaces séparent ce que les personnes voient, pas ce que les programmes peuvent lire. Un agent qui possède des outils de
fichiers ou de commandes agit avec les droits du serveur, et peut atteindre les données des autres workspaces (TD-SKILL-01).

## VF-ADR-26 — Images envoyées aux modèles : l'historique garde une référence, jamais le contenu

**Statut** : Acceptée.
**Décision** : le réglage « Allow Image Uploads » d'un modèle décide de tout : le bouton du chat, ce que l'API accepte et ce que le modèle reçoit.
L'image est enregistrée avec les fichiers de la conversation. Les messages, les traces et les exécutions en attente ne contiennent que
`{mime, file}` ou `{mime, url}`. Le contenu est lu et encodé juste avant l'appel du modèle (`model.rs::load_images`).

**Conséquences** :

- la base et les traces restent légères, et supprimer la conversation supprime les images ;
- un modèle relit les images des questions précédentes de la conversation, une seule fois chacune ;
- un modèle sans le réglage reçoit le texte seul, même si un autre modèle du flow voit l'image ;
- une image effacée entre-temps est remplacée par une phrase qui le dit, sans faire échouer l'exécution.

**Contrôles** : PNG, JPEG, GIF et WebP, 5 Mo au plus. L'extension, le type déclaré et les premiers octets doivent s'accorder. Une adresse doit
être en `http` ou `https` ; VibeFlow ne la télécharge pas, il la transmet au fournisseur.
**Lecture dans le ChatBot** : une balise `<img>` ne peut pas envoyer l'en-tête de l'interface. La route
`GET /chatbot/sessions/:id/attachments/:attachment` accepte donc la session seule, en lecture, et ne répond qu'au propriétaire de la conversation.

**Écart avec l'original** : un flow dont aucun modèle n'accepte les images refuse la requête avec un message, au lieu d'ignorer l'image.

## VF-ADR-27 — Documents joints au chat : le texte est extrait une fois et reste connu

**Statut** : Acceptée.
**Décision** : le texte des PDF et des DOCX est extrait par le serveur avec les lecteurs des Document Stores (`vibeflow-rag`), puis ajouté à la question
sous la forme `<doc name='…'>…</doc>` (`uploads.rs`). Il est gardé dans le dossier `.text` de la conversation, qu'aucune adresse n'atteint.
Les questions suivantes le redonnent au modèle depuis l'historique. Les messages enregistrés ne contiennent que le nom du fichier.

**Conséquences** :

- le modèle garde le document en tête, comme pour les images (VF-ADR-26), tant que la mémoire du nœud est activée ;
- un long document occupe du contexte à chaque question ; pour de gros volumes, les Document Stores restent préférables ;
- un document trop long pour le modèle n'est pas coupé en silence : le fournisseur répond par son erreur.

**Protection** : 10 Mo par fichier, 10 fichiers par envoi, deux lectures à la fois, deux minutes d'attente au plus. Un fichier qui fait échouer son
lecteur donne un message, sans arrêter le serveur.
**API** : `POST /attachments/:chatflowId/:chatId` rend le texte, que le client renvoie dans `uploads` (`file:full`), comme dans l'original. Elle suit
les mêmes règles d'accès que la prédiction publique et exige « File upload ». Un texte qui diffère du document enregistré est gardé sous un autre nom.

## VF-ADR-28 — Excel et PowerPoint : lecture directe, sans Office

**Statut** : Acceptée.
**Décision** : `vibeflow-rag/src/office.rs` lit les DOCX, XLSX et PPTX. Les classeurs passent par `calamine` (MIT, prévue par la spécification) ; les
présentations sont lues avec `zip` et `quick-xml`, déjà présents.

**Forme du texte** :

- Document Stores : un document par ligne de classeur (`en-tête: valeur`, comme les CSV) et un par diapositive, avec les notes de l'orateur. L'en-tête
  est la première ligne de la feuille qui a plus d'une cellule ; une ligne de titre placée au-dessus reste un document à part.
- Chat : un tableau Markdown par feuille, pour que le modèle voie les colonnes ensemble.
- Les dates sont écrites `AAAA-MM-JJ`. Une formule donne sa valeur enregistrée, ou son texte si elle n'a jamais été calculée.

**Protection** : la taille décompressée est mesurée avant la lecture (150 Mo au plus), car celle qu'annonce le fichier peut être fausse. Les cellules sont
lues une à une (un million au plus) : une seule cellule au bout d'une feuille ferait sinon réserver toute la grille en mémoire.

## VF-ADR-29 — Pages de PDF dessinées pour les modèles qui lisent les images

**Statut** : Acceptée (révisée le 18 décembre 2026 : `hayro` remplace la lecture des images contenues dans les pages).
**Contexte** : la spécification demande de rendre les pages en PNG à 150 dpi avec `pdfium-render` et de les envoyer à un modèle qui lit les images,
pour les PDF scannés et avec l'option « Use page images » (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §3, §5). `pdfium-render` a besoin de la
bibliothèque native PDFium, à télécharger et à livrer pour chaque système.
**Décision** : les pages sont dessinées par `hayro` 0.10 (MIT ou Apache-2.0), écrit en Rust sans code `unsafe`, compilé avec l'application : aucun
fichier à télécharger. `vibeflow-rag/src/render.rs` dessine une page à 150 dpi (1 754 pixels au plus pour le plus grand côté), ignore une page
blanche et donne une image JPEG de qualité 85, en gris si la page n'a pas de couleur : bien plus légère qu'un PNG pour une page scannée.
`hayro` lit les images JPEG, JPEG 2000, JBIG2 et fax, et les pages dessinées sans texte. Ses polices standard (Foxit, BSD) et les tables de
caractères d'Adobe (BSD) sont citées dans NOTICE.

**Quelles pages** : celles qui n'ont pas de texte ; toutes avec « Use page images » (`usePageImages` du chargeur, seulement pour « Pdf File » et
avec un modèle de résumé ou d'extraction).

**Où elles vont** :

- Document Stores : avec le texte de leur segment au modèle de résumé ou d'extraction s'il accepte les images (« Allow Image Uploads »), sinon
  « No vision model configured for scanned PDF ». 200 pages dessinées au plus par fichier ; elles font partie du contenu suivi (version de la
  source). Avec « Use page images », la liste ne propose que les modèles qui lisent les images
  (`/document-store/components/chatmodels?images=true`) et un modèle sans « Allow Image Uploads » est refusé à l'enregistrement.
- Chat : les pages sans texte sont jointes au message comme des images (`<nom> - page <n>.jpg`), avec une mention dans le texte du document ;
  20 pages au plus. Le flow doit accepter les images ; sinon, un message le dit. Elles restent dans l'historique (VF-ADR-26).

**Limites** : le dessin se fait sur le processeur ; il est plus lent dans la construction de débogage. Les pages ne sont pas rendues en PNG comme
l'écrit la spécification, mais en JPEG.

## VF-ADR-30 — Évaluations exécutées dans le serveur

**Contexte.** Les fiches 12 à 14 décrivent des jeux de données, des évaluateurs et des évaluations. Dans
l'original, l'évaluation rappelle l'API de prédiction du serveur par HTTP et lit les métriques dans une
table en mémoire remplie par des traceurs LangChain. La règle VibeFlow (04_EVOLUTIONS, ligne 11)
n'évalue que les agentflows.

**Décision.**
- Les rubriques sont offertes par cette édition (R4) : plus de 403, les permissions de rôle s'appliquent.
- L'évaluation appelle `run_prediction` directement, en tâche de fond (`tokio::spawn`), une ligne après
  l'autre et un flow après l'autre, en prédiction interne de type `EVALUATION` : un flow protégé par une
  clé d'API n'en demande pas (CA-14-5), et les messages restent hors des conversations.
- Les métriques viennent des données d'exécution de chaque nœud de modèle (`timeMetadata`,
  `usageMetadata`) : latence des modèles, jetons, détail par nœud (`nested_metrics`). La latence de l'API
  et celle du flow sont la même mesure, faute d'appel HTTP.
- Les coûts viennent de `assets/models/prices.json`, extrait de `models.json` (Apache 2.0, NOTICE)
  par `scripts/gen_prices.py`.
- Le type `llm` dépend des évaluateurs choisis et d'un modèle, pas d'un credential : un modèle Ollama n'en
  a pas. Le modèle est choisi comme dans les Document Stores (`{name, config}` dans `llmConfig`), les
  champs `llm`, `model` et `credentialId` de l'original restent acceptés. La note est lue en sortie
  structurée (schéma JSON construit depuis `outputSchema`).
- Une évaluation `pending` au démarrage passe en `error` (« The server stopped before the end of the
  evaluation »). Les lignes d'une exécution reçoivent des dates croissantes pour garder l'ordre du jeu.
- Écarts : la vérification JSON lit la réponse telle quelle (l'original la met d'abord en minuscules, si
  bien que `TRUE` y est du JSON valide) ; les moyennes sont des nombres et non des textes ; la page de
  résultats se relit toutes les 3 s pendant l'exécution.

**Conséquences.** Pas de file ni de reprise : une évaluation interrompue doit être relancée (« Re-run »).


## VF-ADR-31 — Métriques et traceurs écrits sans SDK

**Contexte.** L'original expose des compteurs Prometheus ou OpenTelemetry (`ENABLE_METRICS`) et envoie
la trace de chaque exécution aux services choisis dans « Analytics » (LangSmith, Langfuse, Lunary,
LangWatch, Arize, Phoenix, Opik) par les callbacks LangChain et les SDK de ces services. Aucun de ces
SDK n'existe en Rust ; les crates OpenTelemetry tireraient une pile gRPC (tonic, prost) pour quelques
messages.

**Décision.**
- Module `vibeflow-api::observe` : compteurs en mémoire (`metrics.rs`), texte Prometheus, OTLP écrit à la
  main (`otlp.rs` : protobuf, JSON, gRPC par HTTP/2 avec `reqwest`, fonction `http2` activée, déjà
  présente dans le cache local), trace d'une exécution (`trace.rs`) et un format par service
  (`tracers.rs`), d'après les API publiques d'ingestion.
- La trace est construite à la fin de l'exécution : un `EventSink` intermédiaire note l'heure des
  événements `nextAgentFlow` (début et fin de chaque nœud) et garde le dernier
  `agentFlowExecutedData`. Il n'est posé que si le flow a un service actif ou si `LANGSMITH_TRACING` est
  vrai. L'envoi part en tâche de fond : un service injoignable écrit un avertissement dans le journal et
  ne change jamais la réponse.
- Trace : une racine (nom du flow, question, réponse, erreur), un enfant par appel de modèle (nœud LLM,
  Agent, Condition Agent : messages, réponse, modèle, jetons) et un enfant par outil appelé.
- Les noms des compteurs et des étiquettes sont ceux de l'original (R3), sauf la jauge de version et les
  mesures du processus, préfixées `vibeflow_` (R6). `/api/v1/metrics` demande un compte ou une clé d'API.
  L'étiquette `path` de `http_requests_total` est la route (`/api/v1/chatflows/{id}`) et non l'adresse,
  pour ne pas créer une série par identifiant ; une requête refusée avant le routage (401, 403, 429) porte `refused`,
  une adresse inconnue `unmatched`.
- Les identifiants Lunary et Phoenix, absents de l'annexe des credentials, sont ajoutés par
  `scripts/gen_node_catalog.py`.

**Écarts.** Arize reçoit l'OTLP en HTTP protobuf (`/v1/traces`) et non en gRPC ; un outil prend la durée
de l'agent qui l'appelle, faute d'heure propre dans les données d'exécution ; `overrideConfig.analytics`
n'est pas lu ; seules les requêtes `/api/…` sont mesurées.

**Conséquences.** Les formats sont vérifiés contre des serveurs locaux qui gardent ce qu'ils reçoivent,
**jamais contre les services réels**.

## VF-ADR-32 — Questions de relance générées par la fabrique de modèles commune

**Contexte.** Les Follow-up Prompts de l'original appellent, après chaque réponse, un des 7 fournisseurs
(Anthropic, Azure OpenAI, Gemini, Groq, Mistral, OpenAI, Ollama) avec le SDK de chacun, puis lisent
`{"questions": [...]}`.

**Décision.**
- La configuration garde la forme de l'original : colonne `followUpPrompts`
  (`{status, selectedProvider, <fournisseur>: {credentialId, modelName, baseUrl, prompt, temperature}}`)
  et `chatbotConfig.followUpPrompts.status`, enregistrées ensemble depuis le dialogue de configuration.
- Le modèle est construit par `vibeflow_llm::create_chat_model` (clé `ollama` → nœud `chatOllama`) et
  interrogé en sortie structurée (schéma JSON `questions`), avec les reprises sur erreur temporaire des
  Document Stores.
- Les questions sont enregistrées dans `chat_message.followUpPrompts`, renvoyées en texte JSON dans la
  réponse et en liste dans l'événement `metadata` ; les deux chats (canevas et ChatBot) les affichent sous
  la dernière réponse.

**Écarts.** Un échec de la génération est écrit dans le journal et la réponse part sans relances
(l'original fait échouer la prédiction) ; le texte par défaut de l'instruction est réécrit (R3) ; le
modèle Ollama proposé par défaut est celui de VibeFlow (`qwen3.5:9b-q4_K_M`) ; Ollama ne reçoit pas
l'obligation d'exactement trois questions.

## VF-ADR-33 — Speech to Text par les services d'origine, sans moteur local

**Contexte.** L'original transcrit un enregistrement du chat avec un des 5 services réglés dans
`chat_flow.speechToText` (OpenAI Whisper, Assembly AI, LocalAI STT, Azure Cognitive Services, Groq Whisper),
puis le texte devient la question. La fiche 29 ajoute au ChatBot un bouton Recorder qui place la transcription
dans la zone de saisie, et prévoit un moteur local `whisper-rs`.

**Décision.**
- Module `vibeflow-api::stt` (pas de crate `vibeflow-stt` séparée : un seul appelant, cinq appels HTTP) ;
  réglages de la forme d'origine, un seul fournisseur allumé, `none` pour éteindre.
- Prédiction : un envoi `type: "audio"` (ou `audio/webm|mp4|ogg`) est transcrit avant l'exécution ; le texte
  devient la question (réponse `question`, métadonnée du flux, historique) et l'enregistrement est gardé avec
  la conversation (`stored-file`).
- ChatBot : `GET /chatbot/stt-engines?agentflowId=` et `POST /chatbot/transcribe` (multipart `audio`,
  `agentflowId`, `language?`) ; le texte est relu dans la zone de saisie avant l'envoi.
- Interface : Settings → **Speech to Text** dans le canevas ; enregistrement par `MediaRecorder` (webm/opus,
  sinon ogg ou mp4), 5 minutes au plus, partagé par le chat du canevas et le ChatBot.
- Chaque fournisseur lit un `baseUrl` facultatif (affiché seulement pour LocalAI) : passerelle, ou faux service
  local pour les tests.

**Écarts.** Pas de moteur local `whisper-rs` (il faut une chaîne C++ et un modèle à télécharger : TD-STT-01) ;
un enregistrement reçu sans fournisseur allumé est refusé (400) au lieu de partir avec une question vide ; un
enregistrement sans parole est refusé (400) ; délai de 60 s par transcription ; 25 Mo au plus.

## VF-ADR-34 — Text to Speech par OpenAI et Eleven Labs, audio en flux

**Contexte.** L'original lit une réponse à voix haute avec un des 2 services réglés dans `chat_flow.textToSpeech`
(OpenAI TTS, Eleven Labs TTS) : bouton haut-parleur sur chaque réponse, lecture automatique facultative, audio
envoyé en morceaux base64 (`tts_start`, `tts_data`, `tts_end`, `tts_abort`).

**Décision.**
- Module `vibeflow-api::tts` ; réglages de la forme d'origine `{<provider>: {status, credentialId, voice,
  autoPlay}}`, un seul fournisseur allumé, `none` pour éteindre.
- Routes d'origine : `POST /text-to-speech/generate` (flux d'événements ; réglages du flow avec `chatflowId`, ou du
  corps pour l'essai du dialogue), `POST /text-to-speech/abort`, `GET /text-to-speech/voices`. Les erreurs de
  `generate` arrivent en événement `tts_error`, comme dans l'original.
- Lecture automatique : dans le flux d'une prédiction, la réponse est lue avant sa métadonnée ; un échec ne
  donne que `tts_end` (la réponse est déjà donnée).
- Appels : OpenAI `POST {base}/audio/speech` (`gpt-4o-mini-tts`, MP3) ; Eleven Labs
  `POST {base}/v1/text-to-speech/{voice}/stream` (`eleven_multilingual_v2`) et `GET {base}/v2/voices`
  (`voice_type=default`, `category=premade`). Morceaux de 8 Kio au plus, au fil de l'arrivée.
- Interface : Settings → **Text to Speech** dans le canevas (voix, lecture automatique, essai de la voix) ; bouton
  « Read aloud » sur les réponses du chat du canevas et du ChatBot. Le navigateur joue l'audio pendant qu'il
  arrive (Media Source) ; sans Media Source pour le MP3, il le joue une fois reçu en entier.
- `isTTSEnabled` est donné par `GET /public-chatbotConfig/:id` (comme l'original) et aussi par
  `GET /chatflows-uploads/:id`, que le chat lit déjà.

**Écarts.**
- Chaque fournisseur accepte en plus une **Base URL** et un **Model** facultatifs (passerelle, serveur
  compatible, ou faux service local pour les tests).
- `generate` sans `chatflowId` (réglages dans le corps) demande une session avec le droit de modifier les flows.
  Un visiteur sans session ne lit que les réponses d'un flow public, avec les mêmes contrôles d'origine et de clé
  d'API que la prédiction.
- Pas de cadence imposée aux morceaux (l'original attend 20 à 40 ms entre deux) ; la génération s'arrête si le
  client se déconnecte.
- Le dialogue joue l'essai dans un lecteur audio du navigateur au lieu d'une forme d'onde dessinée.
- Le ChatBot reçoit aussi le bouton de lecture (la fiche 29 ne le prévoit pas) ; il n'y a pas de lecture
  automatique dans le ChatBot.
- La phrase d'essai nomme VibeFlow.
- La politique de sécurité des pages autorise `media-src 'self' blob:` : le son reçu en morceaux est joué depuis une
  adresse créée par la page. Aucune source extérieure n'est ajoutée.

## VF-ADR-35 — « Retry as New Branch » dans le ChatBot

**Contexte.** La fiche 29 prévoit le bouton désactivé en version 1 et décrit la branche pour plus tard : un message
enfant de `parent_message_id` dans une nouvelle `branch_id`, dont la mémoire reçoit l'historique de la branche. Les
colonnes existaient déjà.

**Décision.** La fonction est livrée au lieu d'un bouton désactivé (la mission refuse les boutons sans action).
- La branche principale porte l'id de la session. La première question d'une autre branche pointe vers la question
  d'origine par `parent_message_id` ; les questions de la branche principale n'ont pas de parent.
- Une branche se lit ainsi : les messages qui précèdent la question d'origine dans sa branche, puis ses propres
  messages. Relancer une question qui ouvre déjà une branche part de la même question d'origine.
- `POST /chatbot/messages/:id/retry {mode: "branch"}` ; `GET .../messages?branchId=` et `POST .../messages
  {branchId}`. Sans `branchId`, la branche du dernier message est prise. Chaque question qui a des versions porte
  `branches: {index, ids}`.
- Mémoire : les exécutions avant la question sont recopiées avec `sessionId` = id de la branche ; `chatId` reste la
  session, pour que les fichiers joints soient retrouvés. La suppression de la session efface les deux.

**Écarts.**
- Le bouton est sur chaque question (icône générique), pas dans un menu « Retry ▾ ».
- Le sélecteur « < 1/2 > » d'une question change de branche entière ; il est désactivé pendant une exécution.
- Une branche ne peut pas être supprimée seule.


## VF-ADR-36 — Outils de recherche et de lecture du web

**Contexte.** Le catalogue n'offrait aux agents ni recherche web ni lecture de sites. Des templates livrés utilisent
pourtant Google Custom Search, BraveSearch, Arxiv et Web Scraper Tool.

**Décision.** Douze outils dans `vibeflow-tools-native/src/web.rs` : Tavily, BraveSearch, Serper, Serp API, SearchApi,
Exa, Google Custom Search, SearXNG, WolframAlpha, Arxiv, Web Scraper et JSON Path Extractor. Les nœuds gardent les noms,
les réglages et les credentials de l'original, pour que les flows importés fonctionnent.
- Le serveur déchiffre le credential choisi dans la configuration de l'outil et le donne à l'outil. La clé ne va ni à
  l'interface, ni au modèle. Les erreurs de réseau sont écrites sans l'adresse, car certains services y mettent la clé.
- Le Web Scraper réutilise le lecteur de pages de `vibeflow-rag` ; Arxiv lit les PDF avec `pdf-extract`, déjà présent.

**Écarts.**
- Chaque outil a son propre nom de fonction (`serper_search`, `serpapi_search`…) : un agent peut en recevoir plusieurs.
- La réponse est un JSON réduit aux champs utiles (titre, adresse, extrait, réponse directe).
- Arxiv : « Use Legacy Build » est absent (réglage propre à la bibliothèque PDF de l'original).
- Web Scraper : tout le texte de la page est rendu, pas seulement ses paragraphes ; jamais d'autre site que celui de
  l'adresse ; 1000 pages au plus, même sans limite.
- JSON Path Extractor : chemins `a.b[0]['c']`, sans filtres ni jokers.

## VF-ADR-37 — Fournisseurs d'embeddings et de modèles de chat

**Contexte.** Le catalogue offrait 21 modèles de chat et 4 embeddings. Il manquait les grands clouds (AWS, Google Cloud,
IBM) et la plupart des services d'embeddings.

**Décision.** Huit modèles de chat (Cohere, HuggingFace, Cloudflare Workers AI, Baidu, NeMo Guardrails, IBM Watsonx, Google
Vertex AI, AWS Bedrock) et douze embeddings (Azure OpenAI, Cohere, Jina, LocalAI, Mistral, Together, Voyage, HuggingFace,
IBM Watsonx, Baidu, AWS Bedrock, Vertex AI) dans `vibeflow-llm`, sans SDK de fournisseur (ADR-06).
- Ce qui parle comme OpenAI passe par l'adaptateur existant. `aws.rs` signe les requêtes (Signature Version 4), prend les clés
  temporaires d'un rôle (STS) et lit le format binaire d'AWS ; `google.rs` signe pour le compte de service ;
  `watsonx.rs` échange la clé IAM. Les jetons restent en mémoire jusqu'à cinq minutes avant leur fin.
- Seule dépendance ajoutée : `crc32fast` (MIT ou Apache-2.0), qui était déjà compilée pour d'autres bibliothèques.
- Embeddings : les textes partent par paquets de la taille acceptée par le service, quatre appels à la fois. Un nombre de
  vecteurs différent du nombre de textes est une erreur, car les suivants seraient décalés.
- Le JSON du compte de service est un champ masqué, et une erreur ne répète jamais son contenu. La région et le projet sont
  contrôlés : ils font partie de l'adresse qui reçoit la clé.
- Bedrock : beaucoup de modèles n'existent que derrière un « inference profile ». Quand AWS refuse pour cette raison, le nom
  est essayé avec le préfixe de la région (`eu.`, `us.`…), puis gardé un jour.

**Écarts.**
- Baidu : le credential demande la clé d'API de Qianfan v2 (`bce-v3/…`), pas « Access Key » et « Secret Key ». L'échange de
  ces deux clés n'est pas décrit dans la documentation lue. « Penalty Score » est absent.
- AWS : un credential est obligatoire ; les clés de l'environnement ou de la machine du serveur ne sont pas utilisées, car
  tous les utilisateurs du serveur en profiteraient. Même règle pour Google Cloud. « Max Tokens to Sample » est vide par
  défaut au lieu de 200, qui coupait les réponses. Embeddings : modèles Titan et Cohere seulement.
- Watsonx : « N », « Log Probs », « Max Retries » et « Max Concurrency » sont absents.
- NeMo Guardrails : réponse d'un seul bloc, sans outils (refus avec un message).
- Bedrock et Vertex AI refusent une image donnée par son adresse.
- Des réglages étaient affichés sans effet et agissent maintenant : « Batch Size », « Strip New Lines », « Dimensions »,
  « Timeout » et « BaseOptions » d'OpenAI Embeddings, « Strip New Lines » de Gemini, « Number of GPU » et « Number of Thread »
  d'Ollama, « Thinking Budget » de ChatGoogleGenerativeAI. « Thinking Level » est ajouté.
- Valeurs par défaut : le canevas les montrait sans les enregistrer, donc le fournisseur ne les recevait pas (température,
  modèle…). Elles sont maintenant enregistrées quand un modèle ou un outil est choisi, comme dans l'original. Un flow plus
  ancien reste tel quel, sauf le modèle : s'il manque, le serveur prend celui du catalogue. Pour ses autres réglages, choisir
  de nouveau le modèle les enregistre.
- Les nœuds LlamaIndex, dépréciés dans l'original, ne sont pas repris.

## VF-ADR-38 — Chargeurs de documents des services

**Contexte.** Les Document Stores ne lisaient que des fichiers, un dossier, un texte et des pages web simples.

**Décision.** Vingt-cinq chargeurs de plus, soit 37, dans `vibeflow-rag`, sans SDK de fournisseur (ADR-06).
- Fichiers : Microsoft Word, EPUB (`epub.rs`), dossier Notion exporté.
- Services : `services/web.rs` (API Loader, Brave Search, SerpApi, SearchApi, FireCrawl, Spider, Apify, Oxylabs, GitBook),
  `services/work.rs` (Airtable, Confluence, Figma, GitHub, Jira, Notion), `services/storage.rs` (S3, Google Drive, Google
  Sheets, Unstructured). La signature des demandes à S3 est dans `vibeflow-llm/src/aws.rs`.
- Custom Document Loader : le serveur exécute la fonction dans la sandbox JavaScript des outils, avec la même limite de temps.
- Le credential déchiffré est donné à part, jamais dans la configuration du chargeur. Il ne part que vers le serveur choisi :
  une redirection vers un autre serveur est refusée, et un lien de page suivante ne donne que ses paramètres. Une erreur ne
  répète ni la clé ni l'adresse.
- Une demande refusée par un service occupé (429 ou 5xx) est refaite, après le délai qu'il indique.
- Limites : 10 000 éléments, 5 000 fichiers d'un dépôt GitHub, 10 Mo par fichier GitHub, 50 Mo par réponse, 30 minutes pour un
  parcours de site.

**Écarts.**
- FireCrawl : l'API v2 n'a plus d'adresse « extract » ; ce mode passe par « scrape » avec un format JSON. Le champ
  « Language » n'existe plus dans cette version.
- Jira Cloud : nouvelle recherche `/search/jql` ; un serveur Jira passe par l'API 2. Confluence Cloud : API v2.
- Brave Search, SerpApi et SearchApi : un document par résultat. Airtable et Google Sheets : un document par ligne.
- S3 : la clé est toujours un credential ; les fichiers sont lus par les lecteurs de VibeFlow, sans passer par Unstructured,
  dont la clé serait restée en clair dans la configuration.
- API Loader : le certificat est collé en texte au lieu d'un fichier.
- GitHub : un dépôt trop grand pour une seule liste est refusé avec un message, plutôt que lu en partie.
- Non repris : « Document Store » et « VectorStore To Document », propres à l'ancien canevas. Playwright et Puppeteer sont
  venus ensuite (VF-ADR-51).

## VF-ADR-39 — Outils Gmail et Slack

**Contexte.** Les agents ne pouvaient écrire dans Gmail ou Slack que par le nœud HTTP ou un outil JavaScript.

**Décision.**
- `gmail` (catégorie Tools, `vibeflow-tools-native/src/gmail.rs`) : 24 fonctions, une par action choisie, avec les noms et les
  champs d'origine. Une valeur écrite sur le nœud l'emporte toujours sur celle du modèle, et le modèle ne voit plus l'argument :
  un flow peut ainsi fixer le destinataire.
- `slackMCP` (catégorie MCP Servers). Le credential décide : avec un jeton de bot, huit outils en Rust dans le serveur
  (`slack.rs`), mêmes noms et arguments que le serveur de référence, sans Node.js ; avec un compte OAuth2, le serveur MCP de
  Slack (`https://mcp.slack.com/mcp`).
- Le jeton déchiffré reste dans le serveur, n'est envoyé qu'au service (aucune redirection suivie) et n'apparaît dans aucune
  réponse ni erreur. Un identifiant Gmail est contrôlé avant d'entrer dans une adresse ; une valeur d'en-tête ne peut pas en
  ajouter une autre.
- Un nœud Tool exécute toutes les actions choisies, l'une après l'autre, avec les mêmes arguments. Sa liste contient aussi les
  serveurs MCP ; celle d'un agent les garde à part.
- `separate_mcp_servers` déplace les serveurs MCP placés dans `agentTools` par l'application d'origine vers `agentMcpServers`, à l'ouverture
  dans l'éditeur et à l'import, avec un message. Un flow non déplacé s'exécute quand même.
- `GMAIL_API_URL` et `SLACK_API_URL` changent l'adresse des services (point d'accès privé, Slack pour les administrations). Les
  tests s'en servent pour ne jamais appeler les vrais services.

**Écarts.**
- Un message Gmail est rendu lisible (en-têtes utiles, texte, noms des pièces jointes) au lieu de la réponse brute en base64.
  Les réponses de Slack sont réduites aux champs utiles.
- « Update Draft » garde les champs non donnés et la conversation. Un brouillon qui a des pièces jointes est refusé : l'API
  remplace tout le message et les perdrait.
- « Update Label » ne change que ce qui est donné. Gmail n'accepte qu'une palette de couleurs : la plus proche est prise.
- Un courriel sans balise HTML part en texte simple ; l'original envoyait tout en HTML et perdait les retours à la ligne.
- « Delete Message » et « Delete Thread » demandent le droit `https://mail.google.com/`, absent des droits par défaut. L'erreur
  le dit, et la corbeille marche sans lui.
- La spécification place `slackMCP` de « Workplace Chat » dans un agent (CA-TOOL-2). Ce modèle l'emploie en fait dans un nœud
  Tool, où il reste.
- Droits de `slackOAuth2` séparés par des virgules, comme dans la documentation de Slack.

**Limites.** Pas d'envoi de pièces jointes ni de réponse dans une conversation Gmail. Slack demande une adresse de retour en
https : l'autorisation d'un compte Slack n'est pas possible depuis `http://127.0.0.1`. Un jeton de bot n'a pas cette limite.

## VF-ADR-40 — Outils Microsoft Outlook et Microsoft Teams

**Contexte.** Suite de VF-ADR-39 pour les comptes Microsoft. Le modèle « Workplace Chat » demande Teams.

**Décision.**
- `microsoftOutlook` (20 fonctions : calendriers, événements, messages) et `microsoftTeams` (29 : canaux, conversations, messages), dans
  `vibeflow-tools-native`. `microsoft.rs` (devenu `account.rs`, VF-ADR-41) contient ce qui est commun (choix des actions, valeurs du nœud, requêtes à Microsoft
  Graph, pages, erreurs) ; `outlook.rs` et `teams.rs` décrivent les actions. Mêmes noms d'actions et d'entrées que l'original.
- Mêmes règles que Gmail : une valeur du nœud l'emporte et disparaît du schéma ; le jeton ne va qu'à l'adresse configurée, y
  compris pour les pages suivantes ; chaque partie d'une adresse est encodée.
- **Noms de fonctions en double.** Gmail, Outlook et Teams ont tous `send_message` et `list_messages`. Dans un agent, la première
  source garde le nom court et la suivante prend celui de son nœud (`microsoftOutlook_send_message`). Sans cela, l'agent aurait
  écrit avec le premier compte. La règle vaut pour tous les outils, serveurs MCP et bases de connaissances compris.
- `MICROSOFT_GRAPH_API_URL` change l'adresse (cloud d'un État) ; les tests s'en servent aussi.

**Écarts avec l'original.** Dans l'original, les valeurs du formulaire portaient un autre nom que les arguments et n'avaient aucun effet.
- « List Events » avec un début et une fin donne aussi les occurrences des séries (`calendarView`).
- Une heure avec un décalage est convertie en UTC ; sinon le fuseau donné s'applique. Une date illisible est refusée avant l'envoi.
- « Update Event » change aussi les heures et le lieu. Les participants et le texte en sont exclus : Graph remplacerait la liste
  entière et le lien de la réunion en ligne.
- « Update Message » (Teams) change le texte ; l'original envoyait un champ que Microsoft refuse à un compte connecté.
- « Get All Messages » : l'adresse de l'original est réservée aux applications. La liste est construite à partir des 50 conversations
  les plus récentes.
- « Reply to Message » dans une conversation cite le message (`replyWithQuote`) ; l'original envoyait un message ordinaire.
- « Create Chat » ajoute le compte connecté, que Microsoft exige. Un membre se retire avec son adresse ou son identifiant.
- « Delete Message » (Teams) passe par l'adresse documentée, `/users/{id}/chats/…`. Les réactions partent en émoji.
- Pas de valeur par défaut pour le type de conversation, la visibilité d'un canal, le fuseau, le format ni la réaction : une valeur
  inscrite sur le nœud s'impose, et l'agent n'aurait plus pu choisir. Un flow importé garde les siennes.
- Droits demandés réduits à ceux que les actions utilisent.

**Limites.** Pas de pièces jointes. Teams demande un compte professionnel ou scolaire. La plupart des droits sur les canaux demandent
l'accord d'un administrateur ; supprimer une conversation lui est réservé (`Chat.ManageDeletion.All`). Microsoft n'accepte une
adresse de retour en http que pour `localhost` : en local, ouvrir VibeFlow par `http://localhost`, pas par `http://127.0.0.1`.

## VF-ADR-41 — Outils Google Agenda, Drive, Docs et Sheets

**Contexte.** Suite de VF-ADR-39 et 40 pour les autres services d'un compte Google.

**Décision.**
- `googleCalendarTool` (13 fonctions), `googleDriveTool` (14), `googleDocsTool` (9) et `googleSheetsTool` (10), dans `vibeflow-tools-native`. Le code
  commun aux comptes, écrit pour Microsoft, s'appelle maintenant `account.rs` et sert aux six nœuds ; chaque service a son module.
- Mêmes règles que Gmail et Outlook : une valeur du nœud l'emporte et disparaît du schéma ; le jeton ne va qu'à l'adresse
  configurée ; chaque partie d'une adresse est encodée. Un interrupteur actif par défaut (« Send Notification Email », « Single
  Events ») et éteint sur le nœud est aussi un choix : le modèle ne peut pas le rallumer.
- L'identifiant d'un fichier peut être l'adresse affichée par le navigateur. Tout autre texte est refusé avant l'envoi.
- Éditeur, pour tous les outils et modèles : un champ qui apparaît après un choix enregistre la valeur par défaut qu'il affiche.
  Avant, « primary » était affiché sans être envoyé au serveur, et l'agent pouvait écrire dans un autre agenda.
- `GOOGLE_API_URL` remplace l'adresse des quatre services à la fois ; les tests s'en servent.

**Écarts avec l'original.**
- Agenda : une heure sans décalage est lue dans le fuseau de l'agenda (l'original envoyait une heure que Google refuse). « Update
  Event » et « Update Calendar » ne changent que ce qui est donné (`PATCH`) ; l'original remplaçait tout l'événement et effaçait le
  reste. « Delete Event » prévient les participants comme les deux autres actions, et « Send Updates to » permet de ne pas le faire.
- Drive : « Download File » donne le texte des documents Google, d'Office, des PDF et des fichiers texte ; l'original échouait sur les
  documents Google et rendait les autres en binaire. « Create File » fait un document ou une feuille Google à partir d'un texte.
  « Update File » peut déplacer un fichier. Donner la propriété d'un fichier envoie la confirmation que Google exige. Les listes laissent
  la corbeille de côté, sauf si la recherche la nomme. « Max Results », « Order By » et les Drive partagés valent aussi pour le
  contenu d'un dossier.
- Docs : « Get Document » donne les morceaux du document avec leurs positions, au lieu de la réponse entière. Texte, image et tableau
  insérés ensemble se lisent dans cet ordre.
- Sheets : « Range » est aussi proposé pour « Append Values », qui en a besoin. Une seule ligne de valeurs est acceptée.
- Champs retirés là où ils n'ont aucun effet : « Index » pour un document neuf, « Acknowledge Abuse » pour « Get File ». Pas de valeur
  par défaut pour « Index » ni « Sheet Count » : l'agent n'aurait plus pu choisir.
- Droits demandés réduits au nécessaire. Ceux de Drive et de Sheets passent de la lecture à l'écriture ; un credential déjà
  enregistré garde les siens, et la lecture suffit aux chargeurs de documents.

**Limites.** Pas d'envoi de fichiers binaires vers Drive. Docs : insertions dans le premier onglet, sans mise en forme. Les actions de
suppression de Drive sont définitives, comme dans l'original ; la corbeille passe par « Update File ». Tant que l'application Google
est en test, Google coupe la connexion au bout de 7 jours.

## VF-ADR-42 — Outils Jira et Stripe

**Contexte.** Deux services à clé, avec plusieurs actions par nœud, comme les comptes connectés (VF-ADR-39 à 41).

**Décision.**
- `jiraTool` (17 fonctions) et `stripeAgentTool` (20), dans `vibeflow-tools-native` (`jira.rs`, `stripe.rs`), au-dessus de `account.rs`.
  Mêmes règles : une valeur du nœud l'emporte et disparaît du schéma ; la clé ne va qu'à l'adresse configurée, sans suivre de
  redirection ; elle est masquée si le service la répète dans une erreur.
- Jira : l'outil demande au serveur s'il est hébergé par Atlassian (`serverInfo`), sauf pour `*.atlassian.net`. API 3 et texte riche pour
  Jira Cloud ; API 2, texte simple et noms d'utilisateur pour un serveur. Les recherches passent par `/search/jql` sur Cloud :
  l'adresse de l'original y a été retirée.
- Jira : le certificat d'une autorité privée (PEM ou DER) s'ajoute aux autorités connues. Il est enregistré dans le flow ; ce n'est pas
  un secret.
- Stripe : appels directs à l'API, sans la bibliothèque `@stripe/agent-toolkit`, que Stripe déclare abandonnée. La version de l'API est
  fixée (`2026-12-16.endive`) : les champs ne changent pas avec les réglages du compte.
- Stripe : aucune fonction ne prélève ni n'envoie d'e-mail. Une facture est créée en « send_invoice » avec `auto_advance` à faux, à la
  création comme à la finalisation ; une personne l'envoie depuis Stripe. Un montant qui n'est pas un entier est refusé, jamais arrondi.
- `STRIPE_API_URL` remplace l'adresse de Stripe ; les tests s'en servent. L'adresse de Jira est un champ du nœud.

**Écarts avec l'original.**
- Jira : « Issue Key (for Comments) » est proposé pour toutes les actions sur les commentaires, qui en ont toutes besoin. « Transition
  ID » accepte aussi un nom ou un statut, et une erreur donne les transitions possibles. `page` remplace `startAt`, que Jira Cloud n'a plus pour les
  recherches. Une recherche sans projet ni condition est refusée, comme le fait Jira Cloud.
- Jira : « Update User » ne marche que sur un serveur. Jira Cloud n'a pas cette action ; l'outil le dit sans rien envoyer. « Create
  User » sur Cloud n'ouvre aucun produit, qui pourrait être payant, sauf demande.
- Stripe : la case « Balance » n'a plus que « Read ». Stripe ne permet ni de créer ni de changer un solde ; un flow importé qui les a
  cochés garde seulement la lecture. Les fonctions de modification et les listes de liens et de lignes de facture ont été ajoutées pour
  que chaque case cochée ait un effet. Les noms de fonctions de la bibliothèque d'origine n'ont pas pu être vérifiés.

**Limites.** Pas de pièces jointes Jira ni d'écriture des champs ajoutés par une équipe ; le texte envoyé est sans mise en forme. Stripe :
ni remboursements, ni abonnements, ni comptes Connect. Aucun vrai compte essayé.

## VF-ADR-43 — Serveurs MCP du catalogue

**Contexte.** La spécification (`OUTILS_NATIFS_MCP_SKILLS.md` §2.4) demande les 11 serveurs MCP d'origine, dont cinq réécrits en Rust. Restaient Brave
Search, GitHub, PostgreSQL, Sequential Thinking, Browserless, Pipedream, Teradata et Supergateway.

**Décision.**
- Intégrés, sans Node.js : `braveSearchMCP` (`brave.rs`, 8 outils), `postgreSQLMCP` (`query`) et `sequentialThinkingMCP` (`sequentialthinking`), dans
  `servers.rs`. Mêmes noms et mêmes arguments que les serveurs de référence ; l'agent les voit préfixés (`postgreSQL__query`), comme
  les actions de tout serveur MCP.
- Hébergés par leur service, joints par `vibeflow-mcp` : `githubMCP`, `browserlessMCP`, `pipedreamMCP`, `teradataMCP`. Le secret vient du
  credential, reste dans le serveur et ne suit aucune redirection.
- GitHub n'est pas réécrit : l'application d'origine 3.1.4 emploie déjà le serveur hébergé par GitHub, sans Node.js, avec des dizaines d'outils tenus à
  jour. Écart avec la spécification, qui le range parmi les cinq.
- `supergatewayMCP` n'existe pas, comme le veut la spécification : `separate_mcp_servers` le remplace par `customMCP` avec la même adresse
  ou la même commande (`--sse`, `--streamableHttp`, `--stdio`, `--header`, `--oauth2Bearer`), à l'ouverture et à l'import.
- PostgreSQL, lecture seule en trois couches : seules SELECT, WITH, VALUES, TABLE, SHOW et EXPLAIN sont acceptées ; la requête est préparée,
  donc unique (rien ne peut suivre pour finir la transaction) ; elle s'exécute dans une transaction `READ ONLY` où une première requête a
  déjà eu lieu, ce qui interdit de la rouvrir en écriture. Durée limitée à 60 s, lignes lues jusqu'à `NATIVE_TOOLS_MAX_OUTPUT`.
- Moteur : les variables de la configuration d'un outil ou d'un serveur MCP d'un agent sont remplacées, comme dans l'original et comme
  dans un nœud Tool. Un champ qui contient du JSON (« MCP Server Config ») garde sa structure : une question ne peut pas y ajouter une commande.
- `BRAVE_API_URL`, `GITHUB_MCP_URL`, `BROWSERLESS_MCP_URL`, `PIPEDREAM_MCP_URL` et `PIPEDREAM_API_URL` remplacent les adresses (instance privée) ; les
  tests s'en servent. `BRAVE_API_URL` vaut aussi pour l'outil « BraveSearch API ».

**Écarts avec l'original.**
- Une erreur de connexion s'affiche dans « Available Actions », au lieu de « No Available Actions ».
- Brave : `brave_answers` (réponse rédigée par un modèle de Brave, facturée à part) n'est pas repris. Les réponses sont réduites aux champs
  utiles, sans marques autour des mots trouvés.
- PostgreSQL : l'original envoie la requête telle quelle, sans limite au nombre d'instructions.
- Pipedream : adresse `/v3` de la documentation actuelle.
- Teradata : le credential est facultatif, car le serveur peut fonctionner sans authentification. « Bearer Token » est un champ masqué, retiré des
  exports.

**Limites.** Une fonction SQL appelée par SELECT garde les droits du compte : préférer un compte qui ne peut que lire. GitHub Enterprise
Server n'a pas de serveur MCP hébergé ; « GitHub Enterprise URL » ne vaut que pour `ghe.com`. Les outils et leurs descriptions viennent des
services hébergés et peuvent changer.

## VF-ADR-44 — OpenAPI Toolkit

**Contexte.** `openAPIToolkit` transforme un fichier OpenAPI en outils : une fonction par opération choisie. Un modèle livré,
« Interacting With API », l'emploie déjà.

**Décision.**
- `vibeflow-tools-native/src/openapi.rs` lit le fichier, décrit les fonctions et prépare les requêtes. Le code JavaScript du nœud les envoie
  depuis le moteur isolé de VF (`vibeflow-js`), comme celui des outils personnalisés. Mêmes champs et mêmes arguments que l'original :
  `PathParameters`, `QueryParameters`, `RequestBody`, et les variables `$url`, `$options`, `$flow`, `$vars`.
- YAML : `serde-saphyr` (MIT ou Apache-2.0, maintenu). `serde_yaml` est abandonné. Les alias qui se multiplient sont refusés ; la
  description d'une opération est limitée à 1500 éléments, et un type qui se contient lui-même n'est décrit qu'une fois.
- Seules les références internes au fichier (`#/…`) sont suivies : une référence externe ferait lire au serveur un fichier local ou une
  adresse privée.
- Une valeur donnée par le modèle est encodée ; `.` et `..` sont refusés dans l'adresse, car ils mèneraient à une autre opération. Le
  modèle ne peut pas écrire `Authorization`, `Cookie` ni les en-têtes fixés par l'auteur.
- Moteur : « Return Direct » existe pour tous les outils (`Tool::return_direct`). Il s'applique si le modèle n'appelle qu'un outil et si
  l'appel réussit ; avec une sortie structurée, le modèle met encore le résultat en forme.
- Outils personnalisés : `$flow.input` donne la question et `$flow.state` l'état du flow, comme la page Tools le promettait. Avant,
  `$flow.input` donnait les arguments et `$flow.state` n'existait pas.
- Moteur : dans les arguments d'un nœud Tool et le corps JSON d'un nœud HTTP, les variables sont remplacées après la lecture du JSON.
  Avant, une question avec des guillemets cassait la requête, ou pouvait y ajouter un champ. L'original remplace dans le texte.
- L'adresse publique d'un flow ne montre ni le fichier, ni le lien, ni les en-têtes, ni le code du nœud.

**Écarts avec l'original.**
- Un refus du service (HTTP 400 et plus) est montré avec son code ; une réponse vide ou qui n'est pas du JSON est rendue telle quelle. Le
  code par défaut de l'original rend un texte vide dans ces cas. Un flow importé garde son propre code.
- Une opération sans `operationId` reçoit un nom (`get_events_id`) au lieu d'être ignorée. Les paramètres décrits sur le chemin et ceux
  des en-têtes sont lus. Les listes et objets de la requête, les formulaires et les textes sont envoyés comme le fichier le demande.
- « Server » accepte une adresse tapée, utile si celle du fichier est relative. Une erreur de lecture s'affiche dans la liste.
- Nœud Tool : sans opération choisie, rien n'est envoyé. L'original les appelle toutes, suppressions comprises.

**Limites.** OpenAPI 3 seulement ; Swagger 2.0 est refusé avec une explication. Pas d'envoi de fichiers, de cookies, ni d'adresse de serveur
propre à une opération. L'authentification s'écrit dans « Headers » : une variable du workspace évite de la mettre dans le flow.
« OpenAPI Chain » n'est pas repris.

## VF-ADR-45 — Web Browser

**Contexte.** `webBrowser` lit une page à une adresse donnée et y cherche une information. Dans l'original, il ne sert que dans les anciens
flows, avec un modèle et des embeddings reliés par des fils ; le plan le classait « non porté ». L'utilisateur l'a demandé.

**Décision.**
- `vibeflow-api/src/browser.rs` : un outil des nœuds Agent et Tool, nommé `web-browser`, avec les arguments `url` et `question`. Sans
  question, il résume la page. L'écriture de l'original en un seul texte, « adresse,question », est comprise aussi.
- Le modèle et les embeddings se choisissent dans la configuration de l'outil : une configuration peut maintenant en contenir une autre.
  Chacun a son credential. Les variables y sont remplacées comme ailleurs.
- La page est coupée en passages de 2000 caractères ; les 4 plus proches de la question vont au modèle, dans l'ordre de la page. Une page
  de 4 passages au plus est donnée entière, sans appel aux embeddings. Un résumé lit les 8000 premiers caractères.
- Le texte de la page est présenté au modèle comme une donnée, jamais comme des instructions, et ne peut pas fermer son cadre. Cela réduit
  le risque d'une page piégée sans le supprimer.

**Écarts avec l'original.** Les liens relatifs sont complétés avec l'adresse finale de la page. Au-delà de 500 passages, la suite n'est pas
lue et la réponse le dit. Le générateur de flows ne propose pas cet outil, car ses deux modèles sont à choisir.

**Limites.** Pas de JavaScript : une page construite par le navigateur est refusée avec une explication ; Playwright MCP la lit. Ni PDF, ni
page qui demande une connexion. Comme les autres outils web, il peut lire les adresses du réseau local.
Les jetons du modèle de l'outil ne sont pas comptés dans ceux de l'agent.

## VF-ADR-46 — Code Interpreter et artefacts des outils

**Contexte.** `codeInterpreterE2B` fait exécuter du Python par le service distant E2B. Ses graphiques et ses pages vont à la personne, pas au
modèle : aucun outil de VibeFlow ne savait encore produire ces « artefacts », que le chat savait déjà afficher.

**Décision.**
- `vibeflow-tools-native/src/code_interpreter.rs` : client HTTP du service, sans SDK. Chaque appel crée un bac à sable
  (`POST /v2/sandboxes`, modèle `code-interpreter-v1`), exécute le code (`POST /execute`, une réponse JSON par ligne) puis supprime le bac à
  sable, même après une erreur, un arrêt ou un dépassement du temps. Le service le supprime lui-même au bout de 120 secondes.
- La clé ne va qu'à l'API du service, jamais dans le bac à sable ni dans un message d'erreur. Aucune redirection n'est suivie.
- `ToolCallContext::artifacts` : un outil y dépose ce qu'il produit. Les nœuds Agent et Tool enregistrent les images avec les fichiers de la
  conversation (`RuntimeServices::store_file`) ; le message, le flux (`artifacts`) et la trace ne contiennent que leur nom. Le modèle sait
  seulement combien d'images ont été montrées.
- Limites : 60 secondes d'exécution, 25 Mo de réponse, 10 artefacts par appel, 5 Mo par image, 500 Ko par texte. Un dépassement est écrit dans
  la réponse. Une page HTML s'affiche dans un cadre sans script.
- `E2B_API_URL` et `E2B_SANDBOX_URL` donnent d'autres adresses (installation privée).

**Écarts avec l'original.** Le credential est obligatoire : l'outil ne fait rien sans clé. Le modèle reçoit ce que le code affiche et son
résultat (l'original : l'un ou l'autre), les avertissements et la fin de la trace d'une erreur. L'original ne supprime le bac à sable qu'après
une erreur ; il reste sinon payant jusqu'à sa fin. Un résultat qui existe sous plusieurs formes n'est montré qu'une fois : l'image, sinon la page,
sinon le texte. Les clôtures Markdown autour du code sont retirées.

**Limites.** Service payant ; le code et ses données quittent la machine. Rien n'est gardé d'un appel à l'autre, et les fichiers joints au chat
ne sont pas envoyés. Les résultats SVG et PDF ne sont pas montrés, comme dans l'original. Les artefacts d'un nœud qui n'est pas le dernier ne
sont visibles que dans son exécution, comme les outils utilisés. Dans la page Executions, les images ne se chargent pas quand l'appelant a choisi
un `sessionId` différent du `chatId`.

## VF-ADR-47 — Composio

**Contexte.** Le nœud `composio` donne à un agent les actions des applications connectées à un compte Composio. L'original passe par un ancien
SDK JavaScript (`composio-core` 0.5) et l'ancienne API du service.

**Décision.**
- `vibeflow-tools-native/src/composio.rs` : client HTTP de l'API v3.1 publiée par Composio, sans SDK (`/toolkits`, `/connected_accounts`,
  `/tools`, `/tools/execute/{action}`, clé dans l'en-tête `x-api-key`). Une fonction par action choisie, avec les arguments que le service décrit.
- Avant l'exécution, le compte connecté est relu : il doit être actif et appartenir à l'application choisie. Son utilisateur et la version de
  l'action dont le schéma a été lu sont envoyés avec les arguments.
- Les listes du formulaire (`listApps`, `listConnections`, `listActions`) sont lues par le serveur. La clé et les jetons des comptes n'y figurent
  jamais. Aucune redirection n'est suivie, et la clé est masquée dans les erreurs.
- La liste des actions est vidée quand un réglage dont elle dépend change ; un choix qui n'est plus dans la liste reste visible pour être retiré.
- « Generate » ne propose pas ce nœud : l'application, le compte et les actions doivent être choisis par une personne.
- `COMPOSIO_API_URL` donne une autre adresse.

**Écarts avec l'original.** Les identifiants de l'ancienne API (compte, noms des actions) d'un flow importé peuvent ne plus exister : le message
demande de les choisir à nouveau. Les messages « choisissez d'abord… » sont des erreurs du formulaire, pas de fausses options. Le nom de
l'application garde ses majuscules et minuscules. Une application sans authentification n'a pas besoin de compte.

**Limites.** Service tiers : les arguments et les réponses passent par Composio. L'application se connecte dans le tableau de bord de Composio,
pas dans VibeFlow. Les comptes partagés (option expérimentale du service) ne sont pas listés, ni l'envoi de fichiers assuré. Une liste s'arrête
à 10 pages de 1 000 lignes. Jamais essayé avec le vrai service.

## VF-ADR-48 — PostgreSQL, MySQL et MariaDB pour les données

**Contexte.** L'original garde ses données dans SQLite, PostgreSQL, MySQL ou MariaDB. VibeFlow n'acceptait que SQLite (VF-ADR-02). Tout le SQL
de l'application passe déjà par `vibeflow-db`.

**Décision.**
- Un seul générateur de requêtes et trois pilotes `sqlx` (`vibeflow-db/src/server.rs`). Les noms de tables et de colonnes sont les mêmes sur les
  quatre moteurs. Le SQL de SQLite n'a pas changé.
- Le schéma n'a que quatre sortes de colonnes. Vers un serveur, une valeur part en texte et le serveur la convertit au type de la colonne ; elle
  revient aussi en texte. Le même code lit donc une base de l'original, dont les identifiants sont de type `uuid`.
- Une colonne technique `rowid` garde l'ordre d'écriture : les listes sortent dans le même ordre que sous SQLite, valeurs vides comprises.
  La comparaison et le tri des textes sont exacts (`utf8mb4_bin` sous MySQL, `COLLATE "C"` sous PostgreSQL), quelle que soit la langue du serveur.
- Chaque moteur a sa migration initiale, avec le schéma d'aujourd'hui. Un test compare les colonnes de chaque base à `schema.rs`.
- TLS avec `rustls` : `DATABASE_SSL_KEY_BASE64` donne l'autorité, `DATABASE_REJECT_UNAUTHORIZED=true` vérifie le certificat et le nom du serveur,
  `DATABASE_SSL=true` seul vérifie avec les autorités publiques. Sans réglage, la connexion est chiffrée si le serveur le propose, sans vérification.
- `vibeflow copy-database` copie une base entière dans une base vide, quel que soit le moteur de l'une et de l'autre. La source est seulement lue.
- Les programmes lancés par les outils (Bash, Git, serveurs MCP) ne reçoivent plus les secrets du serveur dans leur environnement :
  mot de passe de la base, clé de chiffrement, secrets JWT et de session, mot de passe SMTP, clé LangSmith.

**Écarts avec l'original.** Une base Flowise trouvée sur un serveur n'est pas modifiée sur place : VibeFlow la refuse et indique la commande de copie.
Sans réglage TLS, l'original n'essaie pas de chiffrer.

**Limites.** Un seul serveur VibeFlow par base : au démarrage, les exécutions interrompues sont fermées. La clé de chiffrement, les fichiers et les
index restent dans le dossier de données. MySQL n'annule pas un changement de schéma : après une migration échouée, le démarrage suivant dit laquelle
est incomplète. Un texte perd ses caractères nuls (`\0`), que PostgreSQL refuse. Sous MySQL, une ligne ne dépasse pas `max_allowed_packet`.
MySQL 8.0.20 à 8.0.27 refuse de trier de grosses lignes avec sa mémoire de tri d'origine : VibeFlow la porte à 64 Mo pour ses connexions.
`sqlx-mysql` apporte la crate `rsa` 0.9 (avis RUSTSEC-2023-0071, sans version corrigée) : l'avis porte sur l'usage d'une clé privée ; ici, seule la
clé publique du serveur sert, pour envoyer le mot de passe quand la connexion n'est pas chiffrée.

## VF-ADR-49 — Messages, configuration et règles des appels d'un agentflow

**Contexte.** Les réglages Rate Limit, Post Processing et Override Config étaient gardés avec un agentflow importé, mais sans écran. Les deux premiers
n'avaient aucun effet, et un paramètre ouvert sur un nœud l'était sur tous. L'historique des messages n'avait pas d'écran.

**Décision.**
- Un dialogue « Configuration » réunit 13 rubriques. Chacune s'enregistre seule : l'agentflow est relu, puis seule sa clé change.
  La clé API et le partage du chatbot sont dans le dialogue de l'API, comme dans l'original ; les catégories dans la liste des agentflows.
- Rate Limit : fenêtre fixe en mémoire, par agentflow et par adresse, sur l'API, le webhook et le serveur MCP. La réponse 429 contient le message
  choisi et `retry-after`. Le chat de l'éditeur n'est pas compté. Un changement de réglage s'applique à l'appel suivant.
- Post Processing : la fonction s'exécute dans le bac à sable JavaScript des outils. La réponse n'est alors plus affichée au fil de l'écriture.
  Une erreur ou un résultat vide laisse la réponse d'origine. Le code n'est pas envoyé aux visiteurs du chatbot public.
- Override Config : un paramètre n'est changé que sur les nœuds où il est ouvert. Les listes sont complétées, les objets fusionnés.
- « View Messages » : la pagination compte des conversations entières ; la suppression retire exactement ce que les filtres montrent.
- La permission `agentflows:config` suffit pour ces réglages, pas pour le diagramme.

**Écarts avec l'original.**
- `TRUST_PROXY` sans valeur : seuls les proxys du réseau local sont crus ; l'original croit tout le monde, et un client peut alors changer d'adresse à
  chaque appel. Valeurs : `true`, `false` ou un nombre de proxys ; une liste d'adresses est traitée comme l'absence de valeur.
- Un appel ne peut pas remplacer le credential d'un modèle, ni l'adresse de son service quand un credential est choisi : la clé partirait vers cette adresse.
- Le réglage « PDF par page ou par fichier » n'est pas proposé : il n'a pas d'effet ici, le texte des pages étant réuni.
- La suppression des messages dans une mémoire externe n'est pas proposée : VibeFlow n'a pas de mémoire externe.

**Limites.** Les compteurs repartent de zéro au redémarrage et ne sont pas partagés entre plusieurs serveurs. Thème du chatbot et widget :
VF-ADR-50.

## VF-ADR-50 — Widget de chat et thème du chatbot

**Contexte.** Un chatbot ne se partageait que par son lien, avec l'apparence de VibeFlow. L'original propose une bulle et un chat en pleine page pour
d'autres sites, dans un paquet séparé (`flowise-embed`) dont la licence reste à vérifier (PAV-LIC-1). Seul le contrat public est repris, pas le code.

**Décision.**
- Le widget est le chat de l'interface, compilé dans un second programme WebAssembly (`src/bin/vibeflow-widget.rs`) sans le canvas ni les pages.
  `public/web.js`, écrit à la main, le charge une seule fois et expose `init`, `initFull` et `destroy`. Taille mesurée : 407 Ko compressé.
- Il s'affiche dans un arbre « shadow » : ni la page ni le widget ne changent le style de l'autre. La feuille de style est celle de l'application, avec des
  tailles en pixels, car la page peut avoir une autre taille de base. Pas d'`<iframe>` : le thème, les observateurs et les tailles de la page s'appliquent.
- Les réglages de la page (`theme`) passent avant ceux de « Share Chatbot » (`chatbotConfig`). Les noms sont ceux de l'original.
- Une couleur, une image ou un texte vient peut-être d'un tiers : une couleur n'est acceptée que si c'en est une, une image que si son adresse est
  `http(s)`, `data:image` ou un chemin. « Render HTML » ne garde qu'une liste fermée d'éléments de mise en forme, sans style, classe ni script.
- Côté serveur, les seules routes du chatbot acceptent les autres sites, **sans session**. « Allowed Domains » est vérifié sur chacune : configuration,
  question, arrêt, avis, prospect. `public-chatbotConfig` ne donne que le formulaire du nœud Start, jamais le reste du diagramme.
- La conversation d'un visiteur est gardée par son navigateur (60 messages, sans le contenu des fichiers).

**Écarts avec l'original.**
- L'élément s'appelle `<vibeflow-fullchatbot>` ; `<flowise-fullchatbot>` est reconnu. Il n'y a pas de paquet npm : les exemples React chargent `web.js`.
- Un champ vide de « Share Chatbot » garde l'apparence de VibeFlow ; l'original enregistre ses couleurs par défaut. Le texte devient sombre ou clair
  selon la couleur du fond.
- Un agentflow protégé par une clé API est refusé avec une explication, dans le widget comme sur la page publique.
- Le pied de page est « Powered by VibeFlow » et se change ou se masque.
- « Uniquement sur mobile », les formats de date et les attributs des éléments HTML ne sont pas repris.

**Limites.** Le widget officiel de Flowise n'a pas été essayé contre ce serveur (licence et téléchargement). Une page ne peut afficher qu'une bulle.

## VF-ADR-51 — Catalogue compté sur le périmètre d'Agentflows V2

**Contexte.** L'original a 310 nœuds, mais VibeFlow ne garde qu'Agentflows V2 et les Document Stores (04 §3.2). Le rapport « 165 sur 310 »
mélangeait donc le travail restant et ce qui est retiré par la spécification.

**Décision.** Le périmètre est celui des 11 catégories qu'un agentflow V2 ou un Document Store peut utiliser : **203 nœuds**. Les 107 autres
(chaînes, agents, mémoires, retrievers, anciens agentflows…) ne servent que l'ancien canevas et ne sont pas repris.

| Les 203 nœuds | Nombre |
|---|---|
| Dans le catalogue (qui ajoute 14 nœuds propres à VibeFlow, soit 180) | 166 |
| Remplacés par une fonction de VibeFlow | 17 |
| Inaccessibles dans Agentflows V2, ou retirés par l'original | 17 |
| Services fermés | 3 |

- **Ajoutés** (15) : bases Astra, Couchbase, Meilisearch, MongoDB Atlas, Redis, SingleStore, Supabase, Upstash et Vectara ; Code Text Splitter et
  Token Text Splitter ; Playwright et Puppeteer Web Scraper ; AWS DynamoDB KV Storage et AWS SNS.
- **Remplacés** (17) : sept nœuds Analytic (traceurs, VF-ADR-31) et AssemblyAI (Speech to Text) sont des réglages ; trois Record Managers (VF-ADR-24) ;
  Faiss, In-Memory Vector Store et Document Store (index local) ; Supergateway MCP (VF-ADR-43) ; Custom Tool et Agent as Tool. Ces deux derniers sont
  convertis à l'ouverture et à l'import vers les outils de VibeFlow, et reconnus à l'exécution.
- **Inaccessibles** (17) : 12 nœuds LlamaIndex, que les nœuds V2 écartent de leurs listes ; Chain Tool et Retriever Tool, qui demandent un nœud de
  l'ancien canevas ; les chargeurs Document Store et VectorStore To Document ; Vectara Upload, obsolète.
- **Services fermés** (3) : Zep Community Edition n'est plus maintenue ; Zep Cloud a retiré ses « Document Collections » ; Amazon Kendra n'accepte plus de
  nouveaux clients depuis le 30 juillet 2026 et ne reçoit pas de vecteurs.

**Bases vectorielles.** Appels HTTP directs, sauf Redis et MongoDB, dont les protocoles demandent un pilote. SingleStore passe par sa Data API. La
question est transmise en texte aux bases qui cherchent aussi les mots (Meilisearch) ou qui calculent leurs vecteurs (Vectara).

**Pages lues par un navigateur.** Playwright et Puppeteer sont deux noms du même chargeur : VibeFlow pilote Chrome, Chromium ou Edge **déjà installé** par
son protocole DevTools, sans Node.js ni téléchargement. Le profil est vide et supprimé à la fin ; deux navigateurs au plus tournent ensemble ; un
téléchargement déclenché par une page est refusé. Le bac à sable du navigateur reste actif, sauf si `BROWSER_NO_SANDBOX=true`.

**Découpage par jetons.** Les tables de jetons sont dans le programme (7 Mo) : rien n'est téléchargé. Un chunk ne coupe jamais un caractère, alors que l'original peut produire des caractères illisibles.

**Écarts avec l'original.**
- « Delete Index if exists » (Meilisearch) et « Replace Index on Upsert » (Redis) : absents, car ils effaceraient les autres stores de la collection.
  L'upsert de VibeFlow retire déjà les anciens chunks.
- « Supabase RPC Filter » était du JavaScript exécuté par le serveur : absent. Le filtre par métadonnées reste.
- Vectara : ni MMR, ni phrases voisines, ni envoi de fichier ; la clé du corpus remplace son ancien numéro.
- Code Text Splitter : les coupures suivent les déclarations de chaque langage et diffèrent en détail de l'original.
- DynamoDB et SNS rendent une erreur quand le service refuse, au lieu d'un texte de réussite trompeur.

**Dépendances ajoutées** : `redis` 1 (BSD-3-Clause), `mongodb` 3 (Apache-2.0), `hickory-resolver` 0.26, `tiktoken-rs` 0.12 et `tokio-tungstenite` 0.30
(MIT ou Apache-2.0).

## VF-ADR-52 — Mode queue : une file Redis écrite pour VibeFlow

**Contexte.** `FILES_QUEUE_WORKERS.md` demande `MODE=queue` : des serveurs qui répondent, des workers qui exécutent, Redis entre les deux. L'original utilise
BullMQ, une bibliothèque Node.js dont la logique est faite de scripts Lua.

**Décision.** Une crate `vibeflow-queue`, avec des commandes Redis ordinaires, sans Lua. Trois files comme l'original : `prediction`, `upsertion`, `schedule`.

- **Prise d'une tâche** : `BLMOVE` la déplace vers la liste du worker. Elle est donc toujours dans une liste, même si le worker s'arrête.
- **Présence** : chaque processus donne de ses nouvelles toutes les 3 secondes, pour 15 secondes. Après ce délai, un autre ferme ce qu'il faisait : exécutions,
  conversations, traitements de documents, évaluations, verrous.
- **Une tâche commencée n'est jamais rejouée** : un agent a pu envoyer un e-mail ou écrire une ligne. Elle échoue avec le code 500 et un message (CA-Q-2).
  Une tâche non commencée passe à un autre worker.
- **Résultats et événements** : les événements vont au seul serveur qui tient la connexion (T-SSE-05). Le résultat est aussi écrit dans Redis : une coupure
  peut faire perdre des événements affichés, jamais le résultat.
- **Un seul point d'entrée** : `run_prediction` envoie au worker ou exécute sur place. Les routes et le moteur ne connaissent pas la file. Un sous-flow
  s'exécute dans le worker de son parent, sans repasser par la file.
- **Document Stores** : une tâche est décrite par des données (`Work`) et non par une fonction. La ligne `RAG_JOB` reste la référence ; l'avancement passe par
  Redis. Un verrou par store remplace celui de la mémoire. Les graphes redb et Grafeo n'acceptent qu'une ouverture : en mode queue, chaque processus ouvre
  le fichier le temps d'une lecture ou d'une écriture, et prévient les autres de relire.
- **Limites, connexions en cours, planifications, écoute des webhooks** : partagées par Redis. Les valeurs à usage unique (OAuth2, SSO) y sont chiffrées.
- **Clé de chiffrement** : une empreinte est comparée à l'entrée. Un processus qui a une autre clé est refusé, au lieu d'échouer à chaque credential.

**Écarts avec l'original.**
- Pas de compatibilité avec BullMQ : un worker Flowise et un serveur VibeFlow ne peuvent pas partager une file.
- `QUEUE_NAME` vaut `vibeflow-queue` et non `flowise-queue`, pour ne pas toucher à la file d'une installation Flowise.
- Sans `REMOVE_ON_AGE` ni `REMOVE_ON_COUNT`, les tâches terminées sont gardées un jour et au plus 1000 ; l'original les garde sans fin.
- `/admin/queues` est une page de VibeFlow, qui ne montre jamais le contenu des tâches et ne permet pas de les relancer.
- `REDIS_KEEP_ALIVE` n'est pas lue : les signaux de présence, envoyés toutes les 3 secondes, gardent les connexions ouvertes.
- Redis Cluster n'est pas géré.

**Dépendance ajoutée** : option `connection-manager` de `redis` (déjà présent), qui ajoute `backon` 1 (Apache-2.0).

## VF-ADR-53 — Contrat de l'API d'origine : adresses, événements, fichiers produits (29 décembre 2026)

**Contexte.** Cinq exigences P0 restaient partielles : les adresses de `API_REST.md` §8, les événements de `STREAMING_SSE_EVENEMENTS.md` §3, la reprise des mots
de passe, le widget officiel, et le téléchargement des fichiers cités par une réponse.

**Décision.**

- **La liste des adresses est un fichier de test.** `scripts/gen_api_contract.py` lit la spécification et écrit `endpoints.tsv` ; les tests `contract` appellent
  chaque adresse sans session, avec le propriétaire, sans permission, puis avec chaque permission.
- **Quatre réponses possibles** : l'adresse fonctionne ; il manque l'identifiant (412) ; elle est fermée par choix (403 : facturation, NVIDIA NIM, `/files`,
  suppression du compte) ; elle est retirée (404 : assistants OpenAI, temps réel, LangChain Hub, `/vector/upsert`, `/pricing`).
- **`compat.rs`** porte les adresses qu'aucun écran de VibeFlow n'utilise. Elles appellent les mêmes fonctions que les écrans.
- **Le dernier `/` d'une adresse de l'API est ignoré**, comme dans l'original : le widget officiel appelle `/leads/`.
- **22 événements sur 26.** `start`, `tool`, `agentReasoning` et `nextAgent` viennent des chatflows, des assistants et des anciens agents, que VibeFlow retire.
  L'original ne les envoie jamais pour un agentflow V2 : ils ne sont pas simulés. VibeFlow envoyait `start` ; le widget officiel ajoutait alors une bulle
  vide et cachait son bouton d'arrêt.
- **Fichiers cités.** Les outils intégrés d'OpenAI (recherche web, Code Interpreter, images) passent par l'API Responses, comme dans l'original. Un fichier
  créé par le modèle est copié dans le stockage de la conversation, puis cité dans `fileAnnotations`. Un sous-flow transmet ses fichiers à son parent.
- **Formes corrigées** après la lecture du widget : `calledTools` porte `{tool, toolInput, toolOutput}` ; `thinking` arrive par morceaux sans durée, puis une
  fois vide avec la durée ; `followUpPrompts` de `metadata` est un texte JSON. `agentFlowEvent` peut aussi valoir `TERMINATED` après un arrêt.

**Écarts avec l'original.**
- Une clé API est refusée sur plus d'adresses : comptes, rôles, organisation, méthodes de connexion.
- `/oauth2-credential/refresh`, `/webhook-listener`, `/mcp-server`, la lecture des leads et celle des feedbacks demandent une session ; la table les dit publics.
- Des adresses sans permission dans la table en demandent une de lecture ou d'écriture.
- Une seule organisation par installation : en créer une autre est refusé (403). Les limites d'usage valent toujours -1.
- `/user/test` répond « OK » ; la réponse d'origine n'est pas connue.
- Dans le texte, un lien vers un fichier du conteneur d'OpenAI (`sandbox:`) devient du texte simple : le fichier est à côté du message.
- Les outils intégrés de Gemini et d'Anthropic ne sont pas faits (TD-ENG-03).

**Dépendance** : option `normalize-path` de `tower-http` et `base64` dans `vibeflow-llm`, déjà présents dans le projet.

## VF-ADR-54 — Outils en Rust exclusivement (2.0)

**Décision.** Les outils personnalisés sont écrits en Rust. À l'enregistrement, le serveur les compile en WebAssembly (`vibeflow-tool-runtime`) et garde le
code compilé dans la colonne `tool.wasm` ; `wasmi` l'exécute avec un délai, un arrêt et une limite de mémoire. Un outil ne voit ni les fichiers ni les processus du serveur :
il n'a que ses entrées, les variables, l'heure et des requêtes HTTP.

- Le code compilé vient toujours du serveur : celui qu'un client envoie est ignoré. Un outil importé est compilé à son premier appel.
- La compilation demande `rustc` et la cible `wasm32-unknown-unknown` sur la machine de VibeFlow ; l'exécution, non. Les 13 modèles de la Marketplace sont livrés compilés.
- Un ancien outil JavaScript garde son code, porte la mention « To convert to Rust » et est refusé par les workflows avec un message clair.
- Playwright, Chrome DevTools et Serena sont réécrits en Rust et intégrés : plus besoin de Node.js ni de Python. Serena lit la structure du code sans serveur de
  langage : le renommage se fait par nom.
- Le code JavaScript de l'OpenAPI Toolkit est retiré : la requête est faite par le programme.
- Ne sont pas des outils et restent en JavaScript : le nœud Custom Function, la réécriture des réponses et le chargeur de documents personnalisé. Les serveurs MCP
  ajoutés par l'utilisateur restent des programmes externes.

## VF-ADR-55 — Navigateur intégré (2.0)

**Décision.** `vibeflow-browser` pilote un Chrome, Chromium ou Edge de l'ordinateur, sans fenêtre, par le protocole DevTools. Chaque conversation a son propre
contexte (cookies séparés). Le panneau reçoit les images de la page en SSE et renvoie les gestes ; les agents utilisent la même page.

- L'outil Bash reconnaît le serveur local que lance une commande (adresse écrite, port de la commande) et émet `localServer` : le panneau s'ouvre à cette adresse.
- Un agent qui a l'outil Bash reçoit dix actions `browser_*` sans configuration.
- Sur un serveur partagé, les adresses privées sont refusées, sauf les ports ouverts par la conversation ; `VIBEFLOW_BROWSER_ALLOW_PRIVATE` change cette règle.

## VF-ADR-56 — Explorateur de fichiers (2.0)

**Décision.** Lecture seule, limitée au dossier du workspace de la conversation (liens compris). Les aperçus sont faits par le serveur : pages de PDF dessinées par
`hayro`, Word et PowerPoint convertis en HTML par du code Rust qui échappe tout le texte. Une page HTML du projet est téléchargée, jamais affichée avec les droits de l'application.

## VF-ADR-57 — Task List (2.0)

**Décision.** L'outil `task_list` est donné à chaque agent du ChatBot qui a au moins un outil. La liste est gardée avec la conversation (`chatbot_session.tasks`) et
affichée en direct par l'événement `taskList`. Une tâche n'est terminée qu'avec une vérification écrite et des sous-tâches terminées : le serveur refuse le reste. Une liste
inachevée est rappelée à l'agent au message suivant ; « Resume » relance le travail. La limite d'appels d'un agent passe de 25 à 100 (`VIBEFLOW_AGENT_MAX_TURNS`).

## VF-ADR-58 — Dossiers de workflows et onglets du ChatBot (2.0)

**Décision.** Les dossiers sont une table (`workflow_folder`) et `chat_flow.folderId`, sans lien avec la catégorie. Supprimer un dossier remonte son contenu d'un niveau.
L'icône est un PNG de 256 Ko au plus. Les onglets sont gardés par le navigateur ; seul l'onglet visible est affiché, les autres exécutions continuent dans le serveur et sont
rejointes au retour.
