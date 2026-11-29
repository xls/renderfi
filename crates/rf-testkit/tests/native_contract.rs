//! The checklist of native widgets finds a widget that breaks a rule: one
//! widget keeps every rule, and each of the others breaks one on purpose.

use renderfi::native::{Event, Handled, NativeWidget, Painter, Selectable, Size};
use renderfi::{Clip, EditCommand, Key, Rect, Ui, Value, WidgetCx};
use rf_testkit::{NativeCase, Rule, check_native_widgets};

/// What a test widget does wrong.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// It takes the focus, but looks the same with it.
    NoRing,
    /// It asks for a cursor that is no CSS keyword.
    Cursor,
    /// It uses the Tab key.
    Tab,
    /// It copies on its own, but says that it offers nothing.
    HiddenCopy,
    /// It says it is selected as a whole, but gives nothing to copy.
    EmptyCopy,
}

struct Chip {
    fault: Fault,
    whole: bool,
}

impl NativeWidget for Chip {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(120.0, 30.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let all = Rect::new(0.0, 0.0, cx.size().width, cx.size().height);
        p.rounded_rect(all, 4.0, 0xFF30_5070);
        if self.fault != Fault::NoRing {
            cx.focus_ring(p, all, 4.0);
        }
    }

    fn event(&mut self, _cx: &mut WidgetCx, event: &Event) -> Handled {
        match event {
            Event::Key { key: Key::Tab, pressed: true, .. } if self.fault == Fault::Tab => Handled::Yes,
            _ => Handled::No,
        }
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        if self.fault == Fault::HiddenCopy && command == EditCommand::Copy {
            cx.copy_to_clipboard("secret".into());
            return Handled::Yes;
        }
        Handled::No
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some(if self.fault == Fault::Cursor { "hand" } else { "pointer" })
    }

    fn selectable(&self) -> Selectable<'_> {
        if self.whole { Selectable::Whole } else { Selectable::None }
    }

    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        (self.whole && self.fault != Fault::EmptyCopy).then(|| Clip { text: "chip".into(), html: None })
    }
}

/// A UI with one type per fault.
fn make() -> Box<Ui> {
    let mut ui = Ui::with_threads(1);
    let named = [("focusable", Value::Bool(true)), ("role", Value::from("button")), ("label", Value::from("Chip"))];
    for (name, fault, whole) in [
        ("good", Fault::None, false),
        ("good-whole", Fault::None, true),
        ("no-ring", Fault::NoRing, false),
        ("bad-cursor", Fault::Cursor, false),
        ("eats-tab", Fault::Tab, false),
        ("hidden-copy", Fault::HiddenCopy, false),
        ("empty-copy", Fault::EmptyCopy, true),
    ] {
        ui.register_native(name, "box", vec![], &named, move |_| Box::new(Chip { fault, whole })).unwrap();
    }
    // a type with no role and no name
    ui.register_native("no-name", "box", vec![], &[], |_| Box::new(Chip { fault: Fault::None, whole: false })).unwrap();
    Box::new(ui)
}

#[test]
fn the_checklist_names_the_widget_and_the_rule_it_breaks() {
    let problems = check_native_widgets(&make, &[]);
    let broken: Vec<(&str, &str)> = problems
        .iter()
        .map(|p| {
            let ty = p.split_once('>').unwrap().0.trim_start_matches('<');
            let rule = p.split("the rule ").nth(1).unwrap().split(':').next().unwrap();
            (ty, rule)
        })
        .collect();
    assert_eq!(broken, [("no-ring", "FocusRing"), ("bad-cursor", "Cursor"), ("eats-tab", "TabOut"), ("hidden-copy", "Copy"), ("empty-copy", "Copy"), ("no-name", "ScreenReader")], "{}", problems.join("\n"));
    // every text says what to do
    assert!(problems[0].contains("focus_ring"), "{}", problems[0]);
    assert!(problems[1].contains("'hand'"), "{}", problems[1]);
}

#[test]
fn a_rule_can_be_left_out_for_a_type_with_a_reason() {
    let cases = [
        NativeCase::new("no-ring").skip(Rule::FocusRing, "this test: the widget shows the focus in another way"),
        NativeCase::new("bad-cursor").skip(Rule::Cursor, "this test"),
        NativeCase::new("eats-tab").skip(Rule::TabOut, "this test"),
        NativeCase::new("hidden-copy").skip(Rule::Copy, "this test"),
        NativeCase::new("empty-copy").skip(Rule::Copy, "this test"),
        NativeCase::new("no-name").markup(r#"<no-name id="w" label="A name from the markup"/>"#),
    ];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // a case for a type that is not registered is a problem: a renamed type must not go unchecked
    let problems = check_native_widgets(&make, &[NativeCase::new("gone")]);
    assert!(problems.iter().any(|p| p.starts_with("<gone>")), "{}", problems.join("\n"));
}
