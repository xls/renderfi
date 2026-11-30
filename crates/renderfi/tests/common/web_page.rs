//! A page as a web app renders it with the HTML preset: a header, a side
//! bar, a grid of cards (divs and spans, flex and grid, `style` attributes
//! with `var()`, an inline svg icon in each card) and a list made by
//! `<repeat>`. For the memory bench (examples/memory_pages.rs) and the
//! memory test (tests/memory_pages.rs).

use renderfi::Row;

pub const HEAD: &str = r##"<link rel="preset" href="html">
<style>
  :root { --bg: #f6f7f9; --surface: #ffffff; --text: #1c1e21; --muted: #6b7280; --accent: #2563eb; --line: #e5e7eb; --gap: 12px; --radius: 8px; --pad: 16px }
  body { margin: 0; background: var(--bg); color: var(--text); font-size: 14px }
  .app { display: flex; flex-direction: column; min-height: 100vh }
  .top { display: flex; align-items: center; gap: var(--gap); padding: 8px var(--pad); background: var(--surface); border-bottom: 1px solid var(--line) }
  .top .brand { font-weight: 700; font-size: 18px }
  .top nav { display: flex; gap: 16px; margin-left: auto }
  .top nav a { color: var(--muted); text-decoration: none }
  .top nav a:hover { color: var(--accent) }
  .main { display: flex; flex: 1 }
  .side { width: 220px; padding: var(--pad); border-right: 1px solid var(--line); display: flex; flex-direction: column; gap: 4px }
  .side .entry { display: flex; align-items: center; gap: 8px; padding: 6px 8px; border-radius: 6px; color: var(--muted) }
  .side .entry:hover { background: var(--line) }
  .side .entry.active { color: var(--accent); font-weight: 600 }
  .content { flex: 1; padding: var(--pad); display: flex; flex-direction: column; gap: var(--gap) }
  .grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: var(--gap) }
  .card { display: flex; flex-direction: column; gap: 8px; padding: var(--pad); background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius) }
  .card:hover { border-color: var(--accent) }
  .card .head { display: flex; align-items: center; gap: 8px }
  .card .title { font-weight: 600; flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
  .card .icon { width: 16px; height: 16px; color: var(--accent) }
  .card p { margin: 0; color: var(--muted); line-height: 1.4 }
  .tags { display: flex; flex-wrap: wrap; gap: 4px }
  .tag { padding: 2px 8px; border-radius: 999px; font-size: 12px; background: var(--bg) }
  .foot { display: flex; justify-content: space-between; align-items: center; margin-top: auto }
  .foot .num { font-variant-numeric: tabular-nums }
  .btn { padding: 4px 12px; border-radius: 6px; border: 1px solid var(--line); background: var(--surface); color: var(--text) }
  .btn:hover { background: var(--bg) }
  .list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column }
  .list li { display: flex; gap: 8px; padding: 6px 8px; border-bottom: 1px solid var(--line) }
  .list li .name { flex: 1 }
  .list li .kind { color: var(--muted) }
</style>
"##;

const HUES: [&str; 6] = ["#2563eb", "#16a34a", "#dc2626", "#d97706", "#7c3aed", "#0891b2"];

/// One card: 15 nodes with its texts.
fn card(s: &mut String, i: usize) {
    let hue = HUES[i % HUES.len()];
    s.push_str(&format!(
        r##"<div class="card" style="--accent: {hue}">
  <div class="head">
    <svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 2l3 7h7l-5.5 4.5 2 7.5-6.5-4.5-6.5 4.5 2-7.5L2 9h7z"/></svg>
    <span class="title">Item number {i}</span>
  </div>
  <p>Some words that tell what item {i} is, long enough to wrap to a second line in its card.</p>
  <div class="tags"><span class="tag">alpha</span><span class="tag" style="color: var(--accent)">group {g}</span><span class="tag">beta</span></div>
  <div class="foot"><span class="num" style="padding-left: calc(var(--gap) / 3)">{n} views</span><button class="btn">Open</button></div>
</div>
"##,
        g = i % 7,
        n = i * 37 % 1000
    ));
}

/// The page with about `nodes` nodes. A tenth of them are rows of the
/// `<repeat>` list (set by `rows`).
pub fn page(nodes: usize) -> (String, usize) {
    let mut s = String::from(HEAD);
    s.push_str(r##"<div class="app"><header class="top"><span class="brand">Workspace</span><nav>"##);
    for name in ["Overview", "Projects", "Reports", "People", "Settings"] {
        s.push_str(&format!(r##"<a href="#{name}">{name}</a>"##));
    }
    s.push_str(r##"</nav></header><div class="main"><aside class="side">"##);
    for i in 0..24 {
        s.push_str(&format!(r##"<div class="entry{}"><span>Section {i}</span></div>"##, if i == 2 { " active" } else { "" }));
    }
    s.push_str(r##"</aside><div class="content"><div class="grid">"##);
    let rows = nodes / 10 / 5;
    let cards = (nodes - rows * 5) / 19;
    for i in 0..cards {
        card(&mut s, i);
    }
    s.push_str(r##"</div><ul class="list"><repeat each={rows}><li><span class="name" text={item.name}></span><span class="kind" text={item.kind}></span></li></repeat></ul></div></div></div>"##);
    (s, rows)
}

pub fn rows(n: usize, salt: usize) -> Vec<Row> {
    (0..n).map(|i| Row::new(format!("k{salt}_{i}")).with("name", format!("Row {i} of run {salt}")).with("kind", ["small", "medium", "large"][i % 3])).collect()
}
