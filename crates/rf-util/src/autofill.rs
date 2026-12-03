//! HTML `autocomplete`: what a field holds, so the system (or renderfi's
//! own store on the desktop) can fill it in.
//!
//! [`parse`] reads the attribute as the HTML standard does: an optional
//! `section-*` name, an optional `shipping` or `billing`, an optional
//! `home`, `work`, `mobile`, `fax` or `pager` (before a phone, e-mail or
//! chat field only), the field name, and an optional `webauthn` at the
//! end. [`FIELDS`] lists every field name of the standard with what it is
//! on iOS (a `UITextContentType` constant) and on Android (an autofill
//! hint: a `View.AUTOFILL_HINT_*` value, else one of androidx's
//! `HintConstants`). A field with no match on an OS gives that OS
//! nothing to fill in.
//!
//! [`Form`] is what iOS and Android need to fill a whole form in and to
//! offer to save a login: the fields of the form with a field name, with
//! their boxes and texts. The UI makes it (`renderfi::Ui::autofill_form`),
//! the platform layer gives it to the system
//! (`rf_platform::Window::set_autofill`).
//!
//! No OS code: the table is tested on every OS, and the platform layer
//! reads it ([`ios_content_type`], [`android_hint`]).

use crate::TextInputHints;

/// One field name of HTML `autocomplete`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    /// The name, as HTML writes it (`given-name`, `postal-code`).
    pub token: &'static str,
    /// A phone, e-mail or chat field: it may have `home`, `work`,
    /// `mobile`, `fax` or `pager` before it.
    pub contact: bool,
    /// The iOS `UITextContentType` constant (its symbol in UIKit), or
    /// None: iOS has none for this field.
    pub ios: Option<&'static str>,
    /// The first iOS version that has the constant.
    pub ios_since: u8,
    /// The Android autofill hint, or None: Android has none.
    pub android: Option<&'static str>,
    /// renderfi's desktop store may remember what the user typed here.
    /// False for passwords, one-time codes, card numbers, card dates,
    /// security codes and amounts of money: those are never kept.
    pub remember: bool,
}

const fn f(token: &'static str, ios: Option<&'static str>, ios_since: u8, android: Option<&'static str>, remember: bool) -> Field {
    Field { token, contact: false, ios, ios_since, android, remember }
}

const fn c(token: &'static str, ios: Option<&'static str>, android: Option<&'static str>) -> Field {
    Field { token, contact: true, ios, ios_since: 10, android, remember: true }
}

/// Every field name of the HTML standard, in its order.
pub const FIELDS: &[Field] = &[
    f("name", Some("UITextContentTypeName"), 10, Some("name"), true),
    f("honorific-prefix", Some("UITextContentTypeNamePrefix"), 10, Some("personNamePrefix"), true),
    f("given-name", Some("UITextContentTypeGivenName"), 10, Some("personGivenName"), true),
    f("additional-name", Some("UITextContentTypeMiddleName"), 10, Some("personMiddleName"), true),
    f("family-name", Some("UITextContentTypeFamilyName"), 10, Some("personFamilyName"), true),
    f("honorific-suffix", Some("UITextContentTypeNameSuffix"), 10, Some("personNameSuffix"), true),
    f("nickname", Some("UITextContentTypeNickname"), 10, None, true),
    f("username", Some("UITextContentTypeUsername"), 11, Some("username"), true),
    f("new-password", Some("UITextContentTypeNewPassword"), 12, Some("newPassword"), false),
    f("current-password", Some("UITextContentTypePassword"), 11, Some("password"), false),
    f("one-time-code", Some("UITextContentTypeOneTimeCode"), 12, Some("smsOTPCode"), false),
    f("organization-title", Some("UITextContentTypeJobTitle"), 10, None, true),
    f("organization", Some("UITextContentTypeOrganizationName"), 10, None, true),
    f("street-address", Some("UITextContentTypeFullStreetAddress"), 10, Some("streetAddress"), true),
    f("address-line1", Some("UITextContentTypeStreetAddressLine1"), 10, Some("streetAddress"), true),
    f("address-line2", Some("UITextContentTypeStreetAddressLine2"), 10, Some("extendedAddress"), true),
    f("address-line3", None, 0, None, true),
    f("address-level4", None, 0, None, true),
    f("address-level3", Some("UITextContentTypeSublocality"), 10, Some("dependentLocality"), true),
    f("address-level2", Some("UITextContentTypeAddressCity"), 10, Some("addressLocality"), true),
    f("address-level1", Some("UITextContentTypeAddressState"), 10, Some("addressRegion"), true),
    // (a country code: iOS has only the country's name)
    f("country", None, 0, Some("addressCountry"), true),
    f("country-name", Some("UITextContentTypeCountryName"), 10, Some("addressCountry"), true),
    f("postal-code", Some("UITextContentTypePostalCode"), 10, Some("postalCode"), true),
    f("cc-name", Some("UITextContentTypeCreditCardName"), 17, None, true),
    f("cc-given-name", Some("UITextContentTypeCreditCardGivenName"), 17, None, true),
    f("cc-additional-name", Some("UITextContentTypeCreditCardMiddleName"), 17, None, true),
    f("cc-family-name", Some("UITextContentTypeCreditCardFamilyName"), 17, None, true),
    f("cc-number", Some("UITextContentTypeCreditCardNumber"), 10, Some("creditCardNumber"), false),
    f("cc-exp", Some("UITextContentTypeCreditCardExpiration"), 17, Some("creditCardExpirationDate"), false),
    f("cc-exp-month", Some("UITextContentTypeCreditCardExpirationMonth"), 17, Some("creditCardExpirationMonth"), false),
    f("cc-exp-year", Some("UITextContentTypeCreditCardExpirationYear"), 17, Some("creditCardExpirationYear"), false),
    f("cc-csc", Some("UITextContentTypeCreditCardSecurityCode"), 17, Some("creditCardSecurityCode"), false),
    f("cc-type", Some("UITextContentTypeCreditCardType"), 17, None, false),
    f("transaction-currency", None, 0, None, false),
    f("transaction-amount", None, 0, None, false),
    f("language", None, 0, None, true),
    f("bday", Some("UITextContentTypeBirthdate"), 17, Some("birthDateFull"), true),
    f("bday-day", Some("UITextContentTypeBirthdateDay"), 17, Some("birthDateDay"), true),
    f("bday-month", Some("UITextContentTypeBirthdateMonth"), 17, Some("birthDateMonth"), true),
    f("bday-year", Some("UITextContentTypeBirthdateYear"), 17, Some("birthDateYear"), true),
    f("sex", None, 0, Some("gender"), true),
    f("url", Some("UITextContentTypeURL"), 10, None, true),
    f("photo", None, 0, None, true),
    c("tel", Some("UITextContentTypeTelephoneNumber"), Some("phone")),
    c("tel-country-code", None, Some("phoneCountryCode")),
    c("tel-national", None, Some("phoneNational")),
    c("tel-area-code", None, None),
    c("tel-local", None, None),
    c("tel-local-prefix", None, None),
    c("tel-local-suffix", None, None),
    c("tel-extension", None, None),
    c("email", Some("UITextContentTypeEmailAddress"), Some("emailAddress")),
    c("impp", None, None),
];

/// The field with this name (lowercase), if HTML has it.
pub fn field(token: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.token == token)
}

/// What an `autocomplete` attribute says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Autocomplete {
    /// `off`: the field must not be filled in or remembered.
    Off,
    /// `on`, empty, or words HTML does not know: the browser may guess.
    /// renderfi does not guess: nothing is filled in.
    On,
    /// A field name, with its section and modifiers.
    Field(Detail),
}

/// A field name with what comes before and after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    /// `section-blue`, or empty.
    pub section: String,
    /// `shipping`, `billing`, or empty.
    pub mode: &'static str,
    /// `home`, `work`, `mobile`, `fax`, `pager`, or empty.
    pub contact: &'static str,
    pub field: &'static Field,
    /// `webauthn` at the end: the field also takes a passkey.
    pub webauthn: bool,
}

impl Detail {
    /// The group the field fills with others: its section and mode
    /// (`section-blue shipping`), or empty. Fields of one form with the
    /// same group are filled together.
    pub fn group(&self) -> String {
        match (self.section.is_empty(), self.mode.is_empty()) {
            (true, true) => String::new(),
            (false, true) => self.section.clone(),
            (true, false) => self.mode.to_string(),
            (false, false) => format!("{} {}", self.section, self.mode),
        }
    }
}

/// Read an `autocomplete` value (any case, any white space).
pub fn parse(value: &str) -> Autocomplete {
    let low = value.to_ascii_lowercase();
    let mut words: Vec<&str> = low.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["off"] => return Autocomplete::Off,
        [] | ["on"] => return Autocomplete::On,
        _ => {}
    }
    let webauthn = words.last() == Some(&"webauthn");
    if webauthn {
        words.pop();
    }
    let Some(field) = words.pop().and_then(field) else { return Autocomplete::On };
    let mut contact = "";
    if field.contact
        && let Some(&w) = words.last()
        && let Some(&h) = ["home", "work", "mobile", "fax", "pager"].iter().find(|&&h| h == w)
    {
        contact = h;
        words.pop();
    }
    let mut mode = "";
    if let Some(&w) = words.last()
        && let Some(&m) = ["shipping", "billing"].iter().find(|&&m| m == w)
    {
        mode = m;
        words.pop();
    }
    let mut section = String::new();
    if let Some(&w) = words.last()
        && w.len() > "section-".len()
        && w.starts_with("section-")
    {
        section = w.to_string();
        words.pop();
    }
    if !words.is_empty() {
        return Autocomplete::On; // (words in the wrong place: not valid)
    }
    Autocomplete::Field(Detail { section, mode, contact, field, webauthn })
}

/// The iOS `UITextContentType` constant (its symbol) for a field's hints:
/// the field's own, else the password one for a password field without
/// `autocomplete`. None: no autofill.
pub fn ios_content_type(h: &TextInputHints) -> Option<&'static str> {
    match field(&h.autofill) {
        Some(f) => f.ios,
        None if h.secure => Some("UITextContentTypePassword"),
        None => None,
    }
}

/// The Android autofill hint for a field's hints (as
/// [`ios_content_type`]). None: no autofill.
pub fn android_hint(h: &TextInputHints) -> Option<&'static str> {
    match field(&h.autofill) {
        Some(f) => f.android,
        None if h.secure => Some("password"),
        None => None,
    }
}

/// One field of a [`Form`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormField {
    /// The field's node (`NodeId`'s number): the name of the field
    /// between the UI and the platform.
    pub id: u64,
    /// The field's box in the window, in logical pixels: x, y, width,
    /// height. All zero while the field has no box (`display: none`).
    pub rect: [f32; 4],
    /// The field's text now (a password too: the system keeps it).
    pub text: String,
    /// The keyboard, a password, and the field name
    /// ([`TextInputHints::autofill`]).
    pub hints: TextInputHints,
    /// The user cannot change the field (`readonly`): the system reads
    /// its text (the user name next to a password, on the second page of
    /// a sign-in) and puts nothing into it.
    pub readonly: bool,
}

/// The fields the system fills in together: the text fields with an
/// `autocomplete` field name (and the password fields) of one form.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    /// The form's node (`NodeId`'s number), or the field's own when it
    /// is in no form.
    pub id: u64,
    /// In the order of the document.
    pub fields: Vec<FormField>,
    /// The field of `fields` that is edited now. None: the focus is
    /// somewhere else (a button of the form, nothing).
    pub focused: Option<usize>,
    /// The selection in the focused field, as byte offsets in its text:
    /// start, end (the same: a caret).
    pub selection: (usize, usize),
}

/// What the UI tells the platform about autofill after a frame: see
/// `renderfi::Ui::autofill_form`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormState {
    /// The form before this one is over, said once. True: its values
    /// were sent (a submit, then the form went away, or the app said so):
    /// the system may offer to save them. False: forget them.
    pub finished: Option<bool>,
    /// The form the system may fill in now. None: there is none.
    pub form: Option<Form>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field name of the HTML standard ("autofill field name"),
    /// written out here once more: the table must have each, once.
    const WHATWG: &[&str] = &[
        "name", "honorific-prefix", "given-name", "additional-name", "family-name", "honorific-suffix", "nickname", "username", "new-password", "current-password", "one-time-code", "organization-title", "organization", "street-address", "address-line1", "address-line2", "address-line3", "address-level4", "address-level3", "address-level2", "address-level1", "country", "country-name", "postal-code", "cc-name", "cc-given-name", "cc-additional-name", "cc-family-name", "cc-number", "cc-exp", "cc-exp-month", "cc-exp-year", "cc-csc", "cc-type", "transaction-currency", "transaction-amount", "language", "bday", "bday-day", "bday-month", "bday-year", "sex", "url", "photo",
        // contact fields
        "tel", "tel-country-code", "tel-national", "tel-area-code", "tel-local", "tel-local-prefix", "tel-local-suffix", "tel-extension", "email", "impp",
    ];

    /// The `UITextContentType` constants of UIKit (Apple's documentation)
    /// with the iOS version that brought each.
    const IOS: &[(&str, u8)] = &[
        ("UITextContentTypeName", 10), ("UITextContentTypeNamePrefix", 10), ("UITextContentTypeGivenName", 10), ("UITextContentTypeMiddleName", 10), ("UITextContentTypeFamilyName", 10), ("UITextContentTypeNameSuffix", 10), ("UITextContentTypeNickname", 10),
        ("UITextContentTypeJobTitle", 10), ("UITextContentTypeOrganizationName", 10), ("UITextContentTypeLocation", 10), ("UITextContentTypeFullStreetAddress", 10), ("UITextContentTypeStreetAddressLine1", 10), ("UITextContentTypeStreetAddressLine2", 10), ("UITextContentTypeAddressCity", 10), ("UITextContentTypeAddressState", 10), ("UITextContentTypeAddressCityAndState", 10), ("UITextContentTypeSublocality", 10), ("UITextContentTypeCountryName", 10), ("UITextContentTypePostalCode", 10),
        ("UITextContentTypeTelephoneNumber", 10), ("UITextContentTypeEmailAddress", 10), ("UITextContentTypeURL", 10), ("UITextContentTypeCreditCardNumber", 10),
        ("UITextContentTypeUsername", 11), ("UITextContentTypePassword", 11), ("UITextContentTypeNewPassword", 12), ("UITextContentTypeOneTimeCode", 12),
        ("UITextContentTypeCreditCardName", 17), ("UITextContentTypeCreditCardGivenName", 17), ("UITextContentTypeCreditCardMiddleName", 17), ("UITextContentTypeCreditCardFamilyName", 17), ("UITextContentTypeCreditCardExpiration", 17), ("UITextContentTypeCreditCardExpirationMonth", 17), ("UITextContentTypeCreditCardExpirationYear", 17), ("UITextContentTypeCreditCardSecurityCode", 17), ("UITextContentTypeCreditCardType", 17),
        ("UITextContentTypeBirthdate", 17), ("UITextContentTypeBirthdateDay", 17), ("UITextContentTypeBirthdateMonth", 17), ("UITextContentTypeBirthdateYear", 17),
    ];

    /// The Android hints: `View.AUTOFILL_HINT_*` and androidx's
    /// `HintConstants` (their documented values).
    const ANDROID: &[&str] = &[
        // android.view.View
        "name", "username", "password", "emailAddress", "phone", "postalAddress", "postalCode", "creditCardNumber", "creditCardSecurityCode", "creditCardExpirationDate", "creditCardExpirationMonth", "creditCardExpirationYear", "creditCardExpirationDay",
        // androidx.autofill.HintConstants
        "newUsername", "newPassword", "smsOTPCode", "emailOTPCode", "2faAppOTPCode", "personName", "personGivenName", "personFamilyName", "personMiddleName", "personMiddleInitial", "personNamePrefix", "personNameSuffix", "phoneNumber", "phoneCountryCode", "phoneNational", "phoneNumberDevice", "streetAddress", "extendedAddress", "extendedPostalCode", "aptNumber", "dependentLocality", "addressLocality", "addressRegion", "addressCountry", "birthDateFull", "birthDateDay", "birthDateMonth", "birthDateYear", "gender", "promoCode", "giftCardNumber", "giftCardPIN", "upiVirtualPaymentAddress", "wifiPassword", "flightNumber", "flightConfirmationCode", "loyaltyAccountNumber",
    ];

    /// What each field is on iOS and Android, as the guide's table says
    /// (docs/guide/autofill.md): None is "not supported on that OS".
    const EXPECTED: &[(&str, Option<&str>, Option<&str>)] = &[
        ("name", Some("Name"), Some("name")),
        ("honorific-prefix", Some("NamePrefix"), Some("personNamePrefix")),
        ("given-name", Some("GivenName"), Some("personGivenName")),
        ("additional-name", Some("MiddleName"), Some("personMiddleName")),
        ("family-name", Some("FamilyName"), Some("personFamilyName")),
        ("honorific-suffix", Some("NameSuffix"), Some("personNameSuffix")),
        ("nickname", Some("Nickname"), None),
        ("username", Some("Username"), Some("username")),
        ("new-password", Some("NewPassword"), Some("newPassword")),
        ("current-password", Some("Password"), Some("password")),
        ("one-time-code", Some("OneTimeCode"), Some("smsOTPCode")),
        ("organization-title", Some("JobTitle"), None),
        ("organization", Some("OrganizationName"), None),
        ("street-address", Some("FullStreetAddress"), Some("streetAddress")),
        ("address-line1", Some("StreetAddressLine1"), Some("streetAddress")),
        ("address-line2", Some("StreetAddressLine2"), Some("extendedAddress")),
        ("address-line3", None, None),
        ("address-level4", None, None),
        ("address-level3", Some("Sublocality"), Some("dependentLocality")),
        ("address-level2", Some("AddressCity"), Some("addressLocality")),
        ("address-level1", Some("AddressState"), Some("addressRegion")),
        ("country", None, Some("addressCountry")),
        ("country-name", Some("CountryName"), Some("addressCountry")),
        ("postal-code", Some("PostalCode"), Some("postalCode")),
        ("cc-name", Some("CreditCardName"), None),
        ("cc-given-name", Some("CreditCardGivenName"), None),
        ("cc-additional-name", Some("CreditCardMiddleName"), None),
        ("cc-family-name", Some("CreditCardFamilyName"), None),
        ("cc-number", Some("CreditCardNumber"), Some("creditCardNumber")),
        ("cc-exp", Some("CreditCardExpiration"), Some("creditCardExpirationDate")),
        ("cc-exp-month", Some("CreditCardExpirationMonth"), Some("creditCardExpirationMonth")),
        ("cc-exp-year", Some("CreditCardExpirationYear"), Some("creditCardExpirationYear")),
        ("cc-csc", Some("CreditCardSecurityCode"), Some("creditCardSecurityCode")),
        ("cc-type", Some("CreditCardType"), None),
        ("transaction-currency", None, None),
        ("transaction-amount", None, None),
        ("language", None, None),
        ("bday", Some("Birthdate"), Some("birthDateFull")),
        ("bday-day", Some("BirthdateDay"), Some("birthDateDay")),
        ("bday-month", Some("BirthdateMonth"), Some("birthDateMonth")),
        ("bday-year", Some("BirthdateYear"), Some("birthDateYear")),
        ("sex", None, Some("gender")),
        ("url", Some("URL"), None),
        ("photo", None, None),
        ("tel", Some("TelephoneNumber"), Some("phone")),
        ("tel-country-code", None, Some("phoneCountryCode")),
        ("tel-national", None, Some("phoneNational")),
        ("tel-area-code", None, None),
        ("tel-local", None, None),
        ("tel-local-prefix", None, None),
        ("tel-local-suffix", None, None),
        ("tel-extension", None, None),
        ("email", Some("EmailAddress"), Some("emailAddress")),
        ("impp", None, None),
    ];

    #[test]
    fn every_field_of_the_standard_is_in_the_table_once() {
        assert_eq!(FIELDS.len(), WHATWG.len());
        for (f, w) in FIELDS.iter().zip(WHATWG) {
            assert_eq!(f.token, *w, "the table follows the standard's order");
        }
        let contact = ["tel", "tel-country-code", "tel-national", "tel-area-code", "tel-local", "tel-local-prefix", "tel-local-suffix", "tel-extension", "email", "impp"];
        for f in FIELDS {
            assert_eq!(f.contact, contact.contains(&f.token), "{}", f.token);
        }
    }

    #[test]
    fn every_field_maps_to_the_documented_value() {
        assert_eq!(EXPECTED.len(), FIELDS.len());
        for (f, (token, ios, android)) in FIELDS.iter().zip(EXPECTED) {
            assert_eq!(f.token, *token);
            assert_eq!(f.ios.map(|s| s.strip_prefix("UITextContentType").unwrap()), *ios, "iOS of {token}");
            assert_eq!(f.android, *android, "Android of {token}");
            if let Some(s) = f.ios {
                let since = IOS.iter().find(|i| i.0 == s).unwrap_or_else(|| panic!("{s} is not a UIKit constant")).1;
                assert_eq!(f.ios_since, since, "{s}");
            }
            if let Some(h) = f.android {
                assert!(ANDROID.contains(&h), "{h} is not an Android hint");
            }
        }
    }

    #[test]
    fn secrets_are_never_remembered() {
        for t in ["current-password", "new-password", "one-time-code", "cc-csc", "cc-number", "cc-exp", "cc-exp-month", "cc-exp-year", "transaction-amount"] {
            assert!(!field(t).unwrap().remember, "{t}");
        }
        assert!(field("street-address").unwrap().remember);
    }

    #[test]
    fn the_guide_table_matches() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/autofill.md");
        let doc = std::fs::read_to_string(path).expect("docs/guide/autofill.md");
        let rows: Vec<Vec<String>> = doc
            .lines()
            .filter(|l| l.starts_with("| `"))
            .map(|l| l.trim_matches('|').split('|').map(|c| c.trim().trim_matches('`').to_string()).collect())
            .collect();
        for (token, ios, android) in EXPECTED {
            let row = rows.iter().find(|r| r[0] == *token).unwrap_or_else(|| panic!("the guide has no row for {token}"));
            let ios_doc = ios.map(|s| format!("UITextContentType{s}")).unwrap_or_else(|| "no".into());
            assert!(row[1].starts_with(&ios_doc), "iOS of {token} in the guide: {} (want {ios_doc})", row[1]);
            assert_eq!(row[2], android.unwrap_or("no"), "Android of {token} in the guide");
        }
    }

    fn detail(v: &str) -> Detail {
        match parse(v) {
            Autocomplete::Field(d) => d,
            other => panic!("{v}: {other:?}"),
        }
    }

    #[test]
    fn parse_reads_sections_modes_contacts_and_webauthn() {
        assert_eq!(parse("off"), Autocomplete::Off);
        assert_eq!(parse(" On "), Autocomplete::On);
        assert_eq!(parse(""), Autocomplete::On);
        assert_eq!(parse("street"), Autocomplete::On);
        let d = detail("section-Blue Shipping postal-code");
        assert_eq!((d.section.as_str(), d.mode, d.field.token, d.group().as_str()), ("section-blue", "shipping", "postal-code", "section-blue shipping"));
        let d = detail("billing work email");
        assert_eq!((d.mode, d.contact, d.field.token), ("billing", "work", "email"));
        let d = detail("username webauthn");
        assert!(d.webauthn && d.field.token == "username");
        // a contact word before a field that is not one, or words in the wrong order
        assert_eq!(parse("work postal-code"), Autocomplete::On);
        assert_eq!(parse("shipping section-a name"), Autocomplete::On);
        assert_eq!(parse("section- name"), Autocomplete::On);
    }

    #[test]
    fn a_password_field_without_autocomplete_is_a_password() {
        let h = TextInputHints { secure: true, ..TextInputHints::default() };
        assert_eq!((ios_content_type(&h), android_hint(&h)), (Some("UITextContentTypePassword"), Some("password")));
        let h = TextInputHints { secure: true, autofill: "new-password".into(), ..TextInputHints::default() };
        assert_eq!((ios_content_type(&h), android_hint(&h)), (Some("UITextContentTypeNewPassword"), Some("newPassword")));
        assert_eq!(android_hint(&TextInputHints::default()), None);
    }
}
