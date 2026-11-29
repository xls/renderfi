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

fn opt(s: Option<&str>) -> String {
    s.map_or("null".to_string(), q)
}

fn list(items: Vec<String>, indent: &str) -> String {
    if items.is_empty() {
        return "[]".into();
    }
    let inner = format!(",\n{indent}  ");
    format!("[\n{indent}  {}\n{indent}]", items.join(&inner))
}

pub fn schema(spec: &Spec) -> String {
    let m = &crate::model::Model::new(spec);
    let (ma, mi, pa) = spec.version;
    let mut items = Vec::new();
    for item in &spec.items {
        let s = match item {
            Item::Typedef { name, ty, doc } => {
                format!("{{\"kind\": \"typedef\", \"name\": {}, \"type\": {}, \"doc\": {}}}", q(name), q(&ty.c()), q(doc))
            }
            Item::Handle(h) => format!(
                "{{\"kind\": \"handle\", \"name\": {}, \"dispatchable\": {}, \"own\": {}, \"destroy\": {}, \"doc\": {}}}",
                q(&h.name),
                h.dispatchable,
                q(h.own.name()),
                opt(h.destroy.as_deref()),
                q(&h.doc)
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
                            "{{\"name\": {}, \"type\": {}, \"array\": {}, \"len\": {}, \"nullable\": {}, \"doc\": {}}}",
                            q(&f.name),
                            q(&f.ty.c()),
                            f.array.map(|n| n.to_string()).unwrap_or("null".into()),
                            f.len.as_deref().map(q).unwrap_or("null".into()),
                            f.nullable,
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
                            "{{\"name\": {}, \"type\": {}, \"dir\": {}, \"len\": {}, \"optional\": {}, \"nullable\": {}, \"life\": {}, \"destroy\": {}, \"doc\": {}}}",
                            q(&p.name),
                            q(&p.ty.c()),
                            q(dir),
                            p.len.as_deref().map(q).unwrap_or("null".into()),
                            p.optional,
                            p.nullable,
                            opt(p.life.map(|l| l.name())),
                            opt(p.destroy.as_deref()),
                            q(&p.doc)
                        )
                    })
                    .collect();
                if matches!(item, Item::Callback(_)) {
                    format!(
                        "{{\"kind\": \"callback\", \"name\": {}, \"returns\": {}, \"returnsNullable\": {}, \"thread\": {}, \"reenter\": {}, \"doc\": {}, \"params\": {}}}",
                        q(&f.name),
                        q(&f.ret.c()),
                        f.ret_nullable.unwrap_or(false),
                        q(&f.thread),
                        opt(f.reenter.map(|r| r.name())),
                        q(&f.doc),
                        list(params, "    ")
                    )
                } else {
                    let asyncop = f.asyncop.as_ref().map_or("null".to_string(), |a| {
                        format!(
                            "{{\"channel\": {}, \"done\": {}, \"fail\": {}, \"keyParam\": {}, \"keyField\": {}}}",
                            q(a.channel.name()),
                            opt(a.done.as_deref()),
                            opt(a.fail.as_deref()),
                            q(&a.key_param),
                            q(&a.key_field)
                        )
                    });
                    format!(
                        "{{\"kind\": \"function\", \"name\": {}, \"group\": {}, \"method\": {}, \"also\": {}, \"returns\": {}, \"returnsNullable\": {}, \"thread\": {}, \"read\": {}, \"empty\": {}, \"async\": {asyncop}, \"feature\": {}, \"doc\": {}, \"params\": {}}}",
                        q(&f.name),
                        opt(m.group_of(f).map(|g| g.path.as_str())),
                        q(&m.method(f)),
                        opt(f.also.as_deref()),
                        q(&f.ret.c()),
                        f.ret_nullable.unwrap_or(false),
                        q(&f.thread),
                        f.read,
                        f.empty,
                        f.feature.as_deref().map_or("null".to_string(), q),
                        q(&f.doc),
                        list(params, "    ")
                    )
                }
            }
            Item::Group(g) => format!(
                "{{\"kind\": \"group\", \"path\": {}, \"handle\": {}, \"doc\": {}}}",
                q(&g.path),
                opt(g.handle.as_deref()),
                q(&g.doc)
            ),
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
