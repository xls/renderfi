//! The emitters: a checked GLSL module to HLSL, MSL or WGSL.
//!
//! Expressions keep their tree: the same operations in the same order,
//! with the parentheses of the source. What changes is spelling (types,
//! built-in functions, texture reads) and the few places where a language
//! needs more words than GLSL (see the head of lib.rs).

use crate::ast::*;
use crate::check::{Checked, GlobalKind, is_int_literal};
use crate::out::Out;
use crate::parse::BINARY;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Hlsl,
    Msl,
    Wgsl,
}

/// How one vertex input reaches the Metal vertex shader, which reads the
/// instance buffer itself (no vertex attributes).
pub struct MslInput {
    pub name: &'static str,
    /// The whole value, from the `Instance` named `in`.
    pub whole: &'static str,
    /// Its parts (`.x`, `.y`), when they can be read one by one.
    pub parts: &'static [&'static str],
}

/// What the GLSL does not say about the interface of the other languages.
pub struct Config {
    /// MSL: the `Instance` struct of the instance buffer.
    pub msl_instance: &'static str,
    pub msl_inputs: &'static [MslInput],
    /// MSL: the buffer index of each buffer (`instances` is the instance buffer).
    pub msl_buffers: &'static [(&'static str, u32)],
    /// WGSL: group and binding of the push constants (a uniform buffer).
    pub wgsl_push: (u32, u32),
    /// WGSL: vertex inputs that arrive as B G R A (read with `.bgra`).
    pub wgsl_bgra: &'static [&'static str],
    /// WGSL: the defines rf-webgpu cuts variants for. Parts for other
    /// defines are left out.
    pub wgsl_variants: &'static [&'static str],
    /// HLSL: the register number of a texture, buffer or uniform block by
    /// name. A name that is not here gets the number of its set. A texture
    /// read with `texture()` has a sampler with the same number.
    pub hlsl_registers: &'static [(&'static str, u32)],
    /// WGSL: the binding of the sampler of a texture read with `texture()`
    /// is the texture's binding plus this.
    pub wgsl_sampler_shift: u32,
}

/// Marks text that `items` keeps although it has no code (removed at the end).
pub const KEEP: &str = "\u{1}KEEP\n";

/// The name of the linear sampler for `textureLod` and `textureGrad`.
pub const SAMPLER: &str = "u_linear";

/// The sampler of a texture that is read with `texture()`: it reads the
/// texture as the app set it up (wrap, filter), as the combined image
/// sampler does in Vulkan.
pub fn sampler_of(texture: &str) -> String {
    format!("{texture}_sampler")
}

type R<T> = Result<T, String>;

pub struct Emitter<'a> {
    pub t: Target,
    pub c: &'a Checked,
    pub cfg: &'a Config,
    pub out: Out,
    /// The file stem (`ui`): MSL entry points are `ui_vertex` and `ui_fragment`.
    pub stem: String,
    /// MSL: the globals each function gets as parameters, in order. `in`
    /// stands for the fragment inputs (the `Varyings`).
    extra: HashMap<String, Vec<String>>,
    /// MSL: structs and constants already written by the other stage, with
    /// their text (one file holds both stages).
    seen: HashMap<String, String>,
    in_main: bool,
    assigned: BTreeSet<String>,
    /// WGSL: inside a `// #ifdef` part (they do not nest).
    in_cut: bool,
    inputs_done: bool,
    outputs_done: bool,
    /// The textures read with `texture()`: each has a sampler of its own.
    own_samplers: BTreeSet<String>,
}

/// The textures `texture(t, uv)` reads in a module.
fn own_samplers(m: &Module) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (_, _, _, body) in m.functions() {
        walk_stmts(&body.stmts, &mut |s| {
            for e in stmt_exprs(s) {
                e.walk(&mut |x| {
                    if let ExprKind::Call(n, args) = &x.kind
                        && n == "texture"
                        && let Some(ExprKind::Var(v)) = args.first().map(|a| &a.kind)
                    {
                        found.insert(v.clone());
                    }
                });
            }
        });
    }
    found
}

fn is_logical(op: &str) -> bool {
    op == "&&" || op == "||"
}

fn is_bitwise(op: &str) -> bool {
    matches!(op, "&" | "|" | "^")
}

fn is_shift(op: &str) -> bool {
    op == "<<" || op == ">>"
}

fn prec_of(op: &str) -> u8 {
    BINARY.iter().find(|(o, _)| *o == op).map_or(0, |(_, p)| *p)
}

/// The component-wise comparisons, as operators.
fn comparison(name: &str) -> Option<&'static str> {
    Some(match name {
        "greaterThanEqual" => ">=",
        "greaterThan" => ">",
        "lessThan" => "<",
        "lessThanEqual" => "<=",
        "equal" => "==",
        "notEqual" => "!=",
        _ => return None,
    })
}

/// Lit, Var and fields of them: safe to write more than once.
fn is_simple(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Lit(_) | ExprKind::Var(_) => true,
        ExprKind::Member(a, _) => is_simple(a),
        _ => false,
    }
}

/// The HLSL semantic of an input or output: `in_clip_kind` is CLIPKIND.
pub fn semantic(name: &str) -> String {
    let base = name.strip_prefix("in_").or_else(|| name.strip_prefix("v_")).unwrap_or(name);
    base.replace('_', "").to_ascii_uppercase()
}

/// The interface variables of a module: (location, index, flat, type, name, comment, conditions).
pub struct Var<'a> {
    pub location: u32,
    pub index: u32,
    pub flat: bool,
    pub ty: &'a Type,
    pub name: &'a str,
    pub trail: &'a Option<String>,
    pub conds: Vec<Condition>,
}

pub fn interface(module: &Module, outputs: bool) -> Vec<Var<'_>> {
    let mut vars: Vec<Var> = module
        .flat_items()
        .into_iter()
        .filter_map(|(item, conds)| match &item.kind {
            ItemKind::Input { location, flat, ty, name } if !outputs => Some(Var { location: *location, index: 0, flat: *flat, ty, name, trail: &item.notes.trail, conds }),
            ItemKind::Output { location, index, flat, ty, name } if outputs => Some(Var { location: *location, index: *index, flat: *flat, ty, name, trail: &item.notes.trail, conds }),
            _ => None,
        })
        .collect();
    vars.sort_by_key(|v| (v.location, v.index));
    vars
}

impl<'a> Emitter<'a> {
    pub fn new(t: Target, c: &'a Checked, cfg: &'a Config, stem: &str) -> Emitter<'a> {
        let mut e = Emitter { t, c, cfg, out: Out::default(), stem: stem.to_string(), extra: HashMap::new(), seen: HashMap::new(), in_main: false, assigned: BTreeSet::new(), in_cut: false, inputs_done: false, outputs_done: false, own_samplers: own_samplers(&c.module) };
        e.extra = e.msl_extra();
        e
    }

    /// The next module into the same output (MSL: the fragment stage after
    /// the vertex stage).
    pub fn next(&mut self, c: &'a Checked) {
        self.c = c;
        self.own_samplers = own_samplers(&c.module);
        self.extra = self.msl_extra();
        self.inputs_done = false;
        self.outputs_done = false;
    }

    fn fragment(&self) -> bool {
        self.c.module.stage == Stage::Fragment
    }

    /// MSL: for every function, the globals it needs as parameters: those
    /// it names and those of the functions it calls.
    fn msl_extra(&self) -> HashMap<String, Vec<String>> {
        let mut order = vec!["in".to_string()];
        for (item, _) in self.c.module.flat_items() {
            match &item.kind {
                ItemKind::Texture { name, .. } | ItemKind::Storage { name, .. } | ItemKind::Push { name, .. } | ItemKind::Uniform { name, .. } | ItemKind::Private { name, .. } => order.push(name.clone()),
                _ => {}
            }
        }
        let mut extra: HashMap<String, Vec<String>> = HashMap::new();
        for (name, ..) in self.c.module.functions() {
            let info = &self.c.fns[name];
            let mut need = BTreeSet::new();
            for g in &info.uses {
                match self.c.globals[g].kind {
                    GlobalKind::Input if self.fragment() => {
                        need.insert("in".to_string());
                    }
                    GlobalKind::Texture | GlobalKind::Storage | GlobalKind::Push | GlobalKind::Uniform | GlobalKind::Private => {
                        need.insert(g.clone());
                    }
                    _ => {}
                }
            }
            for f in &info.calls {
                need.extend(extra[f].iter().cloned());
            }
            extra.insert(name.to_string(), order.iter().filter(|g| need.contains(*g)).cloned().collect());
        }
        extra
    }

    // ---- types -----------------------------------------------------------

    pub fn ty(&self, t: &Type) -> String {
        let wgsl = self.t == Target::Wgsl;
        let scalar = |s: Scalar| match (s, wgsl) {
            (Scalar::Bool, _) => "bool",
            (Scalar::Int, false) => "int",
            (Scalar::Uint, false) => "uint",
            (Scalar::Float, false) => "float",
            (Scalar::Int, true) => "i32",
            (Scalar::Uint, true) => "u32",
            (Scalar::Float, true) => "f32",
        };
        match t {
            Type::Void => "void".into(),
            Type::Scalar(s) => scalar(*s).into(),
            Type::Vec(s, n) if wgsl => match s {
                Scalar::Float => format!("vec{n}f"),
                Scalar::Int => format!("vec{n}i"),
                Scalar::Uint => format!("vec{n}u"),
                Scalar::Bool => format!("vec{n}<bool>"),
            },
            Type::Vec(s, n) => format!("{}{n}", scalar(*s)),
            Type::Struct(name) => name.clone(),
            Type::Mat4 => match self.t {
                Target::Hlsl | Target::Msl => "float4x4".into(),
                Target::Wgsl => "mat4x4f".into(),
            },
            Type::Texture => match self.t {
                Target::Hlsl => "Texture2D".into(),
                Target::Msl => "texture2d<float>".into(),
                Target::Wgsl => "texture_2d<f32>".into(),
            },
            Type::Array(e) => format!("array<{}>", self.ty(e)),
            Type::Unknown => "?".into(),
        }
    }

    // ---- expressions -----------------------------------------------------

    fn prec(&self, e: &Expr) -> u8 {
        match &e.kind {
            ExprKind::Binary(op, a, _) if (*op == "==" || *op == "!=") && a.ty.is_vec() => 13,
            ExprKind::Binary(op, ..) => prec_of(op),
            ExprKind::Ternary(..) => {
                if self.t == Target::Wgsl {
                    13
                } else {
                    1
                }
            }
            ExprKind::Unary(..) => 12,
            ExprKind::Call(name, _) => comparison(name).map_or(13, prec_of),
            _ => 13,
        }
    }

    pub fn expr(&self, e: &Expr) -> R<String> {
        self.sub(e, 0, false)
    }

    /// `e` where an operator of precedence `need` wants it; `force`: in
    /// parentheses if it is an operator (WGSL's rules).
    fn sub(&self, e: &Expr, need: u8, force: bool) -> R<String> {
        let s = self.raw(e)?;
        let operator = matches!(e.kind, ExprKind::Binary(..) | ExprKind::Ternary(..)) || (matches!(&e.kind, ExprKind::Call(n, _) if comparison(n).is_some()));
        // WGSL's `select` is a call: it needs no parentheses
        let paren = e.paren && !(self.t == Target::Wgsl && matches!(e.kind, ExprKind::Ternary(..)));
        Ok(if paren || self.prec(e) < need || (force && operator && self.prec(e) < 13) { format!("({s})") } else { s })
    }

    fn raw(&self, e: &Expr) -> R<String> {
        let wgsl = self.t == Target::Wgsl;
        Ok(match &e.kind {
            ExprKind::Lit(text) => text.clone(),
            ExprKind::Var(name) => self.var(name)?,
            ExprKind::Unary(op, a) => {
                let s = self.sub(a, 12, false)?;
                if s.starts_with(['-', '!', '~']) { format!("{op}({s})") } else { format!("{op}{s}") }
            }
            ExprKind::Binary(op, a, b) => {
                if (*op == "==" || *op == "!=") && a.ty.is_vec() {
                    let f = if *op == "==" { "all" } else { "any" };
                    return Ok(format!("{f}({} {op} {})", self.sub(a, 8, false)?, self.sub(b, 8, false)?));
                }
                if a.ty == Type::Mat4 && !wgsl {
                    // (HLSL wants mul() and the packing of the matrix said; the
                    // 3D vertex shaders of HLSL and MSL are translated by hand)
                    return Err("mat4 * vec4 is only translated to WGSL".into());
                }
                let p = prec_of(op);
                // WGSL: the operands of a bitwise operator or a shift are
                // never operators (but `a & b & c` is), and && and || do not mix.
                let child_force = |child: &Expr, left: bool| -> bool {
                    let ExprKind::Binary(cop, ..) = &child.kind else { return false };
                    if !wgsl {
                        return false;
                    }
                    if is_shift(op) {
                        return true;
                    }
                    if is_bitwise(op) {
                        return !(left && cop == op);
                    }
                    if is_logical(op) && is_logical(cop) {
                        return cop != op || !left;
                    }
                    prec_of(op) <= 8 && is_bitwise(cop)
                };
                let la = self.sub(a, p, child_force(a, true))?;
                let mut lb = self.sub(b, p + 1, child_force(b, false))?;
                if wgsl && is_shift(op) && b.ty == Type::Scalar(Scalar::Int) {
                    lb = if is_int_literal(b) && !b.paren { format!("{lb}u") } else { format!("u32({})", self.expr(b)?) };
                }
                format!("{la} {op} {lb}")
            }
            ExprKind::Ternary(c, a, b) => {
                if wgsl {
                    format!("select({}, {}, {})", self.expr(b)?, self.expr(a)?, self.expr(c)?)
                } else {
                    format!("{} ? {} : {}", self.sub(c, 2, false)?, self.sub(a, 1, false)?, self.sub(b, 1, false)?)
                }
            }
            ExprKind::Call(name, args) => {
                if let Some(t) = Type::from_glsl(name).filter(|t| t.scalar().is_some()) {
                    self.construct(&t, args)?
                } else if self.c.fns.contains_key(name) {
                    let mut list = Vec::new();
                    if self.t == Target::Msl {
                        for g in &self.extra[name] {
                            list.push(g.clone());
                            if self.own_samplers.contains(g) {
                                list.push(sampler_of(g));
                            }
                        }
                    }
                    for a in args {
                        list.push(self.expr(a)?);
                    }
                    format!("{name}({})", list.join(", "))
                } else {
                    self.builtin(name, args, &e.ty)?
                }
            }
            ExprKind::Member(a, m) => {
                if let ExprKind::Var(v) = &a.kind
                    && let Some(g) = self.c.global(v)
                {
                    if g.kind == GlobalKind::Push && self.t == Target::Hlsl {
                        // cbuffer fields are globals
                        return Ok(m.clone());
                    }
                    if g.kind == GlobalKind::Input && !self.fragment() && self.t == Target::Msl {
                        let input = self.msl_input(v)?;
                        let part = m.len() == 1 && !input.parts.is_empty();
                        if let Some(i) = "xyzw".find(m.as_str()).or("rgba".find(m.as_str())).filter(|_| part) {
                            return Ok(input.parts[i].to_string());
                        }
                    }
                }
                format!("{}.{m}", self.sub(a, 13, false)?)
            }
            ExprKind::Index(a, i) => format!("{}[{}]", self.sub(a, 13, false)?, self.expr(i)?),
        })
    }

    fn msl_input(&self, name: &str) -> R<&MslInput> {
        self.cfg.msl_inputs.iter().find(|i| i.name == name).ok_or(format!("MSL: no instance field is known for the input {name} (see Config::msl_inputs)"))
    }

    /// A variable: locals as they are, globals as the language reaches them.
    fn var(&self, name: &str) -> R<String> {
        let Some(g) = self.c.global(name) else { return Ok(name.to_string()) };
        let t = self.t;
        let fragment = self.fragment();
        Ok(match g.kind {
            GlobalKind::Builtin => match (name, t) {
                ("gl_FragCoord", Target::Hlsl) => "input.position".into(),
                ("gl_FragCoord", _) => "in.position".into(),
                ("gl_FrontFacing", Target::Hlsl) => "input.front_facing".into(),
                ("gl_FrontFacing", Target::Msl) => "front_facing".into(),
                ("gl_FrontFacing", Target::Wgsl) => "in.front_facing".into(),
                ("gl_Position", Target::Hlsl) => "output.position".into(),
                ("gl_Position", _) => "out.position".into(),
                ("gl_VertexIndex", Target::Hlsl) => "int(input.vertex_index)".into(),
                ("gl_VertexIndex", Target::Msl) => "int(vertex_id)".into(),
                ("gl_VertexIndex", Target::Wgsl) => "i32(in.vertex_index)".into(),
                _ => return Err(format!("{name} is not supported")),
            },
            GlobalKind::Input if !fragment => match t {
                Target::Hlsl => format!("input.{name}"),
                Target::Msl => self.msl_input(name)?.whole.to_string(),
                Target::Wgsl if self.cfg.wgsl_bgra.contains(&name) => format!("in.{name}.bgra"),
                Target::Wgsl => format!("in.{name}"),
            },
            GlobalKind::Input if t == Target::Msl => format!("in.{name}"),
            GlobalKind::Output => match t {
                Target::Hlsl => format!("output.{name}"),
                Target::Wgsl if fragment => name.to_string(),
                _ => format!("out.{name}"),
            },
            GlobalKind::Push if t == Target::Hlsl => return Err(format!("HLSL: {name} is only read by its fields")),
            _ => name.to_string(),
        })
    }

    /// `t(args)`: a constructor or a conversion.
    fn construct(&self, t: &Type, args: &[Expr]) -> R<String> {
        let name = self.ty(t);
        let target = t.scalar().ok_or("a constructor of a non-number")?;
        if args.len() == 1 && t.is_vec() && !args[0].ty.is_vec() {
            return self.splat(t, &args[0]);
        }
        if args.len() == 1 || self.t == Target::Hlsl {
            let list: R<Vec<String>> = args.iter().map(|a| self.expr(a)).collect();
            return Ok(format!("{name}({})", list?.join(", ")));
        }
        // MSL and WGSL do not convert the parts of a vector by themselves.
        let first = args[0].ty.scalar();
        let all_scalar = args.iter().all(|a| !a.ty.is_vec() && !is_int_literal(a) && a.ty.scalar() == first);
        if let Some(s) = first.filter(|s| all_scalar && *s != target && args.len() == t.width() as usize) {
            let list: R<Vec<String>> = args.iter().map(|a| self.expr(a)).collect();
            return Ok(format!("{name}({}({}))", self.ty(&Type::of(s, t.width())), list?.join(", ")));
        }
        let mut list = Vec::new();
        for a in args {
            let s = self.expr(a)?;
            if a.ty.scalar() != Some(target) && !is_int_literal(a) {
                list.push(format!("{}({s})", self.ty(&Type::of(target, a.ty.width()))));
            } else {
                list.push(s);
            }
        }
        Ok(format!("{name}({})", list.join(", ")))
    }

    /// A vector of type `t` with every part `a`.
    fn splat(&self, t: &Type, a: &Expr) -> R<String> {
        let name = self.ty(t);
        let target = t.scalar().ok_or("a vector of a non-number")?;
        let mut s = self.expr(a)?;
        if a.ty.scalar() != Some(target) && !is_int_literal(a) && self.t != Target::Hlsl {
            s = format!("{}({s})", self.ty(&Type::Scalar(target)));
        }
        if self.t != Target::Hlsl {
            return Ok(format!("{name}({s})"));
        }
        // Microsoft's compiler makes no vector from one number
        // (crates/rf-d3d12/tests/hlsl_rules.rs).
        if is_simple(a) {
            Ok(format!("{name}({})", vec![s; t.width() as usize].join(", ")))
        } else {
            Ok(format!("(({name})({s}))"))
        }
    }

    fn builtin(&self, name: &str, args: &[Expr], ty: &Type) -> R<String> {
        let t = self.t;
        let arg = |i: usize| -> R<String> { self.expr(args.get(i).ok_or(format!("{name}: an argument is missing"))?) };
        let texture = || -> R<String> { self.sub(args.first().ok_or("no texture")?, 13, false) };
        if let Some(op) = comparison(name) {
            return Ok(format!("{} {op} {}", self.sub(&args[0], 9, false)?, self.sub(&args[1], 9, false)?));
        }
        match name {
            "texelFetch" => {
                let (tex, at, lod) = (texture()?, arg(1)?, arg(2)?);
                return Ok(match t {
                    Target::Hlsl => format!("{tex}.Load(int3({at}, {lod}))"),
                    Target::Msl if lod == "0" => format!("{tex}.read(uint2({at}))"),
                    Target::Msl => format!("{tex}.read(uint2({at}), uint({lod}))"),
                    Target::Wgsl => format!("textureLoad({tex}, {at}, {lod})"),
                });
            }
            "texture" => {
                let ok = matches!(&args[0].kind, ExprKind::Var(v) if self.c.global(v).is_some_and(|g| g.kind == GlobalKind::Texture));
                if !ok {
                    return Err("texture: only a texture declared at the top can be sampled".into());
                }
                let (tex, uv) = (texture()?, arg(1)?);
                let sampler = sampler_of(&tex);
                return Ok(match t {
                    Target::Hlsl => format!("{tex}.Sample({sampler}, {uv})"),
                    Target::Msl => format!("{tex}.sample({sampler}, {uv})"),
                    Target::Wgsl => format!("textureSample({tex}, {sampler}, {uv})"),
                });
            }
            "textureLod" | "textureGrad" => {
                let ok = matches!(&args[0].kind, ExprKind::Var(v) if self.c.global(v).is_some_and(|g| g.kind == GlobalKind::Texture));
                if !ok {
                    return Err(format!("{name}: only a texture declared at the top can be sampled"));
                }
                let (tex, uv) = (texture()?, arg(1)?);
                return Ok(match (name, t) {
                    ("textureLod", Target::Hlsl) => format!("{tex}.SampleLevel({SAMPLER}, {uv}, {})", arg(2)?),
                    ("textureLod", Target::Msl) => format!("{tex}.sample({SAMPLER}, {uv}, level({}))", arg(2)?),
                    ("textureLod", Target::Wgsl) => format!("textureSampleLevel({tex}, {SAMPLER}, {uv}, {})", arg(2)?),
                    (_, Target::Hlsl) => format!("{tex}.SampleGrad({SAMPLER}, {uv}, {}, {})", arg(2)?, arg(3)?),
                    (_, Target::Msl) => format!("{tex}.sample({SAMPLER}, {uv}, gradient2d({}, {}))", arg(2)?, arg(3)?),
                    (_, Target::Wgsl) => format!("textureSampleGrad({tex}, {SAMPLER}, {uv}, {}, {})", arg(2)?, arg(3)?),
                });
            }
            _ => {}
        }
        let spelled = match (name, t) {
            ("mix", Target::Hlsl) => "lerp",
            ("fract", Target::Hlsl) => "frac",
            ("dFdx", Target::Hlsl) => "ddx",
            ("dFdy", Target::Hlsl) => "ddy",
            ("dFdx", Target::Msl) => "dfdx",
            ("dFdy", Target::Msl) => "dfdy",
            ("dFdx", Target::Wgsl) => "dpdx",
            ("dFdy", Target::Wgsl) => "dpdy",
            _ => name,
        };
        // A number where the function wants a vector like its result:
        // WGSL wants vectors for min, max, clamp and step; Microsoft's HLSL
        // compiler and Metal for step.
        let splats: &[&str] = if t == Target::Wgsl { &["min", "max", "clamp", "step"] } else { &["step"] };
        let mut list = Vec::new();
        for a in args {
            if splats.contains(&name) && ty.is_vec() && !a.ty.is_vec() {
                list.push(self.splat(ty, a)?);
            } else {
                list.push(self.expr(a)?);
            }
        }
        Ok(format!("{spelled}({})", list.join(", ")))
    }

    // ---- statements ------------------------------------------------------

    /// The variable `return;` gives back in main.
    fn main_result(&self) -> R<String> {
        Ok(match (self.t, self.fragment()) {
            (Target::Hlsl, _) => "output".into(),
            (Target::Wgsl, true) => self.wgsl_output()?.to_string(),
            _ => "out".into(),
        })
    }

    /// WGSL: the one output of the fragment shader (outputs inside parts
    /// WGSL leaves out do not count).
    fn wgsl_output(&self) -> R<&str> {
        let outputs: Vec<_> = interface(&self.c.module, true).into_iter().filter(|v| self.wgsl_keeps(&v.conds)).collect();
        match outputs.as_slice() {
            [one] => Ok(one.name),
            _ => Err("WGSL: the fragment shader must have one output".into()),
        }
    }

    /// WGSL: false for something inside `#ifdef X` where X is not a variant
    /// of rf-webgpu.
    fn wgsl_keeps(&self, conds: &[Condition]) -> bool {
        conds.iter().all(|(name, negate)| self.cfg.wgsl_variants.contains(&name.as_str()) || *negate)
    }

    fn stmts(&mut self, stmts: &[Stmt]) -> R<()> {
        for s in stmts {
            self.stmt(s)?;
        }
        Ok(())
    }

    fn block_body(&mut self, b: &Block) -> R<()> {
        self.out.trail(&b.open);
        self.out.indent += 1;
        self.stmts(&b.stmts)?;
        self.out.comments(&b.close);
        self.out.indent -= 1;
        Ok(())
    }

    /// A declaration, assignment or step without its `;` (also for `for`).
    fn simple(&mut self, s: &Stmt) -> R<String> {
        Ok(match &s.kind {
            StmtKind::Decl { ty, name, init } => {
                let init = init.as_ref().map(|e| self.expr(e)).transpose()?;
                if self.t == Target::Wgsl {
                    let ty = self.ty(ty);
                    match init {
                        None => format!("var {name}: {ty}"),
                        Some(i) if self.assigned.contains(name) => format!("var {name}: {ty} = {i}"),
                        Some(i) => format!("let {name}: {ty} = {i}"),
                    }
                } else {
                    match init {
                        None => format!("{} {name}", self.ty(ty)),
                        Some(i) => format!("{} {name} = {i}", self.ty(ty)),
                    }
                }
            }
            StmtKind::Assign { lhs, op, rhs } => format!("{} {op} {}", self.expr(lhs)?, self.expr(rhs)?),
            StmtKind::Step { lhs, op } => format!("{}{op}", self.expr(lhs)?),
            StmtKind::Expr(e) => self.expr(e)?,
            _ => return Err("not a simple statement".into()),
        })
    }

    fn cond_open(&mut self, name: &str, negate: bool) -> R<bool> {
        if self.t == Target::Wgsl {
            if !self.cfg.wgsl_variants.contains(&name) {
                return Ok(negate);
            }
            if negate || self.in_cut {
                return Err(format!("WGSL: `#ifndef` and nested `#ifdef` cannot be cut (#ifdef {name})"));
            }
            self.out.raw(&format!("// #ifdef {name}"));
            self.in_cut = true;
        } else {
            self.out.raw(&format!("#{} {name}", if negate { "ifndef" } else { "ifdef" }));
        }
        Ok(true)
    }

    fn cond_close(&mut self, name: &str) {
        if self.t == Target::Wgsl {
            if self.cfg.wgsl_variants.contains(&name) {
                self.out.raw("// #endif");
                self.in_cut = false;
            }
        } else {
            self.out.raw("#endif");
        }
    }

    fn stmt(&mut self, s: &Stmt) -> R<()> {
        self.out.comments(&s.notes.lead);
        match &s.kind {
            StmtKind::Decl { .. } | StmtKind::Step { .. } | StmtKind::Expr(_) => {
                let text = self.simple(s)?;
                self.out.line(&format!("{text};"));
            }
            StmtKind::Assign { lhs, .. } => {
                let text = self.simple(s)?;
                self.out.line(&format!("{text};"));
                if let ExprKind::Var(v) = &lhs.kind
                    && v == "gl_Position"
                {
                    self.flip_y()?;
                }
            }
            StmtKind::If { .. } => self.if_chain(s, "")?,
            StmtKind::For { init, cond, step, body } => {
                let (i, c, st) = (self.simple(init)?, self.expr(cond)?, self.simple(step)?);
                self.out.line(&format!("for ({i}; {c}; {st}) {{"));
                self.block_body(body)?;
                self.out.line("}");
            }
            StmtKind::Return(value) => {
                if self.in_main {
                    if value.is_some() {
                        return Err("main returns nothing".into());
                    }
                    let r = self.main_result()?;
                    self.out.line(&format!("return {r};"));
                } else {
                    match value {
                        Some(v) => {
                            let v = self.expr(v)?;
                            self.out.line(&format!("return {v};"));
                        }
                        None => self.out.line("return;"),
                    }
                }
            }
            StmtKind::Break => self.out.line("break;"),
            StmtKind::Continue => self.out.line("continue;"),
            StmtKind::Discard => self.out.line(if self.t == Target::Msl { "discard_fragment();" } else { "discard;" }),
            StmtKind::Block(b) => {
                self.out.line("{");
                self.block_body(b)?;
                self.out.line("}");
            }
            StmtKind::Cond { name, negate, body } => {
                let start = self.out.text.len();
                if self.cond_open(name, *negate)? {
                    self.stmts(body)?;
                    self.cond_close(name);
                } else {
                    self.out.text.truncate(start);
                }
            }
        }
        self.out.trail(&s.notes.trail);
        Ok(())
    }

    fn if_chain(&mut self, s: &Stmt, prefix: &str) -> R<()> {
        let StmtKind::If { cond, then, els } = &s.kind else { return Err("not an if".into()) };
        let c = self.expr(cond)?;
        self.out.line(&format!("{prefix}if ({c}) {{"));
        self.block_body(then)?;
        match els.as_deref() {
            None => self.out.line("}"),
            Some(e @ Stmt { kind: StmtKind::If { .. }, .. }) => self.if_chain(e, "} else ")?,
            Some(Stmt { kind: StmtKind::Block(b), .. }) => {
                self.out.line("} else {");
                self.block_body(b)?;
                self.out.line("}");
            }
            Some(_) => return Err("else without braces".into()),
        }
        Ok(())
    }

    /// After `gl_Position = ...`: GLSL for Vulkan has y down in clip space,
    /// the others have it up.
    fn flip_y(&mut self) -> R<()> {
        match self.t {
            Target::Hlsl => {
                self.out.raw("#ifndef VULKAN_CHECK");
                self.out.line("output.position.y = -output.position.y; // Direct3D's y points up");
                self.out.raw("#endif");
            }
            Target::Msl => self.out.line("out.position.y = -out.position.y; // Metal's y points up"),
            Target::Wgsl => self.out.line("out.position.y = -out.position.y; // WebGPU's y points up"),
        }
        Ok(())
    }

    // ---- declarations ----------------------------------------------------

    pub fn module(&mut self) -> R<()> {
        let items = self.c.module.items.clone();
        self.items(&items)
    }

    fn items(&mut self, items: &[Item]) -> R<()> {
        for item in items {
            let start = self.out.text.len();
            self.out.comments(&item.notes.lead);
            let code_start = self.out.text.len();
            match &item.kind {
                ItemKind::Cond { name, negate, items } => {
                    // (all of it goes again below when nothing in it is code)
                    if self.cond_open(name, *negate)? {
                        self.items(items)?;
                        self.cond_close(name);
                    }
                }
                _ => self.item(item)?,
            }
            if !self.out.has_code_after(code_start) {
                self.out.text.truncate(start);
            }
        }
        Ok(())
    }

    /// MSL: false when the other stage wrote the same declaration already.
    fn first_time(&mut self, name: &str, text: String) -> R<bool> {
        if self.t != Target::Msl {
            return Ok(true);
        }
        match self.seen.get(name) {
            Some(t) if *t == text => Ok(false),
            Some(_) => Err(format!("MSL: both stages declare {name}, differently")),
            None => {
                self.seen.insert(name.to_string(), text);
                Ok(true)
            }
        }
    }

    /// `packed`: MSL writes a vec3 as `packed_float3` (12 bytes, as in
    /// GLSL's std140 and std430, not 16).
    fn fields(&mut self, fields: &[Field], packed: bool) {
        self.out.indent += 1;
        for f in fields {
            let ty = match &f.ty {
                Type::Vec(Scalar::Float, 3) if packed && self.t == Target::Msl => "packed_float3".to_string(),
                t => self.ty(t),
            };
            let line = if self.t == Target::Wgsl { format!("{}: {ty},", f.name) } else { format!("{ty} {};", f.name) };
            self.out.line(&line);
            self.out.trail(&f.trail);
        }
        self.out.indent -= 1;
    }

    fn struct_decl(&mut self, name: &str, fields: &[Field], packed: bool) -> R<()> {
        let text: Vec<String> = fields.iter().map(|f| format!("{:?} {}", f.ty, f.name)).collect();
        if !self.first_time(name, text.join(";"))? {
            return Ok(());
        }
        self.out.line(&format!("struct {name} {{"));
        self.fields(fields, packed);
        self.out.line(if self.t == Target::Wgsl { "}" } else { "};" });
        Ok(())
    }

    /// `[[vk::binding(b, s)]]` for scripts/check_hlsl_on_vulkan.sh.
    fn vulkan_binding(&mut self, set: u32, binding: u32) {
        self.out.raw("#ifdef VULKAN_CHECK");
        self.out.raw(&format!("[[vk::binding({binding}, {set})]]"));
        self.out.raw("#endif");
    }

    fn sampled(&self, texture: &str) -> bool {
        let mut found = false;
        for (_, _, _, body) in self.c.module.functions() {
            walk_stmts(&body.stmts, &mut |s| {
                for e in stmt_exprs(s) {
                    e.walk(&mut |x| {
                        if let ExprKind::Call(n, args) = &x.kind
                            && (n == "textureLod" || n == "textureGrad")
                            && matches!(&args[0].kind, ExprKind::Var(v) if v == texture)
                        {
                            found = true;
                        }
                    });
                }
            });
        }
        found
    }

    /// HLSL: the register number of a texture, buffer or uniform block.
    fn register(&self, name: &str, set: u32) -> u32 {
        self.cfg.hlsl_registers.iter().find(|(n, _)| *n == name).map_or(set, |(_, r)| *r)
    }

    fn uses_builtin(&self, name: &str) -> bool {
        self.c.fns.get("main").is_some_and(|f| f.uses.contains(name))
    }

    fn item(&mut self, item: &Item) -> R<()> {
        let t = self.t;
        match &item.kind {
            ItemKind::Cond { .. } => unreachable!("handled by items"),
            ItemKind::Define(name) => {
                if t != Target::Wgsl {
                    self.out.raw(&format!("#define {name}"));
                }
            }
            ItemKind::Const { ty, name, value } => {
                let v = self.expr(value)?;
                if !self.first_time(name, format!("{ty:?} {v}"))? {
                    return Ok(());
                }
                let ty = self.ty(ty);
                self.out.line(&match t {
                    Target::Hlsl => format!("static const {ty} {name} = {v};"),
                    Target::Msl => format!("constant {ty} {name} = {v};"),
                    Target::Wgsl => format!("const {name}: {ty} = {v};"),
                });
            }
            ItemKind::Struct { name, fields } => self.struct_decl(name, fields, false)?,
            ItemKind::Private { ty, name } => match t {
                Target::Hlsl => self.out.line(&format!("static {} {name};", self.ty(ty))),
                Target::Wgsl => self.out.line(&format!("var<private> {name}: {};", self.ty(ty))),
                Target::Msl => {
                    // (a comment line that counts as code, so the comments
                    // before it stay)
                    self.out.line(&format!("// `{} {name}`: Metal has no global variables, so this is a local of the", self.ty(ty)));
                    self.out.line("// entry point, given by reference to the functions that need it.");
                    self.out.text.push_str(KEEP);
                }
            },
            ItemKind::Push { block, name, fields } => match t {
                Target::Hlsl => {
                    self.out.raw("#ifdef VULKAN_CHECK");
                    self.out.raw(&format!("[[vk::push_constant]] cbuffer {block} {{"));
                    self.out.raw("#else");
                    self.out.raw(&format!("cbuffer {block} : register(b0) {{"));
                    self.out.raw("#endif");
                    self.fields(fields, false);
                    self.out.line("};");
                }
                Target::Msl => self.struct_decl(block, fields, false)?,
                Target::Wgsl => {
                    self.struct_decl(block, fields, false)?;
                    let (g, b) = self.cfg.wgsl_push;
                    self.out.line(&format!("@group({g}) @binding({b}) var<uniform> {name}: {block};"));
                }
            },
            ItemKind::Uniform { set, binding, block, name, fields } => {
                self.struct_decl(block, fields, true)?;
                match t {
                    Target::Hlsl => {
                        // a struct in a constant buffer: read as `name.field`, as in GLSL
                        self.vulkan_binding(*set, *binding);
                        self.out.line(&format!("cbuffer {block}Buffer : register(b{}) {{", self.register(name, *set)));
                        self.out.indent += 1;
                        self.out.line(&format!("{block} {name};"));
                        self.out.indent -= 1;
                        self.out.line("};");
                    }
                    // a parameter of the entry point
                    Target::Msl => {}
                    Target::Wgsl => self.out.line(&format!("@group({set}) @binding({binding}) var<uniform> {name}: {block};")),
                }
            }
            ItemKind::Storage { set, binding, elem, name, .. } => match t {
                Target::Hlsl => {
                    self.vulkan_binding(*set, *binding);
                    self.out.line(&format!("StructuredBuffer<{elem}> {name} : register(t{});", self.register(name, *set)));
                }
                Target::Msl => {}
                Target::Wgsl => self.out.line(&format!("@group({set}) @binding({binding}) var<storage, read> {name}: array<{elem}>;")),
            },
            ItemKind::Texture { set, binding, name } => {
                let sampled = self.sampled(name);
                match t {
                    Target::Hlsl => {
                        self.vulkan_binding(*set, *binding);
                        self.out.line(&format!("Texture2D {name} : register(t{});", self.register(name, *set)));
                    }
                    // a parameter of the entry point
                    Target::Msl => {}
                    Target::Wgsl => self.out.line(&format!("@group({set}) @binding({binding}) var {name}: texture_2d<f32>;")),
                }
                if t != Target::Msl {
                    self.out.trail(&item.notes.trail);
                }
                if self.own_samplers.contains(name) {
                    let sampler = sampler_of(name);
                    match t {
                        Target::Hlsl => {
                            self.vulkan_binding(*set, *binding);
                            self.out.line(&format!("SamplerState {sampler} : register(s{});", self.register(name, *set)));
                        }
                        Target::Msl => {}
                        Target::Wgsl => self.out.line(&format!("@group({set}) @binding({}) var {sampler}: sampler;", binding + self.cfg.wgsl_sampler_shift)),
                    }
                }
                if sampled {
                    self.out.line(&format!("// The linear sampler of {name} (textureLod, textureGrad). In Vulkan it comes with the texture."));
                    match t {
                        Target::Hlsl => {
                            self.vulkan_binding(*set, *binding);
                            self.out.line(&format!("SamplerState {SAMPLER} : register(s0);"));
                        }
                        Target::Msl => self.out.line(&format!("constexpr sampler {SAMPLER}(filter::linear, mip_filter::linear, address::clamp_to_edge);")),
                        Target::Wgsl => self.out.line(&format!("@group({set}) @binding({}) var {SAMPLER}: sampler;", binding + 1)),
                    }
                }
                return Ok(());
            }
            ItemKind::Input { .. } => {
                if !self.inputs_done {
                    self.inputs_done = true;
                    self.inputs()?;
                }
                return Ok(());
            }
            ItemKind::Output { .. } => {
                if !self.outputs_done {
                    self.outputs_done = true;
                    self.outputs()?;
                }
                return Ok(());
            }
            ItemKind::Function { ret, name, params, body } => {
                self.function(ret, name, params, body)?;
                return Ok(());
            }
        }
        self.out.trail(&item.notes.trail);
        Ok(())
    }

    /// One interface field, wrapped in its `#ifdef`s.
    fn field_line(&mut self, v: &Var, line: String) -> R<()> {
        let mut opened: Vec<String> = Vec::new();
        for (name, negate) in &v.conds {
            if self.t == Target::Wgsl && !self.cfg.wgsl_variants.contains(&name.as_str()) {
                if !*negate {
                    for n in opened.iter().rev() {
                        self.cond_close(n);
                    }
                    return Ok(());
                }
                continue;
            }
            self.cond_open(name, *negate)?;
            opened.push(name.clone());
        }
        self.out.line(&line);
        self.out.trail(v.trail);
        for n in opened.iter().rev() {
            self.cond_close(n);
        }
        Ok(())
    }

    fn inputs(&mut self) -> R<()> {
        let vars = interface(&self.c.module, false);
        let (t, fragment) = (self.t, self.fragment());
        match (t, fragment) {
            (Target::Hlsl, _) => {
                self.out.line(if fragment { "struct PsIn {" } else { "struct VsIn {" });
                self.out.indent += 1;
                for v in &vars {
                    let flat = if v.flat { "nointerpolation " } else { "" };
                    self.field_line(v, format!("{flat}{} {} : {};", self.ty(v.ty), v.name, semantic(v.name)))?;
                }
                if fragment {
                    self.out.line("float4 position : SV_Position;");
                    if self.uses_builtin("gl_FrontFacing") {
                        self.out.line("bool front_facing : SV_IsFrontFace;");
                    }
                } else if self.uses_builtin("gl_VertexIndex") {
                    self.out.line("uint vertex_index : SV_VertexID;");
                }
                self.out.indent -= 1;
                self.out.line("};");
                if fragment {
                    self.out.blank();
                    self.out.line("// The inputs as globals, as in GLSL. Set by `main`.");
                    for v in &vars {
                        self.out.line(&format!("static {} {};", self.ty(v.ty), v.name));
                    }
                }
            }
            (Target::Msl, false) => {
                self.out.line("// One instance of the instance buffer: the vertex shader reads it itself (no vertex attributes).");
                for line in self.cfg.msl_instance.lines() {
                    self.out.line(line);
                }
            }
            (Target::Msl, true) => {
                // When the vertex stage declared them, it is the same struct.
                let text = self.varyings_text(&vars);
                match self.seen.get("Varyings") {
                    Some(t) if *t == text => {}
                    Some(_) => return Err("MSL: the fragment inputs are not the vertex outputs".into()),
                    None => self.varyings(&vars)?,
                }
            }
            (Target::Wgsl, false) => {
                self.out.line("struct Instance {");
                self.out.indent += 1;
                if self.uses_builtin("gl_VertexIndex") {
                    self.out.line("@builtin(vertex_index) vertex_index: u32,");
                }
                for v in &vars {
                    self.field_line(v, format!("@location({}) {}: {},", v.location, v.name, self.ty(v.ty)))?;
                }
                self.out.indent -= 1;
                self.out.line("}");
            }
            (Target::Wgsl, true) => {
                self.varyings(&vars)?;
                self.out.blank();
                self.out.line("// The inputs as globals, as in GLSL. Set by `main`.");
                for v in &vars {
                    self.out.line(&format!("var<private> {}: {};", v.name, self.ty(v.ty)));
                }
            }
        }
        Ok(())
    }

    fn varyings_text(&self, vars: &[Var]) -> String {
        vars.iter().map(|v| format!("{} {:?} {} {}", v.location, v.ty, v.name, v.flat)).collect::<Vec<_>>().join(";")
    }

    /// MSL and WGSL: the struct between the stages.
    fn varyings(&mut self, vars: &[Var]) -> R<()> {
        self.out.line("struct Varyings {");
        self.out.indent += 1;
        if self.t == Target::Wgsl {
            self.out.line("@builtin(position) position: vec4f,");
            if self.fragment() && self.uses_builtin("gl_FrontFacing") {
                self.out.line("@builtin(front_facing) front_facing: bool,");
            }
        } else {
            self.out.line("float4 position [[position]];");
        }
        for v in vars {
            let line = match (self.t, v.flat) {
                (Target::Wgsl, true) => format!("@location({}) @interpolate(flat) {}: {},", v.location, v.name, self.ty(v.ty)),
                (Target::Wgsl, false) => format!("@location({}) {}: {},", v.location, v.name, self.ty(v.ty)),
                (_, true) => format!("{} {} [[flat]];", self.ty(v.ty), v.name),
                (_, false) => format!("{} {};", self.ty(v.ty), v.name),
            };
            self.field_line(v, line)?;
        }
        self.out.indent -= 1;
        self.out.line(if self.t == Target::Wgsl { "}" } else { "};" });
        Ok(())
    }

    fn outputs(&mut self) -> R<()> {
        let vars = interface(&self.c.module, true);
        let (t, fragment) = (self.t, self.fragment());
        match (t, fragment) {
            (Target::Hlsl, false) => {
                self.out.line("struct VsOut {");
                self.out.indent += 1;
                for v in &vars {
                    let flat = if v.flat { "nointerpolation " } else { "" };
                    self.field_line(v, format!("{flat}{} {} : {};", self.ty(v.ty), v.name, semantic(v.name)))?;
                }
                self.out.line("float4 position : SV_Position;");
                self.out.indent -= 1;
                self.out.line("};");
            }
            (Target::Hlsl, true) => {
                self.out.line("struct PsOut {");
                self.out.indent += 1;
                for v in &vars {
                    self.field_line(v, format!("{} {} : SV_Target{};", self.ty(v.ty), v.name, v.location + v.index))?;
                }
                self.out.indent -= 1;
                self.out.line("};");
            }
            (Target::Msl, false) => {
                let text = self.varyings_text(&vars);
                self.seen.insert("Varyings".into(), text);
                self.varyings(&vars)?;
            }
            (Target::Msl, true) => {
                self.out.line("struct FragmentOut {");
                self.out.indent += 1;
                for v in &vars {
                    self.field_line(v, format!("{} {} [[color({}), index({})]];", self.ty(v.ty), v.name, v.location, v.index))?;
                }
                self.out.indent -= 1;
                self.out.line("};");
            }
            (Target::Wgsl, false) => self.varyings(&vars)?,
            // the one output is a local of main (see `wgsl_output`)
            (Target::Wgsl, true) => {
                self.wgsl_output()?;
            }
        }
        Ok(())
    }

    fn param(&self, p: &Param) -> R<String> {
        Ok(match (self.t, p.out) {
            (Target::Wgsl, true) => return Err(format!("WGSL: the `out` parameter {} is not supported", p.name)),
            (Target::Wgsl, false) => format!("{}: {}", p.name, self.ty(&p.ty)),
            (Target::Hlsl, true) => format!("out {} {}", self.ty(&p.ty), p.name),
            (Target::Msl, true) => format!("thread {}& {}", self.ty(&p.ty), p.name),
            _ => format!("{} {}", self.ty(&p.ty), p.name),
        })
    }

    /// MSL: the parameter for the global `g` (see `msl_extra`).
    fn msl_param(&self, g: &str) -> R<String> {
        if g == "in" {
            return Ok("Varyings in".into());
        }
        let global = self.c.global(g).ok_or(format!("unknown global {g}"))?;
        Ok(match global.kind {
            GlobalKind::Texture if self.own_samplers.contains(g) => format!("texture2d<float> {g}, sampler {}", sampler_of(g)),
            GlobalKind::Texture => format!("texture2d<float> {g}"),
            GlobalKind::Storage => match &global.ty {
                Type::Array(e) => format!("const device {}* {g}", self.ty(e)),
                _ => return Err("a buffer that is not an array".into()),
            },
            // as the entry point has it: a reference to constant memory
            GlobalKind::Push | GlobalKind::Uniform => format!("constant {}& {g}", self.ty(&global.ty)),
            GlobalKind::Private => format!("thread {}& {g}", self.ty(&global.ty)),
            _ => return Err(format!("{g} cannot be a parameter")),
        })
    }

    fn function(&mut self, ret: &Type, name: &str, params: &[Param], body: &Block) -> R<()> {
        self.in_main = name == "main";
        self.assigned = self.c.fns[name].assigned.clone();
        if self.in_main {
            return self.entry(body);
        }
        let mut list = Vec::new();
        if self.t == Target::Msl {
            for g in &self.extra[name] {
                list.push(self.msl_param(g)?);
            }
        }
        for p in params {
            list.push(self.param(p)?);
        }
        let list = list.join(", ");
        let ret_s = self.ty(ret);
        self.out.line(&match self.t {
            Target::Hlsl => format!("{ret_s} {name}({list}) {{"),
            Target::Msl => format!("static {ret_s} {name}({list}) {{"),
            Target::Wgsl if *ret == Type::Void => format!("fn {name}({list}) {{"),
            Target::Wgsl => format!("fn {name}({list}) -> {ret_s} {{"),
        });
        self.block_body(body)?;
        self.out.line("}");
        Ok(())
    }

    /// Opens a list of `#ifdef`s (MSL entry parameters and locals).
    fn with_conds(&mut self, conds: &[Condition], f: &mut dyn FnMut(&mut Self) -> R<()>) -> R<()> {
        for (name, negate) in conds {
            self.cond_open(name, *negate)?;
        }
        f(self)?;
        for (name, _) in conds.iter().rev() {
            self.cond_close(name);
        }
        Ok(())
    }

    fn entry(&mut self, body: &Block) -> R<()> {
        let fragment = self.fragment();
        let inputs: Vec<String> = interface(&self.c.module, false).iter().map(|v| v.name.to_string()).collect();
        match (self.t, fragment) {
            (Target::Hlsl, false) => {
                self.out.line("VsOut main(VsIn input) {");
                self.out.indent += 1;
                self.out.line("VsOut output;");
            }
            (Target::Hlsl, true) => {
                self.out.line("PsOut main(PsIn input) {");
                self.out.indent += 1;
                for v in &inputs {
                    self.out.line(&format!("{v} = input.{v};"));
                }
                self.out.line("PsOut output;");
            }
            (Target::Wgsl, false) => {
                self.out.line("@vertex");
                self.out.line("fn main(in: Instance) -> Varyings {");
                self.out.indent += 1;
                self.out.line("var out: Varyings;");
            }
            (Target::Wgsl, true) => {
                let output = self.wgsl_output()?.to_string();
                let ty = self.ty(&self.c.globals[&output].ty);
                self.out.line("@fragment");
                self.out.line(&format!("fn main(in: Varyings) -> @location(0) {ty} {{"));
                self.out.indent += 1;
                for v in &inputs {
                    self.out.line(&format!("{v} = in.{v};"));
                }
                self.out.line(&format!("var {output}: {ty};"));
            }
            (Target::Msl, _) => self.msl_entry(!inputs.is_empty())?,
        }
        self.stmts(&body.stmts)?;
        self.out.comments(&body.close);
        if !matches!(body.stmts.last().map(|s| &s.kind), Some(StmtKind::Return(_))) {
            let r = self.main_result()?;
            self.out.line(&format!("return {r};"));
        }
        self.out.indent -= 1;
        self.out.line("}");
        Ok(())
    }

    fn msl_entry(&mut self, has_inputs: bool) -> R<()> {
        let fragment = self.fragment();
        let name = format!("{}_{}", self.stem, if fragment { "fragment" } else { "vertex" });
        // (parameter, conditions)
        let mut params: Vec<(String, Vec<Condition>)> = Vec::new();
        let buffer = |g: &str| self.cfg.msl_buffers.iter().find(|(n, _)| *n == g).map(|(_, i)| *i).ok_or(format!("MSL: no buffer index for {g} (see Config::msl_buffers)"));
        if fragment {
            params.push(("Varyings in [[stage_in]]".into(), Vec::new()));
            if self.uses_builtin("gl_FrontFacing") {
                params.push(("bool front_facing [[front_facing]]".into(), Vec::new()));
            }
        } else {
            if self.uses_builtin("gl_VertexIndex") {
                params.push(("uint vertex_id [[vertex_id]]".into(), Vec::new()));
            }
            if has_inputs {
                params.push(("uint instance_id [[instance_id]]".into(), Vec::new()));
                params.push((format!("const device Instance* instances [[buffer({})]]", buffer("instances")?), Vec::new()));
            }
        }
        let mut textures = 0;
        let mut locals = Vec::new();
        for (item, conds) in self.c.module.flat_items() {
            match &item.kind {
                ItemKind::Texture { name, .. } => {
                    params.push((format!("texture2d<float> {name} [[texture({textures})]]"), conds.clone()));
                    if self.own_samplers.contains(name) {
                        params.push((format!("sampler {} [[sampler({textures})]]", sampler_of(name)), conds));
                    }
                    textures += 1;
                }
                ItemKind::Uniform { name, block, .. } => params.push((format!("constant {block}& {name} [[buffer({})]]", buffer(name)?), conds)),
                ItemKind::Storage { name, elem, .. } => params.push((format!("const device {elem}* {name} [[buffer({})]]", buffer(name)?), conds)),
                ItemKind::Push { name, block, .. } => params.push((format!("constant {block}& {name} [[buffer({})]]", buffer(name)?), conds)),
                ItemKind::Private { name, ty } if self.extra["main"].contains(name) => locals.push((format!("{} {name};", self.ty(ty)), conds)),
                _ => {}
            }
        }
        let ret = if fragment { "FragmentOut" } else { "Varyings" };
        let stage = if fragment { "fragment" } else { "vertex" };
        self.out.line(&format!("{stage} {ret} {name}("));
        self.out.indent += 2;
        // Every parameter after the first starts with its comma, so one in
        // an #ifdef can be left out.
        for (i, (p, conds)) in params.iter().enumerate() {
            if i == 0 && !conds.is_empty() {
                return Err("MSL: the first entry parameter cannot be in an #ifdef".into());
            }
            let line = if i == 0 { p.clone() } else { format!(", {p}") };
            self.with_conds(conds, &mut |e| {
                e.out.line(&line);
                Ok(())
            })?;
        }
        self.out.indent -= 2;
        self.out.line(") {");
        self.out.indent += 1;
        if !fragment && has_inputs {
            self.out.line("Instance in = instances[instance_id];");
        }
        self.out.line(&format!("{ret} out;"));
        for (local, conds) in locals {
            self.with_conds(&conds, &mut |e| {
                e.out.line(&local);
                Ok(())
            })?;
        }
        Ok(())
    }
}
