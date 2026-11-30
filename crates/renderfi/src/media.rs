//! Media queries in code: the web's `window.matchMedia`.
//!
//! - [`Ui::match_media`] parses a query once, with the parser of `@media`,
//!   and gives a [`MediaQueryList`]. Its `matches` tests the query against
//!   the viewport and the settings of now.
//! - [`Ui::set_media_signal`] keeps a signal `media.<name>` true while a
//!   query holds. Markup reads it (`<box show={media.phone}>`), code reads
//!   it (`ui.data("media.phone")`), and a watch on it is the change event
//!   (the web's `change` event of a `MediaQueryList`), with no callback in
//!   the core.
//!
//! The media signals are tested only when what a query can ask changed:
//! the viewport size, or a setting of [`rf_markup::MediaEnv`] (the color
//! scheme, the contrast, the pointer, the scale, the mode, ...). An update
//! where nothing of that changed costs one comparison. A UI without media
//! signals pays one check of an empty list.

use crate::{Diagnostic, Ui, Value};
use rf_markup::{Media, MediaEnv};

/// A media query parsed once ([`Ui::match_media`]), like the web's
/// `MediaQueryList`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaQueryList {
    media: String,
    query: Media,
}

impl MediaQueryList {
    /// The query as it was given.
    pub fn media(&self) -> &str {
        &self.media
    }

    /// Does the query hold for the viewport of the last update and the
    /// settings of now?
    pub fn matches(&self, ui: &Ui) -> bool {
        self.query.matches_env(&ui.media_env(), ui.viewport)
    }
}

/// One media signal: `media.<name>` follows `query`.
struct MediaSignal {
    path: Box<str>,
    /// The query as the app gave it.
    text: Box<str>,
    query: Media,
}

/// The media signals of a `Ui`.
#[derive(Default)]
pub(crate) struct MediaSignals {
    list: Vec<MediaSignal>,
    /// The viewport and the settings when the signals were last tested.
    seen: Option<((f32, f32), MediaEnv)>,
    /// How often all signals were tested (for tests: no work when
    /// nothing changed).
    pub(crate) rounds: u32,
}

/// The path of the media signal `name`.
fn media_path(name: &str) -> String {
    format!("media.{name}")
}

impl Ui {
    /// Parse a media query, as after `@media`: `"(width < 600px) and
    /// (pointer: coarse)"`. Err: the query does not parse, with the place
    /// and the features renderfi knows. The web's `window.matchMedia`.
    pub fn match_media(&self, query: &str) -> Result<MediaQueryList, Diagnostic> {
        let parsed = rf_markup::parse_media_query(query)?;
        Ok(MediaQueryList { media: query.to_string(), query: parsed })
    }

    /// Keep the signal `media.<name>` true while `query` holds, false while
    /// it does not. The value is set at once and follows a new viewport
    /// size or setting at each update. A name that has a media signal gets
    /// the new query. Returns whether the query holds now. Err: the name
    /// is no signal path, or the query does not parse.
    ///
    /// A watch on `media.<name>` ([`Ui::watch`], [`Ui::watch_queued`]) is
    /// told once per change. The signal is read-only for the app.
    pub fn set_media_signal(&mut self, name: &str, query: &str) -> Result<bool, String> {
        let path = media_path(name);
        if !crate::signals::valid_path(&path) {
            return Err(format!("'{name}' is not a name of a media signal: use dotted names like phone or layout.narrow"));
        }
        let parsed = rf_markup::parse_media_query(query).map_err(|d| format!("media signal '{name}': {d}"))?;
        let now = parsed.matches_env(&self.media_env(), self.viewport);
        match self.media.list.iter_mut().find(|m| *m.path == *path) {
            Some(m) => {
                m.query = parsed;
                m.text = query.into();
            }
            None => self.media.list.push(MediaSignal { path: path.clone().into(), text: query.into(), query: parsed }),
        }
        self.write_engine_signals([(path, Value::Bool(now))]);
        Ok(now)
    }

    /// Take the media signal `name` away: its signal has no value after
    /// it. False when there was none.
    pub fn remove_media_signal(&mut self, name: &str) -> bool {
        let path = media_path(name);
        let before = self.media.list.len();
        self.media.list.retain(|m| *m.path != *path);
        if self.media.list.len() == before {
            return false;
        }
        self.write_engine_signals([(path, Value::Null)]);
        true
    }

    /// The media signals: their names and queries.
    pub fn media_signals(&self) -> Vec<(String, String)> {
        self.media.list.iter().map(|m| (m.path["media.".len()..].to_string(), m.text.to_string())).collect()
    }

    /// Is `path` a media signal (read-only for the app)?
    pub(crate) fn is_media_signal(&self, path: &str) -> bool {
        !self.media.list.is_empty() && path.starts_with("media.") && self.media.list.iter().any(|m| *m.path == *path)
    }

    /// Test the media signals when the viewport or a setting changed since
    /// the last time. Called by `update`, before the signals flush, so the
    /// markup follows in the same frame.
    pub(crate) fn sync_media(&mut self, width: f32, height: f32) {
        if self.media.list.is_empty() {
            return;
        }
        let key = ((width, height), self.media_env());
        if self.media.seen == Some(key) {
            return;
        }
        self.media.seen = Some(key);
        self.media.rounds += 1;
        let values: Vec<(Box<str>, Value)> = self.media.list.iter().map(|m| (m.path.clone(), Value::Bool(m.query.matches_env(&key.1, key.0)))).collect();
        self.write_engine_signals(values);
    }
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
