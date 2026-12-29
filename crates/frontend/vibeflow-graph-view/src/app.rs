//! Canvas, simulation and exchanges with the page.

use crate::shape::{Disc, Item, Line, Link};
use eframe::egui::{
    CentralPanel, Color32, Context, Event as InputEvent, Frame, MouseWheelUnit, Pos2, RawInput,
    Vec2, Visuals,
};
use egui_graphs::events::Event;
use egui_graphs::{
    FruchtermanReingoldWithCenterGravity, FruchtermanReingoldWithCenterGravityState as Simulation,
    Graph, GraphView, LayoutForceDirected, MetadataFrame, SettingsInteraction, SettingsNavigation,
    get_layout_state, set_layout_state,
};
use petgraph::Directed;
use petgraph::stable_graph::{DefaultIx, NodeIndex};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

/// Above this number of nodes, the simulation of the forces would freeze the page (§9.3).
const STATIC_ABOVE: usize = 5000;
/// Steps of the simulation after a change; then the nodes do not move any more.
const STEPS: u64 = 400;
/// Longest time, in milliseconds, that a step of the simulation may take. Its cost grows with the
/// square of the number of nodes: beyond, the nodes stay where they are and the page stays alive.
const STEP_TIME: f64 = 60.0;
/// Wanted length of the relations: room for the discs and some of the labels.
const SPACING: f32 = 75.0;
/// Number of nodes whose label is always shown.
const MAJOR: usize = 14;

#[derive(Deserialize)]
struct NodeIn {
    id: String,
    name: String,
    color: String,
}

#[derive(Deserialize)]
struct RelationIn {
    id: String,
    from: String,
    to: String,
    label: String,
}

#[derive(Deserialize)]
struct Content {
    nodes: Vec<NodeIn>,
    relations: Vec<RelationIn>,
}

enum Order {
    Show(Content),
    Dark(bool),
    Focus(String),
    Fit,
}

type Net = Graph<Item, Link, Directed, DefaultIx, Disc, Line>;
type View<'a> = GraphView<
    'a,
    Item,
    Link,
    Directed,
    DefaultIx,
    Disc,
    Line,
    Simulation,
    LayoutForceDirected<FruchtermanReingoldWithCenterGravity>,
>;

struct App {
    orders: Rc<RefCell<Vec<Order>>>,
    on_event: js_sys::Function,
    net: Net,
    places: HashMap<String, NodeIndex>,
    /// Keeps the whole graph visible until the user moves it.
    fit: bool,
    /// The simulation was too slow for this content.
    slow: bool,
    dense: Rc<Cell<bool>>,
}

impl App {
    /// Makes the drawing match the content. What is already drawn keeps its place.
    fn show(&mut self, c: Content) -> bool {
        self.dense.set(c.nodes.len() > STATIC_ABOVE);
        let wanted: HashSet<&str> = c.nodes.iter().map(|n| n.id.as_str()).collect();
        let gone: Vec<String> = self
            .places
            .keys()
            .filter(|k| !wanted.contains(k.as_str()))
            .cloned()
            .collect();
        let mut changed = !gone.is_empty();
        for id in gone {
            if let Some(i) = self.places.remove(&id) {
                self.net.remove_node(i);
            }
        }
        let mut near: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut degrees: HashMap<&str, usize> = HashMap::new();
        for r in &c.relations {
            near.entry(&r.from).or_default().push(&r.to);
            near.entry(&r.to).or_default().push(&r.from);
            *degrees.entry(&r.from).or_default() += 1;
            *degrees.entry(&r.to).or_default() += 1;
        }
        let mut ranks: Vec<usize> = degrees.values().copied().collect();
        ranks.sort_unstable_by(|a, b| b.cmp(a));
        let least = ranks.get(MAJOR).copied().unwrap_or(0);
        for (i, n) in c.nodes.iter().enumerate() {
            let degree = degrees.get(n.id.as_str()).copied().unwrap_or(0);
            let radius = 5.0 + (degree as f32).sqrt().min(9.0);
            let color = Color32::from_hex(&n.color).unwrap_or(Color32::GRAY);
            if let Some(x) = self.places.get(&n.id).and_then(|p| self.net.node_mut(*p)) {
                x.payload_mut().radius = radius;
                x.payload_mut().major = degree > least;
                x.set_color(color);
                continue;
            }
            // A spiral keeps the first nodes, the most connected ones, in the middle.
            let turn = i as f32 * 2.399_963;
            let around = near
                .get(n.id.as_str())
                .into_iter()
                .flatten()
                .find_map(|o| self.net.node(*self.places.get(*o)?).map(|x| x.location()));
            let at = match around {
                Some(p) if !self.fit => p + Vec2::angled(turn) * 40.0,
                _ => Pos2::ZERO + Vec2::angled(turn) * 0.6 * SPACING * (i as f32).sqrt(),
            };
            // Of the path of a section, the last title is the one that tells them apart.
            let name = n.name.rsplit(" > ").next().unwrap_or(&n.name);
            let name: String = match name.chars().count() {
                0..=32 => name.to_string(),
                _ => name.chars().take(31).chain(['…']).collect(),
            };
            let item = Item {
                id: n.id.as_str().into(),
                name: name.into(),
                radius,
                major: degree > least,
            };
            let x = self
                .net
                .add_node_with_label_and_location(item, String::new(), at);
            if let Some(x) = self.net.node_mut(x) {
                x.set_color(color);
            }
            self.places.insert(n.id.clone(), x);
            changed = true;
        }
        let wanted: HashSet<&str> = c.relations.iter().map(|r| r.id.as_str()).collect();
        let mut known = HashSet::new();
        let mut extra = vec![];
        for (i, e) in self.net.edges_iter() {
            if wanted.contains(&*e.payload().id) {
                known.insert(e.payload().id.clone());
            } else {
                extra.push(i);
            }
        }
        for i in extra {
            self.net.remove_edge(i);
        }
        for r in c
            .relations
            .iter()
            .filter(|r| !known.contains(r.id.as_str()))
        {
            if let (Some(a), Some(b)) = (self.places.get(&r.from), self.places.get(&r.to)) {
                let link = Link {
                    id: r.id.as_str().into(),
                    label: r.label.as_str().into(),
                    dense: self.dense.clone(),
                };
                self.net.add_edge_with_label(*a, *b, link, String::new());
                changed = true;
            }
        }
        changed
    }

    fn select(&mut self, id: &str) -> Option<Pos2> {
        let chosen = *self.places.get(id)?;
        for i in self.net.selected_nodes().to_vec() {
            if let Some(n) = self.net.node_mut(i) {
                n.set_selected(false);
            }
        }
        self.net.set_selected_nodes(vec![chosen]);
        let n = self.net.node_mut(chosen)?;
        n.set_selected(true);
        Some(n.location())
    }

    fn tell(&self, what: &str, id: &str) {
        let _ = self
            .on_event
            .call2(&JsValue::NULL, &what.into(), &id.into());
    }
}

impl eframe::App for App {
    /// The wheel zooms, without any key.
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        for e in &mut input.events {
            if let InputEvent::MouseWheel { unit, delta, .. } = e {
                let step = match unit {
                    MouseWheelUnit::Point => delta.y / 300.0,
                    MouseWheelUnit::Line => delta.y / 8.0,
                    MouseWheelUnit::Page => delta.y,
                };
                *e = InputEvent::Zoom(step.clamp(-0.5, 0.5).exp());
            }
        }
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let orders: Vec<Order> = self.orders.borrow_mut().drain(..).collect();
        let (mut restart, mut center) = (false, None);
        for o in orders {
            match o {
                Order::Show(c) => restart |= self.show(c),
                Order::Dark(d) => {
                    let mut v = if d { Visuals::dark() } else { Visuals::light() };
                    v.panel_fill = if d {
                        Color32::from_rgb(0x1b, 0x1d, 0x22)
                    } else {
                        Color32::WHITE
                    };
                    ctx.set_visuals(v);
                }
                Order::Focus(id) => center = self.select(&id),
                Order::Fit => self.fit = true,
            }
        }
        let moved = ctx.input(|i| {
            i.pointer.any_down() || i.raw_scroll_delta != Vec2::ZERO || i.zoom_delta() != 1.0
        });
        if moved || center.is_some() {
            self.fit = false;
        }
        let panel = Frame::new().fill(ctx.style().visuals.panel_fill);
        let events = RefCell::new(vec![]);
        CentralPanel::default().frame(panel).show(ctx, |ui| {
            let mut sim: Simulation = get_layout_state(ui, None);
            if restart {
                sim.base.step_count = 0;
                self.slow = false;
            }
            let running =
                !self.slow && sim.base.step_count < STEPS && self.net.node_count() <= STATIC_ABOVE;
            sim.base.is_running = running;
            let ideal =
                (ui.max_rect().area().max(1.0) / self.net.node_count().max(1) as f32).sqrt();
            sim.base.k_scale = SPACING / ideal;
            // Keeps the parts without relation between them in sight.
            sim.extras.0.params.c = 1.0;
            set_layout_state(ui, sim, None);
            if let Some(p) = center {
                let mut frame = MetadataFrame::new(None).load(ui);
                frame.zoom = frame.zoom.max(1.2);
                frame.pan = ui.max_rect().size() / 2.0 - p.to_vec2() * frame.zoom;
                frame.save(ui);
            }
            let sink = |e: Event| events.borrow_mut().push(e);
            let interaction = SettingsInteraction::new()
                .with_dragging_enabled(true)
                .with_hover_enabled(true)
                .with_node_clicking_enabled(true)
                .with_node_selection_enabled(true);
            let navigation = SettingsNavigation::new()
                .with_fit_to_screen_enabled(self.fit)
                .with_zoom_and_pan_enabled(!self.fit);
            let mut view = View::new(&mut self.net)
                .with_interactions(&interaction)
                .with_navigations(&navigation)
                .with_event_sink(&sink);
            let start = js_sys::Date::now();
            ui.add(&mut view);
            if running && js_sys::Date::now() - start > STEP_TIME {
                self.slow = true;
            }
        });
        for e in events.into_inner() {
            let (what, i) = match e {
                Event::NodeSelect(x) => ("select", x.id),
                Event::NodeDoubleClick(x) => ("expand", x.id),
                _ => continue,
            };
            if let Some(n) = self.net.node(NodeIndex::new(i)) {
                let id = n.payload().id.clone();
                self.tell(what, &id);
            }
        }
    }
}

/// Drawing attached to a canvas.
#[wasm_bindgen]
pub struct Screen {
    orders: Rc<RefCell<Vec<Order>>>,
    ctx: Context,
    runner: eframe::WebRunner,
}

impl Screen {
    fn send(&self, o: Order) {
        self.orders.borrow_mut().push(o);
        self.ctx.request_repaint();
    }
}

#[wasm_bindgen]
impl Screen {
    /// `{nodes: [{id, name, color}], relations: [{id, from, to, label}]}`
    pub fn show(&self, content: &str) -> Result<(), JsValue> {
        let c = serde_json::from_str(content).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.send(Order::Show(c));
        Ok(())
    }
    pub fn dark(&self, on: bool) {
        self.send(Order::Dark(on));
    }
    /// Chooses a node and brings it to the middle.
    pub fn focus(&self, id: String) {
        self.send(Order::Focus(id));
    }
    /// Shows the whole graph.
    pub fn fit(&self) {
        self.send(Order::Fit);
    }
    pub fn close(&self) {
        self.runner.destroy();
    }
}

/// `on_event(what, id)`: `select` or `expand` (double click) of a node.
#[wasm_bindgen]
pub async fn open(
    canvas: HtmlCanvasElement,
    on_event: js_sys::Function,
) -> Result<Screen, JsValue> {
    let orders: Rc<RefCell<Vec<Order>>> = Rc::default();
    let seen: Rc<RefCell<Option<Context>>> = Rc::default();
    let runner = eframe::WebRunner::new();
    let (o, c) = (orders.clone(), seen.clone());
    let options = eframe::WebOptions::default();
    let app = move |cc: &eframe::CreationContext<'_>| {
        // The page shows the details after the first click: the second one may come late.
        cc.egui_ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 0.6);
        *c.borrow_mut() = Some(cc.egui_ctx.clone());
        Ok(Box::new(App {
            orders: o,
            on_event,
            net: Net::new(Default::default()),
            places: HashMap::new(),
            fit: true,
            slow: false,
            dense: Rc::default(),
        }) as Box<dyn eframe::App>)
    };
    runner.start(canvas, options, Box::new(app)).await?;
    let ctx = seen
        .borrow_mut()
        .take()
        .ok_or_else(|| JsValue::from_str("the graph view did not start"))?;
    Ok(Screen {
        orders,
        ctx,
        runner,
    })
}
