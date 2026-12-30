//! Node catalogue, asynchronous options, custom tools and local marketplace.

use crate::auth::User;
use crate::browser::{self, WEB_BROWSER};
use crate::custom_tools;
use crate::crud::{Qs, deleted, list, owned, paging, required, strip_protected};
use crate::error::{ApiError, ApiResult};
use crate::predict::workspace_variables;
use crate::services::{HostServices, credential_data};
use crate::state::{AppState, MarketplaceAssets, obj};
use crate::workspaces;
use axum::Json;
use axum::extract::{Path, Query as Params, State};
use serde_json::{Map, Value, json};
use vibeflow_db::{Query, json_col, schema, str_col};
use vibeflow_flow_model::FlowData;
use vibeflow_llm::providers::{ProviderKind, provider_for};
use vibeflow_node_api::runtime::{CancellationToken, RuntimeServices, ToolSelection};

pub const FLOW_ANY: &str = "agentflows:view,agentflows:create,agentflows:update,chatflows:view,chatflows:create,chatflows:update";
pub const DEFAULT_FLOW: &str = "DEFAULT OLLAMA AGENT";

// ------------------------------------------------------------------ nodes

pub async fn nodes(State(s): State<AppState>, user: User) -> ApiResult {
    user.need(FLOW_ANY)?;
    Ok(Json(json!(s.nodes)))
}

pub async fn node(State(s): State<AppState>, user: User, Path(name): Path<String>) -> ApiResult {
    user.need(FLOW_ANY)?;
    s.node(&name)
        .map(|n| Json(json!(n)))
        .ok_or_else(|| ApiError::not_found(format!("Node {name} not found")))
}

pub async fn nodes_by_category(
    State(s): State<AppState>,
    user: User,
    Path(category): Path<String>,
) -> ApiResult {
    user.need(FLOW_ANY)?;
    Ok(Json(json!(
        s.nodes
            .iter()
            .filter(|n| n.category == category)
            .collect::<Vec<_>>()
    )))
}

pub async fn credential_types(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("credentials:view,credentials:create,credentials:update")?;
    Ok(Json(json!(s.credentials)))
}

pub async fn credential_type(
    State(s): State<AppState>,
    user: User,
    Path(names): Path<String>,
) -> ApiResult {
    user.need("credentials:view,credentials:create,credentials:update")?;
    let found: Vec<_> = names
        .split("&amp;")
        .flat_map(|n| n.split('&'))
        .filter_map(|n| s.credentials.iter().find(|c| c.name == n))
        .collect();
    match found.as_slice() {
        [] => Err(ApiError::not_found(format!("Credential {names} not found"))),
        [one] => Ok(Json(json!(one))),
        many => Ok(Json(json!(many))),
    }
}

// ------------------------------------------------------------------ asynchronous options

fn option(label: &str, name: &str, description: &str) -> Value {
    json!({"label": label, "name": name, "description": description})
}

/// `POST /node-load-method/:name` — body: node data + `loadMethod`, `previousNodes`, `credential`.
pub async fn load_method(
    State(s): State<AppState>,
    user: User,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult {
    let node = s.node(&name);
    let loader = node.is_some_and(|n| n.category == "Document Loaders");
    user.need(if loader {
        crate::docstore::PROCESS
    } else {
        FLOW_ANY
    })?;
    let node = node.ok_or_else(|| ApiError::not_found(format!("Node {name} not found")))?;
    let method = body["loadMethod"].as_str().unwrap_or("");
    let inputs = body["inputs"].as_object().cloned().unwrap_or_default();
    let by_category = |cat: &str| -> Vec<Value> {
        s.nodes.iter().filter(|n| n.category == cat && n.supported).map(|n| json!({"label": n.label, "name": n.name, "description": n.description, "imageSrc": n.icon})).collect()
    };
    let out: Vec<Value> = match method {
        "listModels" if node.category == "Agent Flows" || name == WEB_BROWSER => {
            by_category("Chat Models")
        }
        "listModels" => {
            let cred = body["credential"]
                .as_str()
                .or_else(|| inputs.get("FLOWISE_CREDENTIAL_ID").and_then(Value::as_str))
                .filter(|c| !c.is_empty());
            let data = match cred {
                Some(id) => credential_data(&s, user.ws(), id)
                    .await
                    .map_err(|e| ApiError::bad_request(e.to_string()))?,
                None => Map::new(),
            };
            provider_models(&name, &inputs, &data)
                .await
                .map_err(ApiError::bad_request)?
                .iter()
                .map(|m| option(m, m, ""))
                .collect()
        }
        "listTools" => {
            let mut v = by_category("Tools");
            // An agent has its own list of MCP servers; a Tool node has a single list.
            if node.name == "toolAgentflow" {
                v.extend(by_category(crate::mcp::CATEGORY));
            }
            if node.name == "agentAgentflow" || node.name == "toolAgentflow" {
                for t in
                    s.db.find(
                        &schema::TOOL,
                        &Query::new()
                            .eq("workspaceId", user.ws())
                            .order("name", false),
                    )
                    .await?
                {
                    v.push(option(
                        str_col(&t, "name"),
                        &format!("customTool:{}", str_col(&t, "id")),
                        str_col(&t, "description"),
                    ));
                }
            }
            v
        }
        "listMcpServers" => by_category(crate::mcp::CATEGORY),
        "listActions" if node.category == crate::mcp::CATEGORY => {
            crate::mcp::list_actions(&s, &user, &name, &inputs).await?
        }
        "listApps" | "listConnections" | "listActions"
            if name == vibeflow_tools_native::COMPOSIO =>
        {
            let id = body["credential"]
                .as_str()
                .or_else(|| inputs.get("FLOWISE_CREDENTIAL_ID").and_then(Value::as_str))
                .filter(|c| !c.is_empty())
                .ok_or_else(|| ApiError::bad_request("Choose a credential first"))?;
            let secret = credential_data(&s, user.ws(), id)
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            vibeflow_tools_native::composio_choices(method, &inputs, &secret, &s.tool_env)
                .await
                .map_err(|e| ApiError::bad_request(format!("Composio: {e}")))?
                .iter()
                .map(|(label, id, about)| option(label, id, about))
                .collect()
        }
        "listTables" | "listTopics"
            if [vibeflow_tools_native::DYNAMODB, vibeflow_tools_native::SNS]
                .contains(&name.as_str()) =>
        {
            let id = body["credential"]
                .as_str()
                .or_else(|| inputs.get("FLOWISE_CREDENTIAL_ID").and_then(Value::as_str))
                .filter(|c| !c.is_empty())
                .ok_or_else(|| ApiError::bad_request("Choose a credential first"))?;
            let secret = credential_data(&s, user.ws(), id)
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            vibeflow_tools_native::aws_choices(method, &inputs, &secret, &s.tool_env)
                .await
                .map_err(|e| ApiError::bad_request(format!("AWS: {e}")))?
                .iter()
                .map(|(label, id, about)| option(label, id, about))
                .collect()
        }
        "listServers" | "listEndpoints" if name == vibeflow_tools_native::OPENAPI => {
            // The server reads the link itself.
            user.need("agentflows:create,agentflows:update")?;
            let mut inputs = inputs;
            // During a run, the engine has already replaced the variables.
            if let Some(Value::String(link)) = inputs.get_mut("openApiLink") {
                for (k, v) in &workspace_variables(&s, user.ws()).await? {
                    let v = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                    *link = link.replace(&format!("{{{{$vars.{k}}}}}"), &v);
                }
            }
            let file = vibeflow_tools_native::OpenApiDocument::read(&inputs)
                .await
                .map_err(ApiError::bad_request)?;
            if method == "listServers" {
                let all = file.servers.iter();
                all.map(|(url, about)| option(url, url, about)).collect()
            } else {
                let all = file.list().into_iter();
                all.map(|o| option(&o.name, &o.name, &o.description))
                    .collect()
            }
        }
        "listServers" => crate::mcp::list_servers(&s, &user).await?,
        "listEmbeddings" => by_category("Embeddings"),
        "listFlows" => {
            let flows =
                s.db.find(
                    &schema::CHAT_FLOW,
                    &Query::new()
                        .eq("workspaceId", user.ws())
                        .eq("type", "AGENTFLOW")
                        .order("name", false),
                )
                .await?;
            flows
                .iter()
                .map(|f| option(str_col(f, "name"), str_col(f, "id"), "Agentflow V2"))
                .collect()
        }
        "listSkills" => {
            let skills =
                s.db.find(
                    &schema::SKILL,
                    &Query::new()
                        .eq("workspace_id", user.ws())
                        .eq("enabled", true)
                        .order("name", false),
                )
                .await?;
            skills
                .iter()
                .map(|k| {
                    option(
                        str_col(k, "name"),
                        str_col(k, "name"),
                        str_col(k, "description"),
                    )
                })
                .collect()
        }
        "listPreviousNodes" => body["previousNodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                Some(option(
                    n["label"].as_str()?,
                    &format!("{}-{}", n["id"].as_str()?, n["label"].as_str()?),
                    n["id"].as_str()?,
                ))
            })
            .collect(),
        "listRuntimeStateKeys" => {
            let start = body["previousNodes"]
                .as_array()
                .and_then(|a| a.iter().find(|n| n["name"] == "startAgentflow"));
            let state = start
                .and_then(|n| n["inputs"]["startState"].as_array())
                .cloned()
                .unwrap_or_default();
            state
                .iter()
                .filter_map(|i| i["key"].as_str())
                .filter(|k| !k.is_empty())
                .map(|k| option(k, k, ""))
                .collect()
        }
        "listToolInputArgs" => {
            let current = body["currentNode"]["inputs"]
                .as_object()
                .cloned()
                .unwrap_or(inputs);
            let tool = current
                .get("toolAgentflowSelectedTool")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if tool.is_empty() {
                return Ok(Json(json!([])));
            }
            let config = current
                .get("toolAgentflowSelectedToolConfig")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let services = HostServices {
                state: s.clone(),
                workspace_id: user.ws().into(),
                project_dir: None,
                cancel: CancellationToken::new(),
                depth: 0,
            };
            let tools = services
                .tools(&ToolSelection { name: tool, config })
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            // A Tool node runs all the chosen actions with the same arguments.
            let mut seen = Map::new();
            for t in &tools {
                for (k, v) in t.schema()["properties"].as_object().into_iter().flatten() {
                    seen.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            seen.iter()
                .map(|(k, v)| option(k, k, v["description"].as_str().unwrap_or("")))
                .collect()
        }
        // Files of the account connected to the credential.
        "listFiles" | "listSpreadsheets" => {
            let id = inputs
                .get("FLOWISE_CREDENTIAL_ID")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .ok_or_else(|| ApiError::bad_request("Choose a credential first"))?;
            let secret = credential_data(&s, user.ws(), id)
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            vibeflow_rag::choices(&name, &inputs, &secret)
                .await
                .map_err(|e| ApiError::bad_request(e.to_string()))?
                .iter()
                .map(|(label, id, when)| option(label, id, when))
                .collect()
        }
        "listStores" => crate::docstore::options(&s, &user).await?,
        "listVectorStores" => by_category("Vector Stores"),
        "listSplitters" => by_category("Text Splitters"),
        other => {
            return Err(ApiError::bad_request(format!(
                "Unknown load method {other}"
            )));
        }
    };
    Ok(Json(json!(out)))
}

/// Models available for a provider, read from the provider itself.
async fn provider_models(
    node: &str,
    inputs: &Map<String, Value>,
    cred: &Map<String, Value>,
) -> Result<Vec<String>, String> {
    let text = |keys: &[&str]| {
        keys.iter()
            .filter_map(|k| inputs.get(*k).and_then(Value::as_str))
            .find(|v| !v.is_empty())
            .map(str::to_string)
    };
    let secret = |field: &str| {
        cred.get(field)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    // Services without a list for the key given: the names of their documentation. Another one can
    // be typed.
    let known: &[&str] = match node {
        "voyageAIEmbeddings" => &[
            "voyage-3.5",
            "voyage-3.5-lite",
            "voyage-3-large",
            "voyage-code-3",
            "voyage-finance-2",
            "voyage-law-2",
            "voyage-2",
        ],
        "baiduQianfanEmbeddings" => &["embedding-v1", "bge-large-zh", "bge-large-en", "tao-8k"],
        "googlevertexaiEmbeddings" => &[
            "gemini-embedding-001",
            "text-embedding-005",
            "text-multilingual-embedding-002",
        ],
        _ => &[],
    };
    if !known.is_empty() {
        return Ok(known.iter().map(|m| m.to_string()).collect());
    }
    let kind = match node {
        "openAIEmbeddings" => provider_for("chatOpenAI"),
        "ollamaEmbedding" => provider_for("chatOllama"),
        "googleGenerativeAiEmbeddings" => provider_for("chatGoogleGenerativeAI"),
        "mistralAIEmbeddings" => provider_for("chatMistralAI"),
        "cohereEmbeddings" => provider_for("chatCohere"),
        "AWSBedrockEmbeddings" => provider_for("awsChatBedrock"),
        n => provider_for(n),
    };
    let embeddings = node.contains("Embedding");
    let client = vibeflow_llm::http_client();
    let names = |v: Value, list: &str, key: &str| -> Vec<String> {
        v[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m[key].as_str())
            .map(|m| m.trim_start_matches("models/").to_string())
            .collect()
    };
    match kind {
        Some(_) if matches!(node, "chatCohere" | "cohereEmbeddings") => {
            let Some(key) = secret("cohereApiKey") else {
                return Ok(vec![]);
            };
            let endpoint = if embeddings { "embed" } else { "chat" };
            let r = client
                .get("https://api.cohere.com/v1/models")
                .query(&[("page_size", "1000"), ("endpoint", endpoint)])
                .bearer_auth(key)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|e| e.without_url().to_string())?;
            Ok(names(
                r.json().await.map_err(|e| e.to_string())?,
                "models",
                "name",
            ))
        }
        Some(ProviderKind::Bedrock) => {
            if cred.is_empty() {
                return Ok(vec![]);
            }
            let output = if embeddings { "EMBEDDING" } else { "TEXT" };
            let aws = vibeflow_llm::aws::Aws::new(inputs, cred).map_err(|e| e.to_string())?;
            aws.models(output).await.map_err(|e| e.to_string())
        }
        // Vertex AI has no list: the models whose price is known.
        Some(ProviderKind::Vertex) => Ok(crate::evaluations::priced_models(node)),
        Some(ProviderKind::OpenAiCompatible {
            default_base,
            key_field,
        }) => {
            let key = secret(key_field);
            let local = default_base.contains("localhost");
            if key.is_none() && !local {
                return Ok(vec![]);
            }
            let base = text(&["basepath", "basePath", "overrideEndpoint"])
                .unwrap_or_else(|| default_base.into());
            let mut models = vibeflow_llm::openai::list_models(&base, key.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            if embeddings {
                models.retain(|m| m.contains("embed"));
            }
            Ok(models)
        }
        Some(ProviderKind::Ollama) => {
            let base = text(&["baseUrl"]).unwrap_or_else(|| "http://localhost:11434".into());
            vibeflow_llm::ollama::list_models(&base)
                .await
                .map_err(|e| e.to_string())
        }
        Some(ProviderKind::Anthropic) => {
            let Some(key) = secret("anthropicApiKey") else {
                return Ok(vec![]);
            };
            let r = client
                .get("https://api.anthropic.com/v1/models?limit=100")
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .send()
                .await
                .map_err(|e| e.to_string())?;
            Ok(names(
                r.error_for_status()
                    .map_err(|e| e.without_url().to_string())?
                    .json()
                    .await
                    .map_err(|e| e.to_string())?,
                "data",
                "id",
            ))
        }
        Some(ProviderKind::Gemini) => {
            let Some(key) = secret("googleGenerativeAPIKey") else {
                return Ok(vec![]);
            };
            let r = client
                .get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=200")
                .header("x-goog-api-key", key)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            Ok(names(
                r.error_for_status()
                    .map_err(|e| e.without_url().to_string())?
                    .json()
                    .await
                    .map_err(|e| e.to_string())?,
                "models",
                "name",
            ))
        }
        // The deployment of Azure is part of the credential.
        Some(ProviderKind::Azure) => {
            Ok(secret("azureOpenAIApiDeploymentName").into_iter().collect())
        }
        Some(ProviderKind::Mock) => Ok(vec!["mock".into()]),
        Some(ProviderKind::Watsonx | ProviderKind::Nemo) | None => {
            Err(format!("Node {node} has no model list"))
        }
    }
}

// ------------------------------------------------------------------ custom tools

fn check_tool(b: &Map<String, Value>) -> Result<(), ApiError> {
    if let Some(Value::String(t)) = b.get("schema").filter(|v| v.as_str() != Some("")) {
        let v: Value = serde_json::from_str(t)
            .map_err(|e| ApiError::bad_request(format!("Invalid schema: {e}")))?;
        if !v.is_array() {
            return Err(ApiError::bad_request(
                "Invalid schema: an array of properties is expected",
            ));
        }
    }
    Ok(())
}

pub async fn tools_list(State(s): State<AppState>, user: User, Params(q): Qs) -> ApiResult {
    user.need("tools:view")?;
    list(
        &s,
        &schema::TOOL,
        Query::new()
            .eq("workspaceId", user.ws())
            .order("updatedDate", true),
        paging(&q)?,
        custom_tools::out,
    )
    .await
}

pub async fn tool_get(State(s): State<AppState>, user: User, Path(id): Path<String>) -> ApiResult {
    user.need("tools:view")?;
    Ok(Json(custom_tools::out(
        owned(&s, &schema::TOOL, &user, &id, "Tool").await?,
    )))
}

pub async fn tool_create(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("tools:create")?;
    let (name, description) = (required(&b, "name")?, required(&b, "description")?);
    check_tool(&b)?;
    let mut row = strip_protected(b);
    custom_tools::prepare(&mut row, None).await?;
    row.entry("color").or_insert_with(|| json!("#4f7cff"));
    row.extend(obj([
        ("name", json!(name)),
        ("description", json!(description)),
        ("workspaceId", json!(user.ws())),
    ]));
    Ok(Json(custom_tools::out(
        s.db.insert(&schema::TOOL, row).await?,
    )))
}

pub async fn tool_update(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("tools:create,tools:update")?;
    let before = owned(&s, &schema::TOOL, &user, &id, "Tool").await?;
    check_tool(&b)?;
    for k in ["name", "description"] {
        if b.contains_key(k) {
            required(&b, k)?;
        }
    }
    let mut row = strip_protected(b);
    custom_tools::prepare(&mut row, Some(&before)).await?;
    Ok(Json(
        match s.db.update(&schema::TOOL, &id, row).await? {
            Some(row) => custom_tools::out(row),
            None => Value::Null,
        },
    ))
}

pub async fn tool_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("tools:delete")?;
    owned(&s, &schema::TOOL, &user, &id, "Tool").await?;
    Ok(deleted(s.db.delete(&schema::TOOL, &id).await?))
}

/// Native tools of this build, for the « Tools » tab.
pub async fn native_tools(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("tools:view")?;
    let env = std::sync::Arc::new(vibeflow_tools_native::ToolEnv::new(
        s.tool_env.default_root.clone(),
    ));
    let tools: Vec<Value> = s
        .nodes
        .iter()
        .filter(|n| n.category == "Tools")
        .filter_map(|n| {
            if let Some(tools) = vibeflow_tools_native::action_catalog(&n.name, &env) {
                let all: Vec<Value> = tools
                    .iter()
                    .map(|t| json!({"name": t.name(), "description": t.description(), "schema": t.schema()}))
                    .collect();
                return Some(json!({"name": n.name, "label": n.label, "icon": n.icon, "description": n.description, "functionName": format!("{} functions", all.len()), "functions": all}));
            }
            // Its functions are those of the file chosen on the node.
            if n.name == vibeflow_tools_native::OPENAPI {
                return Some(json!({"name": n.name, "label": n.label, "icon": n.icon, "description": n.description, "functionName": "one function per endpoint", "functions": []}));
            }
            // They are read from the account of the user.
            if n.name == vibeflow_tools_native::COMPOSIO {
                return Some(json!({"name": n.name, "label": n.label, "icon": n.icon, "description": n.description, "functionName": "one function per action", "functions": []}));
            }
            // Its models are those chosen on the node.
            if n.name == WEB_BROWSER {
                return Some(json!({"name": n.name, "label": n.label, "icon": n.icon, "description": n.description, "functionName": browser::FUNCTION, "schema": browser::schema()}));
            }
            let t = vibeflow_tools_native::create_tool(&n.name, &env, &Map::new())?;
            Some(json!({"name": n.name, "label": n.label, "icon": n.icon, "description": n.description, "functionName": t.name(), "schema": t.schema()}))
        })
        .collect();
    Ok(Json(json!(tools)))
}

// ------------------------------------------------------------------ marketplace

fn template_assets(folder: &str) -> Vec<(String, Value)> {
    let mut v: Vec<(String, Value)> = MarketplaceAssets::iter()
        .filter(|p| p.starts_with(folder))
        .filter_map(|p| {
            let f = MarketplaceAssets::get(&p)?;
            let name = p.rsplit('/').next()?.trim_end_matches(".json").to_string();
            Some((name, serde_json::from_slice(&f.data).ok()?))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

pub async fn templates(user: User) -> ApiResult {
    user.need("templates:marketplace")?;
    // The templates are part of the program: they are read once.
    static TEMPLATES: std::sync::LazyLock<Value> = std::sync::LazyLock::new(build_templates);
    Ok(Json(TEMPLATES.clone()))
}

fn build_templates() -> Value {
    let mut out = vec![];
    for (name, v) in template_assets("agentflowsv2/") {
        let categories: Vec<&str> = {
            let mut c: Vec<&str> = v["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| n["data"]["label"].as_str())
                .collect();
            c.sort_unstable();
            c.dedup();
            c
        };
        out.push(json!({
            "id": format!("agentflow-{}", name.to_lowercase().replace(' ', "-")),
            "templateName": name,
            "flowData": json!({"nodes": v["nodes"], "edges": v["edges"]}).to_string(),
            "badge": v["badge"], "framework": v["framework"], "usecases": v["usecases"],
            "categories": categories, "description": v["description"].as_str().unwrap_or(""), "type": "AgentflowV2",
        }));
    }
    for (file, v) in template_assets("tools/") {
        out.push(json!({
            "id": format!("tool-{}", file.to_lowercase().replace(' ', "-")),
            "templateName": v["name"], "name": v["name"], "description": v["description"], "iconSrc": v["iconSrc"], "color": v["color"],
            "schema": v["schema"], "func": v["func"], "badge": v["badge"], "framework": v["framework"], "usecases": v["usecases"],
            "categories": [], "type": "Tool",
        }));
    }
    json!(out)
}

pub async fn custom_templates(State(s): State<AppState>, user: User) -> ApiResult {
    user.need("templates:custom")?;
    let rows = workspaces::with_shared(
        &s,
        &schema::CUSTOM_TEMPLATE,
        workspaces::TEMPLATE,
        user.ws(),
        |q| q.order("updatedDate", true),
    )
    .await?;
    let out: Vec<Value> = rows
        .into_iter()
        .map(|mut r| {
            r.insert("templateName".into(), r["name"].clone());
            let usecases = json_col(&r, "usecases").unwrap_or_else(|| json!([]));
            r.insert("usecases".into(), usecases);
            if str_col(&r, "type") == "Tool"
                && let Some(Value::Object(t)) = json_col(&r, "flowData")
            {
                for k in ["iconSrc", "schema", "func", "color"] {
                    r.insert(k.into(), t.get(k).cloned().unwrap_or(Value::Null));
                }
            }
            Value::Object(r)
        })
        .collect();
    Ok(Json(json!(out)))
}

pub async fn custom_template_save(
    State(s): State<AppState>,
    user: User,
    Json(b): Json<Map<String, Value>>,
) -> ApiResult {
    user.need("templates:flowexport,templates:toolexport")?;
    let name = required(&b, "name")?;
    let text = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let usecases = match b.get("usecases") {
        Some(v @ Value::Array(_)) => v.to_string(),
        _ => json!(
            text("usecases")
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        )
        .to_string(),
    };
    let (kind, data) = if let Some(id) = b.get("chatflowId").and_then(Value::as_str) {
        let f = owned(&s, &schema::CHAT_FLOW, &user, id, "Chatflow").await?;
        ("AgentflowV2", export_flow_data(str_col(&f, "flowData")))
    } else if let Some(t) = b.get("tool").filter(|t| t.is_object()) {
        ("Tool", json!({"iconSrc": t["iconSrc"], "schema": t["schema"], "func": t["func"], "color": t["color"]}).to_string())
    } else {
        return Err(ApiError::bad_request("chatflowId or tool is required"));
    };
    let row = obj([
        ("name", json!(name)),
        ("flowData", json!(data)),
        ("description", json!(text("description"))),
        ("badge", json!(text("badge"))),
        ("framework", json!(text("framework"))),
        ("usecases", json!(usecases)),
        ("type", json!(kind)),
        ("workspaceId", json!(user.ws())),
    ]);
    Ok(Json(Value::Object(
        s.db.insert(&schema::CUSTOM_TEMPLATE, row).await?,
    )))
}

pub async fn custom_template_delete(
    State(s): State<AppState>,
    user: User,
    Path(id): Path<String>,
) -> ApiResult {
    user.need("templates:custom-delete")?;
    owned(&s, &schema::CUSTOM_TEMPLATE, &user, &id, "Custom template").await?;
    workspaces::unshare(&s, &id).await?;
    Ok(deleted(s.db.delete(&schema::CUSTOM_TEMPLATE, &id).await?))
}

/// Flow data without credential identifiers nor secret values, for templates and exports.
pub fn export_flow_data(text: &str) -> String {
    crate::flows::sanitize_public(text)
}

/// Creates the default agentflow of a workspace when it is missing (E16).
pub async fn seed_default_flow(s: &AppState, workspace_id: &str) -> Result<(), ApiError> {
    if s.db
        .count(
            &schema::CHAT_FLOW,
            &Query::new()
                .eq("workspaceId", workspace_id)
                .eq("name", DEFAULT_FLOW),
        )
        .await?
        > 0
    {
        return Ok(());
    }
    let Some((_, v)) = template_assets("agentflowsv2/")
        .into_iter()
        .find(|(n, _)| n == DEFAULT_FLOW)
    else {
        return Err(ApiError::internal("Default agentflow asset is missing"));
    };
    let data = FlowData::parse(&v.to_string())
        .map_err(ApiError::internal)?
        .to_json();
    s.db.insert(
        &schema::CHAT_FLOW,
        obj([
            ("name", json!(DEFAULT_FLOW)),
            ("flowData", json!(data)),
            ("type", json!("AGENTFLOW")),
            ("workspaceId", json!(workspace_id)),
        ]),
    )
    .await?;
    Ok(())
}
