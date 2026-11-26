//! Clipboard and drag and drop formats, shared by all backends.
//!
//! Wayland names formats with MIME types, X11 with atom names (which are
//! MIME types too, except the old text names). The text names of both are
//! in [`TextFormat`]. [`offer_targets`], [`serve`] and [`pick`] are the
//! format negotiation every backend uses, so they offer and choose formats
//! the same way. [`Answer`] turns received bytes into the app's event.

use std::borrow::Cow;
use std::time::Duration;

use crate::data::{DataItem, MimeData, mime, same_mime};
use crate::{DragAction, Event, Modifiers, Selection, WindowId};

/// A paste gives up when the other app has not sent everything after this
/// long. The app then gets `Event::Clipboard { text: None }`.
pub const PASTE_TIMEOUT: Duration = Duration::from_secs(5);

/// A text format of the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextFormat {
    /// `text/plain;charset=utf-8` (Wayland and modern X11 apps).
    Utf8Mime,
    /// `UTF8_STRING` (the usual X11 name).
    Utf8String,
    /// `text/plain`. The charset is not given; we read it as UTF-8.
    Plain,
    /// `STRING`: Latin-1 (ISO 8859-1).
    Latin1,
}

impl TextFormat {
    /// All formats, best first. This is the order we offer them in.
    pub const ALL: [TextFormat; 4] = [TextFormat::Utf8Mime, TextFormat::Utf8String, TextFormat::Plain, TextFormat::Latin1];

    pub fn name(self) -> &'static str {
        match self {
            TextFormat::Utf8Mime => "text/plain;charset=utf-8",
            TextFormat::Utf8String => "UTF8_STRING",
            TextFormat::Plain => "text/plain",
            TextFormat::Latin1 => "STRING",
        }
    }

    /// The format with this name. MIME types match without case and
    /// spaces (`text/plain; charset=UTF-8` is the same as ours).
    pub fn from_name(name: &str) -> Option<TextFormat> {
        match name {
            "UTF8_STRING" => return Some(TextFormat::Utf8String),
            "STRING" => return Some(TextFormat::Latin1),
            _ => {}
        }
        let mime: String = name.chars().filter(|c| !c.is_ascii_whitespace()).collect::<String>().to_ascii_lowercase();
        match mime.as_str() {
            "text/plain;charset=utf-8" => Some(TextFormat::Utf8Mime),
            "text/plain" => Some(TextFormat::Plain),
            _ => None,
        }
    }

    /// The bytes to send for `text`. Latin-1 turns characters it cannot
    /// hold into `?`.
    pub fn encode(self, text: &str) -> Cow<'_, [u8]> {
        match self {
            TextFormat::Latin1 if !text.is_ascii() => {
                Cow::Owned(text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect())
            }
            _ => Cow::Borrowed(text.as_bytes()),
        }
    }

    /// The text in received bytes. Bad UTF-8 becomes U+FFFD. Trailing NUL
    /// bytes (some apps add one) are dropped.
    pub fn decode(self, bytes: &[u8]) -> String {
        let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let bytes = &bytes[..end];
        match self {
            TextFormat::Latin1 => bytes.iter().map(|&b| b as char).collect(),
            _ => String::from_utf8_lossy(bytes).into_owned(),
        }
    }
}

/// Picks the best text format among what the other app offers. `format`
/// tells which of our formats an offer is (or `None` for other data).
/// Returns the chosen offer and its format.
pub fn best_offer<T>(offers: impl IntoIterator<Item = T>, format: impl Fn(&T) -> Option<TextFormat>) -> Option<(T, TextFormat)> {
    offers.into_iter().filter_map(|o| format(&o).map(|f| (o, f))).min_by_key(|(_, f)| *f)
}

/// What the app asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Want {
    /// `request_clipboard`: any text, answered as `Event::Clipboard`.
    Text,
    /// `request_clipboard_data`: the first of these formats that is offered,
    /// answered as `Event::ClipboardData`.
    Mimes(Vec<String>),
}

/// The names to offer for `data`: each item's MIME type, and for text all
/// the text names as well (old apps ask for `UTF8_STRING` or `STRING`).
pub fn offer_targets(data: &MimeData) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in &data.items {
        if same_mime(&item.mime, mime::TEXT) {
            out.extend(TextFormat::ALL.iter().map(|f| f.name().to_string()));
        } else if !out.iter().any(|m| same_mime(m, &item.mime)) {
            out.push(item.mime.clone());
        }
    }
    out
}

/// The bytes to send when another app asks for `target`. Text names are
/// made from the UTF-8 text.
pub fn serve<'a>(data: &'a MimeData, target: &str) -> Option<Cow<'a, [u8]>> {
    if let Some(format) = TextFormat::from_name(target)
        && let Some(text) = data.get(mime::TEXT)
    {
        return Some(match format.encode(std::str::from_utf8(&text.bytes).unwrap_or_default()) {
            Cow::Borrowed(_) => Cow::Borrowed(&text.bytes[..]),
            Cow::Owned(v) => Cow::Owned(v),
        });
    }
    data.get(target).map(|i| Cow::Borrowed(&i.bytes[..]))
}

/// What to ask the owner for: the offered name, the MIME type the app gets,
/// and the text format when the bytes need converting to UTF-8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick<T> {
    pub offer: T,
    pub mime: String,
    pub text: Option<TextFormat>,
}

/// Chooses among the `offers` of another app (`name` gives each one's
/// MIME type or atom name). For [`Want::Text`] the best text format; for
/// [`Want::Mimes`] the first wanted type that is offered, where
/// [`mime::TEXT`] stands for any text format.
pub fn pick<T: Clone>(offers: &[T], name: impl Fn(&T) -> &str, want: &Want) -> Option<Pick<T>> {
    let text = || {
        best_offer(offers.iter(), |o| TextFormat::from_name(name(o)))
            .map(|(o, f)| Pick { offer: o.clone(), mime: mime::TEXT.to_string(), text: Some(f) })
    };
    match want {
        Want::Text => text(),
        Want::Mimes(list) => list.iter().find_map(|w| {
            if same_mime(w, mime::TEXT) {
                text()
            } else {
                offers.iter().find(|o| same_mime(name(o), w)).map(|o| Pick { offer: o.clone(), mime: w.clone(), text: None })
            }
        }),
    }
}

/// Who waits for received data, and the event to send when it arrives.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// `request_clipboard`.
    Text { window: WindowId, format: TextFormat },
    /// `request_clipboard_data`.
    Data { window: WindowId, selection: Selection, mime: String, text: Option<TextFormat> },
    /// A drop: the data of the accepted format.
    Drop { window: WindowId, x: f32, y: f32, action: DragAction, mime: String, text: Option<TextFormat> },
}

impl Answer {
    /// The answer for a request without a matching offer.
    pub fn for_want(window: WindowId, selection: Selection, want: &Want) -> Answer {
        match want {
            Want::Text => Answer::Text { window, format: TextFormat::Utf8Mime },
            Want::Mimes(_) => Answer::Data { window, selection, mime: String::new(), text: None },
        }
    }

    /// The answer for what `pick` chose.
    pub fn for_pick<T>(window: WindowId, selection: Selection, want: &Want, pick: &Pick<T>) -> Answer {
        match want {
            Want::Text => Answer::Text { window, format: pick.text.unwrap_or(TextFormat::Utf8Mime) },
            Want::Mimes(_) => Answer::Data { window, selection, mime: pick.mime.clone(), text: pick.text },
        }
    }

    pub fn window(&self) -> WindowId {
        match self {
            Answer::Text { window, .. } | Answer::Data { window, .. } | Answer::Drop { window, .. } => *window,
        }
    }

    /// The event for the received `bytes` (`None`: nothing came).
    pub fn event(self, bytes: Option<Vec<u8>>) -> Event {
        let item = |mime: String, text: Option<TextFormat>, bytes: Option<Vec<u8>>| {
            let bytes = bytes?;
            let bytes = match text {
                Some(f) => f.decode(&bytes).into_bytes(),
                None => bytes,
            };
            (!mime.is_empty()).then_some(DataItem { mime, bytes })
        };
        match self {
            Answer::Text { window, format } => Event::Clipboard { window, text: bytes.map(|b| format.decode(&b)) },
            Answer::Data { window, selection, mime, text } => Event::ClipboardData { window, selection, data: item(mime, text, bytes) },
            Answer::Drop { window, x, y, action, mime, text } => Event::Drop { window, x, y, action, data: item(mime, text, bytes) },
        }
    }
}

/// The action of a drag we started, from the modifier keys held: Shift
/// moves, Ctrl copies, both link (as in GTK and Qt). Without them, or when
/// the drag does not allow that action, the first allowed action.
pub fn drag_action(mods: Modifiers, allowed: &[DragAction]) -> DragAction {
    let wanted = match (mods.shift, mods.ctrl) {
        (true, true) => Some(DragAction::Link),
        (true, false) => Some(DragAction::Move),
        (false, true) => Some(DragAction::Copy),
        (false, false) => None,
    };
    wanted.filter(|a| allowed.contains(a)).or_else(|| allowed.first().copied()).unwrap_or(DragAction::Copy)
}

/// The answer to a request, made from our own data (we own the selection).
pub fn answer_from(data: &MimeData, window: WindowId, selection: Selection, want: &Want) -> Event {
    let names = offer_targets(data);
    match pick(&names, |n| n.as_str(), want) {
        Some(p) => {
            let bytes = serve(data, &p.offer).map(Cow::into_owned);
            Answer::for_pick(window, selection, want, &p).event(bytes)
        }
        None => Answer::for_want(window, selection, want).event(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_choose_the_drag_action() {
        use DragAction::*;
        let mods = |shift, ctrl| Modifiers { shift, ctrl, ..Modifiers::default() };
        let all = [Copy, Move, Link];
        assert_eq!(drag_action(mods(false, false), &all), Copy);
        assert_eq!(drag_action(mods(true, false), &all), Move);
        assert_eq!(drag_action(mods(false, true), &all), Copy);
        assert_eq!(drag_action(mods(true, true), &all), Link);
        // the first allowed action is the default
        assert_eq!(drag_action(mods(false, false), &[Move, Copy]), Move);
        assert_eq!(drag_action(mods(false, true), &[Move, Copy]), Copy);
        // a key for an action the drag does not allow changes nothing
        assert_eq!(drag_action(mods(true, false), &[Copy]), Copy);
        assert_eq!(drag_action(mods(false, false), &[]), Copy);
    }

    #[test]
    fn offers_name_every_text_format_once() {
        let d = MimeData::from_text("hé").with_html("<i>hé</i>").with_png(vec![1, 2]);
        assert_eq!(
            offer_targets(&d),
            ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "text/html", "image/png"]
        );
        assert!(offer_targets(&MimeData::new()).is_empty());
    }

    #[test]
    fn serve_converts_text() {
        let d = MimeData::from_text("hé").with_png(vec![1, 2]);
        assert_eq!(serve(&d, "UTF8_STRING").as_deref(), Some("hé".as_bytes()));
        assert_eq!(serve(&d, "STRING").as_deref(), Some(&b"h\xe9"[..]));
        assert_eq!(serve(&d, "text/plain").as_deref(), Some("hé".as_bytes()));
        assert_eq!(serve(&d, "image/png").as_deref(), Some(&[1u8, 2][..]));
        assert_eq!(serve(&d, "text/html"), None);
        // text names without text: nothing
        assert_eq!(serve(&MimeData::new().with_png(vec![1]), "UTF8_STRING"), None);
    }

    #[test]
    fn pick_follows_the_wanted_order() {
        let offers = ["TARGETS", "image/png", "text/html", "STRING", "UTF8_STRING", "text/uri-list"];
        let want = |list: &[&str]| Want::Mimes(list.iter().map(|s| s.to_string()).collect());
        let p = pick(&offers, |s| *s, &Want::Text).unwrap();
        assert_eq!((p.offer, p.mime.as_str(), p.text), ("UTF8_STRING", mime::TEXT, Some(TextFormat::Utf8String)));
        let p = pick(&offers, |s| *s, &want(&["image/jpeg", "image/png", mime::TEXT])).unwrap();
        assert_eq!((p.offer, p.mime.as_str(), p.text), ("image/png", "image/png", None));
        let p = pick(&offers, |s| *s, &want(&[mime::TEXT, mime::HTML])).unwrap();
        assert_eq!((p.offer, p.text), ("UTF8_STRING", Some(TextFormat::Utf8String)));
        let p = pick(&offers, |s| *s, &want(&["TEXT/URI-LIST"])).unwrap();
        assert_eq!(p.offer, "text/uri-list");
        assert!(pick(&offers, |s| *s, &want(&["application/pdf"])).is_none());
        assert!(pick(&["image/png"], |s| *s, &Want::Text).is_none());
    }

    #[test]
    fn answers_make_events() {
        let w = WindowId(4);
        let latin = Answer::Data { window: w, selection: Selection::Primary, mime: mime::TEXT.into(), text: Some(TextFormat::Latin1) };
        assert_eq!(
            latin.event(Some(b"caf\xe9".to_vec())),
            Event::ClipboardData { window: w, selection: Selection::Primary, data: Some(DataItem::new(mime::TEXT, "café")) }
        );
        let png = Answer::Data { window: w, selection: Selection::Clipboard, mime: mime::PNG.into(), text: None };
        assert_eq!(
            png.clone().event(Some(vec![9, 8])),
            Event::ClipboardData { window: w, selection: Selection::Clipboard, data: Some(DataItem::new(mime::PNG, vec![9, 8])) }
        );
        assert_eq!(png.event(None), Event::ClipboardData { window: w, selection: Selection::Clipboard, data: None });
        let drop = Answer::Drop { window: w, x: 1.0, y: 2.0, action: DragAction::Move, mime: mime::URI_LIST.into(), text: None };
        assert_eq!(
            drop.event(Some(b"file:///a\r\n".to_vec())),
            Event::Drop { window: w, x: 1.0, y: 2.0, action: DragAction::Move, data: Some(DataItem::new(mime::URI_LIST, "file:///a\r\n")) }
        );
        assert_eq!(Answer::Text { window: w, format: TextFormat::Utf8String }.event(Some(b"x\0".to_vec())), Event::Clipboard { window: w, text: Some("x".into()) });
    }

    #[test]
    fn our_own_data_answers_directly() {
        let d = MimeData::from_text("hi").with_html("<b>hi</b>");
        let w = WindowId(1);
        assert_eq!(answer_from(&d, w, Selection::Clipboard, &Want::Text), Event::Clipboard { window: w, text: Some("hi".into()) });
        let want = Want::Mimes(vec![mime::HTML.into()]);
        assert_eq!(
            answer_from(&d, w, Selection::Primary, &want),
            Event::ClipboardData { window: w, selection: Selection::Primary, data: Some(DataItem::new(mime::HTML, "<b>hi</b>")) }
        );
        let want = Want::Mimes(vec![mime::PNG.into()]);
        assert_eq!(answer_from(&d, w, Selection::Clipboard, &want), Event::ClipboardData { window: w, selection: Selection::Clipboard, data: None });
        assert_eq!(answer_from(&MimeData::new(), w, Selection::Clipboard, &Want::Text), Event::Clipboard { window: w, text: None });
    }

    #[test]
    fn names_round_trip() {
        for f in TextFormat::ALL {
            assert_eq!(TextFormat::from_name(f.name()), Some(f));
        }
        assert_eq!(TextFormat::from_name("text/plain;charset=UTF-8"), Some(TextFormat::Utf8Mime));
        assert_eq!(TextFormat::from_name("text/plain; charset=utf-8"), Some(TextFormat::Utf8Mime));
        assert_eq!(TextFormat::from_name("TEXT/PLAIN"), Some(TextFormat::Plain));
        assert_eq!(TextFormat::from_name("text/html"), None);
        assert_eq!(TextFormat::from_name("TEXT"), None);
        assert_eq!(TextFormat::from_name("string"), None);
    }

    #[test]
    fn best_offer_prefers_utf8() {
        let pick = |offers: &[&'static str]| best_offer(offers.iter().copied(), |m| TextFormat::from_name(m));
        // A typical GTK offer list.
        let gtk = ["text/html", "STRING", "TEXT", "text/plain", "UTF8_STRING", "text/plain;charset=utf-8"];
        assert_eq!(pick(&gtk), Some(("text/plain;charset=utf-8", TextFormat::Utf8Mime)));
        assert_eq!(pick(&["STRING", "UTF8_STRING"]), Some(("UTF8_STRING", TextFormat::Utf8String)));
        assert_eq!(pick(&["STRING", "text/plain"]), Some(("text/plain", TextFormat::Plain)));
        assert_eq!(pick(&["image/png", "STRING"]), Some(("STRING", TextFormat::Latin1)));
        // Not text at all.
        assert_eq!(pick(&["image/png", "text/uri-list"]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn encode_and_decode() {
        let s = "héllo ✓";
        assert_eq!(TextFormat::Utf8Mime.encode(s).as_ref(), s.as_bytes());
        assert_eq!(TextFormat::Latin1.encode(s).as_ref(), b"h\xe9llo ?");
        assert!(matches!(TextFormat::Latin1.encode("plain"), Cow::Borrowed(_)));
        assert_eq!(TextFormat::Latin1.decode(b"h\xe9llo"), "héllo");
        assert_eq!(TextFormat::Utf8String.decode("✓\0".as_bytes()), "✓");
        assert_eq!(TextFormat::Plain.decode(b"a\xffb"), "a\u{fffd}b");
        assert_eq!(TextFormat::Plain.decode(b""), "");
        assert_eq!(TextFormat::Plain.decode(b"\0\0"), "");
    }
}
