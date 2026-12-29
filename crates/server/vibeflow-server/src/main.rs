//! `vibeflow` command line.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use vibeflow_config::{AppConfig, DeploymentMode};
use vibeflow_db::{Db, Query, schema, str_col};

#[derive(Parser)]
#[command(
    name = "vibeflow",
    version,
    about = "VibeFlow: visual builder of AI agents and workflows"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    start: StartArgs,
}

#[derive(clap::Args, Default)]
struct StartArgs {
    /// Port to listen on (default 3011)
    #[arg(long)]
    port: Option<u16>,
    /// Address to listen on (default 127.0.0.1; 0.0.0.0 for a web server)
    #[arg(long)]
    host: Option<String>,
    /// Folder of the database, keys, files and logs (default ~/.vibeflow)
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Open the default browser
    #[arg(long)]
    open: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Start the server (default command)
    Start(StartArgs),
    /// Do the executions sent by the servers through Redis (MODE=queue)
    Worker {
        /// Folder shared with the servers (default ~/.vibeflow)
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Jobs done at the same time in each queue (default WORKER_CONCURRENCY, or 100000)
        #[arg(long)]
        concurrency: Option<usize>,
    },
    /// Set a new password; every session of the account is closed
    ResetPassword {
        #[arg(long)]
        email: String,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    /// Copy a whole database into the empty one of the settings (DATABASE_TYPE…); the source is only
    /// read
    CopyDatabase {
        /// Folder, SQLite file or address (postgres://…, mysql://…) of the source. Without it:
        /// SOURCE_DATABASE_URL, or else the SQLite file of the data folder
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
}

fn config(args: &StartArgs) -> Result<AppConfig> {
    let mut cfg = AppConfig::from_env()?;
    if let Some(p) = args.port {
        cfg.port = p;
    }
    if let Some(h) = &args.host {
        cfg.host = h.clone();
        cfg.deployment_mode = if matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1") {
            DeploymentMode::Local
        } else {
            DeploymentMode::Server
        };
    }
    if let Some(d) = &args.data_dir {
        cfg.set_data_dir(d);
    }
    cfg.open_browser |= args.open;
    Ok(cfg)
}

fn open_browser(url: &str) {
    let r = if cfg!(windows) {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = r {
        tracing::warn!("browser not opened: {e}");
    }
}

async fn run(args: StartArgs) -> Result<()> {
    let cfg = config(&args)?;
    let _guard = vibeflow_server::init_logs(&cfg, "vibeflow", true);
    let (open, data, local) = (
        cfg.open_browser,
        cfg.database_path.clone(),
        cfg.deployment_mode == DeploymentMode::Local,
    );
    let server = vibeflow_server::start(cfg).await?;
    tracing::info!("VibeFlow {} — {}", env!("CARGO_PKG_VERSION"), server.url);
    tracing::info!("Data folder: {}", data.display());
    if !local {
        tracing::warn!(
            "Reachable from the network: agents can run commands on this machine with the rights of this process. See docs/DEPLOIEMENT_WEB.md"
        );
    }
    if open {
        open_browser(&server.url);
    }
    stop_signal().await;
    tracing::info!("Stopping");
    server.stop().await;
    Ok(())
}

async fn worker(data_dir: Option<PathBuf>, concurrency: Option<usize>) -> Result<()> {
    let mut cfg = config(&StartArgs {
        data_dir,
        ..Default::default()
    })?;
    if let (Some(q), Some(n)) = (&mut cfg.queue, concurrency) {
        q.concurrency = n.max(1);
    }
    let _guard = vibeflow_server::init_logs(&cfg, "worker", true);
    tracing::info!("VibeFlow {} worker", env!("CARGO_PKG_VERSION"));
    let stop = CancellationToken::new();
    let asked = stop.clone();
    tokio::spawn(async move {
        stop_signal().await;
        tracing::info!("Stopping: the running jobs have thirty seconds to finish");
        asked.cancel();
    });
    vibeflow_server::work(cfg, stop).await
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        let mut term =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(t) => t,
                Err(_) => return drop(tokio::signal::ctrl_c().await),
            };
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    drop(tokio::signal::ctrl_c().await);
}

/// The password is read from the standard input: it never appears in the process list.
async fn reset_password(email: &str, data_dir: Option<PathBuf>) -> Result<()> {
    let cfg = config(&StartArgs {
        data_dir,
        ..Default::default()
    })?;
    if cfg.database_server.is_none() && !cfg.sqlite_file().is_file() {
        bail!("No database in {}", cfg.database_path.display());
    }
    let db = vibeflow_api::state::open_database(&cfg).await?;
    let Some(user) = db
        .find_one(
            &schema::USER,
            &Query::new().eq("email", email.to_lowercase()),
        )
        .await?
    else {
        bail!("No account for this address")
    };
    if std::io::stdin().is_terminal() {
        eprintln!("New password (shown while you type):");
    }
    let mut password = String::new();
    std::io::stdin().read_line(&mut password)?;
    let password = password.trim_end_matches(['\r', '\n']);
    vibeflow_api::set_password(
        &db,
        str_col(&user, "id"),
        password,
        cfg.password_salt_hash_rounds,
    )
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("Password changed");
    Ok(())
}

async fn copy_database(from: Option<String>, data_dir: Option<PathBuf>) -> Result<()> {
    let cfg = config(&StartArgs {
        data_dir,
        ..Default::default()
    })?;
    let from = from
        .or_else(|| std::env::var("SOURCE_DATABASE_URL").ok())
        .filter(|f| !f.trim().is_empty());
    if from.is_none() && cfg.database_server.is_none() {
        bail!("The source and the target are the same file: set DATABASE_TYPE, or use --from");
    }
    let mut from = from.unwrap_or_else(|| cfg.sqlite_file().display().to_string());
    if std::path::Path::new(&from).is_dir() {
        let folder = PathBuf::from(&from);
        from = folder.join("database.sqlite").display().to_string();
    }
    let work = tempfile::tempdir()?;
    let source = Db::open_source(&from, work.path()).await?;
    let target = vibeflow_api::state::open_database(&cfg).await?;
    let done = source.copy_to(&target).await;
    // The temporary file can only be removed once it is closed.
    source.pool.close().await;
    let mut total = 0;
    for (table, n) in done? {
        if n > 0 {
            println!("{table}: {n}");
        }
        total += n;
    }
    println!("{total} rows copied");
    println!(
        "Keep the data folder: it still holds the encryption key and the files. Sign in again on every device."
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::ResetPassword { email, data_dir }) => reset_password(&email, data_dir).await,
        Some(Command::CopyDatabase { from, data_dir }) => copy_database(from, data_dir).await,
        Some(Command::Worker {
            data_dir,
            concurrency,
        }) => worker(data_dir, concurrency).await,
        Some(Command::Start(a)) => run(a).await,
        None => run(cli.start).await,
    }
}
