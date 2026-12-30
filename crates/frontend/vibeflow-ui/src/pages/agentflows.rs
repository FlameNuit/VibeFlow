//! List of the agentflows.

use crate::auth::denied;
use crate::folders::{FolderDialog, HERE, folder_icon, folders, parent_of, path_of, path_text, places};
use crate::ui::{
    Dialog, Empty, Field, Header, Loader, Pager, Select, Text, confirm, icon, node_badge, s, toasts,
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
    let tree = folders();
    // Folder that is open; empty at the root.
    let kept = RwSignal::new(dom::store_get(HERE).unwrap_or_default());
    let here = Memo::new(move |_| {
        let known = tree.rows();
        kept.with(|k| known.iter().any(|f| f["id"] == k.as_str()).then(|| k.clone()))
            .unwrap_or_default()
    });
    let enter = move |id: String| {
        dom::store_set(HERE, &id);
        kept.set(id);
        search.set(String::new());
        page.set(1);
    };
    let found = Memo::new(move |_| {
        let q = search.get().to_lowercase();
        let (known, here) = (tree.rows(), here.get());
        l.rows()
            .into_iter()
            .filter(|f| {
                if q.is_empty() {
                    return parent_of(&known, f, "folderId") == here;
                }
                ["name", "category", "id"]
                    .iter()
                    .any(|k| s(f, k).to_lowercase().contains(&q))
                    || path_text(&known, &s(f, "folderId")).to_lowercase().contains(&q)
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
            let body = json!({"name": format!("{} (copy)", s(&f, "name")), "flowData": f["flowData"], "chatbotConfig": f["chatbotConfig"], "category": f["category"], "folderId": f["folderId"], "type": "AGENTFLOW"});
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
    // Classification: (folder?, id) dragged, and the place under the mouse.
    let edits = !denied("agentflows:create,agentflows:update");
    let dragged = StoredValue::new(None::<(bool, String)>);
    let over = RwSignal::new(None::<String>);
    let put = move |(is_folder, id): (bool, String), to: String| {
        if is_folder && id == to {
            return;
        }
        api::spawn(async move {
            let to = Some(to).filter(|t| !t.is_empty());
            let r = if is_folder {
                api::put(&format!("/workflow-folders/{id}"), json!({"parentId": to})).await
            } else {
                api::put(&format!("/chatflows/{id}"), json!({"folderId": to})).await
            };
            match r {
                Ok(_) => {
                    l.reload();
                    tree.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let take = move |e: &web_sys::DragEvent, folder: bool, id: &str| {
        e.stop_propagation();
        dragged.set_value(Some((folder, id.to_string())));
        if let Some(d) = e.data_transfer() {
            let _ = d.set_data("text/plain", id);
        }
    };
    let hover = move |e: &web_sys::DragEvent, to: &str| {
        if dragged.with_value(Option::is_some) {
            e.prevent_default();
            e.stop_propagation();
            if over.with_untracked(|o| o.as_deref() != Some(to)) {
                over.set(Some(to.to_string()));
            }
        }
    };
    let drop = move |e: &web_sys::DragEvent, to: String| {
        e.prevent_default();
        e.stop_propagation();
        over.set(None);
        if let Some(x) = dragged.try_update_value(Option::take).flatten() {
            put(x, to);
        }
    };
    // Folder created or changed, and element moved without the mouse: (folder?, id, place).
    let editing = RwSignal::new(None::<Value>);
    let moving = RwSignal::new(None::<(bool, String, String)>);
    let remove_folder = move |f: &Value| {
        let id = s(f, "id");
        confirm().ask(
            "Delete folder",
            format!("Delete the folder {}? Its workflows and its subfolders are kept: they go up one level.", s(f, "name")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/workflow-folders/{id}")).await {
                        Ok(_) => { tree.reload(); l.reload(); }
                        Err(e) => t.error(e),
                    }
                });
            },
        );
    };
    let crumbs = move || {
        let known = tree.rows();
        let one = move |id: String, name: String, pic: Option<AnyView>| {
            let id = StoredValue::new(id);
            view! { <button class="crumb" class:drop=move || over.with(|o| o.as_ref() == Some(&id.get_value())) aria-current=move || here.with(|h| id.with_value(|i| i == h)).then_some("page")
                on:click=move |_| enter(id.get_value()) on:dragover=move |e| hover(&e, &id.get_value()) on:dragleave=move |_| over.set(None) on:drop=move |e| drop(&e, id.get_value())>{pic}{name}</button> }
        };
        let path = path_of(&known, &here.get());
        view! { {one(String::new(), "All workflows".into(), None)}{path.into_iter().map(|f| view! { <span class="muted">"/"</span>{one(s(&f, "id"), s(&f, "name"), Some(folder_icon(&f)))} }).collect_view()} }
    };
    let folder_card = move |f: Value| {
        let known = tree.rows();
        let id = StoredValue::new(s(&f, "id"));
        let (a, b, up) = (f.clone(), f.clone(), parent_of(&known, &f, "parentId"));
        let inside = l.rows().iter().filter(|x| path_of(&known, &s(x, "folderId")).iter().any(|p| p["id"] == f["id"])).count();
        view! {
            <div class="fcard" class:drop=move || over.with(|o| o.as_ref() == Some(&id.get_value())) draggable=edits.to_string()
                on:dragstart=move |e| take(&e, true, &id.get_value()) on:dragend=move |_| { dragged.set_value(None); over.set(None); }
                on:dragover=move |e| hover(&e, &id.get_value()) on:dragleave=move |_| over.set(None) on:drop=move |e| drop(&e, id.get_value())>
                <button class="n" on:click=move |_| enter(id.get_value())><span class="fbig">{folder_icon(&f)}</span><span class="grow"><b class="ellipsis">{s(&f, "name")}</b><span class="small muted">{if inside == 1 { "1 workflow".to_string() } else { format!("{inside} workflows") }}</span></span></button>
                {edits.then(|| view! {
                    <button class="ib sm" title="Move" aria-label="Move the folder" on:click=move |_| moving.set(Some((true, id.get_value(), up.clone())))>{icon("right")}</button>
                    <button class="ib sm" title="Name and icon" aria-label="Edit the folder" on:click=move |_| editing.set(Some(a.clone()))>{icon("edit")}</button>
                    <button class="ib sm danger" title="Delete" aria-label="Delete the folder" on:click=move |_| remove_folder(&b)>{icon("trash")}</button>
                })}
            </div>
        }
    };
    let actions = move |f: &Value| {
        let (a, b, c, d) = (f.clone(), f.clone(), f.clone(), f.clone());
        let (id, at) = (s(f, "id"), s(f, "folderId"));
        view! {
            <button hidden=!edits class="ib sm" title="Move to a folder" aria-label="Move to a folder" on:click=move |e| { e.stop_propagation(); moving.set(Some((false, id.clone(), at.clone()))); }>{icon("folder")}</button>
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
            <button hidden=!edits class="btn outline" on:click=move |_| editing.set(Some(Value::Null))>{icon("folder")}"New Folder"</button>
            <a hidden=denied("agentflows:create") class="btn primary" style="text-decoration:none" href="/v2/agentcanvas">{icon("plus")}"Add New"</a>
        </Header>
        <nav class="crumbs" aria-label="Folders">{crumbs}</nav>
        {move || {
            let known = tree.rows();
            let at = here.get();
            let inside: Vec<Value> = if search.with(String::is_empty) { known.iter().filter(|f| parent_of(&known, f, "parentId") == at).cloned().collect() } else { vec![] };
            (!inside.is_empty()).then(|| view! { <div class="fcards">{inside.into_iter().map(folder_card).collect_view()}</div> })
        }}
        {move || l.state().unwrap_or_else(|| {
            let rows = shown();
            if rows.is_empty() && !(here.with(String::is_empty) && search.with(String::is_empty) && l.rows().is_empty()) {
                let text = if search.with(String::is_empty) { "No workflow here: drag some onto the folder" } else { "No workflow found" };
                return view! { <p class="muted" style="padding:24px 0">{text}</p> }.into_any();
            }
            if rows.is_empty() {
                return view! { <Empty icon_name="flow" text="No Agents Yet"/> }.into_any();
            }
            if table.get() {
                view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Category"</th><th>"Nodes"</th><th>"Last Modified Date"</th><th></th></tr></thead><tbody>
                    {rows.into_iter().map(|f| { let g = f.clone(); let id = s(&f, "id"); view! { <tr class="click" draggable=edits.to_string() on:dragstart=move |e| take(&e, false, &id) on:dragend=move |_| { dragged.set_value(None); over.set(None); } on:click=move |_| open.with_value(|o| o(&g))><td><a href=format!("/v2/agentcanvas/{}", s(&f, "id"))><b>{s(&f, "name")}</b></a></td><td>{s(&f, "category").replace(';', ", ")}</td><td>{badges(&f)}</td><td>{dom::date(&f["updatedDate"])}</td><td class="act">{actions(&f)}</td></tr> } }).collect_view()}
                </tbody></table></div> }.into_any()
            } else {
                view! { <div class="cards">
                    {rows.into_iter().map(|f| { let g = f.clone(); let id = s(&f, "id"); view! {
                        <div class="card" style="cursor:pointer" draggable=edits.to_string() on:dragstart=move |e| take(&e, false, &id) on:dragend=move |_| { dragged.set_value(None); over.set(None); } on:click=move |_| open.with_value(|o| o(&g))>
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
        {move || editing.get().map(|f| view! { <FolderDialog folder=f parent=here.get_untracked() on_close={move |r: Option<Value>| { editing.set(None); if r.is_some() { tree.reload(); } }}/> })}
        {move || moving.get().map(|(is_folder, id, at)| {
            let to = RwSignal::new(at);
            let hide = if is_folder { id.clone() } else { String::new() };
            let id = StoredValue::new(id);
            view! { <Dialog title="Move" size="sm" on_close=move |()| moving.set(None) footer=move || view! { <button class="btn text" on:click=move |_| moving.set(None)>"Cancel"</button><button class="btn primary" on:click=move |_| { moving.set(None); put((is_folder, id.get_value()), to.get_untracked()); }>"Move"</button> }>
                <Field label="Folder"><Select value=to options=places(tree, hide) label="Folder" on_change=move |v| to.set(v)/></Field>
            </Dialog> }
        })}
        {move || sorted.with(Option::is_some).then(|| view! {
            <Dialog title="Update Category" size="sm" on_close=move |()| sorted.set(None) footer=move || view! { <button class="btn text" on:click=move |_| sorted.set(None)>"Cancel"</button><button class="btn primary" on:click=save_category>"Save"</button> }>
                <Field label="Category" help="Separated by commas."><Text value=category/></Field>
            </Dialog>
        })}
    }
}
