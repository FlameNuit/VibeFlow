//! « Configuration » of a saved agentflow: one section per subject, each saved on its own.

use super::analytics::AnalyticsSection;
use super::followups::{FollowUpFields, checked};
use super::speech::SpeechToTextSection;
use super::voice::TextToSpeechSection;
use crate::api;
use crate::chat::starter_prompts;
use crate::pages::mcp::Publication;
use crate::ui::{Dialog, Field, Loader, Switch, Text, icon, parsed, s, toasts};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

/// Files that the server can read for a conversation (`fullFileUpload.allowedUploadFileTypes`).
const FILE_TYPES: &[(&str, &str)] = &[
    ("PDF", "application/pdf"),
    (
        "Word (DOCX)",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (
        "Excel (XLSX)",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        "PowerPoint (PPTX)",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("Text and code", "text/plain"),
    ("Markdown", "text/markdown"),
    ("CSV", "text/csv"),
    ("JSON", "application/json"),
    ("XML", "application/xml"),
    ("YAML", "application/yaml"),
    ("HTML", "text/html"),
];

/// Types ticked in the settings; no choice means all of them.
fn chosen_types(upload: &Value) -> Vec<&'static str> {
    let text = upload["allowedUploadFileTypes"].as_str().unwrap_or("");
    let chosen: Vec<&str> = text
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| match t {
            "text/xml" => "application/xml",
            "text/yaml" | "application/x-yaml" => "application/yaml",
            t => t,
        })
        .collect();
    let all = FILE_TYPES.iter().map(|(_, m)| *m);
    all.filter(|m| chosen.is_empty() || chosen.contains(m))
        .collect()
}

type Entry = (&'static str, &'static str, &'static str, &'static str);

/// Identifier, name, icon and purpose of the sections, by group.
const GROUPS: &[(&str, &[Entry])] = &[
    (
        "General",
        &[
            (
                "rateLimit",
                "Rate Limit",
                "gauge",
                "Limit API requests per time window",
            ),
            (
                "allowedDomains",
                "Allowed Domains",
                "globe",
                "Restrict chatbot to specific domains",
            ),
            (
                "leads",
                "Leads",
                "user",
                "Capture visitor contact information",
            ),
        ],
    ),
    (
        "Chat",
        &[
            (
                "conversationStarters",
                "Starter Prompts",
                "chat",
                "Suggested prompts for new conversations",
            ),
            (
                "followUpPrompts",
                "Follow-up Prompts",
                "sparkles",
                "Auto-generate follow-up questions",
            ),
            (
                "chatFeedback",
                "Chat Feedback",
                "thumbup",
                "Allow users to rate responses",
            ),
        ],
    ),
    (
        "Media & Files",
        &[
            (
                "speechToText",
                "Speech to Text",
                "mic",
                "Voice input transcription",
            ),
            (
                "textToSpeech",
                "Text to Speech",
                "volume",
                "Audio response playback",
            ),
            (
                "fileUpload",
                "File Upload",
                "upload",
                "Allow file uploads in chat",
            ),
        ],
    ),
    (
        "Advanced",
        &[
            (
                "analyseChatflow",
                "Analytics",
                "logs",
                "Connect analytics providers",
            ),
            (
                "postProcessing",
                "Post Processing",
                "code",
                "Custom JavaScript post-processing",
            ),
            (
                "mcpServer",
                "MCP Server",
                "bolt",
                "Model Context Protocol server",
            ),
            (
                "overrideConfig",
                "Override Config",
                "settings",
                "Override flow configuration via API",
            ),
        ],
    ),
];

/// JSON column of a flow, an empty object when it has none.
pub fn column(row: &Value, k: &str) -> Value {
    Some(parsed(&row[k]))
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// Whether a section is in use, from the saved flow (the MCP publication has its own route).
fn active(id: &str, row: &Value) -> bool {
    let chatbot = |k: &str| column(row, "chatbotConfig")[k].clone();
    let provider = |k: &str| {
        let c = column(row, k);
        let mut l = c.as_object().into_iter().flatten();
        l.any(|(k, v)| k != "none" && v["status"] == true)
    };
    match id {
        "rateLimit" | "overrideConfig" => column(row, "apiConfig")[id]["status"] == true,
        "allowedDomains" => texts(&chatbot("allowedOrigins")).next().is_some(),
        "leads" | "followUpPrompts" | "chatFeedback" => chatbot(id)["status"] == true,
        "conversationStarters" => !starter_prompts(&chatbot("starterPrompts")).is_empty(),
        "fileUpload" => chatbot("fullFileUpload")["status"] == true,
        "postProcessing" => chatbot(id)["enabled"] == true,
        "analyseChatflow" => provider("analytic"),
        id => provider(id),
    }
}

fn texts(v: &Value) -> impl Iterator<Item = String> + '_ {
    let l = v.as_array().into_iter().flatten().filter_map(Value::as_str);
    l.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Title, fields and « Save » button of a section.
#[component]
pub fn Section(
    #[prop(into)] title: String,
    #[prop(optional, into)] help: String,
    #[prop(into)] on_save: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="col">
            <h2>{title}</h2>
            {(!help.is_empty()).then(|| view! { <p class="small muted">{help}</p> })}
            {children()}
            <div class="row end"><button class="btn primary" disabled=move || disabled.get() on:click=move |_| on_save.run(())>"Save"</button></div>
        </div>
    }
}

/// Changes keys of a JSON column. The flow is read again first: the other sections, and what somebody else
/// saved since the dialog was opened, are kept.
pub fn save_keys(row: RwSignal<Value>, col: &'static str, keys: Value, name: &'static str) {
    save_with(row, name, move |fresh| {
        let mut c = column(fresh, col);
        if let (Some(c), Value::Object(k)) = (c.as_object_mut(), keys) {
            c.extend(k);
        }
        json!({col: c.to_string()})
    });
}

pub fn save_with(
    row: RwSignal<Value>,
    name: &'static str,
    body: impl FnOnce(&Value) -> Value + 'static,
) {
    let t = toasts();
    let path = format!("/chatflows/{}", row.with_untracked(|r| s(r, "id")));
    api::spawn(async move {
        let saved = match api::get(&path).await {
            Ok(fresh) => api::put(&path, body(&fresh)).await,
            Err(e) => Err(e),
        };
        match saved {
            Ok(v) => {
                row.try_set(v);
                t.ok(format!("{name} Saved"));
            }
            Err(e) => t.error(format!("Failed to save {name}: {e}")),
        }
    });
}

/// Line with a switch.
fn toggle(label: &'static str, on: RwSignal<bool>) -> impl IntoView {
    view! { <div class="row between"><b>{label}</b><Switch checked=on label=label on_change=move |v| on.set(v)/></div> }
}

/// Fields that can be added and removed.
#[derive(Clone, Copy)]
struct Lines(RwSignal<Vec<(u32, RwSignal<String>)>>, StoredValue<u32>);

impl Lines {
    fn new(texts: Vec<String>) -> Self {
        let l = Self(RwSignal::new(vec![]), StoredValue::new(0));
        let texts = if texts.is_empty() {
            vec![String::new()]
        } else {
            texts
        };
        let made: Vec<_> = texts.into_iter().map(|t| l.line(t)).collect();
        l.0.set(made);
        l
    }
    fn line(self, t: String) -> (u32, RwSignal<String>) {
        self.1.update_value(|n| *n += 1);
        (self.1.get_value(), RwSignal::new(t))
    }
    fn values(self) -> Vec<String> {
        let l = self.0.get_untracked().into_iter();
        l.map(|(_, t)| t.get_untracked().trim().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    }
}

#[component]
fn LineFields(lines: Lines, label: &'static str, placeholder: &'static str) -> impl IntoView {
    // The signals of the added lines live as long as this list, not as the button that creates them.
    let keep = crate::ui::Keep::here();
    let add = move |_| {
        let l = keep.with(|| lines.line(String::new()));
        lines.0.update(|v| v.push(l));
    };
    let one = move |(id, text): (u32, RwSignal<String>)| {
        view! {
            <div class="row">
                <input class="input" aria-label=label placeholder=placeholder prop:value=move || text.get() on:input=move |e| text.set(event_target_value(&e))/>
                <button type="button" class="ib sm danger" title="Remove" aria-label="Remove" hidden=move || lines.0.with(Vec::len) < 2 on:click=move |_| lines.0.update(|v| v.retain(|(i, _)| *i != id))>{icon("trash")}</button>
            </div>
        }
    };
    view! {
        <For each=move || lines.0.get() key=|(id, _)| *id children=one/>
        <div><button type="button" class="btn outline sm" on:click=add>{icon("plus")}"Add"</button></div>
    }
}

// ------------------------------------------------------------------ sections

#[component]
fn RateLimit(row: RwSignal<Value>) -> impl IntoView {
    let c = row.with_untracked(|r| column(r, "apiConfig"))["rateLimit"].take();
    let read = |k: &str| {
        RwSignal::new(match &c[k] {
            Value::Number(n) => n.to_string(),
            v => v.as_str().unwrap_or("").to_string(),
        })
    };
    let on = RwSignal::new(c["status"] == true);
    let (max, duration, message) = (read("limitMax"), read("limitDuration"), read("limitMsg"));
    let missing = Signal::derive(move || {
        let whole = |v: RwSignal<String>| v.with(|t| t.trim().parse::<u64>().is_ok_and(|n| n > 0));
        on.get() && !(whole(max) && whole(duration) && message.with(|m| !m.trim().is_empty()))
    });
    let save = move |()| {
        let c = json!({"rateLimit": {
            "status": on.get_untracked(), "limitMax": max.get_untracked().trim(),
            "limitDuration": duration.get_untracked().trim(), "limitMsg": message.get_untracked().trim(),
        }});
        save_keys(row, "apiConfig", c, "Rate Limit Configuration");
    };
    view! {
        <Section title="Rate Limit" on_save=save disabled=missing help="Each address that calls the API, the webhook or the MCP server of this agentflow has its own count. Tests from this editor are not counted. Behind a reverse proxy, check the TRUST_PROXY setting of the server.">
            {toggle("Enable Rate Limit", on)}
            <Show when=move || on.get()>
                <Field label="Message Limit per Duration" required=true><Text value=max kind="number" placeholder="5"/></Field>
                <Field label="Duration in Second" required=true><Text value=duration kind="number" placeholder="60"/></Field>
                <Field label="Limit Message" required=true><Text value=message placeholder="You have reached the quota"/></Field>
            </Show>
        </Section>
    }
}

#[component]
fn AllowedDomains(row: RwSignal<Value>) -> impl IntoView {
    let c = row.with_untracked(|r| column(r, "chatbotConfig"));
    let lines = Lines::new(texts(&c["allowedOrigins"]).collect());
    let error = RwSignal::new(s(&c, "allowedOriginsError"));
    let save = move |()| {
        let c = json!({"allowedOrigins": lines.values(), "allowedOriginsError": error.get_untracked().trim()});
        save_keys(row, "chatbotConfig", c, "Allowed Origins");
    };
    view! {
        <Section title="Allowed Domains" on_save=save help="Sites whose pages may call this agentflow. Empty: every site. Calls that do not come from a browser are not concerned.">
            <LineFields lines=lines label="Domain" placeholder="https://example.com"/>
            <Field label="Error Message" help="Shown to the visitors of the other sites."><Text value=error placeholder="Unauthorized domain!"/></Field>
        </Section>
    }
}

#[component]
fn Leads(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let c = row.with_untracked(|r| column(r, "chatbotConfig"))["leads"].take();
    let text = |k: &str| RwSignal::new(s(&c, k));
    let (title, done) = (text("title"), text("successMessage"));
    let on = ["status", "name", "email", "phone"].map(|k| RwSignal::new(c[k] == true));
    let save = move |()| {
        let [status, name, email, phone] = on.map(|f| f.get_untracked());
        if status && !(name || email || phone) {
            return t.error("Choose at least one field of the contact form");
        }
        let c = json!({"leads": {
            "status": status, "name": name, "email": email, "phone": phone,
            "title": title.get_untracked(), "successMessage": done.get_untracked(),
        }});
        save_keys(row, "chatbotConfig", c, "Leads configuration");
    };
    view! {
        <Section title="Leads" on_save=save help="Asks for the contact details before the first question. The answers are in Settings > View Leads.">
            {toggle("Enable Lead Capture", on[0])}
            <Show when=move || on[0].get()>
                <Field label="Form Title"><Text value=title placeholder="Let us know where we can reach you:"/></Field>
                <Field label="Message after lead captured"><Text value=done placeholder="Thank you for submitting your contact information."/></Field>
                <b>"Form fields"</b>
                {toggle("Name", on[1])}{toggle("Email Address", on[2])}{toggle("Phone", on[3])}
            </Show>
        </Section>
    }
}

#[component]
fn StarterPrompts(row: RwSignal<Value>) -> impl IntoView {
    let c = row.with_untracked(|r| column(r, "chatbotConfig"));
    let lines = Lines::new(starter_prompts(&c["starterPrompts"]));
    let save = move |()| {
        let l = lines.values().into_iter().enumerate();
        let l: Map<String, Value> = l
            .map(|(i, p)| (i.to_string(), json!({"prompt": p})))
            .collect();
        let c = json!({"starterPrompts": l});
        save_keys(row, "chatbotConfig", c, "Conversation Starter Prompts");
    };
    view! {
        <Section title="Starter Prompts" on_save=save help="Shown before the first message of a conversation; a click sends the prompt.">
            <LineFields lines=lines label="Starter prompt" placeholder="What can you do?"/>
        </Section>
    }
}

#[component]
fn FollowUps(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let c = row.with_untracked(|r| column(r, "chatbotConfig"));
    let on = RwSignal::new(c["followUpPrompts"]["status"] == true);
    let settings = RwSignal::new(row.with_untracked(|r| column(r, "followUpPrompts")));
    let save = move |()| {
        let status = on.get_untracked();
        let f = match checked(&settings.get_untracked(), status) {
            Ok(f) => f,
            Err(e) => return t.error(e),
        };
        save_with(row, "Follow-up Prompts configuration", move |fresh| {
            let mut c = column(fresh, "chatbotConfig");
            c["followUpPrompts"] = json!({"status": status});
            json!({"chatbotConfig": c.to_string(), "followUpPrompts": f.to_string()})
        });
    };
    view! {
        <Section title="Follow-up Prompts" on_save=save help="After each answer, a model suggests the next questions.">
            {toggle("Enable Follow-up Prompts", on)}
            <Show when=move || on.get()><FollowUpFields settings=settings/></Show>
        </Section>
    }
}

#[component]
fn ChatFeedback(row: RwSignal<Value>) -> impl IntoView {
    let c = row.with_untracked(|r| column(r, "chatbotConfig"));
    let on = RwSignal::new(c["chatFeedback"]["status"] == true);
    let save = move |()| {
        let c = json!({"chatFeedback": {"status": on.get_untracked()}});
        save_keys(row, "chatbotConfig", c, "Chat Feedback Settings");
    };
    view! {
        <Section title="Chat Feedback" on_save=save help="Two buttons under each answer let the user rate it and comment on it. The ratings are in Settings > View Messages.">
            {toggle("Enable chat feedback", on)}
        </Section>
    }
}

#[component]
fn FileUpload(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let c = row.with_untracked(|r| column(r, "chatbotConfig"))["fullFileUpload"].take();
    let on = RwSignal::new(c["status"] == true);
    let types = RwSignal::new(chosen_types(&c));
    let save = move |()| {
        let (status, chosen) = (on.get_untracked(), types.get_untracked());
        if status && chosen.is_empty() {
            return t.error("Choose at least one type of file");
        }
        // Every type, those of the next versions included: nothing is written.
        let all = chosen.len() == FILE_TYPES.len();
        let list = if all { String::new() } else { chosen.join(",") };
        save_with(row, "File Upload Configuration", move |fresh| {
            let mut c = column(fresh, "chatbotConfig");
            c["fullFileUpload"]["status"] = json!(status);
            c["fullFileUpload"]["allowedUploadFileTypes"] = json!(list);
            json!({"chatbotConfig": c.to_string()})
        });
    };
    view! {
        <Section title="File Upload" on_save=save help="The text of the files is added to the question, 10 MB per file. For images, enable Allow Image Uploads in the settings of a model.">
            {toggle("Enable Full File Upload", on)}
            <Show when=move || on.get()><Field label="Allow Uploads of Type"><div class="row wrap">{FILE_TYPES.iter().map(|(label, mime)| view! { <label class="chk"><input type="checkbox" prop:checked=move || types.with(|l| l.contains(mime)) on:change=move |e| { let on = event_target_checked(&e); types.update(|l| { l.retain(|t| t != mime); if on { l.push(mime); } }); }/>{*label}</label> }).collect_view()}</div></Field></Show>
        </Section>
    }
}

const FUNCTION: &str = "return $flow.rawOutput + \" This is a post processed response!\";";

/// What the function reads.
const FLOW_VARIABLES: &[(&str, &str, &str)] = &[
    ("$flow.rawOutput", "string", "Answer of the agentflow"),
    ("$flow.input", "string", "Question of the user"),
    ("$flow.chatHistory", "array", "Messages of the conversation"),
    ("$flow.chatflowId", "string", "Identifier of the agentflow"),
    ("$flow.sessionId", "string", "Identifier of the session"),
    ("$flow.chatId", "string", "Identifier of the chat"),
    (
        "$flow.sourceDocuments",
        "array",
        "Documents used by the last node",
    ),
    ("$flow.usedTools", "array", "Tools used by the last node"),
    (
        "$flow.artifacts",
        "array",
        "Pictures and pages made by the last node",
    ),
    (
        "$flow.fileAnnotations",
        "array",
        "Files quoted by the last node",
    ),
    ("$vars.<name>", "string", "Variable of the workspace"),
];

#[component]
fn PostProcessing(row: RwSignal<Value>) -> impl IntoView {
    let t = toasts();
    let c = row.with_untracked(|r| column(r, "chatbotConfig"))["postProcessing"].take();
    let on = RwSignal::new(c["enabled"] == true);
    // The code is kept as the JSON text of a string, as in the original.
    let stored = s(&c, "customFunction");
    let stored = serde_json::from_str::<String>(&stored).unwrap_or(stored);
    let code = RwSignal::new(if stored.trim().is_empty() {
        FUNCTION.to_string()
    } else {
        stored
    });
    let save = move |()| {
        let (enabled, code) = (on.get_untracked(), code.get_untracked());
        if enabled && code.trim().is_empty() {
            return t.error("Write the JS Function");
        }
        let c = json!({"postProcessing": {"enabled": enabled, "customFunction": json!(code).to_string()}});
        save_keys(row, "chatbotConfig", c, "Post Processing Settings");
    };
    view! {
        <Section title="Post Processing" on_save=save help="A JavaScript function rewrites each answer before it is shown and saved. The answer is then no longer shown as it is written. If the function fails or returns nothing, the answer is kept.">
            {toggle("Enable Post Processing", on)}
            <Show when=move || on.get()>
                <Field label="JS Function" required=true><textarea class="input mono" rows="8" spellcheck="false" prop:value=move || code.get() on:input=move |e| code.set(event_target_value(&e))></textarea></Field>
                <details class="acc"><summary>"Available Variables"</summary><div><div class="tw tight"><table>
                    <thead><tr><th>"Property"</th><th>"Type"</th><th>"Description"</th></tr></thead>
                    <tbody>{FLOW_VARIABLES.iter().map(|(n, k, d)| view! { <tr><td><code>{*n}</code></td><td>{*k}</td><td>{*d}</td></tr> }).collect_view()}</tbody>
                </table></div></div></details>
            </Show>
        </Section>
    }
}

/// Parameters of the nodes with the state kept in the settings, by node.
fn with_state(list: &[Value], stored: &Value) -> Vec<(String, Vec<Value>)> {
    let mut out: Vec<(String, Vec<Value>)> = vec![];
    for p in list {
        let (node, name) = (s(p, "node"), s(p, "name"));
        let mut kept = stored[&node].as_array().into_iter().flatten();
        let on = kept.any(|k| k["name"] == name.as_str() && k["enabled"] == true);
        let mut p = p.clone();
        p["enabled"] = json!(on);
        match out.iter_mut().find(|(n, _)| *n == node) {
            // Two nodes of the same name share their settings.
            Some((_, l)) if l.iter().any(|x| x["name"] == name.as_str()) => {}
            Some((_, l)) => l.push(p),
            None => out.push((node, vec![p])),
        }
    }
    out
}

#[component]
fn OverrideConfig(row: RwSignal<Value>) -> impl IntoView {
    let id = row.with_untracked(|r| s(r, "id"));
    let c = row.with_untracked(|r| column(r, "apiConfig"))["overrideConfig"].take();
    let on = RwSignal::new(c["status"] == true);
    let c = StoredValue::new(c);
    let params = Loader::new(move || format!("/flow-config/{id}"));
    let vars = Loader::new(|| "/variables".into());
    // Names turned on: `(node, parameter)`; the variables have no node.
    let chosen = RwSignal::new(std::collections::BTreeSet::<(String, String)>::new());
    let nodes =
        Memo::new(move |_| with_state(&params.rows(), &c.with_value(|c| c["nodes"].clone())));
    let variables = Memo::new(move |_| {
        let known = c.with_value(|c| c["variables"].clone());
        let mut l: Vec<Value> = vec![];
        for v in vars.rows() {
            // The calls only know the names.
            if l.iter().all(|x| x["name"] != v["name"]) {
                l.push(v);
            }
        }
        for v in &mut l {
            let mut known = known.as_array().into_iter().flatten();
            let on = known.any(|k| k["name"] == v["name"] && k["enabled"] == true);
            v["enabled"] = json!(on);
        }
        l
    });
    Effect::new(move |_| {
        let mut set = std::collections::BTreeSet::new();
        for (node, l) in nodes.get() {
            let l = l.iter().filter(|p| p["enabled"] == true);
            set.extend(l.map(|p| (node.clone(), s(p, "name"))));
        }
        let l = variables.get();
        let l = l.iter().filter(|v| v["enabled"] == true);
        set.extend(l.map(|v| (String::new(), s(v, "name"))));
        chosen.set(set);
    });
    let ready = Signal::derive(move || {
        params.data.with(Option::is_some) && vars.data.with(Option::is_some)
    });
    let save = move |()| {
        let chosen = chosen.get_untracked();
        let mut out = Map::new();
        for (node, l) in nodes.get_untracked() {
            let l = l.into_iter().map(|mut p| {
                p["enabled"] = json!(chosen.contains(&(node.clone(), s(&p, "name"))));
                if let Some(m) = p.as_object_mut() {
                    m.remove("node");
                    m.remove("nodeId");
                }
                p
            });
            out.insert(node.clone(), l.collect());
        }
        let variables: Vec<Value> = (variables.get_untracked().iter())
            .map(|v| {
                let on = chosen.contains(&(String::new(), s(v, "name")));
                json!({"id": v["id"], "name": v["name"], "type": v["type"], "enabled": on})
            })
            .collect();
        let c = json!({"overrideConfig": {"status": on.get_untracked(), "nodes": out, "variables": variables}});
        save_keys(row, "apiConfig", c, "Override Configuration");
    };
    let switch = move |node: &str, name: String, label: String| {
        let key = StoredValue::new((node.to_string(), name));
        let on = Signal::derive(move || chosen.with(|c| key.with_value(|k| c.contains(k))));
        view! {
            <Switch checked=on label=label on_change=move |b: bool| chosen.update(|c| { let k = key.get_value(); if b { c.insert(k); } else { c.remove(&k); } })/>
        }
    };
    let kind = |p: &Value| match &p["schema"] {
        Value::Object(m) if !m.is_empty() => {
            let t = serde_json::to_string_pretty(&p["schema"]).unwrap_or_default();
            view! { <details><summary>{s(p, "type")}</summary><pre class="json small">{t}</pre></details> }.into_any()
        }
        _ => s(p, "type").into_any(),
    };
    let count = move |node: String| {
        move || {
            let n = chosen.with(|c| c.iter().filter(|(k, _)| *k == node).count());
            (n > 0).then(|| view! { <span class="chip ok">{format!("{n} on")}</span> })
        }
    };
    view! {
        <Section title="Override Config" on_save=save disabled=Signal::derive(move || !ready.get()) help="Values that a call of the API may change with overrideConfig. Everything else is ignored. A value turned on can be set by anyone who is allowed to call this agentflow.">
            {toggle("Enable Override Configuration", on)}
            <Show when=move || on.get()>
                <h3>"Nodes"</h3>
                {move || params.state()}
                {move || nodes.get().into_iter().map(|(node, l)| view! {
                    <details class="acc"><summary class="row"><span class="grow">{node.clone()}</span>{count(node.clone())}</summary><div><div class="tw tight"><table>
                        <thead><tr><th>"Label"</th><th>"Name"</th><th>"Type"</th><th>"Enabled"</th></tr></thead>
                        <tbody>{l.iter().map(|p| view! { <tr><td>{s(p, "label")}</td><td><code>{s(p, "name")}</code></td><td class="small" style="max-width:240px;overflow-wrap:anywhere">{kind(p)}</td><td>{switch(&node, s(p, "name"), format!("{} {}", node, s(p, "label")))}</td></tr> }).collect_view()}</tbody>
                    </table></div></div></details>
                }).collect_view()}
                <h3>"Variables"</h3>
                {move || vars.state().unwrap_or_else(|| {
                    let l = variables.get();
                    if l.is_empty() {
                        return view! { <p class="small muted">"This workspace has no variable."</p> }.into_any();
                    }
                    view! { <div class="tw tight"><table>
                        <thead><tr><th>"Name"</th><th>"Type"</th><th>"Enabled"</th></tr></thead>
                        <tbody>{l.iter().map(|v| view! { <tr><td><code>{s(v, "name")}</code></td><td>{s(v, "type")}</td><td>{switch("", s(v, "name"), s(v, "name"))}</td></tr> }).collect_view()}</tbody>
                    </table></div> }.into_any()
                })}
            </Show>
        </Section>
    }
}

// ------------------------------------------------------------------ dialog

#[component]
pub fn ConfigDialog(row: RwSignal<Value>, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let id = StoredValue::new(row.with_untracked(|r| s(r, "id")));
    let shown = RwSignal::new("rateLimit");
    let published = RwSignal::new(false);
    // Without the permission, or on an error, the section says so when it is opened.
    api::spawn(async move {
        if let Ok(v) = api::get(&format!("/mcp-server/{}", id.get_value())).await {
            published.try_set(v["enabled"] == true);
        }
    });
    let on = move |k: &'static str| {
        if k == "mcpServer" {
            published.get()
        } else {
            row.with(|r| active(k, r))
        }
    };
    let entry = move |&(k, name, ic, purpose): &Entry| {
        view! {
            <button class="opt" class:on=move || shown.get() == k title=purpose aria-current=move || (shown.get() == k).then_some("true") on:click=move |_| shown.set(k)>
                {icon(ic)}<span class="grow">{name}</span>
                {move || on(k).then(|| view! { <i class="dot" title="Active" role="img" aria-label="Active"></i> })}
            </button>
        }
    };
    let section = move || {
        match shown.get() {
        "rateLimit" => view! { <RateLimit row=row/> }.into_any(),
        "allowedDomains" => view! { <AllowedDomains row=row/> }.into_any(),
        "leads" => view! { <Leads row=row/> }.into_any(),
        "conversationStarters" => view! { <StarterPrompts row=row/> }.into_any(),
        "followUpPrompts" => view! { <FollowUps row=row/> }.into_any(),
        "chatFeedback" => view! { <ChatFeedback row=row/> }.into_any(),
        "speechToText" => view! { <SpeechToTextSection row=row/> }.into_any(),
        "textToSpeech" => view! { <TextToSpeechSection row=row/> }.into_any(),
        "fileUpload" => view! { <FileUpload row=row/> }.into_any(),
        "analyseChatflow" => view! { <AnalyticsSection row=row/> }.into_any(),
        "postProcessing" => view! { <PostProcessing row=row/> }.into_any(),
        "mcpServer" => view! { <div class="col"><Publication flow=id.get_value() on_state=Callback::new(move |b| { published.try_set(b); })/></div> }.into_any(),
        _ => view! { <OverrideConfig row=row/> }.into_any(),
    }
    };
    view! {
        <Dialog title=Signal::derive(move || format!("{} Configuration", row.with(|r| s(r, "name")))) size="cfg" on_close=on_close>
            <div class="sections">
                <nav aria-label="Sections">{GROUPS.iter().map(|(g, l)| view! { <span class="cap">{*g}</span>{l.iter().map(entry).collect_view()} }).collect_view()}</nav>
                <div class="body">{section}</div>
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sections_in_use_are_marked() {
        let row = json!({
            "chatbotConfig": json!({"allowedOrigins": [" "], "chatFeedback": {"status": true}, "starterPrompts": {"10": {"prompt": "z"}, "2": {"prompt": "a"}, "3": {"prompt": ""}}, "postProcessing": {"enabled": false}}).to_string(),
            "apiConfig": json!({"rateLimit": {"status": true}}).to_string(),
            "speechToText": "{\"none\": {\"status\": true}}",
            "analytic": "{\"langFuse\": {\"status\": true}}",
        });
        let on: Vec<&str> = (GROUPS.iter())
            .flat_map(|(_, l)| l.iter().map(|e| e.0))
            .filter(|k| active(k, &row))
            .collect();
        assert_eq!(
            on,
            [
                "rateLimit",
                "conversationStarters",
                "chatFeedback",
                "analyseChatflow"
            ]
        );
        assert!(!active("leads", &json!({"chatbotConfig": null})));
        let l = column(&row, "chatbotConfig");
        assert_eq!(starter_prompts(&l["starterPrompts"]), ["a", "z"]);
    }

    #[test]
    fn the_parameters_keep_their_state() {
        let p =
            |node: &str, id: &str, name: &str| json!({"node": node, "nodeId": id, "name": name});
        let list = [
            p("LLM", "a", "x"),
            p("Start", "s", "x"),
            p("LLM", "a", "y"),
            p("LLM", "b", "x"),
        ];
        let stored =
            json!({"LLM": [{"name": "x", "enabled": true}, {"name": "gone", "enabled": true}]});
        let out = with_state(&list, &stored);
        let state: Vec<_> = (out.iter())
            .flat_map(|(n, l)| {
                l.iter()
                    .map(move |p| (n.as_str(), s(p, "name"), p["enabled"] == true))
            })
            .collect();
        assert_eq!(
            state,
            [
                ("LLM", "x".to_string(), true),
                ("LLM", "y".to_string(), false),
                ("Start", "x".to_string(), false)
            ]
        );
    }
}
