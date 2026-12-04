//! Where programs and per-user files are: a program on `PATH`, and the
//! folders for an app's settings and for its cache.

use std::path::PathBuf;

/// `program` found in `PATH` (or as given when it holds a '/', or on
/// Windows a '\\'). On Windows the name may leave out `.exe`, `.com`,
/// `.bat` or `.cmd`.
pub fn find_program(program: &str) -> Option<PathBuf> {
    if program.contains('/') || (cfg!(windows) && program.contains('\\')) {
        return Some(program.into());
    }
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".com", ".bat", ".cmd"] } else { &[""] };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|d| exts.iter().map(move |e| d.join(format!("{program}{e}")))).find(|p| p.is_file())
}

/// The folder for the settings of app `app`: `$XDG_CONFIG_HOME/app` (or
/// `~/.config/app`) on Linux, `%APPDATA%\app` on Windows and
/// `~/Library/Application Support/app` on macOS. None when the home
/// folder is not known. The folder may not exist yet.
pub fn config_dir(app: &str) -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")?
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))?
    };
    Some(base.join(app))
}

/// The folder for files of app `app` that can be made again (a cache):
/// `$XDG_CACHE_HOME/app` (or `~/.cache/app`) on Linux,
/// `%LOCALAPPDATA%\app\cache` on Windows and `~/Library/Caches/app` on
/// macOS and iOS (there the home folder is the app's own container), and
/// `$XDG_CACHE_HOME/app` on Android, where rf-platform sets that variable
/// to the app's `Context.getCacheDir()` at start. None when the folder is
/// not known. The folder may not exist yet.
pub fn cache_dir(app: &str) -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(var("LOCALAPPDATA")?.join(app).join("cache"))
    } else if cfg!(target_vendor = "apple") {
        Some(var("HOME")?.join("Library/Caches").join(app))
    } else if cfg!(target_os = "android") {
        // rf-platform sets it to Context.getCacheDir() at start
        Some(var("XDG_CACHE_HOME")?.join(app))
    } else {
        Some(var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))?.join(app))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_and_folders() {
        assert_eq!(find_program("/bin/x"), Some(PathBuf::from("/bin/x")));
        assert!(find_program("surely-no-such-program-here").is_none());
        if let Some(d) = config_dir("app") {
            assert!(d.ends_with("app"));
        }
        if let Some(d) = cache_dir("app") {
            assert!(d.to_string_lossy().contains("app"));
        }
    }
}
