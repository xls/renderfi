//! Editing a formula: a structural caret, selections of whole parts,
//! typing with templates, commands, undo and the clipboard forms. This is
//! the model of `<math editable>`; it works without a `Ui`.
//!
//! The tree an editor works on is in a normal form ([`normalize`]): every
//! place you can type into is a [`Node::Row`]. These places are the
//! content of the formula, a numerator and a denominator, a radicand and
//! the index of a root, a base and its scripts, limits, the cells of a
//! matrix, and the content between two fences. Fences are a row of three
//! items: the opening operator, a row, the closing operator. A number is
//! one item per digit, so the caret can stand between digits.
//!
//! A position ([`Pos`]) names a row by the path that leads to it (for each
//! level, the item and which of its rows) and a place between the items
//! of that row. A selection is always a run of whole items of one row:
//! the anchor and the caret may be in different rows, and the selection
//! is then the run of the row both are in that covers them.

use crate::layout::{Layout, Mark};
use crate::tree::{Form, Len, Node, Op, Style, Table, Variant};
use crate::{mathml, opdict, speech, symbols, tex};
use std::borrow::Cow;
use std::collections::HashMap;

/// One level of a path: the item of a row, and which of its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Step {
    pub item: usize,
    /// The row of the item: see [`slots`].
    pub slot: usize,
}

/// A place between two items of a row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pos {
    /// The way from the content of the formula to the row.
    pub path: Vec<Step>,
    /// How many items of the row are before the place.
    pub at: usize,
}

impl Pos {
    pub fn new(path: Vec<Step>, at: usize) -> Pos {
        Pos { path, at }
    }
}

/// An edit of [`Editor::run`]: the commands of a toolbar and of the keys.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Text as typed on the keyboard: letters become identifiers, digits
    /// numbers, signs operators; `/`, `^`, `_` and `(` make templates.
    InsertText(String),
    /// One symbol by its TeX name without the backslash (`alpha`, `leq`,
    /// `sum`, `sin`), or the symbol itself (`α`, `≤`).
    InsertSymbol(String),
    /// TeX (the linear form) put in at the caret.
    InsertTex(String),
    /// The whole formula from MathML (the undo history stays).
    SetMathml(String),
    /// A fraction: the selection, or the operand before the caret, is the
    /// numerator.
    Fraction,
    /// A square root around the selection.
    SquareRoot,
    /// A root with an index around the selection.
    Root,
    /// A superscript on the item before the caret (or on the selection).
    Superscript,
    /// A subscript on the item before the caret (or on the selection).
    Subscript,
    /// Parentheses that grow with their content, around the selection.
    Parentheses,
    /// A matrix in parentheses.
    Matrix { rows: usize, cols: usize },
    /// A row after the row of the caret in a matrix.
    AddRow,
    /// A column after the column of the caret in a matrix.
    AddColumn,
    RemoveRow,
    RemoveColumn,
    DeleteBackward,
    DeleteForward,
    SelectAll,
    Undo,
    Redo,
}

impl Command {
    /// The inputType of the Input Events spec (`beforeinput`, `input`),
    /// and names in its style for what the spec has none for.
    pub fn input_type(&self) -> &'static str {
        match self {
            Command::InsertText(_) | Command::InsertSymbol(_) | Command::InsertTex(_) => "insertText",
            Command::SetMathml(_) => "insertReplacementText",
            Command::Fraction => "insertFraction",
            Command::SquareRoot => "insertSquareRoot",
            Command::Root => "insertRoot",
            Command::Superscript => "insertSuperscript",
            Command::Subscript => "insertSubscript",
            Command::Parentheses => "insertParentheses",
            Command::Matrix { .. } => "insertMatrix",
            Command::AddRow => "insertRow",
            Command::AddColumn => "insertColumn",
            Command::RemoveRow => "deleteRow",
            Command::RemoveColumn => "deleteColumn",
            Command::DeleteBackward => "deleteContentBackward",
            Command::DeleteForward => "deleteContentForward",
            Command::SelectAll => "selectAll",
            Command::Undo => "historyUndo",
            Command::Redo => "historyRedo",
        }
    }

    /// Does it change the formula (else it only moves the selection)?
    pub fn edits(&self) -> bool {
        *self != Command::SelectAll
    }
}

/// A caret move ([`Editor::move_caret`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    /// The start of the row.
    Home,
    /// The end of the row.
    End,
}

/// What kind of part the caret is in, for a toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Structure {
    /// The content of the formula.
    #[default]
    Formula,
    Fraction,
    /// A square root or a root with an index.
    Root,
    /// A superscript, a subscript, or the base of one.
    Script,
    /// The limits of a big operator, an accent, an over or under script.
    Limits,
    Matrix,
    /// Between two fences.
    Fence,
    /// A styled or framed group.
    Group,
}

/// The state of an editor for a toolbar ([`Editor::state`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditState {
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_selection: bool,
    /// The part the caret is in (the nearest one).
    pub structure: Structure,
    /// How deep the caret is: 0 in the content of the formula.
    pub depth: usize,
    /// In a matrix (the nearest one): its size and the cell of the caret.
    pub rows: usize,
    pub cols: usize,
    pub row: usize,
    pub col: usize,
    /// The formula has nothing in it.
    pub empty: bool,
}

const OPEN: [&str; 8] = ["(", "[", "{", "⟨", "⌊", "⌈", "|", "‖"];
const CLOSE: [&str; 8] = [")", "]", "}", "⟩", "⌋", "⌉", "|", "‖"];
/// Names typed without a backslash that become functions or templates
/// (as in MathQuill): longest first.
const AUTO: [&str; 26] = [
    "arcsin", "arccos", "arctan", "theta", "sqrt", "prod", "sin", "cos", "tan", "sec", "csc", "cot", "log", "exp", "lim", "max", "min", "det", "gcd", "sum", "int", "deg", "ker", "dim", "ln", "pi",
];
const THIN: f32 = 3.0 / 18.0;

// ---- the slots of a node ------------------------------------------------------------

/// The rows of a node in the order Left and Right visit them: only the
/// ones you can type into (a row; a lone operator, like the sign of a
/// sum or an accent, is not one). Slot numbers: a fraction 0 numerator,
/// 1 denominator; a square root 0; a root 0 base, 1 index; scripts and
/// limits 0 base, 1 below, 2 above; a matrix row * columns + column;
/// fences 1; a styled or framed group 0.
pub fn slots(node: &Node) -> Vec<usize> {
    let order: Vec<usize> = match node {
        Node::Row(_) => vec![1],
        Node::Frac { .. } => vec![0, 1],
        Node::Sqrt(_) => vec![0],
        Node::Root { .. } => vec![1, 0],
        Node::Scripts { .. } => vec![0, 2, 1],
        Node::UnderOver { .. } => vec![1, 2, 0],
        Node::Table(t) => (0..t.rows.len() * cols(t)).collect(),
        Node::Style(..) | Node::Enclose(..) | Node::Padded { .. } | Node::Error(_) => vec![0],
        _ => Vec::new(),
    };
    order.into_iter().filter(|&i| slot(node, i).is_some()).collect()
}

/// The columns of a table (its longest row).
fn cols(t: &Table) -> usize {
    t.rows.iter().map(Vec::len).max().unwrap_or(0)
}

/// Fences in normal form: the opening operator, a row, the closing one.
fn is_fence(list: &[Node]) -> bool {
    matches!(list, [Node::Op(_), Node::Row(_), Node::Op(_)])
}

fn slot_node(node: &Node, i: usize) -> Option<&Node> {
    let n: &Node = match (node, i) {
        (Node::Row(l), 1) if is_fence(l) => &l[1],
        (Node::Frac { num, .. }, 0) => num,
        (Node::Frac { den, .. }, 1) => den,
        (Node::Sqrt(b), 0) => b,
        (Node::Root { base, .. }, 0) => base,
        (Node::Root { index, .. }, 1) => index,
        (Node::Scripts { base, .. } | Node::UnderOver { base, .. }, 0) => base,
        (Node::Scripts { sub: Some(n), .. } | Node::UnderOver { under: Some(n), .. }, 1) => n,
        (Node::Scripts { sup: Some(n), .. } | Node::UnderOver { over: Some(n), .. }, 2) => n,
        (Node::Table(t), i) => {
            let c = cols(t);
            if c == 0 {
                return None;
            }
            t.rows.get(i / c)?.get(i % c)?
        }
        (Node::Style(_, b) | Node::Enclose(_, b) | Node::Error(b), 0) => b,
        (Node::Padded { body, .. }, 0) => body,
        _ => return None,
    };
    matches!(n, Node::Row(_)).then_some(n)
}

/// A row of a node (see [`slots`]).
pub fn slot(node: &Node, i: usize) -> Option<&Vec<Node>> {
    match slot_node(node, i)? {
        Node::Row(l) => Some(l),
        _ => None,
    }
}

fn slot_mut(node: &mut Node, i: usize) -> Option<&mut Vec<Node>> {
    if let Node::Row(l) = node {
        return match (i, is_fence(l)) {
            (1, true) => match &mut l[1] {
                Node::Row(x) => Some(x),
                _ => None,
            },
            _ => None,
        };
    }
    let n: &mut Node = match (node, i) {
        (Node::Frac { num, .. }, 0) => num,
        (Node::Frac { den, .. }, 1) => den,
        (Node::Sqrt(b), 0) => b,
        (Node::Root { base, .. }, 0) => base,
        (Node::Root { index, .. }, 1) => index,
        (Node::Scripts { base, .. } | Node::UnderOver { base, .. }, 0) => base,
        (Node::Scripts { sub: Some(n), .. } | Node::UnderOver { under: Some(n), .. }, 1) => n,
        (Node::Scripts { sup: Some(n), .. } | Node::UnderOver { over: Some(n), .. }, 2) => n,
        (Node::Table(t), i) => {
            let c = cols(t);
            if c == 0 {
                return None;
            }
            t.rows.get_mut(i / c)?.get_mut(i % c)?
        }
        (Node::Style(_, b) | Node::Enclose(_, b) | Node::Error(b), 0) => b,
        (Node::Padded { body, .. }, 0) => body,
        _ => return None,
    };
    match n {
        Node::Row(l) => Some(l),
        _ => None,
    }
}

/// Up and Down inside a node: the row above or below `slot`.
fn vertical(node: &Node, slot_index: usize, up: bool) -> Option<usize> {
    let has = |i| slot(node, i).is_some();
    let target = match (node, slot_index, up) {
        (Node::Frac { .. }, 1, true) => 0,
        (Node::Frac { .. }, 0, false) => 1,
        (Node::Root { .. }, 0, true) => 1,
        (Node::Root { .. }, 1, false) => 0,
        (Node::Scripts { .. }, 0, true) => 2,
        (Node::Scripts { .. }, 0, false) => 1,
        (Node::Scripts { .. }, 2, false) => {
            if has(1) {
                1
            } else {
                0
            }
        }
        (Node::Scripts { .. }, 1, true) => {
            if has(2) {
                2
            } else {
                0
            }
        }
        (Node::UnderOver { .. }, 0, true) => 2,
        (Node::UnderOver { .. }, 0, false) => 1,
        (Node::UnderOver { .. }, 2, false) => {
            if has(0) {
                0
            } else {
                1
            }
        }
        (Node::UnderOver { .. }, 1, true) => {
            if has(0) {
                0
            } else {
                2
            }
        }
        (Node::Table(t), i, up) => {
            let c = cols(t).max(1);
            if up {
                i.checked_sub(c)?
            } else if i / c + 1 < t.rows.len() {
                i + c
            } else {
                return None;
            }
        }
        _ => return None,
    };
    has(target).then_some(target)
}

/// Are all the rows of a node empty (an empty template)?
fn all_empty(node: &Node) -> bool {
    let s = slots(node);
    !s.is_empty() && s.iter().all(|&i| slot(node, i).is_some_and(Vec::is_empty))
}

// ---- the normal form -------------------------------------------------------------

/// The tree in the normal form of an editor (see the module docs). Any
/// tree from [`mathml::parse`] or [`tex::parse`] can be given; the
/// formula looks the same.
pub fn normalize(node: Node) -> Node {
    // `<math display="block">` is the display style of the node, not a
    // group in the formula
    let node = match node {
        Node::Style(st, body) if st == (Style { display: st.display, ..Style::default() }) => *body,
        n => n,
    };
    Node::Row(slot_items(node))
}

/// A list of items between two fences that match (`(a)` but not `(a)+(b)`).
pub(crate) fn fence_like(list: &[Node]) -> bool {
    let (Some(Node::Op(a)), Some(Node::Op(b))) = (list.first(), list.last()) else { return false };
    if list.len() < 2 || !OPEN.contains(&a.text.as_str()) || !CLOSE.contains(&b.text.as_str()) || a.stretchy == Some(false) || b.stretchy == Some(false) {
        return false;
    }
    let last = list.len() - 1;
    let mut depth = 0i32;
    for (i, n) in list.iter().enumerate() {
        let Node::Op(op) = n else { continue };
        let t = op.text.as_str();
        if t == "|" || t == "‖" {
            // (the same sign opens and closes: only the ends count)
            if i == 0 {
                depth += 1;
            } else if i == last {
                depth -= 1;
            }
        } else if OPEN.contains(&t) {
            depth += 1;
        } else if CLOSE.contains(&t) {
            depth -= 1;
        }
        if depth <= 0 && i < last {
            return false;
        }
    }
    depth == 0
}

fn slot_items(node: Node) -> Vec<Node> {
    let mut out = Vec::new();
    match node {
        // a place that holds exactly a fenced group
        Node::Row(list) if fence_like(&list) => push_item(Node::Row(list), &mut out),
        Node::Row(list) => {
            for n in list {
                push_item(n, &mut out);
            }
        }
        n => push_item(n, &mut out),
    }
    out
}

fn push_item(node: Node, out: &mut Vec<Node>) {
    match node {
        Node::Row(mut list) if fence_like(&list) => {
            let close = list.pop().unwrap();
            let open = list.remove(0);
            let mut inner = Vec::new();
            for n in list {
                push_item(n, &mut inner);
            }
            out.push(Node::Row(vec![open, Node::Row(inner), close]));
        }
        Node::Row(list) => {
            for n in list {
                push_item(n, out);
            }
        }
        Node::Number(t) if t.chars().count() > 1 => out.extend(t.chars().map(|c| Node::Number(c.to_string()))),
        n => out.push(item(n)),
    }
}

/// The node in the box as a row (the box is kept).
fn to_slot(mut b: Box<Node>) -> Box<Node> {
    let n = std::mem::replace(&mut *b, Node::Row(Vec::new()));
    *b = Node::Row(slot_items(n));
    b
}

/// A row, or a lone operator as it is (the sign of a sum, an accent).
fn to_slot_or_op(mut b: Box<Node>) -> Box<Node> {
    let n = std::mem::replace(&mut *b, Node::Row(Vec::new()));
    *b = match n {
        Node::Op(op) => Node::Op(op),
        Node::Row(mut l) if l.len() == 1 && matches!(l[0], Node::Op(_)) => l.pop().unwrap(),
        n => Node::Row(slot_items(n)),
    };
    b
}

fn is_token(n: &Node) -> bool {
    matches!(n, Node::Ident(_) | Node::Number(_) | Node::Op(_) | Node::Text(_) | Node::Space { .. })
}

fn item(node: Node) -> Node {
    match node {
        Node::Frac { num, den, thickness } => Node::Frac { num: to_slot(num), den: to_slot(den), thickness },
        Node::Sqrt(b) => Node::Sqrt(to_slot(b)),
        Node::Root { base, index } => Node::Root { base: to_slot(base), index: to_slot(index) },
        Node::Scripts { base, sub, sup } => Node::Scripts { base: to_slot_or_op(base), sub: sub.map(to_slot), sup: sup.map(to_slot) },
        Node::UnderOver { base, under, over, accent } => Node::UnderOver { base: to_slot_or_op(base), under: under.map(to_slot_or_op), over: over.map(to_slot_or_op), accent },
        Node::Table(mut t) => {
            let c = cols(&t).max(1);
            if t.rows.is_empty() {
                t.rows.push(Vec::new());
            }
            for row in &mut t.rows {
                row.resize(c, Node::Row(Vec::new()));
                for cell in row.iter_mut() {
                    *cell = Node::Row(slot_items(std::mem::replace(cell, Node::Row(Vec::new()))));
                }
            }
            Node::Table(t)
        }
        // a styled letter stays one item (an upright capital Greek letter)
        Node::Style(st, b) if is_token(&b) => Node::Style(st, b),
        Node::Style(st, b) => match *b {
            Node::Row(mut l) if l.len() == 1 && is_token(&l[0]) => Node::Style(st, Box::new(l.pop().unwrap())),
            b => Node::Style(st, to_slot(Box::new(b))),
        },
        Node::Enclose(bits, b) => Node::Enclose(bits, to_slot(b)),
        Node::Padded { body, width, height, depth, lspace, voffset } => Node::Padded { body: to_slot(body), width, height, depth, lspace, voffset },
        Node::Error(b) => Node::Error(to_slot(b)),
        n => n,
    }
}

/// The tree to write out: the digits of a number in one `mn` again.
pub fn export(node: &Node) -> Node {
    let mut n = node.clone();
    join_numbers(&mut n);
    n
}

fn join_numbers(node: &mut Node) {
    match node {
        Node::Row(list) => {
            for n in list.iter_mut() {
                join_numbers(n);
            }
            let mut out: Vec<Node> = Vec::with_capacity(list.len());
            for n in list.drain(..) {
                if let (Node::Number(t), Some(Node::Number(prev))) = (&n, out.last_mut())
                    && t.chars().chain(prev.chars()).all(|c| c.is_ascii_digit() || c == '.')
                {
                    prev.push_str(t);
                    continue;
                }
                out.push(n);
            }
            *list = out;
        }
        Node::Frac { num, den, .. } => {
            join_numbers(num);
            join_numbers(den);
        }
        Node::Sqrt(b) | Node::Phantom(b) | Node::Style(_, b) | Node::Enclose(_, b) | Node::Error(b) => join_numbers(b),
        Node::Padded { body, .. } => join_numbers(body),
        Node::Root { base, index } => {
            join_numbers(base);
            join_numbers(index);
        }
        Node::Scripts { base, sub, sup } => {
            join_numbers(base);
            for n in [sub, sup].into_iter().flatten() {
                join_numbers(n);
            }
        }
        Node::UnderOver { base, under, over, .. } => {
            join_numbers(base);
            for n in [under, over].into_iter().flatten() {
                join_numbers(n);
            }
        }
        Node::Table(t) => {
            for cell in t.rows.iter_mut().flatten() {
                join_numbers(cell);
            }
        }
        _ => {}
    }
}

/// Read MathML (text that starts with `<`) or TeX into items of a row.
pub fn parse_items(text: &str) -> Option<Vec<Node>> {
    let t = text.trim();
    let tree = if t.starts_with('<') { mathml::parse(t).ok()? } else { tex::parse(t).ok()? };
    match normalize(tree) {
        Node::Row(items) => Some(items),
        _ => None,
    }
}

// ---- the editor ------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Snap {
    tree: Node,
    caret: Pos,
    anchor: Pos,
}

/// What an edit is, for undo: typing joins one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Other,
}

/// A formula being edited. See the module docs.
#[derive(Clone, Debug)]
pub struct Editor {
    tree: Node,
    caret: Pos,
    anchor: Pos,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// The last edit was typing at the caret: more typing joins its step.
    typing: bool,
    /// A command being typed after `\` (without it).
    command: Option<String>,
    /// An input method's text before it commits.
    preedit: String,
    /// Where Up and Down aim (x of the formula).
    goal_x: Option<f32>,
}

/// How many undo steps are kept.
const HISTORY: usize = 200;

impl Default for Editor {
    fn default() -> Editor {
        Editor::new(Node::Row(Vec::new()))
    }
}

impl Editor {
    /// An editor of `tree` (any tree: it is put in normal form), with the
    /// caret at the end.
    pub fn new(tree: Node) -> Editor {
        let tree = normalize(tree);
        let end = match &tree {
            Node::Row(l) => l.len(),
            _ => 0,
        };
        let caret = Pos::new(Vec::new(), end);
        Editor { tree, anchor: caret.clone(), caret, undo: Vec::new(), redo: Vec::new(), typing: false, command: None, preedit: String::new(), goal_x: None }
    }

    /// The formula (a row in normal form).
    pub fn tree(&self) -> &Node {
        &self.tree
    }

    /// A new formula: the history starts over, the caret goes to the end.
    pub fn set_tree(&mut self, tree: Node) {
        *self = Editor::new(tree);
    }

    pub fn caret(&self) -> &Pos {
        &self.caret
    }

    pub fn anchor(&self) -> &Pos {
        &self.anchor
    }

    /// Put the anchor and the caret there (moved into the tree when they
    /// are outside it). Equal: only a caret.
    pub fn set_selection(&mut self, anchor: Pos, caret: Pos) {
        self.finish_command();
        self.anchor = self.clamp(anchor);
        self.caret = self.clamp(caret);
        self.typing = false;
        self.goal_x = None;
    }

    /// The selection: the row, and the first and the end item of the run.
    pub fn selection(&self) -> Option<(Vec<Step>, usize, usize)> {
        let (a, f) = (&self.anchor, &self.caret);
        let k = a.path.iter().zip(&f.path).take_while(|(x, y)| x == y).count();
        let span = |p: &Pos| if p.path.len() > k { (p.path[k].item, p.path[k].item + 1) } else { (p.at, p.at) };
        let ((a0, a1), (f0, f1)) = (span(a), span(f));
        let (s, e) = (a0.min(f0), a1.max(f1));
        (s < e).then(|| (a.path[..k].to_vec(), s, e))
    }

    /// The selected items as a row.
    pub fn selected(&self) -> Option<Node> {
        let (path, s, e) = self.selection()?;
        Some(Node::Row(self.row(&path)[s..e].to_vec()))
    }

    /// The items of the row at `path` (empty when there is none).
    pub fn row(&self, path: &[Step]) -> &[Node] {
        row_of(&self.tree, path).map_or(&[], Vec::as_slice)
    }

    fn row_mut(&mut self, path: &[Step]) -> &mut Vec<Node> {
        row_of_mut(&mut self.tree, path).expect("a path in the tree")
    }

    /// A position moved into the tree.
    fn clamp(&self, mut p: Pos) -> Pos {
        let mut list: &[Node] = self.row(&[]);
        let mut ok = 0;
        for s in &p.path {
            match list.get(s.item).and_then(|n| slot(n, s.slot)) {
                Some(l) => list = l,
                None => break,
            }
            ok += 1;
        }
        p.path.truncate(ok);
        p.at = p.at.min(list.len());
        p
    }

    fn set_caret(&mut self, p: Pos) {
        self.caret = p;
        self.anchor = self.caret.clone();
    }

    // ---- moving ------------------------------------------------------------------

    /// Move the caret. `extend`: keep the anchor (Shift): the selection
    /// grows by whole items, and out of a part to the whole part. Up and
    /// Down need the places of the rows (`geo`). False when it could not
    /// move.
    pub fn move_caret(&mut self, m: Move, extend: bool, geo: Option<&Geometry>) -> bool {
        self.finish_command();
        self.typing = false;
        let before = (self.caret.clone(), self.anchor.clone());
        if !matches!(m, Move::Up | Move::Down) {
            self.goal_x = None;
        }
        match (m, extend) {
            (Move::Up | Move::Down, _) => return geo.is_some_and(|g| self.vertical(m == Move::Up, g)),
            (Move::Left | Move::Right, true) => self.extend_h(m == Move::Right),
            (Move::Left | Move::Right, false) => match self.selection() {
                // a selection collapses to its side
                Some((path, s, e)) => self.set_caret(Pos::new(path, if m == Move::Left { s } else { e })),
                None => {
                    let p = if m == Move::Left { self.left_of(&self.caret) } else { self.right_of(&self.caret) };
                    self.set_caret(p);
                }
            },
            (Move::Home | Move::End, _) => {
                let path = match (extend, self.selection()) {
                    (true, Some((path, _, _))) => path,
                    _ => self.caret.path.clone(),
                };
                let at = if m == Move::Home { 0 } else { self.row(&path).len() };
                if extend {
                    self.caret = Pos::new(path, at);
                } else {
                    self.set_caret(Pos::new(path, at));
                }
            }
        }
        (self.caret.clone(), self.anchor.clone()) != before
    }

    /// One place right: into the first row of a part, to the next row of
    /// the part, out of it.
    fn right_of(&self, p: &Pos) -> Pos {
        let row = self.row(&p.path);
        if let Some(item) = row.get(p.at) {
            return match slots(item).first() {
                Some(&s) => Pos::new(with(&p.path, Step { item: p.at, slot: s }), 0),
                None => Pos::new(p.path.clone(), p.at + 1),
            };
        }
        let Some((&last, parent)) = p.path.split_last() else { return p.clone() };
        let owner = &self.row(parent)[last.item];
        let order = slots(owner);
        match order.iter().position(|&s| s == last.slot).and_then(|i| order.get(i + 1)) {
            Some(&next) => Pos::new(with(parent, Step { item: last.item, slot: next }), 0),
            None => Pos::new(parent.to_vec(), last.item + 1),
        }
    }

    fn left_of(&self, p: &Pos) -> Pos {
        if p.at > 0 {
            let item = &self.row(&p.path)[p.at - 1];
            return match slots(item).last() {
                Some(&s) => {
                    let path = with(&p.path, Step { item: p.at - 1, slot: s });
                    let len = self.row(&path).len();
                    Pos::new(path, len)
                }
                None => Pos::new(p.path.clone(), p.at - 1),
            };
        }
        let Some((&last, parent)) = p.path.split_last() else { return p.clone() };
        let owner = &self.row(parent)[last.item];
        let order = slots(owner);
        match order.iter().position(|&s| s == last.slot).and_then(|i| i.checked_sub(1)).map(|i| order[i]) {
            Some(prev) => {
                let path = with(parent, Step { item: last.item, slot: prev });
                let len = self.row(&path).len();
                Pos::new(path, len)
            }
            None => Pos::new(parent.to_vec(), last.item),
        }
    }

    /// Shift+Left and Shift+Right: the caret moves by whole items of the
    /// selection's row; past the end of a row the whole part is selected.
    fn extend_h(&mut self, right: bool) {
        let (path, _, _) = self.selection().unwrap_or((self.caret.path.clone(), 0, 0));
        let k = path.len();
        let focus = if self.caret.path.len() > k {
            let i = self.caret.path[k].item;
            if right { i + 1 } else { i }
        } else {
            self.caret.at
        };
        let len = self.row(&path).len();
        self.caret = if right && focus < len {
            Pos::new(path, focus + 1)
        } else if !right && focus > 0 {
            Pos::new(path, focus - 1)
        } else if let Some((last, parent)) = path.split_last() {
            Pos::new(parent.to_vec(), if right { last.item + 1 } else { last.item })
        } else {
            Pos::new(path, focus)
        };
    }

    fn vertical(&mut self, up: bool, geo: &Geometry) -> bool {
        let Some(x) = self.goal_x.or_else(|| geo.caret(&self.caret).map(|c| c.0)) else { return false };
        for k in (0..self.caret.path.len()).rev() {
            let step = self.caret.path[k];
            let owner = &self.row(&self.caret.path[..k])[step.item];
            if let Some(t) = vertical(owner, step.slot, up) {
                let path = with(&self.caret.path[..k], Step { item: step.item, slot: t });
                let at = geo.nearest_in_row(&path, x).unwrap_or(0);
                self.set_caret(Pos::new(path, at));
                self.goal_x = Some(x);
                return true;
            }
        }
        false
    }

    // ---- editing -----------------------------------------------------------------

    /// Run an edit as one undo step (typing joins the step before). True
    /// when the formula or the selection changed.
    fn edit(&mut self, kind: Kind, f: impl FnOnce(&mut Editor) -> bool) -> bool {
        let snap = Snap { tree: self.tree.clone(), caret: self.caret.clone(), anchor: self.anchor.clone() };
        let join = kind == Kind::Typing && self.typing;
        let moved = f(self);
        if self.tree == snap.tree {
            return moved || self.caret != snap.caret || self.anchor != snap.anchor;
        }
        if !join {
            self.undo.push(snap);
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = kind == Kind::Typing;
        self.goal_x = None;
        true
    }

    /// Type text: each character as a key would (see [`Command::InsertText`]).
    pub fn type_text(&mut self, text: &str) -> bool {
        let mut changed = false;
        for c in text.chars() {
            // a template is a step of its own
            let kind = if "/÷^_([{\\".contains(c) { Kind::Other } else { Kind::Typing };
            changed |= self.edit(kind, |e| e.type_char(c));
        }
        changed
    }

    /// Run a command. True when something changed.
    pub fn run(&mut self, cmd: &Command) -> bool {
        if !matches!(cmd, Command::InsertText(_)) {
            self.finish_command();
        }
        match cmd {
            Command::InsertText(t) => self.type_text(t),
            Command::Undo => self.undo(),
            Command::Redo => self.redo(),
            Command::SelectAll => {
                let len = self.row(&[]).len();
                let before = (self.caret.clone(), self.anchor.clone());
                self.anchor = Pos::new(Vec::new(), 0);
                self.caret = Pos::new(Vec::new(), len);
                self.typing = false;
                (self.caret.clone(), self.anchor.clone()) != before
            }
            Command::InsertSymbol(name) => self.edit(Kind::Other, |e| e.insert_named(name) || e.insert_symbol_char(name)),
            Command::InsertTex(t) => self.paste(t),
            Command::SetMathml(m) => match mathml::parse(m) {
                Ok(tree) => self.edit(Kind::Other, |e| {
                    e.tree = normalize(tree);
                    let len = e.row(&[]).len();
                    e.set_caret(Pos::new(Vec::new(), len));
                    true
                }),
                Err(_) => false,
            },
            Command::Fraction => self.edit(Kind::Other, Editor::fraction),
            Command::SquareRoot => self.edit(Kind::Other, |e| e.wrap(Node::Sqrt(Box::new(Node::Row(Vec::new()))), 0)),
            Command::Root => self.edit(Kind::Other, Editor::root),
            Command::Superscript => self.edit(Kind::Other, |e| e.script(2)),
            Command::Subscript => self.edit(Kind::Other, |e| e.script(1)),
            Command::Parentheses => self.edit(Kind::Other, |e| e.fence("(", ")")),
            &Command::Matrix { rows, cols } => self.edit(Kind::Other, |e| e.matrix(rows, cols)),
            Command::AddRow => self.edit(Kind::Other, |e| e.table_change(TableChange::AddRow)),
            Command::AddColumn => self.edit(Kind::Other, |e| e.table_change(TableChange::AddColumn)),
            Command::RemoveRow => self.edit(Kind::Other, |e| e.table_change(TableChange::RemoveRow)),
            Command::RemoveColumn => self.edit(Kind::Other, |e| e.table_change(TableChange::RemoveColumn)),
            Command::DeleteBackward => self.edit(Kind::Other, Editor::delete_back),
            Command::DeleteForward => self.edit(Kind::Other, Editor::delete_forward),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.finish_command();
        let Some(s) = self.undo.pop() else { return false };
        let now = Snap { tree: std::mem::replace(&mut self.tree, s.tree), caret: std::mem::replace(&mut self.caret, s.caret), anchor: std::mem::replace(&mut self.anchor, s.anchor) };
        self.redo.push(now);
        self.typing = false;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.finish_command();
        let Some(s) = self.redo.pop() else { return false };
        let now = Snap { tree: std::mem::replace(&mut self.tree, s.tree), caret: std::mem::replace(&mut self.caret, s.caret), anchor: std::mem::replace(&mut self.anchor, s.anchor) };
        self.undo.push(now);
        self.typing = false;
        true
    }

    /// The selection for the clipboard: the linear form (TeX) and MathML.
    pub fn copy(&self) -> Option<(String, String)> {
        let sel = export(&self.selected()?);
        Some((tex::write(&sel), mathml::write(&sel, false)))
    }

    /// Delete the selection (after a copy: a cut). True when there was one.
    pub fn cut(&mut self) -> bool {
        self.edit(Kind::Other, |e| e.take_selection().is_some())
    }

    /// Put MathML or TeX in at the caret, in place of the selection. Text
    /// that is neither is typed.
    pub fn paste(&mut self, text: &str) -> bool {
        self.finish_command();
        match parse_items(text) {
            Some(items) => self.edit(Kind::Other, |e| {
                e.take_selection();
                e.insert_items(items);
                true
            }),
            None => self.edit(Kind::Other, |e| {
                let mut changed = false;
                for c in text.chars() {
                    changed |= e.type_char(c);
                }
                changed
            }),
        }
    }

    /// The formula as MathML (`display`: `display="block"`).
    pub fn mathml(&self, display: bool) -> String {
        mathml::write(&export(&self.tree), display)
    }

    /// The formula in its linear form (TeX).
    pub fn tex(&self) -> String {
        tex::write(&export(&self.tree))
    }

    /// The state for a toolbar.
    pub fn state(&self) -> EditState {
        let mut st = EditState { can_undo: self.can_undo(), can_redo: self.can_redo(), has_selection: self.selection().is_some(), depth: self.caret.path.len(), empty: self.row(&[]).is_empty(), ..EditState::default() };
        let mut list = self.row(&[]);
        let mut found = false;
        let mut owners = Vec::new();
        for s in &self.caret.path {
            let Some(owner) = list.get(s.item) else { break };
            owners.push((owner, s.slot));
            list = slot(owner, s.slot).map_or(&[], Vec::as_slice);
        }
        for &(owner, s) in owners.iter().rev() {
            if !found {
                st.structure = structure_of(owner);
                found = true;
            }
            if let Node::Table(t) = owner {
                let c = cols(t).max(1);
                (st.rows, st.cols, st.row, st.col) = (t.rows.len(), c, s / c, s % c);
                break;
            }
        }
        st
    }

    /// Where the caret is, in words for screen readers: "in the
    /// denominator of a fraction, after 2".
    pub fn describe(&self) -> String {
        let mut list = self.row(&[]);
        let mut place = String::from("in the formula");
        for s in &self.caret.path {
            let Some(owner) = list.get(s.item) else { break };
            place = format!("in the {}", slot_name(owner, s.slot));
            list = slot(owner, s.slot).map_or(&[], Vec::as_slice);
        }
        let at = self.caret.at.min(list.len());
        let tail = match (at, list.len()) {
            (_, 0) => "empty".to_string(),
            (0, _) => "at the start".to_string(),
            (a, _) => format!("after {}", speech::speak(&list[a - 1])),
        };
        format!("{place}, {tail}")
    }

    /// The tree to lay out and show: the formula, with the text being typed
    /// at the caret (an input method's text, a `\` command), and where that
    /// text is (for [`Geometry::build`]).
    pub fn display_tree(&self) -> (Cow<'_, Node>, Option<Pos>) {
        let overlay = match (&self.command, self.preedit.is_empty()) {
            (Some(c), _) => format!("\\{c}"),
            (None, false) => self.preedit.clone(),
            (None, true) => return (Cow::Borrowed(&self.tree), None),
        };
        let mut tree = self.tree.clone();
        let p = self.caret.clone();
        if let Some(row) = row_of_mut(&mut tree, &p.path) {
            let at = p.at.min(row.len());
            let style = Style { color: Some(0xFF80_8080), variant: Some(Variant::Normal), ..Style::default() };
            row.insert(at, Node::Style(style, Box::new(Node::Text(overlay))));
        }
        (Cow::Owned(tree), Some(p))
    }

    /// An input method's text before it commits (empty: none).
    pub fn set_preedit(&mut self, text: &str) {
        self.preedit = text.to_string();
    }

    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    /// The command being typed after `\`, if any.
    pub fn command_text(&self) -> Option<&str> {
        self.command.as_deref()
    }

    /// End a `\` command: its name becomes the symbol or template it names.
    pub fn finish_command(&mut self) {
        if let Some(name) = self.command.take()
            && !name.is_empty()
        {
            self.edit(Kind::Other, |e| {
                if !e.insert_named(&name) {
                    // an unknown name stays as letters
                    for c in name.chars() {
                        e.insert_items(vec![Node::Ident(c.to_string())]);
                    }
                }
                true
            });
        }
    }

    /// Drop a `\` command being typed (Escape).
    pub fn cancel_command(&mut self) -> bool {
        self.command.take().is_some()
    }

    // ---- the edits ----------------------------------------------------------------

    /// Take the selected items out; the caret goes where they were.
    fn take_selection(&mut self) -> Option<Vec<Node>> {
        let (path, s, e) = self.selection()?;
        let items: Vec<Node> = self.row_mut(&path).drain(s..e).collect();
        self.set_caret(Pos::new(path, s));
        Some(items)
    }

    /// Put items in at the caret; the caret goes after them.
    fn insert_items(&mut self, items: Vec<Node>) {
        let n = items.len();
        let Pos { path, at } = self.caret.clone();
        let row = self.row_mut(&path);
        let at = at.min(row.len());
        row.splice(at..at, items);
        self.set_caret(Pos::new(path, at + n));
    }

    /// Put a part in at the caret and the caret into its row `slot`, at
    /// the end of that row.
    fn insert_and_enter(&mut self, node: Node, slot_index: usize) {
        let Pos { path, at } = self.caret.clone();
        let row = self.row_mut(&path);
        let at = at.min(row.len());
        row.insert(at, node);
        let inner = with(&path, Step { item: at, slot: slot_index });
        let len = self.row(&inner).len();
        self.set_caret(Pos::new(inner, len));
    }

    /// A part around the selection (in its row `slot`), caret at its end.
    fn wrap(&mut self, mut node: Node, slot_index: usize) -> bool {
        if let Some(items) = self.take_selection()
            && let Some(row) = slot_mut(&mut node, slot_index)
        {
            *row = items;
        }
        self.insert_and_enter(node, slot_index);
        true
    }

    fn type_char(&mut self, c: char) -> bool {
        if let Some(cmd) = &mut self.command {
            if c.is_ascii_alphabetic() {
                cmd.push(c);
                return true;
            }
            let name = self.command.take().unwrap_or_default();
            if !name.is_empty() && !self.insert_named(&name) {
                for l in name.chars() {
                    self.insert_items(vec![Node::Ident(l.to_string())]);
                }
            }
            if c == ' ' {
                return true;
            }
        }
        match c {
            '\\' => {
                self.take_selection();
                self.command = Some(String::new());
                true
            }
            '/' | '÷' => self.fraction(),
            '^' => self.script(2),
            '_' => self.script(1),
            '(' => self.fence("(", ")"),
            '[' => self.fence("[", "]"),
            '{' => self.fence("{", "}"),
            ')' | ']' | '}' if self.close_fence(c) => true,
            ' ' if self.selection().is_none() => false,
            '\n' | '\r' | '\t' => false,
            _ => {
                self.take_selection();
                self.insert_char(c);
                true
            }
        }
    }

    /// One character as an item, with the joins of typing (`<=` to `≤`)
    /// and the names typed without a backslash (`sin`, `sqrt`, `pi`).
    fn insert_char(&mut self, c: char) {
        let Pos { path, at } = self.caret.clone();
        let prev = at.checked_sub(1).and_then(|i| self.row(&path).get(i)).and_then(|n| if let Node::Op(op) = n { Some(op.text.clone()) } else { None });
        let joined = match (prev.as_deref(), c) {
            (Some("<"), '=') => Some("≤"),
            (Some(">"), '=') => Some("≥"),
            (Some("!"), '=') => Some("≠"),
            (Some("−"), '>') => Some("→"),
            (Some("<"), '−' | '-') => Some("←"),
            (Some("+"), '−' | '-') => Some("±"),
            _ => None,
        };
        if let Some(j) = joined {
            self.row_mut(&path)[at - 1] = Node::op(j);
            return;
        }
        let node = match c {
            '0'..='9' | '.' => Node::Number(c.to_string()),
            '-' => Node::op("−"),
            '*' => Node::op("⋅"),
            '\'' => Node::op("′"),
            c if c.is_alphabetic() => Node::Ident(c.to_string()),
            c => {
                let s = c.to_string();
                match symbols::name_of(&s).and_then(symbols::by_name) {
                    Some((t, symbols::Kind::Ident | symbols::Kind::Upright)) => Node::Ident(t.to_string()),
                    _ => Node::Op(Op::new(s)),
                }
            }
        };
        let letter = matches!(&node, Node::Ident(t) if t.chars().all(|c| c.is_ascii_alphabetic()));
        self.insert_items(vec![node]);
        if letter {
            self.auto_name();
        }
    }

    /// A name typed letter by letter becomes what it names: `sin` the
    /// function, `sqrt` a root, `pi` the letter π.
    fn auto_name(&mut self) {
        let Pos { path, at } = self.caret.clone();
        let row = self.row(&path);
        let mut word = String::new();
        let mut i = at;
        while i > 0 && word.len() < 6 {
            match &row[i - 1] {
                Node::Ident(t) if t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()) => word.insert_str(0, t),
                _ => break,
            }
            i -= 1;
        }
        let Some(name) = AUTO.iter().find(|n| word.ends_with(*n)) else { return };
        let start = at - name.len();
        self.row_mut(&path).drain(start..at);
        self.set_caret(Pos::new(path, start));
        self.insert_named(name);
    }

    /// A symbol or template by name (`alpha`, `sum`, `frac`). False when
    /// the name is unknown.
    fn insert_named(&mut self, name: &str) -> bool {
        match name {
            "frac" | "dfrac" | "tfrac" => return self.fraction(),
            "sqrt" => return self.wrap(Node::Sqrt(Box::new(Node::Row(Vec::new()))), 0),
            "root" | "nthroot" => return self.root(),
            "matrix" | "pmatrix" => return self.matrix(2, 2),
            "left" | "paren" => return self.fence("(", ")"),
            _ => {}
        }
        let Some((text, kind)) = symbols::by_name(name) else { return false };
        self.take_selection();
        match kind {
            symbols::Kind::Ident => self.insert_items(vec![Node::ident(text)]),
            symbols::Kind::Upright => self.insert_items(vec![Node::Style(Style { variant: Some(Variant::Normal), ..Style::default() }, Box::new(Node::ident(text)))]),
            symbols::Kind::Function => {
                let limits = opdict::LIMIT_NAMES.contains(&text);
                let zero = Some(Len::default());
                self.insert_items(vec![Node::Op(Op { form: Some(Form::Prefix), lspace: zero, rspace: Some(Len::em(THIN)), movablelimits: Some(limits), ..Op::new(text) })]);
            }
            symbols::Kind::Op => {
                let info = opdict::lookup(text, Form::Prefix);
                if info.largeop {
                    // a big operator with places for its limits
                    let empty = || Some(Box::new(Node::Row(Vec::new())));
                    let op = Box::new(Node::op(text));
                    if info.movablelimits {
                        self.insert_and_enter(Node::UnderOver { base: op, under: empty(), over: empty(), accent: Some(false) }, 1);
                    } else {
                        self.insert_and_enter(Node::Scripts { base: op, sub: empty(), sup: empty() }, 1);
                    }
                } else {
                    self.insert_items(vec![Node::op(text)]);
                }
            }
        }
        true
    }

    /// [`Command::InsertSymbol`] with the symbol itself.
    fn insert_symbol_char(&mut self, s: &str) -> bool {
        let mut chars = s.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return false };
        self.take_selection();
        self.insert_char(c);
        true
    }

    /// `/`: the selection, or the operand before the caret (the items back
    /// to an operator), becomes the numerator; the caret goes to the
    /// denominator (or to the numerator when there was nothing).
    fn fraction(&mut self) -> bool {
        let num = match self.take_selection() {
            Some(items) => items,
            None => {
                let Pos { path, at } = self.caret.clone();
                let row = self.row(&path);
                let mut start = at;
                while start > 0 && !matches!(row[start - 1], Node::Op(_)) {
                    start -= 1;
                }
                let items: Vec<Node> = self.row_mut(&path).drain(start..at).collect();
                self.set_caret(Pos::new(path, start));
                items
            }
        };
        let filled = !num.is_empty();
        let frac = Node::Frac { num: Box::new(Node::Row(num)), den: Box::new(Node::Row(Vec::new())), thickness: None };
        self.insert_and_enter(frac, if filled { 1 } else { 0 });
        true
    }

    /// A root with an index: the caret goes to the index.
    fn root(&mut self) -> bool {
        let base = self.take_selection().unwrap_or_default();
        let node = Node::Root { base: Box::new(Node::Row(base)), index: Box::new(Node::Row(Vec::new())) };
        self.insert_and_enter(node, 1);
        true
    }

    /// `^` (slot 2) and `_` (slot 1): a script on the item before the
    /// caret; into the script when the item has it already.
    fn script(&mut self, which: usize) -> bool {
        let empty = || Some(Box::new(Node::Row(Vec::new())));
        if let Some(items) = self.take_selection() {
            let base = Box::new(Node::Row(items));
            let node = if which == 2 { Node::Scripts { base, sub: None, sup: empty() } } else { Node::Scripts { base, sub: empty(), sup: None } };
            self.insert_and_enter(node, which);
            return true;
        }
        let Pos { path, at } = self.caret.clone();
        if at > 0 {
            let inner = with(&path, Step { item: at - 1, slot: which });
            let prev = &mut self.row_mut(&path)[at - 1];
            let grows = match prev {
                Node::Scripts { sub, sup, .. } => Some(if which == 2 { sup } else { sub }),
                Node::UnderOver { base, under, over, .. } if base.core_op().is_some_and(|op| opdict::lookup(&op.text, Form::Prefix).largeop) => Some(if which == 2 { over } else { under }),
                _ => None,
            };
            if let Some(script) = grows {
                if script.is_none() {
                    *script = empty();
                }
                let len = self.row(&inner).len();
                self.set_caret(Pos::new(inner, len));
                return true;
            }
            let prev = self.row_mut(&path).remove(at - 1);
            self.set_caret(Pos::new(path, at - 1));
            let base = match prev {
                Node::Op(op) => Box::new(Node::Op(op)),
                n => Box::new(Node::Row(vec![n])),
            };
            let node = if which == 2 { Node::Scripts { base, sub: None, sup: empty() } } else { Node::Scripts { base, sub: empty(), sup: None } };
            self.insert_and_enter(node, which);
            return true;
        }
        let base = Box::new(Node::Row(Vec::new()));
        let node = if which == 2 { Node::Scripts { base, sub: None, sup: empty() } } else { Node::Scripts { base, sub: empty(), sup: None } };
        self.insert_and_enter(node, which);
        true
    }

    /// Fences that grow with their content, around the selection.
    fn fence(&mut self, open: &str, close: &str) -> bool {
        self.wrap(Node::Row(vec![Node::op(open), Node::Row(Vec::new()), Node::op(close)]), 1)
    }

    /// A closing fence typed at the end of fences that close with it: the
    /// caret steps out of them.
    fn close_fence(&mut self, c: char) -> bool {
        let Some((&last, parent)) = self.caret.path.split_last() else { return false };
        if self.caret.at != self.row(&self.caret.path).len() {
            return false;
        }
        let owner = &self.row(parent)[last.item];
        let closes = matches!(owner, Node::Row(l) if is_fence(l) && matches!(&l[2], Node::Op(op) if op.text.starts_with(c)));
        if closes {
            self.set_caret(Pos::new(parent.to_vec(), last.item + 1));
        }
        closes
    }

    fn matrix(&mut self, rows: usize, cols: usize) -> bool {
        let (rows, cols) = (rows.clamp(1, 50), cols.clamp(1, 50));
        self.take_selection();
        let table = Table { rows: vec![vec![Node::Row(Vec::new()); cols]; rows], col_gap: vec![Len::em(1.0)], ..Table::default() };
        let node = Node::Row(vec![Node::op("("), Node::Row(vec![Node::Table(table)]), Node::op(")")]);
        self.insert_and_enter(node, 1);
        // into the first cell
        let mut path = self.caret.path.clone();
        path.push(Step { item: 0, slot: 0 });
        self.set_caret(Pos::new(path, 0));
        true
    }

    fn table_change(&mut self, change: TableChange) -> bool {
        // the nearest matrix around the caret
        let Some(k) = (0..self.caret.path.len()).rev().find(|&k| matches!(self.row(&self.caret.path[..k]).get(self.caret.path[k].item), Some(Node::Table(_)))) else { return false };
        let step = self.caret.path[k];
        let parent = self.caret.path[..k].to_vec();
        let Node::Table(t) = &mut self.row_mut(&parent)[step.item] else { return false };
        let c = cols(t).max(1);
        let (r, col) = (step.slot / c, step.slot % c);
        let empty = Node::Row(Vec::new());
        let target = match change {
            TableChange::AddRow => {
                t.rows.insert(r + 1, vec![empty; c]);
                (r + 1) * c + col
            }
            TableChange::AddColumn => {
                for row in &mut t.rows {
                    row.insert(col + 1, empty.clone());
                }
                r * (c + 1) + col + 1
            }
            TableChange::RemoveRow if t.rows.len() > 1 => {
                t.rows.remove(r);
                r.min(t.rows.len() - 1) * c + col
            }
            TableChange::RemoveColumn if c > 1 => {
                for row in &mut t.rows {
                    row.remove(col);
                }
                r * (c - 1) + col.min(c - 2)
            }
            _ => return false,
        };
        self.set_caret(Pos::new(with(&parent, Step { item: step.item, slot: target }), 0));
        true
    }

    /// Backspace. With a selection: delete it. After a part: into it from
    /// the right (an empty template goes at once). At the start of a row:
    /// an empty script or denominator goes, the caret goes back to the row
    /// before, or a part is taken apart (its rows stay as items).
    fn delete_back(&mut self) -> bool {
        if self.take_selection().is_some() {
            return true;
        }
        let Pos { path, at } = self.caret.clone();
        if at > 0 {
            let item = &self.row(&path)[at - 1];
            if let Some(&last) = slots(item).last() {
                if all_empty(item) {
                    self.row_mut(&path).remove(at - 1);
                    self.set_caret(Pos::new(path, at - 1));
                } else {
                    let inner = with(&path, Step { item: at - 1, slot: last });
                    let len = self.row(&inner).len();
                    self.set_caret(Pos::new(inner, len));
                }
                return true;
            }
            self.row_mut(&path).remove(at - 1);
            self.set_caret(Pos::new(path, at - 1));
            return true;
        }
        let Some((&step, parent)) = path.split_last() else { return false };
        let parent = parent.to_vec();
        let owner = self.row(&parent)[step.item].clone();
        if all_empty(&owner) {
            self.row_mut(&parent).remove(step.item);
            self.set_caret(Pos::new(parent, step.item));
            return true;
        }
        let here_empty = slot(&owner, step.slot).is_some_and(Vec::is_empty);
        match (&owner, step.slot) {
            // an empty script or limit goes: x^{} is x again
            (Node::Scripts { .. } | Node::UnderOver { .. }, 1 | 2) if here_empty => {
                let mut node = owner.clone();
                match &mut node {
                    Node::Scripts { sub, sup, .. } | Node::UnderOver { under: sub, over: sup, .. } => *(if step.slot == 2 { sup } else { sub }) = None,
                    _ => {}
                }
                let left = matches!(&node, Node::Scripts { sub: None, sup: None, .. } | Node::UnderOver { under: None, over: None, .. });
                if left {
                    // no script is left: the base goes back into the row
                    let base: Vec<Node> = match node {
                        Node::Scripts { base, .. } | Node::UnderOver { base, .. } => match *base {
                            Node::Row(l) => l,
                            n => vec![n],
                        },
                        _ => Vec::new(),
                    };
                    let n = base.len();
                    self.row_mut(&parent).splice(step.item..step.item + 1, base);
                    self.set_caret(Pos::new(parent, step.item + n));
                } else {
                    self.row_mut(&parent)[step.item] = node;
                    let base = with(&parent, Step { item: step.item, slot: 0 });
                    let p = match self.row_of_len(&base) {
                        Some(len) => Pos::new(base, len),
                        None => Pos::new(parent, step.item),
                    };
                    self.set_caret(p);
                }
                return true;
            }
            // an empty denominator: the fraction is its numerator again
            (Node::Frac { .. }, 1) if here_empty => return self.unwrap_part(&parent, step, 1),
            // a root at the start of its base: a square root first
            (Node::Root { base, index }, 0) => {
                if matches!(&**index, Node::Row(l) if l.is_empty()) {
                    let node = Node::Sqrt(base.clone());
                    self.row_mut(&parent)[step.item] = node;
                    self.set_caret(Pos::new(with(&parent, Step { item: step.item, slot: 0 }), 0));
                    return true;
                }
            }
            _ => {}
        }
        let order = slots(&owner);
        let i = order.iter().position(|&s| s == step.slot).unwrap_or(0);
        if i > 0 {
            let prev = with(&parent, Step { item: step.item, slot: order[i - 1] });
            let len = self.row(&prev).len();
            self.set_caret(Pos::new(prev, len));
            return true;
        }
        match owner {
            // the base of scripts, a matrix, the index of a root: out to the left
            Node::Scripts { .. } | Node::UnderOver { .. } | Node::Table(_) | Node::Root { .. } => {
                self.set_caret(Pos::new(parent, step.item));
                true
            }
            _ => self.unwrap_part(&parent, step, step.slot),
        }
    }

    /// Take a part apart: its rows become items of the row it is in. The
    /// caret goes to where the row `at_slot` starts.
    fn unwrap_part(&mut self, parent: &[Step], step: Step, at_slot: usize) -> bool {
        let owner = self.row(parent)[step.item].clone();
        let mut items = Vec::new();
        let mut caret = step.item;
        for s in slots(&owner) {
            if s == at_slot {
                caret = step.item + items.len();
            }
            items.extend(slot(&owner, s).cloned().unwrap_or_default());
        }
        self.row_mut(parent).splice(step.item..step.item + 1, items);
        self.set_caret(Pos::new(parent.to_vec(), caret));
        true
    }

    fn row_of_len(&self, path: &[Step]) -> Option<usize> {
        row_of(&self.tree, path).map(Vec::len)
    }

    /// Delete. With a selection: delete it. Before a part: into it (an
    /// empty template goes at once). At the end of a row: to the next row
    /// of the part, or out of it.
    fn delete_forward(&mut self) -> bool {
        if self.take_selection().is_some() {
            return true;
        }
        let Pos { path, at } = self.caret.clone();
        let len = self.row(&path).len();
        if at < len {
            let item = &self.row(&path)[at];
            if let Some(&first) = slots(item).first() {
                if all_empty(item) {
                    self.row_mut(&path).remove(at);
                } else {
                    self.set_caret(Pos::new(with(&path, Step { item: at, slot: first }), 0));
                }
                return true;
            }
            self.row_mut(&path).remove(at);
            return true;
        }
        let Some((&step, parent)) = path.split_last() else { return false };
        let parent = parent.to_vec();
        let owner = &self.row(&parent)[step.item];
        if all_empty(owner) {
            self.row_mut(&parent).remove(step.item);
            self.set_caret(Pos::new(parent, step.item));
            return true;
        }
        let p = self.right_of(&self.caret);
        self.set_caret(p);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableChange {
    AddRow,
    AddColumn,
    RemoveRow,
    RemoveColumn,
}

fn with(path: &[Step], step: Step) -> Vec<Step> {
    let mut p = path.to_vec();
    p.push(step);
    p
}

fn row_of<'a>(tree: &'a Node, path: &[Step]) -> Option<&'a Vec<Node>> {
    let Node::Row(list) = tree else { return None };
    let mut list = list;
    for s in path {
        list = slot(list.get(s.item)?, s.slot)?;
    }
    Some(list)
}

fn row_of_mut<'a>(tree: &'a mut Node, path: &[Step]) -> Option<&'a mut Vec<Node>> {
    let Node::Row(list) = tree else { return None };
    let mut list = list;
    for s in path {
        list = slot_mut(list.get_mut(s.item)?, s.slot)?;
    }
    Some(list)
}

fn structure_of(node: &Node) -> Structure {
    match node {
        Node::Frac { .. } => Structure::Fraction,
        Node::Sqrt(_) | Node::Root { .. } => Structure::Root,
        Node::Scripts { .. } => Structure::Script,
        Node::UnderOver { .. } => Structure::Limits,
        Node::Table(_) => Structure::Matrix,
        Node::Row(_) => Structure::Fence,
        _ => Structure::Group,
    }
}

/// The name of a row of a part, for screen readers.
fn slot_name(node: &Node, s: usize) -> String {
    match (node, s) {
        (Node::Frac { .. }, 0) => "numerator".into(),
        (Node::Frac { .. }, _) => "denominator".into(),
        (Node::Sqrt(_), _) => "square root".into(),
        (Node::Root { .. }, 0) => "root".into(),
        (Node::Root { .. }, _) => "index of the root".into(),
        (Node::Scripts { .. }, 0) => "base".into(),
        (Node::Scripts { .. }, 1) => "subscript".into(),
        (Node::Scripts { .. }, _) => "superscript".into(),
        (Node::UnderOver { .. }, 0) => "base".into(),
        (Node::UnderOver { .. }, 1) => "lower limit".into(),
        (Node::UnderOver { .. }, _) => "upper limit".into(),
        (Node::Table(t), s) => {
            let c = cols(t).max(1);
            format!("matrix, row {} column {}", s / c + 1, s % c + 1)
        }
        (Node::Row(_), _) => "parentheses".into(),
        _ => "group".into(),
    }
}

// ---- where the rows are -------------------------------------------------------

/// Where the rows of a laid-out formula are, for the caret, the selection
/// and the pointer. Units of the layout: x from the left of the formula,
/// y down from its baseline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    rows: HashMap<Vec<Step>, RowGeo>,
}

/// One row: its top and bottom, and the x of each caret place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowGeo {
    pub top: f32,
    pub bottom: f32,
    /// `xs[i]`: the caret before item `i` (the last one: after all).
    pub xs: Vec<f32>,
}

fn key(n: &Node) -> usize {
    n as *const Node as usize
}

impl Geometry {
    /// The rows of `tree` as `layout` (made by [`crate::layout_edit`] from
    /// this very tree) placed them. `overlay`: where the tree has text that
    /// is not in the formula ([`Editor::display_tree`]).
    pub fn build(tree: &Node, layout: &Layout, overlay: Option<&Pos>) -> Geometry {
        let marks: HashMap<usize, Mark> = layout.marks.iter().map(|m| (m.key, *m)).collect();
        let mut g = Geometry::default();
        if let Node::Row(list) = tree {
            g.row(tree, list, Vec::new(), &marks, overlay);
        }
        g
    }

    fn row(&mut self, node: &Node, list: &[Node], path: Vec<Step>, marks: &HashMap<usize, Mark>, overlay: Option<&Pos>) {
        let Some(m) = marks.get(&key(node)) else { return };
        let skip = overlay.filter(|o| o.path == path).map(|o| o.at.min(list.len().saturating_sub(1)));
        let mut boxes = Vec::with_capacity(list.len());
        let mut over = None;
        for (i, item) in list.iter().enumerate() {
            let b = marks.get(&key(item)).map(|k| (k.x, k.x + k.w));
            if Some(i) == skip {
                over = b;
                continue;
            }
            boxes.push(b);
            let real = if skip.is_some_and(|k| i > k) { i - 1 } else { i };
            for s in slots(item) {
                if let Some(n @ Node::Row(l)) = slot_node(item, s) {
                    self.row(n, l, with(&path, Step { item: real, slot: s }), marks, overlay);
                }
            }
        }
        let (l, r) = (m.x, m.x + m.w);
        let n = boxes.len();
        let mut xs = Vec::with_capacity(n + 1);
        if list.is_empty() {
            // the caret in the empty box
            xs.push(l + m.w * 0.3);
        } else {
            for i in 0..=n {
                let x = if i == 0 {
                    l
                } else if i == n {
                    r
                } else {
                    match (boxes[i - 1], boxes[i]) {
                        (Some(a), Some(b)) => (a.1 + b.0) / 2.0,
                        (Some(a), None) => a.1,
                        (None, Some(b)) => b.0,
                        (None, None) => l + (r - l) * i as f32 / n as f32,
                    }
                };
                xs.push(x);
            }
        }
        if let (Some(k), Some(o)) = (skip, over) {
            xs[k.min(n)] = o.1;
        }
        self.rows.insert(path, RowGeo { top: m.y - m.h, bottom: m.y + m.d, xs });
    }

    /// The row at `path`.
    pub fn row_geo(&self, path: &[Step]) -> Option<&RowGeo> {
        self.rows.get(path)
    }

    /// The caret at `p`: x, top, bottom.
    pub fn caret(&self, p: &Pos) -> Option<(f32, f32, f32)> {
        let g = self.rows.get(&p.path)?;
        let x = *g.xs.get(p.at.min(g.xs.len().saturating_sub(1)))?;
        Some((x, g.top, g.bottom))
    }

    /// The box of the items `s..e` of a row: x0, x1, top, bottom.
    pub fn range(&self, path: &[Step], s: usize, e: usize) -> Option<(f32, f32, f32, f32)> {
        let g = self.rows.get(path)?;
        let last = g.xs.len().checked_sub(1)?;
        Some((g.xs[s.min(last)], g.xs[e.min(last)], g.top, g.bottom))
    }

    /// The caret place nearest to a point: in a row the point is over (the
    /// smallest one), else the nearest row.
    pub fn nearest(&self, x: f32, y: f32) -> Option<Pos> {
        let mut best: Option<(f32, f32, Pos)> = None;
        for (path, g) in &self.rows {
            let dy = if y < g.top {
                g.top - y
            } else if y > g.bottom {
                y - g.bottom
            } else {
                0.0
            };
            let height = g.bottom - g.top;
            for (i, cx) in g.xs.iter().enumerate() {
                let score = (x - cx).abs() + 3.0 * dy;
                let better = match &best {
                    None => true,
                    Some((s, h, p)) => score < *s - 0.01 || ((score - *s).abs() <= 0.01 && (height < *h - 0.01 || ((height - *h).abs() <= 0.01 && (path.len(), i) < (p.path.len(), p.at)))),
                };
                if better {
                    best = Some((score, height, Pos::new(path.clone(), i)));
                }
            }
        }
        best.map(|b| b.2)
    }

    /// The caret place of a row nearest to `x`.
    pub fn nearest_in_row(&self, path: &[Step], x: f32) -> Option<usize> {
        let g = self.rows.get(path)?;
        g.xs.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(i, _)| i)
    }

    /// Every row's path (for tests).
    pub fn paths(&self) -> impl Iterator<Item = &Vec<Step>> {
        self.rows.keys()
    }
}
