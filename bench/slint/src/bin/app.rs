include!(concat!(env!("OUT_DIR"), "/app.rs"));

use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    let props = Rc::new(VecModel::from(
        (0..100).map(|i| SharedString::from(format!("{:.1}", i as f64 * 1.5))).collect::<Vec<_>>(),
    ));
    app.set_props(ModelRc::from(props.clone()));
    let weak = app.as_weak();
    // Frame k selects tree row k % 300 and sets property k % 100 to "k".
    bench_slint::run(&app, 300, move |k| {
        weak.unwrap().set_selected((k % 300) as i32);
        props.set_row_data(k % 100, k.to_string().into());
    });
}
