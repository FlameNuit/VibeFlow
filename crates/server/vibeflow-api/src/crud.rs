//! CRUD routes: credentials, variables, API keys, executions, messages.

use crate::auth::User;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use crate::workspaces;
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use vibeflow_core::REDACTED_CREDENTIAL_VALUE;
use vibeflow_db::schema::Table;
use vibeflow_db::{Cond, Query, json_col, schema, str_col};

pub type Qs = Params<HashMap<String, String>>;

pub async fn missing_id() -> ApiError {
    ApiError::new(412, "id not provided")
}

/// `?page=&limit=`: both positive or no pagination; negative values are refused.
pub fn paging(q: &HashMap<String, String>) -> Result<(Option<i64>, Option<i64>), ApiError> {
    let get = |k: &str| -> Result<Option<i64>, ApiError> {
        match q.get(k).filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(s) => s
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .map(Some)
                .ok_or_else(|| ApiError::new(412, format!("{k} cannot be negative"))),
        }
    };
    Ok((get("page")?, get("limit")?.map(|l| l.min(1000))))
}

/// Array, or `{data, total}` when paginated.
pub async fn list(
    s: &AppState,
    t: &'static Table,
    q: Query,
    p: (Option<i64>, Option<i64>),
    map: impl Fn(Map<String, Value>) -> Value,
) -> ApiResult {
    let paginated = matches!(p, (Some(a), Some(b)) if a > 0 && b > 0);
    let rows: Vec<Value> =
        s.db.find(t, &q.clone().page(p.0, p.1))
            .await?
            .into_iter()
            .map(map)
            .collect();
    Ok(Json(if paginated {
        json!({"data": rows, "total": s.db.count(t, &q).await?})
    } else {
        json!(rows)
    }))
}

/// Row of the caller's workspace, else 404.
pub async fn owned(
    s: &AppState,
    t: &'static Table,
    user: &User,
    id: &str,
    label: &str,
) -> Result<Map<String, Value>, ApiError> {
    s.db.find_one(t, &Query::new().eq("id", id).eq("workspaceId", user.ws()))
        .await?
        .ok_or_else(|| ApiError::not_found(format!("{label} {id} not found")))
}

/// Fields that a request body can never set (`stripProtectedFields`).
pub fn strip_protected(mut b: Map<String, Value>) -> Map<String, Value> {
    for k in [
        "id",
        "createdDate",
        "updatedDate",
        "runDate",
        "workspaceId",
        "organizationId",
        "webhookSecret",
        "webhookSecretConfigured",
    ] {
        b.remove(k);
    }
    b
}

pub fn deleted(n: u64) -> Json<Value> {
    Json(json!({"raw": [], "affected": n}))
}

pub fn required(b: &Map<String, Value>, k: &str) -> Result<String, ApiError> {
    b.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ApiError::bad_request(format!("{k} is required")))
}

// ------------------------------------------------------------------ credentials

fn credential_out(mut r: Map<String, Value>) -> Value {
    r.remove("encryptedData");
    Value::Object(r)
}

pub async fn credentials_list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("credentials:view")?;
    let kinds = q.get("credentialName").filter(|n| !n.is_empty());
    let rows = workspaces::with_shared(
        &s,
        &schema::CREDENTIAL,
        workspaces::CREDENTIAL,
        user.ws(),
        |q| {
            let q = q.order("updatedDate", true);
            match kinds {
                Some(n) => q.cond(Cond::In(
                    "credentialName",
                    n.split(',').map(|x| json!(x.trim())).collect(),
                )),
                None => q,
            }
        },
    )
    .await?;
    let out: Vec<Value> = rows.into_iter().map(credential_out).collect();
    Ok(Json(json!(out)))
}

pub async fn credential_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("credentials:create")?;
    let (name, kind) = (required(&b, "name")?, required(&b, "credentialName")?);
    if !s.credentials.iter().any(|c| c.name == kind) {
        return Err(ApiError::bad_request(format!(
            "Unknown credential type {kind}"
        )));
    }
    let data = b
        .get("plainDataObj")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let enc = vibeflow_crypto::encrypt_credential_data(&data, &s.secrets.encryption_key);
    let row =
        s.db.insert(
            &schema::CREDENTIAL,
            obj([
                ("name", json!(name)),
                ("credentialName", json!(kind)),
                ("encryptedData", json!(enc)),
                ("workspaceId", json!(user.ws())),
            ]),
        )
        .await?;
    Ok(Json(credential_out(row)))
}

pub fn decrypt(s: &AppState, row: &Map<String, Value>) -> Result<Map<String, Value>, ApiError> {
    vibeflow_crypto::decrypt_credential_data(
        str_col(row, "encryptedData"),
        &s.secrets.encryption_key,
    )
    .map_err(|e| ApiError::internal(format!("Credential cannot be decrypted: {e}")))
}

const MASK: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// Hides the password of `scheme://user:password@host`.
fn mask_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.into();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end]
        .rsplit_once('@')
        .and_then(|(login, host)| Some((login.split_once(':')?.0, host)))
    {
        Some((user, host)) => format!("{scheme}://{user}:{MASK}@{host}{}", &rest[end..]),
        None => url.into(),
    }
}

/// `GET /credentials/:id/reveal`: addresses in clear; the secrets stay hidden, as everywhere.
pub async fn credential_reveal(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("credentials:create,credentials:update")?;
    let row = owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    let urls = url_fields(&s, &row);
    let data: Map<String, Value> = decrypt(&s, &row)?
        .into_iter()
        .map(|(k, v)| {
            let v = if urls.contains(&k) {
                v
            } else {
                json!(REDACTED_CREDENTIAL_VALUE)
            };
            (k, v)
        })
        .collect();
    Ok(Json(json!({"plainDataObj": data})))
}

fn url_fields(s: &AppState, row: &Map<String, Value>) -> Vec<String> {
    s.credentials
        .iter()
        .filter(|c| c.name == str_col(row, "credentialName"))
        .flat_map(|c| &c.inputs)
        .filter(|i| i.param_type == "url")
        .map(|i| i.name.clone())
        .collect()
}

/// Secret values are replaced by a marker: the browser never receives them.
pub async fn credential_get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("credentials:create,credentials:update")?;
    let row = owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    let mut data = decrypt(&s, &row)?;
    let def = s
        .credentials
        .iter()
        .find(|c| c.name == str_col(&row, "credentialName"));
    let oauth2 = crate::oauth2::status(&row, &data);
    for (k, v) in data.iter_mut() {
        let param = def.and_then(|d| d.inputs.iter().find(|i| &i.name == k));
        if let Some(url) = v
            .as_str()
            .filter(|_| param.is_some_and(|i| i.param_type == "url"))
        {
            *v = json!(mask_url(url));
            continue;
        }
        // A field that the definition does not describe as public is masked.
        let public = param.is_some_and(|i| i.param_type != "password");
        if !public && v.as_str() != Some("") {
            *v = json!(REDACTED_CREDENTIAL_VALUE);
        }
    }
    let mut out = credential_out(row);
    out["plainDataObj"] = Value::Object(data);
    if let Some(o) = oauth2 {
        out["oauth2"] = o;
    }
    Ok(Json(out))
}

pub async fn credential_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("credentials:create,credentials:update")?;
    let row = owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    let mut changes = Map::new();
    if b.contains_key("name") {
        changes.insert("name".into(), json!(required(&b, "name")?));
    }
    if let Some(new) = b.get("plainDataObj").and_then(Value::as_object) {
        let mut data = decrypt(&s, &row)?;
        data.extend(
            new.iter()
                .filter(|(_, v)| {
                    v.as_str()
                        .is_none_or(|t| t != REDACTED_CREDENTIAL_VALUE && !t.contains(MASK))
                })
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        changes.insert(
            "encryptedData".into(),
            json!(vibeflow_crypto::encrypt_credential_data(
                &Value::Object(data),
                &s.secrets.encryption_key
            )),
        );
    }
    let row =
        s.db.update(&schema::CREDENTIAL, &id, changes)
            .await?
            .unwrap_or_default();
    Ok(Json(credential_out(row)))
}

pub async fn credential_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("credentials:delete")?;
    owned(&s, &schema::CREDENTIAL, &user, &id, "Credential").await?;
    workspaces::unshare(&s, &id).await?;
    Ok(deleted(s.db.delete(&schema::CREDENTIAL, &id).await?))
}

// ------------------------------------------------------------------ variables

fn variable_body(b: Map<String, Value>) -> Result<Map<String, Value>, ApiError> {
    let mut b = strip_protected(b);
    if let Some(t) = b.get("type").and_then(Value::as_str) {
        if !matches!(t, "static" | "runtime") {
            return Err(ApiError::bad_request(
                "Variable type must be static or runtime",
            ));
        }
        if t == "runtime" {
            b.insert("value".into(), json!(""));
        }
    }
    Ok(b)
}

pub async fn variables_list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("variables:view")?;
    list(
        &s,
        &schema::VARIABLE,
        Query::new()
            .eq("workspaceId", user.ws())
            .order("updatedDate", true),
        paging(&q)?,
        Value::Object,
    )
    .await
}

pub async fn variable_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("variables:create")?;
    let name = required(&b, "name")?;
    let mut b = variable_body(b)?;
    b.entry("type").or_insert_with(|| json!("static"));
    b.entry("value").or_insert_with(|| json!(""));
    b.extend(obj([
        ("name", json!(name)),
        ("workspaceId", json!(user.ws())),
    ]));
    Ok(Json(Value::Object(
        s.db.insert(&schema::VARIABLE, b).await?,
    )))
}

pub async fn variable_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("variables:create,variables:update")?;
    owned(&s, &schema::VARIABLE, &user, &id, "Variable").await?;
    if b.contains_key("name") {
        required(&b, "name")?;
    }
    Ok(Json(json!(
        s.db.update(&schema::VARIABLE, &id, variable_body(b)?)
            .await?
    )))
}

pub async fn variable_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("variables:delete")?;
    owned(&s, &schema::VARIABLE, &user, &id, "Variable").await?;
    Ok(deleted(s.db.delete(&schema::VARIABLE, &id).await?))
}

// ------------------------------------------------------------------ API keys

fn key_permissions(user: &User, b: &Map<String, Value>) -> Result<Vec<String>, ApiError> {
    let wanted: Vec<String> = b
        .get("permissions")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if wanted.iter().any(|p| {
        p.starts_with("workspace:")
            || p.starts_with("admin:")
            || matches!(p.as_str(), "users:manage" | "roles:manage" | "sso:manage")
    }) {
        return Err(ApiError::bad_request(
            "Cannot create API key with workspace or admin permissions",
        ));
    }
    let known = vibeflow_core::permissions::all_keys();
    if let Some(p) = wanted.iter().find(|p| !known.contains(&p.as_str())) {
        return Err(ApiError::bad_request(format!("Unknown permission {p}")));
    }
    if !user.0.is_organization_admin && wanted.iter().any(|p| !user.0.permissions.contains(p)) {
        return Err(ApiError::bad_request(
            "Cannot create API key with permissions that exceed your own permissions",
        ));
    }
    Ok(wanted)
}

pub async fn apikeys_list(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("apikeys:view")?;
    Ok(Json(json!(apikeys_of(&s, &user).await?)))
}

async fn apikeys_of(s: &AppState, user: &User) -> Result<Vec<Value>, ApiError> {
    let flows =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new().eq("workspaceId", user.ws()),
        )
        .await?;
    let mut out = vec![];
    for mut k in
        s.db.find(
            &schema::APIKEY,
            &Query::new()
                .eq("workspaceId", user.ws())
                .order("updatedDate", true),
        )
        .await?
    {
        let permissions: Vec<String> = json_col(&k, "permissions")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        // A key that exceeds the caller's own rights is not shown to them.
        if !user.0.is_organization_admin
            && permissions.iter().any(|p| !user.0.permissions.contains(p))
        {
            continue;
        }
        k.remove("apiSecret");
        let used: Vec<Value> = flows.iter().filter(|f| str_col(f, "apikeyid") == str_col(&k, "id")).map(|f| json!({"flowName": f["name"], "category": f["category"], "updatedDate": f["updatedDate"]})).collect();
        k.insert("permissions".into(), json!(permissions));
        k.insert("chatFlows".into(), json!(used));
        out.push(Value::Object(k));
    }
    Ok(out)
}

pub async fn apikey_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("apikeys:create")?;
    let name = required(&b, "keyName")?;
    let permissions = key_permissions(&user, &b)?;
    let key = vibeflow_crypto::generate_api_key();
    let k = key.clone();
    let hash = tokio::task::spawn_blocking(move || vibeflow_crypto::hash_api_key(&k))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    let id = vibeflow_crypto::random_token(16);
    s.db.insert(
        &schema::APIKEY,
        obj([
            ("id", json!(id)),
            ("apiKey", json!(key)),
            ("apiSecret", json!(hash)),
            ("keyName", json!(name)),
            ("permissions", json!(permissions)),
            ("workspaceId", json!(user.ws())),
        ]),
    )
    .await?;
    Ok(Json(json!(apikeys_of(&s, &user).await?)))
}

pub async fn apikey_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("apikeys:create,apikeys:update")?;
    owned(&s, &schema::APIKEY, &user, &id, "API key").await?;
    let mut c = Map::new();
    if b.contains_key("keyName") {
        c.insert("keyName".into(), json!(required(&b, "keyName")?));
    }
    if b.contains_key("permissions") {
        c.insert("permissions".into(), json!(key_permissions(&user, &b)?));
    }
    s.db.update(&schema::APIKEY, &id, c).await?;
    Ok(Json(json!(apikeys_of(&s, &user).await?)))
}

pub async fn apikey_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("apikeys:delete")?;
    owned(&s, &schema::APIKEY, &user, &id, "API key").await?;
    s.db.delete(&schema::APIKEY, &id).await?;
    Ok(Json(json!(apikeys_of(&s, &user).await?)))
}

// ------------------------------------------------------------------ executions

pub async fn executions_list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("executions:view")?;
    let get = |k: &str| q.get(k).filter(|v| !v.is_empty()).cloned();
    let (page, limit) = paging(&q)?;
    let mut query = Query::new()
        .eq("workspaceId", user.ws())
        .eq_opt("id", get("id"))
        .eq_opt("agentflowId", get("agentflowId"))
        .eq_opt("sessionId", get("sessionId"))
        .eq_opt("state", get("state"))
        .order("updatedDate", true);
    if let Some(d) = get("startDate") {
        query = query.cond(Cond::Gte("createdDate", json!(d)));
    }
    if let Some(d) = get("endDate") {
        query = query.cond(Cond::Lte("createdDate", json!(d)));
    }
    let flows: HashMap<String, Value> =
        s.db.find(
            &schema::CHAT_FLOW,
            &Query::new().eq("workspaceId", user.ws()),
        )
        .await?
        .into_iter()
        .map(|f| {
            (
                str_col(&f, "id").to_string(),
                json!({"id": f["id"], "name": f["name"]}),
            )
        })
        .collect();
    if let Some(n) = get("agentflowName") {
        let n = n.to_lowercase();
        let ids = flows
            .iter()
            .filter(|(_, f)| f["name"].as_str().unwrap_or("").to_lowercase().contains(&n))
            .map(|(id, _)| json!(id))
            .collect();
        query = query.cond(Cond::In("agentflowId", ids));
    }
    let total = s.db.count(&schema::EXECUTION, &query).await?;
    let rows =
        s.db.find(
            &schema::EXECUTION,
            &query.page(
                page.filter(|p| *p > 0).or(Some(1)),
                limit.filter(|l| *l > 0).or(Some(12)),
            ),
        )
        .await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|mut r| {
            let f = flows
                .get(str_col(&r, "agentflowId"))
                .cloned()
                .unwrap_or(Value::Null);
            r.insert("agentflow".into(), f);
            Value::Object(r)
        })
        .collect();
    Ok(Json(json!({"data": data, "total": total})))
}

pub async fn execution_get(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("executions:view")?;
    let mut r = owned(&s, &schema::EXECUTION, &user, &id, "Execution").await?;
    let f =
        s.db.get(&schema::CHAT_FLOW, str_col(&r, "agentflowId"))
            .await?;
    r.insert(
        "agentflow".into(),
        f.map(|f| json!({"id": f["id"], "name": f["name"]}))
            .unwrap_or(Value::Null),
    );
    Ok(Json(Value::Object(r)))
}

pub async fn execution_public(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let mut r =
        s.db.find_one(
            &schema::EXECUTION,
            &Query::new().eq("id", id.as_str()).eq("isPublic", true),
        )
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Execution {id} not found")))?;
    let mut data = json_col(&r, "executionData").unwrap_or_else(|| json!([]));
    vibeflow_engine::remove_credential_ids(&mut data);
    r.insert("executionData".into(), json!(data.to_string()));
    r.remove("workspaceId");
    Ok(Json(Value::Object(r)))
}

/// Only the sharing flag can be changed: the trace itself is written by the engine.
pub async fn execution_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("executions:update")?;
    owned(&s, &schema::EXECUTION, &user, &id, "Execution").await?;
    let public = b
        .get("isPublic")
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::bad_request("isPublic is required"))?;
    Ok(Json(json!(
        s.db.update(&schema::EXECUTION, &id, obj([("isPublic", json!(public))]))
            .await?
    )))
}

async fn delete_executions(s: &AppState, user: &User, ids: Vec<Value>) -> ApiResult {
    user.need("executions:delete")?;
    // Restricted to the workspace before touching the linked messages.
    let mine: Vec<Value> =
        s.db.find(
            &schema::EXECUTION,
            &Query::new()
                .eq("workspaceId", user.ws())
                .cond(Cond::In("id", ids)),
        )
        .await?
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    let n =
        s.db.delete_where(
            &schema::EXECUTION,
            &Query::new().cond(Cond::In("id", mine.clone())),
        )
        .await?;
    s.db.update_where(
        &schema::CHAT_MESSAGE,
        &Query::new().cond(Cond::In("executionId", mine)),
        obj([("executionId", Value::Null)]),
    )
    .await?;
    Ok(Json(json!({"success": true, "deletedCount": n})))
}

pub async fn execution_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    delete_executions(&s, &user, vec![json!(id)]).await
}

pub async fn executions_delete(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Value>,
) -> ApiResult {
    user.need("executions:delete")?;
    let ids = b
        .get("executionIds")
        .and_then(Value::as_array)
        .cloned()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| ApiError::bad_request("No execution IDs provided"))?;
    delete_executions(&s, &user, ids).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_of_an_address_is_hidden() {
        assert_eq!(
            mask_url("postgresql://u:p@ss@h:5432/db?x=a@b"),
            format!("postgresql://u:{MASK}@h:5432/db?x=a@b")
        );
        for u in ["https://h/x", "redis://h:6379", "plain"] {
            assert_eq!(mask_url(u), u);
        }
    }

    #[test]
    fn pagination_rules() {
        let q = |p: &str, l: &str| {
            HashMap::from([
                ("page".to_string(), p.to_string()),
                ("limit".to_string(), l.to_string()),
            ])
        };
        assert_eq!(paging(&q("2", "10")).unwrap(), (Some(2), Some(10)));
        assert_eq!(paging(&HashMap::new()).unwrap(), (None, None));
        assert_eq!(paging(&q("-1", "10")).unwrap_err().status, 412);
    }
}
