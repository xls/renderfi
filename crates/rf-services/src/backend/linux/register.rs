//! Linux: URL schemes and file types with a `.desktop` file,
//! `mimeapps.list` and a shared-mime-info package (see `crate::register`).

use crate::{Error, Registration};
use std::path::{Path, PathBuf};

const DEFAULTS: &str = "[Default Applications]";

fn home_dir(var: &str, fallback: &str) -> Result<PathBuf, Error> {
    if let Some(d) = std::env::var_os(var).filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).ok_or_else(|| Error("HOME is not set".into()))?;
    Ok(Path::new(&home).join(fallback))
}

pub(crate) fn run(r: &Registration, install: bool) -> Result<(), Error> {
    let data = match &r.data_home {
        Some(d) => d.clone(),
        None => home_dir("XDG_DATA_HOME", ".local/share")?,
    };
    let config = match &r.config_home {
        Some(d) => d.clone(),
        None => home_dir("XDG_CONFIG_HOME", ".config")?,
    };
    let desktop_name = format!("{}.desktop", r.app_id);
    let apps = data.join("applications");
    let desktop = apps.join(&desktop_name);
    let mime_dir = data.join("mime");
    let package = mime_dir.join("packages").join(format!("{}.xml", r.app_id));
    let types = mime_types(r);
    if install {
        std::fs::create_dir_all(&apps)?;
        write_atomic(&desktop, &desktop_file(r, &types)?)?;
        if !r.file_types.is_empty() {
            std::fs::create_dir_all(package.parent().unwrap())?;
            write_atomic(&package, &mime_package(r))?;
        }
    } else {
        remove(&desktop)?;
        remove(&package)?;
    }
    std::fs::create_dir_all(&config)?;
    let list = config.join("mimeapps.list");
    let old = match std::fs::read_to_string(&list) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let new = mimeapps(&old, &types, &desktop_name, install);
    if new != old {
        write_atomic(&list, &new)?;
    }
    if r.refresh {
        refresh("update-desktop-database", &apps);
        if !r.file_types.is_empty() {
            refresh("update-mime-database", &mime_dir);
        }
    }
    Ok(())
}

/// The MIME types the app handles: `x-scheme-handler/<scheme>` for each
/// scheme, and the file types.
fn mime_types(r: &Registration) -> Vec<String> {
    r.schemes.iter().map(|s| format!("x-scheme-handler/{}", s.to_ascii_lowercase())).chain(r.file_types.iter().map(|t| t.mime.clone())).collect()
}

fn remove(p: &Path) -> Result<(), Error> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Writes a new file next to the old one and renames it over, so a reader
/// never sees half a file.
fn write_atomic(p: &Path, text: &str) -> Result<(), Error> {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Runs a cache tool if it is installed; it is only an optimisation.
fn refresh(tool: &str, dir: &Path) {
    use std::process::{Command, Stdio};
    let _ = Command::new(tool).arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// A value without line breaks or other control characters.
fn plain(what: &str, s: &str) -> Result<String, Error> {
    if s.chars().any(char::is_control) {
        return Err(Error(format!("the {what} has control characters")));
    }
    Ok(s.to_string())
}

/// One `Exec` argument: quoted, with `"`, `` ` ``, `$` and `\` escaped and
/// `%` doubled; then `\` doubled again, because `Exec` is a string value.
fn exec_arg(s: &str) -> String {
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                q.push('\\');
                q.push(c);
            }
            '%' => q.push_str("%%"),
            c => q.push(c),
        }
    }
    q.push('"');
    q.replace('\\', "\\\\")
}

fn desktop_file(r: &Registration, types: &[String]) -> Result<String, Error> {
    let exe = r.program()?;
    let exe = plain("program path", &exe.to_string_lossy())?;
    let mut s = String::from("[Desktop Entry]\nType=Application\n");
    s += &format!("Name={}\n", plain("name", &r.name)?);
    s += &format!("Exec={} %U\n", exec_arg(&exe));
    if !r.icon.is_empty() {
        s += &format!("Icon={}\n", plain("icon", &r.icon)?);
    }
    s += "Terminal=false\n";
    if !types.is_empty() {
        s += &format!("MimeType={};\n", types.join(";"));
    }
    Ok(s)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn mime_package(r: &Registration) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n");
    for t in &r.file_types {
        s += &format!("  <mime-type type=\"{}\">\n", xml_escape(&t.mime));
        if !t.description.is_empty() {
            s += &format!("    <comment>{}</comment>\n", xml_escape(&t.description));
        }
        for e in &t.extensions {
            s += &format!("    <glob pattern=\"*.{}\"/>\n", xml_escape(e));
        }
        s += "  </mime-type>\n";
    }
    s + "</mime-info>\n"
}

/// `mimeapps.list` with the app as the default for `types` (install), or
/// without it (uninstall). Everything else is kept as it was.
fn mimeapps(old: &str, types: &[String], desktop: &str, install: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_defaults = false;
    let mut seen_defaults = false;
    let flush = |out: &mut Vec<String>| {
        if install {
            // the section's last key line, so blank lines stay between sections
            let at = out.iter().rposition(|l| !l.trim().is_empty()).map_or(out.len(), |i| i + 1);
            out.splice(at..at, types.iter().map(|t| format!("{t}={desktop};")));
        }
    };
    for line in old.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_defaults {
                flush(&mut out);
            }
            in_defaults = t == DEFAULTS;
            seen_defaults |= in_defaults;
            out.push(line.to_string());
            continue;
        }
        if in_defaults
            && let Some((key, value)) = t.split_once('=')
            && types.iter().any(|ty| ty == key.trim())
        {
            // drop our entry from the list; install puts it first again
            let rest: Vec<&str> = value.split(';').map(str::trim).filter(|v| !v.is_empty() && *v != desktop).collect();
            if install || rest.is_empty() {
                continue;
            }
            out.push(format!("{}={};", key.trim(), rest.join(";")));
            continue;
        }
        out.push(line.to_string());
    }
    if in_defaults {
        flush(&mut out);
    } else if install && !seen_defaults && !types.is_empty() {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(DEFAULTS.into());
        flush(&mut out);
    }
    let mut s = out.join("\n");
    if !s.is_empty() {
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_arguments_are_quoted() {
        assert_eq!(exec_arg("/usr/bin/app"), "\"/usr/bin/app\"");
        assert_eq!(exec_arg("/a b/$x\"y`%"), "\"/a b/\\\\$x\\\\\"y\\\\`%%\"");
        assert_eq!(exec_arg("/a\\b"), "\"/a\\\\\\\\b\"");
    }

    #[test]
    fn mimeapps_keeps_other_entries() {
        let types = vec!["x-scheme-handler/notes".to_string()];
        let old = "[Added Associations]\ntext/plain=gedit.desktop;\n\n[Default Applications]\nx-scheme-handler/notes=other.desktop;\ntext/html=firefox.desktop;\n";
        let new = mimeapps(old, &types, "org.example.Notes.desktop", true);
        assert_eq!(new, "[Added Associations]\ntext/plain=gedit.desktop;\n\n[Default Applications]\ntext/html=firefox.desktop;\nx-scheme-handler/notes=org.example.Notes.desktop;\n");
        // again: the same
        assert_eq!(mimeapps(&new, &types, "org.example.Notes.desktop", true), new);
        let back = mimeapps(&new, &types, "org.example.Notes.desktop", false);
        assert_eq!(back, "[Added Associations]\ntext/plain=gedit.desktop;\n\n[Default Applications]\ntext/html=firefox.desktop;\n");
        // a list with our entry and others keeps the others
        let shared = "[Default Applications]\nx-scheme-handler/notes=org.example.Notes.desktop;b.desktop;\n";
        assert_eq!(mimeapps(shared, &types, "org.example.Notes.desktop", false), "[Default Applications]\nx-scheme-handler/notes=b.desktop;\n");
        // no section yet, and a section followed by another one
        assert_eq!(mimeapps("", &types, "a.desktop", true), "[Default Applications]\nx-scheme-handler/notes=a.desktop;\n");
        assert_eq!(mimeapps("[Default Applications]\nx=y\n\n[Other]\nk=v\n", &types, "a.desktop", true), "[Default Applications]\nx=y\nx-scheme-handler/notes=a.desktop;\n\n[Other]\nk=v\n");
    }
}
