//! Datasets: questions and expected answers run by the evaluations
//! (`FONCTIONNALITES/12_DATASETS.md`).

use crate::auth::User;
use crate::crud::{Qs, deleted, owned, paging, required};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value, json};
use vibeflow_db::{Cond, Query, schema, str_col};

fn text_of(b: &Map<String, Value>, k: &str) -> String {
    b.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn flag(b: &Map<String, Value>, k: &str) -> bool {
    matches!(b.get(k), Some(Value::Bool(true))) || b.get(k).and_then(Value::as_str) == Some("true")
}

/// Contents of `csvFile`: one data URI (`data:text/csv;base64,…[,filename:…]`) or a JSON list of them.
fn csv_texts(v: &Value) -> Result<Vec<String>, ApiError> {
    let bad = || ApiError::bad_request("Invalid CSV file");
    let items: Vec<String> = match v {
        Value::String(s) if s.trim_start().starts_with('[') => {
            serde_json::from_str(s).map_err(|_| bad())?
        }
        Value::String(s) if s.is_empty() => vec![],
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        _ => vec![],
    };
    items
        .iter()
        .map(|t| {
            let rest = t
                .strip_prefix("data:")
                .and_then(|t| t.split_once(','))
                .map(|(_, r)| r)
                .ok_or_else(bad)?;
            let data = rest.split_once(",filename:").map_or(rest, |(d, _)| d);
            let bytes = BASE64.decode(data.trim()).map_err(|_| bad())?;
            let text = String::from_utf8(bytes)
                .map_err(|_| ApiError::bad_request("The CSV file must be encoded in UTF-8"))?;
            Ok(text.trim_start_matches('\u{feff}').to_string())
        })
        .collect()
}

/// Input and expected output of each line: only the first two columns are read.
pub fn csv_rows(text: &str, first_row_headers: bool) -> Result<Vec<(String, String)>, ApiError> {
    let mut r = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut out = vec![];
    for (i, rec) in r.records().enumerate() {
        let rec = rec.map_err(|e| ApiError::bad_request(format!("Invalid CSV file: {e}")))?;
        if i == 0 && first_row_headers {
            continue;
        }
        let (input, output) = (rec.get(0).unwrap_or(""), rec.get(1).unwrap_or(""));
        if !input.trim().is_empty() || !output.trim().is_empty() {
            out.push((input.to_string(), output.to_string()));
        }
    }
    Ok(out)
}

async fn next_sequence(s: &AppState, dataset: &str) -> Result<i64, ApiError> {
    let last =
        s.db.find_one(
            &schema::DATASET_ROW,
            &Query::new()
                .eq("datasetId", dataset)
                .order("sequenceNo", true),
        )
        .await?;
    Ok(last
        .and_then(|r| r.get("sequenceNo").and_then(Value::as_i64))
        .map_or(0, |n| n.max(-1) + 1))
}

async fn add_rows(
    s: &AppState,
    dataset: &str,
    rows: Vec<(String, String)>,
) -> Result<Vec<Map<String, Value>>, ApiError> {
    let mut n = next_sequence(s, dataset).await?;
    let mut out = vec![];
    for (input, output) in rows {
        out.push(
            s.db.insert(
                &schema::DATASET_ROW,
                obj([
                    ("datasetId", json!(dataset)),
                    ("input", json!(input)),
                    ("output", json!(output)),
                    ("sequenceNo", json!(n)),
                ]),
            )
            .await?,
        );
        n += 1;
    }
    Ok(out)
}

async fn import(s: &AppState, dataset: &str, b: &Map<String, Value>) -> Result<usize, ApiError> {
    let Some(file) = b.get("csvFile") else {
        return Ok(0);
    };
    let headers = flag(b, "firstRowHeaders");
    let mut rows = vec![];
    for text in csv_texts(file)? {
        rows.extend(csv_rows(&text, headers)?);
    }
    Ok(add_rows(s, dataset, rows).await?.len())
}

/// A change of the rows dates the dataset: earlier evaluations become outdated.
async fn touch(s: &AppState, dataset: &str) -> Result<(), ApiError> {
    s.db.update(&schema::DATASET, dataset, Map::new()).await?;
    Ok(())
}

async fn dataset_of(s: &AppState, user: &User, id: &str) -> Result<Map<String, Value>, ApiError> {
    owned(s, &schema::DATASET, user, id, "Dataset").await
}

/// Row of a dataset of the caller's workspace, else 404.
async fn row_of(s: &AppState, user: &User, id: &str) -> Result<Map<String, Value>, ApiError> {
    let missing = || ApiError::not_found(format!("Dataset Row {id} not found"));
    let row =
        s.db.get(&schema::DATASET_ROW, id)
            .await?
            .ok_or_else(missing)?;
    s.db.find_one(
        &schema::DATASET,
        &Query::new()
            .eq("id", str_col(&row, "datasetId"))
            .eq("workspaceId", user.ws()),
    )
    .await?
    .ok_or_else(missing)?;
    Ok(row)
}

pub async fn list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("datasets:view")?;
    let p = paging(&q)?;
    let paginated = matches!(p, (Some(a), Some(b)) if a > 0 && b > 0);
    let q = Query::new()
        .eq("workspaceId", user.ws())
        .order("updatedDate", true);
    let mut rows =
        s.db.find(&schema::DATASET, &q.clone().page(p.0, p.1))
            .await?;
    let ids: Vec<Value> = rows.iter().map(|r| json!(str_col(r, "id"))).collect();
    let counts = if ids.is_empty() {
        Default::default()
    } else {
        s.db.count_by(
            &schema::DATASET_ROW,
            "datasetId",
            &Query::new().cond(Cond::In("datasetId", ids)),
        )
        .await?
    };
    for r in &mut rows {
        let n = counts.get(str_col(r, "id")).copied().unwrap_or(0);
        r.insert("rowCount".into(), json!(n));
    }
    Ok(Json(if paginated {
        json!({"data": rows, "total": s.db.count(&schema::DATASET, &q).await?})
    } else {
        json!(rows)
    }))
}

/// Rows saved before the numbering (`sequenceNo` -1) are numbered after the others.
async fn number_old_rows(s: &AppState, dataset: &str) -> Result<(), ApiError> {
    let old =
        s.db.find(
            &schema::DATASET_ROW,
            &Query::new()
                .eq("datasetId", dataset)
                .eq("sequenceNo", -1)
                .order("updatedDate", false),
        )
        .await?;
    if old.is_empty() {
        return Ok(());
    }
    let mut n = next_sequence(s, dataset).await?.max(0);
    for r in old {
        s.db.update(
            &schema::DATASET_ROW,
            str_col(&r, "id"),
            obj([("sequenceNo", json!(n))]),
        )
        .await?;
        n += 1;
    }
    Ok(())
}

pub async fn get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Params(q): Qs,
) -> ApiResult {
    user.need("datasets:view")?;
    let mut d = dataset_of(&s, &user, &id).await?;
    number_old_rows(&s, &id).await?;
    let p = paging(&q)?;
    let rq = Query::new()
        .eq("datasetId", id.as_str())
        .order("sequenceNo", false);
    let rows =
        s.db.find(&schema::DATASET_ROW, &rq.clone().page(p.0, p.1))
            .await?;
    let total = s.db.count(&schema::DATASET_ROW, &rq).await?;
    d.insert("rows".into(), json!(rows));
    d.insert("total".into(), json!(total));
    Ok(Json(Value::Object(d)))
}

pub async fn create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:create")?;
    let name = required(&b, "name")?;
    let d =
        s.db.insert(
            &schema::DATASET,
            obj([
                ("name", json!(name)),
                ("description", json!(text_of(&b, "description"))),
                ("workspaceId", json!(user.ws())),
            ]),
        )
        .await?;
    let id = str_col(&d, "id").to_string();
    if let Err(e) = import(&s, &id, &b).await {
        // A refused file leaves no empty dataset behind.
        s.db.delete(&schema::DATASET, &id).await?;
        s.db.delete_where(
            &schema::DATASET_ROW,
            &Query::new().eq("datasetId", id.as_str()),
        )
        .await?;
        return Err(e);
    }
    Ok(Json(Value::Object(d)))
}

pub async fn update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:create,datasets:update")?;
    dataset_of(&s, &user, &id).await?;
    let mut changes = Map::new();
    if b.contains_key("name") {
        changes.insert("name".into(), json!(required(&b, "name")?));
    }
    if b.contains_key("description") {
        changes.insert("description".into(), json!(text_of(&b, "description")));
    }
    Ok(Json(json!(
        s.db.update(&schema::DATASET, &id, changes).await?
    )))
}

pub async fn delete(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("datasets:delete")?;
    dataset_of(&s, &user, &id).await?;
    s.db.delete_where(
        &schema::DATASET_ROW,
        &Query::new().eq("datasetId", id.as_str()),
    )
    .await?;
    Ok(deleted(s.db.delete(&schema::DATASET, &id).await?))
}

pub async fn row_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:create,datasets:update")?;
    let dataset = required(&b, "datasetId")?;
    dataset_of(&s, &user, &dataset).await?;
    if b.get("csvFile").is_some_and(|f| !f.is_null()) {
        let added = import(&s, &dataset, &b).await?;
        touch(&s, &dataset).await?;
        return Ok(Json(json!({"datasetId": dataset, "added": added})));
    }
    let (input, output) = (required(&b, "input")?, required(&b, "output")?);
    let mut rows = add_rows(&s, &dataset, vec![(input, output)]).await?;
    touch(&s, &dataset).await?;
    Ok(Json(Value::Object(rows.remove(0))))
}

pub async fn row_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:create,datasets:update")?;
    let row = row_of(&s, &user, &id).await?;
    let mut changes = Map::new();
    for k in ["input", "output"] {
        if b.contains_key(k) {
            changes.insert(k.into(), json!(required(&b, k)?));
        }
    }
    let saved = s.db.update(&schema::DATASET_ROW, &id, changes).await?;
    touch(&s, str_col(&row, "datasetId")).await?;
    Ok(Json(json!(saved)))
}

pub async fn row_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("datasets:delete")?;
    let row = row_of(&s, &user, &id).await?;
    let n = s.db.delete(&schema::DATASET_ROW, &id).await?;
    touch(&s, str_col(&row, "datasetId")).await?;
    Ok(deleted(n))
}

fn ids(b: &Map<String, Value>, k: &str) -> Result<Vec<String>, ApiError> {
    b.get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .ok_or_else(|| ApiError::bad_request(format!("{k} must be a valid array")))
}

pub async fn rows_delete(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:delete")?;
    let ids = ids(&b, "ids")?;
    let mut rows = vec![];
    for id in &ids {
        rows.push(row_of(&s, &user, id).await?);
    }
    let n =
        s.db.delete_where(
            &schema::DATASET_ROW,
            &Query::new().cond(Cond::In("id", ids.iter().map(|i| json!(i)).collect())),
        )
        .await?;
    let mut sets: Vec<&str> = rows.iter().map(|r| str_col(r, "datasetId")).collect();
    sets.sort_unstable();
    sets.dedup();
    for d in sets {
        touch(&s, d).await?;
    }
    Ok(deleted(n))
}

pub async fn reorder(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("datasets:create,datasets:update")?;
    let dataset = required(&b, "datasetId")?;
    dataset_of(&s, &user, &dataset).await?;
    let rows = b
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request("rows must be a valid array"))?;
    let mut changes = vec![];
    for r in rows {
        let id = r["id"].as_str().unwrap_or("");
        let n = r["sequenceNo"]
            .as_i64()
            .ok_or_else(|| ApiError::bad_request("sequenceNo must be a number"))?;
        let found =
            s.db.find_one(
                &schema::DATASET_ROW,
                &Query::new().eq("id", id).eq("datasetId", dataset.as_str()),
            )
            .await?;
        if found.is_none() {
            return Err(ApiError::not_found(format!("Dataset Row {id} not found")));
        }
        changes.push((id.to_string(), n));
    }
    for (id, n) in changes {
        s.db.update(&schema::DATASET_ROW, &id, obj([("sequenceNo", json!(n))]))
            .await?;
    }
    touch(&s, &dataset).await?;
    Ok(Json(
        json!({"message": "Dataset row reordered successfully"}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_two_columns_are_read() {
        let rows = csv_rows("question,answer,note\nA,1,x\n\"B, b\",2,y,z\nC\n", true).unwrap();
        assert_eq!(
            rows,
            vec![
                ("A".into(), "1".into()),
                ("B, b".into(), "2".into()),
                ("C".into(), String::new())
            ]
        );
        assert_eq!(csv_rows("A,1\n", false).unwrap().len(), 1);
    }

    #[test]
    fn data_uris_are_decoded() {
        let uri = format!(
            "data:text/csv;base64,{},filename:a.csv",
            BASE64.encode("\u{feff}x,y")
        );
        assert_eq!(csv_texts(&json!(uri)).unwrap(), vec!["x,y".to_string()]);
        let list = json!([uri.clone(), uri]).to_string();
        assert_eq!(csv_texts(&json!(list)).unwrap().len(), 2);
        assert!(csv_texts(&json!("data:text/csv;base64,%%%")).is_err());
    }
}
