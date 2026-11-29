//! The web: the store is saved in the page's IndexedDB.
//!
//! The database holds frames (the bytes of `codec.rs`), one per committed
//! transaction, in an object store with growing keys; compaction replaces
//! them with the frames of a snapshot. A browser never lets a program
//! wait, so loading is not done when [`crate::Store::attach`] returns: the
//! page reads the frames and calls `rf_store_idb_loaded`, and the records
//! come as one transaction of origin `LOAD` at the next `Store::apply`.
//!
//! The page's side is in `web/renderfi.js` (the imports
//! `env.rf_store_idb_open`, `env.rf_store_idb_append` and
//! `env.rf_store_idb_replace`). A page without IndexedDB (a test host)
//! loads nothing and saves nothing.

use super::{Backend, SaveOp};
use crate::codec::{decode_ops, frame, read_frames};
use crate::store::{Origin, Transaction, Writer};
use crate::StoreError;
use std::cell::RefCell;
use std::collections::HashMap;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn rf_store_idb_open(id: u32, name: *const u8, len: usize);
    fn rf_store_idb_append(id: u32, data: *const u8, len: usize);
    fn rf_store_idb_replace(id: u32, data: *const u8, len: usize);
}

thread_local! {
    /// The stores that wait for their data, and the last id given.
    static WAITING: RefCell<(HashMap<u32, Writer>, u32)> = RefCell::new((HashMap::new(), 0));
}

/// A store saved in the IndexedDB database `name`.
pub struct IndexedDbBackend {
    name: String,
    id: u32,
    bytes: u64,
}

impl IndexedDbBackend {
    pub fn new(name: &str) -> IndexedDbBackend {
        IndexedDbBackend { name: name.to_string(), id: 0, bytes: 0 }
    }
}

impl Backend for IndexedDbBackend {
    fn load(&mut self, _out: &mut dyn FnMut(SaveOp), later: &Writer) -> Result<(), StoreError> {
        self.id = WAITING.with(|w| {
            let mut w = w.borrow_mut();
            w.1 = w.1.wrapping_add(1);
            let id = w.1;
            w.0.insert(id, later.clone());
            id
        });
        unsafe { rf_store_idb_open(self.id, self.name.as_ptr(), self.name.len()) };
        Ok(())
    }

    fn save(&mut self, ops: &[SaveOp]) -> Result<(), StoreError> {
        let f = frame(ops);
        self.bytes += f.len() as u64;
        unsafe { rf_store_idb_append(self.id, f.as_ptr(), f.len()) };
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        Ok(()) // IndexedDB commits each write by itself
    }

    fn compact(&mut self, all: &[SaveOp]) -> Result<(), StoreError> {
        let data: Vec<u8> = all.chunks(1024).flat_map(frame).collect();
        self.bytes = data.len() as u64;
        unsafe { rf_store_idb_replace(self.id, data.as_ptr(), data.len()) };
        Ok(())
    }

    fn wants_compaction(&self) -> bool {
        self.bytes > 8 << 20
    }
}

/// The page's answer to `rf_store_idb_open`: `ok` 1 and the frames, or 0
/// and the reason as text.
///
/// # Safety
/// `data` is `len` bytes from `rf_web_alloc(len)`; they are freed here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_store_idb_loaded(id: u32, ok: u32, data: *mut u8, len: usize) {
    let bytes = if data.is_null() { Vec::new() } else { unsafe { Vec::from_raw_parts(data, len, len.max(1)) } };
    let Some(writer) = WAITING.with(|w| w.borrow_mut().0.remove(&id)) else { return };
    if ok == 0 {
        rf_util::log_warn!("rf-store", "IndexedDB: {}", String::from_utf8_lossy(&bytes));
        return;
    }
    let mut tx = Transaction::with_origin(Origin::LOAD);
    read_frames(&bytes, &mut |p| {
        let _ = decode_ops(p, &mut |op| tx.ops.push(op.into_op()));
    });
    writer.submit(tx);
}
