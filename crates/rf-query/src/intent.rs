//! One idempotency key per intent, like a web app's `useIntentKey`: a
//! second press, or a retry after no answer, of the same write sends the
//! same key, so the server does the write once.

use crate::error::QueryError;
use crate::key::QueryKey;
use rf_util::Json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The idempotency key of one kind of write (one `useMutation`).
///
/// - [`IntentKey::key`] gives the key for an intent (the input that makes
///   the write what it is: the text of a comment, the id of a prize). The
///   same intent gets the same key until the write settles; another intent
///   gets a new key.
/// - [`IntentKey::settle`] in `on_settled`: a success or a refusal lets the
///   key go; an answer that was lost ([`answer_lost`]) keeps it, so the
///   retry replays the first answer instead of writing twice.
///
/// Clones share the key: give one clone to the mutation's fetcher and one
/// to its `on_settled`.
#[derive(Clone, Default)]
pub struct IntentKey {
    held: Rc<RefCell<Option<(String, String)>>>,
}

impl IntentKey {
    pub fn new() -> IntentKey {
        IntentKey::default()
    }

    /// The key for `intent`: the same while the intent is the same and not
    /// settled, else a new one.
    pub fn key(&self, intent: &Json) -> String {
        let hash = QueryKey(vec![intent.clone()]).hash();
        let mut held = self.held.borrow_mut();
        if let Some((h, k)) = &*held
            && *h == hash
        {
            return k.clone();
        }
        let k = new_key();
        *held = Some((hash, k.clone()));
        k
    }

    /// The write settled with this error (None: it succeeded).
    pub fn settle(&self, error: Option<&QueryError>) {
        if error.is_none_or(|e| !answer_lost(e)) {
            *self.held.borrow_mut() = None;
        }
    }

    /// True while a key is held for a write that has not settled.
    pub fn is_held(&self) -> bool {
        self.held.borrow().is_some()
    }
}

/// Whether a failed write may still have landed: no answer at all (status
/// 0: no connection, a timeout, a cancel), 408, a fault of the server or a
/// gateway (5xx), or a 409 whose body's `code` is `IN_PROGRESS` (the first
/// try still runs).
pub fn answer_lost(e: &QueryError) -> bool {
    e.status == 0 || e.status == 408 || e.status >= 500 || (e.status == 409 && e.data.get("code").as_str() == Some("IN_PROGRESS"))
}

/// A new random key in the form of a UUID (version 4).
pub fn new_key() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let local = 0u8;
    let mut seed = rf_util::time::unix_time().as_nanos() as u64 ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (&local as *const u8 as u64).rotate_left(32) ^ u64::from(std::process::id());
    let mut next = || {
        // splitmix64
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let (a, b) = (next(), next());
    let a = (a & 0xFFFF_FFFF_FFFF_0FFF) | 0x4000; // version 4
    let b = (b & 0x3FFF_FFFF_FFFF_FFFF) | 0x8000_0000_0000_0000; // variant
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", a >> 32, (a >> 16) & 0xFFFF, a & 0xFFFF, b >> 48, b & 0xFFFF_FFFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_look_like_uuids_and_differ() {
        let (a, b) = (new_key(), new_key());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
    }
}
