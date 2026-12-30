//! Shared application state.

use crate::live::LiveRun;
use rust_embed::RustEmbed;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use vibeflow_auth::TokenConfig;
use vibeflow_config::AppConfig;
use vibeflow_crypto::{SecretOverrides, Secrets};
use vibeflow_db::Db;
use vibeflow_engine::NodeRegistry;
use vibeflow_node_api::runtime::{AgentflowNode, CancellationToken};
use vibeflow_node_api::{CredentialDescriptor, NodeDescriptor};
use vibeflow_queue::Queue;
use vibeflow_tools_native::ToolEnv;

#[derive(RustEmbed)]
#[folder = "../../../assets/marketplaces"]
pub struct MarketplaceAssets;

#[derive(RustEmbed)]
#[folder = "../../../assets/skills"]
pub struct SkillAssets;

const CATALOG: &str = include_str!("../../../../assets/nodes/catalog.json");
const CREDENTIALS: &str = include_str!("../../../../assets/nodes/credentials.json");

pub struct Inner {
    pub cfg: AppConfig,
    pub secrets: Secrets,
    pub tokens: TokenConfig,
    pub db: Db,
    pub nodes: Vec<NodeDescriptor>,
    pub credentials: Vec<CredentialDescriptor>,
    pub registry: Arc<dyn NodeRegistry>,
    pub tool_env: Arc<ToolEnv>,
    /// Active executions by `<flowId>_<chatId>` (abort route).
    pub running: Mutex<HashMap<String, (String, CancellationToken)>>,
    /// Text to Speech generations by `tts_<chatId>_<chatMessageId>` (abort route).
    pub speaking: Mutex<HashMap<String, CancellationToken>>,
    /// Event logs of the ChatBot executions, by execution id.
    pub live: Mutex<HashMap<String, Arc<LiveRun>>>,
    /// Running ChatBot execution of each session (one at most).
    pub chat_active: Mutex<HashMap<String, String>>,
    pub login_failures: Mutex<HashMap<String, (u32, Instant)>>,
    /// Calls counted for the rate limits of the flows.
    pub quotas: crate::limits::Quotas,
    pub system: Mutex<sysinfo::System>,
    /// One-time values handed to a browser: OAuth2 and SSO states, SSO sign-in tokens.
    pub(crate) transient: Mutex<HashMap<String, (Instant, Value)>>,
    pub listeners: crate::listener::Listeners,
    /// Turns of this process, by name (`cluster::exclusive`).
    pub(crate) gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Document stores being processed, and their indexes in memory.
    pub(crate) docs: crate::docstore::InMemory,
    /// `MODE=queue`: what is shared with the other processes.
    pub queue: Option<Arc<Queue>>,
    /// This process does the jobs of the queues.
    pub worker: bool,
    pub metrics: crate::observe::metrics::Metrics,
}

pub type AppState = Arc<Inner>;

struct Registry(HashMap<&'static str, Arc<dyn AgentflowNode>>);
impl NodeRegistry for Registry {
    fn node(&self, name: &str) -> Option<Arc<dyn AgentflowNode>> {
        self.0.get(name).cloned()
    }
}

#[derive(serde::Deserialize)]
struct CatalogFile {
    nodes: Vec<NodeDescriptor>,
}
#[derive(serde::Deserialize)]
struct CredentialFile {
    credentials: Vec<CredentialDescriptor>,
}

/// Opens the database of the settings: the server, or the SQLite file of the data folder.
pub async fn open_database(cfg: &AppConfig) -> vibeflow_db::DbResult<Db> {
    match &cfg.database_server {
        Some(s) => Db::open_server(s).await,
        None => Db::open_sqlite(&cfg.sqlite_file()).await,
    }
}

impl Inner {
    /// Opens the database, loads the secrets and the catalogue. With `MODE=queue`, this process is
    /// a server: the workers do the executions.
    pub async fn open(cfg: AppConfig) -> Result<AppState, String> {
        Self::open_as(cfg, false).await
    }

    /// Same thing for a process that does the jobs of the queues.
    pub async fn open_worker(cfg: AppConfig) -> Result<AppState, String> {
        if cfg.queue.is_none() {
            return Err("A worker needs MODE=queue and the address of Redis".into());
        }
        Self::open_as(cfg, true).await
    }

    async fn open_as(cfg: AppConfig, worker: bool) -> Result<AppState, String> {
        let Some(c) = &cfg.queue else {
            return Self::open_with(cfg, None, false).await;
        };
        let role = if worker { "worker" } else { "server" };
        let (queue, inbox) = crate::cluster::join(c, role).await?;
        // One process at a time creates or updates the tables.
        let turn = queue.lock("open").await.map_err(|e| e.to_string())?;
        let state = Self::open_with(cfg, Some(queue.clone()), worker).await;
        turn.release().await;
        match &state {
            Ok(s) => crate::cluster::attend(s, inbox),
            Err(_) => drop(queue.leave().await),
        }
        state
    }

    async fn open_with(
        cfg: AppConfig,
        queue: Option<Arc<Queue>>,
        worker: bool,
    ) -> Result<AppState, String> {
        let db = open_database(&cfg).await.map_err(|e| e.to_string())?;
        let expose =
            |s: &Option<vibeflow_config::Secret>| s.as_ref().map(|s| s.expose().to_string());
        let secrets = Secrets::load(
            &cfg.secretkey_path,
            SecretOverrides {
                encryption_key: expose(&cfg.secretkey_overwrite),
                token_hash_secret: expose(&cfg.token_hash_secret),
                express_session_secret: expose(&cfg.express_session_secret),
                jwt_auth_token_secret: expose(&cfg.jwt_auth_token_secret),
                jwt_refresh_token_secret: expose(&cfg.jwt_refresh_token_secret),
            },
        )
        .map_err(|e| e.to_string())?;
        if let Some(q) = &queue {
            crate::cluster::check_key(q, &secrets.encryption_key).await?;
        }
        Self::build(cfg, secrets, db, queue, worker).await
    }

    /// Executions interrupted by the previous shutdown will never finish. Not called when other
    /// processes are running: these executions may be theirs.
    async fn close_interrupted(
        cfg: &AppConfig,
        db: &Db,
        queue: Option<&Queue>,
    ) -> Result<(), String> {
        let stale = vibeflow_db::Query::new().eq("state", "INPROGRESS");
        db.update_where(
            &vibeflow_db::schema::EXECUTION,
            &stale,
            obj([("state", Value::from("TERMINATED"))]),
        )
        .await
        .map_err(|e| e.to_string())?;
        let stale = vibeflow_db::Query::new().cond(vibeflow_db::Cond::In(
            "status",
            vec!["QUEUED".into(), "RUNNING".into()],
        ));
        db.update_where(
            &vibeflow_db::schema::WORKFLOW_EXECUTION_LINK,
            &stale,
            obj([("status", Value::from("CANCELLED"))]),
        )
        .await
        .map_err(|e| e.to_string())?;
        match queue {
            None => crate::docstore::close_interrupted(db, None).await?,
            Some(q) => {
                for id in crate::docstore::open_jobs(db).await? {
                    // Those that wait in Redis will be done by the next worker.
                    if !q.pending(&id).await.map_err(|e| e.to_string())? {
                        crate::docstore::close_interrupted(db, Some(&id)).await?;
                    }
                }
            }
        }
        crate::evaluations::close_interrupted(db, None).await?;
        if cfg.expire_auth_tokens_on_restart {
            clear_sessions(db).await;
        }
        Ok(())
    }

    async fn build(
        cfg: AppConfig,
        secrets: Secrets,
        db: Db,
        queue: Option<Arc<Queue>>,
        worker: bool,
    ) -> Result<AppState, String> {
        db.migrate().await.map_err(|e| e.to_string())?;
        let alone = match &queue {
            None => true,
            Some(q) => {
                let dead = q.dead_now().await.map_err(|e| e.to_string())?;
                crate::cluster::close(&db, q, dead).await?;
                q.alone().await.map_err(|e| e.to_string())?
            }
        };
        if alone {
            Self::close_interrupted(&cfg, &db, queue.as_deref()).await?;
        }
        let mut nodes = serde_json::from_str::<CatalogFile>(CATALOG)
            .map_err(|e| e.to_string())?
            .nodes;
        nodes.retain(|n| !cfg.disabled_nodes.contains(&n.name));
        let impls: HashMap<&'static str, Arc<dyn AgentflowNode>> =
            vibeflow_nodes_agentflow::all_nodes()
                .into_iter()
                .filter(|n| !cfg.disabled_nodes.iter().any(|d| d == n.name()))
                .map(|n| (n.name(), n))
                .collect();
        for n in &mut nodes {
            n.supported = match n.category.as_str() {
                "Agent Flows" => {
                    matches!(
                        n.name.as_str(),
                        "stickyNoteAgentflow" | "iterationAgentflow"
                    ) || impls.contains_key(n.name.as_str())
                }
                // The simulated models of the tests are never offered to the user.
                _ => !n.name.starts_with("vibeflowMock"),
            };
        }
        let credentials = serde_json::from_str::<CredentialFile>(CREDENTIALS)
            .map_err(|e| e.to_string())?
            .credentials;
        let tokens = TokenConfig {
            auth_secret: secrets.jwt_auth_token_secret.clone(),
            refresh_secret: secrets.jwt_refresh_token_secret.clone(),
            token_hash_secret: secrets.token_hash_secret.clone(),
            issuer: cfg.jwt_issuer.clone(),
            audience: cfg.jwt_audience.clone(),
            access_minutes: cfg.jwt_token_expiry_minutes,
            refresh_minutes: cfg.jwt_refresh_token_expiry_minutes,
        };
        let default_root = std::env::var_os("NATIVE_TOOLS_DEFAULT_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| cfg.database_path.join("workspaces").join("default"));
        let mut tool_env = ToolEnv::new(default_root);
        if let Some(u) = &cfg.gmail_api_url {
            tool_env.gmail_api = u.trim().into();
        }
        if let Some(u) = &cfg.slack_api_url {
            tool_env.slack_api = u.trim().into();
        }
        if let Some(u) = &cfg.graph_api_url {
            tool_env.graph_api = u.trim().into();
        }
        if let Some(u) = &cfg.stripe_api_url {
            tool_env.stripe_api = u.trim().into();
        }
        for (address, url) in [
            (&mut tool_env.brave_api, &cfg.brave_api_url),
            (&mut tool_env.composio_api, &cfg.composio_api_url),
            (&mut tool_env.e2b_api, &cfg.e2b_api_url),
            (&mut tool_env.github_mcp, &cfg.github_mcp_url),
            (&mut tool_env.browserless_mcp, &cfg.browserless_mcp_url),
            (&mut tool_env.pipedream_mcp, &cfg.pipedream_mcp_url),
            (&mut tool_env.pipedream_api, &cfg.pipedream_api_url),
        ] {
            if let Some(u) = url {
                *address = u.trim().into();
            }
        }
        tool_env.e2b_sandbox = cfg.e2b_sandbox_url.as_ref().map(|u| u.trim().into());
        tool_env.aws_api = cfg.aws_endpoint_url.as_ref().map(|u| u.trim().into());
        // Whoever uses a server must not reach its private network through its browser.
        let allowed = std::env::var("VIBEFLOW_BROWSER_ALLOW_PRIVATE").ok();
        tool_env.browsers.allow_private(match allowed.as_deref() {
            Some(v) => matches!(v.trim(), "1" | "true"),
            None => cfg.deployment_mode == vibeflow_config::DeploymentMode::Local,
        });
        tool_env.google_api = cfg.google_api_url.as_ref().map(|u| u.trim().into());
        Ok(Arc::new(Inner {
            tokens,
            secrets,
            db,
            nodes,
            credentials,
            registry: Arc::new(Registry(impls)),
            tool_env: Arc::new(tool_env),
            running: Mutex::default(),
            speaking: Mutex::default(),
            live: Mutex::default(),
            chat_active: Mutex::default(),
            login_failures: Mutex::default(),
            quotas: Default::default(),
            system: Mutex::new(sysinfo::System::new()),
            transient: Mutex::default(),
            listeners: Default::default(),
            gates: Mutex::default(),
            docs: Default::default(),
            queue,
            worker,
            metrics: crate::observe::metrics::Metrics::new(crate::observe::metrics_on(&cfg)),
            cfg,
        }))
    }

    pub fn node(&self, name: &str) -> Option<&NodeDescriptor> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.cfg.database_path.clone()
    }

    pub fn skills_dir(&self) -> PathBuf {
        std::env::var_os("SKILLS_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.data_dir().join("skills"))
    }

    pub fn notes_dir(&self, workspace_id: &str) -> PathBuf {
        std::env::var_os("NOTES_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.data_dir().join("notes"))
            .join(workspace_id)
    }
}

async fn clear_sessions(db: &Db) {
    let q = vibeflow_db::Query::new().cond(vibeflow_db::Cond::Gte("expire", Value::from(0)));
    if let Err(e) = db
        .delete_where(&vibeflow_db::schema::LOGIN_SESSIONS, &q)
        .await
    {
        tracing::warn!("unable to clear the sessions: {e}");
    }
}

/// Builds a JSON object from pairs.
pub fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}
