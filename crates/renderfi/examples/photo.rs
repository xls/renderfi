//! A photo viewer: decode an image file (PNG, JPEG, BMP, TGA, QOI, PSD,
//! HDR, DDS, ICO), show it in a UI and write the UI to out/photo.png.
//!   cargo run --release -p renderfi --example photo -- path/to/file.jpg
use renderfi::Ui;

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: photo <image file>");
        std::process::exit(2);
    };
    let mut ui = Ui::new();
    let t = rf_util::time::Instant::now();
    if let Err(e) = ui.load_image_file("photo", &path) {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let meta = ui.image_codecs().probe(&renderfi::rf_image::Source::from_path(&path).expect("file was just read")).ok();
    let (w, h, format) = meta.map_or((0, 0, "?"), |m| (m.width, m.height, m.format));
    let name = std::path::Path::new(&path).file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned());
    let root = ui
        .load_markup(&format!(
            r##"<box style="flex-direction: column; padding: 12; gap: 8; background-color: #1d1f23; color: #d8dbe0">
                 <text style="font-size: 16; font-weight: bold">{name} <span style="color: #9aa0aa">· {w} x {h} {format}, decoded in {ms:.1} ms</span></text>
                 <box style="flex-grow: 1; border-radius: 6; overflow: hidden; border-width: 1; border-color: #3a3f47; background-color: #121316">
                   <image src="photo" fit="contain" style="flex-grow: 1"/>
                 </box>
               </box>"##
        ))
        .expect("markup parses");
    ui.set_root(root).expect("root");
    std::fs::create_dir_all("out").ok();
    ui.render_to_image("out/photo.png", &renderfi::ImageOptions::new(960, 720)).expect("write out/photo.png");
    for w in ui.take_warnings() {
        eprintln!("warning: {w}");
    }
    println!("{name}: {w} x {h} {format}, decoded in {ms:.1} ms; wrote out/photo.png");
}
