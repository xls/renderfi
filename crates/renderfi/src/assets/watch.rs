//! Hot reload: files read from a source with modification times (a
//! [`super::DirAssets`] folder) are watched, and applied again when they
//! change: stylesheets, language tables, SVGs and images in place; markup
//! loaded with `load_markup_file` is built again (see `AssetEvent::MarkupReplaced`).
//!
//! A watcher thread notices changes (inotify on Linux, else it compares
//! modification times twice a second), sets a flag and wakes the event
//! loop. The next `update` compares the times of the watched files and
//! applies what changed. A bundle has no times: nothing is watched and
//! nothing runs.

use super::{AssetEvent, SharedNotify, wake};
use crate::{NodeId, Ui};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// What a watched file is used for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Use {
    Sheet(String),
    Language(String),
    Svg(String),
    Image(String),
    Markup(NodeId),
    /// A file of markup components: defined again, instances made again.
    Components,
    /// The `src` file of a script section: reloaded in its host (script.rs).
    Script(crate::script::ScriptId),
}

#[derive(Default)]
pub(crate) struct Watch {
    /// path -> (modification time, uses)
    files: HashMap<String, (Option<SystemTime>, Vec<Use>)>,
    dirty: Arc<AtomicBool>,
    pub(super) thread: Option<Watcher>,
}

impl Watch {
    pub(crate) fn is_dirty(&self) -> bool {
        !self.files.is_empty() && self.dirty.load(Ordering::Relaxed)
    }
}

/// The watcher thread; it stops when this is dropped.
pub(super) struct Watcher {
    stop: Arc<AtomicBool>,
    /// The watched paths, for the polling watcher.
    paths: Arc<Mutex<Vec<String>>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Ui {
    /// Watch `path` (a local file just read) for changes, for `what`.
    /// Nothing happens for sources without modification times.
    pub(crate) fn watch_file(&mut self, path: &str, what: Use) {
        let Some(src) = self.assets.local().cloned() else { return };
        if super::is_url(path) {
            return;
        }
        let Some(time) = src.modified(path) else { return };
        let w = &mut self.assets.watch;
        let entry = w.files.entry(path.to_string()).or_insert((Some(time), Vec::new()));
        if !entry.1.contains(&what) {
            entry.1.push(what);
        }
        match &w.thread {
            Some(t) => {
                if let Ok(mut p) = t.paths.lock()
                    && !p.iter().any(|x| x == path)
                {
                    p.push(path.to_string());
                }
            }
            None => {
                let stop = Arc::new(AtomicBool::new(false));
                let paths = Arc::new(Mutex::new(vec![path.to_string()]));
                let (dirty, notify) = (w.dirty.clone(), self.assets.inbox.notify.clone());
                let (s, p, dir) = (stop.clone(), paths.clone(), src.watch_dir());
                let spawned = std::thread::Builder::new().name("renderfi-watch".into()).spawn(move || run(dir, src, p, dirty, s, notify));
                if spawned.is_ok() {
                    self.assets.watch.thread = Some(Watcher { stop, paths });
                }
            }
        }
    }

    /// The app wrote the watched file `path` itself and its UI shows the
    /// new content already: the change on disk is not applied again (no
    /// reload of markup that would replace the tree).
    pub fn asset_written(&mut self, path: &str) {
        let Some(src) = self.assets.local().cloned() else { return };
        if let Some(entry) = self.assets.watch.files.get_mut(path) {
            entry.0 = src.modified(path);
        }
    }

    /// Apply watched files that changed on disk now. `update` does this by
    /// itself when the watcher saw a change; call it to check right away.
    pub fn check_assets(&mut self) {
        self.assets.watch.dirty.store(false, Ordering::Relaxed);
        let Some(src) = self.assets.local().cloned() else { return };
        let mut todo: Vec<(String, Use)> = Vec::new();
        for (path, (time, uses)) in self.assets.watch.files.iter_mut() {
            let now = src.modified(path);
            if now != *time {
                *time = now;
                todo.extend(uses.iter().map(|u| (path.clone(), u.clone())));
            }
        }
        let mut seen: Vec<Use> = Vec::new();
        for (path, what) in todo {
            self.asset_event(AssetEvent::Changed { path: path.clone() });
            if seen.contains(&what) {
                continue;
            }
            seen.push(what.clone());
            self.reload_use(&src, &path, what);
        }
    }

    fn reload_use(&mut self, src: &Arc<dyn super::AssetSource>, path: &str, what: Use) {
        match what {
            Use::Sheet(slot) => self.assemble(&slot),
            Use::Language(code) => {
                if self.language_is_from(&code, path)
                    && let Some(b) = src.read(path)
                {
                    self.put_language_file(&code, &String::from_utf8_lossy(&b), path, false);
                }
            }
            Use::Svg(name) => {
                if let Some(b) = src.read(path)
                    && let Err(e) = self.put_svg(&name, &b)
                {
                    self.assets_warn(format!("{path}: {e}"));
                }
            }
            Use::Image(name) => {
                if !self.image_file_changed(&name) {
                    self.loader.submit(&name, crate::images::Input::Asset(src.clone(), path.to_string()), crate::images::Job::app(None))
                }
            }
            Use::Markup(root) => self.reload_markup_file(root),
            Use::Script(id) => self.script_file_changed(id, path),
            Use::Components => self.reload_components_file(path),
        }
    }
}

fn run(dir: Option<PathBuf>, src: Arc<dyn super::AssetSource>, paths: Arc<Mutex<Vec<String>>>, dirty: Arc<AtomicBool>, stop: Arc<AtomicBool>, notify: SharedNotify) {
    #[cfg(target_os = "linux")]
    if let Some(dir) = &dir
        && inotify::run(dir, &dirty, &stop, &notify)
    {
        return;
    }
    let _ = dir;
    // compare modification times twice a second
    // files may have changed before the thread began: check once
    dirty.store(true, Ordering::Relaxed);
    wake(&notify);
    let mut seen: HashMap<String, Option<SystemTime>> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        let list = paths.lock().map(|p| p.clone()).unwrap_or_default();
        if poll_once(&mut seen, list, &*src) {
            dirty.store(true, Ordering::Relaxed);
            wake(&notify);
        }
    }
}

/// One look at the modification times: true when a file changed. A path
/// seen for the first time counts as changed too: it may have changed
/// between `watch_file` (which keeps the time it had then) and this look,
/// and `check_assets` then compares with that time (an edit right after a
/// load was lost on Windows and macOS, which poll).
fn poll_once(seen: &mut HashMap<String, Option<SystemTime>>, list: Vec<String>, src: &dyn super::AssetSource) -> bool {
    let mut changed = false;
    for p in list {
        let t = src.modified(&p);
        changed |= seen.insert(p, t).is_none_or(|old| old != t);
    }
    changed
}

/// Linux: the kernel tells about changes in the folder tree (inotify),
/// through calls declared by hand.
#[cfg(target_os = "linux")]
mod inotify {
    use super::{SharedNotify, wake};
    use std::ffi::{CString, c_char, c_int, c_short, c_void};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    unsafe extern "C" {
        fn inotify_init1(flags: c_int) -> c_int;
        fn inotify_add_watch(fd: c_int, path: *const c_char, mask: u32) -> c_int;
        fn poll(fds: *mut PollFd, n: u64, timeout: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
        fn close(fd: c_int) -> c_int;
    }

    const IN_NONBLOCK: c_int = 0o4000;
    const IN_CLOEXEC: c_int = 0o2000000;
    // modify, attrib, close-write, moved-from, moved-to, create, delete
    const MASK: u32 = 0x2 | 0x4 | 0x8 | 0x40 | 0x80 | 0x100 | 0x200;
    const POLLIN: c_short = 1;

    /// Watch `dir` and its subfolders until `stop`. False when inotify is
    /// not available (the caller polls instead).
    pub(super) fn run(dir: &Path, dirty: &AtomicBool, stop: &AtomicBool, notify: &SharedNotify) -> bool {
        // SAFETY: plain system calls on a descriptor this function owns.
        let fd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
        if fd < 0 {
            return false;
        }
        if !add_tree(fd, dir) {
            unsafe { close(fd) };
            return false;
        }
        // files may have changed before the watch began: check once
        dirty.store(true, Ordering::Relaxed);
        wake(notify);
        let mut buf = [0u8; 4096];
        while !stop.load(Ordering::Relaxed) {
            let mut p = PollFd { fd, events: POLLIN, revents: 0 };
            // wake up 4 times a second to see `stop`
            if unsafe { poll(&mut p, 1, 250) } <= 0 {
                continue;
            }
            let mut any = false;
            while unsafe { read(fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {
                any = true;
            }
            if any {
                add_tree(fd, dir); // new folders
                dirty.store(true, Ordering::Relaxed);
                wake(notify);
            }
        }
        unsafe { close(fd) };
        true
    }

    fn add_tree(fd: c_int, dir: &Path) -> bool {
        let Ok(c) = CString::new(dir.as_os_str().as_encoded_bytes()) else { return false };
        if unsafe { inotify_add_watch(fd, c.as_ptr(), MASK) } < 0 {
            return false;
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    add_tree(fd, &e.path());
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    #[test]
    fn a_path_seen_for_the_first_time_is_looked_at() {
        let dir = std::env::temp_dir().join(format!("rf-poll-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rfml"), "<box/>").unwrap();
        let src = super::super::DirAssets::new(dir.clone());
        let mut seen = HashMap::new();
        // the first look at a path: it may have changed since it was loaded
        assert!(poll_once(&mut seen, vec!["a.rfml".into()], &src));
        // nothing changed since the last look
        assert!(!poll_once(&mut seen, vec!["a.rfml".into()], &src));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
