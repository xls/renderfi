//! The text that getComputedStyle gives for a shorthand, made from the
//! computed values of its longhands, as Chromium writes it: `padding: 2px
//! 10px`, `border: 2px dashed rgb(0, 0, 255)`, `flex: 1 1 0%`. The form
//! the rules used does not count: `padding` or its four sides give the
//! same text. Where the longhands cannot be written as the shorthand
//! (`border` with sides that differ) the text is empty, as in browsers.

use crate::shorthand::{commas, longhands};

/// The initial value of a longhand as getComputedStyle writes it, for the
/// longhands whose renderfi value is an empty text when nothing sets them.
pub fn initial_value(name: &str) -> Option<&'static str> {
    Some(match name {
        "background-image" | "mask-image" | "list-style-image" | "grid-template-rows" | "grid-template-columns" | "grid-template-areas" | "animation-name" | "border-image-source" => "none",
        "background-repeat" | "mask-repeat" => "repeat",
        "background-attachment" => "scroll",
        "background-position" | "mask-position" => "0% 0%",
        "background-size" | "mask-size" => "auto",
        "background-origin" => "padding-box",
        "background-clip" | "mask-origin" | "mask-clip" => "border-box",
        "mask-composite" => "add",
        "mask-mode" => "match-source",
        "transition-property" => "all",
        "transition-duration" | "transition-delay" | "animation-duration" | "animation-delay" => "0s",
        "transition-timing-function" | "animation-timing-function" => "ease",
        "transition-behavior" | "animation-direction" => "normal",
        "animation-iteration-count" => "1",
        "animation-fill-mode" => "none",
        "animation-play-state" => "running",
        "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" => "auto",
        "border-top-left-radius" | "border-top-right-radius" | "border-bottom-right-radius" | "border-bottom-left-radius" => "0px",
        _ => return None,
    })
}

/// A time as getComputedStyle writes it: in seconds (`200ms` is `0.2s`).
/// Other text stays.
pub fn seconds(t: &str) -> String {
    let t = t.trim();
    match t.strip_suffix("ms").and_then(|n| n.parse::<f64>().ok()) {
        Some(ms) => format!("{}s", ms / 1000.0),
        None => t.to_string(),
    }
}

/// The value of longhand `n`: what `get` gives, or the initial value when
/// that is empty. Times are in seconds.
fn value(get: &mut dyn FnMut(&str) -> String, n: &str) -> String {
    let t = get(n);
    let t = t.trim();
    let t = if t.is_empty() { initial_value(n).unwrap_or("") } else { t };
    if n.ends_with("-duration") || n.ends_with("-delay") {
        return commas(t).iter().map(|x| seconds(x)).collect::<Vec<_>>().join(", ");
    }
    t.to_string()
}

/// Top, right, bottom and left in the shortest form: `1px` for four
/// equal sides, `1px 2px` when top and bottom and the two sides are equal.
fn four(s: &[String]) -> String {
    let n = if s[3] != s[1] {
        4
    } else if s[2] != s[0] {
        3
    } else if s[1] != s[0] {
        2
    } else {
        1
    };
    s[..n].join(" ")
}

/// The words that are not empty, with a space between them.
fn words(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// Item `i` of a list of values with commas, the list repeated when it is
/// shorter (as CSS does with the lists of layers and of transitions).
fn item(list: &[String], i: usize) -> &str {
    if list.is_empty() { "" } else { &list[i % list.len()] }
}

fn list(text: &str) -> Vec<String> {
    commas(text).into_iter().map(str::to_string).collect()
}

/// How getComputedStyle writes the shorthand `name` (Chromium's text),
/// from the computed values of its longhands: `get` gives the CSS text of
/// a longhand (empty for its initial value; colors as `rgb()`, lengths in
/// px). `Some("")` where the longhands cannot be written as the shorthand.
/// `None` for a name this does not write.
pub fn serialize_shorthand(name: &str, get: &mut dyn FnMut(&str) -> String) -> Option<String> {
    let mut v = |n: &str| value(get, n);
    Some(match name {
        "margin" | "padding" | "inset" | "scroll-padding" | "scroll-margin" | "border-width" | "border-style" | "border-color" => {
            let sides: Vec<String> = longhands(name)?.iter().map(|n| v(n)).collect();
            four(&sides)
        }
        // each corner across, then (after a `/`) down when that differs
        "border-radius" => {
            let corners: Vec<(String, String)> = longhands(name)?
                .iter()
                .map(|n| {
                    let c = v(n);
                    let mut t = c.split_whitespace();
                    let across = t.next().unwrap_or("0px").to_string();
                    let down = t.next().map_or_else(|| across.clone(), str::to_string);
                    (across, down)
                })
                .collect();
            let across = four(&corners.iter().map(|c| c.0.clone()).collect::<Vec<_>>());
            let down = four(&corners.iter().map(|c| c.1.clone()).collect::<Vec<_>>());
            if across == down { across } else { format!("{across} / {down}") }
        }
        "gap" | "overflow" | "overscroll-behavior" | "place-items" | "place-content" | "place-self" => {
            let names = longhands(name)?;
            let (a, b) = (v(&names[0]), v(&names[1]));
            if a == b { a } else { format!("{a} {b}") }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let names = longhands(name)?;
            words(&[&v(&names[0]), &v(&names[1]), &v(&names[2])])
        }
        // all four sides alike, else nothing
        "border" => {
            let sides = ["border-top", "border-right", "border-bottom", "border-left"].map(|s| serialize_shorthand(s, get).unwrap_or_default());
            if sides.iter().all(|s| *s == sides[0]) { sides[0].clone() } else { String::new() }
        }
        // (Chromium writes the color first)
        "outline" => words(&[&v("outline-color"), &v("outline-style"), &v("outline-width")]),
        "flex" => words(&[&v("flex-grow"), &v("flex-shrink"), &v("flex-basis")]),
        "flex-flow" => words(&[&v("flex-direction"), &v("flex-wrap")]),
        "list-style" => words(&[&v("list-style-position"), &v("list-style-image"), &v("list-style-type")]),
        "columns" => {
            let (w, c) = (v("column-width"), v("column-count"));
            match (w == "auto", c == "auto") {
                (true, true) => "auto".into(),
                (true, false) => c,
                (false, true) => w,
                _ => format!("{w} {c}"),
            }
        }
        "grid-row" | "grid-column" => {
            let (s, e) = (v(&format!("{name}-start")), v(&format!("{name}-end")));
            if e == "auto" { s } else { format!("{s} / {e}") }
        }
        // the lines that are auto at the end are left out
        "grid-area" => {
            let mut parts = vec![v("grid-row-start"), v("grid-column-start"), v("grid-row-end"), v("grid-column-end")];
            while parts.len() > 1 && parts.last().is_some_and(|p| p == "auto") {
                parts.pop();
            }
            parts.join(" / ")
        }
        "grid-template" => {
            let (rows, columns, areas) = (v("grid-template-rows"), v("grid-template-columns"), v("grid-template-areas"));
            if areas == "none" {
                if rows == "none" && columns == "none" { "none".into() } else { format!("{rows} / {columns}") }
            } else {
                // each row of areas with its size: `"a b" 10px "c d" 20px / 30px 40px`
                let names = quoted(&areas);
                let sizes: Vec<&str> = rows.split_whitespace().collect();
                if names.len() != sizes.len() {
                    return Some(String::new());
                }
                let rows: Vec<String> = names.iter().zip(&sizes).map(|(n, s)| format!("{n} {s}")).collect();
                format!("{} / {columns}", rows.join(" "))
            }
        }
        // the line, then what is not the initial value
        "text-decoration" => {
            let (line, style, color, thickness) = (v("text-decoration-line"), v("text-decoration-style"), v("text-decoration-color"), v("text-decoration-thickness"));
            let text = words(&[if line == "none" { "" } else { &line }, if thickness == "auto" { "" } else { &thickness }, if style == "solid" { "" } else { &style }, if color == "currentcolor" { "" } else { &color }]);
            if text.is_empty() { "none".into() } else { text }
        }
        "font" => {
            // (a variant the shorthand cannot say: nothing, as in Chromium)
            for n in ["font-variant-ligatures", "font-variant-numeric", "font-variant-east-asian", "font-variant-alternates", "font-variant-position"] {
                let x = v(n);
                if !x.is_empty() && x != "normal" {
                    return Some(String::new());
                }
            }
            let (style, caps, weight, stretch) = (v("font-style"), v("font-variant-caps"), v("font-weight"), v("font-stretch"));
            let (size, line, family) = (v("font-size"), v("line-height"), v("font-family"));
            let normal = |x: &str| x.is_empty() || x == "normal";
            let size = if normal(&line) { size } else { format!("{size} / {line}") };
            words(&[if normal(&style) { "" } else { &style }, if normal(&caps) { "" } else { &caps }, if normal(&weight) || weight == "400" { "" } else { &weight }, if normal(&stretch) || stretch == "100%" { "" } else { &stretch }, &size, &family])
        }
        // the layers, the color in the last one
        "background" => {
            let lists = ["background-image", "background-repeat", "background-attachment", "background-position", "background-size", "background-origin", "background-clip"].map(|n| list(&v(n)));
            let color = v("background-color");
            let n = lists[0].len().max(1);
            let layers: Vec<String> = (0..n)
                .map(|i| {
                    let [image, repeat, attach, position, size, origin, clip] = [0, 1, 2, 3, 4, 5, 6].map(|k| item(&lists[k], i));
                    let last = if i + 1 == n { color.as_str() } else { "" };
                    words(&[last, image, repeat, attach, position, "/", size, origin, clip])
                })
                .collect();
            layers.join(", ")
        }
        // the image, then what is not the initial value
        "mask" => {
            let names = ["mask-image", "mask-position", "mask-size", "mask-repeat", "mask-origin", "mask-clip", "mask-composite", "mask-mode"];
            let lists = names.map(|n| list(&v(n)));
            let n = lists[0].len().max(1);
            let layers: Vec<String> = (0..n)
                .map(|i| {
                    let x: Vec<&str> = (0..names.len()).map(|k| item(&lists[k], i)).collect();
                    let initial = |k: usize| initial_value(names[k]) == Some(x[k]);
                    let size = if initial(2) { String::new() } else { format!("/ {}", x[2]) };
                    let position = if initial(1) && size.is_empty() { "" } else { x[1] };
                    let origin_clip = if initial(4) && initial(5) { String::new() } else { format!("{} {}", x[4], x[5]) };
                    words(&[x[0], position, &size, if initial(3) { "" } else { x[3] }, &origin_clip, if initial(6) { "" } else { x[6] }, if initial(7) { "" } else { x[7] }])
                })
                .collect();
            layers.join(", ")
        }
        "transition" => {
            let names = ["transition-property", "transition-duration", "transition-timing-function", "transition-delay", "transition-behavior"];
            let lists = names.map(|n| list(&v(n)));
            let items: Vec<String> = (0..lists[0].len().max(1))
                .map(|i| {
                    let [property, duration, timing, delay, behavior] = [0, 1, 2, 3, 4].map(|k| item(&lists[k], i));
                    let zero_delay = delay == "0s";
                    let text = words(&[if property == "all" { "" } else { property }, if duration == "0s" && zero_delay { "" } else { duration }, if timing == "ease" { "" } else { timing }, if zero_delay { "" } else { delay }, if behavior == "normal" { "" } else { behavior }]);
                    if text.is_empty() { "all".into() } else { text }
                })
                .collect();
            items.join(", ")
        }
        "animation" => {
            let names = ["animation-duration", "animation-timing-function", "animation-delay", "animation-iteration-count", "animation-direction", "animation-fill-mode", "animation-play-state", "animation-name"];
            let lists = names.map(|n| list(&v(n)));
            let items: Vec<String> = (0..lists[7].len().max(1))
                .map(|i| {
                    let [duration, timing, delay, count, direction, fill, play, name] = [0, 1, 2, 3, 4, 5, 6, 7].map(|k| item(&lists[k], i));
                    let zero_delay = delay == "0s";
                    let text = words(&[
                        if duration == "0s" && zero_delay { "" } else { duration },
                        if timing == "ease" { "" } else { timing },
                        if zero_delay { "" } else { delay },
                        if count == "1" { "" } else { count },
                        if direction == "normal" { "" } else { direction },
                        if fill == "none" { "" } else { fill },
                        if play == "running" { "" } else { play },
                        if name == "none" { "" } else { name },
                    ]);
                    if text.is_empty() { "none".into() } else { text }
                })
                .collect();
            items.join(", ")
        }
        _ => return None,
    })
}

/// The quoted strings of `text` (`"a b" "c d"`), with their quotes.
fn quoted(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['"', '\'']) {
        let q = rest.as_bytes()[start] as char;
        let Some(len) = rest[start + 1..].find(q) else { break };
        out.push(&rest[start..start + len + 2]);
        rest = &rest[start + len + 2..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, values: &[(&str, &str)]) -> String {
        serialize_shorthand(name, &mut |n| values.iter().find(|(k, _)| *k == n).map_or(String::new(), |(_, v)| v.to_string())).unwrap()
    }

    #[test]
    fn sides_take_the_shortest_form() {
        let pad = |t, r, b, l| text("padding", &[("padding-top", t), ("padding-right", r), ("padding-bottom", b), ("padding-left", l)]);
        assert_eq!(pad("5px", "5px", "5px", "5px"), "5px");
        assert_eq!(pad("2px", "10px", "2px", "10px"), "2px 10px");
        assert_eq!(pad("7px", "10px", "2px", "10px"), "7px 10px 2px");
        assert_eq!(pad("1px", "2px", "3px", "4px"), "1px 2px 3px 4px");
        let corners = [("border-top-left-radius", "2px 6px"), ("border-top-right-radius", "4px"), ("border-bottom-right-radius", "4px"), ("border-bottom-left-radius", "4px")];
        assert_eq!(text("border-radius", &corners), "2px 4px 4px / 6px 4px 4px");
        assert_eq!(text("border-radius", &[]), "0px");
    }

    #[test]
    fn lists_leave_out_initial_values() {
        assert_eq!(text("transition", &[]), "all");
        assert_eq!(text("transition", &[("transition-property", "opacity, color"), ("transition-duration", "200ms, 1s"), ("transition-timing-function", "ease, linear"), ("transition-delay", "0s, 2s")]), "opacity 0.2s, color 1s linear 2s");
        assert_eq!(text("transition", &[("transition-property", "opacity"), ("transition-delay", "1s")]), "opacity 0s 1s");
        assert_eq!(text("animation", &[]), "none");
        assert_eq!(text("animation", &[("animation-name", "spin"), ("animation-duration", "1s"), ("animation-timing-function", "linear"), ("animation-iteration-count", "infinite")]), "1s linear infinite spin");
        assert_eq!(text("text-decoration", &[("text-decoration-line", "underline"), ("text-decoration-style", "wavy"), ("text-decoration-color", "rgb(0, 0, 255)"), ("text-decoration-thickness", "2px")]), "underline 2px wavy rgb(0, 0, 255)");
        assert_eq!(text("mask", &[]), "none");
        assert_eq!(text("grid-area", &[("grid-row-start", "1"), ("grid-row-end", "3")]), "1 / auto / 3");
        assert_eq!(text("grid-template", &[("grid-template-areas", "\"a b\" \"c d\""), ("grid-template-rows", "10px 20px"), ("grid-template-columns", "30px 40px")]), "\"a b\" 10px \"c d\" 20px / 30px 40px");
        assert_eq!(text("background", &[("background-color", "rgb(0, 0, 255)")]), "rgb(0, 0, 255) none repeat scroll 0% 0% / auto padding-box border-box");
    }
}
