//! The graph in memory: upsert without duplicate, provenance, search, traversal, statistics.

use crate::{Node, Provenance, Relation, kind, normalize, now};
use petgraph::Direction;
use petgraph::stable_graph::{EdgeIndex, NodeIndex, StableDiGraph};
use petgraph::visit::EdgeRef;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// What an engine must write: identifiers changed or removed since the last write.
#[derive(Debug, Default, Clone)]
pub struct Changes {
    pub nodes: BTreeSet<String>,
    pub relations: BTreeSet<String>,
    pub removed_nodes: BTreeSet<String>,
    pub removed_relations: BTreeSet<String>,
}

impl Changes {
    pub fn len(&self) -> usize {
        self.nodes.len()
            + self.relations.len()
            + self.removed_nodes.len()
            + self.removed_relations.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Empty = every type.
    pub kinds: Vec<String>,
    pub relations: Vec<String>,
    pub min_confidence: f32,
    /// Loader.
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Subgraph {
    pub nodes: Vec<Node>,
    pub relations: Vec<Relation>,
    /// Nodes that match the filter.
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub id: String,
    pub score: f32,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub nodes: usize,
    pub relations: usize,
    pub nodes_by_type: BTreeMap<String, usize>,
    pub relations_by_type: BTreeMap<String, usize>,
    pub average_degree: f64,
    pub components: usize,
}

#[derive(Default)]
pub struct Graph {
    g: StableDiGraph<Node, Relation>,
    nodes: HashMap<String, NodeIndex>,
    relations: HashMap<String, EdgeIndex>,
    /// `(kind + type, normalized name or alias)` → node.
    names: HashMap<(String, String), String>,
    changes: Changes,
}

fn group(n: &Node) -> String {
    format!("{}/{}", n.kind, n.entity_type())
}

fn merge_provenance(into: &mut Vec<Provenance>, from: Vec<Provenance>) {
    for p in from {
        if !into.iter().any(|x| x.same(&p)) {
            into.push(p);
        }
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut x, mut y) = (0.0, 0.0, 0.0);
    for (p, q) in a.iter().zip(b) {
        dot += p * q;
        x += p * p;
        y += q * q;
    }
    if x == 0.0 || y == 0.0 {
        0.0
    } else {
        dot / (x.sqrt() * y.sqrt())
    }
}

/// `words` of `text` follow each other: « rust » is in « le rust », not in « trust ».
fn holds_words(text: &str, words: &str) -> bool {
    !words.is_empty() && format!(" {text} ").contains(&format!(" {words} "))
}

impl Graph {
    /// Graph read from an engine.
    pub fn load(nodes: Vec<Node>, relations: Vec<Relation>) -> Self {
        let mut s = Self::default();
        for n in nodes {
            s.insert_node(n);
        }
        for r in relations {
            s.insert_relation(r);
        }
        s
    }

    /// Changes to write; they are forgotten once written ([`Graph::written`]).
    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    pub fn written(&mut self) {
        self.changes = Changes::default();
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id).map(|i| &self.g[*i])
    }

    pub fn relation(&self, id: &str) -> Option<&Relation> {
        self.relations.get(id).map(|i| &self.g[*i])
    }

    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.g.node_weights()
    }

    fn insert_node(&mut self, n: Node) {
        let group = group(&n);
        for name in std::iter::once(&n.name).chain(&n.aliases) {
            self.names
                .entry((group.clone(), normalize(name)))
                .or_insert_with(|| n.id.clone());
        }
        let id = n.id.clone();
        let i = self.g.add_node(n);
        self.nodes.insert(id, i);
    }

    fn insert_relation(&mut self, r: Relation) -> bool {
        let (Some(a), Some(b)) = (self.nodes.get(&r.from), self.nodes.get(&r.to)) else {
            return false;
        };
        let id = r.id.clone();
        let i = self.g.add_edge(*a, *b, r);
        self.relations.insert(id, i);
        true
    }

    /// Adds the node, or completes the one with the same identifier.
    pub fn upsert_node(&mut self, mut n: Node) {
        let at = now();
        for p in &mut n.provenance {
            if p.timestamp.is_empty() {
                p.timestamp = at.clone();
            }
        }
        n.updated_at = at.clone();
        self.changes.removed_nodes.remove(&n.id);
        self.changes.nodes.insert(n.id.clone());
        let Some(i) = self.nodes.get(&n.id).copied() else {
            n.created_at = at;
            return self.insert_node(n);
        };
        let group = group(&n);
        for name in std::iter::once(&n.name).chain(&n.aliases) {
            self.names
                .entry((group.clone(), normalize(name)))
                .or_insert_with(|| n.id.clone());
        }
        let old = &mut self.g[i];
        let known: HashSet<String> = std::iter::once(&old.name)
            .chain(&old.aliases)
            .map(|a| normalize(a))
            .collect();
        if n.extractor.is_empty() {
            // The structure follows the source.
            old.name = n.name;
        } else {
            let mut seen = known;
            for a in std::iter::once(n.name).chain(n.aliases) {
                if seen.insert(normalize(&a)) {
                    old.aliases.push(a);
                }
            }
        }
        if n.description.len() > old.description.len() {
            old.description = n.description;
        }
        old.props.extend(n.props);
        old.confidence = old.confidence.max(n.confidence);
        if n.embedding.is_some() {
            old.embedding = n.embedding;
        }
        if !n.extractor.is_empty() {
            old.extractor = n.extractor;
        }
        old.updated_at = n.updated_at;
        merge_provenance(&mut old.provenance, n.provenance);
    }

    /// False when one of its ends does not exist.
    pub fn upsert_relation(&mut self, mut r: Relation) -> bool {
        let at = now();
        for p in &mut r.provenance {
            if p.timestamp.is_empty() {
                p.timestamp = at.clone();
            }
        }
        r.updated_at = at.clone();
        let id = r.id.clone();
        if let Some(i) = self.relations.get(&id) {
            let old = &mut self.g[*i];
            old.confidence = old.confidence.max(r.confidence);
            old.updated_at = r.updated_at;
            if !r.extractor.is_empty() {
                old.extractor = r.extractor;
            }
            merge_provenance(&mut old.provenance, r.provenance);
        } else {
            r.created_at = at;
            if !self.insert_relation(r) {
                return false;
            }
        }
        self.changes.removed_relations.remove(&id);
        self.changes.relations.insert(id);
        true
    }

    fn remove_relation(&mut self, i: EdgeIndex) {
        if let Some(r) = self.g.remove_edge(i) {
            self.relations.remove(&r.id);
            self.changes.relations.remove(&r.id);
            self.changes.removed_relations.insert(r.id);
        }
    }

    fn remove_node(&mut self, i: NodeIndex) {
        let edges: Vec<EdgeIndex> = self
            .g
            .edges_directed(i, Direction::Incoming)
            .chain(self.g.edges_directed(i, Direction::Outgoing))
            .map(|e| e.id())
            .collect();
        for e in edges {
            self.remove_relation(e);
        }
        if let Some(n) = self.g.remove_node(i) {
            self.nodes.remove(&n.id);
            self.names.retain(|_, v| *v != n.id);
            self.changes.nodes.remove(&n.id);
            self.changes.removed_nodes.insert(n.id);
        }
    }

    /// Removes the contribution of the chosen origins: what came only from them disappears, the
    /// rest only loses them. Returns the number of nodes and relations removed.
    pub fn forget(&mut self, gone: impl Fn(&Provenance) -> bool) -> (usize, usize) {
        let (mut edges, mut nodes) = (vec![], vec![]);
        for i in self.g.edge_indices().collect::<Vec<_>>() {
            let r = &mut self.g[i];
            let n = r.provenance.len();
            r.provenance.retain(|p| !gone(p));
            if r.provenance.is_empty() {
                edges.push(i);
            } else if r.provenance.len() < n {
                self.changes.relations.insert(r.id.clone());
            }
        }
        for i in self.g.node_indices().collect::<Vec<_>>() {
            let x = &mut self.g[i];
            let n = x.provenance.len();
            x.provenance.retain(|p| !gone(p));
            if x.provenance.is_empty() {
                nodes.push(i);
            } else if x.provenance.len() < n {
                self.changes.nodes.insert(x.id.clone());
            }
        }
        let before = self.g.edge_count();
        for e in edges {
            self.remove_relation(e);
        }
        let removed = nodes.len();
        for n in nodes {
            self.remove_node(n);
        }
        (removed, before - self.g.edge_count())
    }

    /// Node that already stands for this name: same name, then alias, then closest vector.
    pub fn resolve(
        &self,
        kind: &str,
        entity_type: &str,
        names: &[String],
        vector: Option<(&[f32], f32)>,
    ) -> Option<String> {
        let group = format!("{kind}/{entity_type}");
        if let Some(id) = names
            .iter()
            .find_map(|n| self.names.get(&(group.clone(), normalize(n))))
        {
            return Some(id.clone());
        }
        let (v, min) = vector?;
        self.g
            .node_weights()
            .filter(|n| n.kind == kind && n.entity_type() == entity_type)
            .filter_map(|n| Some((cosine(n.embedding.as_deref()?, v), n)))
            .filter(|(s, _)| *s >= min)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, n)| n.id.clone())
    }

    /// Search by name, alias or description.
    pub fn search(&self, text: &str, kinds: &[&str], limit: usize) -> Vec<Hit> {
        let q = normalize(text);
        if q.is_empty() {
            return vec![];
        }
        let words: Vec<&str> = q.split(' ').collect();
        let mut hits: Vec<Hit> = self
            .g
            .node_weights()
            .filter(|n| kinds.is_empty() || kinds.contains(&n.kind.as_str()))
            .filter_map(|n| {
                let name = normalize(&n.name);
                let score = if name == q {
                    1.0
                } else if n.aliases.iter().any(|a| normalize(a) == q) {
                    0.95
                } else if name.starts_with(&q) {
                    0.8
                } else if name.contains(&q) {
                    0.6
                } else {
                    let all = format!("{name} {}", normalize(&n.description));
                    if words.iter().all(|w| all.contains(w)) {
                        0.4
                    } else {
                        return None;
                    }
                };
                Some(Hit {
                    id: n.id.clone(),
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(limit);
        hits
    }

    /// Entities and concepts named in a question, completed with those whose vector is close.
    pub fn mentioned(&self, text: &str, vector: Option<&[f32]>, limit: usize) -> Vec<Hit> {
        let q = normalize(text);
        let mut hits: Vec<Hit> = self
            .g
            .node_weights()
            .filter(|n| n.kind == kind::ENTITY || n.kind == kind::CONCEPT)
            .filter_map(|n| {
                let named = std::iter::once(&n.name)
                    .chain(&n.aliases)
                    .any(|a| holds_words(&q, &normalize(a)));
                let score = if named {
                    1.0
                } else {
                    let s = cosine(n.embedding.as_deref()?, vector?);
                    if s < 0.6 {
                        return None;
                    }
                    s
                };
                Some(Hit {
                    id: n.id.clone(),
                    score: score * n.confidence,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(limit);
        hits
    }

    /// Chunks reached from entities by relations of meaning (`RELATED_TO`, at most `depth`), with
    /// the relations followed. Score of a chunk: confidence × 1 / (1 + distance).
    pub fn chunks_near(&self, start: &[Hit], depth: usize) -> (Vec<Hit>, Vec<Relation>) {
        let mut best: HashMap<NodeIndex, (usize, f32)> = HashMap::new();
        let mut queue = VecDeque::new();
        let mut used: BTreeMap<String, &Relation> = BTreeMap::new();
        for h in start {
            if let Some(i) = self.nodes.get(&h.id) {
                best.insert(*i, (0, h.score));
                queue.push_back(*i);
            }
        }
        while let Some(i) = queue.pop_front() {
            let (d, score) = best[&i];
            if d == depth {
                continue;
            }
            let around = self
                .g
                .edges_directed(i, Direction::Outgoing)
                .map(|e| (e.target(), e.weight()))
                .chain(
                    self.g
                        .edges_directed(i, Direction::Incoming)
                        .map(|e| (e.source(), e.weight())),
                );
            for (next, r) in around.filter(|(_, r)| r.kind == crate::relation::RELATED_TO) {
                used.insert(r.id.clone(), r);
                if let std::collections::hash_map::Entry::Vacant(v) = best.entry(next) {
                    v.insert((d + 1, score * r.confidence));
                    queue.push_back(next);
                }
            }
        }
        let mut chunks: HashMap<&str, f32> = HashMap::new();
        for (i, (d, score)) in &best {
            for e in self.g.edges_directed(*i, Direction::Incoming) {
                let c = &self.g[e.source()];
                if e.weight().kind != crate::relation::MENTIONS || c.kind != kind::CHUNK {
                    continue;
                }
                let s = score * e.weight().confidence / (1 + d) as f32;
                let old = chunks.entry(&c.id).or_default();
                *old = old.max(s);
            }
        }
        let mut hits: Vec<Hit> = chunks
            .into_iter()
            .map(|(id, score)| Hit {
                id: id.into(),
                score,
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        (hits, used.into_values().cloned().collect())
    }

    /// Neighbours of some nodes, up to `depth` relations away.
    pub fn neighbours(&self, start: &[&str], depth: usize, limit: usize) -> Subgraph {
        let mut seen: Vec<NodeIndex> = vec![];
        let mut queue: VecDeque<(NodeIndex, usize)> = start
            .iter()
            .filter_map(|id| self.nodes.get(*id))
            .map(|i| (*i, 0))
            .collect();
        let mut known: HashSet<NodeIndex> = queue.iter().map(|q| q.0).collect();
        while let Some((i, d)) = queue.pop_front() {
            if seen.len() >= limit {
                break;
            }
            seen.push(i);
            if d < depth {
                for n in self.g.neighbors_undirected(i) {
                    if known.insert(n) {
                        queue.push_back((n, d + 1));
                    }
                }
            }
        }
        let inside: HashSet<NodeIndex> = seen.iter().copied().collect();
        Subgraph {
            total: seen.len(),
            relations: self.between(&inside, &inside, &Filter::default()),
            nodes: seen.into_iter().map(|i| self.shown(i)).collect(),
        }
    }

    /// The vectors are useless on the screen.
    fn shown(&self, i: NodeIndex) -> Node {
        Node {
            embedding: None,
            ..self.g[i].clone()
        }
    }

    /// Relations inside `all` with at least one end in `page`.
    fn between(
        &self,
        all: &HashSet<NodeIndex>,
        page: &HashSet<NodeIndex>,
        f: &Filter,
    ) -> Vec<Relation> {
        let mut out: Vec<Relation> = page
            .iter()
            .flat_map(|i| {
                self.g
                    .edges_directed(*i, Direction::Outgoing)
                    .filter(|e| all.contains(&e.target()))
                    .chain(
                        self.g
                            .edges_directed(*i, Direction::Incoming)
                            // Already given by its other end.
                            .filter(|e| all.contains(&e.source()) && !page.contains(&e.source())),
                    )
            })
            .map(|e| e.weight())
            .filter(|r| keeps(&f.relations, &r.kind) && r.confidence >= f.min_confidence)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Nodes of the filter, the most connected first: `limit` of them after `offset`.
    pub fn page(&self, f: &Filter, offset: usize, limit: usize) -> Subgraph {
        let of = |p: &[Provenance]| {
            f.source
                .as_ref()
                .is_none_or(|s| p.iter().any(|p| p.source_id == *s))
        };
        let mut all: Vec<(usize, NodeIndex)> = self
            .g
            .node_indices()
            .filter(|i| {
                let n = &self.g[*i];
                keeps(&f.kinds, &n.kind) && n.confidence >= f.min_confidence && of(&n.provenance)
            })
            .map(|i| (self.g.neighbors_undirected(i).count(), i))
            .collect();
        all.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| self.g[a.1].id.cmp(&self.g[b.1].id))
        });
        let total = all.len();
        let end = (offset + limit).min(total);
        let before: HashSet<NodeIndex> = all[..end].iter().map(|x| x.1).collect();
        let page: Vec<NodeIndex> = all[offset.min(end)..end].iter().map(|x| x.1).collect();
        let inside: HashSet<NodeIndex> = page.iter().copied().collect();
        Subgraph {
            total,
            relations: self.between(&before, &inside, f),
            nodes: page.into_iter().map(|i| self.shown(i)).collect(),
        }
    }

    /// Relations of a node.
    pub fn relations_of(&self, id: &str) -> Vec<&Relation> {
        let Some(i) = self.nodes.get(id) else {
            return vec![];
        };
        self.g
            .edges_directed(*i, Direction::Outgoing)
            .chain(self.g.edges_directed(*i, Direction::Incoming))
            .map(|e| e.weight())
            .collect()
    }

    /// Statistics of the graph, or of what comes from one loader.
    pub fn stats(&self, source: Option<&str>) -> Stats {
        let of = |p: &[Provenance]| source.is_none_or(|s| p.iter().any(|p| p.source_id == s));
        let mut s = Stats::default();
        let mut inside: HashSet<NodeIndex> = HashSet::new();
        for i in self.g.node_indices().filter(|i| of(&self.g[*i].provenance)) {
            inside.insert(i);
            *s.nodes_by_type.entry(self.g[i].kind.clone()).or_default() += 1;
        }
        for r in self.g.edge_weights().filter(|r| of(&r.provenance)) {
            s.relations += 1;
            *s.relations_by_type.entry(r.kind.clone()).or_default() += 1;
        }
        s.nodes = inside.len();
        if s.nodes > 0 {
            s.average_degree = 2.0 * s.relations as f64 / s.nodes as f64;
        }
        let mut left = inside.clone();
        while let Some(first) = left.iter().next().copied() {
            left.remove(&first);
            s.components += 1;
            let mut todo = vec![first];
            while let Some(i) = todo.pop() {
                for n in self.g.neighbors_undirected(i) {
                    if left.remove(&n) {
                        todo.push(n);
                    }
                }
            }
        }
        s
    }
}

fn keeps(list: &[String], v: &str) -> bool {
    list.is_empty() || list.iter().any(|x| x == v)
}
