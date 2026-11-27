include!(concat!(env!("OUT_DIR"), "/hello.rs"));

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    let weak = app.as_weak();
    // Frame k sets the label to "Clicked k times", as the click handler would.
    bench_slint::run(&app, 300, move |k| {
        weak.unwrap().set_count(k as i32);
    });
}
