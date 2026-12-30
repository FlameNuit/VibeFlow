//! Folders and subfolders of the workflows, in AgentFlow and in the ChatBot.

use crate::ui::{Dialog, Field, Loader, Opt, Select, Text, icon, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Folder open in the list of the agentflows: a new one is saved there by default.
pub const HERE: &str = "agentflows.folder";
const MAX_ICON: f64 = 256.0 * 1024.0;

pub fn folders() -> Loader {
    Loader::new(|| "/workflow-folders".into())
}

fn find<'a>(all: &'a [Value], id: &str) -> Option<&'a Value> {
    all.iter().find(|f| f["id"] == id)
}

/// Folder of a row (`folderId` or `parentId`); empty at the root, or when it is gone.
pub fn parent_of(all: &[Value], row: &Value, key: &str) -> String {
    find(all, &s(row, key)).map(|f| s(f, "id")).unwrap_or_default()
}

/// Folders from the root to this one.
pub fn path_of(all: &[Value], id: &str) -> Vec<Value> {
    let (mut out, mut at) = (vec![], find(all, id));
    while let Some(f) = at {
        if out.contains(f) {
            break;
        }
        out.push(f.clone());
        at = find(all, &s(f, "parentId"));
    }
    out.reverse();
    out
}

pub fn path_text(all: &[Value], id: &str) -> String {
    let names: Vec<String> = path_of(all, id).iter().map(|f| s(f, "name")).collect();
    names.join(" / ")
}

/// Every folder with its depth, each one before its subfolders.
pub fn tree(all: &[Value]) -> Vec<(usize, Value)> {
    fn walk(all: &[Value], parent: &str, depth: usize, out: &mut Vec<(usize, Value)>) {
        for f in all.iter().filter(|f| parent_of(all, f, "parentId") == parent) {
            if out.iter().any(|(_, x)| x == f) {
                continue;
            }
            out.push((depth, f.clone()));
            walk(all, &s(f, "id"), depth + 1, out);
        }
    }
    let mut out = vec![];
    walk(all, "", 0, &mut out);
    out
}

pub fn folder_icon(f: &Value) -> AnyView {
    match f["icon"].as_str().filter(|i| i.starts_with("data:image/png;base64,")) {
        Some(i) => view! { <img class="fic" src=i.to_string() alt=""/> }.into_any(),
        None => icon("folder").into_any(),
    }
}

/// Choices of a place, the root first; `without` hides a folder and what it contains.
pub fn places(l: Loader, without: String) -> Signal<Vec<Opt>> {
    Signal::derive(move || {
        let all = l.rows();
        let inside = |f: &Value| {
            !without.is_empty() && path_of(&all, &s(f, "id")).iter().any(|p| p["id"] == without.as_str())
        };
        std::iter::once(Opt::new("", "All workflows (no folder)"))
            .chain(tree(&all).into_iter().filter(|(_, f)| !inside(f)).map(|(d, f)| {
                Opt::new(s(&f, "id"), format!("{}{}", "\u{2003}".repeat(d + 1), s(&f, "name")))
            }))
            .collect()
    })
}

/// Creates a folder, or changes the name and the icon of one.
#[component]
pub fn FolderDialog(
    folder: Value,
    parent: String,
    #[prop(into)] on_close: Callback<Option<Value>>,
) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&folder, "id"));
    let parent = StoredValue::new(parent);
    let new = id.with_value(String::is_empty);
    let name = RwSignal::new(s(&folder, "name"));
    let picture = RwSignal::new(s(&folder, "icon"));
    let file = NodeRef::<leptos::html::Input>::new();
    let choose = move |e: web_sys::Event| {
        let Some(f) = dom::chosen_files(&e).into_iter().next() else {
            return;
        };
        if f.type_() != "image/png" {
            return t.error("Choose a PNG picture");
        }
        if f.size() > MAX_ICON {
            return t.error("The icon must not exceed 256 KB");
        }
        api::spawn(async move {
            if let Some(d) = dom::file_data_url(&f).await {
                picture.try_set(d);
            }
        });
    };
    let save = move || {
        let mut body = json!({"name": name.get_untracked().trim(), "icon": picture.get_untracked()});
        let id = id.get_value();
        if new {
            body["parentId"] = json!(parent.get_value());
        }
        api::spawn(async move {
            let r = if new {
                api::post("/workflow-folders", body).await
            } else {
                api::put(&format!("/workflow-folders/{id}"), body).await
            };
            match r {
                Ok(v) => on_close.run(Some(v)),
                Err(e) => t.error(e),
            }
        });
    };
    let empty = move || name.with(|n| n.trim().is_empty());
    view! {
        <Dialog title=if new { "New folder" } else { "Edit folder" } size="sm" on_close=move |()| on_close.run(None) footer=move || view! {
            <button type="button" class="btn text" on:click=move |_| on_close.run(None)>"Cancel"</button>
            <button type="button" class="btn primary" disabled=empty on:click=move |_| save()>{if new { "Create" } else { "Save" }}</button>
        }>
            <form on:submit=move |e| { e.prevent_default(); e.stop_propagation(); if !empty() { save() } }><Field label="Name" required=true><Text value=name placeholder="Customer support"/></Field></form>
            <div class="field"><span class="lbl">"Icon"</span><div class="row">
                <span class="fbig">{move || folder_icon(&json!({"icon": picture.get()}))}</span>
                <button type="button" class="btn outline sm" on:click=move |_| if let Some(i) = file.get_untracked() { i.click() }>{icon("upload")}"Import a PNG"</button>
                <Show when=move || !picture.with(String::is_empty)><button type="button" class="btn text sm" on:click=move |_| picture.set(String::new())>"Remove"</button></Show>
                <input type="file" accept="image/png,.png" hidden node_ref=file aria-label="PNG icon" on:change=choose/>
            </div><span class="small muted">"PNG picture, at most 256 KB and 1024 × 1024 pixels."</span></div>
        </Dialog>
    }
}

/// Place of a workflow in a form, with a way to create a folder there.
#[component]
pub fn FolderField(value: RwSignal<String>) -> impl IntoView {
    let l = folders();
    let creating = RwSignal::new(false);
    Effect::new(move |_| {
        // The folder kept by the browser may have been deleted since.
        if l.data.with(Option::is_some) {
            let gone = value.with(|v| !v.is_empty() && find(&l.rows(), v).is_none());
            if gone && !l.busy.get() {
                value.set(String::new());
            }
        }
    });
    let made = move |f: Option<Value>| {
        creating.set(false);
        if let Some(f) = f {
            l.reload();
            value.set(s(&f, "id"));
        }
    };
    view! {
        <Field label="Folder"><div class="row"><div class="grow"><Select value=value options=places(l, String::new()) label="Folder" on_change=move |v| value.set(v)/></div>
            <button type="button" class="ib" title="New folder" aria-label="New folder" on:click=move |e| { e.prevent_default(); creating.set(true); }>{icon("plus")}</button></div></Field>
        {move || creating.get().then(|| view! { <FolderDialog folder=Value::Null parent=value.get_untracked() on_close=made/> })}
    }
}

/// Line of the list of the workflows.
enum Line {
    Folder(usize, Value, bool),
    Flow(usize, Value, String),
}

fn lines(folders: &[Value], flows: &[Value], closed: &HashSet<String>, search: &str) -> Vec<Line> {
    let q = search.trim().to_lowercase();
    if !q.is_empty() {
        return flows
            .iter()
            .filter_map(|f| {
                let place = path_text(folders, &s(f, "folderId"));
                let hit = format!("{place} / {}", s(f, "name")).to_lowercase().contains(&q);
                hit.then(|| Line::Flow(0, f.clone(), place))
            })
            .collect();
    }
    let within = |id: &str| -> Vec<&Value> {
        flows
            .iter()
            .filter(|f| parent_of(folders, f, "folderId") == id)
            .collect()
    };
    let mut out = vec![];
    // Depth of a closed folder: what is below it is skipped.
    let mut hidden = usize::MAX;
    let all = tree(folders);
    for (i, (d, f)) in all.iter().enumerate() {
        if *d > hidden {
            continue;
        }
        let id = s(f, "id");
        // A folder without any workflow has nothing to choose.
        let below = all[i + 1..].iter().take_while(|(x, _)| x > d);
        if within(&id).is_empty() && !below.clone().any(|(_, x)| !within(&s(x, "id")).is_empty()) {
            continue;
        }
        let open = !closed.contains(&id);
        hidden = if open { usize::MAX } else { *d };
        out.push(Line::Folder(*d, f.clone(), open));
        if open {
            out.extend(within(&id).into_iter().map(|f| Line::Flow(d + 1, f.clone(), String::new())));
        }
    }
    out.extend(within("").into_iter().map(|f| Line::Flow(0, f.clone(), String::new())));
    out
}

/// Drop-down list of the workflows, classified as in AgentFlow.
#[component]
pub fn FlowPicker(
    #[prop(into)] value: Signal<String>,
    flows: Loader,
    #[prop(into)] on_change: Callback<String>,
) -> impl IntoView {
    let l = folders();
    let (open, search) = (RwSignal::new(false), RwSignal::new(String::new()));
    let closed = RwSignal::new(HashSet::<String>::new());
    let input = NodeRef::<leptos::html::Input>::new();
    let show = move |_| {
        open.update(|o| *o = !*o);
        search.set(String::new());
        if open.get_untracked() {
            l.reload();
            dom::timeout(20, move || {
                if let Some(Some(i)) = input.try_get_untracked() {
                    let _ = i.focus();
                }
            });
        }
    };
    let pick = move |id: String| {
        open.set(false);
        on_change.run(id);
    };
    let chosen = move || {
        let v = value.get();
        let f = flows.rows().into_iter().find(|f| f["id"] == v.as_str());
        let Some(f) = f else {
            return view! { <span class="grow ellipsis muted">"Choose a workflow"</span> }.into_any();
        };
        let all = l.rows();
        let folder = find(&all, &s(&f, "folderId")).map(folder_icon);
        let place = path_text(&all, &s(&f, "folderId"));
        view! { {folder}<span class="grow ellipsis" title=place>{s(&f, "name")}</span> }.into_any()
    };
    let line = move |x: Line| match x {
        Line::Folder(d, f, is_open) => {
            let id = s(&f, "id");
            view! { <button type="button" class="opt row fold" aria-expanded=is_open.to_string() style=format!("padding-left:{}px", 8 + d * 16) on:click=move |_| closed.update(|c| { if !c.remove(&id) { c.insert(id.clone()); } })>{icon(if is_open { "down" } else { "right" })}{folder_icon(&f)}<b class="ellipsis">{s(&f, "name")}</b></button> }.into_any()
        }
        Line::Flow(d, f, place) => {
            let id = StoredValue::new(s(&f, "id"));
            view! { <button type="button" class="opt" role="option" class:hi=move || value.with(|v| *v == id.get_value()) aria-selected=move || value.with(|v| *v == id.get_value()).to_string() style=format!("padding-left:{}px", 12 + d * 16) on:click=move |_| pick(id.get_value())>{s(&f, "name")}{(!place.is_empty()).then(|| view! { <span class="small muted">{place}</span> })}</button> }.into_any()
        }
    };
    view! {
        <div class="fpick" on:keydown=move |e| if e.key() == "Escape" && open.get_untracked() { e.stop_propagation(); open.set(false); }>
            <button type="button" class="input row" aria-label="Workflow" aria-haspopup="listbox" aria-expanded=move || open.get().to_string() on:click=show>{chosen}{icon("down")}</button>
            <Show when=move || open.get()>
                <div class="veil" on:click=move |_| open.set(false)></div>
                <div class="menu">
                    <input class="input" type="search" placeholder="Search workflows" aria-label="Search workflows" node_ref=input prop:value=move || search.get() on:input=move |e| search.set(event_target_value(&e))
                        on:keydown=move |e| if e.key() == "Enter" {
                            e.prevent_default();
                            let first = lines(&l.rows(), &flows.rows(), &closed.get_untracked(), &search.get_untracked()).into_iter().find_map(|x| match x { Line::Flow(_, f, _) => Some(s(&f, "id")), Line::Folder(..) => None });
                            if let Some(f) = first { pick(f) }
                        }/>
                    <div role="listbox" aria-label="Workflows">{move || {
                        let all = closed.with(|c| search.with(|q| lines(&l.rows(), &flows.rows(), c, q)));
                        if all.is_empty() { return view! { <div class="small muted" style="padding:8px">"No workflow"</div> }.into_any(); }
                        all.into_iter().map(line).collect_view().into_any()
                    }}</div>
                </div>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Value> {
        vec![
            json!({"id": "a", "name": "A", "parentId": null}),
            json!({"id": "b", "name": "B", "parentId": "a"}),
            json!({"id": "c", "name": "C", "parentId": "gone"}),
            json!({"id": "x", "name": "X", "parentId": "y"}),
            json!({"id": "y", "name": "Y", "parentId": "x"}),
        ]
    }

    #[test]
    fn folders_form_a_tree() {
        let l = all();
        let t: Vec<(usize, String)> = tree(&l).into_iter().map(|(d, f)| (d, s(&f, "id"))).collect();
        assert_eq!(t, [(0, "a".into()), (1, "b".into()), (0, "c".into())]);
        assert_eq!(path_text(&l, "b"), "A / B");
        // A loop does not block the page.
        assert_eq!(path_of(&l, "x").len(), 2);
    }

    #[test]
    fn the_list_follows_the_folders() {
        let flows = [
            json!({"id": "1", "name": "one", "folderId": "b"}),
            json!({"id": "2", "name": "two", "folderId": null}),
            json!({"id": "3", "name": "three", "folderId": "gone"}),
        ];
        let show = |closed: &[&str], q: &str| -> Vec<String> {
            let closed = closed.iter().map(|c| c.to_string()).collect();
            lines(&all(), &flows, &closed, q)
                .iter()
                .map(|l| match l {
                    Line::Folder(d, f, _) => format!("{d}/{}", s(f, "name")),
                    Line::Flow(d, f, p) => format!("{d}{}{p}", s(f, "name")),
                })
                .collect()
        };
        assert_eq!(show(&[], ""), ["0/A", "1/B", "2one", "0two", "0three"]);
        assert_eq!(show(&["a"], ""), ["0/A", "0two", "0three"]);
        assert_eq!(show(&["a"], "ONE"), ["0oneA / B"]);
    }
}
