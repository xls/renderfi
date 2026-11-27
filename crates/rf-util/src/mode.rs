//! [`Mode`]: how an app runs.

/// How an app runs: for users, for the developer, or inside an editor.
/// Apps, styles (`@media (renderfi-mode: ...)`), markup (`debug-only`,
/// `editor-only`) and widgets ask for it. Debug includes the editor: an
/// app that is being edited also has its debug tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Mode {
    /// For users: no debug tools, no editor parts.
    #[default]
    Release = 0,
    /// For the developer: the inspector and other debug tools are on.
    Debug = 1,
    /// Inside an editor (a layout editor shows and changes the app).
    Editor = 2,
}

impl Mode {
    /// True in debug and editor mode.
    pub fn is_debug(self) -> bool {
        self != Mode::Release
    }

    /// True in editor mode only.
    pub fn is_editor(self) -> bool {
        self == Mode::Editor
    }

    /// `release`, `debug` or `editor`.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Release => "release",
            Mode::Debug => "debug",
            Mode::Editor => "editor",
        }
    }

    /// From a name as [`Mode::name`] gives it (any case).
    pub fn parse(name: &str) -> Option<Mode> {
        [Mode::Release, Mode::Debug, Mode::Editor].into_iter().find(|m| name.trim().eq_ignore_ascii_case(m.name()))
    }

    /// Does the mode fit a wanted one? `debug` fits debug and editor mode,
    /// `release` fits only release, `editor` only the editor. This is the
    /// rule of `@media (renderfi-mode: ...)`, `debug-only` and `editor-only`.
    pub fn fits(self, wanted: Mode) -> bool {
        match wanted {
            Mode::Release => self == Mode::Release,
            Mode::Debug => self.is_debug(),
            Mode::Editor => self.is_editor(),
        }
    }

    /// The mode a process starts in: the environment variable `RF_MODE`
    /// (`release`, `debug` or `editor`), else the mode of the build
    /// profile. Pass `cfg!(debug_assertions)` so that the caller's own
    /// profile counts: debug with `cargo build`, release with `--release`.
    pub fn from_env(debug_assertions: bool) -> Mode {
        let build = if debug_assertions { Mode::Debug } else { Mode::Release };
        std::env::var("RF_MODE").ok().and_then(|v| Mode::parse(&v)).unwrap_or(build)
    }
}

#[cfg(test)]
mod tests {
    use super::Mode;

    #[test]
    fn queries() {
        assert!(!Mode::Release.is_debug() && Mode::Debug.is_debug() && Mode::Editor.is_debug());
        assert!(Mode::Editor.is_editor() && !Mode::Debug.is_editor());
        assert!(Mode::Editor.fits(Mode::Debug) && !Mode::Debug.fits(Mode::Editor) && !Mode::Debug.fits(Mode::Release));
        assert_eq!(Mode::parse(" Editor "), Some(Mode::Editor));
        assert_eq!(Mode::parse("fast"), None);
    }
}
