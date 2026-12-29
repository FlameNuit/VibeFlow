//! Notes: Markdown files of the workspace.

use crate::api;
use crate::auth::denied;
use crate::dom;
use crate::ui::{Dialog, Field, Keep, Loader, Text, confirm, icon, loading, markdown, s, toasts};
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use serde_json::{Value, json};
use std::collections::HashSet;
use wasm_bindgen::JsCast;

/// Open note. Its text stays in memory while its tab is open.
#[derive(Clone, Copy)]
struct Doc {
    path: RwSignal<String>,
    text: RwSignal<String>,
    /// Version the edits start from; empty before the first load.
    etag: RwSignal<String>,
    state: RwSignal<State>,
    /// Content of the disk when it was changed by another program.
    conflict: RwSignal<Option<(String, String)>>,
    turn: StoredValue<u32>,
}

#[derive(Clone, PartialEq)]
enum State {
    Loading,
    Saved,
    Dirty,
    Saving,
    Failed(String),
    Conflict,
    Unreadable(String),
}

fn stem(path: &str) -> String {
    let n = path.rsplit('/').next().unwrap_or(path);
    n.strip_suffix(".md").unwrap_or(n).to_string()
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|p| p.0).unwrap_or("")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    }
}

/// Paths of the notes of a tree.
fn notes_of(tree: &[Value], out: &mut Vec<String>) {
    for n in tree {
        if n["kind"] == "note" {
            out.push(s(n, "path"));
        }
        notes_of(
            n["children"].as_array().map(Vec::as_slice).unwrap_or(&[]),
            out,
        );
    }
}

/// `[[Note]]` and `[[Note|label]]` become links, images of the folder are read through the server.
/// Code blocks are left as they are.
pub fn expand(text: &str, dir: &str, notes: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        if fence || line.trim_start().starts_with("```") {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some((before, after)) = rest.split_once("[[") {
            let Some((inner, end)) = after.split_once("]]") else {
                break;
            };
            out.push_str(before);
            let (target, label) = inner.split_once('|').unwrap_or((inner, inner));
            let t = target.trim().to_lowercase();
            let found = notes.iter().find(|n| {
                stem(n).to_lowercase() == t
                    || n.to_lowercase().trim_end_matches(".md") == t.trim_end_matches(".md")
            });
            match found {
                Some(n) => out.push_str(&format!("[{label}](</notes/{n}>)")),
                None => out.push_str(&format!("*{label}*")),
            }
            rest = end;
        }
        out.push_str(rest);
    }
    images(&out, dir)
}

fn images(text: &str, dir: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("![") {
        let Some(open) = rest[i..].find("](").map(|o| i + o + 2) else {
            break;
        };
        let Some(close) = rest[open..].find(')').map(|c| open + c) else {
            break;
        };
        let url = &rest[open..close];
        out.push_str(&rest[..open]);
        if url.contains(':') || url.starts_with('/') || url.contains('\n') {
            out.push_str(url);
        } else {
            let p = join(dir, url.trim_start_matches("./").trim_matches(['<', '>']));
            out.push_str(&format!(
                "/api/v1/notes/asset?path={}",
                p.replace('%', "%25")
                    .replace('&', "%26")
                    .replace('#', "%23")
                    .replace('+', "%2B")
                    .replace(' ', "%20")
            ));
        }
        out.push(')');
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

#[component]
pub fn Notes() -> impl IntoView {
    let t = toasts();
    let params = use_params_map();
    let nav = StoredValue::new(use_navigate());
    let tree = Loader::new(|| "/notes/tree".into());
    let docs = RwSignal::new(Vec::<Doc>::new());
    let current = RwSignal::new(None::<String>);
    let favorites = RwSignal::new(Vec::<String>::new());
    let closed = RwSignal::new(HashSet::<String>::new());
    let ready = RwSignal::new(false);
    let search = RwSignal::new(String::new());
    let mode = RwSignal::new(dom::store_get("notes.mode").unwrap_or_else(|| "split".into()));
    let dragged = StoredValue::new(None::<String>);
    let target = RwSignal::new(None::<String>);
    // Name asked to the user: (title, first value, action).
    let ask = RwSignal::new(None::<(&'static str, String, Callback<String>)>);
    let names = Memo::new(move |_| {
        let mut v = vec![];
        notes_of(&tree.rows(), &mut v);
        v
    });

    let load = move |d: Doc| {
        api::spawn(async move {
            let path = d.path.get_untracked();
            let r = api::get(&format!("/notes/file?path={}", api::enc(&path))).await;
            if d.text.is_disposed() {
                return;
            }
            match r {
                Ok(v) => {
                    d.text.set(s(&v, "content"));
                    d.etag.set(s(&v, "etag"));
                    d.conflict.set(None);
                    d.state.set(State::Saved);
                }
                Err(e) => d.state.set(State::Unreadable(if e.status == 413 {
                    "This note is larger than 2 MB and cannot be edited here.".into()
                } else {
                    e.message
                })),
            }
        });
    };
    let keep = Keep::here();
    let open = move |path: String| {
        if !docs.with_untracked(|l| l.iter().any(|d| d.path.get_untracked() == path)) {
            let d = keep.with(|| Doc {
                path: RwSignal::new(path.clone()),
                text: RwSignal::new(String::new()),
                etag: RwSignal::new(String::new()),
                state: RwSignal::new(State::Loading),
                conflict: RwSignal::new(None),
                turn: StoredValue::new(0),
            });
            docs.update(|l| l.push(d));
            load(d);
        }
        current.set(Some(path));
    };
    let save = move |d: Doc| async move {
        if !matches!(d.state.get_untracked(), State::Dirty | State::Failed(_)) {
            return;
        }
        d.state.set(State::Saving);
        let sent = d.text.get_untracked();
        let r = api::put("/notes/file", json!({"path": d.path.get_untracked(), "content": sent, "baseEtag": d.etag.get_untracked()})).await;
        if d.text.is_disposed() {
            return;
        }
        match r {
            Ok(v) => {
                d.etag.set(s(&v, "etag"));
                let same = d.text.with_untracked(|t| *t == sent);
                d.state.set(if same { State::Saved } else { State::Dirty });
            }
            Err(e) if e.status == 409 => {
                d.conflict
                    .set(Some((s(&e.body, "currentContent"), s(&e.body, "etag"))));
                d.state.set(State::Conflict);
            }
            Err(e) => d.state.set(State::Failed(e.message)),
        }
    };
    let edit = move |d: Doc, v: String| {
        d.text.set(v);
        if d.state.get_untracked() != State::Conflict {
            d.state.set(State::Dirty);
        }
        d.turn.update_value(|t| *t += 1);
        let turn = d.turn.get_value();
        api::spawn(async move {
            // Waits for a pause of one second, and for the end of a save in progress.
            loop {
                dom::sleep(1000).await;
                if d.turn.try_get_value() != Some(turn) {
                    return;
                }
                if d.state.get_untracked() != State::Saving {
                    break;
                }
            }
            save(d).await;
        });
    };
    let active = Memo::new(move |_| {
        current
            .get()
            .and_then(|c| docs.with(|l| l.iter().position(|d| d.path.get() == c)))
    });
    let doc = move || active.get().and_then(|i| docs.with(|l| l.get(i).copied()));

    api::spawn(async move {
        let p = api::get("/notes/prefs").await.unwrap_or_default();
        if docs.is_disposed() {
            return;
        }
        let list = |k: &str| {
            p[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        favorites.set(list("favorites"));
        list("openTabs").into_iter().for_each(open);
        if let Some(a) = p["activeTab"].as_str() {
            open(a.to_string());
        }
        ready.set(true);
    });
    // Address `/notes/<path>`: a link of a note.
    Effect::new(move |_| {
        let p = params.with(|p| p.get("path")).unwrap_or_default();
        if ready.get() && !p.is_empty() {
            open(p);
            nav.with_value(|n| {
                n(
                    "/notes",
                    leptos_router::NavigateOptions {
                        replace: true,
                        ..Default::default()
                    },
                )
            });
        }
    });
    Effect::new(move |_| {
        let body = json!({"favorites": favorites.get(), "openTabs": docs.with(|l| l.iter().map(|d| d.path.get()).collect::<Vec<_>>()), "activeTab": current.get()});
        if ready.get() {
            api::spawn(async move {
                let _ = api::put("/notes/prefs", body).await;
            });
        }
    });
    let unsaved = move || {
        docs.with_untracked(|l| {
            l.iter().any(|d| {
                !matches!(
                    d.state.get_untracked(),
                    State::Saved | State::Loading | State::Unreadable(_)
                )
            })
        })
    };
    dom::on_window("beforeunload", move |e| {
        if unsaved() {
            e.prevent_default();
        }
    });
    dom::on_window("keydown", move |e| {
        let k: &web_sys::KeyboardEvent = e.unchecked_ref();
        if (k.ctrl_key() || k.meta_key()) && k.key().eq_ignore_ascii_case("s") {
            e.prevent_default();
            if let Some(d) = untrack(doc) {
                api::spawn(save(d));
            }
        }
    });
    let close_tab = move |path: String| {
        let Some(d) =
            docs.with_untracked(|l| l.iter().find(|d| d.path.get_untracked() == path).copied())
        else {
            return;
        };
        api::spawn(async move {
            save(d).await;
            if !matches!(
                d.state.get_untracked(),
                State::Saved | State::Loading | State::Unreadable(_)
            ) {
                t.warn("This note is not saved yet");
                return;
            }
            docs.update(|l| l.retain(|x| x.path.get_untracked() != path));
            if current.get_untracked().as_deref() == Some(path.as_str()) {
                current.set(docs.with_untracked(|l| l.last().map(|d| d.path.get_untracked())));
            }
        });
    };

    // ---------------------------------------------------------------- files
    let create = move |dir: String, folder: bool| {
        let action = Callback::new(move |name: String| {
            let dir = dir.clone();
            api::spawn(async move {
                let path = join(&dir, &name);
                let r = if folder {
                    api::post("/notes/folder", json!({"path": path})).await
                } else {
                    let path = if path.to_lowercase().ends_with(".md") {
                        path.clone()
                    } else {
                        format!("{path}.md")
                    };
                    api::put(
                        "/notes/file",
                        json!({"path": path, "content": format!("# {}\n", stem(&path))}),
                    )
                    .await
                };
                match r {
                    Ok(v) => {
                        ask.set(None);
                        tree.reload();
                        if !folder {
                            open(s(&v, "path"));
                        }
                    }
                    Err(e) => t.error(e),
                }
            });
        });
        ask.set(Some((
            if folder { "New folder" } else { "New note" },
            String::new(),
            action,
        )));
    };
    let moved = move |from: String, to: String| {
        if from == to || to.starts_with(&format!("{from}/")) {
            return;
        }
        api::spawn(async move {
            // The pending text is saved under the old name first.
            let inside = |p: &str| p == from || p.starts_with(&format!("{from}/"));
            for d in docs.get_untracked() {
                if inside(&d.path.get_untracked()) {
                    save(d).await;
                }
            }
            match api::post("/notes/move", json!({"from": from, "to": to})).await {
                Ok(_) => {
                    ask.set(None);
                    let change = |p: &str| {
                        if inside(p) {
                            format!("{to}{}", &p[from.len()..])
                        } else {
                            p.to_string()
                        }
                    };
                    current.update(|c| *c = c.as_ref().map(|c| change(c)));
                    docs.with_untracked(|l| {
                        l.iter().for_each(|d| d.path.update(|p| *p = change(p)))
                    });
                    favorites.update(|f| f.iter_mut().for_each(|p| *p = change(p)));
                    tree.reload();
                }
                Err(e) => t.error(e),
            }
        });
    };
    let rename = move |path: String, note: bool| {
        let first = if note {
            stem(&path)
        } else {
            path.rsplit('/').next().unwrap_or("").to_string()
        };
        let action = Callback::new(move |name: String| {
            moved(
                path.clone(),
                join(
                    parent(&path),
                    &if note && !name.to_lowercase().ends_with(".md") {
                        format!("{name}.md")
                    } else {
                        name
                    },
                ),
            )
        });
        ask.set(Some(("Rename", first, action)));
    };
    let remove = move |path: String, folder: bool| {
        let text = if folder {
            format!("Delete the folder \"{path}\" and everything in it?")
        } else {
            format!("Delete \"{}\"?", stem(&path))
        };
        confirm().ask("Delete", text, "Delete", move || {
            let path = path.clone();
            api::spawn(async move {
                match api::delete(&format!("/notes?path={}", api::enc(&path))).await {
                    Ok(_) => {
                        let gone = |p: &str| p == path || p.starts_with(&format!("{path}/"));
                        docs.update(|l| l.retain(|d| !gone(&d.path.get_untracked())));
                        favorites.update(|f| f.retain(|p| !gone(p)));
                        if current.get_untracked().is_some_and(|c| gone(&c)) {
                            current.set(
                                docs.with_untracked(|l| l.last().map(|d| d.path.get_untracked())),
                            );
                        }
                        tree.reload();
                    }
                    Err(e) => t.error(e),
                }
            });
        });
    };
    let drop_on = move |e: web_sys::DragEvent, dir: String| {
        e.prevent_default();
        e.stop_propagation();
        target.set(None);
        if let Some(from) = dragged.try_update_value(Option::take).flatten() {
            let name = from.rsplit('/').next().unwrap_or("").to_string();
            moved(from, join(&dir, &name));
        }
    };

    // ---------------------------------------------------------------- tree
    let item = move |n: &Value, depth: usize| {
        let (path, kind) = (StoredValue::new(s(n, "path")), s(n, "kind"));
        let (folder, note) = (kind == "folder", kind == "note");
        let name = if note {
            stem(&path.get_value())
        } else {
            s(n, "name")
        };
        let star = move |_| {
            favorites.update(|f| {
                let p = path.get_value();
                if f.contains(&p) {
                    f.retain(|x| *x != p)
                } else {
                    f.push(p)
                }
            })
        };
        let click = move |_| {
            let p = path.get_value();
            if folder {
                closed.update(|c| {
                    if !c.remove(&p) {
                        c.insert(p);
                    }
                });
            } else if note {
                open(p);
            }
        };
        view! {
            <div class="ti" style=format!("padding-left:{}px", depth * 14 + 4) draggable="true" class:on=move || current.get() == Some(path.get_value()) class:drop=move || folder && target.get() == Some(path.get_value())
                on:dragstart=move |e| { e.stop_propagation(); dragged.set_value(Some(path.get_value())); if let Some(d) = e.data_transfer() { let _ = d.set_data("text/plain", &path.get_value()); } }
                on:dragover=move |e| if folder { e.prevent_default(); e.stop_propagation(); target.set(Some(path.get_value())); }
                on:dragleave=move |_| target.set(None)
                on:drop=move |e| if folder { drop_on(e, path.get_value()) }>
                <button class="n" on:click=click disabled=!folder && !note title=path.get_value()>{move || if folder { if closed.with(|c| c.contains(&path.get_value())) { icon("right").into_any() } else { icon("down").into_any() } } else { icon("note").into_any() }}<span class="ellipsis">{name}</span></button>
                {folder.then(|| view! { <button hidden=denied("notes:edit") class="ib sm" title="New note here" aria-label="New note here" on:click=move |_| create(path.get_value(), false)>{icon("plus")}</button> })}
                {note.then(|| view! { <button class="ib sm" class:on=move || favorites.with(|f| f.contains(&path.get_value())) title="Favorite" aria-label="Favorite" on:click=star>{icon("star")}</button> })}
                <button hidden=denied("notes:edit") class="ib sm" title="Rename" aria-label="Rename" on:click=move |_| rename(path.get_value(), note)>{icon("edit")}</button>
                <button hidden=denied("notes:edit") class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |_| remove(path.get_value(), folder)>{icon("trash")}</button>
            </div>
        }
        .into_any()
    };
    let flat = move || {
        // Depth-first list of the visible items.
        fn walk(
            l: &[Value],
            depth: usize,
            closed: &HashSet<String>,
            out: &mut Vec<(Value, usize)>,
        ) {
            for n in l {
                out.push((n.clone(), depth));
                if let Some(c) = n["children"]
                    .as_array()
                    .filter(|_| !closed.contains(&s(n, "path")))
                {
                    walk(c, depth + 1, closed, out);
                }
            }
        }
        let mut out = vec![];
        closed.with(|c| walk(&tree.rows(), 0, c, &mut out));
        out
    };
    let results = Loader::new(move || format!("/notes/search?q={}", api::enc(search.get().trim())));

    view! {
        <div class="nt">
            <div class="tree" on:dragover=|e| e.prevent_default() on:drop=move |e| drop_on(e, String::new())>
                <div class="row"><b class="grow">"Notes"</b><button hidden=denied("notes:edit") class="ib sm" title="New note" aria-label="New note" on:click=move |_| create(String::new(), false)>{icon("plus")}</button><button hidden=denied("notes:edit") class="ib sm" title="New folder" aria-label="New folder" on:click=move |_| create(String::new(), true)>{icon("folder")}</button><button class="ib sm" title="Refresh" aria-label="Refresh" on:click=move |_| tree.reload()>{icon("refresh")}</button></div>
                <input class="input" type="search" placeholder="Search in notes" aria-label="Search in notes" on:change=move |e| search.set(event_target_value(&e))/>
                <div class="list">
                    {move || if !search.with(|q| q.trim().is_empty()) {
                        return results.state().unwrap_or_else(|| {
                            let rows = results.rows();
                            if rows.is_empty() { return view! { <p class="muted small">"No result"</p> }.into_any(); }
                            rows.into_iter().map(|r| { let p = s(&r, "path"); let n = stem(&p); view! { <button class="it" style="display:block" on:click=move |_| open(p.clone())><b>{n}</b>{r["matches"].as_array().into_iter().flatten().take(3).map(|m| view! { <div class="small muted ellipsis">{s(m, "text")}</div> }).collect_view()}</button> } }).collect_view().into_any()
                        });
                    } else {
                        tree.state().unwrap_or_else(|| {
                            let rows = flat();
                            if rows.is_empty() { return view! { <p class="muted small" style="padding:8px">"No notes yet"</p> }.into_any(); }
                            view! {
                                {move || { let f: Vec<String> = favorites.get(); (!f.is_empty()).then(|| view! { <div class="small muted" style="padding:4px">"Favorites"</div>{f.into_iter().map(|p| { let n = stem(&p); view! { <div class="ti"><button class="n" on:click=move |_| open(p.clone())>{icon("star")}<span class="ellipsis">{n}</span></button></div> } }).collect_view()}<div class="small muted" style="padding:8px 4px 4px">"All notes"</div> }) }}
                                {rows.iter().map(|(n, d)| item(n, *d)).collect_view()}
                            }.into_any()
                        })
                    }}
                </div>
            </div>
            <div class="ed">
                <div class="ntabs" role="tablist">
                    <For each=move || docs.get() key=|d| d.path.get() children=move |d| view! {
                        <div class:on=move || current.get() == Some(d.path.get())><button class="n" role="tab" on:click=move |_| current.set(Some(d.path.get_untracked()))>{move || matches!(d.state.get(), State::Dirty | State::Saving | State::Failed(_) | State::Conflict).then_some("• ")}{move || stem(&d.path.get())}</button><button class="ib sm" aria-label="Close" on:click=move |_| close_tab(d.path.get_untracked())>{icon("x")}</button></div>
                    }/>
                </div>
                {move || match doc() {
                    None => view! { <div class="empty">{icon("note")}<p>{move || if names.with(Vec::is_empty) { "No notes yet" } else { "Choose a note" }}</p><button hidden=denied("notes:edit") class="btn primary" on:click=move |_| create(String::new(), false)>"New note"</button></div> }.into_any(),
                    Some(d) => view! { <Edit d=d mode=mode names=names on_edit=move |v: String| edit(d, v) on_save=move |()| api::spawn(save(d)) on_load=move |()| load(d)/> }.into_any(),
                }}
            </div>
        </div>
        {move || ask.get().map(|(title, first, action)| {
            let v = RwSignal::new(first);
            let ok = move || { let x = v.get_untracked().trim().to_string(); if !x.is_empty() { action.run(x); } };
            view! { <Dialog title=title size="sm" on_close=move |()| ask.set(None) footer=move || view! { <button class="btn primary" on:click=move |_| ok()>"OK"</button> }><form on:submit=move |e| { e.prevent_default(); ok(); }><Field label="Name" required=true><Text value=v/></Field></form></Dialog> }
        })}
    }
}

#[component]
fn Edit(
    d: Doc,
    mode: RwSignal<String>,
    names: Memo<Vec<String>>,
    #[prop(into)] on_edit: Callback<String>,
    #[prop(into)] on_save: Callback<()>,
    #[prop(into)] on_load: Callback<()>,
) -> impl IntoView {
    let compare = RwSignal::new(false);
    let html = move || {
        names.with(|n| {
            d.text
                .with(|t| markdown(&expand(t, parent(&d.path.get()), n)))
        })
    };
    let status = move || match d.state.get() {
        State::Loading => "Loading…".to_string(),
        State::Saved => "Saved".into(),
        State::Dirty | State::Saving => "Saving…".into(),
        State::Failed(_) => "Save failed — retry".into(),
        State::Conflict => "Changed on disk".into(),
        State::Unreadable(_) => "Read only".into(),
    };
    let keep = move |_| {
        // The text of the editor replaces the version that is now on the disk.
        if let Some((_, tag)) = d.conflict.get_untracked() {
            d.etag.set(tag);
            d.conflict.set(None);
            d.state.set(State::Dirty);
            on_save.run(());
        }
    };
    view! {
        <div class="row" style="padding:7px 12px;border-bottom:1px solid var(--line)">
            <span class="grow small muted ellipsis">{move || d.path.get()}</span>
            <button class="btn text sm" title=move || if let State::Failed(e) = d.state.get() { e } else { String::new() } disabled=move || !matches!(d.state.get(), State::Failed(_) | State::Dirty) on:click=move |_| on_save.run(())>{status}</button>
            <div class="row" role="group" aria-label="View">{[("edit", "Edit"), ("split", "Split"), ("preview", "Preview")].map(|(id, l)| view! { <button class="btn sm" class:primary=move || mode.get() == id class:outline=move || mode.get() != id on:click=move |_| { mode.set(id.into()); dom::store_set("notes.mode", id); }>{l}</button> }).collect_view()}</div>
        </div>
        <Show when=move || d.conflict.with(Option::is_some)>
            <div class="alert row wrap" style="margin:10px"><span class="grow">"This note was changed on disk by another program."</span><button class="btn outline sm" on:click=keep>"Keep mine"</button><button class="btn outline sm" on:click=move |_| on_load.run(())>"Load theirs"</button><button class="btn outline sm" on:click=move |_| compare.set(true)>"Compare"</button></div>
        </Show>
        {move || match d.state.get() {
            State::Loading => Some(loading().into_any()),
            State::Unreadable(e) => Some(view! { <div class="alert bad" style="margin:14px">{e}</div> }.into_any()),
            _ => None,
        }}
        <div class="split" hidden=move || matches!(d.state.get(), State::Loading | State::Unreadable(_))>
            <textarea readonly=denied("notes:edit") aria-label="Markdown" spellcheck="true" hidden=move || mode.get() == "preview" prop:value=move || d.text.get() on:input=move |e| on_edit.run(event_target_value(&e))></textarea>
            <div class="md" hidden=move || mode.get() == "edit" inner_html=html></div>
        </div>
        {move || compare.get().then(|| view! { <Dialog title="Compare" size="lg" on_close=move |()| compare.set(false)><div style="display:grid;grid-template-columns:1fr 1fr;gap:14px"><div><h3>"Mine"</h3><pre class="json">{d.text.get_untracked()}</pre></div><div><h3>"On disk"</h3><pre class="json">{d.conflict.get_untracked().map(|c| c.0)}</pre></div></div></Dialog> })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_between_notes() {
        let n = vec!["Work/Plan v2.md".to_string(), "Todo.md".into()];
        assert_eq!(
            expand(
                "See [[todo]] and [[Plan v2|the plan]], not [[Ghost]]",
                "",
                &n
            ),
            "See [todo](</notes/Todo.md>) and [the plan](</notes/Work/Plan v2.md>), not *Ghost*"
        );
        assert_eq!(
            expand("```\n[[todo]]\n```\n", "", &n),
            "```\n[[todo]]\n```\n"
        );
        assert_eq!(expand("a [[b", "", &n), "a [[b");
    }

    #[test]
    fn images_of_the_folder() {
        assert_eq!(
            expand("![x](img/a b.png) ![y](https://a.b/c.png)", "Work", &[]),
            "![x](/api/v1/notes/asset?path=Work/img/a%20b.png) ![y](https://a.b/c.png)"
        );
    }

    #[test]
    fn names() {
        assert_eq!(
            (stem("a/b.md"), parent("a/b.md"), join("", "x")),
            ("b".into(), "a", "x".into())
        );
    }
}
