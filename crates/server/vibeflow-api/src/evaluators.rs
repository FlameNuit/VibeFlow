//! Evaluators: checks applied to the answers of an evaluation
//! (`FONCTIONNALITES/13_EVALUATORS.md`).

use crate::auth::User;
use crate::crud::{Qs, deleted, owned, paging, required};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, obj};
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use vibeflow_db::{Query, schema};
use vibeflow_llm::{ChatMessage, ChatModel};

pub const TEXT: &[&str] = &[
    "ContainsAny",
    "ContainsAll",
    "DoesNotContainAny",
    "DoesNotContainAll",
    "StartsWith",
    "NotStartsWith",
];
pub const JSON: &[&str] = &["IsValidJSON", "IsNotValidJSON"];
pub const MEASURES: &[&str] = &[
    "totalTokens",
    "promptTokens",
    "completionTokens",
    "apiLatency",
    "llm",
    "chain",
    "responseLength",
];
pub const NUMERIC: &[&str] = &[
    "equals",
    "notEquals",
    "greaterThan",
    "lessThan",
    "greaterThanOrEquals",
    "lessThanOrEquals",
];
const FIELDS: &[&str] = &["measure", "operator", "value", "prompt", "outputSchema"];

/// Row of the table → evaluator, the fields of its type taken out of `config`.
pub fn out(mut r: Map<String, Value>) -> Value {
    let config = r
        .remove("config")
        .and_then(|c| match c {
            Value::String(s) => serde_json::from_str::<Value>(&s).ok(),
            v => Some(v),
        })
        .and_then(|c| c.as_object().cloned())
        .unwrap_or_default();
    for (k, v) in config {
        r.entry(k).or_insert(v);
    }
    Value::Object(r)
}

/// Fields of the type, checked: they become the `config` column.
fn config(kind: &str, b: &Map<String, Value>) -> Result<Map<String, Value>, ApiError> {
    let text = |k: &str| {
        b.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let bad = |m: String| Err(ApiError::bad_request(m));
    let operator = text("operator");
    match kind {
        "text" | "json" => {
            let ops = if kind == "text" { TEXT } else { JSON };
            if !ops.contains(&operator.as_str()) {
                return bad(format!("Unknown operator {operator}"));
            }
            if kind == "text" && text("value").is_empty() {
                return bad("value is required".into());
            }
        }
        "numeric" => {
            if !MEASURES.contains(&text("measure").as_str()) {
                return bad(format!("Unknown metric {}", text("measure")));
            }
            if !NUMERIC.contains(&operator.as_str()) {
                return bad(format!("Unknown operator {operator}"));
            }
            if text("value").parse::<f64>().is_err() {
                return bad("value must be a number".into());
            }
        }
        "llm" => {
            if text("prompt").is_empty() {
                return bad("prompt is required".into());
            }
            let schema = b.get("outputSchema").and_then(Value::as_array);
            if schema.is_none_or(Vec::is_empty) {
                return bad("The output schema needs at least one property".into());
            }
            for p in schema.into_iter().flatten() {
                let name = p["property"].as_str().unwrap_or("").trim();
                if name.is_empty() {
                    return bad("Each property of the output schema needs a name".into());
                }
                if !matches!(p["type"].as_str(), Some("string" | "number" | "boolean")) {
                    return bad(format!(
                        "The type of {name} must be string, number or boolean"
                    ));
                }
            }
        }
        other => return bad(format!("Unknown evaluator type {other}")),
    }
    Ok(FIELDS
        .iter()
        .filter_map(|k| b.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect())
}

pub async fn list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("evaluators:view")?;
    crate::crud::list(
        &s,
        &schema::EVALUATOR,
        Query::new()
            .eq("workspaceId", user.ws())
            .order("updatedDate", true),
        paging(&q)?,
        out,
    )
    .await
}

pub async fn get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluators:view")?;
    Ok(Json(out(owned(
        &s,
        &schema::EVALUATOR,
        &user,
        &id,
        "Evaluator",
    )
    .await?)))
}

pub async fn create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("evaluators:create")?;
    let (name, kind) = (required(&b, "name")?, required(&b, "type")?);
    let config = config(&kind, &b)?;
    let r =
        s.db.insert(
            &schema::EVALUATOR,
            obj([
                ("name", json!(name)),
                ("type", json!(kind)),
                ("config", json!(Value::Object(config).to_string())),
                ("workspaceId", json!(user.ws())),
            ]),
        )
        .await?;
    Ok(Json(out(r)))
}

pub async fn update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("evaluators:create,evaluators:update")?;
    let old = out(owned(&s, &schema::EVALUATOR, &user, &id, "Evaluator").await?);
    // The fields that the body leaves out keep their value.
    let mut merged = old.as_object().cloned().unwrap_or_default();
    merged.extend(b);
    let name = required(&merged, "name")?;
    let kind = required(&merged, "type")?;
    let config = config(&kind, &merged)?;
    let r =
        s.db.update(
            &schema::EVALUATOR,
            &id,
            obj([
                ("name", json!(name)),
                ("type", json!(kind)),
                ("config", json!(Value::Object(config).to_string())),
            ]),
        )
        .await?;
    Ok(Json(r.map(out).unwrap_or(Value::Null)))
}

pub async fn delete(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("evaluators:delete")?;
    owned(&s, &schema::EVALUATOR, &user, &id, "Evaluator").await?;
    Ok(deleted(s.db.delete(&schema::EVALUATOR, &id).await?))
}

// ------------------------------------------------------------------ checks

fn values(v: &str) -> Vec<String> {
    v.split(',')
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .collect()
}

fn compare(actual: f64, operator: &str, expected: f64) -> Option<bool> {
    Some(match operator {
        "equals" => actual == expected,
        "notEquals" => actual != expected,
        "greaterThan" => actual > expected,
        "lessThan" => actual < expected,
        "greaterThanOrEquals" => actual >= expected,
        "lessThanOrEquals" => actual <= expected,
        _ => return None,
    })
}

/// `Pass`, `Fail` or `Error` of a text, JSON or numeric evaluator on one answer.
///
/// Text comparisons ignore the case and the spaces at both ends; several values are
/// separated by commas. The JSON check reads the answer as it is (not lowercased).
pub fn check(ev: &Value, answer: &str, metrics: &Value) -> Value {
    let s = |k: &str| ev[k].as_str().unwrap_or("").to_string();
    let (kind, operator, value) = (s("type"), s("operator"), s("value"));
    let text = answer.trim().to_lowercase();
    let mut actual = Value::Null;
    let outcome: Option<bool> = match kind.as_str() {
        "text" => {
            let wanted = values(&value);
            let prefix = value.trim().to_lowercase();
            match operator.as_str() {
                _ if wanted.is_empty() => None,
                "ContainsAny" => Some(wanted.iter().any(|w| text.contains(w))),
                "ContainsAll" => Some(wanted.iter().all(|w| text.contains(w))),
                "DoesNotContainAny" => Some(!wanted.iter().any(|w| text.contains(w))),
                "DoesNotContainAll" => Some(!wanted.iter().all(|w| text.contains(w))),
                "StartsWith" => Some(text.starts_with(&prefix)),
                "NotStartsWith" => Some(!text.starts_with(&prefix)),
                _ => None,
            }
        }
        "json" => {
            let valid = serde_json::from_str::<Value>(answer.trim()).is_ok();
            match operator.as_str() {
                "IsValidJSON" => Some(valid),
                "IsNotValidJSON" => Some(!valid),
                _ => None,
            }
        }
        "numeric" => {
            let measure = s("measure");
            let got = if measure == "responseLength" {
                Some(answer.chars().count() as f64)
            } else {
                metrics[measure.as_str()].as_f64()
            };
            actual = json!(got);
            match (got, value.trim().parse::<f64>()) {
                (Some(a), Ok(e)) => compare(a, &operator, e),
                _ => None,
            }
        }
        _ => None,
    };
    let result = match outcome {
        Some(true) => "Pass",
        Some(false) => "Fail",
        None => "Error",
    };
    let mut r = json!({
        "id": ev["id"], "name": ev["name"], "type": kind, "operator": operator,
        "value": value, "result": result,
    });
    if kind == "numeric" {
        r["measure"] = ev["measure"].clone();
        r["actual"] = actual;
    }
    r
}

// ------------------------------------------------------------------ grading by a model

/// JSON schema of the answer expected from the grading model.
pub fn grading_schema(output_schema: &Value) -> Value {
    let mut props = Map::new();
    let mut required = vec![];
    for p in output_schema.as_array().into_iter().flatten() {
        let name = p["property"].as_str().unwrap_or("").trim().to_string();
        if name.is_empty() {
            continue;
        }
        let mut one = json!({"type": p["type"].as_str().unwrap_or("string")});
        if let Some(d) = p["description"].as_str().filter(|d| !d.is_empty()) {
            one["description"] = json!(d);
        }
        if p["required"] != false {
            required.push(json!(name));
        }
        props.insert(name, one);
    }
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

/// Replaces `{question}`, `{actualOutput}` and `{expectedOutput}`; `{{` and `}}` give braces.
pub fn render(template: &str, question: &str, actual: &str, expected: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        let var = [
            ("{question}", question),
            ("{actualOutput}", actual),
            ("{expectedOutput}", expected),
        ]
        .into_iter()
        .find(|(k, _)| rest.starts_with(k));
        match var {
            Some((k, v)) => {
                out.push_str(v);
                rest = &rest[k.len()..];
            }
            None => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Fields given by the model for one evaluator, or `{"error": …}`.
pub async fn grade(
    model: &dyn ChatModel,
    ev: &Value,
    question: &str,
    actual: &str,
    expected: &str,
) -> Value {
    let schema = grading_schema(&ev["outputSchema"]);
    let prompt = render(
        ev["prompt"].as_str().unwrap_or(""),
        question,
        actual,
        expected,
    );
    let messages = vec![ChatMessage::user(prompt)];
    let cancel = CancellationToken::new();
    let answer = match crate::docstore::pipeline::ask(
        model,
        messages,
        Some(schema.clone()),
        &cancel,
    )
    .await
    {
        Ok(a) => a,
        Err(e) => return json!({"error": e.message}),
    };
    let Some(fields) = vibeflow_llm::extract_json(&answer).and_then(|v| v.as_object().cloned())
    else {
        return json!({"error": "The model did not answer in JSON"});
    };
    for k in schema["required"].as_array().into_iter().flatten() {
        let k = k.as_str().unwrap_or("");
        if !fields.contains_key(k) {
            return json!({"error": format!("The model did not give {k}")});
        }
    }
    Value::Object(fields)
}

/// Evaluators of the workspace, in the order of `ids`; deleted ones are left out.
pub async fn load(s: &AppState, workspace: &str, ids: &[String]) -> Result<Vec<Value>, ApiError> {
    let mut out = vec![];
    for id in ids {
        let q = Query::new()
            .eq("id", id.as_str())
            .eq("workspaceId", workspace);
        if let Some(r) = s.db.find_one(&schema::EVALUATOR, &q).await? {
            out.push(self::out(r));
        }
    }
    Ok(out)
}

pub fn kind(ev: &Value) -> &str {
    ev["type"].as_str().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, operator: &str, value: &str) -> Value {
        json!({"id": "e", "name": "n", "type": kind, "operator": operator, "value": value})
    }

    fn result(ev: &Value, answer: &str, metrics: Value) -> String {
        check(ev, answer, &metrics)["result"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn text_checks_ignore_case_and_edges() {
        let none = json!({});
        // CA-13-1 and CA-13-2
        assert_eq!(
            result(
                &ev("text", "ContainsAny", "paris, lyon"),
                "Je vis à Paris",
                none.clone()
            ),
            "Pass"
        );
        assert_eq!(
            result(
                &ev("text", "StartsWith", "bonjour"),
                "  Bonjour !",
                none.clone()
            ),
            "Pass"
        );
        let table = [
            ("ContainsAll", "paris, lyon", "Paris", "Fail"),
            ("ContainsAll", "paris, lyon", "Lyon et Paris", "Pass"),
            ("DoesNotContainAny", "rome, oslo", "Paris", "Pass"),
            ("DoesNotContainAny", "rome, paris", "Paris", "Fail"),
            ("DoesNotContainAll", "rome, paris", "Paris", "Pass"),
            ("DoesNotContainAll", "lyon, paris", "Paris, Lyon", "Fail"),
            ("NotStartsWith", "bonjour", "Salut", "Pass"),
            ("ContainsAny", " , ", "Paris", "Error"),
            ("Unknown", "x", "x", "Error"),
        ];
        for (op, value, answer, want) in table {
            assert_eq!(
                result(&ev("text", op, value), answer, none.clone()),
                want,
                "{op} {value} {answer}"
            );
        }
    }

    #[test]
    fn json_and_numeric_checks() {
        let none = json!({});
        // T-13-02
        assert_eq!(
            result(&ev("json", "IsValidJSON", ""), r#"{"a":1}"#, none.clone()),
            "Pass"
        );
        assert_eq!(
            result(
                &ev("json", "IsNotValidJSON", ""),
                "pas du JSON",
                none.clone()
            ),
            "Pass"
        );
        assert_eq!(
            result(&ev("json", "IsValidJSON", ""), "TRUE", none.clone()),
            "Fail"
        );
        // CA-13-3
        let mut tokens = ev("numeric", "lessThan", "500");
        tokens["measure"] = json!("totalTokens");
        let r = check(&tokens, "", &json!({"totalTokens": 620}));
        assert_eq!(
            (r["result"].as_str(), r["actual"].as_f64()),
            (Some("Fail"), Some(620.0))
        );
        assert_eq!(
            result(&tokens, "", json!({})),
            "Error",
            "no metric, no verdict"
        );
        let mut length = ev("numeric", "greaterThanOrEquals", "5");
        length["measure"] = json!("responseLength");
        assert_eq!(result(&length, "héllo", json!({})), "Pass");
        for (op, want) in [
            ("equals", "Fail"),
            ("notEquals", "Pass"),
            ("greaterThan", "Pass"),
            ("lessThanOrEquals", "Fail"),
        ] {
            let mut e = ev("numeric", op, "100");
            e["measure"] = json!("apiLatency");
            assert_eq!(result(&e, "", json!({"apiLatency": 150})), want, "{op}");
        }
    }

    #[test]
    fn prompts_and_schemas_of_the_grading_model() {
        assert_eq!(
            render(
                "Q: {question} / {actualOutput} vs {expectedOutput} {{json}} {other}",
                "q",
                "a",
                "e"
            ),
            "Q: q / a vs e {json} {other}"
        );
        let s = grading_schema(&json!([
            {"property": "score", "type": "number", "description": "0 to 1", "required": true},
            {"property": "reasoning", "type": "string", "required": false},
            {"property": " ", "type": "string"}
        ]));
        assert_eq!(s["required"], json!(["score"]));
        assert_eq!(s["properties"]["score"]["description"], "0 to 1");
        assert_eq!(s["properties"].as_object().unwrap().len(), 2);
    }

    #[test]
    fn the_fields_of_the_type_are_checked() {
        let b = |v: Value| v.as_object().cloned().unwrap();
        assert!(config("text", &b(json!({"operator": "ContainsAny", "value": "a"}))).is_ok());
        assert!(config("text", &b(json!({"operator": "ContainsAny"}))).is_err());
        assert!(
            config(
                "numeric",
                &b(json!({"measure": "llm", "operator": "equals", "value": "x"}))
            )
            .is_err()
        );
        assert!(config("llm", &b(json!({"prompt": "p", "outputSchema": []}))).is_err());
        let ok = config("llm", &b(json!({"prompt": "p", "outputSchema": [{"property": "score", "type": "number"}], "extra": 1}))).unwrap();
        assert!(!ok.contains_key("extra"));
        assert!(config("other", &Map::new()).is_err());
    }
}
