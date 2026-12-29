//! Starts VibeFlow in-process: used by the command line and by the desktop application.

mod ui;

use anyhow::{Context, Result};
use std::net::SocketAddr;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use vibeflow_api::state::{AppState, Inner};
use vibeflow_config::AppConfig;

/// A server that accepts connections.
pub struct Running {
    pub addr: SocketAddr,
    pub url: String,
    shutdown: CancellationToken,
    task: JoinHandle<std::io::Result<()>>,
    state: AppState,
}

impl Running {
    /// Waits for the end of the server.
    pub async fn wait(self) -> Result<()> {
        Ok(self.task.await??)
    }

    /// Stops the server; requests still open after five seconds are dropped.
    pub async fn stop(self) {
        self.shutdown.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.task).await;
        vibeflow_api::leave(&self.state).await;
    }

    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}

pub async fn start(cfg: AppConfig) -> Result<Running> {
    let (bind, host) = (cfg.bind_addr(), cfg.host.clone());
    // The port is taken before the database is opened: two instances never share the same files.
    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("Unable to listen on {bind}. Is VibeFlow already running? Choose another port with --port"))?;
    let addr = listener.local_addr()?;
    folders(&cfg)?;
    let state = Inner::open(cfg).await.map_err(anyhow::Error::msg)?;
    vibeflow_api::prepare_workspaces(&state).await;
    vibeflow_api::spawn_scheduler(state.clone());
    // Event streams are never compressed: their events would wait in the encoder.
    let compress = CompressionLayer::new()
        .compress_when(SizeAbove::new(1024).and(NotForContentType::new("text/event-stream")));
    let shutdown = CancellationToken::new();
    vibeflow_api::observe::start(&state, shutdown.clone());
    let app = vibeflow_api::router(state.clone(), ui::router()).layer(compress);
    let stop = shutdown.clone();
    let task = tokio::spawn(async move {
        // With the address of each client, for the rate limits.
        let app = app.into_make_service_with_connect_info::<std::net::SocketAddr>();
        axum::serve(listener, app)
            .with_graceful_shutdown(async move { stop.cancelled().await })
            .await
    });
    let shown = match host.as_str() {
        "0.0.0.0" | "::" => "127.0.0.1".to_string(),
        h if h.contains(':') => format!("[{h}]"),
        h => h.to_string(),
    };
    Ok(Running {
        addr,
        url: format!("http://{shown}:{}", addr.port()),
        shutdown,
        task,
        state,
    })
}

/// Does the jobs of the queues (`MODE=queue`) until `stop`; those that run have thirty seconds to
/// finish.
pub async fn work(cfg: AppConfig, stop: CancellationToken) -> Result<()> {
    folders(&cfg)?;
    let state = Inner::open_worker(cfg).await.map_err(anyhow::Error::msg)?;
    tracing::info!("Worker ready");
    vibeflow_api::work(&state, stop).await;
    vibeflow_api::leave(&state).await;
    Ok(())
}

fn folders(cfg: &AppConfig) -> Result<()> {
    for d in [&cfg.database_path, &cfg.blob_storage_path, &cfg.log_path] {
        std::fs::create_dir_all(d).with_context(|| format!("Unable to create {}", d.display()))?;
    }
    Ok(())
}

/// Console and daily file logs, the files under the name `file`. The returned guard writes the last lines when it is dropped.
pub fn init_logs(
    cfg: &AppConfig,
    file: &str,
    console: bool,
) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::prelude::*;
    let level = if cfg.debug {
        "debug"
    } else {
        match cfg.log_level.as_str() {
            "verbose" => "debug",
            l => l,
        }
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(format!("warn,vibeflow={level},vibeflow_api={level},vibeflow_server={level},vibeflow_engine={level},vibeflow_queue={level}")));
    // The folder must exist before the old files are counted.
    let _ = std::fs::create_dir_all(&cfg.log_path);
    let (file, guard) = match tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(file)
        .filename_suffix("log")
        .max_log_files(14)
        .build(&cfg.log_path)
    {
        Ok(f) => {
            let (w, g) = tracing_appender::non_blocking(f);
            (
                Some(
                    tracing_subscriber::fmt::layer()
                        .with_ansi(false)
                        .with_writer(w),
                ),
                Some(g),
            )
        }
        Err(e) => {
            eprintln!("log file unavailable: {e}");
            (None, None)
        }
    };
    let console = console.then(|| tracing_subscriber::fmt::layer().with_target(false));
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file)
        .with(console)
        .try_init();
    guard
}
