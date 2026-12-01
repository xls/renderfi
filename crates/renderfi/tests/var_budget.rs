//! The budget of a frame in which custom properties change: a shelf of
//! books, as a React app ports it, that moves its books with `--x` and
//! `--turn` on each book (`transform: translateX(calc(var(--x) * 1px))`).
//! A step of the shelf writes every row of the list again. The test fails
//! when such a step costs more than the work the change needs.
//!
//! The limits are counts, so they hold on any machine:
//! - the nodes inside a book that read none of the properties that
//!   changed keep their style (`FrameStats::passed`), also those with
//!   `font: inherit`;
//! - no selector is matched again for a book that only got new numbers;
//! - a card that comes and goes in a `<show>` does not make `:has()` rules
//!   with other arguments restyle the page (`html:has(.sheet) .chrome`).
//!
//! At the end the page is compared with the same page made from nothing.
//!
//!   cargo test --release -p renderfi --test var_budget -- --nocapture

use renderfi::{Row, Ui};

const W: f32 = 400.0;
const H: f32 = 800.0;
const BOOKS: usize = 20;

const STYLE: &str = r#"
:root { --space: 4px; --fill: #303540; --ink: #e8e8e8; --cover: 120px; --scale: 1 }
body { margin: 0; font: 14px sans-serif; color: var(--ink) }
.page { display: flex; flex-direction: column; gap: var(--space) }
.stage { position: relative; height: 240px; overflow: hidden; perspective: 900px }
.book { position: absolute; top: 0; left: 50%; width: var(--cover); height: 200px; transform-style: preserve-3d;
  transform: translateX(calc(var(--cover) * var(--x) + var(--space) * var(--gap))) rotateY(calc(90deg * var(--turn))) scale(var(--bk-scale)) }
.face, .spine { position: absolute; top: 0; height: 100%; font: inherit; color: var(--book-ink, var(--ink)); background: var(--book-fill, var(--fill)) }
.face { left: 0; width: 100%; transform: translateZ(calc(var(--space) * 2)) }
.spine { width: 20px; left: calc(50% - 10px) }
.spine-in { display: flex; flex-direction: column; padding: var(--space) 0; gap: var(--space) }
.name { writing-mode: vertical-rl; font-weight: 900 }
.tag { font-size: 11px; letter-spacing: 1px }
.card { position: absolute; inset: 0; transform: scale(var(--scale)) }
.card-title { font-size: 16px; padding: var(--space) }
.card-foot { display: flex; gap: var(--space) }
.row { display: flex; gap: var(--space); padding: var(--space) }
.row span { color: var(--ink) }
/* rules with :has() that see no book and no card */
html:has(.sheet:not(.sheet--leaving)) .chrome::before { content: ""; opacity: 1 }
.page :has(.empty-page) { padding-bottom: 0 }
html[data-preview] body *:not([data-preview-box], [data-preview-box] *, :has([data-preview-box])) { visibility: hidden }
"#;

fn markup() -> String {
    let mut s = String::from("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html><head><style>");
    s.push_str(STYLE);
    s.push_str("</style></head><body><div class=\"page chrome\"><div class=\"stage\"><repeat each={books}>");
    s.push_str(
        r#"<div class="book" style={"z-index: " + item.z} --x={item.x} --gap={item.gap} --turn={item.turn} --bk-scale={item.scale} --book-fill={item.fill}>
  <div class="face"><show when={item.card}><div class="card"><span class="card-title">{item.title}</span><span class="card-foot"><span>{item.left}</span><span>Play</span></span></div></show></div>
  <span class="spine"><span class="spine-in"><span class="name">{item.name}</span><span class="tag">{item.tag}</span></span></span>
</div>"#,
    );
    s.push_str("</repeat></div>");
    for i in 0..100 {
        s.push_str(&format!("<div class=\"row\"><span>Row {i}</span><span>{}</span></div>", i * 7));
    }
    s.push_str("</div></body></html>");
    s
}

/// The rows of the shelf with book `at` face out, as the port writes them.
fn rows(at: usize) -> Vec<Row> {
    (0..BOOKS)
        .map(|i| {
            let away = i as i32 - at as i32;
            let a = away.abs() as f32;
            Row::new(format!("b{i}"))
                .with("x", away.signum() as f32 * 0.5)
                .with("gap", away as f32)
                .with("turn", away.signum() as f32)
                .with("scale", (1.0 - 0.1 * a).max(0.4))
                .with("z", (BOOKS as i32 - away.abs()) as i64)
                .with("card", away.abs() <= 1)
                .with("fill", "#3a4050")
                .with("title", format!("Episode {i}"))
                .with("left", "2d left")
                .with("name", "Show name")
                .with("tag", format!("S1 E{i}"))
        })
        .collect()
}

fn page(at: usize) -> Ui {
    let mut ui = Ui::new();
    ui.set_time(0.0);
    ui.set_list("books", rows(at));
    let root = ui.load_markup(&markup()).unwrap_or_else(|e| panic!("the page: {e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    ui
}

#[test]
fn a_step_of_the_shelf_restyles_what_reads_the_properties_that_changed() {
    let mut at = BOOKS / 2;
    let mut ui = page(at);
    for _ in 0..4 {
        ui.update(W, H);
    }
    let (mut styled, mut passed, mut matched) = (0, 0, 0);
    let steps = 12;
    for k in 0..steps {
        at = if k % 6 < 3 { at + 1 } else { at - 1 };
        ui.set_list("books", rows(at));
        let s = ui.update(W, H);
        println!("step {k}: styled {}, kept {}, matched {}", s.styled, s.passed, s.matched);
        styled += s.styled;
        passed += s.passed;
        matched += s.matched;
    }
    let full = (styled - passed) / steps;
    let (passed, matched) = (passed / steps, matched / steps);
    println!("per step: {full} styled in full, {passed} kept their style, {matched} matched");
    // Styled in full: each book (its numbers changed), the two cards that
    // come and go (about 8 nodes each) and the face that holds them. The
    // spines and the faces read none of `--x`, `--gap`, `--turn` and
    // `--bk-scale`.
    assert!(full <= BOOKS + 40, "{full} nodes styled in full per step");
    // Kept: the faces and spines of every book (5 nodes a book).
    assert!(passed >= BOOKS * 4, "only {passed} nodes kept their style per step");
    // Matched: the new cards, and the books whose `style` attribute is
    // new; not the page (the `:has()` rules see no card).
    assert!(matched <= BOOKS + 40, "{matched} nodes matched per step");

    // the same page made from nothing
    let fresh = page(at);
    assert_eq!(ui.dump_tree(), fresh.dump_tree(), "the page after the steps is not the page made from nothing");
}
