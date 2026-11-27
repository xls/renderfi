include!(concat!(env!("OUT_DIR"), "/dashboard.rs"));

use std::fmt::Write;
use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

const N: usize = 200;

fn sample(s: usize, n: usize) -> f64 {
    let (s, n) = (s as f64, n as f64);
    50.0 + 30.0 * (0.05 * n * (s + 1.0)).sin() + 10.0 * (0.31 * n + s).sin()
}

/// Series s showing samples first..first+200: path commands in a 199 x 100
/// view box (y = 0 at the top, so y = 100 - v), and the latest value.
fn series(s: usize, first: usize, buf: &mut String) -> Series {
    buf.clear();
    for i in 0..N {
        let v = sample(s, first + i);
        let _ = write!(buf, "{}{} {:.2} ", if i == 0 { 'M' } else { 'L' }, i, 100.0 - v);
    }
    let last = sample(s, first + N - 1);
    Series { value: format!("{last:.1}").into(), cmds: buf.as_str().into() }
}

fn main() {
    bench_slint::init();
    let app = App::new().unwrap();
    let mut buf = String::with_capacity(N * 12);
    let model = Rc::new(VecModel::from((0..4).map(|s| series(s, 0, &mut buf)).collect::<Vec<_>>()));
    app.set_series(ModelRc::from(model.clone()));
    // Frame k adds sample 200 + k: the charts show samples k+1 ..= 200+k.
    bench_slint::run(&app, 600, move |k| {
        for s in 0..model.row_count() {
            model.set_row_data(s, series(s, k + 1, &mut buf));
        }
    });
}
