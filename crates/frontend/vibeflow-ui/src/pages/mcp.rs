//! MCP servers: remote servers of the workspace, native servers, and publication of an agentflow.

use crate::api;
use crate::auth::denied;
use crate::dom;
use crate::ui::{
    Dialog, Empty, Field, Keep, Loader, Opt, Password, Select, Switch, Text, confirm, copy_button,
    icon, s, status_chip, toasts,
};
use leptos::prelude::*;
use serde_json::{Map, Value, json};

#[component]
pub fn Servers(search: RwSignal<String>) -> impl IntoView {
    let l = Loader::new(|| "/custom-mcp-servers".into());
    let native = Loader::new(|| "/mcp-servers/native".into());
    let dialog = RwSignal::new(None::<Value>);
    view! {
        <div class="row between" style="margin-bottom:14px">
            <p class="muted">"Remote servers that agents can use. Choose them in the MCP Servers of an Agent node."</p>
            <button hidden=denied("tools:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Add"</button>
        </div>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="globe" text="No Custom MCP Servers Added Yet"/> }.into_any();
            }
            view! { <div class="cards">{rows.into_iter().map(|r| { let id = s(&r, "id"); view! {
                <button class="card" on:click=move |_| dialog.set(Some(json!({"id": id})))>
                    <div class="row">{icon("globe")}<h3 class="ellipsis">{s(&r, "name")}</h3></div>
                    <p class="desc muted">{s(&r, "serverUrl")}</p>
                    <div class="row">{status_chip(&s(&r, "status"))}<span class="small muted">{format!("{} tools", r["toolCount"])}</span></div>
                </button>
            } }).collect_view()}</div> }.into_any()
        })}
        <h3 style="margin:24px 0 10px">"Native servers"</h3>
        {move || native.state().unwrap_or_else(|| view! { <div class="cards">{native.rows().into_iter().map(|r| {
            let available = r["available"] == true;
            view! {
                <div class="card" style="cursor:default">
                    <div class="row">{icon("tool")}<h3 class="ellipsis grow">{s(&r, "label")}</h3>{if available { view! { <span class="chip ok">"Available"</span> }.into_any() } else { view! { <span class="chip warn">"Unavailable"</span> }.into_any() }}</div>
                    {(!available).then(|| view! { <p class="small">{s(&r, "reason")}</p><p class="small muted">{s(&r, "install")}</p> })}
                </div>
            }
        }).collect_view()}</div> }.into_any())}
        {move || dialog.get().map(|v| view! { <ServerDialog id=s(&v, "id") on_close=move |()| { dialog.set(None); l.reload(); }/> })}
    }
}

/// Header sent to the server.
#[derive(Clone, Copy)]
struct Line {
    key: u32,
    name: RwSignal<String>,
    value: RwSignal<String>,
}

#[component]
fn ServerDialog(id: String, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let t = toasts();
    let keep = Keep::here();
    let id = RwSignal::new(id);
    let (name, url, auth) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new("NONE".to_string()),
    );
    let headers = RwSignal::new(Vec::<Line>::new());
    let next = StoredValue::new(0u32);
    let (status, tools) = (
        RwSignal::new(String::new()),
        RwSignal::new(Vec::<Value>::new()),
    );
    let (busy, error) = (RwSignal::new(false), RwSignal::new(String::new()));
    let filter = RwSignal::new(String::new());
    let line = move |name: &str, value: &str| {
        next.update_value(|n| *n += 1);
        keep.with(|| Line {
            key: next.get_value(),
            name: RwSignal::new(name.into()),
            value: RwSignal::new(value.into()),
        })
    };
    let show = move |v: &Value| {
        id.set(s(v, "id"));
        name.set(s(v, "name"));
        url.set(s(v, "serverUrl"));
        auth.set(s(v, "authType"));
        status.set(s(v, "status"));
        tools.set(v["tools"].as_array().cloned().unwrap_or_default());
        headers.set(
            v["authConfig"]["headers"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| line(k, v.as_str().unwrap_or("")))
                .collect(),
        );
    };
    let first = id.get_untracked();
    if !first.is_empty() {
        busy.set(true);
        api::spawn(async move {
            let r = api::get(&format!("/custom-mcp-servers/{first}")).await;
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => show(&v),
                Err(e) => error.set(e.to_string()),
            }
        });
    }
    let save = move |_| {
        let mut h = Map::new();
        for l in headers.get_untracked() {
            h.insert(l.name.get_untracked(), json!(l.value.get_untracked()));
        }
        let body = json!({"name": name.get_untracked(), "serverUrl": url.get_untracked().trim(), "authType": auth.get_untracked(), "authConfig": {"headers": h}});
        busy.set(true);
        error.set(String::new());
        api::spawn(async move {
            let current = id.get_untracked();
            let r = if current.is_empty() {
                api::post("/custom-mcp-servers", body).await
            } else {
                api::put(&format!("/custom-mcp-servers/{current}"), body).await
            };
            // The server exists from now on, even when the connection fails.
            let r = match r {
                Ok(v) => {
                    let new = s(&v, "id");
                    id.try_set(new.clone());
                    let path = format!("/custom-mcp-servers/{new}/authorize");
                    let a = api::post(&path, json!({})).await;
                    if a.is_err() {
                        status.try_set("ERROR".into());
                        tools.try_set(vec![]);
                    }
                    a
                }
                e => e,
            };
            if busy.try_set(false).is_some() {
                return;
            }
            match r {
                Ok(v) => {
                    show(&v);
                    t.ok("MCP server connected");
                }
                Err(e) => error.set(e.to_string()),
            }
        });
    };
    let remove = move |_| {
        confirm().ask(
            "Delete MCP Server",
            format!("Delete MCP server {}?", name.get_untracked()),
            "Delete",
            move || {
                api::spawn(async move {
                    let path = format!("/custom-mcp-servers/{}", id.get_untracked());
                    match api::delete(&path).await {
                        Ok(_) => {
                            t.ok("MCP server deleted");
                            on_close.run(());
                        }
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let kinds = Signal::derive(|| {
        vec![
            Opt::new("NONE", "No Authentication"),
            Opt::new("CUSTOM_HEADERS", "Custom Headers"),
        ]
    });
    let exists = move || !id.with(String::is_empty);
    let ready = move || {
        !busy.get()
            && name.with(|n| !n.trim().is_empty())
            && url.with(|u| !u.trim().is_empty())
            && (auth.with(|a| a == "NONE") || headers.with(|h| !h.is_empty()))
    };
    let row = move |l: Line| {
        view! {
            <div class="row" style="margin-bottom:8px">
                <input class="input" placeholder="Header name" aria-label="Header name" prop:value=move || l.name.get() on:input=move |e| l.name.set(event_target_value(&e))/>
                <Password value=l.value on_input=move |v| l.value.set(v) placeholder="Value"/>
                <button class="ib sm danger" type="button" title="Delete" aria-label="Delete header" on:click=move |_| headers.update(|h| h.retain(|x| x.key != l.key))>{icon("trash")}</button>
            </div>
        }
    };
    view! {
        <Dialog title=Signal::derive(move || if exists() { "Edit MCP Server".to_string() } else { "Add MCP Server".into() }) size="lg" on_close=on_close footer=move || view! {
            {move || exists().then(|| view! { <button hidden=denied("tools:delete") class="btn danger" on:click=remove>"Delete"</button><span class="grow"></span> })}
            <button class="btn primary" disabled=move || !ready() on:click=save>{move || if busy.get() { "Connecting..." } else if exists() { "Save & Reconnect" } else { "Add & Connect" }}</button>
        }>
            <Field label="Server Name" required=true help="40 characters at most."><Text value=name placeholder="My MCP server"/></Field>
            <Field label="Server URL" required=true help="Streamable HTTP or SSE. The path is hidden once saved, because it may hold a token."><Text value=url placeholder="https://example.com/mcp"/></Field>
            <Field label="Authentication"><Select value=auth options=kinds label="Authentication" on_change=move |v: String| {
                if v != "NONE" && headers.with_untracked(Vec::is_empty) {
                    headers.set(vec![line("Authorization", "")]);
                }
                auth.set(v);
            }/></Field>
            {move || auth.with(|a| a == "CUSTOM_HEADERS").then(|| view! {
                <div>
                    <For each=move || headers.get() key=|l| l.key children=row/>
                    <button class="btn outline sm" type="button" on:click=move |_| headers.update(|h| h.push(line("", "")))>{icon("plus")}"Add header"</button>
                </div>
            })}
            {move || Some(error.get()).filter(|e| !e.is_empty()).map(|e| view! { <div class="alert bad pre">{e}</div> })}
            {move || exists().then(|| view! {
                <div class="row between"><span class="lbl">"Discovered Tools"</span>{status_chip(&status.get())}</div>
                {move || (tools.with(Vec::len) > 5).then(|| view! { <Text value=filter placeholder="Filter tools"/> })}
                {move || { let q = filter.get().to_lowercase(); tools.get().into_iter().filter(|x| s(x, "name").to_lowercase().contains(&q)).map(tool_view).collect_view() }}
            })}
        </Dialog>
    }
}

fn tool_view(tool: Value) -> impl IntoView {
    let a = &tool["annotations"];
    let hints = [
        ("readOnlyHint", "READ-ONLY", "chip ok"),
        ("destructiveHint", "DESTRUCTIVE", "chip bad"),
        ("openWorldHint", "EXTERNAL", "chip warn"),
    ]
    .into_iter()
    .filter(|(k, _, _)| a[*k] == true)
    .map(|(_, label, class)| view! { <span class=class>{label}</span> })
    .collect_view();
    let schema = &tool["inputSchema"];
    let required = schema["required"].as_array().cloned().unwrap_or_default();
    let params = schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, p)| {
            let needed = required.iter().any(|r| r == name.as_str());
            view! { <tr><td class="mono">{name.clone()}</td><td>{s(p, "type")}</td><td>{s(p, "description")}</td><td>{if needed { "REQUIRED" } else { "OPTIONAL" }}</td></tr> }
        })
        .collect_view();
    view! {
        <details class="acc"><summary class="row"><b class="mono">{s(&tool, "name")}</b>{hints}</summary>
            <div><p>{s(&tool, "description")}</p><div class="tw"><table><tbody>{params}</tbody></table></div></div>
        </details>
    }
}

/// Publication of the agentflow as an MCP server with one tool.
#[component]
pub fn Publication(
    flow: String,
    /// Told whether the server is on.
    on_state: Callback<bool>,
) -> impl IntoView {
    let t = toasts();
    let path = StoredValue::new(format!("/mcp-server/{flow}"));
    let url = StoredValue::new(format!("{}/api/v1/mcp/{flow}", dom::origin()));
    let conf = RwSignal::new(Value::Null);
    let (name, description) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let show = move |v: Value| {
        name.try_set(s(&v, "toolName"));
        description.try_set(s(&v, "description"));
        on_state.run(v["enabled"] == true);
        conf.try_set(v);
    };
    api::spawn(async move {
        match api::get(&path.get_value()).await {
            Ok(v) => show(v),
            Err(e) => t.error(e),
        }
    });
    let done = move |r: Result<Value, api::ApiError>, ok: &'static str| match r {
        Ok(v) => {
            show(v);
            t.ok(ok);
        }
        Err(e) => t.error(e),
    };
    let toggle = move |on: bool| {
        api::spawn(async move {
            let p = path.get_value();
            let r = if on {
                api::post(&p, json!({})).await
            } else {
                api::delete(&p).await
            };
            done(
                r,
                if on {
                    "Published as an MCP server"
                } else {
                    "MCP server disabled"
                },
            );
        });
    };
    let save = move |_| {
        let b = json!({"toolName": name.get_untracked().trim(), "description": description.get_untracked()});
        api::spawn(async move { done(api::put(&path.get_value(), b).await, "MCP server saved") });
    };
    let renew = move |_| {
        confirm().ask(
            "New token",
            "The clients that use the current token will be refused.",
            "Create",
            move || {
                api::spawn(async move {
                    let p = format!("{}/refresh", path.get_value());
                    done(api::post(&p, json!({})).await, "New token created");
                });
            },
        );
    };
    let on = Memo::new(move |_| conf.with(|c| c["enabled"] == true));
    let token = move || conf.with(|c| s(c, "token"));
    let client = move || {
        serde_json::to_string_pretty(&json!({"mcpServers": {name.get(): {"url": url.get_value(), "headers": {"Authorization": format!("Bearer {}", token())}}}}))
            .unwrap_or_default()
    };
    view! {
        <div class="row between"><div><b>"MCP server"</b><div class="small muted">"Lets MCP clients (Claude Desktop, Cursor…) call this agentflow as a tool."</div></div><Switch label="Publish as an MCP server" checked=on on_change=toggle/></div>
        {move || on.get().then(|| view! {
            <Field label="Tool name" required=true help="Letters, digits, _ and -."><Text value=name/></Field>
            <Field label="Tool description" help="Tells the client when to use the tool."><Text value=description/></Field>
            <div class="row end"><button class="btn outline sm" on:click=renew>"New token"</button><button class="btn primary sm" on:click=save>"Save"</button></div>
            <div style="position:relative"><pre class="json">{client}</pre><span style="position:absolute;right:8px;top:8px">{copy_button(client, "Copy configuration")}</span></div>
            <p class="small muted">"The token gives the right to run this agentflow. Only publish it over HTTPS outside of this computer."</p>
        })}
    }
}
