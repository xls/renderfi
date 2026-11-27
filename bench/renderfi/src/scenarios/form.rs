//! C. form: 50 text fields with validation, changed from code.

use crate::Scenario;
use renderfi::{NodeId, Ui, atoms};

pub const FIELDS: usize = 50;
const INITIAL: [&str; 5] = ["Alice", "a@b.co", "42", "abcd", "short"];
const INVALID: [&str; 5] = ["", "nope", "500", "ab", "this is far too long"];
const ERRORS: [&str; 5] = ["Required", "Invalid email", "0 to 120", "At least 3 characters", "At most 10 characters"];

/// The rule of SCENARIOS.md for `rule` (field number modulo 5).
pub fn valid(rule: usize, text: &str) -> bool {
    match rule {
        0 => !text.is_empty(),
        1 => text.split_once('@').is_some_and(|(_, host)| host.contains('.')),
        2 => text.parse::<i64>().is_ok_and(|n| (0..=120).contains(&n)),
        3 => text.chars().count() >= 3,
        _ => text.chars().count() <= 10,
    }
}

#[derive(Default)]
pub struct Form {
    inputs: Vec<NodeId>,
    errors: Vec<NodeId>,
    submit: Option<NodeId>,
    bad: Vec<bool>,
}

impl Form {
    /// What the input's change handler does: check the field, show the
    /// error, and enable Submit only when every field is right.
    fn validate(&mut self, ui: &mut Ui, j: usize, text: &str) {
        let ok = valid(j % 5, text);
        self.bad[j] = !ok;
        ui.set(self.errors[j], atoms::TEXT, if ok { "" } else { ERRORS[j % 5] }).unwrap();
        ui.set_class(self.inputs[j], "bad", !ok).unwrap();
        ui.set(self.submit.unwrap(), atoms::DISABLED, self.bad.iter().any(|b| *b)).unwrap();
    }
}

impl Scenario for Form {
    const NAME: &'static str = "form";
    const FRAMES: usize = 600;
    const WIDGETS: bool = true;

    fn markup(&self) -> String {
        let column = |from: usize| {
            (from..from + FIELDS / 2)
                .map(|j| {
                    format!(
                        r#"<box class="row" style="height: 28; gap: 8"><text style="width: 90">Field {}</text><input id="f{j}" class="field" style="width: 200" text="{}"/><text id="e{j}" class="err"/></box>"#,
                        j + 1,
                        INITIAL[j % 5]
                    )
                })
                .collect::<String>()
        };
        format!(
            r#"<box class="app">
  <style>
    .err {{ width: 150; color: var(--danger) }}
    .field.bad {{ border-color: var(--danger) }}
    .col {{ flex-direction: column; padding: 0 12 }}
  </style>
  <text class="title">Form</text>
  <box class="row" style="align-items: flex-start"><box class="col">{}</box><box class="col">{}</box></box>
  <box class="row" style="padding: 8 12"><button id="submit" class="btn"><text>Submit</text></button></box>
</box>"#,
            column(0),
            column(FIELDS / 2)
        )
    }

    fn setup(&mut self, ui: &mut Ui) {
        self.inputs = (0..FIELDS).map(|j| ui.find(&format!("f{j}")).unwrap()).collect();
        self.errors = (0..FIELDS).map(|j| ui.find(&format!("e{j}")).unwrap()).collect();
        self.submit = ui.find("submit");
        self.bad = vec![false; FIELDS];
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        let j = k % FIELDS;
        let text = if (k / FIELDS).is_multiple_of(2) { INVALID[j % 5] } else { INITIAL[j % 5] };
        ui.set(self.inputs[j], atoms::TEXT, text).unwrap();
        self.validate(ui, j, text);
    }
}
