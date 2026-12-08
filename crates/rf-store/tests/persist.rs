//! Saving: the append log comes back after a crash at any byte, compaction
//! keeps everything, SQLite when the system has it.

use rf_store::{Backend, FieldKind, Key, LogBackend, Query, Schema, Store, Transaction, Value};
use rf_util::Rng;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A fresh folder for one test, in the temporary folder (TMPDIR).
fn temp_dir(name: &str) -> PathBuf {
    let base = std::env::temp_dir();
    let dir = base.join(format!("rf-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn schema() -> Schema {
    Schema::new("notes").field("text", FieldKind::Text).field("n", FieldKind::Int).field("x", FieldKind::Float).unique(&["n"])
}

fn open(backend: Box<dyn Backend>) -> Store {
    let mut s = Store::new();
    s.define(schema()).unwrap();
    s.attach(backend).unwrap();
    s
}

type State = BTreeMap<Key, Vec<Value>>;

fn state(s: &Store) -> State {
    s.records("notes").iter().map(|r| (r.key().clone(), r.values().to_vec())).collect()
}

fn random_tx(rng: &mut Rng, i: usize) -> Transaction {
    let mut tx = Transaction::new();
    for _ in 0..1 + rng.below(4) {
        let key = Key::Int(rng.below(40) as i64);
        if rng.one_in(5) {
            tx.delete("notes", key);
        } else {
            let text = format!("note {i} {}", "é".repeat(rng.below(20)));
            tx.put("notes", key, [("text", text.into()), ("x", (rng.below(1000) as f64 / 7.0).into())]);
        }
    }
    tx
}

#[test]
fn the_log_survives_a_cut_at_any_point() {
    let dir = temp_dir("cut");
    let mut rng = Rng::new(42);
    // the state after each transaction
    let mut states = vec![State::new()];
    {
        let mut s = open(Box::new(LogBackend::new(&dir)));
        for i in 0..60 {
            s.commit(random_tx(&mut rng, i)).unwrap();
            states.push(state(&s));
        }
        s.flush().unwrap();
    }
    let log = std::fs::read(dir.join("store.log")).unwrap();
    let mut last_seen = 0;
    let mut cuts: Vec<usize> = (0..120).map(|_| rng.below(log.len() + 1)).collect();
    cuts.extend([0, 1, 15, 16, 17, log.len() - 1, log.len()]);
    cuts.sort();
    for cut in cuts {
        let d = temp_dir("cut-one");
        std::fs::write(d.join("store.log"), &log[..cut]).unwrap();
        let mut s = open(Box::new(LogBackend::new(&d)));
        let got = state(&s);
        let k = states.iter().rposition(|st| *st == got).unwrap_or_else(|| panic!("cut at {cut}: not a state after a whole transaction"));
        assert!(k >= last_seen, "a longer log gives an older state");
        last_seen = k;
        if cut == log.len() {
            assert_eq!(k, 60);
        }
        // the cut end was dropped: new writes after it read back
        s.write(|tx| {
            tx.put("notes", 1000, [("text", "after".into())]);
        })
        .unwrap();
        s.flush().unwrap();
        let want = state(&s);
        drop(s);
        assert_eq!(state(&open(Box::new(LogBackend::new(&d)))), want, "cut at {cut}");
        let _ = std::fs::remove_dir_all(&d);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damage_in_the_middle_stops_there() {
    let dir = temp_dir("flip");
    let mut states = vec![State::new()];
    {
        let mut s = open(Box::new(LogBackend::new(&dir)));
        let mut rng = Rng::new(3);
        for i in 0..20 {
            s.commit(random_tx(&mut rng, i)).unwrap();
            states.push(state(&s));
        }
    }
    let path = dir.join("store.log");
    let mut log = std::fs::read(&path).unwrap();
    let at = log.len() / 2;
    log[at] ^= 0x40;
    std::fs::write(&path, &log).unwrap();
    let s = open(Box::new(LogBackend::new(&dir)));
    let got = state(&s);
    let k = states.iter().position(|st| *st == got).expect("a whole state");
    assert!(k < 20);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compaction_keeps_everything_and_a_crash_in_it_is_safe() {
    let dir = temp_dir("compact");
    let want;
    {
        let mut s = open(Box::new(LogBackend::new(&dir)));
        let mut rng = Rng::new(9);
        for i in 0..200 {
            s.commit(random_tx(&mut rng, i)).unwrap();
        }
        s.flush().unwrap();
        let before = std::fs::metadata(dir.join("store.log")).unwrap().len();
        s.compact().unwrap();
        assert_eq!(std::fs::metadata(dir.join("store.log")).unwrap().len(), 16, "an empty log after compaction");
        assert!(std::fs::metadata(dir.join("store.snap")).unwrap().len() < before);
        s.write(|tx| {
            tx.put("notes", 7, [("text", "after the snapshot".into()), ("n", 1.into())]);
        })
        .unwrap();
        want = state(&s);
    }
    assert_eq!(state(&open(Box::new(LogBackend::new(&dir)))), want);
    // a crash after the new snapshot but before the new log: the old log
    // (of the older generation) must be skipped
    let snap_gen = std::fs::read(dir.join("store.snap")).unwrap()[12..16].to_vec();
    let mut log = std::fs::read(dir.join("store.log")).unwrap();
    let older = u32::from_le_bytes(snap_gen.clone().try_into().unwrap()) - 1;
    log[12..16].copy_from_slice(&older.to_le_bytes());
    std::fs::write(dir.join("store.log"), &log).unwrap();
    let s = open(Box::new(LogBackend::new(&dir)));
    let got = state(&s);
    assert_ne!(got.get(&Key::Int(7)).map(|v| v[0].clone()), Some(Value::from("after the snapshot")), "the old log was replayed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn records_of_an_older_schema_load() {
    let dir = temp_dir("schema");
    {
        let mut s = Store::new();
        s.define(Schema::new("notes").field("text", FieldKind::Text).field("old", FieldKind::Int)).unwrap();
        s.define(Schema::new("gone").field("a", FieldKind::Int)).unwrap();
        s.attach(Box::new(LogBackend::new(&dir))).unwrap();
        s.write(|tx| {
            tx.put("notes", "a", [("text", "hi".into()), ("old", 3.into())]);
            tx.put("gone", 1, [("a", 1.into())]);
        })
        .unwrap();
    }
    let s = open(Box::new(LogBackend::new(&dir)));
    let r = s.get("notes", &Key::from("a")).unwrap();
    assert_eq!(r.values(), &[Value::from("hi"), Value::Null, Value::Null]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_big_log_compacts_by_itself() {
    let dir = temp_dir("auto");
    let mut s = open(Box::new(LogBackend::new(&dir)));
    let text = "x".repeat(2000);
    for i in 0..4000 {
        s.write(|tx| {
            tx.put("notes", i % 50, [("text", text.as_str().into())]);
        })
        .unwrap();
        if i % 100 == 0 {
            s.flush().unwrap();
            s.apply();
        }
    }
    s.flush().unwrap();
    s.apply();
    s.flush().unwrap();
    assert!(std::fs::metadata(dir.join("store.snap")).is_ok(), "no snapshot was made");
    assert!(std::fs::metadata(dir.join("store.log")).unwrap().len() < 6 << 20);
    let want = state(&s);
    drop(s);
    assert_eq!(state(&open(Box::new(LogBackend::new(&dir)))), want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "sqlite")]
#[test]
fn sqlite_when_the_system_has_it() {
    use rf_store::persist::SqliteBackend;
    if !SqliteBackend::available() {
        eprintln!("skipped: no libsqlite3 on this system");
        return;
    }
    let dir = temp_dir("sqlite");
    let path = dir.join("store.db");
    let mut rng = Rng::new(5);
    let want;
    {
        let mut s = open(Box::new(SqliteBackend::new(&path)));
        for i in 0..100 {
            s.commit(random_tx(&mut rng, i)).unwrap();
        }
        s.write(|tx| {
            tx.put("notes", "text key", [("text", "ünïcode".into()), ("n", (-7).into()), ("x", 0.25.into())]);
        })
        .unwrap();
        s.flush().unwrap();
        want = state(&s);
    }
    let mut s = open(Box::new(SqliteBackend::new(&path)));
    assert_eq!(state(&s), want);
    let live = s.live(&Query::new("notes").sort("n")).unwrap();
    assert_eq!(live.len(), want.len());
    s.compact().unwrap();
    drop(live);
    drop(s);
    assert_eq!(state(&open(Box::new(SqliteBackend::new(&path)))), want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// While a test holds its background work (`rf_util::background::Hold`), a
/// save runs on the test's clock, on the test's thread: the file has the
/// write exactly when the test says the save is done, on every machine.
#[test]
fn saves_run_on_the_test_clock_while_a_test_holds_its_work() {
    use std::time::Duration;
    let dir = temp_dir("held");
    let log_len = || std::fs::metadata(dir.join("store.log")).map_or(0, |m| m.len());
    let hold = rf_util::background::Hold::new();
    hold.set_latency(Duration::from_millis(100)); // a save takes 100 ms
    let mut s = open(Box::new(LogBackend::new(&dir)));
    s.write(|tx| {
        tx.put("notes", "a", [("text", "hi".into())]);
    })
    .unwrap();
    s.apply();
    let before = log_len();
    assert_eq!(hold.pending(), 1, "the save waits in the hold");
    hold.set_now(Duration::from_millis(99));
    hold.run_due();
    assert_eq!(log_len(), before, "not saved before its time");
    hold.set_now(Duration::from_millis(100));
    assert_eq!(hold.run_due(), 1);
    assert!(log_len() > before, "saved at its time");
    // flush saves what waits at once, in order
    s.write(|tx| {
        tx.put("notes", "b", [("text", "there".into())]);
    })
    .unwrap();
    s.apply();
    s.flush().unwrap();
    let want = state(&s);
    drop(s);
    drop(hold);
    assert_eq!(state(&open(Box::new(LogBackend::new(&dir)))), want);
    let _ = std::fs::remove_dir_all(&dir);
}
