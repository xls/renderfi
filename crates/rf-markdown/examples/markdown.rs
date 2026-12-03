//! Renders docs/guide/README.md to PNGs (dark and light), then times a
//! 5,000-line document: the first render and a one-line edit.
//!
//!   cargo run --release -p rf-markdown --example markdown   # -> out/markdown-*.png

use renderfi::{Input, Ui};
use rf_markdown::Markdown;
use renderfi::time::Instant;

const DARK: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-header: #2f3238; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa;
        --rf-accent: #4a8cff; --rf-accent-fg: #ffffff; --rf-field: #1b1d21; --rf-md-em: #f0d9a8 }
"#;
const LIGHT: &str = r#"
:root { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-header: #e4e6ea; --rf-line: #d0d4da; --rf-fg: #22252a; --rf-muted: #636a75;
        --rf-accent: #2f6fe0; --rf-accent-fg: #ffffff; --rf-field: #f6f7f9;
        --rf-md-em: #6b3d00; --rf-md-code-fg: #b04a10; --md-tok-kw: #8a3ab9; --md-tok-str: #2f7d32; --md-tok-num: #b35c00; --md-tok-ty: #8a6100 }
"#;

// region: page
const PAGE: &str = r##"
<box id="page" class="page">
  <style> .page { flex-direction: column; background-color: var(--rf-bg); padding: 28 40; overflow: scroll } </style>
  <markdown id="doc" src="docs/guide/README.md" on-link="open-link" style="max-width: 920"/>
</box>"##;
// endregion

const W: f32 = 1000.0;

fn ui_with(theme: &str, page: &str) -> (Ui, Markdown) {
    let mut ui = Ui::with_threads(0);
    let md = Markdown::register(&mut ui).unwrap();
    ui.set_stylesheet("markdown", rf_markdown::STYLE).unwrap();
    ui.set_stylesheet("theme", theme).unwrap();
    let root = ui.load_markup(page).unwrap();
    ui.set_root(root).unwrap();
    (ui, md)
}

// region: loop
/// One frame of an app that shows Markdown. `md.input` is `ui.input` plus
/// links: a click on a link comes out as the `on-link` action with the URL.
/// `md.frame` builds the blocks of new or changed documents.
pub fn frame(ui: &mut Ui, md: &mut Markdown, events: Vec<Input>, (w, h): (f32, f32)) -> Vec<String> {
    let mut links = Vec::new();
    for event in events {
        for action in md.input(ui, event) {
            if &*action.name == "open-link" {
                links.push(action.payload.as_str().unwrap_or("").to_string());
            }
        }
    }
    ui.update(w, h);
    if md.frame(ui) {
        ui.update(w, h); // lay out the new blocks before drawing
    }
    links
}
// endregion

/// Run frames until the document, its file and its images are in.
fn settle(ui: &mut Ui, md: &mut Markdown, h: f32) {
    for _ in 0..200 {
        frame(ui, md, Vec::new(), (W, h));
        if md.loading() == 0 && ui.images_loading() == 0 && !md.frame(ui) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    ui.update(W, h);
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for (name, theme) in [("dark", DARK), ("light", LIGHT)] {
        let (mut ui, mut md) = ui_with(theme, PAGE);
        settle(&mut ui, &mut md, 800.0);
        // as tall as the document
        let doc = ui.find("doc").unwrap();
        let h = (ui.layout(doc).unwrap().rect.height + 56.0).min(16000.0);
        settle(&mut ui, &mut md, h);
        let path = format!("out/markdown-{name}.png");
        ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, h as u32)).unwrap();
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
        println!("{path} ({} blocks, {} nodes)", md.stats(doc).unwrap().blocks, md.stats(doc).unwrap().nodes);
    }
    features();
    large();
}

const FEATURES: &str = r#"# Everything rf-markdown shows

Text with *emphasis*, **strong**, ***both***, `inline code`, ~~struck out~~, a [link](https://example.org)
and an autolink: <https://renderfi.dev>. A hard break ends this line\
and this one starts the next.

## Lists

1. First, ordered
2. Second, with a nested list:
   - bullet
     - deeper bullet
3. Third

- [x] Parser written from scratch
- [x] Block-level diff
- [ ] Selecting text (the core has no selection for plain text yet)

> A block quote with **strong** text.
>
> > And a quote inside it.

## Code

```rust
/// Count the words of a text.
fn words(text: &str) -> usize {
    text.split_whitespace().count() // 42 for this guide
}
```

## Table

| Kind | Points | Share |
|:-----|-------:|:-----:|
| Line | 1,000,000 | 61% |
| Bar | 24 | 12% |
| Pie | 5 | 27% |

## Images

An image in the text: ![a gradient](gradient.png) loaded on a worker thread.

---

The end.
"#;

/// A page with every kind of block, and an image file next to it.
fn features() {
    let dir = std::path::Path::new("out/markdown-features");
    std::fs::create_dir_all(dir).unwrap();
    let (w, h) = (160u32, 48u32);
    let mut surface = renderfi::Surface::new(w, h);
    let (pixels, stride) = surface.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            pixels[(y * stride + x) as usize] = 0xFF00_0000 | ((x * 255 / w) << 16) | (90 << 8) | (255 - y * 255 / h);
        }
    }
    surface.save(&dir.join("gradient.png")).unwrap();
    std::fs::write(dir.join("features.md"), FEATURES).unwrap();
    let page = r##"<box class="page"><style> .page { flex-direction: column; background-color: var(--rf-bg); padding: 28 40 } </style>
        <markdown id="doc" src="out/markdown-features/features.md" style="max-width: 920"/></box>"##;
    for (name, theme) in [("dark", DARK), ("light", LIGHT)] {
        let (mut ui, mut md) = ui_with(theme, page);
        settle(&mut ui, &mut md, 800.0);
        let doc = ui.find("doc").unwrap();
        let h = ui.layout(doc).unwrap().rect.height + 56.0;
        settle(&mut ui, &mut md, h);
        let path = format!("out/markdown-features-{name}.png");
        ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, h as u32)).unwrap();
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
        println!("{path}");
    }
}

/// A 5,000-line document: the first render, then one changed line.
fn large() {
    let guide = std::fs::read_to_string("docs/guide/README.md").unwrap();
    let mut text = String::new();
    let mut k = 0;
    while text.lines().count() < 5000 {
        text += &format!("\n## Copy {k}\n\n");
        text += &guide;
        k += 1;
    }
    let lines: Vec<&str> = text.lines().take(5000).collect();
    let mut text = lines.join("\n");
    let (mut ui, mut md) = ui_with(DARK, r#"<box class="page"><style> .page { flex-direction: column; background-color: var(--rf-bg); overflow: scroll } </style><markdown id="doc"/></box>"#);
    ui.update(W, 800.0);
    let doc = ui.find("doc").unwrap();

    let t = Instant::now();
    let first = md.set_text(&mut ui, doc, &text).unwrap();
    let build = t.elapsed();
    let t = Instant::now();
    ui.update(W, 800.0);
    let layout = t.elapsed();
    let t = Instant::now();
    ui.display_list();
    let paint = t.elapsed();

    // change one word in the middle, like typing in an editor
    let mut edit = || {
        let at = text.find("## The model in six lines").unwrap() + text.len() / 2 / 2;
        let at = text[at..].find("the").map(|i| at + i).unwrap();
        text.replace_range(at..at + 3, "THE");
        let t = Instant::now();
        let stats = md.set_text(&mut ui, doc, &text).unwrap();
        let build = t.elapsed();
        let t = Instant::now();
        let fs = ui.update(W, 800.0);
        let layout = t.elapsed();
        let t = Instant::now();
        ui.display_list();
        (stats, build, layout, t.elapsed(), fs)
    };
    let (stats, e_build, e_layout, e_paint, fs) = edit();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    println!("5000 lines, {} blocks, {} nodes:", first.blocks, first.nodes);
    println!("  first render: parse + build {:.1} ms, update {:.1} ms, display list {:.1} ms", ms(build), ms(layout), ms(paint));
    println!(
        "  one-line edit: parse + diff {:.2} ms ({} block made again, {} kept), update {:.2} ms ({} of {} nodes restyled, style {:.1} ms, flex layout {:.1} ms), display list {:.2} ms",
        ms(e_build),
        stats.built,
        stats.kept,
        ms(e_layout),
        fs.styled,
        fs.nodes,
        fs.style_micros as f64 / 1e3,
        fs.flex_micros as f64 / 1e3,
        ms(e_paint)
    );
}
