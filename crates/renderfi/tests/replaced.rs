//! Pictures in boxes (CSS replaced elements): an `<img>` with an SVG
//! source is sized, fitted and cut like one with pixels, and
//! `border-radius` rounds the picture. Drawn on the CPU (fatmap); the
//! commands are the ones the GPU renderers draw.

use renderfi::Ui;

/// An SVG of 800 x 450: a light rect and a circle that runs past its
/// right and bottom edges (from the React port's `probes/card-bits.rfml`).
const SVG: &str = "data:image/svg+xml;utf8,%3Csvg%20xmlns%3D'http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg'%20width%3D'800'%20height%3D'450'%3E%3Crect%20width%3D'800'%20height%3D'450'%20fill%3D'%23f2e3c6'%2F%3E%3Ccircle%20cx%3D'640'%20cy%3D'360'%20r%3D'150'%20fill%3D'%23e85d75'%2F%3E%3C%2Fsvg%3E";

/// A PNG of 16 x 9 pixels, all #c83232.
fn png() -> String {
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in bytes {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn adler(bytes: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &x in bytes {
            a = (a + x as u32) % 65521;
            b = (b + a) % 65521;
        }
        b << 16 | a
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let c = crc(&out[start..]);
        out.extend(c.to_be_bytes());
    };
    let (w, h) = (16u32, 9u32);
    // (each row: filter 0, then the pixels)
    let row: Vec<u8> = std::iter::once(0).chain([0xC8, 0x32, 0x32, 0xFF].repeat(w as usize)).collect();
    let raw = row.repeat(h as usize);
    // (zlib without compression: one stored block)
    let mut z = vec![0x78, 0x01, 1];
    z.extend((raw.len() as u16).to_le_bytes());
    z.extend((!(raw.len() as u16)).to_le_bytes());
    z.extend(&raw);
    z.extend(adler(&raw).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    format!("data:image/png;base64,{}", base64(&png))
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { A[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Load `markup` in a `w x h` window, with every picture decoded.
fn load(markup: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(w, h);
    let t = rf_util::time::Instant::now();
    while ui.images_loading() > 0 || ui.assets_pending() > 0 {
        assert!(t.elapsed().as_secs() < 10, "the pictures did not load");
        std::thread::sleep(std::time::Duration::from_millis(1));
        ui.update(w, h);
    }
    ui.update(w, h);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// The channels of an ARGB pixel.
fn rgb(p: u32) -> [i32; 3] {
    [(p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32]
}

fn near(p: u32, want: [i32; 3], by: i32) -> bool {
    rgb(p).iter().zip(want).all(|(a, b)| (a - b).abs() <= by)
}

/// The card of the port: a span made a block holds a positioned span
/// (inset: 6px) with a picture that covers it and an ::after tint.
/// Chromium: the photo is 188 x 121.3 at 6, 6 in the head, the picture
/// covers it (object-fit: cover), nothing outside it, a 40 % tint over it.
#[test]
fn an_svg_picture_covers_its_box_in_a_span_card() {
    let markup = format!(
        r#"<link rel="preset" href="html">
<body style="background: #111; margin: 0; padding: 10px">
  <style>
    .head {{ position: relative; isolation: isolate; display: block; width: 200px; aspect-ratio: 3 / 2; background: #ee99ee }}
    .photo {{ position: absolute; inset: 6px; z-index: -1; overflow: hidden }}
    .photo::after {{ content: ""; position: absolute; inset: 0; background: rgb(0 0 0 / .4) }}
    .photo img {{ position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover }}
  </style>
  <span class="head"><span id="photo" class="photo"><img id="img" alt="" src="{SVG}"></span></span>
</body>"#
    );
    let mut ui = load(&markup, 240.0, 160.0);
    let photo = rect(&ui, "photo");
    assert_eq!((photo.0, photo.1, photo.2), (16.0, 16.0, 188.0));
    assert!((photo.3 - 121.333).abs() < 0.01, "{photo:?}");
    assert_eq!(rect(&ui, "img"), photo);
    let tint = ui.context().node(ui.find("photo").unwrap()).unwrap().children.last().copied().unwrap();
    let t = ui.layout(tint).unwrap().rect;
    assert_eq!((t.x, t.y, t.width, t.height), photo, "the ::after tint covers the photo");
    let shot = ui.render(240, 160, 1.0);
    // the light rect under a 40 % black tint, at all four corners of the box
    let light = [0xF2, 0xE3, 0xC6].map(|c| c * 6 / 10);
    for (x, y) in [(17, 17), (202, 17), (17, 135), (100, 60)] {
        assert!(near(shot.pixel(x, y), light, 3), "({x}, {y}): {:08x}", shot.pixel(x, y));
    }
    // the circle (cover: 0.27 px per unit, cut 13.8 px at the left)
    let pink = [0xE8, 0x5D, 0x75].map(|c| c * 6 / 10);
    assert!(near(shot.pixel(175, 120), pink, 3), "{:08x}", shot.pixel(175, 120));
    // the head shows around the photo
    assert!(near(shot.pixel(12, 12), [0xEE, 0x99, 0xEE], 2));
    // the span stops being positioned and is again: an update equals a full build
    let photo_node = ui.find("photo").unwrap();
    for on in [false, true] {
        if on {
            ui.add_class(photo_node, "photo").unwrap();
        } else {
            ui.remove_class(photo_node, "photo").unwrap();
        }
        ui.update(240.0, 160.0);
        let full = load(&if on { markup.clone() } else { markup.replace(r#"id="photo" class="photo""#, r#"id="photo""#) }, 240.0, 160.0);
        assert_eq!(ui.dump_tree(), full.dump_tree(), "photo = {on}");
    }
}

/// An SVG picture is cut at its own viewport: with object-fit: contain in
/// a square box, the circle that runs past the picture's bottom edge does
/// not show below it. Raster and SVG pictures are placed alike.
#[test]
fn an_svg_picture_is_cut_at_its_viewport() {
    let markup = format!(
        r#"<link rel="preset" href="html">
<body style="background: #000; margin: 0">
  <img id="svg" src="{SVG}" style="display: block; width: 200px; height: 200px; object-fit: contain">
  <img id="svg2" src="{SVG}" style="display: block; width: 200px; height: 200px; object-fit: contain; object-position: left top">
</body>"#
    );
    let mut ui = load(&markup, 200.0, 400.0);
    let shot = ui.render(200, 400, 1.0);
    // contain: 200 x 112.5 from y 43.75; the circle's middle at 160, 133.75, radius 37.5
    assert!(near(shot.pixel(160, 150), [0xE8, 0x5D, 0x75], 2), "inside the picture");
    assert_eq!(shot.pixel(160, 160) & 0xFF_FFFF, 0, "below the picture: nothing ({:08x})", shot.pixel(160, 160));
    assert_eq!(shot.pixel(100, 40) & 0xFF_FFFF, 0, "above the picture: nothing");
    // object-position: left top puts it at the top of its box
    assert!(near(shot.pixel(100, 205), [0xF2, 0xE3, 0xC6], 2));
    assert_eq!(shot.pixel(100, 320) & 0xFF_FFFF, 0);
}

/// `border-radius` rounds a picture with no overflow: 50 %, a variable in
/// style, a rule, and an avatar with position: absolute and object-fit:
/// cover; for a PNG and an SVG; with a border and padding the curves are
/// those of the content box. Chromium: circles. At scale 1 and 2 the
/// corners are clear and the edge is smooth.
#[test]
fn border_radius_rounds_a_picture() {
    let png = png();
    let markup = format!(
        r#"<link rel="preset" href="html">
<body style="background: #000; margin: 0; padding: 10px; display: flex; gap: 10px">
  <style> :root {{ --r-pill: 999px }} .r {{ width: 60px; height: 60px; border-radius: var(--r-pill) }} </style>
  <img id="a" src="{png}" style="width: 60px; height: 60px; border-radius: 50%">
  <img id="b" src="{png}" style="width: 60px; height: 60px; border-radius: var(--r-pill)">
  <img id="c" class="r" src="{png}">
  <div style="position: relative; width: 60px; height: 60px"><img id="d" src="{png}" style="position: absolute; left: -1px; top: -1px; width: 62px; height: 62px; border-radius: var(--r-pill); object-fit: cover; z-index: 1"></div>
  <img id="e" src="{SVG}" style="width: 60px; height: 60px; border-radius: 50%; object-fit: cover">
  <img id="f" src="{png}" style="width: 60px; height: 60px; border-radius: 50%; object-fit: contain; object-position: 0 0">
  <img id="g" src="{png}" style="width: 40px; height: 40px; padding: 5px; border: 5px solid #0000ff; border-radius: 50%">
</body>"#
    );
    let mut ui = load(&markup, 520.0, 80.0);
    let red = [0xC8, 0x32, 0x32];
    for scale in [1.0f32, 2.0] {
        let shot = ui.render(520, 80, scale);
        let at = |x: f32, y: f32| shot.pixel((x * scale) as u32, (y * scale) as u32);
        for id in ["a", "b", "c", "d", "e"] {
            let (x, y, w, h) = rect(&ui, id);
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            if id != "e" {
                assert!(near(at(cx, cy), red, 2), "{id} at {scale}: the middle");
            }
            // the corners are clear, the middle of each side is not
            for (px, py) in [(x + 2.0, y + 2.0), (x + w - 3.0, y + 2.0), (x + 2.0, y + h - 3.0), (x + w - 3.0, y + h - 3.0)] {
                assert_eq!(at(px, py) & 0xFF_FFFF, 0, "{id} at {scale}: a corner ({px}, {py}) {:08x}", at(px, py));
            }
            for (px, py) in [(cx, y + 1.0), (x + 1.0, cy), (cx, y + h - 1.5), (x + w - 1.5, cy)] {
                assert!(at(px, py) & 0xFF_FFFF != 0, "{id} at {scale}: a side ({px}, {py})");
            }
            // the edge is smooth: a pixel on the circle is between the two
            let d = 0.5f32.sqrt() * w / 2.0;
            let edge = rgb(at(cx - d, cy - d))[0];
            assert!(edge > 0 && edge < 0xC8 - 2 || id == "e", "{id} at {scale}: the edge {edge}");
        }
        // contain at the top left: the picture is 60 x 33.75 and its corners are cut too
        let (x, y, ..) = rect(&ui, "f");
        assert_eq!(at(x + 1.0, y + 1.0) & 0xFF_FFFF, 0, "f at {scale}");
        assert!(near(at(x + 30.0, y + 20.0), red, 2));
        // the content box's curves: inside the border and the padding
        let (x, y, w, _) = rect(&ui, "g");
        assert!(near(at(x + w / 2.0, y + 2.0), [0, 0, 0xFF], 2), "the border");
        assert_eq!(at(x + w / 2.0, y + 7.0) & 0xFF_FFFF, 0, "the padding");
        assert!(near(at(x + w / 2.0, y + 12.0), red, 2), "the picture");
        // (24.7 px from the middle: past the inner curve of 20 px)
        assert!(rgb(at(x + 12.0, y + 12.0))[0] < 8, "the picture's corner is cut by the inner curve at {scale}: {:08x}", at(x + 12.0, y + 12.0));
    }
}
