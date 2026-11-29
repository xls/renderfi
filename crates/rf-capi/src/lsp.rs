//! The C API of `rf-lsp`: language servers for code editor nodes. One
//! client per context (owner thread only). `rfCodeEditorNextEvent` gives
//! each event it hands out to the client too, and `rfUpdate` applies the
//! servers' answers ([`update`]).

use crate::code::with_editor;
use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::{NodeId, Ui};
use rf_lsp::{Config, Lsp};
use rf_widgets::code::CodeEvent;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::path::Path;

/// A client and the status text handed out last.
struct Client {
    lsp: Lsp,
    status: String,
}

thread_local! {
    static CLIENTS: RefCell<HashMap<usize, Client>> = RefCell::new(HashMap::new());
}

fn with_client<R>(context: RfContext, f: impl FnOnce(&mut Client) -> R) -> R {
    CLIENTS.with(|c| f(c.borrow_mut().entry(context as usize).or_insert_with(|| Client { lsp: Lsp::new(Config::defaults()), status: String::new() })))
}

/// rfUpdate: take the servers' answers. Messages for the user go to stderr
/// (the C API has no event for them yet).
pub(crate) fn update(context: RfContext, ui: &mut Ui) {
    CLIENTS.with(|c| {
        if let Some(client) = c.borrow_mut().get_mut(&(context as usize)) {
            client.lsp.update(ui);
            for e in client.lsp.take_events() {
                if let rf_lsp::LspEvent::Message { text, .. } = e {
                    eprintln!("renderfi: {text}");
                }
            }
        }
    });
}

/// rfCodeEditorNextEvent: the server sees what the app sees.
pub(crate) fn handle(context: RfContext, ui: &mut Ui, node: NodeId, event: &CodeEvent) {
    CLIENTS.with(|c| {
        if let Some(client) = c.borrow_mut().get_mut(&(context as usize))
            && client.lsp.serves(node)
        {
            client.lsp.handle(ui, node, event);
        }
    });
}

/// rfDestroyContext: the servers stop.
pub(crate) fn forget(context: RfContext) {
    let gone = CLIENTS.with(|c| c.borrow_mut().remove(&(context as usize)));
    drop(gone);
}

/// The callback and its user data, sent to worker threads.
struct Wake(unsafe extern "C" fn(*mut c_void), usize);
// SAFETY: the C side promises the callback may run on any thread.
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLanguageServerConfigure(context: RfContext, configPath: *const c_char, configPathLength: usize, workspace: *const c_char, workspaceLength: usize) -> RfResult {
    guard(|| {
        let (Some(config_path), Some(ws)) = (unsafe { str_arg(configPath, configPathLength) }, unsafe { str_arg(workspace, workspaceLength) }) else {
            return RF_ERROR_INVALID_ARGUMENT;
        };
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let mut config = Config::defaults();
        let mut problems = Vec::new();
        if !config_path.is_empty() {
            match std::fs::read_to_string(config_path) {
                Ok(text) => {
                    if let Err(e) = config.merge(&text, true) {
                        problems.push(format!("{config_path}: {e}"));
                    }
                }
                Err(e) => return fail(RF_ERROR_IO, format!("{config_path}: {e}")),
            }
        }
        if !ws.is_empty() {
            config.merge_file(&Path::new(ws).join(rf_lsp::config::WORKSPACE_FILE), false, &mut problems);
        }
        with_client(context, |c| {
            c.lsp.shutdown();
            c.lsp.set_config(config);
            if !ws.is_empty() {
                c.lsp.add_folder(Path::new(ws));
            }
        });
        if problems.is_empty() { RF_SUCCESS } else { fail(RF_ERROR_INVALID_ARGUMENT, problems.join("\n")) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLanguageServerSetWakeCallback(context: RfContext, callback: RfWakeFn, userData: *mut c_void) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let wake = callback.map(|f| Wake(f, userData as usize));
        with_client(context, |c| match wake {
            Some(w) => c.lsp.set_wake_callback(move || unsafe { (w.0)(w.1 as *mut c_void) }),
            None => c.lsp.set_wake_callback(|| {}),
        });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorStartLanguageServer(context: RfContext, node: RfNode, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        let Some(path) = (unsafe { str_arg(path, pathLength) }).filter(|p| !p.is_empty()) else { return crate::bad_text("path") };
        with_editor(context, node, |ui, n| if with_client(context, |c| c.lsp.open(ui, n, Path::new(path))) { RF_SUCCESS } else { RF_EMPTY })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorStopLanguageServer(context: RfContext, node: RfNode) -> RfResult {
    guard(|| {
        with_editor(context, node, |_, n| {
            with_client(context, |c| {
                let had = c.lsp.serves(n);
                c.lsp.close(n);
                if had { RF_SUCCESS } else { RF_EMPTY }
            })
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorGetLanguageServerStatus(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        if pText.is_null() || pLength.is_null() {
            return crate::null_arg("pText or pLength");
        }
        with_editor(context, node, |_, n| {
            with_client(context, |c| {
                c.status = c.lsp.status_text(n);
                unsafe {
                    *pText = c.status.as_ptr() as *const c_char;
                    *pLength = c.status.len();
                }
            });
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRunLanguageServer(context: RfContext) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        // each message gets the UI anew: a script host's callback may run
        // in between (it borrows the UI through the context)
        fn ui_of(c: &mut RfContext) -> &mut Ui {
            unsafe { owner_ui(*c) }.map(|(_, ui)| ui).expect("the context of the language server")
        }
        let (input, output) = (std::io::stdin(), std::io::stdout());
        let mut c = context;
        match rf_lsp::serve::run_with(&mut c, ui_of, |_| {}, &mut input.lock(), &mut output.lock()) {
            Ok(true) => RF_SUCCESS,
            Ok(false) => fail(RF_ERROR_IO, "rfRunLanguageServer: the client ended the session without shutdown"),
            Err(e) => fail(RF_ERROR_IO, format!("rfRunLanguageServer: {e}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rfCodeEditorRegister, rfCreateContext, rfDestroyContext, rfLoadMarkup, rfSetRoot, rfUpdate};

    #[test]
    fn language_servers_from_c() {
        unsafe {
            let info = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
            let mut ctx: RfContext = std::ptr::null_mut();
            assert_eq!(rfCreateContext(&info, &mut ctx), RF_SUCCESS);
            assert_eq!(rfCodeEditorRegister(ctx), RF_SUCCESS);
            let src = r#"<box style="width: 400; height: 300"><code-editor id="ed" language="c" style="flex-grow: 1"/></box>"#;
            let mut root = 0;
            assert_eq!(rfLoadMarkup(ctx, src.as_ptr() as *const c_char, src.len(), &mut root), RF_SUCCESS);
            assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
            assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
            let ed = owner_ui(ctx).unwrap().1.find("ed").unwrap().0;
            let missing = "/no/such/lsp.toml";
            assert_eq!(rfLanguageServerConfigure(ctx, missing.as_ptr() as *const c_char, missing.len(), std::ptr::null(), 0), RF_ERROR_IO);
            // a config with every built-in server off: no server for C
            let dir = std::env::temp_dir().join(format!("rf-capi-lsp-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let config = dir.join("lsp.toml");
            let off: String = Config::defaults().servers.iter().map(|s| format!("[server.{}]\nenabled = false\n", s.name)).collect();
            std::fs::write(&config, off).unwrap();
            let cfg = config.to_str().unwrap();
            assert_eq!(rfLanguageServerConfigure(ctx, cfg.as_ptr() as *const c_char, cfg.len(), std::ptr::null(), 0), RF_SUCCESS);
            assert_eq!(rfLanguageServerSetWakeCallback(ctx, None, std::ptr::null_mut()), RF_SUCCESS);
            let file = dir.join("main.c");
            let f = file.to_str().unwrap();
            assert_eq!(rfCodeEditorStartLanguageServer(ctx, ed, f.as_ptr() as *const c_char, f.len()), RF_EMPTY);
            let (mut p, mut n) = (std::ptr::null(), 1);
            assert_eq!(rfCodeEditorGetLanguageServerStatus(ctx, ed, &mut p, &mut n), RF_SUCCESS);
            assert_eq!(n, 0);
            assert_eq!(rfCodeEditorStopLanguageServer(ctx, ed), RF_EMPTY);
            assert_eq!(rfCodeEditorStartLanguageServer(ctx, root, f.as_ptr() as *const c_char, f.len()), RF_ERROR_INVALID_HANDLE);
            assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
            rfDestroyContext(ctx);
        }
    }
}
