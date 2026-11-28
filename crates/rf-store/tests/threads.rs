//! Transactions from other threads: applied whole, in order, once per
//! frame; the UI thread never sees half a transaction.

use rf_store::{Diff, FieldKind, Query, Schema, Store};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn writers_on_many_threads() {
    let mut store = Store::new();
    store.define(Schema::new("accounts").field("balance", FieldKind::Int).field("pair", FieldKind::Int)).unwrap();
    // 10 pairs of accounts; every transaction gives one account of a pair
    // +v and the other -v, so a frame that showed half a transaction would
    // show a pair whose sum is not 0
    store
        .write(|tx| {
            for i in 0..20 {
                tx.put("accounts", i, [("balance", 0.into()), ("pair", (i / 2).into())]);
            }
        })
        .unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    store.set_waker(move || {
        w.fetch_add(1, Ordering::Relaxed);
    });
    let all = store.live(&Query::new("accounts").sort("balance")).unwrap();
    let mut sub = all.subscribe();
    let mut mirror = all.rows();
    let balance = store.field("accounts", "balance").unwrap();
    let pair = store.field("accounts", "pair").unwrap();
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let writer = store.writer();
            std::thread::spawn(move || {
                let mut rng = rf_util::Rng::new(t + 1);
                for _ in 0..500 {
                    let p = rng.below(10) as i64;
                    let v = rng.below(1000) as i64 - 500;
                    writer.write(|tx| {
                        tx.patch("accounts", 2 * p, [("balance", v.into())]);
                        tx.patch("accounts", 2 * p + 1, [("balance", (-v).into())]);
                    });
                }
            })
        })
        .collect();
    // the UI thread: frames while the writers run
    let mut frames = 0;
    let mut committed = 0;
    loop {
        let done = threads.iter().all(|t| t.is_finished());
        let applied = store.apply();
        assert!(applied.errors.is_empty(), "{:?}", applied.errors);
        committed += applied.committed;
        for d in sub.take() {
            match d {
                Diff::Insert { index, record } => mirror.insert(index, record),
                Diff::Remove { index, .. } => {
                    mirror.remove(index);
                }
                Diff::Move { from, to, .. } => {
                    let r = mirror.remove(from);
                    mirror.insert(to, r);
                }
                Diff::Update { index, after, .. } => mirror[index] = after,
                Diff::Reset => mirror = all.rows(),
            }
        }
        let rows = all.rows();
        assert_eq!(mirror.iter().map(|r| r.values().to_vec()).collect::<Vec<_>>(), rows.iter().map(|r| r.values().to_vec()).collect::<Vec<_>>());
        let mut sums = [0.0; 10];
        for r in &rows {
            sums[r.number(pair) as usize] += r.number(balance);
        }
        assert_eq!(sums, [0.0; 10], "a frame shows half a transaction");
        assert!(rows.windows(2).all(|w| w[0].number(balance) <= w[1].number(balance)));
        frames += 1;
        if done {
            break;
        }
        std::thread::yield_now();
    }
    for t in threads {
        t.join().unwrap();
    }
    store.apply();
    assert!(committed > 0 && frames > 1);
    assert!(wakes.load(Ordering::Relaxed) >= 1);
}

#[test]
fn transactions_from_one_thread_keep_their_order() {
    let mut store = Store::new();
    store.define(Schema::new("log").field("n", FieldKind::Int)).unwrap();
    let writer = store.writer();
    let t = std::thread::spawn(move || {
        for i in 0..1000 {
            writer.write(|tx| {
                tx.put("log", "last", [("n", i.into())]);
                tx.put("log", i, [("n", i.into())]);
            });
        }
    });
    let mut last = -1.0;
    let n = store.field("log", "n").unwrap();
    loop {
        let finished = t.is_finished();
        store.apply();
        if let Some(r) = store.get("log", &"last".into()) {
            let v = r.number(n);
            assert!(v >= last);
            // the record of the same transaction is there too
            assert!(store.get("log", &(v as i64).into()).is_some());
            last = v;
        }
        if finished {
            break;
        }
    }
    t.join().unwrap();
    store.apply();
    assert_eq!(store.count("log"), 1001);
}
