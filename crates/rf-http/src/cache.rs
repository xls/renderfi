//! The HTTP cache: what a browser's cache does for `GET` (RFC 9111, as a
//! private cache).
//!
//! What is kept:
//! - Answers to `GET` with the status 200, 203, 204, 301, 308, 404 or 410,
//!   unless the server forbids it (`Cache-Control: no-store`, `Vary: *`).
//!   Partial answers (206, requests with `Range`) are not kept.
//! - One answer for each set of values of the request headers that `Vary`
//!   names: the key is the URL and those values.
//!
//! When a kept answer is used:
//! - It is fresh for `max-age` seconds (`s-maxage` is for shared caches
//!   and is ignored), or until `Expires`. `Age` and `Date` count. With
//!   only a `Last-Modified` it is fresh for a tenth of the time since
//!   that date, as in Chrome. A fresh answer is given back with no
//!   network at all (`immutable` needs nothing more: a fresh answer is
//!   never checked).
//! - An answer that is not fresh any more, or that says `no-cache`, is
//!   checked with the server (`If-None-Match` with its `ETag`, weak ones
//!   too, and `If-Modified-Since` with its `Last-Modified`). A `304`
//!   answer brings new headers and the kept body is used. A stale answer
//!   is never used without that check (so `must-revalidate` always
//!   holds), unless the request asks for it ([`Mode::ForceCache`]).
//! - A request can turn this off or change it: [`Mode`] (the `cache`
//!   option of `fetch`), or its own `Cache-Control` header. A request with
//!   `Range` or a condition of its own (`If-None-Match`, ...) is not
//!   cached.
//!
//! There are two stores. Memory holds small answers and is always on (32
//! MiB at first). The disk store is off until the app says where it is
//! ([`enable_disk`], or [`Cache::set_disk`] with a folder). The disk
//! store can never fill the disk:
//! - It has a limit in bytes ([`default_disk_limit`]: a tenth of the free
//!   space, between 100 MiB and 1 GiB, and between 50 and 250 MiB on
//!   phones). Over it, the files that were not used for the longest time
//!   are deleted.
//! - A sweep on a thread of its own, when the store is set and then at
//!   most once an hour while the cache is in use, deletes every answer
//!   that was not used for 30 days ([`Cache::set_unused_days`]), every
//!   answer that is stale and cannot be checked with the server (no
//!   `ETag`, no `Last-Modified`), and what a write that never ended left.
//! - Each answer is one file, written under another name and then
//!   renamed, so a crash leaves no half file. There is no index file: the
//!   folder is read when the store is first used. The OS may empty the
//!   folder at any time (iOS and Android do, when the device is short of
//!   room): a file that is gone is a miss.
//!
//! [`shared`] is the cache of the process: [`crate::get`] (renderfi's
//! assets and pictures) and rf-net's clients use it, so a picture that
//! `fetch` loaded is there for an `<img>` too.
//!
//! Who may see what:
//! - A request made for untrusted content (one with a check, see
//!   [`crate::Check`]) only gets answers that such a request stored:
//!   every one of them passed the address check when it was loaded.
//! - Requests with credentials are kept apart by a [`Query::partition`]
//!   (rf-net: one per `Authorization` value and cookie jar). Their
//!   answers are kept in memory only, never on disk, and
//!   [`Cache::clear_account`] forgets those of one `Authorization` value
//!   (call it when the user signs out).

use crate::Headers;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

/// What a request wants from the cache: the `cache` option of `fetch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// The rules of HTTP: fresh answers come from the cache, others are
    /// checked with the server.
    #[default]
    Default,
    /// Neither read nor write the cache.
    NoStore,
    /// Always ask the server for the whole answer; store it.
    Reload,
    /// Always check with the server (a `304` uses the kept body).
    NoCache,
    /// Use a kept answer even when it is not fresh; ask the server only
    /// when there is none.
    ForceCache,
    /// Only the cache: a kept answer (fresh or not), or
    /// [`Plan::Missing`]. Nothing goes to the network.
    OnlyIfCached,
}

/// One `GET` request as the cache sees it.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    /// The absolute URL (a fragment does not count).
    pub url: &'a str,
    /// The request headers as they are sent.
    pub headers: &'a Headers,
    pub mode: Mode,
    /// The request is made for untrusted content (a check is set): it
    /// gets only answers that such requests stored.
    pub checked: bool,
    /// 0 for a request without credentials. Requests with credentials
    /// give a number that stands for them: answers of one partition are
    /// never given to another, and they are kept in memory only.
    pub partition: u64,
    /// [`account_of`] the request's `Authorization` value, or 0: what
    /// [`Cache::clear_account`] forgets.
    pub account: u64,
}

/// The number that stands for an `Authorization` value in
/// [`Query::account`] and [`Cache::clear_account`]. Never 0.
pub fn account_of(authorization: &str) -> u64 {
    fnv(authorization, 0xcbf2_9ce4_8422_2325) | 1
}

/// A kept answer.
#[derive(Clone, Debug)]
pub struct Entry {
    pub status: u16,
    pub status_text: String,
    /// The response headers (without `Set-Cookie`).
    pub headers: Headers,
    /// The body, decoded.
    pub body: Arc<Vec<u8>>,
    /// When the answer came (or was last checked), seconds since 1970.
    stored: u64,
    /// The age it had then, in seconds.
    age: u64,
    /// For how many seconds of age it is fresh.
    lifetime: u64,
    /// `Cache-Control: no-cache`: check with the server before every use.
    no_cache: bool,
    checked: bool,
    account: u64,
    /// The request headers that `Vary` names, with the values they had.
    vary: Vec<(String, String)>,
}

impl Entry {
    fn fresh(&self, now: u64, max_age: Option<u64>) -> bool {
        let age = self.age + now.saturating_sub(self.stored);
        !self.no_cache && age < self.lifetime && max_age.is_none_or(|m| age <= m)
    }

    fn can_validate(&self) -> bool {
        self.headers.contains("etag") || self.headers.contains("last-modified")
    }

    fn size(&self) -> usize {
        self.body.len() + self.headers.iter().map(|(n, v)| n.len() + v.len() + 4).sum::<usize>() + 256
    }
}

/// What is kept under a key: an answer, or, for a URL whose answers
/// `Vary`, which request headers tell them apart.
#[derive(Clone, Debug)]
enum Slot {
    Entry(Arc<Entry>),
    /// The header names (lower case), and a number that is part of the
    /// keys of the answers. A new number makes the old answers
    /// unreachable.
    Vary(Vec<String>, u64),
}

impl Slot {
    fn size(&self) -> usize {
        match self {
            Slot::Entry(e) => e.size(),
            Slot::Vary(names, _) => 64 + names.iter().map(String::len).sum::<usize>(),
        }
    }
}

/// What to do for a request.
#[derive(Clone, Debug)]
pub enum Plan {
    /// The cache has nothing to do with this request: send it, and do not
    /// call [`Cache::store`].
    Bypass,
    /// Use this answer; send nothing. It may be a redirect (301, 308) to
    /// follow.
    Hit(Arc<Entry>),
    /// Send the request, then call [`Cache::store`] with the answer. With
    /// an entry: add its conditions first ([`Cache::conditions`]); the
    /// server may answer `304`.
    Fetch(Option<Arc<Entry>>),
    /// [`Mode::OnlyIfCached`] and nothing is kept: the request fails (a
    /// browser gives a `504`).
    Missing,
}

/// Counts since the cache was made, for tests, logs and tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Answers given from the cache with no network.
    pub hits: u64,
    /// Answers given from the cache after the server said `304`.
    pub revalidated: u64,
    /// Requests the cache could not answer.
    pub misses: u64,
    /// Answers that were stored.
    pub stored: u64,
    /// Body bytes that did not come over the network again (hits and
    /// `304` answers).
    pub bytes_saved: u64,
    /// Files the disk store deleted: over the limit, not used for too
    /// long, or stale with no way to check them.
    pub evicted: u64,
    /// Bytes in memory now.
    pub memory_bytes: u64,
    /// Bytes on disk now (0 until the disk store was first used; see
    /// [`Cache::disk_size`]).
    pub disk_bytes: u64,
}

#[derive(Default)]
struct Memory {
    map: HashMap<String, (Slot, u64)>,
    bytes: usize,
    /// Counts up at every use: the slot with the lowest number goes first.
    tick: u64,
}

impl Memory {
    fn take(&mut self, key: &str) -> Option<Slot> {
        let (slot, _) = self.map.remove(key)?;
        self.bytes -= slot.size();
        Some(slot)
    }
}

struct Disk {
    dir: PathBuf,
    max: u64,
    /// Files not used for this many seconds are deleted by the sweep.
    unused: u64,
    /// File name -> (size, last use in seconds since 1970). `None` until
    /// the folder was read.
    index: Option<HashMap<String, (u64, u64)>>,
    total: u64,
    /// When the last sweep started (0: never).
    swept: u64,
    evicted: Arc<AtomicU64>,
}

/// An HTTP cache. Safe to share between threads. Its calls may read and
/// write files: call them on worker threads, not on the UI thread (rf-net
/// and renderfi's asset loader do).
pub struct Cache {
    memory: Mutex<Memory>,
    memory_max: AtomicU64,
    disk: Mutex<Option<Arc<Mutex<Disk>>>>,
    /// Keep nothing: every plan is [`Plan::Bypass`].
    off: bool,
    hits: AtomicU64,
    revalidated: AtomicU64,
    misses: AtomicU64,
    stored: AtomicU64,
    saved: AtomicU64,
    evicted: Arc<AtomicU64>,
}

impl Default for Cache {
    fn default() -> Cache {
        Cache::new()
    }
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Cache").field("stats", &self.stats()).finish_non_exhaustive()
    }
}

/// The cache of the process (memory only until [`enable_disk`]). With
/// the environment variable `RF_HTTP_CACHE=0` it keeps nothing.
pub fn shared() -> &'static Arc<Cache> {
    static SHARED: OnceLock<Arc<Cache>> = OnceLock::new();
    SHARED.get_or_init(|| Arc::new(Cache { off: rf_util::env::flag("RF_HTTP_CACHE") == Some(false), ..Cache::new() }))
}

/// Turns on the disk store of the [`shared`] cache for app `app`: the
/// folder `http-cache` in the app's cache folder
/// ([`rf_util::paths::cache_dir`]), with [`default_disk_limit`]. Returns
/// the folder. Call it once when the app starts. On Android the folder
/// is in the app's `Context.getCacheDir()`, which rf-platform gives
/// native code as `XDG_CACHE_HOME`.
pub fn enable_disk(app: &str) -> Result<PathBuf, String> {
    if app.is_empty() || app.contains(['/', '\\']) || app == ".." {
        return Err(format!("bad app name {app:?}"));
    }
    let dir = rf_util::paths::cache_dir(app).ok_or("the cache folder of this system is not known")?.join("http-cache");
    shared().set_disk(Some(&dir), default_disk_limit(&dir));
    Ok(dir)
}

/// The limit of a disk store in `dir` when the app sets none: a tenth of
/// the free space of that disk, but at least 100 MiB and at most 1 GiB;
/// on iOS and Android at least 50 MiB and at most 250 MiB. When the free
/// space is not known (macOS, iOS, 32-bit systems): 250 MiB, and 100 MiB
/// on iOS and Android.
pub fn default_disk_limit(dir: &Path) -> u64 {
    const MIB: u64 = 1 << 20;
    let phone = cfg!(any(target_os = "ios", target_os = "android"));
    let (low, high, unknown) = if phone { (50 * MIB, 250 * MIB, 100 * MIB) } else { (100 * MIB, 1024 * MIB, 250 * MIB) };
    free_space(dir).map_or(unknown, |free| (free / 10).clamp(low, high))
}

/// The free bytes of the disk that holds `dir` (or the nearest folder
/// above it that exists), where this system can tell.
fn free_space(dir: &Path) -> Option<u64> {
    let dir = dir.ancestors().find(|d| d.exists())?;
    #[cfg(all(any(target_os = "linux", target_os = "android"), target_pointer_width = "64"))]
    {
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn statvfs(path: *const std::ffi::c_char, out: *mut u64) -> std::ffi::c_int;
        }
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // `struct statvfs` of 64-bit Linux and Android is 11 fields of 8
        // bytes and some spare room: f_bsize, f_frsize, f_blocks, f_bfree,
        // f_bavail, ... The buffer is larger than that.
        let mut out = [0u64; 32];
        // SAFETY: a C string and a buffer larger than the struct.
        if unsafe { statvfs(path.as_ptr(), out.as_mut_ptr()) } != 0 {
            return None;
        }
        return Some(out[1].saturating_mul(out[4]));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, free_for_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free = 0u64;
        // SAFETY: a wide string with a zero at its end; the two other
        // results are not asked for.
        if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut free, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
            return None;
        }
        return Some(free);
    }
    #[allow(unreachable_code)]
    {
        let _ = dir;
        None
    }
}

const MEMORY_MAX: u64 = 32 << 20;
/// Files that nobody used for this long are deleted by the sweep.
const UNUSED_DAYS: u64 = 30;
/// The least time between two sweeps of the disk store, in seconds.
const SWEEP_EVERY: u64 = 60 * 60;
/// A file of a write that did not end is deleted when it is this old, in
/// seconds (a write of another process may still run).
const TMP_AGE: u64 = 10 * 60;
/// Statuses whose answers may be kept.
const KEPT: [u16; 7] = [200, 203, 204, 301, 308, 404, 410];

impl Cache {
    /// A cache in memory (32 MiB), with no disk store.
    pub fn new() -> Cache {
        Cache { memory: Mutex::default(), memory_max: AtomicU64::new(MEMORY_MAX), disk: Mutex::new(None), off: false, hits: 0.into(), revalidated: 0.into(), misses: 0.into(), stored: 0.into(), saved: 0.into(), evicted: Arc::default() }
    }

    /// The most bytes kept in memory. An answer larger than an eighth of
    /// it is not kept in memory.
    pub fn set_memory_limit(&self, bytes: u64) {
        self.memory_max.store(bytes, Ordering::Relaxed);
        self.trim_memory(&mut self.lock_memory());
    }

    /// Where the disk store is and the most bytes it may hold (see
    /// [`default_disk_limit`]); `None` turns it off (its files stay). An
    /// answer larger than an eighth of the limit is not kept on disk. The
    /// folder is made at the first write. A sweep of the folder starts on
    /// a thread of its own.
    pub fn set_disk(&self, dir: Option<&Path>, max_bytes: u64) {
        self.set_disk_no_sweep(dir, max_bytes);
        self.sweep_when_due();
    }

    /// [`Cache::set_disk`] without the sweep on a thread of its own. The
    /// tests use it: that sweep runs at the real time while a test stores
    /// and sweeps at times of its own, so it could delete a file or count
    /// an eviction at any moment of the test.
    fn set_disk_no_sweep(&self, dir: Option<&Path>, max_bytes: u64) {
        *self.lock_disk() = dir.map(|d| Arc::new(Mutex::new(Disk { dir: d.to_path_buf(), max: max_bytes, unused: UNUSED_DAYS * 86400, index: None, total: 0, swept: 0, evicted: self.evicted.clone() })));
    }

    /// The sweep deletes the files of the disk store that were not used
    /// for this many days (30 at first).
    pub fn set_unused_days(&self, days: u64) {
        if let Some(d) = self.disk() {
            lock(&d).unused = days.saturating_mul(86400);
        }
    }

    /// The bytes of the disk store now (it reads the folder when that was
    /// not done yet). 0 without a disk store.
    pub fn disk_size(&self) -> u64 {
        self.disk().map_or(0, |d| {
            let mut d = lock(&d);
            d.load();
            d.total
        })
    }

    /// Runs the sweep of the disk store now, on this thread: see the
    /// module text. The cache does this by itself on a thread of its own;
    /// call it from a worker thread to do it at a time you choose.
    pub fn sweep(&self) {
        if let Some(d) = self.disk() {
            sweep(&d, now());
        }
    }

    /// Forgets everything, in memory and on disk.
    pub fn clear(&self) {
        *self.lock_memory() = Memory::default();
        if let Some(d) = self.disk() {
            let mut d = lock(&d);
            d.load();
            for name in d.index.take().unwrap_or_default().into_keys() {
                let _ = fs::remove_file(d.dir.join(name));
            }
            d.index = Some(HashMap::new());
            d.total = 0;
        }
    }

    /// Forgets every answer to a request with this `Authorization` value
    /// (`account`: [`account_of`] it). Call it when the user signs out.
    /// Such answers are in memory only, so nothing of them is left.
    pub fn clear_account(&self, account: u64) {
        let mut m = self.lock_memory();
        let gone: Vec<String> = m.map.iter().filter(|(_, (slot, _))| matches!(slot, Slot::Entry(e) if e.account == account)).map(|(k, _)| k.clone()).collect();
        for k in gone {
            m.take(&k);
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            hits: self.hits.load(Ordering::Relaxed),
            revalidated: self.revalidated.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            stored: self.stored.load(Ordering::Relaxed),
            bytes_saved: self.saved.load(Ordering::Relaxed),
            evicted: self.evicted.load(Ordering::Relaxed),
            memory_bytes: self.lock_memory().bytes as u64,
            disk_bytes: self.disk().map_or(0, |d| lock(&d).total),
        }
    }

    fn lock_memory(&self) -> MutexGuard<'_, Memory> {
        lock(&self.memory)
    }

    fn lock_disk(&self) -> MutexGuard<'_, Option<Arc<Mutex<Disk>>>> {
        lock(&self.disk)
    }

    fn disk(&self) -> Option<Arc<Mutex<Disk>>> {
        self.lock_disk().clone()
    }

    /// Starts a sweep of the disk store on a thread of its own when the
    /// last one is long enough ago. No timer: an idle app does no work.
    fn sweep_when_due(&self) {
        let Some(disk) = self.disk() else { return };
        let now = now();
        {
            let mut d = lock(&disk);
            if d.swept != 0 && now.saturating_sub(d.swept) < SWEEP_EVERY {
                return;
            }
            d.swept = now.max(1);
        }
        // without a thread the sweep waits for the next time
        let _ = std::thread::Builder::new().name("rf-http-cache".into()).spawn(move || sweep(&disk, now));
    }

    /// What to do for the `GET` request `q`.
    pub fn plan(&self, q: &Query) -> Plan {
        self.plan_at(q, now())
    }

    fn plan_at(&self, q: &Query, now: u64) -> Plan {
        let directives = Directives::of(q.headers);
        let own_condition = ["if-none-match", "if-modified-since", "if-match", "if-unmodified-since", "if-range", "range"].iter().any(|h| q.headers.contains(h));
        let mode = match q.mode {
            Mode::Default if directives.no_store => Mode::NoStore,
            Mode::Default if directives.only_if_cached => Mode::OnlyIfCached,
            Mode::Default if directives.no_cache || directives.max_age == Some(0) => Mode::NoCache,
            m => m,
        };
        if self.off || mode == Mode::NoStore || own_condition {
            return Plan::Bypass;
        }
        let entry = if mode == Mode::Reload { None } else { self.find(q) };
        let plan = match (mode, entry) {
            (Mode::ForceCache | Mode::OnlyIfCached, Some(e)) => Plan::Hit(e),
            (Mode::OnlyIfCached, None) => Plan::Missing,
            (Mode::Default, Some(e)) if e.fresh(now, directives.max_age) => Plan::Hit(e),
            (_, Some(e)) if e.can_validate() => Plan::Fetch(Some(e)),
            _ => Plan::Fetch(None),
        };
        match &plan {
            Plan::Hit(e) => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                self.saved.fetch_add(e.body.len() as u64, Ordering::Relaxed);
            }
            _ => {
                self.misses.fetch_add(1, Ordering::Relaxed);
            }
        }
        plan
    }

    /// Adds the conditions of `entry` to the request headers, so that the
    /// server can answer `304`.
    pub fn conditions(entry: &Entry, headers: &mut Headers) {
        if let Some(tag) = entry.headers.get("etag") {
            headers.set("If-None-Match", tag);
        }
        if let Some(date) = entry.headers.get("last-modified") {
            headers.set("If-Modified-Since", date);
        }
    }

    /// The server's answer to a [`Plan::Fetch`]. `validated`: the entry of
    /// that plan. Returns the answer to use instead: for a `304` to a
    /// request with our conditions, the kept answer with the new headers.
    /// An answer that may be kept is stored. `body` is the decoded body.
    pub fn store(&self, q: &Query, validated: Option<&Arc<Entry>>, status: u16, status_text: &str, headers: &Headers, body: &[u8]) -> Option<Arc<Entry>> {
        let r = self.store_at(q, validated, status, status_text, headers, body, now());
        self.sweep_when_due();
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn store_at(&self, q: &Query, validated: Option<&Arc<Entry>>, status: u16, status_text: &str, headers: &Headers, body: &[u8], now: u64) -> Option<Arc<Entry>> {
        if status == 304 {
            let old = validated?;
            // the kept answer with the new headers of the 304
            let mut merged = old.headers.clone();
            for (n, _) in headers.iter() {
                if !is_body_header(n) {
                    merged.remove(n);
                }
            }
            for (n, v) in headers.iter() {
                if !is_body_header(n) && !n.eq_ignore_ascii_case("set-cookie") {
                    merged.append(n, v);
                }
            }
            let mut fresh = Entry { headers: merged, checked: old.checked || q.checked, ..(**old).clone() };
            fresh.set_freshness(now);
            let fresh = Arc::new(fresh);
            self.revalidated.fetch_add(1, Ordering::Relaxed);
            self.saved.fetch_add(fresh.body.len() as u64, Ordering::Relaxed);
            self.insert(q, &fresh);
            return Some(fresh);
        }
        let response = Directives::of(headers);
        let vary: Vec<String> = headers.get_all("vary").flat_map(|v| v.split(',')).map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()).collect();
        let forbidden = response.no_store || vary.iter().any(|n| n == "*");
        if !KEPT.contains(&status) || forbidden {
            // what is kept for this request is out of date or must not
            // stay (a server error says nothing about it: it stays)
            if forbidden || (200..300).contains(&status) {
                self.remove(q);
            }
            return None;
        }
        let mut kept = Headers::new();
        for (n, v) in headers.iter() {
            if !n.eq_ignore_ascii_case("set-cookie") && !is_hop_header(n) {
                kept.append(n, v);
            }
        }
        let vary = vary
            .into_iter()
            .map(|n| {
                let value = q.headers.get(&n).unwrap_or("").to_string();
                (n, value)
            })
            .collect();
        let mut entry = Entry { status, status_text: status_text.to_string(), headers: kept, body: Arc::new(body.to_vec()), stored: now, age: 0, lifetime: 0, no_cache: false, checked: q.checked, account: q.account, vary };
        entry.set_freshness(now);
        if entry.lifetime == 0 && !entry.can_validate() {
            // it could never be used again
            self.remove(q);
            return None;
        }
        self.stored.fetch_add(1, Ordering::Relaxed);
        self.insert(q, &Arc::new(entry));
        None
    }

    /// Forgets what is kept for `url` (all partitions that are in
    /// memory, and the disk). Call it after a request that changes the
    /// resource (`POST`, `PUT`, `DELETE`, ...) got an answer that is not
    /// an error.
    pub fn invalidate(&self, url: &str) {
        let url = without_fragment(url);
        let mut m = self.lock_memory();
        let gone: Vec<String> = m.map.keys().filter(|k| k.split(SEP).nth(1) == Some(url)).cloned().collect();
        for k in gone {
            m.take(&k);
        }
        drop(m);
        // the answers of a URL that varies are found through this file:
        // without it they are out of reach, and the sweep deletes them
        if let Some(d) = self.disk() {
            lock(&d).remove(&file_name(&format!("0{SEP}{url}")));
        }
    }

    /// Forgets the answer for this request.
    fn remove(&self, q: &Query) {
        let base = base_key(q);
        let key = match self.slot(&base, q.partition == 0) {
            Some(Slot::Vary(names, generation)) => variant_key(&base, &names, generation, q.headers),
            Some(Slot::Entry(_)) => base,
            None => return,
        };
        self.lock_memory().take(&key);
        if let Some(d) = self.disk() {
            lock(&d).remove(&file_name(&key));
        }
    }

    /// What is kept under `key`, from memory or (`disk`) from the disk.
    fn slot(&self, key: &str, disk: bool) -> Option<Slot> {
        {
            let mut m = self.lock_memory();
            m.tick += 1;
            let tick = m.tick;
            if let Some((slot, used)) = m.map.get_mut(key) {
                *used = tick;
                return Some(slot.clone());
            }
        }
        if !disk {
            return None;
        }
        let disk = self.disk()?;
        let slot = lock(&disk).read(key)?;
        self.insert_memory(key, &slot);
        Some(slot)
    }

    /// The kept answer for `q`, from memory or from disk.
    fn find(&self, q: &Query) -> Option<Arc<Entry>> {
        let disk = q.partition == 0;
        let base = base_key(q);
        let entry = match self.slot(&base, disk)? {
            Slot::Entry(e) => e,
            Slot::Vary(names, generation) => match self.slot(&variant_key(&base, &names, generation, q.headers), disk)? {
                Slot::Entry(e) => e,
                Slot::Vary(..) => return None,
            },
        };
        // (the values of the Vary headers are in the key; they are
        // compared all the same, in case two keys have the same file name)
        let same = entry.vary.iter().all(|(n, v)| q.headers.get(n).unwrap_or("") == v);
        (same && (entry.checked || !q.checked)).then_some(entry)
    }

    fn insert(&self, q: &Query, entry: &Arc<Entry>) {
        let persist = q.partition == 0;
        let base = base_key(q);
        let mut slots = Vec::new();
        if entry.vary.is_empty() {
            slots.push((base, Slot::Entry(entry.clone())));
        } else {
            let names: Vec<String> = entry.vary.iter().map(|(n, _)| n.clone()).collect();
            // the same header names as before: the other answers stay
            let generation = match self.slot(&base, persist) {
                Some(Slot::Vary(old, generation)) if old == names => generation,
                _ => {
                    let generation = fnv(&base, now() ^ self.stored.load(Ordering::Relaxed));
                    slots.push((base.clone(), Slot::Vary(names.clone(), generation)));
                    generation
                }
            };
            slots.push((variant_key(&base, &names, generation, q.headers), Slot::Entry(entry.clone())));
        }
        for (key, slot) in slots {
            self.insert_memory(&key, &slot);
            if persist && let Some(d) = self.disk() {
                lock(&d).write(&key, &slot);
            }
        }
    }

    fn insert_memory(&self, key: &str, slot: &Slot) {
        let mut m = self.lock_memory();
        m.take(key);
        let max = self.memory_max.load(Ordering::Relaxed) as usize;
        if slot.size() > max / 8 {
            return;
        }
        m.tick += 1;
        let tick = m.tick;
        m.bytes += slot.size();
        m.map.insert(key.to_string(), (slot.clone(), tick));
        self.trim_memory(&mut m);
    }

    fn trim_memory(&self, m: &mut Memory) {
        let max = self.memory_max.load(Ordering::Relaxed) as usize;
        if m.bytes <= max {
            return;
        }
        // the slots that were not used for the longest time go, until a
        // tenth of the room is free again
        let mut order: Vec<(u64, String)> = m.map.iter().map(|(k, (_, used))| (*used, k.clone())).collect();
        order.sort_unstable();
        for (_, k) in order {
            if m.bytes <= max / 10 * 9 {
                break;
            }
            m.take(&k);
        }
    }
}

impl Entry {
    /// Works out for how long the answer is fresh from its headers, as of
    /// `now` (the time it came).
    fn set_freshness(&mut self, now: u64) {
        let d = Directives::of(&self.headers);
        let date = self.headers.get("date").and_then(parse_http_date);
        let header_age = self.headers.get("age").and_then(|a| a.trim().parse::<u64>().ok()).unwrap_or(0);
        self.stored = now;
        self.age = header_age.max(date.map_or(0, |d| now.saturating_sub(d)));
        self.no_cache = d.no_cache;
        self.lifetime = if let Some(n) = d.max_age {
            n
        } else if let Some(expires) = self.headers.get("expires") {
            // a date that does not parse ("0", "-1") is in the past
            parse_http_date(expires).map_or(0, |e| e.saturating_sub(date.unwrap_or(now)))
        } else if let Some(modified) = self.headers.get("last-modified").and_then(parse_http_date) {
            // no lifetime given: a tenth of the time since the last
            // change, as Chrome guesses
            date.unwrap_or(now).saturating_sub(modified) / 10
        } else {
            0
        };
    }
}

/// The parts of `Cache-Control` (and `Pragma: no-cache`) the cache uses.
/// `s-maxage` is for shared caches; `private`, `public`, `immutable` and
/// `must-revalidate` change nothing here (see the module text).
#[derive(Debug, Default, PartialEq, Eq)]
struct Directives {
    no_store: bool,
    no_cache: bool,
    only_if_cached: bool,
    max_age: Option<u64>,
}

impl Directives {
    fn of(headers: &Headers) -> Directives {
        let mut d = Directives { no_cache: headers.get_all("pragma").any(|p| p.to_ascii_lowercase().contains("no-cache")) && !headers.contains("cache-control"), ..Default::default() };
        for part in headers.get_all("cache-control").flat_map(|v| v.split(',')) {
            let (name, value) = part.split_once('=').map_or((part, ""), |(n, v)| (n, v.trim().trim_matches('"')));
            match name.trim().to_ascii_lowercase().as_str() {
                "no-store" => d.no_store = true,
                // `no-cache="set-cookie"` names headers; we treat it as plain no-cache
                "no-cache" => d.no_cache = true,
                "only-if-cached" => d.only_if_cached = true,
                "max-age" => d.max_age = Some(value.parse().unwrap_or(0)),
                _ => {}
            }
        }
        d
    }
}

/// Headers that describe the body: a `304` must not change them.
fn is_body_header(name: &str) -> bool {
    ["content-length", "content-encoding", "content-range", "transfer-encoding"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Headers that belong to one connection, not to the answer.
fn is_hop_header(name: &str) -> bool {
    ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// Between the parts of a key. It is in no URL and in no header.
const SEP: char = '\x1f';

/// The partition and the URL: what the answers of a URL are kept under.
fn base_key(q: &Query) -> String {
    format!("{:x}{SEP}{}", q.partition, without_fragment(q.url))
}

/// The key of one answer of a URL that varies: the base key, and the
/// values this request has for the headers that `Vary` names.
fn variant_key(base: &str, names: &[String], generation: u64, headers: &Headers) -> String {
    let mut key = format!("{base}{SEP}{generation:x}");
    for n in names {
        key.push(SEP);
        key.push_str(n);
        key.push('=');
        key.push_str(headers.get(n).unwrap_or(""));
    }
    key
}

fn now() -> u64 {
    rf_util::time::unix_time().as_secs()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// FNV-1a: the same on every run and system.
fn fnv(text: &str, seed: u64) -> u64 {
    text.bytes().fold(seed, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The name of the file for a key: 128 bits of it as hex.
fn file_name(key: &str) -> String {
    format!("{:016x}{:016x}", fnv(key, 0xcbf2_9ce4_8422_2325), fnv(key, 0x8422_2325_cbf2_9ce4))
}

fn is_file_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn seconds(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

const MAGIC: &str = "renderfi http cache 2";
/// The most bytes of a file that hold its lines of text (the sweep reads
/// only these).
const HEAD_MAX: usize = 64 << 10;

impl Disk {
    /// Reads the folder once: the sizes and the times of use. This is all
    /// the index there is, so nothing can go out of step with the files.
    fn load(&mut self) {
        if self.index.is_some() {
            return;
        }
        let mut index = HashMap::new();
        self.total = 0;
        for f in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let Ok(meta) = f.metadata() else { continue };
            if is_file_name(&name) {
                self.total += meta.len();
                index.insert(name, (meta.len(), seconds(meta.modified())));
            }
        }
        self.index = Some(index);
    }

    fn remove(&mut self, name: &str) {
        self.load();
        if let Some((size, _)) = self.index.as_mut().and_then(|i| i.remove(name)) {
            self.total -= size;
            let _ = fs::remove_file(self.dir.join(name));
        }
    }

    fn read(&mut self, key: &str) -> Option<Slot> {
        self.load();
        let name = file_name(key);
        let index = self.index.as_mut()?;
        let slot = index.get_mut(&name)?;
        let path = self.dir.join(&name);
        let parsed = fs::File::open(&path).ok().and_then(|mut f| {
            let mut all = Vec::new();
            f.read_to_end(&mut all).ok()?;
            // the time of the last use, for the order in which files go
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now()));
            decode(&all, Some(key))
        });
        match parsed {
            Some(e) => {
                slot.1 = now();
                Some(e)
            }
            None => {
                // gone (the OS may empty the folder), broken, or another
                // key with the same hash: a miss
                self.remove(&name);
                None
            }
        }
    }

    fn write(&mut self, key: &str, slot: &Slot) {
        // a line break in a key or a header would break the file's lines
        let line = |s: &str| !s.contains(['\r', '\n']);
        let lines_ok = line(key)
            && match slot {
                Slot::Entry(e) => e.headers.iter().all(|(n, v)| line(n) && line(v) && !n.contains(' ')),
                Slot::Vary(names, _) => names.iter().all(|n| line(n)),
            };
        let bytes = encode(key, slot);
        if bytes.len() as u64 > self.max / 8 || !lines_ok || bytes.len() - slot_body(slot).len() > HEAD_MAX {
            return;
        }
        self.load();
        let name = file_name(key);
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let tmp = self.dir.join(format!("{name}.tmp{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let written = fs::create_dir_all(&self.dir).and_then(|()| fs::File::create(&tmp)).and_then(|mut f| f.write_all(&bytes)).and_then(|()| fs::rename(&tmp, self.dir.join(&name)));
        if written.is_err() {
            // a full disk, a folder that cannot be written: no cache
            let _ = fs::remove_file(&tmp);
            return;
        }
        let Some(index) = self.index.as_mut() else { return };
        if let Some((old, _)) = index.insert(name, (bytes.len() as u64, now())) {
            self.total -= old;
        }
        self.total += bytes.len() as u64;
        self.trim();
    }

    /// Over the limit: the files that were not used for the longest time
    /// go, until a tenth of the room is free again.
    fn trim(&mut self) {
        if self.total <= self.max {
            return;
        }
        let Some(index) = self.index.as_mut() else { return };
        let mut order: Vec<(u64, String, u64)> = index.iter().map(|(n, (size, used))| (*used, n.clone(), *size)).collect();
        order.sort_unstable();
        for (_, n, size) in order {
            if self.total <= self.max / 10 * 9 {
                break;
            }
            index.remove(&n);
            self.total -= size;
            self.evicted.fetch_add(1, Ordering::Relaxed);
            let _ = fs::remove_file(self.dir.join(n));
        }
    }
}

/// The sweep of a disk store: see the module text. It holds the lock only
/// for short steps, so requests do not wait for it.
fn sweep(disk: &Mutex<Disk>, now: u64) {
    let (dir, unused, names) = {
        let mut d = lock(disk);
        d.swept = now.max(1);
        // read the folder again: the OS, or another process of the app,
        // may have deleted or added files
        d.index = None;
        d.load();
        d.trim();
        (d.dir.clone(), d.unused, d.index.as_ref().map(|i| i.iter().map(|(n, (_, used))| (n.clone(), *used)).collect::<Vec<_>>()).unwrap_or_default())
    };
    // what a write that never ended left
    for f in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let old = f.metadata().is_ok_and(|m| now.saturating_sub(seconds(m.modified())) > TMP_AGE);
        if !is_file_name(&name) && name.contains(".tmp") && old {
            let _ = fs::remove_file(f.path());
        }
    }
    for (name, used) in names {
        let keep = now.saturating_sub(used) < unused && {
            // the lines of text at the start of the file say the rest
            let mut head = vec![0u8; HEAD_MAX + 2];
            let n = fs::File::open(dir.join(&name)).and_then(|mut f| {
                let mut n = 0;
                loop {
                    match f.read(&mut head[n..])? {
                        0 => break Ok(n),
                        got => n += got,
                    }
                    if n == head.len() {
                        break Ok(n);
                    }
                }
            });
            match n.ok().and_then(|n| decode(&head[..n], None)) {
                // stale, and the server cannot be asked about it
                Some(Slot::Entry(e)) => e.can_validate() || e.age + now.saturating_sub(e.stored) < e.lifetime,
                Some(Slot::Vary(..)) => true,
                None => false,
            }
        };
        if !keep {
            let mut d = lock(disk);
            // not when it was used or written since the list was made
            if d.index.as_ref().and_then(|i| i.get(&name)).is_some_and(|(_, u)| *u == used) {
                d.remove(&name);
                d.evicted.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn slot_body(slot: &Slot) -> &[u8] {
    match slot {
        Slot::Entry(e) => &e.body,
        Slot::Vary(..) => &[],
    }
}

/// A slot as a file: lines of text, an empty line, the body.
fn encode(key: &str, slot: &Slot) -> Vec<u8> {
    let mut head = format!("{MAGIC}\n{key}\n");
    match slot {
        Slot::Entry(e) => {
            // the status text after "t ", so an empty one (every HTTP/2
            // answer) is no empty line, which would end the head early
            head.push_str(&format!("E {} {} {} {} {} {}\nt {}\n", e.status, e.stored, e.age, e.lifetime, e.no_cache as u8, e.checked as u8, e.status_text.replace(['\r', '\n'], " ")));
            for (n, v) in &e.vary {
                head.push_str(&format!("v {n}: {v}\n"));
            }
            for (n, v) in e.headers.iter() {
                head.push_str(&format!("h {n}: {v}\n"));
            }
        }
        Slot::Vary(names, generation) => {
            head.push_str(&format!("V {generation}\n"));
            for n in names {
                head.push_str(&format!("n {n}\n"));
            }
        }
    }
    head.push('\n');
    let mut out = head.into_bytes();
    out.extend_from_slice(slot_body(slot));
    out
}

/// The slot of a file. `key`: the key it must have (`None`: any). The
/// body is what follows the lines of text in `file` (the sweep gives only
/// the start of a file).
fn decode(file: &[u8], key: Option<&str>) -> Option<Slot> {
    let end = file.windows(2).position(|w| w == b"\n\n")?;
    let head = std::str::from_utf8(&file[..end]).ok()?;
    let mut lines = head.split('\n');
    if lines.next()? != MAGIC {
        return None;
    }
    let stored_key = lines.next()?;
    if key.is_some_and(|k| k != stored_key) {
        return None;
    }
    let (kind, numbers) = lines.next()?.split_once(' ')?;
    let mut numbers = numbers.split(' ').map(|n| n.parse::<u64>().ok());
    let mut number = || numbers.next().flatten();
    if kind == "V" {
        let generation = number()?;
        return Some(Slot::Vary(lines.map(|l| l.strip_prefix("n ").map(str::to_string)).collect::<Option<_>>()?, generation));
    }
    let (status, stored, age, lifetime, no_cache, checked) = (number()?, number()?, number()?, number()?, number()?, number()?);
    let line = lines.next()?;
    // (a file of an older build has the text alone on its line)
    let status_text = line.strip_prefix("t ").unwrap_or(line).to_string();
    // only answers without credentials are on disk: account 0
    let mut e = Entry { status: u16::try_from(status).ok()?, status_text, headers: Headers::new(), body: Arc::new(file[end + 2..].to_vec()), stored, age, lifetime, no_cache: no_cache != 0, checked: checked != 0, account: 0, vary: Vec::new() };
    for line in lines {
        let (kind, rest) = line.split_once(' ')?;
        let (n, v) = rest.split_once(": ").or_else(|| rest.strip_suffix(':').map(|n| (n, "")))?;
        match kind {
            "v" => e.vary.push((n.to_string(), v.to_string())),
            "h" => e.headers.append(n, v),
            _ => return None,
        }
    }
    Some(Slot::Entry(Arc::new(e)))
}

/// Seconds since 1970 of an HTTP date: "Sun, 06 Nov 1994 08:49:37 GMT",
/// the old forms "Sunday, 06-Nov-94 08:49:37 GMT" and asctime too.
pub fn parse_http_date(s: &str) -> Option<u64> {
    let mut day = None;
    let mut month = None;
    let mut year = None;
    let mut time = None;
    for tok in s.split([' ', ',', '-']).filter(|t| !t.is_empty()) {
        if tok.contains(':') {
            let mut it = tok.split(':').map(|n| n.parse::<u64>().ok());
            time = Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)));
        } else if let Ok(n) = tok.parse::<u64>() {
            if day.is_none() && tok.len() <= 2 {
                day = Some(n);
            } else {
                year = Some(if tok.len() <= 2 { if n < 70 { 2000 + n } else { 1900 + n } } else { n });
            }
        } else if let Some(m) = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| tok.len() >= 3 && tok.is_char_boundary(3) && tok[..3].eq_ignore_ascii_case(m)) {
            month = Some(m as u64 + 1);
        }
    }
    let (d, m, y, (hh, mm, ss)) = (day?, month?, year?, time?);
    if !(1..=31).contains(&d) || !(1970..=9999).contains(&y) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // days from 1970-01-01 (the civil-from-days algorithm, backwards)
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146097 + doe).checked_sub(719468)?;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_700_000_000;

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        pairs.iter().copied().collect()
    }

    fn q<'a>(url: &'a str, h: &'a Headers) -> Query<'a> {
        Query { url, headers: h, mode: Mode::Default, checked: false, partition: 0, account: 0 }
    }

    fn body(plan: &Plan) -> Option<&[u8]> {
        match plan {
            Plan::Hit(e) => Some(&e.body[..]),
            _ => None,
        }
    }

    #[test]
    fn an_answer_with_no_status_text_survives_the_disk() {
        // every HTTP/2 answer has an empty status text (gap 606)
        let e = Entry { status: 200, status_text: String::new(), headers: headers(&[("cache-control", "max-age=60"), ("x-empty", "")]), body: Arc::new(b"pixels".to_vec()), stored: T0, age: 0, lifetime: 60, no_cache: false, checked: false, account: 0, vary: vec![("origin".into(), String::new())] };
        let file = encode("GET https://cdn/a.png", &Slot::Entry(Arc::new(e)));
        let Some(Slot::Entry(back)) = decode(&file, Some("GET https://cdn/a.png")) else { panic!("the file was read as broken") };
        assert_eq!((back.status, back.status_text.as_str(), &back.body[..]), (200, "", &b"pixels"[..]));
        assert_eq!(back.headers.get("x-empty"), Some(""));
        // a text with words still comes back whole
        let e = Entry { status_text: "OK".into(), ..(*back).clone() };
        let Some(Slot::Entry(back)) = decode(&encode("k", &Slot::Entry(Arc::new(e))), None) else { panic!() };
        assert_eq!(back.status_text, "OK");
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rf-http-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn files(dir: &Path) -> usize {
        fs::read_dir(dir).map_or(0, |d| d.count())
    }

    #[test]
    fn dates() {
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), Some(784111777));
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("garbage"), None);
        assert_eq!(parse_http_date("0"), None);
        assert_eq!(parse_http_date("01 Jäx 2000 00:00:00"), None);
    }

    #[test]
    fn max_age_makes_an_answer_fresh_then_stale() {
        let c = Cache::new();
        let none = Headers::new();
        let url = "http://h/a";
        assert!(matches!(c.plan_at(&q(url, &none), T0), Plan::Fetch(None)));
        assert!(c.store_at(&q(url, &none), None, 200, "OK", &headers(&[("Cache-Control", "max-age=60"), ("ETag", "\"1\""), ("Set-Cookie", "a=1")]), b"one", T0).is_none());
        let hit = c.plan_at(&q(url, &none), T0 + 59);
        assert_eq!(body(&hit), Some(&b"one"[..]));
        // cookies are never played again
        assert!(matches!(&hit, Plan::Hit(e) if !e.headers.contains("set-cookie")));
        // a fragment does not count
        assert!(body(&c.plan_at(&q("http://h/a#top", &none), T0 + 1)).is_some());
        // stale: checked with the server, with the ETag
        let Plan::Fetch(Some(old)) = c.plan_at(&q(url, &none), T0 + 60) else { panic!("a stale entry is validated") };
        let mut send = Headers::new();
        Cache::conditions(&old, &mut send);
        assert_eq!(send.get("if-none-match"), Some("\"1\""));
        // 304: fresh again, with the headers of the 304
        let again = c.store_at(&q(url, &none), Some(&old), 304, "", &headers(&[("Cache-Control", "max-age=10"), ("X-New", "yes"), ("Content-Length", "0")]), b"", T0 + 60).unwrap();
        assert_eq!((&again.body[..], again.headers.get("x-new"), again.headers.get("etag")), (&b"one"[..], Some("yes"), Some("\"1\"")));
        assert!(!again.headers.contains("content-length"));
        assert!(body(&c.plan_at(&q(url, &none), T0 + 69)).is_some());
        assert!(matches!(c.plan_at(&q(url, &none), T0 + 70), Plan::Fetch(Some(_))));
        let s = c.stats();
        assert_eq!((s.hits, s.revalidated, s.stored, s.bytes_saved), (3, 1, 1, 12));
    }

    #[test]
    fn what_is_kept_and_what_is_not() {
        let c = Cache::new();
        let none = Headers::new();
        for (i, h) in [vec![("Cache-Control", "no-store, max-age=60")], vec![("Cache-Control", "max-age=60"), ("Vary", "*")], vec![("Content-Type", "text/plain")], vec![("Expires", "0")], vec![("Cache-Control", "s-maxage=3600")]].into_iter().enumerate() {
            let url = format!("http://h/{i}");
            c.store_at(&q(&url, &none), None, 200, "OK", &headers(&h), b"x", T0);
            assert!(matches!(c.plan_at(&q(&url, &none), T0), Plan::Fetch(None)), "{h:?}");
        }
        let fresh = headers(&[("Cache-Control", "private, max-age=60, must-revalidate")]);
        for status in [200, 203, 204, 301, 308, 404, 410] {
            let url = format!("http://h/s{status}");
            c.store_at(&q(&url, &none), None, status, "", &fresh, b"x", T0);
            assert!(matches!(c.plan_at(&q(&url, &none), T0), Plan::Hit(e) if e.status == status), "{status}");
            // must-revalidate: never used when stale
            assert!(matches!(c.plan_at(&q(&url, &none), T0 + 60), Plan::Fetch(None)), "{status}");
        }
        for status in [206, 302, 307, 500, 503] {
            let url = format!("http://h/s{status}");
            c.store_at(&q(&url, &none), None, status, "", &fresh, b"x", T0);
            assert!(matches!(c.plan_at(&q(&url, &none), T0), Plan::Fetch(None)), "{status}");
        }
        // a new answer that must not be kept removes the old one; a
        // server error does not
        c.store_at(&q("http://h/a", &none), None, 200, "OK", &fresh, b"x", T0);
        c.store_at(&q("http://h/a", &none), None, 503, "", &none, b"", T0);
        assert!(matches!(c.plan_at(&q("http://h/a", &none), T0), Plan::Hit(_)));
        c.store_at(&q("http://h/a", &none), None, 200, "OK", &headers(&[("Cache-Control", "no-store")]), b"y", T0);
        assert!(matches!(c.plan_at(&q("http://h/a", &none), T0), Plan::Fetch(None)));
    }

    #[test]
    fn expires_last_modified_and_no_cache() {
        let c = Cache::new();
        let none = Headers::new();
        c.store_at(&q("http://h/e", &none), None, 200, "OK", &headers(&[("Date", "Sun, 06 Nov 1994 08:49:37 GMT"), ("Expires", "Sun, 06 Nov 1994 08:50:37 GMT")]), b"e", 784111777);
        assert!(body(&c.plan_at(&q("http://h/e", &none), 784111777 + 59)).is_some());
        assert!(matches!(c.plan_at(&q("http://h/e", &none), 784111777 + 60), Plan::Fetch(None)));
        // changed 1000 s before it came: fresh for 100 s
        c.store_at(&q("http://h/m", &none), None, 200, "OK", &headers(&[("Date", "Sun, 06 Nov 1994 08:49:37 GMT"), ("Last-Modified", "Sun, 06 Nov 1994 08:32:57 GMT")]), b"m", 784111777);
        assert!(body(&c.plan_at(&q("http://h/m", &none), 784111777 + 99)).is_some());
        assert!(matches!(c.plan_at(&q("http://h/m", &none), 784111777 + 100), Plan::Fetch(Some(_))));
        // max-age=0 wins over the guess
        c.store_at(&q("http://h/m0", &none), None, 200, "OK", &headers(&[("Cache-Control", "max-age=0"), ("Last-Modified", "Sun, 06 Nov 1994 08:32:57 GMT")]), b"m", T0);
        assert!(matches!(c.plan_at(&q("http://h/m0", &none), T0), Plan::Fetch(Some(_))));
        // the Age header and an old Date count
        c.store_at(&q("http://h/age", &none), None, 200, "OK", &headers(&[("Cache-Control", "max-age=60"), ("Age", "50")]), b"a", T0);
        assert!(body(&c.plan_at(&q("http://h/age", &none), T0 + 9)).is_some());
        assert!(body(&c.plan_at(&q("http://h/age", &none), T0 + 10)).is_none());
        // no-cache: kept, and checked every time, with a weak ETag too
        c.store_at(&q("http://h/n", &none), None, 200, "OK", &headers(&[("Cache-Control", "no-cache, max-age=60"), ("ETag", "W/\"n\"")]), b"n", T0);
        let Plan::Fetch(Some(e)) = c.plan_at(&q("http://h/n", &none), T0) else { panic!("no-cache is validated") };
        let mut send = Headers::new();
        Cache::conditions(&e, &mut send);
        assert_eq!(send.get("if-none-match"), Some("W/\"n\""));
    }

    #[test]
    fn vary_keeps_an_answer_for_each_set_of_values() {
        let c = Cache::new();
        let de = headers(&[("X-Lang", "de")]);
        let en = headers(&[("x-lang", "en")]);
        let url = "http://h/v";
        let vary = headers(&[("Cache-Control", "max-age=60"), ("Vary", "Accept-Encoding, X-Lang")]);
        c.store_at(&q(url, &de), None, 200, "OK", &vary, b"hallo", T0);
        assert_eq!(body(&c.plan_at(&q(url, &de), T0)), Some(&b"hallo"[..]));
        assert!(matches!(c.plan_at(&q(url, &en), T0), Plan::Fetch(None)));
        // both are kept
        c.store_at(&q(url, &en), None, 200, "OK", &vary, b"hello", T0);
        assert_eq!(body(&c.plan_at(&q(url, &de), T0)), Some(&b"hallo"[..]));
        assert_eq!(body(&c.plan_at(&q(url, &en), T0)), Some(&b"hello"[..]));
        // the server names other headers now: the old answers are gone
        c.store_at(&q(url, &en), None, 200, "OK", &headers(&[("Cache-Control", "max-age=60"), ("Vary", "X-Lang")]), b"hi", T0);
        assert_eq!(body(&c.plan_at(&q(url, &en), T0)), Some(&b"hi"[..]));
        assert!(matches!(c.plan_at(&q(url, &de), T0), Plan::Fetch(None)));
        c.invalidate(url);
        assert!(matches!(c.plan_at(&q(url, &en), T0), Plan::Fetch(None)));
        assert_eq!(c.stats().memory_bytes, 0);
    }

    #[test]
    fn modes_and_request_directives() {
        let c = Cache::new();
        let none = Headers::new();
        let url = "http://h/modes";
        c.store_at(&q(url, &none), None, 200, "OK", &headers(&[("Cache-Control", "max-age=60"), ("ETag", "\"m\"")]), b"m", T0);
        let with = |mode| Query { mode, ..q(url, &none) };
        assert!(matches!(c.plan_at(&with(Mode::NoStore), T0), Plan::Bypass));
        assert!(matches!(c.plan_at(&with(Mode::Reload), T0), Plan::Fetch(None)));
        assert!(matches!(c.plan_at(&with(Mode::NoCache), T0), Plan::Fetch(Some(_))));
        assert!(matches!(c.plan_at(&with(Mode::ForceCache), T0 + 1000), Plan::Hit(_)));
        assert!(matches!(c.plan_at(&with(Mode::OnlyIfCached), T0 + 1000), Plan::Hit(_)));
        assert!(matches!(c.plan_at(&Query { mode: Mode::OnlyIfCached, ..q("http://h/none", &none) }, T0), Plan::Missing));
        // the request's own headers
        for (h, v) in [("Cache-Control", "no-cache"), ("Pragma", "no-cache"), ("Cache-Control", "max-age=0")] {
            assert!(matches!(c.plan_at(&q(url, &headers(&[(h, v)])), T0), Plan::Fetch(Some(_))), "{h}: {v}");
        }
        assert!(matches!(c.plan_at(&q(url, &headers(&[("Cache-Control", "max-age=5")])), T0 + 5), Plan::Hit(_)));
        assert!(matches!(c.plan_at(&q(url, &headers(&[("Cache-Control", "max-age=5")])), T0 + 6), Plan::Fetch(Some(_))));
        for h in [("Cache-Control", "no-store"), ("Range", "bytes=0-1"), ("If-None-Match", "\"x\"")] {
            assert!(matches!(c.plan_at(&q(url, &headers(&[h])), T0), Plan::Bypass), "{h:?}");
        }
        c.invalidate("http://h/modes#x");
        assert!(matches!(c.plan_at(&q(url, &none), T0), Plan::Fetch(None)));
    }

    #[test]
    fn checked_requests_and_accounts_are_kept_apart() {
        let c = Cache::new();
        let none = Headers::new();
        let fresh = headers(&[("Cache-Control", "max-age=60")]);
        let url = "http://h/p";
        // stored by the app: not for untrusted content
        c.store_at(&q(url, &none), None, 200, "OK", &fresh, b"app", T0);
        let checked = Query { checked: true, ..q(url, &none) };
        assert!(matches!(c.plan_at(&checked, T0), Plan::Fetch(None)));
        // stored by a checked request: for everybody
        c.store_at(&checked, None, 200, "OK", &fresh, b"page", T0);
        assert_eq!(body(&c.plan_at(&checked, T0)), Some(&b"page"[..]));
        assert_eq!(body(&c.plan_at(&q(url, &none), T0)), Some(&b"page"[..]));
        // two users
        let user = |token: &str| Query { partition: account_of(token), account: account_of(token), ..q(url, &none) };
        c.store_at(&user("a"), None, 200, "OK", &fresh, b"user a", T0);
        c.store_at(&user("b"), None, 200, "OK", &fresh, b"user b", T0);
        assert_eq!(body(&c.plan_at(&user("a"), T0)), Some(&b"user a"[..]));
        assert_eq!(body(&c.plan_at(&user("b"), T0)), Some(&b"user b"[..]));
        assert!(matches!(c.plan_at(&user("c"), T0), Plan::Fetch(None)));
        assert_eq!(body(&c.plan_at(&q(url, &none), T0)), Some(&b"page"[..]));
        // a signs out
        c.clear_account(account_of("a"));
        assert!(matches!(c.plan_at(&user("a"), T0), Plan::Fetch(None)));
        assert_eq!(body(&c.plan_at(&user("b"), T0)), Some(&b"user b"[..]));
        assert_eq!(body(&c.plan_at(&q(url, &none), T0)), Some(&b"page"[..]));
    }

    #[test]
    fn memory_has_a_limit() {
        let c = Cache::new();
        c.set_memory_limit(80_000);
        let none = Headers::new();
        let fresh = headers(&[("Cache-Control", "max-age=60")]);
        // larger than an eighth of the limit: not kept
        c.store_at(&q("http://h/big", &none), None, 200, "OK", &fresh, &[0; 20_000], T0);
        assert!(matches!(c.plan_at(&q("http://h/big", &none), T0), Plan::Fetch(None)));
        for i in 0..20 {
            c.store_at(&q(&format!("http://h/{i}"), &none), None, 200, "OK", &fresh, &[0; 8_000], T0);
            // the first one is used all the time: it stays
            assert!(body(&c.plan_at(&q("http://h/0", &none), T0)).is_some(), "after {i}");
        }
        assert!(c.stats().memory_bytes <= 80_000);
        assert!(body(&c.plan_at(&q("http://h/19", &none), T0)).is_some());
        assert!(matches!(c.plan_at(&q("http://h/1", &none), T0), Plan::Fetch(None)));
    }

    #[test]
    fn the_disk_store_keeps_answers_and_has_a_limit() {
        let dir = temp("store");
        let none = Headers::new();
        let fresh = headers(&[("Cache-Control", "max-age=600"), ("ETag", "\"d\""), ("X-Empty", "")]);
        let (de, en) = (headers(&[("X-Lang", "de")]), headers(&[("X-Lang", "en")]));
        let vary = headers(&[("Cache-Control", "max-age=600"), ("ETag", "\"v\""), ("Vary", "X-Lang")]);
        {
            let c = Cache::new();
            c.set_disk_no_sweep(Some(&dir), 100_000);
            c.store_at(&q("http://h/d", &none), None, 200, "Fine", &fresh, b"disk\n\nbody", T0);
            c.store_at(&q("http://h/v", &de), None, 200, "OK", &vary, b"hallo", T0);
            c.store_at(&q("http://h/v", &en), None, 200, "OK", &vary, b"hello", T0);
            // credentials stay in memory
            c.store_at(&Query { partition: 9, account: 9, ..q("http://h/secret", &none) }, None, 200, "OK", &fresh, b"secret", T0);
            assert!(c.stats().disk_bytes > 0);
        }
        // another run of the app
        let c = Cache::new();
        c.set_disk_no_sweep(Some(&dir), 100_000);
        assert!(c.disk_size() > 0);
        let Plan::Hit(e) = c.plan_at(&q("http://h/d", &none), T0 + 10) else { panic!("the entry is on disk") };
        assert_eq!((&e.body[..], e.status_text.as_str(), e.headers.get("etag"), e.headers.get("x-empty")), (&b"disk\n\nbody"[..], "Fine", Some("\"d\""), Some("")));
        assert!(matches!(c.plan_at(&q("http://h/d", &none), T0 + 600), Plan::Fetch(Some(_))));
        assert_eq!(body(&c.plan_at(&q("http://h/v", &de), T0)), Some(&b"hallo"[..]));
        assert_eq!(body(&c.plan_at(&q("http://h/v", &en), T0)), Some(&b"hello"[..]));
        assert!(matches!(c.plan_at(&q("http://h/v", &none), T0), Plan::Fetch(None)));
        assert!(matches!(c.plan_at(&Query { partition: 9, account: 9, ..q("http://h/secret", &none) }, T0), Plan::Fetch(None)));
        // one file for /d, three for /v (which headers, and two answers)
        assert_eq!(files(&dir), 4);
        // the limit: old files go
        for i in 0..30 {
            c.store_at(&q(&format!("http://h/{i}"), &none), None, 200, "OK", &fresh, &[b'x'; 10_000], T0);
        }
        let s = c.stats();
        assert!(s.disk_bytes <= 100_000 && s.disk_bytes > 50_000 && s.evicted > 20, "{s:?}");
        let on_disk: u64 = fs::read_dir(&dir).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
        assert_eq!((on_disk, c.disk_size()), (s.disk_bytes, s.disk_bytes));
        // a broken file is no entry
        c.set_memory_limit(0);
        c.store_at(&q("http://h/broken", &none), None, 200, "OK", &fresh, b"ok", T0);
        fs::write(dir.join(file_name(&base_key(&q("http://h/broken", &none)))), b"not a cache file").unwrap();
        assert!(matches!(c.plan_at(&q("http://h/broken", &none), T0), Plan::Fetch(None)));
        c.clear();
        assert_eq!((files(&dir), c.disk_size()), (0, 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_os_may_empty_the_folder() {
        let dir = temp("purge");
        let none = Headers::new();
        let fresh = headers(&[("Cache-Control", "max-age=600"), ("ETag", "\"p\"")]);
        let c = Cache::new();
        c.set_disk_no_sweep(Some(&dir), 1 << 20);
        c.set_memory_limit(0);
        c.store_at(&q("http://h/a", &none), None, 200, "OK", &fresh, b"a", T0);
        assert!(body(&c.plan_at(&q("http://h/a", &none), T0)).is_some());
        // the whole folder is gone: a miss, and the next answer is kept
        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(c.plan_at(&q("http://h/a", &none), T0), Plan::Fetch(None)));
        assert_eq!(c.disk_size(), 0);
        c.store_at(&q("http://h/a", &none), None, 200, "OK", &fresh, b"again", T0);
        assert_eq!(body(&c.plan_at(&q("http://h/a", &none), T0)), Some(&b"again"[..]));
        // a folder that cannot be made: no disk store, and no error
        let file = temp("not-a-folder");
        fs::write(&file, b"x").unwrap();
        c.set_disk_no_sweep(Some(&file.join("sub")), 1 << 20);
        c.store_at(&q("http://h/b", &none), None, 200, "OK", &fresh, b"b", T0);
        assert!(matches!(c.plan_at(&q("http://h/b", &none), T0), Plan::Fetch(None)));
        c.sweep();
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sweep_deletes_what_is_old_or_of_no_use() {
        let dir = temp("sweep");
        let none = Headers::new();
        let c = Cache::new();
        c.set_disk_no_sweep(Some(&dir), 1 << 20);
        let store = |path: &str, h: &[(&str, &str)], at: u64| {
            c.store_at(&q(&format!("http://h/{path}"), &none), None, 200, "OK", &headers(h), b"body", at);
        };
        let disk = c.disk().unwrap();
        let day = 86400;
        // (the files were written now: the sweep runs as if at `now`)
        let now = now();
        store("fresh", &[("Cache-Control", "max-age=600")], now);
        store("stale", &[("Cache-Control", "max-age=600")], now - 601);
        store("stale-etag", &[("Cache-Control", "max-age=600"), ("ETag", "\"e\"")], now - 601);
        store("year", &[("Cache-Control", "max-age=31536000, immutable")], now);
        fs::write(dir.join("0123.tmp1-1"), b"half a write").unwrap();
        fs::write(dir.join("readme.txt"), b"not ours").unwrap();
        assert_eq!(files(&dir), 6);
        sweep(&disk, now);
        // a new temp file may belong to a write that still runs
        assert_eq!(files(&dir), 5);
        let kept = |path: &str| dir.join(file_name(&base_key(&q(&format!("http://h/{path}"), &none)))).exists();
        assert_eq!((kept("fresh"), kept("stale"), kept("stale-etag"), kept("year")), (true, false, true, true));
        // an hour later the temp file is old
        sweep(&disk, now + 3600);
        assert!(!dir.join("0123.tmp1-1").exists() && dir.join("readme.txt").exists());
        assert!(!kept("fresh"));
        // 29 days without a use: kept. 30 days: gone, also when it is fresh
        sweep(&disk, now + 29 * day);
        assert!(kept("year") && kept("stale-etag"));
        sweep(&disk, now + 30 * day + 5);
        assert!(!kept("year") && !kept("stale-etag"));
        assert_eq!((c.disk_size(), c.stats().evicted), (0, 4));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_limit_is_in_its_range() {
        let limit = default_disk_limit(&std::env::temp_dir().join("no-such-folder-here"));
        assert!(((50 << 20)..=(1 << 30)).contains(&limit), "{limit}");
        if cfg!(all(target_os = "linux", target_pointer_width = "64")) {
            assert!(free_space(&std::env::temp_dir()).is_some_and(|f| f > 0));
        }
    }
}
