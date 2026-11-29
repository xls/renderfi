//! The sync engine: the only code that talks to the server. The UI writes
//! the store (through the methods here) and reads it; it never waits for
//! the network.
//!
//! - **Optimistic writes.** A change goes into the store at once, marked
//!   `pending`, together with an entry in the `outbox` collection (in one
//!   transaction). The UI shows it in the same frame.
//! - **The outbox** is sent in order, one request at a time. It is part of
//!   the store, so it is saved with it: changes made offline survive a
//!   restart.
//! - **Rollback.** When the server refuses a change (a 4xx answer), the
//!   record goes back to what it was before (the outbox entry keeps it) and
//!   the app shows why.
//! - **Offline.** When the network fails, the entry stays; the engine tries
//!   again later, waiting longer each time (up to 8 seconds).
//! - **Refresh.** Every few seconds the engine asks the server what changed
//!   since the last version it saw, and merges it, skipping records that
//!   still have local changes on the way (those win until the server has
//!   them).

use crate::server::{FakeServer, Request, Response};
use rf_store::{FieldKind, Filter, Key, Origin, Query, Record, Schema, Store, Transaction, Value};
use rf_util::json::Json;
use std::sync::Arc;

/// Origin of a rollback (an app number, see `rf_store::Origin`).
pub const ROLLBACK: Origin = Origin(100);

/// The collections of the app.
pub fn define(store: &mut Store) {
    store
        .define(
            Schema::new("issues")
                .field("title", FieldKind::Text)
                .field("status", FieldKind::Text)
                .field("priority", FieldKind::Int)
                .field("version", FieldKind::Int)
                .field("pending", FieldKind::Bool)
                .field("error", FieldKind::Text)
                .index(&["status"]),
        )
        .expect("the issues collection");
    store
        .define(Schema::new("outbox").field("seq", FieldKind::Int).field("method", FieldKind::Text).field("issue", FieldKind::Text).field("body", FieldKind::Text).field("before", FieldKind::Text).index(&["issue"]))
        .expect("the outbox collection");
    store.define(Schema::new("meta").field("since", FieldKind::Int).field("status", FieldKind::Text).field("notice", FieldKind::Text).field("next", FieldKind::Int)).expect("the meta collection");
}

/// The fields of an issue the server knows, as JSON.
fn issue_json(r: &Record, store: &Store) -> Json {
    let f = |n: &str| store.field("issues", n).expect("an issue field");
    Json::obj([("title", Json::from(r.text(f("title")))), ("status", Json::from(r.text(f("status")))), ("priority", Json::from(r.number(f("priority")) as i64))])
}

fn text(v: &Json) -> Value {
    v.as_str().map_or(Value::Null, Value::from)
}

/// What is on the way to the server.
enum InFlight {
    /// An outbox entry (its key).
    Change(Key),
    Refresh,
}

pub struct SyncEngine {
    pub server: FakeServer,
    in_flight: Option<(u64, InFlight)>,
    next_request: u64,
    /// When to send again after a network error, and the wait after that.
    retry_at: f64,
    backoff: f64,
    /// When to ask the server for changes next.
    refresh_at: f64,
    /// How often to refresh (seconds).
    pub refresh_every: f64,
    outbox: rf_store::LiveQuery,
}

const META: &str = "sync";

impl SyncEngine {
    pub fn new(store: &mut Store, server: FakeServer) -> SyncEngine {
        let outbox = store.live(&Query::new("outbox").sort("seq")).expect("the outbox query");
        let mut s = SyncEngine { server, in_flight: None, next_request: 1, retry_at: 0.0, backoff: 0.5, refresh_at: 0.0, refresh_every: 3.0, outbox };
        s.status(store, "", None);
        s
    }

    fn meta(&self, store: &Store, field: &str) -> Value {
        let f = store.field("meta", field).expect("a meta field");
        store.get("meta", &Key::from(META)).map_or(Value::Null, |r| r.get(f).clone())
    }

    /// Set the status line (and a notice, when given).
    fn status(&mut self, store: &mut Store, status: &str, notice: Option<&str>) {
        let waiting = self.outbox.len();
        let line = match (status, waiting) {
            ("", 0) => "All changes are saved on the server".to_string(),
            ("", n) => format!("Sending {n} change(s)"),
            (s, _) => s.to_string(),
        };
        let mut tx = Transaction::with_origin(Origin::REMOTE);
        if store.get("meta", &Key::from(META)).is_none() {
            tx.put("meta", META, [("since", 0.into()), ("next", 1.into())]);
        }
        let mut fields = vec![("status", Value::from(line))];
        if let Some(n) = notice {
            fields.push(("notice", Value::from(n)));
        }
        tx.patch("meta", META, fields);
        let _ = store.commit(tx);
    }

    /// A key for a new issue, unique on this device (the server takes
    /// the ids its clients make).
    fn new_id(&mut self, store: &mut Store) -> String {
        let n = self.meta(store, "next");
        let n = if let Value::Int(i) = n { i } else { 1 };
        let _ = store.write(|tx| {
            tx.patch("meta", META, [("next", (n + 1).into())]);
        });
        format!("c{}-{n}", std::process::id() % 1000)
    }

    fn queue(&mut self, store: &mut Store, tx: &mut Transaction, method: &str, issue: &str, body: Json, before: Option<&Arc<Record>>) {
        let seq = self.outbox.read().iter().last().map_or(0, |r| r.number(store.field("outbox", "seq").expect("seq")) as i64) + 1;
        let before = before.map(|r| {
            let mut j = issue_json(r, store);
            j.set("version", Json::from(r.number(store.field("issues", "version").expect("version")) as i64));
            j.to_string()
        });
        tx.put("outbox", format!("{issue}#{seq}"), [
            ("seq", seq.into()),
            ("method", method.into()),
            ("issue", issue.into()),
            ("body", body.to_string().into()),
            ("before", before.map_or(Value::Null, Value::from)),
        ]);
    }

    // ---- what the UI asks for --------------------------------------------------

    /// A new issue: in the store now, on the server later.
    pub fn add(&mut self, store: &mut Store, title: &str, priority: i64) -> Key {
        let id = self.new_id(store);
        let mut tx = Transaction::new();
        tx.put("issues", id.as_str(), [("title", title.into()), ("status", "open".into()), ("priority", priority.into()), ("version", 0.into()), ("pending", true.into())]);
        let body = Json::obj([("title", Json::from(title)), ("status", Json::from("open")), ("priority", Json::from(priority))]);
        self.queue(store, &mut tx, "PUT", &id, body, None);
        let _ = store.commit(tx);
        self.status(store, "", None);
        Key::from(id)
    }

    /// Change fields of an issue (title, status, priority).
    pub fn edit(&mut self, store: &mut Store, id: &Key, fields: &[(&str, Value)]) {
        let Some(before) = store.get("issues", id).cloned() else { return };
        let mut tx = Transaction::new();
        let mut patch: Vec<(&str, Value)> = fields.to_vec();
        patch.push(("pending", true.into()));
        patch.push(("error", Value::Null));
        tx.patch("issues", id.clone(), patch);
        let mut body = Json::obj::<&str>([]);
        for (n, v) in fields {
            body.set(n, match v {
                Value::Int(i) => Json::from(*i),
                Value::String(s) => Json::from(&**s),
                _ => Json::Null,
            });
        }
        self.queue(store, &mut tx, "PATCH", &id.to_string(), body, Some(&before));
        let _ = store.commit(tx);
        self.status(store, "", None);
    }

    pub fn delete(&mut self, store: &mut Store, id: &Key) {
        let Some(before) = store.get("issues", id).cloned() else { return };
        let mut tx = Transaction::new();
        tx.delete("issues", id.clone());
        self.queue(store, &mut tx, "DELETE", &id.to_string(), Json::Null, Some(&before));
        let _ = store.commit(tx);
        self.status(store, "", None);
    }

    /// Ask the server for changes at the next turn.
    pub fn refresh_now(&mut self) {
        self.refresh_at = 0.0;
    }

    /// True when nothing waits: no request on the way, an empty outbox.
    pub fn idle(&self) -> bool {
        self.in_flight.is_none() && self.outbox.is_empty()
    }

    // ---- the loop ------------------------------------------------------------

    /// Once per frame: handle answers, send what is next. `now`: seconds.
    pub fn turn(&mut self, store: &mut Store, now: f64) {
        for r in self.server.poll() {
            self.answer(store, r, now);
        }
        if self.in_flight.is_some() || now < self.retry_at {
            return;
        }
        if let Some(entry) = self.outbox.get(0) {
            let f = |n: &str| store.field("outbox", n).expect("an outbox field");
            let method: &'static str = match entry.text(f("method")) {
                "PUT" => "PUT",
                "PATCH" => "PATCH",
                _ => "DELETE",
            };
            let body = Json::parse(entry.text(f("body"))).unwrap_or(Json::Null);
            let path = format!("/issues/{}", entry.text(f("issue")));
            self.send(Request { id: 0, method, path, body }, InFlight::Change(entry.key().clone()));
        } else if now >= self.refresh_at {
            let since = self.meta(store, "since");
            let since = if let Value::Int(i) = since { i } else { 0 };
            self.send(Request { id: 0, method: "GET", path: format!("/issues?since={since}"), body: Json::Null }, InFlight::Refresh);
            self.refresh_at = now + self.refresh_every;
        }
    }

    fn send(&mut self, mut r: Request, what: InFlight) {
        r.id = self.next_request;
        self.next_request += 1;
        self.in_flight = Some((r.id, what));
        self.server.send(r);
    }

    fn answer(&mut self, store: &mut Store, r: Response, now: f64) {
        let Some((id, what)) = self.in_flight.take() else { return };
        if id != r.id {
            self.in_flight = Some((id, what));
            return;
        }
        if r.status == 0 {
            // the network failed: try again later, the entry stays
            self.retry_at = now + self.backoff;
            self.backoff = (self.backoff * 2.0).min(8.0);
            let n = self.outbox.len();
            self.status(store, &format!("Offline: {n} change(s) wait. Trying again in {:.0} s", (self.retry_at - now).ceil()), None);
            return;
        }
        self.backoff = 0.5;
        match what {
            InFlight::Refresh => self.merge(store, &r.body),
            InFlight::Change(entry) => self.confirmed(store, &entry, r),
        }
    }

    /// Does an issue have changes in the outbox (other than `except`)?
    fn has_pending(&self, store: &Store, issue: &str, except: Option<&Key>) -> bool {
        let q = Query::new("outbox").filter(Filter::eq("issue", issue));
        store.select(&q).map(|v| v.iter().any(|r| Some(r.key()) != except)).unwrap_or(false)
    }

    /// The server answered an outbox entry.
    fn confirmed(&mut self, store: &mut Store, entry: &Key, r: Response) {
        let Some(e) = store.get("outbox", entry).cloned() else { return };
        let f = |n: &str| store.field("outbox", n).expect("an outbox field");
        let issue = e.text(f("issue")).to_string();
        let more = self.has_pending(store, &issue, Some(entry));
        let mut tx = Transaction::with_origin(Origin::REMOTE);
        tx.delete("outbox", entry.clone());
        if r.status < 300 {
            if e.text(f("method")) != "DELETE" && store.get("issues", &Key::from(issue.as_str())).is_some() {
                let version = r.body.get("version").as_i64().unwrap_or(0);
                tx.patch("issues", issue.as_str(), [("version", version.into()), ("pending", more.into())]);
            }
            let _ = store.commit(tx);
            self.status(store, "", None);
            return;
        }
        // refused: put the record back as it was before this change
        let why = r.body.get("error").as_str().unwrap_or("refused").to_string();
        tx.origin = ROLLBACK;
        let before = Json::parse(e.text(f("before"))).ok();
        match (e.text(f("method")), before) {
            ("PUT", _) | (_, None) => {
                tx.delete("issues", issue.as_str());
            }
            (_, Some(b)) => {
                tx.put("issues", issue.as_str(), [
                    ("title", text(b.get("title"))),
                    ("status", text(b.get("status"))),
                    ("priority", b.get("priority").as_i64().map_or(Value::Null, Value::Int)),
                    ("version", b.get("version").as_i64().map_or(Value::Null, Value::Int)),
                    ("pending", more.into()),
                    ("error", why.as_str().into()),
                ]);
            }
        }
        let _ = store.commit(tx);
        self.status(store, "", Some(&format!("The server refused a change: {why}. It was undone.")));
    }

    /// Merge what the server says changed since the last refresh.
    fn merge(&mut self, store: &mut Store, body: &Json) {
        let mut tx = Transaction::with_origin(Origin::REMOTE);
        for i in body.get("issues").items() {
            let Some(id) = i.get("id").as_str() else { continue };
            if self.has_pending(store, id, None) {
                continue; // a local change is on the way: it wins until the server has it
            }
            tx.put("issues", id, [
                ("title", text(i.get("title"))),
                ("status", text(i.get("status"))),
                ("priority", i.get("priority").as_i64().map_or(Value::Null, Value::Int)),
                ("version", i.get("version").as_i64().map_or(Value::Null, Value::Int)),
                ("pending", false.into()),
            ]);
        }
        for d in body.get("deleted").items() {
            if let Some(id) = d.as_str()
                && !self.has_pending(store, id, None)
            {
                tx.delete("issues", id);
            }
        }
        if let Some(v) = body.get("version").as_i64() {
            tx.patch("meta", META, [("since", v.into())]);
        }
        let _ = store.commit(tx);
        self.status(store, "", None);
    }
}
