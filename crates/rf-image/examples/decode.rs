//! Decode image files and print the time each takes (best of 5).
//!   cargo run --release -p rf-image --example decode -- a.jpg b.png
//! `--ppm out.ppm` also writes the last image as binary PPM (RGB, alpha
//! dropped) for comparing with other decoders.
use rf_image::{DecodeOptions, Registry, Source};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let ppm = args.iter().position(|a| a == "--ppm").map(|i| {
        args.remove(i);
        args.remove(i)
    });
    let reg = Registry::standard();
    let mut last = None;
    for path in &args {
        let src = match Source::from_path(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        let mut best = f64::MAX;
        let mut result = None;
        for _ in 0..5 {
            let t = rf_util::time::Instant::now();
            let r = reg.decode(&src, &DecodeOptions::default());
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            result = Some(r);
        }
        match result {
            Some(Ok(img)) => {
                println!("{path}: {} x {} in {best:.1} ms", img.width(), img.height());
                last = Some(img);
            }
            Some(Err(e)) => println!("{path}: {e}"),
            None => {}
        }
    }
    if let (Some(out), Some(img)) = (ppm, last) {
        let mut data = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
        for y in 0..img.height() {
            for x in 0..img.width() {
                data.extend_from_slice(&img.rgba(x, y)[..3]);
            }
        }
        std::fs::write(&out, data).expect("write ppm");
    }
}
