//! `<input type="file">` of the HTML preset through the desktop's file
//! dialog (rf-services).
//!
//! The preset makes the input a button that sends the action `html:file`.
//! Give the actions of each frame to [`HtmlFiles::filter`]: it opens a
//! dialog for each such action (with the input's `accept` and `multiple`).
//! Give each event of `Services::take_events` to [`HtmlFiles::answer`]:
//! when it is the answer to one of its dialogs, the input's `files` gets
//! the paths (one per line), the button shows the file names, and the
//! input's `on-change` action is returned (event "change", payload: the
//! paths, one per line).

use renderfi::{Action, NodeId, Ui, Value};
use rf_services::{Event, FileDialog, ParentWindow, RequestId, Services};

/// The action of a file input (see renderfi's HTML preset).
pub const FILE_ACTION: &str = "html:file";

/// The file dialogs that file inputs asked for.
pub struct HtmlFiles {
    parent: ParentWindow,
    asked: Vec<(RequestId, NodeId)>,
}

impl HtmlFiles {
    /// `parent`: the window the dialogs belong to (`rf_app::parent_window`).
    pub fn new(parent: ParentWindow) -> HtmlFiles {
        HtmlFiles { parent, asked: Vec::new() }
    }

    /// Open a dialog for each `html:file` action and pass the other actions on.
    pub fn filter(&mut self, ui: &Ui, services: &mut Services, actions: Vec<Action>) -> Vec<Action> {
        let mut out = Vec::with_capacity(actions.len());
        for a in actions {
            if &*a.name != FILE_ACTION {
                out.push(a);
                continue;
            }
            let id = services.open_files(&dialog_for(ui, a.node).parent(self.parent.clone()));
            self.asked.push((id, a.node));
        }
        out
    }

    /// A services event: when it answers one of the dialogs, the input
    /// gets its files and its `on-change` action comes back (None when it
    /// was cancelled, has no on-change, or is not an answer of ours).
    pub fn answer(&mut self, ui: &mut Ui, event: &Event) -> Option<Action> {
        let Event::Files { request, paths } = event else { return None };
        let k = self.asked.iter().position(|a| a.0 == *request)?;
        let (_, input) = self.asked.swap_remove(k);
        if paths.is_empty() {
            return None;
        }
        let files: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        let text = files.join("\n");
        ui.set(input, "files", text.as_str()).ok()?;
        let shown = match paths.as_slice() {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            many => format!("{} files", many.len()),
        };
        let _ = ui.set(input, "text", shown);
        let name = match ui.get(input, "on-change") {
            Ok(Value::String(s)) if !s.is_empty() => s,
            _ => return None,
        };
        Some(Action { name, event: "change", node: input, target: input, payload: Value::from(text), ..Default::default() })
    }
}

/// The dialog for file input `node`: its `accept` as filters ("image/*",
/// ".png", "image/png"), `multiple` for more than one file.
pub fn dialog_for(ui: &Ui, node: NodeId) -> FileDialog {
    let multiple = matches!(ui.get(node, "multiple"), Ok(Value::Bool(true)));
    let mut d = FileDialog::new(if multiple { "Choose files" } else { "Choose a file" });
    if multiple {
        d = d.multiple();
    }
    let accept = match ui.get(node, "accept") {
        Ok(Value::String(s)) => s.to_string(),
        _ => String::new(),
    };
    let patterns = accept_patterns(&accept);
    if !patterns.is_empty() {
        let p: Vec<&str> = patterns.iter().map(String::as_str).collect();
        d = d.filter(accept.trim(), &p);
    }
    d.filter("All files", &["*"])
}

/// The file name patterns of an `accept` attribute: `.png` is `*.png`, a
/// MIME type its usual extensions, `image/*` the image files. Types it
/// does not know are left out.
pub fn accept_patterns(accept: &str) -> Vec<String> {
    const MIME: &[(&str, &[&str])] = &[
        ("image/png", &["png"]),
        ("image/jpeg", &["jpg", "jpeg"]),
        ("image/gif", &["gif"]),
        ("image/webp", &["webp"]),
        ("image/svg+xml", &["svg"]),
        ("image/bmp", &["bmp"]),
        ("text/plain", &["txt"]),
        ("text/csv", &["csv"]),
        ("text/html", &["html", "htm"]),
        ("application/json", &["json"]),
        ("application/pdf", &["pdf"]),
        ("application/zip", &["zip"]),
        ("audio/mpeg", &["mp3"]),
        ("audio/wav", &["wav"]),
        ("audio/ogg", &["ogg"]),
        ("video/mp4", &["mp4"]),
        ("video/webm", &["webm"]),
    ];
    let mut out: Vec<String> = Vec::new();
    for item in accept.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let item = item.to_ascii_lowercase();
        let ext: Vec<String> = if let Some(e) = item.strip_prefix('.') {
            vec![e.to_string()]
        } else if let Some(group) = item.strip_suffix("/*") {
            MIME.iter().filter(|m| m.0.split('/').next() == Some(group)).flat_map(|m| m.1.iter().map(|e| e.to_string())).collect()
        } else {
            MIME.iter().filter(|m| m.0 == item).flat_map(|m| m.1.iter().map(|e| e.to_string())).collect()
        };
        for e in ext {
            let p = format!("*.{e}");
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_becomes_patterns() {
        assert_eq!(accept_patterns(".png, .JPG"), ["*.png", "*.jpg"]);
        assert_eq!(accept_patterns("image/jpeg"), ["*.jpg", "*.jpeg"]);
        assert!(accept_patterns("image/*").contains(&"*.webp".to_string()));
        assert!(accept_patterns("model/x-unknown").is_empty());
    }

    #[test]
    fn a_chosen_file_goes_to_its_input() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<link rel="preset" href="html"><form><input id="f" type="file" accept="image/*" multiple on-change="picked"></form>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        let f = ui.find("f").unwrap();
        // a click asks for a dialog (here the app would open it)
        let r = ui.layout(f).unwrap().rect;
        let (x, y) = (r.x + 3.0, r.y + 3.0);
        ui.input(renderfi::Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: Default::default() });
        let a = ui.input(renderfi::Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
        assert!(a.iter().any(|a| &*a.name == FILE_ACTION && a.node == f), "{a:?}");
        let d = dialog_for(&ui, f);
        assert!(d.multiple && d.filters[0].patterns.contains(&"*.png".to_string()));
        // the answer of that dialog (no real dialog in a test)
        let mut files = HtmlFiles::new(ParentWindow::None);
        files.asked.push((RequestId(7), f));
        let event = Event::Files { request: RequestId(7), paths: vec!["/tmp/a.png".into(), "/tmp/b.png".into()] };
        let change = files.answer(&mut ui, &event).expect("on-change");
        assert_eq!((&*change.name, change.event, change.payload.as_str()), ("picked", "change", Some("/tmp/a.png\n/tmp/b.png")));
        assert_eq!(ui.get(f, "text").unwrap(), Value::from("2 files"));
        // the form's data has both
        let form = ui.context().node(f).unwrap().parent.unwrap();
        ui.set(f, "name", "pics").unwrap();
        assert_eq!(ui.form_data(form), [("pics".to_string(), "/tmp/a.png".to_string()), ("pics".to_string(), "/tmp/b.png".to_string())]);
        assert!(files.answer(&mut ui, &event).is_none(), "answered once");
    }
}
