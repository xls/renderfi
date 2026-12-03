//! The client side: connect to an app and call methods.

use crate::endpoint::{Endpoint, Stream};
use crate::pair;
use rf_util::Json;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::time::Duration;
use rf_util::time::Instant;

/// How a client shows an app on another device that it may attach
/// ([`Client::connect_remote`]).
#[derive(Clone, Copy, Debug)]
pub enum Auth<'a> {
    /// The pairing code the app shows (spaces and dashes do not count).
    Code(&'a str),
    /// The session token of an earlier pairing.
    Session(&'a [u8]),
}

/// The session tokens of paired apps, by address: one small JSON file in
/// the inspection folder, readable by the user only. A token is good
/// until its app ends.
mod sessions {
    use super::*;
    use std::path::Path;

    const FILE: &str = "remote-sessions.json";
    /// Sessions kept (the file is rewritten without the rest).
    const KEEP: usize = 32;

    fn read(dir: &Path) -> Vec<(String, Json)> {
        // (the folder must be the user's own: a token must not come from a file somebody else wrote)
        if crate::endpoint::check_dir(dir).is_err() {
            return Vec::new();
        }
        std::fs::read_to_string(dir.join(FILE)).ok().and_then(|text| Json::parse(&text).ok()).map(|j| j.pairs().to_vec()).unwrap_or_default()
    }

    pub fn load(dir: &Path, address: &str) -> Option<Vec<u8>> {
        read(dir).into_iter().find(|(a, _)| a == address).and_then(|(_, token)| pair::unhex(token.as_str()?)).filter(|t| t.len() == 16)
    }

    /// Keep the token of `address`, or forget it (`None`). A file that
    /// cannot be written only means that the code is asked for again.
    pub fn store(dir: &Path, address: &str, token: Option<&[u8]>) {
        if crate::endpoint::make_dir(dir).is_err() || crate::endpoint::check_dir(dir).is_err() {
            return;
        }
        let mut all = read(dir);
        all.retain(|(a, _)| a != address);
        if let Some(token) = token {
            all.push((address.to_string(), pair::hex(token).into()));
        }
        let from = all.len().saturating_sub(KEEP);
        let text = Json::obj(all.drain(from..)).pretty();
        // a new file, never one that is already there (it could be a link)
        let path = dir.join(FILE);
        let _ = std::fs::remove_file(&path);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let _ = options.open(&path).and_then(|mut f| f.write_all(text.as_bytes()));
    }
}

/// What a pairing gives the client: the answers of `Inspector.pair` and
/// `Inspector.attach`, and the client's and the server's nonce.
type Proved = (Json, Json, ([u8; 16], Vec<u8>));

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
    /// The longest wait for an answer (`None`: for ever).
    timeout: Option<Duration>,
}

impl Client {
    /// Connect and attach with the endpoint's token. Returns the client
    /// and what the app says about itself (`Inspector.attach`).
    pub fn connect(endpoint: &Endpoint) -> Result<(Client, Json), String> {
        let stream = endpoint.open().map_err(|e| format!("cannot connect to {} (pid {}): {e}", endpoint.app, endpoint.pid))?;
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut client = Client { reader, writer: stream, next_id: 0, events: VecDeque::new(), partial: String::new(), timeout: None };
        let info = client.call("Inspector.attach", Json::obj([("token", endpoint.token.as_str().into())]))?;
        Ok((client, info))
    }

    /// Connect to the remote listener of an app on another device (or to a
    /// port forwarded to it over USB) and attach with a proof of `auth`:
    /// the pairing code the app shows, or a session token of an earlier
    /// pairing. `address` is `host:port`; without a port it is
    /// [`pair::REMOTE_PORT`]. Returns the client, what the app says about
    /// itself, and after a pairing with the code the new session token.
    ///
    /// The code is never sent, and the app must prove that it knows it
    /// too. The connection is **not encrypted**: see [`crate::pair`].
    pub fn connect_remote(address: &str, auth: &Auth) -> Result<(Client, Json, Option<Vec<u8>>), String> {
        use std::net::ToSocketAddrs;
        let with_port = if address.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) { address.to_string() } else { format!("{address}:{}", pair::REMOTE_PORT) };
        let addrs: Vec<_> = with_port.to_socket_addrs().map_err(|e| format!("{with_port}: {e}"))?.collect();
        let mut failed = format!("{with_port}: no address");
        let mut stream = None;
        for a in addrs {
            match std::net::TcpStream::connect_timeout(&a, Duration::from_secs(4)) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => failed = nothing_answers(a.port(), &format!("cannot connect to {a}: {e}")),
            }
        }
        let stream = stream.ok_or(failed)?;
        let mut client = Client::over(stream)?;
        let key: Vec<u8> = match auth {
            Auth::Code(code) => pair::code_digits(code).into_bytes(),
            Auth::Session(token) => token.to_vec(),
        };
        let session_id = match auth {
            Auth::Session(token) => Some(pair::session_id(token)),
            Auth::Code(_) => None,
        };
        // A forward (iproxy, adb forward) takes the connection on this
        // computer and closes it when nothing listens on the device: the
        // first call then ends with a reset or the end of the stream.
        let port = with_port.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(pair::REMOTE_PORT);
        let gone = |e: String| if is_gone(&e) { nothing_answers(port, &e) } else { e };
        let not_the_app = "the other side did not prove that it knows the pairing code: it is not the app that shows it";
        let (_, info, nonces) = client.prove(&key, session_id, &gone, not_the_app).map_err(|(_, e)| e)?;
        let session = info.get("session").as_str().and_then(pair::unhex).and_then(|masked| <[u8; 16]>::try_from(masked).ok()).map(|masked| pair::mask_session(&key, &masked, &nonces.0, &nonces.1).to_vec());
        Ok((client, info, session))
    }

    /// The desktop tool's side of a connection that an app dialed
    /// (`RF_INSPECT=connect`, [`crate::AppListener`]): prove `key` to the
    /// app and check the app's proof of it. The key is never sent. A
    /// call that gets no answer within `timeout` fails. Returns the client,
    /// the app's name (also when it fails, when the app said it) and what
    /// the app says about itself.
    pub fn attach_dialed(stream: std::net::TcpStream, key: &str, timeout: Duration) -> Result<(Client, Json), (Option<String>, String)> {
        let mut client = Client::over(stream).map_err(|e| (None, e))?;
        client.timeout = Some(timeout);
        let gone = |e: String| e;
        let not_the_app = "the app did not prove that it knows the key: it is not an app that was started with this tool's key";
        let (_, info, _) = client.prove(key.trim().as_bytes(), None, &gone, not_the_app)?;
        client.timeout = None;
        Ok((client, info))
    }

    /// A client over a TCP connection that is open, before the pairing.
    fn over(stream: std::net::TcpStream) -> Result<Client, String> {
        let _ = stream.set_nodelay(true);
        let stream = Stream::Tcp(stream);
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        Ok(Client { reader, writer: stream, next_id: 0, events: VecDeque::new(), partial: String::new(), timeout: None })
    }

    /// The pairing as the client: `Inspector.pair`, then `Inspector.attach`
    /// with the proof of `key`; then the check of the other side's proof.
    /// Returns the answers of both calls and the two nonces. `gone` words
    /// a connection that ended; `not_the_app` is the error of a wrong
    /// proof of the other side.
    fn prove(&mut self, key: &[u8], session_id: Option<String>, gone: &dyn Fn(String) -> String, not_the_app: &str) -> Result<Proved, (Option<String>, String)> {
        let client_nonce = pair::random::<16>();
        let mut params = Json::obj([("clientNonce", pair::hex(&client_nonce).into())]);
        if let Some(id) = session_id {
            params.set("sessionId", id);
        }
        let hello = self.call("Inspector.pair", params).map_err(|e| (None, gone(e)))?;
        let app = hello.get("app").as_str().map(str::to_string);
        let fail = |e: String| (app.clone(), e);
        let server_nonce = hello.get("serverNonce").as_str().and_then(pair::unhex).filter(|n| n.len() == 16).ok_or_else(|| fail("the app's answer to Inspector.pair has no serverNonce".into()))?;
        let proof = pair::hex(&pair::proof(key, "client", &client_nonce, &server_nonce));
        let info = self.call("Inspector.attach", Json::obj([("proof", proof.into())])).map_err(|e| fail(gone(e)))?;
        // the app must know the key too: a program that only listens on
        // the port (or only dials it) cannot make this proof
        let expected = pair::hex(&pair::proof(key, "server", &client_nonce, &server_nonce));
        if !pair::same(expected.as_bytes(), info.get("serverProof").as_str().unwrap_or("").as_bytes()) {
            return Err(fail(not_the_app.into()));
        }
        Ok((hello, info, (client_nonce, server_nonce)))
    }

    /// [`Client::connect_remote`] for a tool: it keeps the session token
    /// of a pairing in the inspection folder (`remote-sessions.json`, for
    /// the user only) and uses it the next time, so the code is typed
    /// once per run of the app. The kept session comes first, also when a
    /// code is given: a code works once, so the code of an earlier command
    /// (a script, the shell's history) would be a wrong try. `code`: the
    /// pairing code when the user gave it already; else `ask` is called
    /// when a code is needed (it returns `None` to give up).
    pub fn connect_device(address: &str, code: Option<&str>, ask: &mut dyn FnMut() -> Option<String>) -> Result<(Client, Json), String> {
        let dir = crate::endpoint::dir();
        if let Some(token) = sessions::load(&dir, address) {
            match Client::connect_remote(address, &Auth::Session(&token)) {
                Ok((client, info, _)) => return Ok((client, info)),
                // the app started again, or the token is not its own: pair anew
                Err(e) if e.starts_with("unknown session") || e.starts_with("wrong pairing code") || e.starts_with("the other side did not prove") => sessions::store(&dir, address, None),
                Err(e) => return Err(e),
            }
        }
        let code = match code {
            Some(code) => code.to_string(),
            None => ask().ok_or_else(|| format!("{address} wants the pairing code that the app shows (--code). {}", pair::WHERE_THE_CODE_IS))?,
        };
        let (client, info, session) = Client::connect_remote(address, &Auth::Code(&code))?;
        sessions::store(&dir, address, session.as_deref());
        Ok((client, info))
    }

    /// Call a method and wait for its result. `Err` has the app's error
    /// message, or says that the connection broke.
    pub fn call(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.next_id += 1;
        let id = self.next_id;
        let request = Json::obj([("id", id.into()), ("method", method.into()), ("params", params)]);
        writeln!(self.writer, "{request}").and_then(|_| self.writer.flush()).map_err(|e| format!("{BROKE}{e}"))?;
        loop {
            let message = self.read(self.timeout)?.ok_or(if self.timeout.is_some() { NO_ANSWER } else { CLOSED })?;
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
                Err(e) => return Err(format!("{BROKE}{e}")),
            }
        }
    }
}

/// The start of the error of a connection that broke.
const BROKE: &str = "the connection broke: ";
/// The error of a connection that the other side ended.
const CLOSED: &str = "the app closed the connection";
/// The error of a call that got no answer in time (or the other side closed).
const NO_ANSWER: &str = "no answer in time, or the other side closed the connection: it is not a renderfi app";

/// The connection ended without an answer: reset, refused, or the end of
/// the stream.
fn is_gone(error: &str) -> bool {
    error.starts_with(BROKE) || error == CLOSED
}

/// What to check when nothing answers on the device's `port`: the plain
/// text for a person, with the system's own error (`detail`) after it.
fn nothing_answers(port: u16, detail: &str) -> String {
    format!(
        "Nothing answered on the device's port {port}. Make sure that:\n\
         - the app runs in the foreground and the phone is unlocked (iOS suspends apps in the background);\n\
         - the app was started with RF_INSPECT=remote (or lan) and built with the feature remote-inspect (or as a debug build);\n\
         - its log shows 'inspect: remote inspection on ..., pairing code ...' (scripts/remote_ios.sh --code, scripts/remote_android.sh --code);\n\
         - the forward runs (scripts/remote_ios.sh: iproxy; scripts/remote_android.sh: adb forward).\n\
         ({detail})"
    )
}
