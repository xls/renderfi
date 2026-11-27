//! A small log hook: the app and the library write log lines, and tools
//! (the inspector's console) listen.
//!
//! ```
//! rf_util::log_info!("notes", "loaded {} notes", 12);
//! rf_util::log_warn!("notes", "no file at {}", "a.txt");
//! ```
//!
//! While no tool listens a log line costs one atomic load: the text is
//! not even made. A listener gets each line on the thread that wrote it
//! ([`listen`]). Lines are not printed: this is not a logger, only the
//! place where tools can see what the app says.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// How serious a log line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    /// `error`, `warn`, `info` or `debug`.
    pub fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
        }
    }

    /// The level of a name ([`Level::name`]; also `warning`).
    pub fn parse(name: &str) -> Option<Level> {
        Some(match name {
            "error" => Level::Error,
            "warn" | "warning" => Level::Warn,
            "info" => Level::Info,
            "debug" => Level::Debug,
            _ => return None,
        })
    }
}

/// One log line, as a listener gets it.
pub struct Record<'a> {
    pub level: Level,
    /// Who wrote it: the app's name for a module, `ui` for warnings of the
    /// UI, `css`, `markup`...
    pub source: &'a str,
    pub text: fmt::Arguments<'a>,
}

type Listener = Arc<dyn Fn(&Record) + Send + Sync>;

static ON: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
static LISTENERS: Mutex<Vec<(u64, Listener)>> = Mutex::new(Vec::new());

/// True while some tool listens. The macros look at this first.
#[inline]
pub fn listening() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Give a line to the listeners. Use the macros ([`log_info!`] ...): they
/// do not make the text while nobody listens.
///
/// [`log_info!`]: crate::log_info
pub fn write(level: Level, source: &str, text: fmt::Arguments) {
    // (a copy of the list: a listener may log or stop listening itself)
    let listeners: Vec<Listener> = LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(_, l)| l.clone()).collect();
    let record = Record { level, source, text };
    for l in listeners {
        l(&record);
    }
}

/// Listen to every log line from now on. Returns an id for [`unlisten`].
pub fn listen(listener: impl Fn(&Record) + Send + Sync + 'static) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut list = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
    list.push((id, Arc::new(listener)));
    ON.store(true, Ordering::Relaxed);
    id
}

/// Stop a listener. The last one gone, log lines cost one load again.
pub fn unlisten(id: u64) {
    let mut list = LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(i, _)| *i != id);
    ON.store(!list.is_empty(), Ordering::Relaxed);
}

/// A log line of some level: `log!(Level::Info, "source", "text {}", x)`.
#[macro_export]
macro_rules! log {
    ($level:expr, $source:expr, $($arg:tt)+) => {
        if $crate::log::listening() {
            $crate::log::write($level, $source, format_args!($($arg)+));
        }
    };
}

/// An error log line: `log_error!("source", "text {}", x)`.
#[macro_export]
macro_rules! log_error {
    ($source:expr, $($arg:tt)+) => { $crate::log!($crate::log::Level::Error, $source, $($arg)+) };
}

/// A warning log line: `log_warn!("source", "text {}", x)`.
#[macro_export]
macro_rules! log_warn {
    ($source:expr, $($arg:tt)+) => { $crate::log!($crate::log::Level::Warn, $source, $($arg)+) };
}

/// An info log line: `log_info!("source", "text {}", x)`.
#[macro_export]
macro_rules! log_info {
    ($source:expr, $($arg:tt)+) => { $crate::log!($crate::log::Level::Info, $source, $($arg)+) };
}

/// A debug log line: `log_debug!("source", "text {}", x)`.
#[macro_export]
macro_rules! log_debug {
    ($source:expr, $($arg:tt)+) => { $crate::log!($crate::log::Level::Debug, $source, $($arg)+) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as M;

    #[test]
    fn lines_reach_listeners_only_while_they_listen() {
        // (tests run on threads at once: only lines of this source count)
        let seen = Arc::new(M::new(Vec::<String>::new()));
        let made = Arc::new(AtomicU64::new(0));
        let counter = made.clone();
        let expensive = || {
            counter.fetch_add(1, Ordering::Relaxed);
            "x"
        };
        let sink = seen.clone();
        let id = listen(move |r| {
            if r.source == "log-test" {
                sink.lock().unwrap().push(format!("{} {}", r.level.name(), r.text));
            }
        });
        crate::log_warn!("log-test", "a {}", 1);
        crate::log_info!("log-test", "b {}", expensive());
        unlisten(id);
        crate::log_error!("log-test", "c {}", 2);
        assert_eq!(*seen.lock().unwrap(), ["warn a 1", "info b x"]);
        assert_eq!(Level::parse("warning"), Some(Level::Warn));
        assert!(Level::Error < Level::Debug);
    }
}
