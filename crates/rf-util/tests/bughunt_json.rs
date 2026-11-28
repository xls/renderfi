//! Bug hunt: the JSON parser and writer with hostile text.

use rf_util::Json;
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// BUG: `Json::as_u64` gives a huge number for a negative one
/// (`self.as_i64().map(|i| i as u64)`): -1 becomes 18446744073709551615.
/// Callers that read sizes, counts, lines and ids with it get a wrong
/// value instead of "not a number that fits" (see the test in
/// rf-lsp/tests/bughunt_lsp.rs for a crash that follows from it).
#[test]
#[ignore = "bug: Json::as_u64 turns negative numbers into huge ones"]
fn as_u64_of_a_negative_number_is_none() {
    let v = Json::parse("-1").unwrap();
    assert_eq!(v.as_u64(), None, "as_u64 of -1");
}

const SEEDS: &[&str] = &[
    r#"{"a":[1,-2,3.5,true,null],"s":"q\"\\\né😀😀é","id":8589934593,"o":{},"e":[]}"#,
    r#"{"jsonrpc":"2.0","id":1,"method":"Inspector.attach","params":{"token":"00ff","x":-0.0,"y":1e-7,"z":1E+5}}"#,
    r#"[[[[[[[[[[[[1]]]]]]]]]]]]"#,
];

const TOKENS: &[&str] = &["[", "]", "{", "}", "\"", "\\", "\\u", "\\ud800", "\\udc00", "\\u+123", ",", ":", "-", "+", "e", "E", ".", "1e999", "-1e999", "9223372036854775808", "-9223372036854775809", "0x10", "NaN", "Infinity", "\0", "\u{feff}", "\u{80}", "nul", "tru", " ", "\n", "1e", "--1", "1.2.3", "00"];

/// The parser never panics; what it takes, the writer prints, and the
/// print parses to the same value (when all numbers are finite).
#[test]
#[ignore = "hunt: slow mutation fuzzer, run by hand"]
fn hunt_json() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(200_000);
    let mut rng = Rng(env("BH_SEED").unwrap_or(0xB06_0006) | 1);
    let mut failures = Vec::new();
    for i in 0..iters {
        let mut s = SEEDS[(i % SEEDS.len() as u64) as usize].as_bytes().to_vec();
        for _ in 0..1 + rng.below(4) {
            if s.is_empty() {
                break;
            }
            let at = rng.below(s.len());
            match rng.below(5) {
                0 => s.truncate(at),
                1 => {
                    let t = TOKENS[rng.below(TOKENS.len())];
                    s.splice(at..at, t.bytes());
                }
                2 => {
                    let t = TOKENS[rng.below(TOKENS.len())];
                    let end = (at + rng.below(4)).min(s.len());
                    s.splice(at..end, t.bytes());
                }
                3 => {
                    let n = rng.below(10).min(s.len() - at);
                    s.drain(at..at + n);
                }
                _ => s[at] = rng.next() as u8,
            }
        }
        let text = String::from_utf8_lossy(&s).into_owned();
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = rf_util::json::base64_decode(&text);
            let Ok(v) = Json::parse(&text) else { return };
            let printed = v.to_string();
            if printed.contains("-0") {
                return; // (-0.0 prints as -0 and comes back as 0: not a bug)
            }
            let again = Json::parse(&printed).unwrap_or_else(|e| panic!("the print does not parse: {e}: {printed:?}"));
            // (1.0 prints as 1 and comes back as a whole number: compare the prints)
            assert_eq!(again.to_string(), printed, "the print parses to another value");
            let _ = Json::parse(&v.pretty()).unwrap_or_else(|e| panic!("the pretty print does not parse: {e}"));
        }));
        if let Err(p) = r {
            let msg = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failures.push(format!("{} (input {text:?})", msg.chars().take(200).collect::<String>()));
        }
    }
    // deep nesting: an error, not a stack overflow
    for open in ["[", "{\"a\":"] {
        assert!(Json::parse(&open.repeat(200_000)).is_err());
    }
    failures.sort();
    failures.dedup_by_key(|f| f.chars().take(40).collect::<String>());
    for f in failures.iter().take(20) {
        eprintln!("FOUND {f}");
    }
    assert!(failures.is_empty(), "{} kinds of failure", failures.len());
}
