//! Tools of Amazon Web Services: values kept in DynamoDB, messages published by SNS.
//!
//! A value of DynamoDB is never replaced: each writing adds a version, in the form used by the
//! original program (`pk`: key, `sk`: time), so that both read the same tables.

use crate::{ToolEnv, arg_str, arg_u64, truncate};
use futures::{StreamExt, TryStreamExt};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use vibeflow_llm::aws::Aws;
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

pub const DYNAMODB: &str = "awsDynamoDBKVStorage";
pub const SNS: &str = "awsSNS";

/// Longest key accepted by DynamoDB.
const MAX_KEY: usize = 2048;
/// Tables whose form is checked for the list of the node.
const MAX_TABLES: usize = 500;

/// Account, region and address of the services.
struct Account {
    aws: Result<Aws, String>,
    server: String,
}

impl Account {
    fn new(config: &Map<String, Value>, secret: &Map<String, Value>, env: &ToolEnv) -> Self {
        Self {
            aws: Aws::new(config, secret).map_err(|e| e.to_string()),
            server: env.aws_api.clone().unwrap_or_default(),
        }
    }

    async fn action(&self, service: &str, target: &str, body: String) -> Result<String, String> {
        let aws = self.aws.as_ref().map_err(Clone::clone)?;
        aws.action(&self.server, service, target, body)
            .await
            .map_err(|e| e.to_string())
    }

    async fn dynamodb(&self, name: &str, body: Value) -> Result<Value, String> {
        let target = format!("DynamoDB_20120810.{name}");
        let text = self.action("dynamodb", &target, body.to_string()).await?;
        serde_json::from_str(&text).map_err(|_| "unexpected answer".into())
    }

    async fn sns(&self, action: &str, fields: &[(&str, &str)]) -> Result<String, String> {
        let mut form = format!("Action={action}&Version=2010-03-31");
        for (k, v) in fields {
            form.push_str(&format!("&{k}={}", urlencoding::encode(v)));
        }
        self.action("sns", "", form).await
    }
}

/// Contents of every tag of this name.
fn tags(xml: &str, name: &str) -> Vec<String> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    xml.split(&open)
        .skip(1)
        .filter_map(|p| p.split_once(&close))
        .map(|(v, _)| v.trim().replace("&amp;", "&"))
        .collect()
}

pub(crate) fn tool(
    node: &str,
    env: &ToolEnv,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
) -> Option<Arc<dyn Tool>> {
    let get = |k: &str| {
        let v = config.get(k).and_then(Value::as_str).unwrap_or("");
        v.trim().to_string()
    };
    let account = Account::new(config, secret, env);
    Some(match node {
        SNS => Arc::new(Publish {
            account,
            topic: get("topicArn"),
        }),
        DYNAMODB => Arc::new(Values {
            account,
            table: get("tableName"),
            prefix: get("keyPrefix"),
            read: get("operation") == "retrieve",
            max: env.max_output,
        }),
        _ => return None,
    })
}

/// Tables or topics of the account: label, value, description.
pub async fn aws_choices(
    method: &str,
    config: &Map<String, Value>,
    secret: &Map<String, Value>,
    env: &ToolEnv,
) -> Result<Vec<(String, String, String)>, String> {
    let account = Account::new(config, secret, env);
    if method == "listTopics" {
        let (mut all, mut next) = (vec![], String::new());
        loop {
            let page = [("NextToken", next.as_str())];
            let fields = if next.is_empty() { &[][..] } else { &page[..] };
            let xml = account.sns("ListTopics", fields).await?;
            for arn in tags(&xml, "TopicArn") {
                let name = arn.rsplit(':').next().unwrap_or("").to_string();
                all.push((name, arn.clone(), arn));
            }
            match tags(&xml, "NextToken").pop() {
                Some(t) if !t.is_empty() && t != next => next = t,
                _ => return Ok(all),
            }
        }
    }
    let (mut names, mut last): (Vec<String>, _) = (vec![], Value::Null);
    while names.len() < MAX_TABLES {
        let body = match &last {
            Value::Null => json!({}),
            n => json!({"ExclusiveStartTableName": n}),
        };
        let mut v = account.dynamodb("ListTables", body).await?;
        let page = v["TableNames"].as_array().into_iter().flatten();
        names.extend(page.filter_map(|n| Some(n.as_str()?.to_string())));
        last = v["LastEvaluatedTableName"].take();
        if last.is_null() {
            break;
        }
    }
    names.truncate(MAX_TABLES);
    let account = &account;
    let checks: Vec<_> = names
        .into_iter()
        .map(|name| async move {
            let body = json!({"TableName": name});
            let v = account.dynamodb("DescribeTable", body).await?;
            let has = |key: &str, kind: &str| {
                let keys = v["Table"]["KeySchema"].as_array();
                keys.into_iter()
                    .flatten()
                    .any(|k| k["AttributeName"] == key && k["KeyType"] == kind)
            };
            Ok::<_, String>((has("pk", "HASH") && has("sk", "RANGE")).then_some(name))
        })
        .collect();
    let good: Vec<Option<String>> = futures::stream::iter(checks)
        .buffered(8)
        .try_collect()
        .await?;
    let about = "Table with pk (partition) and sk (sort) keys";
    Ok(good
        .into_iter()
        .flatten()
        .map(|n| (n.clone(), n, about.to_string()))
        .collect())
}

fn error(m: impl std::fmt::Display) -> NodeError {
    NodeError::Message(format!("AWS: {m}"))
}

struct Publish {
    account: Account,
    topic: String,
}

#[async_trait::async_trait]
impl Tool for Publish {
    fn name(&self) -> String {
        "aws_sns_publish".into()
    }
    fn description(&self) -> String {
        "Publishes a message to an AWS SNS topic".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"input": {"type": "string", "description": "Text of the message"}}, "required": ["input"]})
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let message = arg_str(&args, "input");
        if self.topic.is_empty() {
            return Err(error("choose the SNS topic of the tool"));
        }
        if message.trim().is_empty() {
            return Err(error("the message is empty"));
        }
        let fields = [("TopicArn", self.topic.as_str()), ("Message", &message)];
        let xml = self.account.sns("Publish", &fields).await.map_err(error)?;
        let id = tags(&xml, "MessageId").pop().unwrap_or_default();
        Ok(format!(
            "Successfully published message to SNS topic. MessageId: {id}"
        ))
    }
}

struct Values {
    account: Account,
    table: String,
    prefix: String,
    read: bool,
    max: usize,
}

impl Values {
    async fn store(&self, key: &str, full: &str, value: &str) -> Result<String, String> {
        let now = chrono::Utc::now();
        let date = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let item = json!({
            "pk": {"S": full}, "sk": {"S": now.timestamp_millis().to_string()},
            "value": {"S": value}, "timestamp": {"S": date},
        });
        let body = json!({"TableName": self.table, "Item": item});
        self.account.dynamodb("PutItem", body).await?;
        Ok(format!(
            "Successfully stored value with key \"{key}\" at {date}"
        ))
    }

    async fn retrieve(&self, full: &str, version: usize) -> Result<String, String> {
        let body = json!({
            "TableName": self.table,
            "KeyConditionExpression": "pk = :pk",
            "ExpressionAttributeValues": {":pk": {"S": full}},
            // The newest first.
            "ScanIndexForward": false,
            "Limit": version,
        });
        let v = self.account.dynamodb("Query", body).await?;
        let item = &v["Items"][version - 1];
        let time = [&item["timestamp"]["S"], &item["sk"]["S"]];
        let time = time.into_iter().find(|t| t.is_string());
        Ok(json!({"value": item["value"]["S"], "timestamp": time}).to_string())
    }
}

#[async_trait::async_trait]
impl Tool for Values {
    fn name(&self) -> String {
        match self.read {
            true => "dynamodb_kv_retrieve",
            false => "dynamodb_kv_store",
        }
        .into()
    }
    fn description(&self) -> String {
        match self.read {
            true => "Reads the text kept under a key in DynamoDB. Gives a JSON object with the value and its date. Older versions can be asked (1 = latest, 2 = the one before...).",
            false => "Keeps a text under a key in DynamoDB. The previous versions stay available.",
        }
        .into()
    }
    fn schema(&self) -> Value {
        let mut s = json!({"type": "object", "properties": {"key": {"type": "string", "description": "Key of the value"}}, "required": ["key"]});
        if self.read {
            s["properties"]["nthLatest"] = json!({"type": "string", "description": "Version to read: \"1\" for the latest (default), \"2\" for the one before..."});
        } else {
            s["properties"]["value"] = json!({"type": "string", "description": "Text to keep"});
            s["required"] = json!(["key", "value"]);
        }
        s
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let key = arg_str(&args, "key");
        if self.table.is_empty() {
            return Err(error("choose the DynamoDB table of the tool"));
        }
        if key.trim().is_empty() {
            return Err(error("the key is empty"));
        }
        let full = match self.prefix.is_empty() {
            true => key.clone(),
            false => format!("{}#{key}", self.prefix),
        };
        if full.len() > MAX_KEY {
            return Err(error(format!("the key is longer than {MAX_KEY} bytes")));
        }
        let done = if self.read {
            let version = arg_u64(&args, "nthLatest").unwrap_or(1).clamp(1, 1000);
            self.retrieve(&full, version as usize).await
        } else {
            self.store(&key, &full, &arg_str(&args, "value")).await
        };
        done.map(|t| truncate(t, self.max)).map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::http::{HeaderMap, StatusCode};
    use std::sync::Mutex;

    type Log = Arc<Mutex<Vec<(String, String, HeaderMap)>>>;

    /// Plays DynamoDB and SNS.
    async fn server() -> (String, Log) {
        let log = Log::default();
        let calls = log.clone();
        let app = Router::new().fallback(async move |h: HeaderMap, b: String| {
            let target = h.get("x-amz-target").map_or("", |v| v.to_str().unwrap());
            let action = target.rsplit('.').next().unwrap_or("").to_string();
            calls.lock().unwrap().push((action.clone(), b.clone(), h));
            let json: Value = serde_json::from_str(&b).unwrap_or_default();
            let item = |v: &str| json!({"value": {"S": v}, "timestamp": {"S": format!("date of {v}")}});
            let answer = match action.as_str() {
                "ListTables" if json["ExclusiveStartTableName"].is_null() => {
                    json!({"TableNames": ["good", "other"], "LastEvaluatedTableName": "other"})
                }
                "ListTables" => json!({"TableNames": ["good2"]}),
                "DescribeTable" => {
                    let range = if json["TableName"] == "other" { "date" } else { "sk" };
                    json!({"Table": {"KeySchema": [{"AttributeName": "pk", "KeyType": "HASH"}, {"AttributeName": range, "KeyType": "RANGE"}]}})
                }
                "Query" => json!({"Items": [item("new"), item("old")]}),
                "PutItem" if json["TableName"] == "gone" => {
                    return (StatusCode::BAD_REQUEST, json!({"__type": "x#ResourceNotFoundException", "message": "Requested resource not found"}).to_string());
                }
                "PutItem" => json!({}),
                _ if b.contains("Action=ListTopics") && !b.contains("NextToken") => {
                    return (StatusCode::OK, "<R><TopicArn>arn:aws:sns:eu-west-3:1:news</TopicArn><NextToken>a&amp;b</NextToken></R>".into());
                }
                _ if b.contains("Action=ListTopics") => {
                    return (StatusCode::OK, "<R><TopicArn>arn:aws:sns:eu-west-3:1:alerts</TopicArn></R>".into());
                }
                _ if b.contains("forbidden") => {
                    return (StatusCode::FORBIDDEN, "<E><Message>not authorized to perform SNS:Publish</Message></E>".into());
                }
                _ => return (StatusCode::OK, "<R><MessageId>m-1</MessageId></R>".into()),
            };
            (StatusCode::OK, answer.to_string())
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        (url, log)
    }

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn keys() -> Map<String, Value> {
        map(json!({"awsKey": "AKID", "awsSecret": "hidden"}))
    }

    fn env(url: &str) -> ToolEnv {
        let mut e = ToolEnv::new(std::env::temp_dir());
        e.aws_api = Some(url.into());
        e
    }

    async fn call(t: &Arc<dyn Tool>, args: Value) -> Result<String, String> {
        let ctx = ToolCallContext {
            chat_id: "c".into(),
            session_id: "s".into(),
            flow_id: "f".into(),
            input: String::new(),
            state: Default::default(),
            project_dir: None,
            cancel: Default::default(),
            artifacts: Default::default(),
            sink: std::sync::Arc::new(vibeflow_node_api::runtime::NullSink),
        };
        t.call(args, &ctx).await.map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn values_of_dynamodb() {
        let (url, log) = server().await;
        let make = |v: Value| tool(DYNAMODB, &env(&url), &map(v), &keys()).unwrap();
        let store = make(
            json!({"region": "eu-west-3", "tableName": "good", "keyPrefix": "app", "operation": "store"}),
        );
        assert_eq!(store.name(), "dynamodb_kv_store");
        let said = call(&store, json!({"key": "city", "value": "Lyon"})).await;
        assert!(said.unwrap().contains("key \"city\""));
        let (action, body, head) = log.lock().unwrap().pop().unwrap();
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(action, "PutItem");
        assert_eq!(body["Item"]["pk"]["S"], "app#city");
        assert_eq!(body["Item"]["value"]["S"], "Lyon");
        let auth = head["authorization"].to_str().unwrap();
        assert!(auth.contains("/eu-west-3/dynamodb/aws4_request"), "{auth}");
        assert!(
            auth.contains("SignedHeaders=host;x-amz-date;x-amz-target"),
            "{auth}"
        );
        assert_eq!(head["content-type"], "application/x-amz-json-1.0");

        let read = make(json!({"tableName": "good", "operation": "retrieve"}));
        assert_eq!(read.name(), "dynamodb_kv_retrieve");
        let said = call(&read, json!({"key": "city"})).await.unwrap();
        assert_eq!(said, r#"{"value":"new","timestamp":"date of new"}"#);
        let said = call(&read, json!({"key": "city", "nthLatest": "2"})).await;
        assert!(said.unwrap().contains("old"));
        let said = call(&read, json!({"key": "city", "nthLatest": "3"})).await;
        assert_eq!(said.unwrap(), r#"{"value":null,"timestamp":null}"#);

        let e = call(&read, json!({"key": " "})).await.unwrap_err();
        assert!(e.contains("empty"), "{e}");
        let gone = make(json!({"tableName": "gone"}));
        let e = call(&gone, json!({"key": "a", "value": "b"}))
            .await
            .unwrap_err();
        assert!(e.contains("Requested resource not found"), "{e}");
        assert!(!e.contains("hidden"), "{e}");
        let none = tool(
            DYNAMODB,
            &env(&url),
            &map(json!({"tableName": "good"})),
            &Map::new(),
        );
        let e = call(&none.unwrap(), json!({"key": "a"})).await.unwrap_err();
        assert!(e.contains("credential"), "{e}");
    }

    #[tokio::test]
    async fn messages_of_sns() {
        let (url, log) = server().await;
        let topic = "arn:aws:sns:eu-west-3:1:news";
        let c = map(json!({"topicArn": topic}));
        let t = tool(SNS, &env(&url), &c, &keys()).unwrap();
        let said = call(&t, json!({"input": "Hello & bye"})).await.unwrap();
        assert!(said.ends_with("MessageId: m-1"), "{said}");
        let (_, body, head) = log.lock().unwrap().pop().unwrap();
        assert!(
            body.contains(
                "TopicArn=arn%3Aaws%3Asns%3Aeu-west-3%3A1%3Anews&Message=Hello%20%26%20bye"
            ),
            "{body}"
        );
        assert_eq!(head["content-type"], "application/x-www-form-urlencoded");
        let e = call(&t, json!({"input": "forbidden"})).await.unwrap_err();
        assert!(e.contains("not authorized to perform"), "{e}");
        let t = tool(SNS, &env(&url), &Map::new(), &keys()).unwrap();
        assert!(
            call(&t, json!({"input": "x"}))
                .await
                .unwrap_err()
                .contains("choose")
        );
    }

    #[tokio::test]
    async fn choices() {
        let (url, _) = server().await;
        let of = async |m: &str| -> Vec<String> {
            let all = aws_choices(m, &Map::new(), &keys(), &env(&url))
                .await
                .unwrap();
            all.into_iter().map(|c| c.0).collect()
        };
        assert_eq!(of("listTables").await, ["good", "good2"]);
        assert_eq!(of("listTopics").await, ["news", "alerts"]);
    }
}
