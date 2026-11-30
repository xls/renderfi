//! Grapheme cluster tests: the official Unicode test file, emoji sequences,
//! the backward functions against the forward result, and a speed check.

use rf_text::grapheme::{
    Breaker, floor_boundary, graphemes, is_boundary, is_emoji, is_emoji_cluster, is_emoji_modifier,
    is_emoji_modifier_base, is_emoji_presentation, is_extended_pictographic, is_regional_indicator,
    next_boundary, prev_boundary,
};

/// The official test file without comments (scripts/gen_grapheme.py).
const TESTS: &str = include_str!("data/GraphemeBreakTest.txt");

/// One line of the test file: the text and its boundaries (byte offsets,
/// with 0 and the text length).
fn parse(line: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut bounds = Vec::new();
    for token in line.split_whitespace() {
        match token {
            "÷" => bounds.push(text.len()),
            "×" => {}
            hex => text.push(char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()),
        }
    }
    (text, bounds)
}

fn cases() -> impl Iterator<Item = (&'static str, String, Vec<usize>)> {
    TESTS
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let (text, bounds) = parse(l);
            (l, text, bounds)
        })
}

/// Boundaries from `graphemes`, with 0 and the text length.
fn forward(text: &str) -> Vec<usize> {
    let mut bounds = vec![0];
    let mut it = graphemes(text);
    let mut at = 0;
    while let Some(cluster) = it.next() {
        assert!(!cluster.is_empty());
        assert_eq!(&text[at..at + cluster.len()], cluster);
        at += cluster.len();
        assert_eq!(it.offset(), at);
        bounds.push(at);
    }
    assert_eq!(at, text.len());
    bounds.dedup(); // the empty text has only the boundary 0
    bounds
}

/// Checks the four offset functions at every byte offset (and a bit past
/// the end) against the known boundaries.
fn check_offsets(text: &str, bounds: &[usize], what: &str) {
    let len = text.len();
    for offset in 0..=len + 2 {
        let next = bounds.iter().copied().find(|&b| b > offset).unwrap_or(len);
        // An offset past the end counts as the end.
        let prev = bounds
            .iter()
            .copied()
            .rfind(|&b| b < offset.min(len))
            .unwrap_or(0);
        let floor = bounds.iter().copied().rfind(|&b| b <= offset).unwrap_or(0);
        assert_eq!(
            next_boundary(text, offset),
            next,
            "next_boundary at {offset}: {what}"
        );
        assert_eq!(
            prev_boundary(text, offset),
            prev,
            "prev_boundary at {offset}: {what}"
        );
        assert_eq!(
            floor_boundary(text, offset),
            floor,
            "floor_boundary at {offset}: {what}"
        );
        assert_eq!(
            is_boundary(text, offset),
            bounds.contains(&offset),
            "is_boundary at {offset}: {what}"
        );
    }
}

#[test]
fn test_file_is_complete() {
    assert!(TESTS.starts_with("# GraphemeBreakTest, Unicode "));
    assert!(TESTS.contains(rf_text::grapheme::UNICODE_VERSION));
    assert!(cases().count() > 800);
}

#[test]
fn test_file_graphemes() {
    for (line, text, bounds) in cases() {
        assert_eq!(forward(&text), bounds, "{line}");
    }
}

#[test]
fn test_file_breaker() {
    // One breaker for all lines: `reset` must clear the state.
    let mut breaker = Breaker::new();
    for (line, text, bounds) in cases() {
        breaker.reset();
        let mut got: Vec<usize> = text
            .char_indices()
            .filter(|&(_, c)| breaker.push(c))
            .map(|(i, _)| i)
            .collect();
        got.push(text.len());
        assert_eq!(got, bounds, "{line}");
    }
}

#[test]
fn test_file_offsets() {
    for (line, text, bounds) in cases() {
        check_offsets(&text, &bounds, line);
    }
}

/// The backward functions must agree with the forward result on text that
/// the test file does not have: long runs and random mixes.
#[test]
fn offsets_match_forward_on_random_text() {
    const POOL: &[char] = &[
        'a',
        ' ',
        '1',
        '#',
        '\r',
        '\n',
        '\u{7F}',
        '\u{E9}',
        '\u{301}',
        '\u{308}',
        '\u{200C}',
        '\u{200D}',
        '\u{FE0F}',
        '\u{FE0E}',
        '\u{20E3}',
        '\u{600}',
        '\u{903}',
        '\u{915}',
        '\u{924}',
        '\u{94D}',
        '\u{93C}',
        '\u{1CF5}',
        '\u{1100}',
        '\u{1161}',
        '\u{11A8}',
        '\u{AC00}',
        '\u{AC01}',
        '\u{2764}',
        '\u{4E2D}',
        '\u{1F1E6}',
        '\u{1F1FA}',
        '\u{1F3FB}',
        '\u{1F468}',
        '\u{1F600}',
        '\u{E0067}',
        '\u{E007F}',
        '\u{10FFFF}',
    ];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for round in 0..4000 {
        // Small pools make long runs of the same few characters.
        let pool = if round % 2 == 0 {
            POOL
        } else {
            &POOL[random(POOL.len() - 4)..][..4]
        };
        let text: String = (0..random(24)).map(|_| pool[random(pool.len())]).collect();
        let bounds = forward(&text);
        check_offsets(&text, &bounds, &format!("{text:?}"));
    }
}

#[test]
fn no_panic_on_odd_input() {
    for text in ["", "a", "\u{301}", "\u{200D}", "\u{1F1E6}", "\u{10FFFF}"] {
        for offset in [0, 1, 2, 3, 4, 5, 100, usize::MAX] {
            let len = text.len();
            assert!(next_boundary(text, offset) <= len);
            assert!(prev_boundary(text, offset) <= len);
            assert!(floor_boundary(text, offset) <= len);
            assert_eq!(is_boundary(text, offset), offset == 0 || offset == len);
        }
    }
    assert_eq!(graphemes("").next(), None);
    assert_eq!(graphemes("").offset(), 0);
    // Every character alone and after a letter: no panic, and the lookups agree.
    let mut buf = String::new();
    for c in (0..=0x10FFFFu32).filter_map(char::from_u32) {
        buf.clear();
        buf.push('a');
        buf.push(c);
        let n = graphemes(&buf).count();
        assert!(n == 1 || n == 2);
        assert_eq!(is_boundary(&buf, 1), n == 2);
        let _ = (
            is_emoji(c),
            is_emoji_cluster(&buf[1..]),
            is_emoji_modifier_base(c),
        );
    }
}

fn clusters(text: &str) -> Vec<&str> {
    graphemes(text).collect()
}

const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
const WAVE_TONE: &str = "\u{1F44B}\u{1F3FD}";
const FLAG_DE: &str = "\u{1F1E9}\u{1F1EA}";
const FLAG_FR: &str = "\u{1F1EB}\u{1F1F7}";
const KEYCAP_1: &str = "1\u{FE0F}\u{20E3}";
const HEART: &str = "\u{2764}";
const HEART_TEXT: &str = "\u{2764}\u{FE0E}";
const HEART_EMOJI: &str = "\u{2764}\u{FE0F}";
const FLAG_SCOTLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";
const GRIN: &str = "\u{1F600}";

#[test]
fn emoji_sequences_are_one_cluster() {
    for one in [
        FAMILY,
        WAVE_TONE,
        FLAG_DE,
        KEYCAP_1,
        HEART,
        HEART_TEXT,
        HEART_EMOJI,
        FLAG_SCOTLAND,
        GRIN,
    ] {
        assert_eq!(clusters(one), [one], "{one:?}");
        // Also between other text.
        let text = format!("a{one}b");
        assert_eq!(clusters(&text), ["a", one, "b"], "{text:?}");
        assert_eq!(next_boundary(&text, 1), 1 + one.len());
        assert_eq!(prev_boundary(&text, 1 + one.len()), 1);
        assert_eq!(floor_boundary(&text, one.len()), 1);
    }
    // A ZWJ joins pictographs only: no cluster across a letter.
    assert_eq!(clusters("\u{1F468}\u{200D}a"), ["\u{1F468}\u{200D}", "a"]);
    assert_eq!(clusters("a\u{200D}\u{1F468}"), ["a\u{200D}", "\u{1F468}"]);
    // A skin tone after a family member, then the ZWJ still joins.
    let text = "\u{1F468}\u{1F3FB}\u{200D}\u{1F469}";
    assert_eq!(clusters(text), [text]);
}

#[test]
fn flags_pair_up() {
    let four = format!("{FLAG_DE}{FLAG_FR}");
    assert_eq!(clusters(&four), [FLAG_DE, FLAG_FR]);
    let three = format!("{FLAG_DE}\u{1F1EB}");
    assert_eq!(clusters(&three), [FLAG_DE, "\u{1F1EB}"]);
    // Pairs count from the start of the run, also when walking back.
    let run = FLAG_DE.repeat(50) + "\u{1F1EB}";
    assert_eq!(graphemes(&run).count(), 51);
    assert_eq!(prev_boundary(&run, run.len()), 400);
    assert_eq!(prev_boundary(&run, 400), 392);
    assert_eq!(floor_boundary(&run, 396), 392);
    assert!(!is_boundary(&run, 396));
}

#[test]
fn text_clusters() {
    assert_eq!(clusters("e\u{301}a"), ["e\u{301}", "a"]);
    assert_eq!(clusters("a\r\nb"), ["a", "\r\n", "b"]);
    assert_eq!(clusters("\n\r"), ["\n", "\r"]);
    assert_eq!(clusters("\r\u{301}"), ["\r", "\u{301}"]);
    // Hangul: L V T jamo make one syllable, also after a precomposed LV.
    assert_eq!(
        clusters("\u{1100}\u{1161}\u{11A8}\u{1100}"),
        ["\u{1100}\u{1161}\u{11A8}", "\u{1100}"]
    );
    assert_eq!(
        clusters("\u{AC00}\u{11A8}\u{AC01}"),
        ["\u{AC00}\u{11A8}", "\u{AC01}"]
    );
    assert_eq!(clusters("\u{AC01}\u{1161}"), ["\u{AC01}", "\u{1161}"]);
    // Devanagari conjunct (GB9c): ka, virama, ta is one cluster. Without the
    // virama it is two.
    assert_eq!(clusters("\u{915}\u{94D}\u{924}"), ["\u{915}\u{94D}\u{924}"]);
    assert_eq!(
        clusters("\u{915}\u{94D}\u{200D}\u{924}\u{94D}\u{92F}a").len(),
        2
    );
    assert_eq!(clusters("\u{915}\u{924}"), ["\u{915}", "\u{924}"]);
    assert_eq!(clusters("\u{915}\u{94D}a"), ["\u{915}\u{94D}", "a"]);
    // Prepend (Arabic number sign) and a spacing mark.
    assert_eq!(clusters("\u{600}1"), ["\u{600}1"]);
    assert_eq!(clusters("\u{915}\u{903}"), ["\u{915}\u{903}"]);
    // ASCII fast path: every character is a cluster.
    assert_eq!(graphemes("Hello, world! 123").count(), 17);
}

#[test]
fn emoji_properties() {
    assert!(is_emoji('\u{2764}') && !is_emoji_presentation('\u{2764}'));
    assert!(is_emoji('\u{1F600}') && is_emoji_presentation('\u{1F600}'));
    assert!(is_emoji('1') && is_emoji('#') && is_emoji('*') && is_emoji('\u{A9}'));
    assert!(!is_emoji('a') && !is_emoji(' ') && !is_emoji('\u{4E2D}') && !is_emoji('\u{10FFFF}'));
    assert!(is_extended_pictographic('\u{2764}') && is_extended_pictographic('\u{1F600}'));
    assert!(!is_extended_pictographic('1') && !is_extended_pictographic('a'));
    assert!(is_emoji_modifier('\u{1F3FB}') && is_emoji_modifier('\u{1F3FF}'));
    assert!(!is_emoji_modifier('\u{1F3FA}') && !is_emoji_modifier('\u{1F400}'));
    assert!(is_emoji_modifier_base('\u{1F44B}') && !is_emoji_modifier_base('\u{1F600}'));
    assert!(is_regional_indicator('\u{1F1E6}') && is_regional_indicator('\u{1F1FF}'));
    assert!(!is_regional_indicator('\u{1F1E5}') && !is_regional_indicator('A'));
    assert!(is_emoji_presentation('\u{1F1E6}') && !is_emoji_presentation('a'));
}

#[test]
fn emoji_clusters() {
    for yes in [
        FAMILY,
        WAVE_TONE,
        FLAG_DE,
        KEYCAP_1,
        "1\u{20E3}",
        "#\u{FE0F}\u{20E3}",
        HEART_EMOJI,
        FLAG_SCOTLAND,
        GRIN,
        "\u{2764}\u{FE0F}\u{200D}\u{1F525}",
        "\u{261D}\u{1F3FB}",
        "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",
    ] {
        assert!(is_emoji_cluster(yes), "{yes:?}");
    }
    for no in [
        "",
        "a",
        "1",
        "#",
        " ",
        "\n",
        HEART,
        HEART_TEXT,
        "\u{1F600}\u{FE0E}",
        "e\u{301}",
        "\u{4E2D}",
        "a\u{FE0F}",
        "a\u{20E3}",
        "\u{915}\u{94D}\u{924}",
        "\u{AC00}",
        "\u{A9}",
    ] {
        assert!(!is_emoji_cluster(no), "{no:?}");
    }
}

/// Speed check. Run:
/// `cargo test --release -p rf-text --test grapheme -- --ignored --nocapture bench`
///
/// Measured on the development machine (release build), ns per character:
/// - ASCII text: `Breaker::push` 0.5, `graphemes` 1.8
/// - mixed text: `Breaker::push` 1.2, `graphemes` 2.4
#[test]
#[ignore = "speed check, prints ns per character"]
fn bench() {
    use std::hint::black_box;
    use rf_util::time::Instant;

    let ascii =
        "The quick brown fox jumps over the lazy dog. 0123456789 (a + b) * c;\n".repeat(2000);
    let mixed = format!(
        "Voil\u{E0} un re\u{301}sume\u{301}: \u{4E2D}\u{6587}\u{5B57} \u{D55C}\u{AE00} \u{1112}\u{1161}\u{11AB} \
         \u{915}\u{94D}\u{937}\u{93F} {FAMILY} {FLAG_DE}{FLAG_FR} {KEYCAP_1} {HEART_EMOJI} {WAVE_TONE} ok\r\n"
    )
    .repeat(2000);

    for (name, text) in [("ascii", &ascii), ("mixed", &mixed)] {
        let chars = text.chars().count() as f64;
        let rounds = 200;

        let start = Instant::now();
        let mut total = 0usize;
        for _ in 0..rounds {
            let mut breaker = Breaker::new();
            for c in black_box(text.as_str()).chars() {
                total += breaker.push(c) as usize;
            }
        }
        let push = start.elapsed().as_nanos() as f64 / (chars * rounds as f64);

        // The cost of decoding the characters alone, to take off.
        let start = Instant::now();
        let mut sum = 0u32;
        for _ in 0..rounds {
            for c in black_box(text.as_str()).chars() {
                sum = sum.wrapping_add(c as u32);
            }
        }
        let decode = start.elapsed().as_nanos() as f64 / (chars * rounds as f64);

        let start = Instant::now();
        let mut count = 0usize;
        for _ in 0..rounds {
            count += graphemes(black_box(text.as_str())).count();
        }
        let iter = start.elapsed().as_nanos() as f64 / (chars * rounds as f64);

        assert_eq!(total, count);
        black_box(sum);
        println!(
            "{name}: Breaker::push {push:.2} ns/char (decoding alone {decode:.2}), graphemes {iter:.2} ns/char, \
             {:.2} chars per cluster",
            chars * rounds as f64 / count as f64
        );
    }
}
