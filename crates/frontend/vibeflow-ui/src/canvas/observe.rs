//! « Live observatory »: follows the executions started by the webhook of an agentflow.

use crate::api::{self, Abort, Body};
use crate::chat::Trace;
use crate::dom;
use crate::ui::{Markdown, copy_button, icon, s};
use leptos::prelude::*;
use serde_json::{Map, Value, json};
use vibeflow_flow_model::FlowData;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Connecting,
    Idle,
    Listening,
    Running,
    Done,
    Stopped,
    Error,
}

impl State {
    /// `(label, class of the chip)`
    fn show(self) -> (&'static str, &'static str) {
        match self {
            Self::Connecting => ("CONNECTING", "chip run"),
            Self::Idle => ("IDLE", "chip"),
            Self::Listening => ("LISTENING", "chip ok live"),
            Self::Running => ("RUNNING", "chip warn live"),
            Self::Done => ("COMPLETED", "chip ok"),
            Self::Stopped => ("STOPPED", "chip run"),
            Self::Error => ("ERROR", "chip bad"),
        }
    }
}

fn quoted(t: &str) -> String {
    format!("'{}'", t.replace('\'', "'\\''"))
}

/// Request that a webhook accepts.
pub struct Call {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// Request that the start node accepts, with a value for every declared parameter.
pub fn webhook_call(url: &str, start: &Map<String, Value>) -> Call {
    let get = |k: &str| start.get(k).and_then(Value::as_str).unwrap_or("");
    let rows = |k: &str| -> Vec<(String, Value)> {
        start
            .get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| !s(p, "name").is_empty())
            .map(|p| {
                let v = match p["type"].as_str().unwrap_or("string") {
                    "number" => json!(1),
                    "boolean" => json!(true),
                    "object" => json!({}),
                    t if t.starts_with("array") => json!([]),
                    _ => json!("text"),
                };
                (s(p, "name"), v)
            })
            .collect()
    };
    let plain = |v: &Value| {
        v.as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string())
    };
    let query: Vec<String> = rows("webhookQueryParams")
        .iter()
        .map(|(k, v)| format!("{k}={}", plain(v)))
        .collect();
    let url = if query.is_empty() {
        url.to_string()
    } else {
        format!("{url}?{}", query.join("&"))
    };
    let method = Some(get("webhookMethod"))
        .filter(|m| !m.is_empty())
        .unwrap_or("POST");
    let headers = rows("webhookHeaderParams").into_iter();
    let mut headers: Vec<(String, String)> = headers.map(|(k, v)| (k, plain(&v))).collect();
    let mut body = None;
    let signed = start.get("webhookEnableAuth") == Some(&json!(true));
    let name = get("webhookSignatureHeader");
    if signed && !name.is_empty() {
        let plain = get("webhookSignatureType") == "plain-token";
        let v = if plain {
            "<webhook-secret>"
        } else {
            "<hmac-signature-of-the-body>"
        };
        headers.push((name.into(), v.into()));
    }
    if method != "GET" {
        let form = get("webhookContentType").contains("urlencoded");
        let kind = if form {
            "x-www-form-urlencoded"
        } else {
            "json"
        };
        headers.push(("Content-Type".into(), format!("application/{kind}")));
        let fields = rows("webhookBodyParams");
        body = Some(if form {
            fields
                .iter()
                .map(|(k, v)| format!("{k}={}", plain(v)))
                .collect::<Vec<_>>()
                .join("&")
        } else {
            Value::Object(fields.into_iter().collect()).to_string()
        });
    }
    let method = method.to_string();
    Call {
        url,
        method,
        headers,
        body,
    }
}

pub fn curl(url: &str, start: &Map<String, Value>) -> String {
    let c = webhook_call(url, start);
    let mut out = format!("curl -X {} {}", c.method, quoted(&c.url));
    for (k, v) in c.headers {
        out.push_str(&format!(" \\\n  -H {}", quoted(&format!("{k}: {v}"))));
    }
    if let Some(b) = c.body {
        out.push_str(&format!(" \\\n  -d {}", quoted(&b)));
    }
    out
}

#[component]
pub fn Observatory(
    flow_id: String,
    /// The saved flow: it is the one that the webhook runs.
    row: RwSignal<Value>,
    #[prop(into)] on_status: Callback<(String, String, String)>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let state = RwSignal::new(State::Connecting);
    let (wide, error) = (RwSignal::new(false), RwSignal::new(String::new()));
    let (answer, chat) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let trace = RwSignal::new(Value::Null);
    let started = RwSignal::new(None::<f64>);
    let elapsed = RwSignal::new(0.0f64);
    let runs = RwSignal::new(0u32);
    let abort = StoredValue::new_local(None::<Abort>);
    let listener = StoredValue::new(String::new());
    let base = StoredValue::new(format!("/webhook-listener/{flow_id}"));

    let finish = move |last: State| {
        if let Some(t) = started.get_untracked() {
            elapsed.set((js_sys::Date::now() - t) / 1000.0);
        }
        started.set(None);
        state.set(last);
        let n = runs.get_untracked();
        // The result stays on screen; the next execution is awaited.
        dom::timeout(3000, move || {
            if runs.try_get_untracked() == Some(n)
                && state.try_get_untracked() == Some(last)
                && !listener.with_value(String::is_empty)
            {
                state.set(State::Listening);
            }
        });
    };
    let outcome = StoredValue::new(State::Done);
    let on_event = move |event: &str, data: &Value| {
        if state.is_disposed() {
            return;
        }
        let begin = move || {
            if started.with_untracked(Option::is_none) {
                runs.update(|n| *n += 1);
                started.set(Some(js_sys::Date::now()));
                elapsed.set(0.0);
                answer.set(String::new());
                error.set(String::new());
                trace.set(Value::Null);
                outcome.set_value(State::Done);
                on_status.run((String::new(), String::new(), String::new()));
                state.set(State::Running);
            }
        };
        match event {
            "listenerReady" => state.set(State::Listening),
            "executionEnd" => {
                begin();
                finish(outcome.get_value());
            }
            "nextAgentFlow" => {
                begin();
                on_status.run((s(data, "nodeId"), s(data, "status"), String::new()));
            }
            "agentFlowExecutedData" => {
                begin();
                for n in data.as_array().into_iter().flatten() {
                    if let Some(e) = n["data"]["error"].as_str() {
                        on_status.run((s(n, "nodeId"), "ERROR".into(), e.into()));
                    }
                }
                trace.set(data.clone());
            }
            "token" => {
                begin();
                answer.update(|t| t.push_str(data.as_str().unwrap_or("")));
            }
            "metadata" => {
                chat.set(s(data, "chatId"));
                if let Some(t) = data["text"].as_str().filter(|t| !t.is_empty()) {
                    answer.set(t.into());
                }
                if data["status"] == "STOPPED" {
                    outcome.set_value(State::Stopped);
                }
            }
            "abort" => outcome.set_value(State::Stopped),
            "error" => {
                begin();
                error.set(
                    data.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| data.to_string()),
                );
                outcome.set_value(State::Error);
            }
            "agentFlowEvent" => begin(),
            _ => {}
        }
    };
    let connect = move || {
        state.set(State::Connecting);
        error.set(String::new());
        let Some(a) = Abort::new() else { return };
        abort.set_value(Some(a.clone()));
        let base = base.get_value();
        api::spawn(async move {
            let key = match api::post(&format!("{base}/register"), json!({})).await {
                Ok(v) => s(&v, "listenerId"),
                Err(e) => {
                    error.try_set(e.message);
                    state.try_set(State::Error);
                    return;
                }
            };
            if listener.try_set_value(key.clone()).is_some() {
                return;
            }
            let r = api::stream(
                "GET",
                &format!("{base}/stream/{key}"),
                Body::None,
                &a.0,
                on_event,
            )
            .await;
            listener.try_set_value(String::new());
            started.try_set(None);
            match r {
                Err(e) if e.status == 499 => {
                    state.try_set(State::Idle);
                }
                Err(e) => {
                    error.try_set(e.message);
                    state.try_set(State::Error);
                }
                Ok(()) => {
                    error.try_set("The server closed the connection".into());
                    state.try_set(State::Error);
                }
            }
        });
    };
    connect();
    // Clock of the execution in progress.
    api::spawn(async move {
        while !started.is_disposed() {
            if let Some(Some(t)) = started.try_get_untracked() {
                elapsed.try_set((js_sys::Date::now() - t) / 1000.0);
            }
            dom::sleep(100).await;
        }
    });
    let leave = move || {
        let key = listener
            .try_update_value(std::mem::take)
            .unwrap_or_default();
        if !key.is_empty() {
            let path = base.with_value(|b| format!("{b}/listener/{key}"));
            api::spawn(async move {
                let _ = api::delete(&path).await;
            });
        }
        if let Some(Some(a)) = abort.try_get_value() {
            a.0.abort();
        }
    };
    on_cleanup(leave);

    let start = Memo::new(move |_| {
        row.with(|r| FlowData::parse(&s(r, "flowData")).ok())
            .and_then(|f| f.start_node().map(|n| n.data.inputs.clone()))
            .unwrap_or_default()
    });
    let url = StoredValue::new(format!("{}/api/v1/webhook/{flow_id}", dom::origin()));
    let method = move || {
        start.with(|s| {
            s.get("webhookMethod")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
                .unwrap_or("POST")
                .to_string()
        })
    };
    view! {
        <div class="pop chatpop obs" class:wide=move || wide.get() role="region" aria-label="Live observatory">
            <div class="row" style="padding:10px 14px"><h3 class="grow">"Live observatory"</h3>
                <span role="status" class=move || state.get().show().1>{move || state.get().show().0}</span>
                <button class="ib sm" title="Expand or restore" aria-label="Expand or restore" on:click=move |_| wide.update(|w| *w = !*w)>{icon("expand")}</button>
                <button class="ib sm" title="Close" aria-label="Close" on:click=move |_| on_close.run(())>{icon("x")}</button>
            </div>
            <div class="col" style="padding:0 14px 14px;overflow:auto;flex:1">
                <div class="row"><span class="chip run">{method}</span><span class="mono small ellipsis grow" title=url.get_value()>{url.get_value()}</span>{copy_button(move || url.get_value(), "Copy URL")}</div>
                <div style="position:relative"><pre class="json">{move || start.with(|s| url.with_value(|u| curl(u, s)))}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(move || start.with_untracked(|s| url.with_value(|u| curl(u, s))), "Copy cURL")}</span></div>
                {move || match state.get() {
                    State::Error | State::Idle if listener.with_value(String::is_empty) => view! { <div><button class="btn outline sm" on:click=move |_| connect()>{icon("refresh")}"Listen again"</button></div> }.into_any(),
                    State::Listening if runs.get() == 0 => view! { <p class="muted">"Waiting for a call to this address. Every execution is shown here and on the canvas."</p> }.into_any(),
                    _ => ().into_any(),
                }}
                {move || (runs.get() > 0).then(|| view! { <div class="row small muted" title=move || chat.get()>{icon("clock")}{move || format!("{:.1} s", elapsed.get())}{move || started.with(Option::is_some).then_some(" · streaming…")}</div> })}
                {move || (!error.with(String::is_empty)).then(|| view! { <div class="alert bad pre" role="alert">{error.get()}</div> })}
                {move || Some(trace.get()).filter(Value::is_array).map(|t| view! { <Trace data=t/> })}
                <Show when=move || !answer.with(String::is_empty)><h3>"Output"</h3><div class="arr"><Markdown text=answer/></div></Show>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_matches_the_start_node() {
        let start = json!({"webhookMethod": "PUT", "webhookEnableAuth": true, "webhookSignatureHeader": "x-sign", "webhookSignatureType": "plain-token",
            "webhookBodyParams": [{"name": "it's", "type": "number"}], "webhookQueryParams": [{"name": "q"}]});
        let c = curl("http://h/w", start.as_object().unwrap());
        assert!(c.starts_with("curl -X PUT 'http://h/w?q=text'"), "{c}");
        assert!(c.contains("-H 'x-sign: <webhook-secret>'"), "{c}");
        assert!(c.ends_with(r#"-d '{"it'\''s":1}'"#), "{c}");
        let g = curl("u", json!({"webhookMethod": "GET"}).as_object().unwrap());
        assert_eq!(g, "curl -X GET 'u'");
    }
}
