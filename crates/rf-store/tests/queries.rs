//! Queries, indexes and live queries against a naive model: random writes,
//! and after each one every query must give what a full scan and sort give,
//! and the diffs of every live query, applied to a copy of its rows, must
//! give its rows.

use rf_store::{Diff, FieldKind, Filter, Key, Order, Query, Record, Schema, Store, StoreError, Transaction, Value, compare};
use rf_util::Rng;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

const WORDS: &[&str] = &["apple", "Banana", "cherry", "date", "Elder", "fig", "grape", "kiwi"];

fn schema() -> Schema {
    Schema::new("items")
        .field("name", FieldKind::Text)
        .field("group", FieldKind::Int)
        .field("score", FieldKind::Float)
        .field("done", FieldKind::Bool)
        .field("code", FieldKind::Text)
        .index(&["group", "score"])
        .index(&["done"])
        .unique(&["code"])
}

/// The naive model: key -> values (name, group, score, done, code).
type Naive = BTreeMap<Key, Vec<Value>>;

fn random_value(rng: &mut Rng, field: usize) -> Value {
    if rng.one_in(12) {
        return Value::Null;
    }
    match field {
        0 => Value::from(format!("{} {}", rng.pick(WORDS), rng.pick(WORDS))),
        1 => Value::Int(rng.below(5) as i64),
        2 => Value::Float(rng.below(40) as f64 / 4.0),
        3 => Value::Bool(rng.one_in(2)),
        _ => Value::from(format!("c{}", rng.below(60))),
    }
}

const NAMES: [&str; 5] = ["name", "group", "score", "done", "code"];

fn random_tx(rng: &mut Rng, keys: u64) -> Transaction {
    let mut tx = Transaction::new();
    for _ in 0..1 + rng.below(3) {
        let key = Key::Int(rng.below(keys as usize) as i64);
        match rng.below(10) {
            0..=4 => {
                let fields: Vec<(&str, Value)> = (0..5).map(|f| (NAMES[f], random_value(rng, f))).collect();
                tx.put("items", key, fields);
            }
            5..=7 => {
                let f = rng.below(5);
                tx.patch("items", key, [(NAMES[f], random_value(rng, f))]);
            }
            _ => {
                tx.delete("items", key);
            }
        }
    }
    tx
}

/// Apply a transaction to the naive model: all or nothing, like the store.
fn naive_apply(m: &mut Naive, tx: &Transaction) -> bool {
    let mut next = m.clone();
    for op in &tx.ops {
        match op {
            rf_store::Op::Put { key, fields, .. } => {
                let mut v = vec![Value::Null; 5];
                for (n, x) in fields {
                    let i = NAMES.iter().position(|f| **f == **n).unwrap();
                    v[i] = x.clone();
                }
                next.insert(key.clone(), v);
            }
            rf_store::Op::Patch { key, fields, .. } => {
                let Some(v) = next.get_mut(key) else { return false };
                for (n, x) in fields {
                    let i = NAMES.iter().position(|f| **f == **n).unwrap();
                    v[i] = x.clone();
                }
            }
            rf_store::Op::Delete { key, .. } => {
                next.remove(key);
            }
            rf_store::Op::Restore { .. } => unreachable!(),
        }
        // the unique code
        let mut codes: Vec<&Value> = next.values().map(|v| &v[4]).filter(|c| !matches!(c, Value::Null)).collect();
        codes.sort_by(|a, b| compare(a, b));
        if codes.windows(2).any(|w| compare(w[0], w[1]).is_eq()) {
            return false;
        }
    }
    *m = next;
    true
}

/// The naive model's filter: keep a record with these values?
type Keep = Box<dyn Fn(&[Value]) -> bool>;

/// The queries the test keeps live, and how the naive model answers them.
struct Case {
    query: Query,
    keep: Keep,
    sort: Vec<(usize, Order)>,
}

fn cases() -> Vec<Case> {
    let lower = |v: &Value| v.as_str().map(str::to_lowercase).unwrap_or_default();
    vec![
        Case { query: Query::new("items"), keep: Box::new(|_| true), sort: vec![] },
        Case { query: Query::new("items").filter(Filter::eq("group", 2)).sort("score"), keep: Box::new(|v| compare(&v[1], &Value::Int(2)).is_eq()), sort: vec![(2, Order::Ascending)] },
        Case {
            query: Query::new("items").filter(Filter::eq("done", false)).sort_desc("score").sort("name").offset(3).limit(7),
            keep: Box::new(|v| compare(&v[3], &Value::Bool(false)).is_eq()),
            sort: vec![(2, Order::Descending), (0, Order::Ascending)],
        },
        Case {
            query: Query::new("items").filter(Filter::text(&["name", "code"], "an c")).sort("group").limit(10),
            keep: Box::new(move |v| ["an", "c"].iter().all(|w| [&v[0], &v[4]].iter().any(|f| lower(f).contains(w)))),
            sort: vec![(1, Order::Ascending)],
        },
        Case {
            query: Query::new("items").filter(Filter::ge("score", 3.0).and(Filter::lt("score", 7.5)).or(Filter::IsNull("name".into()))).sort("done").sort_desc("group"),
            keep: Box::new(|v| (compare(&v[2], &Value::Float(3.0)).is_ge() && compare(&v[2], &Value::Float(7.5)).is_lt()) || matches!(v[0], Value::Null)),
            sort: vec![(3, Order::Ascending), (1, Order::Descending)],
        },
        Case {
            query: Query::new("items").filter(Filter::In("group".into(), vec![Value::Int(0), Value::Int(4)]).and(Filter::ne("done", true).not())).offset(2),
            keep: Box::new(|v| (compare(&v[1], &Value::Int(0)).is_eq() || compare(&v[1], &Value::Int(4)).is_eq()) && compare(&v[3], &Value::Bool(true)).is_eq()),
            sort: vec![],
        },
        Case {
            query: Query::new("items").filter(Filter::eq("group", 1).and(Filter::eq("score", 2.5))).sort("code"),
            keep: Box::new(|v| compare(&v[1], &Value::Int(1)).is_eq() && compare(&v[2], &Value::Float(2.5)).is_eq()),
            sort: vec![(4, Order::Ascending)],
        },
    ]
}

fn naive_query(m: &Naive, c: &Case) -> Vec<Key> {
    let mut rows: Vec<(&Key, &Vec<Value>)> = m.iter().filter(|(_, v)| (c.keep)(v)).collect();
    rows.sort_by(|a, b| {
        for &(f, o) in &c.sort {
            let x = compare(&a.1[f], &b.1[f]);
            if x != Ordering::Equal {
                return if o == Order::Descending { x.reverse() } else { x };
            }
        }
        a.0.cmp(b.0)
    });
    let rows = rows.into_iter().skip(c.query.offset).map(|r| r.0.clone());
    match c.query.limit {
        Some(l) => rows.take(l).collect(),
        None => rows.collect(),
    }
}

fn apply_diffs(mirror: &mut Vec<Arc<Record>>, diffs: Vec<Diff>, live: &rf_store::LiveQuery) {
    for d in diffs {
        match d {
            Diff::Insert { index, record } => mirror.insert(index, record),
            Diff::Remove { index, record } => {
                let r = mirror.remove(index);
                assert_eq!(r.key(), record.key());
            }
            Diff::Move { from, to, record } => {
                let r = mirror.remove(from);
                assert_eq!(r.key(), record.key());
                mirror.insert(to, r);
            }
            Diff::Update { index, before, after } => {
                assert_eq!(mirror[index].key(), before.key());
                mirror[index] = after;
            }
            Diff::Reset => *mirror = live.rows(),
        }
    }
}

#[test]
fn queries_and_live_queries_match_a_naive_model() {
    for seed in 1..=6 {
        let mut rng = Rng::new(seed);
        let mut store = Store::new();
        store.define(schema()).unwrap();
        let mut naive = Naive::new();
        let cases = cases();
        let lives: Vec<_> = cases.iter().map(|c| store.live(&c.query).unwrap()).collect();
        let mut subs: Vec<_> = lives.iter().map(|l| l.subscribe()).collect();
        let mut mirrors: Vec<Vec<Arc<Record>>> = vec![Vec::new(); cases.len()];
        let keys = 20 + seed * 15;
        for step in 0..600 {
            let tx = random_tx(&mut rng, keys);
            let want_ok = naive_apply(&mut naive, &tx);
            let got = store.commit(tx.clone());
            assert_eq!(got.is_ok(), want_ok, "seed {seed} step {step}: {tx:?} -> {got:?}");
            if let Err(e) = &got {
                assert!(matches!(e, StoreError::Unique { .. } | StoreError::NotFound(..)), "{e}");
            }
            for (i, c) in cases.iter().enumerate() {
                let want = naive_query(&naive, c);
                let once: Vec<Key> = store.select(&c.query).unwrap().iter().map(|r| r.key().clone()).collect();
                assert_eq!(once, want, "seed {seed} step {step} select {:?}", c.query);
                let live: Vec<Key> = lives[i].rows().iter().map(|r| r.key().clone()).collect();
                assert_eq!(live, want, "seed {seed} step {step} live {:?}", c.query);
                apply_diffs(&mut mirrors[i], subs[i].take(), &lives[i]);
                let mirrored: Vec<Key> = mirrors[i].iter().map(|r| r.key().clone()).collect();
                assert_eq!(mirrored, want, "seed {seed} step {step} diffs {:?}", c.query);
                // the mirrored records are the stored ones
                for r in &mirrors[i] {
                    assert_eq!(r.values(), &naive[r.key()][..]);
                }
            }
        }
    }
}

#[test]
fn a_change_sends_only_what_changed() {
    let mut store = Store::new();
    store.define(schema()).unwrap();
    store
        .write(|tx| {
            for i in 0..1000 {
                tx.put("items", i, [("name", format!("n{i:04}").into()), ("group", (i % 3).into()), ("score", (i as f64).into())]);
            }
        })
        .unwrap();
    let live = store.live(&Query::new("items").filter(Filter::eq("group", 1)).sort("score")).unwrap();
    let mut sub = live.subscribe();
    assert_eq!(live.len(), 333);
    // a field that does not sort: one update
    store.write(|tx| {
        tx.patch("items", 4, [("name", "x".into())]);
    })
    .unwrap();
    assert!(matches!(&sub.take()[..], [Diff::Update { index: 1, .. }]));
    // a new score: one move (and the update)
    store.write(|tx| {
        tx.patch("items", 4, [("score", 5000.0.into())]);
    })
    .unwrap();
    assert!(matches!(&sub.take()[..], [Diff::Move { from: 1, to: 332, .. }, Diff::Update { index: 332, .. }]));
    // a record of another group: nothing
    store.write(|tx| {
        tx.patch("items", 3, [("score", 0.5.into())]);
    })
    .unwrap();
    assert!(sub.take().is_empty());
    // into the filter, out of it
    store.write(|tx| {
        tx.patch("items", 3, [("group", 1.into())]);
    })
    .unwrap();
    assert!(matches!(&sub.take()[..], [Diff::Insert { index: 0, .. }]));
    store.write(|tx| {
        tx.delete("items", 3);
    })
    .unwrap();
    assert!(matches!(&sub.take()[..], [Diff::Remove { index: 0, .. }]));
    // an unchanged patch changes nothing
    let cs = store.write(|tx| {
        tx.patch("items", 7, [("group", 1.into())]);
    });
    assert!(cs.unwrap().is_empty());
    assert!(sub.take().is_empty());
}

#[test]
fn transactions_are_whole_and_undo() {
    let mut store = Store::new();
    store.define(schema()).unwrap();
    let all = store.live(&Query::new("items").sort("code")).unwrap();
    let cs = store
        .write(|tx| {
            tx.put("items", 1, [("code", "a".into())]);
            tx.put("items", 2, [("code", "b".into())]);
        })
        .unwrap();
    // the second write breaks the unique index: the first is undone too
    let err = store.write(|tx| {
        tx.patch("items", 1, [("name", "changed".into())]);
        tx.put("items", 3, [("code", "a".into())]);
    });
    assert!(matches!(err, Err(StoreError::Unique { .. })), "{err:?}");
    assert_eq!(store.get("items", &Key::Int(1)).unwrap().get(store.field("items", "name").unwrap()), &Value::Null);
    assert_eq!(all.len(), 2);
    // a value of the wrong kind
    assert!(matches!(store.write(|tx| { tx.put("items", 9, [("group", "x".into())]); }), Err(StoreError::Type { .. })));
    assert!(matches!(store.write(|tx| { tx.put("items", 9, [("nope", 1.into())]); }), Err(StoreError::UnknownField(..))));
    // undo and redo
    let edit = store.write(|tx| {
        tx.patch("items", 2, [("code", "z".into()), ("score", 2.into())]);
        tx.delete("items", 1);
    }).unwrap();
    assert_eq!(all.rows().iter().map(|r| r.key().clone()).collect::<Vec<_>>(), [Key::Int(2)]);
    store.commit(edit.undo()).unwrap();
    assert_eq!(all.rows().iter().map(|r| r.key().clone()).collect::<Vec<_>>(), [Key::Int(1), Key::Int(2)]);
    assert_eq!(store.records("items").iter().map(|r| r.values().to_vec()).collect::<Vec<_>>(), cs.changes.iter().map(|c| c.after.as_ref().unwrap().values().to_vec()).collect::<Vec<_>>());
    store.commit(edit.redo()).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(store.get("items", &Key::Int(2)).unwrap().number(store.field("items", "score").unwrap()), 2.0);
}

#[test]
fn windows_and_resets() {
    let mut store = Store::new();
    store.define(schema()).unwrap();
    store.write(|tx| {
        for i in 0..50 {
            tx.put("items", i, [("score", ((i * 7) % 50).into())]);
        }
    })
    .unwrap();
    let live = store.live(&Query::new("items").sort("score").offset(10).limit(5)).unwrap();
    let mut sub = live.subscribe();
    let mut mirror = live.rows();
    assert_eq!(mirror.iter().map(|r| r.number(rf_store::FieldId(2))).collect::<Vec<_>>(), [10.0, 11.0, 12.0, 13.0, 14.0]);
    store.write(|tx| {
        tx.put("items", 100, [("score", (-1).into())]);
    })
    .unwrap();
    apply_diffs(&mut mirror, sub.take(), &live);
    assert_eq!(mirror.iter().map(|r| r.number(rf_store::FieldId(2))).collect::<Vec<_>>(), [9.0, 10.0, 11.0, 12.0, 13.0]);
    store.set_window(&live, 0, Some(2));
    let d = sub.take();
    assert!(matches!(&d[..], [Diff::Reset]));
    assert_eq!(live.len(), 2);
    // a grid's header click: a new order at the next apply
    live.request_sort(vec![(rf_store::FieldId(2), Order::Descending)]);
    store.apply();
    assert!(matches!(&sub.take()[..], [Diff::Reset]));
    assert_eq!(live.get(0).unwrap().number(rf_store::FieldId(2)), 49.0);
}
