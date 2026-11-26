//! Calendar math for the date and time pickers. It lives in the engine
//! (`renderfi::locale::date`), so the pickers and the `{when:date}`
//! placeholders of language tables share one copy.
//!
//! ```
//! use rf_widgets::date::{Date, Weekday};
//! let d = Date::parse("2024-02-28").unwrap();
//! assert_eq!(d.add_days(1).to_string(), "2024-02-29"); // a leap year
//! assert_eq!(d.weekday(), Weekday::Wed);
//! ```

pub use renderfi::locale::date::*;
