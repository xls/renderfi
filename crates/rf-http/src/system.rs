//! Picks the OS https stack for this target.
//!
//! Each stack has the same two functions:
//! - `get(req, url, max_redirects, deadline)`: fetches `url` (http or
//!   https), follows up to `max_redirects` redirects, and returns the final
//!   response whatever its status.
//! - `name()`: the stack's name, or why there is none.

#[cfg(rf_curl)]
#[path = "curl.rs"]
mod imp;

#[cfg(target_vendor = "apple")]
#[path = "apple.rs"]
mod imp;

#[cfg(windows)]
#[path = "windows.rs"]
mod imp;

pub use imp::{get, name};

/// Targets without a stack.
#[cfg(not(any(rf_curl, target_vendor = "apple", windows)))]
mod imp {
    use crate::{Error, Request, Response};
    use rf_util::time::Instant;

    #[cfg(target_os = "android")]
    const WHY: &str = "https on Android: use an app fetcher for now (JNI HttpURLConnection later)";
    #[cfg(not(target_os = "android"))]
    const WHY: &str = "https needs libcurl, and this build has none (feature no-curl, or no curl feature)";

    pub fn get(_: &Request, _: &str, _: u32, _: Instant) -> Result<Response, Error> {
        Err(Error::Unsupported(WHY.into()))
    }

    pub fn name() -> Result<&'static str, String> {
        Err(WHY.into())
    }
}
