# Tests de VibeFlow

Ce fichier ne contient que des résultats **obtenus réellement**. Ce qui n'a pas été vérifié est listé à la fin.

## Lancer les tests

```powershell
cargo test --workspace --exclude vibeflow-desktop
```

Les tests n'appellent aucun service externe : le modèle de langage et les embeddings sont simulés (`vibeflowMockChat`,
`vibeflowMockEmbeddings`). Ces deux modèles n'apparaissent dans aucune liste de l'interface. Les tests d'API démarrent le vrai routeur sur
une base SQLite temporaire ; ceux de MCP et des pages web ouvrent un serveur local.

| Niveau | Emplacement |
|---|---|
| Unitaire | modules `tests` de chaque crate |
| Moteur | `crates/engine/vibeflow-engine/src/tests.rs` |
| Intégration et API | `crates/server/vibeflow-api/tests/api/` : `main.rs`, `accounts.rs`, `connections.rs`, `runs.rs`, `hybrid.rs`, `external.rs`, `team.rs`, `messages.rs`… |
| Bases vectorielles | `crates/engine/vibeflow-vectorstores/src/tests.rs` |
| Interface | parcours manuels dans un navigateur, ci-dessous |

Ajouter un test : pour une route ou un parcours serveur, `tests/api/main.rs` fournit `App::new()` (compte déjà connecté), `a.ok(…)`, `a.get(…)`
et `a.flow(…)`. `App::owned(&[("VARIABLE", "valeur")])` démarre le serveur avec d'autres variables d'environnement.

Le mode queue a ses propres tests (`cargo test -p vibeflow-queue --features testing`, et le module `queue` des tests d'API). Pour rejouer **tous** les tests
d'API avec un serveur et un worker :

```powershell
$env:VIBEFLOW_TEST_QUEUE = "1"; cargo test -p vibeflow-api --test api; Remove-Item Env:VIBEFLOW_TEST_QUEUE
```

Redis y est remplacé par un petit serveur qui parle son protocole. Pour un essai à la main, il se lance seul :
`cargo run -p vibeflow-queue --features testing --example small_redis -- 127.0.0.1:6399`. Il ne garde rien et ne remplace pas un vrai Redis.

Les mêmes tests tournent contre un vrai Redis avec `VIBEFLOW_TEST_REDIS`. **Ils vident ses bases** : lancez un serveur exprès pour eux.

```powershell
redis-server --port 6399 --bind 127.0.0.1 --save '""' --databases 16384
$env:VIBEFLOW_TEST_REDIS = "127.0.0.1:6399"; cargo test -p vibeflow-queue --features testing -- --test-threads=1
cargo test -p vibeflow-api --test api -- queue; Remove-Item Env:VIBEFLOW_TEST_REDIS
```

Le chargeur Playwright se teste avec le navigateur de la machine : `cargo test -p vibeflow-rag -- --ignored browser`.

Trois tests demandent un vrai serveur et sont ignorés sans lui. Ils créent une collection à leur nom ; utiliser un serveur d'essai.

```powershell
$env:CHROMA_URL = "http://127.0.0.1:8000"; cargo test -p vibeflow-vectorstores real_chroma -- --ignored
$env:QDRANT_URL = "http://127.0.0.1:6333"; cargo test -p vibeflow-vectorstores real_qdrant -- --ignored
```

`real_postgres` lit `PG_HOST`, `PG_DATABASE`, `PG_USER` et `PG_PASSWORD` ; l'extension pgvector doit être disponible.

## Contrôler l'interface

```powershell
cd crates\frontend\vibeflow-ui; trunk build; cd ..\..\..
cargo run -p vibeflow-server -- start --port 3019 --data-dir target\dev-data
```

Le serveur de débogage lit `dist/ui` sur le disque ; le serveur `release` contient l'interface.

## Suivi des exigences

`scripts/verified_in_app.txt` liste les identifiants vérifiés dans l'application, `scripts/gen_tracker_state.py` relie les autres à leur test.

```powershell
python scripts\gen_tracker_state.py; python scripts\gen_tracker.py
```

## Résultats

### Version 2.0 — 30 décembre 2026, dans l'application

Construction de débogage, navigateur Chromium, base de la version 1.0 migrée au démarrage.

| Essai | Résultat |
|---|---|
| Un agent lance `python -m http.server` en arrière-plan : le navigateur intégré s'ouvre seul sur la page | conforme |
| Dans cette page : clic et saisie au clavier de l'utilisateur ; `browser_click` de l'agent sur la même page | conforme |
| Fichiers du workspace ; aperçus Markdown, PDF, Word, PowerPoint et image | conforme |
| Task List : tâches et sous-tâches, vérifications, conservées après l'arrêt du serveur, bouton « Resume » | conforme |
| Dossier avec icône PNG, sous-dossier, glisser-déposer, classement à l'enregistrement, même classement dans la liste du ChatBot | conforme |
| Deux workflows en même temps dans deux onglets, onglets retrouvés après rechargement | conforme |
| Outil JavaScript de la 1.0 marqué « To convert to Rust », réécrit en Rust, compilé puis appelé par un agent | conforme |
| Écrans de 1440, 1024 et 420 px de large, thèmes clair et sombre | conforme après correction à 1024 px |

**Vrai modèle** : Ollama `qwen3.5:4b-q4_K_M` sur processeur, contexte de 12 288 jetons. Demande en quatre étapes : liste des tâches tenue à jour à
chaque étape, deux fichiers écrits, outil en Rust `add_numbers` appelé (19 + 23 = 42), 17 min. Premier essai : Ollama a abandonné le chargement
du modèle, machine chargée par des compilations. Le contexte par défaut d'Ollama (4 096 jetons) est trop petit pour ce travail : réglez `numCtx`.

`cargo test --workspace --exclude vibeflow-desktop` : **566 réussis, 0 échec, 7 ignorés** (ils demandent un vrai serveur ou une installation à part),
programmes de test lancés un à un. Tests d'API aussi avec `VIBEFLOW_TEST_QUEUE=1` : 134 réussis, 0 échec.

**Paquets Windows 2.0**, `scripts\test_packages.ps1` : 20 contrôles, 0 échec.

- Version portable : démarrage, interface incluse, écoute sur `127.0.0.1` seulement, données dans le dossier `data` voisin.
- Installateur : installation silencieuse, raccourcis, démarrage, puis désinstallation complète ; dossier de données de l'utilisateur inchangé.
- Dossier de données vide créé par le programme 1.0 livré, puis ouvert par le programme 2.0 livré : base migrée, `integrity_check` conforme.

### Contrat de l'API d'origine et widget officiel — 29 décembre 2026 (date de l'horloge de la machine)

| Essai | Résultat |
|---|---|
| Tests d'API, mode normal | 131 réussis, 0 échec |
| Tests d'API avec `VIBEFLOW_TEST_QUEUE=1` | 131 réussis, 0 échec |
| Adresses de la spécification (306 lignes de `endpoints.tsv`), sans session, propriétaire, sans permission, avec chaque permission | conforme ; écarts choisis dans VF-ADR-53 |
| Événements des flux, nom et forme JSON | 22 sur 26 ; les 4 autres viennent de moteurs retirés |
| Mots de passe et clés d'une base d'origine | hachages faits par bcryptjs 2.4.3 et par le `scrypt` de Node ; connexion et appel par clé acceptés |
| Autres crates modifiées (moteur, nœuds, modèles, RAG, chiffrement) | 114 réussis, 0 échec |

**Widget officiel** `flowise-embed` 3.1.6, non modifié, sur un autre site (`localhost:3024`) que le serveur (`localhost:3023`), navigateur Chromium, construction de
débogage, faux OpenAI et faux Ollama locaux :

- Réponse affichée au fil de l'eau, Markdown, deuxième question, avis, fenêtre Traces avec ses icônes.
- Bouton d'arrêt pendant une réponse, message d'erreur du modèle, approbation d'un outil, formulaire de contact.
- Fichier produit par le modèle : bouton de téléchargement et contenu exact ; image produite affichée.
- Réflexion du modèle, questions de relance, fichier texte joint, lecture à voix haute (silence).
- Aucune erreur dans la console.

**Interface de VibeFlow**, même serveur : réglage « OpenAI Built-in Tools » de l'agent, réflexion, outils, image et fichier dans le chat du canevas, questions de
relance dans le ChatBot.

**Défauts trouvés et corrigés** : événement `start` envoyé à tort (bulle vide, bouton d'arrêt caché) ; durée de `thinking` ; forme de `calledTools` et de
`followUpPrompts` ; permissions `chatflows:*` refusées sur 13 adresses, et celles des Document Stores sur une ; permission vérifiée après la lecture de la demande sur 6 adresses.

**Non essayé** : vrai OpenAI (API Responses, fichiers de conteneur) ; vraie base Flowise ; widget officiel en pleine page, sur Safari, Firefox ou un téléphone.

### Mode queue — 24 et 28 décembre 2026 (date de l'horloge de la machine)

**Avec un vrai Redis** (28 décembre) : Redis 8.12.2, compilé pour Windows par le projet communautaire `redis-windows`, sur ce PC, sans écriture sur disque.

| Essai | Résultat |
|---|---|
| Tests de la file (`vibeflow-queue`), un par un | 10 réussis ; événements : médiane 3,5 ms, 95 % en moins de 7,5 ms |
| Tests d'API avec `VIBEFLOW_TEST_QUEUE=1` | 110 réussis, 0 échec |
| Module `queue` : deux serveurs et un worker | 13 réussis, deux fois ; environ 39 000 commandes, aucune refusée par Redis |

Les essais suivants : 2 serveurs et 2 workers dans des processus séparés, Redis avec mot de passe, TLS et certificat du client obligatoires.

| Essai | Résultat |
|---|---|
| 100 prédictions, 20 à la fois, sur les 2 serveurs | 100 réussies, 100 exécutions en base, 3,4 s |
| Réponse en flux par chaque serveur, un mot toutes les 25 ms | 80 mots ; écart médian 32 ms, 95 % sous 35 ms |
| Document Store traité par un worker, puis interrogé par chaque serveur | conforme |
| Worker tué pendant 6 exécutions | les 3 siennes échouent après 17 s, les 3 autres aboutissent |
| Serveur tué pendant une conversation | suivi fermé après 18 s, la session accepte un nouveau message |
| Redis tué puis relancé, vide | code 503 pendant l'arrêt ; l'exécution en cours aboutit ; tout repart sans relancer les processus |
| Contenu de Redis après coup | ni question ni réponse, sauf le journal d'une conversation du ChatBot, qui s'efface après 10 minutes |
| Mauvais mot de passe, certificat absent, autorité inconnue, TLS oublié | démarrage refusé en 8 s avec la raison, sans montrer le mot de passe. Avec l'adresse `localhost` sous Windows, l'autorité inconnue donne seulement « no answer », après 15 s |

**Avec le petit serveur** `small_redis`, écrit pour les tests, qui parle le même protocole :

| Commande | Résultat |
|---|---|
| `cargo test -p vibeflow-queue --features testing` | 10 réussis : 100 tâches sur 2 workers sans doublon, worker disparu, arrêt en douceur, annulation, coupures de connexion, nombre de tâches gardées |
| Tests d'API en mode normal, hors module `queue` | 110 réussis, 0 échec |
| Les mêmes avec `VIBEFLOW_TEST_QUEUE=1` | 110 réussis, 0 échec |
| Module `queue` : deux serveurs et un worker | 13 réussis |

Essai avec des processus séparés sur ce PC : `small_redis`, 2 serveurs, 2 workers, une base SQLite et un dossier communs.

| Essai | Résultat |
|---|---|
| 100 prédictions, 20 à la fois, sur les 2 serveurs | 100 réussies, 100 exécutions en base, 3,5 s |
| Délai entre un événement et son arrivée (300 événements, test de la file, serveur et worker dans le même programme) | médiane 1,7 ms, 95 % en moins de 4,6 ms ; demandé : 100 ms |
| Réponse en flux, un mot toutes les 25 ms, par chaque serveur | 80 mots reçus au fil de l'eau ; écart médian 32 ms, 95 % sous 34 ms |
| Document Store traité par un worker, puis interrogé par chaque serveur | conforme |
| Worker tué pendant 6 exécutions | les 2 siennes échouent après 17 s (« The worker stopped during the job », code 500, état TERMINATED) ; les 4 autres aboutissent |
| Serveur tué pendant une conversation | l'autre serveur ferme le suivi après 17 s ; la session accepte un nouveau message |
| Redis arrêté puis relancé, vide | pendant l'arrêt, code 503 avec la raison ; l'exécution en cours aboutit ; ensuite tout fonctionne sans relancer les processus |
| Page **Queues** (thèmes clair et sombre, navigateur Chromium) | files, processus et tâches réels, mis à jour seuls ; les questions n'y figurent pas ; sans worker, un avertissement s'affiche |

Autres tests rejoués le 28 : `vibeflow-config` 8, `vibeflow-api` (tests unitaires) 81, `vibeflow-server` 3, `vibeflow-node-api` 4, `vibeflow-mcp` 8 et
`vibeflow-tools-native` 84 réussis (2 ignorés). Trois tests Bash dépassent leur délai quand d'autres suites tournent en même temps ; ils passent seuls.
L'application de bureau a seulement été compilée (`cargo check -p vibeflow-desktop`), pas lancée.

Défauts trouvés par ces essais et corrigés : l'état « CANCELLING » d'un traitement pouvait remplacer son état final ; l'ordre des processus changeait à
chaque rafraîchissement de la page.

### Tests automatisés — 16 décembre 2026

`cargo test --workspace --exclude vibeflow-desktop` sous Windows 11 : **184 réussis, 0 échec**, dont 35 parcours d'API. L'application de bureau n'a pas de test
automatisé ; elle est contrôlée à la main.

### Tests ciblés des stores hybrides — 17 décembre 2026

| Commande | Résultat |
|---|---|
| `cargo test -p vibeflow-kg` | 11 réussis, 1 ignoré (Neo4j) |
| `cargo test -p vibeflow-rag` | 15 réussis |
| `cargo test -p vibeflow-api` | 72 réussis, dont 40 parcours d'API |
| `cargo test -p vibeflow-server` | 3 réussis |
| `cargo test -p vibeflow-config -p vibeflow-db -p vibeflow-llm` | 20 réussis |

Le reste du workspace n'a pas été rejoué depuis le 16 décembre.

### Interface — 15 et 16 décembre 2026, navigateur Chromium, construction de débogage sauf mention contraire

| Parcours | Résultat |
|---|---|
| Création du compte, connexion, déconnexion, changement de thème conservé après redémarrage | conforme |
| Canevas : ajout, liaison, réglages, enregistrement, test, validation humaine, avertissement avant de quitter | conforme |
| Agentflows : recherche, duplication, import, export ; Marketplace et templates | conforme |
| Exécutions : filtres, partage, suppression ; ChatBot : sessions et dossier de travail | conforme |
| Outil JavaScript créé par la fenêtre, puis appelé par un flow | conforme |
| Permissions des clés API, journal des connexions, export et import du workspace | conforme |
| Serveur MCP : publication d'un agentflow, ajout du même serveur dans « MCP Servers », outil découvert, adresse et jeton masqués | conforme |
| Document Store : création, PDF de 2 pages, aperçu, traitement, modification d'un chunk, métadonnées invalides refusées | conforme |
| Indexation avec Ollama `nomic-embed-text` : 2 ajoutés, puis 0 ajouté et 2 ignorés | conforme |
| Recherche « How many days off do I get each year? » : bonne page en tête (0,72 contre 0,44) | conforme |
| Agent avec `qwen3.5:9b` et un Document Store, sur le programme `release` : recherche appelée, réponse exacte (« 27 days ») en 1 039 s | conforme, très lent |
| Nœud Agent : choix d'un serveur MCP, de ses actions et d'un Document Store, enregistrement | conforme |
| Changement de mot de passe : ancien incorrect et nouveau trop faible refusés, nouveau accepté, ancien ensuite refusé | conforme |
| DEFAULT OLLAMA AGENT avec `qwen3.5:9b` : réponse reçue en 339 s sur processeur | conforme, lent |
| Credentials : « Reveal » d'une adresse, autorisation OAuth2 avec un faux fournisseur local, détection d'une autorisation donnée dans un autre programme | conforme |
| « Generate » : champs obligatoires signalés, flow de 4 nœuds créé avec un faux modèle local, enregistré puis exécuté | conforme |
| « Listen to the webhook » : deux appels par `curl`, nœuds, sortie et état affichés en direct | conforme |
| Formulaire de contact : configuration, saisie, contact rattaché aux messages, non redemandé ensuite | conforme |
| Fichier joint : lien actif dès l'envoi et dans l'historique ; artefacts image, Markdown, HTML isolé et code, **placés à la main dans la base** | conforme |
| Compte : changement d'adresse confirmé par e-mail, mot de passe oublié puis réinitialisé (faux serveur SMTP) | conforme |
| « SSO Config » : test, activation ; connexion refusée pour une adresse sans compte, acceptée pour un compte existant (faux fournisseur Auth0) | conforme |

Défauts trouvés puis corrigés pendant ces parcours : envoi du chat du canevas, section « MCP Servers » absente des nœuds Agent déjà
enregistrés, store absent des listes après la modification d'un chunk.

### Document Stores hybrides — 17 décembre 2026, navigateur Chromium, construction de débogage

Essais avec un texte inventé de 37 chapitres et un faux fournisseur local au format OpenAI. **Aucun vrai modèle de langage n'a été utilisé** :
la qualité des résumés, des entités et des réponses n'est pas évaluée.

| Parcours | Résultat |
|---|---|
| Création du store, dossier de fichiers, aperçu, « Summary All Source », découpage fixe 4000/800 | conforme |
| Traitement suivi en direct : 11 segments, 36 chunks | conforme |
| Moteurs de graphe : Neo4j et LadybugDB « Unavailable » avec la raison, non sélectionnables ; « Test Connection » avec redb | conforme |
| « Upsert All Chunks » : vecteurs, index de mots, graphe ; pause puis reprise | conforme |
| Deux « Sync » de suite : mêmes nombres (91 nœuds, 526 relations) ; chapitre ajouté : version 2, deux entités de plus | conforme |
| Annulation d'une réindexation : `CANCELLED` en moins d'une seconde, store `STALE` | conforme |
| Vue Graphe : zoom, déplacement, sélection, double-clic, recherche, filtres, ouverture du passage source, thèmes clair et sombre | conforme |
| 10 000 nœuds synthétiques envoyés au module de dessin : 74 ms au pire par interaction | conforme |
| « Test RAG » : 11 étapes et leurs durées, 8 variantes, reranking par modèle, réponse avec citations, export JSON sans clé, réglages enregistrés | conforme |
| Suppression du store : tables, index et fichiers vides | conforme |
| Store de version 1 : écran d'origine, découpage modifiable | conforme |

Défauts trouvés puis corrigés : titre et colonne « Actions » coupés, graphe illisible, molette sans effet, double-clic ignoré, page élargie par
les détails, passage ouvert caché sous l'en-tête ; tests : traitement en échec alors que d'autres segments étaient prêts, modèles absents des
listes malgré leur credential.

### Bases vectorielles externes — 17 décembre 2026

Tests : `cargo test -p vibeflow-vectorstores` : 9 réussis, 3 ignorés ; `real_chroma` lancé à part sur le vrai serveur : réussi.
`cargo test -p vibeflow-api` : 74 réussis, dont 42 parcours d'API. Le parcours `external.rs` couvre aussi une base arrêtée, une collection
effacée par un tiers et deux stores dans la même collection.

Parcours dans le navigateur (construction de débogage), avec un vrai serveur Chroma 1.5.2 local et Ollama `nomic-embed-text` :

| Parcours | Résultat |
|---|---|
| Huit bases externes dans « Vector Store », champs de Chroma, configuration relue après rechargement | conforme |
| « Test Connection » : mauvaise adresse refusée avec la raison, bonne adresse acceptée | conforme |
| « Upsert All Chunks » : 2 ajoutés, textes et store relus directement dans Chroma ; puis 0 ajouté et 2 ignorés | conforme |
| « Test RAG » : étape « Semantic » dans Chroma, bon passage en tête | conforme |
| Retour à l'index local : collection vidée dans Chroma, store `SYNC` | conforme |

Le premier calcul d'Ollama a pris 4 min 50 s, la machine étant chargée ; les suivants moins d'une seconde.

### Utilisateurs, rôles et workspaces — 17 décembre 2026

`cargo test -p vibeflow-api -p vibeflow-core -p vibeflow-auth` : 91 réussis, 0 échec, dont 51 parcours d'API. `cargo test -p vibeflow-ui` : 15 réussis. Les 9 parcours de `team.rs` contrôlent
surtout des refus : rôle plus fort que le sien, action sur le propriétaire, lien déjà utilisé, expiré ou ouvert avec une autre adresse, compte désactivé,
membre retiré, accès par identifiant aux données d'un autre workspace, données restantes après la suppression d'un workspace.

Parcours dans le navigateur (construction de débogage), avec deux comptes ouverts en même temps :

| Parcours | Résultat |
|---|---|
| Rôle : nom avec espace refusé, « View » coché avec « Create », « Select All », création | conforme |
| Workspace : nom réservé refusé, création, agentflow de départ, autres listes vides | conforme |
| Invitation sans SMTP : lien affiché une fois, refus d'une autre adresse, ouverture du compte | conforme |
| Compte invité : menu réduit aux pages permises, arrivée sur la première, boutons de création, de modification et de suppression masqués | conforme |
| Ajout du même compte à un second workspace, puis bascule : menu du rôle de ce workspace | conforme |
| Credential partagé : visible dans l'autre workspace avec « Shared », sans bouton | conforme |
| Rôle changé, membre retiré, invitation annulée, rôle encore utilisé non supprimable, workspace renommé puis supprimé | conforme |
| ChatBot et notes avec le rôle `member` : aucun champ de saisie ni bouton d'écriture ; ChatBot complet dans l'espace personnel | conforme |
| « Inactive » : renvoi à la page de connexion à l'action suivante, nouvelle connexion refusée | conforme |

Défauts trouvés puis corrigés : plantage de l'interface si la fenêtre d'invitation se fermait avec le curseur dans le champ, bouton
« Send Invite » encore affiché après l'envoi, adresse collée avec une virgule ignorée, boutons d'écriture des notes et du ChatBot visibles pour un lecteur.

### Images envoyées aux modèles — 17 décembre 2026

`cargo test -p vibeflow-api` : 87 réussis, dont 53 parcours d'API. `cargo test -p vibeflow-llm -p vibeflow-engine` : 26 réussis.
`cargo test -p vibeflow-ui` : 16 réussis. Les formats d'OpenAI, d'Anthropic, de Gemini et d'Ollama sont comparés à leur documentation, sans appel réel.
Les tests contrôlent aussi les refus (réglage désactivé, contenu qui n'est pas une image, extension trompeuse, adresse locale, fichier d'une
autre personne) et l'absence de contenu encodé dans les messages et les traces.

**Vrai modèle** : Ollama `qwen3.5:4b-q4_K_M`, image d'un rond rouge et d'un carré bleu. Réponse : « I see a red circle and a blue square. »
Un seul essai ; il a duré 15 min 52 s, le processeur étant occupé par d'autres programmes.

Parcours dans le navigateur (construction de débogage) ; les autres lignes utilisent le modèle de test :

| Parcours | Résultat |
|---|---|
| « Allow Image Uploads » activé dans le nœud : bouton « Attach images » dans le chat de test | conforme |
| Image choisie, collée, déposée ; miniature, retrait, affichage à l'envoi et après rechargement | conforme |
| Refus : type non accepté, image de plus de 5 Mo, faux PNG | conforme |
| ChatBot : image dès le premier message, image sans texte, « Retry » | conforme |
| Chat public : image et fichier texte dans le même message | conforme |
| Exécution : nom de l'image dans l'entrée du modèle, pas de contenu encodé | conforme |

Défauts trouvés puis corrigés : images du ChatBot refusées (401) par le serveur quand la page les affiche, aucun bouton de pièce jointe avant le
premier message, image de ce premier message perdue au changement d'adresse.

### Retry as New Branch — 21 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

Tests automatiques :
- `cargo test -p vibeflow-api --lib chatbot` (2 tests). Chemin d'une branche, y compris une branche ouverte depuis
  une autre ; versions d'une question ; anciens messages sans branche ; choix de la branche par défaut.
- `--test api chatbot_retry_as_a_new_branch`. Le modèle simulé donne sa n-ième réponse selon le nombre de réponses
  qu'il a en mémoire, ce qui montre la mémoire reçue :
  - la branche ouverte sur la 2ᵉ question ne se souvient que de la 1ʳᵉ ;
  - chaque branche garde sa mémoire après une nouvelle question ;
  - `branches: {index, ids}` est présent sur la question d'origine et sur la nouvelle ;
  - une branche de branche repart de la même question ;
  - branche inconnue : 404 ; mode inconnu : 400 ;
  - la suppression de la session efface aussi la mémoire des branches.
- Toute la suite `--test api` : 76 réussis.

Dans le navigateur, avec le flow de test (modèle simulé qui répète la question). Données de `target/dev-data`
sauvegardées puis remises en place.
- Chaque question porte « Retry as New Branch » ; la dernière réponse garde « Retry ».
- Après 3 questions, « Retry as New Branch » sur la 2ᵉ : la page montre la 1ʳᵉ question et sa réponse, puis la 2ᵉ
  avec sa nouvelle réponse et « 2/2 ». La 3ᵉ question n'apparaît plus.
- « Previous branch » : retour à la branche d'origine (« 1/2 », 3 questions, bouton précédent désactivé).
  « Next branch » : retour à la nouvelle.
- Une question posée dans la nouvelle branche s'y ajoute. La mémoire de la branche contient la 1ʳᵉ question recopiée,
  la 2ᵉ et la nouvelle ; celle de la branche d'origine garde ses 6 messages.
- Après rechargement, la page rouvre la branche du dernier message.
- Journal du serveur sans erreur ni avertissement ; aucune nouvelle erreur dans la console.

### Composants d'Agentflows V2 — 24 décembre 2026 (date de l'horloge de la machine)

Quinze composants ajoutés (VF-ADR-51). Aucun vrai service n'a été appelé : chaque base et chaque service est un petit serveur local écrit pour le test.

- `cargo test -p vibeflow-vectorstores` : 22 réussis, 3 ignorés. Pour chaque base : connexion, création, écriture, recherche limitée au store, suppression,
  refus d'une taille de vecteur différente, message d'erreur du service. Redis et MongoDB : les octets de leurs protocoles sont lus et écrits.
- `cargo test -p vibeflow-rag` : 39 réussis. Découpage par langage et par jetons, sans caractère coupé.
- `cargo test -p vibeflow-rag -- --ignored browser` : pilote le **vrai navigateur installé** (Chrome) sur un site local. Texte écrit par un script 0,7 s après
  l'ouverture, attente d'un élément, liens suivis, boîte de dialogue fermée, erreurs 404, fichier au lieu d'une page, site absent. Aucun navigateur ni
  profil ne reste après l'essai.
- `cargo test -p vibeflow-tools-native -p vibeflow-llm -p vibeflow-flow-model` : 84, 23 et 16 réussis. DynamoDB et SNS : signature, versions d'une valeur, refus du
  service ; conversion de `customTool` et d'`agentAsTool`.
- `cargo test -p vibeflow-api` : 80 tests unitaires et 110 parcours, tous réussis (deux attentes fausses des tests corrigées, puis les 6 parcours concernés
  relancés). `cargo test -p vibeflow-ui` : 38 réussis.
- **Dans l'application** (navigateur Chromium, construction de débogage, faux services locaux, copie des données d'essai) : page écrite par un script lue
  par « Playwright Web Scraper » et découpée par jetons, envoyée dans Meilisearch, retrouvée par une question ; « Test Connection » ; liste des tables
  DynamoDB ; agentflow contenant `customTool` et `agentAsTool` ouvert avec le message de conversion, outils retrouvés dans les réglages de l'agent.
- **Défaut trouvé et corrigé** : la fermeture du navigateur durait plusieurs secondes, retardait la réponse et pouvait laisser un profil temporaire. Il est
  maintenant arrêté après la réponse, même en cas d'erreur, et son profil est supprimé. Une page demande tout de même quelques secondes : c'est le temps
  de démarrage du navigateur.

### Widget de chat et thème — 24 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

**Tests automatisés**
- `vibeflow-api` : 107 réussis, dont un nouveau (routes du widget appelées par trois sites, avec et sans liste de domaines ; contenu de la configuration
  publique ; clé API). `vibeflow-api --lib` : 80. `vibeflow-server` : 1, avec les en-têtes des fichiers du widget. `vibeflow-ui` : 38, dont 11 nouveaux.

**Navigateur**, avec une page servie par une autre origine locale (port 3020), au style volontairement gênant, et un modèle simulé
- Bulle : infobulle, conditions à accepter une fois, réponse en flux, avis et commentaire, formulaire de contact, retrouvés sur le serveur.
- Image et fichier texte envoyés depuis l'autre site (fichiers créés par un script), image relue après rechargement, agentflow public ou non.
- Conversation reprise après rechargement de la page ; ouverture automatique ; bouton déplacé, puis fenêtre placée au-dessus ou en dessous.
- Le style de la page ne change pas celui du widget. Limite de caractères, date et heure, pied de page, observateurs, `destroy` puis nouvel `init`.
- « Render HTML » : un tableau est affiché ; `<script>`, `onclick`, `onerror` et un lien `javascript:` sont retirés, et rien ne s'est exécuté.
- Le code « Popup Html » avec tous les réglages fonctionne dans une page (reconstruit depuis la source du dialogue, pas collé à la main).
- Pleine page (`<flowise-fullchatbot>`), formulaire du nœud Start, site refusé avec le message choisi, agentflow protégé par une clé refusé avec une
  explication, largeur de téléphone (plein écran).
- Dialogue de l'API : onglet Embed, couleur non valide refusée, enregistrement du thème, page `/chatbot/…` aux couleurs choisies, clé API associée
  (401 sans elle), exemples d'un webhook (cURL, Python, JavaScript seulement).

**Construction de production du widget seul** (profil `wasm-release`, non incluse dans un paquet) : 1,07 Mo, 407 Ko compressé avec gzip, plus 10 Ko de
JavaScript. Une question posée et sa réponse reçue avec ces fichiers.

**Défauts trouvés et corrigés**
- Le texte du widget prenait les majuscules et l'espacement de la page ; le chat en pleine page ne remplissait pas son élément ; le bouton déplacé
  recouvrait la fenêtre ; un bandeau noir apparaissait en haut de la page (nom de classe utilisé deux fois).

### Messages et configuration d'un agentflow — 23 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

**Tests automatisés**
- `cargo test -p vibeflow-api` : 106 parcours et 80 tests unitaires réussis, aucun échec.
- Six parcours nouveaux (`tests/api/messages.rs`) : filtres, pages, statistiques, feedback, export et suppression des messages ; limite d'appels sur
  l'API, le webhook et le serveur MCP ; paramètres ouverts nœud par nœud ; réécriture des réponses ; permission `agentflows:config`.
- `cargo test -p vibeflow-engine -p vibeflow-config` : 24 réussis. `cargo test -p vibeflow-ui` : 27 réussis.

**Navigateur**, sur une copie des données d'essai et un modèle simulé
- View Messages : 14 conversations, filtres par source et par feedback, trace d'une réponse, suppression d'une session et des messages filtrés (avec
  confirmation), contenu du fichier exporté, pagination, écran de téléphone, thèmes clair et sombre.
- View Leads : deux contacts.
- Configuration : les 13 rubriques s'ouvrent. Enregistrées puis relues : limite, domaines, contacts, prompts, feedback, fichiers, réécriture, valeurs
  modifiables. Champs obligatoires vides : enregistrement refusé.
- Limite de 2 appels en 20 secondes : le troisième reçoit 429, le message choisi et `retry-after`.
- Réponse réécrite dans l'API, le chat de l'éditeur et le ChatBot. Un appel change la réponse du modèle par `overrideConfig`.
- Pouce et commentaire dans le chat de l'éditeur, retrouvés dans View Messages. Même chose sans compte par l'API ; les routes de lecture répondent 401.
- Dialogue de l'API : exemples avec `overrideConfig`, chatbot rendu public, message d'accueil. Catégories modifiées dans la liste.
- Chatbot public : le troisième appel affiche le message de la limite.

**Défauts trouvés et corrigés**
- La limite d'appels et la réécriture des réponses n'étaient pas appliquées ; un paramètre ouvert sur un nœud l'était sur tous.
- Le bouton « Next » de toutes les listes paginées ne fonctionnait pas et affichait du code.
- Le code de réécriture était envoyé aux visiteurs du chatbot public.

### PostgreSQL, MySQL et MariaDB — 23 décembre 2026 (date de l'horloge de la machine)

Vrais serveurs PostgreSQL 17.9, MySQL 8.4.4 et MariaDB 11.4.5, dans un dossier temporaire, avec un certificat signé par une autorité créée pour
l'essai. MySQL et MariaDB : archives officielles, réglages d'origine pour la mémoire de tri, la taille des paquets et les classements.

**MySQL et MariaDB**
- `cargo test -p vibeflow-db` : 15 réussis sur chacun, dont un nouveau (30 lignes d'un mégaoctet triées). Aucun défaut trouvé.
- Toute la suite de l'API avec `VIBEFLOW_TEST_DATABASE` : 100 réussis sur 100 sur MySQL, 100 sur 100 sur MariaDB.
- MySQL sans TLS : mot de passe envoyé chiffré avec la clé du serveur (`caching_sha2_password`) ; TLS exigé et non proposé : refusé.
- Programme réel, construction de débogage : base de développement copiée de SQLite vers MySQL, puis de MySQL vers MariaDB (118 lignes, contenu comparé).
- Navigateur, en TLS vérifié : connexion, listes, credential déchiffré, écriture, réponse du ChatBot (MySQL) ou d'un flow (MariaDB), exécutions ;
  connexions coupées par MySQL, puis rétablies sans erreur.

**PostgreSQL**
- `cargo test -p vibeflow-db` avec `VIBEFLOW_TEST_DATABASES` et `VIBEFLOW_TEST_CA` : 14 réussis, dont 6 nouveaux, joués sur SQLite et PostgreSQL :
  mêmes tables et colonnes, mêmes valeurs, mêmes comparaisons, même ordre, copie dans les deux sens, base Flowise synthétique refusée puis copiée,
  TLS (bon certificat, autre nom, autorité inconnue), connexion refusée sans montrer le mot de passe.
- Toute la suite de l'API avec `VIBEFLOW_TEST_DATABASE`, une base par test : 99 réussis sur 100 en deux moitiés parallèles, machine chargée ;
  le dernier a dépassé les 20 secondes laissées à une connexion et passe trois fois sur trois quand il est rejoué à part.
- Sur SQLite : API 100, `vibeflow-api --lib` 73, `vibeflow-config` 7, `vibeflow-server` 3, `vibeflow-mcp` 8, `vibeflow-tools-native` 81 réussis (2 ignorés).
- Programme réel, construction de débogage : `copy-database` de la base de développement (118 lignes), refus d'une base non vide, d'un mauvais mot
  de passe et d'un mauvais nom de certificat ; source identique après la copie.
- Navigateur, sur cette base en TLS vérifié : connexion, listes, credential déchiffré, variable créée et changée, question dans le ChatBot, exécutions ;
  connexions coupées par le serveur, puis rétablies sans erreur.
- Trois défauts corrigés pendant l'essai : tri des textes selon la langue du serveur, message illisible d'un serveur qui ne parle pas anglais, et
  secrets du serveur lisibles par les programmes que lancent les outils (défaut plus ancien, contrôlé par deux nouveaux tests).

Non vérifié : une vraie base Flowise sur un serveur ; un grand volume de données ; les autres versions de ces trois moteurs.

Pour rejouer l'essai : `VIBEFLOW_TEST_DATABASES="postgres://compte:motdepasse@127.0.0.1:5432/postgres mysql://…"` (`vibeflow-db`) et
`VIBEFLOW_TEST_DATABASE=postgres://…` (`vibeflow-api --test api`). Les bases `vf_…` créées restent sur le serveur : utilisez un serveur d'essai.

### Composio — 23 décembre 2026 (date de l'horloge de la machine)

Le vrai service Composio n'est jamais appelé : un faux service local suit la description OpenAPI 3.1 qu'il publie.
- `cargo test -p vibeflow-tools-native` : 80 réussis, dont 3 nouveaux (`composio`) : listes sur deux pages, comptes actifs seulement, application
  sans authentification, requête d'exécution, erreurs du service, clé masquée, choix manquants ou d'une autre application, identifiant encodé.
- `cargo test -p vibeflow-api --lib --test api` : 73 et 100 réussis. `composio::` : listes du formulaire sans jeton, outil dans un agent et dans un nœud
  Tool, arguments du nœud Tool, choix manquants. `vibeflow-config` : 6 réussis.
- `cargo test` dans `crates/frontend/vibeflow-ui` : 23 réussis.
- Navigateur, construction de débogage : credential manquant puis choisi, application, compte et actions, changement d'application, enregistrement
  relu, action exécutée depuis le chat, refus du service.
- Deux défauts du formulaire corrigés, communs à toutes les listes lues par le serveur : les actions d'un ancien réglage restaient affichées, et
  l'ancienne liste de comptes restait proposée après une erreur.

Non vérifié : le vrai service, ses quotas, et les flows importés dont les identifiants viennent de son ancienne API.

### Code Interpreter — 23 décembre 2026 (date de l'horloge de la machine)

Le vrai service E2B n'est jamais appelé : un faux service local suit le protocole lu dans ses sources publiques.
- `cargo test -p vibeflow-tools-native --lib` : 77 réussis, dont 5 nouveaux (`code_interpreter`) : requêtes et en-têtes, clé absente du bac à
  sable et des erreurs, images et pages, limites, erreur Python, réponse coupée, dépassement du temps, arrêt ; le bac à sable est supprimé
  dans tous ces cas.
- `cargo test -p vibeflow-api --lib --test api` : 73 et 99 réussis. `code::` : outil dans un agent et dans un nœud Tool, image relue par son adresse,
  historique, trace, flux, accord d'une personne avant l'exécution, clé absente ou refusée.
- `vibeflow-engine` et `vibeflow-nodes-agentflow` : 16 et 2 réussis.
- Navigateur, construction de débogage : outil et credential choisis, enregistrement relu, graphique et tableau dans le chat, après rechargement,
  dans la page Executions et sur la page publique du ChatBot ; script d'une page non exécuté ; erreur Python ; vue publique sans credential.

Non vérifié : le vrai service, ses délais et ses quotas ; la qualité du code écrit par un vrai modèle.

### Web Browser — 23 décembre 2026 (date de l'horloge de la machine)

Aucun vrai site ni vrai modèle : un site et un service au format OpenAI locaux, ou les modèles simulés.
- `cargo test -p vibeflow-api --lib --test api` : 73 et 97 réussis. `browser::` : outil dans un agent et dans un nœud Tool, variable dans la
  configuration du modèle, redirection, liens complétés, page qui essaie de fermer son cadre, passage trouvé dans une page longue, résumé,
  page vide, JSON, 404, adresse `file:` refusée, choix manquants, credential inconnu, vue publique sans credential.
- `vibeflow-rag` : 37 réussis, dont les liens d'une page. `vibeflow-engine`, `vibeflow-nodes-agentflow` et `vibeflow-tools-native` : 16, 2 et 72.
- Navigateur, construction de débogage : les deux formulaires dans celui de l'outil, credentials, enregistrement relu puis rouvert, résumé,
  recherche dans une page de 30 passages dont 4 gardés, erreurs, arguments du nœud Tool, page Tools.

Non vérifié : de vrais sites, de vrais modèles, la qualité des réponses.

### OpenAPI Toolkit — 23 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé : le service d'essai et son fichier OpenAPI sont locaux.
- `cargo test -p vibeflow-tools-native --lib` : 72 réussis, dont 5 nouveaux (`openapi_tests`). Lecture YAML et JSON, références, serveurs à variables ou
  relatifs, opérations sans nom, paramètres du chemin ; adresses, listes, formulaires, `multipart`, textes ; valeurs `.` et `..` refusées ;
  11 fichiers ou réglages faux avec leur explication ; alias YAML et références qui se multiplient.
- `cargo test -p vibeflow-api --lib --test api` : 72 et 95 réussis. `openapi::` : listes du formulaire, agent, « Return Direct », nœud Tool, code
  personnalisé, variables, question qui essaie d'ajouter un champ (nœuds Tool et HTTP), `$flow` des outils personnalisés.
- `vibeflow-engine` et `vibeflow-nodes-agentflow` : 16 et 2 réussis.
- Navigateur, construction de débogage : fichier YAML choisi, erreur sans fichier, opérations et serveur chargés, en-tête avec une variable,
  enregistrement relu, exécutions (lecture, création, suppression, 404, 401, retour direct), vue publique sans trace du service, page Tools.

Défauts plus anciens trouvés et corrigés : une question avec des guillemets cassait les arguments JSON d'un nœud Tool et le corps JSON d'un nœud HTTP ;
`$flow.state` manquait aux outils personnalisés et `$flow.input` y donnait les arguments au lieu de la question.

Non vérifié : de vrais services et leurs fichiers, souvent bien plus grands.

### Serveurs MCP du catalogue — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé, sauf un vrai PostgreSQL 17 : une base temporaire de cette machine, supprimée après les essais.
- `cargo test -p vibeflow-tools-native --lib` : 67 réussis, dont 8 nouveaux (`server_tests`). Brave Search : adresse et valeurs envoyées par
  les outils, lieux avec leurs détails, résumé attendu puis lu, clé absente des erreurs. GitHub, Browserless, Pipedream, Teradata : adresses et
  en-têtes. Sequential Thinking : compte des pensées et des branches.
- `postgres_reads_and_never_writes`, ignoré par défaut, réussi sur PostgreSQL 17 : types courants lus ; huit façons d'écrire refusées
  (plusieurs instructions, `COMMIT`, `WITH … DELETE`, `EXPLAIN ANALYZE DELETE`, fonctions qui écrivent ou rouvrent la transaction), table intacte.
  Pour le relancer : `PG_TEST_URL` (compte qui peut créer une table) et `-- --ignored`.
- `cargo test -p vibeflow-flow-model --lib` : 15 réussis, dont le remplacement de Supergateway. `vibeflow-engine` et `vibeflow-mcp` : 16 et 7 réussis.
- `cargo test -p vibeflow-api --lib --test api` : 72 et 92 réussis. `servers::` : les sept serveurs dans un agent ou un nœud Tool, chacun avec sa clé.
- Navigateur, construction de débogage : GitHub et Pipedream ajoutés à un agent, actions chargées et cochées, enregistrement relu,
  exécution ; une action non cochée n'existe pas pour l'agent. Requête SQL sur la vraie base, `DROP TABLE` refusé. Un agent avec Supergateway s'ouvre avec
  « Custom MCP », s'enregistre et s'exécute.

Défaut plus ancien trouvé et corrigé : les variables (`{{$vars.…}}`, `{{question}}`…) écrites dans la configuration d'un outil ou d'un serveur MCP
d'un agent n'étaient pas remplacées ; elles l'étaient dans un nœud Tool. Une valeur insérée dans une configuration JSON ne peut pas en
changer la structure.

Non vérifié : les vrais services ; les noms et arguments viennent de la documentation des serveurs de référence, pas de leur `tools/list`.

### Outils Jira et Stripe — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé : les échanges passent par de faux services locaux, écrits d'après la documentation des deux services.
- `cargo test -p vibeflow-tools-native --lib` : 59 réussis, dont 10 nouveaux (`work_tests`, `jira::tests`). Jira Cloud et serveur : adresses,
  textes riches ou simples, pages suivantes, requêtes JQL, changement de statut par nom, erreurs. Stripe : adresse et valeurs envoyées par chacune des 20
  fonctions, montants non entiers refusés, clé masquée dans une erreur. Chaque case des deux formulaires donne au moins une fonction.
- `jira_behind_a_private_authority`, ignoré par défaut, réussi contre un serveur HTTPS local signé par une autorité d'essai : refusé sans le
  certificat, accepté avec. Pour le relancer : `JIRA_TEST_URL`, `JIRA_TEST_CA` et `-- --ignored`.
- `cargo test -p vibeflow-api --lib --test api` : 72 et 90 réussis. `mail::jira_and_stripe_in_an_agent_and_in_a_tool_node` : les deux outils dans le
  même agent, chacun avec sa clé ; Jira dans un nœud Tool.
- Comparaison avec le formulaire Jira d'origine : mêmes noms et mêmes libellés, aucun ne manque.
- Navigateur, construction de débogage : formulaires remplis, enregistrés et relus ; recherche et changement de statut dans Jira, solde et
  factures de Stripe exécutés ; fiches des 17 et 20 fonctions ; journal du serveur sans erreur.

Non vérifié : les vrais services ; le choix du fichier de certificat dans le formulaire de Jira (bloqué par une règle du navigateur d'essai
sur les fichiers `.pem`).

### Outils Google Agenda, Drive, Docs et Sheets — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé : les échanges passent par de faux services locaux, écrits d'après la documentation de Google.
- `cargo test -p vibeflow-tools-native --lib` : 49 réussis, dont 10 nouveaux (`google_tests` et les tests des modules `google_*`). Adresses
  et corps des demandes, pages suivantes, heures et fuseaux, journées entières, envoi d'un fichier, lecture d'un document Google,
  partage et changement de propriétaire, positions dans un document, plages de cellules, refus expliqués, identifiant dangereux
  refusé avant l'envoi. Chaque entrée des quatre formulaires fixe bien un argument de chaque action qui l'affiche.
- `cargo test -p vibeflow-api --test api` : 89 réussis. `mail::google_accounts_in_an_agent_and_in_a_tool_node` : les quatre outils dans
  le même agent, chacun avec son compte ; Sheets dans un nœud Tool.
- `cargo test -p vibeflow-ui a_chosen_component` : un champ qui apparaît après un choix enregistre sa valeur par défaut.
- Comparaison avec les formulaires d'origine : toutes les entrées et actions y sont, aux écarts de VF-ADR-41 près.
- Navigateur, construction de débogage : un agent avec Drive, Docs et Agenda et un nœud Tool avec Sheets exécutés ; partage d'un fichier
  saisi dans le formulaire (adresse du fichier, rôle, type, notification éteinte), enregistré et reçu tel quel par le faux service ;
  fiches des 13, 14, 9 et 10 fonctions ; adresses d'autorisation de Google construites (non ouvertes).
- Défaut trouvé pendant cet essai et corrigé : « Calendar ID » affichait « primary » sans l'enregistrer. Après correction, une action
  cochée dans l'éditeur enregistre `calendarId`, `maxResults` et `singleEvents`.

Non vérifié : les vrais services de Google et l'autorisation d'un compte.

### Outils Microsoft Outlook et Teams — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé et aucun message réel n'est envoyé : tous les échanges passent par de faux services locaux, écrits
d'après la documentation de Microsoft Graph.
- `cargo test -p vibeflow-tools-native --lib` : 39 réussis, dont 8 nouveaux (`graph_tests`, `outlook::tests`, `teams::tests`). Adresses et
  corps des demandes, pages suivantes, jeton jamais envoyé à une autre adresse, valeur du nœud qui l'emporte, heures et
  fuseaux, refus expliqués (401, 403, 404, 429), identifiant dangereux refusé. Chaque entrée des deux formulaires fixe bien un
  argument de chaque action qui l'affiche.
- `cargo test -p vibeflow-api --lib --test api` : 72 et 88 réussis. `mail::outlook_beside_gmail_and_teams_in_a_tool_node` : Gmail et
  Outlook dans le même agent écrivent chacun avec son compte ; Teams dans un nœud Tool avec les valeurs de « Workplace Chat ».
- Comparaison avec les formulaires d'origine : toutes les entrées, actions et conditions d'affichage y sont.
- Navigateur, construction de débogage : agent avec Outlook (action ajoutée, destinataire et objet saisis, enregistrés, puis envoi
  reçu par le faux service), nœud « Post to Teams » du modèle ouvert et exécuté dans un flow à part, fiches des 20 et
  29 fonctions, formulaire du credential Teams, adresse d'autorisation de Microsoft construite (non ouverte).

Non vérifié : les vrais Outlook et Teams, l'autorisation d'un compte Microsoft, le modèle « Workplace Chat » exécuté en entier.

### Outils Gmail et Slack — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé et aucun message réel n'est envoyé : tous les échanges passent par de faux services locaux.
- `cargo test -p vibeflow-tools-native --lib` : 31 réussis, dont 9 pour ces outils. Gmail : adresses, corps des demandes, objet et noms
  accentués, tentative d'ajout d'un en-tête par l'objet, valeur du nœud qui l'emporte, message lu avec ses pièces jointes, brouillon changé
  sans perte, identifiant dangereux refusé, droit manquant expliqué. Slack : les huit outils, pages suivantes, refus et attente
  demandée. Le jeton n'apparaît dans aucune réponse ni erreur.
- `cargo test -p vibeflow-flow-model --lib` : 14 réussis, dont le déplacement des serveurs MCP.
- `cargo test -p vibeflow-api --lib --test api` : 72 et 87 réussis. `mail::` : Gmail dans un agent et dans un nœud Tool (deux actions), Slack
  avec un jeton de bot dans les deux, liste des actions, import d'un agent de l'application d'origine.
- Navigateur, construction de débogage : formulaire Gmail (credential, type, actions, champs propres à chaque action), actions de Slack
  chargées, enregistrement. Un agent avec Slack parmi ses outils s'ouvre avec Slack dans « MCP Servers ». Exécutions avec le modèle
  simulé et un faux service. Nœud « Post to Slack » du modèle « Workplace Chat » ouvert, puis exécuté dans un flow à part. Fiche des 24
  fonctions dans Tools → Native Tools.

Non vérifié : les vrais Gmail et Slack, l'autorisation de leurs comptes, le serveur MCP de Slack (seuls l'adresse et l'en-tête sont testés).

### Chargeurs de documents — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé : tous les échanges passent par de faux services locaux.
- `cargo test -p vibeflow-rag` : 36 réussis. Pour chaque service : adresse, en-tête de la clé, pages suivantes, forme des documents.
  Clé absente des messages d'erreur, service occupé redemandé, redirection vers un autre serveur refusée. S3 : liste en deux pages,
  signature, noms avec des caractères spéciaux, accès refusé. GitHub : chemins ignorés, fichiers sans texte laissés de côté. Jira :
  retour à l'ancienne recherche d'un serveur. EPUB : ordre de lecture, titres, un document par livre. Dossier Notion. Résultats
  refusés d'une fonction.
- `cargo test -p vibeflow-llm --lib aws` : 3 réussis, dont la signature comparée à l'exemple S3 publié par AWS.
- `cargo test -p vibeflow-api --lib --test api` : 70 et 84 réussis. `loaders::` : Jira lu avec la clé du credential, store simple et store
  hybride, clé jamais montrée ; fonction JavaScript avec ses variables et celles du workspace ; 37 chargeurs au catalogue ; liste des
  fichiers de Google refusée sans compte connecté.
- Navigateur, construction de débogage : 37 chargeurs dans la liste, avec la recherche. Confluence rempli au clavier avec
  son credential : aperçu, traitement, état « SYNC ». Custom Document Loader : exemple affiché, puis fonction qui lit une adresse.
  FireCrawl : champs du mode choisi seulement. Google Drive : liste demandée sans credential refusée avec un message ; credential
  prérempli. GitHub, S3 Directory et Unstructured : aperçu demandé à l'API de la même application. Aucune erreur du serveur.

Défauts trouvés par ces essais et corrigés : un certificat mal collé dans « API Loader » était ignoré sans message ; les refus de S3
répétaient le numéro de l'erreur.

Non vérifié : les vrais services, l'autorisation d'un compte Google, et les paquets de `dist\windows`, construits avant.

### Embeddings et modèles de chat — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai fournisseur n'est appelé : tous les échanges passent par de faux services locaux.
- `cargo test -p vibeflow-llm --lib` : 22 réussis. Signature AWS comparée à l'exemple « get-vanilla » publié par AWS ; événements binaires
  d'AWS coupés en deux ou abîmés ; flux interrompu refusé ; rôle AWS et ses clés temporaires ; nom avec préfixe de région trouvé puis gardé.
  Vertex AI : l'assertion est vérifiée avec la clé publique (paire de clés créée pour le test), un seul jeton pour tous les appels.
  Watsonx : échange de la clé. Embeddings : paquets, ordre des vecteurs, champs propres à chaque service, vecteur manquant. Le contenu
  d'un mauvais credential n'est pas répété. Le catalogue et le code offrent exactement les mêmes modèles.
- `cargo test -p vibeflow-api --lib --test api` : 70 et 80 réussis. `models::` : un Document Store indexé puis interrogé avec Mistral
  Embeddings, clé refusée sans être montrée, listes de modèles, agentflow avec NeMo Guardrails, réglages manquants nommés, JSON de
  Google masqué.
- `cargo test -p vibeflow-ui -- inputs` : 3 réussis, dont les valeurs par défaut d'un modèle choisi.
- Navigateur, construction de débogage : Vertex AI et sa liste de modèles, puis Bedrock choisi, réglé, enregistré et interrogé depuis le chat
  du canevas ; la requête signée arrive avec la température, la réponse s'affiche. Document Store indexé avec LocalAI Embedding, puis
  interrogé. Formulaires des credentials Google Vertex Auth et IBM Watsonx. Aucune erreur du serveur.

Défaut trouvé pendant cet essai et corrigé : les valeurs par défaut des modèles étaient affichées sans être envoyées (VF-ADR-37).

Non vérifié : les vrais services ajoutés, et les paquets de `dist\windows`, construits avant.

### Outils de recherche et de lecture du web — 22 décembre 2026 (date de l'horloge de la machine)

Aucun vrai service n'est appelé : tous les échanges passent par de faux services locaux.
- `cargo test -p vibeflow-tools-native -p vibeflow-rag --lib` : 22 et 19 réussis. Pour chaque service : adresse appelée, clé envoyée,
  réglages, lecture de la réponse, clé absente, erreur du service. La clé n'apparaît pas dans l'erreur d'un service injoignable. Arxiv :
  flux, longueur maximale, texte d'un PDF, PDF manquant. Web Scraper : profondeur, nombre de pages, sitemap, autre site jamais lu.
- `--test api` : 78 tests. 77 réussis dans la suite complète ; le dernier (`every_tool_of_the_catalogue_is_offered_with_its_schema`) avait une
  adresse mal écrite dans le test, corrigée, puis a réussi. `an_agent_searches_the_web` : un agent interroge un faux SearXNG ; le credential
  choisi est déchiffré pour l'outil ; credential inconnu refusé.
- Navigateur, construction de débogage : les outils sont dans la liste de l'agent et dans « Tools › Native Tools » (26). Réglages de Tavily
  affichés. SearXNG choisi, enregistré, puis appelé depuis le chat du canevas : la réponse du faux service arrive. Tavily sans credential :
  « connect a credential with an API key ».

Non vérifié : les vrais services Tavily, Brave, Serper, SerpApi, SearchApi, Exa, Google, SearXNG, WolframAlpha et Arxiv.

### Text to Speech — 21 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

Tests automatiques : `cargo test -p vibeflow-api --lib tts` (2 tests) et `--test api tts` (2 scénarios). Un serveur local
répondait comme OpenAI et Eleven Labs :
- `answers_are_read_aloud` : `tts_error` sans fournisseur ou sans texte ; `isTTSEnabled` dans `chatflows-uploads` et
  `public-chatbotConfig` ; format des événements `tts_start`, `tts_data`, `tts_end` ; le son reçu est celui du service ;
  corps envoyé à OpenAI ; une panne du service (500) donne `tts_error`. Sans `autoPlay`, aucun événement dans la
  prédiction ; avec `autoPlay`, la lecture arrive avant `metadata` avec le même `chatMessageId`, et un échec ne laisse
  que `tts_end`. Un visiteur est refusé sur un flow non public et accepté sur un flow public ; le mode « réglage dans
  le corps » est refusé sans session.
- `voices_tests_and_aborts` : voix OpenAI (liste fixe) et Eleven Labs (`/v2/voices`, `xi-api-key`) ; essai du
  dialogue ; arrêt refusé (400) sans identifiants ; arrêt en cours de lecture : `tts_start` puis `tts_abort`.

`cargo test -p vibeflow-ui` : 22 réussis, dont le décodage base64 des morceaux de son (`voice`) et la validation du
dialogue (`canvas::voice`).

Dans le navigateur, un petit serveur local (port 3051) tenait le rôle d'OpenAI TTS et gardait chaque requête. Il
renvoyait 3 secondes de silence en MP3, en morceaux espacés. Données de `target/dev-data` sauvegardées puis remises en
place.

- Défaut trouvé et corrigé : la politique de sécurité des pages (CSP) bloquait le son créé par la page (adresses
  `blob:`), erreur 4 du lecteur. Ajout de `media-src 'self' blob:` dans `vibeflow-server/src/ui.rs`, puis nouvel essai.
- Canevas → Settings → **Text to Speech** : « None » au départ. OpenAI TTS montre le lien de documentation, Connect
  Credential, Voice, Base URL, Model, « Automatically play audio » et Test Voice. Sans credential, Voice, Test et Save
  sont désactivés.
- Une fois le credential choisi, les 10 voix arrivent du serveur, « Alloy » par défaut. Choix de « Nova ».
- Test : le service reçoit `gpt-4o-mini-tts`, `nova`, la phrase d'essai, `mp3` et la clé du credential ; le lecteur
  « Test Voice » joue les 3 secondes.
- Enregistrement : « Text To Speech Configuration Saved » ; colonne `textToSpeech` avec `status`, `voice`, `autoPlay`
  et l'adresse ; `isTTSEnabled` passe à `true` dans les deux routes.
- Chat du canevas avec lecture automatique : le son de la réponse commence pendant le flux ; le bouton passe à « Stop
  reading » puis revient à « Read aloud » à la fin (3,00 s jouées, événement `ended`).
- Bouton « Read aloud » : lecture à la demande ; un second clic arrête le son (0,21 s jouées) et appelle
  `/text-to-speech/abort`.
- Page **ChatBot** : pas de haut-parleur avec un flow sans fournisseur ; avec le flow réglé, « Read aloud » lit la
  réponse jusqu'au bout.
- Service injoignable : toast « TTS failed: … », le bouton revient au repos, un avertissement dans le journal du
  serveur (sans la clé).
- Après la correction, console du navigateur sans erreur.

### Speech to Text — 16 et 21 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

Tests automatiques : `cargo test -p vibeflow-api --lib stt` (2 tests) et `--test api stt` (2 scénarios). Un serveur local
répondait comme les 5 services :
- `a_recording_becomes_the_question` : enregistrement refusé (400) tant qu'aucun fournisseur n'est allumé ;
  `isSpeechToTextEnabled` suit le réglage ; OpenAI Whisper reçoit le fichier, `whisper-1`, la langue, la
  température et l'instruction. Le texte devient la question : réponse `question`, historique, métadonnée du flux.
  L'enregistrement est gardé avec le message, et un service en panne arrête l'exécution (502, avec la raison).
- `each_provider_is_spoken_to_in_its_format` : route ChatBot `/chatbot/transcribe` et liste `stt-engines`.
  Groq (`whisper-large-v3`, `verbose_json`, langue choisie dans le ChatBot), Assembly AI (envoi, demande puis
  suivi jusqu'à `completed`), Azure (définition `locales`, `profanityFilterMode`, `channels`, version d'API par
  défaut).

`cargo test -p vibeflow-ui` : 20 réussis, dont les réglages du dialogue (`canvas::speech`), les noms
d'enregistrement (`audio`) et la validation des Follow-up Prompts.

Dans le navigateur, un petit serveur local (port 3049) tenait le rôle d'un service compatible OpenAI et gardait chaque
requête. Le panneau du navigateur n'a pas de micro : le micro de la page a été remplacé par un son généré
(oscillateur WebAudio). L'enregistrement réel par `MediaRecorder`, l'envoi et l'affichage ont donc tourné, mais pas
un vrai micro. Données de `target/dev-data` sauvegardées puis remises en place.

- Canevas → Settings → **Speech to Text** : « None » au départ, puis 5 fournisseurs.
  - LocalAi STT montre Connect Credential, Base URL, Language, Model, Prompt et Temperature.
  - La liste des credentials ne montre que le type LocalAI.
  - Enregistrer sans credential : refus, « Speech to Text (LocalAi STT): Connect Credential is required ».
- Enregistrement : « Speech To Text Configuration Saved » ; colonne `speechToText` avec `status: true`, l'adresse et
  la langue ; `isSpeechToTextEnabled` passe à `true`.
- Chat du canevas : bouton micro ; pendant l'enregistrement, point rouge et durée (00:11), boutons d'annulation et
  d'arrêt. À l'arrêt, l'envoi part seul.
  - Le service a reçu un vrai fichier webm (signature `1a45dfa3`, 265 Ko), `whisper-1`, `fr` et la clé du credential.
  - Le message affiche la transcription « Quelle est la capitale du Japon ? » avec le fichier joint, et le modèle
    répond à cette question. Tout est encore là après rechargement de la page.
- Micro refusé (le navigateur renvoie `NotAllowedError`) : « Microphone permission denied. Allow it in your browser
  settings. », aucun enregistrement.
- Page **ChatBot** :
  - Avec un flow sans fournisseur, Recorder est désactivé, titre « No speech-to-text engine configured ».
  - Avec le flow réglé : enregistrement puis transcription ajoutée au texte déjà tapé (« Dis-moi : Quelle est la
    capitale du Japon ? »). Rien n'est envoyé tant que l'utilisateur ne valide pas.
- Journal du serveur : aucune erreur, aucun avertissement ; console du navigateur sans erreur.

### Follow-up Prompts — 16 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

Tests automatiques : `cargo test -p vibeflow-api --lib followups` (2 tests) et `--test api followups` (2 scénarios avec un
faux Ollama local : questions dans la réponse en texte JSON, dans l'historique, dans l'événement `metadata` en liste ;
instruction `{history}` remplacée, schéma `questions` envoyé ; aucune relance si la réponse du modèle est illisible, si le
réglage est éteint ou si le serveur ne répond pas, et la réponse part quand même). Validation de l'écran :
`the_settings_are_checked_before_saving`.

Dans le navigateur, un petit serveur local (port 3039) tenait le rôle d'Ollama et gardait chaque requête. Données de
`target/dev-data` sauvegardées puis remises en place.

- Canevas → Settings → **Configuration** : interrupteur « Enable Follow-up Prompts », liste « Providers » avec les
  7 fournisseurs.
- Enregistrer sans fournisseur : refus, « Follow-up Prompts: choose a provider ». OpenAI sans credential : refus,
  « Follow-up Prompts (OpenAI): Connect Credential is required ».
- Ollama choisi : Base URL, Model Name, Prompt et Temperature (0.7) remplis avec leurs valeurs par défaut ; OpenAI :
  credential, liste de modèles, Temperature 0.9.
- Enregistrement : « Configuration saved » ; `chatbotConfig.followUpPrompts = {"status": true}` et colonne
  `followUpPrompts` avec le fournisseur, l'adresse, le modèle, l'instruction et la température.
- Chat de test du canevas : après la réponse, trois puces « Try these prompts » ; le faux Ollama a reçu `POST /api/chat`
  (modèle choisi, température 0.7, schéma `questions`, instruction contenant la réponse). Un clic sur une puce pose la
  question ; les puces reviennent après un rechargement de la page (historique).
- Page **ChatBot** avec le même flow : puces sous la réponse ; un clic pose la question.
- Journal du serveur : aucune erreur, aucun avertissement.
- Défaut trouvé et corrigé : à la première frappe dans un champ du fournisseur, l'interface paniquait (lecture du réglage
  pendant sa propre mise à jour) et les champs étaient redessinés à chaque touche ; corrigé (clé lue avant la mise à jour,
  fournisseur choisi en mémo), puis vérifié en tapant dans les champs.

### Traceurs et métriques — 16 décembre 2026 (date de l'horloge de la machine), navigateur Chromium, construction de débogage

Serveur lancé avec `ENABLE_METRICS=true` ; un petit serveur HTTP local (port 3029) tenait le rôle des services de traces
et gardait chaque requête reçue. Données de `target/dev-data` sauvegardées puis remises en place.

- Démarrage : le journal annonce « Metrics: Prometheus, GET /api/v1/metrics ».
- `GET /api/v1/metrics` après connexion : 200, `text/plain; version=0.0.4; charset=utf-8`, jauge `vibeflow_version_info`,
  mesures du processus, une série par route (`/api/v1/chatflows/{id}`). Après les essais : `agentflow_prediction_internal`
  à 2, deux `POST /api/v1/credentials`, deux `PUT /api/v1/chatflows/{id}`, comme les actions faites.
- Canevas → Settings → **Analytics** : les 7 services, chacun avec son credential, son champ (Project Name, Release) et
  son interrupteur ; le réglage déjà enregistré est relu (badge « ON », projet affiché).
- Phoenix : « - Create New - » ouvre le formulaire du type « Phoenix API » (API Key, Endpoint) ; le credential créé est
  choisi aussitôt.
- Lunary allumé sans credential : enregistrement refusé, « Lunary: connect a credential before turning it on ».
- Enregistrement : « Analytic Configuration Saved » ; le JSON `analytic` relu contient LangSmith (`vf-ui`) et Phoenix
  (`px-ui`), rien pour les services sans credential ni interrupteur.
- Question posée dans le chat de test du canevas : le service local a reçu `POST /runs/batch` (en-tête `x-api-key`, racine
  « Flow de test » avec question et réponse, enfant `llm` avec messages, jetons et fournisseur, heures emboîtées) et
  `POST /px/v1/traces` en protobuf (en-tête `authorization: Bearer …`, attributs OpenInference, projet `px-ui`).
- Journal du serveur : aucune erreur, aucun avertissement.
- Défaut trouvé et corrigé : une requête refusée avant le routage (401) portait l'étiquette `path="unmatched"` ; elle porte
  maintenant `path="refused"` (401, 403, 429), vérifié par `observe::metrics_need_an_account_and_the_setting`.
- Constaté pendant la construction : des sorties de compilation plus récentes que les sources (horloge de la machine
  reculée) faisaient croire à cargo que l'interface était à jour. Les sources concernées ont été touchées et reconstruites ;
  l'erreur de compilation alors révélée (fermeture d'enregistrement `FnOnce`) a été corrigée avant l'essai.

### Évaluations — 18 et 19 décembre 2026, navigateur Chromium, construction de débogage

`cargo test -p vibeflow-api` : **44 tests unitaires et 64 parcours réussis, 0 échec**. Les 5 parcours de `tests/api/evaluations.rs` couvrent :

- l'import CSV (en-têtes, guillemets, BOM, colonnes en trop), l'ordre, les dates, la suppression groupée et le réordonnancement des datasets ;
- les champs propres à chaque type d'évaluateur et les valeurs refusées ;
- une évaluation sur deux flows, ses métriques, ses versions, son obsolescence et sa relance ;
- le mode « une seule conversation », les échecs du modèle et les flows d'un autre utilisateur ;
- la note donnée par un modèle (modèle de test), avec la liste `/evaluations/models`.

Dans le navigateur, avec le compte local de test et des données synthétiques :

- **Datasets** : création par le formulaire avec un CSV de 3 colonnes et une ligne d'en-tête. 3 lignes importées, en-tête sauté, seules
  les 2 premières colonnes gardées. Le titre « Dataset : Questions simples » s'affiche. La 3e ligne, déplacée en tête, reste en tête après
  rechargement. Le geste à la souris de l'outil d'automatisation ne déclenche pas le glisser-déposer natif ; les événements de
  glisser-déposer ont donc été envoyés aux lignes.
- **Evaluators** : création d'un évaluateur texte « Contains Any », puis d'un évaluateur « LLM based Grading ». L'exemple « Hallucination »
  remplit le prompt et le schéma (score, reasoning). La liste affiche le résumé de chacun.
- **New Evaluation** : assistant en 3 étapes (dataset, flow « Flow de test », évaluateur texte, note par Ollama `qwen3.5:4b-q4_K_M` avec un
  contexte de 8192). « Start Evaluation » reste grisé tant qu'aucun évaluateur à note n'est coché. L'évaluation passe en PENDING et la page de
  résultats se relit toute seule.
- **Note par un vrai modèle** : Ollama a noté la première réponse (`score` 1 et une phrase de justification), affichée dans le détail sous
  « Graded by the model ». Le modèle réfléchit avant de répondre, à 3 jetons par seconde : environ 15 minutes pour une réponse.
- **Résultats** : une évaluation sans modèle de notation se termine en quelques secondes (3 réussites sur 3). Les cartes, les 3 graphiques
  (taux de réussite, latence, jetons), le tableau par ligne et le détail d'une exécution (latences, jetons, nœuds, évaluateurs) s'affichent.
- **Obsolescence, relance, versions, suppression** :
  - après la modification d'une ligne du dataset, le bandeau « outdated » nomme le dataset ;
  - la relance, après confirmation, ouvre la version 2/2, sans bandeau ;
  - l'historique liste les 2 versions et ouvre la version 1 ;
  - la liste regroupe les versions sous le nom ;
  - la suppression « toutes les versions » retire les deux.
- **Défaut trouvé et corrigé** : la trace d'un agentflow ne garde que les messages donnés à un nœud. Le modèle de chaque nœud était donc
  vide dans le détail. Il est maintenant lu dans la définition du flow (test unitaire `metrics_come_from_the_model_nodes` complété).
- **Arrêt du serveur pendant une évaluation** : l'évaluation notée par Ollama est passée en « error » au redémarrage, avec le message « The
  server stopped before the end of the evaluation ». Second défaut corrigé : la carte « Total Runs » affichait 0 alors qu'une ligne était
  faite. Les totaux sont maintenant enregistrés après chaque ligne, ce qui montre aussi la progression pendant l'exécution. Un arrêt du
  serveur leur ajoute le message au lieu de les effacer (test unitaire `an_interrupted_evaluation_keeps_its_totals`).
- Après correction, le détail d'une exécution nomme le fournisseur du modèle de chaque nœud (`vibeflowMockChat` pour le flow de test).

### Pages dessinées et « Use page images » — 18 décembre 2026

Les pages sont dessinées par `hayro` (VF-ADR-29). `cargo test -p vibeflow-rag` : 19 réussis. `cargo test -p vibeflow-api` : 94 réussis, dont
59 parcours d'API. Les tests dessinent une page de texte en police standard, une photo JPEG, une page d'un bit lue à l'envers et tournée, un fax
Group 4, un dessin sans texte ; une page blanche est ignorée. Ils contrôlent aussi l'option, son refus sans modèle qui lit les images, son
enregistrement avec le chargeur et la liste des modèles filtrée.

Parcours dans le navigateur (construction de débogage) :

| Parcours | Résultat |
|---|---|
| Chat de test : facture scannée de Pillow (JPEG puis fax), pages dessinées en 1 240 × 1 753, noir sur blanc | conforme |
| Chargeur « Pdf File », « Extract and Explain » : interrupteur « Use page images » affiché ; activé, la liste n'offre que OpenAI et Ollama | conforme |
| « Use page images » avec Ollama `qwen3.5:4b-q4_K_M` (contexte de 8 192), rapport PDF produit par Microsoft Edge : texte exact, et la figure expliquée (Sud en tête, puis Est, Nord, Ouest), ce que le texte du fichier ne dit pas | conforme |

Le modèle local a mis 31 minutes pour la page sur cette machine. Il a écrit « millions d'euros » au lieu des milliers de la légende : erreur du
modèle, pas du dessin. « Process » n'a pas été relancé avec le vrai modèle : il suit le même chemin que l'aperçu. La liste complète des modèles
a une fois omis Ollama : la vérification de sa présence attend 1,5 seconde, ce que cette machine chargée dépasse parfois (limite antérieure).

### PDF scannés — 18 décembre 2026

`cargo test -p vibeflow-rag` : 18 réussis. `cargo test -p vibeflow-api` : 94 réussis, dont 59 parcours d'API. Les tests construisent des PDF
scannés : photo JPEG, page d'un bit par point lue à l'envers et tournée d'un quart de tour, fax CCITT Group 4 ; ils contrôlent la taille et
les teintes des images données au modèle, le découpage en segments, la version de la source, les refus (JBIG2, trop de pages, images trop
petites, aucun modèle qui lit les images), le chat avec la question suivante et la route `/attachments`.

Parcours dans le navigateur (construction de débogage), avec une facture de deux pages produite par Pillow comme par un scanner : page 1 en
JPEG couleur, page 2 en fax noir et blanc, aucun texte dans le fichier.

| Parcours | Résultat |
|---|---|
| Chat de test, images permises : les deux pages jointes au message en JPEG de 1 240 × 1 754, noir sur blanc, mention dans le document | conforme |
| Document Store, « No processing » ou Ollama sans « Allow Image Uploads » : « No vision model configured for scanned PDF » | conforme |
| Document Store, « Extract and Explain » avec Ollama `qwen3.5:4b-q4_K_M` (contexte de 8 192) : texte exact des deux pages | conforme |

Le modèle local a mis 29 minutes sur cette machine (environ 10 minutes par page pour lire l'image). « Process » n'a pas été relancé avec
le vrai modèle : il suit le même chemin que l'aperçu, et les tests d'API le couvrent avec le modèle de test.

### Excel et PowerPoint — 18 décembre 2026

`cargo test -p vibeflow-rag` : 17 réussis. `cargo test -p vibeflow-api` : 92 réussis, dont 57 parcours d'API. `cargo test -p vibeflow-ui` : 16 réussis.
Les tests construisent des classeurs et des présentations : dates, durées, formules jamais calculées, erreurs, cellule isolée au bout d'une feuille,
ordre des diapositives différent de celui des fichiers, notes de l'orateur, tableaux, contenu de secours ignoré, fichier de 200 Mo une fois
décompressé, ancien format ou mot de passe.

Parcours dans le navigateur (construction de débogage), avec des fichiers enregistrés par Microsoft Excel et PowerPoint (Office 16) :

| Parcours | Résultat |
|---|---|
| Document Store, chargeur « Microsoft Excel » : deux feuilles, accents, dates françaises, formules et total calculés par Excel | conforme |
| Document Store, chargeur « Microsoft PowerPoint » : trois diapositives dans l'ordre, note de l'orateur, tableau, enregistrement | conforme |
| Configuration : seuls Excel et PowerPoint cochés, liste des extensions annoncée au chat (`.xlsx,.xlsm,.pptx`) | conforme |
| Chat de test : classeur et présentation joints ensemble, texte complet donné au modèle | conforme |
| Chat de test : classeur protégé par mot de passe refusé avec un message clair | conforme |
| ChatBot avec Ollama `qwen3.5:4b-q4_K_M` (contexte de 8 192) : total et région la plus forte justes | conforme |

Le modèle local a mis 11 minutes à répondre sur cette machine chargée ; sans limite de contexte, il réservait 262 144 jetons et traitait 0,2 jeton
par seconde. La question suivante, sans rejoindre le fichier, n'a pas été posée au vrai modèle : elle est couverte par
`workbooks_and_presentations_in_a_chat` et par le parcours PDF du 17 décembre, qui suit le même chemin.

### Documents joints au chat — 17 décembre 2026

`cargo test -p vibeflow-api` : 91 réussis, dont 56 parcours d'API. `cargo test -p vibeflow-ui` : 16 réussis. Les tests construisent de vrais PDF et DOCX
et contrôlent la question suivante, une autre conversation, la suppression, la route publique `/attachments` et les refus : PDF abîmé,
faux PDF, PDF sans texte, Excel, type non choisi, fichier trop gros.

Parcours dans le navigateur (construction de débogage), avec un PDF de deux pages produit par Microsoft Edge, accents et tableau compris :

| Parcours | Résultat |
|---|---|
| « File upload » : types proposés, aucun type coché refusé, choix enregistré et annoncé au chat | conforme |
| Chat de test : PDF joint, texte exact des deux pages, CSV déposé refusé car non choisi, PDF rouvert après rechargement | conforme |
| ChatBot avec Ollama `qwen3.5:4b-q4_K_M` : PDF dès le premier message, réponse juste (montant et personne) | conforme |
| Question suivante sans rejoindre le fichier : réponse juste, tirée de la seconde page | conforme |

### Paquets Windows — 29 décembre 2026, construction complète

Avant la construction, `cargo test --workspace --exclude vibeflow-desktop` : **541 réussis, 0 échec, 7 ignorés** (ils demandent un vrai serveur ou une
installation à part), en lançant les 28 programmes de test un à un ; tests d'API aussi avec `VIBEFLOW_TEST_QUEUE=1` : 131 réussis, 0 échec.
Premier passage : `tts::voices_tests_and_aborts` a échoué, machine chargée. Le test envoyait l'arrêt après un délai fixe de 800 ms, avant le début
de la lecture. Il attend maintenant le premier morceau du son ; seul le test a changé.

`scripts\build.ps1` (Release) réussi, après `cargo clean --release` des seuls crates de VibeFlow. Interface 42 min 59, serveur 51 min 28, application de
bureau 49 min 12, installateur 8 min 39.
- `VibeFlow-0.1.0-windows-x64-setup.exe` (44,8 Mo) et `-portable.zip` (68,8 Mo) : empreintes SHA-256 recalculées, identiques à `SHA256SUMS.txt`.
- Les deux programmes contiennent les fichiers de `dist\ui` (interface, vue Graphe, widget) et le code du 29 décembre.
- `scripts\test_packages.ps1`, à la demande de l'utilisateur : **20 contrôles, 0 échec** (empreintes ; version portable ; installation silencieuse,
  raccourcis, entrée dans les applications de Windows, lancement, serveur en ligne de commande, désinstallation complète ; dossier de données
  de l'utilisateur inchangé). Images des deux fenêtres conformes.
- `vibeflow.exe` livré, données temporaires, navigateur Chromium : création du compte, connexion, 180 composants, liste des agentflows, canevas,
  agentflow Start → Direct Reply exécuté par l'API et par le chat, logo, favicon et fichiers du widget.

### Paquets Windows — 21 décembre 2026, nouveau logo

`scripts\build.ps1` (Release) réussi. Interface 48 min 51, serveur 22 min 40, application de bureau 42 min 16, installateur 5 min.
Le premier essai a échoué : cargo avait gardé une ancienne compilation Release de `vibeflow-config` (horloge de la machine).
Toutes les sources hors interface ont été touchées, puis `build.ps1 -SkipUi` a été relancé, l'interface Release étant déjà vérifiée.
- `VibeFlow-0.1.0-windows-x64-setup.exe` (31,6 Mo) et `-portable.zip` (47,0 Mo) : empreintes SHA-256 recalculées, identiques à
  `SHA256SUMS.txt`.
- `vibeflow-desktop.exe` contient les 7 tailles de la nouvelle icône (16 à 256 px). Le `vibeflow.ico` de l'installateur est celui
  produit par `scripts\gen_icons.py`.
- `vibeflow.exe` et `vibeflow-desktop.exe` contiennent le nouveau `logo.png`, le favicon et le code récent (« Retry as New
  Branch », Text to Speech, `media-src 'self' blob:`).
- Le `vibeflow.exe` livré, démarré sur un dossier de données temporaire : `ping`, `/logo.png` identique au fichier produit,
  `/favicon.ico`, liens d'icône de la page, `/logo.svg` en 404.
- Dans le navigateur (construction de débogage) : nouveau logo sur la page de connexion, dans l'en-tête et l'accueil du ChatBot.

`scripts\test_packages.ps1` sur ces paquets, à la demande de l'utilisateur : **20 contrôles, 0 échec** (empreintes ; version portable ;
installation silencieuse, raccourcis, entrée dans les applications de Windows, lancement, serveur en ligne de commande, désinstallation
complète ; dossier de données de l'utilisateur inchangé). Sur l'image de la fenêtre installée, la barre de titre porte la nouvelle icône et la
page « Setup account » le nouveau logo : [captures/application-windows.png](captures/application-windows.png).

### Paquets Windows — 16 décembre 2026, Windows 11 (10.0.26300)

`scripts\test_packages.ps1` : **20 contrôles, 0 échec** sur les fichiers de `dist\windows`.

- Empreintes SHA-256 des deux paquets.
- Version portable : démarrage, interface intégrée, écoute sur `127.0.0.1` seulement, base dans `data`, image de la fenêtre.
- Installateur, en mode silencieux : fichiers, raccourcis, entrée dans les applications de Windows, mêmes contrôles de lancement, serveur en
  ligne de commande, désinstallation complète, dossier de données de l'utilisateur inchangé.

Ces contrôles ne parcourent pas l'interface. Vus en plus dans le navigateur avec le `vibeflow.exe` livré : bouton d'un fournisseur SSO sous
« Login », puis connexion (faux fournisseur local). Durée affichée par l'observatoire en direct, vue sur la construction précédente dont
l'observatoire est identique : 2,5 s pour 2,55 s mesurées.

Image de l'application installée : [captures/application-windows.png](captures/application-windows.png).

Contrôlé sur une construction précédente de l'application de bureau : seconde ouverture ramenée à la première fenêtre, fermeture de la fenêtre
sans arrêt du serveur.

### Non vérifié

- Paquets de `dist\windows` : assistant d'installation affiché à l'écran (seul le mode silencieux est contrôlé) ; icône vue dans les fichiers et la barre de titre, pas dans l'Explorateur, la barre des tâches
  ni la zone de notification.
- Stores hybrides : vrais modèles de langage, Neo4j (test `neo4j_keeps_the_graph` ignoré sans serveur), LadybugDB, services Cohere, Jina et
  Voyage (format contrôlé avec un faux service), grands volumes, écran de téléphone de la vue Graphe.
- Chargeurs de documents : aucun des vrais services (Notion, Confluence, Jira, GitHub, Google, S3, FireCrawl…), seulement de faux services
  locaux ; autorisation d'un compte Google ; vrais livres EPUB ; vrai export de Notion.
- Gmail, Google Agenda, Drive, Docs et Sheets, Slack, Outlook, Teams, Jira, Stripe, Brave Search, GitHub, Browserless, Pipedream et Teradata : aucun vrai compte ; seulement de faux services locaux.
- Bases vectorielles : Elasticsearch, Milvus, OpenSearch, Pinecone, Qdrant, Weaviate et les neuf bases ajoutées le 24 décembre n'ont parlé qu'à un faux serveur écrit d'après leur
  documentation. Postgres : réglages et noms de tables testés, aucune requête exécutée. Chroma Cloud non essayé.

- SSO avec Microsoft, Google, Auth0 et GitHub, OAuth2 avec un vrai fournisseur, envoi par un vrai serveur SMTP : seulement de faux services
  locaux. L'ouverture de la fenêtre OAuth2 et son message de retour n'ont pas été vus avec deux fenêtres réelles.
- Invitations par un vrai serveur SMTP, et accès depuis un autre ordinateur.
- Partage d'un template dans le navigateur (test d'API seulement) ; partage d'un credential OAuth2 (aucun essai) ; liste des credentials partagés dans l'éditeur.
- Pages Roles, Users et Workspaces en thème clair et sur petit écran.
- « Generate » avec un vrai modèle de langage.
- Écran View Messages et routes des messages du 23 décembre sur PostgreSQL, MySQL et MariaDB : essayés sur SQLite seulement.
- Dans le navigateur : recherche et export de View Leads, activation du serveur MCP depuis la nouvelle fenêtre Configuration.
- Limite d'appels derrière un vrai proxy (adresses testées par des en-têtes seulement).
- Mode queue : Redis 6.2 et 7, Redis sous Linux, plusieurs machines, dossiers partagés en réseau, PostgreSQL ou MySQL avec plusieurs
  serveurs, arrêt d'un worker par Ctrl+C ou par systemd (l'arrêt en douceur est vérifié par des tests seulement).
- Follow-up Prompts avec un vrai fournisseur (seulement un faux Ollama local).
- Speech to Text avec un vrai service et un vrai micro (seulement de faux services locaux et un son généré) ; Safari
  (enregistrement en `audio/mp4`) et Firefox non essayés ; enregistrement de 5 minutes non essayé.
- Text to Speech avec les vrais OpenAI TTS et Eleven Labs (seulement un faux service local qui renvoie du silence) :
  la voix n'a pas été écoutée ; Eleven Labs essayé seulement par les tests d'API ; Safari et Firefox non essayés ; le
  repli sans `MediaSource` (son joué à la fin du flux) non essayé dans un navigateur.
- Reprise d'une vraie base Flowise : le test utilise une base synthétique.
- Widget officiel de Flowise (`flowise-embed`) : essayé avec Chromium et de faux fournisseurs seulement.
- Outils intégrés d'OpenAI (recherche web, Code Interpreter, images) avec le vrai service.
- Widget de VibeFlow : Safari, Firefox, un vrai téléphone, un site en HTTPS, un site avec une `Content-Security-Policy`, l'exemple React, l'écoute des sons,
  le micro et la lecture à voix haute depuis un autre site, un déplacement du bouton à la vraie souris (événements simulés).
- Pages de l'installateur à la souris, et Windows 10.
- DynamoDB et SNS avec un vrai compte AWS ; SQL de la table Supabase jamais exécuté ; chargeur Playwright avec Edge ou Chromium et dans un conteneur.
- Navigateur intégré sous Linux et macOS, et en mode queue avec des workers séparés.
- Excel et PowerPoint : fichiers produits par LibreOffice, Google Sheets ou Numbers ; très gros classeurs ; pourcentages et formats
  monétaires, écrits comme des nombres simples (0,6 pour 60 %).
- PDF scannés et pages dessinées : documents de vrais scanners (JBIG2, JPEG 2000) ; une page scannée dans un chat avec un vrai modèle ;
  temps de dessin d'un long document dans la construction de production.
- Documents joints : DOCX dans le navigateur (tests d'API seulement), longs documents, PDF protégés par mot de passe, PDF en plusieurs colonnes.
- Fournisseurs de modèles à distance (OpenAI, Anthropic, Gemini, Azure…) : aucune clé disponible. Les formats
  OpenAI, Anthropic et Gemini ont des tests automatisés, pour les images notamment, sans appel réel.
- Traceurs et métriques : envoi aux vrais services (LangSmith, Langfuse, Lunary, LangWatch, Arize, Phoenix, Opik) et à un vrai
  collecteur OpenTelemetry ; export gRPC ; Langfuse, Lunary, LangWatch, Arize et Opik vérifiés en tests seulement, pas dans le navigateur.
- Évaluations : note de toutes les lignes par un vrai modèle (une seule réponse notée, faute de temps), fournisseurs à distance et coûts
  réels, grands datasets, glisser-déposer des lignes à la vraie souris, thème clair et petit écran des pages d'évaluation.
- Interrupteur de planification par l'interface (l'API est testée).
- Copier et coller des nœuds au clavier réel.
- Linux, macOS, déploiement derrière un proxy HTTPS.
