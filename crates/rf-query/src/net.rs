//! Fetchers through rf-net.

use crate::error::QueryError;
use rf_net::{Client, Request};
use rf_util::Json;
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
