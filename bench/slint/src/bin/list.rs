include!(concat!(env!("OUT_DIR"), "/list.rs"));

use bench_slint::hash;
use slint::{Model, ModelNotify, ModelTracker, ModelRc};

const STATUS: [&str; 4] = ["Open", "Closed", "Pending", "Review"];

/// A model that makes row i when the ListView asks for it.
struct Rows {
    notify: ModelNotify,
}

impl Model for Rows {
    type Data = Row;

    fn row_count(&self) -> usize {
        10_000
    }

    fn row_data(&self, i: usize) -> Option<Row> {
        if i >= 10_000 {
            return None;
        }
        let h = hash(i as u32);
        let v = h % 100_000;
        Some(Row {
            num: format!("{:05}", i + 1).into(),
            name: format!("Item {}", i + 1).into(),
            value: format!("{}.{:02}", v / 100, v % 100).into(),
            status: STATUS[(h % 4) as usize].into(),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    app.set_rows(ModelRc::new(Rows { notify: ModelNotify::default() }));
    let weak = app.as_weak();
    // Frame k scrolls to k * 40 px, set from code.
    bench_slint::run(&app, 600, move |k| {
        weak.unwrap().set_scroll_y(k as f32 * 40.0);
    });
}
