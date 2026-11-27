//! What the console's input line means. There is no script language: a
//! line is a protocol call or a selector.
//!
//! | Line | Call |
//! |---|---|
//! | `$('button.primary')` | `Renderfi.find` with the selector; the first node is selected |
//! | `$$('row')` | the same: every node found is listed |
//! | `$('timeline >> key[time=12]')` | parts, as `Renderfi.find` finds them |
//! | `DOM.getBoxModel {"nodeId": 42}` | that method with those parameters (JSON) |
//! | `Animation.pause` | a method with no parameters |
//! | `help` | what can be typed |
//! | `clear` | the console is emptied (`Log.clear`) |
//!
//! `$0` in the parameters stands for the node id selected in the inspector.

use rf_util::Json;

/// A console line, read.
#[derive(Clone, Debug, PartialEq)]
pub enum Eval {
    /// Call `method` with `params`. `select`: the line was a selector (the
    /// tool selects the first node found and lists them all).
    Call { method: String, params: Json, select: bool },
    /// Show the help text ([`HELP`]).
    Help,
    /// Empty the console.
    Clear,
    /// Nothing to do (an empty line).
    Nothing,
}

/// What the console says to `help`.
pub const HELP: &str = "$('selector')        select the first node a CSS selector finds, list them all
$('w >> part[k=v]')  the same for parts of native widgets
Domain.method {json}  call a protocol method: DOM.getBoxModel {\"nodeId\": $0}
Domain.method         a method without parameters: Animation.pause
$0                    the node selected in the inspector
clear                 empty the console
Inspector.getMethods  every method there is";

/// Read a console line. `selected` is the node id `$0` stands for.
pub fn parse(line: &str, selected: Option<u64>) -> Result<Eval, String> {
    let line = line.trim();
    match line {
        "" => return Ok(Eval::Nothing),
        "help" | "?" | "help()" => return Ok(Eval::Help),
        "clear" | "clear()" | "console.clear()" => return Ok(Eval::Clear),
        _ => {}
    }
    // $('selector') and $$('selector')
    if let Some(rest) = line.strip_prefix("$$(").or_else(|| line.strip_prefix("$(")) {
        let inner = rest.strip_suffix(')').ok_or("a selector call ends with ')': $('button.primary')")?.trim();
        let selector = unquote(inner).ok_or("put the selector in quotes: $('button.primary')")?;
        if selector.trim().is_empty() {
            return Err("the selector is empty".into());
        }
        return Ok(Eval::Call { method: "Renderfi.find".into(), params: Json::obj([("selector", selector.into())]), select: true });
    }
    // Domain.method, then JSON (or the same in parentheses)
    let split = line.find(|c: char| c.is_whitespace() || c == '(' || c == '{').unwrap_or(line.len());
    let (method, rest) = line.split_at(split);
    let well_formed = method.split_once('.').is_some_and(|(d, m)| !d.is_empty() && !m.is_empty() && d.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && method.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
    if !well_formed {
        return Err(format!("'{line}' is no protocol call and no selector; type help"));
    }
    let mut rest = rest.trim();
    if let Some(inner) = rest.strip_prefix('(') {
        rest = inner.strip_suffix(')').ok_or("a call in parentheses ends with ')'")?.trim();
    }
    let rest = match selected {
        Some(id) => rest.replace("$0", &id.to_string()),
        None if rest.contains("$0") => return Err("$0 is the selected node, and nothing is selected".into()),
        None => rest.to_string(),
    };
    let params = if rest.is_empty() { Json::obj::<&str>([]) } else { Json::parse(&rest).map_err(|e| format!("the parameters are no JSON: {e}"))? };
    if !matches!(params, Json::Obj(_)) {
        return Err("the parameters are a JSON object: {\"nodeId\": 42}".into());
    }
    Ok(Eval::Call { method: method.to_string(), params, select: false })
}

/// The text inside quotes (' or "), or a bare word.
fn unquote(s: &str) -> Option<String> {
    for q in ['\'', '"', '`'] {
        if let Some(inner) = s.strip_prefix(q) {
            return inner.strip_suffix(q).map(str::to_string);
        }
    }
    (!s.contains(['\'', '"'])).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        let call = |m: &str, p: Json, select| Ok(Eval::Call { method: m.into(), params: p, select });
        assert_eq!(parse("$('button.primary')", None), call("Renderfi.find", Json::obj([("selector", "button.primary".into())]), true));
        assert_eq!(parse(" $$(\"timeline >> key[time=12]\") ", None), call("Renderfi.find", Json::obj([("selector", "timeline >> key[time=12]".into())]), true));
        assert_eq!(parse("DOM.getBoxModel {\"nodeId\": $0}", Some(42)), call("DOM.getBoxModel", Json::obj([("nodeId", 42u64.into())]), false));
        assert_eq!(parse("Animation.setPlaybackRate({\"playbackRate\": 0.25})", None), call("Animation.setPlaybackRate", Json::obj([("playbackRate", 0.25.into())]), false));
        assert_eq!(parse("Animation.pause", None), call("Animation.pause", Json::obj::<&str>([]), false));
        assert_eq!(parse("help", None), Ok(Eval::Help));
        assert_eq!(parse("clear", None), Ok(Eval::Clear));
        assert_eq!(parse("  ", None), Ok(Eval::Nothing));
        assert!(parse("$('a'", None).is_err());
        assert!(parse("alert(1)", None).unwrap_err().contains("help"));
        assert!(parse("DOM.focus {\"nodeId\": $0}", None).unwrap_err().contains("nothing is selected"));
        assert!(parse("DOM.focus [1]", None).is_err());
    }
}
