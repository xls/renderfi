//! macOS: the user's own contact card ("Me" in Contacts), for autofill
//! (feature `autofill`, `Services::me_card`).
//!
//! `CNContactStore requestAccessForEntityType:completionHandler:` asks the
//! user for access the first time (the system remembers the answer; the
//! app's `Info.plist` needs `NSContactsUsageDescription`, else the system
//! stops the app). Then, on the background queue of the answer,
//! `unifiedMeContactWithKeysToFetch:error:` reads the card with the keys
//! below. The values become (field name, value) pairs with the field names
//! of HTML `autocomplete`, in `Event::Contact`.
//!
//! iOS has no "Me" card API; its keyboard offers the card by itself.

use crate::{Event, Handle, RequestId};
use rf_objc::{Id, NSInteger, Pool, array_items, block2, class, error_text, msg, ns_array, string_from};

#[link(name = "Contacts", kind = "framework")]
unsafe extern "C" {
    static CNContactNamePrefixKey: Id;
    static CNContactGivenNameKey: Id;
    static CNContactMiddleNameKey: Id;
    static CNContactFamilyNameKey: Id;
    static CNContactNameSuffixKey: Id;
    static CNContactNicknameKey: Id;
    static CNContactOrganizationNameKey: Id;
    static CNContactJobTitleKey: Id;
    static CNContactEmailAddressesKey: Id;
    static CNContactPhoneNumbersKey: Id;
    static CNContactPostalAddressesKey: Id;
}

/// `CNEntityTypeContacts`.
const ENTITY_CONTACTS: NSInteger = 0;

pub(super) fn me_card(id: RequestId, handle: Handle) {
    // SAFETY: documented CNContactStore methods; the store is retained by
    // the block's closure until the answer came.
    unsafe {
        let store: Id = msg![_; msg![Id: class!("CNContactStore"), "alloc"], "init"];
        if store.is_null() {
            handle.failed(id, "the Contacts framework is not there");
            return;
        }
        let s = store as usize;
        let answer = block2(move |granted: bool, error: Id| {
            let store = s as Id;
            let _pool = Pool::new();
            if granted {
                match read(store) {
                    Ok(fields) => handle.send(Event::Contact { request: id, fields }),
                    Err(e) => handle.failed(id, e),
                }
            } else {
                let why = error_text(error);
                handle.failed(id, if why.is_empty() { "no access to the contacts".to_string() } else { format!("no access to the contacts: {why}") });
            }
            msg![(): store, "release"];
        });
        msg![(): store, "requestAccessForEntityType:completionHandler:", ENTITY_CONTACTS => NSInteger, answer.as_ptr() => Id];
    }
}

/// The card's values as (field name, value) pairs.
///
/// # Safety
/// `store` is a live `CNContactStore` with access granted.
unsafe fn read(store: Id) -> Result<Vec<(String, String)>, String> {
    unsafe {
        let keys = ns_array(&[
            CNContactNamePrefixKey, CNContactGivenNameKey, CNContactMiddleNameKey, CNContactFamilyNameKey, CNContactNameSuffixKey, CNContactNicknameKey, CNContactOrganizationNameKey, CNContactJobTitleKey, CNContactEmailAddressesKey, CNContactPhoneNumbersKey, CNContactPostalAddressesKey,
        ]);
        let mut error: Id = std::ptr::null_mut();
        let me: Id = msg![Id: store, "unifiedMeContactWithKeysToFetch:error:", keys => Id, &mut error as *mut Id => *mut Id];
        if me.is_null() {
            let why = error_text(error);
            return Err(if why.is_empty() { "there is no contact card for this user".into() } else { format!("no contact card: {why}") });
        }
        let mut out: Vec<(String, String)> = Vec::new();
        let mut put = |token: &str, value: String| {
            let value = value.trim().to_string();
            if !value.is_empty() && !out.iter().any(|(t, _)| t == token) {
                out.push((token.to_string(), value));
            }
        };
        let given = string_from(msg![Id; me, "givenName"]);
        let middle = string_from(msg![Id; me, "middleName"]);
        let family = string_from(msg![Id; me, "familyName"]);
        let full: Vec<&str> = [given.as_str(), middle.as_str(), family.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
        put("name", full.join(" "));
        put("honorific-prefix", string_from(msg![Id; me, "namePrefix"]));
        put("given-name", given.clone());
        put("additional-name", middle.clone());
        put("family-name", family.clone());
        put("honorific-suffix", string_from(msg![Id; me, "nameSuffix"]));
        put("nickname", string_from(msg![Id; me, "nickname"]));
        put("organization", string_from(msg![Id; me, "organizationName"]));
        put("organization-title", string_from(msg![Id; me, "jobTitle"]));
        // the first e-mail address and phone number (CNLabeledValue)
        if let Some(&first) = array_items(msg![Id; me, "emailAddresses"]).first() {
            put("email", string_from(msg![Id; first, "value"]));
        }
        if let Some(&first) = array_items(msg![Id; me, "phoneNumbers"]).first() {
            let number: Id = msg![Id; first, "value"]; // a CNPhoneNumber
            put("tel", string_from(msg![Id; number, "stringValue"]));
        }
        // the first postal address (a CNPostalAddress)
        if let Some(&first) = array_items(msg![Id; me, "postalAddresses"]).first() {
            let a: Id = msg![Id; first, "value"];
            let street = string_from(msg![Id; a, "street"]);
            let mut lines = street.lines();
            put("address-line1", lines.next().unwrap_or_default().to_string());
            put("address-line2", lines.next().unwrap_or_default().to_string());
            put("street-address", street.clone());
            put("address-level3", string_from(msg![Id; a, "subLocality"]));
            put("address-level2", string_from(msg![Id; a, "city"]));
            put("address-level1", string_from(msg![Id; a, "state"]));
            put("postal-code", string_from(msg![Id; a, "postalCode"]));
            put("country-name", string_from(msg![Id; a, "country"]));
            put("country", string_from(msg![Id; a, "ISOCountryCode"]).to_uppercase());
        }
        Ok(out)
    }
}
