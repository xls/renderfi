//! Build the system font index and print what it found and how long it took.
//!
//! ```text
//! cargo run --release -p rf-text --example font_index [-- --real]
//! ```
//!
//! By default a temp cache file is used. With `--real` the real cache file
//! of the user is removed and written again.

use rf_text::system::{FontIndex, Want, cache_path, font_dirs};
use rf_util::time::Instant;

fn main() {
    let real = std::env::args().any(|a| a == "--real");
    let temp = std::env::temp_dir().join(format!("renderfi-font-index-{}.bin", std::process::id()));
    let cache = match cache_path() {
        Some(path) if real => path,
        _ => temp.clone(),
    };

    let t = Instant::now();
    let dirs = font_dirs();
    let dirs_time = t.elapsed();
    println!("font dirs ({:.2} ms):", ms(dirs_time));
    for d in &dirs {
        println!("  {}", d.display());
    }

    let _ = std::fs::remove_file(&cache);
    let t = Instant::now();
    let index = FontIndex::scan(&dirs, Some(&cache));
    let cold = t.elapsed();

    // Warm: the cache has every file. Take the best and the middle of some runs.
    let mut warm = Vec::new();
    let mut parsed_warm = 0;
    for _ in 0..20 {
        let t = Instant::now();
        let again = FontIndex::scan(&dirs, Some(&cache));
        warm.push(t.elapsed());
        parsed_warm += again.parsed_files();
        assert_eq!(again.faces(), index.faces());
    }
    warm.sort();

    let families: std::collections::HashSet<&str> = index.faces().iter().map(|f| f.family.as_str()).collect();
    let ranges: usize = index.faces().iter().map(|f| f.coverage.ranges().len()).sum();
    println!("files: {}  faces: {}  families: {}", index.file_count(), index.faces().len(), families.len());
    println!("cold: {:.2} ms ({} files parsed)", ms(cold), index.parsed_files());
    println!(
        "warm: {:.2} ms best, {:.2} ms median of {} runs ({} files parsed)",
        ms(warm[0]),
        ms(warm[warm.len() / 2]),
        warm.len(),
        parsed_warm
    );
    println!("warm with font_dirs(): about {:.2} ms", ms(warm[warm.len() / 2] + dirs_time));
    let size = std::fs::metadata(&cache).map_or(0, |m| m.len());
    println!("cache: {} bytes ({} ranges over all faces) at {}", size, ranges, cache.display());

    let text = Want::default();
    let samples: &[(&str, char, Want)] = &[
        ("Latin A", 'A', text),
        ("Latin A, monospace", 'A', Want { monospace: true, ..text }),
        ("Latin A, serif bold", 'A', Want { serif: true, weight: 700, ..text }),
        ("Cyrillic", '\u{416}', text),
        ("Greek", '\u{3A9}', text),
        ("Arabic alef", '\u{627}', text),
        ("Hebrew alef", '\u{5D0}', text),
        ("Devanagari", '\u{915}', text),
        ("Thai", '\u{E01}', text),
        ("Han U+4E2D", '\u{4E2D}', text),
        ("Han U+4E2D, serif", '\u{4E2D}', Want { serif: true, ..text }),
        ("Hiragana", '\u{3042}', text),
        ("Hangul", '\u{D55C}', text),
        ("Arrow U+2192", '\u{2192}', text),
        ("Math U+2211", '\u{2211}', text),
        ("Box drawing, monospace", '\u{2500}', Want { monospace: true, ..text }),
        ("Emoji U+1F600, emoji", '\u{1F600}', Want { emoji: true, ..text }),
        ("Emoji U+1F600, text", '\u{1F600}', text),
        ("Heart U+2764, emoji", '\u{2764}', Want { emoji: true, ..text }),
        ("Heart U+2764, text", '\u{2764}', text),
        ("Private use U+E0B0", '\u{E0B0}', text),
        ("Egyptian U+13000", '\u{13000}', text),
    ];
    println!("fallback picks:");
    let t = Instant::now();
    let picks: Vec<Option<usize>> = samples.iter().map(|(_, c, want)| index.fallback(*c, want)).collect();
    let pick_time = t.elapsed();
    for ((label, _, _), pick) in samples.iter().zip(&picks) {
        match pick.map(|i| &index.faces()[i]) {
            Some(f) => println!(
                "  {label:26} {} (weight {}{}) {}#{}",
                f.family,
                f.weight,
                if f.italic { ", italic" } else { "" },
                f.path.display(),
                f.index
            ),
            None => println!("  {label:26} none"),
        }
    }
    println!("  ({} picks in {:.2} ms, the first one builds the name table)", picks.len(), ms(pick_time));

    println!("family matches:");
    let bold_italic = Want { weight: 700, italic: true, ..text };
    let named = ["Noto Sans", "Noto Sans Mono"].map(|n| (n, index.match_family(n, &bold_italic)));
    let generic = ["serif", "sans-serif", "monospace", "system-ui", "cursive", "fantasy", "emoji", "math"]
        .map(|n| (n, index.match_generic(n, &text)));
    for (name, m) in named.iter().chain(&generic) {
        match m {
            Some(m) => {
                let f = &index.faces()[m.face];
                println!(
                    "  {name:16} {} (weight {}{}){}{}",
                    f.family,
                    f.weight,
                    if f.italic { ", italic" } else { "" },
                    if m.synth_bold { " + synthetic bold" } else { "" },
                    if m.synth_oblique { " + synthetic oblique" } else { "" }
                );
            }
            None => println!("  {name:16} none"),
        }
    }

    if !real {
        let _ = std::fs::remove_file(&temp);
    }
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
