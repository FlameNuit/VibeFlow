//! Minimal incremental readers for provider streams (SSE `data:` lines and NDJSON).

use crate::LlmError;
use futures::StreamExt;
use tokio_util::sync::CancellationToken;

/// Reads a streamed body line by line, calling `on_line` for every complete line.
/// Stops early when `on_line` returns `false` or when cancelled.
pub async fn for_each_line(
    resp: reqwest::Response,
    cancel: &CancellationToken,
    mut on_line: impl FnMut(&str) -> Result<bool, LlmError>,
) -> Result<(), LlmError> {
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            c = stream.next() => c,
        };
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|e| LlmError::Network(e.to_string()))?;
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if !on_line(line)? {
                return Ok(());
            }
        }
    }
    if !buf.is_empty() {
        let line = String::from_utf8_lossy(&buf).to_string();
        on_line(line.trim_end())?;
    }
    Ok(())
}

/// Returns the payload of an SSE `data:` line.
pub fn sse_data(line: &str) -> Option<&str> {
    line.strip_prefix("data:").map(|d| d.trim_start())
}
