//! What the keyboard on the screen should be like for the text field that
//! has the focus: the HTML attributes `type`, `inputmode`, `enterkeyhint`,
//! `autocapitalize`, `autocorrect`, `spellcheck` and `autocomplete`, as one
//! value. The UI makes it from the focused field
//! (`renderfi::Ui::text_input_hints`), the platform gives it to the
//! system's keyboard (`rf_platform::Window::set_text_input`; iOS reads all
//! of it). Shared by both, so it is here. No OS code: the rules are tested
//! on every OS.

/// The kind of keyboard (HTML `inputmode`, or what `type` implies).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Keyboard {
    /// Letters (`inputmode="text"`, the default).
    #[default]
    Text,
    /// Letters, with a search key (`inputmode="search"`, `type="search"`).
    Search,
    /// Letters with `@` and `.` at hand (`inputmode="email"`, `type="email"`).
    Email,
    /// Letters with `/` and `.com` (`inputmode="url"`, `type="url"`).
    Url,
    /// A phone pad (`inputmode="tel"`, `type="tel"`).
    Tel,
    /// Digits only (`inputmode="numeric"`).
    Numeric,
    /// Digits and the decimal separator (`inputmode="decimal"`,
    /// `type="number"`).
    Decimal,
    /// No keyboard on the screen (`inputmode="none"`): the page has its
    /// own keys. A hardware keyboard still types.
    None,
}

/// The label of the Enter key (HTML `enterkeyhint`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnterKey {
    /// The system's choice: a new line in a text area, else Return.
    #[default]
    Default,
    Enter,
    Done,
    Go,
    Next,
    Previous,
    Search,
    Send,
}

/// Which letters the keyboard makes capital by itself (HTML
/// `autocapitalize`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Capitalize {
    /// None (`off`, `none`).
    None,
    /// The first letter of each sentence (`on`, `sentences`): the default
    /// for text.
    #[default]
    Sentences,
    /// The first letter of each word (`words`).
    Words,
    /// Every letter (`characters`).
    Characters,
}

/// What the keyboard on the screen should be like for the focused field.
/// `Default` is a plain one-line text field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextInputHints {
    pub keyboard: Keyboard,
    pub enter: EnterKey,
    pub capitalize: Capitalize,
    /// The system may correct words and offer suggestions (`autocorrect`,
    /// `spellcheck`). Off for e-mail, URL, phone and password fields.
    pub autocorrect: bool,
    /// The text is a password: not shown, not learned, not suggested.
    pub secure: bool,
    /// A text area: Enter makes a new line.
    pub multiline: bool,
    /// What the field holds, for the system's autofill: the field name of
    /// HTML `autocomplete` (`username`, `current-password`,
    /// `new-password`, `one-time-code`, `email`, `tel`, `name`,
    /// `postal-code`, ...; see [`crate::autofill`]). Empty: nothing to
    /// fill in (also for `off` and for names HTML does not know).
    pub autofill: String,
}

impl TextInputHints {
    /// The hints of a field from its HTML attributes. `attr` gives an
    /// attribute's value (`None` when it is not set); `multiline` is true
    /// for a text area or a `contenteditable` node, `secure` for a
    /// password field.
    pub fn from_html<'a>(attr: impl Fn(&str) -> Option<&'a str>, multiline: bool, secure: bool) -> TextInputHints {
        let lower = |name: &str| attr(name).map(|v| v.trim().to_ascii_lowercase());
        let ty = lower("type").unwrap_or_default();
        let secure = secure || ty == "password";
        let by_type = match ty.as_str() {
            "email" => Keyboard::Email,
            "url" => Keyboard::Url,
            "tel" => Keyboard::Tel,
            "number" => Keyboard::Decimal,
            "search" => Keyboard::Search,
            _ => Keyboard::Text,
        };
        let keyboard = match lower("inputmode").as_deref() {
            Some("text") => Keyboard::Text,
            Some("search") => Keyboard::Search,
            Some("email") => Keyboard::Email,
            Some("url") => Keyboard::Url,
            Some("tel") => Keyboard::Tel,
            Some("numeric") => Keyboard::Numeric,
            Some("decimal") => Keyboard::Decimal,
            Some("none") => Keyboard::None,
            _ => by_type,
        };
        let enter = match lower("enterkeyhint").as_deref() {
            Some("enter") => EnterKey::Enter,
            Some("done") => EnterKey::Done,
            Some("go") => EnterKey::Go,
            Some("next") => EnterKey::Next,
            Some("previous") => EnterKey::Previous,
            Some("search") => EnterKey::Search,
            Some("send") => EnterKey::Send,
            _ if keyboard == Keyboard::Search && !multiline => EnterKey::Search,
            _ => EnterKey::Default,
        };
        // e-mail addresses, URLs, numbers and passwords are not words
        let not_words = secure || matches!(keyboard, Keyboard::Email | Keyboard::Url | Keyboard::Tel | Keyboard::Numeric | Keyboard::Decimal);
        let capitalize = match lower("autocapitalize").as_deref() {
            Some("off" | "none") => Capitalize::None,
            Some("on" | "sentences") => Capitalize::Sentences,
            Some("words") => Capitalize::Words,
            Some("characters") => Capitalize::Characters,
            _ if not_words => Capitalize::None,
            _ => Capitalize::Sentences,
        };
        let autocorrect = match (lower("autocorrect").as_deref(), lower("spellcheck").as_deref()) {
            _ if secure => false,
            (Some("off" | "false"), _) => false,
            (Some("on" | "true" | ""), _) => true,
            (_, Some("false")) => false,
            _ => !not_words,
        };
        // `autocomplete="shipping postal-code"`: the field name (see
        // `autofill::parse`); a name HTML does not know is nothing
        let autofill = match attr("autocomplete").map(crate::autofill::parse) {
            Some(crate::autofill::Autocomplete::Field(d)) => d.field.token.to_string(),
            _ => String::new(),
        };
        TextInputHints { keyboard, enter, capitalize, autocorrect, secure, multiline, autofill }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(attrs: &[(&'static str, &'static str)]) -> TextInputHints {
        TextInputHints::from_html(|n| attrs.iter().find(|(k, _)| *k == n).map(|(_, v)| *v), false, false)
    }

    #[test]
    fn a_plain_field_is_text_with_capitals_and_corrections() {
        let h = hints(&[]);
        assert_eq!(h, TextInputHints { capitalize: Capitalize::Sentences, autocorrect: true, ..TextInputHints::default() });
    }

    #[test]
    fn the_type_picks_the_keyboard_and_inputmode_wins() {
        assert_eq!(hints(&[("type", "email")]).keyboard, Keyboard::Email);
        assert_eq!(hints(&[("type", "number")]).keyboard, Keyboard::Decimal);
        assert_eq!(hints(&[("type", "number"), ("inputmode", "numeric")]).keyboard, Keyboard::Numeric);
        assert_eq!(hints(&[("type", "text"), ("inputmode", " TEL ")]).keyboard, Keyboard::Tel);
        assert_eq!(hints(&[("inputmode", "none")]).keyboard, Keyboard::None);
        // a value the web does not know: the type's keyboard
        assert_eq!(hints(&[("type", "url"), ("inputmode", "emoji")]).keyboard, Keyboard::Url);
    }

    #[test]
    fn addresses_and_passwords_get_no_capitals_and_no_corrections() {
        for attrs in [&[("type", "email")][..], &[("type", "url")], &[("inputmode", "numeric")], &[("type", "password")]] {
            let h = hints(attrs);
            assert_eq!((h.capitalize, h.autocorrect), (Capitalize::None, false), "{attrs:?}");
        }
        assert!(hints(&[("type", "password")]).secure);
        // the page can still ask
        assert_eq!(hints(&[("type", "email"), ("autocapitalize", "words")]).capitalize, Capitalize::Words);
        // never corrections in a password
        assert!(!TextInputHints::from_html(|n| (n == "autocorrect").then_some("on"), false, true).autocorrect);
    }

    #[test]
    fn the_enter_key_follows_enterkeyhint_and_search() {
        assert_eq!(hints(&[("enterkeyhint", "send")]).enter, EnterKey::Send);
        assert_eq!(hints(&[("type", "search")]).enter, EnterKey::Search);
        assert_eq!(hints(&[("type", "search"), ("enterkeyhint", "go")]).enter, EnterKey::Go);
        // a text area keeps its new-line key
        assert_eq!(TextInputHints::from_html(|n| (n == "inputmode").then_some("search"), true, false).enter, EnterKey::Default);
    }

    #[test]
    fn autocorrect_and_spellcheck_turn_corrections_off() {
        assert!(!hints(&[("autocorrect", "off")]).autocorrect);
        assert!(!hints(&[("spellcheck", "false")]).autocorrect);
        assert!(hints(&[("type", "email"), ("autocorrect", "on")]).autocorrect);
    }

    #[test]
    fn autofill_is_the_field_name_of_autocomplete() {
        assert_eq!(hints(&[("autocomplete", "one-time-code")]).autofill, "one-time-code");
        assert_eq!(hints(&[("autocomplete", "shipping Postal-Code")]).autofill, "postal-code");
        assert_eq!(hints(&[("autocomplete", "off")]).autofill, "");
        assert_eq!(hints(&[("autocomplete", "username webauthn")]).autofill, "username");
        assert_eq!(hints(&[("autocomplete", "section-a billing work tel")]).autofill, "tel");
        assert_eq!(hints(&[("autocomplete", "zip")]).autofill, "");
    }
}
