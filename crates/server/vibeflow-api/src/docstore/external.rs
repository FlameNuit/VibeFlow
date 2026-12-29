//! Vectors kept by an external database (`FONCTIONNALITES/11_DOCUMENT_STORES.md`, node category
//! « Vector Stores »). The table `document_store_vector` then holds no vector: it is the list of
//! what was written in the database, the part played by a record manager in the original product.

use super::{CONFIG, Row, Vector, component, object, take_credential, text};
use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use futures::{FutureExt, StreamExt, TryStreamExt};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use vibeflow_db::{Cond, Query, schema, str_col};
use vibeflow_llm::embeddings::cosine;
use vibeflow_vectorstores::{Collection, Hit, VectorError, identity};

pub const LOCAL: &str = "vibeflowVectorStore";
/// Searches made at the same time.
const AT_ONCE: usize = 4;

pub fn failed(e: VectorError) -> ApiError {
    ApiError::bad_request(format!("Vector store error: {e}"))
}

/// Identity of the collection of a store, empty for the local index.
pub fn place(row: &Row) -> String {
    match component(row, "vectorStoreConfig") {
        Some((name, config)) if name != LOCAL => identity(&name, &config),
        _ => String::new(),
    }
}

pub async fn connect(
    s: &AppState,
    ws: &str,
    name: &str,
    mut config: Map<String, Value>,
) -> Result<Collection, ApiError> {
    let credential = take_credential(s, ws, &mut config).await?;
    vibeflow_vectorstores::open(name, &config, &credential).map_err(failed)
}

/// Collection of a store, `None` for the local index.
pub async fn open(s: &AppState, ws: &str, row: &Row) -> Result<Option<Collection>, ApiError> {
    match component(row, "vectorStoreConfig") {
        Some((name, config)) if name != LOCAL => Ok(Some(connect(s, ws, &name, config).await?)),
        _ => Ok(None),
    }
}

/// Identifier of a chunk: the same one each time, so that a writing can be done again.
pub fn point_id(store: &str, hash: &str) -> String {
    let h = hex::encode(Sha256::digest(format!("{store}/{hash}")));
    // Version 8: the content is free.
    format!(
        "{}-{}-8{}-8{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..15],
        &h[15..18],
        &h[18..30]
    )
}

/// Deletes the chosen vectors, from the external database first.
pub async fn delete(s: &AppState, ws: &str, row: &Row, q: &Query) -> Result<u64, ApiError> {
    if let Some(c) = open(s, ws, row).await? {
        let ids: Vec<String> =
            s.db.find(&schema::DOCUMENT_STORE_VECTOR, q)
                .await?
                .iter()
                .map(|v| str_col(v, "id").to_string())
                .collect();
        c.remove(&ids).await.map_err(failed)?;
    }
    Ok(s.db.delete_where(&schema::DOCUMENT_STORE_VECTOR, q).await?)
}

/// Deletes vectors before their document, even when the database does not answer.
///
/// Returns `false` in this case. The lines are then kept without document: the search ignores
/// them, and the next upsert deletes the vectors.
pub async fn delete_or_keep(
    s: &AppState,
    ws: &str,
    row: &Row,
    q: &Query,
) -> Result<bool, ApiError> {
    let Err(e) = delete(s, ws, row, q).await else {
        return Ok(true);
    };
    tracing::warn!(
        "deleted vectors of {} remain: {}",
        str_col(row, "id"),
        e.message
    );
    let up = crate::state::obj([
        ("docId", json!("")),
        ("pageContent", json!("")),
        ("metadata", json!("{}")),
    ]);
    s.db.update_where(&schema::DOCUMENT_STORE_VECTOR, q, up)
        .await?;
    Ok(false)
}

/// Line of a deleted document, see [`delete_or_keep`].
pub fn is_left(v: &Row) -> bool {
    str_col(v, "docId").is_empty()
}

/// Closest chunks of a question that are in the index.
async fn find(
    c: &Collection,
    places: &HashMap<&str, usize>,
    store: &str,
    question: &[f32],
    text: &str,
    k: usize,
) -> Result<Vec<(usize, f32)>, ApiError> {
    let known = |hits: &[Hit]| -> Vec<(usize, f32)> {
        hits.iter()
            .filter_map(|h| Some((*places.get(h.id.as_str())?, h.score)))
            .collect()
    };
    let hits = c.find(store, question, text, k).await.map_err(failed)?;
    let found = known(&hits);
    // Vectors left by a failure took the place of others: look further.
    if found.len() < hits.len() && hits.len() >= k {
        let more = c
            .find(store, question, text, k * 4 + 20)
            .await
            .map_err(failed)?;
        return Ok(known(&more));
    }
    Ok(found)
}

/// Closest chunks of each question, best first: place in the index and score. `texts`: the words of
/// the questions, for the databases that also read them.
pub async fn nearest(
    s: &AppState,
    ws: &str,
    row: &Row,
    index: &[Vector],
    questions: &[Vec<f32>],
    texts: &[String],
    k: usize,
) -> Result<Vec<Vec<(usize, f32)>>, ApiError> {
    let order = |mut found: Vec<(usize, f32)>| {
        found.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| index[a.0].chunk.cmp(&index[b.0].chunk))
        });
        found.truncate(k);
        found
    };
    let Some(c) = open(s, ws, row).await? else {
        let of = |q: &Vec<f32>| {
            let scores = index.iter().map(|v| cosine(q, &v.values));
            order(scores.enumerate().collect())
        };
        return Ok(questions.iter().map(of).collect());
    };
    let places: HashMap<&str, usize> = index
        .iter()
        .enumerate()
        .map(|(i, v)| (v.id.as_str(), i))
        .collect();
    let sid = str_col(row, "id");
    let searches: Vec<_> = questions
        .iter()
        .zip(texts)
        .map(|(q, t)| find(&c, &places, sid, q, t, k).boxed())
        .collect();
    let all: Vec<Vec<(usize, f32)>> = futures::stream::iter(searches)
        .buffered(AT_ONCE)
        .try_collect()
        .await?;
    Ok(all.into_iter().map(order).collect())
}

/// Moves a store to another collection: what the old one holds is deleted. Returns a warning when
/// the old database does not answer, which must not prevent the change.
pub async fn leave(s: &AppState, ws: &str, row: &Row) -> Result<Option<String>, ApiError> {
    let q = Query::new().eq("storeId", str_col(row, "id"));
    if s.db.count(&schema::DOCUMENT_STORE_VECTOR, &q).await? == 0 {
        return Ok(None);
    }
    let problem = delete(s, ws, row, &q).await.err();
    if problem.is_some() {
        s.db.delete_where(&schema::DOCUMENT_STORE_VECTOR, &q)
            .await?;
    }
    Ok(problem.map(|e| {
        format!(
            "The vectors of this store remain in the previous database: {}",
            e.message
        )
    }))
}

/// Deletes lines by identifier, in both databases.
pub async fn delete_ids(
    s: &AppState,
    external: Option<&Collection>,
    ids: &[Value],
) -> Result<(), ApiError> {
    for part in ids.chunks(500) {
        if let Some(c) = external {
            let ids: Vec<String> = part
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            c.remove(&ids).await.map_err(failed)?;
        }
        let q = Query::new().cond(Cond::In("id", part.to_vec()));
        s.db.delete_where(&schema::DOCUMENT_STORE_VECTOR, &q)
            .await?;
    }
    Ok(())
}

/// `POST /document-store/vectorstore/test` `{vectorStoreName, vectorStoreConfig}`
pub async fn test(State(s): State<AppState>, user: User, Json(b): Json<Value>) -> ApiResult {
    user.need(CONFIG)?;
    let name = text(&b, "vectorStoreName");
    let exists = match name {
        LOCAL => true,
        _ => {
            let config = object(&b["vectorStoreConfig"]);
            let c = connect(&s, user.ws(), name, config).await?;
            c.exists().await.map_err(failed)?
        }
    };
    Ok(Json(json!({"ok": true, "exists": exists})))
}
