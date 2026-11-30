//! Inline CSS declarations (`"width: 200; margin: 0 auto"`) turned into
//! property changes without touching a node. The plan can be checked
//! first and applied after, so a bad declaration changes nothing, and it
//! works for a node of a known type that does not exist yet (a node that
//! is still queued).

use rf_core::{Atom, Error, Value};

/// What a plan needs to know about the node type it is made for.
pub trait DeclTarget {
    /// The atom of a property name, if the name was ever used.
    fn property(&self, name: &str) -> Option<Atom>;
    /// Can `value` be set as `prop`? (Nothing is set.)
    fn takes(&self, prop: Atom, value: &Value) -> Result<(), Error>;
}

/// A declaration that cannot be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclError {
    /// The declaration as written (`color: reed`).
    pub declaration: String,
    pub error: Error,
}

/// The property changes of `decls`, in order. The first bad declaration
/// is the error, and nothing is half done: the caller applies the whole
/// plan or none of it.
pub fn plan_style(target: &impl DeclTarget, decls: &str) -> Result<Vec<(Atom, Value)>, DeclError> {
    let mut out = Vec::new();
    for decl in decls.split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let bad = |error| DeclError { declaration: decl.to_string(), error };
        let (k, v) = decl.split_once(':').ok_or_else(|| bad(Error::InvalidArgument("expected `name: value`")))?;
        // (no value, as `"mask: " + sign` makes before `sign` has one: left
        // out, as a browser leaves out a declaration it cannot read)
        if v.trim().is_empty() {
            continue;
        }
        plan_declaration(target, k.trim(), v.trim(), &mut out).map_err(bad)?;
    }
    Ok(out)
}

/// One declaration: a property, or one of the web's shorthands (`flex: 1`,
/// `margin: 0 auto`) as its longhands.
pub fn plan_declaration(t: &impl DeclTarget, k: &str, v: &str, out: &mut Vec<(Atom, Value)>) -> Result<(), Error> {
    let prop = t.property(k);
    let value = Value::from(v);
    let attempt = match prop {
        Some(p) => t.takes(p, &value).map(|()| p),
        None => Err(Error::unknown_property("", k, [])),
    };
    let e = match attempt {
        Ok(p) => {
            out.push((p, value));
            // the last one wins: a shorthand takes its sides back
            for side in rf_markup::family_longhands(k) {
                if let Some(side) = t.property(side)
                    && t.takes(side, &Value::Null).is_ok()
                {
                    out.push((side, Value::Null));
                }
            }
            return Ok(());
        }
        Err(e) => e,
    };
    // initial, unset and revert take the node's own value away
    // (inherit needs a stylesheet rule)
    if let Some(p) = prop
        && ["initial", "unset", "revert"].iter().any(|w| v.eq_ignore_ascii_case(w))
        && !matches!(e, Error::UnknownProperty { .. })
    {
        out.push((p, Value::Null));
        return Ok(());
    }
    // the web's shorthands and value names (`font-weight: 600`): their longhands
    let mut result = Ok(());
    let mut any = false;
    let expanded = rf_markup::expand_shorthand(&k.to_ascii_lowercase(), v, &mut |name, value| {
        any = true;
        if result.is_ok() {
            // (a part can be a shorthand again: `border-width` of `border`)
            result = plan_declaration(t, name, &value, out);
        }
    });
    if expanded == rf_markup::Expanded::Yes && any { result } else { Err(e) }
}
