//! The remote listener of the server: TCP on one address of the device,
//! and the pairing of its clients. A child module of `server`, compiled
//! only in debug builds and with the feature `remote`.

use super::*;
use crate::pair;
use std::net::{IpAddr, SocketAddr, TcpListener};

/// The remote listener's state on the UI thread.
pub(super) struct Side {
    pub address: SocketAddr,
    pair: pair::State,
    /// The clock of the pairing's locks.
    started: renderfi::time::Instant,
}

impl Side {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn pairing(&self, clients: usize) -> Pairing {
        Pairing { address: self.address, code: self.pair.code().to_string(), clients, locked: self.pair.locked(self.now()) }
    }
}

/// Bind the listener to the one address that was asked for.
pub(super) fn listen(remote: &Remote) -> io::Result<(Side, Listener)> {
    if remote.bind.is_unspecified() {
        return Err(io::Error::other("the remote listener binds one address, never all of them"));
    }
    let listener = TcpListener::bind(SocketAddr::new(remote.bind, remote.port))?;
    let address = listener.local_addr()?;
    let side = Side { address, pair: pair::State::new(), started: renderfi::time::Instant::now() };
    Ok((side, Listener::Remote(listener, !remote.bind.is_loopback())))
}

/// An address of this computer or of the local network: private (RFC
/// 1918), link-local, unique local (IPv6) or loopback.
pub(super) fn is_local_network(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_local_network(IpAddr::V4(v4)),
            None => a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80,
        },
    }
}

/// Take a client. On the loopback address only this device's own programs
/// come (a forwarded USB port ends there); on the local network a peer
/// from the internet is refused.
pub(super) fn accept(listener: &TcpListener, lan: bool) -> io::Result<Stream> {
    let (stream, peer) = listener.accept()?;
    let allowed = if lan { is_local_network(peer.ip()) } else { peer.ip().is_loopback() };
    if !allowed {
        return Err(io::Error::other("not a client of the local network"));
    }
    // (requests and answers are short lines: send them at once)
    let _ = stream.set_nodelay(true);
    Ok(Stream::Tcp(stream))
}

impl Server {
    /// A line of a remote client that is not attached yet: `Inspector.pair`,
    /// then `Inspector.attach` with the proof. Anything else, a wrong
    /// proof, and a pairing while pairing is locked get one error, and
    /// the connection ends.
    pub(super) fn pair_request(&mut self, agent: &mut Agent, ui: &mut Ui, conn: u64, parsed: Result<Json, String>) {
        let refuse = |server: &mut Server, id: Json, message: String| {
            server.answer(conn, id, Err(Error { code: -32001, message }));
            server.conns.remove(&conn); // (dropping the sender ends the writer, which closes the socket)
        };
        let Ok(message) = parsed else {
            return refuse(self, Json::Null, "not attached: this is the remote listener, call Inspector.pair first".into());
        };
        let id = message.get("id").clone();
        let params = message.get("params");
        let (Some(side), Some(c)) = (self.remote.as_mut(), self.conns.get_mut(&conn)) else { return };
        let now = side.now();
        match message.get("method").as_str() {
            Some("Inspector.pair") => match side.pair.begin(now, params.get("clientNonce").as_str().unwrap_or(""), params.get("sessionId").as_str()) {
                Ok((pending, server_nonce)) => {
                    c.pending = Some(pending);
                    let result = Json::obj([("serverNonce", server_nonce.into()), ("app", agent.app.as_str().into()), ("protocolVersion", crate::PROTOCOL_VERSION.into())]);
                    self.answer(conn, id, Ok(result));
                }
                Err(why) => refuse(self, id, why),
            },
            Some("Inspector.attach") => {
                let Some(pending) = c.pending.take() else {
                    return refuse(self, id, "not attached: call Inspector.pair first (this is the remote listener: it wants a proof of the pairing code, not a token)".into());
                };
                match side.pair.finish(now, &pending, params.get("proof").as_str().unwrap_or("")) {
                    Ok((server_proof, session)) => {
                        c.attached = true;
                        c.attached_flag.store(true, Ordering::Release);
                        let mut info = match agent.dispatch(ui, "Inspector.attach", &Json::Null) {
                            Ok(Outcome::Done(info)) => info,
                            _ => Json::obj::<&str>([]),
                        };
                        info.set("serverProof", server_proof);
                        if let Some(session) = session {
                            info.set("session", session);
                        }
                        self.answer(conn, id, Ok(info));
                    }
                    Err(why) => refuse(self, id, why),
                }
            }
            _ => refuse(self, id, "not attached: this is the remote listener, call Inspector.pair first".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_local_network_pass() {
        let ok = ["127.0.0.1", "10.1.2.3", "192.168.1.20", "172.16.0.9", "169.254.3.4", "::1", "fe80::1", "fd12:3456::1", "::ffff:192.168.1.5"];
        let no = ["8.8.8.8", "172.32.0.1", "100.64.0.1", "2001:4860:4860::8888", "::ffff:8.8.8.8", "0.0.0.0"];
        for a in ok {
            assert!(is_local_network(a.parse().unwrap()), "{a}");
        }
        for a in no {
            assert!(!is_local_network(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn the_listener_never_binds_all_addresses() {
        assert!(listen(&Remote { bind: "0.0.0.0".parse().unwrap(), port: 0 }).is_err());
        assert!(listen(&Remote { bind: "::".parse().unwrap(), port: 0 }).is_err());
        let (side, _listener) = listen(&Remote::usb(0)).expect("the loopback address");
        assert!(side.address.ip().is_loopback() && side.address.port() != 0);
    }
}
