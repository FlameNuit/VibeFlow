//! Dialogs of a saved agentflow: API and sharing, template, schedule history.

use super::config::{column, save_with};
use super::observe::{curl, webhook_call};
use super::share::{Embed, Share};
use crate::auth::denied;
use crate::ui::{
    Dialog, Field, Loader, Opt, Pager, Select, Text, copy_button, parsed, s, status_chip, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

/// Text of a value in the language of a sample.
fn literal(v: &Value, python: bool, indent: usize) -> String {
    let pad = "    ".repeat(indent + 1);
    let end = "    ".repeat(indent);
    match v {
        Value::Bool(b) if python => if *b { "True" } else { "False" }.into(),
        Value::Null if python => "None".into(),
        Value::Object(m) if !m.is_empty() => {
            let l = m
                .iter()
                .map(|(k, v)| format!("{pad}{}: {}", json!(k), literal(v, python, indent + 1)));
            format!("{{\n{}\n{end}}}", l.collect::<Vec<_>>().join(",\n"))
        }
        Value::Array(l) if !l.is_empty() => {
            let l = l
                .iter()
                .map(|v| format!("{pad}{}", literal(v, python, indent + 1)));
            format!("[\n{}\n{end}]", l.collect::<Vec<_>>().join(",\n"))
        }
        v => v.to_string(),
    }
}

/// Example of a value of this type.
fn example(kind: &str, schema: &Value) -> Value {
    let fields = || {
        let m = schema.as_object().into_iter().flatten();
        let m = m.map(|(k, t)| (k.clone(), example(t.as_str().unwrap_or(""), &Value::Null)));
        Value::Object(m.collect())
    };
    match kind {
        "boolean" => json!(true),
        "number" => json!(1),
        "array" => json!([fields()]),
        "json" | "object" => fields(),
        k => match k.split_once(',') {
            // The names of the options.
            Some((first, _)) => json!(first.trim()),
            None => json!("example"),
        },
    }
}

/// `(node, parameter)` turned on in the settings; the variables have no node.
fn overridable(config: &Value) -> Vec<(String, Value)> {
    let on = |l: &Value| {
        let l = l.as_array().into_iter().flatten();
        l.filter(|p| p["enabled"] == true)
            .cloned()
            .collect::<Vec<_>>()
    };
    let nodes = config["nodes"].as_object().into_iter().flatten();
    let nodes = nodes.flat_map(|(n, l)| on(l).into_iter().map(move |p| (n.clone(), p)));
    let vars = on(&config["variables"]).into_iter();
    nodes.chain(vars.map(|v| (String::new(), v))).collect()
}

/// Request of the samples, with an example of each value that can be changed.
fn request(chosen: &[(String, Value)], streaming: bool) -> Value {
    let mut b = json!({"question": "Hey, how are you?"});
    if streaming {
        b["streaming"] = json!(true);
    }
    for (node, p) in chosen {
        let name = s(p, "name");
        if node.is_empty() {
            b["overrideConfig"]["vars"][name] = json!("example");
        } else {
            b["overrideConfig"][name] = example(&s(p, "type"), &p["schema"]);
        }
    }
    b
}

const SAMPLES: [&str; 4] = ["cURL", "Python", "JavaScript", "Streaming"];

/// Tabs of the dialog. A flow started by a webhook or by a schedule has no chat to show.
fn tabs(start: &str) -> &'static [&'static str] {
    match start {
        "webhookTrigger" | "scheduleInput" => &SAMPLES[..3],
        _ => &[
            "Embed",
            "cURL",
            "Python",
            "JavaScript",
            "Streaming",
            "Share Chatbot",
        ],
    }
}

/// Call of a webhook with what its start node declares.
fn webhook_sample(tab: usize, url: &str, start: &Map<String, Value>) -> String {
    let c = webhook_call(url, start);
    let headers = Value::Object(c.headers.into_iter().map(|(k, v)| (k, json!(v))).collect());
    let headers = literal(&headers, tab == 1, if tab == 1 { 0 } else { 1 });
    match tab {
        0 => curl(url, start),
        1 => format!(
            "import requests\n\nheaders = {headers}\nresponse = requests.request({}, {}, headers=headers{})\nresponse.raise_for_status()\nprint(response.json())",
            json!(c.method),
            json!(c.url),
            c.body
                .map(|b| format!(", data={}", json!(b)))
                .unwrap_or_default()
        ),
        _ => format!(
            "const response = await fetch({}, {{\n    method: {},\n    headers: {headers}{}\n}});\nconsole.log(await response.json());",
            json!(c.url),
            json!(c.method),
            c.body
                .map(|b| format!(",\n    body: {}", json!(b)))
                .unwrap_or_default()
        ),
    }
}

fn sample(tab: usize, url: &str, secured: bool, chosen: &[(String, Value)]) -> String {
    let auth = |line: &str| {
        if secured {
            line.to_string()
        } else {
            String::new()
        }
    };
    let body = request(chosen, tab == 3);
    let text = literal(&body, tab == 1, 0);
    // A quote would end the argument of the shell.
    let shell = text.replace('\'', "'\\''");
    let header = auth(" \\\n     -H \"Authorization: Bearer <your-api-key>\"");
    match tab {
        0 => format!(
            "curl {url} \\\n     -X POST \\\n     -d '{shell}' \\\n     -H \"Content-Type: application/json\"{header}"
        ),
        1 => format!(
            "import requests\n\nAPI_URL = \"{url}\"\n{}\ndef query(payload):\n    response = requests.post(API_URL, {}json=payload)\n    response.raise_for_status()\n    return response.json()\n\nprint(query({text}))",
            auth("headers = {\"Authorization\": \"Bearer <your-api-key>\"}\n"),
            auth("headers=headers, ")
        ),
        2 => format!(
            "async function query(data) {{\n    const response = await fetch(\"{url}\", {{\n        method: \"POST\",\n        headers: {{ \"Content-Type\": \"application/json\"{} }},\n        body: JSON.stringify(data)\n    }});\n    return await response.json();\n}}\n\nquery({text}).then(console.log);",
            auth(", Authorization: \"Bearer <your-api-key>\"")
        ),
        _ => format!(
            "# Server-sent events: token, agentFlowExecutedData, usageMetadata, metadata, end\ncurl -N {url} \\\n     -X POST \\\n     -d '{shell}' \\\n     -H \"Content-Type: application/json\"{header}"
        ),
    }
}

/// Permissions that change the settings of a flow.
pub const CONFIGURE: &str = "agentflows:config,agentflows:create,agentflows:update";

#[component]
pub fn ApiDialog(row: RwSignal<Value>, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let id = StoredValue::new(row.with_untracked(|r| s(r, "id")));
    let url = StoredValue::new(format!(
        "{}/api/v1/prediction/{}",
        dom::origin(),
        id.get_value()
    ));
    let locked = denied(CONFIGURE);
    let key = Memo::new(move |_| row.with(|r| s(r, "apikeyid")));
    let keys = Loader::new(|| "/apikey".into());
    let key_options = Signal::derive(move || {
        let mut l = vec![Opt::new("", "No Authorization")];
        let rows = keys.rows();
        // The key may belong to a list that this user cannot read.
        let k = key.get();
        if !k.is_empty() && !rows.iter().any(|r| s(r, "id") == k) {
            l.push(Opt::new(k, "Current key"));
        }
        l.extend(rows.iter().map(|k| Opt::new(s(k, "id"), s(k, "keyName"))));
        l
    });
    let choose = move |k: String| {
        let k = if k.is_empty() { Value::Null } else { json!(k) };
        save_with(row, "API Key", move |_| json!({"apikeyid": k}));
    };
    let config = Memo::new(move |_| row.with(|r| column(r, "apiConfig"))["overrideConfig"].take());
    let over = RwSignal::new(false);
    let chosen = Memo::new(move |_| {
        if over.get() && config.with(|c| c["status"] == true) {
            config.with(overridable)
        } else {
            vec![]
        }
    });
    // The saved flow: it is the one that answers.
    let start = Memo::new(move |_| {
        let f = row.with(|r| parsed(&r["flowData"]));
        let mut l = f["nodes"].as_array().into_iter().flatten();
        let n = l.find(|n| n["data"]["name"] == "startAgentflow");
        n.and_then(|n| n["data"]["inputs"].as_object().cloned())
            .unwrap_or_default()
    });
    let kind = Memo::new(move |_| {
        start.with(|m| {
            m.get("startInputType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
    });
    let hook = move || kind.with(|k| k == "webhookTrigger");
    let tab = RwSignal::new(kind.with_untracked(|k| tabs(k)[0]));
    let text = Memo::new(move |_| {
        let secured = !key.with(String::is_empty);
        let i = SAMPLES.iter().position(|t| *t == tab.get()).unwrap_or(0);
        if hook() {
            let url = format!("{}/api/v1/webhook/{}", dom::origin(), id.get_value());
            return start.with(|m| webhook_sample(i, &url, m));
        }
        url.with_value(|u| chosen.with(|c| sample(i, u, secured, c)))
    });
    let samples = move || {
        view! {
            <div style="position:relative"><pre class="json">{move || text.get()}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(move || text.get_untracked(), "Copy code")}</span></div>
            {move || if hook() { view! { <p class="small muted">"The signature and the secret are those of the Start node."</p> }.into_any() } else { view! {
            <p class="small muted">"Optional fields: sessionId (memory of a conversation), form (form inputs), uploads, overrideConfig, humanInput."</p>
            <label class="chk"><input type="checkbox" prop:checked=move || over.get() on:change=move |e| over.set(event_target_checked(&e))/>"Show Override Config"</label> }.into_any() }}
            {move || (over.get() && !hook()).then(|| {
                let l = chosen.get();
                if l.is_empty() {
                    return view! { <div class="alert info small">"Nothing can be changed by a call. Choose the values in Settings > Configuration > Override Config."</div> }.into_any();
                }
                view! { <div class="tw tight"><table>
                    <thead><tr><th>"Node"</th><th>"Name"</th><th>"Type"</th></tr></thead>
                    <tbody>{l.into_iter().map(|(n, p)| view! { <tr><td>{if n.is_empty() { "Variable".into() } else { n }}</td><td><code>{s(&p, "name")}</code></td><td class="small">{s(&p, "type")}</td></tr> }).collect_view()}</tbody>
                </table></div> }.into_any()
            })}
            {move || (!hook() && key.with(String::is_empty)).then(|| view! { <div class="alert small">"No API key protects this agentflow: anyone who reaches this server can run it."</div> })}
        }
    };
    view! {
        <Dialog title="Use this agentflow with the API" size="lg" on_close=on_close>
            <Field label="API key" help="Required from the programs that call this agentflow."><Select value=key options=key_options label="API key" disabled=locked on_change=choose/></Field>
            <div class="tabs" style="margin:0" role="tablist">
                {move || kind.with(|k| tabs(k)).iter().map(|l| view! { <button role="tab" aria-selected=move || (tab.get() == *l).to_string() class:on=move || tab.get() == *l on:click=move |_| tab.set(l)>{*l}</button> }).collect_view()}
            </div>
            {move || match tab.get() {
                "Embed" => view! { <Embed id=id.get_value() secured=Signal::derive(move || !key.with(String::is_empty))/> }.into_any(),
                "Share Chatbot" => view! { <Share row=row locked=locked/> }.into_any(),
                _ => samples().into_any(),
            }}
        </Dialog>
    }
}

/// Saves a flow or a tool in the custom templates.
#[component]
pub fn TemplateDialog(
    body: Value,
    name: String,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let t = toasts();
    let (name, description, badge, usecases) = (
        RwSignal::new(name),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
    );
    let body = StoredValue::new(body);
    let save = move |_| {
        let mut b = body.get_value();
        (b["name"], b["description"], b["badge"]) = (
            json!(name.get_untracked()),
            json!(description.get_untracked()),
            json!(badge.get_untracked()),
        );
        b["usecases"] = json!(
            usecases
                .get_untracked()
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        );
        api::spawn(async move {
            match api::post("/marketplaces/custom", b).await {
                Ok(_) => {
                    t.ok("Saved as template!");
                    on_close.run(());
                }
                Err(e) => t.error(format!("Failed to save as template: {e}")),
            }
        });
    };
    view! {
        <Dialog title="Export As Template" on_close=on_close footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(())>"Cancel"</button><button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) on:click=save>"Save"</button> }>
            <Field label="Name" required=true><Text value=name/></Field>
            <Field label="Description"><textarea class="input" on:input=move |e| description.set(event_target_value(&e))></textarea></Field>
            <Field label="Badge"><Text value=badge/></Field>
            <Field label="Usecases" help="Separated by commas."><Text value=usecases/></Field>
        </Dialog>
    }
}

#[component]
pub fn ScheduleLogs(id: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || {
        format!(
            "/chatflows/{id}/schedule/trigger-logs?page={}&limit=10",
            page.get()
        )
    });
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()).unwrap_or(0) as usize)
    });
    view! {
        <Dialog title="Schedule History" size="lg" on_close=on_close footer=move || view! { <button class="btn outline" on:click=move |_| l.reload()>"Refresh"</button> }>
            {move || l.state().unwrap_or_else(|| {
                let rows = l.rows();
                if rows.is_empty() {
                    return view! { <p class="muted">"No execution yet"</p> }.into_any();
                }
                view! {
                    <div class="tw"><table><thead><tr><th>"Status"</th><th>"Scheduled at"</th><th>"Duration"</th><th>"Error"</th><th></th></tr></thead><tbody>
                        {rows.into_iter().map(|r| view! { <tr>
                            <td>{status_chip(&s(&r, "status"))}</td><td>{dom::date(&r["scheduledAt"])}</td><td>{r["elapsedTimeMs"].as_u64().map(|m| format!("{:.1} s", m as f64 / 1000.0))}</td><td class="err">{s(&r, "error")}</td>
                            <td>{Some(s(&r, "executionId")).filter(|e| !e.is_empty()).map(|e| view! { <a href=format!("/executions?id={e}")>"View"</a> })}</td>
                        </tr> }).collect_view()}
                    </tbody></table></div>
                }.into_any()
            })}
            <Pager page=page total=total size=10/>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_webhook_has_its_own_samples() {
        assert_eq!(tabs("webhookTrigger"), ["cURL", "Python", "JavaScript"]);
        assert_eq!(tabs("chatInput").first(), Some(&"Embed"));
        let start = json!({"webhookBodyParams": [{"name": "n", "type": "number"}], "webhookQueryParams": [{"name": "q"}]});
        let start = start.as_object().unwrap();
        let py = webhook_sample(1, "http://h/w", start);
        assert!(py.contains(r#"requests.request("POST", "http://h/w?q=text", headers=headers, data="{\"n\":1}")"#), "{py}");
        let js = webhook_sample(
            2,
            "http://h/w",
            json!({"webhookMethod": "GET"}).as_object().unwrap(),
        );
        assert!(
            js.contains(r#"method: "GET""#) && !js.contains("body"),
            "{js}"
        );
    }

    #[test]
    fn the_samples_show_what_can_be_changed() {
        let config = json!({
            "nodes": {"LLM": [
                {"name": "llmModelConfig", "type": "json", "enabled": true, "schema": {"temperature": "number", "streaming": "boolean"}},
                {"name": "llmMemoryType", "type": "allMessages, windowSize", "enabled": true},
                {"name": "off", "type": "string", "enabled": false}]},
            "variables": [{"name": "it's", "type": "static", "enabled": true}],
        });
        let l = overridable(&config);
        let b = request(&l, false);
        assert_eq!(
            b["overrideConfig"],
            json!({"llmModelConfig": {"temperature": 1, "streaming": true}, "llmMemoryType": "allMessages", "vars": {"it's": "example"}})
        );
        assert!(sample(1, "u", false, &l).contains("\"streaming\": True"));
        assert!(sample(0, "u", true, &l).contains("it'\\''s"));
        // The text is the same request.
        assert_eq!(
            serde_json::from_str::<Value>(&literal(&b, false, 0)).unwrap(),
            b
        );
        assert_eq!(
            sample(0, "u", false, &[]),
            "curl u \\\n     -X POST \\\n     -d '{\n    \"question\": \"Hey, how are you?\"\n}' \\\n     -H \"Content-Type: application/json\""
        );
    }
}
