//! The manifest of a renderfi plugin: a small text file `<name>.rfplugin`
//! next to the plugin's library. The library (rf-capi), the language
//! server and rf-gen read it with this one parser.
//!
//! ```text
//! # a renderfi plugin
//! name gauge
//! version 0.1.0
//! library gauge
//! widgets plugin-gauge
//! providers text:Gauge Digits, image:pgm
//! spec gauge.rfspec
//! ```
//!
//! One `key value` per line; `#` starts a comment. `name` is required: it
//! is a C identifier, and the entry of the plugin is
//! `rf_plugin_<name>_install`. `library` is the base name of the library
//! file (`libgauge.so`, `gauge.dll`, `libgauge.dylib`) or a file name with
//! its extension; without it the name is used. `widgets` and `providers`
//! are lists separated by commas, for tools. `spec` is the plugin's
//! `.rfspec`, for rf-gen. `uninstall yes` says the plugin has an exit
//! (`rf_plugin_<name>_uninstall`), for the table of static plugins.

use std::path::{Path, PathBuf};

/// A parsed manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// As written (a base name or a file name).
    pub library: String,
    pub widgets: Vec<String>,
    pub providers: Vec<String>,
    /// The plugin's spec, as written (relative to the manifest's folder).
    pub spec: String,
    /// The plugin has an exit (`rf_plugin_<name>_uninstall`): `uninstall yes`.
    pub uninstall: bool,
    /// The folder of the manifest file (empty when parsed from text).
    pub folder: PathBuf,
}

/// The file extension of manifests.
pub const EXTENSION: &str = "rfplugin";

impl Manifest {
    /// Parse the text of a manifest. The error names the line.
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let mut m = Manifest::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once(char::is_whitespace).map_or((line, ""), |(k, v)| (k, v.trim()));
            let list = |v: &str| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
            match key {
                "name" => m.name = value.to_string(),
                "version" => m.version = value.to_string(),
                "library" => m.library = value.to_string(),
                "widgets" => m.widgets = list(value),
                "providers" => m.providers = list(value),
                "spec" => m.spec = value.to_string(),
                "uninstall" => {
                    m.uninstall = match value {
                        "yes" => true,
                        "no" => false,
                        _ => return Err(format!("line {}: uninstall is 'yes' or 'no', not '{value}'", i + 1)),
                    }
                }
                _ => return Err(format!("line {}: unknown key '{key}' (known: name, version, library, widgets, providers, spec, uninstall)", i + 1)),
            }
        }
        if m.name.is_empty() {
            return Err("the manifest has no 'name' line".into());
        }
        if !m.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || m.name.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("the name '{}' is not a C identifier (letters, digits and '_', not a digit first)", m.name));
        }
        if m.library.is_empty() {
            m.library = m.name.clone();
        }
        Ok(m)
    }

    /// Read and parse a manifest file. The error names the file.
    pub fn load(path: &Path) -> Result<Manifest, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut m = Manifest::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        m.folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Ok(m)
    }

    /// The symbol of the plugin's entry.
    pub fn entry(&self) -> String {
        format!("rf_plugin_{}_install", self.name)
    }

    /// The symbol of the plugin's exit (it may have none).
    pub fn exit(&self) -> String {
        format!("rf_plugin_{}_uninstall", self.name)
    }

    /// The path of the library file on this system.
    pub fn library_path(&self) -> PathBuf {
        let has_ext = Path::new(&self.library).extension().is_some_and(|e| matches!(e.to_str(), Some("so" | "dll" | "dylib")));
        let file = if has_ext {
            self.library.clone()
        } else if cfg!(windows) {
            format!("{}.dll", self.library)
        } else if cfg!(target_vendor = "apple") {
            format!("lib{}.dylib", self.library)
        } else {
            format!("lib{}.so", self.library)
        };
        self.folder.join(file)
    }

    /// The path of the plugin's spec, when it has one.
    pub fn spec_path(&self) -> Option<PathBuf> {
        (!self.spec.is_empty()).then(|| self.folder.join(&self.spec))
    }
}

/// The manifests of a folder and of its direct subfolders, sorted by
/// path; or the one file when `path` is a manifest.
pub fn find(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let is_manifest = |p: &Path| p.extension().is_some_and(|e| e == EXTENSION) && p.is_file();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let p = entry?.path();
        if is_manifest(&p) {
            out.push(p);
        } else if p.is_dir()
            && let Ok(inner) = std::fs::read_dir(&p)
        {
            out.extend(inner.flatten().map(|e| e.path()).filter(|q| is_manifest(q)));
        }
    }
    crate::sort::sort(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_a_manifest() {
        let m = Manifest::parse("# x\nname gauge\nversion 0.2.0 # comment\nwidgets plugin-gauge, plugin-dial\nproviders text:Gauge Digits, image:pgm\n").unwrap();
        assert_eq!(m.name, "gauge");
        assert_eq!(m.library, "gauge");
        assert_eq!(m.version, "0.2.0");
        assert_eq!(m.widgets, ["plugin-gauge", "plugin-dial"]);
        assert_eq!(m.providers, ["text:Gauge Digits", "image:pgm"]);
        assert_eq!(m.entry(), "rf_plugin_gauge_install");
        assert!(Manifest::parse("version 1").unwrap_err().contains("no 'name'"));
        assert!(Manifest::parse("name 9x").unwrap_err().contains("not a C identifier"));
        assert!(Manifest::parse("name a\ncolour red").unwrap_err().contains("line 2"));
        let lib = Manifest::parse("name a\nlibrary b.so").unwrap().library_path();
        assert_eq!(lib, Path::new("b.so"));
    }
}
