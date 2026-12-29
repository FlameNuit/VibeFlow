//! Desktop application: the VibeFlow server and a window on its interface, in one process.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use vibeflow_config::{AppConfig, DeploymentMode};
use vibeflow_server::Running;

const WINDOW: &str = "main";

/// Server stopped when the application quits.
struct Server(Mutex<Option<Running>>);

/// `--data-dir <folder>`, then `data` beside the program when it exists (portable version), then
/// the data folder of the user.
fn data_dir(app: &AppHandle) -> Result<PathBuf> {
    let args: Vec<_> = std::env::args_os().collect();
    if let Some(i) = args.iter().position(|a| a == "--data-dir") {
        return Ok(args
            .get(i + 1)
            .map(PathBuf::from)
            .context("--data-dir needs a folder")?);
    }
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("data")))
        .filter(|d| d.is_dir())
    {
        return Ok(d);
    }
    Ok(app.path().data_dir()?.join(if cfg!(target_os = "linux") {
        "vibeflow"
    } else {
        "VibeFlow"
    }))
}

fn start(dir: &Path) -> Result<(Running, PathBuf)> {
    std::fs::create_dir_all(dir).with_context(|| format!("Unable to create {}", dir.display()))?;
    let mut cfg = AppConfig::from_env()?;
    cfg.set_data_dir(dir);
    // The window is the only client: the server never listens on the network.
    cfg.host = "127.0.0.1".into();
    cfg.deployment_mode = DeploymentMode::Local;
    cfg.open_browser = false;
    let logs = cfg.log_path.clone();
    if let Some(guard) = vibeflow_server::init_logs(&cfg, "vibeflow", cfg!(debug_assertions)) {
        // Kept until the end of the process.
        std::mem::forget(guard);
    }
    // The same port is used each time when it is free: the browser storage (theme, drafts)
    // belongs to the address.
    let file = dir.join("desktop-port");
    let last = std::fs::read_to_string(&file)
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .filter(|p| *p >= 1024);
    let free = |p: &u16| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok();
    cfg.port = last.filter(free).unwrap_or(0);
    let server = tauri::async_runtime::block_on(vibeflow_server::start(cfg))?;
    if let Err(e) = std::fs::write(&file, server.addr.port().to_string()) {
        tracing::warn!("port not saved: {e}");
    }
    Ok((server, logs))
}

/// Opens an address or a folder with the program chosen by the user.
fn open_outside(target: &str) {
    let r = if cfg!(windows) {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", target])
            .spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(target).spawn()
    } else {
        Command::new("xdg-open").arg(target).spawn()
    };
    if let Err(e) = r {
        tracing::warn!("cannot open {target}: {e}");
    }
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "mailto")
}

fn open_window(app: &AppHandle, url: Url, label: &str) -> tauri::Result<()> {
    let (origin, opened, handle) = (url.origin(), url.origin(), app.clone());
    WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title("VibeFlow")
        .inner_size(1360.0, 860.0)
        .min_inner_size(760.0, 520.0)
        // Other sites open in the browser of the user, never in the application.
        .on_navigation(move |u| {
            let inside = u.origin() == origin || matches!(u.scheme(), "about" | "blob");
            if !inside && web(u) {
                open_outside(u.as_str());
            }
            inside
        })
        .on_new_window(move |u, _| {
            if u.origin() == opened {
                // A page of VibeFlow asked for a new tab: it gets its own window.
                let (h, label) = (
                    handle.clone(),
                    format!(
                        "page-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    ),
                );
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = open_window(&h, u, &label) {
                        tracing::warn!("window not opened: {e}");
                    }
                });
            } else if web(&u) {
                open_outside(u.as_str());
            }
            NewWindowResponse::Deny
        })
        .build()?;
    Ok(())
}

fn tray(app: &AppHandle, url: String, logs: PathBuf, data: PathBuf) -> tauri::Result<()> {
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(
        app,
        &[
            &item("show", "Open VibeFlow")?,
            &item("browser", "Open in the browser")?,
            &PredefinedMenuItem::separator(app)?,
            &item("logs", "Logs")?,
            &item("data", "Data folder")?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit")?,
        ],
    )?;
    let mut t = TrayIconBuilder::new()
        .tooltip("VibeFlow")
        .menu(&menu)
        .show_menu_on_left_click(false);
    if let Some(i) = app.default_window_icon() {
        t = t.icon(i.clone());
    }
    t.on_menu_event(move |app, e| match e.id().as_ref() {
        "show" => show(app),
        "browser" => open_outside(&url),
        "logs" => open_outside(&logs.display().to_string()),
        "data" => open_outside(&data.display().to_string()),
        "quit" => app.exit(0),
        _ => {}
    })
    .on_tray_icon_event(|t, e| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            show(t.app_handle());
        }
    })
    .build(app)?;
    Ok(())
}

fn setup(app: &AppHandle) -> Result<()> {
    let data = data_dir(app)?;
    let (server, logs) = start(&data)?;
    let url = server.url.clone();
    app.manage(Server(Mutex::new(Some(server))));
    open_window(app, Url::parse(&url)?, WINDOW)?;
    tray(app, url, logs, data)?;
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        // Must be first: a second launch shows the window of the first one.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .setup(|app| {
            if let Err(e) = setup(app.handle()) {
                tracing::error!("start failed: {e:#}");
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("VibeFlow")
                    .set_description(format!("VibeFlow cannot start.\n\n{e:#}"))
                    .show();
                std::process::exit(1);
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            // Schedules and running agents go on: the application quits from its tray icon.
            if let WindowEvent::CloseRequested { api, .. } = e
                && w.label() == WINDOW
            {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|app, e| match e {
            RunEvent::Exit => {
                if let Some(s) = app
                    .try_state::<Server>()
                    .and_then(|s| s.0.lock().ok().and_then(|mut s| s.take()))
                {
                    tauri::async_runtime::block_on(s.stop());
                }
            }
            _ => {}
        }),
        Err(e) => {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("VibeFlow")
                .set_description(format!("VibeFlow cannot start.\n\n{e}"))
                .show();
            std::process::exit(1);
        }
    }
}
