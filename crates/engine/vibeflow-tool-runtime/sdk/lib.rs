//! What a custom tool of VibeFlow can use: `use vibeflow::*;`.
//!
//! This file is compiled with the code of each tool, for WebAssembly, by `rustc` alone: it depends on
//! no crate. The tool only reaches the network, its variables and its logs, through the host.
#![allow(dead_code)]

extern crate self as vibeflow;

use std::fmt;

mod tool;

/// Error of a tool: a text that the agent reads. `?` turns the usual errors into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl From<String> for Error {
    fn from(s: String) -> Self {
        Self(s)
    }
}
impl From<&str> for Error {
    fn from(s: &str) -> Self {
        Self(s.into())
    }
}
macro_rules! errors {
    ($($t:ty),*) => { $(impl From<$t> for Error { fn from(e: $t) -> Self { Self(e.to_string()) } })* };
}
errors!(
    std::num::ParseIntError,
    std::num::ParseFloatError,
    std::str::ParseBoolError,
    std::string::FromUtf8Error,
    std::fmt::Error,
    std::char::ParseCharError
);

pub type Result<T, E = Error> = std::result::Result<T, E>;

// ------------------------------------------------------------------ JSON

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    /// In the order of the text.
    Object(Vec<(String, Json)>),
}

static NULL: Json = Json::Null;

impl Json {
    pub fn parse(text: &str) -> Result<Json> {
        let mut p = Parser { s: text.as_bytes(), at: 0, depth: 0 };
        let v = p.value()?;
        p.space();
        if p.at < p.s.len() {
            return Err(p.fail("unexpected text after the value"));
        }
        Ok(v)
    }
    pub fn object() -> Json {
        Json::Object(vec![])
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    /// Value at `a.b.0.c`; `Null` when there is none.
    pub fn at(&self, path: &str) -> &Json {
        path.split('.').filter(|p| !p.is_empty()).fold(self, |v, p| match (v, p.parse::<usize>()) {
            (Json::Array(_), Ok(i)) => &v[i],
            _ => &v[p],
        })
    }
    pub fn set(&mut self, key: &str, value: impl Into<Json>) {
        if !matches!(self, Json::Object(_)) {
            *self = Json::object();
        }
        if let Json::Object(m) = self {
            let value = value.into();
            match m.iter_mut().find(|(k, _)| k == key) {
                Some(e) => e.1 = value,
                None => m.push((key.into(), value)),
            }
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64().filter(|n| n.fract() == 0.0).map(|n| n as i64)
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }
    /// Elements of an array; nothing for the other values.
    pub fn items(&self) -> &[Json] {
        match self {
            Json::Array(a) => a,
            _ => &[],
        }
    }
    /// Fields of an object; nothing for the other values.
    pub fn fields(&self) -> &[(String, Json)] {
        match self {
            Json::Object(m) => m,
            _ => &[],
        }
    }
    /// The text itself for a text, nothing for `null`, JSON for the others.
    pub fn text(&self) -> String {
        match self {
            Json::String(s) => s.clone(),
            Json::Null => String::new(),
            v => v.to_string(),
        }
    }
}

impl std::ops::Index<&str> for Json {
    type Output = Json;
    fn index(&self, key: &str) -> &Json {
        self.get(key).unwrap_or(&NULL)
    }
}
impl std::ops::Index<usize> for Json {
    type Output = Json;
    fn index(&self, i: usize) -> &Json {
        self.items().get(i).unwrap_or(&NULL)
    }
}

fn quoted(s: &str, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("\"")?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Number(n) if !n.is_finite() => f.write_str("null"),
            Json::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => write!(f, "{}", *n as i64),
            Json::Number(n) => write!(f, "{n}"),
            Json::String(s) => quoted(s, f),
            Json::Array(a) => {
                f.write_str("[")?;
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_str("]")
            }
            Json::Object(m) => {
                f.write_str("{")?;
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    quoted(k, f)?;
                    write!(f, ":{v}")?;
                }
                f.write_str("}")
            }
        }
    }
}

macro_rules! numbers {
    ($($t:ty),*) => { $(impl From<$t> for Json { fn from(n: $t) -> Self { Json::Number(n as f64) } })* };
}
numbers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);
impl From<bool> for Json {
    fn from(b: bool) -> Self {
        Json::Bool(b)
    }
}
impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Json::String(s.into())
    }
}
impl From<String> for Json {
    fn from(s: String) -> Self {
        Json::String(s)
    }
}
impl From<&String> for Json {
    fn from(s: &String) -> Self {
        Json::String(s.clone())
    }
}
impl From<&Json> for Json {
    fn from(v: &Json) -> Self {
        v.clone()
    }
}
impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(v: Option<T>) -> Self {
        v.map_or(Json::Null, Into::into)
    }
}
impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(v: Vec<T>) -> Self {
        Json::Array(v.into_iter().map(Into::into).collect())
    }
}

/// What `json!` accepts as a value. The value is copied: it can still be used after.
pub trait ToJson {
    fn to_json(&self) -> Json;
}
macro_rules! to_json {
    ($($t:ty),*) => { $(impl ToJson for $t { fn to_json(&self) -> Json { Json::from(self.clone()) } })* };
}
to_json!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64, bool, String, Json);
impl ToJson for str {
    fn to_json(&self) -> Json {
        self.into()
    }
}
impl<T: ToJson + ?Sized> ToJson for &T {
    fn to_json(&self) -> Json {
        (**self).to_json()
    }
}
impl<T: ToJson> ToJson for Option<T> {
    fn to_json(&self) -> Json {
        self.as_ref().map_or(Json::Null, T::to_json)
    }
}
impl<T: ToJson> ToJson for [T] {
    fn to_json(&self) -> Json {
        Json::Array(self.iter().map(T::to_json).collect())
    }
}
impl<T: ToJson> ToJson for Vec<T> {
    fn to_json(&self) -> Json {
        self.as_slice().to_json()
    }
}

/// `json!({"name": value, "list": [1, 2]})`
#[macro_export]
macro_rules! json {
    (null) => { $crate::Json::Null };
    ([ $($t:tt)* ]) => {{
        #[allow(unused_mut)]
        let mut list: Vec<$crate::Json> = vec![];
        $crate::json_items!(list () $($t)*);
        $crate::Json::Array(list)
    }};
    ({ $($t:tt)* }) => {{
        #[allow(unused_mut)]
        let mut object = $crate::Json::object();
        $crate::json_fields!(object $($t)*);
        object
    }};
    ($e:expr) => { $crate::ToJson::to_json(&$e) };
}
#[doc(hidden)]
#[macro_export]
macro_rules! json_items {
    ($l:ident ()) => {};
    ($l:ident ($($v:tt)+)) => { $l.push($crate::json!($($v)+)); };
    ($l:ident ($($v:tt)+) , $($r:tt)*) => { $l.push($crate::json!($($v)+)); $crate::json_items!($l () $($r)*); };
    ($l:ident ($($v:tt)*) $n:tt $($r:tt)*) => { $crate::json_items!($l ($($v)* $n) $($r)*); };
}
#[doc(hidden)]
#[macro_export]
macro_rules! json_fields {
    ($o:ident) => {};
    ($o:ident $k:tt : $($r:tt)*) => { $crate::json_field!($o $k () $($r)*); };
}
#[doc(hidden)]
#[macro_export]
macro_rules! json_field {
    ($o:ident $k:tt ($($v:tt)+)) => { $o.set($k.as_ref(), $crate::json!($($v)+)); };
    ($o:ident $k:tt ($($v:tt)+) , $($r:tt)*) => { $o.set($k.as_ref(), $crate::json!($($v)+)); $crate::json_fields!($o $($r)*); };
    ($o:ident $k:tt ($($v:tt)*) $n:tt $($r:tt)*) => { $crate::json_field!($o $k ($($v)* $n) $($r)*); };
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn fail(&self, what: &str) -> Error {
        Error(format!("Invalid JSON at byte {}: {what}", self.at))
    }
    fn space(&mut self) {
        while matches!(self.s.get(self.at), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }
    fn word(&mut self, w: &str, v: Json) -> Result<Json> {
        if self.s[self.at..].starts_with(w.as_bytes()) {
            self.at += w.len();
            return Ok(v);
        }
        Err(self.fail("unknown word"))
    }
    fn value(&mut self) -> Result<Json> {
        self.space();
        match self.s.get(self.at) {
            None => Err(self.fail("the text ends too early")),
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(c @ (b'[' | b'{')) => {
                self.depth += 1;
                if self.depth > 200 {
                    return Err(self.fail("too many levels"));
                }
                let v = if *c == b'[' { self.array() } else { self.map() };
                self.depth -= 1;
                v
            }
            Some(_) => {
                let from = self.at;
                while matches!(self.s.get(self.at), Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) {
                    self.at += 1;
                }
                let t = std::str::from_utf8(&self.s[from..self.at]).unwrap_or("");
                t.parse().map(Json::Number).map_err(|_| self.fail("a value is expected"))
            }
        }
    }
    /// After an element: `true` when another one follows.
    fn next(&mut self, end: u8) -> Result<bool> {
        self.space();
        let c = self.s.get(self.at).copied();
        self.at += 1;
        match c {
            Some(b',') => Ok(true),
            Some(c) if c == end => Ok(false),
            _ => Err(self.fail("a comma is expected")),
        }
    }
    fn empty(&mut self, end: u8) -> bool {
        self.at += 1;
        self.space();
        let empty = self.s.get(self.at) == Some(&end);
        self.at += empty as usize;
        empty
    }
    fn array(&mut self) -> Result<Json> {
        let mut out = vec![];
        if self.empty(b']') {
            return Ok(Json::Array(out));
        }
        loop {
            out.push(self.value()?);
            if !self.next(b']')? {
                return Ok(Json::Array(out));
            }
        }
    }
    fn map(&mut self) -> Result<Json> {
        let mut out = vec![];
        if self.empty(b'}') {
            return Ok(Json::Object(out));
        }
        loop {
            self.space();
            if self.s.get(self.at) != Some(&b'"') {
                return Err(self.fail("a name is expected"));
            }
            let k = self.string()?;
            self.space();
            if self.s.get(self.at) != Some(&b':') {
                return Err(self.fail("a colon is expected"));
            }
            self.at += 1;
            out.push((k, self.value()?));
            if !self.next(b'}')? {
                return Ok(Json::Object(out));
            }
        }
    }
    fn hex(&mut self) -> Result<u32> {
        let t = self.s.get(self.at..self.at + 4).and_then(|h| std::str::from_utf8(h).ok());
        let n = t.and_then(|t| u32::from_str_radix(t, 16).ok());
        self.at += 4;
        n.ok_or_else(|| self.fail("four hexadecimal digits are expected"))
    }
    fn string(&mut self) -> Result<String> {
        self.at += 1;
        let mut out = vec![];
        loop {
            let Some(c) = self.s.get(self.at).copied() else {
                return Err(self.fail("a text is not closed"));
            };
            self.at += 1;
            match c {
                b'"' => return Ok(String::from_utf8(out)?),
                b'\\' => {
                    let e = self.s.get(self.at).copied().unwrap_or(0);
                    self.at += 1;
                    let c = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let mut n = self.hex()?;
                            if (0xD800..0xDC00).contains(&n) && self.s[self.at.min(self.s.len())..].starts_with(b"\\u") {
                                self.at += 2;
                                let low = self.hex()?;
                                n = 0x10000 + ((n - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            char::from_u32(n).unwrap_or('\u{FFFD}')
                        }
                        b'"' | b'\\' | b'/' => e as char,
                        _ => return Err(self.fail("unknown escape")),
                    };
                    out.extend(c.encode_utf8(&mut [0; 4]).bytes());
                }
                c => out.push(c),
            }
        }
    }
}

// ------------------------------------------------------------------ input

/// Arguments chosen by the agent, variables of the workspace and state of the conversation.
pub struct Input {
    all: Json,
}

impl Input {
    /// Text of an argument, empty when it was not given.
    pub fn text(&self, name: &str) -> String {
        self.all["args"][name].text()
    }
    pub fn number(&self, name: &str) -> Option<f64> {
        let v = &self.all["args"][name];
        v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
    }
    pub fn flag(&self, name: &str) -> bool {
        let v = &self.all["args"][name];
        v.as_bool().unwrap_or_else(|| v.as_str() == Some("true"))
    }
    /// Whether the agent gave this argument.
    pub fn has(&self, name: &str) -> bool {
        !self.all["args"][name].is_null()
    }
    /// Every argument.
    pub fn args(&self) -> &Json {
        &self.all["args"]
    }
    /// Variable of the workspace: the place for keys and tokens.
    pub fn var(&self, name: &str) -> Result<String> {
        match self.all["vars"].get(name) {
            Some(v) if !v.text().is_empty() => Ok(v.text()),
            _ => Err(Error(format!("Create the variable {name} in the Variables page"))),
        }
    }
    /// `sessionId`, `chatId`, `chatflowId`, `input` and `state`.
    pub fn flow(&self) -> &Json {
        &self.all["flow"]
    }
}

// ------------------------------------------------------------------ host

#[link(wasm_import_module = "vibeflow")]
unsafe extern "C" {
    /// Runs an operation on a text and returns the length of its result.
    fn call(op: u32, ptr: *const u8, len: usize) -> usize;
    /// Copies the last result to `ptr`.
    fn take(ptr: *mut u8);
}

fn host(op: u32, text: &str) -> String {
    let mut out = vec![0; unsafe { call(op, text.as_ptr(), text.len()) }];
    unsafe { take(out.as_mut_ptr()) };
    String::from_utf8_lossy(&out).into_owned()
}

/// Writes a line in the logs of the server.
pub fn log(line: impl fmt::Display) {
    host(2, &line.to_string());
}

/// Waits. The time counts in the longest duration of the tool.
pub fn sleep_ms(ms: u64) {
    host(3, &ms.to_string());
}

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    host(4, "").parse().unwrap_or(0)
}

/// Date and time in a time zone, such as `Europe/Paris`, written as the format of `strftime` asks.
pub fn local_time(zone: &str, format: &str) -> Result<String> {
    let v = Json::parse(&host(6, &json!([zone, format]).to_string()))?;
    match v["error"].as_str() {
        Some(e) => Err(e.into()),
        None => Ok(v["text"].text()),
    }
}

/// Text placed in an address.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Request to a web service.
pub struct Request {
    method: String,
    url: String,
    headers: Json,
    body: Option<String>,
}

pub fn request(method: &str, url: impl Into<String>) -> Request {
    Request { method: method.into(), url: url.into(), headers: Json::object(), body: None }
}
pub fn get(url: impl Into<String>) -> Request {
    request("GET", url)
}
pub fn post(url: impl Into<String>) -> Request {
    request("POST", url)
}

impl Request {
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.set(name, value.into());
        self
    }
    pub fn bearer(self, token: impl fmt::Display) -> Self {
        self.header("Authorization", format!("Bearer {token}"))
    }
    pub fn query(mut self, name: &str, value: impl fmt::Display) -> Self {
        self.url.push(if self.url.contains('?') { '&' } else { '?' });
        self.url += &format!("{}={}", encode(name), encode(&value.to_string()));
        self
    }
    pub fn body(mut self, text: impl Into<String>) -> Self {
        self.body = Some(text.into());
        self
    }
    pub fn json(self, value: impl Into<Json>) -> Self {
        let body = value.into().to_string();
        self.header("Content-Type", "application/json").body(body)
    }
    /// Sends the request. An answer such as 404 is not an error: see [`Response::ok`].
    pub fn send(self) -> Result<Response> {
        let r = json!({"method": self.method, "url": self.url, "headers": self.headers, "body": self.body});
        let v = Json::parse(&host(1, &r.to_string()))?;
        if let Some(e) = v["error"].as_str() {
            return Err(e.into());
        }
        Ok(Response {
            status: v["status"].as_i64().unwrap_or(0) as u16,
            headers: v["headers"].clone(),
            body: v["body"].text(),
        })
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Json,
    pub body: String,
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
    /// The answer, or an error that quotes it when the service refused the request.
    pub fn ok(self) -> Result<Self> {
        if self.is_success() {
            return Ok(self);
        }
        let start: String = self.body.chars().take(2000).collect();
        Err(Error(format!("HTTP {}: {start}", self.status)))
    }
    pub fn text(&self) -> String {
        self.body.clone()
    }
    pub fn json(&self) -> Result<Json> {
        Json::parse(&self.body)
    }
    pub fn header(&self, name: &str) -> String {
        let h = self.headers.fields().iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
        h.map(|(_, v)| v.text()).unwrap_or_default()
    }
}

/// What a tool may return.
pub trait Output {
    fn output(self) -> Result<String>;
}
impl Output for String {
    fn output(self) -> Result<String> {
        Ok(self)
    }
}
impl Output for &str {
    fn output(self) -> Result<String> {
        Ok(self.into())
    }
}
impl Output for Json {
    fn output(self) -> Result<String> {
        Ok(self.text())
    }
}
impl<T: Output, E: Into<Error>> Output for std::result::Result<T, E> {
    fn output(self) -> Result<String> {
        self.map_err(Into::into)?.output()
    }
}

#[unsafe(no_mangle)]
extern "C" fn vibeflow_run() {
    std::panic::set_hook(Box::new(|p| {
        host(5, &json!({"error": format!("The tool stopped: {p}")}).to_string());
    }));
    let r = Json::parse(&host(0, "")).and_then(|all| tool::run(&Input { all }).output());
    let out = match r {
        Ok(text) => json!({"text": text}),
        Err(e) => json!({"error": e.0}),
    };
    host(5, &out.to_string());
}
