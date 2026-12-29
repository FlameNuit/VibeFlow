//! Knowledge graph of a store (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §9.3). The drawing is another
//! WebAssembly module, `vibeflow-graph-view`, loaded when the first graph is opened.

use crate::ui::{Empty, Field, Loader, Opt, Select, Switch, icon, loading, s, toasts};
use crate::{api, auth, dom};
use js_sys::{Function, Promise, Reflect};
use leptos::prelude::*;
use leptos::wasm_bindgen::{JsCast, JsValue, closure::Closure};
use serde_json::{Value, json};
use std::collections::HashSet;
use wasm_bindgen_futures::JsFuture;

/// Types of nodes and their colour, readable on the two themes.
const KINDS: &[(&str, &str)] = &[
    ("Document", "#5e35b1"),
    ("Segment", "#8e7cc3"),
    ("Chunk", "#2196f3"),
    ("Summary", "#34a0a4"),
    ("Entity", "#e8710a"),
    ("Concept", "#2e9e4f"),
    ("Category", "#d6336c"),
    ("Reference", "#8a8f98"),
];
const RELATIONS: &[&str] = &[
    "CONTAINS",
    "HAS_CHUNK",
    "NEXT",
    "SUMMARIZES",
    "MENTIONS",
    "RELATED_TO",
    "IN_CATEGORY",
    "REFERENCES",
];
/// First display, then each « Load more » (§9.3).
const PAGE: usize = 300;
/// The drawing module stops the simulation above it.
const STATIC_ABOVE: usize = 5000;

fn color(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|k| k.0 == kind)
        .map_or("#8a8f98", |k| k.1)
}

async fn open(canvas: &JsValue, on_event: &JsValue) -> Result<JsValue, JsValue> {
    let load: Function = Reflect::get(&dom::window(), &"graphView".into())?.dyn_into()?;
    let wait = |v: JsValue| JsFuture::from(Promise::resolve(&v));
    let module = wait(load.call0(&JsValue::NULL)?).await?;
    let open: Function = Reflect::get(&module, &"open".into())?.dyn_into()?;
    wait(open.call2(&module, canvas, on_event)?).await
}

fn call(screen: &JsValue, name: &str, arg: &JsValue) {
    let f = Reflect::get(screen, &name.into()).and_then(|f| f.dyn_into::<Function>());
    if let Ok(f) = f {
        let _ = f.call1(screen, arg);
    }
}

/// Canvas that shows `{nodes, relations}` of the server. `on_event(what, id)`: `select`, `expand`.
#[component]
pub fn Drawing(
    #[prop(into)] content: Signal<Value>,
    /// Node to choose and to bring to the middle; the number makes each request different.
    #[prop(optional, into)]
    focus: Signal<(String, u32)>,
    #[prop(optional, into)] fit: Signal<u32>,
    #[prop(into)] on_event: Callback<(String, String)>,
    #[prop(default = "560px")] height: &'static str,
) -> impl IntoView {
    let canvas = NodeRef::<leptos::html::Canvas>::new();
    let screen = RwSignal::new_local(None::<JsValue>);
    let error = RwSignal::new(String::new());
    let events = Closure::<dyn Fn(String, String)>::new(move |what, id| {
        on_event.try_run((what, id));
    });
    let events = StoredValue::new_local(Some(events));
    let started = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(c) = canvas.get() else { return };
        if started.get_value() {
            return;
        }
        started.set_value(true);
        let on_event =
            events.with_value(|e| e.as_ref().map(|e| e.as_ref().clone()).unwrap_or_default());
        api::spawn(async move {
            match open(&c.into(), &on_event).await {
                // The page may have been left during the loading.
                Ok(s) => {
                    if let Some(Some(s)) = screen.try_set(Some(s)) {
                        call(&s, "close", &JsValue::UNDEFINED);
                    }
                }
                Err(e) => {
                    let m = e
                        .as_string()
                        .or_else(|| {
                            Reflect::get(&e, &"message".into())
                                .ok()
                                .and_then(|m| m.as_string())
                        })
                        .unwrap_or_default();
                    error.try_set(format!("The graph view cannot start: {m}"));
                }
            }
        });
    });
    on_cleanup(move || {
        if let Some(Some(s)) = screen.try_get_untracked() {
            call(&s, "close", &JsValue::UNDEFINED);
        }
    });
    let dark = auth::session().dark;
    Effect::new(move |_| {
        let dark = JsValue::from_bool(dark.get());
        screen.with(|s| s.iter().for_each(|s| call(s, "dark", &dark)));
    });
    Effect::new(move |_| {
        let data = content.with(|c| {
            let list = |k: &str| c[k].as_array().cloned().unwrap_or_default();
            let nodes: Vec<Value> = list("nodes")
                .iter()
                .map(|n| json!({"id": n["id"], "name": n["name"], "color": color(&s(n, "kind"))}))
                .collect();
            let relations: Vec<Value> = list("relations")
                .iter()
                .map(|r| {
                    let label = match s(r, "label") {
                        l if l.is_empty() => s(r, "kind"),
                        l => l,
                    };
                    json!({"id": r["id"], "from": r["from"], "to": r["to"], "label": label})
                })
                .collect();
            json!({"nodes": nodes, "relations": relations}).to_string()
        });
        screen.with(|s| {
            s.iter()
                .for_each(|s| call(s, "show", &data.as_str().into()));
        });
    });
    Effect::new(move |_| {
        let (id, _) = focus.get();
        if !id.is_empty() {
            screen.with(|s| s.iter().for_each(|s| call(s, "focus", &id.as_str().into())));
        }
    });
    Effect::new(move |_| {
        if fit.get() > 0 {
            screen.with_untracked(|s| {
                s.iter().for_each(|s| call(s, "fit", &JsValue::UNDEFINED));
            });
        }
    });
    view! {
        <div class="gv" style:height=height>
            <canvas node_ref=canvas aria-label="Knowledge graph" tabindex="0"></canvas>
            {move || match error.get() {
                e if !e.is_empty() => Some(view! { <div class="alert bad">{e}</div> }.into_any()),
                _ => screen.with(Option::is_none).then(|| loading().into_any()),
            }}
        </div>
    }
}

/// Adds the rows of a page that are not known yet.
fn merge(all: &mut Value, part: &Value) {
    for k in ["nodes", "relations"] {
        if !all[k].is_array() {
            all[k] = json!([]);
        }
        let Some(list) = all[k].as_array_mut() else {
            continue;
        };
        let known: HashSet<String> = list.iter().map(|x| s(x, "id")).collect();
        list.extend(
            part[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| !known.contains(&s(x, "id")))
                .cloned(),
        );
    }
}

/// The relations without one of their nodes cannot be drawn.
fn tidy(all: &mut Value) {
    let ids: HashSet<String> = all["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| s(n, "id"))
        .collect();
    if let Some(l) = all["relations"].as_array_mut() {
        l.retain(|r| ids.contains(&s(r, "from")) && ids.contains(&s(r, "to")));
    }
}

/// Drawing with its filters, its search and the details of the chosen node.
#[component]
pub fn GraphPane(
    store: StoredValue<String>,
    /// `(id, name)` of the loaders.
    loaders: Vec<(String, String)>,
    source: RwSignal<String>,
) -> impl IntoView {
    let t = toasts();
    let url = move |p: &str| format!("/document-store/graph/{}/{p}", store.get_value());
    let content = RwSignal::new(json!({}));
    let (total, next) = (RwSignal::new(0i64), RwSignal::new(None::<String>));
    let (busy, error) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let types = RwSignal::new(HashSet::<&'static str>::new());
    let relations = RwSignal::new(HashSet::<&'static str>::new());
    let confidence = RwSignal::new("0".to_string());
    let (focus, fit) = (RwSignal::new((String::new(), 0u32)), RwSignal::new(0u32));
    let chosen = RwSignal::new(String::new());
    let turn = StoredValue::new(0u32);
    let list = |x: &HashSet<&'static str>| x.iter().copied().collect::<Vec<_>>().join(",");
    let filters = Memo::new(move |_| {
        format!(
            "types={}&relations={}&minConfidence={}&sourceId={}",
            types.with(list),
            relations.with(list),
            confidence.get(),
            api::enc(&source.get())
        )
    });
    let load = move |cursor: Option<String>| {
        turn.update_value(|t| *t += 1);
        let now = turn.get_value();
        let path = format!(
            "subgraph?limit={PAGE}&cursor={}&{}",
            cursor.clone().unwrap_or_default(),
            filters.get_untracked()
        );
        busy.set(true);
        api::spawn(async move {
            let r = api::get(&url(&path)).await;
            if turn.try_get_value() != Some(now) {
                return;
            }
            busy.set(false);
            match r {
                Ok(v) => {
                    error.set(None);
                    total.set(v["total"].as_i64().unwrap_or(0));
                    next.set(v["nextCursor"].as_str().map(String::from));
                    content.update(|c| {
                        if cursor.is_none() {
                            *c = json!({});
                        }
                        merge(c, &v);
                        tidy(c);
                    });
                    if cursor.is_none() {
                        fit.update(|f| *f += 1);
                    }
                }
                Err(e) => error.set(Some(e.message)),
            }
        });
    };
    Effect::new(move |_| {
        filters.track();
        load(None);
    });
    // Neighbours of a node, with the filters of the view.
    let expand = move |id: String, center: bool| {
        api::spawn(async move {
            let path = url(&format!("subgraph?around={}&limit=200", api::enc(&id)));
            match api::get(&path).await {
                Ok(mut v) => {
                    let min = confidence.try_get_untracked().unwrap_or_default();
                    let min: f64 = min.parse().unwrap_or(0.0);
                    let keep = |x: &Value, set: &HashSet<&'static str>| {
                        (set.is_empty() || set.contains(s(x, "kind").as_str()))
                            && x["confidence"].as_f64().unwrap_or(1.0) >= min
                    };
                    let (Some(a), Some(b)) =
                        (types.try_get_untracked(), relations.try_get_untracked())
                    else {
                        return;
                    };
                    if let Some(l) = v["nodes"].as_array_mut() {
                        l.retain(|n| s(n, "id") == id || keep(n, &a));
                    }
                    if let Some(l) = v["relations"].as_array_mut() {
                        l.retain(|r| keep(r, &b));
                    }
                    content.update(|c| {
                        merge(c, &v);
                        tidy(c);
                    });
                    if center {
                        focus.update(|f| *f = (id, f.1 + 1));
                    }
                }
                Err(e) => t.error(e),
            }
        });
    };
    let go = move |id: String| {
        chosen.set(id.clone());
        expand(id, true);
    };
    let on_event = move |(what, id): (String, String)| match what.as_str() {
        "expand" => expand(id, false),
        _ => chosen.set(id),
    };
    let toggle = |set: RwSignal<HashSet<&'static str>>, k: &'static str| {
        set.update(|s| {
            if !s.remove(k) {
                s.insert(k);
            }
        });
    };
    let check = move |set: RwSignal<HashSet<&'static str>>,
                      k: &'static str,
                      dot: Option<&'static str>| {
        view! {
            <label class="chk small"><input type="checkbox" prop:checked=move || set.with(|s| s.is_empty() || s.contains(k)) on:change=move |_| {
                // Nothing chosen means everything.
                if set.with_untracked(HashSet::is_empty) {
                    let all: Vec<&'static str> = if dot.is_some() { KINDS.iter().map(|k| k.0).collect() } else { RELATIONS.to_vec() };
                    set.set(all.into_iter().filter(|x| *x != k).collect());
                } else {
                    toggle(set, k);
                }
            }/>{dot.map(|c| view! { <i class="dot" style:background=c></i> })}<span>{k}</span></label>
        }
    };
    let mut sources = vec![Opt::new("", "All sources")];
    sources.extend(loaders.into_iter().map(|(id, name)| Opt::new(id, name)));
    let size = Memo::new(move |_| content.with(|c| c["nodes"].as_array().map_or(0, Vec::len)));
    view! {
        <div class="gp">
            <div class="col">
                <Find store=store on_pick=go/>
                <Field label="Source"><Select label="Source" value=source options=Signal::stored(sources) on_change=move |v| source.set(v)/></Field>
                <div class="col" style="gap:5px"><b class="small">"Node types"</b>{KINDS.iter().map(|(k, c)| check(types, k, Some(c))).collect_view()}</div>
                <details><summary class="small">"Relation types"</summary><div class="col" style="gap:5px;margin-top:6px">{RELATIONS.iter().map(|k| check(relations, k, None)).collect_view()}</div></details>
                <label class="field"><span class="lbl small">{move || format!("Min confidence: {}", confidence.get())}</span><input type="range" min="0" max="1" step="0.05" prop:value=move || confidence.get() on:change=move |e| confidence.set(event_target_value(&e))/></label>
            </div>
            <div class="col">
                <div class="row wrap small">
                    <span class="muted grow">{move || if busy.get() { "Loading...".into() } else { format!("{} of {} nodes", size.get(), total.get().max(size.get() as i64)) }}</span>
                    <button class="btn outline sm" on:click=move |_| fit.update(|f| *f += 1)>{icon("fit")}"Fit"</button>
                    {move || next.get().map(|n| view! { <button class="btn outline sm" disabled=move || busy.get() on:click=move |_| load(Some(n.clone()))>"Load more"</button> })}
                </div>
                {move || error.get().map(|e| view! { <div class="alert bad row"><span class="grow">{e}</span><button class="btn outline sm" on:click=move |_| load(None)>"Retry"</button></div> })}
                {move || (size.get() > STATIC_ABOVE).then(|| view! { <div class="alert">"More than 5 000 nodes: their places are fixed, and only the relations of the chosen node are drawn. Use the filters to see less."</div> })}
                {move || (size.get() == 0 && !busy.get() && error.with(Option::is_none)).then(|| view! { <Empty icon_name="share" text="No node to show. Build the graph in Upsert Config, or change the filters."/> })}
                <Drawing content=content focus=focus fit=fit on_event=on_event/>
                <span class="small muted">"Click a node to see its details, double-click to show its neighbours. Wheel: zoom. Drag the background: move."</span>
            </div>
            {move || Some(chosen.get()).filter(|c| !c.is_empty()).map(|id| view! { <div class="gd"><Details store=store id=id on_pick=go/></div> })}
        </div>
    }
}

/// Search of a node by its name.
#[component]
fn Find(store: StoredValue<String>, #[prop(into)] on_pick: Callback<String>) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let found = RwSignal::new(Vec::<Value>::new());
    let turn = StoredValue::new(0u32);
    let search = move |q: String| {
        query.set(q.clone());
        turn.update_value(|t| *t += 1);
        let now = turn.get_value();
        if q.trim().is_empty() {
            return found.set(vec![]);
        }
        api::spawn(async move {
            // Waits for the end of the typing.
            dom::sleep(250).await;
            if turn.try_get_value() != Some(now) {
                return;
            }
            let path = format!(
                "/document-store/graph/{}/search?q={}",
                store.get_value(),
                api::enc(&q)
            );
            let r = api::get(&path).await;
            if turn.try_get_value() == Some(now)
                && let Ok(Value::Array(l)) = r
            {
                found.set(l);
            }
        });
    };
    view! {
        <div class="combo">
            <input class="input" type="search" aria-label="Search a node" placeholder="Search a node" prop:value=move || query.get() on:input=move |e| search(event_target_value(&e))/>
            {move || (!found.with(Vec::is_empty)).then(|| view! { <div class="menu">{found.get().into_iter().map(|h| {
                let id = s(&h, "id");
                let kind = Some(s(&h, "type")).filter(|t| !t.is_empty()).unwrap_or_else(|| s(&h, "kind"));
                view! { <button type="button" class="opt" on:click=move |_| { found.set(vec![]); on_pick.run(id.clone()); }>{s(&h, "name")}<span class="small muted">{kind}</span></button> }
            }).collect_view()}</div> })}
        </div>
    }
}

#[component]
fn Details(
    store: StoredValue<String>,
    id: String,
    #[prop(into)] on_pick: Callback<String>,
) -> impl IntoView {
    let path = format!(
        "/document-store/graph/{}/node/{}",
        store.get_value(),
        api::enc(&id)
    );
    let l = Loader::new(move || path.clone());
    let all = RwSignal::new(false);
    let body = move || {
        let d = l.data.get().unwrap_or_default();
        let n = d["node"].clone();
        let kind = s(&n, "kind");
        let props: Vec<(String, String)> = n["props"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                let v = v
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| v.to_string());
                (k.clone(), v)
            })
            .collect();
        let from = n["provenance"].as_array().cloned().unwrap_or_default();
        let seen = from.len();
        let mut links = d["relations"].as_array().cloned().unwrap_or_default();
        let count = links.len();
        if !all.get() {
            links.truncate(40);
        }
        let me = s(&n, "id");
        let aliases = n["aliases"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let percent = n["confidence"].as_f64().unwrap_or(0.0) * 100.0;
        view! {
            <div class="row"><i class="dot" style:background=color(&kind)></i><span class="chip">{kind}</span><span class="grow"></span><span class="small muted">{format!("Confidence {percent:.0} %")}</span></div>
            <h3 style="overflow-wrap:anywhere">{s(&n, "name")}</h3>
            {Some(s(&n, "description")).filter(|d| !d.is_empty()).map(|d| view! { <p class="pre">{d}</p> })}
            {(!aliases.is_empty()).then(|| view! { <p class="small">"Also: "{aliases}</p> })}
            {(!props.is_empty()).then(|| view! { <div class="kv small">{props.into_iter().map(|(k, v)| view! { <span class="muted">{k}</span><span class="pre" style="max-height:160px;overflow:auto">{v}</span> }).collect_view()}</div> })}
            <b class="small">{format!("Sources ({seen})")}</b>
            <div class="col" style="gap:4px;max-height:170px;overflow:auto">{from.into_iter().enumerate().map(|(i, p)| {
                let (loader, chunk) = (s(&p, "sourceId"), s(&p, "chunkId"));
                let version = p["documentVersion"].as_i64().unwrap_or(0);
                let href = if chunk.is_empty() { format!("/document-stores/chunks/{}/{loader}", store.get_value()) } else { format!("/document-stores/chunks/{}/{loader}?chunk={}", store.get_value(), api::enc(&chunk)) };
                view! { <a class="small" href=href>{format!("Open source {} (version {version})", i + 1)}</a> }
            }).collect_view()}</div>
            <b class="small">{format!("Relations ({count})")}</b>
            <div class="col" style="gap:2px">{links.into_iter().map(|r| {
                let out = s(&r, "from") == me;
                let (other, name) = if out { (s(&r, "to"), s(&r, "toName")) } else { (s(&r, "from"), s(&r, "fromName")) };
                let title = name.clone();
                let label = Some(s(&r, "label")).filter(|l| !l.is_empty()).unwrap_or_else(|| s(&r, "kind"));
                view! { <button type="button" class="btn text sm" style="justify-content:flex-start;max-width:100%" on:click=move |_| on_pick.run(other.clone())><span class="muted">{if out { format!("{label} →") } else { format!("← {label}") }}</span><span class="ellipsis" title=title>{name}</span></button> }
            }).collect_view()}</div>
            {(count > 40 && !all.get()).then(|| view! { <button class="btn outline sm" on:click=move |_| all.set(true)>"Show all"</button> })}
        }.into_any()
    };
    view! { <div class="chunk">{move || l.state().unwrap_or_else(body)}</div> }
}

/// Numbers of the graph, of one loader or of the store.
#[component]
pub fn Numbers(store: StoredValue<String>, source: String) -> impl IntoView {
    let path = format!(
        "/document-store/graph/{}/stats?sourceId={}",
        store.get_value(),
        api::enc(&source)
    );
    let l = Loader::new(move || path.clone());
    let table = |title: &'static str, v: &Value| {
        let rows: Vec<(String, i64)> = v
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, n)| (k.clone(), n.as_i64().unwrap_or(0)))
            .collect();
        view! { <div class="tw"><table><thead><tr><th>{title}</th><th>"Number"</th></tr></thead><tbody>{rows.into_iter().map(|(k, n)| view! { <tr><td>{k}</td><td>{n}</td></tr> }).collect_view()}</tbody></table></div> }
    };
    move || {
        l.state().unwrap_or_else(|| {
            let v = l.data.get().unwrap_or_default();
            let degree = v["averageDegree"].as_f64().unwrap_or(0.0);
            view! {
                <p>{format!("{} nodes · {} relations · average degree {degree:.1} · {} connected parts", v["nodes"], v["relations"], v["components"])}</p>
                <div class="split">{table("Node type", &v["nodesByType"])}{table("Relation type", &v["relationsByType"])}</div>
            }
            .into_any()
        })
    }
}

/// Two positions: list, graph.
#[component]
pub fn Toggle(graph: RwSignal<bool>) -> impl IntoView {
    view! { <label class="row small"><span>"List"</span><Switch checked=graph on_change=move |v| graph.set(v) label="Show the graph"/><span>"Graph"</span></label> }
}
