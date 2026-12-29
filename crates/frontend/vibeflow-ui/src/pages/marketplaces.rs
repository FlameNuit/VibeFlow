//! Templates shipped with VibeFlow and templates of the workspace.

use crate::api;
use crate::auth::denied;
use crate::dom;
use crate::pages::team::ShareDialog;
use crate::pages::tools::ToolDialog;
use crate::ui::{Empty, Header, Loader, Opt, Select, confirm, icon, node_badge, s, toasts};
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use serde_json::Value;
use vibeflow_flow_model::FlowData;

#[component]
pub fn Marketplaces() -> impl IntoView {
    let t = toasts();
    let (tab, search, kind, usecase) = (
        RwSignal::new(0usize),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
    );
    let l = Loader::new(move || {
        if tab.get() == 0 {
            "/marketplaces/templates"
        } else {
            "/marketplaces/custom"
        }
        .into()
    });
    let tool = RwSignal::new(None::<Value>);
    let nav = use_navigate();
    let open = StoredValue::new(move |v: &Value| {
        if s(v, "type") == "Tool" {
            tool.set(Some(v.clone()))
        } else {
            nav(
                &format!("/v2/marketplace/{}", s(v, "id")),
                Default::default(),
            )
        }
    });
    let nav = use_navigate();
    let use_it = StoredValue::new(move |v: &Value| {
        dom::store_set("duplicatedFlowData", &s(v, "flowData"));
        nav("/v2/agentcanvas", Default::default());
    });
    let usecases = Memo::new(move |_| {
        let mut u: Vec<String> = l
            .rows()
            .iter()
            .flat_map(|r| r["usecases"].as_array().cloned().unwrap_or_default())
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        u.sort();
        u.dedup();
        std::iter::once(Opt::new("", "All use cases"))
            .chain(u.into_iter().map(|x| Opt::new(x.clone(), x)))
            .collect::<Vec<_>>()
    });
    let remove = move |v: &Value| {
        let id = s(v, "id");
        confirm().ask(
            "Delete",
            format!("Delete Custom Template {}?", s(v, "templateName")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/marketplaces/custom/{id}")).await {
                        Ok(_) => l.reload(),
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let found = move || {
        let (q, k, u) = (search.get().to_lowercase(), kind.get(), usecase.get());
        l.rows()
            .into_iter()
            .filter(|r| {
                q.is_empty()
                    || s(r, "templateName").to_lowercase().contains(&q)
                    || s(r, "description").to_lowercase().contains(&q)
            })
            .filter(|r| k.is_empty() || s(r, "type") == k)
            .filter(|r| {
                u.is_empty()
                    || r["usecases"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| x == u.as_str()))
            })
            .collect::<Vec<_>>()
    };
    let share = RwSignal::new(None::<(String, String)>);
    let kinds = Signal::derive(|| {
        vec![
            Opt::new("", "All types"),
            Opt::new("AgentflowV2", "Agentflow"),
            Opt::new("Tool", "Tool"),
        ]
    });
    view! {
        <Header title="Marketplace" description="Explore and use pre-built templates" search=search>
            <div style="width:140px"><Select value=kind options=kinds label="Type" on_change=move |v| kind.set(v)/></div>
            <div style="width:190px"><Select value=usecase options=usecases label="Use case" on_change=move |v| usecase.set(v)/></div>
        </Header>
        <div class="tabs" role="tablist">{["Community Templates", "My Templates"].into_iter().enumerate().map(|(i, n)| view! { <button role="tab" class:on=move || tab.get() == i on:click=move |_| { l.data.set(None); usecase.set(String::new()); tab.set(i); }>{n}</button> }).collect_view()}</div>
        {move || l.state().unwrap_or_else(|| {
            let rows = found();
            let custom = tab.get_untracked() == 1;
            if rows.is_empty() {
                return view! { <Empty icon_name="store" text=if custom { "No Saved Custom Templates" } else { "No template matches" }/> }.into_any();
            }
            view! { <div class="cards">{rows.into_iter().map(|r| {
                let (a, b, c) = (r.clone(), r.clone(), r.clone());
                let item = (s(&r, "id"), s(&r, "templateName"));
                let shared = r["shared"] == true;
                let is_tool = s(&r, "type") == "Tool";
                let names = if is_tool {
                    vec!["tool".to_string()]
                } else {
                    let mut n: Vec<String> = FlowData::parse(&s(&r, "flowData")).unwrap_or_default().executable_nodes().map(|n| n.data.name.clone()).collect();
                    n.sort();
                    n.dedup();
                    n.truncate(7);
                    n
                };
                view! {
                    <div class="card" style="cursor:pointer" on:click=move |_| open.with_value(|o| o(&a))>
                        <div class="row"><h3 class="grow ellipsis" title=s(&r, "templateName")>{s(&r, "templateName")}</h3>{Some(s(&r, "badge")).filter(|b| !b.is_empty()).map(|b| view! { <span class="chip">{b}</span> })}</div>
                        <p class="desc grow muted">{s(&r, "description")}</p>
                        <div class="row"><div class="row grow wrap">{names.iter().map(|n| node_badge(n, true)).collect_view()}</div>
                            {(!is_tool).then(|| view! { <button class="btn outline sm" on:click=move |e| { e.stop_propagation(); use_it.with_value(|u| u(&b)); }>"Use Template"</button> })}
                            {shared.then(|| view! { <span class="chip" title="This template belongs to another workspace">"Shared"</span> })}
                            {(custom && !shared).then(|| view! { <button hidden=denied("templates:custom-share") class="ib sm" title="Share" aria-label="Share" on:click=move |e| { e.stop_propagation(); share.set(Some(item.clone())); }>{icon("share")}</button><button hidden=denied("templates:custom-delete") class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |e| { e.stop_propagation(); remove(&c); }>{icon("trash")}</button> })}
                        </div>
                    </div>
                }
            }).collect_view()}</div> }.into_any()
        })}
        {move || share.get().map(|(id, name)| view! { <ShareDialog id=id name=name kind="custom_template" on_close=move |()| share.set(None)/> })}
        {move || tool.get().map(|v| view! { <ToolDialog tool=v template=true on_close=move |_: bool| tool.set(None)/> })}
    }
}
