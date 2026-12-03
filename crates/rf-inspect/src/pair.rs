//! Pairing with an app on another device (a phone): the proof of the
//! pairing code, for the client and for the server.
//!
//! The app shows a short code (six digits). A remote client must know it,
//! but the code is never sent: both sides prove that they know it.
//!
//! ```text
//! -> {"id":1,"method":"Inspector.pair","params":{"clientNonce":"<16 bytes, hex>"}}
//! <- {"id":1,"result":{"serverNonce":"<16 bytes, hex>","app":"notes","protocolVersion":"0.1"}}
//! -> {"id":2,"method":"Inspector.attach","params":{"proof":"<client proof, hex>"}}
//! <- {"id":2,"result":{"app":"notes",...,"serverProof":"<hex>","session":"<hex>"}}
//! ```
//!
//! - A proof is `HMAC-SHA256(key, label | 0 | client nonce | server nonce)`
//!   with the label `rf-inspect-pair-v1 client` or `... server`. The key is
//!   the code's digits (ASCII).
//! - `session` is a new session token (16 random bytes) XORed with the
//!   first 16 bytes of the HMAC with the label `... session`. A client
//!   keeps it and uses it as the key the next time (`sessionId` in
//!   `Inspector.pair` says which one), so the user types the code once.
//!   A session id is the first 8 bytes of
//!   `SHA-256("rf-inspect-session-id" | token)` as hex: it names the token
//!   and does not give it away.
//! - A wrong proof ends the connection. Five of them make a new code and
//!   lock pairing for 30 seconds; the wait doubles each time, up to 15
//!   minutes. A code works once.
//!
//! **The other way round** (`RF_INSPECT=connect`): the desktop tool
//! listens (`rf-inspect-ui --listen`, [`crate::AppListener`]) and the app
//! dials out to it. The same two lines go from the desktop tool to the
//! app, with the **key** that the desktop tool printed in place of the
//! code: 16 random bytes as hex ([`new_key`]); its ASCII text is the HMAC
//! key. The app checks the desktop tool's proof, and the desktop tool
//! checks the app's. No session token is made (the key works again when
//! the app dials again), and a wrong proof locks nothing: nobody can try
//! every key. The key itself is never sent.
//!
//! **This is not encryption.** The lines after the pairing are plain
//! text. Somebody who can read the network can record a pairing, try
//! every code against the proof (there are a million), and then knows the
//! session token. So the code keeps out other people on a network you
//! trust, and other apps on the device; on a network you do not trust,
//! use USB. See docs/guide/inspecting.md, "Remote devices".
//!
//! SHA-256 and HMAC are written here (the library takes no crate from
//! crates.io); the tests check them against FIPS 180-4 and RFC 4231.

use std::fmt::Write as _;

/// The port of the remote listener when `RF_INSPECT_PORT` names none.
pub const REMOTE_PORT: u16 = 47815;

/// The port of the desktop tool that listens for apps (`rf-inspect-ui
/// --listen`), when none is named.
pub const LISTEN_PORT: u16 = 47816;

/// The shortest key an app takes for `RF_INSPECT=connect` (a key from
/// [`new_key`] has 32 characters).
pub const MIN_KEY_LEN: usize = 16;

/// The error of a dialed connection whose key is not the app's: what the
/// app answers, and what the desktop tool shows.
pub const WRONG_KEY: &str = "wrong key: the app's RF_INSPECT_KEY is not the key that this desktop tool printed";

/// A new key for the desktop tool that listens: 16 random bytes as hex.
pub fn new_key() -> String {
    hex(&random::<16>())
}

/// An address of this computer or of the local network: private (RFC
/// 1918), link-local, unique local (IPv6) or loopback.
pub fn is_local_network(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_local_network(IpAddr::V4(v4)),
            None => a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80,
        },
    }
}

/// The address of this device on the local network that its default
/// route uses (IPv4). No packet is sent to find it. `None`: no network.
pub fn lan_address() -> Option<std::net::IpAddr> {
    // (a UDP socket "connected" to an address outside: the system picks
    // the interface and the source address, and sends nothing)
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified() && !ip.is_loopback())
}

/// Where a person finds the pairing code: what the desktop tools say when
/// they ask for it.
pub const WHERE_THE_CODE_IS: &str = "The app shows the pairing code in a banner at the top of its screen (below the status bar), \
and writes it to its log: scripts/remote_ios.sh --code (iPhone, iPad), scripts/remote_android.sh --code (Android), \
or the console of build_ios.sh --log.";

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    filled: usize,
    length: u64,
}

impl Sha256 {
    fn new() -> Sha256 {
        Sha256 { state: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], block: [0; 64], filled: 0, length: 0 }
    }

    fn compress(&mut self) {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(self.block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = h.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.length += data.len() as u64;
        while !data.is_empty() {
            let take = (64 - self.filled).min(data.len());
            self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 64 {
                self.compress();
                self.filled = 0;
            }
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let bits = self.length * 8;
        self.update(&[0x80]);
        while self.filled != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0; 32];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *chunk = word.to_be_bytes();
        }
        out
    }
}

/// SHA-256 of the parts, one after the other.
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part);
    }
    h.finish()
}

/// HMAC-SHA256 (RFC 2104) of the parts, one after the other.
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(&[key]));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(&block.map(|b| b ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(&block.map(|b| b ^ 0x5c));
    outer.update(&inner.finish());
    outer.finish()
}

/// Bytes as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Hex text as bytes. `None`: not hex.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// Random bytes: the system's random device, else numbers from the
/// standard library's hash keys (which the system's random source seeds).
pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    #[cfg(unix)]
    {
        use std::io::Read;
        if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut out)).is_ok() {
            return out;
        }
    }
    use std::hash::{BuildHasher, Hasher};
    let nanos = rf_util::time::unix_time().as_nanos() as u64;
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(nanos ^ (i as u64) << 48 ^ std::process::id() as u64);
        chunk.copy_from_slice(&h.finish().to_le_bytes()[..chunk.len()]);
    }
    out
}

/// The digits of a pairing code as a person types it (`418 207`,
/// `418-207`): only the digits count.
pub fn code_digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

/// A code as the app shows it: `418 207`.
pub fn code_text(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a} {b}")
}

/// The name of a session token: it tells the app which token a client
/// wants to use, and does not give the token away.
pub fn session_id(token: &[u8]) -> String {
    hex(&sha256(&[b"rf-inspect-session-id", token])[..8])
}

const LABEL: &[u8] = b"rf-inspect-pair-v1 ";

/// The proof of one side (`who`: `client`, `server`, or `session` for the
/// mask of the session token).
pub fn proof(key: &[u8], who: &str, client_nonce: &[u8], server_nonce: &[u8]) -> [u8; 32] {
    hmac_sha256(key, &[LABEL, who.as_bytes(), &[0], client_nonce, server_nonce])
}

/// True when two byte strings are equal. The time it takes does not tell
/// where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// A session token with the mask of a pairing on it, or back again (XOR).
pub fn mask_session(key: &[u8], token: &[u8; 16], client_nonce: &[u8], server_nonce: &[u8]) -> [u8; 16] {
    let mask = proof(key, "session", client_nonce, server_nonce);
    std::array::from_fn(|i| token[i] ^ mask[i])
}

// ---- the app's side ----------------------------------------------------------------

#[cfg(all(feature = "agent", any(debug_assertions, feature = "remote")))]
pub(crate) use server::{Pending, State};

#[cfg(all(feature = "agent", any(debug_assertions, feature = "remote")))]
mod server {
    use super::*;
    use std::collections::VecDeque;
    use std::time::Duration;

    /// Wrong proofs before the code changes and pairing is locked.
    pub const MAX_FAILURES: u32 = 5;
    /// The first lock. Each one after it is twice as long.
    pub const LOCK: Duration = Duration::from_secs(30);
    pub const LONGEST_LOCK: Duration = Duration::from_secs(15 * 60);
    /// Session tokens kept (the oldest goes).
    const MAX_SESSIONS: usize = 8;

    /// A pairing that waits for its proof.
    pub(crate) struct Pending {
        client: [u8; 16],
        server: [u8; 16],
        key: Vec<u8>,
        /// The code's number when the pairing began; `None`: a session token is the key.
        code: Option<u64>,
    }

    impl Pending {
        /// `Inspector.pair` on a connection that the app dialed
        /// (`RF_INSPECT=connect`): the desktop tool's key is the key.
        /// Returns the pairing and the server's nonce (hex).
        pub fn keyed(client_nonce: &str, key: &[u8]) -> Result<(Pending, String), String> {
            let client: [u8; 16] = unhex(client_nonce).and_then(|n| n.try_into().ok()).ok_or("clientNonce must be 16 random bytes as hex")?;
            let server = random::<16>();
            Ok((Pending { client, server, key: key.to_vec(), code: None }, hex(&server)))
        }

        /// `Inspector.attach` with the desktop tool's proof (hex) on a
        /// dialed connection. Returns the app's own proof (hex). A wrong
        /// proof counts nothing: the key is too long to guess.
        pub fn check_keyed(&self, shown: &str) -> Result<String, String> {
            let expected = hex(&proof(&self.key, "client", &self.client, &self.server));
            if !same(expected.as_bytes(), shown.as_bytes()) {
                return Err(WRONG_KEY.into());
            }
            Ok(hex(&proof(&self.key, "server", &self.client, &self.server)))
        }
    }

    /// The pairing code of an app, the wrong tries, and the session tokens.
    /// Times are seconds on any clock that only goes forward.
    pub(crate) struct State {
        code: String,
        /// Counts the codes: a pairing that began with an older code fails.
        code_number: u64,
        failures: u32,
        locks: u32,
        locked_until: f64,
        sessions: VecDeque<[u8; 16]>,
    }

    fn new_code() -> String {
        let n = u64::from_le_bytes(random::<8>()) % 1_000_000;
        format!("{n:06}")
    }

    impl State {
        pub fn new() -> State {
            State { code: new_code(), code_number: 1, failures: 0, locks: 0, locked_until: 0.0, sessions: VecDeque::new() }
        }

        /// The code to show now.
        pub fn code(&self) -> &str {
            &self.code
        }

        /// How long pairing is still locked.
        pub fn locked(&self, now: f64) -> Option<Duration> {
            (now < self.locked_until).then(|| Duration::from_secs_f64(self.locked_until - now))
        }

        fn change_code(&mut self) {
            self.code = new_code();
            self.code_number += 1;
        }

        /// `Inspector.pair`: the client's nonce (hex) and the session it
        /// wants to use, if any. Returns the pairing and the server's
        /// nonce (hex).
        pub fn begin(&mut self, now: f64, client_nonce: &str, session: Option<&str>) -> Result<(Pending, String), String> {
            if let Some(left) = self.locked(now) {
                return Err(format!("too many wrong pairing codes: wait {} seconds, then use the new code the app shows", left.as_secs() + 1));
            }
            let client: [u8; 16] = unhex(client_nonce).and_then(|n| n.try_into().ok()).ok_or("clientNonce must be 16 random bytes as hex")?;
            let (key, code) = match session {
                None => (self.code.clone().into_bytes(), Some(self.code_number)),
                Some(id) => match self.sessions.iter().find(|t| same(session_id(&t[..]).as_bytes(), id.as_bytes())) {
                    Some(token) => (token.to_vec(), None),
                    None => return Err("unknown session: pair with the code the app shows".into()),
                },
            };
            let server = random::<16>();
            Ok((Pending { client, server, key, code }, hex(&server)))
        }

        /// `Inspector.attach` with a proof (hex). Returns the server's
        /// proof and, after a pairing with the code, the masked session
        /// token (both hex).
        pub fn finish(&mut self, now: f64, pending: &Pending, shown: &str) -> Result<(String, Option<String>), String> {
            if let Some(left) = self.locked(now) {
                return Err(format!("too many wrong pairing codes: wait {} seconds, then use the new code the app shows", left.as_secs() + 1));
            }
            let expected = hex(&proof(&pending.key, "client", &pending.client, &pending.server));
            // (a code that changed meanwhile is a wrong code, compared all the same)
            let fresh = pending.code.is_none_or(|n| n == self.code_number);
            if !(same(expected.as_bytes(), shown.as_bytes()) & fresh) {
                self.failures += 1;
                if self.failures >= MAX_FAILURES {
                    self.failures = 0;
                    let lock = LOCK.saturating_mul(1u32 << self.locks.min(10)).min(LONGEST_LOCK);
                    self.locks += 1;
                    self.locked_until = now + lock.as_secs_f64();
                    self.change_code();
                }
                return Err("wrong pairing code".into());
            }
            self.failures = 0;
            self.locks = 0;
            let server_proof = hex(&proof(&pending.key, "server", &pending.client, &pending.server));
            let session = pending.code.map(|_| {
                let token = random::<16>();
                if self.sessions.len() == MAX_SESSIONS {
                    self.sessions.pop_front();
                }
                self.sessions.push_back(token);
                // a code works once
                self.change_code();
                hex(&mask_session(&pending.key, &token, &pending.client, &pending.server))
            });
            Ok((server_proof, session))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_180_4() {
        assert_eq!(hex(&sha256(&[b"abc"])), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(&[b""])), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(&[b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"])), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        // parts are the same as one piece, also over a block's end
        let long = vec![b'a'; 1000];
        assert_eq!(sha256(&[&long[..63], &long[63..130], &long[130..]]), sha256(&[&long]));
        assert_eq!(hex(&sha256(&[&vec![b'a'; 1_000_000]])), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        assert_eq!(hex(&hmac_sha256(&[0x0b; 20], &[b"Hi There"])), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(hex(&hmac_sha256(b"Jefe", &[b"what do ya want ", b"for nothing?"])), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        // a key longer than a block is hashed first (test case 6)
        assert_eq!(hex(&hmac_sha256(&[0xaa; 131], &[b"Test Using Larger Than Block-Size Key - Hash Key First"])), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn hex_and_codes() {
        assert_eq!(unhex("00ff10").unwrap(), [0, 255, 16]);
        assert!(unhex("0").is_none() && unhex("zz").is_none() && unhex("\u{e9}\u{e9}").is_none());
        assert_eq!(code_digits(" 418-207\n"), "418207");
        assert_eq!(code_text("418207"), "418 207");
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"abc", b"ab"));
        assert_ne!(random::<16>(), random::<16>());
    }

    #[cfg(all(feature = "agent", any(debug_assertions, feature = "remote")))]
    #[test]
    fn a_dialed_pairing_proves_the_key_both_ways() {
        let key = new_key();
        assert_eq!(key.len(), 32);
        let nonce = random::<16>();
        let (pending, server) = Pending::keyed(&hex(&nonce), key.as_bytes()).unwrap();
        let server = unhex(&server).unwrap();
        // the desktop tool's proof with the right key: the app's proof comes back
        let shown = hex(&proof(key.as_bytes(), "client", &nonce, &server));
        assert_eq!(pending.check_keyed(&shown).unwrap(), hex(&proof(key.as_bytes(), "server", &nonce, &server)));
        // another key: refused, and as often as it is tried (nothing locks)
        let wrong = hex(&proof(new_key().as_bytes(), "client", &nonce, &server));
        for _ in 0..10 {
            assert_eq!(pending.check_keyed(&wrong).unwrap_err(), WRONG_KEY);
        }
        assert!(pending.check_keyed(&shown).is_ok());
        assert!(Pending::keyed("abcd", key.as_bytes()).is_err());
    }

    #[cfg(all(feature = "agent", any(debug_assertions, feature = "remote")))]
    #[test]
    fn the_pairing_state_machine() {
        use std::time::Duration;
        let mut s = State::new();
        assert_eq!(s.code().len(), 6);
        let nonce = hex(&random::<16>());
        let client = unhex(&nonce).unwrap();
        // what a client with the code `code` sends for a pairing
        let shown = |code: &str, server: &str| hex(&proof(code.as_bytes(), "client", &client, &unhex(server).unwrap()));

        // the right code: a server proof and a session token
        let code = s.code().to_string();
        let (pending, server) = s.begin(0.0, &nonce, None).unwrap();
        let (server_proof, session) = s.finish(0.0, &pending, &shown(&code, &server)).unwrap();
        let server_nonce = unhex(&server).unwrap();
        assert_eq!(server_proof, hex(&proof(code.as_bytes(), "server", &client, &server_nonce)));
        let masked: [u8; 16] = unhex(&session.expect("a session token")).unwrap().try_into().unwrap();
        let token = mask_session(code.as_bytes(), &masked, &client, &server_nonce);
        assert_ne!(s.code(), code, "a code works once");

        // the session token is the key the next time; no new token then
        let (pending, server) = s.begin(1.0, &nonce, Some(&session_id(&token))).unwrap();
        let proof_with_token = hex(&proof(&token, "client", &client, &unhex(&server).unwrap()));
        let (_, again) = s.finish(1.0, &pending, &proof_with_token).unwrap();
        assert!(again.is_none());
        assert!(s.begin(1.0, &nonce, Some("0011223344556677")).is_err(), "an unknown session");
        assert!(s.begin(1.0, "abcd", None).is_err(), "a nonce that is too short");

        // an old code does not pair
        let (pending, server) = s.begin(2.0, &nonce, None).unwrap();
        assert_eq!(s.finish(2.0, &pending, &shown(&code, &server)).unwrap_err(), "wrong pairing code");

        // four more wrong tries: a new code, and pairing is locked
        let before = s.code().to_string();
        for _ in 0..4 {
            assert!(s.locked(2.0).is_none());
            let (pending, server) = s.begin(2.0, &nonce, None).unwrap();
            assert!(s.finish(2.0, &pending, &shown("not the code", &server)).is_err());
        }
        assert_ne!(s.code(), before, "five wrong tries make a new code");
        assert_eq!(s.locked(2.0), Some(server::LOCK));
        let err = s.begin(3.0, &nonce, None).err().unwrap();
        assert!(err.contains("too many wrong pairing codes") && err.contains("wait 30 seconds"), "{err}");
        // a session does not get past the lock either
        assert!(s.begin(3.0, &nonce, Some(&session_id(&token))).is_err());
        // a pairing that began before the lock cannot finish in it, also with the code of before
        // after the lock: the new code pairs, the old one does not
        let now = 2.0 + server::LOCK.as_secs_f64() + 0.5;
        assert!(s.locked(now).is_none());
        let (pending, server) = s.begin(now, &nonce, None).unwrap();
        assert!(s.finish(now, &pending, &shown(&before, &server)).is_err());
        // four more: the second lock is twice as long
        for _ in 0..4 {
            let (pending, server) = s.begin(now, &nonce, None).unwrap();
            assert!(s.finish(now, &pending, &shown("not the code", &server)).is_err());
        }
        assert_eq!(s.locked(now), Some(server::LOCK * 2));
        let later = now + 61.0;
        let code = s.code().to_string();
        let (pending, server) = s.begin(later, &nonce, None).unwrap();
        assert!(s.finish(later, &pending, &shown(&code, &server)).is_ok(), "the code on show pairs after the lock");
        // and a good pairing forgets the locks: the next one is 30 seconds again
        for _ in 0..5 {
            let (pending, server) = s.begin(later, &nonce, None).unwrap();
            assert!(s.finish(later, &pending, &shown("999999x", &server)).is_err());
        }
        assert_eq!(s.locked(later), Some(server::LOCK));
        assert!(server::LONGEST_LOCK >= Duration::from_secs(60));
    }
}
