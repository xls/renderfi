//! What a page of new rows costs when it lands at the end of a feed
//! (tests/common/feed_page.rs): the work of the style pass, as counts.
//! The counts are those of the new nodes. They do not grow with the
//! length of the list, and each has a limit per new node, so that a
//! change that makes the landing cost more fails here. The allocations
//! are counted in tests/feed_landing.rs; the times are in
//! docs/perf-log.md, section 19.

use crate::frame::Totals;
use crate::*;

#[path = "../tests/common/feed_page.rs"]
mod feed_page;

/// The rows that land.
const NEW: usize = 5;
/// Rules asked per new node (`Totals::rule_tests`). The sheets of the
/// page have 600 rules for other screens and 120 `:has()` rules.
const RULE_TESTS: u64 = 30;

/// What the frame of a landing did: the counts, and the nodes that came.
fn landing(len: usize) -> (Totals, u64) {
    let mut ui = feed_page::feed(len);
    let (before, nodes) = (ui.frame.totals, ui.stats().nodes);
    feed_page::land(&mut ui, len, NEW);
    let t = ui.frame.totals;
    let work = Totals {
        updates: t.updates - before.updates,
        styled: t.styled - before.styled,
        matched: t.matched - before.matched,
        memo_hits: t.memo_hits - before.memo_hits,
        rule_tests: t.rule_tests - before.rule_tests,
        sheets: t.sheets - before.sheets,
        computed: t.computed - before.computed,
        named: t.named - before.named,
    };
    (work, (ui.stats().nodes - nodes) as u64)
}

#[test]
fn new_rows_cost_the_same_at_the_end_of_a_long_list() {
    let (short, nodes) = landing(12);
    let (long, long_nodes) = landing(96);
    println!("{NEW} rows, {nodes} nodes, after 12 rows: {short:?}");
    println!("{NEW} rows, {long_nodes} nodes, after 96 rows: {long:?}");
    assert_eq!(nodes, long_nodes, "the same rows land");
    // the new nodes are styled, and the row that was the last one
    assert!(short.styled <= nodes + 3 * NEW as u64, "{} nodes styled for {nodes} new nodes", short.styled);
    assert_eq!(short.matched, nodes, "only the new nodes are matched");
    assert!(short.rule_tests <= RULE_TESTS * nodes, "{} rules asked for {nodes} new nodes: over {RULE_TESTS} per node", short.rule_tests);
    // (the names in use follow the tree: the new nodes, and the nodes around them that changed)
    assert!(short.named <= nodes + 3 * NEW as u64, "the names of {} nodes were read for {nodes} new nodes", short.named);
    assert_eq!(short, long, "the work does not grow with the list");
}
