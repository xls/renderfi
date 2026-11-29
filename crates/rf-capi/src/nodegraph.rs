//! The C API of the node graph (`rf_nodegraph`): its view and its
//! coordinates. Everything else of a graph is nodes and properties
//! (graph-node, node-port, graph-edge), which the general functions
//! reach, and its edits are actions (`graph.move`, `graph.connect`...).

use crate::generated::*;
use crate::{fail, guard, owner_ui};
use renderfi::NodeId;
use rf_nodegraph::{PointInfo, PointSpace, ViewInfo, ViewMode};

/// The text for a node that is not a node-graph.
fn not_a_graph(what: &str, node: RfNode) -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, format!("{what}: node {node} is not a node-graph (rfEnableWidgets makes the type; the node must be alive)"))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNodeGraphSetView(context: RfContext, node: RfNode, pInfo: *const RfNodeGraphViewInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_NODE_GRAPH_VIEW_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfNodeGraphSetView: pInfo->sType must be RF_STRUCTURE_TYPE_NODE_GRAPH_VIEW_INFO");
        }
        let mode = match info.mode {
            RF_NODE_GRAPH_VIEW_MODE_SET => ViewMode::Set,
            RF_NODE_GRAPH_VIEW_MODE_FIT => ViewMode::Fit,
            RF_NODE_GRAPH_VIEW_MODE_FIT_SELECTION => ViewMode::FitSelection,
            RF_NODE_GRAPH_VIEW_MODE_CENTER => ViewMode::Center,
            other => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfNodeGraphSetView: {other} is not an RfNodeGraphViewMode (SET 0, FIT 1, FIT_SELECTION 2, CENTER 3)")),
        };
        if mode == ViewMode::Set && !(info.zoom.is_finite() && info.zoom > 0.0) {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfNodeGraphSetView: zoom is {}, it must be greater than 0 for RF_NODE_GRAPH_VIEW_MODE_SET (1 shows the graph at its own size)", info.zoom));
        }
        let view = ViewInfo { mode, pan_x: info.panX, pan_y: info.panY, zoom: info.zoom, padding: info.padding };
        if rf_nodegraph::set_view(ui, NodeId(node), &view) { RF_SUCCESS } else { not_a_graph("rfNodeGraphSetView", node) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNodeGraphGetView(context: RfContext, node: RfNode, pView: *mut RfNodeGraphView) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pView.is_null() {
            return crate::null_arg("pView");
        }
        match rf_nodegraph::view(ui, NodeId(node)) {
            Some(v) => {
                unsafe { *pView = RfNodeGraphView { sType: RF_STRUCTURE_TYPE_NODE_GRAPH_VIEW, pNext: std::ptr::null(), panX: v.pan.0, panY: v.pan.1, zoom: v.zoom } };
                RF_SUCCESS
            }
            None => not_a_graph("rfNodeGraphGetView", node),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNodeGraphConvertPoint(context: RfContext, node: RfNode, pInfo: *const RfNodeGraphPointInfo, pX: *mut f32, pY: *mut f32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if pX.is_null() || pY.is_null() {
            return crate::null_arg(if pX.is_null() { "pX" } else { "pY" });
        }
        if info.sType != RF_STRUCTURE_TYPE_NODE_GRAPH_POINT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfNodeGraphConvertPoint: pInfo->sType must be RF_STRUCTURE_TYPE_NODE_GRAPH_POINT_INFO");
        }
        let space = match info.space {
            RF_NODE_GRAPH_POINT_SPACE_GRAPH_TO_WINDOW => PointSpace::GraphToScreen,
            RF_NODE_GRAPH_POINT_SPACE_WINDOW_TO_GRAPH => PointSpace::ScreenToGraph,
            other => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfNodeGraphConvertPoint: {other} is not an RfNodeGraphPointSpace (GRAPH_TO_WINDOW 0, WINDOW_TO_GRAPH 1)")),
        };
        if rf_nodegraph::view(ui, NodeId(node)).is_none() {
            return not_a_graph("rfNodeGraphConvertPoint", node);
        }
        match rf_nodegraph::convert_point(ui, NodeId(node), &PointInfo { space, x: info.x, y: info.y }) {
            Some((x, y)) => {
                unsafe { (*pX, *pY) = (x, y) };
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}
