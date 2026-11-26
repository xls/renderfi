//! A fake language server for the tests: it answers from a script and
//! writes every message it gets to a log, one JSON value per line.
//!
//!   rf-lsp-fake-server SCRIPT LOG
//!
//! A script line is `method => action ;; action ...`. When a message with
//! that method comes, the actions run in order. A method with several
//! lines uses the next line each time (the last one repeats). Actions:
//!
//! - `result JSON`: answer the request; `$uri` becomes the document's URI.
//! - `error CODE TEXT`: answer with an error.
//! - `notify METHOD JSON`: send a notification.
//! - `request METHOD JSON`: send a request (its answer goes to the log).
//! - `delay MS`: wait before the next actions (other messages are read
//!   meanwhile, so `$/cancelRequest` can cancel the answer).
//! - `crash-once`: end with exit code 3, but only the first time (a file
//!   next to the log remembers it).
//! - `exit`: end with exit code 0.
//!
//! Requests without a line get `null` (`initialize` gets a set of
//! capabilities); `exit` ends the server.

use rf_lsp::framing::{read_message, write_message};
use rf_util::Json;
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Write};
use std::sync::{Arc, Mutex};

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, msg: &Json) {
    let mut o = out.lock().unwrap();
    let _ = write_message(&mut *o, &msg.to_string());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let script = std::fs::read_to_string(&args[1]).expect("a script file");
    let log_path = args[2].clone();
    let mut rules: HashMap<String, Vec<String>> = HashMap::new();
    for line in script.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((m, a)) = line.split_once("=>") {
            rules.entry(m.trim().to_string()).or_default().push(a.trim().to_string());
        }
    }
    let mut calls: HashMap<String, usize> = HashMap::new();
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let cancelled: Arc<Mutex<HashSet<String>>> = Arc::default();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).expect("the log file");
    let mut input = BufReader::new(std::io::stdin());
    while let Ok(Some(body)) = read_message(&mut input) {
        let text = String::from_utf8_lossy(&body).into_owned();
        let _ = writeln!(log, "{text}");
        let _ = log.flush();
        let Ok(msg) = Json::parse(&text) else { continue };
        let method = msg.get("method").as_str().unwrap_or("").to_string();
        if method == "exit" {
            std::process::exit(0);
        }
        if method == "$/cancelRequest" {
            cancelled.lock().unwrap().insert(msg.get("params").get("id").to_string());
            continue;
        }
        if method.is_empty() {
            continue; // an answer to one of our requests (it is in the log)
        }
        let n = calls.entry(method.clone()).or_default();
        let rule = rules.get(&method).map(|r| r[(*n).min(r.len() - 1)].clone());
        *n += 1;
        let id = msg.get("id").clone();
        let uri = msg.get("params").get("textDocument").get("uri").as_str().unwrap_or("").to_string();
        let actions: Vec<String> = match rule {
            Some(r) => r.split(";;").map(|a| a.trim().to_string()).collect(),
            None if method == "initialize" => vec![format!("result {DEFAULT_CAPS}")],
            None => vec!["result null".into()],
        };
        let job = Job { out: out.clone(), cancelled: cancelled.clone(), id, uri, log_path: log_path.clone() };
        job.run(actions);
    }
}

const DEFAULT_CAPS: &str = r#"{"capabilities":{"textDocumentSync":2,"completionProvider":{"triggerCharacters":["."]},"hoverProvider":true}}"#;

struct Job {
    out: Out,
    cancelled: Arc<Mutex<HashSet<String>>>,
    id: Json,
    uri: String,
    log_path: String,
}

impl Job {
    fn run(self, actions: Vec<String>) {
        for (k, a) in actions.iter().enumerate() {
            let (verb, rest) = a.split_once(' ').unwrap_or((a.as_str(), ""));
            let json = |s: &str| Json::parse(&s.replace("$uri", &self.uri)).unwrap_or_else(|e| panic!("script JSON {s}: {e}"));
            match verb {
                "delay" => {
                    let ms: u64 = rest.trim().parse().unwrap_or(0);
                    let tail = actions[k + 1..].to_vec();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        self.run(tail);
                    });
                    return;
                }
                "result" => {
                    if self.cancelled.lock().unwrap().contains(&self.id.to_string()) {
                        let err = Json::obj([("code", Json::Int(-32800)), ("message", Json::from("cancelled"))]);
                        send(&self.out, &Json::obj([("jsonrpc", Json::from("2.0")), ("id", self.id.clone()), ("error", err)]));
                    } else {
                        send(&self.out, &Json::obj([("jsonrpc", Json::from("2.0")), ("id", self.id.clone()), ("result", json(rest))]));
                    }
                }
                "error" => {
                    let (code, text) = rest.split_once(' ').unwrap_or((rest, ""));
                    let err = Json::obj([("code", Json::Int(code.parse().unwrap_or(-32603))), ("message", Json::from(text))]);
                    send(&self.out, &Json::obj([("jsonrpc", Json::from("2.0")), ("id", self.id.clone()), ("error", err)]));
                }
                "notify" | "request" => {
                    let (m, p) = rest.split_once(' ').unwrap_or((rest, "null"));
                    let mut msg = Json::obj([("jsonrpc", Json::from("2.0")), ("method", Json::from(m)), ("params", json(p))]);
                    if verb == "request" {
                        msg.set("id", "from-server");
                    }
                    send(&self.out, &msg);
                }
                "crash-once" => {
                    let marker = format!("{}.crashed", self.log_path);
                    if std::fs::metadata(&marker).is_err() {
                        let _ = std::fs::write(&marker, "");
                        std::process::exit(3);
                    }
                }
                "exit" => std::process::exit(0),
                other => panic!("unknown script action {other}"),
            }
        }
    }
}
