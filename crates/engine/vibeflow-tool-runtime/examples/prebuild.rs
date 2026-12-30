//! Compiles the tools given with the application, so that they run on a computer without Rust:
//! `cargo run -p vibeflow-tool-runtime --example prebuild`

use std::collections::HashSet;
use std::path::Path;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets");
    let out = assets.join("marketplaces/tools-wasm");
    std::fs::create_dir_all(&out)?;
    let mut kept = HashSet::new();
    for file in std::fs::read_dir(assets.join("marketplaces/tools"))? {
        let path = file?.path();
        let tool: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        let source = tool["func"].as_str().unwrap_or("");
        let name = format!("{}.wasm", vibeflow_tool_runtime::source_key(source));
        if !out.join(&name).exists() {
            let wasm = vibeflow_tool_runtime::compile(source)
                .await
                .map_err(|e| format!("{}: {e}", path.display()))?;
            std::fs::write(out.join(&name), &wasm)?;
            println!("{} -> {} KB", path.display(), wasm.len() / 1024);
        }
        kept.insert(name);
    }
    for file in std::fs::read_dir(&out)? {
        let file = file?;
        if !kept.contains(&*file.file_name().to_string_lossy()) {
            std::fs::remove_file(file.path())?;
        }
    }
    Ok(())
}
