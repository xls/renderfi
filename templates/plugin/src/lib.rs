//! A widget as a renderfi plugin: the `tag-chip` type and a function of
//! the plugin's spec (`rfTagsSetCount`, tags.rfspec). One crate, three
//! builds (see Cargo.toml): linked into an app (static) or loaded from a
//! folder (dynamic, hot reload). The code is the same.
//!
//! The plugin calls renderfi only through `rf_plugin::api()`, the table
//! its entry gets, so the cdylib has no renderfi code in it.
#![allow(non_snake_case)] // the C ABI names its parameters like C

// region: plugin
use rf_plugin::abi::*;
use rf_plugin::{Plugin, check, text};

/// The calls with values and the registration of the functions of
/// tags.rfspec (written by rf-gen: do not edit).
mod functions;

/// The entry: what the plugin adds to a context. All of it belongs to the
/// plugin's owner: unloading the plugin takes it away again.
fn install(p: &Plugin) -> Result<(), RfResult> {
    register_chip(p)?;
    check(functions::register_functions(p.api, p.context))?;
    Ok(())
}

rf_plugin::plugin! { name: tags, version: "0.1.0", widgets: "tag-chip", providers: "", install: install }
// endregion

// region: widget
/// `tag-chip`: a `text` with a look of its own. The defaults are the
/// lowest layer of the cascade: the app's CSS and skin change every one
/// (`tag-chip { background-color: var(--rf-accent) }`), and `:hover`,
/// transitions and `::part` work as on any node.
fn register_chip(p: &Plugin) -> Result<(), RfResult> {
    let field = |name: &'static str, value: &'static str| {
        let mut f: RfField = unsafe { std::mem::zeroed() };
        (f.name, f.nameLength) = text(name);
        f.value.r#type = RF_VALUE_TYPE_STRING;
        (f.value.string, f.value.stringLength) = text(value);
        f
    };
    let defaults = [
        field("padding", "2px 8px"),
        field("border-radius", "9px"),
        field("background-color", "#3a3f48"),
        field("font-size", "11px"),
        field("role", "status"),
    ];
    let mut info: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    (info.name, info.nameLength) = text("tag-chip");
    (info.base, info.baseLength) = text("text");
    (info.doc, info.docLength) = text("A small label with a count or a word (the tags plugin).");
    (info.pDefaults, info.defaultCount) = (defaults.as_ptr(), defaults.len() as u32);
    let mut ty = 0;
    check(unsafe { (p.api.rfRegisterType)(p.context, &info, &mut ty) })?;
    Ok(())
}
// endregion

// region: function
/// Show a count on a chip (tags.rfspec). An `extern "C"` function: a C
/// app that links the plugin in calls it by its name, and the registry
/// gives it to script hosts and to apps that load the plugin at run time.
///
/// # Safety
///
/// `context` is a live context, on its owner thread, and the plugin is
/// installed in it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTagsSetCount(context: RfContext, node: RfNode, count: u32) -> RfResult {
    let api = rf_plugin::api();
    let number = count.to_string();
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    v.r#type = RF_VALUE_TYPE_STRING;
    (v.string, v.stringLength) = text(&number);
    let (name, len) = text("text");
    unsafe { (api.rfSetProperty)(context, node, (api.rfIntern)(context, name, len), &v) }
}
// endregion
