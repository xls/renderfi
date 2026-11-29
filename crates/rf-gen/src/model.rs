//! The one model of the spec that every emitter reads.
//!
//! The spec says what each C declaration is; the model says what it means
//! to a binding, once, so the emitters do not each guess it again:
//!
//! - [`PRIMS`]: every C primitive with its name in each language (the
//!   only type table);
//! - [`Ty`]: what a type name is (a number, a bool, an enum, flags, a
//!   handle with its owner, a struct, a callback);
//! - [`Shape`]: what a parameter is together with its partners (a string
//!   and its length, an array and its count, a callback and its user data,
//!   the two-call idiom, a string, bytes or one value given back);
//! - [`FieldShape`]: the same for struct fields (a string and its length,
//!   an array and its count, a fixed array, a nested struct);
//! - the marks: who frees a handle, how long a result lives, what can be
//!   NULL, what may be RF_EMPTY, callback threads, async answers;
//! - the groups: the objects of the bindings (`ui`, `ui.styles`, `node`,
//!   `node.tree`, `window`), which functions are methods of each and by
//!   what name ([`Model::members`], [`Model::method`]).
//!
//! An emitter maps shapes and types to its language and decides what it
//! can wrap. To add a language, see docs/guide/scripting.md.

use crate::spec::{Async, Dir, Enum, Field, Func, Group, Handle, Item, Life, Own, Param, Spec, Struct};
use std::collections::HashMap;

/// A C primitive type and its name in each language.
#[derive(Debug)]
pub struct Prim {
    pub c: &'static str,
    /// Rust (`std::ffi` names for `void` and `char`).
    pub rust: &'static str,
    /// Python ctypes.
    pub ctypes: &'static str,
    /// Swift, as Swift imports the C header.
    pub swift: &'static str,
    /// AngelScript ("" for `void` and `char`, which scripts never see alone).
    pub script: &'static str,
    /// AngelScript's generic call accessor suffix (`GetArgDWord`).
    pub as_sfx: &'static str,
    /// The C++ type that holds the script value.
    pub as_store: &'static str,
    /// Size in bytes (64-bit target); also the alignment.
    pub size: usize,
}

macro_rules! prim_row {
    ($c:expr, $rust:expr, $ctypes:expr, $swift:expr, $script:expr, $as_sfx:expr, $as_store:expr, $size:expr) => {
        Prim { c: $c, rust: $rust, ctypes: $ctypes, swift: $swift, script: $script, as_sfx: $as_sfx, as_store: $as_store, size: $size }
    };
}

/// Every C primitive the spec may use.
pub const PRIMS: &[Prim] = &[
    prim_row!("void", "c_void", "None", "Void", "", "", "", 0),
    prim_row!("char", "c_char", "ctypes.c_char", "CChar", "", "", "", 1),
    prim_row!("float", "f32", "ctypes.c_float", "Float", "float", "Float", "float", 4),
    prim_row!("double", "f64", "ctypes.c_double", "Double", "double", "Double", "double", 8),
    prim_row!("size_t", "usize", "ctypes.c_size_t", "Int", "uint64", "QWord", "uint64_t", 8),
    prim_row!("int8_t", "i8", "ctypes.c_int8", "Int8", "int8", "Byte", "int8_t", 1),
    prim_row!("uint8_t", "u8", "ctypes.c_uint8", "UInt8", "uint8", "Byte", "uint8_t", 1),
    prim_row!("int16_t", "i16", "ctypes.c_int16", "Int16", "int16", "Word", "int16_t", 2),
    prim_row!("uint16_t", "u16", "ctypes.c_uint16", "UInt16", "uint16", "Word", "uint16_t", 2),
    prim_row!("int32_t", "i32", "ctypes.c_int32", "Int32", "int", "DWord", "int32_t", 4),
    prim_row!("uint32_t", "u32", "ctypes.c_uint32", "UInt32", "uint", "DWord", "uint32_t", 4),
    prim_row!("int64_t", "i64", "ctypes.c_int64", "Int64", "int64", "QWord", "int64_t", 8),
    prim_row!("uint64_t", "u64", "ctypes.c_uint64", "UInt64", "uint64", "QWord", "uint64_t", 8),
];

/// The primitive named `c`.
pub fn prim(c: &str) -> Option<&'static Prim> {
    PRIMS.iter().find(|p| p.c == c)
}

/// What a type name is.
#[derive(Debug, Clone, Copy)]
pub enum Ty<'a> {
    Prim(&'static Prim),
    /// `RfBool32`: 0 or 1 in a uint32_t.
    Bool,
    /// Another typedef of a number (`RfAtom`).
    Typedef(&'static Prim),
    Enum(&'a Enum),
    Flags(&'a Enum),
    Handle(&'a Handle),
    Struct(&'a Struct),
    Callback(&'a Func),
    Unknown,
}

/// The count of an array: another parameter (or field), or a fixed number (`len=6`).
#[derive(Debug, Clone, Copy)]
pub enum Count<'a> {
    Param(&'a Param),
    Fixed(u32),
}

/// What one parameter is, with its partners. Every parameter of a function
/// has one shape; the partners (lengths, counts, user data) are
/// [`Shape::Partner`] and point at the parameter they belong to.
#[derive(Debug, Clone, Copy)]
pub enum Shape<'a> {
    /// The length, count or user data that the parameter at index `of` fills.
    Partner { of: usize },
    /// `in const char* s len=sLength` + `in size_t sLength`: a string.
    StrIn { len: &'a Param },
    /// `in const T* p len=n`: an array of n values.
    ArrayIn { elem: Ty<'a>, count: Count<'a> },
    /// `in const T* p` of a struct (no len=).
    StructIn(&'a Struct),
    /// Another in pointer (`void*`, a pointer without len=).
    PtrIn,
    /// A value: a number, bool, enum, flags, typedef or handle.
    Value(Ty<'a>),
    /// A callback and its user data (the next `void* ...userData`).
    Callback { cb: &'a Func, user_data: &'a Param },
    /// A callback `void (void*)` that frees the user data of the callback before it.
    FreeCallback,
    /// `out const char** p len=n` + `out size_t* n`: a string given back.
    StrOut { len: &'a Param },
    /// `out const uint8_t** p len=n` (or `void**`) + `out size_t* n`: bytes given back.
    BytesOut { len: &'a Param },
    /// `out void** p`: a pointer given back.
    PtrOut,
    /// `out T* p`: one value given back.
    ValueOut(Ty<'a>),
    /// `inout uint32_t* n` + `out T* p len=n`: the two-call idiom (this is
    /// the array; the count before it is its partner).
    TwoCall { elem: Ty<'a>, count: &'a Param },
    /// `out T* p len=n` with an in count: an array the caller sizes.
    ArrayOut { elem: Ty<'a>, count: Count<'a> },
    /// Anything else (an inout value).
    Other,
}

/// One parameter of a function and its shape.
#[derive(Debug, Clone, Copy)]
pub struct Arg<'a> {
    pub p: &'a Param,
    pub index: usize,
    pub shape: Shape<'a>,
}

/// What a struct field is, with its partners.
#[derive(Debug, Clone, Copy)]
pub enum FieldShape<'a> {
    /// `sType` / `pNext` of an extensible struct: set by the binding.
    Header,
    /// The length or count of another field.
    Partner,
    /// `const char* x` + `size_t xLength`.
    Str { len: &'a Field },
    /// `const char* x` that its doc says is NUL terminated.
    CStr,
    /// `const T* p len=n`: an array of n values.
    Array { elem: Ty<'a>, count: &'a Field },
    /// `T x[N]`.
    Fixed { elem: Ty<'a>, n: u32 },
    /// A struct inside the struct.
    Nested(&'a Struct),
    /// A value: a number, bool, enum, flags, typedef or handle.
    Value,
    /// A callback (in a table of callbacks).
    Callback,
    /// Another pointer (`void*`, a pointer without len=).
    Ptr,
}

pub struct Model<'a> {
    pub spec: &'a Spec,
    types: HashMap<&'a str, Ty<'a>>,
}

impl<'a> Model<'a> {
    pub fn new(spec: &'a Spec) -> Model<'a> {
        let mut types: HashMap<&'a str, Ty<'a>> = HashMap::new();
        for p in PRIMS {
            types.insert(p.c, Ty::Prim(p));
        }
        for item in &spec.items {
            match item {
                Item::Typedef { name, .. } if name == "RfBool32" => {
                    types.insert(name, Ty::Bool);
                }
                Item::Typedef { name, ty, .. } => {
                    types.insert(name, prim(&ty.base).map_or(Ty::Unknown, Ty::Typedef));
                }
                Item::Handle(h) => {
                    types.insert(&h.name, Ty::Handle(h));
                }
                Item::Enum(e) => {
                    types.insert(&e.name, if e.is_flags { Ty::Flags(e) } else { Ty::Enum(e) });
                }
                Item::Struct(s) => {
                    types.insert(&s.name, Ty::Struct(s));
                }
                Item::Callback(f) => {
                    types.insert(&f.name, Ty::Callback(f));
                }
                Item::Fn(_) | Item::Type(_) | Item::Group(_) => {}
            }
        }
        Model { spec, types }
    }

    /// What the type name `base` is.
    pub fn ty(&self, base: &str) -> Ty<'a> {
        self.types.get(base).copied().unwrap_or(Ty::Unknown)
    }

    pub fn handle(&self, base: &str) -> Option<&'a Handle> {
        match self.ty(base) {
            Ty::Handle(h) => Some(h),
            _ => None,
        }
    }

    pub fn dispatchable(&self, base: &str) -> bool {
        self.handle(base).is_some_and(|h| h.dispatchable)
    }

    pub fn struct_(&self, base: &str) -> Option<&'a Struct> {
        match self.ty(base) {
            Ty::Struct(s) => Some(s),
            _ => None,
        }
    }

    pub fn callback(&self, base: &str) -> Option<&'a Func> {
        match self.ty(base) {
            Ty::Callback(f) => Some(f),
            _ => None,
        }
    }

    /// The handle a function takes first by value (it is a method of it).
    pub fn receiver(&self, f: &Func) -> Option<&'a Handle> {
        f.params.first().filter(|p| p.ty.ptr == 0).and_then(|p| self.handle(&p.ty.base))
    }

    /// The function that frees a handle the caller owns (`own=caller destroy=`).
    pub fn destroy_of(&self, handle: &str) -> Option<&'a str> {
        self.handle(handle).filter(|h| h.own == Own::Caller).and_then(|h| h.destroy.as_deref())
    }

    /// The functions with an `async=` mark.
    pub fn async_fns(&self) -> impl Iterator<Item = (&'a Func, &'a Async)> {
        self.spec.funcs().filter_map(|f| f.asyncop.as_ref().map(|a| (f, a)))
    }

    /// A free callback: `void (void* userData)`.
    pub fn is_free_callback(&self, cb: &Func) -> bool {
        cb.ret.is_void() && cb.params.len() == 1 && is_void_ptr(&cb.params[0])
    }

    /// The shape of every parameter of `f`, in order.
    pub fn args(&self, f: &'a Func) -> Vec<Arg<'a>> {
        let ps = &f.params;
        let find = |n: &str| ps.iter().position(|q| q.name == n);
        let mut shapes: Vec<Option<Shape<'a>>> = vec![None; ps.len()];
        let mut user_data_seen = false;
        for (i, p) in ps.iter().enumerate() {
            if shapes[i].is_some() {
                continue;
            }
            let ty = self.ty(&p.ty.base);
            let count = |l: &str| match find(l) {
                Some(j) => Some(Count::Param(&ps[j])),
                None => l.parse().ok().map(Count::Fixed),
            };
            let shape = match (p.dir, p.ty.ptr) {
                (Dir::In, 1) if p.ty.base == "char" => match p.len.as_deref().and_then(find) {
                    Some(j) => {
                        shapes[j] = Some(Shape::Partner { of: i });
                        Shape::StrIn { len: &ps[j] }
                    }
                    None => Shape::PtrIn,
                },
                (Dir::In, 1) if p.len.is_some() => match count(p.len.as_deref().unwrap()) {
                    Some(c) => {
                        if let Count::Param(q) = c {
                            let j = find(&q.name).unwrap();
                            if q.dir == Dir::In {
                                shapes[j].get_or_insert(Shape::Partner { of: i });
                            }
                        }
                        Shape::ArrayIn { elem: ty, count: c }
                    }
                    None => Shape::PtrIn,
                },
                (Dir::In, 1) => match ty {
                    Ty::Struct(s) => Shape::StructIn(s),
                    _ => Shape::PtrIn,
                },
                (Dir::In, 0) => match ty {
                    Ty::Callback(cb) if self.is_free_callback(cb) && user_data_seen => Shape::FreeCallback,
                    Ty::Callback(cb) => match ps[i + 1..].iter().position(is_user_data) {
                        Some(k) => {
                            shapes[i + 1 + k] = Some(Shape::Partner { of: i });
                            user_data_seen = true;
                            Shape::Callback { cb, user_data: &ps[i + 1 + k] }
                        }
                        None => Shape::Value(ty),
                    },
                    _ => Shape::Value(ty),
                },
                (Dir::Out, 2) if p.ty.base == "char" || p.ty.base == "uint8_t" || p.ty.base == "void" => {
                    match p.len.as_deref().and_then(find).filter(|&j| ps[j].dir == Dir::Out) {
                        Some(j) => {
                            shapes[j] = Some(Shape::Partner { of: i });
                            if p.ty.base == "char" { Shape::StrOut { len: &ps[j] } } else { Shape::BytesOut { len: &ps[j] } }
                        }
                        None if p.ty.base == "void" => Shape::PtrOut,
                        None => Shape::Other,
                    }
                }
                (Dir::Out, 1) if p.len.is_some() => match p.len.as_deref().and_then(find) {
                    Some(j) if ps[j].dir == Dir::InOut => {
                        shapes[j] = Some(Shape::Partner { of: i });
                        Shape::TwoCall { elem: ty, count: &ps[j] }
                    }
                    _ => match count(p.len.as_deref().unwrap()) {
                        Some(c) => Shape::ArrayOut { elem: ty, count: c },
                        None => Shape::Other,
                    },
                },
                (Dir::Out, 1) => Shape::ValueOut(ty),
                _ => Shape::Other,
            };
            shapes[i] = Some(shape);
        }
        ps.iter().enumerate().map(|(index, p)| Arg { p, index, shape: shapes[index].unwrap_or(Shape::Other) }).collect()
    }

    /// The shape of every field of `s`, in order.
    pub fn fields(&self, s: &'a Struct) -> Vec<FieldShape<'a>> {
        let fs = &s.fields;
        let mut shapes: Vec<Option<FieldShape<'a>>> = vec![None; fs.len()];
        for (i, f) in fs.iter().enumerate() {
            if shapes[i].is_some() {
                continue;
            }
            let ty = self.ty(&f.ty.base);
            let shape = if s.stype.is_some() && i < 2 && (f.name == "sType" || f.name == "pNext") {
                FieldShape::Header
            } else if let Some(n) = f.array {
                FieldShape::Fixed { elem: ty, n }
            } else if f.ty.ptr == 0 {
                match ty {
                    Ty::Struct(n) => FieldShape::Nested(n),
                    Ty::Callback(_) => FieldShape::Callback,
                    _ => FieldShape::Value,
                }
            } else if f.ty.ptr == 1 && f.ty.base == "char" {
                let len = format!("{}Length", f.name);
                match fs.get(i + 1).filter(|n| n.name == len && n.ty.base == "size_t" && n.ty.ptr == 0) {
                    Some(l) => {
                        shapes[i + 1] = Some(FieldShape::Partner);
                        FieldShape::Str { len: l }
                    }
                    None => FieldShape::CStr,
                }
            } else if f.ty.ptr == 1
                && let Some(c) = f.len.as_deref().and_then(|l| fs.iter().position(|g| g.name == l))
            {
                shapes[c].get_or_insert(FieldShape::Partner);
                FieldShape::Array { elem: ty, count: &fs[c] }
            } else {
                FieldShape::Ptr
            };
            shapes[i] = Some(shape);
        }
        shapes.into_iter().map(|s| s.unwrap_or(FieldShape::Ptr)).collect()
    }

    /// The string fields of a struct (`const char* x` + `size_t xLength`).
    pub fn string_fields(&self, s: &'a Struct) -> Vec<&'a Field> {
        self.fields(s).iter().zip(&s.fields).filter(|(sh, _)| matches!(sh, FieldShape::Str { .. })).map(|(_, f)| f).collect()
    }

    /// The lifetime of what an out parameter gives back, as words for docs.
    pub fn life_text(p: &Param) -> Option<String> {
        match (p.life, &p.destroy) {
            (_, Some(d)) => Some(format!("owned by the caller: free it with {d}")),
            (Some(Life::Next), _) => Some("valid until the next call of this function".into()),
            (Some(Life::Callback), _) => Some("valid until the callback returns".into()),
            (Some(Life::Change), _) => Some("valid until what it describes changes".into()),
            (Some(Life::Context), _) => Some("valid as long as the context".into()),
            (Some(Life::Static), _) => Some("valid as long as the process".into()),
            (Some(Life::Borrowed), _) => Some("lent: someone else frees it".into()),
            (None, None) => None,
        }
    }
}

/// How a method of a group passes what it is called on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recv {
    /// The root's handle is the first parameter (`ui`, `window`, `painter`).
    Handle,
    /// A `node` group: the context, then the node (`rfSetProperty(ctx, node, ...)`).
    Node,
    /// A function of a `node` group that is also a method of a context
    /// group (`also=`): the context, then node 0.
    NullNode,
    /// No handle: a free function (`trace`, `library`).
    Free,
    /// No handle, in a group with a handle: the function that makes the
    /// handle (`rfCreateContext`, `rfCreateApp`). Bindings write it as the
    /// constructor of the class.
    Create,
}

/// One method of a group.
#[derive(Debug, Clone)]
pub struct Member<'a> {
    pub f: &'a Func,
    /// The method name (`set` for rfSetStylesheet in `ui.styles`).
    pub name: String,
    pub recv: Recv,
}

/// `ui.engine.plugins` -> `UiEnginePlugins`: the class of a group in the
/// bindings (a root has a class name of its own: see the emitters).
pub fn group_class(path: &str) -> String {
    path.split('.').map(|p| p[..1].to_ascii_uppercase() + &p[1..]).collect()
}

/// `n` without the first of `words` that stands as whole words in it
/// (`LoadPlugins` without `Plugins` is `Load`), or `n` when none does or
/// nothing would be left.
fn drop_word(n: &str, words: &[String]) -> String {
    for w in words {
        let mut from = 0;
        while let Some(i) = n[from..].find(w.as_str()).map(|i| i + from) {
            let end = i + w.len();
            let starts = i == 0 || n.as_bytes()[i].is_ascii_uppercase();
            let ends = end == n.len() || n.as_bytes()[end].is_ascii_uppercase();
            if starts && ends && n.len() > w.len() {
                return format!("{}{}", &n[..i], &n[end..]);
            }
            from = i + 1;
        }
    }
    n.to_string()
}

impl<'a> Model<'a> {
    /// The group of a function: its `group=`, or for a function without one
    /// (a plugin's) the root that wraps its first handle.
    pub fn group_of(&self, f: &Func) -> Option<&'a Group> {
        match &f.group {
            Some(path) => self.spec.group(path),
            None => {
                let h = self.receiver(f)?;
                self.spec.groups().find(|g| g.parent().is_none() && g.handle.as_deref() == Some(h.name.as_str()))
            }
        }
    }

    /// The root group of a path: `ui` of `ui.engine.plugins`.
    pub fn root_of(&self, path: &str) -> Option<&'a Group> {
        self.spec.group(path.split('.').next().unwrap_or(path))
    }

    /// The handle the root of `path` wraps (`RfNode` for `node.tree`).
    pub fn group_handle(&self, path: &str) -> Option<&'a str> {
        self.root_of(path).and_then(|g| g.handle.as_deref())
    }

    /// The method name of a function in its group: its `as=`, or its name
    /// without `rf` and the group's first word that stands in it, with a
    /// small first letter (`rfLoadPlugins` in `ui.engine.plugins` -> `load`).
    pub fn method(&self, f: &Func) -> String {
        if let Some(a) = &f.alias {
            return a.clone();
        }
        let n = f.name.strip_prefix("rf").unwrap_or(&f.name);
        let words = self.group_of(f).map(|g| g.words.as_slice()).unwrap_or(&[]);
        let n = drop_word(n, words);
        let mut c = n.chars();
        c.next().map(|x| x.to_ascii_lowercase().to_string()).unwrap_or_default() + c.as_str()
    }

    /// The groups whose parent is `path`, in the order of the spec.
    pub fn children(&self, path: &str) -> Vec<&'a Group> {
        self.spec.groups().filter(|g| g.parent() == Some(path)).collect()
    }

    /// Every group below `path` (children first, then theirs), in the order of the spec.
    pub fn descendants(&self, path: &str) -> Vec<&'a Group> {
        let mut out = Vec::new();
        for c in self.children(path) {
            out.push(c);
            out.extend(self.descendants(&c.path));
        }
        out
    }

    /// The methods of a group, in the order of the spec: its functions,
    /// then the `also=` functions of node groups (with node 0).
    pub fn members(&self, path: &str) -> Vec<Member<'a>> {
        let handle = self.group_handle(path);
        let mut out: Vec<Member<'a>> = Vec::new();
        for f in self.spec.funcs() {
            if self.group_of(f).is_some_and(|g| g.path == path) {
                let recv = match (handle, self.receiver(f)) {
                    (Some("RfNode"), _) => Recv::Node,
                    (Some(_), None) => Recv::Create,
                    (Some(_), Some(_)) => Recv::Handle,
                    (None, _) => Recv::Free,
                };
                out.push(Member { f, name: self.method(f), recv });
            }
        }
        for f in self.spec.funcs().filter(|f| f.also.as_deref() == Some(path)) {
            out.push(Member { f, name: self.method(f), recv: Recv::NullNode });
        }
        out
    }

    /// How many parameters a member's receiver takes (they are not
    /// parameters of the method).
    pub fn recv_params(recv: Recv) -> usize {
        match recv {
            Recv::Handle => 1,
            Recv::Node | Recv::NullNode => 2,
            Recv::Free | Recv::Create => 0,
        }
    }
}

/// `void* ...userData`.
pub fn is_user_data(p: &Param) -> bool {
    is_void_ptr(p) && p.name.to_lowercase().ends_with("userdata")
}

fn is_void_ptr(p: &Param) -> bool {
    p.ty.base == "void" && p.ty.ptr == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_of_parameters() {
        let spec = crate::spec::parse(
            r#"api t 0.1.0
handle RfContext dispatchable own=caller destroy=rfDestroy ""
callback RfFn -> void thread=owner reenter=all ""
  in void* userData ""
end
fn rfDestroy -> void thread=owner ""
  in RfContext context ""
end
fn rfAll -> uint32_t thread=owner ""
  in RfContext context ""
  in const char* name len=nameLength ""
  in size_t nameLength ""
  in const float* pValues len=valueCount ""
  in uint32_t valueCount ""
  in RfFn callback ""
  in void* userData ""
  out const char** pText len=pLength life=next ""
  out size_t* pLength ""
  inout uint32_t* pCount ""
  out float* pItems len=pCount optional ""
  out double* pSum ""
end
"#,
        )
        .unwrap();
        let m = Model::new(&spec);
        let f = spec.func("rfAll").unwrap();
        let names: Vec<String> = m
            .args(f)
            .iter()
            .map(|a| match a.shape {
                Shape::Partner { of } => format!("partner:{of}"),
                Shape::StrIn { .. } => "str".into(),
                Shape::ArrayIn { count: Count::Param(c), .. } => format!("array:{}", c.name),
                Shape::Value(_) => "value".into(),
                Shape::Callback { user_data, .. } => format!("callback:{}", user_data.name),
                Shape::StrOut { .. } => "strout".into(),
                Shape::TwoCall { count, .. } => format!("twocall:{}", count.name),
                Shape::ValueOut(_) => "out".into(),
                s => format!("{s:?}"),
            })
            .collect();
        assert_eq!(
            names,
            ["value", "str", "partner:1", "array:valueCount", "partner:3", "callback:userData", "partner:5", "strout", "partner:7", "partner:10", "twocall:pCount", "out"]
        );
        assert_eq!(m.destroy_of("RfContext"), Some("rfDestroy"));
    }
}
