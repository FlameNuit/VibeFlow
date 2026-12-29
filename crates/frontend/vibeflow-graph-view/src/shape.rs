//! Nodes and relations. The library copies a node twice for each of its relations, at each image:
//! the texts are shared, and what is out of sight is not drawn.

use eframe::egui::epaint::{CircleShape, TextShape};
use eframe::egui::{Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2};
use egui_graphs::{DisplayEdge, DisplayNode, DrawContext, EdgeProps, Node, NodeProps};
use std::cell::Cell;
use std::rc::Rc;

/// Content of a node.
#[derive(Clone)]
pub struct Item {
    pub id: Rc<str>,
    pub name: Rc<str>,
    /// Grows with the number of relations.
    pub radius: f32,
    /// One of the most connected nodes: its label is always shown.
    pub major: bool,
}

/// Content of a relation.
#[derive(Clone)]
pub struct Link {
    pub id: Rc<str>,
    pub label: Rc<str>,
    /// Common to all the relations: too many nodes, only the relations of the chosen one are drawn.
    pub dense: Rc<Cell<bool>>,
}

#[derive(Clone)]
pub struct Disc {
    pos: Pos2,
    radius: f32,
    color: Color32,
    label: Rc<str>,
    selected: bool,
    active: bool,
    major: bool,
}

/// Under this zoom the labels would cover one another: only the major nodes keep theirs.
const READABLE: f32 = 1.4;

impl From<NodeProps<Item>> for Disc {
    fn from(p: NodeProps<Item>) -> Self {
        let mut d = Self {
            pos: p.location(),
            radius: p.payload.radius,
            color: Color32::GRAY,
            label: p.payload.name.clone(),
            selected: false,
            active: false,
            major: false,
        };
        d.read(&p);
        d
    }
}

impl Disc {
    fn read(&mut self, p: &NodeProps<Item>) {
        self.pos = p.location();
        self.radius = p.payload.radius;
        self.color = p.color().unwrap_or(Color32::GRAY);
        self.label.clone_from(&p.payload.name);
        self.selected = p.selected;
        self.major = p.payload.major;
        self.active = p.selected || p.dragged || p.hovered;
    }
}

impl<E: Clone, Ty, Ix> DisplayNode<Item, E, Ty, Ix> for Disc
where
    Ty: petgraph::EdgeType,
    Ix: petgraph::stable_graph::IndexType,
{
    fn closest_boundary_point(&self, dir: Vec2) -> Pos2 {
        self.pos + dir.normalized() * self.radius
    }

    fn shapes(&mut self, ctx: &DrawContext) -> Vec<Shape> {
        let center = ctx.meta.canvas_to_screen_pos(self.pos);
        let radius = ctx.meta.canvas_to_screen_size(self.radius);
        if !ctx
            .painter
            .clip_rect()
            .expand(radius + 150.0)
            .contains(center)
        {
            return vec![];
        }
        let text = ctx.ctx.style().visuals.strong_text_color();
        let stroke = match (self.selected, self.active) {
            (true, _) => Stroke::new(3.0_f32, text),
            (_, true) => Stroke::new(1.5_f32, text),
            _ => Stroke::NONE,
        };
        let mut out = vec![
            CircleShape {
                center,
                radius: radius.max(2.0),
                fill: self.color,
                stroke,
            }
            .into(),
        ];
        if self.active || self.major || ctx.meta.canvas_to_screen_size(1.0) >= READABLE {
            let galley = ctx.ctx.fonts_mut(|f| {
                f.layout_no_wrap(self.label.to_string(), FontId::proportional(12.0), text)
            });
            let at = center + Vec2::new(-galley.size().x / 2.0, radius + 2.0);
            out.push(TextShape::new(at, galley, text).into());
        }
        out
    }

    fn update(&mut self, p: &NodeProps<Item>) {
        self.read(p);
    }

    fn is_inside(&self, pos: Pos2) -> bool {
        (pos - self.pos).length() <= self.radius
    }
}

/// Straight line with an arrow. Its label appears when one of its ends is chosen.
#[derive(Clone)]
pub struct Line {
    order: usize,
    label: Rc<str>,
    dense: Rc<Cell<bool>>,
}

/// Under this zoom the arrows would be dots.
const ARROWS: f32 = 0.5;

impl From<EdgeProps<Link>> for Line {
    fn from(p: EdgeProps<Link>) -> Self {
        Self {
            order: p.order,
            label: p.payload.label,
            dense: p.payload.dense,
        }
    }
}

impl<Ty, Ix> DisplayEdge<Item, Link, Ty, Ix, Disc> for Line
where
    Ty: petgraph::EdgeType,
    Ix: petgraph::stable_graph::IndexType,
{
    fn shapes(
        &mut self,
        start: &Node<Item, Link, Ty, Ix, Disc>,
        end: &Node<Item, Link, Ty, Ix, Disc>,
        ctx: &DrawContext,
    ) -> Vec<Shape> {
        let (a, b) = (start.display(), end.display());
        let chosen = a.selected || b.selected;
        if self.dense.get() && !chosen {
            return vec![];
        }
        let (from, to) = (
            ctx.meta.canvas_to_screen_pos(a.pos),
            ctx.meta.canvas_to_screen_pos(b.pos),
        );
        let dir = (to - from).normalized();
        if !ctx
            .painter
            .clip_rect()
            .intersects(Rect::from_two_pos(from, to))
            || dir == Vec2::ZERO
        {
            return vec![];
        }
        let visuals = &ctx.ctx.style().visuals;
        let stroke = if chosen {
            Stroke::new(1.5_f32, visuals.text_color())
        } else {
            Stroke::new(1.0_f32, visuals.weak_text_color().gamma_multiply(0.6))
        };
        // Relations between the same nodes lie side by side.
        let aside = dir.rot90() * 5.0 * self.order as f32;
        let tip = to - dir * ctx.meta.canvas_to_screen_size(b.radius) + aside;
        let mut out = vec![Shape::line_segment([from + aside, tip], stroke)];
        if chosen || ctx.meta.canvas_to_screen_size(1.0) >= ARROWS {
            let (back, side) = (tip - dir * 8.0, dir.rot90() * 3.5);
            out.push(Shape::line_segment([tip, back + side], stroke));
            out.push(Shape::line_segment([tip, back - side], stroke));
        }
        if chosen && !self.label.is_empty() {
            let color = visuals.weak_text_color();
            let galley = ctx.ctx.fonts_mut(|f| {
                f.layout_no_wrap(self.label.to_string(), FontId::proportional(10.5), color)
            });
            let at = from + (to - from) * 0.5 + aside - galley.size() / 2.0;
            out.push(TextShape::new(at, galley, color).into());
        }
        out
    }

    fn update(&mut self, p: &EdgeProps<Link>) {
        self.order = p.order;
    }

    fn is_inside(
        &self,
        _: &Node<Item, Link, Ty, Ix, Disc>,
        _: &Node<Item, Link, Ty, Ix, Disc>,
        _: Pos2,
    ) -> bool {
        false
    }
}
