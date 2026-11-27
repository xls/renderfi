//! CSS parsing: rules, declarations, `@media`. Recovers like browsers do:
//! a bad declaration is skipped up to the next `;`, a bad rule up to the end
//! of its `{}` block.

use crate::cursor::{Cursor, MAX_DIAGNOSTICS, diag};
use crate::selector::parse_selector_list;
use crate::{DeclSpan, Declaration, Diagnostic, MaterialQuery, MediaQuery, Mode, Pos, Rule, RuleSpan, SheetSpans, Span, Stylesheet};

/// Parse a whole stylesheet. `base` is the position of the first char of
/// `src`. `spans`: keep byte spans; the number is the byte offset of `src`
/// in its file (not 0 for a `<style>` block inside markup).
pub(crate) fn parse_stylesheet_at(src: &str, base: Pos, spans: Option<u32>) -> (Stylesheet, Vec<Diagnostic>) {
    let mut p = CssParser::new(src, base);
    p.spans = spans.map(|_| SheetSpans::default());
    p.offset = spans.unwrap_or(0) as usize;
    let mut rules = Vec::new();
    p.parse_rules(None, None, &mut rules);
    (Stylesheet { rules, keyframes: p.keyframes, imports: p.imports, scope: 0, spans: p.spans.map(Box::new) }, p.diags)
}

/// Parse a declaration list (the `style` attribute).
pub(crate) fn parse_declarations_at(src: &str, base: Pos) -> (Vec<Declaration>, Vec<Diagnostic>) {
    let mut p = CssParser::new(src, base);
    let decls = p.parse_decl_list(None);
    (decls, p.diags)
}

struct CssParser<'a> {
    c: Cursor<'a>,
    diags: Vec<Diagnostic>,
    keyframes: Vec<crate::Keyframes>,
    imports: Vec<crate::Import>,
    /// The spans of the rules so far, when they are kept.
    spans: Option<SheetSpans>,
    /// Byte offset of the source text in its file.
    offset: usize,
    /// The declaration list being parsed is a rule's: note its spans.
    record: bool,
}

/// What stopped a scan of balanced CSS text.
#[derive(PartialEq)]
enum Stop {
    Eof,
    Char(char),
}

impl<'a> CssParser<'a> {
    fn new(src: &'a str, base: Pos) -> CssParser<'a> {
        CssParser { c: Cursor::new(src, base), diags: Vec::new(), keyframes: Vec::new(), imports: Vec::new(), spans: None, offset: 0, record: false }
    }

    /// A span of the file from two byte offsets of the source text.
    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.offset + start, self.offset + end)
    }

    fn error(&mut self, pos: Pos, msg: impl Into<String>) {
        if self.diags.len() < MAX_DIAGNOSTICS {
            self.diags.push(diag(pos, msg));
        }
    }

    fn full(&self) -> bool {
        self.diags.len() >= MAX_DIAGNOSTICS
    }

    /// Skip whitespace and comments.
    fn skip_trivia(&mut self) {
        loop {
            self.c.skip_ws();
            if !self.skip_comment() {
                return;
            }
        }
    }

    /// Skip one `/* */` comment if the cursor is on one.
    fn skip_comment(&mut self) -> bool {
        self.c.skip_comment().unwrap_or_else(|pos| {
            self.error(pos, "unclosed comment; add */");
            true
        })
    }

    /// Skip a quoted string. The cursor is on the quote. Returns false (and
    /// reports) when the string is not closed before a newline or the end.
    fn skip_string(&mut self) -> bool {
        let pos = self.c.pos();
        let q = self.c.bump().unwrap_or('"');
        loop {
            match self.c.peek() {
                None | Some('\n') => {
                    self.error(pos, format!("unclosed string; add {q}"));
                    return false;
                }
                Some('\\') => {
                    self.c.bump();
                    self.c.bump();
                }
                Some(ch) => {
                    self.c.bump();
                    if ch == q {
                        return true;
                    }
                }
            }
        }
    }

    /// Advance until one of `stops` appears outside strings, comments and
    /// brackets. The stop char is not consumed. Returns the text scanned with
    /// comments replaced by a space, and whether it was well formed.
    fn scan(&mut self, stops: &[char]) -> (Stop, String, bool) {
        let mut out = String::new();
        let mut depth: Vec<(char, Pos)> = Vec::new();
        let mut ok = true;
        loop {
            if self.c.starts_with("/*") {
                self.skip_comment();
                out.push(' ');
                continue;
            }
            let Some(ch) = self.c.peek() else {
                if let Some(&(open, pos)) = depth.last() {
                    self.error(pos, format!("unclosed '{open}'; add '{}'", closer(open)));
                    ok = false;
                }
                return (Stop::Eof, out, ok);
            };
            if depth.is_empty() && stops.contains(&ch) {
                return (Stop::Char(ch), out, ok);
            }
            let pos = self.c.pos();
            match ch {
                '"' | '\'' => {
                    let start = self.c.i;
                    ok &= self.skip_string();
                    out.push_str(&self.c.src[start..self.c.i]);
                    continue;
                }
                '(' | '[' | '{' => depth.push((ch, pos)),
                ')' | ']' | '}' => match depth.last() {
                    Some(&(open, _)) if closer(open) == ch => {
                        depth.pop();
                    }
                    Some(&(open, opos)) => {
                        self.error(
                            pos,
                            format!(
                                "found '{ch}' but '{open}' (opened at {}:{}) needs '{}'",
                                opos.line,
                                opos.col,
                                closer(open)
                            ),
                        );
                        ok = false;
                    }
                    None => {
                        self.error(pos, format!("unexpected '{ch}' without a matching opening bracket"));
                        ok = false;
                    }
                },
                _ => {}
            }
            out.push(ch);
            self.c.bump();
        }
    }

    /// Skip the rest of a `{}` block whose `{` was already consumed.
    fn skip_block(&mut self, open: Pos) {
        let n = self.diags.len();
        let (stop, _, _) = self.scan(&['}']);
        self.diags.truncate(n); // errors inside a skipped block are noise
        if stop == Stop::Eof {
            self.error(open, "unclosed '{'; add '}'");
        } else {
            self.c.bump();
        }
    }

    /// Parse rules until the end of input, or until the `}` closing a block
    /// (when `block_open` is set).
    fn parse_rules(&mut self, media: Option<MediaQuery>, block_open: Option<Pos>, out: &mut Vec<Rule>) {
        loop {
            if self.full() {
                return;
            }
            self.skip_trivia();
            match self.c.peek() {
                None => {
                    if let Some(pos) = block_open {
                        self.error(pos, "unclosed '{' of @media; add '}'");
                    }
                    return;
                }
                Some('}') if block_open.is_some() => {
                    self.c.bump();
                    return;
                }
                Some('}') => {
                    let pos = self.c.pos();
                    self.error(pos, "unexpected '}' without a matching '{'");
                    self.c.bump();
                }
                Some('@') => self.at_rule(block_open.is_some(), out),
                Some(_) => self.qualified_rule(media, out),
            }
        }
    }

    fn qualified_rule(&mut self, media: Option<MediaQuery>, out: &mut Vec<Rule>) {
        let pos = self.c.pos();
        let start = self.c.i;
        let (stop, _, _) = self.scan(&['{', '}']);
        let prelude = &self.c.src[start..self.c.i];
        match stop {
            Stop::Eof => {
                self.error(pos, format!("expected '{{' after selector '{}'", prelude.trim()));
                return;
            }
            Stop::Char('}') => {
                // Leave the '}' for the caller (it may close an @media block).
                self.error(pos, format!("expected '{{' after selector '{}'", prelude.trim()));
                return;
            }
            Stop::Char(_) => {}
        }
        let open = self.c.pos();
        self.c.bump();
        match parse_selector_list(prelude, pos) {
            Ok(selectors) => {
                let block_start = self.c.i;
                let first_decl = self.spans.as_ref().map_or(0, |s| s.decls.len());
                self.record = self.spans.is_some();
                let declarations = self.parse_decl_list(Some(open));
                self.record = false;
                let end = self.c.i;
                let selectors_span = self.span(start, start + prelude.trim_end().len());
                // (an unclosed block ends at the end of the text)
                let block_end = if self.c.src[..end].ends_with('}') { end - 1 } else { end };
                let (rule, block) = (self.span(start, end), self.span(block_start, block_end.max(block_start)));
                if let Some(spans) = &mut self.spans {
                    // the spans stay in step with the rules, also after rules without spans
                    spans.rules.resize(out.len(), RuleSpan { first_decl: first_decl as u32, ..RuleSpan::default() });
                    spans.rules.push(RuleSpan { rule, selectors: selectors_span, block, first_decl: first_decl as u32 });
                }
                out.push(Rule { selectors, declarations, media, pos });
            }
            Err(d) => {
                let msg = format!("{}; the rule was skipped", d.message);
                self.error(d.pos, msg);
                self.skip_block(open);
            }
        }
    }

    fn at_rule(&mut self, nested: bool, out: &mut Vec<Rule>) {
        let pos = self.c.pos();
        self.c.bump();
        let name_start = self.c.i;
        while self.c.peek().is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
            self.c.bump();
        }
        let name = self.c.src[name_start..self.c.i].to_ascii_lowercase();
        let prelude_pos = self.c.pos();
        let prelude_start = self.c.i;
        let (stop, _, _) = self.scan(&['{', ';', '}']);
        let prelude = &self.c.src[prelude_start..self.c.i];
        let has_block = stop == Stop::Char('{');
        if stop == Stop::Char(';') {
            self.c.bump();
        }
        let open = self.c.pos();
        if has_block {
            self.c.bump();
        }
        if name == "keyframes" && has_block && !nested {
            self.keyframes_block(prelude.trim(), pos, open);
            return;
        }
        if name == "import" && !has_block {
            match import_href(prelude) {
                Some(href) if !nested && out.is_empty() && self.keyframes.is_empty() => {
                    self.imports.push(crate::Import { href, pos, on_load: None, on_error: None });
                }
                Some(_) => self.error(pos, "@import must come before all rules; move it to the top"),
                None => self.error(pos, "@import needs a file: @import \"theme.css\"; or @import url(theme.css);"),
            }
            return;
        }
        if name != "media" {
            let hint = match name.as_str() {
                "font-face" => "; it is not supported yet",
                _ => "",
            };
            self.error(pos, format!("unsupported at-rule '@{name}' was skipped; supported: @media, @keyframes, @import{hint}"));
            if has_block {
                self.skip_block(open);
            }
            return;
        }
        if !has_block {
            self.error(pos, "@media needs a '{ ... }' block of rules");
            return;
        }
        if nested {
            self.error(pos, "nested @media is not supported; combine the conditions with 'and'");
            self.skip_block(open);
            return;
        }
        match parse_media(prelude, prelude_pos) {
            Ok(mq) => self.parse_rules(Some(mq), Some(open), out),
            Err(d) => {
                let msg = format!("{}; the @media block was skipped", d.message);
                self.error(d.pos, msg);
                self.skip_block(open);
            }
        }
    }

    /// `@keyframes name { from {..} 50% {..} to {..} }` (the outer `{` is consumed).
    fn keyframes_block(&mut self, name: &str, pos: Pos, open: Pos) {
        if name.is_empty() || name.contains(char::is_whitespace) {
            self.error(pos, "@keyframes needs one name: @keyframes pulse { ... }");
            self.skip_block(open);
            return;
        }
        let mut frames = Vec::new();
        loop {
            self.skip_trivia();
            match self.c.peek() {
                None => {
                    self.error(open, "unclosed '{' of @keyframes; add '}'");
                    break;
                }
                Some('}') => {
                    self.c.bump();
                    break;
                }
                Some(_) => {}
            }
            let sel_pos = self.c.pos();
            let start = self.c.i;
            let (stop, _, _) = self.scan(&['{', '}']);
            let selector = self.c.src[start..self.c.i].trim().to_ascii_lowercase();
            if stop != Stop::Char('{') {
                self.error(sel_pos, format!("expected '{{' after keyframe '{selector}'"));
                continue;
            }
            let block = self.c.pos();
            self.c.bump();
            // (each property of a keyframe stands alone: nothing is taken back)
            let decls = crate::shorthand::expand_all(&self.parse_decl_list(Some(block)), crate::shorthand::Uses::NONE);
            for part in selector.split(',').map(str::trim) {
                let offset = match part {
                    "from" => Some(0.0),
                    "to" => Some(1.0),
                    p => p.strip_suffix('%').and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| (0.0..=100.0).contains(v)).map(|v| v / 100.0),
                };
                match offset {
                    Some(o) => frames.push((o, decls.clone())),
                    None => self.error(sel_pos, format!("keyframe selector '{part}' must be from, to or a percentage")),
                }
            }
        }
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.keyframes.push(crate::Keyframes { name: name.to_string(), frames, pos });
    }

    /// Parse declarations until the end of input or until the `}` closing the
    /// block (when `block_open` is set; the `}` is consumed).
    fn parse_decl_list(&mut self, block_open: Option<Pos>) -> Vec<Declaration> {
        let mut out = Vec::new();
        let stops: &[char] = if block_open.is_some() { &[';', '}'] } else { &[';'] };
        loop {
            if self.full() {
                return out;
            }
            self.skip_trivia();
            let pos = self.c.pos();
            match self.c.peek() {
                None => {
                    if let Some(open) = block_open {
                        self.error(open, "unclosed '{'; add '}'");
                    }
                    return out;
                }
                Some(';') => {
                    self.c.bump();
                    continue;
                }
                Some('}') if block_open.is_some() => {
                    self.c.bump();
                    return out;
                }
                Some(_) => {}
            }
            let name_start = self.c.i;
            while self.c.peek().is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || !ch.is_ascii())
            {
                self.c.bump();
            }
            let raw_name = &self.c.src[name_start..self.c.i];
            let custom = raw_name.starts_with("--");
            if !valid_property_name(raw_name) {
                match self.c.peek() {
                    Some(ch) if raw_name.is_empty() => {
                        self.error(pos, format!("expected a property name, found '{ch}'"))
                    }
                    _ => self.error(pos, format!("'{raw_name}' is not a valid property name")),
                }
                self.skip_decl(stops);
                continue;
            }
            self.skip_trivia();
            if self.c.peek() != Some(':') {
                let found = self.c.peek().map_or("the end".to_string(), |ch| format!("'{ch}'"));
                self.error(self.c.pos(), format!("expected ':' after property name '{raw_name}', found {found}"));
                self.skip_decl(stops);
                continue;
            }
            self.c.bump();
            let value_start = self.c.i;
            let (_, raw_value, ok) = self.scan(stops);
            let value_end = self.c.i;
            if !ok {
                continue; // already reported; the scan stopped at the next ';'
            }
            let name = if custom { raw_name.to_string() } else { raw_name.to_ascii_lowercase() };
            let (value, important) = match split_important(&raw_value, custom) {
                Ok(v) => v,
                Err(msg) => {
                    self.error(pos, format!("{msg} in '{name}'"));
                    continue;
                }
            };
            if value.is_empty() && !custom {
                self.error(pos, format!("missing value for '{name}'; write '{name}: <value>'"));
                continue;
            }
            if self.record {
                let src = &self.c.src[value_start..value_end];
                // the value as written: trimmed, and without `!important`
                let cut = if important { src.rfind('!').unwrap_or(src.len()) } else { src.len() };
                let lead = src.len() - src.trim_start().len();
                let v = self.span(value_start + lead.min(cut), value_start + src[..cut].trim_end().len().max(lead.min(cut)));
                let end = value_end + (self.c.peek() == Some(';')) as usize;
                let decl = self.span(name_start, end);
                if let Some(spans) = &mut self.spans {
                    spans.decls.push(DeclSpan { decl, value: v });
                }
            }
            out.push(Declaration { name, value: value.to_string(), important, pos });
        }
    }

    /// Skip a bad declaration up to the next `;` (or block end).
    fn skip_decl(&mut self, stops: &[char]) {
        let n = self.diags.len();
        self.scan(stops);
        self.diags.truncate(n);
    }
}

fn closer(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

fn valid_property_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("--") {
        return !rest.is_empty();
    }
    let rest = name.strip_prefix('-').unwrap_or(name);
    rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

/// Trim a value and split off a trailing `!important`. A `!` anywhere else
/// is an error, except in custom properties (their values are free form).
fn split_important(raw: &str, custom: bool) -> Result<(&str, bool), &'static str> {
    let v = raw.trim();
    let Some(bang) = top_level_rfind_bang(v) else {
        return Ok((v, false));
    };
    if v[bang + 1..].trim().eq_ignore_ascii_case("important") {
        return Ok((v[..bang].trim_end(), true));
    }
    if custom { Ok((v, false)) } else { Err("unexpected '!'; only '!important' is allowed at the end of a value") }
}

/// Last `!` outside quoted strings.
fn top_level_rfind_bang(v: &str) -> Option<usize> {
    let mut quote = None;
    let mut last = None;
    let mut escaped = false;
    for (i, ch) in v.char_indices() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if ch == '\\' => escaped = true,
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '!' => last = Some(i),
            None => {}
        }
    }
    last
}

/// Parse an `@media` prelude: `[screen|all and] (feature: Npx) [and (...)]*`.
pub(crate) fn parse_media(src: &str, base: Pos) -> Result<MediaQuery, Diagnostic> {
    const SUPPORTED: &str =
        "supported: (min-width: Npx), (max-width: Npx), (min-height: Npx), (max-height: Npx), (renderfi-mode: release|debug|editor), (window-material: none|blur|mica|acrylic|vibrancy|any) joined with 'and'";
    let mut c = Cursor::new(src, base);
    let mut mq = MediaQuery::default();
    let mut had_type = false;
    let mut any = false;
    loop {
        c.skip_ws();
        let pos = c.pos();
        match c.peek() {
            None if any || had_type => return Ok(mq),
            None => return Err(diag(base, format!("@media needs a condition; {SUPPORTED}"))),
            Some(',') => {
                return Err(diag(
                    pos,
                    "comma-separated media queries are not supported; write one @media block per query",
                ));
            }
            Some('(') => {
                c.bump();
                c.skip_ws();
                let name_start = c.i;
                while c.peek().is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '-') {
                    c.bump();
                }
                let name = c.src[name_start..c.i].to_ascii_lowercase();
                c.skip_ws();
                let is_mode = name == "renderfi-mode";
                let is_material = name == "window-material";
                let mut unused = None;
                let slot = match name.as_str() {
                    "min-width" => &mut mq.min_width,
                    "max-width" => &mut mq.max_width,
                    "min-height" => &mut mq.min_height,
                    "max-height" => &mut mq.max_height,
                    _ if is_mode || is_material => &mut unused,
                    _ => return Err(diag(pos, format!("unsupported media feature '({name})'; {SUPPORTED}"))),
                };
                if c.peek() != Some(':') {
                    return Err(diag(c.pos(), format!("expected ':' after '{name}'")));
                }
                c.bump();
                c.skip_ws();
                let vpos = c.pos();
                let v_start = c.i;
                while c.peek().is_some_and(|ch| ch != ')') {
                    c.bump();
                }
                let v = c.src[v_start..c.i].trim();
                if c.peek() != Some(')') {
                    return Err(diag(pos, "unclosed '(' in @media; add ')'"));
                }
                c.bump();
                if is_mode {
                    // how the app runs (`Mode`): release, debug or editor
                    let mode = Mode::parse(v).ok_or_else(|| diag(vpos, format!("'{v}' is not a mode; write release, debug or editor")))?;
                    if mq.mode.is_some_and(|m| m != mode) {
                        return Err(diag(vpos, "two different modes in one @media never hold together"));
                    }
                    mq.mode = Some(mode);
                } else if is_material {
                    // what the OS draws behind the window (`Material`)
                    let material = MaterialQuery::parse(v).ok_or_else(|| diag(vpos, format!("'{v}' is not a window material; write none, blur, mica, acrylic, vibrancy or any")))?;
                    if mq.material.is_some_and(|m| m != material) {
                        return Err(diag(vpos, "two different window materials in one @media never hold together"));
                    }
                    mq.material = Some(material);
                } else {
                    let px = parse_px(v).ok_or_else(|| diag(vpos, format!("'{v}' is not a valid length for '{name}'; write a number with 'px' (e.g. 600px)")))?;
                    // Several bounds of the same kind: keep the tightest one.
                    let is_min = name.starts_with("min");
                    *slot = Some(match *slot {
                        Some(old) if is_min => old.max(px),
                        Some(old) => old.min(px),
                        None => px,
                    });
                }
                any = true;
            }
            Some(_) => {
                let word_start = c.i;
                while c.peek().is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '-') {
                    c.bump();
                }
                let word = c.src[word_start..c.i].to_ascii_lowercase();
                match word.as_str() {
                    "and" if any || had_type => {
                        had_type = false;
                        c.skip_ws();
                        if c.peek() != Some('(') {
                            return Err(diag(c.pos(), "expected '(' after 'and'"));
                        }
                        continue;
                    }
                    "screen" | "all" if !any && !had_type => {
                        had_type = true;
                        continue;
                    }
                    "" => {
                        let ch = c.peek().unwrap_or(' ');
                        return Err(diag(pos, format!("unexpected '{ch}' in @media; {SUPPORTED}")));
                    }
                    "not" | "or" => return Err(diag(pos, format!("'{word}' is not supported in @media; {SUPPORTED}"))),
                    _ => return Err(diag(pos, format!("unsupported media type or keyword '{word}'; {SUPPORTED}"))),
                }
            }
        }
        // After a feature: only 'and' or the end may follow.
        c.skip_ws();
        if !c.eof() && !c.starts_with_ci("and") && c.peek() != Some(',') {
            return Err(diag(c.pos(), format!("expected 'and' between media conditions; {SUPPORTED}")));
        }
    }
}

fn parse_px(v: &str) -> Option<f32> {
    let num = match v.strip_suffix("px").or_else(|| v.strip_suffix("PX")) {
        Some(n) => n,
        None if v.parse::<f32>().ok() == Some(0.0) => v,
        None => return None,
    };
    num.parse::<f32>().ok().filter(|n| n.is_finite())
}

impl MediaQuery {
    /// True when a viewport of `(width, height)` px satisfies every bound.
    /// Bounds are inclusive, like CSS (`min-width: 600px` matches 600).
    pub fn matches(&self, viewport: (f32, f32)) -> bool {
        let (w, h) = viewport;
        self.min_width.is_none_or(|m| w >= m)
            && self.max_width.is_none_or(|m| w <= m)
            && self.min_height.is_none_or(|m| h >= m)
            && self.max_height.is_none_or(|m| h <= m)
    }
}

/// The file of an `@import` prelude: `"a.css"`, `'a.css'`, `url(a.css)` or
/// `url("a.css")`. Media lists after it are not supported.
fn import_href(prelude: &str) -> Option<String> {
    let p = prelude.trim();
    let inner = match p.strip_prefix("url(") {
        Some(rest) => rest.strip_suffix(')')?.trim(),
        None => p,
    };
    let unquoted = match inner.as_bytes().first() {
        Some(q @ (b'"' | b'\'')) => inner.strip_prefix(*q as char)?.strip_suffix(*q as char)?,
        _ if p.starts_with("url(") => inner,
        _ => return None,
    };
    (!unquoted.is_empty() && !unquoted.contains(['"', '\'', ' '])).then(|| unquoted.to_string())
}
