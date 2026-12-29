//! Couchbase 7.6.4 or later (first version that filters before it searches), by the HTTP interfaces of its Query and Search services.

use crate::http::{Http, basic};
use crate::{Database, Hit, OWNER, Point, Result, Settings, fail, hits, unit};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

pub struct Couchbase {
    connection: String,
    auth: String,
    certificate: String,
    services: OnceCell<Services>,
    bucket: String,
    scope: String,
    collection: String,
    index: String,
    text: String,
    vector: String,
    filter: Option<Value>,
}

/// Addresses of the services of a cluster.
struct Services {
    query: Http,
    search: Http,
}

/// Scheme, server and port of the service that knows the others. `couchbase://host` and
/// `couchbases://host` have no port, or the one of a protocol that is not used here.
fn cluster(connection: &str) -> Result<(&'static str, String, Option<u16>)> {
    let wrong = "The connection string must look like couchbases://host";
    let Some((scheme, rest)) = connection.split_once("://") else {
        return fail(wrong);
    };
    let first = rest.split(['?', '/', ',']).next().unwrap_or("");
    let (host, port) = match first.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()),
        None => (first, None),
    };
    if host.is_empty() {
        return fail(wrong);
    }
    let (web, port) = match (scheme, port) {
        ("couchbase", _) => ("http", None),
        ("couchbases", _) => ("https", None),
        ("http", p) => ("http", Some(p.unwrap_or(8091))),
        ("https", p) => ("https", Some(p.unwrap_or(18091))),
        _ => return fail(wrong),
    };
    Ok((web, host.into(), port))
}

/// Server behind the name of a cluster (Capella): it is announced by the DNS.
async fn announced(host: &str, tls: bool) -> Option<String> {
    use hickory_resolver::proto::rr::RData;
    let resolver = hickory_resolver::TokioResolver::builder_tokio()
        .ok()?
        .build()
        .ok()?;
    let service = if tls { "_couchbases" } else { "_couchbase" };
    let found = resolver
        .srv_lookup(format!("{service}._tcp.{host}."))
        .await
        .ok()?;
    found.answers().iter().find_map(|r| match &r.data {
        RData::SRV(s) => Some(s.target.to_string().trim_end_matches('.').to_string()),
        _ => None,
    })
}

/// Address of a service, on the first server that has it.
fn service(nodes: &Value, web: &str, host: &str, name: &str) -> Option<String> {
    let name = match web {
        "https" => format!("{name}SSL"),
        _ => name.into(),
    };
    nodes["nodesExt"].as_array()?.iter().find_map(|n| {
        let port = n["services"][&name].as_u64()?;
        let host = n["hostname"].as_str().unwrap_or(host);
        Some(format!("{web}://{host}:{port}"))
    })
}

impl Couchbase {
    pub fn new(c: &Settings) -> Result<Self> {
        let connection = c.secret("connectionString");
        if connection.is_empty() {
            return fail("Couchbase needs a credential");
        }
        let name = |k: &str, label: &str| {
            let v = c.need(k, label)?;
            match v
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-%.".contains(c))
            {
                true if v != "." && v != ".." => Ok(v),
                _ => fail(format!("{label} is not valid")),
            }
        };
        cluster(&connection)?;
        Ok(Self {
            connection,
            auth: basic(&c.secret("username"), &c.secret("password")),
            certificate: c.get("certificate"),
            services: OnceCell::new(),
            bucket: name("bucketName", "Bucket Name")?,
            scope: name("scopeName", "Scope Name")?,
            collection: name("collectionName", "Collection Name")?,
            index: name("indexName", "Index Name")?,
            text: c.or("textKey", "text"),
            vector: c.or("embeddingKey", "embedding"),
            filter: c.object("couchbaseMetadataFilter", "Couchbase Metadata Filter")?,
        })
    }

    fn at(&self, address: &str) -> Result<Http> {
        Http::new("Couchbase", address)?
            .header("authorization", &self.auth)?
            .trusting(&self.certificate)
    }

    async fn services(&self) -> Result<&Services> {
        let find = async || {
            let (web, mut host, port) = cluster(&self.connection)?;
            if port.is_none()
                && let Some(h) = announced(&host, web == "https").await
            {
                host = h;
            }
            let port = port.unwrap_or(if web == "https" { 18091 } else { 8091 });
            let nodes = self
                .at(&format!("{web}://{host}:{port}"))?
                .call(Method::GET, "/pools/default/nodeServices", None)
                .await?;
            let of = |name: &str, label: &str| match service(&nodes, web, &host, name) {
                Some(a) => self.at(&a),
                None => fail(format!("This Couchbase cluster has no {label} service")),
            };
            Ok(Services {
                query: of("n1ql", "Query")?,
                search: of("fts", "Search")?,
            })
        };
        self.services.get_or_try_init(find).await
    }

    fn index_path(&self) -> String {
        format!(
            "/api/bucket/{}/scope/{}/index/{}",
            urlencoding::encode(&self.bucket),
            urlencoding::encode(&self.scope),
            urlencoding::encode(&self.index)
        )
    }

    async fn run(&self, start: &str, end: &str, args: Vec<Value>) -> Result<()> {
        let statement = format!(
            "{start} `{}`.`{}`.`{}` {end}",
            self.bucket, self.scope, self.collection
        );
        let b = json!({"statement": statement, "args": args, "timeout": "75s"});
        let v = self
            .services()
            .await?
            .query
            .post("/query/service", b)
            .await?;
        match v["status"].as_str() {
            Some("success") => Ok(()),
            _ => {
                let why = v["errors"][0]["msg"].as_str().unwrap_or("unknown error");
                fail(format!("Couchbase: {why}"))
            }
        }
    }
}

#[async_trait]
impl Database for Couchbase {
    async fn dimension(&self) -> Result<Option<usize>> {
        let search = &self.services().await?.search;
        let (status, v) = search.raw(Method::GET, &self.index_path()).await?;
        if !status.is_success() {
            // A missing index gives various states.
            let missing = v.to_string().contains("not found");
            return match missing && !matches!(status.as_u16(), 401 | 403) {
                true => Ok(None),
                false => search.refused(status, &v),
            };
        }
        let kind = format!("{}.{}", self.scope, self.collection);
        let mapping = &v["indexDef"]["params"]["mapping"]["types"][kind]["properties"];
        let field = &mapping[&self.vector]["fields"][0];
        match field["dims"].as_u64() {
            Some(n) if field["type"] == "vector" => Ok(Some(n as usize)),
            _ => fail(format!(
                "This index has no vector field named {} for this collection: choose another one",
                self.vector
            )),
        }
    }

    async fn create(&self, dimension: usize) -> Result<()> {
        let field = |f: Value| json!({"enabled": true, "dynamic": false, "fields": [f]});
        let kind = format!("{}.{}", self.scope, self.collection);
        let b = json!({
            "type": "fulltext-index",
            "name": self.index,
            "sourceType": "gocbcore",
            "sourceName": self.bucket,
            "params": {
                "doc_config": {"mode": "scope.collection.type_field", "type_field": "type"},
                "mapping": {
                    "default_mapping": {"enabled": false},
                    "types": {kind: {"enabled": true, "dynamic": false, "properties": {
                        // The product of vectors of length 1 is their cosine.
                        &self.vector: field(json!({"name": self.vector, "type": "vector", "dims": dimension, "similarity": "dot_product", "index": true})),
                        OWNER: field(json!({"name": OWNER, "type": "text", "analyzer": "keyword", "index": true})),
                        "metadata": {"enabled": true, "dynamic": true},
                    }}},
                },
                "store": {"indexType": "scorch"},
            },
        });
        self.services()
            .await?
            .search
            .call(Method::PUT, &self.index_path(), Some(b))
            .await
            .map(|_| ())
    }

    async fn write(&self, points: &[Point]) -> Result<()> {
        let mut args = vec![];
        for p in points {
            args.push(json!(p.id));
            args.push(json!({&self.text: p.content, &self.vector: unit(&p.vector), "metadata": p.metadata, OWNER: p.store}));
        }
        let values = vec!["(?, ?)"; points.len()].join(", ");
        self.run(
            "UPSERT INTO",
            &format!("(KEY, VALUE) VALUES {values}"),
            args,
        )
        .await
    }

    async fn remove(&self, ids: &[String]) -> Result<()> {
        self.run("DELETE FROM", "USE KEYS ?", vec![json!(ids)])
            .await
    }

    async fn find(&self, store: &str, vector: &[f32], _: &str, k: usize) -> Result<Vec<Hit>> {
        let mine = json!({"term": store, "field": OWNER});
        let filter = match &self.filter {
            Some(f) => json!({"conjuncts": [mine, f]}),
            None => mine,
        };
        let b = json!({
            "query": {"match_none": {}},
            "knn": [{"field": self.vector, "vector": unit(vector), "k": k, "filter": filter}],
            "size": k,
        });
        let v = self
            .services()
            .await?
            .search
            .post(&format!("{}/query", self.index_path()), b)
            .await?;
        Ok(hits(&v["hits"], "id", |r| r["score"].as_f64()))
    }
}

#[cfg(test)]
mod tests {
    use super::{cluster, service};
    use serde_json::json;

    #[test]
    fn connection_strings() {
        let of = |c: &str| cluster(c).ok();
        let to = |web, host: &str, port| Some((web, host.to_string(), port));
        assert_eq!(
            of("couchbases://cb.example.com?x=1"),
            to("https", "cb.example.com", None)
        );
        assert_eq!(of("couchbase://a:11210,b"), to("http", "a", None));
        assert_eq!(of("http://a:9000"), to("http", "a", Some(9000)));
        for bad in ["host", "couchbase://", "ftp://a:1"] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    #[test]
    fn services_on_several_servers() {
        let nodes = json!({"nodesExt": [
            {"services": {"mgmt": 8091, "n1ql": 8093, "n1qlSSL": 18093}},
            {"hostname": "b", "services": {"fts": 8094, "ftsSSL": 18094}},
        ]});
        let of = |web: &str, name: &str| service(&nodes, web, "a", name);
        assert_eq!(of("http", "n1ql").as_deref(), Some("http://a:8093"));
        assert_eq!(of("https", "fts").as_deref(), Some("https://b:18094"));
        assert_eq!(of("https", "cbas"), None);
    }
}
