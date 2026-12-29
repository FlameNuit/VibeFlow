//! Amazon Bedrock: requests signed with Signature Version 4, Converse API (whole or streamed in the
//! `application/vnd.amazon.eventstream` framing) and embeddings through InvokeModel.

use crate::embeddings::{Embeddings, to_vec};
use crate::providers::value_text;
use crate::{
    ChatModel, ChatRequest, ChatResponse, DeltaCallback, LlmError, Role, StreamDelta, ToolCall,
    Usage, cfg_str, http_client, provider_error, tokens,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use hmac::{Hmac, Mac};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_REGION: &str = "us-east-1";

#[derive(Clone)]
struct Keys {
    id: String,
    secret: String,
    session: String,
}

/// Region, addresses and keys.
#[derive(Clone)]
pub struct Aws {
    pub region: String,
    pub runtime: String,
    pub control: String,
    pub sts: String,
    keys: Keys,
    role: String,
    external_id: String,
}

/// Everything but the unreserved characters of RFC 3986, the slash included.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn hmac(key: &[u8], text: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("any length is accepted");
    m.update(text.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// Headers of a signed request. The path of `url` is already encoded once; AWS wants it encoded a
/// second time in the text that is signed, except for S3, which also wants the digest of the body.
fn sign(
    method: &str,
    url: &reqwest::Url,
    body: &[u8],
    (service, region): (&str, &str),
    keys: &Keys,
    now: DateTime<Utc>,
) -> Vec<(&'static str, String)> {
    sign_action(method, url, body, (service, region), "", keys, now)
}

/// Same as [`sign`]; `target`: action of the services that read it in a header.
fn sign_action(
    method: &str,
    url: &reqwest::Url,
    body: &[u8],
    (service, region): (&str, &str),
    target: &str,
    keys: &Keys,
    now: DateTime<Utc>,
) -> Vec<(&'static str, String)> {
    let time = now.format("%Y%m%dT%H%M%SZ").to_string();
    let day = &time[..8];
    let host = match (url.host_str().unwrap_or(""), url.port()) {
        (h, Some(p)) => format!("{h}:{p}"),
        (h, None) => h.to_string(),
    };
    let digest = hex::encode(Sha256::digest(body));
    let s3 = service == "s3";
    let mut out = vec![("x-amz-date", time.clone())];
    let (mut headers, mut names) = (format!("host:{host}\n"), "host".to_string());
    if s3 {
        headers.push_str(&format!("x-amz-content-sha256:{digest}\n"));
        names.push_str(";x-amz-content-sha256");
        out.push(("x-amz-content-sha256", digest.clone()));
    }
    headers.push_str(&format!("x-amz-date:{time}\n"));
    names.push_str(";x-amz-date");
    if !keys.session.is_empty() {
        headers.push_str(&format!("x-amz-security-token:{}\n", keys.session));
        names.push_str(";x-amz-security-token");
        out.push(("x-amz-security-token", keys.session.clone()));
    }
    if !target.is_empty() {
        headers.push_str(&format!("x-amz-target:{target}\n"));
        names.push_str(";x-amz-target");
        out.push(("x-amz-target", target.to_string()));
    }
    let path = if s3 {
        url.path().to_string()
    } else {
        let parts: Vec<String> = url.path().split('/').map(encode).collect();
        parts.join("/")
    };
    let mut query: Vec<String> = url
        .query_pairs()
        .map(|(k, v)| format!("{}={}", encode(&k), encode(&v)))
        .collect();
    query.sort();
    let canonical = format!(
        "{method}\n{path}\n{}\n{headers}\n{names}\n{digest}",
        query.join("&"),
    );
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let text = format!(
        "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical))
    );
    let mut key = format!("AWS4{}", keys.secret).into_bytes();
    for part in [day, region, service, "aws4_request"] {
        key = hmac(&key, part);
    }
    out.push((
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
            keys.id,
            hex::encode(hmac(&key, &text))
        ),
    ));
    out
}

fn tag(xml: &str, name: &str) -> String {
    xml.split_once(&format!("<{name}>"))
        .and_then(|(_, r)| r.split_once(&format!("</{name}>")))
        .map(|(v, _)| v.to_string())
        .unwrap_or_default()
}

impl Aws {
    pub fn new(config: &Map<String, Value>, cred: &Map<String, Value>) -> Result<Self, LlmError> {
        let get = |k: &str| {
            cred.get(k)
                .map(value_text)
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let keys = Keys {
            id: get("awsKey"),
            secret: get("awsSecret"),
            session: get("awsSession"),
        };
        if keys.id.is_empty() || keys.secret.is_empty() {
            return Err(LlmError::Config(
                "AWS: the credential needs an access key and a secret access key".into(),
            ));
        }
        let region = Some(cfg_str(config, "region"))
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| DEFAULT_REGION.into());
        // The region is part of the address that receives the signed request.
        if !region
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(LlmError::Config("AWS: the region is not valid".into()));
        }
        let end = if region.starts_with("cn-") {
            "amazonaws.com.cn"
        } else {
            "amazonaws.com"
        };
        let host = cfg_str(config, "endpointHost");
        Ok(Self {
            runtime: match host.trim_end_matches('/') {
                "" => format!("https://bedrock-runtime.{region}.{end}"),
                h if h.contains("://") => h.to_string(),
                h => format!("https://{h}"),
            },
            control: format!("https://bedrock.{region}.{end}"),
            sts: format!("https://sts.{region}.{end}"),
            keys,
            role: get("roleArn"),
            external_id: get("externalId"),
            region,
        })
    }

    /// Keys of the credential, or the temporary ones of its role.
    async fn keys(&self) -> Result<Keys, LlmError> {
        if self.role.is_empty() {
            return Ok(self.keys.clone());
        }
        let id = format!(
            "aws {} {} {} {} {}",
            self.sts, self.role, self.external_id, self.keys.id, self.keys.secret
        );
        let xml = match tokens::get(&id) {
            Some(x) => x,
            None => {
                let mut form = format!(
                    "Action=AssumeRole&Version=2011-06-15&DurationSeconds=3600&RoleSessionName=vibeflow&RoleArn={}",
                    encode(&self.role)
                );
                if !self.external_id.is_empty() {
                    form.push_str(&format!("&ExternalId={}", encode(&self.external_id)));
                }
                let url = parse(&format!("{}/", self.sts))?;
                let head = sign(
                    "POST",
                    &url,
                    form.as_bytes(),
                    ("sts", &self.region),
                    &self.keys,
                    Utc::now(),
                );
                let mut rb = http_client()
                    .post(url)
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(form);
                for (k, v) in head {
                    rb = rb.header(k, v);
                }
                let resp = rb.send().await?;
                let status = resp.status();
                let xml = resp.text().await?;
                if !status.is_success() {
                    return Err(LlmError::Provider {
                        status: status.as_u16(),
                        message: format!("AWS refused the role: {}", tag(&xml, "Message")),
                    });
                }
                tokens::put(id, &xml, 3600);
                xml
            }
        };
        let keys = Keys {
            id: tag(&xml, "AccessKeyId"),
            secret: tag(&xml, "SecretAccessKey"),
            session: tag(&xml, "SessionToken"),
        };
        if keys.id.is_empty() || keys.secret.is_empty() {
            return Err(LlmError::InvalidResponse(
                "AWS gave no keys for the role".into(),
            ));
        }
        Ok(keys)
    }

    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::Response, LlmError> {
        let url = parse(url)?;
        let keys = self.keys().await?;
        let head = sign(
            method.as_str(),
            &url,
            &body,
            ("bedrock", &self.region),
            &keys,
            Utc::now(),
        );
        let mut rb = http_client()
            .request(method, url)
            .header("content-type", "application/json")
            .body(body);
        for (k, v) in head {
            rb = rb.header(k, v);
        }
        let resp = rb.send().await?;
        if !resp.status().is_success() {
            return Err(provider_error(resp).await);
        }
        Ok(resp)
    }

    /// Calls DynamoDB or SNS. `server`: address of a compatible service, empty for AWS. `target`:
    /// action of DynamoDB, whose body is JSON; SNS has its action in its form.
    pub async fn action(
        &self,
        server: &str,
        service: &str,
        target: &str,
        body: String,
    ) -> Result<String, LlmError> {
        let server = match server.trim_end_matches('/') {
            "" => self.sts.replacen("//sts.", &format!("//{service}."), 1),
            s => s.to_string(),
        };
        let url = parse(&format!("{server}/"))?;
        let keys = self.keys().await?;
        let place = (service, self.region.as_str());
        let head = sign_action(
            "POST",
            &url,
            body.as_bytes(),
            place,
            target,
            &keys,
            Utc::now(),
        );
        let kind = match target {
            "" => "application/x-www-form-urlencoded",
            _ => "application/x-amz-json-1.0",
        };
        let mut rb = http_client().post(url).header("content-type", kind);
        for (k, v) in head {
            rb = rb.header(k, v);
        }
        let resp = rb.body(body).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if status.is_success() {
            return Ok(text);
        }
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        let said = v["message"].as_str().or_else(|| v["Message"].as_str());
        let message = match said.map_or_else(|| tag(&text, "Message"), str::to_string) {
            m if m.is_empty() => format!("the service answered {status}"),
            m => m,
        };
        Err(LlmError::Provider {
            status: status.as_u16(),
            message,
        })
    }

    /// Reads an object of S3, or a list of objects when `key` is empty. `server`: address of a
    /// compatible service, empty for AWS. The bucket is in the path, which all of them accept.
    pub async fn s3(
        &self,
        server: &str,
        bucket: &str,
        key: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, LlmError> {
        // An address without `.` and `..`: they would change the object that is asked.
        if bucket.is_empty()
            || std::iter::once(bucket)
                .chain(key.split('/'))
                .any(|p| matches!(p, "." | ".."))
        {
            return Err(LlmError::Config(
                "S3: the name of the bucket or of the object is not valid".into(),
            ));
        }
        let server = match server.trim_end_matches('/') {
            "" => self.sts.replacen("//sts.", "//s3.", 1),
            s if s.contains("://") => s.to_string(),
            s => format!("https://{s}"),
        };
        let path: Vec<String> = key.split('/').map(encode).collect();
        let mut url = parse(&format!("{server}/{}/{}", encode(bucket), path.join("/")))?;
        if !query.is_empty() {
            let q: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
                .collect();
            url.set_query(Some(&q.join("&")));
        }
        let keys = self.keys().await?;
        let head = sign("GET", &url, b"", ("s3", &self.region), &keys, Utc::now());
        let mut rb = http_client().get(url);
        for (k, v) in head {
            rb = rb.header(k, v);
        }
        let resp = rb.send().await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let xml = resp.text().await.unwrap_or_default();
        let message = match tag(&xml, "Message") {
            m if m.is_empty() => format!("the service answered {status}"),
            m => m,
        };
        Err(LlmError::Provider {
            status: status.as_u16(),
            message: format!("S3: {message}"),
        })
    }

    /// Many models are only served through an « inference profile », which is the name of the model
    /// after the area of the region. The refusal of AWS tells when one is needed.
    async fn call(
        &self,
        model: &str,
        action: &str,
        body: &Value,
    ) -> Result<reqwest::Response, LlmError> {
        let kept = format!("bedrock {} {} {model}", self.runtime, self.region);
        let known = tokens::get(&kept);
        let body = body.to_string().into_bytes();
        let post = async |m: &str| {
            let url = format!("{}/model/{}/{action}", self.runtime, encode(m));
            self.send(reqwest::Method::POST, &url, body.clone()).await
        };
        let first = post(known.as_deref().unwrap_or(model)).await;
        let Err(LlmError::Provider { message, .. }) = &first else {
            return first;
        };
        if known.is_some() || !message.contains("on-demand throughput") {
            return first;
        }
        for area in areas(&self.region) {
            let name = format!("{area}.{model}");
            if let Ok(r) = post(&name).await {
                tokens::put(kept, &name, 86_400);
                return Ok(r);
            }
        }
        first
    }

    /// Models offered in the region. `output`: `TEXT` or `EMBEDDING`.
    pub async fn models(&self, output: &str) -> Result<Vec<String>, LlmError> {
        let url = format!(
            "{}/foundation-models?byOutputModality={output}",
            self.control
        );
        let v: Value = self
            .send(reqwest::Method::GET, &url, vec![])
            .await?
            .json()
            .await?;
        let mut out: Vec<String> = v["modelSummaries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["modelId"].as_str().map(str::to_string))
            .collect();
        out.sort();
        out.dedup();
        Ok(out)
    }
}

fn parse(url: &str) -> Result<reqwest::Url, LlmError> {
    reqwest::Url::parse(url)
        .map_err(|_| LlmError::Config("AWS: the address of the service is not valid".into()))
}

fn areas(region: &str) -> &'static [&'static str] {
    match region {
        "ap-northeast-1" | "ap-northeast-3" => &["jp", "apac", "global"],
        "ap-southeast-2" => &["au", "apac", "global"],
        r if r.starts_with("us-gov-") => &["us-gov"],
        r if r.starts_with("us-") => &["us", "global"],
        r if r.starts_with("eu-") => &["eu", "global"],
        r if r.starts_with("ap-") => &["apac", "global"],
        r if r.starts_with("ca-") => &["ca", "us", "global"],
        _ => &["global"],
    }
}

// ------------------------------------------------------------------ event stream

/// Takes the first complete message of the buffer: its headers and its payload.
fn next_event(buf: &mut Vec<u8>) -> Result<Option<(BTreeMap<String, String>, Vec<u8>)>, LlmError> {
    let bad = || LlmError::InvalidResponse("damaged event of AWS Bedrock".into());
    let int = |b: &[u8], at: usize| {
        b.get(at..at + 4)
            .and_then(|x| x.try_into().ok())
            .map(u32::from_be_bytes)
    };
    let (Some(total), Some(head), Some(crc)) = (int(buf, 0), int(buf, 4), int(buf, 8)) else {
        return Ok(None);
    };
    let (total, head) = (total as usize, head as usize);
    if crc32fast::hash(&buf[..8]) != crc || total < 16 || head > total - 16 {
        return Err(bad());
    }
    if buf.len() < total {
        return Ok(None);
    }
    let msg: Vec<u8> = buf.drain(..total).collect();
    if int(&msg, total - 4) != Some(crc32fast::hash(&msg[..total - 4])) {
        return Err(bad());
    }
    let mut headers = BTreeMap::new();
    let mut h = &msg[12..12 + head];
    while let Some((&n, rest)) = h.split_first() {
        let (name, rest) = rest.split_at_checked(n as usize).ok_or_else(bad)?;
        let (&kind, rest) = rest.split_first().ok_or_else(bad)?;
        let (size, rest) = match kind {
            0 | 1 => (0, rest),
            2 => (1, rest),
            3 => (2, rest),
            4 => (4, rest),
            5 | 8 => (8, rest),
            9 => (16, rest),
            6 | 7 => {
                let (l, rest) = rest.split_at_checked(2).ok_or_else(bad)?;
                (u16::from_be_bytes([l[0], l[1]]) as usize, rest)
            }
            _ => return Err(bad()),
        };
        let (value, rest) = rest.split_at_checked(size).ok_or_else(bad)?;
        if kind == 7 {
            headers.insert(
                String::from_utf8_lossy(name).into_owned(),
                String::from_utf8_lossy(value).into_owned(),
            );
        }
        h = rest;
    }
    Ok(Some((headers, msg[12 + head..total - 4].to_vec())))
}

// ------------------------------------------------------------------ chat

pub struct BedrockChat {
    pub aws: Aws,
    pub model: String,
    /// Served from any region: `global.` before the name.
    pub global: bool,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub fast: bool,
}

fn usage(v: &Value) -> Option<Usage> {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    v.is_object().then(|| Usage {
        input_tokens: n("inputTokens"),
        output_tokens: n("outputTokens"),
        total_tokens: n("totalTokens"),
    })
}

fn call_id(id: &Value) -> String {
    id.as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple()))
}

impl BedrockChat {
    pub fn build_body(&self, req: &ChatRequest) -> Value {
        let mut system: Vec<String> = vec![];
        let mut messages: Vec<(&str, Vec<Value>)> = vec![];
        for m in &req.messages {
            let mut parts = vec![];
            let text = |t: &str| (!t.trim().is_empty()).then(|| json!({"text": t}));
            match m.role {
                Role::System => {
                    system.push(m.content.clone());
                    continue;
                }
                // Tool blocks are refused in a request that offers no tool.
                Role::Tool if req.tools.is_empty() => {
                    let name = m.name.as_deref().unwrap_or("tool");
                    parts.push(json!({"text": format!("Result of {name}: {}", m.content)}));
                }
                Role::Tool => parts.push(json!({"toolResult": {
                    "toolUseId": m.tool_call_id.clone().unwrap_or_default(),
                    "content": [{"text": if m.content.is_empty() { "(empty)" } else { &m.content }}]}})),
                Role::User => {
                    parts.extend(text(&m.content));
                    for i in &m.images {
                        if let Some(d) = &i.data {
                            let format = i.mime.trim_start_matches("image/").replace("jpg", "jpeg");
                            parts.push(json!({"image": {"format": format, "source": {"bytes": d}}}));
                        }
                    }
                }
                Role::Assistant => {
                    parts.extend(text(&m.content));
                    for c in &m.tool_calls {
                        parts.push(if req.tools.is_empty() {
                            json!({"text": format!("Call of {}: {}", c.name, c.arguments)})
                        } else {
                            json!({"toolUse": {"toolUseId": c.id, "name": c.name, "input": c.arguments}})
                        });
                    }
                }
            }
            if parts.is_empty() {
                continue;
            }
            let role = if m.role == Role::Assistant {
                "assistant"
            } else {
                "user"
            };
            // The roles must alternate, and the results of one turn come together.
            match messages.last_mut() {
                Some((r, p)) if *r == role => p.append(&mut parts),
                _ => messages.push((role, parts)),
            }
        }
        if let Some(schema) = &req.response_schema {
            let mut t = "Respond only with a JSON object".to_string();
            if !schema.is_null() {
                t.push_str(&format!(" matching this JSON schema: {schema}"));
            }
            system.push(format!("{t}."));
        }
        let messages: Vec<Value> = messages
            .into_iter()
            .map(|(r, p)| json!({"role": r, "content": p}))
            .collect();
        let mut body = json!({"messages": messages});
        let system = system.join("\n\n");
        if !system.trim().is_empty() {
            body["system"] = json!([{"text": system}]);
        }
        let mut cfg = Map::new();
        if let Some(t) = self.temperature {
            cfg.insert("temperature".into(), json!(t));
        }
        if let Some(t) = self.max_tokens {
            cfg.insert("maxTokens".into(), json!(t));
        }
        if !cfg.is_empty() {
            body["inferenceConfig"] = Value::Object(cfg);
        }
        if self.fast {
            body["performanceConfig"] = json!({"latency": "optimized"});
        }
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| json!({"toolSpec": {"name": t.name, "description": t.description, "inputSchema": {"json": t.parameters}}}))
                .collect();
            body["toolConfig"] = json!({"tools": tools});
        }
        body
    }
}

#[async_trait]
impl ChatModel for BedrockChat {
    fn model_name(&self) -> String {
        self.model.clone()
    }
    fn provider(&self) -> &'static str {
        "awsChatBedrock"
    }

    async fn chat(
        &self,
        req: ChatRequest,
        on_delta: DeltaCallback<'_>,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, LlmError> {
        crate::refuse_addresses(&req, "AWS Bedrock")?;
        let body = self.build_body(&req);
        let model = if self.global && !self.model.starts_with("arn:") {
            format!("global.{}", self.model.trim_start_matches("global."))
        } else {
            self.model.clone()
        };
        let action = if req.stream {
            "converse-stream"
        } else {
            "converse"
        };
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(LlmError::Aborted),
            r = self.aws.call(&model, action, &body) => r?,
        };
        let mut out = ChatResponse {
            model: self.model.clone(),
            ..Default::default()
        };
        if !req.stream {
            let v: Value = resp.json().await?;
            let parts = v
                .pointer("/output/message/content")
                .and_then(Value::as_array)
                .ok_or_else(|| LlmError::InvalidResponse(v.to_string()))?;
            for p in parts {
                if let Some(t) = p["text"].as_str() {
                    out.content.push_str(t);
                }
                if let Some(t) = p
                    .pointer("/reasoningContent/reasoningText/text")
                    .and_then(Value::as_str)
                {
                    out.reasoning.get_or_insert_with(String::new).push_str(t);
                }
                if let Some(c) = p.get("toolUse") {
                    out.tool_calls.push(ToolCall {
                        id: call_id(&c["toolUseId"]),
                        name: c["name"].as_str().unwrap_or_default().into(),
                        arguments: c["input"].clone(),
                    });
                }
            }
            out.usage = usage(&v["usage"]);
            return Ok(out);
        }
        let mut stream = resp.bytes_stream();
        let mut buf = vec![];
        let mut ended = false;
        // block -> (id, name, arguments)
        let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
        loop {
            let chunk = tokio::select! {
                _ = cancel.cancelled() => return Err(LlmError::Aborted),
                c = stream.next() => c,
            };
            let Some(chunk) = chunk else { break };
            buf.extend_from_slice(&chunk?);
            while let Some((head, payload)) = next_event(&mut buf)? {
                let v: Value = serde_json::from_slice(&payload).unwrap_or_default();
                let get = |k: &str| head.get(k).map(String::as_str).unwrap_or("");
                if get(":message-type") != "event" {
                    let kind = [get(":exception-type"), get(":error-code")].concat();
                    let text = v["message"]
                        .as_str()
                        .unwrap_or("the stream was interrupted");
                    return Err(LlmError::Provider {
                        status: if kind.starts_with("throttling") {
                            429
                        } else {
                            500
                        },
                        message: format!("{kind} {text}").trim().to_string(),
                    });
                }
                let block = v["contentBlockIndex"].as_u64().unwrap_or(0);
                match get(":event-type") {
                    "contentBlockStart" => {
                        if let Some(c) = v.pointer("/start/toolUse") {
                            let name = c["name"].as_str().unwrap_or_default().into();
                            calls.insert(block, (call_id(&c["toolUseId"]), name, String::new()));
                        }
                    }
                    "contentBlockDelta" => {
                        let d = &v["delta"];
                        if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                            out.content.push_str(t);
                            on_delta(StreamDelta::Token(t.into()));
                        }
                        if let Some(t) = d.pointer("/reasoningContent/text").and_then(Value::as_str)
                        {
                            out.reasoning.get_or_insert_with(String::new).push_str(t);
                            on_delta(StreamDelta::Thinking(t.into()));
                        }
                        if let Some(t) = d.pointer("/toolUse/input").and_then(Value::as_str)
                            && let Some(c) = calls.get_mut(&block)
                        {
                            c.2.push_str(t);
                        }
                    }
                    "messageStop" => ended = true,
                    "metadata" => out.usage = usage(&v["usage"]),
                    _ => {}
                }
            }
        }
        if !ended {
            return Err(LlmError::Network(
                "AWS Bedrock closed the stream before the end of the answer".into(),
            ));
        }
        out.tool_calls = calls
            .into_values()
            .map(|(id, name, args)| ToolCall {
                id,
                name,
                arguments: crate::openai::parse_arguments(&args),
            })
            .collect();
        Ok(out)
    }
}

// ------------------------------------------------------------------ embeddings

pub struct BedrockEmbeddings {
    pub aws: Aws,
    pub model: String,
    pub input_type: String,
}

/// Number of texts of one call, or `None` for the families with another format.
pub fn embedding_batch(model: &str) -> Option<usize> {
    if model.contains("cohere.embed") {
        Some(96)
    } else {
        model.contains("titan-embed").then_some(1)
    }
}

#[async_trait]
impl Embeddings for BedrockEmbeddings {
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let cohere = self.model.contains("cohere.embed");
        let body = if cohere {
            json!({"texts": texts, "input_type": self.input_type, "embedding_types": ["float"]})
        } else {
            json!({"inputText": texts.first()})
        };
        let resp = self.aws.call(&self.model, "invoke", &body).await?;
        let v: Value = resp.json().await?;
        if !cohere {
            return Ok(vec![to_vec(v.get("embedding"))]);
        }
        // An array, or an object by type.
        let e = &v["embeddings"];
        Ok(e.as_array()
            .or_else(|| e["float"].as_array())
            .map(|a| a.iter().map(|x| to_vec(Some(x))).collect())
            .unwrap_or_default())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Message of the event stream, as AWS builds it.
    pub fn event(kind: &str, name: &str, payload: &Value) -> Vec<u8> {
        let mut head = vec![];
        for (k, v) in [
            (":message-type", kind),
            (
                if kind == "event" {
                    ":event-type"
                } else {
                    ":exception-type"
                },
                name,
            ),
        ] {
            head.push(k.len() as u8);
            head.extend(k.bytes());
            head.push(7);
            head.extend((v.len() as u16).to_be_bytes());
            head.extend(v.bytes());
        }
        let body = payload.to_string().into_bytes();
        let mut out = ((16 + head.len() + body.len()) as u32)
            .to_be_bytes()
            .to_vec();
        out.extend((head.len() as u32).to_be_bytes());
        out.extend(crc32fast::hash(&out).to_be_bytes());
        out.extend(head);
        out.extend(body);
        out.extend(crc32fast::hash(&out).to_be_bytes());
        out
    }

    /// « get-vanilla » of the test suite that AWS publishes for Signature Version 4.
    #[test]
    fn signature_of_the_test_suite_of_aws() {
        let keys = Keys {
            id: "AKIDEXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            session: String::new(),
        };
        let now = DateTime::parse_from_rfc3339("2015-08-30T12:36:00Z")
            .unwrap()
            .to_utc();
        let url = parse("https://example.amazonaws.com/").unwrap();
        let h = sign("GET", &url, b"", ("service", "us-east-1"), &keys, now);
        assert_eq!(
            h.last().unwrap().1,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }

    /// « GET Bucket (List Objects) » of the examples that the documentation of S3 publishes.
    #[test]
    fn signature_of_the_documentation_of_s3() {
        let keys = Keys {
            id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            session: String::new(),
        };
        let now = DateTime::parse_from_rfc3339("2013-05-24T00:00:00Z")
            .unwrap()
            .to_utc();
        let url = parse("https://examplebucket.s3.amazonaws.com/?max-keys=2&prefix=J").unwrap();
        let h = sign("GET", &url, b"", ("s3", "us-east-1"), &keys, now);
        assert!(h.last().unwrap().1.ends_with(
            "Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        ));
    }

    #[test]
    fn events_are_read_whole_and_checked() {
        let e = event("event", "messageStop", &json!({"stopReason": "end_turn"}));
        let mut buf = e[..20].to_vec();
        assert!(next_event(&mut buf).unwrap().is_none());
        buf.extend(&e[20..]);
        buf.extend(&e[..5]);
        let (h, p) = next_event(&mut buf).unwrap().unwrap();
        assert_eq!(h[":event-type"], "messageStop");
        assert_eq!(p, br#"{"stopReason":"end_turn"}"#);
        assert_eq!(buf.len(), 5);
        let mut bad = e.clone();
        let at = bad.len() - 6;
        bad[at] ^= 1;
        assert!(next_event(&mut bad).is_err());
    }
}
