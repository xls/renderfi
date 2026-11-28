//! "Did you mean ...?": the closest known name to a wrong one.
//! Errors use it so that a person or an agent can fix the name at once.

/// The edit distance between two words: how many letters to add, remove
/// or change to turn `a` into `b`. Two letters next to each other that
/// changed places count as one change (`widht` and `width`), because that
/// is a common typing mistake.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    // three rows: the one before the last, the last, and the one in work
    let mut before: Vec<usize> = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    let mut last = None;
    for (i, ca) in a.chars().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let mut d = (prev[j] + (ca != cb) as usize).min(prev[j + 1] + 1).min(cur[j] + 1);
            if j > 0 && last == Some(cb) && ca == b[j - 1] {
                d = d.min(before[j - 1] + 1);
            }
            cur[j + 1] = d;
        }
        std::mem::swap(&mut before, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
        last = Some(ca);
    }
    prev[b.len()]
}

/// The option closest to `word`, if it is close enough to be a likely
/// typing mistake. Letter case does not count as a difference.
pub fn nearest<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = 2.max(word.len() / 3);
    let lower = word.to_ascii_lowercase();
    let mut best: Option<(usize, &str)> = None;
    for o in options {
        // (a name shorter than the distance is no help: every word is close to 'i')
        if o.len().abs_diff(word.len()) > limit || o == word {
            continue;
        }
        let d = if o.eq_ignore_ascii_case(word) { 0 } else { edit_distance(&lower, &o.to_ascii_lowercase()) };
        if d <= limit && d < o.len() && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, o));
        }
    }
    best.map(|(_, o)| o)
}

/// `"; did you mean 'x'?"` for the closest option, or an empty text.
pub fn hint<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> String {
    nearest(word, options).map(|o| format!("; did you mean '{o}'?")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_typing_mistakes() {
        assert_eq!(nearest("buton", ["label", "button", "box"]), Some("button"));
        assert_eq!(nearest("valeu", ["value", "min", "max"]), Some("value"));
        assert_eq!(nearest("Value", ["value"]), Some("value"));
        assert_eq!(nearest("zzzzzz", ["value", "min"]), None);
        assert_eq!(nearest("x", ["i", "a"]), None);
        assert_eq!(hint("widht", ["width", "height"]), "; did you mean 'width'?");
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        // two letters that changed places are one change, so `width` wins over `right`
        assert_eq!(edit_distance("widht", "width"), 1);
        assert_eq!(edit_distance("ab", "ba"), 1);
        assert_eq!(edit_distance("abc", "ca"), 3);
        assert_eq!(nearest("widht", ["right", "width"]), Some("width"));
    }
}
