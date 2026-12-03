//! [`HttpAssets`]: files from `http://` and `https://` URLs.
//!
//! Requests run on a few worker threads (they never block the Ui) through
//! rf-http: plain HTTP is built in on every platform; HTTPS uses the
//! system's stack (libcurl on Linux, NSURLSession on Apple, WinHTTP on
//! Windows, `HttpURLConnection` on Android). Apps with their own HTTP/TLS
//! stack implement an async [`super::AssetSource`] instead and pass it to
//! `Ui::set_url_source`.
//!
//! As in a browser, HTTPS connections are kept and used again (with
//! HTTP/2 where the system's stack has it), and files are kept in an HTTP
//! cache by the rules of their headers (`Cache-Control`, `ETag`,
//! `Last-Modified`): a picture that is still fresh needs no request at
//! all. The connections and the cache are those of the process: rf-net's
//! `fetch` uses the same ones. The cache is in memory; one call turns on
//! its disk store (`rf_http::cache::enable_disk("my-app")`).
//!
//! On the web the page's `fetch` does the work (`rf_http::web`): no
//! threads, and the browser's rules. There a path with no scheme is a URL
//! relative to the page, so `Ui::set_assets(HttpAssets::new())` loads the
//! app's asset files from the folder of the page. The timeout and the
//! redirect limit are the browser's.

use super::{AssetSink, AssetSource, FetchCheck};
use crate::pool::Pool;
use std::borrow::Cow;
use std::time::Duration;

/// Loads asset URLs over HTTP(S). Requests that nobody waits for any more
/// are cancelled.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct HttpAssets {
    pool: Pool,
    timeout: Duration,
    max_bytes: usize,
    max_redirects: u32,
    backend: rf_http::Backend,
}

impl HttpAssets {
    /// 30 s timeout, 64 MiB at most per file, 5 redirects, 6 requests at a
    /// time (what a browser allows to one host).
    pub fn new() -> HttpAssets {
        HttpAssets { pool: Pool::new("renderfi-http", 6), timeout: Duration::from_secs(30), max_bytes: 64 << 20, max_redirects: 5, backend: rf_http::Backend::Auto }
    }

    /// The longest a request may take.
    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    /// Larger files fail.
    pub fn max_bytes(mut self, n: usize) -> Self {
        self.max_bytes = n;
        self
    }

    pub fn max_redirects(mut self, n: u32) -> Self {
        self.max_redirects = n;
        self
    }

    /// How many requests run at the same time.
    pub fn connections(mut self, n: usize) -> Self {
        self.pool = Pool::new("renderfi-http", n.max(1));
        self
    }

    /// Use the system's HTTP stack for `http://` too (normally only for
    /// `https://`). For tests of that stack against a local server.
    pub fn system_stack(mut self) -> Self {
        self.backend = rf_http::Backend::System;
        self
    }
}

impl Default for HttpAssets {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetSource for HttpAssets {
    fn read(&self, _path: &str) -> Option<Cow<'_, [u8]>> {
        None
    }

    fn is_async(&self) -> bool {
        true
    }

    fn request(&self, path: &str, sink: AssetSink) {
        self.start(path, None, sink);
    }

    fn request_checked(&self, path: &str, check: FetchCheck, sink: AssetSink) {
        self.start(path, Some(check), sink);
    }
}

#[cfg(target_arch = "wasm32")]
impl HttpAssets {
    fn start(&self, path: &str, check: Option<FetchCheck>, sink: AssetSink) {
        // The browser follows redirects itself and does not show them: the
        // check sees the first URL only.
        if let Some(Err(e)) = check.map(|c| c(rf_http::Hop::Url(path))) {
            return sink.finish(Err(format!("blocked: {e}")));
        }
        let max_bytes = self.max_bytes;
        rf_http::web::fetch(path, move |answer| {
            sink.finish(match answer {
                Ok(r) if r.body.len() > max_bytes => Err(rf_http::Error::TooLarge.to_string()),
                Ok(r) => Ok(r.body),
                Err(e) => Err(e.to_string()),
            })
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl HttpAssets {
    fn start(&self, path: &str, check: Option<FetchCheck>, sink: AssetSink) {
        let url = path.to_string();
        let (timeout, max_bytes, max_redirects, backend) = (self.timeout, self.max_bytes, self.max_redirects, self.backend);
        self.pool.run(move || {
            if sink.is_cancelled() {
                return sink.finish(Err("cancelled".into()));
            }
            let mut req = rf_http::Request::new(&url);
            req.timeout = timeout;
            req.max_bytes = max_bytes;
            req.max_redirects = max_redirects;
            req.backend = backend;
            req.cancel = Some(sink.cancel_flag());
            let ask = |hop: rf_http::Hop| check.as_ref().map_or(Ok(()), |c| c(hop));
            if check.is_some() {
                req.check = Some(rf_http::Check(&ask));
            }
            let r = rf_http::get(&req).map(|r| r.body).map_err(|e| e.to_string());
            sink.finish(r);
        });
    }
}
