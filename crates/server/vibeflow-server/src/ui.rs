//! Web interface: files embedded in the binary, or read from `VIBEFLOW_UI_DIR`.

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use base64::Engine;
use rust_embed::RustEmbed;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::path::{Component, Path};
use vibeflow_api::state::AppState;

/// Output of `trunk build` (see `scripts/build.ps1`).
#[derive(RustEmbed)]
#[folder = "../../../dist/ui"]
#[allow_missing = true]
struct UiAssets;

const MISSING: &str = "<!doctype html><title>VibeFlow</title><p>The web interface is not part of this build. Run <code>scripts/build.ps1</code>.</p>";

fn read(state: &AppState, path: &str) -> Option<Cow<'static, [u8]>> {
    match &state.cfg.ui_dir {
        Some(dir) => {
            let rel = Path::new(path);
            if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                return None;
            }
            std::fs::read(dir.join(rel)).ok().map(Cow::Owned)
        }
        None => UiAssets::get(path).map(|f| f.data),
    }
}

/// CSP of the page: its inline scripts are allowed by their hash, nothing else inline runs.
fn page_policy(html: &str, frame_ancestors: &str) -> String {
    let mut scripts = String::new();
    let mut rest = html;
    while let Some(i) = rest.find("<script") {
        let Some(open) = rest[i..].find('>') else {
            break;
        };
        let (tag, after) = (&rest[i..i + open], &rest[i + open + 1..]);
        let Some(end) = after.find("</script>") else {
            break;
        };
        if !tag.contains(" src=") {
            scripts.push_str(&format!(
                " 'sha256-{}'",
                base64::engine::general_purpose::STANDARD
                    .encode(Sha256::digest(&after.as_bytes()[..end]))
            ));
        }
        rest = &after[end..];
    }
    format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'{scripts}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; {frame_ancestors}"
    )
}

/// `vibeflow-ui-0f1e2d3c4b5a6978_bg.wasm`
fn hashed(path: &str) -> bool {
    path.split(['-', '_', '.', '/'])
        .any(|p| p.len() >= 12 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Files that the chat widget loads from other sites. Browsers refuse a script module without this header.
const WIDGET: [&str; 3] = ["web.js", "vibeflow-widget.js", "vibeflow-widget_bg.wasm"];

async fn serve(State(s): State<AppState>, req: Request) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = req.uri().path().trim_start_matches('/');
    if !path.is_empty()
        && path != "index.html"
        && let Some(data) = read(&s, path)
    {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        // Files without a hash in their name are checked at each visit, and sent again only when they changed.
        let digest = Sha256::digest(&data);
        let tag = format!(
            "W/\"{}\"",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&digest[..12])
        );
        let known = req.headers().get(header::IF_NONE_MATCH);
        let mut r = if known.is_some_and(|k| k.as_bytes() == tag.as_bytes()) {
            StatusCode::NOT_MODIFIED.into_response()
        } else {
            data.into_owned().into_response()
        };
        if let Ok(v) = HeaderValue::from_str(&tag) {
            r.headers_mut().insert(header::ETAG, v);
        }
        if WIDGET.contains(&path) {
            r.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
        }
        if let Ok(v) = HeaderValue::from_str(mime.as_ref()) {
            r.headers_mut().insert(header::CONTENT_TYPE, v);
        }
        // Trunk puts a hash in the names of the generated files, except those of the graph view.
        let code = [".wasm", ".js", ".css"].iter().any(|e| path.ends_with(e));
        let cache = if code && hashed(path) {
            "public, max-age=31536000, immutable"
        } else if code {
            "no-cache"
        } else {
            "public, max-age=3600"
        };
        r.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        return r;
    }
    // A missing file is an error; any other address is a page of the application.
    if path.rsplit('/').next().is_some_and(|f| {
        [".js", ".wasm", ".css", ".map", ".svg", ".png", ".ico"]
            .iter()
            .any(|e| f.ends_with(e))
    }) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let html = read(&s, "index.html")
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .unwrap_or_else(|| MISSING.to_string());
    let policy = page_policy(&html, &vibeflow_api::frame_ancestors(&s.cfg));
    let mut r = Html(html).into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(v) = HeaderValue::from_str(&policy) {
        r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
    }
    r
}

pub fn router() -> Router<AppState> {
    Router::new().fallback(serve)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_names_with_a_hash_are_kept_for_ever() {
        for p in [
            "vibeflow-ui-0f1e2d3c4b5a6978_bg.wasm",
            "style-0f1e2d3c4b5a6978.css",
        ] {
            assert!(hashed(p), "{p}");
        }
        for p in ["vibeflow-graph-view.js", "vibeflow-graph-view_bg.wasm"] {
            assert!(!hashed(p), "{p}");
        }
    }

    #[test]
    fn inline_scripts_are_hashed() {
        let p = page_policy(
            "<script type=\"module\">alert(1)</script><script src=\"/a.js\"></script>",
            "frame-ancestors 'self'",
        );
        let expected =
            base64::engine::general_purpose::STANDARD.encode(Sha256::digest(b"alert(1)"));
        assert!(
            p.contains(&format!(
                "script-src 'self' 'wasm-unsafe-eval' 'sha256-{expected}';"
            )),
            "{p}"
        );
    }
}
