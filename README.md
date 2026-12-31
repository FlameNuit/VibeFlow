<div align="center">

<img src="crates/frontend/vibeflow-ui/public/logo.png" alt="Logo de VibeFlow" width="128">

**🇫🇷 Français** · [🇬🇧 English](README.en.md)

# VibeFlow 🇨🇲

**Créez des agents IA et des workflows en les dessinant.**<br>
Un seul programme, écrit en Rust : serveur natif, interface WebAssembly, sans Node.js.

[![Release](https://img.shields.io/badge/release-2.0-6d28d9)](https://github.com/FlameNuit/VibeFlow/releases/tag/v2.0)
[![Licence](https://img.shields.io/badge/licence-Apache--2.0-2563eb)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024-b7410e?logo=rust)](Cargo.toml)
[![Windows](https://img.shields.io/badge/Windows-11%20x64-0078d4)](#-télécharger-pour-windows)

[**⬇️ Télécharger**](#-télécharger-pour-windows) ·
[**🐧 Linux / VPS**](#-installer-sur-linux-ou-un-vps) ·
[**🛠️ Développeurs**](#️-mode-développeur) ·
[**📚 Documentation**](#-documentation)

<img src="docs/captures/canevas.jpg" alt="Éditeur de VibeFlow avec un agentflow de recherche à plusieurs agents" width="900">

</div>

> [!NOTE]
> **VibeFlow est inspiré du projet [Flowise](https://github.com/FlowiseAI/Flowise)** (version 3.1.4). C'est une réimplémentation indépendante en
> Rust, sans lien avec FlowiseAI, Inc. ni approbation de sa part. Les templates et les descriptions des nœuds en sont dérivés, sous licence
> Apache-2.0 : voir [NOTICE](NOTICE).

## ✨ Ce que vous pouvez faire

| | |
|---|---|
| 🧩 **Agentflows** | Éditeur visuel, 15 types de nœuds : LLM, agent, condition, boucle, itération, validation humaine, HTTP, JavaScript, sous-flow… Chaque exécution est tracée. |
| 🪄 **Generate** | Un agentflow complet à partir de sa description. |
| 💬 **ChatBot** | Plusieurs conversations en onglets, liste des tâches en direct, réponses en flux, conversations gardées, questions de relance, dictée au micro et lecture à voix haute. |
| 🌍 **Navigateur intégré** | Dans le volet droit du ChatBot : il s'ouvre quand un agent lance un serveur local, et les agents y testent l'application. Demande Chrome, Chromium ou Edge. |
| 🗂️ **Fichiers et dossiers** | Explorateur du projet avec aperçu Markdown, PDF, Word et PowerPoint ; workflows classés en dossiers et sous-dossiers, avec vos icônes PNG. |
| 📚 **Document Stores** | PDF, Word, Excel, PowerPoint, CSV, pages web… indexés localement ou dans l'une des [17 bases vectorielles externes](docs/BASES_VECTORIELLES.md), avec recherche hybride et graphe de connaissances. |
| 🤖 **Modèles** | 29 modèles de chat et 16 embeddings : Ollama (local), OpenAI et compatibles, Azure, Anthropic, Gemini, Vertex AI, AWS Bedrock, Cohere, HuggingFace, IBM Watsonx… |
| 🦀 **Outils en Rust** | Outils intégrés et outils personnalisés en Rust, compilés en WebAssembly et isolés. Écrire un outil demande [Rust](https://rustup.rs) et `rustup target add wasm32-unknown-unknown` ; l'utiliser, non. |
| 🔧 **Outils et MCP** | Fichiers, commandes, git, recherche web, Gmail, Google Agenda, Drive, Slack, Teams, Jira, Stripe… Serveurs MCP utilisés par les agents, et agentflows publiés comme serveurs MCP. |
| 📊 **Évaluations et suivi** | Jeux de questions, évaluateurs, coûts et latences ; traces vers LangSmith, LangFuse, Phoenix, Opik… ; compteurs Prometheus et OpenTelemetry. |
| 🌐 **Intégration** | API HTTP, webhooks signés, planifications, formulaires, widget de chat pour votre site. |
| 👥 **Équipe** | Comptes, rôles, espaces de travail, clés API, credentials chiffrés. |
| 🗄️ **Données** | SQLite sans rien installer, ou PostgreSQL, MySQL et MariaDB ; mode queue avec Redis. |

<img src="docs/captures/chatbot.jpg" alt="ChatBot : conversations en onglets, liste des tâches d'un agent et navigateur intégré" width="900">

<table>
<tr>
<td width="50%"><img src="docs/captures/agentflows.jpg" alt="Liste des agentflows"></td>
<td width="50%"><img src="docs/captures/templates.jpg" alt="Templates prêts à l'emploi"></td>
</tr>
<tr>
<td align="center"><em>Vos agentflows</em></td>
<td align="center"><em>Des templates prêts à l'emploi</em></td>
</tr>
</table>

## 💾 Télécharger pour Windows

| Version | Téléchargement | Vos données |
|---|---|---|
| **Installateur** (conseillé) | [**VibeFlow-2.0.0-windows-x64-setup.exe**](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/VibeFlow-2.0.0-windows-x64-setup.exe) (47 Mo) | `%APPDATA%\VibeFlow` |
| **Portable**, sans installation | [**VibeFlow-2.0.0-windows-x64-portable.zip**](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/VibeFlow-2.0.0-windows-x64-portable.zip) (72 Mo) | dossier `data` voisin |
| Empreintes SHA-256 | [SHA256SUMS.txt](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/SHA256SUMS.txt) | |

Les paquets ne sont pas signés : Windows peut afficher un avertissement au premier lancement.

**Premiers pas**

1. Lancez l'installateur, ou décompressez l'archive et ouvrez `vibeflow-desktop.exe`.
2. Créez le compte propriétaire : il reste sur votre ordinateur.
3. Ouvrez « DEFAULT OLLAMA AGENT », prêt pour [Ollama](https://ollama.com). Pour un autre fournisseur, ajoutez une clé dans **Credentials** et changez le
   modèle de l'agent.

Vous préférez le navigateur ? `vibeflow.exe start --open` ouvre <http://127.0.0.1:3011>.

## 🐧 Installer sur Linux ou un VPS

> [!IMPORTANT]
> VibeFlow a été développé et testé sous Windows 11. Cette procédure pour Ubuntu 22.04 ou plus récent **n'a pas encore été essayée**. Il n'y a pas de paquet
> Linux tout prêt : le programme se compile sur la machine. Vos retours sont les bienvenus dans les
> [issues](https://github.com/FlameNuit/VibeFlow/issues).

**1. Installer les outils et compiler le serveur**

```bash
sudo apt update
sudo apt install -y git curl build-essential pkg-config libssl-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
rustup target add wasm32-unknown-unknown
cargo install trunk --locked

git clone https://github.com/FlameNuit/VibeFlow.git
cd VibeFlow
(cd crates/frontend/vibeflow-ui && trunk build --release)
cargo build --release -p vibeflow-server
```

La compilation est longue : 1 h 35 pour l'interface et le serveur sur un PC à 8 cœurs. Sur un petit VPS, compilez plutôt sur une machine plus puissante avec la même
distribution, puis copiez `target/release/vibeflow`.

**2. L'essayer**

```bash
./target/release/vibeflow start        # http://127.0.0.1:3011
```

**3. En faire un service qui démarre avec le VPS**

```bash
sudo install -m 755 target/release/vibeflow /usr/local/bin/vibeflow
sudo useradd --system --home /var/lib/vibeflow --shell /usr/sbin/nologin vibeflow
echo 'APP_URL=https://vibeflow.example.com' | sudo tee /etc/vibeflow.env
sudo cp packaging/linux/vibeflow.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now vibeflow
sudo systemctl status vibeflow
```

Remplacez `vibeflow.example.com` par votre domaine.

**4. Créer le compte propriétaire avant d'ouvrir l'accès**

Depuis votre ordinateur, passez par un tunnel SSH, puis ouvrez <http://127.0.0.1:3011> :

```bash
ssh -L 3011:127.0.0.1:3011 utilisateur@adresse-du-vps
```

**5. Publier en HTTPS**

Avec [Caddy](https://caddyserver.com), qui obtient le certificat tout seul, `/etc/caddy/Caddyfile` tient en trois lignes :

```caddyfile
vibeflow.example.com {
    reverse_proxy 127.0.0.1:3011
}
```

Un exemple pour nginx, toutes les variables, PostgreSQL, MySQL et Redis sont dans le [guide de déploiement](docs/DEPLOIEMENT_WEB.md). Un
[Dockerfile](packaging/docker/Dockerfile), lui aussi jamais essayé, est fourni comme modèle.

> [!WARNING]
> Les agents peuvent exécuter des commandes avec les droits du compte qui lance VibeFlow, sans bac à sable. Lisez
> « [À lire avant d'ouvrir le serveur au réseau](docs/DEPLOIEMENT_WEB.md#à-lire-avant-douvrir-le-serveur-au-réseau) » avant de partager votre serveur.

## 🛠️ Mode développeur

**Il vous faut** [Rust](https://rustup.rs) 1.92 ou plus récent et un compilateur C (sous Windows : Visual Studio Build Tools, « Développement Desktop en C++ »).

```bash
git clone https://github.com/FlameNuit/VibeFlow.git
cd VibeFlow
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
```

**Lancer l'application depuis les sources**

```bash
cd crates/frontend/vibeflow-ui
trunk build                             # interface, dans dist/ui
cd ../../..
cargo run -p vibeflow-server -- start   # http://127.0.0.1:3011
```

Pour travailler sur l'interface, remplacez `trunk build` par `trunk watch` et gardez le serveur ouvert dans un second terminal : en débogage, il lit `dist/ui` sur le
disque.

**Tests**

```bash
cargo test --workspace --exclude vibeflow-desktop
```

**Construire les paquets Windows** : `scripts\build.ps1`. Détails : [Windows](docs/BUILD_WINDOWS.md) · [Linux et macOS, non essayé](docs/BUILD_LINUX_MACOS.md).

| Dossier | Contenu |
|---|---|
| `crates/core` | modèle de flow, variables, API des nœuds (natif et WASM) |
| `crates/backend` | configuration, chiffrement, base, authentification, queue |
| `crates/engine` | moteur, modèles, nœuds, outils, exécution des outils en Rust, navigateur, RAG, MCP, JavaScript |
| `crates/server` | API HTTP, serveur et ligne de commande |
| `crates/frontend` | interface Leptos, widget et vue Graphe |
| `crates/apps` | application de bureau (Tauri) |
| `assets` | catalogue de nœuds, templates, skills |

## 📚 Documentation

| Sujet | Document |
|---|---|
| Déploiement, variables, widget, reprise d'une base Flowise 3.1.4 | [docs/DEPLOIEMENT_WEB.md](docs/DEPLOIEMENT_WEB.md) |
| Bases vectorielles | [docs/BASES_VECTORIELLES.md](docs/BASES_VECTORIELLES.md) |
| Résultats des tests | [docs/TESTING.md](docs/TESTING.md) |
| État réel et suivi | [PROJECT_STATUS.md](PROJECT_STATUS.md) · [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md) |
| Choix techniques et limites | [ARCHITECTURE_DECISIONS.md](ARCHITECTURE_DECISIONS.md) · [TECHNICAL_DEBT.md](TECHNICAL_DEBT.md) |

**Bon à savoir** : 566 tests automatiques passent sous Windows 11. Plusieurs intégrations (Gmail, Slack, Jira, Stripe, certains modèles…) n'ont été essayées qu'avec de
faux services locaux ; elles sont listées dans [TECHNICAL_DEBT.md](TECHNICAL_DEBT.md).

## ⚖️ Licence

[Apache-2.0](LICENSE). Contenus de tiers : [NOTICE](NOTICE). Les noms des fournisseurs et des services appartiennent à leurs propriétaires.

<div align="center">

Fait avec 🦀 et ❤️ — 🇨🇲

</div>
