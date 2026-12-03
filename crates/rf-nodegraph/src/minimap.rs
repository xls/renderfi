//! `graph-minimap`: a small picture of the whole graph with the part in
//! view. A press or a drag in it moves the view there.
//!
//! It is a child of its `node-graph` and reads the graph from the tree:
//! the places of the nodes and the view are properties. While a drag moves
//! nodes, their places come from the graph (`Shared::live`): `x` and `y`
//! are written on the drop. The graph asks it to paint again when they
//! change (`WidgetCx::request_repaint_of`), and it moves the view by
//! setting the graph's properties (`WidgetCx::set_on`). So it holds no
//! state of its own.

use crate::graph::{Names, num};
use renderfi::native::*;
use crate::Shared;
use renderfi::{Error, NodeId, PointerButton, TypeId, Ui};
use std::sync::Arc;

pub struct Minimap {
    names: Names,
    shared: Arc<Shared>,
}

/// What the minimap shows: the boxes of the nodes, the view, and how the
/// graph maps into the minimap.
struct Picture {
    graph: NodeId,
    nodes: Vec<(Rect, bool)>,
    view: Rect,
    /// minimap = graph * scale + offset
    scale: f32,
    offset: (f32, f32),
}

impl Minimap {
    fn picture(&self, cx: &WidgetCx) -> Option<Picture> {
        let (ctx, n) = (cx.context(), &self.names);
        let graph = ctx.node(cx.node())?.parent?;
        // (the size of the graph's content box: the part the graph shows)
        let size = self.shared.sizes.lock().unwrap().get(&graph).copied().or_else(|| cx.rect_of(graph).map(|r| Size::new(r.width, r.height)))?;
        let view = Viewport::new(num(ctx, graph, n.pan_x), num(ctx, graph, n.pan_y), num(ctx, graph, n.zoom)).visible(size.width, size.height);
        let mut nodes = Vec::new();
        let (mut x0, mut y0, mut x1, mut y1) = (view.x, view.y, view.x + view.width, view.y + view.height);
        let live = self.shared.live.lock().unwrap();
        for &c in &ctx.node(graph)?.children {
            if !n.is(ctx, c, n.t_node) {
                continue;
            }
            let Some(r) = cx.rect_of(c) else { continue };
            let (x, y) = live.get(&c).copied().unwrap_or_else(|| (num(ctx, c, n.x), num(ctx, c, n.y)));
            let r = Rect::new(x, y, r.width, r.height);
            (x0, y0, x1, y1) = (x0.min(r.x), y0.min(r.y), x1.max(r.x + r.width), y1.max(r.y + r.height));
            nodes.push((r, crate::graph::flag(ctx, c, n.selected)));
        }
        let s = cx.size();
        let pad = 6.0;
        let scale = ((s.width - 2.0 * pad) / (x1 - x0).max(1.0)).min((s.height - 2.0 * pad) / (y1 - y0).max(1.0)).max(1e-4);
        let offset = ((s.width - (x1 - x0) * scale) / 2.0 - x0 * scale, (s.height - (y1 - y0) * scale) / 2.0 - y0 * scale);
        Some(Picture { graph, nodes, view, scale, offset })
    }

    /// Put the middle of the graph's view at a point of the minimap.
    fn go(&self, cx: &mut WidgetCx, x: f32, y: f32) {
        let Some(p) = self.picture(cx) else { return };
        let (gx, gy) = ((x - p.offset.0) / p.scale, (y - p.offset.1) / p.scale);
        let zoom = num(cx.context(), p.graph, self.names.zoom).max(1e-4);
        cx.set_on(p.graph, "pan-x", ((p.view.width / 2.0 - gx) * zoom) as f64);
        cx.set_on(p.graph, "pan-y", ((p.view.height / 2.0 - gy) * zoom) as f64);
    }
}

impl NativeWidget for Minimap {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(160.0, 110.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let Some(pic) = self.picture(cx) else { return };
        let map = |r: Rect| Rect::new(r.x * pic.scale + pic.offset.0, r.y * pic.scale + pic.offset.1, (r.width * pic.scale).max(1.0), (r.height * pic.scale).max(1.0));
        let (plain, accent) = (cx.color_var("--rf-minimap-node", 0x808A_93A1), cx.color_var("--rf-minimap-view", 0xFF4A_8CFF));
        for (r, selected) in &pic.nodes {
            p.rect(map(*r), if *selected { accent } else { plain });
        }
        let v = map(pic.view);
        p.rect(v, (accent & 0x00FF_FFFF) | 0x1800_0000);
        p.border(v, 0.0, 1.0, accent);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => self.go(cx, x, y),
            Event::PointerMove { x, y, buttons, .. } if buttons & 1 != 0 => self.go(cx, x, y),
            Event::PointerUp { .. } => {}
            // the wheel over the minimap does not zoom the graph under it
            Event::Wheel { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "image", "Map of the graph", Rect::new(0.0, 0.0, s.width, s.height));
        b.end();
    }
}

pub(crate) fn register(ui: &mut Ui, shared: &Arc<Shared>) -> Result<TypeId, Error> {
    let shared = shared.clone();
    ui.register_native("graph-minimap", "graph-panel", Vec::new(), &[("place", renderfi::Value::from("bottom-right"))], move |cx| Box::new(Minimap { names: Names::new(cx.context()), shared: shared.clone() }))
}
