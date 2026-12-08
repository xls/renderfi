//! rf-port: tools for porting a web app to renderfi, and for porting it
//! again when the web app changes.
//!
//! - [`convert`]: a DOM captured from the running web app (and the JSX
//!   source, when it is given) to RFML of the HTML preset, with a report.
//! - [`diff`]: the structural difference of two captures of a component.
//! - [`map`]: the port map, and the list of what a new web version changed.
//!
//! `tools/rf-port/capture.mjs` takes the captures in headless Chromium.
//! The guide page: docs/guide/howto-port-by-diff.md.

pub mod check;
pub mod convert;
pub mod diff;
pub mod html;
pub mod jsx;
pub mod map;

/// The `display` of each element of a capture, from its box file: the
/// lines `tag .class [x y wxh] display=flex`, one an element in document
/// order. An element with no `display=` has an empty one.
pub fn displays(boxes: &str) -> Vec<String> {
    boxes
        .lines()
        .filter(|l| l.contains('['))
        .map(|l| l.split_whitespace().find_map(|w| w.strip_prefix("display=")).unwrap_or("").to_string())
        .collect()
}
