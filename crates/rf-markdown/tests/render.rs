//! Markdown as nodes: the structure, block-level updates, link actions,
//! images and files.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_markdown::Markdown;

const W: f32 = 800.0;
const H: f32 = 600.0;

fn setup(markup: &str) -> (Ui, Markdown) {
    let mut ui = Ui::with_threads(0);
    let md = Markdown::register(&mut ui).unwrap();
    ui.set_stylesheet("markdown", rf_markdown::STYLE).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    (ui, md)
}

fn frame(ui: &mut Ui, md: &mut Markdown) {
    for _ in 0..3 {
        ui.update(W, H);
        md.frame(ui);
    }
    ui.update(W, H);
}

fn type_name(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    let ty = ctx.node(n).unwrap().ty;
    ctx.atom_name(ctx.registry().get(ty).unwrap().name).unwrap().to_string()
}

/// The tree under `n` as text: `type.class "text"`, children indented.
/// `md-chunk` boxes are left out (they only group blocks).
fn outline(ui: &Ui, n: NodeId, depth: usize, out: &mut String) {
    let ty = type_name(ui, n);
    let next = if ty == "md-chunk" {
        depth
    } else {
        let class = ui.get(n, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let text = ui.get(n, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        out.push_str(&"  ".repeat(depth));
        out.push_str(&ty);
        if !class.is_empty() {
            out.push_str(&format!(".{}", class.replace(' ', ".")));
        }
        if !text.is_empty() {
            out.push_str(&format!(" {text:?}"));
        }
        out.push('\n');
        depth + 1
    };
    for &c in &ui.context().node(n).unwrap().children.clone() {
        outline(ui, c, next, out);
    }
}

fn find_type(ui: &Ui, n: NodeId, ty: &str) -> Option<NodeId> {
    if type_name(ui, n) == ty {
        return Some(n);
    }
    ui.context().node(n)?.children.clone().into_iter().find_map(|c| find_type(ui, c, ty))
}

fn doc_outline(ui: &Ui, doc: NodeId) -> String {
    let mut s = String::new();
    for &c in &ui.context().node(doc).unwrap().children.clone() {
        outline(ui, c, 0, &mut s);
    }
    s
}

const SAMPLE: &str = "# Title

Some *em*, **strong** and `code` with a [link](https://example.org).

- [x] done
- open
  1. nested

> quoted

```rust
let x = 1;
```

| a | b |
|---|--:|
| 1 | 2 |

---
";

#[test]
fn blocks_become_text_spans_and_boxes() {
    let (mut ui, mut md) = setup(r#"<box style="flex-direction: column"><markdown id="doc"/></box>"#);
    frame(&mut ui, &mut md);
    let doc = ui.find("doc").unwrap();
    md.set_text(&mut ui, doc, SAMPLE).unwrap();
    frame(&mut ui, &mut md);
    let expected = r#"md-heading.h1 "Title"
md-p
  md-span "Some "
  md-span.i "em"
  md-span ", "
  md-span.b "strong"
  md-span " and "
  md-span.code "code"
  md-span " with a "
  md-span.link "link"
  md-span "."
md-list
  md-item
    md-task.done
      svg
    md-item-body
      md-p "done"
  md-item
    md-marker "•"
    md-item-body
      md-p "open"
      md-list
        md-item
          md-marker.number "1."
          md-item-body
            md-p "nested"
md-quote
  md-quote-bar
  md-quote-body
    md-p "quoted"
md-code
  md-code-text
    md-span.tok-keyword "let"
    md-span " x "
    md-span.tok-operator "="
    md-span " "
    md-span.tok-number "1"
    md-span.tok-punctuation ";"
md-table
  md-cell.th "a"
  md-cell.th "b"
  md-cell "1"
  md-cell "2"
md-hr
"#;
    assert_eq!(doc_outline(&ui, doc), expected);
    // screen readers: a heading, a list with items, a checked task
    let tree = ui.dump_accessibility();
    assert!(tree.contains("heading \"Title\""), "{tree}");
    assert!(tree.contains("list"), "{tree}");
    assert!(tree.contains("checkbox"), "{tree}");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// A long document: sections with a heading, paragraphs, a list and code.
fn long_doc(sections: usize) -> String {
    (0..sections).map(|i| format!("## Section {i}\n\nText of section {i}, with *style*.\n\n- item {i}\n- more\n\n```\ncode {i}\n```\n")).collect::<Vec<_>>().join("\n")
}

#[test]
fn an_edit_makes_only_the_changed_blocks_again() {
    let (mut ui, mut md) = setup(r#"<box style="flex-direction: column"><markdown id="doc"/></box>"#);
    frame(&mut ui, &mut md);
    let doc = ui.find("doc").unwrap();
    let mut text = long_doc(100);
    let first = md.set_text(&mut ui, doc, &text).unwrap();
    assert_eq!((first.blocks, first.built, first.kept), (400, 400, 0));
    frame(&mut ui, &mut md);
    let heading_50 = ui.find_by_class("h2")[50];

    // one word in one paragraph
    text = text.replace("Text of section 37,", "Text of section 37 (edited),");
    let s = md.set_text(&mut ui, doc, &text).unwrap();
    assert_eq!((s.built, s.removed, s.kept), (1, 1, 399));
    assert_eq!(ui.find_by_class("h2")[50], heading_50, "other blocks keep their nodes");

    // a new paragraph, then a removed one
    text = text.replace("## Section 60\n", "## Section 60\n\nA new paragraph.\n");
    let s = md.set_text(&mut ui, doc, &text).unwrap();
    assert_eq!((s.blocks, s.built, s.removed), (401, 1, 0));
    text = text.replace("A new paragraph.\n\n", "");
    let s = md.set_text(&mut ui, doc, &text).unwrap();
    assert_eq!((s.blocks, s.built, s.removed), (400, 0, 1));

    // after many edits the nodes are the same as a fresh render
    for i in (0..100).step_by(7) {
        text = text.replace(&format!("- item {i}\n"), &format!("- item {i}\n- added {i}\n\nnew paragraph {i}\n\n"));
        md.set_text(&mut ui, doc, &text).unwrap();
    }
    frame(&mut ui, &mut md);
    let edited = doc_outline(&ui, doc);
    let (mut ui2, mut md2) = setup(r#"<box style="flex-direction: column"><markdown id="doc"/></box>"#);
    frame(&mut ui2, &mut md2);
    let doc2 = ui2.find("doc").unwrap();
    md2.set_text(&mut ui2, doc2, &text).unwrap();
    assert_eq!(edited, doc_outline(&ui2, doc2));

    // the same text again: nothing to do; a markup `text` change goes through frame
    assert!(!md.frame(&mut ui));
    ui.set(doc, "text", "# Only this").unwrap();
    ui.update(W, H);
    assert!(md.frame(&mut ui));
    assert_eq!(doc_outline(&ui, doc), "md-heading.h1 \"Only this\"\n");
}

#[test]
fn a_click_on_a_link_sends_the_link_action() {
    let (mut ui, mut md) = setup(r#"<box style="flex-direction: column; padding: 10"><markdown id="doc" on-link="open" text="Go to [the docs](https://example.org/docs) now."/></box>"#);
    frame(&mut ui, &mut md);
    let doc = ui.find("doc").unwrap();
    let p = ui.find_by_class("link").first().map(|&span| ui.context().node(span).unwrap().parent.unwrap()).unwrap();
    let l = ui.layout(p).unwrap();
    let t = l.text.clone().unwrap();
    let (c, origin) = (|i: usize| t.caret(i), (l.content.x, l.content.y));
    let click = |ui: &mut Ui, md: &mut Markdown, at: usize| {
        let (x, y, h) = c(at);
        let (x, y) = (origin.0 + x + 2.0, origin.1 + y + h * 0.5);
        let mut out = md.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        out.extend(md.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary }));
        out
    };
    // "the docs" starts at byte 6
    let actions = click(&mut ui, &mut md, 7);
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(&*actions[0].name, "open");
    assert_eq!(actions[0].event, "link");
    assert_eq!(actions[0].payload, Value::from("https://example.org/docs"));
    // plain text: nothing for the app
    assert!(click(&mut ui, &mut md, 1).is_empty());
    assert!(click(&mut ui, &mut md, 16).is_empty(), "\" now.\" is not the link");
    let _ = doc;
}

#[test]
fn with_an_asset_source_documents_and_images_come_from_the_assets() {
    let dir = std::env::temp_dir().join(format!("rf-markdown-assets-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("docs/img")).unwrap();
    let mut surface = renderfi::Surface::new(4, 3);
    surface.pixels_mut().0.fill(0xFF99_3366);
    surface.write_png(&dir.join("docs/img/pic.png")).unwrap();
    std::fs::write(dir.join("docs/doc.md"), "# In the assets\n\n![pic](img/pic.png)\n").unwrap();

    let mut ui = Ui::with_threads(0);
    ui.set_assets(renderfi::DirAssets::new(&dir));
    let mut md = Markdown::register(&mut ui).unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><markdown id="doc" src="docs/doc.md"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let doc = ui.find("doc").unwrap();
    frame(&mut ui, &mut md);
    assert_eq!(md.loading(), 0, "asset files are read at once");
    assert!(doc_outline(&ui, doc).starts_with("md-heading.h1 \"In the assets\""));
    let img = find_type(&ui, doc, "md-image").unwrap();
    assert_eq!(ui.get(img, "src"), Ok(Value::from("docs/img/pic.png")), "relative to the document's folder");
    for _ in 0..500 {
        frame(&mut ui, &mut md);
        if ui.assets_pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    frame(&mut ui, &mut md);
    let r = ui.layout(img).unwrap().rect;
    assert_eq!((r.width, r.height), (4.0, 3.0), "the image node loaded the file");
    assert!(ui.take_warnings().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn images_and_files_load_in_the_background() {
    let dir = std::env::temp_dir().join(format!("rf-markdown-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // a 3 x 2 PNG next to the document
    let mut surface = renderfi::Surface::new(3, 2);
    surface.pixels_mut().0.fill(0xFF33_6699);
    surface.write_png(&dir.join("pic.png")).unwrap();
    std::fs::write(dir.join("doc.md"), "# From a file\n\nA picture: ![a picture](pic.png)\n").unwrap();

    let markup = format!(r#"<box style="flex-direction: column"><markdown id="doc" src="{}"/></box>"#, dir.join("doc.md").display());
    let (mut ui, mut md) = setup(&markup);
    let doc = ui.find("doc").unwrap();
    for _ in 0..500 {
        frame(&mut ui, &mut md);
        if md.loading() == 0 && ui.images_loading() == 0 && md.stats(doc).is_some_and(|s| s.blocks > 0) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    frame(&mut ui, &mut md);
    let out = doc_outline(&ui, doc);
    assert!(out.starts_with("md-heading.h1 \"From a file\"\nmd-p\n  md-span \"A picture: \"\n  md-image\n"), "{out}");
    let img = find_type(&ui, doc, "md-image").expect("an md-image");
    let name = dir.join("pic.png").display().to_string();
    assert_eq!(ui.get(img, "src"), Ok(Value::from(name.as_str())));
    assert_eq!(ui.image_size(&name), Some((3, 2)), "decoded on a worker");
    assert!(ui.take_warnings().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}
