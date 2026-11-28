//! Bug hunt: answers of a language server that are wrong on purpose.
//! The server is a child process; what it sends is parsed on the UI thread.

use rf_lsp::Encoding;
use rf_lsp::protocol::{self as p, TextLines};
use rf_util::Json;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn message(r: std::thread::Result<()>) -> Option<String> {
    r.err().map(|p| p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())
}

/// BUG: `apply_token_edits` (protocol.rs) adds `start` and `deleteCount`
/// with a plain `+`, and `Json::as_u64` turns the negative `deleteCount`
/// -1 into 18446744073709551615. A debug build panics with "attempt to add
/// with overflow". A release build wraps: `end` becomes `start - 1`, and
/// `data.splice(start..end, ..)` panics with "slice index starts at 1 but
/// ends at 0". The call is in `Lsp::answer` for a
/// `textDocument/semanticTokens/full/delta` answer (client.rs), on the UI
/// thread: one wrong answer of a language server ends the editor.
#[test]
#[ignore = "bug: a semantic token edit with a negative deleteCount panics"]
fn a_token_edit_with_a_negative_count_does_not_panic() {
    let mut data = vec![0u32, 0, 3, 0, 0, 0, 4, 2, 1, 0];
    let edits = Json::parse(r#"[{"start":1,"deleteCount":-1,"data":[]}]"#).unwrap();
    let r = catch_unwind(AssertUnwindSafe(|| p::apply_token_edits(&mut data, &edits)));
    assert_eq!(message(r), None, "apply_token_edits panicked");
}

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

/// A random JSON value made of the names and shapes LSP answers use, with
/// extreme numbers.
fn value(rng: &mut Rng, depth: usize) -> String {
    const NUMS: &[&str] = &["0", "1", "2", "5", "-1", "-2", "4294967295", "4294967296", "9007199254740991", "9223372036854775807", "-9223372036854775808", "1e300", "0.5", "65536", "100"];
    const KEYS: &[&str] = &["line", "character", "start", "end", "range", "newText", "label", "parameters", "signatures", "activeSignature", "activeParameter", "documentation", "items", "isIncomplete", "textEdit", "insert", "replace", "insertText", "insertTextFormat", "kind", "detail", "contents", "value", "uri", "targetUri", "targetRange", "targetSelectionRange", "severity", "message", "data", "deleteCount", "edits", "position", "paddingLeft", "changes", "documentChanges", "textDocument", "filterText", "sortText", "additionalTextEdits", "language", "tokenTypes", "source", "code"];
    const STRS: &[&str] = &["", "a", "fn f(x: i32, y: é)", "x", "é", "😀😀", "file:///a/b.rs", "file://", "not a uri", "```rust\nfn f()\n```", "${1:name}$0", "${", "$", "\\\\", "markdown", "function"];
    let pick = rng.below(if depth > 4 { 3 } else { 6 });
    match pick {
        0 => NUMS[rng.below(NUMS.len())].to_string(),
        1 => format!("{:?}", STRS[rng.below(STRS.len())]),
        2 => ["null", "true", "false"][rng.below(3)].to_string(),
        3 => {
            let n = rng.below(5);
            format!("[{}]", (0..n).map(|_| value(rng, depth + 1)).collect::<Vec<_>>().join(","))
        }
        _ => {
            let n = rng.below(6);
            format!("{{{}}}", (0..n).map(|_| format!("{:?}:{}", KEYS[rng.below(KEYS.len())], value(rng, depth + 1))).collect::<Vec<_>>().join(","))
        }
    }
}

/// Every function that reads an answer of the server, with random answers.
/// A panic is a failure.
#[test]
#[ignore = "hunt: slow fuzzer, run by hand"]
fn hunt_lsp_answers() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(100_000);
    let mut rng = Rng(env("BH_SEED").unwrap_or(0xB06_0007) | 1);
    let lines = TextLines::new("fn main() {\n    let é = \"😀\";\n}\n\nlast");
    let legend = p::Legend::new(&Json::parse(r#"{"tokenTypes":["function","variable","keyword"]}"#).unwrap());
    let mut failures = Vec::new();
    for _ in 0..iters {
        let text = value(&mut rng, 0);
        let Ok(v) = Json::parse(&text) else { continue };
        for enc in [Encoding::Utf8, Encoding::Utf16] {
            let r = catch_unwind(AssertUnwindSafe(|| {
                let _ = p::position(&v);
                let _ = p::to_pos(&lines, enc, &v);
                let _ = p::to_offset(&lines, enc, &v);
                let _ = p::to_range(&lines, enc, &v);
                let _ = p::markup_text(&v);
                let _ = p::completion_list(&v, &lines, enc, 3, 0, true);
                let _ = p::completion_list(&v, &lines, enc, 40, 38, false);
                let _ = p::hover(&v, &lines, enc);
                let _ = p::signature(&v, enc);
                for l in p::locations(&v, enc) {
                    let _ = l.range_in(&lines);
                }
                let _ = p::diagnostics(&v, &lines, enc);
                let _ = p::Legend::new(&v);
                let data = p::token_data(&v);
                let _ = p::decode_tokens(&data, &legend, &lines, enc);
                let _ = p::text_edits(&v, &lines, enc);
                let _ = p::inlay_hints(&v, &lines, enc);
                let _ = p::workspace_edit(&v);
            }));
            if let Some(m) = message(r) {
                failures.push(format!("{} for {text}", m.chars().take(120).collect::<String>()));
            }
            let r = catch_unwind(AssertUnwindSafe(|| {
                let mut data = vec![1u32; 10];
                p::apply_token_edits(&mut data, &v);
            }));
            if let Some(m) = message(r) {
                failures.push(format!("apply_token_edits: {} for {text}", m.chars().take(120).collect::<String>()));
            }
        }
        if let Some(s) = v.as_str() {
            let r = catch_unwind(AssertUnwindSafe(|| {
                let _ = p::snippet_text(s);
            }));
            if let Some(m) = message(r) {
                failures.push(format!("snippet_text: {m} for {s:?}"));
            }
        }
    }
    failures.sort();
    failures.dedup_by_key(|f| f.chars().take(60).collect::<String>());
    for f in failures.iter().take(20) {
        eprintln!("FOUND {f}");
    }
    assert!(failures.is_empty(), "{} kinds of failure", failures.len());
}
