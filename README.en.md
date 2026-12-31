<div align="center">

<img src="crates/frontend/vibeflow-ui/public/logo.png" alt="VibeFlow logo" width="128">

[🇫🇷 Français](README.md) · **🇬🇧 English**

# VibeFlow 🇨🇲

**Build AI agents and workflows by drawing them.**<br>
A single program, written in Rust: native server, WebAssembly interface, no Node.js.

[![Release](https://img.shields.io/badge/release-2.0-6d28d9)](https://github.com/FlameNuit/VibeFlow/releases/tag/v2.0)
[![License](https://img.shields.io/badge/license-Apache--2.0-2563eb)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024-b7410e?logo=rust)](Cargo.toml)
[![Windows](https://img.shields.io/badge/Windows-11%20x64-0078d4)](#-download-for-windows)

[**⬇️ Download**](#-download-for-windows) ·
[**🐧 Linux / VPS**](#-install-on-linux-or-a-vps) ·
[**🛠️ Developers**](#️-developer-mode) ·
[**📚 Documentation**](#-documentation)

<img src="docs/captures/canevas.jpg" alt="VibeFlow editor showing a multi-agent research agentflow" width="900">

</div>

> [!NOTE]
> **VibeFlow is inspired by the [Flowise](https://github.com/FlowiseAI/Flowise) project** (version 3.1.4). It is an independent reimplementation in
> Rust, neither affiliated with nor endorsed by FlowiseAI, Inc. The templates and node descriptions are derived from Flowise, under the
> Apache-2.0 license: see [NOTICE](NOTICE).

## ✨ What you can do

| | |
|---|---|
| 🧩 **Agentflows** | Visual editor with 15 node types: LLM, agent, condition, loop, iteration, human approval, HTTP, JavaScript, sub-flow… Every execution is traced. |
| 🪄 **Generate** | A complete agentflow from its description. |
| 💬 **ChatBot** | Several conversations in tabs, live task list, streamed answers, saved conversations, follow-up questions, voice dictation and read-aloud. |
| 🌍 **Integrated browser** | In the right-hand panel of the ChatBot: it opens when an agent starts a local server, and agents test the application in it. Requires Chrome, Chromium or Edge. |
| 🗂️ **Files and folders** | Project explorer with Markdown, PDF, Word and PowerPoint preview; workflows organized in folders and subfolders, with your own PNG icons. |
| 📚 **Document Stores** | PDF, Word, Excel, PowerPoint, CSV, web pages… indexed locally or in one of [17 external vector databases](docs/BASES_VECTORIELLES.md), with hybrid search and a knowledge graph. |
| 🤖 **Models** | 29 chat models and 16 embedding models: Ollama (local), OpenAI and compatible, Azure, Anthropic, Gemini, Vertex AI, AWS Bedrock, Cohere, HuggingFace, IBM Watsonx… |
| 🦀 **Tools in Rust** | Built-in and custom tools in Rust, compiled to WebAssembly and isolated. Writing a tool requires [Rust](https://rustup.rs) and `rustup target add wasm32-unknown-unknown`; using one does not. |
| 🔧 **Tools and MCP** | Files, commands, git, web search, Gmail, Google Calendar, Drive, Slack, Teams, Jira, Stripe… MCP servers used by agents, and agentflows published as MCP servers. |
| 📊 **Evaluations and monitoring** | Question sets, evaluators, costs and latencies; traces to LangSmith, LangFuse, Phoenix, Opik…; Prometheus and OpenTelemetry metrics. |
| 🌐 **Integration** | HTTP API, signed webhooks, schedules, forms, chat widget for your website. |
| 👥 **Team** | Accounts, roles, workspaces, API keys, encrypted credentials. |
| 🗄️ **Data** | SQLite with nothing to install, or PostgreSQL, MySQL and MariaDB; queue mode with Redis. |

<img src="docs/captures/chatbot.jpg" alt="ChatBot: conversations in tabs, an agent's task list and the integrated browser" width="900">

<table>
<tr>
<td width="50%"><img src="docs/captures/agentflows.jpg" alt="List of agentflows"></td>
<td width="50%"><img src="docs/captures/templates.jpg" alt="Ready-to-use templates"></td>
</tr>
<tr>
<td align="center"><em>Your agentflows</em></td>
<td align="center"><em>Ready-to-use templates</em></td>
</tr>
</table>

## 💾 Download for Windows

| Version | Download | Your data |
|---|---|---|
| **Installer** (recommended) | [**VibeFlow-2.0.0-windows-x64-setup.exe**](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/VibeFlow-2.0.0-windows-x64-setup.exe) (47 MB) | `%APPDATA%\VibeFlow` |
| **Portable**, no installation | [**VibeFlow-2.0.0-windows-x64-portable.zip**](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/VibeFlow-2.0.0-windows-x64-portable.zip) (72 MB) | `data` folder next to the program |
| SHA-256 checksums | [SHA256SUMS.txt](https://github.com/FlameNuit/VibeFlow/releases/download/v2.0/SHA256SUMS.txt) | |

The packages are not signed: Windows may show a warning on first launch.

**Getting started**

1. Run the installer, or unzip the archive and open `vibeflow-desktop.exe`.
2. Create the owner account: it stays on your computer.
3. Open "DEFAULT OLLAMA AGENT", ready for [Ollama](https://ollama.com). For another provider, add a key in **Credentials** and change the
   agent's model.

Prefer your browser? `vibeflow.exe start --open` opens <http://127.0.0.1:3011>.

## 🐧 Install on Linux or a VPS

> [!IMPORTANT]
> VibeFlow was developed and tested on Windows 11. This procedure for Ubuntu 22.04 or later **has not been tried yet**. There is no ready-made Linux
> package: the program is compiled on the machine. Your feedback is welcome in the
> [issues](https://github.com/FlameNuit/VibeFlow/issues).

**1. Install the tools and compile the server**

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

Compilation takes a long time: 1 h 35 min for the interface and the server on an 8-core PC. For a small VPS, compile on a more powerful machine running the same
distribution instead, then copy `target/release/vibeflow`.

**2. Try it**

```bash
./target/release/vibeflow start        # http://127.0.0.1:3011
```

**3. Turn it into a service that starts with the VPS**

```bash
sudo install -m 755 target/release/vibeflow /usr/local/bin/vibeflow
sudo useradd --system --home /var/lib/vibeflow --shell /usr/sbin/nologin vibeflow
echo 'APP_URL=https://vibeflow.example.com' | sudo tee /etc/vibeflow.env
sudo cp packaging/linux/vibeflow.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now vibeflow
sudo systemctl status vibeflow
```

Replace `vibeflow.example.com` with your domain.

**4. Create the owner account before opening access**

From your computer, go through an SSH tunnel, then open <http://127.0.0.1:3011>:

```bash
ssh -L 3011:127.0.0.1:3011 user@vps-address
```

**5. Publish over HTTPS**

With [Caddy](https://caddyserver.com), which obtains the certificate by itself, `/etc/caddy/Caddyfile` takes three lines:

```caddyfile
vibeflow.example.com {
    reverse_proxy 127.0.0.1:3011
}
```

An nginx example, all the variables, PostgreSQL, MySQL and Redis are covered in the [deployment guide](docs/DEPLOIEMENT_WEB.md) (in French). A
[Dockerfile](packaging/docker/Dockerfile), also untested, is provided as a starting point.

> [!WARNING]
> Agents can run commands with the rights of the account that runs VibeFlow, without a sandbox. Read
> "[À lire avant d'ouvrir le serveur au réseau](docs/DEPLOIEMENT_WEB.md#à-lire-avant-douvrir-le-serveur-au-réseau)" (read before opening the server to
> the network, in French) before sharing your server.

## 🛠️ Developer mode

**You need** [Rust](https://rustup.rs) 1.92 or later and a C compiler (on Windows: Visual Studio Build Tools, "Desktop development with C++").

```bash
git clone https://github.com/FlameNuit/VibeFlow.git
cd VibeFlow
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
```

**Run the application from source**

```bash
cd crates/frontend/vibeflow-ui
trunk build                             # interface, in dist/ui
cd ../../..
cargo run -p vibeflow-server -- start   # http://127.0.0.1:3011
```

To work on the interface, replace `trunk build` with `trunk watch` and keep the server open in a second terminal: in debug builds, it reads `dist/ui` from
disk.

**Tests**

```bash
cargo test --workspace --exclude vibeflow-desktop
```

**Build the Windows packages**: `scripts\build.ps1`. Details (in French): [Windows](docs/BUILD_WINDOWS.md) · [Linux and macOS, untested](docs/BUILD_LINUX_MACOS.md).

| Folder | Contents |
|---|---|
| `crates/core` | flow model, variables, node API (native and WASM) |
| `crates/backend` | configuration, encryption, database, authentication, queue |
| `crates/engine` | engine, models, nodes, tools, Rust tool runtime, browser, RAG, MCP, JavaScript |
| `crates/server` | HTTP API, server and command line |
| `crates/frontend` | Leptos interface, widget and Graph view |
| `crates/apps` | desktop application (Tauri) |
| `assets` | node catalog, templates, skills |

## 📚 Documentation

These documents are in French.

| Topic | Document |
|---|---|
| Deployment, variables, widget, importing a Flowise 3.1.4 database | [docs/DEPLOIEMENT_WEB.md](docs/DEPLOIEMENT_WEB.md) |
| Vector databases | [docs/BASES_VECTORIELLES.md](docs/BASES_VECTORIELLES.md) |
| Test results | [docs/TESTING.md](docs/TESTING.md) |
| Actual status and tracking | [PROJECT_STATUS.md](PROJECT_STATUS.md) · [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md) |
| Technical choices and limitations | [ARCHITECTURE_DECISIONS.md](ARCHITECTURE_DECISIONS.md) · [TECHNICAL_DEBT.md](TECHNICAL_DEBT.md) |

**Good to know**: 566 automated tests pass on Windows 11. Several integrations (Gmail, Slack, Jira, Stripe, some models…) have only been tried against
fake local services; they are listed in [TECHNICAL_DEBT.md](TECHNICAL_DEBT.md).

## ⚖️ License

[Apache-2.0](LICENSE). Third-party content: [NOTICE](NOTICE). Provider and service names belong to their respective owners.

<div align="center">

Made with 🦀 and ❤️ — 🇨🇲

</div>
