//! The client side: connect to an app and call methods.

use crate::endpoint::{Endpoint, Stream};
use rf_util::Json;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::time::Duration;
use renderfi::time::Instant;

/// A connection to an app's inspection server. Calls block until the
/// answer comes; events that arrive meanwhile are kept ([`Client::events`]).
pub struct Client {
    reader: BufReader<Stream>,
    writer: Stream,
    next_id: i64,
    /// Events not taken yet, oldest first: `{"method": ..., "params": ...}`.
    pub events: VecDeque<Json>,
    /// The start of a message whose end has not come yet.
    partial: String,
}

impl Client {
    /// Connect and attach with the endpoint's token. Returns the client
    /// and what the app says about itself (`Inspector.attach`).
    pub fn connect(endpoint: &Endpoint) -> Result<(Client, Json), String> {
        let stream = endpoint.open().map_err(|e| format!("cannot connect to {} (pid {}): {e}", endpoint.app, endpoint.pid))?;
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut client = Client { reader, writer: stream, next_id: 0, events: VecDeque::new(), partial: String::new() };
        let info = client.call("Inspector.attach", Json::obj([("token", endpoint.token.as_str().into())]))?;
        Ok((client, info))
    }

    /// Call a method and wait for its result. `Err` has the app's error
    /// message, or says that the connection broke.
    pub fn call(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.next_id += 1;
        let id = self.next_id;
        let request = Json::obj([("id", id.into()), ("method", method.into()), ("params", params)]);
        writeln!(self.writer, "{request}").and_then(|_| self.writer.flush()).map_err(|e| format!("the connection broke: {e}"))?;
        loop {
            let message = self.read(None)?.ok_or("the app closed the connection")?;
            if message.get("id").as_i64() != Some(id) {
                self.events.push_back(message);
                continue;
            }
            let error = message.get("error");
            return if error.is_null() { Ok(message.get("result").clone()) } else { Err(error.get("message").as_str().unwrap_or("error").to_string()) };
        }
    }

    /// The next event: one kept from before, or one that arrives within
    /// `timeout`. `None` when none came.
    pub fn next_event(&mut self, timeout: Duration) -> Result<Option<Json>, String> {
        if let Some(e) = self.events.pop_front() {
            return Ok(Some(e));
        }
        self.read(Some(timeout))
    }

    /// One message from the app. `Ok(None)`: the app closed, or (with a
    /// timeout) nothing came in time.
    fn read(&mut self, timeout: Option<Duration>) -> Result<Option<Json>, String> {
        let deadline = timeout.map(|t| Instant::now() + t);

        loop {
            // (at least a millisecond: a zero timeout means "for ever")
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
            self.reader.get_ref().set_read_timeout(left).map_err(|e| e.to_string())?;
            match self.reader.read_line(&mut self.partial) {
                Ok(0) => return Ok(None),
                Ok(_) if self.partial.ends_with('\n') => return Json::parse(&std::mem::take(&mut self.partial)).map(Some),
                Ok(_) => {} // a part of a line: read on
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        return Ok(None);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("the connection broke: {e}")),
            }
        }
    }
}
