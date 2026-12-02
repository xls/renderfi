//! The desktop autofill store (feature `autofill`, off by default).
//!
//! A browser remembers what the user typed in fields with an HTML
//! `autocomplete` field name (`name`, `email`, `street-address`,
//! `postal-code`...) and offers it again in the same kind of field. iOS and
//! Android do this in the system keyboard (renderfi gives them the field
//! name, see `rf_util::autofill`); on Linux, Windows and macOS this store
//! does it. rf-widgets shows its suggestions under the focused field
//! (`Widgets::set_autofill`).
//!
//! - [`Autofill::remember`] keeps the values of one submitted form (or one
//!   committed field), as one entry per group (`section-*`, `shipping`,
//!   `billing`). An entry that agrees with the new values takes them in;
//!   else a new entry starts. Passwords, one-time codes, card numbers, card
//!   dates, security codes and amounts are never kept
//!   (`rf_util::autofill::Field::remember`).
//! - [`Autofill::suggest`] gives the entries for a field, best first: the
//!   ones used most and last, then the contact card
//!   ([`Autofill::set_contact`]: the macOS "Me" card, never stored).
//! - [`Autofill::forget`] and [`Autofill::clear`] take values away.
//!
//! The entries are kept in a [`Vault`]: the system's secret store, which
//! encrypts them at rest (the credentials service of rf-services gives
//! one). [`MemoryVault`] keeps them in memory only, for tests and for apps
//! that want the store to last only while they run. Every change is
//! written to the vault at once.

use crate::Error;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Where the store keeps its entries: a small store of named secrets. The
/// system's secret store (Secret Service on Linux, the Credential Manager
/// on Windows, the Keychain on macOS) encrypts them at rest.
pub trait Vault: Send {
    /// The bytes kept under `name`, or None.
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error>;
    /// Keep `data` under `name` (in place of what was there).
    fn write(&mut self, name: &str, data: &[u8]) -> Result<(), Error>;
}

/// A [`Vault`] in memory. Clones share the same secrets, so a test can
/// open a second store on the same vault ("the app runs again").
#[derive(Clone, Debug, Default)]
pub struct MemoryVault(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl MemoryVault {
    pub fn new() -> MemoryVault {
        MemoryVault::default()
    }
}

impl Vault for MemoryVault {
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.0.lock().map_err(|_| Error("the vault is poisoned".into()))?.get(name).cloned())
    }
    fn write(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        self.0.lock().map_err(|_| Error("the vault is poisoned".into()))?.insert(name.into(), data.to_vec());
        Ok(())
    }
}

/// The name of the store's secret in the vault.
pub const VAULT_NAME: &str = "renderfi-autofill";
/// At most this many entries are kept; the one used least lately goes.
pub const MAX_ENTRIES: usize = 100;

/// What the user submitted once (or more often) in one group of fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// The group (`section-a shipping`, `billing`, or empty).
    pub group: String,
    /// (field name, value) pairs, one per field name.
    pub values: Vec<(String, String)>,
    /// How often it was submitted.
    pub uses: u32,
    /// When it was last submitted (a counter that goes up).
    pub last: u64,
}

impl Entry {
    /// The value for a field name: its own, else one made from the
    /// others (a name from its parts and the parts from a name; the street
    /// from its lines and the first line from the street).
    pub fn value(&self, token: &str) -> Option<String> {
        let own = |t: &str| self.values.iter().find(|(k, _)| k == t).map(|(_, v)| v.clone());
        if let Some(v) = own(token) {
            return Some(v);
        }
        let join = |parts: &[&str], sep: &str| {
            let p: Vec<String> = parts.iter().filter_map(|t| own(t)).filter(|v| !v.is_empty()).collect();
            (!p.is_empty()).then(|| p.join(sep))
        };
        match token {
            "name" => join(&["given-name", "additional-name", "family-name"], " "),
            "given-name" => own("name").and_then(|n| n.split_whitespace().next().map(str::to_string)),
            "family-name" => own("name").filter(|n| n.split_whitespace().count() > 1).and_then(|n| n.split_whitespace().last().map(str::to_string)),
            "street-address" => join(&["address-line1", "address-line2", "address-line3"], "\n"),
            "address-line1" => own("street-address").and_then(|s| s.lines().next().map(str::to_string)),
            "address-line2" => own("street-address").and_then(|s| s.lines().nth(1).map(str::to_string)),
            _ => None,
        }
    }
}

/// One suggestion for a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// The value for the field.
    pub value: String,
    /// A second line that tells entries apart (a name, a city, an
    /// e-mail address), or empty.
    pub detail: String,
    /// What a pick fills in: every value of the entry, by field name.
    pub fill: Entry,
    /// It comes from the contact card, not from what the user typed.
    pub contact: bool,
}

/// The store. Open it with [`Autofill::open`].
pub struct Autofill {
    vault: Box<dyn Vault>,
    entries: Vec<Entry>,
    contact: Option<Entry>,
    clock: u64,
    error: Option<Error>,
}

impl std::fmt::Debug for Autofill {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Autofill").field("entries", &self.entries.len()).field("contact", &self.contact.is_some()).finish()
    }
}

impl Autofill {
    /// Open the store kept in `vault` (empty when the vault has none, or
    /// when it cannot be read: [`Autofill::error`] says why).
    pub fn open(mut vault: Box<dyn Vault>) -> Autofill {
        let (entries, error) = match vault.read(VAULT_NAME) {
            Ok(Some(bytes)) => match decode(&bytes) {
                Some(e) => (e, None),
                None => (Vec::new(), Some(Error("the autofill store could not be read; it starts empty".into()))),
            },
            Ok(None) => (Vec::new(), None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let clock = entries.iter().map(|e| e.last).max().unwrap_or(0);
        Autofill { vault, entries, contact: None, clock, error }
    }

    /// The last error of the vault (reading at open, or writing), if any.
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// The kept entries, in no special order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Keep the values of one group of submitted fields: (field name,
    /// value) pairs, field names as `rf_util::autofill::FIELDS` has them.
    /// Values of fields that are never kept, unknown field names and empty
    /// values are left out. Returns true if something was kept.
    pub fn remember(&mut self, group: &str, values: &[(&str, &str)]) -> bool {
        let mut kept: Vec<(String, String)> = Vec::new();
        for &(token, value) in values {
            let value = value.trim();
            let keep = rf_util::autofill::field(token).is_some_and(|f| f.remember);
            if keep && !value.is_empty() && !kept.iter().any(|(t, _)| t == token) {
                kept.push((token.to_string(), value.to_string()));
            }
        }
        if kept.is_empty() {
            return false;
        }
        self.clock += 1;
        let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
        // an entry of the group that has at least one of the values and
        // no other value for the same field
        let fits = |e: &Entry| {
            let shared = kept.iter().filter_map(|(t, v)| e.values.iter().find(|(k, _)| k == t).map(|(_, w)| same(v, w)));
            let (mut any, mut all) = (false, true);
            for s in shared {
                any = true;
                all &= s;
            }
            e.group == group && any && all
        };
        match self.entries.iter_mut().find(|e| fits(e)) {
            Some(e) => {
                for (t, v) in kept {
                    match e.values.iter_mut().find(|(k, _)| *k == t) {
                        Some(slot) => slot.1 = v, // (the newest spelling)
                        None => e.values.push((t, v)),
                    }
                }
                e.uses += 1;
                e.last = self.clock;
            }
            None => {
                self.entries.push(Entry { group: group.to_string(), values: kept, uses: 1, last: self.clock });
                if self.entries.len() > MAX_ENTRIES
                    && let Some(i) = self.entries.iter().enumerate().min_by_key(|(_, e)| e.last).map(|(i, _)| i)
                {
                    self.entries.remove(i);
                }
            }
        }
        self.save();
        true
    }

    /// The suggestions for a field with field name `token` in `group`,
    /// whose text is `typed` now: the values that start with it (or have a
    /// word that does), ignoring case; every value when `typed` is empty.
    /// The entries of the same group come first, then the others; in each,
    /// the ones used most, then last; the contact card at the end. One
    /// suggestion per value; at most `max`.
    pub fn suggest(&self, group: &str, token: &str, typed: &str, max: usize) -> Vec<Suggestion> {
        let typed = typed.trim().to_lowercase();
        let fits = |v: &str| {
            let low = v.to_lowercase();
            typed.is_empty() || low.starts_with(&typed) || low.split_whitespace().any(|w| w.starts_with(&typed))
        };
        let mut order: Vec<&Entry> = self.entries.iter().collect();
        order.sort_by(|a, b| (b.group == group).cmp(&(a.group == group)).then(b.uses.cmp(&a.uses)).then(b.last.cmp(&a.last)));
        let mut out: Vec<Suggestion> = Vec::new();
        for (e, contact) in order.into_iter().map(|e| (e, false)).chain(self.contact.iter().map(|e| (e, true))) {
            let Some(value) = e.value(token) else { continue };
            if !fits(&value) || out.iter().any(|s| s.value.eq_ignore_ascii_case(&value)) {
                continue;
            }
            out.push(Suggestion { detail: detail(e, token, &value), value, fill: e.clone(), contact });
            if out.len() >= max {
                break;
            }
        }
        out
    }

    /// Take `value` away from field name `token` in every kept entry (the
    /// user pressed Shift+Delete on a suggestion). An entry left empty
    /// goes. The contact card stays: it is the system's.
    pub fn forget(&mut self, token: &str, value: &str) {
        let before = self.entries.clone();
        for e in &mut self.entries {
            e.values.retain(|(t, v)| !(t == token && v.eq_ignore_ascii_case(value)));
        }
        self.entries.retain(|e| !e.values.is_empty());
        if self.entries != before {
            self.save();
        }
    }

    /// Take every kept entry away (the contact card stays).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.save();
    }

    /// Offer the user's own contact card too: (field name, value) pairs,
    /// as `Event::Contact` gives them. It is offered, never stored. An
    /// empty list takes it away.
    pub fn set_contact(&mut self, values: Vec<(String, String)>) {
        self.contact = (!values.is_empty()).then(|| Entry { group: String::new(), values, uses: 0, last: 0 });
    }

    fn save(&mut self) {
        self.error = self.vault.write(VAULT_NAME, &encode(&self.entries)).err();
    }
}

/// The second line of a suggestion: up to two other values of the entry
/// that tell it apart (a name, a street, a city, an e-mail address).
fn detail(e: &Entry, token: &str, value: &str) -> String {
    const SHOWN: [&str; 7] = ["name", "street-address", "address-line1", "address-level2", "email", "organization", "tel"];
    let mut parts: Vec<String> = Vec::new();
    for t in SHOWN.into_iter().filter(|t| *t != token) {
        if let Some(v) = e.value(t).map(|v| v.lines().next().unwrap_or_default().to_string())
            && !v.is_empty()
            && !v.eq_ignore_ascii_case(value)
            && !parts.contains(&v)
        {
            parts.push(v);
        }
        if parts.len() == 2 {
            break;
        }
    }
    parts.join(", ")
}

// ---- the bytes in the vault ----------------------------------------------------
//
// Text, one record per line, fields split by tabs; a tab, a new line or a
// backslash in a value is written \t, \n or \\:
//
//     rf-autofill 1
//     e	<uses>	<last>	<group>
//     v	<field name>	<value>

const MAGIC: &str = "rf-autofill 1";

fn encode(entries: &[Entry]) -> Vec<u8> {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n");
    let mut out = String::from(MAGIC);
    out.push('\n');
    for e in entries {
        out.push_str(&format!("e\t{}\t{}\t{}\n", e.uses, e.last, esc(&e.group)));
        for (t, v) in &e.values {
            out.push_str(&format!("v\t{}\t{}\n", esc(t), esc(v)));
        }
    }
    out.into_bytes()
}

fn decode(bytes: &[u8]) -> Option<Vec<Entry>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    if lines.next()? != MAGIC {
        return None;
    }
    let unesc = |s: &str| {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match it.next()? {
                't' => out.push('\t'),
                'n' => out.push('\n'),
                '\\' => out.push('\\'),
                _ => return None,
            }
        }
        Some(out)
    };
    let mut entries: Vec<Entry> = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["e", uses, last, group] => entries.push(Entry { group: unesc(group)?, values: Vec::new(), uses: uses.parse().ok()?, last: last.parse().ok()? }),
            ["v", t, v] => entries.last_mut()?.values.push((unesc(t)?, unesc(v)?)),
            _ => return None,
        }
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Autofill, MemoryVault) {
        let vault = MemoryVault::new();
        (Autofill::open(Box::new(vault.clone())), vault)
    }

    fn values(s: &[Suggestion]) -> Vec<&str> {
        s.iter().map(|s| s.value.as_str()).collect()
    }

    #[test]
    fn a_form_is_kept_and_found_again_after_a_restart() {
        let (mut a, vault) = store();
        assert!(a.remember("shipping", &[("name", "Ada Lovelace"), ("street-address", "12 St James's Square\nFlat 2"), ("postal-code", "SW1Y 4JH"), ("current-password", "hunter2"), ("cc-csc", "123"), ("email", "")]));
        let again = Autofill::open(Box::new(vault.clone()));
        assert_eq!(again.entries().len(), 1);
        let e = &again.entries()[0];
        assert_eq!(e.values, [("name".into(), "Ada Lovelace".into()), ("street-address".into(), "12 St James's Square\nFlat 2".into()), ("postal-code".into(), "SW1Y 4JH".into())], "no password, no code, no empty value");
        let s = again.suggest("shipping", "postal-code", "sw", 8);
        assert_eq!(values(&s), ["SW1Y 4JH"]);
        assert_eq!(s[0].detail, "Ada Lovelace, 12 St James's Square");
        // parts of a name and an address come from the whole
        assert_eq!(e.value("given-name").as_deref(), Some("Ada"));
        assert_eq!(e.value("family-name").as_deref(), Some("Lovelace"));
        assert_eq!(e.value("address-line2").as_deref(), Some("Flat 2"));
        // nothing for a word that does not fit
        assert!(again.suggest("shipping", "postal-code", "x", 8).is_empty());
    }

    #[test]
    fn the_same_values_make_one_entry_used_more() {
        let (mut a, _) = store();
        a.remember("", &[("email", "ada@example.org"), ("name", "Ada")]);
        a.remember("", &[("email", "bob@example.org")]);
        a.remember("", &[("email", "ADA@example.org"), ("tel", "+44 20 7946 0000")]);
        assert_eq!(a.entries().len(), 2);
        let s = a.suggest("", "email", "", 8);
        assert_eq!(values(&s), ["ADA@example.org", "bob@example.org"], "used twice comes first, in its newest spelling");
        assert_eq!(s[0].fill.value("tel").as_deref(), Some("+44 20 7946 0000"));
        // a word inside the value fits too
        assert_eq!(values(&a.suggest("", "name", "ad", 8)), ["Ada"]);
    }

    #[test]
    fn forget_clear_and_the_contact_card() {
        let (mut a, vault) = store();
        a.remember("", &[("email", "ada@example.org")]);
        a.remember("billing", &[("email", "bills@example.org"), ("postal-code", "1000")]);
        a.set_contact(vec![("email".into(), "me@example.org".into()), ("name".into(), "Me".into())]);
        let s = a.suggest("billing", "email", "", 8);
        assert_eq!(values(&s), ["bills@example.org", "ada@example.org", "me@example.org"], "the group first, the card last");
        assert!(s[2].contact);
        a.forget("email", "bills@example.org");
        assert_eq!(a.entries().len(), 2, "the entry keeps its other value");
        a.forget("email", "ada@example.org");
        assert_eq!(a.entries().len(), 1, "an empty entry goes");
        a.clear();
        assert!(Autofill::open(Box::new(vault)).entries().is_empty(), "cleared in the vault too");
        assert_eq!(values(&a.suggest("", "email", "", 8)), ["me@example.org"], "the card is not cleared");
    }

    #[test]
    fn values_with_tabs_and_new_lines_survive_and_bad_bytes_start_empty() {
        let (mut a, mut vault) = store();
        a.remember("section-x", &[("street-address", "a\tb\\c\nd")]);
        let b = Autofill::open(Box::new(vault.clone()));
        assert_eq!(b.entries()[0].values[0].1, "a\tb\\c\nd");
        assert_eq!(b.entries()[0].group, "section-x");
        vault.write(VAULT_NAME, b"something else").unwrap();
        let c = Autofill::open(Box::new(vault));
        assert!(c.entries().is_empty() && c.error().is_some());
    }

    #[test]
    fn the_oldest_entry_goes_when_the_store_is_full() {
        let (mut a, _) = store();
        for i in 0..=MAX_ENTRIES {
            a.remember("", &[("email", &format!("u{i}@example.org"))]);
        }
        assert_eq!(a.entries().len(), MAX_ENTRIES);
        assert!(a.suggest("", "email", "u0@", 8).is_empty());
        assert_eq!(values(&a.suggest("", "email", "u1@", 8)), ["u1@example.org"]);
    }
}
