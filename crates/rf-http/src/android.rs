//! https (and http with `Backend::System`) on Android through Java's
//! `HttpURLConnection` (see `android_sys.rs`).
//!
//! Java follows no redirect here: this loop follows them, so
//! `max_redirects` holds and the check sees every URL. Java does not tell
//! which address it connects to: with a check, the host is looked up and
//! every address is checked before each request. The cancel flag is
//! checked between reads; a read waits at most the time that is left.

use crate::android_sys::{BodyLen, Http};
use crate::{Error, Request, Response, join, push_body, remaining};
use rf_util::time::Instant;

pub fn name() -> Result<&'static str, String> {
    Ok("HttpURLConnection (Java)")
}

pub fn get(req: &Request, url: &str, max_redirects: u32, deadline: Instant) -> Result<Response, Error> {
    let mut current = url.to_string();
    let mut left = max_redirects;
    loop {
        req.allow_before(&current)?;
        match once(req, &current, deadline)? {
            (resp, Some(next)) => {
                if left == 0 {
                    return Err(Error::TooManyRedirects);
                }
                left -= 1;
                current = join(&resp.url, &next)?;
            }
            (resp, None) => return Ok(resp),
        }
    }
}

/// One request; a redirect comes back with its target and no body.
fn once(req: &Request, url: &str, deadline: Instant) -> Result<(Response, Option<String>), Error> {
    let time = remaining(deadline)?;
    let headers = [("User-Agent", "renderfi"), ("Accept", "*/*")];
    let http = Http::open(url, "GET", &headers, time.min(req.connect_timeout), Some(time), false, false, BodyLen::None)?;
    let status = http.finish()?;
    let headers = http.headers();
    let header = |name: &str| headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    let mut resp = Response { status, body: Vec::new(), url: url.to_string(), content_type: header("content-type") };
    if matches!(status, 301 | 302 | 303 | 307 | 308)
        && let Some(location) = header("location")
    {
        return Ok((resp, Some(location)));
    }
    let mut buf = vec![0u8; 64 << 10];
    loop {
        if req.cancelled() {
            http.cancel();
            return Err(Error::Cancelled);
        }
        remaining(deadline)?;
        let n = http.read(&mut buf)?;
        if n == 0 {
            break;
        }
        push_body(req, &mut resp.body, &buf[..n])?;
    }
    Ok((resp, None))
}
