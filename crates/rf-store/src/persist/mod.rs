//! Saving the store: the [`Backend`] trait, and the worker that runs a
//! backend on its own thread so the UI thread never waits for a disk.
//!
//! Backends:
//! - [`LogBackend`]: an append log and a snapshot in a folder (the default
//!   for native apps). Crash safe; see `log.rs`.
//! - `SqliteBackend` (feature `sqlite`): one table in an SQLite file,
//!   through the system's libsqlite3, opened at run time.
//! - `IndexedDbBackend` (the web): the page's IndexedDB.
//!
//! Writes are saved in commit order. The worker saves every batch it gets
//! and makes them durable (fsync) whenever its queue is empty, so a burst
//! of commits costs one fsync (group commit). [`crate::Store::flush`]
//! waits for that.

mod log;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(target_arch = "wasm32")]
mod web;

pub use log::LogBackend;
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteBackend;
#[cfg(target_arch = "wasm32")]
pub use web::IndexedDbBackend;

use crate::model::{Key, Record};
use crate::store::{Op, Writer};
use crate::StoreError;
use std::sync::Arc;

/// The field names of a collection, shared by all its saved records.
pub type Names = Arc<[Arc<str>]>;

/// A collection and its field names: the shape of saved records.
pub(crate) type Shape = (Arc<str>, Names);

/// One saved write: a whole record (with the field names of its schema)
/// or a removed key.
#[derive(Clone, Debug)]
pub enum SaveOp {
    Put { collection: Arc<str>, names: Names, record: Arc<Record> },
    Delete { collection: Arc<str>, key: Key },
}

impl SaveOp {
    /// The write as a store op (for loading).
    pub(crate) fn into_op(self) -> Op {
        match self {
            SaveOp::Put { collection, names, record } => {
                let fields = names.iter().cloned().zip(record.values().iter().cloned()).collect();
                Op::Put { collection, key: record.key().clone(), fields }
            }
            SaveOp::Delete { collection, key } => Op::Delete { collection, key },
        }
    }
}

/// Where a store is saved. All calls but `load` come from the worker
/// thread, in order.
pub trait Backend: Send + 'static {
    /// Give every saved write to `out`, oldest first. A backend that can
    /// only read later (IndexedDB) keeps `later` and submits the records
    /// with it as one transaction of origin [`crate::Origin::LOAD`].
    fn load(&mut self, out: &mut dyn FnMut(SaveOp), later: &Writer) -> Result<(), StoreError>;
    /// Save the writes of one committed transaction, as a whole.
    fn save(&mut self, ops: &[SaveOp]) -> Result<(), StoreError>;
    /// Make everything saved so far durable (fsync).
    fn sync(&mut self) -> Result<(), StoreError>;
    /// Replace everything saved with these records (all of the store).
    fn compact(&mut self, all: &[SaveOp]) -> Result<(), StoreError>;
    /// True when the backend would like a [`Backend::compact`] (its log is
    /// much bigger than the data).
    fn wants_compaction(&self) -> bool {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use thread::Persistence;
#[cfg(target_arch = "wasm32")]
pub(crate) use inline::Persistence;

/// Native: the backend runs on its own thread.
#[cfg(not(target_arch = "wasm32"))]
mod thread {
    use super::{Backend, SaveOp};
    use crate::StoreError;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};

    enum Msg {
        Save(Vec<SaveOp>),
        Compact(Vec<SaveOp>),
        Flush(Sender<Result<(), StoreError>>),
    }

    #[derive(Default)]
    struct State {
        error: Mutex<Option<StoreError>>,
        compact: AtomicBool,
    }

    pub(crate) struct Persistence {
        tx: Option<Sender<Msg>>,
        thread: Option<std::thread::JoinHandle<()>>,
        state: Arc<State>,
    }

    fn run(mut b: Box<dyn Backend>, rx: Receiver<Msg>, state: Arc<State>) {
        let fail = |r: Result<(), StoreError>| {
            if let Err(e) = r {
                *state.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
        };
        while let Ok(first) = rx.recv() {
            let mut next = Some(first);
            let mut dirty = false;
            while let Some(msg) = next.take().or_else(|| rx.try_recv().ok()) {
                match msg {
                    Msg::Save(ops) => {
                        fail(b.save(&ops));
                        dirty = true;
                    }
                    Msg::Compact(all) => {
                        fail(b.compact(&all));
                        dirty = false;
                    }
                    Msg::Flush(done) => {
                        let r = b.sync();
                        dirty = false;
                        let _ = done.send(r);
                    }
                }
            }
            if dirty {
                fail(b.sync());
            }
            state.compact.store(b.wants_compaction(), Ordering::Relaxed);
        }
        fail(b.sync());
    }

    impl Persistence {
        pub(crate) fn start(backend: Box<dyn Backend>) -> Persistence {
            let (tx, rx) = channel();
            let state = Arc::new(State::default());
            let s = state.clone();
            let thread = std::thread::Builder::new().name("rf-store-save".into()).spawn(move || run(backend, rx, s)).expect("a thread for saving");
            Persistence { tx: Some(tx), thread: Some(thread), state }
        }

        pub(crate) fn save(&mut self, ops: Vec<SaveOp>) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(Msg::Save(ops));
            }
        }

        pub(crate) fn compact(&mut self, all: Vec<SaveOp>) {
            self.state.compact.store(false, Ordering::Relaxed);
            if let Some(tx) = &self.tx {
                let _ = tx.send(Msg::Compact(all));
            }
        }

        pub(crate) fn wants_compaction(&self) -> bool {
            self.state.compact.load(Ordering::Relaxed)
        }

        pub(crate) fn flush(&mut self) -> Result<(), StoreError> {
            let (done, wait) = channel();
            if let Some(tx) = &self.tx {
                let _ = tx.send(Msg::Flush(done));
            }
            let r = wait.recv().unwrap_or_else(|_| Err(StoreError::Io("the saving thread stopped".into())));
            match self.error() {
                Some(e) => Err(e),
                None => r,
            }
        }

        pub(crate) fn error(&self) -> Option<StoreError> {
            self.state.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }

        pub(crate) fn stop(mut self) -> Result<(), StoreError> {
            self.tx = None;
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            match self.error() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    impl Drop for Persistence {
        fn drop(&mut self) {
            self.tx = None;
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

/// The web: no threads; the backend's calls return at once anyway
/// (IndexedDB works in the background).
#[cfg(target_arch = "wasm32")]
mod inline {
    use super::{Backend, SaveOp};
    use crate::StoreError;

    pub(crate) struct Persistence {
        backend: Box<dyn Backend>,
        error: Option<StoreError>,
    }

    impl Persistence {
        pub(crate) fn start(backend: Box<dyn Backend>) -> Persistence {
            Persistence { backend, error: None }
        }
        fn keep(&mut self, r: Result<(), StoreError>) {
            if let Err(e) = r {
                self.error = Some(e);
            }
        }
        pub(crate) fn save(&mut self, ops: Vec<SaveOp>) {
            let r = self.backend.save(&ops);
            self.keep(r);
        }
        pub(crate) fn compact(&mut self, all: Vec<SaveOp>) {
            let r = self.backend.compact(&all);
            self.keep(r);
        }
        pub(crate) fn wants_compaction(&self) -> bool {
            self.backend.wants_compaction()
        }
        pub(crate) fn flush(&mut self) -> Result<(), StoreError> {
            let r = self.backend.sync();
            self.keep(r);
            self.error.clone().map_or(Ok(()), Err)
        }
        pub(crate) fn error(&self) -> Option<StoreError> {
            self.error.clone()
        }
        pub(crate) fn stop(mut self) -> Result<(), StoreError> {
            self.flush()
        }
    }
}
