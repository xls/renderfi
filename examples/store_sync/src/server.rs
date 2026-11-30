//! A fake REST server in the same process: a thread with its own issue
//! table, slow answers (latency), refused writes, an "offline" switch, and
//! a teammate who changes issues now and then. No network is used: requests
//! and answers go through channels, with JSON bodies as a real server
//! would send.
//!
//! ```text
//! GET    /issues?since=V   -> {"version": N, "issues": [...], "deleted": [...]}
//! PUT    /issues/ID        -> the issue (made or replaced)
//! PATCH  /issues/ID        -> the issue, 404 when it is gone
//! DELETE /issues/ID        -> {}
//! ```
//!
//! A title with a `!` is refused (422), so the app can show a rollback.

use rf_util::json::Json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

/// A request, as an HTTP client would send it.
#[derive(Clone, Debug)]
pub struct Request {
    pub id: u64,
    pub method: &'static str,
    pub path: String,
    pub body: Json,
}

/// An answer. `status` 0: the network failed (the server was not reached).
#[derive(Clone, Debug)]
pub struct Response {
    pub id: u64,
    pub status: u16,
    pub body: Json,
}

/// How the server behaves.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// The shortest and the longest time an answer takes.
    pub latency: (Duration, Duration),
    /// How often the teammate changes an issue (None: never).
    pub teammate: Option<Duration>,
    pub seed: u64,
}

impl Default for ServerConfig {
    fn default() -> ServerConfig {
        ServerConfig { latency: (Duration::from_millis(150), Duration::from_millis(600)), teammate: Some(Duration::from_secs(4)), seed: 7 }
    }
}

#[derive(Clone)]
struct Issue {
    title: String,
    status: String,
    priority: i64,
    version: i64,
}

impl Issue {
    fn json(&self, id: &str) -> Json {
        Json::obj([
            ("id", Json::from(id)),
            ("title", Json::from(self.title.as_str())),
            ("status", Json::from(self.status.as_str())),
            ("priority", Json::from(self.priority)),
            ("version", Json::from(self.version)),
        ])
    }
}

/// The server's data: issues, deleted ids, a version that grows.
#[derive(Default)]
struct Data {
    issues: BTreeMap<String, Issue>,
    deleted: BTreeMap<String, i64>,
    version: i64,
}

impl Data {
    fn bump(&mut self) -> i64 {
        self.version += 1;
        self.version
    }

    fn handle(&mut self, r: &Request) -> (u16, Json) {
        let error = |status, text: &str| (status, Json::obj([("error", Json::from(text))]));
        let id = r.path.strip_prefix("/issues/").unwrap_or("").to_string();
        match r.method {
            "GET" => {
                let since = r.path.split("since=").nth(1).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                let issues: Vec<Json> = self.issues.iter().filter(|(_, i)| i.version > since).map(|(id, i)| i.json(id)).collect();
                let deleted: Vec<Json> = self.deleted.iter().filter(|(_, v)| **v > since).map(|(id, _)| Json::from(id.as_str())).collect();
                (200, Json::obj([("version", Json::from(self.version)), ("issues", Json::Arr(issues)), ("deleted", Json::Arr(deleted))]))
            }
            "PUT" | "PATCH" if !id.is_empty() => {
                let old = self.issues.get(&id).cloned();
                if r.method == "PATCH" && old.is_none() {
                    return error(404, "this issue was deleted on the server");
                }
                let mut issue = old.unwrap_or(Issue { title: String::new(), status: "open".into(), priority: 2, version: 0 });
                if let Some(t) = r.body.get("title").as_str() {
                    issue.title = t.to_string();
                }
                if let Some(s) = r.body.get("status").as_str() {
                    issue.status = s.to_string();
                }
                if let Some(p) = r.body.get("priority").as_i64() {
                    issue.priority = p;
                }
                if issue.title.trim().is_empty() {
                    return error(422, "a title is needed");
                }
                if issue.title.contains('!') {
                    return error(422, "titles may not shout (no '!')");
                }
                issue.version = self.bump();
                self.deleted.remove(&id);
                self.issues.insert(id.clone(), issue.clone());
                (200, issue.json(&id))
            }
            "DELETE" if !id.is_empty() => {
                if self.issues.remove(&id).is_some() {
                    let v = self.bump();
                    self.deleted.insert(id, v);
                }
                (200, Json::obj::<&str>([]))
            }
            _ => error(400, "unknown request"),
        }
    }

    /// The teammate: renames, closes or opens an issue, or files a new one.
    fn teammate(&mut self, rng: &mut rf_util::Rng) {
        let ids: Vec<String> = self.issues.keys().cloned().collect();
        if ids.is_empty() || rng.one_in(4) {
            let n = self.version + 1;
            let id = format!("t{n}");
            let title = ["Crash when saving", "Slow start on Windows", "Typo in the menu", "Dark mode colors", "Export to CSV"][rng.below(5)];
            let v = self.bump();
            self.issues.insert(id, Issue { title: title.into(), status: "open".into(), priority: 1 + rng.below(3) as i64, version: v });
            return;
        }
        let id = rng.pick(&ids).clone();
        let v = self.bump();
        let issue = self.issues.get_mut(&id).expect("an id of the list");
        if rng.one_in(2) {
            issue.status = if issue.status == "open" { "done".into() } else { "open".into() };
        } else {
            issue.priority = 1 + rng.below(3) as i64;
        }
        issue.version = v;
    }
}

/// The server: a thread, and the two ends of its channels.
pub struct FakeServer {
    requests: Sender<Request>,
    answers: Receiver<Response>,
    offline: Arc<AtomicBool>,
    data: Arc<Mutex<Data>>,
}

impl FakeServer {
    /// Start the server. `wake` is called when an answer is ready (to wake
    /// the UI loop).
    pub fn start(config: ServerConfig, wake: impl Fn() + Send + 'static) -> FakeServer {
        let (requests, inbox) = channel::<Request>();
        let (outbox, answers) = channel();
        let offline = Arc::new(AtomicBool::new(false));
        let data = Arc::new(Mutex::new(Data::default()));
        let (off, d) = (offline.clone(), data.clone());
        std::thread::Builder::new()
            .name("fake-server".into())
            .spawn(move || {
                let mut rng = rf_util::Rng::new(config.seed);
                let mut next_teammate = config.teammate.map(|t| Instant::now() + t);
                loop {
                    let wait = next_teammate.map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
                    match inbox.recv_timeout(wait) {
                        Ok(r) => {
                            let (lo, hi) = config.latency;
                            let span = hi.saturating_sub(lo).as_millis() as usize;
                            std::thread::sleep(lo + Duration::from_millis(if span > 0 { rng.below(span + 1) as u64 } else { 0 }));
                            let (status, body) = if off.load(Ordering::Relaxed) {
                                (0, Json::obj([("error", Json::from("the network is unreachable"))]))
                            } else {
                                d.lock().unwrap().handle(&r)
                            };
                            if outbox.send(Response { id: r.id, status, body }).is_err() {
                                return;
                            }
                            wake();
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if !off.load(Ordering::Relaxed) {
                                d.lock().unwrap().teammate(&mut rng);
                            }
                            next_teammate = config.teammate.map(|t| Instant::now() + t);
                        }
                        Err(_) => return,
                    }
                }
            })
            .expect("a thread for the fake server");
        FakeServer { requests, answers, offline, data }
    }

    /// Send a request; the answer comes from [`FakeServer::poll`].
    pub fn send(&self, r: Request) {
        let _ = self.requests.send(r);
    }

    /// The answers that arrived.
    pub fn poll(&self) -> Vec<Response> {
        self.answers.try_iter().collect()
    }

    /// Cut the network (or bring it back). Requests then fail.
    pub fn set_offline(&self, off: bool) {
        self.offline.store(off, Ordering::Relaxed);
    }

    pub fn offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    /// What the server has (for tests): id -> (title, status, priority).
    pub fn snapshot(&self) -> BTreeMap<String, (String, String, i64)> {
        self.data.lock().unwrap().issues.iter().map(|(k, i)| (k.clone(), (i.title.clone(), i.status.clone(), i.priority))).collect()
    }

    /// A change by the teammate, now (for tests).
    pub fn teammate_edit(&self, id: &str, title: &str) {
        let mut d = self.data.lock().unwrap();
        let v = d.bump();
        let issue = d.issues.entry(id.to_string()).or_insert(Issue { title: String::new(), status: "open".into(), priority: 2, version: 0 });
        issue.title = title.to_string();
        issue.version = v;
    }
}
