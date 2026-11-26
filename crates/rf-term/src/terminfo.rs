//! The terminal's identity: its terminfo entry (`rf-term`) and the
//! environment programs see.
//!
//! The entry is xterm-256color plus what rf-term does beyond it (see
//! `rf-term.terminfo`). It is not installed by itself: [`install`] runs
//! `tic` when the user asks for it (`vterm --install-terminfo`). Until
//! then the shell gets `TERM=xterm-256color`.

use std::io;
use std::path::{Path, PathBuf};

/// The entry's name, the value of `TERM` once it is installed.
pub const NAME: &str = "rf-term";
/// `TERM` when the entry is not installed.
pub const FALLBACK: &str = "xterm-256color";
/// The terminfo source.
pub const SOURCE: &str = include_str!("../rf-term.terminfo");

/// The folders terminfo entries are looked up in, as ncurses does:
/// `$TERMINFO`, `~/.terminfo`, `$TERMINFO_DIRS`, then the system folders.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(d) = std::env::var_os("TERMINFO") {
        dirs.push(PathBuf::from(d));
    }
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".terminfo"));
    }
    if let Some(list) = std::env::var_os("TERMINFO_DIRS") {
        dirs.extend(std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()));
    }
    for d in ["/etc/terminfo", "/lib/terminfo", "/usr/share/terminfo", "/usr/lib/terminfo", "/usr/local/share/terminfo"] {
        dirs.push(PathBuf::from(d));
    }
    dirs
}

/// True when the entry `name` is in one of `dirs` (as `x/name` or, on
/// macOS, `78/name`).
pub fn exists_in(name: &str, dirs: &[PathBuf]) -> bool {
    let Some(first) = name.bytes().next() else { return false };
    dirs.iter().any(|d| d.join((first as char).to_string()).join(name).is_file() || d.join(format!("{first:02x}")).join(name).is_file())
}

/// The `TERM` to give programs: `rf-term` when its entry is installed,
/// else `xterm-256color`.
pub fn term() -> &'static str {
    if exists_in(NAME, &search_dirs()) { NAME } else { FALLBACK }
}

/// Variables for the shell: `TERM` (see [`term`]), `COLORTERM=truecolor`,
/// and `TERM_PROGRAM` / `TERM_PROGRAM_VERSION` naming the app.
pub fn env(program: &str, version: &str) -> Vec<(String, String)> {
    vec![
        ("TERM".into(), term().into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), program.into()),
        ("TERM_PROGRAM_VERSION".into(), version.into()),
    ]
}

/// Compile the entry into `dir` (for a user: `~/.terminfo`) with `tic`.
pub fn install(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let src = std::env::temp_dir().join(format!("rf-term-{}.terminfo", std::process::id()));
    std::fs::write(&src, SOURCE)?;
    // no shell: the arguments go to tic as they are
    let out = std::process::Command::new("tic").arg("-x").arg("-o").arg(dir).arg(&src).output();
    let _ = std::fs::remove_file(&src);
    let out = out?;
    if !out.status.success() {
        return Err(io::Error::other(format!("tic failed: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    Ok(())
}

/// `~/.terminfo`.
pub fn user_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| Path::new(&h).join(".terminfo"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_with_tic_into_a_test_folder() {
        if std::process::Command::new("tic").arg("-V").output().is_err() {
            eprintln!("no tic: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("rf-term-terminfo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!exists_in(NAME, std::slice::from_ref(&dir)));
        install(&dir).expect("tic");
        assert!(exists_in(NAME, std::slice::from_ref(&dir)));
        // the capabilities are there
        let out = std::process::Command::new("infocmp").arg("-x").arg("-A").arg(&dir).arg(NAME).output();
        if let Ok(out) = out {
            let s = String::from_utf8_lossy(&out.stdout);
            for cap in ["Tc", "RGB", "Smulx=", "Setulc=", "Sync=", "BE=", "fe=", "kxIN=", "setaf="] {
                assert!(s.contains(cap), "{cap} missing in:\n{s}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn environment() {
        let env = env("vterm", "1.0");
        assert!(env.iter().any(|(k, v)| k == "COLORTERM" && v == "truecolor"));
        assert!(env.iter().any(|(k, v)| k == "TERM_PROGRAM" && v == "vterm"));
        assert!(env.iter().any(|(k, v)| k == "TERM" && (v == NAME || v == FALLBACK)));
    }
}
