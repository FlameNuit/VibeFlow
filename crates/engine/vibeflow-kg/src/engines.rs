//! Engines that keep the graphs (§8.1).

use crate::{Changes, Graph, KgError, Node, Relation, kind, relation};
use async_trait::async_trait;
use grafeo::{GrafeoDB, Value as GValue};
use neo4rs::{BoltType, query};
use redb::{Database, ReadableTable, TableDefinition};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

type Result<T> = std::result::Result<T, KgError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Neo4j,
    Ladybug,
    Grafeo,
    Redb,
}

impl Engine {
    pub const ALL: [Engine; 4] = [Self::Neo4j, Self::Ladybug, Self::Grafeo, Self::Redb];

    pub fn id(self) -> &'static str {
        match self {
            Self::Neo4j => "neo4j",
            Self::Ladybug => "ladybug",
            Self::Grafeo => "grafeo",
            Self::Redb => "redb",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Neo4j => "Neo4j",
            Self::Ladybug => "PetGraph + Kuzu (LadybugDB)",
            Self::Grafeo => "Grafeo",
            Self::Redb => "Petgraph + redb",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.id() == id)
    }
}

/// Neo4j server (credential `neo4jApi`).
#[derive(Clone, Default)]
pub struct Connection {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// Keeps one graph.
#[async_trait]
pub trait Storage: Send + Sync {
    /// Whether the engine answers now.
    async fn health(&self) -> Result<()> {
        Ok(())
    }
    async fn load(&self) -> Result<(Vec<Node>, Vec<Relation>)>;
    /// Writes the changes of the graph, all or nothing.
    async fn write(&self, g: &Graph, c: &Changes) -> Result<()>;
    /// Deletes the graph from a server; the files are removed by their owner.
    async fn clear(&self) -> Result<()> {
        Ok(())
    }
}

/// Opens the graph of a store. `dir` receives the files of the embedded engines.
pub async fn open(
    engine: Engine,
    store: &str,
    dir: &Path,
    server: Option<&Connection>,
) -> Result<Box<dyn Storage>> {
    if !matches!(engine, Engine::Neo4j) {
        std::fs::create_dir_all(dir).map_err(KgError::from)?;
    }
    Ok(match engine {
        Engine::Redb => Box::new(Redb::open(dir.join("graph.redb")).await?),
        Engine::Grafeo => Box::new(Grafeo::open(dir.join("graph.grafeo")).await?),
        Engine::Neo4j => {
            let c = server
                .filter(|c| !c.url.is_empty())
                .ok_or_else(|| KgError("choose a Neo4j credential".into()))?;
            Box::new(Neo4j::open(store, c).await?)
        }
        Engine::Ladybug => {
            return Err(KgError(
                "this build does not contain the LadybugDB library".into(),
            ));
        }
    })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(KgError::from)?
}

/// Rows to write, as JSON texts: `(id, kind, name, json)`.
struct Batch {
    nodes: Vec<(String, String, String, String)>,
    /// `(id, kind, from, to, json)`
    relations: Vec<(String, String, String, String, String)>,
    removed_nodes: Vec<String>,
    removed_relations: Vec<String>,
}

impl Batch {
    fn new(g: &Graph, c: &Changes) -> Result<Self> {
        let mut b = Self {
            nodes: vec![],
            relations: vec![],
            removed_nodes: c.removed_nodes.iter().cloned().collect(),
            removed_relations: c.removed_relations.iter().cloned().collect(),
        };
        for n in c.nodes.iter().filter_map(|id| g.node(id)) {
            let json = serde_json::to_string(n).map_err(KgError::from)?;
            b.nodes
                .push((n.id.clone(), n.kind.clone(), n.name.clone(), json));
        }
        for r in c.relations.iter().filter_map(|id| g.relation(id)) {
            let json = serde_json::to_string(r).map_err(KgError::from)?;
            b.relations.push((
                r.id.clone(),
                r.kind.clone(),
                r.from.clone(),
                r.to.clone(),
                json,
            ));
        }
        Ok(b)
    }
}

// ------------------------------------------------------------------ redb

const NODES: TableDefinition<&str, &str> = TableDefinition::new("nodes");
const RELATIONS: TableDefinition<&str, &str> = TableDefinition::new("relations");

struct Redb(Arc<Database>);

impl Redb {
    async fn open(file: PathBuf) -> Result<Self> {
        blocking(move || {
            let db = Database::create(file).map_err(KgError::from)?;
            let t = db.begin_write().map_err(KgError::from)?;
            t.open_table(NODES).map_err(KgError::from)?;
            t.open_table(RELATIONS).map_err(KgError::from)?;
            t.commit().map_err(KgError::from)?;
            Ok(Self(Arc::new(db)))
        })
        .await
    }
}

#[async_trait]
impl Storage for Redb {
    async fn load(&self) -> Result<(Vec<Node>, Vec<Relation>)> {
        fn all<T: serde::de::DeserializeOwned>(
            t: &redb::ReadTransaction,
            d: TableDefinition<&str, &str>,
        ) -> Result<Vec<T>> {
            t.open_table(d)
                .map_err(KgError::from)?
                .iter()
                .map_err(KgError::from)?
                .map(|r| {
                    let (_, v) = r.map_err(KgError::from)?;
                    serde_json::from_str(v.value()).map_err(KgError::from)
                })
                .collect()
        }
        let db = self.0.clone();
        blocking(move || {
            let t = db.begin_read().map_err(KgError::from)?;
            Ok((all(&t, NODES)?, all(&t, RELATIONS)?))
        })
        .await
    }

    async fn write(&self, g: &Graph, c: &Changes) -> Result<()> {
        let (db, b) = (self.0.clone(), Batch::new(g, c)?);
        blocking(move || {
            let t = db.begin_write().map_err(KgError::from)?;
            {
                let mut nodes = t.open_table(NODES).map_err(KgError::from)?;
                let mut relations = t.open_table(RELATIONS).map_err(KgError::from)?;
                for id in &b.removed_relations {
                    relations.remove(id.as_str()).map_err(KgError::from)?;
                }
                for id in &b.removed_nodes {
                    nodes.remove(id.as_str()).map_err(KgError::from)?;
                }
                for (id, _, _, json) in &b.nodes {
                    nodes
                        .insert(id.as_str(), json.as_str())
                        .map_err(KgError::from)?;
                }
                for (id, _, _, _, json) in &b.relations {
                    relations
                        .insert(id.as_str(), json.as_str())
                        .map_err(KgError::from)?;
                }
            }
            t.commit().map_err(KgError::from)
        })
        .await
    }
}

// ------------------------------------------------------------------ Grafeo

struct Grafeo(Arc<GrafeoDB>);

impl Grafeo {
    async fn open(path: PathBuf) -> Result<Self> {
        blocking(move || {
            let db = GrafeoDB::open(path).map_err(KgError::from)?;
            db.create_property_index("id");
            Ok(Self(Arc::new(db)))
        })
        .await
    }
}

fn json_of<T: serde::de::DeserializeOwned>(v: Option<&GValue>) -> Result<T> {
    let t = match v {
        Some(GValue::String(t)) => t.to_string(),
        _ => return Err(KgError("damaged graph".into())),
    };
    serde_json::from_str(&t).map_err(KgError::from)
}

#[async_trait]
impl Storage for Grafeo {
    async fn load(&self) -> Result<(Vec<Node>, Vec<Relation>)> {
        let db = self.0.clone();
        blocking(move || {
            let nodes = db
                .iter_nodes()
                .map(|n| json_of(n.get_property("json")))
                .collect::<Result<_>>()?;
            let relations = db
                .iter_edges()
                .map(|e| json_of(e.get_property("json")))
                .collect::<Result<_>>()?;
            Ok((nodes, relations))
        })
        .await
    }

    async fn write(&self, g: &Graph, c: &Changes) -> Result<()> {
        let (db, b) = (self.0.clone(), Batch::new(g, c)?);
        blocking(move || {
            let find = |id: &str| {
                db.find_nodes_by_property("id", &GValue::from(id))
                    .into_iter()
                    .next()
            };
            // The relations have no index in this engine.
            let touched: std::collections::HashSet<&str> = b
                .removed_relations
                .iter()
                .map(String::as_str)
                .chain(b.relations.iter().map(|r| r.0.as_str()))
                .collect();
            let mut edges = HashMap::new();
            if !touched.is_empty() {
                for e in db.iter_edges() {
                    if let Some(GValue::String(id)) = e.get_property("id")
                        && touched.contains(id.as_str())
                    {
                        edges.insert(id.to_string(), e.id);
                    }
                }
            }
            for id in &b.removed_relations {
                if let Some(e) = edges.get(id) {
                    db.delete_edge(*e);
                }
            }
            for id in &b.removed_nodes {
                if let Some(n) = find(id) {
                    db.delete_node(n);
                }
            }
            for (id, kind, name, json) in &b.nodes {
                match find(id) {
                    Some(n) => {
                        db.set_node_property(n, "name", GValue::from(name.as_str()));
                        db.set_node_property(n, "json", GValue::from(json.as_str()));
                    }
                    None => {
                        let props = [("id", id), ("name", name), ("json", json)]
                            .map(|(k, v)| (k, GValue::from(v.as_str())));
                        db.create_node_with_props(&[kind.as_str()], props);
                    }
                }
            }
            for (id, kind, from, to, json) in &b.relations {
                if let Some(e) = edges.get(id) {
                    db.set_edge_property(*e, "json", GValue::from(json.as_str()));
                } else if let (Some(a), Some(z)) = (find(from), find(to)) {
                    let props =
                        [("id", id), ("json", json)].map(|(k, v)| (k, GValue::from(v.as_str())));
                    db.create_edge_with_props(a, z, kind, props);
                }
            }
            db.wal_checkpoint().map_err(KgError::from)
        })
        .await
    }
}

// ------------------------------------------------------------------ Neo4j

/// Every node carries `graph`: several stores share one database.
struct Neo4j {
    server: neo4rs::Graph,
    graph: String,
}

const WAIT: Duration = Duration::from_secs(10);
const ROWS: usize = 500;

async fn in_time<T>(f: impl Future<Output = std::result::Result<T, neo4rs::Error>>) -> Result<T> {
    tokio::time::timeout(WAIT, f)
        .await
        .map_err(|_| KgError("the server does not answer".into()))?
        .map_err(KgError::from)
}

fn row<const N: usize>(fields: [(&str, &String); N]) -> BoltType {
    let m: HashMap<String, BoltType> = fields
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.as_str().into()))
        .collect();
    m.into()
}

impl Neo4j {
    async fn open(store: &str, c: &Connection) -> Result<Self> {
        let server = in_time(neo4rs::Graph::new(&c.url, &c.user, &c.password)).await?;
        let s = Self {
            server,
            graph: store.into(),
        };
        s.health().await?;
        in_time(s.server.run(query(
            "CREATE INDEX vibeflow_id IF NOT EXISTS FOR (n:VibeFlow) ON (n.id)",
        )))
        .await?;
        Ok(s)
    }
}

#[async_trait]
impl Storage for Neo4j {
    async fn health(&self) -> Result<()> {
        in_time(self.server.run(query("RETURN 1"))).await
    }

    async fn load(&self) -> Result<(Vec<Node>, Vec<Relation>)> {
        async fn all<T: serde::de::DeserializeOwned>(s: &Neo4j, text: &str) -> Result<Vec<T>> {
            let q = query(text).param("graph", s.graph.as_str());
            let mut rows = in_time(s.server.execute(q)).await?;
            let mut out = vec![];
            while let Some(r) = in_time(rows.next()).await? {
                let json: String = r.get("json").map_err(KgError::from)?;
                out.push(serde_json::from_str(&json).map_err(KgError::from)?);
            }
            Ok(out)
        }
        Ok((
            all(
                self,
                "MATCH (n:VibeFlow {graph: $graph}) RETURN n.json AS json",
            )
            .await?,
            all(
                self,
                "MATCH (:VibeFlow {graph: $graph})-[r]->(:VibeFlow {graph: $graph}) RETURN r.json AS json",
            )
            .await?,
        ))
    }

    async fn write(&self, g: &Graph, c: &Changes) -> Result<()> {
        let b = Batch::new(g, c)?;
        let mut t = in_time(self.server.start_txn()).await?;
        let graph = self.graph.as_str();
        for ids in b.removed_relations.chunks(ROWS) {
            let q = query(
                "UNWIND $ids AS id MATCH (:VibeFlow {graph: $graph})-[r {id: id}]->() DELETE r",
            );
            in_time(t.run(q.param("ids", ids.to_vec()).param("graph", graph))).await?;
        }
        for ids in b.removed_nodes.chunks(ROWS) {
            let q = query(
                "UNWIND $ids AS id MATCH (n:VibeFlow {id: id, graph: $graph}) DETACH DELETE n",
            );
            in_time(t.run(q.param("ids", ids.to_vec()).param("graph", graph))).await?;
        }
        // A label cannot be a parameter: the types come from a closed list.
        for k in kind::ALL {
            let rows: Vec<BoltType> = b
                .nodes
                .iter()
                .filter(|n| n.1 == *k)
                .map(|(id, _, name, json)| row([("id", id), ("name", name), ("json", json)]))
                .collect();
            for rows in rows.chunks(ROWS) {
                let q = query(&format!(
                    "UNWIND $rows AS r MERGE (n:VibeFlow {{id: r.id, graph: $graph}}) SET n:{k}, n.name = r.name, n.json = r.json"
                ));
                in_time(t.run(q.param("rows", rows.to_vec()).param("graph", graph))).await?;
            }
        }
        for k in relation::ALL {
            let rows: Vec<BoltType> = b
                .relations
                .iter()
                .filter(|r| r.1 == *k)
                .map(|(id, _, from, to, json)| {
                    row([("id", id), ("from", from), ("to", to), ("json", json)])
                })
                .collect();
            for rows in rows.chunks(ROWS) {
                let q = query(&format!(
                    "UNWIND $rows AS r MATCH (a:VibeFlow {{id: r.from, graph: $graph}}), (b:VibeFlow {{id: r.to, graph: $graph}}) MERGE (a)-[x:{k} {{id: r.id}}]->(b) SET x.json = r.json"
                ));
                in_time(t.run(q.param("rows", rows.to_vec()).param("graph", graph))).await?;
            }
        }
        in_time(t.commit()).await
    }

    async fn clear(&self) -> Result<()> {
        let q = query("MATCH (n:VibeFlow {graph: $graph}) DETACH DELETE n");
        in_time(self.server.run(q.param("graph", self.graph.as_str()))).await
    }
}
