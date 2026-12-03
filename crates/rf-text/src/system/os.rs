//! The parts that differ per operating system: where fonts live, where the
//! cache file goes, and the locale.
//!
//! Linux and other unix systems are done. Windows and macOS only list
//! their well-known font folders for now (see the TODO notes).

use std::path::PathBuf;

/// The font directories of this system: real paths, no duplicates, and no
/// directory that lies inside another one of the list.
pub(crate) fn font_dirs() -> Vec<PathBuf> {
    tidy(raw_font_dirs())
}

/// `$XDG_CACHE_HOME/renderfi/fonts-v2.bin`, else `~/.cache/renderfi/...`;
/// on iOS the app's `Library/Caches` (not backed up). The number goes up
/// when the rules of the scan change, so old caches are made again
/// (v2: colour faces whose bitmaps rf-text cannot decode are left out).
pub(crate) fn cache_path() -> Option<PathBuf> {
    let base = if cfg!(target_os = "ios") {
        home()?.join("Library/Caches")
    } else {
        env_dir("XDG_CACHE_HOME").or_else(|| Some(home()?.join(".cache")))?
    };
    Some(base.join("renderfi").join("fonts-v2.bin"))
}

/// The locale for text: the first of `LC_ALL`, `LC_CTYPE`, `LANG` that is set.
pub(crate) fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// An absolute directory from an environment variable.
fn env_dir(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os(name)?);
    p.is_absolute().then_some(p)
}

fn home() -> Option<PathBuf> {
    env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

/// Keep the directories that exist, by their real path. Drop duplicates and
/// directories inside other listed ones (the scan is recursive).
fn tidy(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let real: Vec<PathBuf> = dirs.iter().filter_map(|d| std::fs::canonicalize(d).ok()).collect();
    let mut out: Vec<PathBuf> = Vec::new();
    for (i, d) in real.iter().enumerate() {
        // An equal path counts as "inside" only for the later one.
        let inside_other = real.iter().enumerate().any(|(j, o)| j != i && d.starts_with(o) && (d != o || j < i));
        if !inside_other {
            out.push(d.clone());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Linux and other unix systems (not macOS): fixed places plus fontconfig files.

#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
fn raw_font_dirs() -> Vec<PathBuf> {
    let home = home();
    let data_home = env_dir("XDG_DATA_HOME").or_else(|| Some(home.as_ref()?.join(".local/share")));
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    dirs.extend(data_home.as_ref().map(|d| d.join("fonts")));
    dirs.extend(home.as_ref().map(|h| h.join(".fonts")));

    // Extra <dir> entries of the fontconfig files.
    let mut confs = vec![PathBuf::from("/etc/fonts/fonts.conf")];
    if let Ok(rd) = std::fs::read_dir("/etc/fonts/conf.d") {
        let mut more: Vec<PathBuf> =
            rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "conf")).collect();
        rf_util::sort::sort(&mut more);
        confs.extend(more);
    }
    confs.push(PathBuf::from("/etc/fonts/local.conf"));
    let config_home = env_dir("XDG_CONFIG_HOME").or_else(|| Some(home.as_ref()?.join(".config")));
    confs.extend(config_home.map(|c| c.join("fontconfig/fonts.conf")));
    for conf in confs {
        if let Ok(text) = std::fs::read_to_string(&conf) {
            conf_dirs(&text, conf.parent(), home.as_deref(), data_home.as_deref(), &mut dirs);
        }
    }
    dirs
}

/// Find the `<dir ...>path</dir>` entries of a fontconfig file with a plain
/// text scan. Comment blocks are skipped. `prefix="xdg"` is relative to the
/// XDG data directory, `prefix="relative"` to the folder of the file, and a
/// leading `~` is the home directory. Other relative paths are skipped.
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
fn conf_dirs(
    text: &str,
    conf_dir: Option<&std::path::Path>,
    home: Option<&std::path::Path>,
    data_home: Option<&std::path::Path>,
    out: &mut Vec<PathBuf>,
) {
    let mut rest = text;
    while let Some(d) = rest.find("<dir") {
        if let Some(c) = rest.find("<!--").filter(|&c| c < d) {
            // A comment starts first: go on after its end.
            match rest[c..].find("-->") {
                Some(e) => rest = &rest[c + e + 3..],
                None => return,
            }
            continue;
        }
        rest = &rest[d + 4..];
        // "<dir>" or "<dir attr...>", but not another tag like "<directory>".
        if !rest.starts_with(|ch: char| ch == '>' || ch.is_ascii_whitespace()) {
            continue;
        }
        let Some(gt) = rest.find('>') else { return };
        let attrs = &rest[..gt];
        rest = &rest[gt + 1..];
        if attrs.ends_with('/') {
            continue;
        }
        let Some(end) = rest.find("</dir>") else { return };
        let value = rest[..end].trim();
        rest = &rest[end + 6..];
        if value.is_empty() || value.contains('<') {
            continue;
        }
        let path = match attr(attrs, "prefix") {
            Some("xdg") => data_home.map(|d| d.join(value)),
            Some("relative") => conf_dir.map(|d| d.join(value)),
            _ => match value.strip_prefix('~') {
                Some(tail) => home.map(|h| h.join(tail.trim_start_matches('/'))),
                None => Some(PathBuf::from(value)),
            },
        };
        out.extend(path.filter(|p| p.is_absolute()));
    }
}

/// The value of `name="value"` (or with single quotes) in a tag's attributes.
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    loop {
        let at = rest.find(name)?;
        let before_ok = at == 0 || rest[..at].ends_with(|ch: char| ch.is_ascii_whitespace());
        rest = &rest[at + name.len()..];
        let tail = rest.trim_start();
        if !before_ok || !tail.starts_with('=') {
            continue;
        }
        let tail = tail[1..].trim_start();
        let quote = tail.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        let end = tail[1..].find(quote)?;
        return Some(&tail[1..1 + end]);
    }
}

// ---------------------------------------------------------------------------
// Windows.

/// TODO: ask DirectWrite (or the registry key
/// `SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`) for the installed
/// fonts. For now only the two font folders are listed.
#[cfg(windows)]
fn raw_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    dirs.extend(env_dir("WINDIR").or_else(|| env_dir("SystemRoot")).map(|d| d.join("Fonts")));
    dirs.extend(env_dir("LOCALAPPDATA").map(|d| d.join("Microsoft").join("Windows").join("Fonts")));
    dirs
}

// ---------------------------------------------------------------------------
// macOS.

/// TODO: ask CoreText (`CTFontManagerCopyAvailableFontURLs`) for the
/// installed fonts. For now only the three font folders are listed.
#[cfg(target_os = "macos")]
fn raw_font_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/System/Library/Fonts"), PathBuf::from("/Library/Fonts")];
    dirs.extend(home().map(|h| h.join("Library/Fonts")));
    dirs
}

// ---------------------------------------------------------------------------
// iOS and iPadOS.

/// The system's fonts are in folders under `/System/Library/Fonts`
/// (`Core`, `CoreAddition` with Apple Color Emoji, `LanguageSupport`, ...;
/// the scan is recursive). Apps may read them. In the simulator they are
/// under the simulated system's root (`IPHONE_SIMULATOR_ROOT`), not the
/// Mac's. Fonts an app brings are its own files (`Ui::add_font`).
#[cfg(target_os = "ios")]
fn raw_font_dirs() -> Vec<PathBuf> {
    let root = env_dir("IPHONE_SIMULATOR_ROOT").unwrap_or_else(|| PathBuf::from("/"));
    vec![root.join("System/Library/Fonts")]
}

// ---------------------------------------------------------------------------
// Android.

/// The system's fonts (Roboto, Noto for the other scripts, Noto Color
/// Emoji) and the device maker's.
#[cfg(target_os = "android")]
fn raw_font_dirs() -> Vec<PathBuf> {
    vec![PathBuf::from("/system/fonts"), PathBuf::from("/product/fonts")]
}

// ---------------------------------------------------------------------------
// Any other system: no known font folders.

#[cfg(not(any(unix, windows)))]
fn raw_font_dirs() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(all(test, unix, not(target_vendor = "apple"), not(target_os = "android")))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn fontconfig_dirs() {
        let text = r#"<?xml version="1.0"?>
<fontconfig>
  <dir>/usr/share/fonts</dir>
  <!-- <dir>/commented/out</dir>
       <dir>/also/out</dir> -->
  <dir prefix="xdg">fonts</dir>
  <dir prefix='relative'>sub</dir>
  <dir>~/.fonts</dir>
  <dir prefix="cwd">not/absolute</dir>
  <dir >
    /opt/fonts
  </dir>
  <cachedir>/var/cache/fontconfig</cachedir>
  <directory>/not/a/dir/tag</directory>
</fontconfig>"#;
        let mut out = Vec::new();
        let (conf, home, data) = (Path::new("/etc/fonts"), Path::new("/home/u"), Path::new("/home/u/.local/share"));
        conf_dirs(text, Some(conf), Some(home), Some(data), &mut out);
        let want = ["/usr/share/fonts", "/home/u/.local/share/fonts", "/etc/fonts/sub", "/home/u/.fonts", "/opt/fonts"];
        assert_eq!(out, want.map(PathBuf::from));
        // Cut short anywhere: no panic.
        for n in 0..text.len() {
            conf_dirs(&text[..n], None, None, None, &mut Vec::new());
        }
    }
}
