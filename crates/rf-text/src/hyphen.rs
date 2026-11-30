//! Hyphenation of English words with Liang's patterns (the TeX patterns
//! of hyph-en-us, about 4900 of them; `data/hyph-en-us.txt`), for CSS
//! `hyphens: auto`.
//!
//! A pattern is letters with digits between them: `.ach4` says "after
//! `ach` at the start of a word, level 4". For every part of a word that
//! is a pattern, each place between two letters takes the highest level
//! any pattern gives it. An odd level is a place to break. As in TeX for
//! English, a break leaves two letters before it and three after it.
//!
//! The patterns are in the program only with the Cargo feature
//! `hyphenation`. They are read on first use: an index of the lines,
//! sorted by their letters, is made once (about 20 KB).

/// The fewest letters before and after a break (TeX's hyphenmins for
/// American English).
#[cfg(feature = "hyphenation")]
const LEFT: usize = 2;
#[cfg(feature = "hyphenation")]
const RIGHT: usize = 3;

/// The longest word that is hyphenated (longer ones are not words).
#[cfg(feature = "hyphenation")]
const MAX_WORD: usize = 64;

#[cfg(feature = "hyphenation")]
const DATA: &str = include_str!("../data/hyph-en-us.txt");

/// The patterns (sorted by their letters) and the exceptions, as lines of `DATA`.
#[cfg(feature = "hyphenation")]
struct Patterns {
    patterns: Vec<&'static str>,
    exceptions: Vec<&'static str>,
    /// The most letters a pattern has.
    longest: usize,
}

#[cfg(feature = "hyphenation")]
fn patterns() -> &'static Patterns {
    static P: std::sync::OnceLock<Patterns> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let mut lines = DATA.lines().filter(|l| !l.starts_with('%') && !l.is_empty());
        let patterns: Vec<&str> = lines.by_ref().take_while(|l| *l != "exceptions").collect();
        let longest = patterns.iter().map(|p| letters(p).count()).max().unwrap_or(0);
        Patterns { patterns, exceptions: lines.collect(), longest }
    })
}

/// The letters of a pattern (without its digits).
#[cfg(feature = "hyphenation")]
fn letters(p: &str) -> impl Iterator<Item = u8> + '_ {
    p.bytes().filter(|b| !b.is_ascii_digit())
}

/// The places inside `word` where a line may break, as byte offsets (a
/// break goes before that byte), in order. See [`crate::hyphenation_points`].
pub(crate) fn points(word: &str) -> Vec<usize> {
    #[cfg(feature = "hyphenation")]
    {
        points_of(word)
    }
    #[cfg(not(feature = "hyphenation"))]
    {
        let _ = word;
        Vec::new()
    }
}

/// The places to break inside the words of `text`, as byte offsets, in
/// order. A word is a run of ASCII letters; one glued to other letters,
/// digits or `_` (`café`, `abc123`) is left alone.
pub(crate) fn breaks(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    if cfg!(not(feature = "hyphenation")) {
        return out;
    }
    let bytes = text.as_bytes();
    let glued = |b: Option<&u8>| b.is_some_and(|b| !b.is_ascii() || b.is_ascii_digit() || *b == b'_');
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        if glued(start.checked_sub(1).and_then(|s| bytes.get(s))) || glued(bytes.get(i)) {
            continue;
        }
        out.extend(points(&text[start..i]).into_iter().map(|p| start + p));
    }
    out
}

#[cfg(feature = "hyphenation")]
fn points_of(word: &str) -> Vec<usize> {
    let n = word.len();
    if !(LEFT + RIGHT..=MAX_WORD).contains(&n) || !word.bytes().all(|b| b.is_ascii_alphabetic()) || word.bytes().all(|b| b.is_ascii_uppercase()) {
        return Vec::new();
    }
    let lower = word.to_ascii_lowercase();
    let p = patterns();
    // a word of the exceptions: its own hyphens
    if let Some(e) = p.exceptions.iter().find(|e| e.len() > n && e.bytes().filter(|b| *b != b'-').eq(lower.bytes())) {
        let mut out = Vec::new();
        let mut at = 0;
        for b in e.bytes() {
            if b == b'-' {
                out.push(at);
            } else {
                at += 1;
            }
        }
        return out;
    }
    // ".word.": the dots match the start and the end of the word
    let framed: Vec<u8> = std::iter::once(b'.').chain(lower.bytes()).chain(std::iter::once(b'.')).collect();
    // level[k]: the level of the place before framed[k]
    let mut level = vec![0u8; framed.len() + 1];
    for i in 0..framed.len() {
        for j in i + 1..=(i + p.longest).min(framed.len()) {
            let part = &framed[i..j];
            let Ok(found) = p.patterns.binary_search_by(|pat| letters(pat).cmp(part.iter().copied())) else { continue };
            // the digits of the pattern, at their places in the part
            let mut k = i;
            for b in p.patterns[found].bytes() {
                if b.is_ascii_digit() {
                    level[k] = level[k].max(b - b'0');
                } else {
                    k += 1;
                }
            }
        }
    }
    // the place before byte `at` of the word is the place before framed[at + 1]
    (LEFT..=n - RIGHT).filter(|&at| level[at + 1] % 2 == 1).collect()
}

#[cfg(all(test, feature = "hyphenation"))]
mod tests {
    use super::*;

    fn hyphenated(word: &str) -> String {
        let mut out = String::new();
        let pts = points(word);
        for (i, c) in word.char_indices() {
            if pts.contains(&i) {
                out.push('-');
            }
            out.push(c);
        }
        out
    }

    #[test]
    fn english_words() {
        assert_eq!(hyphenated("hyphenation"), "hy-phen-ation");
        assert_eq!(hyphenated("example"), "ex-am-ple");
        assert_eq!(hyphenated("typography"), "ty-pog-ra-phy");
        assert_eq!(hyphenated("international"), "in-ter-na-tional");
        // an exception
        assert_eq!(hyphenated("associate"), "as-so-ciate");
        assert_eq!(hyphenated("Table"), "ta-ble".replacen('t', "T", 1));
        // short words, capitals and other characters are not hyphenated
        assert_eq!(hyphenated("word"), "word");
        assert_eq!(hyphenated("NASA"), "NASA");
        assert_eq!(hyphenated("UNITED"), "UNITED");
        assert_eq!(hyphenated("café"), "café");
        assert_eq!(hyphenated("abc123def"), "abc123def");
    }

    #[test]
    fn breaks_leave_two_letters_before_and_three_after() {
        for w in ["hyphenation", "extraordinary", "unbelievable", "representation", "a", "", "abcdefghijklmnopqrstuvwxyz"] {
            for p in points(w) {
                assert!(p >= LEFT && p + RIGHT <= w.len(), "{w}: {p}");
            }
        }
    }

    #[test]
    fn words_in_text() {
        let t = "An example, typography; café 123abc hyphenation";
        let b = breaks(t);
        let cut = |at: usize| &t[at..];
        assert!(b.iter().any(|&p| cut(p).starts_with("am")));
        assert!(b.iter().any(|&p| cut(p).starts_with("pog")));
        assert!(b.iter().all(|&p| p < t.find("café").unwrap() || p > t.find("abc").unwrap() + 2));
    }

    #[test]
    fn the_patterns_are_sorted() {
        let p = patterns();
        assert!(p.patterns.len() > 4000);
        assert!(p.patterns.windows(2).all(|w| letters(w[0]).cmp(letters(w[1])) == std::cmp::Ordering::Less));
        assert_eq!(p.exceptions.len(), 14);
    }
}
