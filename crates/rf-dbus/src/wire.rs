//! The D-Bus wire format: values, signatures, and how they are laid out in
//! bytes (the "marshalling" of the D-Bus specification).
//!
//! We always write little endian. We read both byte orders, because the bus
//! passes messages on in the sender's order.

use crate::Error;

/// One D-Bus value. Containers carry the signatures of their elements, so
/// an empty array still has a type.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Byte(u8),
    Bool(bool),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    /// An object path, like `/org/a11y/atspi/accessible/root`.
    Path(String),
    /// A type signature, like `a{sv}`.
    Sig(String),
    /// A value of any type, with its signature.
    Variant(Box<Value>),
    /// An array: the element signature and the elements.
    Array(String, Vec<Value>),
    Struct(Vec<Value>),
    /// A dictionary `a{kv}`: key signature, value signature, entries.
    Dict(String, String, Vec<(Value, Value)>),
    /// A unix file descriptor index (we never send descriptors).
    Fd(u32),
}

impl Value {
    /// The signature of this value, like `i` or `a(so)`.
    pub fn signature(&self) -> String {
        let mut s = String::new();
        self.write_signature(&mut s);
        s
    }

    fn write_signature(&self, out: &mut String) {
        match self {
            Value::Byte(_) => out.push('y'),
            Value::Bool(_) => out.push('b'),
            Value::I16(_) => out.push('n'),
            Value::U16(_) => out.push('q'),
            Value::I32(_) => out.push('i'),
            Value::U32(_) => out.push('u'),
            Value::I64(_) => out.push('x'),
            Value::U64(_) => out.push('t'),
            Value::F64(_) => out.push('d'),
            Value::Str(_) => out.push('s'),
            Value::Path(_) => out.push('o'),
            Value::Sig(_) => out.push('g'),
            Value::Variant(_) => out.push('v'),
            Value::Fd(_) => out.push('h'),
            Value::Array(elem, _) => {
                out.push('a');
                out.push_str(elem);
            }
            Value::Struct(fields) => {
                out.push('(');
                for f in fields {
                    f.write_signature(out);
                }
                out.push(')');
            }
            Value::Dict(k, v, _) => {
                out.push_str("a{");
                out.push_str(k);
                out.push_str(v);
                out.push('}');
            }
        }
    }

    /// A variant holding `v`.
    pub fn variant(v: Value) -> Value {
        Value::Variant(Box::new(v))
    }

    /// A string value.
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(s.into())
    }

    /// The value inside a variant, or the value itself.
    pub fn unwrap_variant(&self) -> &Value {
        match self {
            Value::Variant(v) => v.unwrap_variant(),
            v => v,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self.unwrap_variant() {
            Value::Str(s) | Value::Path(s) | Value::Sig(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.unwrap_variant() {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Any integer type as i64.
    pub fn as_i64(&self) -> Option<i64> {
        Some(match *self.unwrap_variant() {
            Value::Byte(v) => v as i64,
            Value::I16(v) => v as i64,
            Value::U16(v) => v as i64,
            Value::I32(v) => v as i64,
            Value::U32(v) => v as i64,
            Value::I64(v) => v,
            Value::U64(v) => v as i64,
            _ => return None,
        })
    }

    /// Any number as f64.
    pub fn as_f64(&self) -> Option<f64> {
        match *self.unwrap_variant() {
            Value::F64(v) => Some(v),
            _ => self.as_i64().map(|v| v as f64),
        }
    }

    /// The fields of a struct, or the elements of an array.
    pub fn items(&self) -> &[Value] {
        match self.unwrap_variant() {
            Value::Struct(v) | Value::Array(_, v) => v,
            _ => &[],
        }
    }

    /// The value of `key` in a dictionary with string keys.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.unwrap_variant() {
            Value::Dict(_, _, entries) => entries.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Alignment of a type in bytes, from its first signature character.
fn alignment(code: u8) -> usize {
    match code {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

/// The end of the single complete type that starts at `sig[at]`.
pub fn type_end(sig: &[u8], at: usize) -> Result<usize, Error> {
    let bad = || Error::Protocol(format!("bad signature {:?}", String::from_utf8_lossy(sig)));
    let c = *sig.get(at).ok_or_else(bad)?;
    match c {
        b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g' | b'v' | b'h' => Ok(at + 1),
        b'a' => type_end(sig, at + 1),
        b'(' | b'{' => {
            let close = if c == b'(' { b')' } else { b'}' };
            let mut i = at + 1;
            while *sig.get(i).ok_or_else(bad)? != close {
                i = type_end(sig, i)?;
            }
            if i == at + 1 {
                return Err(bad());
            }
            Ok(i + 1)
        }
        _ => Err(bad()),
    }
}

/// Splits a signature into its complete types: `"sia{sv}"` gives `s`, `i`, `a{sv}`.
pub fn split_signature(sig: &str) -> Result<Vec<&str>, Error> {
    let b = sig.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let end = type_end(b, i)?;
        out.push(&sig[i..end]);
        i = end;
    }
    Ok(out)
}

/// Builds message bodies. Offsets (for alignment) count from the start of
/// the buffer, so start a new `Writer` at each 8-aligned place (a body, a
/// header).
#[derive(Default, Debug, Clone)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    pub fn pad(&mut self, align: usize) {
        while !self.buf.len().is_multiple_of(align) {
            self.buf.push(0);
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.u32(v as u32);
    }

    pub fn u16(&mut self, v: u16) {
        self.pad(2);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.pad(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }

    pub fn u64(&mut self, v: u64) {
        self.pad(8);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    /// A string or object path: length, bytes, a zero byte.
    pub fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    /// A signature: one length byte, bytes, a zero byte.
    pub fn sig(&mut self, s: &str) {
        self.buf.push(s.len() as u8);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    /// An array whose elements have alignment `elem_align`; `f` writes them.
    /// The length counts the element bytes only, not the padding before
    /// the first element.
    pub fn array(&mut self, elem_align: usize, f: impl FnOnce(&mut Writer)) {
        self.u32(0);
        let len_at = self.buf.len() - 4;
        self.pad(elem_align);
        let start = self.buf.len();
        f(self);
        let len = (self.buf.len() - start) as u32;
        self.buf[len_at..len_at + 4].copy_from_slice(&len.to_le_bytes());
    }

    /// A struct (or dict entry): aligned to 8, then the fields `f` writes.
    pub fn structure(&mut self, f: impl FnOnce(&mut Writer)) {
        self.pad(8);
        f(self);
    }

    /// Writes any value.
    pub fn value(&mut self, v: &Value) {
        match v {
            Value::Byte(x) => self.u8(*x),
            Value::Bool(x) => self.bool(*x),
            Value::I16(x) => self.u16(*x as u16),
            Value::U16(x) => self.u16(*x),
            Value::I32(x) => self.i32(*x),
            Value::U32(x) | Value::Fd(x) => self.u32(*x),
            Value::I64(x) => self.u64(*x as u64),
            Value::U64(x) => self.u64(*x),
            Value::F64(x) => self.f64(*x),
            Value::Str(s) | Value::Path(s) => self.str(s),
            Value::Sig(s) => self.sig(s),
            Value::Variant(inner) => {
                self.sig(&inner.signature());
                self.value(inner);
            }
            Value::Array(elem, items) => {
                let align = alignment(elem.as_bytes().first().copied().unwrap_or(b'y'));
                self.array(align, |w| items.iter().for_each(|i| w.value(i)));
            }
            Value::Struct(fields) => self.structure(|w| fields.iter().for_each(|f| w.value(f))),
            Value::Dict(_, _, entries) => self.array(8, |w| {
                for (k, v) in entries {
                    w.structure(|w| {
                        w.value(k);
                        w.value(v);
                    });
                }
            }),
        }
    }
}

/// Reads values from a buffer, by signature.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    big_endian: bool,
    /// How many containers (variants, arrays, structs) are open.
    depth: u32,
}

/// How deep containers can be inside each other in a message: the limit
/// of the D-Bus rules. [`Reader::value`] calls itself once per level, so
/// the sender must not choose the depth.
pub const MAX_DEPTH: u32 = 64;

impl<'a> Reader<'a> {
    /// `buf` must start at an 8-aligned place of the message.
    pub fn new(buf: &'a [u8], big_endian: bool) -> Reader<'a> {
        Reader { buf, pos: 0, big_endian, depth: 0 }
    }

    pub fn at(buf: &'a [u8], pos: usize, big_endian: bool) -> Reader<'a> {
        Reader { buf, pos, big_endian, depth: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    fn short() -> Error {
        Error::Protocol("message too short".into())
    }

    fn align(&mut self, a: usize) -> Result<(), Error> {
        let p = self.pos.next_multiple_of(a);
        if p > self.buf.len() {
            return Err(Self::short());
        }
        self.pos = p;
        Ok(())
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.align(N)?;
        let b = self.buf.get(self.pos..self.pos + N).ok_or_else(Self::short)?;
        self.pos += N;
        let mut out = [0; N];
        out.copy_from_slice(b);
        if self.big_endian {
            out.reverse();
        }
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, Error> {
        let v = *self.buf.get(self.pos).ok_or_else(Self::short)?;
        self.pos += 1;
        Ok(v)
    }

    pub fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take()?))
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take()?))
    }

    pub fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take()?))
    }

    fn bytes_then_nul(&mut self, len: usize) -> Result<String, Error> {
        let b = self.buf.get(self.pos..self.pos + len).ok_or_else(Self::short)?;
        if self.buf.get(self.pos + len) != Some(&0) {
            return Err(Error::Protocol("string without its zero byte".into()));
        }
        let s = std::str::from_utf8(b).map_err(|_| Error::Protocol("string is not UTF-8".into()))?.to_string();
        self.pos += len + 1;
        Ok(s)
    }

    pub fn str(&mut self) -> Result<String, Error> {
        let len = self.u32()? as usize;
        self.bytes_then_nul(len)
    }

    pub fn sig(&mut self) -> Result<String, Error> {
        let len = self.u8()? as usize;
        self.bytes_then_nul(len)
    }

    /// Reads one value of the complete type `sig`.
    pub fn value(&mut self, sig: &str) -> Result<Value, Error> {
        if self.depth >= MAX_DEPTH {
            return Err(Error::Protocol(format!("values are nested more than {MAX_DEPTH} deep")));
        }
        self.depth += 1;
        let v = self.value_inner(sig);
        self.depth -= 1;
        v
    }

    fn value_inner(&mut self, sig: &str) -> Result<Value, Error> {
        let b = sig.as_bytes();
        if b.is_empty() || type_end(b, 0)? != b.len() {
            return Err(Error::Protocol(format!("not one complete type: {sig:?}")));
        }
        Ok(match b[0] {
            b'y' => Value::Byte(self.u8()?),
            b'b' => Value::Bool(self.u32()? != 0),
            b'n' => Value::I16(self.u16()? as i16),
            b'q' => Value::U16(self.u16()?),
            b'i' => Value::I32(self.u32()? as i32),
            b'u' => Value::U32(self.u32()?),
            b'h' => Value::Fd(self.u32()?),
            b'x' => Value::I64(self.u64()? as i64),
            b't' => Value::U64(self.u64()?),
            b'd' => Value::F64(f64::from_bits(self.u64()?)),
            b's' => Value::Str(self.str()?),
            b'o' => Value::Path(self.str()?),
            b'g' => Value::Sig(self.sig()?),
            b'v' => {
                let s = self.sig()?;
                Value::Variant(Box::new(self.value(&s)?))
            }
            b'(' => {
                self.align(8)?;
                let inner = &sig[1..sig.len() - 1];
                let fields = split_signature(inner)?.into_iter().map(|t| self.value(t)).collect::<Result<_, _>>()?;
                Value::Struct(fields)
            }
            b'a' => {
                let elem = &sig[1..];
                let len = self.u32()? as usize;
                self.align(alignment(elem.as_bytes()[0]))?;
                let end = self.pos + len;
                if end > self.buf.len() {
                    return Err(Self::short());
                }
                if let Some(entry) = elem.strip_prefix('{') {
                    let types = split_signature(&entry[..entry.len() - 1])?;
                    if types.len() != 2 {
                        return Err(Error::Protocol(format!("bad dict entry {elem:?}")));
                    }
                    let mut entries = Vec::new();
                    while self.pos < end {
                        self.align(8)?;
                        let k = self.value(types[0])?;
                        let v = self.value(types[1])?;
                        entries.push((k, v));
                    }
                    Value::Dict(types[0].to_string(), types[1].to_string(), entries)
                } else {
                    let mut items = Vec::new();
                    while self.pos < end {
                        items.push(self.value(elem)?);
                    }
                    Value::Array(elem.to_string(), items)
                }
            }
            c => return Err(Error::Protocol(format!("unknown type code {:?}", c as char))),
        })
    }

    /// Reads all values of a signature with several complete types.
    pub fn values(&mut self, sig: &str) -> Result<Vec<Value>, Error> {
        split_signature(sig)?.into_iter().map(|t| self.value(t)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(v: &Value) -> Vec<u8> {
        let mut w = Writer::new();
        w.value(v);
        w.buf
    }

    fn round_trip(v: Value) {
        let b = bytes(&v);
        let back = Reader::new(&b, false).value(&v.signature()).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn basic_types_have_known_bytes() {
        assert_eq!(bytes(&Value::Byte(7)), [7]);
        assert_eq!(bytes(&Value::Bool(true)), [1, 0, 0, 0]);
        assert_eq!(bytes(&Value::I16(-2)), [0xfe, 0xff]);
        assert_eq!(bytes(&Value::I32(-1)), [0xff; 4]);
        assert_eq!(bytes(&Value::U32(0x0102_0304)), [4, 3, 2, 1]);
        assert_eq!(bytes(&Value::U64(1)), [1, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bytes(&Value::F64(1.0)), [0, 0, 0, 0, 0, 0, 0xf0, 0x3f]);
        assert_eq!(bytes(&Value::str("hi")), [2, 0, 0, 0, b'h', b'i', 0]);
        assert_eq!(bytes(&Value::Path("/".into())), [1, 0, 0, 0, b'/', 0]);
        assert_eq!(bytes(&Value::Sig("a{sv}".into())), [5, b'a', b'{', b's', b'v', b'}', 0]);
    }

    #[test]
    fn containers_have_known_bytes() {
        // an array of two u32
        let a = Value::Array("u".into(), vec![Value::U32(1), Value::U32(2)]);
        assert_eq!(bytes(&a), [8, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        // an array of u64: the padding after the length is not counted
        let a = Value::Array("t".into(), vec![Value::U64(5)]);
        assert_eq!(bytes(&a), [8, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]);
        // an empty array of structs still pads to 8
        let a = Value::Array("(so)".into(), vec![]);
        assert_eq!(bytes(&a), [0, 0, 0, 0, 0, 0, 0, 0]);
        // a struct after a byte starts at 8
        let mut w = Writer::new();
        w.u8(1);
        w.value(&Value::Struct(vec![Value::Byte(2), Value::U32(3)]));
        assert_eq!(w.buf, [1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        // a variant: signature then value
        assert_eq!(bytes(&Value::variant(Value::I32(9))), [1, b'i', 0, 0, 9, 0, 0, 0]);
        // a{sv} with one entry {"a": <true>}
        let d = Value::Dict("s".into(), "v".into(), vec![(Value::str("a"), Value::variant(Value::Bool(true)))]);
        #[rustfmt::skip]
        let want = [
            16, 0, 0, 0, 0, 0, 0, 0,  // length, pad to 8
            1, 0, 0, 0, b'a', 0,      // "a"
            1, b'b', 0, 0, 0, 0,      // signature "b", pad to 4
            1, 0, 0, 0,               // true
        ];
        assert_eq!(bytes(&d), want);
    }

    #[test]
    fn values_round_trip() {
        round_trip(Value::Struct(vec![Value::str("x"), Value::Path("/a/b".into())]));
        round_trip(Value::Array("(so)".into(), vec![Value::Struct(vec![Value::str(":1.2"), Value::Path("/p".into())])]));
        round_trip(Value::Dict("s".into(), "s".into(), vec![(Value::str("k"), Value::str("v")), (Value::str("k2"), Value::str(""))]));
        round_trip(Value::Struct(vec![Value::Byte(1), Value::F64(0.5), Value::I64(-3), Value::Array("y".into(), vec![Value::Byte(1)])]));
        round_trip(Value::variant(Value::Array("s".into(), vec![Value::str("a"), Value::str("bc")])));
        round_trip(Value::Array("a{sv}".into(), vec![Value::Dict("s".into(), "v".into(), vec![])]));
    }

    #[test]
    fn big_endian_reads() {
        let b = [0x01, 0x02, 0x03, 0x04];
        assert_eq!(Reader::new(&b, true).value("u").unwrap(), Value::U32(0x0102_0304));
        assert_eq!(Reader::new(&b, false).value("u").unwrap(), Value::U32(0x0403_0201));
    }

    #[test]
    fn signatures_split() {
        assert_eq!(split_signature("sia{sv}(so)v").unwrap(), ["s", "i", "a{sv}", "(so)", "v"]);
        assert_eq!(split_signature("").unwrap(), Vec::<&str>::new());
        assert!(split_signature("a").is_err());
        assert!(split_signature("(si").is_err());
        assert!(split_signature("()").is_err());
        assert_eq!(Value::Dict("s".into(), "v".into(), vec![]).signature(), "a{sv}");
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(Reader::new(&[5, 0, 0, 0, b'a'], false).value("s").is_err());
        assert!(Reader::new(&[1, 0, 0, 0, b'a', 1], false).value("s").is_err());
        assert!(Reader::new(&[100, 0, 0, 0], false).value("ay").is_err());
    }
}
