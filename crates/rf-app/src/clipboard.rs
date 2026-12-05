//! The clipboard of a window, for its `Ui`.
//!
//! renderfi keeps what the user copies and pastes as requests
//! (`renderfi::ClipboardRequest`): the keys of the platform in text
//! fields, rich text and native widgets (the code editor), the edit menu,
//! the primary selection on Linux. [`ClipboardHost`] moves the requests to
//! the window's clipboard and the answers back to the UI. [`AppWindow`]
//! (and so the C API's run loop) has one, so copy and paste need no app
//! code. An app with a loop of its own keeps one per window.
//!
//! [`AppWindow`]: crate::AppWindow

use renderfi::{Action, ClipboardRequest, EditCommand, Input, Ui};
use rf_platform as pf;

/// Moves a `Ui`'s clipboard requests to a window and the answers back.
#[derive(Debug, Default)]
pub struct ClipboardHost {
    /// Answers (`Event::ClipboardData`) still to come: for the clipboard
    /// (rich pastes) and for the primary selection.
    waiting: [u32; 2],
}

/// The platform's name of a selection.
fn selection(primary: bool) -> pf::Selection {
    if primary { pf::Selection::Primary } else { pf::Selection::Clipboard }
}

impl ClipboardHost {
    pub fn new() -> ClipboardHost {
        ClipboardHost::default()
    }

    /// Carry out what the UI asked for since the last call. Call it after
    /// each event given to the UI (cheap when nothing was asked).
    pub fn serve(&mut self, window: &mut pf::Window, ui: &mut Ui) {
        for request in ui.take_clipboard_requests() {
            self.request(window, request);
        }
    }

    /// Carry out one request.
    pub fn request(&mut self, window: &mut pf::Window, request: ClipboardRequest) {
        match request {
            ClipboardRequest::Set { primary, clip } => {
                // (the text moves into the data: no copy of a big text)
                let mut data = pf::MimeData::new().with(pf::mime::TEXT, clip.text.into_bytes());
                if let Some(html) = &clip.html {
                    data = data.with_html(html);
                }
                window.set_clipboard_data(selection(primary), data);
            }
            // plain text: the platform tries every text format there is
            ClipboardRequest::Paste { primary: false, rich: false } => window.request_clipboard(),
            ClipboardRequest::Paste { primary, rich } => {
                self.waiting[primary as usize] += 1;
                let mimes: &[&str] = if rich { &[pf::mime::HTML, pf::mime::TEXT] } else { &[pf::mime::TEXT] };
                window.request_clipboard_data(selection(primary), mimes);
            }
        }
    }

    /// An answer of the clipboard: pasted into the UI (`Input::Paste`,
    /// which is `Ui::paste`). `Some` with the UI's actions when the event
    /// was such an answer, `None` for other events (and for data the app
    /// asked for itself). An app whose input goes through code of its own
    /// first uses [`ClipboardHost::paste_input`] and gives the input there.
    pub fn answer(&mut self, ui: &mut Ui, event: &pf::Event) -> Option<Vec<Action>> {
        self.paste_input(event).map(|input| ui.input(input))
    }

    /// The paste in an answer of the clipboard, as the UI's input: `Some`
    /// when the event was such an answer (an empty one pastes nothing),
    /// `None` for other events (and for data the app asked for itself).
    pub fn paste_input(&mut self, event: &pf::Event) -> Option<Input> {
        match event {
            pf::Event::Clipboard { text, .. } => Some(Input::Paste { text: text.clone(), html: None }),
            pf::Event::ClipboardData { selection, data, .. } => {
                let waiting = &mut self.waiting[(*selection == pf::Selection::Primary) as usize];
                if *waiting == 0 {
                    return None;
                }
                *waiting -= 1;
                let Some(item) = data else { return Some(Input::Paste { text: None, html: None }) };
                let text = item.text();
                Some(if pf::same_mime(&item.mime, pf::mime::HTML) { Input::Paste { text: None, html: text } } else { Input::Paste { text, html: None } })
            }
            _ => None,
        }
    }
}

/// A screen reader's copy, cut and paste (actions named
/// `rf_access::CLIPBOARD`) run as edit commands on the UI, whose requests
/// the window's [`ClipboardHost`] serves. The other actions come back,
/// with what the commands caused (a cut's `on-change`).
/// [`crate::AppWindow::access_actions`] does this by itself.
pub fn clipboard_actions(ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
    if !actions.iter().any(|a| &*a.name == rf_access::CLIPBOARD) {
        return actions;
    }
    let mut out = Vec::with_capacity(actions.len());
    for a in actions {
        match EditCommand::from_name(a.event).filter(|_| &*a.name == rf_access::CLIPBOARD) {
            Some(command) => out.extend(ui.edit_command(command)),
            None => out.push(a),
        }
    }
    out
}
