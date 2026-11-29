//! The type pass: gives every expression its type, checks the rules of the
//! subset and finds what each function reads and writes.

use crate::ast::*;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalKind {
    Const,
    /// A variable of the invocation (`vec4 inverse;`).
    Private,
    Texture,
    /// The array of a storage buffer.
    Storage,
    /// The instance of the push constant block.
    Push,
    /// The instance of a uniform block.
    Uniform,
    Input,
    Output,
    /// `gl_FragCoord`, `gl_FrontFacing`, `gl_Position`, `gl_VertexIndex`.
    Builtin,
}

#[derive(Clone, Debug)]
pub struct Global {
    pub ty: Type,
    pub kind: GlobalKind,
    /// The `#ifdef`s it is declared in.
    pub conds: Vec<Condition>,
}

/// What a function does with the rest of the shader.
#[derive(Clone, Debug, Default)]
pub struct FnInfo {
    /// Globals it names (not constants).
    pub uses: BTreeSet<String>,
    /// Functions of the shader it calls.
    pub calls: BTreeSet<String>,
    /// Locals and parameters it assigns after their declaration.
    pub assigned: BTreeSet<String>,
}

/// A module after the type pass.
pub struct Checked {
    pub module: Module,
    pub globals: HashMap<String, Global>,
    pub fns: HashMap<String, FnInfo>,
}

impl Checked {
    pub fn global(&self, name: &str) -> Option<&Global> {
        self.globals.get(name)
    }
}

/// The type of a number as written.
pub fn literal_type(text: &str) -> Scalar {
    let lower = text.to_ascii_lowercase();
    if text == "true" || text == "false" {
        Scalar::Bool
    } else if lower.starts_with("0x") {
        if lower.ends_with('u') { Scalar::Uint } else { Scalar::Int }
    } else if lower.ends_with('u') {
        Scalar::Uint
    } else if lower.contains(['.', 'e', 'f']) {
        Scalar::Float
    } else {
        Scalar::Int
    }
}

/// True for a whole number written without `u`: it fits an `int` or a `uint`.
pub fn is_int_literal(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Lit(t) if literal_type(t) == Scalar::Int)
}

/// The built-in functions the subset knows, and the type of their result.
pub fn builtin_type(name: &str, args: &[Type]) -> Option<Type> {
    let widest = || args.iter().max_by_key(|t| t.width()).cloned();
    let float = Type::Scalar(Scalar::Float);
    Some(match name {
        "pow" | "clamp" | "min" | "max" | "abs" | "sign" | "exp" | "exp2" | "log" | "log2" | "sqrt" | "floor" | "ceil" | "fract" | "normalize" | "sin" | "cos" | "dFdx" | "dFdy" => widest()?,
        "mix" => args.first()?.clone(),
        "step" => args.get(1)?.clone(),
        "length" | "dot" | "distance" => float,
        "cross" => Type::Vec(Scalar::Float, 3),
        "all" | "any" => Type::Scalar(Scalar::Bool),
        "greaterThanEqual" | "greaterThan" | "lessThan" | "lessThanEqual" | "equal" | "notEqual" => Type::Vec(Scalar::Bool, args.first()?.width()),
        "texelFetch" | "texture" | "textureLod" | "textureGrad" => Type::Vec(Scalar::Float, 4),
        _ => return None,
    })
}

pub fn check(module: Module) -> Result<Checked, String> {
    let path = module.path.clone();
    let mut c = Checker { globals: HashMap::new(), signatures: HashMap::new(), structs: HashMap::new(), scopes: Vec::new(), info: FnInfo::default(), fn_name: String::new() };
    let builtins: &[(&str, Type, Stage)] = &[
        ("gl_FragCoord", Type::Vec(Scalar::Float, 4), Stage::Fragment),
        ("gl_FrontFacing", Type::Scalar(Scalar::Bool), Stage::Fragment),
        ("gl_Position", Type::Vec(Scalar::Float, 4), Stage::Vertex),
        ("gl_VertexIndex", Type::Scalar(Scalar::Int), Stage::Vertex),
    ];
    for (name, ty, stage) in builtins {
        if *stage == module.stage {
            c.globals.insert(name.to_string(), Global { ty: ty.clone(), kind: GlobalKind::Builtin, conds: Vec::new() });
        }
    }
    let mut module = module;
    let mut fns = HashMap::new();
    c.items(&mut module.items, &mut Vec::new(), &mut fns).map_err(|e| format!("{path}: {e}"))?;
    Ok(Checked { module, globals: c.globals, fns })
}

struct Checker {
    globals: HashMap<String, Global>,
    signatures: HashMap<String, (Type, Vec<Param>)>,
    structs: HashMap<String, Vec<Field>>,
    scopes: Vec<HashMap<String, Type>>,
    info: FnInfo,
    fn_name: String,
}

type R<T> = Result<T, String>;

impl Checker {
    fn declare_global(&mut self, name: &str, ty: Type, kind: GlobalKind, conds: &[Condition]) -> R<()> {
        if self.globals.contains_key(name) || self.signatures.contains_key(name) {
            return Err(format!("`{name}` is declared twice"));
        }
        self.globals.insert(name.to_string(), Global { ty, kind, conds: conds.to_vec() });
        Ok(())
    }

    fn items(&mut self, items: &mut [Item], conds: &mut Vec<Condition>, fns: &mut HashMap<String, FnInfo>) -> R<()> {
        for item in items {
            match &mut item.kind {
                ItemKind::Cond { name, negate, items } => {
                    conds.push((name.clone(), *negate));
                    self.items(items, conds, fns)?;
                    conds.pop();
                }
                ItemKind::Define(_) => {}
                ItemKind::Struct { name, fields } => {
                    self.structs.insert(name.clone(), fields.clone());
                }
                ItemKind::Push { block, name, fields } => {
                    self.structs.insert(block.clone(), fields.clone());
                    self.declare_global(name, Type::Struct(block.clone()), GlobalKind::Push, conds)?;
                }
                ItemKind::Uniform { block, name, fields, .. } => {
                    self.structs.insert(block.clone(), fields.clone());
                    self.declare_global(name, Type::Struct(block.clone()), GlobalKind::Uniform, conds)?;
                }
                ItemKind::Storage { elem, name, .. } => self.declare_global(name, Type::Array(Box::new(Type::Struct(elem.clone()))), GlobalKind::Storage, conds)?,
                ItemKind::Texture { name, .. } => self.declare_global(name, Type::Texture, GlobalKind::Texture, conds)?,
                ItemKind::Input { ty, name, .. } => self.declare_global(name, ty.clone(), GlobalKind::Input, conds)?,
                ItemKind::Output { ty, name, .. } => self.declare_global(name, ty.clone(), GlobalKind::Output, conds)?,
                ItemKind::Private { ty, name } => self.declare_global(name, ty.clone(), GlobalKind::Private, conds)?,
                ItemKind::Const { ty, name, value } => {
                    let number = |e: &Expr| matches!(e.kind, ExprKind::Lit(_));
                    let negative = matches!(&value.kind, ExprKind::Unary("-", a) if number(a));
                    if !number(value) && !negative {
                        return Err(format!("the constant {name} must be a number"));
                    }
                    self.expr(value)?;
                    self.declare_global(name, ty.clone(), GlobalKind::Const, conds)?;
                }
                ItemKind::Function { ret, name, params, body } => {
                    if self.signatures.contains_key(name.as_str()) || self.globals.contains_key(name.as_str()) {
                        return Err(format!("the function {name} is declared twice (overloads are not supported)"));
                    }
                    if let Some(p) = params.iter().find(|p| self.globals.contains_key(&p.name)) {
                        return Err(format!("in {name}: the parameter {} hides a global of the same name", p.name));
                    }
                    self.fn_name = name.clone();
                    self.info = FnInfo::default();
                    self.scopes = vec![params.iter().map(|p| (p.name.clone(), p.ty.clone())).collect()];
                    self.signatures.insert(name.clone(), (ret.clone(), params.clone()));
                    self.block(body, ret).map_err(|e| format!("in {name}: {e}"))?;
                    for p in params.iter() {
                        if self.info.assigned.contains(&p.name) && !p.out {
                            return Err(format!("in {name}: the parameter {} is assigned; assign a copy (WGSL parameters cannot change)", p.name));
                        }
                    }
                    let info = std::mem::take(&mut self.info);
                    for global in &info.uses {
                        let kind = self.globals[global].kind;
                        if matches!(kind, GlobalKind::Input | GlobalKind::Output | GlobalKind::Builtin) && name != "main" && !(kind == GlobalKind::Input && self.is_fragment_input(global)) {
                            return Err(format!("in {name}: {global} can only be used in main"));
                        }
                    }
                    fns.insert(name.clone(), info);
                }
            }
        }
        Ok(())
    }

    /// Inputs of a fragment shader are readable everywhere (the vertex
    /// inputs only in main). Fragment inputs are flat varyings: the stage
    /// is known from gl_FragCoord being declared.
    fn is_fragment_input(&self, name: &str) -> bool {
        self.globals.contains_key("gl_FragCoord") && self.globals.get(name).is_some_and(|g| g.kind == GlobalKind::Input)
    }

    fn lookup(&mut self, name: &str) -> R<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(t) = scope.get(name) {
                return Ok(t.clone());
            }
        }
        if let Some(g) = self.globals.get(name) {
            if g.kind != GlobalKind::Const {
                self.info.uses.insert(name.to_string());
            }
            return Ok(g.ty.clone());
        }
        Err(format!("unknown name {name}"))
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.contains_key(name))
    }

    fn block(&mut self, block: &mut Block, ret: &Type) -> R<()> {
        self.scopes.push(HashMap::new());
        self.stmts(&mut block.stmts, ret)?;
        self.scopes.pop();
        Ok(())
    }

    fn stmts(&mut self, stmts: &mut [Stmt], ret: &Type) -> R<()> {
        for stmt in stmts {
            self.stmt(stmt, ret)?;
        }
        Ok(())
    }

    fn assign_target(&mut self, lhs: &mut Expr) -> R<Type> {
        let t = self.expr(lhs)?;
        let root = lhs.root().ok_or("only variables can be assigned")?.to_string();
        if self.is_local(&root) {
            self.info.assigned.insert(root);
        } else if let Some(g) = self.globals.get(&root)
            && !matches!(g.kind, GlobalKind::Private | GlobalKind::Output | GlobalKind::Builtin)
        {
            return Err(format!("{root} cannot be assigned"));
        }
        if let ExprKind::Member(_, m) = &lhs.kind
            && m.len() > 1
            && lhs.ty.is_vec()
        {
            return Err("no assignment to a swizzle of more than one part (WGSL has none)".into());
        }
        Ok(t)
    }

    fn stmt(&mut self, stmt: &mut Stmt, ret: &Type) -> R<()> {
        match &mut stmt.kind {
            StmtKind::Decl { ty, name, init } => {
                if let Some(init) = init {
                    let t = self.expr(init)?;
                    same(ty, &t, init)?;
                }
                if self.scopes.last().is_some_and(|s| s.contains_key(name.as_str())) {
                    return Err(format!("{name} is declared twice in one block"));
                }
                if self.globals.contains_key(name.as_str()) {
                    return Err(format!("the local {name} hides a global of the same name"));
                }
                self.scopes.last_mut().ok_or("no scope")?.insert(name.clone(), ty.clone());
            }
            StmtKind::Assign { lhs, op, rhs } => {
                let l = self.assign_target(lhs)?;
                let r = self.expr(rhs)?;
                if *op == "=" {
                    same(&l, &r, rhs)?;
                } else if (l.scalar() != r.scalar() && !is_int_literal(rhs)) || (r.width() > 1 && r.width() != l.width()) {
                    return Err(format!("`{op}` of a {r:?} to a {l:?}"));
                }
            }
            StmtKind::Step { lhs, .. } => {
                let t = self.assign_target(lhs)?;
                if !matches!(t, Type::Scalar(Scalar::Int | Scalar::Uint)) {
                    return Err("`++` and `--` only for whole numbers".into());
                }
            }
            StmtKind::Expr(e) => {
                self.expr(e)?;
            }
            StmtKind::If { cond, then, els } => {
                self.condition(cond)?;
                self.block(then, ret)?;
                if let Some(e) = els {
                    self.stmt(e, ret)?;
                }
            }
            StmtKind::For { init, cond, step, body } => {
                self.scopes.push(HashMap::new());
                self.stmt(init, ret)?;
                self.condition(cond)?;
                self.stmt(step, ret)?;
                self.block(body, ret)?;
                self.scopes.pop();
            }
            StmtKind::Return(value) => match (value, ret) {
                (None, Type::Void) => {}
                (Some(v), ret) if *ret != Type::Void => {
                    let t = self.expr(v)?;
                    same(ret, &t, v)?;
                }
                _ => return Err("the return does not fit the function".into()),
            },
            StmtKind::Break | StmtKind::Continue | StmtKind::Discard => {}
            StmtKind::Block(b) => self.block(b, ret)?,
            StmtKind::Cond { body, .. } => self.stmts(body, ret)?,
        }
        Ok(())
    }

    fn condition(&mut self, cond: &mut Expr) -> R<()> {
        let t = self.expr(cond)?;
        if t != Type::Scalar(Scalar::Bool) {
            return Err(format!("a condition must be a bool, not {t:?}"));
        }
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr) -> R<Type> {
        let ty = match &mut e.kind {
            ExprKind::Lit(text) => Type::Scalar(literal_type(text)),
            ExprKind::Var(name) => self.lookup(name)?,
            ExprKind::Unary(op, a) => {
                let t = self.expr(a)?;
                if *op == "!" && t != Type::Scalar(Scalar::Bool) {
                    return Err("`!` of something that is not a bool".into());
                }
                t
            }
            ExprKind::Binary(op, a, b) => {
                let (ta, tb) = (self.expr(a)?, self.expr(b)?);
                binary_type(op, &ta, &tb, a, b)?
            }
            ExprKind::Ternary(c, a, b) => {
                self.condition(c)?;
                let (ta, tb) = (self.expr(a)?, self.expr(b)?);
                same(&ta, &tb, b)?;
                for branch in [&**a, &**b] {
                    let mut calls = false;
                    branch.walk(&mut |x| calls |= matches!(&x.kind, ExprKind::Call(n, _) if self.signatures.contains_key(n)));
                    if calls {
                        return Err("a branch of `?:` calls a function of the shader: use if and else (WGSL computes both branches of its `select`)".into());
                    }
                }
                ta
            }
            ExprKind::Call(name, args) => {
                let mut types = Vec::new();
                for a in args.iter_mut() {
                    types.push(self.expr(a)?);
                }
                if let Some(t) = Type::from_glsl(name).filter(|t| t.scalar().is_some()) {
                    let parts: u8 = types.iter().map(|t| t.width()).sum();
                    if !(types.len() == 1 || parts == t.width()) {
                        return Err(format!("{name} made from {parts} parts"));
                    }
                    t
                } else if self.structs.contains_key(name.as_str()) {
                    return Err("struct constructors are not supported".into());
                } else if let Some((ret, params)) = self.signatures.get(name.as_str()).cloned() {
                    if name == &self.fn_name {
                        return Err("recursion".into());
                    }
                    if params.len() != args.len() {
                        return Err(format!("{name} takes {} arguments", params.len()));
                    }
                    for ((p, t), a) in params.iter().zip(&types).zip(args.iter_mut()) {
                        same(&p.ty, t, a)?;
                        if p.out {
                            self.assign_target(a)?;
                        }
                    }
                    self.info.calls.insert(name.clone());
                    ret
                } else if let Some(t) = builtin_type(name, &types) {
                    t
                } else {
                    return Err(format!("unknown function {name}"));
                }
            }
            ExprKind::Member(a, name) => {
                let t = self.expr(a)?;
                match &t {
                    Type::Vec(s, n) => {
                        let sets = ["xyzw", "rgba"];
                        let ok = sets.iter().any(|set| name.chars().all(|c| set[..*n as usize].contains(c)));
                        if !ok || name.len() > 4 {
                            return Err(format!("bad swizzle .{name}"));
                        }
                        Type::of(*s, name.len() as u8)
                    }
                    Type::Scalar(_) => return Err("no swizzles of a scalar".into()),
                    Type::Struct(s) => {
                        let fields = self.structs.get(s).ok_or(format!("unknown struct {s}"))?;
                        fields.iter().find(|f| &f.name == name).map(|f| f.ty.clone()).ok_or(format!("{s} has no field {name}"))?
                    }
                    _ => return Err(format!("no field {name} on {t:?}")),
                }
            }
            ExprKind::Index(a, i) => {
                let t = self.expr(a)?;
                let ti = self.expr(i)?;
                if !matches!(ti, Type::Scalar(Scalar::Int | Scalar::Uint)) {
                    return Err("an index must be a whole number".into());
                }
                match t {
                    Type::Vec(s, _) => Type::Scalar(s),
                    Type::Array(elem) => *elem,
                    _ => return Err("only vectors and buffers can be indexed".into()),
                }
            }
        };
        e.ty = ty.clone();
        Ok(ty)
    }
}

/// The value `b` (of type `got`) where a `want` is needed: the same type,
/// or a number without `u` for a uint.
fn same(want: &Type, got: &Type, value: &Expr) -> R<()> {
    if want == got || (is_int_literal(value) && matches!(want, Type::Scalar(Scalar::Uint))) {
        Ok(())
    } else {
        Err(format!("a {got:?} where a {want:?} is needed (write the conversion)"))
    }
}

fn binary_type(op: &str, ta: &Type, tb: &Type, a: &Expr, b: &Expr) -> R<Type> {
    let bool_t = Type::Scalar(Scalar::Bool);
    if op == "&&" || op == "||" {
        if *ta != bool_t || *tb != bool_t {
            return Err(format!("`{op}` of something that is not a bool"));
        }
        return Ok(bool_t);
    }
    if *ta == Type::Mat4 || *tb == Type::Mat4 {
        // a matrix only turns a vector: GLSL's `mat4 * vec4`
        return if op == "*" && *ta == Type::Mat4 && *tb == Type::Vec(Scalar::Float, 4) { Ok(tb.clone()) } else { Err(format!("`{op}` of a {ta:?} and a {tb:?}: a mat4 is only for mat4 * vec4")) };
    }
    let (sa, sb) = (ta.scalar().ok_or("not a number")?, tb.scalar().ok_or("not a number")?);
    let scalar = if sa == sb {
        sa
    } else if is_int_literal(a) && matches!(sb, Scalar::Uint | Scalar::Int) {
        sb
    } else if (is_int_literal(b) && matches!(sa, Scalar::Uint | Scalar::Int)) || op == "<<" || op == ">>" {
        sa
    } else {
        return Err(format!("`{op}` of a {ta:?} and a {tb:?} (write the conversion)"));
    };
    if ta.is_vec() && tb.is_vec() && ta.width() != tb.width() {
        return Err(format!("`{op}` of vectors of different sizes"));
    }
    let width = ta.width().max(tb.width());
    Ok(match op {
        "==" | "!=" => bool_t,
        "<" | ">" | "<=" | ">=" => {
            if width > 1 {
                return Err(format!("`{op}` of vectors: use lessThan and the like"));
            }
            bool_t
        }
        "<<" | ">>" => ta.clone(),
        _ => Type::of(scalar, width),
    })
}
