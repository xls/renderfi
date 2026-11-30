//! rf-store with 100 000 records: insert them, then frames that change 1 %
//! of them (from another thread, through a Writer) while a live query (a
//! filtered, sorted view) is shown in a data grid. Prints what each step of
//! a frame costs, and how the cost grows with the number of changed
//! records (it should grow with them, not with the size of the store).
//!
//!     cargo run --release -p rf-store --example store_bench

use rf_store::view::GridView;
use rf_store::{FieldKind, Filter, Query, Schema, Store, Transaction};
use rf_testkit::TestApp;
use rf_widgets::datagrid::Column;
use renderfi::time::Instant;

const N: usize = 100_000;
const FRAMES: usize = 60;

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

struct Stats(Vec<f64>);

impl Stats {
    fn line(&mut self, what: &str) {
        self.0.sort_by(f64::total_cmp);
        let avg = self.0.iter().sum::<f64>() / self.0.len() as f64;
        let p50 = self.0[self.0.len() / 2];
        let max = self.0[self.0.len() - 1];
        println!("  {what:<34} avg {avg:7.3} ms   median {p50:7.3} ms   max {max:7.3} ms");
    }
}

fn schema() -> Schema {
    Schema::new("orders")
        .field("customer", FieldKind::Text)
        .field("amount", FieldKind::Float)
        .field("status", FieldKind::Int)
        .field("open", FieldKind::Bool)
        .field("note", FieldKind::Text)
        .index(&["status"])
}

fn main() {
    let mut rng = rf_util::Rng::new(1);
    let mut store = Store::new();
    store.define(schema()).unwrap();

    // ---- insert ----------------------------------------------------------
    let t0 = Instant::now();
    let mut tx = Transaction::new();
    for i in 0..N {
        tx.put("orders", i as i64, [
            ("customer", format!("customer {}", rng.below(5000)).into()),
            ("amount", (rng.below(1_000_000) as f64 / 100.0).into()),
            ("status", (rng.below(5) as i64).into()),
            ("open", rng.one_in(2).into()),
            ("note", "".into()),
        ]);
    }
    let build = t0.elapsed();
    let t1 = Instant::now();
    store.commit(tx).unwrap();
    let insert = t1.elapsed();
    println!("rf-store bench: {N} records");
    println!("  insert (one transaction)           {:7.1} ms  ({:.0} ns per record; building the transaction: {:.1} ms)", ms(insert), insert.as_nanos() as f64 / N as f64, ms(build));

    // ---- the live query and the grid ----------------------------------------
    let query = Query::new("orders").filter(Filter::eq("open", true)).sort_desc("amount");
    let t2 = Instant::now();
    let live = store.live(&query).unwrap();
    println!("  live query (filter + sort, {} rows) {:7.1} ms", live.len(), ms(t2.elapsed()));
    let t3 = Instant::now();
    let once = store.select(&query).unwrap();
    println!("  the same query run once            {:7.1} ms  (what a store without live queries pays per frame)", ms(t3.elapsed()));
    drop(once);

    let mut t = TestApp::markup(r#"<box style="width: 1000; height: 700"><data-grid id="grid" style="flex-grow: 1"/></box>"#, (1000.0, 700.0));
    let grid = t.ui.find("grid").unwrap();
    let columns = vec![("customer", Column::text("Customer")), ("amount", Column::number("Amount", 2)), ("status", Column::number("Status", 0)), ("open", Column::bool("Open"))];
    let mut view = GridView::new(&mut t.ui, grid, &live, store.writer(), columns).unwrap();
    t.frame();

    // ---- frames: 1 % of the records change, from another thread ----------------
    for &(changed, label) in &[(N / 1000, "0.1 %"), (N / 100, "1 %"), (N / 10, "10 %")] {
        let (mut apply, mut sync, mut ui, mut total) = (Stats(vec![]), Stats(vec![]), Stats(vec![]), Stats(vec![]));
        let writer = store.writer();
        for _ in 0..FRAMES {
            // the "network thread": builds and sends the changes
            let seed = rng.bits();
            let w = writer.clone();
            std::thread::spawn(move || {
                let mut r = rf_util::Rng::new(seed);
                let mut tx = Transaction::new();
                for _ in 0..changed {
                    let key = r.below(N) as i64;
                    if r.one_in(10) {
                        tx.patch("orders", key, [("open", r.one_in(2).into())]);
                    } else {
                        tx.patch("orders", key, [("amount", (r.below(1_000_000) as f64 / 100.0).into())]);
                    }
                }
                w.submit(tx);
            })
            .join()
            .unwrap();
            // the UI thread's frame
            let f0 = Instant::now();
            let a = store.apply();
            assert!(a.errors.is_empty());
            let f1 = Instant::now();
            view.sync(&mut t.ui);
            let f2 = Instant::now();
            t.frame();
            let f3 = Instant::now();
            apply.0.push(ms(f1 - f0));
            sync.0.push(ms(f2 - f1));
            ui.0.push(ms(f3 - f2));
            total.0.push(ms(f3 - f0));
        }
        println!("frames that change {changed} records ({label}), {FRAMES} frames:");
        apply.line("store.apply (commit + live query)");
        sync.line("GridView::sync");
        ui.line("UI update (layout + grid paint)");
        total.line("whole frame");
    }

    // ---- one change, to show it does not depend on the store's size ------------
    let mut one = Stats(vec![]);
    for i in 0..200 {
        let f0 = Instant::now();
        store
            .write(|tx| {
                tx.patch("orders", (i * 487) as i64 % N as i64, [("amount", (i as f64).into())]);
            })
            .unwrap();
        view.sync(&mut t.ui);
        one.0.push(ms(f0.elapsed()));
    }
    println!("one changed record:");
    one.line("commit + live query + sync");
}
