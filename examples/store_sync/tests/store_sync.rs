//! The sync pattern, headless: optimistic writes, rollback, offline mode,
//! background refresh, and changes that survive a restart. The fake server
//! answers at once (no latency), so the tests are quick.

use renderfi::Ui;
use rf_store::{Key, Value};
use std::path::PathBuf;
use std::time::Duration;
use store_sync::Issues;
use store_sync::server::{FakeServer, ServerConfig};

struct Rig {
    ui: Ui,
    app: Issues,
    time: f64,
}

fn quick() -> ServerConfig {
    ServerConfig { latency: (Duration::ZERO, Duration::from_millis(1)), teammate: None, seed: 1 }
}

impl Rig {
    fn new(dir: Option<PathBuf>) -> Rig {
        Rig::with(dir, FakeServer::start(quick(), || {}))
    }

    fn with(dir: Option<PathBuf>, server: FakeServer) -> Rig {
        let mut ui = store_sync::ui();
        ui.set_time(0.0);
        let _widgets = store_sync::widgets(&mut ui);
        let app = Issues::new(&mut ui, dir, server);
        let mut r = Rig { ui, app, time: 0.0 };
        r.frame();
        r
    }

    /// One frame: a step of the clock, the app, the UI.
    fn frame(&mut self) {
        self.time += 0.1;
        self.ui.set_time(self.time);
        self.app.frame(&mut self.ui);
        self.ui.update(760.0, 560.0);
    }

    /// Frames until the outbox is empty and nothing is on the way.
    fn settle(&mut self) {
        let start = std::time::Instant::now();
        loop {
            self.frame();
            if self.app.sync.idle() {
                // one more round for a refresh that may be due
                self.frame();
                if self.app.sync.idle() {
                    return;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(10), "the sync never settles");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn data(&self, path: &str) -> Option<Value> {
        self.ui.data(path).cloned()
    }

    fn state(&self, key: &Key) -> String {
        self.data(&format!("issues.{key}.state")).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }
}

#[test]
fn an_optimistic_add_shows_at_once_and_is_confirmed() {
    let mut r = Rig::new(None);
    let id = r.app.sync.add(&mut r.app.store, "Write the docs", 3);
    r.app.frame(&mut r.ui);
    // in the list before the server answered, marked as sending
    assert_eq!(r.app.titles(), ["Write the docs"]);
    assert_eq!(r.state(&id), "sending");
    r.settle();
    assert_eq!(r.state(&id), "open");
    assert_eq!(r.app.sync.server.snapshot().get(&id.to_string()).map(|i| i.0.clone()), Some("Write the docs".into()));
    assert_eq!(r.data("meta.sync.status").unwrap(), Value::from("All changes are saved on the server"));
}

#[test]
fn a_refused_change_is_rolled_back() {
    let mut r = Rig::new(None);
    let id = r.app.sync.add(&mut r.app.store, "Fine", 2);
    r.settle();
    r.app.sync.edit(&mut r.app.store, &id, &[("title", Value::from("Not fine!"))]);
    r.app.frame(&mut r.ui);
    assert_eq!(r.app.titles(), ["Not fine!"]);
    r.settle();
    assert_eq!(r.app.titles(), ["Fine"]);
    assert_eq!(r.state(&id), "refused");
    let notice = r.data("meta.sync.notice").unwrap();
    assert!(notice.as_str().unwrap().contains("no '!'"), "{notice:?}");
    // a refused new issue goes away
    r.app.sync.add(&mut r.app.store, "Loud!", 2);
    r.app.frame(&mut r.ui);
    assert_eq!(r.app.titles().len(), 2);
    r.settle();
    assert_eq!(r.app.titles(), ["Fine"]);
}

#[test]
fn offline_changes_wait_and_go_out_later() {
    let mut r = Rig::new(None);
    r.app.sync.server.set_offline(true);
    let a = r.app.sync.add(&mut r.app.store, "Offline one", 1);
    let b = r.app.sync.add(&mut r.app.store, "Offline two", 2);
    r.app.sync.edit(&mut r.app.store, &a, &[("status", Value::from("done"))]);
    for _ in 0..30 {
        r.frame();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(r.data("meta.sync.status").unwrap().as_str().unwrap().starts_with("Offline: 3 change(s) wait"));
    assert!(r.app.sync.server.snapshot().is_empty());
    assert_eq!(r.state(&a), "sending");
    r.app.sync.server.set_offline(false);
    r.time += 10.0; // past the back-off
    r.settle();
    let server = r.app.sync.server.snapshot();
    assert_eq!(server[&a.to_string()].1, "done");
    assert_eq!(server[&b.to_string()].0, "Offline two");
    assert_eq!(r.state(&a), "done");
}

#[test]
fn a_refresh_merges_the_server_but_keeps_local_changes() {
    let mut r = Rig::new(None);
    let mine = r.app.sync.add(&mut r.app.store, "Mine", 1);
    r.settle();
    // a teammate files an issue and renames mine
    r.app.sync.server.teammate_edit("t1", "From a teammate");
    r.app.sync.server.teammate_edit(&mine.to_string(), "Renamed by a teammate");
    r.app.sync.refresh_now();
    r.settle();
    let mut titles = r.app.titles();
    titles.sort();
    assert_eq!(titles, ["From a teammate", "Renamed by a teammate"]);
    // a local change on the way wins over the server's older value
    r.app.sync.server.set_offline(true);
    r.app.sync.edit(&mut r.app.store, &Key::from("t1"), &[("title", Value::from("My title"))]);
    r.app.sync.server.set_offline(false);
    r.app.sync.server.teammate_edit("t1", "Their title");
    r.app.sync.refresh_now();
    r.frame();
    assert!(r.app.titles().contains(&"My title".to_string()));
    r.time += 10.0;
    r.settle();
    r.app.sync.refresh_now();
    r.settle();
    assert!(r.app.titles().contains(&"My title".to_string()), "{:?}", r.app.titles());
}

#[test]
fn the_outbox_survives_a_restart() {
    let dir = std::env::var_os("RF_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join(format!("rf-store-sync-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let server = FakeServer::start(quick(), || {});
    server.set_offline(true);
    let id;
    {
        let mut r = Rig::with(Some(dir.clone()), server);
        id = r.app.sync.add(&mut r.app.store, "Made offline", 2);
        r.frame();
        r.app.store.flush().unwrap();
    }
    // a new process: the issue and its change are still there
    let server = FakeServer::start(quick(), || {});
    let mut r = Rig::with(Some(dir.clone()), server);
    assert_eq!(r.app.titles(), ["Made offline"]);
    assert_eq!(r.state(&id), "sending");
    r.settle();
    assert_eq!(r.app.sync.server.snapshot()[&id.to_string()].0, "Made offline");
    assert_eq!(r.state(&id), "open");
    drop(r);
    let _ = std::fs::remove_dir_all(&dir);
}
