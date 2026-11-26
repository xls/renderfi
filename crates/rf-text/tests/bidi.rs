//! Bidi tests against the official Unicode test files.
//!
//! - A small sample of both files is in `tests/data` and always runs
//!   (`scripts/gen_bidi.py` picks its lines).
//! - The full files (15 MB) are not in the repository. Fetch them once with
//!   `sh scripts/fetch_unicode_tests.sh` (into `third_party/unicode/`); then
//!   the two `full_` tests run every case. Without the files those tests
//!   print how to fetch them and pass.

use rf_text::bidi::{self, Bidi, Direction};
use std::path::PathBuf;

const CLASS_SAMPLE: &str = include_str!("data/BidiTestSample.txt");
const CHAR_SAMPLE: &str = include_str!("data/BidiCharacterTestSample.txt");

/// A full test file, or `None` (with a note on how to get it) when it was
/// not fetched.
fn full_file(name: &str) -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/unicode").join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(_) => {
            eprintln!("skipped: {name} is not there; run `sh scripts/fetch_unicode_tests.sh` to fetch it");
            None
        }
    }
}

/// The data lines of a test file: no comments, no empty lines.
fn data_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty())
}

/// Levels as the files write them: a number, or `x` for a removed character.
fn levels(s: &str) -> Vec<Option<u8>> {
    s.split_whitespace().map(|t| t.parse().ok()).collect()
}

fn order(s: &str) -> Vec<usize> {
    s.split_whitespace().map(|t| t.parse().unwrap()).collect()
}

/// Run the algorithm on one line of text and compare. Returns the paragraph level.
fn check(b: &mut Bidi, classes: &[u8], brackets: &[u32], base: Direction, want_levels: &[Option<u8>], want_order: &[usize], what: &str) -> u8 {
    let para = b.resolve(classes, brackets, base);
    let mut got = b.levels.clone();
    bidi::line_levels(classes, &mut got, para);
    assert_eq!(got.len(), want_levels.len(), "{what}");
    for (i, (g, w)) in got.iter().zip(want_levels).enumerate() {
        if let Some(w) = w {
            assert_eq!(g, w, "level of character {i}: {what} ({base:?})\n got {got:?}");
        }
    }
    // the order leaves out the removed characters
    let mut vis = Vec::new();
    bidi::visual_order(&got, &mut vis);
    vis.retain(|&i| want_levels[i].is_some());
    assert_eq!(vis, want_order, "order: {what} ({base:?})");
    para
}

/// Run every case of a file in the form of BidiTest.txt (sequences of
/// classes). Returns the number of cases.
fn run_class_tests(text: &str) -> usize {
    let mut b = Bidi::new();
    let (mut want_levels, mut want_order) = (Vec::new(), Vec::new());
    let mut count = 0;
    for line in data_lines(text) {
        if let Some(l) = line.strip_prefix("@Levels:") {
            want_levels = levels(l);
            continue;
        }
        if let Some(l) = line.strip_prefix("@Reorder:") {
            want_order = order(l);
            continue;
        }
        if line.starts_with('@') {
            continue;
        }
        let (classes, bits) = line.split_once(';').unwrap();
        let classes: Vec<u8> =
            classes.split_whitespace().map(|n| bidi::CLASS_NAMES.iter().position(|c| *c == n).unwrap() as u8).collect();
        let bits: u8 = bits.trim().parse().unwrap();
        for (bit, base) in [(1, Direction::Auto), (2, Direction::Ltr), (4, Direction::Rtl)] {
            if bits & bit != 0 {
                check(&mut b, &classes, &[], base, &want_levels, &want_order, line);
                count += 1;
            }
        }
    }
    count
}

/// Run every case of a file in the form of BidiCharacterTest.txt
/// (sequences of characters). Returns the number of cases.
fn run_character_tests(text: &str) -> usize {
    let mut b = Bidi::new();
    let mut count = 0;
    for line in data_lines(text) {
        let f: Vec<&str> = line.split(';').collect();
        let text: Vec<char> = f[0].split_whitespace().map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()).collect();
        let classes: Vec<u8> = text.iter().map(|&c| bidi::class(c)).collect();
        let brackets: Vec<u32> = text.iter().map(|&c| bidi::bracket(c)).collect();
        let base = match f[1] {
            "0" => Direction::Ltr,
            "1" => Direction::Rtl,
            _ => Direction::Auto,
        };
        let para = check(&mut b, &classes, &brackets, base, &levels(f[3]), &order(f[4]), line);
        assert_eq!(para, f[2].parse::<u8>().unwrap(), "paragraph level: {line}");
        count += 1;
    }
    count
}

#[test]
fn sample_of_bidi_test() {
    let count = run_class_tests(CLASS_SAMPLE);
    assert!(count > 150, "{count} cases");
}

#[test]
fn sample_of_bidi_character_test() {
    let count = run_character_tests(CHAR_SAMPLE);
    assert!(count > 60, "{count} cases");
    // the sample has every kind of text it is picked for
    let has = |cps: &[&str]| data_lines(CHAR_SAMPLE).filter(|l| cps.iter().any(|c| l.split(';').next().unwrap().split(' ').any(|h| h == *c))).count();
    assert!(has(&["2066", "2067", "2068"]) >= 10, "isolates");
    assert!(has(&["202A", "202B", "202D", "202E"]) >= 10, "embeddings and overrides");
    assert!(has(&["0028", "005B", "007B", "2329", "3008"]) >= 10, "brackets");
    assert!(has(&["0031", "0032", "0661", "0662"]) >= 10, "numbers");
}

#[test]
fn full_bidi_test_file() {
    let Some(text) = full_file("BidiTest.txt") else { return };
    let count = run_class_tests(&text);
    assert!(count > 700_000, "{count} cases");
    println!("BidiTest.txt: {count} cases pass");
}

#[test]
fn full_bidi_character_test_file() {
    let Some(text) = full_file("BidiCharacterTest.txt") else { return };
    let count = run_character_tests(&text);
    assert!(count > 90_000, "{count} cases");
    println!("BidiCharacterTest.txt: {count} cases pass");
}
