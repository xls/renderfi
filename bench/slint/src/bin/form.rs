include!(concat!(env!("OUT_DIR"), "/form.rs"));

use std::cell::Cell;
use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

const INITIAL: [&str; 5] = ["Alice", "a@b.co", "42", "abcd", "short"];
const INVALID: [&str; 5] = ["", "nope", "500", "ab", "this is far too long"];

/// The error text for field j with text t, or "" when it is valid.
fn validate(j: usize, t: &str) -> &'static str {
    match j % 5 {
        0 if t.is_empty() => "Required",
        1 if !t.find('@').is_some_and(|at| t[at + 1..].contains('.')) => "Invalid email",
        2 if !t.parse::<i64>().is_ok_and(|n| (0..=120).contains(&n)) => "0 to 120",
        3 if t.chars().count() < 3 => "At least 3 characters",
        4 if t.chars().count() > 10 => "At most 10 characters",
        _ => "",
    }
}

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    let fields = Rc::new(VecModel::from(
        (0..50)
            .map(|j| Field { text: INITIAL[j % 5].into(), error: SharedString::new() })
            .collect::<Vec<_>>(),
    ));
    app.set_fields(ModelRc::from(fields.clone()));
    let invalid = Rc::new(Cell::new(0usize));

    // The input's change handler: store the text, validate this field,
    // update the Submit button.
    let on_edit = {
        let (weak, fields, invalid) = (app.as_weak(), fields.clone(), invalid.clone());
        move |j: i32, text: SharedString| {
            let j = j as usize;
            let mut f = fields.row_data(j).unwrap();
            let was_bad = !f.error.is_empty();
            let err = validate(j, &text);
            let bad = !err.is_empty();
            f.text = text;
            if f.error != err {
                f.error = err.into();
            }
            fields.set_row_data(j, f);
            invalid.set(invalid.get() + bad as usize - was_bad as usize);
            weak.unwrap().set_all_valid(invalid.get() == 0);
        }
    };
    let handler = on_edit.clone();
    app.on_edited(move |j, t| handler(j, t));

    // Frame k sets field k % 50 to its invalid value (even rounds) or back
    // to its initial value (odd rounds), then runs the change handler.
    bench_slint::run(&app, 600, move |k| {
        let j = k % 50;
        let text = if (k / 50) % 2 == 0 { INVALID[j % 5] } else { INITIAL[j % 5] };
        on_edit(j as i32, text.into());
    });
}
