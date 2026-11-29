//! The caches stay bounded and keep what is used: the text cache with its
//! byte budget, and the process-wide style tables under an animation that
//! makes a new value in every frame.

use crate::frame::TextCache;
use crate::*;
use rf_core::style::TextStyle;
use std::sync::Arc;

#[test]
fn the_text_cache_keeps_to_its_budget_and_keeps_the_text_in_use() {
    let ui = Ui::new();
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    let style = TextStyle::ROOT;
    let mut cache = TextCache::default();
    let budget = 64 << 10;
    cache.set_budget(budget);
    let hot = cache.plain(fonts, &set, "A label that shows all the time", &style, None);
    let mut biggest = 0;
    for i in 0..20_000 {
        let before = cache.counts().1;
        cache.plain(fonts, &set, &format!("a text that shows once: {i}"), &style, None);
        biggest = biggest.max(cache.counts().1.saturating_sub(before));
        // the label is used in every frame: it stays, it is not laid out again
        let again = cache.plain(fonts, &set, "A label that shows all the time", &style, None);
        assert!(Arc::ptr_eq(&hot, &again), "the label was laid out again at {i}");
        let (_, bytes, _) = cache.counts();
        assert!(bytes <= 2 * budget + 2 * biggest, "{bytes} bytes at {i}");
    }
    let (entries, _, evicted) = cache.counts();
    assert!(evicted > 10_000, "old text goes: {evicted} dropped");
    assert!(entries > 10 && entries < 2_000, "{entries} entries");
}

#[test]
fn a_full_text_cache_still_gives_the_same_layouts() {
    let ui = Ui::new();
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    let style = TextStyle::ROOT;
    let mut small = TextCache::default();
    small.set_budget(4 << 10);
    let mut big = TextCache::default();
    for round in 0..3 {
        for i in 0..300 {
            let text = format!("word {i} and some more words {}", i % 7);
            let wrap = Some(40.0 + (i % 5) as f32 * 30.0);
            let a = small.plain(fonts, &set, &text, &style, wrap);
            let b = big.plain(fonts, &set, &text, &style, wrap);
            assert_eq!((a.width, a.height, a.lines.len()), (b.width, b.height, b.lines.len()), "{text} in round {round}");
        }
    }
}
