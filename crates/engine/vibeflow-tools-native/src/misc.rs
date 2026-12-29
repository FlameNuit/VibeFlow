//! Lot 1 tools without a third-party service: Calculator, CurrentDateTime, Requests Get/Post/Put/Delete.

use async_trait::async_trait;
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::{Tool, ToolCallContext};

// ------------------------------------------------------------------ CALCULATOR

/// Arithmetic expression evaluator: `+ - * / % ^`, parentheses, unary minus, constants
/// `pi`, `e` and functions `sqrt abs sin cos tan asin acos atan ln log log10 log2 exp floor ceil round min max pow`.
pub fn evaluate_expression(src: &str) -> Result<f64, String> {
    let mut p = Parser {
        s: src.as_bytes(),
        i: 0,
    };
    let v = p.expr()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!(
            "Unexpected character '{}' at position {}",
            p.s[p.i] as char,
            p.i + 1
        ));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        while let Some(c) = self.peek() {
            match c {
                b'+' => {
                    self.i += 1;
                    v += self.term()?;
                }
                b'-' => {
                    self.i += 1;
                    v -= self.term()?;
                }
                _ => break,
            }
        }
        Ok(v)
    }
    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        while let Some(c) = self.peek() {
            match c {
                b'*' => {
                    self.i += 1;
                    v *= self.unary()?;
                }
                b'/' => {
                    self.i += 1;
                    v /= self.unary()?;
                }
                b'%' => {
                    self.i += 1;
                    v %= self.unary()?;
                }
                _ => break,
            }
        }
        Ok(v)
    }
    fn unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'-') => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(b'+') => {
                self.i += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }
    fn power(&mut self) -> Result<f64, String> {
        let base = self.atom()?;
        if self.peek() == Some(b'^')
            || (self.peek() == Some(b'*') && self.s.get(self.i + 1) == Some(&b'*'))
        {
            self.i += if self.s[self.i] == b'^' { 1 } else { 2 };
            let exp = self.unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }
    fn atom(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'(') => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(b')') {
                    return Err("Missing closing parenthesis".into());
                }
                self.i += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.')
                {
                    self.i += 1;
                }
                if self.i < self.s.len()
                    && (self.s[self.i] == b'e' || self.s[self.i] == b'E')
                    && self
                        .s
                        .get(self.i + 1)
                        .is_some_and(|c| c.is_ascii_digit() || *c == b'-' || *c == b'+')
                {
                    self.i += 2;
                    while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
                t.parse::<f64>().map_err(|_| format!("Invalid number {t}"))
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let start = self.i;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_')
                {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[start..self.i])
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match name.as_str() {
                    "pi" => return Ok(std::f64::consts::PI),
                    "e" => return Ok(std::f64::consts::E),
                    _ => {}
                }
                if self.peek() != Some(b'(') {
                    return Err(format!("Unknown symbol {name}"));
                }
                self.i += 1;
                let mut args = vec![];
                if self.peek() != Some(b')') {
                    loop {
                        args.push(self.expr()?);
                        match self.peek() {
                            Some(b',') => self.i += 1,
                            Some(b')') => break,
                            _ => return Err("Missing closing parenthesis".into()),
                        }
                    }
                }
                self.i += 1;
                let a = |n: usize| {
                    args.get(n)
                        .copied()
                        .ok_or_else(|| format!("{name} expects {} argument(s)", n + 1))
                };
                Ok(match name.as_str() {
                    "sqrt" => a(0)?.sqrt(),
                    "abs" => a(0)?.abs(),
                    "sin" => a(0)?.sin(),
                    "cos" => a(0)?.cos(),
                    "tan" => a(0)?.tan(),
                    "asin" => a(0)?.asin(),
                    "acos" => a(0)?.acos(),
                    "atan" => a(0)?.atan(),
                    "ln" => a(0)?.ln(),
                    "log" if args.len() == 2 => a(0)?.ln() / a(1)?.ln(),
                    "log" => a(0)?.ln(),
                    "log10" => a(0)?.log10(),
                    "log2" => a(0)?.log2(),
                    "exp" => a(0)?.exp(),
                    "floor" => a(0)?.floor(),
                    "ceil" => a(0)?.ceil(),
                    "round" => a(0)?.round(),
                    "pow" => a(0)?.powf(a(1)?),
                    "min" if !args.is_empty() => args.iter().copied().fold(f64::INFINITY, f64::min),
                    "max" if !args.is_empty() => {
                        args.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                    }
                    _ => return Err(format!("Unknown function {name}")),
                })
            }
            Some(c) => Err(format!("Unexpected character '{}'", c as char)),
            None => Err("Unexpected end of expression".into()),
        }
    }
}

fn format_number(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.12}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_string()
    }
}

pub struct CalculatorTool;

#[async_trait]
impl Tool for CalculatorTool {
    fn name(&self) -> String {
        "calculator".into()
    }
    fn description(&self) -> String {
        "Useful for getting the result of a math expression. The input to this tool should be a valid mathematical expression that could be executed by a simple calculator.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"input": {"type": "string", "description": "math expression"}}, "required": ["input"]})
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let input = args
            .get("input")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                if args.is_string() {
                    args.as_str().unwrap_or("").into()
                } else {
                    String::new()
                }
            });
        match evaluate_expression(&input) {
            Ok(v) => Ok(format_number(v)),
            Err(e) => Ok(format!("I don't know how to do that. {e}")),
        }
    }
}

// ------------------------------------------------------------------ CURRENT DATE TIME

pub struct CurrentDateTimeTool {
    pub timezone: String,
}

#[async_trait]
impl Tool for CurrentDateTimeTool {
    fn name(&self) -> String {
        "current_date_time".into()
    }
    fn description(&self) -> String {
        "Get today's day, date and time.".into()
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"timezone": {"type": "string", "description": "Optional IANA timezone, e.g. Europe/Paris"}}})
    }
    async fn call(&self, args: Value, _: &ToolCallContext) -> Result<String, NodeError> {
        let tz_name = args
            .get("timezone")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.timezone)
            .to_string();
        let now = chrono::Utc::now();
        let (text, iso) = match tz_name.parse::<chrono_tz::Tz>() {
            Ok(tz) if !tz_name.is_empty() => {
                let t = now.with_timezone(&tz);
                (
                    t.format("%A, %B %-d, %Y %H:%M:%S %Z").to_string(),
                    t.to_rfc3339(),
                )
            }
            _ => {
                let t = now.with_timezone(&chrono::Local);
                (
                    t.format("%A, %B %-d, %Y %H:%M:%S (UTC%:z)").to_string(),
                    t.to_rfc3339(),
                )
            }
        };
        Ok(
            json!({"currentDateTime": text, "iso": iso, "unixTimestamp": now.timestamp()})
                .to_string(),
        )
    }
}

// ------------------------------------------------------------------ REQUESTS

pub struct RequestTool {
    method: reqwest::Method,
    url: String,
    name: String,
    description: String,
    headers: Map<String, Value>,
    body: Option<Value>,
    params_schema: Option<Value>,
    max_output: usize,
}

fn parse_json_obj(v: Option<&Value>) -> Option<Value> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => serde_json::from_str(s).ok(),
        Value::Object(o) => Some(Value::Object(o.clone())),
        _ => None,
    }
}

impl RequestTool {
    pub fn from_config(node: &str, c: &Map<String, Value>) -> Self {
        let (method, verb) = match node {
            "requestsPost" => (reqwest::Method::POST, "Post"),
            "requestsPut" => (reqwest::Method::PUT, "Put"),
            "requestsDelete" => (reqwest::Method::DELETE, "Delete"),
            _ => (reqwest::Method::GET, "Get"),
        };
        let s = |k: &str| {
            c.get(&format!("requests{verb}{k}"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let lower = verb.to_lowercase();
        let schema_key = if verb == "Get" || verb == "Delete" {
            "QueryParamsSchema"
        } else {
            "BodySchema"
        };
        Self {
            url: s("Url"),
            name: Some(s("Name")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("requests_{lower}")),
            description: Some(s("Description")).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                format!("A portal to the internet. Use this when you need to send an HTTP {} request. Input should be a URL{}. The output will be the text response.", verb.to_uppercase(), if verb == "Post" || verb == "Put" { " and a JSON body" } else { "" })
            }),
            headers: parse_json_obj(c.get(&format!("requests{verb}Headers"))).and_then(|v| v.as_object().cloned()).unwrap_or_default(),
            body: parse_json_obj(c.get(&format!("request{verb}Body"))),
            params_schema: parse_json_obj(c.get(&format!("requests{verb}{schema_key}"))),
            max_output: c.get(&format!("requests{verb}MaxOutputLength")).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(2000) as usize,
            method,
        }
    }
    fn has_body(&self) -> bool {
        self.method == reqwest::Method::POST || self.method == reqwest::Method::PUT
    }
}

#[async_trait]
impl Tool for RequestTool {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn description(&self) -> String {
        self.description.clone()
    }
    fn schema(&self) -> Value {
        let mut props = Map::new();
        if self.url.is_empty() {
            props.insert(
                "url".into(),
                json!({"type": "string", "description": "Full URL"}),
            );
        }
        match &self.params_schema {
            Some(Value::Object(o)) if o.contains_key("properties") => {
                for (k, v) in o["properties"].as_object().into_iter().flatten() {
                    props.insert(k.clone(), v.clone());
                }
            }
            Some(Value::Object(o)) => {
                for (k, v) in o {
                    props.insert(k.clone(), v.clone());
                }
            }
            _ => {
                if self.has_body() {
                    props.insert(
                        "data".into(),
                        json!({"type": "object", "description": "JSON body"}),
                    );
                } else {
                    props.insert(
                        "params".into(),
                        json!({"type": "object", "description": "Query parameters"}),
                    );
                }
            }
        }
        json!({"type": "object", "properties": props})
    }
    async fn call(&self, args: Value, ctx: &ToolCallContext) -> Result<String, NodeError> {
        let mut url = if self.url.is_empty() {
            args.get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            self.url.clone()
        };
        if url.is_empty() {
            return Err(NodeError::Message("url is required".into()));
        }
        let mut fields: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
        fields.remove("url");
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| NodeError::Message(e.to_string()))?;
        let mut req;
        if self.has_body() {
            let body = match (fields.remove("data"), &self.body) {
                (Some(d), _) => d,
                (None, Some(Value::Object(base))) => {
                    let mut b = base.clone();
                    b.extend(fields);
                    Value::Object(b)
                }
                (None, _) => Value::Object(fields),
            };
            req = client.request(self.method.clone(), &url).json(&body);
        } else {
            let params = match fields.remove("params") {
                Some(Value::Object(p)) => p,
                _ => fields,
            };
            if !params.is_empty() {
                let q: Vec<String> = params
                    .iter()
                    .map(|(k, v)| {
                        format!(
                            "{}={}",
                            urlencode(k),
                            urlencode(
                                &v.as_str()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| v.to_string())
                            )
                        )
                    })
                    .collect();
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(&q.join("&"));
            }
            req = client.request(self.method.clone(), &url);
        }
        for (k, v) in &self.headers {
            req = req.header(
                k,
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            );
        }
        let res = tokio::select! {
            r = req.send() => r.map_err(|e| NodeError::Message(format!("Request failed: {e}")))?,
            _ = ctx.cancel.cancelled() => return Err(NodeError::Aborted),
        };
        let status = res.status();
        let text = res
            .text()
            .await
            .map_err(|e| NodeError::Message(e.to_string()))?;
        let text: String = text.chars().take(self.max_output).collect();
        if !status.is_success() {
            return Ok(format!("HTTP {status}: {text}"));
        }
        Ok(text)
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
