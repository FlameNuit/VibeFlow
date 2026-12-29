//! List of the agentflows.

use crate::auth::denied;
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Pager, Text, confirm, icon, node_badge, s, toasts,
};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use serde_json::{Value, json};
use vibeflow_flow_model::FlowData;

const PAGE: usize = 12;

/// Node names of a flow (notes excluded) and its trigger.
fn describe(f: &Value) -> (Vec<String>, String) {
    let flow = FlowData::parse(&s(f, "flowData")).unwrap_or_default();
    let mut names: Vec<String> = vec![];
    for n in flow.executable_nodes() {
        if !names.contains(&n.data.name) {
            names.push(n.data.name.clone());
        }
    }
    let trigger = flow
        .start_node()
        .map(|n| n.input_str("startInputType"))
        .unwrap_or_default();
    (names, trigger)
}

#[component]
pub fn Agentflows() -> impl IntoView {
    let t = toasts();
    let (search, page) = (RwSignal::new(String::new()), RwSignal::new(1usize));
    let table = RwSignal::new(dom::store_get("flowDisplayStyle").as_deref() == Some("list"));
    let l = Loader::new(|| "/chatflows?type=AGENTFLOW".into());
    let nav = use_navigate();
    let found = Memo::new(move |_| {
        let q = search.get().to_lowercase();
        l.rows()
            .into_iter()
            .filter(|f| {
                q.is_empty()
                    || ["name", "category", "id"]
                        .iter()
                        .any(|k| s(f, k).to_lowercase().contains(&q))
            })
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        search.track();
        page.set(1);
    });
    let shown = move || {
        found.with(|f| {
            f.iter()
                .skip((page.get() - 1) * PAGE)
                .take(PAGE)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let remove = move |f: &Value| {
        let id = s(f, "id");
        confirm().ask(
            "Delete",
            format!("Delete agentflow {}?", s(f, "name")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/chatflows/{id}")).await {
                        Ok(_) => l.reload(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let duplicate = move |f: Value| {
        api::spawn(async move {
            let body = json!({"name": format!("{} (copy)", s(&f, "name")), "flowData": f["flowData"], "chatbotConfig": f["chatbotConfig"], "category": f["category"], "type": "AGENTFLOW"});
            match api::post("/chatflows", body).await {
                Ok(_) => l.reload(),
                Err(e) => t.error(e),
            }
        });
    };
    // Agentflow whose categories are shown, and their text.
    let sorted = RwSignal::new(None::<String>);
    let category = RwSignal::new(String::new());
    let save_category = move |_| {
        let Some(id) = sorted.get_untracked() else {
            return;
        };
        let c = category.get_untracked();
        let c: Vec<&str> = c
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect();
        let body = json!({"category": c.join(";")});
        api::spawn(async move {
            match api::put(&format!("/chatflows/{id}"), body).await {
                Ok(_) => {
                    sorted.try_set(None);
                    l.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let actions = move |f: &Value| {
        let (a, b, c, d) = (f.clone(), f.clone(), f.clone(), f.clone());
        view! {
            <button hidden=denied("agentflows:create") class="ib sm" title="Duplicate" aria-label="Duplicate" on:click=move |e| { e.stop_propagation(); duplicate(a.clone()); }>{icon("copy")}</button>
            <button class="ib sm" title="Export" aria-label="Export" on:click=move |e| { e.stop_propagation(); if let Ok(flow) = FlowData::parse(&s(&b, "flowData")) { crate::canvas::export(&s(&b, "name"), &flow); } }>{icon("download")}</button>
            <button hidden=denied("agentflows:create,agentflows:update") class="ib sm" title="Update Category" aria-label="Update Category" on:click=move |e| { e.stop_propagation(); category.set(s(&d, "category").replace(';', ", ")); sorted.set(Some(s(&d, "id"))); }>{icon("list")}</button>
            <button hidden=denied("agentflows:delete") class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |e| { e.stop_propagation(); remove(&c); }>{icon("trash")}</button>
        }
    };
    let badges = |f: &Value| {
        let (names, trigger) = describe(f);
        let more = names.len().saturating_sub(6);
        view! {
            <div class="row wrap">{names.iter().take(6).map(|n| node_badge(n, true)).collect_view()}{(more > 0).then(|| view! { <span class="small muted">{format!("+ {more} More")}</span> })}
            {match trigger.as_str() {
                "scheduleInput" => Some(view! { <span class="chip">{icon("clock")}"Schedule"</span> }.into_any()),
                "webhookTrigger" => Some(view! { <span class="chip">{icon("bolt")}"Webhook"</span> }.into_any()),
                _ => None,
            }}</div>
        }
    };
    let open = StoredValue::new(move |f: &Value| {
        nav(
            &format!("/v2/agentcanvas/{}", s(f, "id")),
            Default::default(),
        )
    });
    view! {
        <Header title="Agentflows" description="Multi-agent systems, workflow orchestration" search=search>
            <button class="ib" title="Cards or list" aria-label="Cards or list" on:click=move |_| { table.update(|x| *x = !*x); dom::store_set("flowDisplayStyle", if table.get_untracked() { "list" } else { "card" }); }>{move || if table.get() { icon("flow").into_any() } else { icon("list").into_any() }}</button>
            <a hidden=denied("agentflows:create") class="btn primary" style="text-decoration:none" href="/v2/agentcanvas">{icon("plus")}"Add New"</a>
        </Header>
        {move || l.state().unwrap_or_else(|| {
            let rows = shown();
            if rows.is_empty() {
                return view! { <Empty icon_name="flow" text="No Agents Yet"/> }.into_any();
            }
            if table.get() {
                view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Category"</th><th>"Nodes"</th><th>"Last Modified Date"</th><th></th></tr></thead><tbody>
                    {rows.into_iter().map(|f| { let g = f.clone(); view! { <tr class="click" on:click=move |_| open.with_value(|o| o(&g))><td><a href=format!("/v2/agentcanvas/{}", s(&f, "id"))><b>{s(&f, "name")}</b></a></td><td>{s(&f, "category").replace(';', ", ")}</td><td>{badges(&f)}</td><td>{dom::date(&f["updatedDate"])}</td><td class="act">{actions(&f)}</td></tr> } }).collect_view()}
                </tbody></table></div> }.into_any()
            } else {
                view! { <div class="cards">
                    {rows.into_iter().map(|f| { let g = f.clone(); view! {
                        <div class="card" style="cursor:pointer" on:click=move |_| open.with_value(|o| o(&g))>
                            <a href=format!("/v2/agentcanvas/{}", s(&f, "id")) style="color:inherit"><h3 class="ellipsis">{s(&f, "name")}</h3></a>
                            <span class="small muted">{dom::date(&f["updatedDate"])}</span>
                            <div class="grow">{badges(&f)}</div>
                            <div class="row end">{actions(&f)}</div>
                        </div>
                    } }).collect_view()}
                </div> }.into_any()
            }
        })}
        <Pager page=page total=Signal::derive(move || found.with(Vec::len)) size=PAGE/>
        {move || sorted.with(Option::is_some).then(|| view! {
            <Dialog title="Update Category" size="sm" on_close=move |()| sorted.set(None) footer=move || view! { <button class="btn text" on:click=move |_| sorted.set(None)>"Cancel"</button><button class="btn primary" on:click=save_category>"Save"</button> }>
                <Field label="Category" help="Separated by commas."><Text value=category/></Field>
            </Dialog>
        })}
    }
}
