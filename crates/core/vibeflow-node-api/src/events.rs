//! Streaming events (`STREAMING_SSE_EVENEMENTS.md` §2-§3).
//!
//! Wire format of one event: `message:\ndata:{"event":"token","data":"…"}\n\n`. The payload is
//! kept generic (`event`, `data`, extra sibling fields such as `duration` for `thinking`) so that
//! the JSON is byte-compatible with existing clients.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamEvent {
    pub event: String,
    pub data: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl StreamEvent {
    pub fn new(event: &str, data: Value) -> Self {
        Self {
            event: event.into(),
            data,
            extra: Map::new(),
        }
    }
    pub fn token(t: &str) -> Self {
        Self::new("token", Value::String(t.into()))
    }
    pub fn thinking(t: &str, duration: Option<u64>) -> Self {
        let mut e = Self::new("thinking", Value::String(t.into()));
        if let Some(d) = duration {
            e.extra.insert("duration".into(), Value::from(d));
        }
        e
    }
    pub fn error(msg: &str) -> Self {
        Self::new("error", Value::String(rewrite_provider_error(msg)))
    }
    pub fn end() -> Self {
        Self::new("end", Value::String("[DONE]".into()))
    }
    pub fn abort() -> Self {
        Self::new("abort", Value::String("[DONE]".into()))
    }
    /// `agentFlowEvent`: global status `INPROGRESS | FINISHED | ERROR | STOPPED`.
    pub fn agent_flow_event(status: &str) -> Self {
        Self::new("agentFlowEvent", Value::String(status.into()))
    }
    pub fn next_agent_flow(node_id: &str, node_label: &str, status: &str) -> Self {
        Self::new(
            "nextAgentFlow",
            json!({"nodeId": node_id, "nodeLabel": node_label, "status": status}),
        )
    }
    pub fn agent_flow_executed_data(data: Value) -> Self {
        Self::new("agentFlowExecutedData", data)
    }
    pub fn used_tools(tools: Value) -> Self {
        Self::new("usedTools", tools)
    }
    pub fn called_tools(tools: Value) -> Self {
        Self::new("calledTools", tools)
    }
    pub fn source_documents(docs: Value) -> Self {
        Self::new("sourceDocuments", docs)
    }
    pub fn artifacts(a: Value) -> Self {
        Self::new("artifacts", a)
    }
    /// `[{filePath, fileName}]`
    pub fn file_annotations(a: Value) -> Self {
        Self::new("fileAnnotations", a)
    }
    pub fn action(a: Value) -> Self {
        Self::new("action", a)
    }
    pub fn usage_metadata(u: Value) -> Self {
        Self::new("usageMetadata", u)
    }
    pub fn metadata(m: Value) -> Self {
        Self::new("metadata", m)
    }

    /// Encodes the event in the SSE wire format of the original server.
    pub fn to_sse(&self) -> String {
        format!(
            "message:\ndata:{}\n\n",
            serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
        )
    }
}

/// Rewrites the well-known provider 401 message (`GESTION_ERREURS.md` §1.2).
pub fn rewrite_provider_error(msg: &str) -> String {
    if msg.contains("401 Incorrect API key provided") {
        "401 Unauthorized – check your API key and ensure it has access to the requested model."
            .into()
    } else {
        msg.to_string()
    }
}

/// Incremental SSE parser (used by the WASM client and by tests): feed bytes, get payloads.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: String,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk and returns the complete events' `data` payloads.
    pub fn feed(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(&chunk.replace("\r\n", "\n"));
        let mut out = Vec::new();
        while let Some(pos) = self.buf.find("\n\n") {
            let block: String = self.buf.drain(..pos + 2).collect();
            let mut data = Vec::new();
            for line in block.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    data.push(d.strip_prefix(' ').unwrap_or(d).to_string());
                }
            }
            if !data.is_empty() {
                out.push(data.join("\n"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format() {
        assert_eq!(
            StreamEvent::token("Hi").to_sse(),
            "message:\ndata:{\"event\":\"token\",\"data\":\"Hi\"}\n\n"
        );
        let t = serde_json::to_string(&StreamEvent::thinking("x", Some(3))).unwrap();
        assert_eq!(t, "{\"event\":\"thinking\",\"data\":\"x\",\"duration\":3}");
    }

    #[test]
    fn parser_handles_split_chunks_and_comments() {
        let mut p = SseParser::new();
        let s = StreamEvent::token("a").to_sse() + ":heartbeat\n\n" + &StreamEvent::end().to_sse();
        let (a, b) = s.split_at(10);
        let mut got = p.feed(a);
        got.extend(p.feed(b));
        assert_eq!(got.len(), 2);
        let e: StreamEvent = serde_json::from_str(&got[1]).unwrap();
        assert_eq!(e.event, "end");
    }

    #[test]
    fn provider_error_rewrite() {
        assert!(
            StreamEvent::error("Error: 401 Incorrect API key provided: sk-xx")
                .data
                .as_str()
                .unwrap()
                .starts_with("401 Unauthorized")
        );
    }
}
