//! The widgets of the groups (Cargo features) this build left out. Markup
//! that uses one gets an "unknown element" error that names the feature to
//! turn on, instead of a guess at a similar name.

use renderfi::Ui;

/// The elements an app writes in markup, by the feature that has them.
/// (The parts a widget makes itself are not here.)
const GROUPS: &[(&str, bool, &[&str])] = &[
    ("basic", cfg!(feature = "basic"), &[
        "button", "select", "option", "menu-bar", "menu", "menu-item", "menu-separator", "context-menu", "checkbox", "toggle", "slider",
        "number-field", "time-ruler", "combo-box", "dialog", "toolbar", "toolbar-separator", "tabs", "tab", "accordion", "accordion-section",
        "radio-group", "radio", "segmented", "segment", "progress", "spinner", "breadcrumbs", "crumb", "search-field", "password-field", "carousel",
    ]),
    ("tree-view", cfg!(feature = "tree-view"), &["tree-view", "tree-columns", "tree-column", "tree-template", "tree-cell"]),
    ("property-grid", cfg!(feature = "property-grid"), &["property-grid"]),
    ("pickers", cfg!(feature = "pickers"), &["date-picker", "time-picker", "color-picker"]),
    ("dock", cfg!(feature = "dock"), &["dock", "dock-split", "dock-area", "dock-panel"]),
    ("data-grid", cfg!(feature = "data-grid"), &["data-grid"]),
    ("code-editor", cfg!(feature = "code-editor"), &["code-editor"]),
];

/// The node graph has a crate of its own.
const NODE_GRAPH: &[&str] = &["node-graph", "graph-node", "node-port", "graph-edge", "graph-minimap", "graph-controls", "graph-panel"];

/// Tell the UI why the widgets of the groups that are off are missing.
pub(crate) fn explain(ui: &mut Ui) {
    for tag in NODE_GRAPH {
        ui.explain_missing_element(tag, "the node graph is in the crate rf-nodegraph: call rf_nodegraph::install(ui) before this markup is loaded");
    }
    for (feature, on, tags) in GROUPS {
        if !on {
            let note = format!("this widget needs the rf-widgets feature '{feature}', which this build leaves out");
            for tag in *tags {
                ui.explain_missing_element(tag, &note);
            }
        }
    }
}
