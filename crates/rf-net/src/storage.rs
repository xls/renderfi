//! [`Storage`]: a small `localStorage`. Text keys and text values that
//! stay when the app ends: a JSON file in the app's settings folder, or
//! the browser's `localStorage` on the web.
//!
//! It is small on purpose: the whole store is in memory and is written
//! again on every change. For more data, or data the UI reacts to, a
//! bigger store is planned (rf-store).

use crate::Error;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

/// The most bytes (keys and values) a store holds, as browsers allow.
/// On the web the browser has its own limit.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: usize = 5 << 20;

/// Keys and values of one app.
///
/// ```no_run
/// let mut s = rf_net::Storage::open("my-app")?;
/// s.set_item("theme", "dark")?;
/// assert_eq!(s.get_item("theme").as_deref(), Some("dark"));
/// # Ok::<(), rf_net::Error>(())
/// ```
#[derive(Debug)]
pub struct Storage {
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    items: BTreeMap<String, String>,
    #[cfg(target_arch = "wasm32")]
    _web: (),
}

impl Storage {
    /// The store of app `app`: `local-storage.json` in its settings folder
    /// (`~/.config/<app>/` on Linux, `%APPDATA%\<app>\` on Windows,
    /// `~/Library/Application Support/<app>/` on macOS). On the web, the
    /// page's `localStorage` (one per origin; `app` is not used).
    pub fn open(app: &str) -> Result<Storage, Error> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = app;
            Ok(Storage { _web: () })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if app.is_empty() || app.contains(['/', '\\']) || app == ".." {
                return Err(Error::InvalidRequest(format!("bad app name {app:?}")));
            }
            let dir = rf_util::paths::config_dir(app).ok_or_else(|| Error::Io("the home folder is not known".into()))?;
            Storage::at(&dir.join("local-storage.json"))
        }
    }

    /// The store in the file `path` (made at the first change).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn at(path: &Path) -> Result<Storage, Error> {
        let items = match std::fs::read_to_string(path) {
            Ok(text) => parse(&text).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(Error::Io(format!("{}: {e}", path.display()))),
        };
        Ok(Storage { path: Some(path.to_path_buf()), items })
    }

    /// A store that only lives in memory (tests).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn in_memory() -> Storage {
        Storage { path: None, items: BTreeMap::new() }
    }

    pub fn get_item(&self, key: &str) -> Option<String> {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_get(key);
        #[cfg(not(target_arch = "wasm32"))]
        self.items.get(key).cloned()
    }

    /// Store a value. [`Error::TooLarge`] when the store would hold more
    /// than 5 MB of keys and values; [`Error::Io`] when the file cannot be written
    /// (the value is then not stored).
    pub fn set_item(&mut self, key: &str, value: &str) -> Result<(), Error> {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_set(key, value);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let old = self.items.get(key).map_or(0, |v| key.len() + v.len());
            if self.bytes() - old + key.len() + value.len() > MAX_BYTES {
                return Err(Error::TooLarge);
            }
            let before = self.items.insert(key.to_string(), value.to_string());
            self.save().inspect_err(|_| {
                match before {
                    Some(v) => self.items.insert(key.to_string(), v),
                    None => self.items.remove(key),
                };
            })
        }
    }

    pub fn remove_item(&mut self, key: &str) -> Result<(), Error> {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_remove(key);
        #[cfg(not(target_arch = "wasm32"))]
        if self.items.remove(key).is_some() { self.save() } else { Ok(()) }
    }

    pub fn clear(&mut self) -> Result<(), Error> {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.items.clear();
            self.save()
        }
    }

    /// How many keys there are (`localStorage.length`).
    pub fn len(&self) -> usize {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_len();
        #[cfg(not(target_arch = "wasm32"))]
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The key at `index` (`localStorage.key(i)`); in sorted order here.
    pub fn key(&self, index: usize) -> Option<String> {
        #[cfg(target_arch = "wasm32")]
        return crate::web::storage_key(index);
        #[cfg(not(target_arch = "wasm32"))]
        self.items.keys().nth(index).cloned()
    }

    /// Every key.
    pub fn keys(&self) -> Vec<String> {
        (0..self.len()).filter_map(|i| self.key(i)).collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bytes(&self) -> usize {
        self.items.iter().map(|(k, v)| k.len() + v.len()).sum()
    }

    /// Write the file: a new file next to it, then a rename, so a crash
    /// never leaves half a file.
    #[cfg(not(target_arch = "wasm32"))]
    fn save(&self) -> Result<(), Error> {
        let Some(path) = &self.path else { return Ok(()) };
        let io = |e: std::io::Error| Error::Io(format!("{}: {e}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let text = rf_util::Json::Obj(self.items.iter().map(|(k, v)| (k.clone(), rf_util::Json::Str(v.clone()))).collect()).pretty();
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, text).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(e)
        })
    }
}

/// The items of a store file: a JSON object of strings.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse(text: &str) -> Result<BTreeMap<String, String>, String> {
    let json = rf_util::Json::parse(text)?;
    let rf_util::Json::Obj(pairs) = json else { return Err("not a JSON object".into()) };
    Ok(pairs.into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))).collect())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn values_stay_in_the_file() {
        let dir = std::env::temp_dir().join(format!("rf-net-storage-{}-{}", std::process::id(), crate::request::random_u64()));
        let path = dir.join("local-storage.json");
        {
            let mut s = Storage::at(&path).unwrap();
            assert!(s.is_empty());
            s.set_item("b", "2").unwrap();
            s.set_item("a", "1 \"quoted\" ä").unwrap();
            s.set_item("gone", "x").unwrap();
            s.remove_item("gone").unwrap();
        }
        let mut s = Storage::at(&path).unwrap();
        assert_eq!(s.keys(), ["a", "b"]);
        assert_eq!(s.get_item("a").as_deref(), Some("1 \"quoted\" ä"));
        assert_eq!(s.key(1).as_deref(), Some("b"));
        assert_eq!(s.set_item("big", &"x".repeat(MAX_BYTES)), Err(Error::TooLarge));
        assert_eq!(s.get_item("big"), None);
        s.clear().unwrap();
        assert_eq!(Storage::at(&path).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
