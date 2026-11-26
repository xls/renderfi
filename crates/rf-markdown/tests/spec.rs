//! The parser against examples from the CommonMark and GFM specs
//! (tests/spec.txt, in the spec's own format).

const SPEC: &str = include_str!("spec.txt");
const FENCE: &str = "````````````````````````````````";

/// (line number, markdown, html) of every example.
fn examples() -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    let mut lines = SPEC.lines().enumerate();
    while let Some((n, line)) = lines.next() {
        if line != format!("{FENCE} example") {
            continue;
        }
        let (mut md, mut html, mut in_html) = (String::new(), String::new(), false);
        for (_, l) in lines.by_ref() {
            if l == FENCE {
                break;
            }
            if l == "." && !in_html {
                in_html = true;
                continue;
            }
            let target = if in_html { &mut html } else { &mut md };
            target.push_str(&l.replace('→', "\t"));
            target.push('\n');
        }
        out.push((n + 1, md, html));
    }
    out
}

#[test]
fn spec_examples() {
    let all = examples();
    assert!(all.len() > 100, "{} examples", all.len());
    let mut failed = Vec::new();
    for (line, md, html) in &all {
        let got = rf_markdown::to_html(&rf_markdown::parse(md));
        if &got != html {
            failed.push(format!("example at line {line}:\n--- markdown\n{md}--- expected\n{html}--- got\n{got}"));
        }
    }
    assert!(failed.is_empty(), "{} of {} examples fail:\n\n{}", failed.len(), all.len(), failed.join("\n"));
}
