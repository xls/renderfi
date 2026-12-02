//! The node graph from C: the types come with rfEnableWidgets, the graph
//! is nodes and properties, and three functions reach its view.
#![allow(non_snake_case)]
#![cfg(feature = "node-graph")]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

const PAGE: &str = r#"<box style="padding: 20"><node-graph id="g" style="width: 600; height: 400">
  <graph-node id="a" x="40" y="40"><text class="node-title">A</text>
    <box class="node-row"><text class="grow">Out</text><node-port id="a-out" name="out" side="right"/></box></graph-node>
  <graph-node id="b" x="300" y="200"><text class="node-title">B</text>
    <box class="node-row"><node-port id="b-in" name="in" side="left"/><text>In</text></box></graph-node>
</node-graph><text id="x">x</text></box>"#;

#[test]
fn a_node_graph_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let mut features: RfFeatureFlags = 0;
        assert_eq!(rfGetFeatures(&mut features), RF_SUCCESS);
        assert!(features & RF_FEATURE_NODE_GRAPH_BIT != 0);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, PAGE.as_ptr() as *const c_char, PAGE.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 640.0, 440.0), RF_SUCCESS);
        let node = |id: &str| {
            let mut n: RfNode = 0;
            let (p, l) = s(id);
            assert_eq!(rfGetNodeById(ctx, p, l, &mut n), RF_SUCCESS);
            n
        };
        let (graph, other) = (node("g"), node("x"));
        let rect = |n: RfNode| {
            let mut r: RfRect = std::mem::zeroed();
            assert_eq!(rfGetLayout(ctx, n, &mut r), RF_SUCCESS);
            r
        };

        // the view as loaded
        let mut view: RfNodeGraphView = std::mem::zeroed();
        assert_eq!(rfNodeGraphGetView(ctx, graph, &mut view), RF_SUCCESS);
        assert_eq!((view.sType, view.panX, view.panY, view.zoom), (RF_STRUCTURE_TYPE_NODE_GRAPH_VIEW, 0.0, 0.0, 1.0));
        assert_eq!(rfNodeGraphGetView(ctx, other, &mut view), RF_ERROR_INVALID_HANDLE, "not a node graph");

        // set it: one function, an info struct with a mode
        let mut info: RfNodeGraphViewInfo = std::mem::zeroed();
        info.mode = RF_NODE_GRAPH_VIEW_MODE_SET;
        (info.panX, info.panY, info.zoom) = (50.0, 30.0, 2.0);
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_ERROR_INVALID_ARGUMENT, "sType is not set");
        info.sType = RF_STRUCTURE_TYPE_NODE_GRAPH_VIEW_INFO;
        assert_eq!(rfNodeGraphSetView(ctx, other, &info), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_SUCCESS);
        assert_eq!(rfNodeGraphGetView(ctx, graph, &mut view), RF_SUCCESS);
        assert_eq!((view.panX, view.panY, view.zoom), (50.0, 30.0, 2.0));
        info.zoom = 0.0;
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_ERROR_INVALID_ARGUMENT, "a zoom of 0");
        info.mode = 77;
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_ERROR_INVALID_ARGUMENT, "an unknown mode");

        // graph and window coordinates, both ways
        let content = rect(graph);
        let mut point: RfNodeGraphPointInfo = std::mem::zeroed();
        point.sType = RF_STRUCTURE_TYPE_NODE_GRAPH_POINT_INFO;
        point.space = RF_NODE_GRAPH_POINT_SPACE_GRAPH_TO_WINDOW;
        (point.x, point.y) = (40.0, 40.0);
        let (mut x, mut y) = (0.0f32, 0.0f32);
        assert_eq!(rfNodeGraphConvertPoint(ctx, graph, &point, &mut x, &mut y), RF_SUCCESS);
        assert_eq!((x, y), (content.x + 50.0 + 80.0, content.y + 30.0 + 80.0));
        point.space = RF_NODE_GRAPH_POINT_SPACE_WINDOW_TO_GRAPH;
        (point.x, point.y) = (x, y);
        assert_eq!(rfNodeGraphConvertPoint(ctx, graph, &point, &mut x, &mut y), RF_SUCCESS);
        assert_eq!((x, y), (40.0, 40.0));
        assert_eq!(rfNodeGraphConvertPoint(ctx, other, &point, &mut x, &mut y), RF_ERROR_INVALID_HANDLE);

        // fit: both nodes in view
        info.mode = RF_NODE_GRAPH_VIEW_MODE_FIT;
        info.padding = 20.0;
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 640.0, 440.0), RF_SUCCESS);
        assert_eq!(rfNodeGraphGetView(ctx, graph, &mut view), RF_SUCCESS);
        assert!(view.zoom > 0.5 && view.zoom <= 1.0, "{}", view.zoom);

        // a drag from port to port: the graph adds the edge and tells the app
        info.mode = RF_NODE_GRAPH_VIEW_MODE_SET;
        (info.panX, info.panY, info.zoom) = (0.0, 0.0, 1.0);
        assert_eq!(rfNodeGraphSetView(ctx, graph, &info), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 640.0, 440.0), RF_SUCCESS);
        let mut action: RfAction = std::mem::zeroed();
        action.sType = RF_STRUCTURE_TYPE_ACTION;
        while rfNextAction(ctx, &mut action) == RF_SUCCESS {}
        let (from, to) = (rect(node("a-out")), rect(node("b-in")));
        let mut input: RfInputEvent = std::mem::zeroed();
        input.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        for (t, r) in [(RF_INPUT_POINTER_MOVE, from), (RF_INPUT_POINTER_DOWN, from), (RF_INPUT_POINTER_MOVE, to), (RF_INPUT_POINTER_UP, to)] {
            input.r#type = t;
            (input.x, input.y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
            assert_eq!(rfInput(ctx, &input), RF_SUCCESS);
        }
        let mut names = Vec::new();
        while rfNextAction(ctx, &mut action) == RF_SUCCESS {
            let name = String::from_utf8_lossy(std::slice::from_raw_parts(action.name.cast::<u8>(), action.nameLength)).into_owned();
            let payload = String::from_utf8_lossy(std::slice::from_raw_parts(action.payload.string.cast::<u8>(), action.payload.stringLength)).into_owned();
            names.push(format!("{name} {payload}"));
        }
        assert_eq!(names, vec!["graph.connect a.out->b.in"]);
        let mut count = 0u32;
        assert_eq!(rfGetChildCount(ctx, graph, &mut count), RF_SUCCESS);
        assert_eq!(count, 3, "two nodes and the new edge");
        rfDestroyContext(ctx);
    }
}
