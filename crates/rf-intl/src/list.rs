//! Lists (Intl.ListFormat): "a, b, and c", "a, b, or c", "5 lb, 12 oz".

use crate::generated::k;
use crate::options::Options;
use crate::{Locale, Width};

/// `type` of Intl.ListFormat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ListType {
    /// "a, b, and c".
    #[default]
    Conjunction,
    /// "a, b, or c".
    Disjunction,
    /// "5 lb, 12 oz".
    Unit,
}

/// The options of Intl.ListFormat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListOptions {
    pub kind: ListType,
    pub style: Width,
}

impl Default for ListOptions {
    fn default() -> Self {
        ListOptions { kind: ListType::Conjunction, style: Width::Long }
    }
}

impl ListOptions {
    pub fn from_options(o: &Options) -> Result<ListOptions, String> {
        Ok(ListOptions {
            kind: o.choice("type", &[("conjunction", ListType::Conjunction), ("disjunction", ListType::Disjunction), ("unit", ListType::Unit)])?.unwrap_or_default(),
            style: o.choice("style", Width::NAMES)?.unwrap_or(Width::Long),
        })
    }
}

impl Locale {
    /// `Intl.ListFormat(locale, options).format(items)`.
    pub fn format_list<S: AsRef<str>>(&self, items: &[S], o: &ListOptions) -> String {
        let key = match (o.kind, o.style) {
            (ListType::Conjunction, Width::Long) => k::LIST_AND_LONG,
            (ListType::Conjunction, Width::Short) => k::LIST_AND_SHORT,
            (ListType::Conjunction, Width::Narrow) => k::LIST_AND_NARROW,
            (ListType::Disjunction, Width::Long) => k::LIST_OR_LONG,
            (ListType::Disjunction, Width::Short) => k::LIST_OR_SHORT,
            (ListType::Disjunction, Width::Narrow) => k::LIST_OR_NARROW,
            (ListType::Unit, Width::Long) => k::LIST_UNIT_LONG,
            (ListType::Unit, Width::Short) => k::LIST_UNIT_SHORT,
            (ListType::Unit, Width::Narrow) => k::LIST_UNIT_NARROW,
        };
        let (start, middle, end, two) = (self.item(key, 0), self.item(key, 1), self.item(key, 2), self.item(key, 3));
        let n = items.len();
        let item = |i: usize| items[i].as_ref();
        let join = |pat: &str, a: &str, b: &str| self.fix_conjunction(pat, b).replace("{0}", a).replace("{1}", b);
        match n {
            0 => String::new(),
            1 => item(0).to_string(),
            2 => join(two, item(0), item(1)),
            _ => {
                // from the end: "{0} and {1}", then the middles, then the start
                let mut acc = join(end, item(n - 2), item(n - 1));
                for i in (1..n - 2).rev() {
                    acc = join(middle, item(i), &acc);
                }
                join(start, item(0), &acc)
            }
        }
    }

    /// Spanish writes "e" for "y" before an "i" sound and "u" for "o" before an "o" sound.
    fn fix_conjunction(&self, pat: &str, next: &str) -> String {
        // Hebrew: "ו-" before a word that is not in Hebrew letters
        if self.language() == "he" {
            let hebrew = next.chars().next().is_some_and(|c| ('\u{590}'..='\u{5ff}').contains(&c));
            return if hebrew { pat.to_string() } else { pat.replace("ו{1}", "ו-{1}") };
        }
        if self.language() != "es" {
            return pat.to_string();
        }
        let lower = next.to_lowercase();
        let i_sound = (lower.starts_with('i') || lower.starts_with("hi")) && !lower.starts_with("hia") && !lower.starts_with("hie") && !lower.starts_with("hio") && !lower.starts_with("hiu");
        let o_sound = lower.starts_with('o') || lower.starts_with("ho") || lower.starts_with('8') || lower.starts_with("11");
        if i_sound {
            pat.replace(" y {1}", " e {1}")
        } else if o_sound {
            pat.replace(" o {1}", " u {1}")
        } else {
            pat.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english() {
        let en = Locale::new("en");
        let and = ListOptions::default();
        assert_eq!(en.format_list(&["a", "b", "c", "d"], &and), "a, b, c, and d");
        assert_eq!(en.format_list(&["a", "b"], &and), "a and b");
        assert_eq!(en.format_list(&["a"], &and), "a");
        assert_eq!(en.format_list::<&str>(&[], &and), "");
        let or = ListOptions { kind: ListType::Disjunction, style: Width::Long };
        assert_eq!(en.format_list(&["a", "b", "c"], &or), "a, b, or c");
        let unit = ListOptions { kind: ListType::Unit, style: Width::Narrow };
        assert_eq!(en.format_list(&["5 lb", "12 oz"], &unit), "5 lb 12 oz");
    }
}
