//! A script host in Rust (docs/guide/scripting.md): a toy language, the
//! registry, and a component whose script counts.
//!
//!   cargo run --release -p renderfi --example guide_scripts   # -> out/guide/scripts.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::base_ui;
use renderfi::{Action, Diagnostic, Input, Modifiers, NodeId, PointerButton, ScriptCall, ScriptDiagnostic, ScriptHost, ScriptId, ScriptSection, Ui, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub fn main() {
    let mut ui = base_ui();
    let root = counters(&mut ui).expect("the page loads");
    ui.set_root(root).unwrap();
    ui.update(520.0, 160.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    // the script of the component takes the clicks of its instances
    let b = ui.find("b").unwrap();
    let big = ui.select_in(Some(b), ".big", 1).unwrap()[0];
    assert!(click(&mut ui, big).is_empty(), "the script took the action");
    assert_eq!(ui.get(b, "count"), Ok(Value::Int(15)));
    assert_eq!(ui.get(ui.find("a").unwrap(), "count"), Ok(Value::Int(0)));
    // a text that does not build is refused, and the old functions stay
    let id = ui.scripts()[0].id;
    let problems = ui.reload_script(id, "inc: add count 1\nbig: multiply count 10\n").unwrap_err();
    assert_eq!((problems[0].line, problems[0].message.as_str()), (2, "write `name: add prop number`"));
    assert!(click(&mut ui, big).is_empty());
    assert_eq!(ui.get(b, "count"), Ok(Value::Int(25)));
    ui.take_warnings();
    ui.update(520.0, 160.0);
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/scripts.png", &renderfi::ImageOptions::new(520, 160)).unwrap();
}

// region: host
/// A script host for a toy language. Each line is a function:
/// `NAME: add PROP NUMBER` adds a number to a prop of the component
/// instance the action came from.
#[derive(Default)]
struct StepHost {
    /// The functions of each loaded section.
    sections: Mutex<HashMap<ScriptId, Vec<Step>>>,
}

struct Step {
    name: String,
    prop: String,
    by: i64,
}

/// Build a text. Err: the problems, with the line in the text.
fn build(source: &str) -> Result<Vec<Step>, Vec<ScriptDiagnostic>> {
    let (mut steps, mut problems) = (Vec::new(), Vec::new());
    for (i, line) in source.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [] => {}
            [name, "add", prop, by] if name.ends_with(':') && by.parse::<i64>().is_ok() => {
                steps.push(Step { name: name.trim_end_matches(':').to_string(), prop: prop.to_string(), by: by.parse().unwrap() });
            }
            _ => problems.push(ScriptDiagnostic::error(i as u32 + 1, 1, "write `name: add prop number`")),
        }
    }
    if problems.is_empty() { Ok(steps) } else { Err(problems) }
}

impl ScriptHost for StepHost {
    fn load(&self, _ui: &mut Ui, section: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
        let steps = build(&section.source)?;
        self.sections.lock().unwrap().insert(section.id, steps);
        Ok(())
    }

    fn unload(&self, _ui: &mut Ui, section: &Arc<ScriptSection>) {
        self.sections.lock().unwrap().remove(&section.id);
    }

    fn reload(&self, ui: &mut Ui, section: &Arc<ScriptSection>, _old_source: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        // a text that does not build returns its problems here, before
        // the old functions are replaced: the old code keeps running
        self.load(ui, section)
    }

    fn call(&self, ui: &mut Ui, section: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        // find the function, and let go of the lock before the UI is used
        let found = self.sections.lock().unwrap().get(&section.id).and_then(|steps| steps.iter().find(|s| s.name == call.name).map(|s| (s.prop.clone(), s.by)));
        let Some((prop, by)) = found else { return false }; // not ours: the action goes on
        // the state of one instance is in its props
        if let Ok(Value::Int(n)) = ui.get(call.instance, prop.as_str()) {
            let _ = ui.set(call.instance, prop.as_str(), n + by);
        }
        true
    }
}
// endregion

// region: use
const PAGE: &str = r#"
<box style="flex-direction: column; gap: 8; padding: 16">
  <component name="step-counter" scoped props="count:int=0" style="flex-direction: row; gap: 8; align-items: center">
    <script type="text/x-steps">
      inc: add count 1
      big: add count 10
    </script>
    <text>{count}</text>
    <text class="inc" on-click="inc" style="padding: 4 10; background-color: #2c3e50">+1</text>
    <text class="big" on-click="big" style="padding: 4 10; background-color: #2c3e50">+10</text>
  </component>
  <step-counter id="a"/>
  <step-counter id="b" count="5"/>
</box>"#;

/// Register the host, then load markup that has a script of its type.
pub fn counters(ui: &mut Ui) -> Result<NodeId, Vec<Diagnostic>> {
    ui.register_script_host(&["text/x-steps"], Arc::new(StepHost::default())).expect("the type has no host yet");
    ui.load_markup(PAGE) // the host's load() runs in here, before the template is built
}

/// A click. The scripts take the actions that are theirs; the rest is the app's.
pub fn click(ui: &mut Ui, node: NodeId) -> Vec<Action> {
    let r = ui.layout(node).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.run_script_actions(&mut actions);
    actions
}
// endregion
