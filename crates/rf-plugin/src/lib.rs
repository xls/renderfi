//! Write a renderfi plugin in Rust.
//!
//! A plugin is one crate, built in one of two ways from the same code:
//!
//! - **static**: a dependency of a Rust app (usually behind a Cargo
//!   feature). The app installs it with
//!   `rfInstallPlugin(ctx, &my_plugin::PLUGIN.info())`.
//! - **dynamic**: a `cdylib` in a folder with its `.rfplugin` manifest. The
//!   app loads the folder with `rfLoadPlugins`, and can hot reload it.
//!
//! The plugin calls the library through [`api`]: a table of every C
//! function, loaded through the `getProcAddress` its entry gets. So a
//! dynamic plugin has no renderfi code of its own and no link-time
//! dependency on the library, and the static one runs the same code.
//!
//! ```ignore
//! fn install(p: &rf_plugin::Plugin) -> Result<(), rf_plugin::abi::RfResult> {
//!     let (text, len) = rf_plugin::text("<box id='from-plugin'/>");
//!     let mut node = 0;
//!     rf_plugin::check(unsafe { (p.api.rfLoadMarkup)(p.context, text, len, &mut node) })?;
//!     Ok(())
//! }
//!
//! rf_plugin::plugin! { name: meter, version: "0.1.0", widgets: "plugin-meter", providers: "", install: install }
//! ```
//!
//! [`plugin!`] makes the entry `rf_plugin_<name>_install` (with the name
//! the manifest gives), catches panics at the C boundary, and makes
//! `PLUGIN` for the static way. docs/guide/plugins.md has the whole story.

pub mod abi;

use abi::*;
use std::ffi::c_char;
use std::sync::OnceLock;

static API: OnceLock<Api> = OnceLock::new();

/// The functions of the library that loaded the plugin. Valid once the
/// plugin's entry ran ([`plugin!`] loads them first).
pub fn api() -> &'static Api {
    API.get().expect("rf_plugin::api() was called before the plugin's entry ran")
}

/// What a plugin's entry sees.
pub struct Plugin<'a> {
    pub context: RfContext,
    /// The plugin's owner: what it registers belongs to it.
    pub owner: RfOwner,
    /// The plugin's name, from its manifest.
    pub name: &'a str,
    /// The folder of the manifest ("" for a plugin linked into the app).
    pub folder: &'a str,
    /// A hot reload: find what the plugin made before, register again.
    pub reload: bool,
    /// The library's functions.
    pub api: &'static Api,
}

/// A text as the C API takes it: a pointer and a length.
pub fn text(s: &str) -> (*const c_char, usize) {
    (s.as_ptr() as *const c_char, s.len())
}

/// A negative result as an error.
pub fn check(r: RfResult) -> Result<RfResult, RfResult> {
    if r < 0 { Err(r) } else { Ok(r) }
}

/// Run an entry: load the table, then `f` with the plugin's view. A panic
/// becomes `RF_ERROR_INTERNAL` (it must not cross the C boundary).
///
/// # Safety
///
/// `context` is the `RfPluginContext` the library gave the entry.
#[doc(hidden)]
pub unsafe fn run(context: *const RfPluginContext, f: fn(&Plugin) -> Result<(), RfResult>) -> RfResult {
    unsafe { enter(context, f) }
}

unsafe fn enter(context: *const RfPluginContext, f: impl FnOnce(&Plugin) -> Result<(), RfResult>) -> RfResult {
    let Some(c) = (unsafe { context.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
    let api = match API.get() {
        Some(a) => a,
        None => match unsafe { Api::load(c.getProcAddress) } {
            Some(a) => API.get_or_init(|| a),
            None => return RF_ERROR_INCOMPATIBLE_VERSION,
        },
    };
    let str_of = |p: *const c_char, n: usize| if p.is_null() || n == 0 { "" } else { std::str::from_utf8(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).unwrap_or("") };
    let plugin = Plugin { context: c.context, owner: c.owner, name: str_of(c.name, c.nameLength), folder: str_of(c.folder, c.folderLength), reload: c.reload != 0, api };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&plugin))) {
        Ok(Ok(())) => RF_SUCCESS,
        Ok(Err(r)) => r.min(-1),
        Err(_) => RF_ERROR_INTERNAL,
    }
}

/// Run an exit; a panic is dropped.
///
/// # Safety
///
/// As [`run`].
#[doc(hidden)]
pub unsafe fn run_exit(context: *const RfPluginContext, f: fn(&Plugin)) {
    let _ = unsafe {
        enter(context, |p| {
            f(p);
            Ok(())
        })
    };
}

/// A plugin linked into the app: what `rfInstallPlugin` takes.
pub struct Static {
    pub name: &'static str,
    pub version: &'static str,
    pub widgets: &'static str,
    pub providers: &'static str,
    pub install: unsafe extern "C" fn(*const RfPluginContext) -> RfResult,
    pub uninstall: RfPluginUninstallFn,
}

impl Static {
    /// The info for `rfInstallPlugin`.
    #[allow(non_snake_case)]
    pub fn info(&self) -> RfPluginInfo {
        let (name, nameLength) = text(self.name);
        let (version, versionLength) = text(self.version);
        let (widgets, widgetsLength) = text(self.widgets);
        let (providers, providersLength) = text(self.providers);
        RfPluginInfo {
            sType: RF_STRUCTURE_TYPE_PLUGIN_INFO,
            pNext: std::ptr::null(),
            name,
            nameLength,
            version,
            versionLength,
            widgets,
            widgetsLength,
            providers,
            providersLength,
            install: Some(self.install),
            uninstall: self.uninstall,
        }
    }
}

/// Make the entry of a plugin (`rf_plugin_<name>_install`, and
/// `rf_plugin_<name>_uninstall` when `uninstall` is given) and its
/// `PLUGIN` for the static way. `install` is a
/// `fn(&Plugin) -> Result<(), RfResult>`, `uninstall` a `fn(&Plugin)`.
#[macro_export]
macro_rules! plugin {
    (name: $name:ident, version: $version:literal, widgets: $widgets:literal, providers: $providers:literal, install: $install:path, uninstall: $uninstall:path $(,)?) => {
        $crate::plugin!(@entry $name, $install);
        #[unsafe(export_name = concat!("rf_plugin_", stringify!($name), "_uninstall"))]
        pub unsafe extern "C" fn __rf_plugin_uninstall(c: *const $crate::abi::RfPluginContext) {
            unsafe { $crate::run_exit(c, $uninstall) }
        }
        /// This plugin, for apps that link it in (`rfInstallPlugin(ctx, &PLUGIN.info())`).
        pub static PLUGIN: $crate::Static = $crate::Static { name: stringify!($name), version: $version, widgets: $widgets, providers: $providers, install: __rf_plugin_install, uninstall: Some(__rf_plugin_uninstall) };
    };
    (name: $name:ident, version: $version:literal, widgets: $widgets:literal, providers: $providers:literal, install: $install:path $(,)?) => {
        $crate::plugin!(@entry $name, $install);
        /// This plugin, for apps that link it in (`rfInstallPlugin(ctx, &PLUGIN.info())`).
        pub static PLUGIN: $crate::Static = $crate::Static { name: stringify!($name), version: $version, widgets: $widgets, providers: $providers, install: __rf_plugin_install, uninstall: None };
    };
    (@entry $name:ident, $install:path) => {
        #[unsafe(export_name = concat!("rf_plugin_", stringify!($name), "_install"))]
        pub unsafe extern "C" fn __rf_plugin_install(c: *const $crate::abi::RfPluginContext) -> $crate::abi::RfResult {
            unsafe { $crate::run(c, $install) }
        }
    };
}
