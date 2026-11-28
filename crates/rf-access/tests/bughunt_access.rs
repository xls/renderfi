//! Bug hunt: a hostile (or just buggy) screen reader. Every method of
//! every object is called with extreme numbers, over D-Bus on a private
//! `dbus-daemon` (never the user's session bus). The bridge must answer
//! every call: a panic in the bridge's thread ends accessibility for the
//! app for good.

#![cfg(target_os = "linux")]

mod common;

use common::*;
use renderfi::Ui;
use rf_access::{Bridge, Options};
use rf_dbus::{Message, PrivateBus, Value};
use rf_widgets::Widgets;
use std::time::Duration;

const W: f32 = 400.0;
const H: f32 = 600.0;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 400; height: 600">
  <box id="tools" role="toolbar" label="Tools" style="flex-direction: row">
    <box id="save" on-click="save" style="height: 20"><text>Save</text></box>
    <box id="check" role="checkbox" on-click="grid" label="Show grid" style="height: 20; width: 20"/>
  </box>
  <input id="name" text="hello wörld. Second sentence! Third?" style="height: 20"/>
  <box id="rough" role="slider" value-text="0.35" label="Roughness" focusable style="height: 20"/>
  <text id="status">Ready when you are</text>
  <data-grid id="grid" label="Parts" style="height: 200"/>
</box>"#;

fn widgets_ui(markup: &str) -> (Ui, Widgets) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let widgets = Widgets::new(&mut ui).unwrap();
    let mut t = (ui, widgets);
    frame(&mut t);
    t
}

fn frame((ui, widgets): &mut (Ui, Widgets)) {
    for _ in 0..4 {
        ui.update(W, H);
        if !widgets.frame(ui) {
            break;
        }
    }
    ui.render(W as u32, H as u32, 1.0);
}

/// The methods of an introspection text whose arguments are all `i`, `u`
/// or `s`: (interface, method, argument types).
fn methods(xml: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut iface = String::new();
    for part in xml.split('<') {
        let attr = |name: &str| part.split_once(&format!("{name}=\"")).and_then(|(_, r)| r.split_once('"')).map(|(v, _)| v.to_string());
        if part.starts_with("interface ") {
            iface = attr("name").unwrap_or_default();
        } else if part.starts_with("method ") {
            out.push((iface.clone(), attr("name").unwrap_or_default(), String::new()));
        } else if part.starts_with("arg ") && part.contains("direction=\"in\"") {
            if let (Some(m), Some(t)) = (out.last_mut(), attr("type")) {
                m.2.push_str(&t);
            }
        } else if part.starts_with("signal ") {
            // the arguments of signals are not ours
            out.push((String::new(), String::new(), "!".into()));
        }
    }
    out.retain(|(i, m, sig)| i.starts_with(ATSPI) && !m.is_empty() && sig.chars().all(|c| matches!(c, 'i' | 'u' | 's')));
    out
}

/// Every mix of extreme values for a signature of `i`, `u` and `s`.
fn extreme_args(sig: &str) -> Vec<Vec<Value>> {
    let mut all: Vec<Vec<Value>> = vec![Vec::new()];
    for c in sig.chars() {
        let values: Vec<Value> = match c {
            'i' => [i32::MIN, -1, 0, 3, i32::MAX].map(Value::I32).to_vec(),
            'u' => [0, 1, 5, u32::MAX].map(Value::U32).to_vec(),
            _ => vec![Value::str(""), Value::str("\u{e9}\u{1F600}\n")],
        };
        all = all.into_iter().flat_map(|a| values.iter().map(move |v| [a.clone(), vec![v.clone()]].concat())).collect();
    }
    all
}

/// BUG: `Table.GetIndexAt(row, column)` computes `row * columns + column`
/// in `i32` (backend/atspi/objects.rs, `table`). A large row from the
/// screen reader overflows: a panic in a build with overflow checks. The
/// bridge's thread has no `catch_unwind`, so it ends, and no object of the
/// app answers any more.
///
/// The test calls every method of every object with extreme numbers and
/// names the first call that got no answer.
#[test]
#[ignore = "bug: a screen reader call with extreme numbers ends the AT-SPI bridge thread"]
fn every_method_answers_extreme_numbers() {
    use rf_widgets::datagrid::{self, Column, VecSource};
    let Some(bus) = PrivateBus::start() else {
        eprintln!("dbus-daemon not found: skipped");
        return;
    };
    let mut t = widgets_ui(MARKUP);
    let grid = t.0.find("grid").unwrap();
    let mut source = VecSource::new(vec![Column::text("Name").width(120.0), Column::number("Qty", 0).width(80.0)]);
    source.extend((0..50i32).map(|i| vec![format!("part {i}").into(), i.into()]));
    assert!(datagrid::set_source(&mut t.0, grid, Box::new(source)));
    frame(&mut t);
    let (mut bridge, mut sr): (Bridge, Reader) = connect(&bus, Options::new("Test App"));
    bridge.update(&t.0, false);

    let objects = sr.walk();
    assert!(objects.len() > 8, "{objects:#?}");
    let mut calls = 0;
    let mut dead: Option<String> = None;
    'all: for (path, role, name) in &objects {
        let xml = {
            let m = Message::call(Some(&sr.app), path, "org.freedesktop.DBus.Introspectable", "Introspect");
            sr.c.call(m, T).unwrap().args().unwrap()[0].as_str().unwrap().to_string()
        };
        for (iface, method, sig) in methods(&xml) {
            for args in extreme_args(&sig) {
                let m = Message::call(Some(&sr.app), path, &iface, &method).with_args(&args);
                calls += 1;
                match sr.c.call(m, Duration::from_secs(2)) {
                    // an answer or an error answer: both are fine
                    Ok(_) | Err(rf_dbus::Error::Remote { .. }) => {}
                    Err(e) => {
                        dead = Some(format!("{iface}.{method}{args:?} on {path} (role {role}, {name:?}): {e}"));
                        break 'all;
                    }
                }
                // the app's side goes on meanwhile
                let _ = bridge.actions(&mut t.0);
            }
        }
    }
    eprintln!("{calls} calls on {} objects", objects.len());
    assert!(dead.is_none(), "no answer (the bridge thread is gone) after {calls} calls, for: {}", dead.unwrap());
}
