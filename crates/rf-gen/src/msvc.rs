//! A check for MSVC and clang-cl that runs on every OS.
//!
//! On Windows, the compiler gives every constant of a C enum the type
//! `int`. A constant over `INT32_MAX` (bit 31 of a flags enum) is then
//! negative. In C++, a brace list (`{"edit", RF_FEATURE_..._BIT}`) may not
//! narrow a negative `int` to an unsigned field, so the generated QuickJS
//! and AngelScript tables did not compile there. GCC and clang on Linux
//! and macOS give such an enum an unsigned type, so no build there showed
//! the error.
//!
//! The rule: in the generated C++ (`.h`, `.hpp`, `.cpp`), a use of such a
//! constant is cast to an unsigned type, for example
//! `RfFeatureFlags(RF_FEATURE_CONTENTEDITABLE_BIT)`. Text in strings and
//! comments and the definition of the constant do not count.

use crate::spec::Spec;
use std::collections::HashMap;

/// The constants over `INT32_MAX`, with the name of their enum.
fn wide_constants(spec: &Spec) -> HashMap<&str, &str> {
    let mut wide = HashMap::new();
    for e in spec.enums() {
        for (name, value, _) in &e.values {
            if *value > i64::from(i32::MAX) {
                wide.insert(name.as_str(), e.name.as_str());
            }
        }
    }
    wide
}

/// True when `ty` is an unsigned integer type, or the enum's own type.
fn is_unsigned(ty: &str, enum_name: &str) -> bool {
    let ty = ty.trim();
    ty == enum_name || ty.starts_with("uint") || ty.starts_with("unsigned") || matches!(ty, "asQWORD" | "asDWORD" | "size_t")
}

/// True when the text before a constant casts it: `T(`, `static_cast<T>(`
/// or `(T)`, with T an unsigned type.
fn is_cast(before: &str, enum_name: &str) -> bool {
    let before = before.trim_end();
    if let Some(rest) = before.strip_suffix('(') {
        let rest = rest.trim_end();
        if let Some(inner) = rest.strip_suffix('>') {
            return inner.rfind("static_cast<").is_some_and(|i| is_unsigned(&inner[i + "static_cast<".len()..], enum_name));
        }
        let start = rest.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
        return is_unsigned(&rest[start..], enum_name);
    }
    if let Some(rest) = before.strip_suffix(')') {
        return rest.rfind('(').is_some_and(|i| is_unsigned(&rest[i + 1..], enum_name));
    }
    false
}

/// The uses of wide constants in `text` that are not cast, as
/// `line: text of the line`.
pub fn uncast_uses(spec: &Spec, text: &str) -> Vec<String> {
    let wide = wide_constants(spec);
    let bytes = text.as_bytes();
    let mut bad = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'"' || c == b'\'' {
            // a string or a character: skip to its end
            i += 1;
            while i < bytes.len() && bytes[i] != c {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
        } else if text[i..].starts_with("//") {
            i = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
        } else if text[i..].starts_with("/*") {
            i = text[i + 2..].find("*/").map_or(bytes.len(), |n| i + 2 + n + 2);
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let Some(enum_name) = wide.get(&text[start..i]) else { continue };
            let after = text[i..].trim_start();
            let definition = after.starts_with('=') && !after.starts_with("==");
            let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            if !definition && !is_cast(&text[line_start..start], enum_name) {
                let line = text[..start].matches('\n').count() + 1;
                let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
                bad.push(format!("{line}: {}", text[line_start..end].trim()));
            }
        } else {
            i += 1;
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        crate::spec::parse("api t 1.0.0\nflags TFlags uint32_t \"\"\n  T_LOW_BIT 1 \"\"\n  T_HIGH_BIT 2147483648 \"\"\nend\n").unwrap()
    }

    #[test]
    fn finds_a_wide_constant_without_a_cast() {
        let s = spec();
        // the bug: a brace list narrows a negative int on MSVC
        assert_eq!(uncast_uses(&s, "const M m[] = {\n    {\"edit\", T_HIGH_BIT},\n};\n"), ["2: {\"edit\", T_HIGH_BIT},"]);
        assert_eq!(uncast_uses(&s, "x = a | T_HIGH_BIT;").len(), 1);
        // casts, the definition, strings, comments and small constants are fine
        for ok in [
            "{\"edit\", TFlags(T_HIGH_BIT)},",
            "{\"edit\", uint32_t(T_HIGH_BIT)},",
            "{\"edit\", static_cast<uint32_t>(T_HIGH_BIT)},",
            "{\"edit\", (TFlags)T_HIGH_BIT},",
            "    T_HIGH_BIT = 0x80000000,",
            "\"const TFlags T_HIGH_BIT\", // T_HIGH_BIT\n/* T_HIGH_BIT */",
            "{\"low\", T_LOW_BIT},",
        ] {
            assert!(uncast_uses(&s, ok).is_empty(), "{ok}");
        }
    }

    /// The generated C and C++ of the spec and the plugins cast every
    /// constant over INT32_MAX (see the module text).
    #[test]
    fn generated_cpp_casts_wide_constants() {
        let root = crate::workspace_root();
        let spec = crate::load_spec(&root).unwrap();
        assert!(!wide_constants(&spec).is_empty(), "the spec has no constant over INT32_MAX: this test checks nothing");
        let mut problems = Vec::new();
        for (path, content) in crate::outputs(&root, &spec).unwrap().into_iter().chain(crate::plugin_outputs(&root, &spec).unwrap()) {
            if path.extension().is_some_and(|e| e == "h" || e == "hpp" || e == "cpp") {
                for p in uncast_uses(&spec, &content) {
                    problems.push(format!("{}:{p}", crate::rel(&root, &path)));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "these uses of an enum constant over INT32_MAX need a cast to an unsigned type \
             (MSVC makes them a negative int):\n{}",
            problems.join("\n")
        );
    }
}
