use std::path::{Path, PathBuf};

const NAMES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
];

/// Browser chosen by the administrator, otherwise the first one that is installed.
pub fn installed() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    for k in [
        "BROWSER_EXECUTABLE_PATH",
        "PLAYWRIGHT_EXECUTABLE_PATH",
        "PUPPETEER_EXECUTABLE_FILE_PATH",
    ] {
        if let Some(p) = var(k) {
            return Some(p.into());
        }
    }
    let mut places: Vec<PathBuf> = vec![];
    for folder in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
        if let Some(f) = var(folder) {
            places.push(Path::new(&f).join("Google/Chrome/Application/chrome.exe"));
            places.push(Path::new(&f).join("Microsoft/Edge/Application/msedge.exe"));
        }
    }
    for app in ["Google Chrome", "Chromium", "Microsoft Edge"] {
        places.push(format!("/Applications/{app}.app/Contents/MacOS/{app}").into());
    }
    if cfg!(unix) {
        let path = var("PATH").unwrap_or_default();
        for folder in std::env::split_paths(&path) {
            places.extend(NAMES.iter().map(|n| folder.join(n)));
        }
    }
    places.into_iter().find(|p| p.is_file())
}
