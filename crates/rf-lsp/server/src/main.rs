//! `rfml-language-server`: code completion, hover docs and color values
//! for RFML markup and CSS in any editor that speaks the Language Server
//! Protocol (VS Code, Neovim, Helix, Zed...). It talks on stdin and stdout.
//!
//! The answers come from a `Ui` with the widgets of rf-widgets: the same
//! registry an app has. The `Ui` is the one of a C context, so the server
//! loads plugin libraries into it like an app does (`--plugins`): the
//! widgets of the plugins complete without the app running. When a plugin's
//! library file changes, the server loads it again before the next request.
//! An app with widgets of its own serves its own registry with
//! `rf_lsp::serve::run`.

use renderfi::Ui;
use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const USAGE: &str = "rfml-language-server [--assets DIR] [--components FILE]... [--css FILE]... [--plugins PATH]... [--plugin-list FILE]...

A language server for RFML markup and CSS, on stdin and stdout.

  --assets DIR        the asset folder: image, font, markup and CSS paths
                      complete from it (default: the workspace folder)
  --components FILE   a markup file with <component> definitions: they
                      complete as tags
  --css FILE          a stylesheet: its variables, classes and parts complete
  --plugins PATH      a folder of plugins (each *.rfplugin manifest in it and in
                      its direct subfolders) or one manifest: the plugins are
                      loaded, and their widgets complete; a library file that
                      changes is loaded again
  --plugin-list FILE  a text file with one plugin folder or manifest per line
                      (relative to the file; '#' starts a comment)
  --stdio             accepted and ignored (stdin and stdout are the only way)";

fn fail(message: &str) -> ! {
    eprintln!("rfml-language-server: {message}");
    std::process::exit(2)
}

/// The context the server answers from, and the plugin libraries it watches.
struct State {
    context: RfContext,
    /// (plugin name, library file, its time when it was loaded)
    watched: Vec<(String, PathBuf, Option<SystemTime>)>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl State {
    fn ui(&mut self) -> &mut Ui {
        // SAFETY: the reference is used for one request, between C calls
        unsafe { context_ui(self.context) }.expect("the context of the language server")
    }

    /// The text of the last error of this thread.
    fn error(&self) -> String {
        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
        unsafe { rfGetLastError(self.context, &mut p, &mut n) };
        if p.is_null() { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).into_owned() }
    }

    /// Print the diagnostics of the library (plugins that did not load).
    fn log_diagnostics(&self) {
        let mut d: RfDiagnostic = unsafe { std::mem::zeroed() };
        while unsafe { rfNextDiagnostic(self.context, &mut d) } == RF_SUCCESS {
            let text = unsafe { std::slice::from_raw_parts(d.message as *const u8, d.messageLength) };
            eprintln!("rfml-language-server: {}", String::from_utf8_lossy(text));
        }
    }

    // region: load-plugins
    /// Load the plugins of a folder or a manifest, and watch their files.
    fn load_plugins(&mut self, path: &str) {
        let mut info: RfPluginLoadInfo = unsafe { std::mem::zeroed() };
        info.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
        (info.path, info.pathLength) = (path.as_ptr() as *const c_char, path.len());
        // a copy of each library: the plugin can be built again while the server runs
        info.flags = RF_PLUGIN_LOAD_COPY_BIT;
        let mut loaded = 0;
        if unsafe { rfLoadPlugins(self.context, &info, &mut loaded) } < 0 {
            eprintln!("rfml-language-server: the plugins of {path}: {}", self.error());
        }
        self.log_diagnostics();
        eprintln!("rfml-language-server: {loaded} plugins from {path}");
        self.watch();
    }
    // endregion

    /// Watch the library file of every plugin that is loaded.
    fn watch(&mut self) {
        let mut count = 0;
        unsafe { rfEnumeratePlugins(self.context, &mut count, std::ptr::null_mut()) };
        let mut states: Vec<RfPluginState> = vec![unsafe { std::mem::zeroed() }; count as usize];
        unsafe { rfEnumeratePlugins(self.context, &mut count, states.as_mut_ptr()) };
        let text = |p: *const c_char, n: usize| if p.is_null() { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).into_owned() };
        for s in &states[..count as usize] {
            let (name, manifest) = (text(s.name, s.nameLength), text(s.path, s.pathLength));
            if manifest.is_empty() || self.watched.iter().any(|w| w.0 == name) {
                continue;
            }
            if let Ok(m) = rf_util::plugin::Manifest::load(Path::new(&manifest)) {
                let library = m.library_path();
                let time = modified(&library);
                self.watched.push((name, library, time));
            }
        }
    }

    /// Before a request: load again the plugins whose library changed. A
    /// new property of a widget completes at once.
    fn reload_changed(&mut self) {
        for i in 0..self.watched.len() {
            let now = modified(&self.watched[i].1);
            if now.is_none() || now == self.watched[i].2 {
                continue;
            }
            self.watched[i].2 = now;
            let name = self.watched[i].0.clone();
            if unsafe { rfReloadPlugin(self.context, name.as_ptr() as *const c_char, name.len()) } < 0 {
                eprintln!("rfml-language-server: the plugin {name} did not reload: {}", self.error());
            } else {
                eprintln!("rfml-language-server: reloaded the plugin {name}");
            }
        }
    }
}

/// The lines of a plugin list: folders or manifests, relative to the list.
fn plugin_list(path: &str) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let base = Path::new(path).parent().unwrap_or(Path::new(""));
    text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty()).map(|l| base.join(l).display().to_string()).collect()
}

fn main() {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut context: RfContext = std::ptr::null_mut();
    if unsafe { rfCreateContext(&ci, &mut context) } < 0 {
        fail("cannot make a context");
    }
    let mut state = State { context, watched: Vec::new() };
    if unsafe { rfEnableWidgets(context) } < 0 {
        fail(&format!("the widgets: {}", state.error()));
    }
    let mut plugins = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(&format!("{arg} needs a value")));
        match arg.as_str() {
            "--assets" => state.ui().set_assets(renderfi::DirAssets::new(value())),
            "--components" => {
                let path = value();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
                if let Err(errors) = state.ui().load_components(&text) {
                    fail(&format!("{path}: {}", errors.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; ")));
                }
            }
            "--css" => {
                let path = value();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
                if let Err(errors) = state.ui().set_stylesheet(&path, &text) {
                    fail(&format!("{path}: {}", errors.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; ")));
                }
            }
            "--plugins" => plugins.push(value()),
            "--plugin-list" => plugins.extend(plugin_list(&value())),
            "--stdio" => {}
            "--help" | "-h" => {
                println!("{USAGE}");
                return;
            }
            other => fail(&format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    for path in &plugins {
        state.load_plugins(path);
    }
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let clean = rf_lsp::serve::run_with(&mut state, State::ui, State::reload_changed, &mut stdin.lock(), &mut stdout.lock());
    unsafe { rfDestroyContext(context) };
    std::process::exit(if matches!(clean, Ok(true)) { 0 } else { 1 });
}
