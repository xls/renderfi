//! Random Unicode text through the terminal: no output of a program may
//! panic it. The text has combining marks, joined emoji, flags and right to
//! left text (`rf_util::Rng::unicode`), mixed with escape sequences, cut
//! at any byte, with a resize at any time.

use rf_term::Terminal;
use rf_util::Rng;

const SEQUENCES: &[&str] = &["\x1b[2J", "\x1b[H", "\x1b[5;3H", "\x1b[K", "\x1b[1P", "\x1b[2@", "\x1b[3X", "\x1b[L", "\x1b[M", "\x1bM", "\x1b[?1049h", "\x1b[?1049l", "\x1b[2;4r", "\x1b[?6h", "\x1b7", "\x1b8", "\x1b[6n", "\x1b[b", "\x1b]0;", "\x07", "\r", "\n", "\x08", "\t", "\x1b[38;5;1m"];

#[test]
fn random_unicode_never_panics_the_terminal() {
    let mut failed = Vec::new();
    for seed in 1..=3000u64 {
        let run = std::panic::catch_unwind(|| {
            let mut r = Rng::new(seed);
            let sizes = [1usize, 2, 3, 7, 20, 80];
            let mut t = Terminal::new(*r.pick(&sizes), *r.pick(&sizes), *r.pick(&[0usize, 5, 100]));
            for _ in 0..60 {
                if r.one_in(6) {
                    t.screen.resize(*r.pick(&sizes), *r.pick(&sizes));
                }
                let piece = if r.one_in(3) { r.pick(SEQUENCES).to_string() } else { r.unicode(3) };
                // a program's output arrives cut at any byte
                let bytes = piece.as_bytes();
                let cut = r.below(bytes.len() + 1);
                t.feed(&bytes[..cut]);
                t.feed(&bytes[cut..]);
                for y in 0..t.screen.rows() {
                    let _ = t.screen.line(y).text(0, t.screen.cols(), true);
                }
                let _ = t.screen.take_responses();
            }
        });
        if run.is_err() {
            failed.push(seed);
        }
    }
    assert!(failed.is_empty(), "{} seeds panic the terminal, the first: {:?}", failed.len(), &failed[..failed.len().min(5)]);
}
