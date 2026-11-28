//! Bug hunt: the D-Bus wire format and addresses, from bytes only. No bus,
//! no socket.

use rf_dbus::wire::{Reader, Value, Writer};
use rf_dbus::{Message, parse_address};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// BUG: `unescape` (connection.rs) slices the address as a `str` at byte
/// offsets `i + 1..i + 3` after a `%`. When the second byte after the `%`
/// is the first byte of a character of more than one byte, the slice ends
/// inside that character and panics. The address comes from the
/// environment (`DBUS_SESSION_BUS_ADDRESS`) or from another process (the
/// accessibility bus address).
#[test]
#[ignore = "bug: a bus address with % before a non-ASCII character panics"]
fn an_address_with_a_percent_before_a_wide_character_does_not_panic() {
    let r = catch_unwind(|| parse_address("unix:path=/tmp/%a\u{e9}/bus"));
    assert!(r.is_ok(), "parse_address panicked");
}

/// The neighbours of that case work (the control).
#[test]
fn other_odd_escapes_are_kept() {
    assert_eq!(parse_address("unix:path=/a%2").len(), 1);
    assert_eq!(parse_address("unix:path=/a%zz/b").len(), 1);
    assert_eq!(parse_address("unix:path=/a%\u{e9}").len(), 1);
}

/// BUG: the reader has no limit for how deep variants are nested (the
/// D-Bus specification says 64 levels at most). Each level is three bytes
/// (`1 'v' 0`), and `Reader::value` calls itself once per level, so a small
/// message overflows the stack and the process is killed (no panic to
/// catch). `Message::read_from` reads the header fields the same way, so
/// a peer that is not checked by a bus daemon ends the process with one
/// message. Dropping such a `Value` would overflow too.
///
/// This test ENDS THE TEST PROCESS with "has overflowed its stack" when the
/// bug is there. Run it alone.
#[test]
#[ignore = "bug: deeply nested variants overflow the stack (kills the process)"]
fn deeply_nested_variants_are_refused() {
    let depth = 200_000;
    let mut body = Vec::with_capacity(depth * 3 + 8);
    for _ in 0..depth {
        body.extend_from_slice(&[1, b'v', 0]);
    }
    body.extend_from_slice(&[1, b'y', 0, 7]);
    let r = Reader::new(&body, false).value("v");
    assert!(r.is_err(), "more than 64 levels must be an error");
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(rng: &mut Rng, good: &[u8]) -> Vec<u8> {
    let mut b = good.to_vec();
    for _ in 0..1 + rng.below(3) {
        if b.is_empty() {
            break;
        }
        let at = rng.below(b.len());
        match rng.below(5) {
            0 => b[at] = rng.next() as u8,
            1 => b[at] ^= 1 << rng.below(8),
            2 => b[at] = [0, 0xff, 0x7f, 0x80, b'v', b'a', b'(', b'{'][rng.below(8)],
            3 => b.truncate(at),
            _ => {
                b.insert(at, rng.next() as u8);
            }
        }
    }
    b
}

fn sample_messages() -> Vec<Vec<u8>> {
    let dict = Value::Dict("s".into(), "v".into(), vec![(Value::str("a"), Value::variant(Value::Bool(true))), (Value::str("list"), Value::variant(Value::Array("(so)".into(), vec![Value::Struct(vec![Value::str(":1.2"), Value::Path("/p".into())])])))]);
    let args = [
        Value::I32(5),
        Value::str("hi"),
        dict,
        Value::Array("ay".into(), vec![Value::Array("y".into(), vec![Value::Byte(1), Value::Byte(2)])]),
        Value::Struct(vec![Value::Byte(1), Value::F64(0.5), Value::I64(-3), Value::U16(9), Value::Sig("a{sv}".into())]),
    ];
    let call = Message::call(Some("org.example.App"), "/org/example", "org.example.Iface", "Do").with_args(&args);
    let signal = Message::signal("/a", "x.Y", "Changed").with_args(&[Value::variant(Value::U64(1))]);
    let mut seen = Message::read_from(&mut &call.encode(7).unwrap()[..]).unwrap();
    seen.sender = Some(":1.5".into());
    let error = seen.error("x.Error.Bad", "no");
    vec![call.encode(7).unwrap(), signal.encode(8).unwrap(), error.encode(9).unwrap(), seen.reply().encode(10).unwrap()]
}

/// Damaged messages give an error, never a panic: reading the message, its
/// arguments and the helpers on the values.
#[test]
fn damaged_messages_never_panic() {
    let seeds = sample_messages();
    let mut rng = Rng(0x0DDB_1A5E_5BAD_5EED);
    let mut failed = Vec::new();
    for round in 0..300_000 {
        let bad = mutate(&mut rng, &seeds[round % seeds.len()]);
        let r = catch_unwind(AssertUnwindSafe(|| {
            let Ok(m) = Message::read_from(&mut &bad[..]) else { return };
            let _ = m.error_text();
            if let Ok(args) = m.args() {
                for a in &args {
                    let _ = (a.signature(), a.as_str(), a.as_i64(), a.as_f64(), a.items().len(), a.get("a"));
                    // what we read we can write again
                    let mut w = Writer::new();
                    w.value(a);
                }
            }
            // an answer to it can be built and sent
            let _ = m.reply().encode(1);
            let _ = m.error("x.E", "text").encode(2);
        }));
        if r.is_err() {
            failed.push(bad);
            if failed.len() >= 3 {
                break;
            }
        }
    }
    assert!(failed.is_empty(), "panics for: {failed:02x?}");
}

/// The body alone, read with signatures that do not fit it.
#[test]
fn bodies_read_with_any_signature_never_panic() {
    let sigs = ["s", "ay", "a{sv}", "(ii)", "v", "a(yv)", "aas", "a{s(ua{sv})}", "g", "o", "d", "at", "a(nq)", "h", "b"];
    let mut body = Writer::new();
    body.value(&Value::Dict("s".into(), "v".into(), vec![(Value::str("k"), Value::variant(Value::Array("s".into(), vec![Value::str("x")])))]));
    body.value(&Value::Struct(vec![Value::I32(-1), Value::I32(2)]));
    let mut rng = Rng(77);
    let mut failed = Vec::new();
    for round in 0..200_000 {
        let bad = mutate(&mut rng, &body.buf);
        let sig = sigs[round % sigs.len()];
        for big in [false, true] {
            let r = catch_unwind(AssertUnwindSafe(|| {
                let mut reader = Reader::new(&bad, big);
                let _ = reader.values(sig);
            }));
            if r.is_err() {
                failed.push((sig, big, bad.clone()));
            }
        }
        if failed.len() >= 3 {
            break;
        }
    }
    assert!(failed.is_empty(), "panics for: {failed:02x?}");
}

/// Signatures from the wire that are not valid: an error, not a panic.
#[test]
fn bad_signatures_never_panic() {
    let mut rng = Rng(99);
    let alphabet = b"ybnqiuxtdsogvha(){}a(a{";
    for _ in 0..200_000 {
        let n = rng.below(12);
        let sig: String = (0..n).map(|_| alphabet[rng.below(alphabet.len())] as char).collect();
        let body = [0u8; 64];
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = rf_dbus::wire::split_signature(&sig);
            let _ = Reader::new(&body, false).values(&sig);
            let _ = Reader::new(&body, false).value(&sig);
        }));
        assert!(r.is_ok(), "panic for the signature {sig:?}");
    }
}
