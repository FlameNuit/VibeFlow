//! State and geometry of the graph editor.

use crate::ui::toasts;
use leptos::prelude::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use vibeflow_flow_model::agentflow::{
    ITERATION_NODE, START_NODE, can_drop, init_node, is_valid_connection, new_edge, output_anchors,
    remove_node,
};
use vibeflow_flow_model::{
    FlowData, FlowEdge, FlowNode, NodeData, Position, Viewport, unique_node_id, unique_node_label,
};

pub const MIN_ZOOM: f64 = 0.2;
pub const MAX_ZOOM: f64 = 2.0;
const GRID: f64 = 20.0;
const UNDO: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl View {
    /// Point of the graph under a point of the pane.
    pub fn to_world(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x) / self.zoom, (y - self.y) / self.zoom)
    }
    /// Zooms while the point `(x, y)` of the pane stays in place.
    pub fn zoom_at(self, x: f64, y: f64, zoom: f64) -> Self {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let (wx, wy) = self.to_world(x, y);
        Self {
            x: x - wx * zoom,
            y: y - wy * zoom,
            zoom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Moving {
    pub ids: HashSet<String>,
    pub dx: f64,
    pub dy: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Linking {
    pub source: String,
    pub handle: String,
    pub color: String,
    pub from: (f64, f64),
    pub to: (f64, f64),
}

pub type Sizes = HashMap<String, (f64, f64)>;

#[derive(Clone, Copy)]
pub struct Editor {
    pub flow: RwSignal<FlowData>,
    pub view: RwSignal<View>,
    pub sizes: RwSignal<Sizes>,
    pub selected: RwSignal<HashSet<String>>,
    pub edge: RwSignal<Option<String>>,
    pub moving: RwSignal<Moving>,
    pub linking: RwSignal<Option<Linking>>,
    /// Selection rectangle, in pane coordinates.
    pub boxed: RwSignal<Option<(f64, f64, f64, f64)>>,
    /// Node whose parameters are open.
    pub editing: RwSignal<Option<String>>,
    pub dirty: RwSignal<bool>,
    pub snap: RwSignal<bool>,
    /// State of the nodes during a test: `(status, error)`.
    pub status: RwSignal<HashMap<String, (String, String)>>,
    pub undo: RwSignal<Vec<FlowData>>,
    pub redo: RwSignal<Vec<FlowData>>,
    pub readonly: bool,
}

/// Declared size of a container, before it is measured.
pub fn declared_size(n: &FlowNode) -> Option<(f64, f64)> {
    let side = |k: &str, own: Option<f64>| own.or_else(|| n.style.as_ref()?[k].as_f64());
    Some((side("width", n.width)?, side("height", n.height)?))
}

fn size_of(n: &FlowNode, sizes: &Sizes) -> (f64, f64) {
    sizes
        .get(&n.id)
        .copied()
        .or_else(|| declared_size(n))
        .unwrap_or((
            if n.data.name == ITERATION_NODE {
                300.0
            } else {
                180.0
            },
            if n.data.name == ITERATION_NODE {
                250.0
            } else {
                58.0
            },
        ))
}

/// Absolute position and size of a node; children stay inside of their container.
pub fn rect(flow: &FlowData, sizes: &Sizes, moving: &Moving, n: &FlowNode) -> (f64, f64, f64, f64) {
    let (w, h) = size_of(n, sizes);
    let shift = |id: &str, p: Position| {
        if moving.ids.contains(id) {
            (p.x + moving.dx, p.y + moving.dy)
        } else {
            (p.x, p.y)
        }
    };
    let parent = n.parent_node.as_deref().and_then(|p| flow.node(p));
    let Some(parent) = parent else {
        let (x, y) = shift(&n.id, n.position);
        return (x, y, w, h);
    };
    let (px, py, pw, ph) = rect(flow, sizes, moving, parent);
    let (x, y) = if moving.ids.contains(&parent.id) {
        (n.position.x, n.position.y)
    } else {
        shift(&n.id, n.position)
    };
    (
        px + x.clamp(0.0, (pw - w).max(0.0)),
        py + y.clamp(0.0, (ph - h).max(0.0)),
        w,
        h,
    )
}

/// Curve between two handles, and its middle.
pub fn curve(a: (f64, f64), b: (f64, f64)) -> (String, (f64, f64)) {
    let d = (b.0 - a.0).abs();
    // A target on the left needs a wider turn.
    let c = if b.0 >= a.0 {
        (d / 2.0).max(30.0)
    } else {
        (d * 0.35 + 60.0).min(260.0)
    };
    (
        format!(
            "M{:.1},{:.1} C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
            a.0,
            a.1,
            a.0 + c,
            a.1,
            b.0 - c,
            b.1,
            b.0,
            b.1
        ),
        ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
    )
}

/// Vertical position of an output, from 0 to 1.
pub fn anchor_ratio(index: usize, count: usize) -> f64 {
    (index + 1) as f64 / (count + 1) as f64
}

fn anchor_index(n: &FlowNode, handle: Option<&str>) -> (usize, usize) {
    let a = &n.data.output_anchors;
    (
        a.iter()
            .position(|x| x["id"].as_str() == handle)
            .unwrap_or(0),
        a.len().max(1),
    )
}

/// Node descriptor of the catalogue in the format of the flow files.
pub fn descriptor(c: &Value) -> NodeData {
    let mut d = c.clone();
    if let Some(o) = d.as_object_mut() {
        let params = o.remove("inputs").unwrap_or_else(|| json!([]));
        o.insert("inputParams".into(), params);
        o.insert("inputs".into(), json!({}));
        for k in ["icon", "supported"] {
            o.remove(k);
        }
    }
    serde_json::from_value(d).unwrap_or_default()
}

impl Editor {
    pub fn new(flow: FlowData, readonly: bool) -> Self {
        Self {
            flow: RwSignal::new(flow),
            view: RwSignal::new(View {
                x: 0.0,
                y: 0.0,
                zoom: 1.0,
            }),
            sizes: RwSignal::new(HashMap::new()),
            selected: RwSignal::new(HashSet::new()),
            edge: RwSignal::new(None),
            moving: RwSignal::new(Moving::default()),
            linking: RwSignal::new(None),
            boxed: RwSignal::new(None),
            editing: RwSignal::new(None),
            dirty: RwSignal::new(false),
            snap: RwSignal::new(false),
            status: RwSignal::new(HashMap::new()),
            undo: RwSignal::new(vec![]),
            redo: RwSignal::new(vec![]),
            readonly,
        }
    }

    /// Keeps `before` for Undo.
    pub fn remember(self, before: FlowData) {
        self.undo.update(|u| {
            u.push(before);
            if u.len() > UNDO {
                u.remove(0);
            }
        });
        self.redo.set(vec![]);
        self.dirty.set(true);
    }

    /// Changes the graph as one undoable step.
    pub fn change(self, f: impl FnOnce(&mut FlowData)) {
        if self.readonly {
            return;
        }
        let before = self.flow.get_untracked();
        self.flow.update(f);
        if self.flow.with_untracked(|f| *f != before) {
            self.remember(before);
        }
    }

    pub fn step(self, back: bool) {
        let (from, to) = if back {
            (self.undo, self.redo)
        } else {
            (self.redo, self.undo)
        };
        let Some(f) = from.try_update(Vec::pop).flatten() else {
            return;
        };
        to.update(|t| t.push(self.flow.get_untracked()));
        self.flow.set(f);
        self.dirty.set(true);
        self.flow.with_untracked(|f| {
            self.selected
                .update(|s| s.retain(|id| f.node(id).is_some()))
        });
        self.edge.set(None);
    }

    pub fn rect(self, id: &str) -> Option<(f64, f64, f64, f64)> {
        self.flow.with(|f| {
            self.sizes
                .with(|s| self.moving.with(|m| f.node(id).map(|n| rect(f, s, m, n))))
        })
    }

    /// Ends of an edge on the sides of its nodes.
    pub fn ends(self, e: &FlowEdge) -> Option<((f64, f64), (f64, f64))> {
        let (x, y, w, h) = self.rect(&e.source)?;
        let (i, n) = self.flow.with(|f| {
            f.node(&e.source)
                .map(|s| anchor_index(s, e.source_handle.as_deref()))
        })?;
        let (tx, ty, _, th) = self.rect(&e.target)?;
        Some(((x + w, y + h * anchor_ratio(i, n)), (tx, ty + th / 2.0)))
    }

    /// Adds a node of the catalogue at a point of the graph.
    pub fn add(self, c: &Value, x: f64, y: f64) {
        let d = descriptor(c);
        let flow = self.flow.get_untracked();
        // Container under the point.
        let sizes = self.sizes.get_untracked();
        let still = Moving::default();
        let parent = flow
            .nodes
            .iter()
            .filter(|n| n.data.name == ITERATION_NODE)
            .find(|n| {
                let (px, py, pw, ph) = rect(&flow, &sizes, &still, n);
                x >= px && x <= px + pw && y >= py && y <= py + ph
            });
        if let Err(e) = can_drop(&flow, &d.name, parent.map(|p| p.id.as_str())) {
            return toasts().error(e.message());
        }
        let id = unique_node_id(&d.name, &flow.nodes);
        let mut n = init_node(
            &d,
            &id,
            Position {
                x: x - 80.0,
                y: y - 28.0,
            },
        );
        if d.name != START_NODE {
            n.data.label = unique_node_label(&d.label, &flow.nodes);
        }
        if let Some(p) = parent {
            let (px, py, ..) = rect(&flow, &sizes, &still, p);
            n.position = Position {
                x: (n.position.x - px).max(0.0),
                y: (n.position.y - py).max(0.0),
            };
            n.parent_node = Some(p.id.clone());
            n.extent = Some(json!("parent"));
        }
        self.change(|f| f.nodes.push(n));
        self.selected.set(HashSet::from([id]));
    }

    pub fn connect(self, source: &str, handle: &str, target: &str) {
        let flow = self.flow.get_untracked();
        if flow.edges.iter().any(|e| {
            e.source == source && e.source_handle.as_deref() == Some(handle) && e.target == target
        }) {
            return;
        }
        // An edge never crosses the side of an iteration.
        let parent = |id: &str| flow.node(id).and_then(|n| n.parent_node.clone());
        let refused = if flow
            .node(target)
            .is_none_or(|n| n.data.name == START_NODE || n.is_sticky_note())
        {
            Some("This node has no input")
        } else if parent(source) != parent(target) {
            Some("A connection cannot cross the border of an iteration")
        } else if !is_valid_connection(&flow, source, target) {
            Some("This connection would create a loop. Use a Loop node instead")
        } else {
            None
        };
        if let Some(m) = refused {
            return toasts().error(m);
        }
        if let Some(e) = new_edge(&flow, source, handle, target, target) {
            self.change(|f| f.edges.push(e));
        }
    }

    pub fn delete_nodes(self, ids: &[String]) {
        self.change(|f| ids.iter().for_each(|id| remove_node(f, id)));
        self.selected.update(|s| s.retain(|x| !ids.contains(x)));
    }

    pub fn delete_selection(self) {
        if let Some(e) = self.edge.get_untracked() {
            self.edge.set(None);
            self.change(|f| f.edges.retain(|x| x.id != e));
        }
        let ids: Vec<String> = self.selected.get_untracked().into_iter().collect();
        if !ids.is_empty() {
            self.delete_nodes(&ids);
        }
    }

    /// Selected nodes with the children of the selected containers, and the edges between them.
    pub fn copied(self) -> Option<Value> {
        let s = self.selected.get_untracked();
        self.flow.with_untracked(|f| {
            let nodes: Vec<&FlowNode> = f
                .nodes
                .iter()
                .filter(|n| {
                    s.contains(&n.id) || n.parent_node.as_ref().is_some_and(|p| s.contains(p))
                })
                .collect();
            let edges: Vec<&FlowEdge> = f
                .edges
                .iter()
                .filter(|e| {
                    [&e.source, &e.target]
                        .iter()
                        .all(|x| nodes.iter().any(|n| &n.id == *x))
                })
                .collect();
            (!nodes.is_empty())
                .then(|| json!({"vibeflowSelection": true, "nodes": nodes, "edges": edges}))
        })
    }

    /// Adds copied nodes with new identifiers.
    pub fn paste(self, v: &Value) {
        let Ok(part) = serde_json::from_value::<FlowData>(v.clone()) else {
            return toasts().error("Invalid content");
        };
        let mut added = HashSet::new();
        let flow = self.flow.get_untracked();
        let (nodes, edges, skipped) = renamed(part, &flow);
        added.extend(nodes.iter().map(|n| n.id.clone()));
        if skipped {
            toasts().error("Only one start node is allowed");
        }
        self.change(|f| {
            f.nodes.extend(nodes);
            f.edges.extend(edges);
        });
        self.selected.set(added);
    }

    /// Saves new values of a node; the edges of removed outputs disappear.
    pub fn set_data(self, id: &str, data: NodeData) {
        self.flow.update(|f| {
            let Some(n) = f.node_mut(id) else { return };
            n.data = data;
            n.data.output_anchors = output_anchors(&n.data);
            let handles: Vec<String> = n
                .data
                .output_anchors
                .iter()
                .filter_map(|a| a["id"].as_str())
                .map(str::to_string)
                .collect();
            f.edges.retain(|e| {
                e.source != id || e.source_handle.as_ref().is_none_or(|h| handles.contains(h))
            });
        });
    }

    /// Ends a move: the positions become part of the graph.
    pub fn drop_moving(self) {
        let m = self.moving.get_untracked();
        if !m.ids.is_empty() && (m.dx != 0.0 || m.dy != 0.0) {
            let sizes = self.sizes.get_untracked();
            let snap = self.snap.get_untracked();
            self.change(|f| {
                let before = f.clone();
                for n in f.nodes.iter_mut().filter(|n| m.ids.contains(&n.id)) {
                    let parent = n.parent_node.as_deref().and_then(|p| before.node(p));
                    // The children follow a container that moves.
                    if parent.is_some_and(|p| m.ids.contains(&p.id)) {
                        continue;
                    }
                    let (mut x, mut y, ..) = rect(&before, &sizes, &m, n);
                    if let Some(p) = parent {
                        let (px, py, ..) = rect(&before, &sizes, &m, p);
                        (x, y) = (x - px, y - py);
                    } else if snap {
                        (x, y) = ((x / GRID).round() * GRID, (y / GRID).round() * GRID);
                    }
                    n.position = Position { x, y };
                }
            });
        }
        self.moving.set(Moving::default());
    }

    /// Shows the whole graph in a pane of `w` × `h` pixels.
    pub fn fit(self, w: f64, h: f64) {
        let Some((x0, y0, x1, y1)) = self.bounds() else {
            return;
        };
        let zoom = (w / (x1 - x0 + 160.0))
            .min(h / (y1 - y0 + 160.0))
            .clamp(MIN_ZOOM, 1.0);
        self.view.set(View {
            x: w / 2.0 - (x0 + x1) / 2.0 * zoom,
            y: h / 2.0 - (y0 + y1) / 2.0 * zoom,
            zoom,
        });
    }

    pub fn bounds(self) -> Option<(f64, f64, f64, f64)> {
        let ids: Vec<String> = self
            .flow
            .with(|f| f.nodes.iter().map(|n| n.id.clone()).collect());
        ids.iter()
            .filter_map(|i| self.rect(i))
            .map(|(x, y, w, h)| (x, y, x + w, y + h))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }

    /// Graph to save, with the current view and without the state of the screen.
    pub fn document(self) -> FlowData {
        let mut f = self.flow.get_untracked();
        let v = self.view.get_untracked();
        f.viewport = Some(Viewport {
            x: v.x,
            y: v.y,
            zoom: v.zoom,
        });
        let sizes = self.sizes.get_untracked();
        let still = Moving::default();
        let copy = f.clone();
        for n in &mut f.nodes {
            let (x, y, w, h) = rect(&copy, &sizes, &still, n);
            n.position_absolute = Some(Position { x, y });
            (n.width, n.height) = (Some(w), Some(h));
            n.selected = Some(false);
            n.dragging = Some(false);
            n.data.selected = Some(false);
            n.data.extra.remove("status");
            n.data.extra.remove("error");
        }
        f
    }
}

/// Copies `part` for `flow`: new identifiers, also in the variables and in the handles.
fn renamed(part: FlowData, flow: &FlowData) -> (Vec<FlowNode>, Vec<FlowEdge>, bool) {
    let mut known = flow.nodes.clone();
    let mut names: Vec<(String, String)> = vec![];
    let mut nodes = vec![];
    let mut skipped = false;
    for mut n in part.nodes {
        if n.data.name == START_NODE && known.iter().any(|k| k.data.name == START_NODE) {
            skipped = true;
            continue;
        }
        let id = unique_node_id(&n.data.name, &known);
        names.push((n.id.clone(), id.clone()));
        n.data.label = unique_node_label(&n.data.label, &known);
        if n.parent_node.is_none() {
            n.position = Position {
                x: n.position.x + 40.0,
                y: n.position.y + 40.0,
            };
        }
        (n.id, n.data.id) = (id.clone(), id);
        known.push(n.clone());
        nodes.push(n);
    }
    let new = |old: &str| names.iter().find(|(a, _)| a == old).map(|(_, b)| b.clone());
    let refs = |t: &str| {
        names
            .iter()
            .fold(t.to_string(), |t, (a, b)| {
                t.replace(&format!("{{{{{a}}}}}"), &format!("{{{{\u{1}{b}}}}}"))
            })
            .replace('\u{1}', "")
    };
    for n in &mut nodes {
        // A copied child stays in its container when the container is not copied.
        n.parent_node = n
            .parent_node
            .take()
            .and_then(|p| new(&p).or_else(|| flow.node(&p).map(|_| p)));
        if n.parent_node.is_none() {
            n.extent = None;
        }
        let text = serde_json::to_string(&n.data.inputs).unwrap_or_default();
        n.data.inputs = serde_json::from_str(&refs(&text)).unwrap_or_default();
        n.data.output_anchors = output_anchors(&n.data);
    }
    let edges = part
        .edges
        .into_iter()
        .filter_map(|mut e| {
            let (s, t) = (new(&e.source)?, new(&e.target)?);
            e.source_handle = e.source_handle.map(|h| h.replacen(&e.source, &s, 1));
            e.target_handle = Some(t.clone());
            (e.source, e.target) = (s, t);
            e.id = format!(
                "{}-{}-{}-{}",
                e.source,
                e.source_handle.as_deref().unwrap_or(""),
                e.target,
                e.target
            );
            Some(e)
        })
        .collect();
    (nodes, edges, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, name: &str, x: f64, inputs: Value) -> Value {
        json!({"id": id, "position": {"x": x, "y": 0}, "data": {"id": id, "name": name, "label": name, "inputs": inputs}})
    }

    #[test]
    fn zoom_keeps_the_point() {
        let v = View {
            x: 10.0,
            y: -5.0,
            zoom: 0.8,
        };
        let w = v.to_world(200.0, 120.0);
        let z = v.zoom_at(200.0, 120.0, 1.3).to_world(200.0, 120.0);
        assert!((w.0 - z.0).abs() < 1e-9 && (w.1 - z.1).abs() < 1e-9);
        assert_eq!(v.zoom_at(0.0, 0.0, 99.0).zoom, MAX_ZOOM);
    }

    #[test]
    fn children_follow_and_stay_inside() {
        let mut child = node("c", "llmAgentflow", 900.0, json!({}));
        child["parentNode"] = json!("i");
        let mut it = node("i", ITERATION_NODE, 100.0, json!({}));
        it["style"] = json!({"width": 300, "height": 250});
        let f: FlowData =
            serde_json::from_value(json!({"nodes": [it, child], "edges": []})).unwrap();
        let sizes = HashMap::from([("c".to_string(), (100.0, 50.0))]);
        let m = Moving {
            ids: HashSet::from(["i".to_string()]),
            dx: 10.0,
            dy: 0.0,
        };
        assert_eq!(rect(&f, &sizes, &m, &f.nodes[1]), (310.0, 0.0, 100.0, 50.0));
    }

    #[test]
    fn pasted_nodes_are_independent() {
        let part: FlowData = serde_json::from_value(json!({"nodes": [node("llmAgentflow_0", "llmAgentflow", 0.0, json!({})), node("directReplyAgentflow_0", "directReplyAgentflow", 0.0, json!({"directReplyMessage": "{{llmAgentflow_0}}"}))],
            "edges": [{"id": "e", "source": "llmAgentflow_0", "sourceHandle": "llmAgentflow_0-output-llmAgentflow", "target": "directReplyAgentflow_0", "targetHandle": "directReplyAgentflow_0"}]})).unwrap();
        let (n, e, skipped) = renamed(part.clone(), &part);
        assert!(!skipped);
        assert_eq!(
            (n[0].id.as_str(), n[1].id.as_str()),
            ("llmAgentflow_1", "directReplyAgentflow_1")
        );
        assert_eq!(n[1].data.inputs["directReplyMessage"], "{{llmAgentflow_1}}");
        assert_eq!(
            e[0].source_handle.as_deref(),
            Some("llmAgentflow_1-output-llmAgentflow")
        );
    }
}
