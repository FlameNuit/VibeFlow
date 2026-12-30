# Déploiement web

Un seul programme, `vibeflow`, contient l'API, l'interface et la base SQLite. Les données peuvent aussi être dans PostgreSQL, MySQL ou MariaDB.

## À lire avant d'ouvrir le serveur au réseau

Les outils natifs d'un agent (Bash, Write, Edit, Delete, Git…) et les scripts des skills s'exécutent **sur la machine du
serveur, avec les droits du compte qui lance VibeFlow**. Il n'y a pas de bac à sable (TD-SKILL-01). Une personne qui peut
modifier un agentflow, ou converser avec un agent qui possède ces outils, peut donc exécuter des commandes.

Pour un serveur accessible par d'autres que vous :

1. Lancez VibeFlow dans un conteneur ou avec un compte système dédié, sans accès à d'autres données.
2. Ne partagez pas (« Share chatbot ») un agentflow dont l'agent possède des outils de fichiers ou de commandes.
3. Choisissez une clé API dans la configuration de chaque agentflow appelé par `/api/v1/prediction`.
4. Placez un proxy HTTPS devant le serveur.
5. N'invitez que des personnes de confiance. Un rôle qui permet de créer ou de lancer des agentflows (`agentflows:create`, `agentflows:update`,
   `chatbot:use`) permet, par les outils des agents, d'exécuter des commandes sur la machine et d'y lire les données **de tous les workspaces**.

## Mode local

```powershell
vibeflow.exe start --open
```

Adresse : `http://127.0.0.1:3011`. Le serveur refuse les requêtes dont l'en-tête `Host` n'est pas local (protection contre le
« DNS rebinding »).

## Mode serveur

```bash
vibeflow start --host 0.0.0.0 --port 3011 --data-dir /var/lib/vibeflow
```

Au premier accès, l'interface demande de créer le compte propriétaire : faites-le **avant** d'ouvrir le serveur au réseau.

| Variable | Défaut | Rôle |
|---|---|---|
| `PORT`, `HOST` | `3011`, `127.0.0.1` | Écoute |
| `DATABASE_PATH` | `~/.vibeflow` | Dossier de données, qui contient la base SQLite |
| `DATABASE_TYPE` | `sqlite` | `sqlite`, `postgres`, `mysql` ou `mariadb` : voir « Base PostgreSQL, MySQL ou MariaDB » |
| `SECRETKEY_PATH` | `~/.vibeflow` | Dossier de la clé de chiffrement des credentials |
| `BLOB_STORAGE_PATH`, `LOG_PATH` | `~/.vibeflow/storage`, `~/.vibeflow/logs` | Fichiers, journaux |
| `RAG_WORK_PATH`, `RAG_INDEX_PATH` | `~/.vibeflow/rag-work`, `~/.vibeflow/rag-index` | Document Stores : segments en Markdown ; index de mots et graphes |
| `RAG_SEGMENT_CONCURRENCY` | `4` | Appels simultanés au modèle pour une tâche (1 à 32) |
| `APP_URL` | — | Adresse publique, par exemple `https://vibeflow.example.com` |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASSWORD` | —, `587`, —, — | Serveur d'e-mails (invitations, mot de passe oublié, changement d'adresse) |
| `SMTP_SECURE`, `ALLOW_UNAUTHORIZED_CERTS` | `false` | TLS dès la connexion ; certificat non vérifié |
| `SENDER_EMAIL` | `noreply@localhost` | Expéditeur des e-mails |
| `BROWSER_EXECUTABLE_PATH` | Chrome, Chromium ou Edge trouvé sur la machine | Navigateur des chargeurs Playwright et Puppeteer Web Scraper. `PLAYWRIGHT_EXECUTABLE_PATH` et `PUPPETEER_EXECUTABLE_FILE_PATH` sont aussi lus |
| `BROWSER_NO_SANDBOX` | `false` | `true` : ouvre ce navigateur sans son bac à sable. Seulement dans un conteneur, où il refuse sinon de démarrer |
| `VIBEFLOW_BROWSER_ALLOW_PRIVATE` | `true` en mode local, `false` en mode serveur | Navigateur intégré du ChatBot : `true` lui permet d'ouvrir les adresses privées. Avec `false`, seuls les serveurs lancés par la conversation restent accessibles |
| `VIBEFLOW_AGENT_MAX_TURNS` | `100` | Nombre maximal d'appels d'outils successifs d'un agent pour une demande |
| `AWS_ENDPOINT_URL` | adresses d'AWS | Autre adresse pour les outils DynamoDB et SNS (LocalStack, point d'accès privé) |
| `GMAIL_API_URL`, `GOOGLE_API_URL` (Agenda, Drive, Docs et Sheets), `SLACK_API_URL`, `MICROSOFT_GRAPH_API_URL`, `STRIPE_API_URL`, `BRAVE_API_URL`, `COMPOSIO_API_URL`, `E2B_API_URL`, `E2B_SANDBOX_URL` (une seule adresse pour tous les bacs à sable), `GITHUB_MCP_URL`, `BROWSERLESS_MCP_URL`, `PIPEDREAM_MCP_URL`, `PIPEDREAM_API_URL` | adresses publiques | Autre adresse de ces services (point d'accès privé) |
| `OAUTH2_ALLOWED_TOKEN_DOMAINS` | liste intégrée | Domaines OAuth2 autorisés, séparés par des virgules |
| `OAUTH2_SECURITY_CHECK` | `true` | `false` : adresses OAuth2 non contrôlées (essais seulement) |
| `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug` |
| `ENABLE_METRICS` | `false` | Compteurs des agentflows, des créations et des requêtes HTTP |
| `METRICS_PROVIDER` | `prometheus` | `prometheus` : `GET /api/v1/metrics` (compte ou clé d'API) ; `open_telemetry` : envoi toutes les 5 s |
| `METRICS_SERVICE_NAME` | `VibeFlow` | Étiquette `app` et nom du service OpenTelemetry |
| `METRICS_INCLUDE_NODE_METRICS` | `true` | Mémoire et temps processeur du serveur (`vibeflow_process_…`) |
| `METRICS_OPEN_TELEMETRY_METRIC_ENDPOINT` | — | Adresse du collecteur, par exemple `http://127.0.0.1:4318/v1/metrics` ; obligatoire avec `open_telemetry` |
| `METRICS_OPEN_TELEMETRY_PROTOCOL` | `http` | `http` (JSON), `proto` (protobuf) ou `grpc` |
| `METRICS_OPEN_TELEMETRY_DEBUG` | `false` | Écrit chaque envoi dans le journal |
| `LANGSMITH_TRACING`, `LANGSMITH_API_KEY` | `false`, — | Trace de chaque agentflow dans LangSmith (aussi `LANGCHAIN_TRACING_V2`, `LANGCHAIN_API_KEY`) |
| `LANGSMITH_ENDPOINT`, `LANGSMITH_PROJECT` | `https://api.smith.langchain.com`, `default` | Adresse et projet LangSmith |

Les services de traces propres à un agentflow (LangSmith, LangFuse, Lunary, LangWatch, Arize, Phoenix, Opik)
se choisissent dans le canevas, menu **Settings → Configuration → Analytics**, avec un credential par service. Les formats envoyés
ont été vérifiés contre des serveurs locaux, **pas contre les services réels**.

Enregistrer un outil personnalisé le compile en Rust sur le serveur : `rustc` et la cible `wasm32-unknown-unknown` doivent y être installés
(`rustup target add wasm32-unknown-unknown`). Un outil déjà enregistré s'exécute sans eux.

Les variables sont aussi lues dans un fichier `.env` (dossier courant ou `~/.vibeflow/.env`). Les arguments de la ligne de
commande sont prioritaires.

### Proxy inverse (exemple nginx)

```nginx
server {
    listen 443 ssl;
    server_name vibeflow.example.com;
    # ssl_certificate …
    client_max_body_size 60m;
    location / {
        proxy_pass http://127.0.0.1:3011;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;  # adresse du client, pour Rate Limit
        proxy_buffering off;          # indispensable : réponses en flux (SSE)
        proxy_read_timeout 3600s;
    }
}
```

Avec ce proxy, définissez `APP_URL=https://vibeflow.example.com`.

`TRUST_PROXY` dit quels proxys sont crus quand ils donnent l'adresse d'un client. Elle sert à la limite d'appels des agentflows (Rate Limit).

| Valeur | Effet |
|---|---|
| absente | les proxys de cette machine et du réseau privé sont crus ; convient à l'exemple ci-dessus |
| `1`, `2`… | nombre de proxys devant le serveur, par exemple derrière un CDN |
| `false` | aucun : tous les clients d'un proxy partagent la même limite |
| `true` | tous : un client peut alors écrire l'adresse de son choix, à éviter sur Internet |

### Connexion avec Microsoft, Google, Auth0 ou GitHub

Définissez `APP_URL`, ouvrez **SSO Config**, déclarez chez le fournisseur l'adresse de retour affichée, puis testez et activez. Seules les
personnes qui ont déjà un compte sur le serveur peuvent entrer. Essayé avec un faux fournisseur local, **pas avec les services réels**.

### Base PostgreSQL, MySQL ou MariaDB

Créez une base vide et un compte qui peut y créer des tables. Versions essayées : PostgreSQL 17.9, MySQL 8.4.4 et MariaDB 11.4.5. D'après leur
documentation, PostgreSQL 12, MySQL 8.0.13, MariaDB 10.5 et les suivantes conviennent aussi ; **elles n'ont pas été essayées**.

| Variable | Défaut | Rôle |
|---|---|---|
| `DATABASE_HOST`, `DATABASE_PORT` | `localhost`, `5432` ou `3306` | Adresse du serveur |
| `DATABASE_USER`, `DATABASE_PASSWORD` | — | Compte ; le nom est obligatoire |
| `DATABASE_NAME` | — | Base, obligatoire |
| `DATABASE_SSL` | `false` | `true` : connexion chiffrée, certificat d'une autorité publique vérifié |
| `DATABASE_SSL_KEY_BASE64` | — | Certificat (PEM) de votre autorité, encodé en base64 : connexion chiffrée |
| `DATABASE_REJECT_UNAUTHORIZED` | `false` | Avec le précédent, `true` : refuse un certificat d'une autre autorité ou d'un autre nom |

Sans réglage TLS, la connexion est chiffrée si le serveur le propose, mais rien ne prouve son identité. Pour une base sur une autre machine,
donnez l'autorité **et** `DATABASE_REJECT_UNAUTHORIZED=true`.

Sous Windows, si le serveur n'écoute qu'en IPv4, écrivez `127.0.0.1` au lieu de `localhost` : sinon chaque nouvelle connexion attend 2 secondes.
Avec MySQL ou MariaDB, une ligne (un agentflow, une trace d'exécution) ne peut pas dépasser `max_allowed_packet` : 64 Mo et 16 Mo par défaut.

Lancez **un seul** serveur VibeFlow par base, sauf en mode queue (voir plus bas). Le dossier de données reste nécessaire : clé de chiffrement, fichiers et index.

Pour y copier une base existante, arrêtez VibeFlow, réglez les variables de la nouvelle base, puis, **avant** le premier démarrage sur elle :

```bash
vibeflow copy-database --data-dir /var/lib/vibeflow            # depuis la base SQLite de ce dossier
vibeflow copy-database --from /chemin/database.sqlite          # depuis un autre fichier, ou son dossier
SOURCE_DATABASE_URL='postgres://compte:motdepasse@hote:5432/base' vibeflow copy-database   # depuis un serveur
```

La source est seulement lue. La base de destination doit être vide ; après un échec, elle l'est de nouveau. Les sessions ne sont pas copiées :
chacun se reconnecte. `SOURCE_DATABASE_URL` évite d'écrire le mot de passe dans la ligne de commande ; ses caractères spéciaux s'écrivent `%40` pour `@`,
`%3A` pour `:`, etc.

### Mode queue : plusieurs serveurs et workers

Par défaut (`MODE=main`), un seul processus fait tout. Avec `MODE=queue`, les serveurs répondent aux navigateurs et envoient les exécutions à un ou
plusieurs **workers** par Redis. Le même programme sert aux deux :

```bash
export MODE=queue REDIS_URL='redis://:motdepasse@redis.interne:6379'
vibeflow start --host 0.0.0.0 --data-dir /srv/vibeflow     # un ou plusieurs serveurs, derrière un répartiteur
vibeflow worker --data-dir /srv/vibeflow                    # un ou plusieurs workers
```

Les workers font les prédictions, les planifications, le traitement des Document Stores, leur aperçu et « Generate ». Sans worker, les exécutions
attendent ; le journal du serveur et la page des files le signalent.

**Conditions**

1. Redis 6.2 ou plus récent, sans mode Cluster. Essayé avec Redis 8.12.2 seulement, sur une seule machine, avec mot de passe, TLS et certificat du
   client.
2. La **même base** pour tous. Choisissez PostgreSQL, MySQL ou MariaDB ; SQLite ne convient que si tous les processus sont sur la même machine.
3. Les **mêmes dossiers** pour tous : fichiers (`BLOB_STORAGE_PATH`), `RAG_WORK_PATH`, `RAG_INDEX_PATH` et clé de chiffrement (`SECRETKEY_PATH`). Sur
   plusieurs machines, il faut un partage réseau, **non essayé**. Un processus dont la clé diffère refuse de démarrer.
4. Un Redis **privé** : réseau fermé, mot de passe, TLS entre machines. Les questions, les fichiers joints et les réponses y passent en clair pendant
   l'exécution. Ils sont effacés à la fin, sauf le journal d'une conversation du ChatBot, gardé 10 minutes pour qu'un navigateur puisse la reprendre. Les
   credentials enregistrés n'y passent pas.
5. La même version de VibeFlow partout.

| Variable | Défaut | Rôle |
|---|---|---|
| `MODE` | `main` | `queue` : mode à plusieurs processus |
| `REDIS_URL` | — | Adresse complète ; `rediss://` pour TLS. Prioritaire sur les suivantes |
| `REDIS_HOST`, `REDIS_PORT`, `REDIS_USERNAME`, `REDIS_PASSWORD` | `localhost`, `6379`, —, — | Adresse et compte |
| `REDIS_TLS` | `false` | Connexion chiffrée, certificat vérifié |
| `REDIS_CA`, `REDIS_CERT`, `REDIS_KEY` | — | Autorité, certificat et clé du client (PEM en base64) |
| `QUEUE_NAME` | `vibeflow-queue` | Début des noms dans Redis ; un nom par installation |
| `WORKER_CONCURRENCY` | `100000` | Tâches simultanées par file et par worker ; aussi `--concurrency` |
| `REMOVE_ON_AGE`, `REMOVE_ON_COUNT` | `86400` s et `1000` si aucune n'est définie | Durée de vie et nombre des tâches terminées qui restent dans la liste |
| `QUEUE_REDIS_EVENT_STREAM_MAX_LEN` | `10000` | Événements gardés pour suivre une conversation depuis un autre serveur |
| `ENABLE_BULLMQ_DASHBOARD` | `false` | Page **Queues** (`/admin/queues`) : files, processus et dernières tâches, sans leur contenu. Administrateurs seulement |

**Ce qui est partagé entre les serveurs** : suivi et arrêt d'une exécution, conversations du ChatBot, limites d'appels, échecs de connexion, connexions OAuth2 et
SSO en cours, planifications (une seule exécution par date) et observation des webhooks. Le répartiteur n'a pas besoin de sessions collantes.

**En cas d'arrêt**

- Un worker qui reçoit un signal d'arrêt finit ses tâches pendant 30 secondes, puis annule les autres. Donnez-lui ce temps (`TimeoutStopSec`).
- Un worker qui disparaît est remarqué en 15 à 20 secondes. Ses tâches commencées échouent avec « The worker stopped during the job » : elles ne sont
  **jamais rejouées**, car elles ont pu agir (e-mail envoyé, ligne écrite). Celles qui n'avaient pas commencé passent à un autre worker.
- Pendant une coupure de Redis, les exécutions en cours continuent. Des événements affichés en direct peuvent manquer ; le résultat final est gardé.

**Limites** : les outils de fichiers et de commandes d'un agent agissent sur la machine du worker. Un espace de projet doit donc exister au même endroit sur
chaque machine. Une commande laissée en arrière-plan n'est visible que depuis son worker.

### Service systemd et conteneur

Modèles fournis, **non testés** : [`packaging/linux/vibeflow.service`](../packaging/linux/vibeflow.service),
[`packaging/linux/vibeflow-worker.service`](../packaging/linux/vibeflow-worker.service) (mode queue) et
[`packaging/docker/Dockerfile`](../packaging/docker/Dockerfile).

## Utilisateurs, rôles et workspaces

1. **Roles** : créez un rôle et cochez ses permissions. Sans rôle créé, il n'existe que `member`, qui lit seulement.
2. **Users → Invite User** : donnez l'adresse, le workspace et le rôle. Avec un serveur SMTP, la personne reçoit un lien. Sans SMTP, VibeFlow affiche le
   lien une seule fois : transmettez-le vous-même. Il expire après `INVITE_TOKEN_EXPIRY_IN_HOURS` heures (24 par défaut).
3. **Workspaces** : chaque workspace a ses agentflows, ses credentials, ses Document Stores, ses notes et ses membres. Le nom du workspace ouvert, en
   haut à droite, permet d'en changer.

Le lien d'invitation utilise `APP_URL`. Sans elle, en mode local, il ne s'ouvre que sur cet ordinateur.

Pour bloquer quelqu'un, choisissez **Users → Edit → Inactive** : ses sessions se ferment aussitôt. « Remove » retire la personne des workspaces
partagés ; si elle a un workspace personnel, elle garde le droit d'y entrer. Les clés API appartiennent au workspace : elles continuent de
fonctionner après le départ de la personne qui les a créées, supprimez-les au besoin.

## Afficher un chatbot dans un autre site

Dans l'éditeur, ouvrez le dialogue **API Endpoint**, onglet **Embed**, et copiez le code. Par exemple, pour une bulle :

```html
<script type="module">
    import Chatbot from "https://vibeflow.example.com/web.js";
    Chatbot.init({ chatflowid: "…", apiHost: "https://vibeflow.example.com" });
</script>
```

- `Chatbot.init` ajoute une bulle, `Chatbot.initFull` remplit l'élément `<vibeflow-fullchatbot>`, `Chatbot.destroy` retire le tout. Une page écrite pour
  Flowise garde ses réglages : il suffit de remplacer l'adresse du script. `<flowise-fullchatbot>` est aussi reconnu.
- « Show Embed Chat Config » montre tous les réglages. Ceux de la page passent avant ceux de **Share Chatbot**.
- L'agentflow n'a pas besoin d'être public, sauf pour la lecture des réponses à voix haute.

À faire côté serveur :

1. **Domaines** : par défaut, tout site peut afficher le chatbot. Pour en limiter la liste, remplissez **Configuration → Allowed Domains**. Cette liste
   protège des autres sites, pas d'un programme : un programme peut annoncer l'origine qu'il veut. Ajoutez une limite d'appels (**Rate Limit**).
2. **Clé API** : un agentflow protégé par une clé ne peut pas être affiché, car la clé serait visible de tous.
3. **HTTPS** : une page en HTTPS refuse un serveur en HTTP. Le micro demande aussi HTTPS.
4. **Politique de sécurité du site** : si le site envoie un en-tête `Content-Security-Policy`, il doit autoriser votre serveur dans `script-src` (avec
   `'wasm-unsafe-eval'`), `connect-src` et `img-src`, et `'unsafe-inline'` dans `style-src`.
5. Le widget charge `web.js`, `vibeflow-widget.js` et `vibeflow-widget_bg.wasm` depuis votre serveur, et rien d'un autre service. La conversation reste dans
   le navigateur du visiteur (`localStorage` du site), sous `<identifiant>_EXTERNAL`.

| Variable | Défaut | Rôle |
|---|---|---|
| `CORS_ORIGINS` | — | Sites autorisés à appeler **toute** l'API, séparés par des virgules. Inutile pour le widget : ses routes sont ouvertes, et contrôlées par « Allowed Domains » |
| `CORS_ALLOW_CREDENTIALS` | `false` | Ces sites peuvent utiliser la session de la personne connectée |
| `IFRAME_ORIGINS` | `'self'` | Sites qui peuvent afficher les pages de VibeFlow, dont `/chatbot/…`, dans une `<iframe>` |

## Reprendre une base Flowise 3.1.4

Arrêtez Flowise, puis copiez `database.sqlite` et `encryption.key` dans le dossier de données de VibeFlow (travaillez sur une **copie**).
Au premier démarrage, VibeFlow garde la base d'origine dans `database.sqlite.before-vibeflow`, puis ajoute ce qui lui manque. Une version plus
ancienne est refusée sans être modifiée. Contrôlé sur une base synthétique, **pas sur une base réelle**.

Une base Flowise sur PostgreSQL ou MySQL se copie dans une nouvelle base avec `vibeflow copy-database` (voir plus haut). Copiez aussi
`encryption.key` dans le dossier de données. Les tables dont VibeFlow ne se sert pas restent dans la base d'origine.

## Sauvegarde et restauration

Arrêtez le serveur puis copiez tout le dossier de données. La base et la clé de chiffrement vont ensemble : **sans la clé, les
credentials enregistrés sont perdus**.

Avec PostgreSQL ou MySQL, sauvegardez en plus la base avec l'outil de ce serveur (`pg_dump`, `mysqldump`), pendant que VibeFlow est arrêté.

## Mot de passe oublié

```bash
vibeflow reset-password --email vous@example.com --data-dir /var/lib/vibeflow
```

Le nouveau mot de passe est lu sur l'entrée standard.
