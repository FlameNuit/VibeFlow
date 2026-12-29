//! Variables, API keys, login activity, server logs, queues.

use crate::auth::denied;
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Opt, Pager, Select, Text, confirm, copy_button, icon, s,
    toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::time::Duration;

fn confirm_delete(
    what: &str,
    name: String,
    path: String,
    done: impl Fn() + Copy + Send + Sync + 'static,
) {
    let t = toasts();
    confirm().ask(
        "Delete",
        format!("Delete {what} {name}?"),
        "Delete",
        move || {
            let path = path.clone();
            api::spawn(async move {
                match api::delete(&path).await {
                    Ok(_) => done(),
                    Err(e) => t.error(e),
                }
            });
        },
    );
}

// ------------------------------------------------------------------ variables

#[component]
pub fn Variables() -> impl IntoView {
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let l = Loader::new(|| "/variables".into());
    view! {
        <Header title="Variables" description="Create and manage global variables" search=search><button hidden=denied("variables:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Add Variable"</button></Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="var" text="No Variables Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Value"</th><th>"Type"</th><th>"Last Updated"</th><th>"Created"</th><th></th></tr></thead><tbody>
                {rows.into_iter().map(|r| { let (a, b) = (r.clone(), r.clone()); let runtime = s(&r, "type") == "runtime"; view! {
                    <tr><td><b>{s(&r, "name")}</b></td><td class="mono" style="overflow-wrap:anywhere">{if runtime { "(environment variable of the server)".to_string() } else { s(&r, "value") }}</td><td><span class="chip">{s(&r, "type")}</span></td><td>{dom::date(&r["updatedDate"])}</td><td>{dom::date(&r["createdDate"])}</td>
                    <td class="act"><button hidden=denied("variables:update") class="ib sm" aria-label="Edit" title="Edit" on:click=move |_| dialog.set(Some(a.clone()))>{icon("edit")}</button><button hidden=denied("variables:delete") class="ib sm danger" aria-label="Delete" title="Delete" on:click=move |_| confirm_delete("variable", s(&b, "name"), format!("/variables/{}", s(&b, "id")), move || l.reload())>{icon("trash")}</button></td></tr>
                } }).collect_view()}
            </tbody></table></div><p class="small muted" style="margin-top:12px">"Use a variable in a node with {{$vars.NAME}} and in a function with $vars.NAME."</p> }.into_any()
        })}
        {move || dialog.get().map(|v| view! { <VariableDialog row=v on_close=move |saved: bool| { dialog.set(None); if saved { l.reload(); } }/> })}
    }
}

#[component]
fn VariableDialog(row: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&row, "id"));
    let (name, value) = (
        RwSignal::new(s(&row, "name")),
        RwSignal::new(s(&row, "value")),
    );
    let kind = RwSignal::new(
        Some(s(&row, "type"))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "static".into()),
    );
    let options = Signal::derive(|| {
        vec![
            Opt::new("static", "Static: the value is saved here"),
            Opt::new(
                "runtime",
                "Runtime: the value is read from the environment of the server",
            ),
        ]
    });
    let title = if id.with_value(String::is_empty) {
        "Add Variable"
    } else {
        "Edit Variable"
    };
    let save = move |_| {
        let body = json!({"name": name.get_untracked().trim(), "value": value.get_untracked(), "type": kind.get_untracked()});
        let id = id.get_value();
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/variables", body).await
            } else {
                api::put(&format!("/variables/{id}"), body).await
            };
            match r {
                Ok(_) => on_close.run(true),
                Err(e) => t.error(format!("Failed to save Variable: {e}")),
            }
        });
    };
    view! {
        <Dialog title=title on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) on:click=save>"Save"</button> }>
            <Field label="Variable Name" required=true><Text value=name/></Field>
            <Field label="Type" required=true><Select value=kind options=options label="Type" on_change=move |v| kind.set(v)/></Field>
            <Show when=move || kind.get() == "static"><Field label="Value"><Text value=value/></Field></Show>
        </Dialog>
    }
}

// ------------------------------------------------------------------ API keys

#[component]
pub fn ApiKeys() -> impl IntoView {
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let l = Loader::new(|| "/apikey".into());
    view! {
        <Header title="API Keys" description="VibeFlow API keys, for external calls to the server" search=search><button hidden=denied("apikeys:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Create Key"</button></Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "keyName").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="key" text="No API Keys Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Key Name"</th><th>"API Key"</th><th>"Permissions"</th><th>"Usage"</th><th>"Updated"</th><th></th></tr></thead><tbody>
                {rows.into_iter().map(|r| { let (a, b) = (r.clone(), r.clone()); view! { <KeyRow row=r on_edit=move |()| dialog.set(Some(a.clone())) on_delete=move |()| confirm_delete("key", s(&b, "keyName"), format!("/apikey/{}", s(&b, "id")), move || l.reload())/> } }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        {move || dialog.get().map(|v| view! { <KeyDialog row=v on_close=move |saved: bool| { dialog.set(None); if saved { l.reload(); } }/> })}
    }
}

fn masked(k: &str) -> String {
    let c: Vec<char> = k.chars().collect();
    if c.len() < 10 {
        "••••••••".into()
    } else {
        format!(
            "{}••••••••{}",
            c[..2].iter().collect::<String>(),
            c[c.len() - 4..].iter().collect::<String>()
        )
    }
}

#[component]
fn KeyRow(
    row: Value,
    #[prop(into)] on_edit: Callback<()>,
    #[prop(into)] on_delete: Callback<()>,
) -> impl IntoView {
    let shown = RwSignal::new(false);
    let key = StoredValue::new(s(&row, "apiKey"));
    let count = row["permissions"].as_array().map(Vec::len).unwrap_or(0);
    let used: Vec<String> = row["chatFlows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| s(f, "flowName"))
        .collect();
    view! {
        <tr><td><b>{s(&row, "keyName")}</b></td>
            <td class="mono"><span class="row">{move || if shown.get() { key.get_value() } else { key.with_value(|k| masked(k)) }}
                {copy_button(move || key.get_value(), "Copy")}<button class="ib sm" aria-label="Show or hide" on:click=move |_| shown.update(|x| *x = !*x)>{move || if shown.get() { icon("eyeoff").into_any() } else { icon("eye").into_any() }}</button></span></td>
            <td>{count}</td><td title=used.join(", ")>{used.len()}</td><td>{dom::date(&row["updatedDate"])}</td>
            <td class="act"><button hidden=denied("apikeys:update") class="ib sm" aria-label="Edit" title="Edit" on:click=move |_| on_edit.run(())>{icon("edit")}</button><button hidden=denied("apikeys:delete") class="ib sm danger" aria-label="Delete" title="Delete" on:click=move |_| on_delete.run(())>{icon("trash")}</button></td></tr>
    }
}

#[component]
fn KeyDialog(row: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&row, "id"));
    let name = RwSignal::new(s(&row, "keyName"));
    let chosen = RwSignal::new(
        row["permissions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<String>>(),
    );
    let l = Loader::new(|| "/auth/permissions/API_KEY".into());
    let title = if id.with_value(String::is_empty) {
        "Add API Key"
    } else {
        "Edit API Key"
    };
    let save = move |_| {
        let body =
            json!({"keyName": name.get_untracked().trim(), "permissions": chosen.get_untracked()});
        let id = id.get_value();
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/apikey", body).await
            } else {
                api::put(&format!("/apikey/{id}"), body).await
            };
            match r {
                Ok(_) => on_close.run(true),
                Err(e) => t.error(format!("Failed to save API key: {e}")),
            }
        });
    };
    let check = move |p: Value| {
        let k = StoredValue::new(s(&p, "key"));
        let toggle = move |_| {
            chosen.update(|c| {
                let k = k.get_value();
                if c.contains(&k) {
                    c.retain(|x| *x != k)
                } else {
                    c.push(k)
                }
            })
        };
        view! { <label class="chk"><input type="checkbox" prop:checked=move || chosen.with(|c| k.with_value(|k| c.contains(k))) on:change=toggle/>{s(&p, "value")}</label> }
    };
    view! {
        <Dialog title=title on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || name.with(|n| n.trim().is_empty()) on:click=save>"Save"</button> }>
            <Field label="Key Name" required=true><Text value=name/></Field>
            <div class="lbl">"Permissions"</div>
            {move || l.state().unwrap_or_else(|| {
                let groups = l.data.get().and_then(|d| d.as_object().cloned()).unwrap_or_default();
                groups.into_iter().map(|(g, list)| view! {
                    <details class="acc"><summary>{g}</summary><div style="gap:7px">{list.as_array().cloned().unwrap_or_default().into_iter().map(check).collect_view()}</div></details>
                }).collect_view().into_any()
            })}
        </Dialog>
    }
}

// ------------------------------------------------------------------ administration

#[component]
pub fn LoginActivity() -> impl IntoView {
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || format!("/login-activity?page={}&limit=20", page.get()));
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()).unwrap_or(0) as usize)
    });
    view! {
        <Header title="Login Activity" description="Sign-in attempts on this server">{()}</Header>
        {move || l.state().unwrap_or_else(|| view! { <div class="tw"><table><thead><tr><th>"Date"</th><th>"User"</th><th>"Mode"</th><th>"Result"</th></tr></thead><tbody>
            {l.rows().into_iter().map(|r| view! { <tr><td>{dom::date(&r["attemptedDateTime"])}</td><td>{s(&r, "username")}</td><td>{s(&r, "loginMode")}</td><td>{s(&r, "message")}</td></tr> }).collect_view()}
        </tbody></table></div> }.into_any())}
        <Pager page=page total=total size=20/>
    }
}

#[component]
pub fn Logs() -> impl IntoView {
    let l = Loader::new(|| "/logs".into());
    let search = RwSignal::new(String::new());
    let text = move || {
        let q = search.get().to_lowercase();
        l.data.with(|d| {
            d.as_ref()
                .map(|d| {
                    d["lines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|x| x.to_lowercase().contains(&q))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default()
        })
    };
    view! {
        <Header title="Logs" description="Last lines of the server log" search=search><button class="btn outline" on:click=move |_| l.reload()>{icon("refresh")}"Refresh"</button></Header>
        {move || l.state().unwrap_or_else(|| view! { <pre class="json" style="max-height:calc(100vh - 210px)">{text}</pre> }.into_any())}
    }
}

/// Queues of the executions (`MODE=queue`), read again every five seconds.
#[component]
pub fn Queues() -> impl IntoView {
    let l = Loader::new(|| "/admin/queues".into());
    if let Ok(h) = set_interval_with_handle(move || l.reload(), Duration::from_secs(5)) {
        on_cleanup(move || h.clear());
    }
    let list = move |k: &str| {
        l.data
            .with(|d| d.as_ref().and_then(|d| d[k].as_array().cloned()))
            .unwrap_or_default()
    };
    let state = |v: &str| {
        let class = match v {
            "completed" => "chip ok",
            "failed" => "chip bad",
            "cancelled" => "chip warn",
            _ => "chip run",
        };
        view! { <span class=class>{v.to_string()}</span> }
    };
    let number = |v: &Value| v.as_u64().unwrap_or(0);
    view! {
        <Header title="Queues" description="Executions sent to the workers"><button class="btn outline" on:click=move |_| l.reload()>{icon("refresh")}"Refresh"</button></Header>
        {move || l.state().unwrap_or_else(|| {
            let (queues, members, jobs) = (list("queues"), list("members"), list("jobs"));
            let worker = members.iter().any(|m| m["role"] == "worker");
            view! {
                {(!worker).then(|| view! { <div class="alert">"No worker is running: the executions wait. Start one with: vibeflow worker"</div> })}
                <div class="tw"><table><thead><tr><th>"Queue"</th><th>"Waiting"</th><th>"Active"</th><th>"Finished"</th></tr></thead><tbody>
                    {queues.into_iter().map(|q| view! { <tr><td>{s(&q, "name")}</td><td>{number(&q["waiting"])}</td><td>{number(&q["active"])}</td><td>{number(&q["finished"])}</td></tr> }).collect_view()}
                </tbody></table></div>
                <h3>"Processes"</h3>
                <div class="tw"><table><thead><tr><th>"Role"</th><th>"Machine"</th><th>"Process"</th><th>"Started"</th></tr></thead><tbody>
                    {members.into_iter().map(|m| view! { <tr><td>{s(&m, "role")}</td><td>{s(&m, "host")}</td><td>{number(&m["pid"])}</td><td>{dom::date(&m["startedAt"])}</td></tr> }).collect_view()}
                </tbody></table></div>
                <h3>"Last jobs"</h3>
                {if jobs.is_empty() {
                    view! { <Empty icon_name="checklist" text="No job yet"/> }.into_any()
                } else {
                    view! { <div class="tw"><table><thead><tr><th>"Created"</th><th>"Queue"</th><th>"Job"</th><th>"Name"</th><th>"State"</th><th>"Finished"</th><th>"Error"</th></tr></thead><tbody>
                        {jobs.into_iter().map(|j| {
                            let name = j["name"].as_str().map_or_else(|| s(&j, "label"), str::to_string);
                            view! { <tr><td>{dom::date(&j["createdAt"])}</td><td>{s(&j, "queue")}</td><td>{s(&j, "kind")}</td><td>{name}</td><td>{state(&s(&j, "state"))}</td><td>{dom::date(&j["finishedAt"])}</td><td>{s(&j, "error")}</td></tr> }
                        }).collect_view()}
                    </tbody></table></div> }.into_any()
                }}
            }.into_any()
        })}
    }
}
