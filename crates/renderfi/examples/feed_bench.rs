//! What a page of cards costs when it lands in a feed: a `<repeat>` bound
//! to a list, 20 cards at a time, as a ported web app's feed gets its next
//! page (gap 523 of the Litty port). The page is in
//! `tests/common/feed_cards.rs`: each card has pictures, text, nested flex
//! rows, a grid, positioned parts, a nested `<repeat>` of comments and
//! about 190 nodes; the sheet has rules that read the place of a card.
//!
//!   cargo run --release -p renderfi --example feed_bench
//!   cargo run --release -p renderfi --example feed_bench -- --runs 9 --pages 4 --form plain
//!   RF_FEED_ZONES=1 cargo run --release -p renderfi --example feed_bench   # every zone, and `Ui::frame_report`
//!
//! It runs each form of the feed (`plain`, `content-visibility`,
//! `virtual`). Each run starts a new `Ui` (393 x 852, one thread), lands
//! `--pages` + 1 pages, one per frame, each with one `splice_list` at the
//! end, and then puts 5 cards in near the top, takes them out, takes 5
//! out at the end, moves one and changes the like of one. For each case
//! it prints the median over the runs of the whole frame (the change and
//! `prepare_frame`) and its parts from the rf-trace zones: `ui.signals`
//! (markup: the nodes of the rows and their bindings), `ui.style`,
//! `ui.layout`, `ui.text`, the rest of `ui.update`, and
//! `ui.display_list` (paint prep). Also the nodes styled and laid out,
//! and the nodes of the tree after it.
//!
//! A low-end phone: one core with a quarter of its time, in slices of
//! 1 ms (about four times slower; not the same as a slow core, whose
//! caches and memory are slower too):
//!
//!   systemd-run --user --scope -p CPUQuota=25% -p CPUQuotaPeriodSec=1ms \
//!       taskset -c 2 target/release/examples/feed_bench
//!
//! `RF_FEED_SAMPLED=1` lets a sampler that is not the parent process read
//! the stacks (`eu-stack -p <pid>` in a loop; Linux).

use renderfi::{Row, Ui, Value};
use rf_util::time::Instant;

#[path = "../tests/common/feed_cards.rs"]
mod feed_cards;
use feed_cards::{Form, H, PAGE, W, feed_of, frame, splice};

/// The zones that are reported, and the columns.
const ZONES: [&str; 6] = ["ui.signals", "ui.style", "ui.layout", "ui.text", "ui.update", "ui.display_list"];
const COLS: [&str; 8] = ["frame", "markup", "style", "layout", "text", "update rest", "paint prep", "other"];

struct Case {
    name: String,
    /// Per run: the columns (ms), and (nodes styled, laid out, nodes after).
    runs: Vec<([f64; 8], [usize; 3])>,
}

/// Time one change and the frame that shows it.
fn measure(ui: &mut Ui, collector: &mut rf_trace::Collector, change: impl FnOnce(&mut Ui)) -> ([f64; 8], [usize; 3]) {
    collector.collect();
    collector.clear();
    let t = Instant::now();
    change(ui);
    frame(ui);
    let total = t.elapsed().as_secs_f64() * 1e3;
    collector.collect();
    let cap = collector.capture();
    let mut z = [0.0f64; 6];
    for th in &cap.threads {
        for (depth, row) in th.rows.iter().enumerate() {
            for rec in row {
                let name = cap.name(rec.name);
                if let Some(k) = ZONES.iter().position(|n| *n == name) {
                    // (a zone inside one of the same name, from a nested update, counts once)
                    let nested = (0..depth).any(|d| th.zones_in(d, rec.start, rec.end).any(|o| o.start <= rec.start && o.end >= rec.end && cap.name(o.name) == name));
                    if !nested {
                        z[k] += rec.duration() as f64 / 1e6;
                    }
                }
            }
        }
    }
    if rf_util::env::on("RF_FEED_ZONES") {
        // the self time of every zone, the largest first
        let mut own: Vec<(String, f64, usize)> = Vec::new();
        for th in &cap.threads {
            for (depth, row) in th.rows.iter().enumerate() {
                for rec in row {
                    let name = cap.name(rec.name);
                    let t = th.self_time(depth, rec) as f64 / 1e6;
                    match own.iter_mut().find(|o| o.0 == name) {
                        Some(o) => (o.1, o.2) = (o.1 + t, o.2 + 1),
                        None => own.push((name.to_string(), t, 1)),
                    }
                }
            }
        }
        own.sort_by(|a, b| b.1.total_cmp(&a.1));
        let line: Vec<String> = own.iter().take(16).map(|o| format!("{} {:.2} (x{})", o.0, o.1, o.2)).collect();
        println!("  zones (self ms): {}", line.join(", "));
    }
    let [signals, style, layout, text, update, list] = z;
    let rest = (update - signals - style - layout - text).max(0.0);
    let other = (total - update - list).max(0.0);
    let w = ui.frame_work();
    if rf_util::env::on("RF_FEED_ZONES") {
        print!("{}", ui.frame_report());
    }
    ([total, signals, style, layout, text, rest, list, other], [w.sum.styled, w.sum.laid_out, ui.context().tree().len()])
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The nodes that `selector` finds.
fn count(ui: &Ui, selector: &str) -> usize {
    ui.select(selector).map_or(0, |v| v.len())
}

/// All cases of one form, `runs` times.
fn bench(form: Form, runs: usize, pages: usize, collector: &mut rf_trace::Collector) {
    let mut cases: Vec<Case> = Vec::new();
    let mut add = |k: usize, name: String, r: ([f64; 8], [usize; 3])| {
        if cases.len() <= k {
            cases.push(Case { name, runs: Vec::new() });
        }
        cases[k].runs.push(r);
    };
    let mut per_card = 0;
    for _ in 0..runs {
        let mut ui = feed_of(form, "auto 700px", &[]);
        let mut k = 0;
        let mut len = 0;
        for p in 0..=pages {
            let ids: Vec<usize> = (len..len + PAGE).collect();
            let r = measure(&mut ui, collector, |ui| splice(ui, len, 0, &ids));
            if p == 0 {
                per_card = r.1[2] / PAGE;
            }
            add(k, format!("page {} lands ({} -> {} cards)", p + 1, len, len + PAGE), r);
            len += PAGE;
            k += 1;
            for _ in 0..3 {
                frame(&mut ui);
            }
        }
        let r = measure(&mut ui, collector, |ui| splice(ui, 2, 0, &[1000, 1001, 1002, 1003, 1004]));
        add(k, "5 cards inserted at 2".into(), r);
        frame(&mut ui);
        let r = measure(&mut ui, collector, |ui| ui.splice_list("feed.rows", 2, 5, Vec::new()));
        add(k + 1, "5 cards removed at 2".into(), r);
        frame(&mut ui);
        let r = measure(&mut ui, collector, |ui| ui.splice_list("feed.rows", len - 5, 5, Vec::new()));
        add(k + 2, "5 cards removed at the end".into(), r);
        frame(&mut ui);
        let r = measure(&mut ui, collector, |ui| ui.move_list_row("feed.rows", 1, 3));
        add(k + 3, "a card moves from 1 to 3".into(), r);
        frame(&mut ui);
        // (the card on the screen: card 2 is in view)
        let r = measure(&mut ui, collector, |ui| ui.patch_row("feed.rows", "c2", vec![("liked".into(), Value::Bool(true)), ("likes".into(), Value::Int(999))]));
        add(k + 4, "a card's like changes".into(), r);
        assert_eq!(count(&ui, ".card[data-id=c2] .act.on"), 1, "{}: the like shows", form.name());
        frame(&mut ui);
        let r = measure(&mut ui, collector, |_| {});
        add(k + 5, "a frame with no change".into(), r);
    }
    println!("\n{}: {W}x{H}, {PAGE} cards a page, about {per_card} nodes a card, median of {runs} runs (ms)", form.name());
    print!("{:<34}", "");
    for c in COLS {
        print!(" {c:>11}");
    }
    println!(" {:>8} {:>8} {:>7}", "styled", "laid out", "nodes");
    for c in &cases {
        print!("{:<34}", c.name);
        for col in 0..8 {
            print!(" {:>11.2}", median(c.runs.iter().map(|r| r.0[col]).collect()));
        }
        let m = |i: usize| median(c.runs.iter().map(|r| r.1[i] as f64).collect()) as usize;
        println!(" {:>8} {:>8} {:>7}", m(0), m(1), m(2));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, def: usize| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(def);
    let runs = arg("--runs", 5);
    let pages = arg("--pages", 4);
    let only = args.iter().position(|a| a == "--form").and_then(|i| args.get(i + 1));
    #[cfg(target_os = "linux")]
    if rf_util::env::on("RF_FEED_SAMPLED") {
        // (let a sampler that is not our parent read the stacks: eu-stack -p)
        unsafe extern "C" {
            fn prctl(option: i32, arg: u64, ...) -> i32;
        }
        // SAFETY: PR_SET_PTRACER with PR_SET_PTRACER_ANY changes only who may trace this process.
        unsafe { prctl(0x5961_6d61, u64::MAX) };
    }
    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(30.0);
    for form in Form::ALL {
        if only.is_none_or(|o| o == form.name()) {
            bench(form, runs, pages, &mut collector);
        }
    }
}

