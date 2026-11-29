//! The pure part of the dark mode of the system UI on Windows: which mode
//! to ask for, and which Windows builds know it. The calls are in
//! `backend/windows/darkmode.rs`. It is here so that it is tested on every
//! system.

#![cfg_attr(not(windows), allow(dead_code))]

/// The values of `PreferredAppMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    /// Dark when the system setting is dark.
    // 0 is "default" (light): we never ask for it.
    AllowDark = 1,
    ForceDark = 2,
    ForceLight = 3,
}

/// The first Windows build (10 version 1809) with the ordinal 135.
const FIRST_BUILD: u32 = 17763;
/// The first Windows build (10 version 1903) where the ordinal 135 takes
/// a mode and not a `BOOL`.
const MODE_BUILD: u32 = 18362;

/// The mode for the app's color scheme: `None` follows the system.
pub fn mode_for(scheme: Option<bool>) -> AppMode {
    match scheme {
        None => AppMode::AllowDark,
        Some(true) => AppMode::ForceDark,
        Some(false) => AppMode::ForceLight,
    }
}

/// Whether this build has the ordinal 135 at all.
pub fn supported(build: u32) -> bool {
    build >= FIRST_BUILD
}

/// The value to pass to the ordinal 135 on `build`. Version 1809 knows
/// only "allow" (1) and "do not allow" (0).
pub fn argument(build: u32, mode: AppMode) -> i32 {
    if build >= MODE_BUILD {
        mode as i32
    } else {
        i32::from(mode == AppMode::AllowDark || mode == AppMode::ForceDark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_follows_the_scheme() {
        assert_eq!(mode_for(None), AppMode::AllowDark);
        assert_eq!(mode_for(Some(true)), AppMode::ForceDark);
        assert_eq!(mode_for(Some(false)), AppMode::ForceLight);
    }

    #[test]
    fn build_numbers() {
        assert!(!supported(17134));
        assert!(supported(17763));
        assert!(supported(22631));
    }

    #[test]
    fn version_1809_takes_only_a_bool() {
        assert_eq!(argument(17763, AppMode::AllowDark), 1);
        assert_eq!(argument(17763, AppMode::ForceLight), 0);
        assert_eq!(argument(19045, AppMode::ForceLight), 3);
        assert_eq!(argument(22631, AppMode::AllowDark), 1);
    }
}
