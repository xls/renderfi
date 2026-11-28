//! JSON schema emitter (no serde): the machine readable API for tools, AI and dynamic bindings.

use crate::spec::{Dir, Item, Spec};
use std::fmt::Write;

fn q(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn list(items: Vec<String>, indent: &str) -> String {
    if items.is_empty() {
        return "[]".into();
    }
    let inner = format!(",\n{indent}  ");
    format!("[\n{indent}  {}\n{indent}]", items.join(&inner))
}

pub fn schema(spec: &Spec) -> String {
    let (ma, mi, pa) = spec.version;
    let mut items = Vec::new();
    for item in &spec.items {
        let s = match item {
            Item::Typedef { name, ty, doc } => {
                format!("{{\"kind\": \"typedef\", \"name\": {}, \"type\": {}, \"doc\": {}}}", q(name), q(&ty.c()), q(doc))
            }
            Item::Handle(crate::spec::Handle { name, dispatchable, doc, .. }) => format!(
                "{{\"kind\": \"handle\", \"name\": {}, \"dispatchable\": {dispatchable}, \"doc\": {}}}",
                q(name),
                q(doc)
            ),
            Item::Enum(e) => {
                let vals: Vec<String> = e
                    .values
                    .iter()
                    .map(|(n, v, d)| format!("{{\"name\": {}, \"value\": {v}, \"doc\": {}}}", q(n), q(d)))
                    .collect();
                format!(
                    "{{\"kind\": {}, \"name\": {}, \"type\": {}, \"doc\": {}, \"values\": {}}}",
                    q(if e.is_flags { "flags" } else { "enum" }),
                    q(&e.name),
                    q(&e.ty),
                    q(&e.doc),
                    list(vals, "    ")
                )
            }
            Item::Struct(s) => {
                let fields: Vec<String> = s
                    .fields
                    .iter()
                    .map(|f| {
                        format!(
                            "{{\"name\": {}, \"type\": {}, \"array\": {}, \"len\": {}, \"doc\": {}}}",
                            q(&f.name),
                            q(&f.ty.c()),
                            f.array.map(|n| n.to_string()).unwrap_or("null".into()),
                            f.len.as_deref().map(q).unwrap_or("null".into()),
                            q(&f.doc)
                        )
                    })
                    .collect();
                format!(
                    "{{\"kind\": \"struct\", \"name\": {}, \"sType\": {}, \"doc\": {}, \"fields\": {}}}",
                    q(&s.name),
                    s.stype.as_deref().map(q).unwrap_or("null".into()),
                    q(&s.doc),
                    list(fields, "    ")
                )
            }
            Item::Fn(f) | Item::Callback(f) => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|p| {
                        let dir = match p.dir {
                            Dir::In => "in",
                            Dir::Out => "out",
                            Dir::InOut => "inout",
                        };
                        format!(
                            "{{\"name\": {}, \"type\": {}, \"dir\": {}, \"len\": {}, \"optional\": {}, \"doc\": {}}}",
                            q(&p.name),
                            q(&p.ty.c()),
                            q(dir),
                            p.len.as_deref().map(q).unwrap_or("null".into()),
                            p.optional,
                            q(&p.doc)
                        )
                    })
                    .collect();
                if matches!(item, Item::Callback(_)) {
                    format!("{{\"kind\": \"callback\", \"name\": {}, \"returns\": {}, \"doc\": {}, \"params\": {}}}", q(&f.name), q(&f.ret.c()), q(&f.doc), list(params, "    "))
                } else {
                format!(
                    "{{\"kind\": \"function\", \"name\": {}, \"returns\": {}, \"thread\": {}, \"read\": {}, \"feature\": {}, \"doc\": {}, \"params\": {}}}",
                    q(&f.name),
                    q(&f.ret.c()),
                    q(&f.thread),
                    f.read,
                    f.feature.as_deref().map_or("null".to_string(), q),
                    q(&f.doc),
                    list(params, "    ")
                )
                }
            }
            Item::Type(t) => {
                let props: Vec<String> = t
                    .props
                    .iter()
                    .map(|p| {
                        let ev: Vec<String> = p.enum_values.iter().map(|v| q(v)).collect();
                        let fl: Vec<String> = p.flags.iter().map(|v| q(v)).collect();
                        format!(
                            "{{\"name\": {}, \"kind\": {}, \"values\": [{}], \"default\": {}, \"flags\": [{}], \"category\": {}, \"doc\": {}}}",
                            q(&p.name),
                            q(&p.kind),
                            ev.join(", "),
                            q(&p.default),
                            fl.join(", "),
                            q(&p.category),
                            q(&p.doc)
                        )
                    })
                    .collect();
                let events: Vec<String> = t
                    .events
                    .iter()
                    .map(|e| format!("{{\"name\": {}, \"handler\": {}, \"payload\": {}, \"doc\": {}}}", q(&e.name), q(&e.handler), q(&e.payload), q(&e.doc)))
                    .collect();
                format!(
                    "{{\"kind\": \"nodeType\", \"name\": {}, \"base\": {}, \"doc\": {}, \"properties\": {}, \"events\": {}}}",
                    q(&t.name),
                    t.base.as_deref().map(q).unwrap_or("null".into()),
                    q(&t.doc),
                    list(props, "    "),
                    list(events, "    ")
                )
            }
        };
        items.push(s);
    }
    format!(
        "{{\n  \"api\": {},\n  \"version\": \"{ma}.{mi}.{pa}\",\n  \"items\": {}\n}}\n",
        q(&spec.name),
        list(items, "  ")
    )
}
