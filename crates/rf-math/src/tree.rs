//! The formula tree: what MathML and TeX are parsed into and what the
//! layout, the speech text and the MathML writer read.

/// A length: `em` font sizes plus `px` pixels. `ex` is written as 0.45 em.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Len {
    pub em: f32,
    pub px: f32,
}

impl Len {
    pub const fn em(em: f32) -> Len {
        Len { em, px: 0.0 }
    }

    pub const fn px(px: f32) -> Len {
        Len { em: 0.0, px }
    }

    /// Pixels at a font size.
    pub fn at(self, size: f32) -> f32 {
        self.em * size + self.px
    }

    /// A MathML length: `1.5em`, `2ex`, `3px`, `6pt`, `0`, a named space.
    pub fn parse(s: &str) -> Option<Len> {
        let s = s.trim();
        const NAMED: [&str; 7] = ["veryverythinmathspace", "verythinmathspace", "thinmathspace", "mediummathspace", "thickmathspace", "verythickmathspace", "veryverythickmathspace"];
        if let Some(i) = NAMED.iter().position(|n| s.strip_prefix("negative").unwrap_or(s) == *n) {
            let v = (i + 1) as f32 / 18.0;
            return Some(Len::em(if s.starts_with("negative") { -v } else { v }));
        }
        let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
        let v: f32 = s[..split].trim().parse().ok()?;
        Some(match &s[split..] {
            "em" => Len::em(v),
            "ex" => Len::em(v * 0.45),
            "mu" => Len::em(v / 18.0),
            "px" => Len::px(v),
            "pt" => Len::px(v * 4.0 / 3.0),
            "" if v == 0.0 => Len::default(),
            _ => return None,
        })
    }

    /// The length as MathML text.
    pub fn write(self) -> String {
        if self.px != 0.0 { format!("{}px", self.px + self.em * 16.0) } else { format!("{}em", (self.em * 1000.0).round() / 1000.0) }
    }
}

/// A colour as MathML and TeX write it: `#rgb`, `#rrggbb`, `#rrggbbaa` or
/// a basic name. Straight alpha 0xAARRGGBB.
pub fn parse_color(s: &str) -> Option<u32> {
    const NAMED: [(&str, u32); 16] = [
        ("black", 0x000000),
        ("white", 0xFFFFFF),
        ("red", 0xFF0000),
        ("green", 0x008000),
        ("blue", 0x0000FF),
        ("yellow", 0xFFFF00),
        ("cyan", 0x00FFFF),
        ("magenta", 0xFF00FF),
        ("gray", 0x808080),
        ("grey", 0x808080),
        ("orange", 0xFFA500),
        ("purple", 0x800080),
        ("brown", 0xA52A2A),
        ("pink", 0xFFC0CB),
        ("teal", 0x008080),
        ("violet", 0xEE82EE),
    ];
    let s = s.trim();
    if let Some(&(_, rgb)) = NAMED.iter().find(|n| n.0.eq_ignore_ascii_case(s)) {
        return Some(0xFF00_0000 | rgb);
    }
    let hex = s.strip_prefix('#')?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => Some(0xFF00_0000 | ((v & 0xF00) * 0x1100) | ((v & 0xF0) * 0x110) | ((v & 0xF) * 0x11)),
        6 => Some(0xFF00_0000 | v),
        8 => Some(v.rotate_right(8)),
        _ => None,
    }
}

/// `mathvariant`: the alphabet letters and digits are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Normal,
    Bold,
    Italic,
    BoldItalic,
    DoubleStruck,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
    SansSerif,
    SansBold,
    SansItalic,
    SansBoldItalic,
    Monospace,
}

impl Variant {
    pub const NAMES: [(&'static str, Variant); 14] = [
        ("normal", Variant::Normal),
        ("bold", Variant::Bold),
        ("italic", Variant::Italic),
        ("bold-italic", Variant::BoldItalic),
        ("double-struck", Variant::DoubleStruck),
        ("script", Variant::Script),
        ("bold-script", Variant::BoldScript),
        ("fraktur", Variant::Fraktur),
        ("bold-fraktur", Variant::BoldFraktur),
        ("sans-serif", Variant::SansSerif),
        ("bold-sans-serif", Variant::SansBold),
        ("sans-serif-italic", Variant::SansItalic),
        ("sans-serif-bold-italic", Variant::SansBoldItalic),
        ("monospace", Variant::Monospace),
    ];

    pub fn parse(s: &str) -> Option<Variant> {
        Self::NAMES.iter().find(|(n, _)| *n == s.trim()).map(|&(_, v)| v)
    }

    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|(_, v)| *v == self).map_or("normal", |&(n, _)| n)
    }
}

/// The form of an operator: where it stands in its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Prefix,
    Infix,
    Postfix,
}

/// An operator (`mo`): its text and what the source says about it. What
/// is `None` comes from the operator dictionary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Op {
    pub text: String,
    pub form: Option<Form>,
    pub lspace: Option<Len>,
    pub rspace: Option<Len>,
    pub stretchy: Option<bool>,
    pub symmetric: Option<bool>,
    pub largeop: Option<bool>,
    pub movablelimits: Option<bool>,
    pub minsize: Option<Len>,
    pub maxsize: Option<Len>,
}

impl Op {
    pub fn new(text: impl Into<String>) -> Op {
        Op { text: text.into(), ..Op::default() }
    }

    /// An operator that keeps its size (a TeX delimiter without `\left`).
    pub fn fixed(text: impl Into<String>) -> Op {
        Op { stretchy: Some(false), ..Op::new(text) }
    }
}

/// How a table column or cell is aligned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

/// What `mstyle` (or the same attributes on any element) changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub display: Option<bool>,
    /// (relative, value): `scriptlevel="+1"` is (true, 1).
    pub level: Option<(bool, i8)>,
    pub variant: Option<Variant>,
    /// `mathcolor`, straight alpha 0xAARRGGBB.
    pub color: Option<u32>,
    /// `mathsize`.
    pub size: Option<Len>,
}

impl Style {
    pub fn is_empty(&self) -> bool {
        *self == Style::default()
    }
}

/// `menclose` notations (bits).
pub mod notation {
    pub const BOX: u16 = 1;
    pub const TOP: u16 = 2;
    pub const BOTTOM: u16 = 4;
    pub const LEFT: u16 = 8;
    pub const RIGHT: u16 = 16;
    pub const UP_STRIKE: u16 = 32;
    pub const DOWN_STRIKE: u16 = 64;
    pub const H_STRIKE: u16 = 128;
    pub const V_STRIKE: u16 = 256;
    pub const ROUNDED: u16 = 512;

    pub const NAMES: [(&str, u16); 10] = [
        ("box", BOX),
        ("top", TOP),
        ("bottom", BOTTOM),
        ("left", LEFT),
        ("right", RIGHT),
        ("updiagonalstrike", UP_STRIKE),
        ("downdiagonalstrike", DOWN_STRIKE),
        ("horizontalstrike", H_STRIKE),
        ("verticalstrike", V_STRIKE),
        ("roundedbox", ROUNDED),
    ];
}

/// A table (`mtable`): cells by row, and how they are set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub rows: Vec<Vec<Node>>,
    /// Alignment per column; the last one repeats. Empty: centered.
    pub align: Vec<Align>,
    /// Space between columns; the last one repeats. Empty: 0.8 em.
    pub col_gap: Vec<Len>,
    /// Extra space between rows.
    pub row_gap: Len,
    /// Cells are in display style (`aligned`).
    pub display: bool,
}

/// One node of a formula.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// `mrow`: its children in a row.
    Row(Vec<Node>),
    /// `mi`: an identifier. One letter is italic unless `Style` says otherwise.
    Ident(String),
    /// `mn`: a number.
    Number(String),
    /// `mo`: an operator, fence, separator or accent.
    Op(Op),
    /// `mtext`: plain text.
    Text(String),
    /// `mspace`: empty room.
    Space { width: Len, height: Len, depth: Len },
    /// `mfrac`. `thickness`: `linethickness` (None: the font's rule).
    Frac { num: Box<Node>, den: Box<Node>, thickness: Option<Len> },
    /// `msqrt`.
    Sqrt(Box<Node>),
    /// `mroot`.
    Root { base: Box<Node>, index: Box<Node> },
    /// `msub`, `msup`, `msubsup`.
    Scripts { base: Box<Node>, sub: Option<Box<Node>>, sup: Option<Box<Node>> },
    /// `munder`, `mover`, `munderover`. `accent`: the `accent` attribute
    /// (None: from the operator dictionary).
    UnderOver { base: Box<Node>, under: Option<Box<Node>>, over: Option<Box<Node>>, accent: Option<bool> },
    /// `mmultiscripts`: (sub, sup) pairs after and before the base.
    Multiscripts { base: Box<Node>, post: Vec<(Option<Node>, Option<Node>)>, pre: Vec<(Option<Node>, Option<Node>)> },
    /// `mtable`.
    Table(Table),
    /// `mpadded`: a body with a changed box. `None`: as the body.
    Padded { body: Box<Node>, width: Option<Len>, height: Option<Len>, depth: Option<Len>, lspace: Len, voffset: Len },
    /// `mphantom`: room for the body, nothing drawn.
    Phantom(Box<Node>),
    /// `mstyle`, and style attributes on other elements.
    Style(Style, Box<Node>),
    /// `menclose`: [`notation`] bits.
    Enclose(u16, Box<Node>),
    /// `merror`.
    Error(Box<Node>),
}

impl Node {
    pub fn ident(s: impl Into<String>) -> Node {
        Node::Ident(s.into())
    }

    pub fn number(s: impl Into<String>) -> Node {
        Node::Number(s.into())
    }

    pub fn op(s: impl Into<String>) -> Node {
        Node::Op(Op::new(s))
    }

    pub fn text(s: impl Into<String>) -> Node {
        Node::Text(s.into())
    }

    /// An error message in place of a formula.
    pub fn error(message: impl Into<String>) -> Node {
        Node::Error(Box::new(Node::Text(message.into())))
    }

    /// A row, or the only node of a list of one.
    pub fn row(mut nodes: Vec<Node>) -> Node {
        if nodes.len() == 1 { nodes.pop().unwrap() } else { Node::Row(nodes) }
    }

    /// Empty room `em` wide.
    pub fn space(em: f32) -> Node {
        Node::Space { width: Len::em(em), height: Len::default(), depth: Len::default() }
    }

    pub fn frac(num: Node, den: Node) -> Node {
        Node::Frac { num: Box::new(num), den: Box::new(den), thickness: None }
    }

    pub fn superscript(base: Node, sup: Node) -> Node {
        Node::Scripts { base: Box::new(base), sub: None, sup: Some(Box::new(sup)) }
    }

    pub fn subscript(base: Node, sub: Node) -> Node {
        Node::Scripts { base: Box::new(base), sub: Some(Box::new(sub)), sup: None }
    }

    pub fn styled(style: Style, body: Node) -> Node {
        if style.is_empty() { body } else { Node::Style(style, Box::new(body)) }
    }

    /// The operator at the core of this node: the node itself, or the base
    /// of scripts and limits around it (an "embellished operator").
    pub fn core_op(&self) -> Option<&Op> {
        match self {
            Node::Op(op) => Some(op),
            Node::Scripts { base, .. } | Node::UnderOver { base, .. } | Node::Multiscripts { base, .. } => base.core_op(),
            Node::Style(_, body) | Node::Padded { body, .. } => body.core_op(),
            Node::Row(list) if list.len() == 1 => list[0].core_op(),
            _ => None,
        }
    }

    /// Like [`Node::core_op`], to change it.
    pub fn core_op_mut(&mut self) -> Option<&mut Op> {
        match self {
            Node::Op(op) => Some(op),
            Node::Scripts { base, .. } | Node::UnderOver { base, .. } | Node::Multiscripts { base, .. } => base.core_op_mut(),
            Node::Style(_, body) | Node::Padded { body, .. } => body.core_op_mut(),
            Node::Row(list) if list.len() == 1 => list[0].core_op_mut(),
            _ => None,
        }
    }

    /// Takes no room that matters for the form of operators next to it
    /// (MathML: "space-like").
    pub fn is_space_like(&self) -> bool {
        match self {
            Node::Space { .. } | Node::Text(_) => true,
            Node::Row(list) => list.iter().all(Node::is_space_like),
            Node::Style(_, body) | Node::Padded { body, .. } | Node::Phantom(body) => body.is_space_like(),
            _ => false,
        }
    }
}
