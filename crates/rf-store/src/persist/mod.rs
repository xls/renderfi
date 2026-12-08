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

/// Native: the backend runs on its own thread. In a test that holds its
/// background work (`rf_util::background::Hold`), there is no thread: each
/// save waits in the hold and runs on the test's clock, on the test's
/// thread, so a test never reads a file before the save wrote it.
#[cfg(not(target_arch = "wasm32"))]
mod thread {
    use super::{Backend, SaveOp};
    use crate::StoreError;
    use std::collections::VecDeque;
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

    impl State {
        fn fail(&self, r: Result<(), StoreError>) {
            if let Err(e) = r {
                *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
        }
    }

    /// The backend and its queue while a test holds the work.
    struct Held {
        backend: Box<dyn Backend>,
        /// Saves and compactions not run yet, oldest first.
        queue: VecDeque<Msg>,
    }

    enum Worker {
        Thread { tx: Option<Sender<Msg>>, thread: Option<std::thread::JoinHandle<()>> },
        Held(Arc<Mutex<Held>>),
    }

    pub(crate) struct Persistence {
        worker: Worker,
        state: Arc<State>,
    }

    fn run(mut b: Box<dyn Backend>, rx: Receiver<Msg>, state: Arc<State>) {
        while let Ok(first) = rx.recv() {
            let mut next = Some(first);
            let mut dirty = false;
            while let Some(msg) = next.take().or_else(|| rx.try_recv().ok()) {
                apply(&mut *b, msg, &mut dirty, &state);
            }
            if dirty {
                state.fail(b.sync());
            }
            state.compact.store(b.wants_compaction(), Ordering::Relaxed);
        }
        state.fail(b.sync());
    }

    fn apply(b: &mut dyn Backend, msg: Msg, dirty: &mut bool, state: &State) {
        match msg {
            Msg::Save(ops) => {
                state.fail(b.save(&ops));
                *dirty = true;
            }
            Msg::Compact(all) => {
                state.fail(b.compact(&all));
                *dirty = false;
            }
            Msg::Flush(done) => {
                let r = b.sync();
                *dirty = false;
                let _ = done.send(r);
            }
        }
    }

    /// The held work: everything queued, then one sync (as the thread
    /// does when its queue is empty).
    fn drain(held: &Mutex<Held>, state: &State) {
        let mut h = held.lock().unwrap_or_else(|e| e.into_inner());
        let mut dirty = false;
        while let Some(msg) = h.queue.pop_front() {
            apply(&mut *h.backend, msg, &mut dirty, state);
        }
        if dirty {
            state.fail(h.backend.sync());
        }
        state.compact.store(h.backend.wants_compaction(), Ordering::Relaxed);
    }

    impl Persistence {
        pub(crate) fn start(backend: Box<dyn Backend>) -> Persistence {
            let state = Arc::new(State::default());
            if rf_util::background::is_held() {
                let held = Arc::new(Mutex::new(Held { backend, queue: VecDeque::new() }));
                return Persistence { worker: Worker::Held(held), state };
            }
            let (tx, rx) = channel();
            let s = state.clone();
            let thread = std::thread::Builder::new().name("rf-store-save".into()).spawn(move || run(backend, rx, s)).expect("a thread for saving");
            Persistence { worker: Worker::Thread { tx: Some(tx), thread: Some(thread) }, state }
        }

        fn send(&mut self, msg: Msg) {
            match &self.worker {
                Worker::Thread { tx: Some(tx), .. } => {
                    let _ = tx.send(msg);
                }
                Worker::Thread { tx: None, .. } => {}
                Worker::Held(held) => {
                    held.lock().unwrap_or_else(|e| e.into_inner()).queue.push_back(msg);
                    let (held, state) = (held.clone(), self.state.clone());
                    let job = Box::new(move || drain(&held, &state));
                    // (the test let its hold go: the save runs now)
                    if let Err(job) = rf_util::background::offer(job) {
                        job();
                    }
                }
            }
        }

        pub(crate) fn save(&mut self, ops: Vec<SaveOp>) {
            self.send(Msg::Save(ops));
        }

        pub(crate) fn compact(&mut self, all: Vec<SaveOp>) {
            self.state.compact.store(false, Ordering::Relaxed);
            self.send(Msg::Compact(all));
        }

        pub(crate) fn wants_compaction(&self) -> bool {
            self.state.compact.load(Ordering::Relaxed)
        }

        pub(crate) fn flush(&mut self) -> Result<(), StoreError> {
            let r = match &self.worker {
                Worker::Thread { tx, .. } => {
                    let (done, wait) = channel();
                    if let Some(tx) = tx {
                        let _ = tx.send(Msg::Flush(done));
                    }
                    wait.recv().unwrap_or_else(|_| Err(StoreError::Io("the saving thread stopped".into())))
                }
                // what waits is saved now, in order; its jobs in the hold find nothing left
                Worker::Held(held) => {
                    drain(held, &self.state);
                    held.lock().unwrap_or_else(|e| e.into_inner()).backend.sync()
                }
            };
            match self.error() {
                Some(e) => Err(e),
                None => r,
            }
        }

        pub(crate) fn error(&self) -> Option<StoreError> {
            self.state.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }

        /// Ends the worker: what is queued is saved first.
        fn close(&mut self) {
            match &mut self.worker {
                Worker::Thread { tx, thread } => {
                    *tx = None;
                    if let Some(t) = thread.take() {
                        let _ = t.join();
                    }
                }
                Worker::Held(held) => {
                    drain(held, &self.state);
                    let r = held.lock().unwrap_or_else(|e| e.into_inner()).backend.sync();
                    self.state.fail(r);
                }
            }
        }

        pub(crate) fn stop(mut self) -> Result<(), StoreError> {
            self.close();
            match self.error() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    impl Drop for Persistence {
        fn drop(&mut self) {
            self.close();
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
