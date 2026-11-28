//! SQLite as a backend, through the system's libsqlite3 opened at run time
//! (no crates, no build step). A system without it gets
//! `StoreError::Unsupported` from [`SqliteBackend::available`] and from
//! loading, and the app can fall back to [`super::LogBackend`].
//!
//! One table holds the current state: a row per record, the record's
//! fields in the same bytes as the log (`codec.rs`). Writes of one batch go
//! in one SQLite transaction, committed when the saving thread syncs (so a
//! burst of commits is one SQLite commit). The database runs in WAL mode
//! with `synchronous=FULL`: a commit is durable when it returns.

use super::{Backend, SaveOp};
use crate::codec::{Reader, put_key, put_value, put_varint};
use crate::model::Record;
use crate::store::Writer;
use crate::StoreError;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::Arc;

rf_syslib::syslib! {
    /// The few SQLite functions we use.
    struct Lib {
        dynamic: ["libsqlite3.so.0", "libsqlite3.so", "libsqlite3.dylib", "/usr/lib/libsqlite3.dylib", "sqlite3.dll", "winsqlite3.dll"],
        linked_if: feature = "sqlite-linked",
        link: "sqlite3",
        fn sqlite3_open_v2(filename: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
        fn sqlite3_close_v2(db: *mut c_void) -> c_int;
        fn sqlite3_exec(db: *mut c_void, sql: *const c_char, cb: *mut c_void, arg: *mut c_void, err: *mut *mut c_char) -> c_int;
        fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, n: c_int, stmt: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
        fn sqlite3_bind_blob(stmt: *mut c_void, i: c_int, data: *const c_void, n: c_int, free: isize) -> c_int;
        fn sqlite3_bind_text(stmt: *mut c_void, i: c_int, data: *const c_char, n: c_int, free: isize) -> c_int;
        fn sqlite3_step(stmt: *mut c_void) -> c_int;
        fn sqlite3_reset(stmt: *mut c_void) -> c_int;
        fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
        fn sqlite3_column_blob(stmt: *mut c_void, i: c_int) -> *const c_void;
        fn sqlite3_column_text(stmt: *mut c_void, i: c_int) -> *const u8;
        fn sqlite3_column_bytes(stmt: *mut c_void, i: c_int) -> c_int;
        fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
        fn sqlite3_free(p: *mut c_void);
    }
}

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const OPEN_READWRITE: c_int = 2;
const OPEN_CREATE: c_int = 4;
const OPEN_FULLMUTEX: c_int = 0x10000;
/// SQLITE_TRANSIENT: SQLite copies the bytes.
const TRANSIENT: isize = -1;

/// A store saved in an SQLite database file.
pub struct SqliteBackend {
    path: PathBuf,
    db: *mut c_void,
    put: *mut c_void,
    del: *mut c_void,
    in_tx: bool,
}

// SAFETY: the connection is opened with SQLITE_OPEN_FULLMUTEX and used by
// one thread at a time (the saving thread, after `load`).
unsafe impl Send for SqliteBackend {}

fn lib() -> Result<&'static Lib, StoreError> {
    Lib::get().map_err(|e| StoreError::Unsupported(format!("SQLite is not on this system: {e}")))
}

impl SqliteBackend {
    /// A backend for the database file `path` (made if missing).
    pub fn new(path: impl Into<PathBuf>) -> SqliteBackend {
        SqliteBackend { path: path.into(), db: std::ptr::null_mut(), put: std::ptr::null_mut(), del: std::ptr::null_mut(), in_tx: false }
    }

    /// True if the system has libsqlite3.
    pub fn available() -> bool {
        lib().is_ok()
    }

    fn error(&self, what: &str) -> StoreError {
        let msg = match lib() {
            Ok(l) if !self.db.is_null() => unsafe { CStr::from_ptr((l.sqlite3_errmsg)(self.db)) }.to_string_lossy().into_owned(),
            _ => "no database".into(),
        };
        StoreError::Io(format!("sqlite {what} {}: {msg}", self.path.display()))
    }

    fn exec(&self, sql: &str) -> Result<(), StoreError> {
        let l = lib()?;
        let c = CString::new(sql).expect("no NUL in SQL");
        let mut err: *mut c_char = std::ptr::null_mut();
        let rc = unsafe { (l.sqlite3_exec)(self.db, c.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), &mut err) };
        if !err.is_null() {
            unsafe { (l.sqlite3_free)(err as *mut c_void) };
        }
        if rc != SQLITE_OK { Err(self.error(sql)) } else { Ok(()) }
    }

    fn prepare(&self, sql: &str) -> Result<*mut c_void, StoreError> {
        let l = lib()?;
        let c = CString::new(sql).expect("no NUL in SQL");
        let mut stmt = std::ptr::null_mut();
        let rc = unsafe { (l.sqlite3_prepare_v2)(self.db, c.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
        if rc != SQLITE_OK { Err(self.error(sql)) } else { Ok(stmt) }
    }

    fn open(&mut self) -> Result<(), StoreError> {
        let l = lib()?;
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Io(format!("create {}: {e}", dir.display())))?;
        }
        let name = CString::new(self.path.to_string_lossy().as_bytes()).map_err(|_| StoreError::Invalid("a NUL in the database path".into()))?;
        let rc = unsafe { (l.sqlite3_open_v2)(name.as_ptr(), &mut self.db, OPEN_READWRITE | OPEN_CREATE | OPEN_FULLMUTEX, std::ptr::null()) };
        if rc != SQLITE_OK {
            return Err(self.error("open"));
        }
        self.exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS rf_store (collection TEXT NOT NULL, key BLOB NOT NULL, fields BLOB NOT NULL, PRIMARY KEY (collection, key)) WITHOUT ROWID;")?;
        self.put = self.prepare("INSERT OR REPLACE INTO rf_store (collection, key, fields) VALUES (?1, ?2, ?3)")?;
        self.del = self.prepare("DELETE FROM rf_store WHERE collection = ?1 AND key = ?2")?;
        Ok(())
    }

    fn begin(&mut self) -> Result<(), StoreError> {
        if !self.in_tx {
            self.exec("BEGIN")?;
            self.in_tx = true;
        }
        Ok(())
    }

    fn write(&mut self, op: &SaveOp) -> Result<(), StoreError> {
        let l = lib()?;
        let mut key = Vec::new();
        let (stmt, collection) = match op {
            SaveOp::Put { collection, names, record } => {
                put_key(&mut key, record.key());
                let mut fields = Vec::new();
                put_varint(&mut fields, names.len() as u64);
                for (n, v) in names.iter().zip(record.values()) {
                    put_varint(&mut fields, n.len() as u64);
                    fields.extend_from_slice(n.as_bytes());
                    put_value(&mut fields, v);
                }
                unsafe { (l.sqlite3_bind_blob)(self.put, 3, fields.as_ptr() as *const c_void, fields.len() as c_int, TRANSIENT) };
                (self.put, collection)
            }
            SaveOp::Delete { collection, key: k } => {
                put_key(&mut key, k);
                (self.del, collection)
            }
        };
        let rc = unsafe {
            (l.sqlite3_bind_text)(stmt, 1, collection.as_ptr() as *const c_char, collection.len() as c_int, TRANSIENT);
            (l.sqlite3_bind_blob)(stmt, 2, key.as_ptr() as *const c_void, key.len() as c_int, TRANSIENT);
            let rc = (l.sqlite3_step)(stmt);
            (l.sqlite3_reset)(stmt);
            rc
        };
        if rc != SQLITE_DONE { Err(self.error("write")) } else { Ok(()) }
    }
}

impl Drop for SqliteBackend {
    fn drop(&mut self) {
        let Ok(l) = lib() else { return };
        if self.in_tx {
            let _ = self.exec("COMMIT");
        }
        unsafe {
            for s in [self.put, self.del] {
                if !s.is_null() {
                    (l.sqlite3_finalize)(s);
                }
            }
            if !self.db.is_null() {
                (l.sqlite3_close_v2)(self.db);
            }
        }
    }
}

fn blob<'a>(l: &Lib, stmt: *mut c_void, i: c_int) -> &'a [u8] {
    unsafe {
        let n = (l.sqlite3_column_bytes)(stmt, i) as usize;
        let p = (l.sqlite3_column_blob)(stmt, i) as *const u8;
        if p.is_null() || n == 0 { &[] } else { std::slice::from_raw_parts(p, n) }
    }
}

impl Backend for SqliteBackend {
    fn load(&mut self, out: &mut dyn FnMut(SaveOp), _later: &Writer) -> Result<(), StoreError> {
        let l = lib()?;
        self.open()?;
        let stmt = self.prepare("SELECT collection, key, fields FROM rf_store")?;
        let mut result = Ok(());
        let mut shapes: Vec<(Arc<str>, Arc<[Arc<str>]>)> = Vec::new();
        loop {
            let rc = unsafe { (l.sqlite3_step)(stmt) };
            if rc == SQLITE_DONE {
                break;
            }
            if rc != SQLITE_ROW {
                result = Err(self.error("read"));
                break;
            }
            let row = (|| -> Result<SaveOp, StoreError> {
                let c = unsafe {
                    let p = (l.sqlite3_column_text)(stmt, 0);
                    let n = (l.sqlite3_column_bytes)(stmt, 0) as usize;
                    std::str::from_utf8(if p.is_null() { &[] } else { std::slice::from_raw_parts(p, n) }).map_err(|_| StoreError::Corrupt("a collection name".into()))?
                };
                let key = Reader::new(blob(l, stmt, 1)).key()?;
                let mut r = Reader::new(blob(l, stmt, 2));
                let count = r.varint()? as usize;
                let mut names = Vec::with_capacity(count);
                let mut values = Vec::with_capacity(count);
                for _ in 0..count {
                    names.push(r.str()?.to_string());
                    values.push(r.value()?);
                }
                // share the names of records of the same shape
                let i = match shapes.iter().position(|(sc, sn)| &**sc == c && sn.len() == names.len() && sn.iter().zip(&names).all(|(a, b)| **a == **b)) {
                    Some(i) => i,
                    None => {
                        shapes.push((c.into(), names.iter().map(|n| Arc::from(n.as_str())).collect()));
                        shapes.len() - 1
                    }
                };
                let (collection, names) = shapes[i].clone();
                Ok(SaveOp::Put { collection, names, record: Arc::new(Record::new(key, values)) })
            })();
            match row {
                Ok(op) => out(op),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        unsafe { (l.sqlite3_finalize)(stmt) };
        result
    }

    fn save(&mut self, ops: &[SaveOp]) -> Result<(), StoreError> {
        self.begin()?;
        ops.iter().try_for_each(|op| self.write(op))
    }

    fn sync(&mut self) -> Result<(), StoreError> {
        if self.in_tx {
            self.in_tx = false;
            self.exec("COMMIT")?;
        }
        Ok(())
    }

    fn compact(&mut self, all: &[SaveOp]) -> Result<(), StoreError> {
        self.sync()?;
        self.exec("BEGIN; DELETE FROM rf_store;")?;
        self.in_tx = true;
        all.iter().try_for_each(|op| self.write(op))?;
        self.sync()
    }
}
