//! Datasets, evaluators and evaluations (`FONCTIONNALITES/12…14`).

use super::{App, chat_flow, chat_start};
use axum::http::Method;
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

fn csv(text: &str) -> String {
    format!(
        "data:text/csv;base64,{},filename:rows.csv",
        base64::engine::general_purpose::STANDARD.encode(text)
    )
}

/// A text column that holds JSON.
fn col(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}")),
        other => other.clone(),
    }
}

fn inputs(d: &Value) -> Vec<String> {
    d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["input"].as_str().unwrap().to_string())
        .collect()
}

async fn dataset(a: &App, name: &str, rows: &[&str]) -> String {
    let text: String = rows.iter().map(|r| format!("{r},expected {r}\n")).collect();
    let d = a
        .ok(
            Method::POST,
            "/datasets/set",
            json!({"name": name, "csvFile": csv(&text), "firstRowHeaders": false}),
        )
        .await;
    d["id"].as_str().unwrap().to_string()
}

async fn named_flow(a: &App, name: &str, reply: &str) -> String {
    let id = a.flow(chat_flow(reply, 0, chat_start())).await;
    a.ok(
        Method::PUT,
        &format!("/chatflows/{id}"),
        json!({"name": name}),
    )
    .await;
    id
}

async fn evaluator(a: &App, body: Value) -> String {
    a.ok(Method::POST, "/evaluators", body).await["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The evaluation once its run is over.
async fn finished(a: &App, id: &str) -> Value {
    for _ in 0..400 {
        let e = a.get(&format!("/evaluations/{id}")).await;
        if e["status"] != "pending" {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the evaluation {id} did not finish");
}

#[tokio::test]
async fn datasets_are_imported_ordered_and_dated() {
    let a = App::new().await;
    // CA-12-4, adapted: the feature is offered by this edition.
    assert_eq!(a.get("/datasets").await, json!([]));
    // CA-12-1 and CA-12-2: a header skipped, two columns read out of four.
    let d = a
        .ok(
            Method::POST,
            "/datasets/set",
            json!({"name": "Capitals", "description": "Questions", "firstRowHeaders": true,
                   "csvFile": csv("question,answer,note,more\nFrance,Paris,x,y\nItaly,Rome,x,y\n")}),
        )
        .await;
    let id = d["id"].as_str().unwrap().to_string();
    let detail = a.get(&format!("/datasets/set/{id}")).await;
    assert_eq!(
        (detail["total"].as_i64(), inputs(&detail)),
        (Some(2), vec!["France".to_string(), "Italy".into()])
    );
    assert_eq!(detail["rows"][1]["output"], "Rome");
    let listed = a.get("/datasets?page=1&limit=10").await;
    assert_eq!(
        (
            listed["total"].as_i64(),
            listed["data"][0]["rowCount"].as_i64()
        ),
        (Some(1), Some(2))
    );

    // T-12-01: a row added by hand goes after the last one.
    let before = a.get(&format!("/datasets/set/{id}")).await["updatedDate"].clone();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let row = a
        .ok(
            Method::POST,
            "/datasets/rows",
            json!({"datasetId": id, "input": "Spain", "output": "Madrid"}),
        )
        .await;
    assert_eq!(row["sequenceNo"], 2);
    let after = a.get(&format!("/datasets/set/{id}")).await["updatedDate"].clone();
    assert!(
        after.as_str() > before.as_str(),
        "RG-12-3: {before} {after}"
    );
    assert_eq!(
        a.req(
            Method::POST,
            "/datasets/rows",
            json!({"datasetId": id, "input": "x"})
        )
        .await
        .status,
        400
    );
    // T-12-03: a file added to a dataset goes at the end.
    a.ok(
        Method::POST,
        "/datasets/rows",
        json!({"datasetId": id, "csvFile": csv("Peru,Lima\nChile,Santiago\n"), "firstRowHeaders": false}),
    )
    .await;
    let detail = a.get(&format!("/datasets/set/{id}")).await;
    assert_eq!(
        inputs(&detail),
        ["France", "Italy", "Spain", "Peru", "Chile"]
    );
    let page = a.get(&format!("/datasets/set/{id}?page=2&limit=2")).await;
    assert_eq!(
        (inputs(&page), page["total"].as_i64()),
        (vec!["Spain".to_string(), "Peru".into()], Some(5))
    );

    // CA-12-3: the last row moved to the top stays there.
    let rows = detail["rows"].as_array().unwrap();
    let mut order: Vec<Value> = vec![json!({"id": rows[4]["id"], "sequenceNo": 0})];
    for (i, r) in rows[..4].iter().enumerate() {
        order.push(json!({"id": r["id"], "sequenceNo": i + 1}));
    }
    let r = a
        .ok(
            Method::POST,
            "/datasets/reorder",
            json!({"datasetId": id, "rows": order}),
        )
        .await;
    assert_eq!(r["message"], "Dataset row reordered successfully");
    let detail = a.get(&format!("/datasets/set/{id}")).await;
    assert_eq!(inputs(&detail)[0], "Chile");
    let other = dataset(&a, "Other", &["a"]).await;
    let foreign = a.get(&format!("/datasets/set/{other}")).await["rows"][0]["id"].clone();
    let r = a
        .req(
            Method::POST,
            "/datasets/reorder",
            json!({"datasetId": id, "rows": [{"id": foreign, "sequenceNo": 9}]}),
        )
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["message"].clone()),
        (
            404,
            json!(format!(
                "Dataset Row {} not found",
                foreign.as_str().unwrap()
            ))
        )
    );

    // T-12-02: two rows deleted at once.
    let ids = [
        detail["rows"][0]["id"].clone(),
        detail["rows"][1]["id"].clone(),
    ];
    assert_eq!(
        a.ok(Method::PATCH, "/datasets/rows", json!({"ids": ids}))
            .await["affected"],
        2
    );
    let row = detail["rows"][2]["id"].as_str().unwrap().to_string();
    a.ok(
        Method::PUT,
        &format!("/datasets/rows/{row}"),
        json!({"output": "Roma"}),
    )
    .await;
    let detail = a.get(&format!("/datasets/set/{id}")).await;
    assert_eq!(
        (
            detail["total"].as_i64(),
            detail["rows"][0]["output"].clone()
        ),
        (Some(3), json!("Roma"))
    );
    let r = a
        .req(
            Method::POST,
            "/datasets/set",
            json!({"name": "Bad", "csvFile": "data:text/csv;base64,%%"}),
        )
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(
        a.get("/datasets").await.as_array().unwrap().len(),
        2,
        "a refused file leaves no dataset"
    );

    a.ok(
        Method::PUT,
        &format!("/datasets/set/{id}"),
        json!({"name": "Capitals 2"}),
    )
    .await;
    a.ok(Method::DELETE, &format!("/datasets/set/{id}"), Value::Null)
        .await;
    let r = a
        .req(Method::GET, &format!("/datasets/set/{id}"), Value::Null)
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["message"].clone()),
        (404, json!(format!("Dataset {id} not found")))
    );
}

#[tokio::test]
async fn evaluators_keep_the_fields_of_their_type() {
    let a = App::new().await;
    let e = a
        .ok(Method::POST, "/evaluators", json!({"name": "Mentions Paris", "type": "text", "operator": "ContainsAny", "value": "paris, lyon"}))
        .await;
    assert_eq!(
        (e["operator"].clone(), e["value"].clone()),
        (json!("ContainsAny"), json!("paris, lyon"))
    );
    assert!(e.get("config").is_none(), "{e}");
    let id = e["id"].as_str().unwrap();
    let e = a
        .ok(
            Method::PUT,
            &format!("/evaluators/{id}"),
            json!({"name": "Paris"}),
        )
        .await;
    assert_eq!(
        (e["name"].clone(), e["operator"].clone()),
        (json!("Paris"), json!("ContainsAny"))
    );
    for bad in [
        json!({"name": "x", "type": "text", "operator": "ContainsAny"}),
        json!({"name": "x", "type": "numeric", "measure": "totalTokens", "operator": "lessThan", "value": "many"}),
        json!({"name": "x", "type": "llm", "prompt": "Grade {actualOutput}", "outputSchema": []}),
        json!({"name": "x", "type": "other"}),
    ] {
        assert_eq!(
            a.req(Method::POST, "/evaluators", bad.clone()).await.status,
            400,
            "{bad}"
        );
    }
    let page = a.get("/evaluators?page=1&limit=5").await;
    assert_eq!(
        (page["total"].as_i64(), page["data"][0]["value"].clone()),
        (Some(1), json!("paris, lyon"))
    );
    a.ok(Method::DELETE, &format!("/evaluators/{id}"), Value::Null)
        .await;
    assert_eq!(
        a.req(Method::GET, &format!("/evaluators/{id}"), Value::Null)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn an_evaluation_runs_every_row_on_every_flow() {
    let a = App::new().await;
    let ds = dataset(&a, "Greetings", &["hello", "bonjour", "hola"]).await;
    let (f1, f2) = (
        named_flow(&a, "First", "").await,
        named_flow(&a, "Second", "").await,
    );
    let echo = evaluator(
        &a,
        json!({"name": "Echoes", "type": "text", "operator": "StartsWith", "value": "echo"}),
    )
    .await;
    let short = evaluator(&a, json!({"name": "Few tokens", "type": "numeric", "measure": "totalTokens", "operator": "lessThan", "value": "1"})).await;
    let r = a
        .req(Method::POST, "/evaluations", json!({"name": "Smoke", "datasetId": ds, "chatflowId": [f1], "selectedSimpleEvaluators": "not a list"}))
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["message"].clone()),
        (400, json!("selectedSimpleEvaluators must be a valid array"))
    );
    let e = a
        .ok(
            Method::POST,
            "/evaluations",
            json!({"name": "Smoke", "datasetId": ds, "datasetName": "Greetings",
                   "chatflowId": json!([f1, f2]).to_string(), "chatflowName": "[]", "chatflowType": "[\"Agentflow v2\"]",
                   "selectedSimpleEvaluators": [echo, short], "evaluationType": "benchmarking", "datasetAsOneConversation": false}),
        )
        .await;
    assert_eq!(
        (e["status"].clone(), e["evaluationType"].clone()),
        (json!("pending"), json!("benchmarking"))
    );
    let id = e["id"].as_str().unwrap().to_string();
    let e = finished(&a, &id).await;
    assert_eq!(e["status"], "completed", "{e}");
    assert_eq!(col(&e["chatflowName"]), json!(["First", "Second"]));
    // CA-14-1: three runs, two answers each.
    let rows = e["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["input"], "bonjour");
    assert_eq!(rows[1]["expectedOutput"], "expected bonjour");
    assert_eq!(
        col(&rows[1]["actualOutput"]),
        json!(["Echo: bonjour", "Echo: bonjour"])
    );
    let metrics = col(&rows[0]["metrics"]);
    assert!(
        metrics[0]["apiLatency"].is_u64() && metrics[1]["totalTokens"].as_u64() > Some(0),
        "{metrics}"
    );
    assert_eq!(metrics[0]["nested_metrics"][0]["model"], "", "{metrics}");
    let checks = col(&rows[2]["evaluators"]);
    assert_eq!(
        (
            checks[0][0]["result"].clone(),
            checks[0][1]["result"].clone()
        ),
        (json!("Pass"), json!("Fail"))
    );
    assert_eq!(col(&rows[0]["errors"]), json!(["", ""]));
    let avg = col(&e["average_metrics"]);
    assert_eq!(
        (
            avg["totalRuns"].as_u64(),
            avg["passPcnt"].as_f64(),
            avg["passCount"].as_u64()
        ),
        (Some(6), Some(50.0), Some(6))
    );
    // The answers stay out of the conversations of the flows.
    assert_eq!(a.get(&format!("/chatmessage/{f1}")).await, json!([]));

    let outdated = a.get(&format!("/evaluations/is-outdated/{id}")).await;
    assert_eq!(outdated["isOutdated"], false, "{outdated}");
    // CA-14-3: a changed dataset makes the results outdated.
    tokio::time::sleep(Duration::from_millis(5)).await;
    a.ok(
        Method::POST,
        "/datasets/rows",
        json!({"datasetId": ds, "input": "ciao", "output": "expected ciao"}),
    )
    .await;
    let outdated = a.get(&format!("/evaluations/is-outdated/{id}")).await;
    assert_eq!(
        (
            outdated["isOutdated"].clone(),
            outdated["dataset"]["name"].clone()
        ),
        (json!(true), json!("Greetings"))
    );

    // CA-14-4: a re-run is a new version of the same name.
    let again = a
        .ok(
            Method::POST,
            &format!("/evaluations/run-again/{id}"),
            Value::Null,
        )
        .await;
    let id2 = again["id"].as_str().unwrap().to_string();
    let e2 = finished(&a, &id2).await;
    assert_eq!(
        (
            e2["rows"].as_array().unwrap().len(),
            e2["versionNo"].as_u64(),
            e2["versionCount"].as_u64()
        ),
        (4, Some(2), Some(2))
    );
    let versions = a.get(&format!("/evaluations/versions/{id}")).await["versions"].clone();
    assert_eq!(
        (versions[0]["id"].clone(), versions[1]["version"].clone()),
        (json!(id), json!(2))
    );
    let list = a.get("/evaluations?page=1&limit=10").await;
    assert_eq!(list["total"], 1);
    assert_eq!(
        (
            list["data"][0]["id"].clone(),
            list["data"][0]["latestEval"].clone(),
            list["data"][0]["version"].clone()
        ),
        (json!(id2), json!(true), json!(2))
    );
    assert_eq!(list["data"][1]["latestEval"], false);

    // T-14-01: a deleted flow is an error that forbids a re-run.
    a.ok(Method::DELETE, &format!("/chatflows/{f2}"), Value::Null)
        .await;
    let outdated = a.get(&format!("/evaluations/is-outdated/{id2}")).await;
    assert_eq!(
        outdated["errors"][0]["message"], "Flow Second not found",
        "{outdated}"
    );
    assert_eq!(
        a.req(
            Method::POST,
            &format!("/evaluations/run-again/{id2}"),
            Value::Null
        )
        .await
        .status,
        400
    );

    // T-14-03: deleting from the grouped list removes every version and its runs.
    let r = a
        .ok(
            Method::PATCH,
            "/evaluations",
            json!({"ids": [id2], "isDeleteAllVersion": true}),
        )
        .await;
    assert_eq!(r["affected"], 2);
    assert_eq!(a.get("/evaluations").await["total"], 0);
    assert_eq!(
        a.req(Method::GET, &format!("/evaluations/{id}"), Value::Null)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn one_conversation_failures_and_protected_flows() {
    let a = App::new().await;
    let ds = dataset(&a, "Talk", &["one", "two", "three"]).await;
    let flow = named_flow(
        &a,
        "Talker",
        "IF boom\nFAIL\n---\nfirst\n---\nsecond\n---\nthird",
    )
    .await;
    // CA-14-5: a flow protected by an API key is evaluated without the key.
    let keys = a
        .ok(
            Method::POST,
            "/apikey",
            json!({"keyName": "k", "permissions": ["agentflows:view"]}),
        )
        .await;
    a.ok(
        Method::PUT,
        &format!("/chatflows/{flow}"),
        json!({"apikeyid": keys[0]["id"]}),
    )
    .await;
    let run = |together: bool, ds: String| json!({"name": format!("Talk {together}"), "datasetId": ds, "chatflowId": [flow], "selectedSimpleEvaluators": [], "datasetAsOneConversation": together});
    // CA-14-2: one conversation keeps the memory from a row to the next.
    let e = a
        .ok(Method::POST, "/evaluations", run(true, ds.clone()))
        .await;
    let e = finished(&a, e["id"].as_str().unwrap()).await;
    assert_eq!(e["status"], "completed", "{e}");
    let answers: Vec<Value> = e["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| col(&r["actualOutput"])[0].clone())
        .collect();
    assert_eq!(answers, [json!("first"), json!("second"), json!("third")]);
    assert_eq!(
        col(&e["average_metrics"])["passPcnt"],
        json!(-1.0),
        "no evaluator"
    );
    let e = a
        .ok(Method::POST, "/evaluations", run(false, ds.clone()))
        .await;
    let e = finished(&a, e["id"].as_str().unwrap()).await;
    let answers: Vec<Value> = e["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| col(&r["actualOutput"])[0].clone())
        .collect();
    assert_eq!(answers, [json!("first"), json!("first"), json!("first")]);

    // T-14-04: a row that fails marks the evaluation, the others are kept.
    let bad = dataset(&a, "Boom", &["fine", "boom", "fine again"]).await;
    let e = a.ok(Method::POST, "/evaluations", run(false, bad)).await;
    let e = finished(&a, e["id"].as_str().unwrap()).await;
    assert_eq!(e["status"], "error");
    let rows = e["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        col(&rows[1]["errors"])[0]
            .as_str()
            .unwrap()
            .contains("simulated failure"),
        "{}",
        rows[1]["errors"]
    );
    assert_eq!(col(&rows[2]["actualOutput"]), json!(["first"]));
    assert_eq!(col(&e["average_metrics"])["error"], "1 of 3 runs failed");
    // The last two share a name: they are two versions of one evaluation.
    let list = a.get("/evaluations").await;
    assert_eq!(
        (
            list["total"].as_u64(),
            list["data"].as_array().unwrap().len()
        ),
        (Some(2), 3)
    );
}

#[tokio::test]
async fn a_model_grades_the_answers() {
    let a = App::new().await;
    let ds = dataset(&a, "Facts", &["sky"]).await;
    let flow = named_flow(&a, "Facts", "The sky is blue").await;
    // CA-13-4: a hallucination grader answers with a score and a reason.
    let grader = evaluator(
        &a,
        json!({"name": "Hallucination", "type": "llm", "prompt": "Question: {question}\nAnswer: {actualOutput}\nReference: {expectedOutput}",
               "outputSchema": [
                   {"property": "score", "type": "number", "description": "0 to 1", "required": true},
                   {"property": "reasoning", "type": "string", "description": "one sentence", "required": true}
               ]}),
    )
    .await;
    let text = evaluator(
        &a,
        json!({"name": "Blue", "type": "text", "operator": "ContainsAny", "value": "blue"}),
    )
    .await;
    let body = json!({"name": "Graded", "datasetId": ds, "chatflowId": [flow], "selectedSimpleEvaluators": [grader]});
    assert_eq!(
        a.req(Method::POST, "/evaluations", body).await.status,
        400,
        "a grader is not a simple evaluator"
    );
    let body = json!({"name": "Graded", "datasetId": ds, "chatflowId": [flow], "selectedSimpleEvaluators": [text], "selectedLLMEvaluators": [grader]});
    assert_eq!(
        a.req(Method::POST, "/evaluations", body.clone())
            .await
            .status,
        400,
        "no grading model"
    );
    assert!(a.get("/evaluations/models").await.is_array());
    let mut body = body;
    body["llmConfig"] = json!({"name": "vibeflowMockChat", "config": {}});
    let e = a.ok(Method::POST, "/evaluations", body).await;
    assert_eq!(e["evaluationType"], "llm");
    let e = finished(&a, e["id"].as_str().unwrap()).await;
    assert_eq!(e["status"], "completed", "{e}");
    // T-14-02: a score for each answer.
    let graded = col(&e["rows"][0]["llmEvaluators"]);
    assert!(graded[0]["Hallucination"]["score"].is_number(), "{graded}");
    assert!(
        graded[0]["Hallucination"]["reasoning"].is_string(),
        "{graded}"
    );
    assert_eq!(col(&e["rows"][0]["evaluators"])[0][0]["result"], "Pass");
    let config = col(&e["additionalConfig"]);
    assert_eq!(config["llmConfig"]["llm"], "vibeflowMockChat");
}
