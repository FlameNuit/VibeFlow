//! Drawing surface of the graph: nodes, edges, gestures, controls.

use super::graph::{Editor, Linking, Moving, View, anchor_ratio, curve, descriptor};
use crate::dom;
use crate::ui::{icon, node_badge, node_icon, toasts};
use leptos::ev::{MouseEvent, PointerEvent, WheelEvent};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::collections::HashSet;
use vibeflow_flow_model::agentflow::{ITERATION_NODE, STICKY_NOTE_NODE, node_color};
use vibeflow_flow_model::{FlowData, FlowNode, NodeData};
use wasm_bindgen::JsCast;

/// Gesture in progress.
#[derive(Debug, Clone, PartialEq)]
enum Gesture {
    None,
    Pan {
        x: f64,
        y: f64,
        view: View,
    },
    Box {
        x: f64,
        y: f64,
    },
    Move {
        x: f64,
        y: f64,
    },
    Link,
    Resize {
        id: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
}

#[derive(Clone, Copy)]
pub struct Surface {
    pub ed: Editor,
    pub pane: NodeRef<leptos::html::Div>,
    gesture: RwSignal<Gesture>,
    catalog: StoredValue<Vec<Value>>,
}

impl Surface {
    pub fn new(ed: Editor, catalog: StoredValue<Vec<Value>>) -> Self {
        Self {
            ed,
            pane: NodeRef::new(),
            gesture: RwSignal::new(Gesture::None),
            catalog,
        }
    }
    /// Position of a pointer in the pane.
    fn local(self, x: i32, y: i32) -> (f64, f64) {
        let r = self
            .pane
            .get_untracked()
            .map(|p| p.get_bounding_client_rect());
        (
            f64::from(x) - r.as_ref().map(|r| r.left()).unwrap_or(0.0),
            f64::from(y) - r.map(|r| r.top()).unwrap_or(0.0),
        )
    }
    fn size(self) -> (f64, f64) {
        self.pane
            .get_untracked()
            .map(|p| (f64::from(p.client_width()), f64::from(p.client_height())))
            .unwrap_or((800.0, 600.0))
    }
    pub fn fit(self) {
        let (w, h) = self.size();
        self.ed.fit(w, h);
    }
    fn zoom(self, factor: f64) {
        let (w, h) = self.size();
        self.ed
            .view
            .update(|v| *v = v.zoom_at(w / 2.0, h / 2.0, v.zoom * factor));
    }
    /// Adds a catalogue node under a pointer, or in the middle of the view.
    pub fn add(self, name: &str, at: Option<(i32, i32)>) {
        let (w, h) = self.size();
        let (x, y) = match at {
            Some((x, y)) => self.local(x, y),
            None => (w / 2.0, h / 2.0),
        };
        if x < 0.0 || y < 0.0 || x > w || y > h {
            return;
        }
        let (x, y) = self.ed.view.get_untracked().to_world(x, y);
        if let Some(c) = self
            .catalog
            .with_value(|c| c.iter().find(|n| n["name"] == name).cloned())
        {
            self.ed.add(&c, x, y);
        }
    }
}

/// Element with the attribute `attr` under a pointer.
fn under(x: i32, y: i32, attr: &str) -> Option<String> {
    dom::document()
        .element_from_point(x as f32, y as f32)?
        .closest(&format!("[{attr}]"))
        .ok()??
        .get_attribute(attr)
}

#[component]
pub fn Pane(s: Surface, children: Children) -> impl IntoView {
    let ed = s.ed;
    let (pane, gesture) = (s.pane, s.gesture);
    let down = move |e: PointerEvent| {
        if e.button() > 1 {
            return;
        }
        let (x, y) = s.local(e.client_x(), e.client_y());
        if let Some(el) = dom::document().active_element() {
            let _ = el.unchecked_into::<web_sys::HtmlElement>().blur();
        }
        ed.edge.set(None);
        if e.shift_key() && !ed.readonly {
            gesture.set(Gesture::Box { x, y });
        } else {
            ed.selected.set(HashSet::new());
            gesture.set(Gesture::Pan {
                x,
                y,
                view: ed.view.get_untracked(),
            });
        }
    };
    dom::on_window("pointermove", move |e| {
        let e: &PointerEvent = e.unchecked_ref();
        let g = gesture.get_untracked();
        if g == Gesture::None {
            return;
        }
        let (px, py) = s.local(e.client_x(), e.client_y());
        let zoom = ed.view.get_untracked().zoom;
        match g {
            Gesture::Pan { x, y, view } => ed.view.set(View {
                x: view.x + px - x,
                y: view.y + py - y,
                zoom: view.zoom,
            }),
            Gesture::Box { x, y } => {
                ed.boxed
                    .set(Some((x.min(px), y.min(py), (px - x).abs(), (py - y).abs())))
            }
            Gesture::Move { x, y } => {
                let (dx, dy) = ((px - x) / zoom, (py - y) / zoom);
                // A small movement is a click.
                if ed.moving.with_untracked(|m| !m.ids.is_empty()) || (px - x).hypot(py - y) > 3.0 {
                    ed.moving.set(Moving {
                        ids: ed.selected.get_untracked(),
                        dx,
                        dy,
                    });
                }
            }
            Gesture::Link => {
                let to = ed.view.get_untracked().to_world(px, py);
                ed.linking.update(|l| {
                    if let Some(l) = l {
                        l.to = to
                    }
                });
            }
            Gesture::Resize { id, x, y, w, h } => {
                let size = (
                    (w + (px - x) / zoom).max(200.0),
                    (h + (py - y) / zoom).max(140.0),
                );
                ed.sizes.update(|z| {
                    z.insert(id, size);
                });
            }
            Gesture::None => {}
        }
    });
    let finish = move |e: web_sys::Event| {
        let e: &PointerEvent = e.unchecked_ref();
        let g = gesture.get_untracked();
        gesture.set(Gesture::None);
        match g {
            Gesture::Move { .. } => ed.drop_moving(),
            Gesture::Link => {
                if let Some(l) = ed.linking.get_untracked()
                    && e.type_() == "pointerup"
                    && let Some(target) = under(e.client_x(), e.client_y(), "data-node")
                {
                    ed.connect(&l.source, &l.handle, &target);
                }
                ed.linking.set(None);
            }
            Gesture::Box { .. } => {
                if let Some((x, y, w, h)) = ed.boxed.get_untracked() {
                    let v = ed.view.get_untracked();
                    let ((x0, y0), (x1, y1)) = (v.to_world(x, y), v.to_world(x + w, y + h));
                    let ids: Vec<String> = ed
                        .flow
                        .with_untracked(|f| f.nodes.iter().map(|n| n.id.clone()).collect());
                    let inside = ids
                        .into_iter()
                        .filter(|i| {
                            untrack(|| ed.rect(i)).is_some_and(|(nx, ny, nw, nh)| {
                                nx < x1 && ny < y1 && nx + nw > x0 && ny + nh > y0
                            })
                        })
                        .collect();
                    ed.selected.set(inside);
                }
                ed.boxed.set(None);
            }
            Gesture::Resize { id, .. } => {
                if let Some((w, h)) = ed.sizes.with_untracked(|z| z.get(&id).copied()) {
                    ed.change(|f| {
                        if let Some(n) = f.node_mut(&id) {
                            (n.width, n.height, n.style) =
                                (Some(w), Some(h), Some(json!({"width": w, "height": h})));
                        }
                    });
                }
            }
            Gesture::Pan { .. } | Gesture::None => {}
        }
    };
    dom::on_window("pointerup", finish);
    dom::on_window("pointercancel", finish);
    let wheel = move |e: WheelEvent| {
        // Panels above the graph keep their own scrolling.
        if e.target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|t| t.closest(".pop").ok().flatten().is_some())
        {
            return;
        }
        e.prevent_default();
        let (x, y) = s.local(e.client_x(), e.client_y());
        let unit = if e.delta_mode() == 1 { 25.0 } else { 1.0 };
        let factor = (-e.delta_y() * unit * 0.0015).clamp(-0.4, 0.4).exp();
        ed.view.update(|v| *v = v.zoom_at(x, y, v.zoom * factor));
    };
    let ids = Memo::new(move |_| {
        ed.flow
            .with(|f| f.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>())
    });
    let edges = Memo::new(move |_| {
        ed.flow
            .with(|f| f.edges.iter().map(|e| e.id.clone()).collect::<Vec<_>>())
    });
    let world = move || {
        ed.view
            .with(|v| format!("transform:translate({}px,{}px) scale({})", v.x, v.y, v.zoom))
    };
    view! {
        <div class="pane" node_ref=pane tabindex="-1"
            class:panning=move || matches!(gesture.get(), Gesture::Pan { .. }) class:linking=move || gesture.get() == Gesture::Link
            on:pointerdown=down on:wheel=wheel>
            <svg class="dots"><defs>
                <pattern id="dots" patternUnits="userSpaceOnUse" x=move || ed.view.get().x y=move || ed.view.get().y width=move || 20.0 * ed.view.get().zoom height=move || 20.0 * ed.view.get().zoom>
                    <circle cx="1" cy="1" r="1" fill="var(--dot)"></circle>
                </pattern></defs><rect width="100%" height="100%" fill="url(#dots)"></rect></svg>
            <div class="world" style=world>
                <svg class="edges">
                    <For each=move || edges.get() key=|e| e.clone() children=move |id| view! { <EdgeLine id=id ed=ed/> }/>
                    {move || ed.linking.get().map(|l| view! { <path d=curve(l.from, l.to).0 fill="none" stroke=l.color stroke-width="2.5" stroke-dasharray="6 4"></path> })}
                </svg>
                <For each=move || ids.get() key=|i| i.clone() children=move |id| view! { <NodeBox id=id s=s/> }/>
                <For each=move || edges.get() key=|e| e.clone() children=move |id| view! { <EdgeLabel id=id ed=ed/> }/>
            </div>
            {move || ed.boxed.get().map(|(x, y, w, h)| view! { <div class="selbox" style=format!("left:{x}px;top:{y}px;width:{w}px;height:{h}px")></div> })}
            <Controls s=s/>
            <MiniMap s=s/>
            // Pointer events of the panels never reach the graph.
            <div on:pointerdown=|e| e.stop_propagation()>{children()}</div>
        </div>
    }
}

// ------------------------------------------------------------------ edges

fn edge_geometry(ed: Editor, id: &str) -> Option<((f64, f64), (f64, f64))> {
    let e = ed
        .flow
        .with(|f| f.edges.iter().find(|e| e.id == id).cloned())?;
    ed.ends(&e)
}

#[component]
fn EdgeLine(id: String, ed: Editor) -> impl IntoView {
    let key = StoredValue::new(id.clone());
    let ends = Memo::new(move |_| key.with_value(|k| edge_geometry(ed, k)));
    let colors = Memo::new(move |_| {
        ed.flow.with(|f| {
            let e = key.with_value(|k| f.edges.iter().find(|e| &e.id == k))?;
            let color = |n: &str| {
                f.node(n).map(|n| {
                    n.data
                        .color
                        .clone()
                        .unwrap_or_else(|| node_color(&n.data.name).into())
                })
            };
            Some((color(&e.source)?, color(&e.target)?))
        })
    });
    // Identifiers of edges contain characters that a URL reference does not accept.
    let gradient = format!(
        "g{}",
        id.bytes()
            .fold(5381u64, |h, b| h.wrapping_mul(33) ^ u64::from(b))
    );
    let stroke = format!("url(#{gradient})");
    let path = move || ends.get().map(|(a, b)| curve(a, b).0).unwrap_or_default();
    let pos = move |i: usize| {
        ends.get()
            .map(|(a, b)| [a.0, a.1, b.0, b.1][i])
            .unwrap_or(0.0)
    };
    let color = move |first: bool| {
        colors
            .get()
            .map(|c| if first { c.0 } else { c.1 })
            .unwrap_or_default()
    };
    view! {
        <g class="edge" class:sel=move || ed.edge.with(|e| key.with_value(|k| e.as_ref() == Some(k)))>
            // A horizontal line has an empty box: the gradient uses the coordinates of the graph.
            <linearGradient id=gradient gradientUnits="userSpaceOnUse" x1=move || pos(0) y1=move || pos(1) x2=move || pos(2) y2=move || pos(3)>
                <stop offset="0" stop-color=move || color(true)></stop><stop offset="1" stop-color=move || color(false)></stop>
            </linearGradient>
            <path class="line" d=path stroke=stroke></path>
            <path class="hit" d=path on:pointerdown=move |e| { e.stop_propagation(); ed.selected.set(HashSet::new()); ed.edge.set(Some(key.get_value())); }></path>
        </g>
    }
}

#[component]
fn EdgeLabel(id: String, ed: Editor) -> impl IntoView {
    let key = StoredValue::new(id);
    let place = move || {
        key.with_value(|k| edge_geometry(ed, k))
            .map(|(a, b)| curve(a, b).1)
            .map(|(x, y)| format!("left:{x}px;top:{y}px"))
            .unwrap_or_default()
    };
    let label = Memo::new(move |_| {
        ed.flow.with(|f| {
            let e = key.with_value(|k| f.edges.iter().find(|e| &e.id == k))?;
            let d = e.data.as_ref()?;
            let text = d["edgeLabel"]
                .as_str()
                .map(str::to_string)
                .or_else(|| d["edgeLabel"].as_i64().map(|n| n.to_string()))?;
            (!text.is_empty()).then(|| {
                (
                    text,
                    f.node(&e.source)
                        .and_then(|n| n.data.color.clone())
                        .unwrap_or_else(|| "#888".into()),
                )
            })
        })
    });
    let remove = move |e: PointerEvent| {
        e.stop_propagation();
        ed.edge.set(None);
        ed.change(|f| f.edges.retain(|x| key.with_value(|k| &x.id != k)));
    };
    view! {
        <div class="elab" style=place class:sel=move || ed.edge.with(|e| key.with_value(|k| e.as_ref() == Some(k)))>
            {move || label.get().map(|(t, c)| view! { <span style=format!("background:{c}")>{t}</span> })}
            {(!ed.readonly).then(|| view! { <button aria-label="Delete connection" on:pointerdown=remove>{icon("x")}</button> })}
        </div>
    }
}

// ------------------------------------------------------------------ nodes

/// Model and tools shown on a node.
fn summary(d: &NodeData) -> Vec<(String, String)> {
    let mut out = vec![];
    for k in [
        "llmModel",
        "agentModel",
        "conditionAgentModel",
        "humanInputModel",
    ] {
        let m = d.inputs.get(k).and_then(Value::as_str).unwrap_or("");
        if !m.is_empty() {
            let name = d
                .inputs
                .get(&format!("{k}Config"))
                .and_then(|c| c["modelName"].as_str().or(c["model"].as_str()))
                .filter(|n| !n.is_empty())
                .unwrap_or(m);
            out.push((m.to_string(), name.to_string()));
        }
    }
    for t in d
        .inputs
        .get("agentTools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(n) = t["agentSelectedTool"].as_str().filter(|n| !n.is_empty()) {
            out.push((
                n.to_string(),
                if n.starts_with("customTool:") {
                    "custom tool".into()
                } else {
                    n.to_string()
                },
            ));
        }
    }
    for t in d
        .inputs
        .get("agentMcpServers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(n) = t["agentSelectedMcpServer"]
            .as_str()
            .filter(|n| !n.is_empty())
        {
            out.push((n.to_string(), n.to_string()));
        }
    }
    if let Some(n) = d
        .inputs
        .get("toolAgentflowSelectedTool")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
    {
        out.push((
            n.to_string(),
            if n.starts_with("customTool:") {
                "custom tool".into()
            } else {
                n.to_string()
            },
        ));
    }
    out
}

#[component]
fn NodeBox(id: String, s: Surface) -> AnyView {
    let ed = s.ed;
    let key = StoredValue::new(id);
    let node = Memo::new(move |_| ed.flow.with(|f| key.with_value(|k| f.node(k).cloned())));
    let Some(first) = node.get_untracked() else {
        return ().into_any();
    };
    let name = StoredValue::new(first.data.name.clone());
    let is_iter = first.data.name == ITERATION_NODE;
    let is_note = first.data.name == STICKY_NOTE_NODE;
    let color = first
        .data
        .color
        .clone()
        .unwrap_or_else(|| node_color(&first.data.name).into());
    let el = NodeRef::<leptos::html::Div>::new();
    // The measured size places the ends of the edges.
    Effect::new(move |_| {
        node.track();
        if let Some(e) = el.get() {
            leptos::prelude::request_animation_frame(move || {
                let size = (f64::from(e.offset_width()), f64::from(e.offset_height()));
                if size.0 > 0.0
                    && key.try_with_value(|k| ed.sizes.with_untracked(|z| z.get(k) != Some(&size)))
                        == Some(true)
                {
                    ed.sizes.update(|z| {
                        z.insert(key.get_value(), size);
                    });
                }
            });
        }
    });
    on_cleanup(move || {
        if let Some(k) = key.try_get_value() {
            ed.sizes.try_update(|z| z.remove(&k));
        }
    });
    let place = move || {
        let Some((x, y, w, h)) = key.with_value(|k| ed.rect(k)) else {
            return String::new();
        };
        let size = if is_iter {
            format!("width:{w}px;height:{h}px;")
        } else {
            String::new()
        };
        format!("--nc:{color};border-color:{color};transform:translate({x}px,{y}px);{size}")
    };
    let down = move |e: PointerEvent| {
        if e.button() != 0 {
            return;
        }
        e.stop_propagation();
        if dom::is_editable(&e) {
            return;
        }
        if let Some(a) = dom::document().active_element() {
            let _ = a.unchecked_into::<web_sys::HtmlElement>().blur();
        }
        ed.edge.set(None);
        let id = key.get_value();
        ed.selected.update(|l| {
            if e.ctrl_key() || e.meta_key() || e.shift_key() {
                if !l.remove(&id) {
                    l.insert(id);
                }
            } else if !l.contains(&id) {
                *l = HashSet::from([id]);
            }
        });
        if !ed.readonly {
            let (x, y) = s.local(e.client_x(), e.client_y());
            s.gesture.set(Gesture::Move { x, y });
        }
    };
    let link = move |handle: String, index: usize, count: usize, e: PointerEvent| {
        e.stop_propagation();
        if ed.readonly || e.button() != 0 {
            return;
        }
        let Some((x, y, w, h)) = untrack(|| key.with_value(|k| ed.rect(k))) else {
            return;
        };
        let from = (x + w, y + h * anchor_ratio(index, count));
        let color = node
            .get_untracked()
            .and_then(|n| n.data.color)
            .unwrap_or_default();
        ed.linking.set(Some(Linking {
            source: key.get_value(),
            handle,
            color,
            from,
            to: from,
        }));
        s.gesture.set(Gesture::Link);
    };
    let outputs = Memo::new(move |_| {
        node.with(|n| {
            n.as_ref()
                .map(|n| {
                    n.data
                        .output_anchors
                        .iter()
                        .map(|a| {
                            (
                                a["id"].as_str().unwrap_or("").to_string(),
                                a["description"]
                                    .as_str()
                                    .or(a["label"].as_str())
                                    .unwrap_or("")
                                    .to_string(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let status = Memo::new(move |_| ed.status.with(|s| key.with_value(|k| s.get(k).cloned())));
    let outdated = Memo::new(move |_| {
        node.with(|n| {
            n.as_ref()
                .is_some_and(|n| is_outdated(n, &s.catalog.get_value()))
        })
    });
    let duplicate = move |_: MouseEvent| {
        ed.selected.set(HashSet::from([key.get_value()]));
        if let Some(v) = ed.copied() {
            ed.paste(&v);
        }
    };
    let starts = first.data.name == "startAgentflow";
    let content = if is_note {
        let before = StoredValue::new(None);
        view! {
            <textarea aria-label="Note" readonly=ed.readonly prop:value=move || node.with(|n| n.as_ref().map(|n| n.input_str("note")).unwrap_or_default())
                on:focus=move |_| before.set_value(Some(ed.flow.get_untracked()))
                on:input=move |e| { let v = event_target_value(&e); ed.flow.update(|f| key.with_value(|k| if let Some(n) = f.node_mut(k) { n.data.inputs.insert("note".into(), json!(v)); })); }
                on:blur=move |_| if let Some(b) = before.try_update_value(Option::take).flatten() { if ed.flow.with_untracked(|f| *f != b) { ed.remember(b); } }></textarea>
        }
        .into_any()
    } else {
        view! {
            <div class="body">{node_badge(&name.get_value(), is_iter)}
                <div class="grow"><div class="name ellipsis">{move || node.with(|n| n.as_ref().map(|n| n.data.label.clone()).unwrap_or_default())}</div>
                    <div class="extra">{move || node.with(|n| n.as_ref().map(|n| summary(&n.data)).unwrap_or_default()).into_iter().map(|(k, t)| { let tip = t.clone(); view! { <span class="chip" title=tip>{icon(node_icon(&k))}" "{t}</span> } }).collect_view()}</div>
                </div>
            </div>
        }
        .into_any()
    };
    view! {
        <div node_ref=el class="node" data-node=key.get_value() style=place
            class:iter=is_iter class:note=is_note
            class:sel=move || ed.selected.with(|l| key.with_value(|k| l.contains(k)))
            class:error=move || status.with(|s| s.as_ref().is_some_and(|s| s.0 == "ERROR"))
            on:pointerdown=down
            on:dblclick=move |e| { e.stop_propagation(); if !is_note { ed.editing.set(Some(key.get_value())); } }>
            {content}
            {move || status.get().map(|(st, err)| match st.as_str() {
                "INPROGRESS" => view! { <span class="st" title="Running"><span class="spin sm"></span></span> }.into_any(),
                "FINISHED" => view! { <span class="st ok" title="Finished">{icon("check")}</span> }.into_any(),
                "ERROR" => view! { <span class="st bad" title=err>{icon("x")}</span> }.into_any(),
                _ => view! { <span class="st stop" title=st.clone()>{icon("stop")}</span> }.into_any(),
            })}
            {(!ed.readonly).then(|| view! {
                <div class="bar2" on:pointerdown=|e| e.stop_propagation()><div>
                    {(!is_note).then(|| view! { <button class="ib sm" title="Edit" aria-label="Edit" on:click=move |_| ed.editing.set(Some(key.get_value()))>{icon("edit")}</button> })}
                    {(!starts).then(|| view! { <button class="ib sm" title="Duplicate" aria-label="Duplicate" on:click=duplicate>{icon("copy")}</button> })}
                    <button class="ib sm danger" title="Delete" aria-label="Delete" on:click=move |_| ed.delete_nodes(&[key.get_value()])>{icon("trash")}</button>
                    {move || outdated.get().then(|| view! { <span class="ib sm" style="color:var(--warn)" title="A newer version of this node is available: use Sync Nodes">{icon("alert")}</span> })}
                </div></div>
            })}
            {(is_iter && !ed.readonly).then(|| view! { <span class="rz" on:pointerdown=move |e| {
                e.stop_propagation();
                let (x, y) = s.local(e.client_x(), e.client_y());
                if let Some((.., w, h)) = untrack(|| key.with_value(|k| ed.rect(k))) {
                    s.gesture.set(Gesture::Resize { id: key.get_value(), x, y, w, h });
                }
            }></span> })}
            {(!starts && !is_note).then(|| view! { <span class="hd in"></span> })}
            {move || { let l = outputs.get(); let n = l.len(); l.into_iter().enumerate().map(|(i, (h, title))| { let tip = title.clone(); view! {
                <span class="hd out" title=tip style=format!("top:{}%", anchor_ratio(i, n) * 100.0) on:pointerdown=move |e| link(h.clone(), i, n, e)>{(n > 1).then(|| view! { <i>{title}</i> })}</span>
            } }).collect_view() }}
        </div>
    }
    .into_any()
}

fn version(v: Option<&Value>) -> f64 {
    v.and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        .unwrap_or(1.0)
}

pub fn is_outdated(n: &FlowNode, catalog: &[Value]) -> bool {
    catalog
        .iter()
        .find(|c| c["name"] == n.data.name.as_str())
        .is_some_and(|c| version(Some(&c["version"])) > version(n.data.version.as_ref()))
}

/// A file keeps a copy of the fields of its nodes. Those of the current version come from the
/// catalogue: the files made by another program do not know the fields added by VibeFlow.
pub fn refresh_fields(flow: &mut FlowData, catalog: &[Value]) {
    for n in &mut flow.nodes {
        if let Some(c) = catalog.iter().find(|c| {
            c["name"] == n.data.name.as_str()
                && version(Some(&c["version"])) == version(n.data.version.as_ref())
        }) {
            n.data.input_params = descriptor(c).input_params;
        }
    }
}

/// Gives every outdated node the parameters of the catalogue; its values are kept.
pub fn sync_nodes(ed: Editor, catalog: &[Value]) {
    ed.change(|f| {
        for n in f.nodes.iter_mut().filter(|n| is_outdated(n, catalog)) {
            if let Some(c) = catalog.iter().find(|c| c["name"] == n.data.name.as_str()) {
                let d = descriptor(c);
                (n.data.version, n.data.input_params, n.data.description) =
                    (d.version, d.input_params, d.description);
            }
        }
    });
    toasts().ok("Nodes synchronized");
}

// ------------------------------------------------------------------ controls

#[component]
fn Controls(s: Surface) -> impl IntoView {
    let ed = s.ed;
    view! {
        <div class="ctl" role="toolbar" aria-label="View" on:pointerdown=|e| e.stop_propagation()>
            <button class="ib" title="Zoom in" aria-label="Zoom in" on:click=move |_| s.zoom(1.2)>{icon("plus")}</button>
            <button class="ib" style="width:50px" title="Zoom 100%" on:click=move |_| { let z = ed.view.get_untracked().zoom; s.zoom(1.0 / z); }>{move || format!("{:.0}%", ed.view.get().zoom * 100.0)}</button>
            <button class="ib" title="Zoom out" aria-label="Zoom out" on:click=move |_| s.zoom(1.0 / 1.2)>{icon("minus")}</button>
            <button class="ib" title="Fit view" aria-label="Fit view" on:click=move |_| s.fit()>{icon("fit")}</button>
            {(!ed.readonly).then(|| view! {
                <button class="ib" class:on=move || ed.snap.get() title="Snap to grid" aria-label="Snap to grid" aria-pressed=move || ed.snap.get().to_string() on:click=move |_| ed.snap.update(|v| *v = !*v)>{icon("magnet")}</button>
                <button class="ib" title="Undo (Ctrl+Z)" aria-label="Undo" disabled=move || ed.undo.with(Vec::is_empty) on:click=move |_| ed.step(true)>{icon("undo")}</button>
                <button class="ib" title="Redo (Ctrl+Y)" aria-label="Redo" disabled=move || ed.redo.with(Vec::is_empty) on:click=move |_| ed.step(false)>{icon("redo")}</button>
            })}
        </div>
    }
}

#[component]
fn MiniMap(s: Surface) -> impl IntoView {
    let ed = s.ed;
    let frame = Memo::new(move |_| {
        let (x0, y0, x1, y1) = ed.bounds()?;
        let v = ed.view.get();
        let (w, h) = s.size();
        let ((a, b), (c, d)) = (v.to_world(0.0, 0.0), v.to_world(w, h));
        let (x0, y0, x1, y1) = (x0.min(a), y0.min(b), x1.max(c), y1.max(d));
        Some(((x0, y0, x1 - x0, y1 - y0), (a, b, c - a, d - b)))
    });
    let go = move |e: PointerEvent| {
        e.stop_propagation();
        let Some(((x0, y0, w, h), _)) = frame.get_untracked() else {
            return;
        };
        let Some(r) = e.current_target().map(|t| {
            t.unchecked_into::<web_sys::Element>()
                .get_bounding_client_rect()
        }) else {
            return;
        };
        let k = (w / r.width()).max(h / r.height());
        let (x, y) = (
            x0 + w / 2.0 + (f64::from(e.client_x()) - r.left() - r.width() / 2.0) * k,
            y0 + h / 2.0 + (f64::from(e.client_y()) - r.top() - r.height() / 2.0) * k,
        );
        let (pw, ph) = s.size();
        ed.view
            .update(|v| (v.x, v.y) = (pw / 2.0 - x * v.zoom, ph / 2.0 - y * v.zoom));
    };
    view! {
        <svg class="mini" aria-hidden="true" viewBox=move || frame.get().map(|((x, y, w, h), _)| format!("{x} {y} {w} {h}")).unwrap_or_else(|| "0 0 1 1".into()) on:pointerdown=go>
            {move || ed.flow.with(|f| f.nodes.iter().map(|n| (n.id.clone(), n.data.color.clone().unwrap_or_else(|| "#999".into()), n.data.name == ITERATION_NODE)).collect::<Vec<_>>()).into_iter().filter_map(|(id, c, iter)| ed.rect(&id).map(|(x, y, w, h)| view! { <rect x=x y=y width=w height=h rx="8" fill=c fill-opacity=if iter { "0.25" } else { "0.9" }></rect> })).collect_view()}
            {move || frame.get().map(|(_, (x, y, w, h))| view! { <rect x=x y=y width=w height=h fill="#2196f3" fill-opacity="0.1" stroke="#2196f3" stroke-width=w / 90.0></rect> })}
        </svg>
    }
}
