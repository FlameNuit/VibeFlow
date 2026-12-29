//! Typed server configuration read from environment variables (same names as the original
//! product, see `CONFIGURATION_ENV.md`), with VibeFlow defaults (port 3011, `~/.vibeflow`).
//!
//! Secrets are never printed by `Debug` (CA-CFG-3).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("Invalid value for {var}: {message}")]
    Invalid { var: String, message: String },
}

/// A secret string that never shows in logs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("Secret(<empty>)")
        } else {
            f.write_str("Secret(<redacted>)")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeploymentMode {
    /// `HOST` = loopback: single local user (web local or desktop).
    Local,
    /// Listening on a public interface: web server mode.
    Server,
}

/// PostgreSQL, MySQL or MariaDB server that holds the data, in place of the SQLite file.
#[derive(Debug, Clone)]
pub struct DatabaseServer {
    /// PostgreSQL; otherwise MySQL or MariaDB.
    pub postgres: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Secret,
    pub name: String,
    pub tls: DatabaseTls,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatabaseTls {
    /// No setting: encrypted when the server offers it, without any verification.
    IfOffered,
    /// `DATABASE_SSL`: encrypted, with a certificate of a public authority.
    Public,
    /// `DATABASE_SSL_KEY_BASE64`: encrypted, with this authority (PEM in base64). The certificate of
    /// the server is only verified with `DATABASE_REJECT_UNAUTHORIZED`.
    Authority { pem: String, verify: bool },
}

/// `MODE=queue`: the executions are done by workers, reached through Redis.
#[derive(Debug, Clone)]
pub struct QueueConfig {
    /// `REDIS_URL`; the host, the port and the account are not read when it is set.
    pub url: Option<Secret>,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub password: Option<Secret>,
    pub tls: bool,
    /// Certificate and key of this program, authority of the server: PEM in base64.
    pub cert: Option<String>,
    pub key: Option<Secret>,
    pub ca: Option<String>,
    /// Beginning of every key in Redis.
    pub name: String,
    /// Jobs that a worker does at the same time, for each queue.
    pub concurrency: usize,
    /// Finished jobs that are listed: seconds, and number for each queue. `None`: no limit.
    pub keep_age: Option<u64>,
    pub keep_count: Option<u64>,
    /// Longest list of events kept for a conversation read by several servers.
    pub events_max: usize,
    /// Page of the queues (`ENABLE_BULLMQ_DASHBOARD`).
    pub dashboard: bool,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub queue: Option<QueueConfig>,
    pub port: u16,
    pub host: String,
    pub cors_origins: Vec<String>,
    pub cors_allow_credentials: bool,
    pub iframe_origins: String,
    pub file_size_limit_bytes: usize,
    pub app_url: Option<String>,
    pub trust_proxy: TrustProxy,

    /// `None`: SQLite file in `database_path`.
    pub database_server: Option<DatabaseServer>,
    pub database_path: PathBuf,
    pub secretkey_path: PathBuf,
    pub secretkey_overwrite: Option<Secret>,

    pub jwt_auth_token_secret: Option<Secret>,
    pub jwt_refresh_token_secret: Option<Secret>,
    pub jwt_issuer: String,
    pub jwt_audience: String,
    pub jwt_token_expiry_minutes: i64,
    pub jwt_refresh_token_expiry_minutes: i64,
    pub expire_auth_tokens_on_restart: bool,
    pub secure_cookies: bool,
    pub token_hash_secret: Option<Secret>,
    pub express_session_secret: Option<Secret>,
    pub invite_token_expiry_hours: i64,
    pub password_reset_token_expiry_minutes: i64,
    pub password_salt_hash_rounds: u32,

    pub smtp: Option<SmtpConfig>,
    /// HTTPS and domain check of the OAuth2 addresses of the credentials.
    pub oauth2_security_check: bool,
    /// Replaces the default list of OAuth2 domains when it is not empty.
    pub oauth2_allowed_domains: Vec<String>,

    pub debug: bool,
    pub log_path: PathBuf,
    pub log_level: String,
    pub log_sanitize_body_fields: Vec<String>,
    pub log_sanitize_header_fields: Vec<String>,
    pub enable_metrics: bool,
    /// `prometheus` or `open_telemetry`; another value is reported at start and turns metrics off.
    pub metrics_provider: String,
    /// Memory and CPU time of the process.
    pub metrics_include_node_metrics: bool,
    pub metrics_service_name: String,
    pub metrics_otel_endpoint: Option<String>,
    /// `http` (JSON), `proto` (protobuf over HTTP) or `grpc`.
    pub metrics_otel_protocol: String,
    pub metrics_otel_debug: bool,
    /// Tracing of every agentflow in LangSmith (`LANGSMITH_TRACING` or `LANGCHAIN_TRACING_V2`).
    pub langsmith: Option<LangSmithEnv>,

    pub blob_storage_path: PathBuf,
    pub storage_type: String,
    /// Cleaned Markdown segments of the document stores.
    pub rag_work_path: PathBuf,
    /// Keyword indexes and knowledge graphs.
    pub rag_index_path: PathBuf,
    /// Calls to a model at the same time, for one job.
    pub rag_segment_concurrency: usize,

    pub disabled_nodes: Vec<String>,
    /// Other addresses of the Gmail, Slack and Microsoft Graph APIs (private endpoint, government
    /// cloud).
    pub gmail_api_url: Option<String>,
    pub slack_api_url: Option<String>,
    pub graph_api_url: Option<String>,
    /// One address for Google Calendar, Drive, Docs and Sheets.
    pub google_api_url: Option<String>,
    pub stripe_api_url: Option<String>,
    pub brave_api_url: Option<String>,
    pub composio_api_url: Option<String>,
    pub e2b_api_url: Option<String>,
    /// One address for DynamoDB and SNS.
    pub aws_endpoint_url: Option<String>,
    pub e2b_sandbox_url: Option<String>,
    pub github_mcp_url: Option<String>,
    pub browserless_mcp_url: Option<String>,
    pub pipedream_mcp_url: Option<String>,
    pub pipedream_api_url: Option<String>,
    pub sandbox_timeout_ms: u64,
    pub max_iterations: u32,
    pub max_loop_count: u32,
    pub min_schedule_interval_seconds: u64,
    pub custom_mcp_protocol: String,

    /// UI bundle directory served by the server; when `None` the embedded bundle is used.
    pub ui_dir: Option<PathBuf>,
    /// Base directory for native tools (Read/Write/…); defaults to the user's home directory.
    pub tools_project_dir: Option<PathBuf>,
    pub deployment_mode: DeploymentMode,
    /// When true the server opens the default browser on start (web local mode).
    pub open_browser: bool,
}

#[derive(Debug, Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub password: Option<Secret>,
    pub secure: bool,
    pub allow_unauthorized_certs: bool,
    pub sender_email: String,
}

/// Source of variables: process environment (default) or an explicit map (tests).
pub trait VarSource {
    fn get(&self, key: &str) -> Option<String>;
}

pub struct ProcessEnv;
impl VarSource for ProcessEnv {
    fn get(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.trim().is_empty())
    }
}

impl VarSource for HashMap<String, String> {
    fn get(&self, key: &str) -> Option<String> {
        HashMap::get(self, key)
            .cloned()
            .filter(|v| !v.trim().is_empty())
    }
}

/// Proxies believed when they give the address of a client (`TRUST_PROXY`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustProxy {
    /// Those of this computer and of its private network.
    Local,
    /// Every one: the client itself can then choose its address.
    All,
    No,
    /// The given number of proxies in front of the server.
    Hops(usize),
}

impl TrustProxy {
    fn parse(t: &str) -> Self {
        match t.trim().to_lowercase().as_str() {
            "true" => Self::All,
            "false" => Self::No,
            t => t.parse().map_or(Self::Local, Self::Hops),
        }
    }
}

/// Default data directory: `~/.vibeflow`.
pub fn default_home() -> PathBuf {
    home_dir().join(".vibeflow")
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        home_dir().join(rest)
    } else if p == "~" {
        home_dir()
    } else {
        PathBuf::from(p)
    }
}

/// Parses sizes like `50mb`, `1gb`, `500kb`, `1024`.
pub fn parse_size(s: &str) -> Option<usize> {
    let t = s.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(n) = t.strip_suffix("gb") {
        (n, 1usize << 30)
    } else if let Some(n) = t.strip_suffix("mb") {
        (n, 1 << 20)
    } else if let Some(n) = t.strip_suffix("kb") {
        (n, 1 << 10)
    } else if let Some(n) = t.strip_suffix('b') {
        (n, 1)
    } else {
        (t.as_str(), 1)
    };
    num.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| *v >= 0.0)
        .map(|v| (v * mult as f64) as usize)
}

fn csv(s: Option<String>) -> Vec<String> {
    s.map(|v| {
        v.split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// Variables of the global LangSmith tracing (`LANGSMITH_*`, or their `LANGCHAIN_*` names).
#[derive(Debug, Clone)]
pub struct LangSmithEnv {
    pub api_key: Secret,
    pub endpoint: String,
    pub project: String,
}

impl LangSmithEnv {
    fn read(r: &Reader) -> Result<Option<Self>, ConfigError> {
        let first = |names: [&str; 2]| names.iter().find_map(|n| r.s(n)).filter(|v| !v.is_empty());
        let on = match (r.s("LANGSMITH_TRACING"), r.s("LANGCHAIN_TRACING_V2")) {
            (Some(_), _) => r.bool("LANGSMITH_TRACING", false)?,
            (None, Some(_)) => r.bool("LANGCHAIN_TRACING_V2", false)?,
            _ => false,
        };
        if !on {
            return Ok(None);
        }
        let Some(key) = first(["LANGSMITH_API_KEY", "LANGCHAIN_API_KEY"]) else {
            return Err(ConfigError::Invalid {
                var: "LANGSMITH_API_KEY".into(),
                message: "required when LANGSMITH_TRACING is true".into(),
            });
        };
        Ok(Some(Self {
            api_key: Secret(key),
            endpoint: first(["LANGSMITH_ENDPOINT", "LANGCHAIN_ENDPOINT"])
                .unwrap_or_else(|| "https://api.smith.langchain.com".into()),
            project: first(["LANGSMITH_PROJECT", "LANGCHAIN_PROJECT"])
                .unwrap_or_else(|| "default".into()),
        }))
    }
}

struct Reader<'a> {
    src: &'a dyn VarSource,
}

impl Reader<'_> {
    fn s(&self, k: &str) -> Option<String> {
        self.src.get(k)
    }
    fn s_or(&self, k: &str, d: &str) -> String {
        self.s(k).unwrap_or_else(|| d.to_string())
    }
    fn secret(&self, k: &str) -> Option<Secret> {
        self.s(k).map(Secret)
    }
    fn bool(&self, k: &str, d: bool) -> Result<bool, ConfigError> {
        match self.s(k) {
            None => Ok(d),
            Some(v) => match v.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Ok(true),
                "false" | "0" | "no" | "off" => Ok(false),
                _ => Err(ConfigError::Invalid {
                    var: k.into(),
                    message: format!("expected true/false, got '{v}'"),
                }),
            },
        }
    }
    fn num<T: std::str::FromStr>(&self, k: &str, d: T) -> Result<T, ConfigError> {
        match self.s(k) {
            None => Ok(d),
            Some(v) => v.trim().parse::<T>().map_err(|_| ConfigError::Invalid {
                var: k.into(),
                message: format!("expected a number, got '{v}'"),
            }),
        }
    }
    /// First of several alias names (CA-CFG-2).
    fn num_alias<T: std::str::FromStr>(&self, keys: &[&str], d: T) -> Result<T, ConfigError> {
        for k in keys {
            if self.s(k).is_some() {
                return self.num(k, d);
            }
        }
        Ok(d)
    }
}

impl Reader<'_> {
    fn database_server(&self, postgres: bool) -> Result<DatabaseServer, ConfigError> {
        let needed = |k: &str| {
            self.s(k)
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| ConfigError::Invalid {
                    var: k.into(),
                    message: "needed when DATABASE_TYPE is not sqlite".into(),
                })
        };
        let pem = self
            .s("DATABASE_SSL_KEY_BASE64")
            .filter(|v| !v.trim().is_empty());
        let tls = match pem {
            Some(pem) => DatabaseTls::Authority {
                pem,
                verify: self.bool("DATABASE_REJECT_UNAUTHORIZED", false)?,
            },
            None if self.bool("DATABASE_SSL", false)? => DatabaseTls::Public,
            None => DatabaseTls::IfOffered,
        };
        Ok(DatabaseServer {
            postgres,
            host: self.s_or("DATABASE_HOST", "localhost"),
            port: self.num("DATABASE_PORT", if postgres { 5432 } else { 3306 })?,
            user: needed("DATABASE_USER")?,
            password: self
                .secret("DATABASE_PASSWORD")
                .unwrap_or_else(|| Secret::new("")),
            name: needed("DATABASE_NAME")?,
            tls,
        })
    }
}

impl Reader<'_> {
    fn queue(&self) -> Result<QueueConfig, ConfigError> {
        let set = |k: &str| self.s(k).filter(|v| !v.trim().is_empty());
        // As in the original, -1 means "not set". Without any limit the list would grow for ever.
        let limit = |k: &str| -> Result<Option<u64>, ConfigError> {
            Ok(u64::try_from(self.num(k, -1i64)?).ok())
        };
        let (age, count) = (limit("REMOVE_ON_AGE")?, limit("REMOVE_ON_COUNT")?);
        let default = age.is_none() && count.is_none();
        let name = self.s_or("QUEUE_NAME", "vibeflow-queue");
        let ok = |c: char| c.is_ascii_alphanumeric() || "-_.:".contains(c);
        if name.is_empty() || !name.chars().all(ok) {
            return Err(ConfigError::Invalid {
                var: "QUEUE_NAME".into(),
                message: "only letters, digits and - _ . : are accepted".into(),
            });
        }
        Ok(QueueConfig {
            url: set("REDIS_URL").map(Secret),
            host: set("REDIS_HOST").unwrap_or_else(|| "localhost".into()),
            port: self.num("REDIS_PORT", 6379u16)?,
            user: set("REDIS_USERNAME"),
            password: set("REDIS_PASSWORD").map(Secret),
            tls: self.bool("REDIS_TLS", false)?,
            cert: set("REDIS_CERT"),
            key: set("REDIS_KEY").map(Secret),
            ca: set("REDIS_CA"),
            name,
            concurrency: self
                .num("WORKER_CONCURRENCY", 100_000usize)?
                .clamp(1, 1_000_000),
            keep_age: if default { Some(86_400) } else { age },
            keep_count: if default { Some(1000) } else { count },
            events_max: self
                .num("QUEUE_REDIS_EVENT_STREAM_MAX_LEN", 10_000usize)?
                .max(100),
            dashboard: self.bool("ENABLE_BULLMQ_DASHBOARD", false)?,
        })
    }
}

impl AppConfig {
    /// Loads `.env` (current directory, then `~/.vibeflow/.env`) and reads the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        let _ = dotenvy::dotenv();
        let _ = dotenvy::from_path(default_home().join(".env"));
        Self::from_source(&ProcessEnv)
    }

    pub fn from_source(src: &dyn VarSource) -> Result<Self, ConfigError> {
        let r = Reader { src };
        let home = default_home();
        let database_path = r
            .s("DATABASE_PATH")
            .map(|p| expand(&p))
            .unwrap_or_else(|| home.clone());
        let secretkey_path = r
            .s("SECRETKEY_PATH")
            .map(|p| expand(&p))
            .unwrap_or_else(|| home.clone());
        let host = r.s_or("HOST", "127.0.0.1");
        let deployment_mode = if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
            DeploymentMode::Local
        } else {
            DeploymentMode::Server
        };
        let app_url = r.s("APP_URL");

        let database_type = r.s_or("DATABASE_TYPE", "sqlite").to_ascii_lowercase();
        if !matches!(
            database_type.as_str(),
            "sqlite" | "postgres" | "mysql" | "mariadb"
        ) {
            return Err(ConfigError::Invalid {
                var: "DATABASE_TYPE".into(),
                message: format!(
                    "unknown database type '{database_type}' (sqlite, postgres, mysql, mariadb)"
                ),
            });
        }
        let database_server = if database_type == "sqlite" {
            None
        } else {
            Some(r.database_server(database_type == "postgres")?)
        };

        let cors_origins = csv(r.s("CORS_ORIGINS"));
        let mut cors_allow_credentials = r.bool("CORS_ALLOW_CREDENTIALS", false)?;
        if cors_origins.iter().any(|o| o == "*") && cors_allow_credentials {
            cors_allow_credentials = false;
        }

        let secure_cookies = match r.s("SECURE_COOKIES") {
            Some(_) => r.bool("SECURE_COOKIES", false)?,
            None => {
                r.s("NODE_ENV").as_deref() == Some("production")
                    || app_url.as_deref().is_some_and(|u| u.starts_with("https"))
            }
        };

        let smtp = match r.s("SMTP_HOST") {
            None => None,
            Some(host) => Some(SmtpConfig {
                host,
                port: r.num("SMTP_PORT", 587u16)?,
                user: r.s("SMTP_USER"),
                password: r.secret("SMTP_PASSWORD"),
                secure: r.bool("SMTP_SECURE", false)?,
                allow_unauthorized_certs: r.bool("ALLOW_UNAUTHORIZED_CERTS", false)?,
                sender_email: r.s_or("SENDER_EMAIL", "noreply@localhost"),
            }),
        };

        let queue = match r.s_or("MODE", "main").trim().to_ascii_lowercase().as_str() {
            "main" | "" => None,
            "queue" => Some(r.queue()?),
            m => {
                return Err(ConfigError::Invalid {
                    var: "MODE".into(),
                    message: format!("unknown mode '{m}' (main, queue)"),
                });
            }
        };

        let file_size_limit = r.s_or("FLOWISE_FILE_SIZE_LIMIT", "50mb");
        let file_size_limit_bytes =
            parse_size(&file_size_limit).ok_or_else(|| ConfigError::Invalid {
                var: "FLOWISE_FILE_SIZE_LIMIT".into(),
                message: format!("invalid size '{file_size_limit}'"),
            })?;

        let log_level = r.s_or("LOG_LEVEL", "info").to_ascii_lowercase();
        if !matches!(
            log_level.as_str(),
            "error" | "warn" | "info" | "verbose" | "debug" | "trace"
        ) {
            return Err(ConfigError::Invalid {
                var: "LOG_LEVEL".into(),
                message: format!("unknown level '{log_level}'"),
            });
        }

        Ok(Self {
            queue,
            port: r.num("PORT", 3011u16)?,
            host,
            cors_origins,
            cors_allow_credentials,
            iframe_origins: r.s_or("IFRAME_ORIGINS", "'self'"),
            file_size_limit_bytes,
            app_url,
            trust_proxy: TrustProxy::parse(&r.s("TRUST_PROXY").unwrap_or_default()),
            database_server,
            blob_storage_path: r
                .s("BLOB_STORAGE_PATH")
                .map(|p| expand(&p))
                .unwrap_or_else(|| database_path.join("storage")),
            rag_work_path: r
                .s("RAG_WORK_PATH")
                .map(|p| expand(&p))
                .unwrap_or_else(|| database_path.join("rag-work")),
            rag_index_path: r
                .s("RAG_INDEX_PATH")
                .map(|p| expand(&p))
                .unwrap_or_else(|| database_path.join("rag-index")),
            rag_segment_concurrency: r.num("RAG_SEGMENT_CONCURRENCY", 4usize)?.clamp(1, 32),
            database_path,
            secretkey_path,
            secretkey_overwrite: r.secret("FLOWISE_SECRETKEY_OVERWRITE"),
            jwt_auth_token_secret: r.secret("JWT_AUTH_TOKEN_SECRET"),
            jwt_refresh_token_secret: r.secret("JWT_REFRESH_TOKEN_SECRET"),
            jwt_issuer: r.s_or("JWT_ISSUER", "VibeFlow"),
            jwt_audience: r.s_or("JWT_AUDIENCE", "VibeFlow"),
            jwt_token_expiry_minutes: r.num("JWT_TOKEN_EXPIRY_IN_MINUTES", 60i64)?,
            jwt_refresh_token_expiry_minutes: r
                .num("JWT_REFRESH_TOKEN_EXPIRY_IN_MINUTES", 129_600i64)?,
            expire_auth_tokens_on_restart: r.bool("EXPIRE_AUTH_TOKENS_ON_RESTART", false)?,
            secure_cookies,
            token_hash_secret: r.secret("TOKEN_HASH_SECRET"),
            express_session_secret: r.secret("EXPRESS_SESSION_SECRET"),
            invite_token_expiry_hours: r.num("INVITE_TOKEN_EXPIRY_IN_HOURS", 24i64)?,
            password_reset_token_expiry_minutes: r.num_alias(
                &[
                    "PASSWORD_RESET_TOKEN_EXPIRY_IN_MINUTES",
                    "PASSWORD_RESET_TOKEN_EXPIRY_IN_MINS",
                ],
                15i64,
            )?,
            password_salt_hash_rounds: r.num("PASSWORD_SALT_HASH_ROUNDS", 10u32)?.clamp(4, 31),
            smtp,
            oauth2_security_check: r.bool("OAUTH2_SECURITY_CHECK", true)?,
            oauth2_allowed_domains: csv(r.s("OAUTH2_ALLOWED_TOKEN_DOMAINS")),
            debug: r.bool("DEBUG", false)?,
            log_path: r
                .s("LOG_PATH")
                .map(|p| expand(&p))
                .unwrap_or_else(|| home.join("logs")),
            log_level,
            log_sanitize_body_fields: csv(r.s("LOG_SANITIZE_BODY_FIELDS")),
            log_sanitize_header_fields: csv(r.s("LOG_SANITIZE_HEADER_FIELDS")),
            enable_metrics: r.bool("ENABLE_METRICS", false)?,
            metrics_provider: r
                .s_or("METRICS_PROVIDER", "prometheus")
                .trim()
                .to_ascii_lowercase(),
            metrics_include_node_metrics: r.bool("METRICS_INCLUDE_NODE_METRICS", true)?,
            metrics_service_name: r.s_or("METRICS_SERVICE_NAME", "VibeFlow"),
            metrics_otel_endpoint: r
                .s("METRICS_OPEN_TELEMETRY_METRIC_ENDPOINT")
                .filter(|v| !v.trim().is_empty()),
            metrics_otel_protocol: {
                let p = r
                    .s_or("METRICS_OPEN_TELEMETRY_PROTOCOL", "http")
                    .trim()
                    .to_ascii_lowercase();
                if !matches!(p.as_str(), "http" | "proto" | "grpc") {
                    return Err(ConfigError::Invalid {
                        var: "METRICS_OPEN_TELEMETRY_PROTOCOL".into(),
                        message: format!("expected http, proto or grpc, got '{p}'"),
                    });
                }
                p
            },
            metrics_otel_debug: r.bool("METRICS_OPEN_TELEMETRY_DEBUG", false)?,
            langsmith: LangSmithEnv::read(&r)?,
            storage_type: r.s_or("STORAGE_TYPE", "local"),
            disabled_nodes: csv(r.s("DISABLED_NODES")),
            gmail_api_url: r.s("GMAIL_API_URL").filter(|u| !u.trim().is_empty()),
            slack_api_url: r.s("SLACK_API_URL").filter(|u| !u.trim().is_empty()),
            graph_api_url: r
                .s("MICROSOFT_GRAPH_API_URL")
                .filter(|u| !u.trim().is_empty()),
            google_api_url: r.s("GOOGLE_API_URL").filter(|u| !u.trim().is_empty()),
            stripe_api_url: r.s("STRIPE_API_URL").filter(|u| !u.trim().is_empty()),
            brave_api_url: r.s("BRAVE_API_URL").filter(|u| !u.trim().is_empty()),
            composio_api_url: r.s("COMPOSIO_API_URL").filter(|u| !u.trim().is_empty()),
            aws_endpoint_url: r.s("AWS_ENDPOINT_URL").filter(|u| !u.trim().is_empty()),
            e2b_api_url: r.s("E2B_API_URL").filter(|u| !u.trim().is_empty()),
            e2b_sandbox_url: r.s("E2B_SANDBOX_URL").filter(|u| !u.trim().is_empty()),
            github_mcp_url: r.s("GITHUB_MCP_URL").filter(|u| !u.trim().is_empty()),
            browserless_mcp_url: r.s("BROWSERLESS_MCP_URL").filter(|u| !u.trim().is_empty()),
            pipedream_mcp_url: r.s("PIPEDREAM_MCP_URL").filter(|u| !u.trim().is_empty()),
            pipedream_api_url: r.s("PIPEDREAM_API_URL").filter(|u| !u.trim().is_empty()),
            sandbox_timeout_ms: r.num("SANDBOX_TIMEOUT", 300_000u64)?,
            max_iterations: r.num("MAX_ITERATIONS", 1000u32)?,
            max_loop_count: r.num("MAX_LOOP_COUNT", 10u32)?,
            min_schedule_interval_seconds: r.num("MIN_SCHEDULE_INTERVAL_SECONDS", 60u64)?.max(1),
            custom_mcp_protocol: r.s_or("CUSTOM_MCP_PROTOCOL", "stdio"),
            ui_dir: r.s("VIBEFLOW_UI_DIR").map(|p| expand(&p)),
            tools_project_dir: r.s("VIBEFLOW_TOOLS_DIR").map(|p| expand(&p)),
            deployment_mode,
            open_browser: r.bool("VIBEFLOW_OPEN_BROWSER", false)?,
        })
    }

    /// Puts every file of the application in one folder.
    pub fn set_data_dir(&mut self, dir: &std::path::Path) {
        self.database_path = dir.to_path_buf();
        self.secretkey_path = dir.to_path_buf();
        self.blob_storage_path = dir.join("storage");
        self.rag_work_path = dir.join("rag-work");
        self.rag_index_path = dir.join("rag-index");
        self.log_path = dir.join("logs");
    }

    pub fn bind_addr(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn local_url(&self) -> String {
        let h = if self.host == "0.0.0.0" || self.host == "::" {
            "127.0.0.1"
        } else {
            &self.host
        };
        format!("http://{h}:{}", self.port)
    }

    pub fn sqlite_file(&self) -> PathBuf {
        self.database_path.join("database.sqlite")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn defaults() {
        let c = AppConfig::from_source(&src(&[])).unwrap();
        assert_eq!(c.port, 3011);
        assert_eq!(c.host, "127.0.0.1");
        assert_eq!(c.local_url(), "http://127.0.0.1:3011");
        assert_eq!(c.deployment_mode, DeploymentMode::Local);
        assert_eq!(c.file_size_limit_bytes, 50 << 20);
        assert_eq!(c.max_loop_count, 10);
        assert_eq!(c.jwt_token_expiry_minutes, 60);
        assert!(c.database_path.ends_with(".vibeflow"));
    }

    #[test]
    fn invalid_values_name_the_variable() {
        let e = AppConfig::from_source(&src(&[("PORT", "abc")])).unwrap_err();
        assert!(e.to_string().contains("PORT"));
        let e = AppConfig::from_source(&src(&[("DATABASE_TYPE", "oracle")])).unwrap_err();
        assert!(e.to_string().contains("DATABASE_TYPE"));
        let e = AppConfig::from_source(&src(&[("MODE", "cloud")])).unwrap_err();
        assert!(e.to_string().contains("MODE"));
    }

    #[test]
    fn queue_mode() {
        let read = |v: &[(&str, &str)]| AppConfig::from_source(&src(v)).unwrap().queue;
        assert!(read(&[("REDIS_HOST", "x")]).is_none());
        let q = read(&[("MODE", "queue")]).unwrap();
        assert_eq!((q.host.as_str(), q.port), ("localhost", 6379));
        assert_eq!((q.keep_age, q.keep_count), (Some(86_400), Some(1000)));
        let set = [
            ("MODE", "QUEUE"),
            ("REMOVE_ON_COUNT", "10"),
            ("REDIS_URL", "redis://:pw-9@h"),
        ];
        let q = read(&set).unwrap();
        assert_eq!((q.keep_age, q.keep_count), (None, Some(10)));
        assert!(!format!("{q:?}").contains("pw-9"));
        let bad = [("MODE", "queue"), ("QUEUE_NAME", "a b")];
        assert!(AppConfig::from_source(&src(&bad)).is_err());
    }

    #[test]
    fn database_servers() {
        let c = AppConfig::from_source(&src(&[("DATABASE_HOST", "ignored")])).unwrap();
        assert!(c.database_server.is_none());
        let with = |more: &[(&str, &str)]| {
            let mut v = vec![("DATABASE_USER", "ada"), ("DATABASE_NAME", "flows")];
            v.extend(more);
            AppConfig::from_source(&src(&v)).map(|c| c.database_server.unwrap())
        };
        let s = with(&[("DATABASE_TYPE", "postgres"), ("DATABASE_PASSWORD", "pw-1")]).unwrap();
        assert_eq!(
            (s.postgres, s.port, s.host.as_str()),
            (true, 5432, "localhost")
        );
        assert_eq!(
            (s.password.expose(), &s.tls),
            ("pw-1", &DatabaseTls::IfOffered)
        );
        assert!(!format!("{s:?}").contains("pw-1"));
        let s = with(&[("DATABASE_TYPE", "MariaDB"), ("DATABASE_SSL", "true")]).unwrap();
        assert_eq!(
            (s.postgres, s.port, s.tls),
            (false, 3306, DatabaseTls::Public)
        );
        // The certificate is only verified on demand, as the original does.
        for (v, verify) in [("", false), ("false", false), ("true", true)] {
            let mut more = vec![
                ("DATABASE_TYPE", "mysql"),
                ("DATABASE_SSL_KEY_BASE64", "eA=="),
            ];
            if !v.is_empty() {
                more.push(("DATABASE_REJECT_UNAUTHORIZED", v));
            }
            let pem = "eA==".into();
            assert_eq!(
                with(&more).unwrap().tls,
                DatabaseTls::Authority { pem, verify }
            );
        }
        let e = AppConfig::from_source(&src(&[("DATABASE_TYPE", "postgres")])).unwrap_err();
        assert!(e.to_string().contains("DATABASE_USER"));
    }

    #[test]
    fn aliases_and_cors() {
        let c = AppConfig::from_source(&src(&[
            ("PASSWORD_RESET_TOKEN_EXPIRY_IN_MINS", "30"),
            ("CORS_ORIGINS", "*"),
            ("CORS_ALLOW_CREDENTIALS", "true"),
            ("HOST", "0.0.0.0"),
        ]))
        .unwrap();
        assert_eq!(c.password_reset_token_expiry_minutes, 30);
        assert!(!c.cors_allow_credentials);
        assert_eq!(c.deployment_mode, DeploymentMode::Server);
    }

    #[test]
    fn metrics_and_langsmith_tracing() {
        let c = AppConfig::from_source(&src(&[])).unwrap();
        assert!(!c.enable_metrics && c.langsmith.is_none());
        assert_eq!(
            (
                c.metrics_provider.as_str(),
                c.metrics_otel_protocol.as_str()
            ),
            ("prometheus", "http")
        );
        let c = AppConfig::from_source(&src(&[
            ("LANGCHAIN_TRACING_V2", "true"),
            ("LANGCHAIN_API_KEY", "lsv2-key"),
            ("LANGSMITH_PROJECT", "vf"),
        ]))
        .unwrap();
        let l = c.langsmith.as_ref().unwrap();
        assert_eq!((l.api_key.expose(), l.project.as_str()), ("lsv2-key", "vf"));
        assert_eq!(l.endpoint, "https://api.smith.langchain.com");
        assert!(
            !format!("{c:?}").contains("lsv2-key"),
            "the key stays hidden"
        );
        let off = [
            ("LANGSMITH_TRACING", "false"),
            ("LANGCHAIN_TRACING_V2", "true"),
        ];
        assert!(
            AppConfig::from_source(&src(&off))
                .unwrap()
                .langsmith
                .is_none()
        );
        assert!(AppConfig::from_source(&src(&[("LANGSMITH_TRACING", "true")])).is_err());
        let bad = [("METRICS_OPEN_TELEMETRY_PROTOCOL", "udp")];
        assert!(AppConfig::from_source(&src(&bad)).is_err());
    }

    #[test]
    fn secrets_are_redacted_in_debug() {
        let c = AppConfig::from_source(&src(&[("JWT_AUTH_TOKEN_SECRET", "super-secret-value")]))
            .unwrap();
        assert!(!format!("{c:?}").contains("super-secret-value"));
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1kb"), Some(1024));
        assert_eq!(parse_size("2MB"), Some(2 << 20));
        assert_eq!(parse_size("12"), Some(12));
        assert_eq!(parse_size("x"), None);
    }
}
