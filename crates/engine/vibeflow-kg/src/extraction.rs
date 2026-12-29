//! Entities and relations that a language model finds in a chunk (§8.4).

use crate::{Graph, Node, Provenance, Relation, kind, normalize, relation, short_hash};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Changes with the instructions: the chunks are then read again.
pub const PROMPT_VERSION: &str = "graph-1";

pub fn prompt(types: &[String]) -> String {
    format!(
        "You extract a knowledge graph from a text. Answer with one JSON object and nothing else.\n\n\
         - `entities`: the named things of the text. `name` is written as in the text, in its language; `type` is one of: {}; `aliases` holds its other names in the text; `description` is one short sentence that the text supports.\n\
         - `relations`: facts that link two entities or concepts. `source` and `target` are names of the lists `entities` or `concepts`; `label` is a short verb in snake_case (works_for, part_of, causes, located_in).\n\
         - `concepts`: the ideas that the text explains: `name` and `definition`.\n\
         - `references`: documents, laws, pages or works that the text cites: `citation` and `target` (address or title, empty when unknown).\n\
         - `confidence` is a number from 0 to 1: how clearly the text states it.\n\n\
         Use only what the text says. Leave a list empty when the text holds nothing for it.",
        types.join(", ")
    )
}

pub fn schema() -> Value {
    let text = json!({"type": "string"});
    let number = json!({"type": "number"});
    let list = |properties: Value, required: Value| json!({"type": "array", "items": {"type": "object", "properties": properties, "required": required}});
    json!({
        "type": "object",
        "properties": {
            "entities": list(json!({"name": text, "type": text, "aliases": {"type": "array", "items": text}, "description": text, "confidence": number}), json!(["name", "type", "confidence"])),
            "relations": list(json!({"source": text, "target": text, "label": text, "confidence": number}), json!(["source", "target", "label", "confidence"])),
            "concepts": list(json!({"name": text, "definition": text, "confidence": number}), json!(["name"])),
            "references": list(json!({"citation": text, "target": text}), json!(["citation"])),
        },
        "required": ["entities", "relations", "concepts", "references"],
    })
}

#[derive(Debug, Clone, PartialEq)]
struct Item {
    kind: &'static str,
    entity_type: String,
    name: String,
    aliases: Vec<String>,
    description: String,
    confidence: f32,
}

/// Checked answer of the model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extraction {
    items: Vec<Item>,
    relations: Vec<(String, String, String, f32)>,
    references: Vec<(String, String)>,
}

/// Chunk that is read.
pub struct Source<'a> {
    pub store: &'a str,
    /// Node of the chunk.
    pub chunk_node: &'a str,
    pub from: Provenance,
    pub extractor: &'a str,
    pub min_confidence: f32,
}

fn confidence(v: &Value) -> f32 {
    let n = v["confidence"]
        .as_f64()
        .or_else(|| v["confidence"].as_str().and_then(|t| t.parse().ok()));
    n.unwrap_or(1.0).clamp(0.0, 1.0) as f32
}

impl Extraction {
    /// `None` when the answer does not have the expected shape.
    pub fn parse(v: &Value, types: &[String]) -> Option<Self> {
        let lists = ["entities", "relations", "concepts", "references"];
        if !v.is_object()
            || lists.iter().all(|k| v[*k].is_null())
            || lists.iter().any(|k| !v[*k].is_null() && !v[*k].is_array())
        {
            return None;
        }
        let rows = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        let mut out = Self::default();
        for e in rows("entities") {
            let name = text(&e, "name");
            if name.is_empty() {
                continue;
            }
            let asked = text(&e, "type");
            let entity_type = types
                .iter()
                .find(|t| t.eq_ignore_ascii_case(&asked))
                .cloned()
                .unwrap_or_else(|| "Other".into());
            let aliases = e["aliases"].as_array().into_iter().flatten();
            out.items.push(Item {
                kind: kind::ENTITY,
                entity_type,
                aliases: aliases
                    .filter_map(Value::as_str)
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect(),
                name,
                description: text(&e, "description"),
                confidence: confidence(&e),
            });
        }
        for c in rows("concepts") {
            let name = text(&c, "name");
            if !name.is_empty() {
                out.items.push(Item {
                    kind: kind::CONCEPT,
                    entity_type: String::new(),
                    name,
                    aliases: vec![],
                    description: text(&c, "definition"),
                    confidence: confidence(&c),
                });
            }
        }
        for r in rows("relations") {
            let (a, b) = (text(&r, "source"), text(&r, "target"));
            let label = normalize(&text(&r, "label")).replace(' ', "_");
            if !a.is_empty() && !b.is_empty() && !label.is_empty() {
                out.relations.push((a, label, b, confidence(&r)));
            }
        }
        for r in rows("references") {
            let c = text(&r, "citation");
            if !c.is_empty() {
                out.references.push((c, text(&r, "target")));
            }
        }
        Some(out)
    }

    /// Names whose vector helps to merge the entities.
    pub fn names(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| i.kind == kind::ENTITY)
            .map(|i| i.name.clone())
            .collect()
    }

    /// Writes the extraction; returns the number of relations ignored because their confidence is
    /// too low. `vectors` holds the vectors of [`Extraction::names`], with the minimal similarity
    /// of two names of the same thing.
    pub fn apply(
        &self,
        g: &mut Graph,
        s: &Source,
        vectors: Option<(&HashMap<String, Vec<f32>>, f32)>,
    ) -> usize {
        let mut ids: HashMap<String, String> = HashMap::new();
        for i in &self.items {
            let vector = vectors.and_then(|(v, min)| Some((v.get(&i.name)?, min)));
            let mut names = vec![i.name.clone()];
            names.extend(i.aliases.clone());
            let id = g
                .resolve(
                    i.kind,
                    &i.entity_type,
                    &names,
                    vector.map(|(v, min)| (v.as_slice(), min)),
                )
                .unwrap_or_else(|| {
                    let n = normalize(&i.name);
                    match i.kind {
                        kind::ENTITY => {
                            let t = i.entity_type.to_lowercase();
                            format!("{}:ent:{t}:{}", s.store, short_hash(&[&n]))
                        }
                        _ => format!("{}:con:{}", s.store, short_hash(&[&n])),
                    }
                });
            let mut node = Node::new(id.clone(), i.kind, i.name.clone(), s.from.clone());
            node.aliases = i.aliases.clone();
            node.description = i.description.clone();
            node.confidence = i.confidence;
            node.extractor = s.extractor.into();
            node.embedding = vector.map(|(v, _)| v.clone());
            if i.kind == kind::ENTITY {
                node.props.insert("type".into(), json!(i.entity_type));
            }
            g.upsert_node(node);
            let mut r = Relation::new(s.chunk_node, relation::MENTIONS, "", &id, s.from.clone());
            r.confidence = i.confidence;
            r.extractor = s.extractor.into();
            g.upsert_relation(r);
            for n in names {
                ids.entry(normalize(&n)).or_insert_with(|| id.clone());
            }
        }
        let mut ignored = 0;
        for (a, label, b, c) in &self.relations {
            // A relation between things that the model did not list is not kept.
            let (Some(a), Some(b)) = (ids.get(&normalize(a)), ids.get(&normalize(b))) else {
                continue;
            };
            if *c < s.min_confidence {
                ignored += 1;
                continue;
            }
            if a == b {
                continue;
            }
            let mut r = Relation::new(a, relation::RELATED_TO, label, b, s.from.clone());
            r.confidence = *c;
            r.extractor = s.extractor.into();
            g.upsert_relation(r);
        }
        for (citation, target) in &self.references {
            let id = format!("{}:ref:{}", s.store, short_hash(&[&normalize(citation)]));
            let mut n = Node::new(
                id.clone(),
                kind::REFERENCE,
                citation.clone(),
                s.from.clone(),
            );
            n.extractor = s.extractor.into();
            if !target.is_empty() {
                n.props = Map::from_iter([("target".to_string(), json!(target))]);
            }
            g.upsert_node(n);
            let mut r = Relation::new(s.chunk_node, relation::REFERENCES, "", &id, s.from.clone());
            r.extractor = s.extractor.into();
            g.upsert_relation(r);
        }
        ignored
    }
}
