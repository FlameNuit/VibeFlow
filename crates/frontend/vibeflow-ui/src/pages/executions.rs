//! Executions: list, filters, trace, sharing.

use crate::api::{self, Body};
use crate::auth::denied;
use crate::chat::{Approval, NodeTrace};
use crate::dom;
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Opt, Pager, Select, Text, confirm, copy_button, icon,
    loading, node_badge, parsed, s, status_chip, toasts,
};
use leptos::prelude::*;
use leptos_router::hooks::{use_params_map, use_query_map};
use serde_json::{Value, json};

const PAGE: usize = 20;

const STATES: [(&str, &str); 7] = [
    ("", "All"),
    ("INPROGRESS", "In Progress"),
    ("FINISHED", "Finished"),
    ("ERROR", "Error"),
    ("TERMINATED", "Terminated"),
    ("TIMEOUT", "Timeout"),
    ("STOPPED", "Stopped"),
];

#[component]
pub fn Executions() -> impl IntoView {
    let t = toasts();
    let q = use_query_map();
    let page = RwSignal::new(1usize);
    let f = |k: &str| RwSignal::new(q.with_untracked(|q| q.get(k)).unwrap_or_default());
    let (state, from, to, flow, session) = (
        f("state"),
        f("startDate"),
        f("endDate"),
        f("agentflowName"),
        f("sessionId"),
    );
    let flow_id = f("agentflowId");
    let open = RwSignal::new(q.with_untracked(|q| q.get("id")));
    let filter = move || {
        let mut p = String::new();
        for (k, v) in [
            ("state", state),
            ("agentflowName", flow),
            ("sessionId", session),
            ("agentflowId", flow_id),
        ] {
            let v = v.get_untracked();
            if !v.trim().is_empty() {
                p.push_str(&format!("&{k}={}", api::enc(v.trim())));
            }
        }
        for (k, v, h) in [
            ("startDate", from, "00:00:00.000Z"),
            ("endDate", to, "23:59:59.999Z"),
        ] {
            let v = v.get_untracked();
            if !v.is_empty() {
                p.push_str(&format!("&{k}={v}T{h}"));
            }
        }
        p
    };
    let applied = RwSignal::new(filter());
    let l = Loader::new(move || {
        format!(
            "/executions?page={}&limit={PAGE}{}",
            page.get(),
            applied.get()
        )
    });
    let chosen = RwSignal::new(Vec::<String>::new());
    let total = Signal::derive(move || {
        l.data
            .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()).unwrap_or(0) as usize)
    });
    let apply = move || {
        page.set(1);
        chosen.set(vec![]);
        applied.set(filter());
        l.reload();
    };
    let reset = move |_| {
        for x in [state, from, to, flow, session, flow_id] {
            x.set(String::new());
        }
        apply();
    };
    let remove = move |_| {
        let n = chosen.with_untracked(Vec::len);
        confirm().ask(
            "Confirm Deletion",
            format!(
                "Are you sure you want to delete {n} execution(s)? This action cannot be undone."
            ),
            "Delete",
            move || {
                let body = json!({"executionIds": chosen.get_untracked()}).to_string();
                api::spawn(async move {
                    match api::request("DELETE", "/executions", Body::Json(body)).await {
                        Ok(_) => apply(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let states = Signal::derive(|| {
        STATES
            .iter()
            .map(|(a, b)| Opt::new(*a, *b))
            .collect::<Vec<_>>()
    });
    view! {
        <Header title="Agent Executions" description="Monitor and manage agentflows executions"><button class="btn outline" on:click=move |_| l.reload()>{icon("refresh")}"Refresh"</button></Header>
        <form class="row wrap" style="margin-bottom:18px;align-items:flex-end" on:submit=move |e| { e.prevent_default(); apply(); }>
            <div style="width:150px"><Field label="State"><Select value=state options=states label="State" on_change=move |v| state.set(v)/></Field></div>
            <Field label="Start date"><Text value=from kind="date"/></Field>
            <Field label="End date"><Text value=to kind="date"/></Field>
            <Field label="Agentflow"><Text value=flow placeholder="Search by name"/></Field>
            <Field label="Session ID"><Text value=session/></Field>
            <button class="btn primary" type="submit">"Apply"</button><button class="btn outline" type="button" on:click=reset>"Reset"</button>
            <button hidden=denied("executions:delete") class="ib danger" type="button" title="Delete selected executions" aria-label="Delete selected executions" disabled=move || chosen.with(Vec::is_empty) on:click=remove>{icon("trash")}</button>
        </form>
        {move || l.state().unwrap_or_else(|| {
            let rows = l.rows();
            if rows.is_empty() {
                return view! { <Empty icon_name="list" text="No Executions Yet"/> }.into_any();
            }
            let all: Vec<String> = rows.iter().map(|r| s(r, "id")).collect();
            let count = all.len();
            view! { <div class="tw"><table><thead><tr>
                <th style="width:30px"><input type="checkbox" aria-label="Select all executions" prop:checked=move || chosen.with(|c| c.len() == count) on:change=move |e| chosen.set(if event_target_checked(&e) { all.clone() } else { vec![] })/></th>
                <th>"Status"</th><th>"Last Updated"</th><th>"Agentflow"</th><th>"Session"</th><th>"Created"</th></tr></thead><tbody>
                {rows.into_iter().map(|r| {
                    let id = StoredValue::new(s(&r, "id"));
                    let toggle = move |_| chosen.update(|c| {
                        let i = id.get_value();
                        if c.contains(&i) { c.retain(|x| *x != i) } else { c.push(i) }
                    });
                    view! {
                        <tr class="click" on:click=move |_| open.set(Some(id.get_value()))>
                            <td on:click=|e| e.stop_propagation()><input type="checkbox" aria-label="Select" prop:checked=move || chosen.with(|c| c.contains(&id.get_value())) on:change=toggle/></td>
                            <td>{status_chip(&s(&r, "state"))}</td><td>{dom::date(&r["updatedDate"])}</td><td><button class="btn text sm" style="padding:0">{s(&r["agentflow"], "name")}</button></td><td class="mono small">{s(&r, "sessionId")}</td><td>{dom::date(&r["createdDate"])}</td>
                        </tr>
                    }
                }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        <Pager page=page total=total size=PAGE/>
        {move || open.get().map(|id| view! { <Dialog title="Execution" size="lg" on_close=move |()| { open.set(None); l.reload(); }><Details id=id public=false/></Dialog> })}
    }
}

#[component]
fn Details(id: String, public: bool) -> impl IntoView {
    let t = toasts();
    let key = StoredValue::new(id);
    let l = Loader::new(move || {
        format!(
            "/{}/{}",
            if public {
                "public-executions"
            } else {
                "executions"
            },
            key.get_value()
        )
    });
    let selected = RwSignal::new(None::<usize>);
    let (share, busy) = (RwSignal::new(false), RwSignal::new(false));
    let set_public = move |on: bool| {
        api::spawn(async move {
            match api::put(
                &format!("/executions/{}", key.get_value()),
                json!({"isPublic": on}),
            )
            .await
            {
                Ok(_) => {
                    share.set(on);
                    l.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let link = move || format!("{}/execution/{}", dom::origin(), key.get_value());
    view! {
        {move || l.state().unwrap_or_else(|| {
            let e = l.data.get().unwrap_or_default();
            let rows = parsed(&e["executionData"]).as_array().cloned().unwrap_or_default();
            let current = selected.get().unwrap_or(rows.len().saturating_sub(1));
            let row = rows.get(current).cloned();
            let last = rows.last().cloned().unwrap_or_default();
            let action = parsed(&e["action"]);
            let waiting = (!public && s(&e, "state") == "STOPPED" && action["data"]["nodeId"].is_string()).then_some(action);
            let (flow, session) = (s(&e, "agentflowId"), s(&e, "sessionId"));
            // The session is the conversation, unless the caller chose another one.
            let place = format!("chatflowId={}&chatId={}", api::enc(&flow), api::enc(&session));
            let answer = Callback::new(move |h: Value| {
                busy.set(true);
                let body = json!({"question": "", "chatId": session, "humanInput": h});
                let flow = flow.clone();
                api::spawn(async move {
                    if let Err(e) = api::post(&format!("/internal-prediction/{flow}"), body).await {
                        t.error(e);
                    }
                    busy.try_set(false);
                    selected.try_set(None);
                    l.reload();
                });
            });
            let shared = e["isPublic"] == true;
            view! {
                <div class="row wrap"><h3 class="grow">{s(&e["agentflow"], "name")}</h3>{status_chip(&s(&e, "state"))}<span class="small muted">{dom::date(&e["createdDate"])}</span>
                    {(!public).then(|| view! {
                        <span class="chip">"Copy ID "{copy_button(move || key.get_value(), "Copy ID")}</span>
                        <button class="btn outline sm" on:click=move |_| if shared { share.set(true) } else { set_public(true) }>{icon("share")}{if shared { "Public" } else { "Share" }}</button>
                        <button class="ib" title="Refresh execution data" aria-label="Refresh execution data" on:click=move |_| l.reload()>{icon("refresh")}</button>
                    })}
                </div>
                <Show when=move || share.get()>
                    <div class="arr"><p>"Anyone with the link below can view this execution trace."</p><div class="row"><input class="input mono" readonly prop:value=link/>{copy_button(link, "Copy link")}<button class="btn danger sm" on:click=move |_| set_public(false)>"Unshare"</button></div></div>
                </Show>
                <div class="exec">
                    <div class="tree2">{rows.into_iter().enumerate().map(|(i, r)| {
                        let inner = r["data"]["parentNodeId"].is_string() || r["data"]["iterationIndex"].is_number();
                        view! { <button class="tn" class:on=i == current style=if inner { "padding-left:34px" } else { "" } on:click=move |_| selected.set(Some(i))>{node_badge(&s(&r["data"], "name"), true)}<span class="grow ellipsis">{s(&r, "nodeLabel")}{r["data"]["iterationIndex"].as_u64().map(|n| format!(" #{}", n + 1))}</span>{status_chip(&s(&r, "status"))}</button> }
                    }).collect_view()}</div>
                    <div class="col" style="min-width:0">
                        {waiting.map(|a| if busy.get() { loading().into_any() } else { view! { <div class="arr"><h3>{format!("{} waits for an answer", s(&last, "nodeLabel"))}</h3><Approval action=a on_answer=answer/></div> }.into_any() })}
                        {match row { Some(r) => view! { <NodeTrace row=r place=place/> }.into_any(), None => view! { <p class="muted">"No node was executed"</p> }.into_any() }}
                    </div>
                </div>
            }.into_any()
        })}
    }
}

/// `/execution/:id`: shared trace, without an account.
#[component]
pub fn PublicExecution() -> impl IntoView {
    let id = use_params_map()
        .with_untracked(|p| p.get("id"))
        .unwrap_or_default();
    view! { <div class="col" style="max-width:1200px;margin:auto;padding:24px"><div class="brand"><img src="/logo.png" alt=""/>"VibeFlow"</div><Details id=id public=true/></div> }
}
