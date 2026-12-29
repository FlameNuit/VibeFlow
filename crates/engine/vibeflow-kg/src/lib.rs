//! Knowledge graph of a document store (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §8).
//!
//! The graph of a store is held in memory ([`Graph`], on `petgraph`), where the searches and the
//! traversals are made. An engine only keeps it: every engine gives the same results.

mod engines;
mod extraction;
mod graph;

pub use engines::{Connection, Engine, Storage, open};
pub use extraction::{Extraction, PROMPT_VERSION, Source, prompt, schema};
pub use graph::{Changes, Filter, Graph, Hit, Stats, Subgraph};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct KgError(pub String);

impl KgError {
    pub(crate) fn from(e: impl std::fmt::Display) -> Self {
        Self(e.to_string())
    }
}

/// Types of nodes; they become labels in the engines, so the list is closed.
pub mod kind {
    pub const DOCUMENT: &str = "Document";
    pub const SEGMENT: &str = "Segment";
    pub const CHUNK: &str = "Chunk";
    pub const SUMMARY: &str = "Summary";
    pub const ENTITY: &str = "Entity";
    pub const CONCEPT: &str = "Concept";
    pub const CATEGORY: &str = "Category";
    pub const REFERENCE: &str = "Reference";
    pub const ALL: &[&str] = &[
        DOCUMENT, SEGMENT, CHUNK, SUMMARY, ENTITY, CONCEPT, CATEGORY, REFERENCE,
    ];
}

/// Types of relations.
pub mod relation {
    pub const CONTAINS: &str = "CONTAINS";
    pub const HAS_CHUNK: &str = "HAS_CHUNK";
    pub const NEXT: &str = "NEXT";
    pub const SUMMARIZES: &str = "SUMMARIZES";
    pub const MENTIONS: &str = "MENTIONS";
    pub const RELATED_TO: &str = "RELATED_TO";
    pub const IN_CATEGORY: &str = "IN_CATEGORY";
    pub const REFERENCES: &str = "REFERENCES";
    pub const ALL: &[&str] = &[
        CONTAINS,
        HAS_CHUNK,
        NEXT,
        SUMMARIZES,
        MENTIONS,
        RELATED_TO,
        IN_CATEGORY,
        REFERENCES,
    ];
}

pub const ENTITY_TYPES: &[&str] = &[
    "Person",
    "Organization",
    "Location",
    "Product",
    "Technology",
    "Event",
    "Date",
    "Metric",
    "Other",
];

/// Where a node, a relation or a search result comes from (§12).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provenance {
    /// Identifier of the source (file, page, text).
    pub document_id: String,
    pub document_version: u32,
    /// Identifier of the loader.
    pub source_id: String,
    pub segment_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_relation_id: Option<String>,
    /// `semantic`, `keyword`, `graph` or `fused`, on the search results.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retrieval_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    pub timestamp: String,
}

impl Provenance {
    fn same(&self, o: &Self) -> bool {
        self.document_id == o.document_id
            && self.document_version == o.document_version
            && self.segment_id == o.segment_id
            && self.chunk_id == o.chunk_id
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub props: Map<String, Value>,
    pub provenance: Vec<Provenance>,
    pub confidence: f32,
    /// Model and version of the instructions; empty for the structure.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extractor: String,
    /// Vector of the name, when the semantic merge is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedding: Option<Vec<f32>>,
    pub created_at: String,
    pub updated_at: String,
}

impl Node {
    pub fn new(id: String, kind: &str, name: impl Into<String>, from: Provenance) -> Self {
        Self {
            id,
            kind: kind.into(),
            name: name.into(),
            confidence: 1.0,
            provenance: vec![from],
            ..Default::default()
        }
    }
    /// Type of an entity.
    pub fn entity_type(&self) -> &str {
        self.props
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Relation {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    /// Free text of a `RELATED_TO`: `works_for`, `part_of`…
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub provenance: Vec<Provenance>,
    pub confidence: f32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extractor: String,
    pub created_at: String,
    pub updated_at: String,
}

impl Relation {
    pub fn new(from: &str, kind: &str, label: &str, to: &str, source: Provenance) -> Self {
        Self {
            id: format!("rel:{}", short_hash(&[from, kind, label, to])),
            from: from.into(),
            to: to.into(),
            kind: kind.into(),
            label: label.into(),
            confidence: 1.0,
            provenance: vec![source],
            ..Default::default()
        }
    }
}

/// 16 hexadecimal characters that only depend on the texts.
pub fn short_hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    hex::encode(&h.finalize()[..8])
}

/// Lower case, no accent, single spaces: « Société  Générale » = « societe generale ».
pub fn normalize(name: &str) -> String {
    let flat: String = name
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    // A name made of signs only (« C++ » keeps its c) must not become empty.
    if words.is_empty() {
        name.trim().to_lowercase()
    } else {
        words
    }
}

pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests;
