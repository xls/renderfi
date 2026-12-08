//! Fetchers through rf-net.

use crate::error::QueryError;
use rf_net::{Client, Request};
use rf_util::Json;
use rf_util::cancel::CancelToken;
use std::future::Future;

/// Send `request` with rf-net and give the JSON body, as the web's
/// `fetch(url).then(r => { if (!r.ok) throw ...; return r.json() })`.
///
/// - A status that is not 2xx is an error with that `status`. Its `data`
///   is the body (JSON when it parses, else the text), and its `message`
///   is the body's `message` field when it has one, else `HTTP status N`.
/// - An empty body is `Null` (a `204 No Content`).
/// - A request whose future is dropped (`cancel_queries`, a refetch that
///   replaces it) stops.
pub fn fetch_json(client: &Client, request: Request) -> impl Future<Output = Result<Json, QueryError>> + use<> {
    let fetch = client.fetch(request);
    async move {
        let r = fetch.await?;
        if !r.ok() {
            let data = r.json().unwrap_or_else(|_| Json::from(r.text()));
            let message = data.get("message").as_str().map_or_else(|| format!("HTTP status {}", r.status), str::to_string);
            return Err(QueryError { message, status: r.status, data });
        }
        if r.body.is_empty() {
            return Ok(Json::Null);
        }
        Ok(r.json()?)
    }
}

/// A fetcher's future from a blocking call (an API client of the app that
/// waits for its answer): `work` runs on a worker thread (rf-util's
/// `spawn_blocking`), and the future ends with what it returns. The UI
/// thread never waits, and a test's `settle` waits for the thread, not for
/// a clock. `work` gets the fetch's signal to check (`token.check()`); when
/// the fetch is cancelled the future ends at once. On the web there are no
/// threads: `work` runs at once.
///
/// `Query::new(key, move |ctx| rf_query::blocking(&ctx.signal, move |_| api.todos()))`
pub fn blocking<F>(signal: &CancelToken, work: F) -> impl Future<Output = Result<Json, QueryError>> + use<F>
where
    F: FnOnce(&CancelToken) -> Result<Json, QueryError> + Send + 'static,
{
    let done = rf_util::promise::spawn_blocking(signal, work);
    async move { done.await.unwrap_or_else(|reason| Err(QueryError::new(format!("stopped: {reason}")))) }
}
