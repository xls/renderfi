//! Loads the RFML that the converter wrote into renderfi, with the HTML
//! preset, rf-widgets and the web's stylesheets, and gives what renderfi
//! reports: the problems that stop the load, then the warnings of the
//! first update (an attribute, element or CSS value it does not read).

use renderfi::Ui;

/// The messages of renderfi for `rfml`, with these stylesheets (name, CSS).
pub fn check(rfml: &str, css: &[(String, String)], size: (f32, f32)) -> Vec<String> {
    let mut ui = Ui::new();
    match rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()) {
        Ok(w) => w.attach(&mut ui),
        Err(e) => return vec![format!("rf-widgets: {e:?}")],
    }
    ui.use_html_preset();
    let mut out = Vec::new();
    for (name, text) in css {
        if let Err(problems) = ui.set_stylesheet(name, text) {
            out.extend(problems.iter().map(|p| format!("{name}:{}: {}", p.pos, p.message)));
        }
    }
    let markup = wrap(rfml);
    match ui.load_markup(&markup) {
        Ok(root) => {
            if let Err(e) = ui.set_root(root) {
                out.push(format!("set_root: {e:?}"));
                return out;
            }
            ui.update(size.0, size.1);
            out.extend(ui.take_warnings());
        }
        Err(problems) => {
            for p in problems {
                // the place, with the line of the output (before the wrap)
                let line = p.pos.line.saturating_sub(1) as usize;
                out.push(format!("line {}:{}: {}", line, p.pos.col, p.message));
            }
        }
    }
    out
}

/// The markup with one root: what follows the preset line goes into a
/// `<body>` (a component file, or several elements). The body adds one
/// line, so a problem's line is one past the output's.
fn wrap(rfml: &str) -> String {
    let (first, rest) = rfml.split_once('\n').unwrap_or((rfml, ""));
    let trimmed = rest.trim_start();
    if trimmed.starts_with("<html") || trimmed.starts_with("<body") {
        return rfml.to_string();
    }
    format!("{first}\n<body>\n{rest}\n</body>\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_page_has_no_message() {
        let m = check("<link rel=\"preset\" href=\"html\" bindings>\n<div class=\"a\"><p>{n} left</p></div>\n", &[], (400.0, 300.0));
        assert!(m.is_empty(), "{m:?}");
    }

    #[test]
    fn an_unknown_attribute_is_a_warning() {
        let m = check("<link rel=\"preset\" href=\"html\">\n<div frobnicate=\"1\">x</div>\n", &[], (400.0, 300.0));
        assert!(m.iter().any(|w| w.contains("frobnicate")), "{m:?}");
    }
}
