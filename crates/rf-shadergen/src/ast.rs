//! The parsed shader: declarations, statements and expressions, with the
//! comments of the source.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    Bool,
    Int,
    Uint,
    Float,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Void,
    Scalar(Scalar),
    /// A vector of 2 to 4 parts.
    Vec(Scalar, u8),
    Struct(String),
    /// `mat4`: a 4 x 4 matrix of floats (columns, as in GLSL). Only for
    /// `mat4 * vec4`, and only in WGSL (see lib.rs).
    Mat4,
    /// `sampler2D`: a texture (and in Vulkan its sampler).
    Texture,
    /// The runtime-sized array of a storage buffer.
    Array(Box<Type>),
    /// Not known yet (before the type pass).
    Unknown,
}

impl Type {
    pub fn scalar(&self) -> Option<Scalar> {
        match self {
            Type::Scalar(s) | Type::Vec(s, _) => Some(*s),
            _ => None,
        }
    }

    /// The number of parts: 1 for a scalar.
    pub fn width(&self) -> u8 {
        match self {
            Type::Vec(_, n) => *n,
            _ => 1,
        }
    }

    pub fn is_vec(&self) -> bool {
        matches!(self, Type::Vec(..))
    }

    /// A scalar or vector of `scalar` with `width` parts.
    pub fn of(scalar: Scalar, width: u8) -> Type {
        if width == 1 { Type::Scalar(scalar) } else { Type::Vec(scalar, width) }
    }

    /// The type named by a GLSL type name.
    pub fn from_glsl(name: &str) -> Option<Type> {
        let scalar = |s: &str| match s {
            "" => Some(Scalar::Float),
            "i" => Some(Scalar::Int),
            "u" => Some(Scalar::Uint),
            "b" => Some(Scalar::Bool),
            _ => None,
        };
        Some(match name {
            "void" => Type::Void,
            "bool" => Type::Scalar(Scalar::Bool),
            "int" => Type::Scalar(Scalar::Int),
            "uint" => Type::Scalar(Scalar::Uint),
            "float" => Type::Scalar(Scalar::Float),
            "sampler2D" => Type::Texture,
            "mat4" => Type::Mat4,
            _ => {
                let at = name.find("vec")?;
                let n: u8 = name[at + 3..].parse().ok()?;
                if !(2..=4).contains(&n) {
                    return None;
                }
                Type::Vec(scalar(&name[..at])?, n)
            }
        })
    }
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Type,
    /// The source has parentheses around it: they are kept.
    pub paren: bool,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    /// A number as written.
    Lit(String),
    Var(String),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// A call of a function, a built-in function or a type (a constructor).
    Call(String, Vec<Expr>),
    /// A struct field or a swizzle.
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
}

impl Expr {
    pub fn new(kind: ExprKind) -> Expr {
        Expr { kind, ty: Type::Unknown, paren: false }
    }

    /// The name of the variable at the root of an lvalue (`a` of `a.b[i]`).
    pub fn root(&self) -> Option<&str> {
        match &self.kind {
            ExprKind::Var(name) => Some(name),
            ExprKind::Member(e, _) | ExprKind::Index(e, _) => e.root(),
            _ => None,
        }
    }

    /// Calls `f` for this expression and every expression in it.
    pub fn walk(&self, f: &mut dyn FnMut(&Expr)) {
        f(self);
        match &self.kind {
            ExprKind::Lit(_) | ExprKind::Var(_) => {}
            ExprKind::Unary(_, a) | ExprKind::Member(a, _) => a.walk(f),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                a.walk(f);
                b.walk(f);
            }
            ExprKind::Ternary(a, b, c) => {
                a.walk(f);
                b.walk(f);
                c.walk(f);
            }
            ExprKind::Call(_, args) => args.iter().for_each(|a| a.walk(f)),
        }
    }
}

/// In [`Notes::lead`]: an empty line.
pub const BLANK: &str = "\0";

/// Comments around a declaration or a statement.
#[derive(Clone, Debug, Default)]
pub struct Notes {
    /// The lines before it: comments (the text after `//`) and empty lines
    /// ([`BLANK`]).
    pub lead: Vec<String>,
    /// The comment at the end of its (last) line.
    pub trail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub notes: Notes,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Decl { ty: Type, name: String, init: Option<Expr> },
    /// `=` or a compound assignment (`+=`).
    Assign { lhs: Expr, op: &'static str, rhs: Expr },
    /// `i++` or `i--`.
    Step { lhs: Expr, op: &'static str },
    /// A call whose value is not used.
    Expr(Expr),
    /// `els` is an `If` (else if) or a `Block`.
    If { cond: Expr, then: Block, els: Option<Box<Stmt>> },
    For { init: Box<Stmt>, cond: Expr, step: Box<Stmt>, body: Block },
    Return(Option<Expr>),
    Break,
    Continue,
    Discard,
    Block(Block),
    /// `#ifdef NAME` (or `#ifndef` with `negate`) around statements.
    Cond { name: String, negate: bool, body: Vec<Stmt> },
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    /// The comment after the `{`.
    pub open: Option<String>,
    pub stmts: Vec<Stmt>,
    /// Comment lines before the `}`.
    pub close: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub ty: Type,
    pub name: String,
    pub trail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub ty: Type,
    pub name: String,
    /// `out` (or `inout`): the function writes it.
    pub out: bool,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: ItemKind,
    pub notes: Notes,
}

#[derive(Clone, Debug)]
pub enum ItemKind {
    Const { ty: Type, name: String, value: Expr },
    Struct { name: String, fields: Vec<Field> },
    /// A global variable of the shader invocation (`vec4 inverse;`).
    Private { ty: Type, name: String },
    /// `layout(push_constant) uniform Block { ... } name;`
    Push { block: String, name: String, fields: Vec<Field> },
    /// `layout(set, binding) uniform Block { ... } name;`: a uniform buffer.
    Uniform { set: u32, binding: u32, block: String, name: String, fields: Vec<Field> },
    /// `layout(std430, set, binding) readonly buffer Block { Elem name[]; };`
    Storage { set: u32, binding: u32, block: String, elem: String, name: String },
    /// `layout(set, binding) uniform sampler2D name;`
    Texture { set: u32, binding: u32, name: String },
    /// `layout(location) [flat] in T name;`
    Input { location: u32, flat: bool, ty: Type, name: String },
    /// `layout(location [, index]) [flat] out T name;`
    Output { location: u32, index: u32, flat: bool, ty: Type, name: String },
    Function { ret: Type, name: String, params: Vec<Param>, body: Block },
    /// `#ifdef NAME` (or `#ifndef`) around declarations.
    Cond { name: String, negate: bool, items: Vec<Item> },
    /// `#define NAME`
    Define(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Fragment,
}

/// One parsed source file.
#[derive(Clone, Debug)]
pub struct Module {
    pub stage: Stage,
    /// The file name, as `shaders/ui.frag`.
    pub path: String,
    /// The comment at the head of the file.
    pub head: Vec<String>,
    pub items: Vec<Item>,
}

/// A condition of the preprocessor: `#ifdef name` or `#ifndef name`.
pub type Condition = (String, bool);

impl Module {
    /// Every declaration, with the conditions it is inside (outermost first).
    pub fn flat_items(&self) -> Vec<(&Item, Vec<Condition>)> {
        fn go<'a>(items: &'a [Item], conds: &mut Vec<Condition>, out: &mut Vec<(&'a Item, Vec<Condition>)>) {
            for item in items {
                if let ItemKind::Cond { name, negate, items } = &item.kind {
                    conds.push((name.clone(), *negate));
                    go(items, conds, out);
                    conds.pop();
                } else {
                    out.push((item, conds.clone()));
                }
            }
        }
        let mut out = Vec::new();
        go(&self.items, &mut Vec::new(), &mut out);
        out
    }

    pub fn functions(&self) -> Vec<(&str, &Type, &[Param], &Block)> {
        self.flat_items()
            .into_iter()
            .filter_map(|(item, _)| match &item.kind {
                ItemKind::Function { ret, name, params, body } => Some((name.as_str(), ret, params.as_slice(), body)),
                _ => None,
            })
            .collect()
    }

    pub fn struct_fields(&self, name: &str) -> Option<&[Field]> {
        self.flat_items().into_iter().find_map(|(item, _)| match &item.kind {
            ItemKind::Struct { name: n, fields } if n == name => Some(fields.as_slice()),
            ItemKind::Push { block, fields, .. } | ItemKind::Uniform { block, fields, .. } if block == name => Some(fields.as_slice()),
            _ => None,
        })
    }
}

/// Calls `f` for every statement in `stmts`, nested ones too.
pub fn walk_stmts(stmts: &[Stmt], f: &mut dyn FnMut(&Stmt)) {
    for stmt in stmts {
        f(stmt);
        match &stmt.kind {
            StmtKind::If { then, els, .. } => {
                walk_stmts(&then.stmts, f);
                if let Some(e) = els {
                    walk_stmts(std::slice::from_ref(e), f);
                }
            }
            StmtKind::For { init, step, body, .. } => {
                walk_stmts(std::slice::from_ref(init), f);
                walk_stmts(std::slice::from_ref(step), f);
                walk_stmts(&body.stmts, f);
            }
            StmtKind::Block(b) => walk_stmts(&b.stmts, f),
            StmtKind::Cond { body, .. } => walk_stmts(body, f),
            _ => {}
        }
    }
}

/// The expressions directly in a statement (not those of nested statements).
pub fn stmt_exprs(stmt: &Stmt) -> Vec<&Expr> {
    match &stmt.kind {
        StmtKind::Decl { init, .. } => init.iter().collect(),
        StmtKind::Assign { lhs, rhs, .. } => vec![lhs, rhs],
        StmtKind::Step { lhs, .. } => vec![lhs],
        StmtKind::Expr(e) => vec![e],
        StmtKind::If { cond, .. } => vec![cond],
        StmtKind::For { cond, .. } => vec![cond],
        StmtKind::Return(e) => e.iter().collect(),
        _ => Vec::new(),
    }
}
