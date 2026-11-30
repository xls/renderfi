//! Limits for SVG text that is not trusted (docs/security.md): `var()`
//! lookups, SVG text inside `<image>` elements, and the bytes of an image
//! file that `<use>` shows many times.

use rf_util::time::Instant;

/// The count of lookups has a limit too. Values that are empty make no
/// text, so a length limit alone does not see them: 8 references on 15
/// levels are 8^15 lookups.
#[test]
fn var_lookups_have_a_limit() {
    let (levels, refs) = (15, 8);
    let mut style = String::from("--v0: ;");
    for i in 1..=levels {
        style.push_str(&format!("--v{i}:{};", format!("var(--v{}) ", i - 1).repeat(refs)));
    }
    style.push_str(&format!("fill:var(--v{levels}) red"));
    let svg = format!("<svg width=\"10\" height=\"10\"><rect width=\"1\" height=\"1\" style=\"{style}\"/></svg>");
    let t = Instant::now();
    let r = rf_svg::parse(&svg);
    let secs = t.elapsed().as_secs_f64();
    assert!(r.is_ok());
    assert!(secs < 5.0, "an SVG of {} bytes took {secs:.1} s to parse", svg.len());
}

/// `<use>` shows an `<image>` with an SVG inside again, and each copy was
/// parsed again: 64000 copies of a 100 KB text are 6.4 GB to parse. The
/// nested text one picture parses has a limit now.
#[test]
fn use_cannot_parse_a_nested_svg_without_end() {
    let inner = format!("%3Csvg xmlns=%27http://www.w3.org/2000/svg%27%3E%3C!--{}--%3E%3C/svg%3E", "x".repeat(100_000));
    let group = |id: &str, of: &str, n: usize| format!("<g id=\"{id}\">{}</g>", format!("<use href=\"#{of}\"/>").repeat(n));
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><image id=\"i\" width=\"1\" height=\"1\" href=\"data:image/svg+xml,{inner}\"/>{}{}</defs>{}</svg>",
        group("a", "i", 40),
        group("b", "a", 40),
        group("c", "b", 40),
    );
    let t = Instant::now();
    let r = rf_svg::parse(&svg);
    let secs = t.elapsed().as_secs_f64();
    assert!(r.is_ok());
    assert!(secs < 20.0, "an SVG of {} bytes took {secs:.1} s to parse", svg.len());
}

/// The copies of an `<image>` that `<use>` makes share the bytes of the file.
#[test]
fn use_copies_of_an_image_share_its_file() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><image id=\"i\" width=\"1\" height=\"1\" href=\"data:image/png;base64,iVBORw==\"/></defs><use href=\"#i\"/><use href=\"#i\" x=\"2\"/><image width=\"1\" height=\"1\" href=\"data:image/png;base64,iVBORw==\"/></svg>";
    fn images<'a>(nodes: &'a [rf_svg::Node], out: &mut Vec<&'a rf_svg::Image>) {
        for n in nodes {
            match n {
                rf_svg::Node::Image(i) => out.push(i),
                rf_svg::Node::Group(g) => images(&g.children, out),
                _ => {}
            }
        }
    }
    let parsed = rf_svg::parse(svg).unwrap();
    let mut found = Vec::new();
    images(&parsed.nodes, &mut found);
    assert_eq!(found.len(), 3);
    assert!(std::sync::Arc::ptr_eq(&found[0].data, &found[1].data), "two copies of one element: one file");
    assert!(!std::sync::Arc::ptr_eq(&found[0].data, &found[2].data), "another element: its own file");
    assert_eq!(&found[2].data[..], &[0x89, 0x50, 0x4e, 0x47]);
}
