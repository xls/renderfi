//! The `Log` domain: the app's log lines (`rf_util::log`), the warnings
//! of its UI (CSS, markup, images) and the changes that failed, kept for
//! the inspector's console and remote clients.
//!
//! Nothing is kept until a tool asks: [`capture`] starts listening (the
//! socket server does it when it starts, the inspector when it opens).
//! Then the newest lines are kept, at most [`MAX_ENTRIES`].

use crate::agent::{Agent, Error, Outcome, Params};
use renderfi::Ui;
use rf_util::Json;
use rf_util::log::Level;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use renderfi::time::Instant;

/// The most lines kept: older ones go.
pub const MAX_ENTRIES: usize = 2000;

/// One log line.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Grows by one with each line (the first is 1).
    pub seq: u64,
    pub level: Level,
    pub source: String,
    pub text: String,
    /// Where in a file the line is about, when its text says so
    /// (`theme.css:12:5: ...`).
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
    /// Seconds since the capture started.
    pub time: f64,
}

struct Kept {
    entries: VecDeque<Entry>,
    started: Option<Instant>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { entries: VecDeque::new(), started: None });
static SEQ: AtomicU64 = AtomicU64::new(0);
static START: Once = Once::new();

/// Start keeping log lines (once; later calls do nothing). Until then a
/// log line costs the app one atomic load.
pub fn capture() {
    START.call_once(|| {
        KEPT.lock().unwrap_or_else(|e| e.into_inner()).started = Some(Instant::now());
        rf_util::log::listen(|r| {
            let text = r.text.to_string();
            let (file, line, column) = position(&text);
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let time = kept.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
            let seq = SEQ.fetch_add(1, Ordering::AcqRel) + 1;
            if kept.entries.len() >= MAX_ENTRIES {
                kept.entries.pop_front();
            }
            kept.entries.push_back(Entry { seq, level: r.level, source: r.source.to_string(), text, file, line, column, time });
        });
    });
}

/// The number of the newest line (0: none yet). It grows with each line:
/// tools compare it with the one they saw.
pub fn version() -> u64 {
    SEQ.load(Ordering::Acquire)
}

/// The kept lines after `since` (a `seq`), at `level` or more serious,
/// whose text or source has `text` in it (no case).
pub fn entries(since: u64, level: Level, text: &str) -> Vec<Entry> {
    let needle = text.to_lowercase();
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.entries
        .iter()
        .filter(|e| e.seq > since && e.level <= level)
        .filter(|e| needle.is_empty() || e.text.to_lowercase().contains(&needle) || e.source.to_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// Forget the kept lines (the numbers go on).
pub fn clear() {
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).entries.clear();
}

/// The file, line and column a message names at its start: `a.css:12:5:
/// ...`, `a.rfml:3: ...`, or after a word: `template: 3:4: ...`.
pub fn position(text: &str) -> (Option<String>, u32, u32) {
    for word in text.split_whitespace().take(3) {
        let word = word.trim_end_matches([':', ',']);
        let parts: Vec<&str> = word.split(':').collect();
        let number = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
        match parts[..] {
            [file, line, col, ..] if !file.is_empty() && number(file).is_none() && number(line).is_some() => return (Some(file.to_string()), number(line).unwrap_or(0), number(col).unwrap_or(0)),
            [file, line] if !file.is_empty() && number(file).is_none() && number(line).is_some() => return (Some(file.to_string()), number(line).unwrap_or(0), 0),
            [line, col] if number(line).is_some() && number(col).is_some() => return (None, number(line).unwrap_or(0), number(col).unwrap_or(0)),
            _ => {}
        }
    }
    (None, 0, 0)
}

pub(crate) fn entry_json(e: &Entry) -> Json {
    let mut j = Json::obj([("seq", e.seq.into()), ("level", e.level.name().into()), ("source", e.source.as_str().into()), ("text", e.text.as_str().into()), ("time", e.time.into())]);
    if let Some(f) = &e.file {
        j.set("file", f.as_str());
    }
    if e.line > 0 {
        j.set("line", e.line).set("column", e.column);
    }
    j
}

impl Agent {
    /// The `Log.*` methods.
    pub(crate) fn log_call(&mut self, _ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let p = Params(params);
        let done = match method {
            "Log.enable" | "Log.disable" => {
                capture();
                Ok(Json::obj([("next", version().into())]))
            }
            "Log.getEntries" => (|| {
                capture();
                let level = match p.opt_str("level") {
                    Some(l) => Level::parse(l).ok_or_else(|| Error::params(format!("level '{l}': use error, warn, info or debug")))?,
                    None => Level::Debug,
                };
                let mut list = entries(params.get("since").as_u64().unwrap_or(0), level, p.opt_str("text").unwrap_or(""));
                // (the newest ones when there are more than asked for)
                let limit = params.get("limit").as_u64().map_or(usize::MAX, |l| l as usize);
                if list.len() > limit {
                    list.drain(..list.len() - limit);
                }
                Ok(Json::obj([("entries", Json::arr(list.iter().map(entry_json))), ("next", version().into())]))
            })(),
            "Log.clear" => {
                clear();
                Ok(Json::obj([("next", version().into())]))
            }
            _ => return None,
        };
        Some(done.map(Outcome::Done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_in_messages() {
        assert_eq!(position("themes/dark.css:14:3: unknown property"), (Some("themes/dark.css".into()), 14, 3));
        assert_eq!(position("page.rfml:7: unclosed <box>"), (Some("page.rfml".into()), 7, 0));
        assert_eq!(position("template: 3:4: no such path"), (None, 3, 4));
        assert_eq!(position("CSS: unknown property 'colr'"), (None, 0, 0));
        assert_eq!(position("image 'a.png': not found"), (None, 0, 0));
    }
}
