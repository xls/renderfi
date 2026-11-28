//! The bytes of saved records: one format for the append log, the
//! snapshot, the SQLite rows and IndexedDB.
//!
//! A *frame* is `[u32 length][u32 crc32][payload]` (little endian). A
//! payload holds a list of shapes (a collection and its field names) and a
//! list of writes that refer to them, so field names are written once per
//! frame, not once per record:
//!
//! ```text
//! payload = varint shapes, shape*, varint ops, op*
//! shape   = str collection, varint names, str*
//! op      = 1 varint shape, key, value*     (put: one value per name)
//!         | 2 str collection, key           (delete)
//! key     = 0 zigzag-varint | 1 str
//! value   = 0 null | 1 false | 2 true | 3 zigzag-varint | 4 f64
//!         | 5 str | 6 u32 color
//! str     = varint length, UTF-8 bytes
//! ```

use crate::model::{Key, Record};
use crate::persist::SaveOp;
use crate::StoreError;
use rf_core::Value;
use std::sync::Arc;

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC-32 (the one of zip and PNG).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

pub(crate) fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_int(out: &mut Vec<u8>, v: i64) {
    put_varint(out, ((v << 1) ^ (v >> 63)) as u64);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn put_key(out: &mut Vec<u8>, k: &Key) {
    match k {
        Key::Int(i) => {
            out.push(0);
            put_int(out, *i);
        }
        Key::Text(s) => {
            out.push(1);
            put_str(out, s);
        }
    }
}

pub(crate) fn put_value(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Bool(false) => out.push(1),
        Value::Bool(true) => out.push(2),
        Value::Int(i) => {
            out.push(3);
            put_int(out, *i);
        }
        Value::Float(f) => {
            out.push(4);
            out.extend_from_slice(&f.to_le_bytes());
        }
        Value::String(s) => {
            out.push(5);
            put_str(out, s);
        }
        Value::Color(c) => {
            out.push(6);
            out.extend_from_slice(&c.to_le_bytes());
        }
        // fields never hold other values (FieldKind::accept)
        _ => out.push(0),
    }
}

/// Reads what the functions above wrote.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("bad {what}"))
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, at: 0 }
    }

    pub(crate) fn done(&self) -> bool {
        self.at >= self.data.len()
    }

    fn byte(&mut self) -> Result<u8, StoreError> {
        let b = *self.data.get(self.at).ok_or_else(|| corrupt("length"))?;
        self.at += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], StoreError> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len()).ok_or_else(|| corrupt("length"))?;
        let s = &self.data[self.at..end];
        self.at = end;
        Ok(s)
    }

    pub(crate) fn varint(&mut self) -> Result<u64, StoreError> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            v |= ((b & 0x7F) as u64) << shift;
            if b < 0x80 {
                return Ok(v);
            }
        }
        Err(corrupt("number"))
    }

    fn int(&mut self) -> Result<i64, StoreError> {
        let u = self.varint()?;
        Ok((u >> 1) as i64 ^ -((u & 1) as i64))
    }

    pub(crate) fn str(&mut self) -> Result<&'a str, StoreError> {
        let n = self.varint()? as usize;
        std::str::from_utf8(self.bytes(n)?).map_err(|_| corrupt("text"))
    }

    pub(crate) fn key(&mut self) -> Result<Key, StoreError> {
        match self.byte()? {
            0 => Ok(Key::Int(self.int()?)),
            1 => Ok(Key::Text(self.str()?.into())),
            _ => Err(corrupt("key")),
        }
    }

    pub(crate) fn value(&mut self) -> Result<Value, StoreError> {
        Ok(match self.byte()? {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => Value::Int(self.int()?),
            4 => Value::Float(f64::from_le_bytes(self.bytes(8)?.try_into().expect("8 bytes"))),
            5 => Value::from(self.str()?),
            6 => Value::Color(u32::from_le_bytes(self.bytes(4)?.try_into().expect("4 bytes"))),
            _ => return Err(corrupt("value")),
        })
    }
}

/// Write the payload of a frame for these writes.
pub(crate) fn encode_ops(ops: &[SaveOp], out: &mut Vec<u8>) {
    // the shapes: one per (collection, names) seen, by pointer
    let mut shapes: Vec<(&Arc<str>, &Arc<[Arc<str>]>)> = Vec::new();
    let mut shape_of = Vec::with_capacity(ops.len());
    for op in ops {
        if let SaveOp::Put { collection, names, .. } = op {
            let i = match shapes.iter().position(|(c, n)| Arc::ptr_eq(n, names) && c == &collection) {
                Some(i) => i,
                None => {
                    shapes.push((collection, names));
                    shapes.len() - 1
                }
            };
            shape_of.push(i);
        } else {
            shape_of.push(0);
        }
    }
    put_varint(out, shapes.len() as u64);
    for (c, names) in &shapes {
        put_str(out, c);
        put_varint(out, names.len() as u64);
        for n in names.iter() {
            put_str(out, n);
        }
    }
    put_varint(out, ops.len() as u64);
    for (op, shape) in ops.iter().zip(shape_of) {
        match op {
            SaveOp::Put { record, names, .. } => {
                out.push(1);
                put_varint(out, shape as u64);
                put_key(out, record.key());
                for i in 0..names.len() {
                    put_value(out, record.values().get(i).unwrap_or(&Value::Null));
                }
            }
            SaveOp::Delete { collection, key } => {
                out.push(2);
                put_str(out, collection);
                put_key(out, key);
            }
        }
    }
}

/// Read the writes of a frame's payload.
pub(crate) fn decode_ops(payload: &[u8], out: &mut dyn FnMut(SaveOp)) -> Result<(), StoreError> {
    let mut r = Reader::new(payload);
    let n = r.varint()? as usize;
    let mut shapes: Vec<(Arc<str>, Arc<[Arc<str>]>)> = Vec::with_capacity(n.min(1024));
    for _ in 0..n {
        let c: Arc<str> = r.str()?.into();
        let k = r.varint()? as usize;
        let names = (0..k).map(|_| r.str().map(Arc::from)).collect::<Result<Vec<Arc<str>>, _>>()?;
        shapes.push((c, names.into()));
    }
    let ops = r.varint()?;
    for _ in 0..ops {
        match r.byte()? {
            1 => {
                let (c, names) = shapes.get(r.varint()? as usize).ok_or_else(|| corrupt("shape"))?;
                let key = r.key()?;
                let values = (0..names.len()).map(|_| r.value()).collect::<Result<Vec<_>, _>>()?;
                out(SaveOp::Put { collection: c.clone(), names: names.clone(), record: Arc::new(Record::new(key, values)) });
            }
            2 => {
                let collection: Arc<str> = r.str()?.into();
                out(SaveOp::Delete { collection, key: r.key()? });
            }
            _ => return Err(corrupt("write")),
        }
    }
    if !r.done() {
        return Err(corrupt("frame end"));
    }
    Ok(())
}

/// A whole frame: header and payload.
pub(crate) fn frame(ops: &[SaveOp]) -> Vec<u8> {
    let mut out = vec![0u8; 8];
    encode_ops(ops, &mut out);
    let len = (out.len() - 8) as u32;
    let crc = crc32(&out[8..]);
    out[0..4].copy_from_slice(&len.to_le_bytes());
    out[4..8].copy_from_slice(&crc.to_le_bytes());
    out
}

/// The frames of `data`, in order, until the end or the first frame that
/// is cut off or damaged. Returns how many bytes were whole frames.
pub(crate) fn read_frames(data: &[u8], out: &mut dyn FnMut(&[u8])) -> usize {
    let mut at = 0;
    while data.len() - at >= 8 {
        let len = u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) as usize;
        let crc = u32::from_le_bytes(data[at + 4..at + 8].try_into().expect("4 bytes"));
        let Some(payload) = data.get(at + 8..at + 8 + len) else { break };
        if crc32(payload) != crc {
            break;
        }
        out(payload);
        at += 8 + len;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn frames_round_trip() {
        let names: Arc<[Arc<str>]> = vec![Arc::from("a"), Arc::from("b")].into();
        let ops = vec![
            SaveOp::Put { collection: "t".into(), names: names.clone(), record: Arc::new(Record::new(Key::Int(-5), vec![Value::from("hé"), Value::Float(1.5)])) },
            SaveOp::Put { collection: "t".into(), names, record: Arc::new(Record::new(Key::from("x"), vec![Value::Bool(true), Value::Color(0xFF00FF00)])) },
            SaveOp::Delete { collection: "u".into(), key: Key::Int(i64::MIN) },
        ];
        let mut data = frame(&ops);
        data.extend(frame(&ops[2..]));
        let mut got = Vec::new();
        let whole = read_frames(&data, &mut |p| decode_ops(p, &mut |op| got.push(op)).unwrap());
        assert_eq!(whole, data.len());
        assert_eq!(got.len(), 4);
        assert_eq!(format!("{:?}", &got[0..3]), format!("{ops:?}"));
        // a cut frame is not read
        let mut n = 0;
        assert_eq!(read_frames(&data[..data.len() - 1], &mut |_| n += 1), data.len() - frame(&ops[2..]).len());
        assert_eq!(n, 1);
    }
}
