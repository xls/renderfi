//! The operator dictionary: what an operator is like when the source does
//! not say (MathML Core, appendix B, by category instead of by entry).
//!
//! An operator has up to three entries, one per form. Relations get thick
//! space (5/18 em), binary operators medium space (4/18 em), big operators
//! thin space; fences stretch up, arrows and accents stretch sideways.

use crate::tree::{Form, Op};

/// What the layout needs to know about an operator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OpInfo {
    pub form: Option<Form>,
    /// Space before and after, in em.
    pub lspace: f32,
    pub rspace: f32,
    pub stretchy: bool,
    pub symmetric: bool,
    pub largeop: bool,
    pub movablelimits: bool,
    /// Sits on its base as an accent when it is the script of `mover` or `munder`.
    pub accent: bool,
    /// Stretches sideways (arrows, accents, braces over a base), not up.
    pub horizontal: bool,
}

/// The categories of the dictionary.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cat {
    /// Relations: thick space.
    Rel,
    /// Arrows: relations that stretch sideways.
    Arrow,
    /// Binary operators: medium space.
    Bin,
    /// No space at all (a prefix sign, `/`, the invisible operators, `!`).
    Tight,
    /// Opening and closing fences: stretchy, symmetric.
    Fence,
    /// Integrals: big in display style, scripts stay at the side.
    Integral,
    /// Sums and the like: big in display style, limits above and below.
    Big,
    /// Accents: stretch sideways over their base.
    Accent,
    /// Separators: thin space after.
    Sep,
    /// Function names like `lim`: thin space after.
    Named,
}

const THIN: f32 = 3.0 / 18.0;
const MEDIUM: f32 = 4.0 / 18.0;
const THICK: f32 = 5.0 / 18.0;

/// Arrows that point up or down: they stretch up, not sideways.
fn is_vertical_arrow(c: char) -> bool {
    matches!(c, '↑' | '↓' | '↕' | '⇑' | '⇓' | '⇕' | '↾' | '↿' | '⇂' | '⇃' | '⟰' | '⟱')
}

fn is_accent(c: char) -> bool {
    matches!(c, '^' | 'ˆ' | '~' | '˜' | '¯' | '‾' | '_' | '˙' | '¨' | '´' | '`' | 'ˇ' | '˘' | '˚' | '⏞' | '⏟' | '⏜' | '⏝' | '⎴' | '⎵' | '\u{300}'..='\u{36F}' | '\u{20D0}'..='\u{20EF}')
}

fn prefix(c: char) -> Option<Cat> {
    Some(match c {
        '(' | '[' | '{' | '|' | '‖' | '⌈' | '⌊' | '⟨' | '⟦' | '⟪' | '⟬' | '⟮' | '〈' => Cat::Fence,
        '∫'..='∳' | '⨋'..='⨜' => Cat::Integral,
        '∏'..='∑' | '⋀'..='⋃' | '⨀'..='⨊' => Cat::Big,
        '+' | '-' | '−' | '±' | '∓' | '¬' | '!' | '∀' | '∃' | '∄' | '∂' | '∇' | '√' | '∛' | '∜' | '∠' | '∡' | '∢' | '#' => Cat::Tight,
        _ => return None,
    })
}

fn postfix(c: char) -> Option<Cat> {
    Some(match c {
        ')' | ']' | '}' | '|' | '‖' | '⌉' | '⌋' | '⟩' | '⟧' | '⟫' | '⟭' | '⟯' | '〉' => Cat::Fence,
        '!' | '%' | '′' | '″' | '‴' | '⁗' | '‵' | '\'' | '"' | '°' => Cat::Tight,
        c if is_accent(c) => Cat::Accent,
        _ => return None,
    })
}

fn infix(c: char) -> Option<Cat> {
    Some(match c {
        '=' | '<' | '>' | ':' | '∈'..='∍' | '∝' | '∣'..='∦' | '∴'..='∷' | '∹'..='⊋' | '⊏'..='⊒' | '⊢'..='⊸' | '⋐'..='⋿' | '⟂' | '⩦'..='⫛' => Cat::Rel,
        '←'..='⇿' | '⟰'..='⟿' | '⤀'..='⥿' | '⬀'..='⯿' => Cat::Arrow,
        '+' | '-' | '±' | '×' | '÷' | '·' | '*' | '†' | '‡' | '−'..='∔' | '∖'..='∙' | '∧'..='∪' | '∸' | '⊌'..='⊎' | '⊓'..='⊡' | '⊺'..='⊽' | '⋄'..='⋏' | '⨟'..='⩥' | '&' | '\\' => Cat::Bin,
        '/' | '⁄' | '∕' | '\u{2061}'..='\u{2064}' | '.' | '@' | '?' => Cat::Tight,
        ',' | ';' => Cat::Sep,
        '|' | '‖' => Cat::Fence,
        _ => return None,
    })
}

/// Function names that take limits below in display style.
pub const LIMIT_NAMES: [&str; 12] = ["lim", "max", "min", "sup", "inf", "limsup", "liminf", "det", "gcd", "Pr", "argmax", "argmin"];

/// The category of an operator in a form, and the form of the entry used.
fn category(text: &str, form: Form) -> Option<(Cat, Form)> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return match text {
            ":=" | "<=" | ">=" | "==" | "!=" | "=>" | "<>" | "≔" => Some((Cat::Rel, Form::Infix)),
            "->" | "<-" => Some((Cat::Arrow, Form::Infix)),
            "&&" | "||" | "**" => Some((Cat::Bin, Form::Infix)),
            "++" | "--" | "!!" | "..." | ".." => Some((Cat::Tight, form)),
            t if t.chars().next().is_some_and(char::is_alphabetic) => Some((Cat::Named, Form::Prefix)),
            _ => None,
        };
    };
    let of = |f: Form| {
        match f {
            Form::Prefix => prefix(c),
            Form::Infix => infix(c),
            Form::Postfix => postfix(c),
        }
        .map(|cat| (cat, f))
    };
    // the entry of the form, else the first one there is
    of(form).or_else(|| of(Form::Infix)).or_else(|| of(Form::Postfix)).or_else(|| of(Form::Prefix))
}

/// The class TeX gives an atom: it decides the space between two atoms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Ord,
    /// A big operator or a function name.
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    /// A fraction or a `\left ... \right` group.
    Inner,
}

/// The TeX class of an operator.
pub fn class(op: &Op) -> Class {
    let mut chars = op.text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return match category(&op.text, Form::Infix) {
            Some((Cat::Rel | Cat::Arrow, _)) => Class::Rel,
            Some((Cat::Bin, _)) => Class::Bin,
            Some((Cat::Named, _)) if op.form != Some(Form::Infix) => Class::Op,
            Some((Cat::Named, _)) => Class::Bin,
            _ => Class::Ord,
        };
    };
    let edge = |form: Form| match (form, prefix(c), postfix(c)) {
        (Form::Prefix, Some(Cat::Fence), _) => Some(Class::Open),
        (Form::Prefix, Some(Cat::Big | Cat::Integral), _) => Some(Class::Op),
        (Form::Postfix, _, Some(Cat::Fence)) => Some(Class::Close),
        _ => None,
    };
    match op.form {
        Some(form @ (Form::Prefix | Form::Postfix)) => edge(form).unwrap_or(Class::Ord),
        _ => match infix(c) {
            Some(Cat::Rel | Cat::Arrow) => Class::Rel,
            Some(Cat::Bin) => Class::Bin,
            Some(Cat::Sep) => Class::Punct,
            Some(_) => Class::Ord,
            None => edge(Form::Prefix).or_else(|| edge(Form::Postfix)).unwrap_or(Class::Ord),
        },
    }
}

/// What the dictionary says about `text` in `form`.
pub fn lookup(text: &str, form: Form) -> OpInfo {
    let first = text.chars().next().unwrap_or(' ');
    let mut info = OpInfo { form: Some(form), ..OpInfo::default() };
    let Some((cat, entry)) = category(text, form) else {
        // not in the dictionary: thick space, as MathML says
        (info.lspace, info.rspace) = (THICK, THICK);
        return info;
    };
    info.form = Some(entry);
    match cat {
        Cat::Rel => (info.lspace, info.rspace) = (THICK, THICK),
        Cat::Arrow => {
            (info.lspace, info.rspace) = (THICK, THICK);
            info.stretchy = true;
            info.horizontal = !is_vertical_arrow(first);
            info.accent = info.horizontal;
        }
        Cat::Bin => (info.lspace, info.rspace) = (MEDIUM, MEDIUM),
        Cat::Tight => {}
        Cat::Fence => (info.stretchy, info.symmetric) = (true, true),
        Cat::Integral => {
            (info.lspace, info.rspace) = (THIN, THIN);
            (info.largeop, info.symmetric) = (true, true);
        }
        Cat::Big => {
            (info.lspace, info.rspace) = (THIN, THIN);
            (info.largeop, info.symmetric, info.movablelimits) = (true, true, true);
        }
        Cat::Accent => (info.stretchy, info.accent, info.horizontal) = (true, true, true),
        Cat::Sep => info.rspace = THIN,
        Cat::Named => {
            info.rspace = THIN;
            info.movablelimits = LIMIT_NAMES.contains(&text);
        }
    }
    info
}

/// An operator as the layout sees it: the dictionary entry for its form
/// (`position`: the form its place in the row gives), changed by what the
/// source says.
pub fn resolve(op: &Op, position: Form) -> OpInfo {
    let mut info = lookup(&op.text, op.form.unwrap_or(position));
    if op.form.is_some() {
        info.form = op.form;
    }
    if let Some(l) = op.lspace {
        info.lspace = l.em;
    }
    if let Some(r) = op.rspace {
        info.rspace = r.em;
    }
    info.stretchy = op.stretchy.unwrap_or(info.stretchy);
    info.symmetric = op.symmetric.unwrap_or(info.symmetric);
    info.largeop = op.largeop.unwrap_or(info.largeop);
    info.movablelimits = op.movablelimits.unwrap_or(info.movablelimits);
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_pick_the_entry() {
        // a minus between things is binary, in front it is a sign
        assert_eq!(lookup("−", Form::Infix).lspace, MEDIUM);
        assert_eq!(lookup("−", Form::Prefix).lspace, 0.0);
        // no postfix entry: the infix one is used
        assert_eq!(lookup("+", Form::Postfix).form, Some(Form::Infix));
        assert_eq!(lookup("=", Form::Infix).rspace, THICK);
        assert_eq!(lookup(",", Form::Infix), OpInfo { form: Some(Form::Infix), rspace: THIN, ..OpInfo::default() });
        // a bar is a fence at both ends
        for f in [Form::Prefix, Form::Postfix] {
            let i = lookup("|", f);
            assert!(i.stretchy && i.symmetric && i.lspace == 0.0);
        }
        // not in the dictionary
        assert_eq!(lookup("☃", Form::Infix).lspace, THICK);
    }

    #[test]
    fn properties() {
        let sum = lookup("∑", Form::Prefix);
        assert!(sum.largeop && sum.movablelimits && sum.symmetric && !sum.stretchy);
        let int = lookup("∫", Form::Prefix);
        assert!(int.largeop && !int.movablelimits);
        // also where its place says infix: the prefix entry is the only one
        assert!(lookup("∑", Form::Infix).largeop);
        let paren = lookup("(", Form::Prefix);
        assert!(paren.stretchy && paren.symmetric && !paren.horizontal);
        let arrow = lookup("→", Form::Infix);
        assert!(arrow.stretchy && arrow.horizontal && arrow.lspace == THICK);
        assert!(!lookup("↑", Form::Infix).horizontal);
        let hat = lookup("^", Form::Postfix);
        assert!(hat.accent && hat.stretchy && hat.horizontal);
        assert!(lookup("\u{302}", Form::Infix).accent);
        assert!(lookup("lim", Form::Prefix).movablelimits);
        assert!(!lookup("sin", Form::Prefix).movablelimits);
        assert_eq!(lookup(":=", Form::Infix).lspace, THICK);
    }

    #[test]
    fn the_source_wins() {
        let op = Op { stretchy: Some(false), lspace: Some(crate::tree::Len::em(1.0)), form: Some(Form::Postfix), ..Op::new("(") };
        let i = resolve(&op, Form::Prefix);
        assert!(!i.stretchy && i.symmetric);
        assert_eq!((i.lspace, i.form), (1.0, Some(Form::Postfix)));
    }
}
