//! The providers with their own signature or exchange of tokens, against local fakes that check
//! what they receive. Nothing leaves the computer.

use crate::embeddings::create_embeddings;
use crate::{ChatMessage, ChatRequest, ChatResponse, LlmError, StreamDelta, ToolCall, ToolSpec};
use crate::{ChatModel, create_chat_model};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    headers: HeaderMap,
    text: String,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap()
    }
    fn header(&self, k: &str) -> &str {
        self.headers.get(k).map_or("", |v| v.to_str().unwrap())
    }
}

type Reply = Arc<dyn Fn(&Seen) -> Response + Send + Sync>;
type Log = Arc<Mutex<Vec<Seen>>>;

/// Service that answers with `f` and keeps the requests.
async fn fake(f: impl Fn(&Seen) -> Response + Send + Sync + 'static) -> (String, Log) {
    async fn any(
        State((f, log)): State<(Reply, Log)>,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let seen = Seen {
            path: uri.to_string(),
            headers,
            text: String::from_utf8_lossy(&body).into_owned(),
        };
        let r = f(&seen);
        log.lock().unwrap().push(seen);
        r
    }
    let log = Log::default();
    let app = axum::Router::new()
        .fallback(any)
        .with_state((Arc::new(f) as Reply, log.clone()));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    (base, log)
}

fn ok(v: Value) -> Response {
    axum::Json(v).into_response()
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn sse(events: &[Value]) -> Response {
    let lines: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    lines.into_response()
}

fn tool() -> ToolSpec {
    ToolSpec {
        name: "add".into(),
        description: "Adds".into(),
        parameters: json!({"type": "object"}),
    }
}

async fn ask(m: &dyn ChatModel, req: ChatRequest) -> (Result<ChatResponse, LlmError>, String) {
    let mut seen = String::new();
    let r = m
        .chat(
            req,
            &mut |d| {
                if let StreamDelta::Token(t) = d {
                    seen.push_str(&t);
                }
            },
            &CancellationToken::new(),
        )
        .await;
    (r, seen)
}

fn hello(stream: bool) -> ChatRequest {
    ChatRequest {
        messages: vec![ChatMessage::system("Be brief"), ChatMessage::user("hi")],
        stream,
        ..Default::default()
    }
}

fn texts(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("t{i}")).collect()
}

// ------------------------------------------------------------------ OpenAI form

#[tokio::test]
async fn compatible_services_receive_their_own_fields() {
    let (base, log) = fake(|_| {
        sse(&[
            json!({"choices": [{"delta": {"content": "Hel"}}]}),
            json!({"choices": [{"delta": {"content": "lo"}}]}),
        ])
    })
    .await;
    let mut req = hello(true);
    req.response_schema = Some(json!({"type": "object"}));
    let m = create_chat_model(
        "chatCohere",
        &map(json!({"modelName": "command-a", "basePath": base})),
        &map(json!({"cohereApiKey": "co-key"})),
    )
    .unwrap();
    let (r, seen) = ask(&*m, req).await;
    assert_eq!(
        (r.unwrap().content.as_str(), seen.as_str()),
        ("Hello", "Hello")
    );
    let s = log.lock().unwrap().remove(0);
    assert_eq!(s.path, "/chat/completions");
    assert_eq!(s.header("authorization"), "Bearer co-key");
    assert!(s.json().get("stream_options").is_none());
    assert_eq!(
        s.json()["response_format"],
        json!({"type": "json_object", "schema": {"type": "object"}})
    );

    let m = create_chat_model(
        "chatHuggingFace",
        &map(json!({"model": "org/m:fast", "endpoint": base, "hfTopK": 5, "stop": "a, b"})),
        &map(json!({"huggingFaceApiKey": "hf"})),
    )
    .unwrap();
    ask(&*m, hello(true)).await.0.unwrap();
    let s = log.lock().unwrap().remove(0);
    assert_eq!(s.path, "/v1/chat/completions");
    assert_eq!(
        (&s.json()["top_k"], &s.json()["stop"]),
        (&json!(5), &json!(["a", "b"]))
    );

    // The account is never sent in the place of a missing token.
    let m = create_chat_model(
        "chatCloudflareWorkersAI",
        &map(json!({"model": "@cf/meta/llama", "baseUrl": base})),
        &map(json!({"cloudflareAccountId": "acc"})),
    )
    .unwrap();
    ask(&*m, hello(true)).await.0.unwrap();
    assert_eq!(log.lock().unwrap().remove(0).header("authorization"), "");
}

#[tokio::test]
async fn nemo_guardrails_answers_whole() {
    let (base, log) =
        fake(|_| ok(json!({"messages": [{"role": "assistant", "content": "I cannot say that."}]})))
            .await;
    let m = create_chat_model(
        "chatNemoGuardrails",
        &map(json!({"configurationId": "safe", "baseUrl": base})),
        &Map::new(),
    )
    .unwrap();
    let (r, seen) = ask(&*m, hello(true)).await;
    assert_eq!(r.unwrap().content, "I cannot say that.");
    assert_eq!(seen, "I cannot say that.");
    let s = log.lock().unwrap().remove(0);
    assert_eq!(s.path, "/v1/chat/completions");
    assert_eq!(s.json()["config_id"], "safe");
    let mut req = hello(false);
    req.tools = vec![tool()];
    assert!(
        ask(&*m, req)
            .await
            .0
            .unwrap_err()
            .to_string()
            .contains("tools")
    );
}

#[tokio::test]
async fn embeddings_in_the_openai_form() {
    // The vectors come in disorder, and hold the number of their text.
    let (base, log) = fake(|s| {
        let v = s.json();
        let mut data: Vec<Value> = v["input"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let n: f64 = t.as_str().unwrap()[1..].trim().parse().unwrap();
                json!({"index": i, "embedding": [n, 1.0]})
            })
            .collect();
        data.reverse();
        ok(json!({"data": data}))
    })
    .await;
    let run = async |name: &str, config: Value, cred: Value, n: usize| {
        let e = create_embeddings(name, &map(config), &map(cred)).unwrap();
        let v = e.embed(&texts(n)).await.unwrap();
        let order: Vec<f32> = v.iter().map(|x| x[0]).collect();
        assert_eq!(
            order,
            (0..n).map(|i| i as f32).collect::<Vec<_>>(),
            "{name}"
        );
        std::mem::take(&mut *log.lock().unwrap())
    };
    let s = run(
        "mistralAIEmbeddings",
        json!({"overrideEndpoint": base, "batchSize": 2}),
        json!({"mistralAIAPIKey": "mk"}),
        5,
    )
    .await;
    assert_eq!(s.len(), 3);
    assert_eq!(s[0].header("authorization"), "Bearer mk");
    assert_eq!(s[0].json()["model"], "mistral-embed");

    let s = run(
        "voyageAIEmbeddings",
        json!({"modelName": "voyage-3"}),
        json!({"endpoint": format!("{base}/v1/embeddings"), "apiKey": "vk"}),
        1,
    )
    .await;
    assert_eq!(
        (s[0].path.as_str(), s[0].header("authorization")),
        ("/v1/embeddings", "Bearer vk")
    );

    let s = run(
        "jinaEmbeddings",
        json!({"basePath": base, "modelDimensions": 256, "allowLateChunking": true}),
        json!({"jinaAIAPIKey": "jk"}),
        1,
    )
    .await;
    assert_eq!(
        s[0].json(),
        json!({"model": "jina-embeddings-v3", "input": ["t0"], "dimensions": 256, "late_chunking": true})
    );

    let s = run(
        "azureOpenAIEmbeddings",
        json!({"basepath": format!("{base}/openai/deployments/emb"), "baseOptions": "{\"x-team\": \"a\"}"}),
        json!({"azureOpenAIApiKey": "ak", "azureOpenAIApiVersion": "2024-02-01"}),
        1,
    )
    .await;
    assert_eq!(
        s[0].path,
        "/openai/deployments/emb/embeddings?api-version=2024-02-01"
    );
    assert_eq!((s[0].header("api-key"), s[0].header("x-team")), ("ak", "a"));
    assert_eq!(s[0].header("authorization"), "");

    for (name, field) in [
        ("togetherAIEmbedding", "togetherAIApiKey"),
        ("localAIEmbeddings", "localAIApiKey"),
        ("baiduQianfanEmbeddings", "qianfanApiKey"),
        ("openAIEmbeddings", "openAIApiKey"),
    ] {
        let s = run(
            name,
            json!({"basepath": base, "modelName": "m"}),
            json!({field: "secret"}),
            17,
        )
        .await;
        assert_eq!(s.len(), if name.starts_with("baidu") { 2 } else { 1 });
        assert_eq!(s[0].header("authorization"), "Bearer secret", "{name}");
    }
    assert!(create_embeddings("localAIEmbeddings", &Map::new(), &Map::new()).is_err());
    assert!(create_embeddings("cohereEmbeddings", &Map::new(), &Map::new()).is_err());
}

#[tokio::test]
async fn embeddings_of_cohere_and_hugging_face() {
    use crate::embeddings::{CohereEmbeddings, Embeddings};
    let (base, log) = fake(|s| match s.path.as_str() {
        "/v2/embed" => ok(json!({"embeddings": {"float": [[1.0, 2.0]]}})),
        "/tokens" => ok(json!([[[1.0], [2.0]]])),
        _ => ok(json!([[3.0, 4.0]])),
    })
    .await;
    let c = CohereEmbeddings {
        base_url: base.clone(),
        api_key: "ck".into(),
        model: "embed-v4.0".into(),
        input_type: "search_query".into(),
    };
    assert_eq!(c.embed(&texts(1)).await.unwrap(), [[1.0, 2.0]]);
    assert_eq!(
        log.lock().unwrap().remove(0).json(),
        json!({"model": "embed-v4.0", "texts": ["t0"], "input_type": "search_query", "embedding_types": ["float"]})
    );
    let hf = |path: &str| {
        create_embeddings(
            "huggingFaceInferenceEmbeddings",
            &map(json!({"endpoint": format!("{base}{path}")})),
            &map(json!({"huggingFaceApiKey": "hf"})),
        )
        .unwrap()
    };
    assert_eq!(hf("/m").embed(&texts(1)).await.unwrap(), [[3.0, 4.0]]);
    assert_eq!(
        log.lock().unwrap().remove(0).json(),
        json!({"inputs": ["t0"]})
    );
    let e = hf("/tokens").embed(&texts(1)).await.unwrap_err();
    assert!(e.to_string().contains("per token"));
    // Two texts, one vector: refused rather than shifted.
    assert!(hf("/m").embed(&texts(2)).await.is_err());
}

#[tokio::test]
async fn ollama_receives_its_options() {
    let (base, log) = fake(|_| ok(json!({"embeddings": [[1.0]]}))).await;
    let c = map(json!({"baseUrl": base, "modelName": "nomic", "numGpu": "2", "numThread": 4}));
    let e = create_embeddings("ollamaEmbedding", &c, &Map::new()).unwrap();
    assert_eq!(e.embed(&texts(1)).await.unwrap(), [[1.0]]);
    assert_eq!(
        log.lock().unwrap().remove(0).json()["options"],
        json!({"num_gpu": 2, "num_thread": 4})
    );
}

// ------------------------------------------------------------------ watsonx

#[tokio::test]
async fn watsonx_exchanges_its_key_once() {
    let (base, log) = fake(|s| {
        if s.path == "/identity/token" {
            return ok(json!({"access_token": "iam-token", "expires_in": 3600}));
        }
        if s.path.starts_with("/ml/v1/text/embeddings") {
            return ok(json!({"results": [{"embedding": [0.5, 0.25]}]}));
        }
        sse(&[
            json!({"choices": [{"delta": {"content": "Yes"}}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 4, "completion_tokens": 1, "total_tokens": 5}}),
        ])
    })
    .await;
    let cred = map(
        json!({"version": "2024-05-31", "serviceUrl": base, "projectId": "p1", "watsonxAIAuthType": "iam", "watsonxAIApikey": "ibm-key", "watsonxAIBearerToken": "old"}),
    );
    let mut access = crate::watsonx::Access::new(&cred).unwrap();
    access.iam = format!("{base}/identity/token");
    let mut inner = crate::openai::OpenAiCompatible::new("chatIBMWatsonx", "", None, "ibm/granite");
    inner.top_p = Some(0.5);
    let m = crate::watsonx::WatsonxChat {
        access: access.clone(),
        inner,
    };
    let (r, _) = ask(&m, hello(true)).await;
    let r = r.unwrap();
    assert_eq!(
        (r.content.as_str(), r.usage.unwrap().total_tokens),
        ("Yes", 5)
    );
    let e = crate::watsonx::WatsonxEmbeddings {
        access,
        model: "ibm/slate".into(),
        truncate: Some(128),
    };
    use crate::embeddings::Embeddings;
    assert_eq!(e.embed(&texts(1)).await.unwrap(), [[0.5, 0.25]]);

    let s = log.lock().unwrap();
    let paths: Vec<&str> = s.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/identity/token",
            "/ml/v1/text/chat_stream?version=2024-05-31",
            "/ml/v1/text/embeddings?version=2024-05-31"
        ]
    );
    assert!(s[0].text.contains("apikey=ibm-key"));
    assert_eq!(s[1].header("authorization"), "Bearer iam-token");
    let b = s[1].json();
    assert_eq!(
        (&b["model_id"], &b["project_id"], &b["top_p"]),
        (&json!("ibm/granite"), &json!("p1"), &json!(0.5))
    );
    assert!(b.get("model").is_none() && b.get("stream").is_none());
    assert_eq!(s[2].json()["parameters"]["truncate_input_tokens"], 128);
    assert!(
        crate::watsonx::Access::new(&map(
            json!({"serviceUrl": "x", "version": "v", "projectId": "p"})
        ))
        .is_err()
    );
}

// ------------------------------------------------------------------ Vertex AI

const PRIVATE: &str = include_str!("../tests/data/test_only_service_account.pem");
const PUBLIC: &str = include_str!("../tests/data/test_only_service_account.pub.pem");

#[tokio::test]
async fn vertex_signs_for_the_service_account() {
    let (base, log) = fake(|s| {
        let p = s.path.as_str();
        if p == "/token" {
            // What Google does: read the assertion with the public key.
            use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
            let jwt = s.text.split("assertion=").nth(1).unwrap();
            let mut v = Validation::new(Algorithm::RS256);
            v.validate_aud = false;
            let key = DecodingKey::from_rsa_pem(PUBLIC.as_bytes()).unwrap();
            let c = decode::<Value>(jwt, &key, &v).unwrap().claims;
            assert_eq!(c["iss"], "robot@demo.iam");
            assert!(c["scope"].as_str().unwrap().ends_with("cloud-platform"));
            return ok(json!({"access_token": "ya29", "expires_in": 3599}));
        }
        if p.ends_with(":predict") {
            return ok(json!({"predictions": [{"embeddings": {"values": [1.0, 0.0]}}]}));
        }
        if p.contains("anthropic") {
            return ok(json!({"content": [{"type": "text", "text": "Claude"}], "usage": {"input_tokens": 1, "output_tokens": 1}}));
        }
        sse(&[json!({"candidates": [{"content": {"parts": [{"text": "Gemini"}]}}]})])
    })
    .await;
    let file = json!({"type": "service_account", "project_id": "demo", "private_key_id": "k1", "private_key": PRIVATE, "client_email": "robot@demo.iam", "token_uri": format!("{base}/token")});
    let cred = map(json!({"googleApplicationCredential": file.to_string()}));
    let config = |model: &str| {
        map(
            json!({"modelName": model, "endpointHost": base, "region": "europe-west1", "maxOutputTokens": 50, "thinkingBudget": 2048}),
        )
    };
    let m = create_chat_model("chatGoogleVertexAI", &config("gemini-2.5-pro"), &cred).unwrap();
    assert_eq!(ask(&*m, hello(true)).await.0.unwrap().content, "Gemini");
    assert_eq!(m.provider(), "chatGoogleVertexAI");
    let m = create_chat_model("chatGoogleVertexAI", &config("claude-sonnet-4-6"), &cred).unwrap();
    assert_eq!(ask(&*m, hello(false)).await.0.unwrap().content, "Claude");
    let e = create_embeddings(
        "googlevertexaiEmbeddings",
        &config("gemini-embedding-001"),
        &cred,
    )
    .unwrap();
    assert_eq!(e.embed(&texts(2)).await.unwrap().len(), 2);

    let s = log.lock().unwrap();
    let place = "/v1/projects/demo/locations/europe-west1/publishers";
    assert_eq!(s.len(), 5, "one token for all the calls");
    assert_eq!(
        s[1].path,
        format!("{place}/google/models/gemini-2.5-pro:streamGenerateContent?alt=sse")
    );
    assert_eq!(s[1].header("authorization"), "Bearer ya29");
    assert_eq!(s[1].header("x-goog-api-key"), "");
    assert_eq!(
        s[1].json()["generationConfig"]["thinkingConfig"],
        json!({"thinkingBudget": 2048})
    );
    assert_eq!(
        s[2].path,
        format!("{place}/anthropic/models/claude-sonnet-4-6:rawPredict")
    );
    let b = s[2].json();
    assert_eq!(b["anthropic_version"], "vertex-2023-10-16");
    assert_eq!((&b["max_tokens"], b.get("model")), (&json!(3072), None));
    assert_eq!(
        s[3].path,
        format!("{place}/google/models/gemini-embedding-001:predict")
    );
    drop(s);

    // The content of a wrong credential is not repeated.
    let bad = map(json!({"googleApplicationCredential": "sk-secret", "projectID": "p"}));
    let e = create_chat_model("chatGoogleVertexAI", &config("gemini"), &bad)
        .err()
        .unwrap();
    assert!(!e.to_string().contains("sk-secret"));
    let mut c = config("gemini");
    c.insert("region".into(), json!("evil.example/"));
    assert!(create_chat_model("chatGoogleVertexAI", &c, &cred).is_err());
}

// ------------------------------------------------------------------ Bedrock

fn aws(base: &str, cred: Value) -> crate::aws::Aws {
    let mut a = crate::aws::Aws::new(
        &map(json!({"region": "eu-west-3", "endpointHost": base})),
        &map(cred),
    )
    .unwrap();
    a.sts = base.into();
    a.control = base.into();
    a
}

fn bedrock(aws: crate::aws::Aws, model: &str) -> crate::aws::BedrockChat {
    crate::aws::BedrockChat {
        aws,
        model: model.into(),
        global: false,
        temperature: Some(0.5),
        max_tokens: Some(100),
        fast: false,
    }
}

#[tokio::test]
async fn bedrock_streams_text_and_tools() {
    use crate::aws::tests::event;
    let (base, log) = fake(|s| {
        // This model only exists behind an inference profile.
        if s.path.starts_with("/model/anthropic") {
            let m = "Invocation of model ID x with on-demand throughput isn\u{2019}t supported.";
            return (StatusCode::BAD_REQUEST, axum::Json(json!({"message": m}))).into_response();
        }
        let mut out = vec![];
        for (n, v) in [
            ("messageStart", json!({"role": "assistant"})),
            ("contentBlockDelta", json!({"contentBlockIndex": 0, "delta": {"text": "Let me "}})),
            ("contentBlockDelta", json!({"contentBlockIndex": 0, "delta": {"text": "add"}})),
            ("contentBlockStart", json!({"contentBlockIndex": 1, "start": {"toolUse": {"toolUseId": "t1", "name": "add"}}})),
            ("contentBlockDelta", json!({"contentBlockIndex": 1, "delta": {"toolUse": {"input": "{\"a\":"}}})),
            ("contentBlockDelta", json!({"contentBlockIndex": 1, "delta": {"toolUse": {"input": "1}"}}})),
            ("messageStop", json!({"stopReason": "tool_use"})),
            ("metadata", json!({"usage": {"inputTokens": 7, "outputTokens": 3, "totalTokens": 10}})),
        ] {
            out.extend(event("event", n, &v));
        }
        out.into_response()
    })
    .await;
    let a = aws(
        &base,
        json!({"awsKey": "AKID", "awsSecret": "s3cr3t", "awsSession": "sess"}),
    );
    let m = bedrock(a, "anthropic.claude-x-v1:0");
    let mut call = ChatMessage::assistant("");
    call.tool_calls = ["c1", "c2"]
        .map(|id| ToolCall {
            id: id.into(),
            name: "add".into(),
            arguments: json!({}),
        })
        .to_vec();
    let req = || ChatRequest {
        messages: vec![
            ChatMessage::system("Be brief"),
            ChatMessage::user("1+1"),
            call.clone(),
            ChatMessage::tool_result("c1", "add", "2"),
            ChatMessage::tool_result("c2", "add", ""),
        ],
        tools: vec![tool()],
        stream: true,
        ..Default::default()
    };
    let (r, seen) = ask(&m, req()).await;
    let r = r.unwrap();
    assert_eq!(
        (r.content.as_str(), seen.as_str()),
        ("Let me add", "Let me add")
    );
    assert_eq!(
        (r.tool_calls[0].id.as_str(), &r.tool_calls[0].arguments),
        ("t1", &json!({"a": 1}))
    );
    assert_eq!(r.usage.unwrap().total_tokens, 10);
    assert_eq!(r.model, "anthropic.claude-x-v1:0");
    ask(&m, req()).await.0.unwrap();

    let s = log.lock().unwrap();
    let paths: Vec<&str> = s.iter().map(|x| x.path.as_str()).collect();
    // The name found is kept: no failed call the second time.
    assert_eq!(
        paths,
        [
            "/model/anthropic.claude-x-v1%3A0/converse-stream",
            "/model/eu.anthropic.claude-x-v1%3A0/converse-stream",
            "/model/eu.anthropic.claude-x-v1%3A0/converse-stream",
        ]
    );
    let auth = s[1].header("authorization");
    assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKID/"));
    assert!(auth.contains("/eu-west-3/bedrock/aws4_request"));
    assert!(!auth.contains("s3cr3t"));
    assert_eq!(s[1].header("x-amz-security-token"), "sess");
    let b = s[1].json();
    assert_eq!(b["system"], json!([{"text": "Be brief"}]));
    assert_eq!(
        b["inferenceConfig"],
        json!({"temperature": 0.5, "maxTokens": 100})
    );
    assert_eq!(b["messages"].as_array().unwrap().len(), 3);
    let results = b["messages"][2]["content"].as_array().unwrap();
    assert_eq!(results.len(), 2, "the results of one turn come together");
    assert_eq!(b["toolConfig"]["tools"][0]["toolSpec"]["name"], "add");
}

#[tokio::test]
async fn bedrock_errors_role_and_embeddings() {
    use crate::aws::tests::event;
    use crate::embeddings::Embeddings;
    let (base, log) = fake(|s| {
        let p = s.path.as_str();
        if s.text.starts_with("Action=AssumeRole") {
            return "<R><Credentials><AccessKeyId>TMP</AccessKeyId><SecretAccessKey>x</SecretAccessKey><SessionToken>tok</SessionToken></Credentials></R>".into_response();
        }
        if p.starts_with("/foundation-models") {
            return ok(json!({"modelSummaries": [{"modelId": "b"}, {"modelId": "a"}]}));
        }
        if p.contains("titan") {
            return ok(json!({"embedding": [1.0]}));
        }
        if p.contains("cohere") {
            return ok(json!({"embeddings": {"float": [[2.0]]}}));
        }
        let mut out = event("event", "contentBlockDelta", &json!({"delta": {"text": "a"}}));
        if p.contains("busy") {
            out.extend(event("exception", "throttlingException", &json!({"message": "slow down"})));
        }
        out.into_response()
    })
    .await;
    let keys = json!({"awsKey": "AKID", "awsSecret": "s"});
    let e = ask(&bedrock(aws(&base, keys.clone()), "busy"), hello(true))
        .await
        .0;
    assert_eq!(
        e.unwrap_err().to_string(),
        "429 throttlingException slow down"
    );
    // A stream that stops before its end is not an answer.
    let e = ask(&bedrock(aws(&base, keys.clone()), "cut"), hello(true))
        .await
        .0;
    assert!(e.unwrap_err().to_string().contains("before the end"));
    log.lock().unwrap().clear();

    let role = aws(
        &base,
        json!({"awsKey": "AKID", "awsSecret": "s", "roleArn": "arn:aws:iam::1:role/r", "externalId": "e 1"}),
    );
    assert_eq!(role.models("TEXT").await.unwrap(), ["a", "b"]);
    for (model, want) in [
        ("amazon.titan-embed-text-v2:0", 1.0),
        ("cohere.embed-v4:0", 2.0),
    ] {
        let e = crate::aws::BedrockEmbeddings {
            aws: role.clone(),
            model: model.into(),
            input_type: "search_document".into(),
        };
        assert_eq!(e.embed(&texts(1)).await.unwrap(), [[want]]);
    }
    let s = log.lock().unwrap();
    assert_eq!(s.len(), 4, "the keys of the role are kept");
    assert!(
        s[0].text
            .contains("RoleArn=arn%3Aaws%3Aiam%3A%3A1%3Arole%2Fr&ExternalId=e%201")
    );
    assert!(s[0].header("authorization").contains("/sts/aws4_request"));
    assert_eq!(s[1].path, "/foundation-models?byOutputModality=TEXT");
    assert!(s[1].header("authorization").contains("Credential=TMP/"));
    assert_eq!(s[1].header("x-amz-security-token"), "tok");
    assert_eq!(s[2].json(), json!({"inputText": "t0"}));
    assert_eq!(s[3].json()["input_type"], "search_document");

    let config = |m: &str| map(json!({"model": m, "region": "eu-west-3"}));
    let make = |m: &str, c: Value| create_embeddings("AWSBedrockEmbeddings", &config(m), &map(c));
    assert!(make("amazon.titan-embed-text-v1", keys.clone()).is_ok());
    assert!(make("twelvelabs.marengo", keys).is_err());
    assert!(make("amazon.titan-embed-text-v1", json!({})).is_err());
    let away = map(json!({"model": "m", "region": "evil.example/x"}));
    let k = map(json!({"awsKey": "a", "awsSecret": "b"}));
    assert!(create_chat_model("awsChatBedrock", &away, &k).is_err());
}
