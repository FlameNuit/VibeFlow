//! Custom tools: a source in Rust, compiled to WebAssembly when the tool is saved.
//!
//! The compiled code is only ever produced by this server or shipped with it. What a client sends in
//! its place is ignored.

use crate::error::ApiError;
use crate::state::{AppState, MarketplaceAssets, obj};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};
use vibeflow_db::{schema, str_col};
use vibeflow_tool_runtime::{CompileError, compile, is_rust, source_key};

const OLD: &str = "This tool is written in JavaScript. Since version 2.0, the tools run in Rust only: \
                   open it in the Tools page and rewrite its code in Rust. Its former code is kept there.";

/// Compiled code given with the application, for the tools of the marketplace.
fn shipped(key: &str) -> Option<Vec<u8>> {
    MarketplaceAssets::get(&format!("tools-wasm/{key}.wasm")).map(|f| f.data.into_owned())
}

/// Compiled code kept with a tool, when it is that of its present source.
fn kept(row: &Map<String, Value>, key: &str) -> Option<Vec<u8>> {
    let text = str_col(row, "wasm").strip_prefix(key)?.strip_prefix(':')?;
    STANDARD.decode(text).ok()
}

async fn build(source: &str, key: &str) -> Result<(Vec<u8>, String), CompileError> {
    let wasm = compile(source).await?;
    let column = format!("{key}:{}", STANDARD.encode(&wasm));
    Ok((wasm, column))
}

/// Compiled code of a tool; an imported tool is compiled at its first call.
pub async fn wasm(s: &AppState, row: &Map<String, Value>) -> Result<Vec<u8>, String> {
    let source = str_col(row, "func");
    if source.trim().is_empty() {
        return Err("This tool has no code".into());
    }
    if !is_rust(source) {
        return Err(OLD.into());
    }
    let key = source_key(source);
    if let Some(w) = kept(row, &key).or_else(|| shipped(&key)) {
        return Ok(w);
    }
    let (wasm, column) = build(source, &key).await.map_err(|e| e.to_string())?;
    let id = str_col(row, "id");
    let saved = s.db.update(&schema::TOOL, id, obj([("wasm", json!(column))]));
    if let Err(e) = saved.await {
        tracing::warn!("Compiled tool {id} not kept: {e}");
    }
    Ok(wasm)
}

/// Checks and compiles the code of a tool about to be saved. `before` is the tool already stored.
pub async fn prepare(
    row: &mut Map<String, Value>,
    before: Option<&Map<String, Value>>,
) -> Result<(), ApiError> {
    row.remove("wasm");
    row.remove("language");
    let Some(source) = row.get("func").and_then(Value::as_str) else {
        return Ok(());
    };
    let same = before.is_some_and(|b| str_col(b, "func") == source);
    if source.trim().is_empty() || (same && !is_rust(source)) {
        return Ok(());
    }
    if !is_rust(source) {
        return Err(ApiError::bad_request(
            "The code of a tool is written in Rust, with a function `pub fn run(input: &Input)`",
        ));
    }
    let key = source_key(source);
    if shipped(&key).is_some() || before.is_some_and(|b| kept(b, &key).is_some()) {
        return Ok(());
    }
    let (_, column) = build(source, &key)
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    row.insert("wasm".into(), json!(column));
    Ok(())
}

/// A tool as the clients see it.
pub fn out(mut row: Map<String, Value>) -> Value {
    row.remove("wasm");
    let source = str_col(&row, "func");
    let old = !source.trim().is_empty() && !is_rust(source);
    row.insert("language".into(), json!(if old { "javascript" } else { "rust" }));
    Value::Object(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_of_the_marketplace_is_shipped_compiled() {
        let mut n = 0;
        for p in MarketplaceAssets::iter().filter(|p| p.starts_with("tools/")) {
            let v: Value = serde_json::from_slice(&MarketplaceAssets::get(&p).unwrap().data).unwrap();
            let source = v["func"].as_str().unwrap();
            assert!(is_rust(source), "{p}");
            let wasm = shipped(&source_key(source));
            assert!(
                wasm.is_some_and(|w| w.starts_with(b"\0asm")),
                "{p}: run `cargo run -p vibeflow-tool-runtime --example prebuild`"
            );
            n += 1;
        }
        assert!(n >= 13);
    }
}
