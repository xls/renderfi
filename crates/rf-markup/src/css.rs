//! CSS parsing: rules, declarations, `@media`. Recovers like browsers do:
//! a bad declaration is skipped up to the next `;`, a bad rule up to the end
//! of its `{}` block.

use crate::cursor::{Cursor, MAX_DIAGNOSTICS, diag};
use crate::selector::parse_selector_list;
use crate::{DeclSpan, Declaration, Diagnostic, MaterialQuery, MediaQuery, Mode, Pos, Rule, RuleSpan, Selector, SheetSpans, Span, Stylesheet};

/// Parse a whole stylesheet. `base` is the position of the first char of
/// `src`. `spans`: keep byte spans; the number is the byte offset of `src`
/// in its file (not 0 for a `<style>` block inside markup). `values`:
/// see [`crate::ParseOptions::values`].
pub(crate) fn parse_stylesheet_at(src: &str, base: Pos, spans: Option<u32>, values: Option<crate::ValueCheck>) -> (Stylesheet, Vec<Diagnostic>) {
    let mut p = CssParser::new(src, base);
    p.values = values;
    p.spans = spans.map(|_| SheetSpans::default());
    p.offset = spans.unwrap_or(0) as usize;
    let mut rules = Vec::new();
    p.parse_rules(&Scope::default(), None, &mut rules);
    (Stylesheet { rules, keyframes: p.keyframes, imports: p.imports, scope: 0, spans: p.spans.map(Box::new), layers: p.layers, properties: p.properties, font_faces: p.font_faces }, p.diags)
}

/// Parse a declaration list (the `style` attribute).
pub(crate) fn parse_declarations_at(src: &str, base: Pos) -> (Vec<Declaration>, Vec<Diagnostic>) {
    let mut p = CssParser::new(src, base);
    let decls = p.parse_decl_list(None);
    (decls, p.diags)
}

/// The blocks around the rules being parsed.
#[derive(Clone, Default)]
struct Scope {
    media: Option<MediaQuery>,
    at: Option<std::sync::Arc<crate::AtRules>>,
}

impl Scope {
    /// This scope with `change` made to its at-rules.
    fn with(&self, change: impl FnOnce(&mut crate::AtRules)) -> Scope {
        let mut at = self.at.as_deref().cloned().unwrap_or_default();
        change(&mut at);
        Scope { media: self.media, at: Some(std::sync::Arc::new(at)) }
    }
}

struct CssParser<'a> {
    /// `@layer` names, in the order they are first named.
    layers: Vec<String>,
    properties: Vec<crate::PropertyRule>,
    font_faces: Vec<crate::FontFace>,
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
    /// The engine's check of `@property` initial values.
    values: Option<crate::ValueCheck>,
}

/// What stopped a scan of balanced CSS text.
#[derive(PartialEq)]
enum Stop {
    Eof,
    Char(char),
}

impl<'a> CssParser<'a> {
    fn new(src: &'a str, base: Pos) -> CssParser<'a> {
        CssParser { layers: Vec::new(), properties: Vec::new(), font_faces: Vec::new(), c: Cursor::new(src, base), diags: Vec::new(), keyframes: Vec::new(), imports: Vec::new(), spans: None, offset: 0, record: false, values: None }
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
    fn parse_rules(&mut self, scope: &Scope, block_open: Option<Pos>, out: &mut Vec<Rule>) {
        loop {
            if self.full() {
                return;
            }
            self.skip_trivia();
            match self.c.peek() {
                None => {
                    if let Some(pos) = block_open {
                        self.error(pos, "unclosed '{' of an at-rule block; add '}'");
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
                Some('@') => self.at_rule(scope, None, block_open.is_some(), out),
                Some(_) => self.qualified_rule(scope, None, out),
            }
        }
    }

    /// A rule: selectors and a `{}` block. `parent`: the selectors of the
    /// rule this one is nested in (CSS nesting).
    fn qualified_rule(&mut self, scope: &Scope, parent: Option<&[Selector]>, out: &mut Vec<Rule>) {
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
        let selectors = match parent {
            None => parse_selector_list(prelude, pos),
            Some(parent) => nested_selectors(parent, prelude, pos),
        };
        match selectors {
            Ok(selectors) => {
                let selectors_span = self.span(start, start + prelude.trim_end().len());
                self.rule_body(scope, &selectors, Some((start, selectors_span)), pos, open, out);
            }
            Err(d) => {
                let msg = format!("{}; the rule was skipped", d.message);
                self.error(d.pos, msg);
                self.skip_block(open);
            }
        }
    }

    /// The block of a rule, after its `{`, through its `}`: declarations,
    /// nested rules and nested at-rules (CSS nesting). The declarations
    /// before the first nested rule make the rule itself; declarations
    /// after a nested rule make one more rule with the same selectors, so
    /// the order of the source holds. `head`: the byte offset where the
    /// rule starts and the span of its selectors (none for the block of an
    /// at-rule nested in a rule).
    fn rule_body(&mut self, scope: &Scope, selectors: &[Selector], head: Option<(usize, Span)>, pos: Pos, open: Pos, out: &mut Vec<Rule>) {
        let block_start = self.c.i;
        let mut decls = Vec::new();
        // the rule of the declarations before the first nested rule
        let mut first: Option<usize> = None;
        let mut chunk_start = block_start;
        let mut first_decl = self.spans.as_ref().map_or(0, |s| s.decls.len());
        loop {
            if self.full() {
                break;
            }
            self.skip_trivia();
            match self.c.peek() {
                None => {
                    self.error(open, "unclosed '{'; add '}'");
                    break;
                }
                Some(';') => {
                    self.c.bump();
                }
                Some('}') => {
                    self.c.bump();
                    break;
                }
                Some(ch) => {
                    if ch != '@' && !self.nested_rule_ahead() {
                        self.record = self.spans.is_some();
                        self.parse_declaration(&[';', '}'], &mut decls);
                        self.record = false;
                        continue;
                    }
                    // the declarations so far make a rule before the nested one
                    if (first.is_none() && head.is_some()) || !decls.is_empty() {
                        let at = self.push_rule(scope, selectors, std::mem::take(&mut decls), pos, (chunk_start, self.c.i), first_decl, out);
                        first.get_or_insert(at);
                    }
                    if ch == '@' {
                        self.at_rule(scope, Some(selectors), true, out);
                    } else {
                        self.qualified_rule(scope, Some(selectors), out);
                    }
                    chunk_start = self.c.i;
                    first_decl = self.spans.as_ref().map_or(0, |s| s.decls.len());
                }
            }
        }
        let end = self.c.i;
        if (first.is_none() && head.is_some()) || !decls.is_empty() {
            let at = self.push_rule(scope, selectors, decls, pos, (chunk_start, end), first_decl, out);
            first.get_or_insert(at);
        }
        // the first rule spans the whole rule as written
        if let (Some(at), Some((start, selectors_span))) = (first, head) {
            // (an unclosed block ends at the end of the text)
            let block_end = if self.c.src[..end].ends_with('}') { end - 1 } else { end };
            let (rule, block) = (self.span(start, end), self.span(block_start, block_end.max(block_start)));
            if let Some(r) = self.spans.as_mut().and_then(|s| s.rules.get_mut(at)) {
                r.rule = rule;
                r.selectors = selectors_span;
                r.block = block;
            }
        }
    }

    /// Add a rule to `out`, with its spans when they are kept. `text`: the
    /// bytes of its declarations. Returns its index.
    #[allow(clippy::too_many_arguments)]
    fn push_rule(&mut self, scope: &Scope, selectors: &[Selector], declarations: Vec<Declaration>, pos: Pos, text: (usize, usize), first_decl: usize, out: &mut Vec<Rule>) -> usize {
        let block = self.span(text.0, text.1);
        if let Some(spans) = &mut self.spans {
            // the spans stay in step with the rules, also after rules without spans
            spans.rules.resize(out.len(), RuleSpan { first_decl: first_decl as u32, ..RuleSpan::default() });
            spans.rules.push(RuleSpan { rule: block, selectors: Span::default(), block, first_decl: first_decl as u32 });
        }
        out.push(Rule { selectors: selectors.to_vec(), declarations, media: scope.media, pos, at: scope.at.clone() });
        out.len() - 1
    }

    /// Does a nested rule start here, not a declaration? It does when a
    /// `{` comes before the next `;` or `}`. Custom properties may hold
    /// `{}` in their values, so `--name:` is always a declaration.
    fn nested_rule_ahead(&mut self) -> bool {
        if self.c.starts_with("--") {
            return false;
        }
        let (save, n) = (self.c.clone(), self.diags.len());
        let (stop, _, _) = self.scan(&['{', ';', '}']);
        self.c = save;
        self.diags.truncate(n);
        stop == Stop::Char('{')
    }

    /// Note a layer name (and the layers it is in), in first-named order.
    fn note_layer(&mut self, name: &str) {
        if let Some((parent, _)) = name.rsplit_once('.') {
            self.note_layer(parent);
        }
        if !self.layers.iter().any(|l| l == name) {
            self.layers.push(name.to_string());
        }
    }

    /// `@layer`, `@supports`, `@container` and `@property`. Returns false
    /// when `name` is none of them.
    #[allow(clippy::too_many_arguments)]
    fn web_at_rule(&mut self, scope: &Scope, parent: Option<&[Selector]>, name: &str, prelude: &str, pos: Pos, block: Option<Pos>, nested: bool, out: &mut Vec<Rule>) -> bool {
        let outer_layer = scope.at.as_ref().and_then(|a| a.layer.clone());
        let full = |n: &str| match &outer_layer {
            Some(p) => format!("{p}.{n}"),
            None => n.to_string(),
        };
        let valid = |n: &str| !n.is_empty() && n.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
        match (name, block) {
            // `@layer reset, base;` says the order
            ("layer", None) => {
                for n in prelude.split(',').map(str::trim) {
                    if valid(n) {
                        self.note_layer(&full(n));
                    } else {
                        self.error(pos, format!("'{n}' is not a layer name; write @layer reset, base;"));
                    }
                }
            }
            ("layer", Some(open)) => {
                let n = prelude.trim();
                // a layer without a name is a layer of its own
                let layer = if n.is_empty() { full(&format!("\0{}:{}", pos.line, pos.col)) } else { full(n) };
                if !n.is_empty() && !valid(n) {
                    self.error(pos, format!("'{n}' is not a layer name; write @layer base {{ ... }}"));
                    self.skip_block(open);
                    return true;
                }
                self.note_layer(&layer);
                self.group_block(&scope.with(|a| a.layer = Some(layer)), parent, pos, open, out);
            }
            ("supports", Some(open)) => match crate::atrule::parse_supports(prelude, pos) {
                Ok(cond) => {
                    let inner = scope.with(|a| {
                        a.supports = Some(match a.supports.take() {
                            Some(outer) => crate::Supports::And(vec![outer, cond]),
                            None => cond,
                        })
                    });
                    self.group_block(&inner, parent, pos, open, out)
                }
                Err(d) => {
                    self.error(d.pos, format!("{}; the @supports block was skipped", d.message));
                    self.skip_block(open);
                }
            },
            ("container", Some(open)) => {
                let query = match crate::atrule::parse_container(prelude, pos) {
                    Ok(_) if scope.at.as_ref().is_some_and(|a| a.container.is_some()) => Err(diag(pos, "@container inside @container is not supported; use one query")),
                    r => r,
                };
                match query {
                    Ok(q) => self.group_block(&scope.with(|a| a.container = Some(q)), parent, pos, open, out),
                    Err(d) => {
                        self.error(d.pos, format!("{}; the @container block was skipped", d.message));
                        self.skip_block(open);
                    }
                }
            }
            ("property", Some(open)) => {
                let decls = self.parse_decl_list(Some(open));
                if nested {
                    self.error(pos, "@property must be at the top level of the sheet");
                } else {
                    match crate::atrule::property_rule(prelude.trim(), &decls, pos, self.values) {
                        Ok(p) => self.properties.push(p),
                        Err(d) => self.error(d.pos, d.message),
                    }
                }
            }
            ("supports" | "container" | "property", None) => self.error(pos, format!("@{name} needs a '{{ ... }}' block")),
            _ => return false,
        }
        true
    }

    fn at_rule(&mut self, scope: &Scope, parent: Option<&[Selector]>, nested: bool, out: &mut Vec<Rule>) {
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
        if self.web_at_rule(scope, parent, &name, prelude, pos, has_block.then_some(open), nested, out) {
            return;
        }
        if name == "font-face" && has_block {
            let decls = self.parse_decl_list(Some(open));
            if nested {
                self.error(pos, "@font-face must be at the top level of the sheet");
                return;
            }
            let mut warnings = Vec::new();
            match crate::atrule::font_face(&decls, pos, &mut |p, m| warnings.push((p, m))) {
                Ok(face) => self.font_faces.push(face),
                Err(d) => self.error(d.pos, format!("{}; the @font-face rule was skipped", d.message)),
            }
            for (p, m) in warnings {
                self.error(p, m);
            }
            return;
        }
        if name != "media" {
            let hint = match name.as_str() {
                "namespace" => "; renderfi has no XML namespaces: leave it out",
                "page" => "; there is no printing: leave it out",
                _ => "",
            };
            self.error(pos, format!("unsupported at-rule '@{name}' was skipped; supported: @media, @keyframes, @import, @layer, @supports, @container, @property, @font-face{hint}"));
            if has_block {
                self.skip_block(open);
            }
            return;
        }
        if !has_block {
            self.error(pos, "@media needs a '{ ... }' block of rules");
            return;
        }
        match parse_media(prelude, prelude_pos) {
            // @media inside @media: both must hold
            Ok(mq) => match scope.media.map_or(Some(mq), |outer| outer.and(&mq)) {
                Some(media) => self.group_block(&Scope { media: Some(media), at: scope.at.clone() }, parent, pos, open, out),
                // (two conditions that never hold together)
                None => self.skip_block(open),
            },
            Err(d) => {
                let msg = format!("{}; the @media block was skipped", d.message);
                self.error(d.pos, msg);
                self.skip_block(open);
            }
        }
    }

    /// The block of `@media`, `@supports`, `@container` or `@layer`, after
    /// its `{`: rules, or, inside a rule (`parent`), the body of a rule
    /// with the parent's selectors.
    fn group_block(&mut self, scope: &Scope, parent: Option<&[Selector]>, pos: Pos, open: Pos, out: &mut Vec<Rule>) {
        match parent {
            Some(selectors) => self.rule_body(scope, selectors, None, pos, open, out),
            None => self.parse_rules(scope, Some(open), out),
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
            let decls = self.parse_decl_list(Some(block));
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
        crate::shorthand::expand_keyframes(&mut frames);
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
                Some(_) => self.parse_declaration(stops, &mut out),
            }
        }
    }

    /// Parse one declaration (the cursor is on its name) into `out`; its
    /// longhands when it is a shorthand. A bad one is reported and skipped.
    fn parse_declaration(&mut self, stops: &[char], out: &mut Vec<Declaration>) {
        let pos = self.c.pos();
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
            return;
        }
        self.skip_trivia();
        if self.c.peek() != Some(':') {
            let found = self.c.peek().map_or("the end".to_string(), |ch| format!("'{ch}'"));
            self.error(self.c.pos(), format!("expected ':' after property name '{raw_name}', found {found}"));
            self.skip_decl(stops);
            return;
        }
        self.c.bump();
        let value_start = self.c.i;
        let (_, raw_value, ok) = self.scan(stops);
        let value_end = self.c.i;
        if !ok {
            return; // already reported; the scan stopped at the next ';'
        }
        let name = if custom { raw_name.to_string() } else { raw_name.to_ascii_lowercase() };
        let (value, important) = match split_important(&raw_value, custom) {
            Ok(v) => v,
            Err(msg) => {
                self.error(pos, format!("{msg} in '{name}'"));
                return;
            }
        };
        if value.is_empty() && !custom {
            self.error(pos, format!("missing value for '{name}'; write '{name}: <value>'"));
            return;
        }
        // shorthands become their longhands here
        let decl = Declaration { name, value: value.to_string(), important, pos };
        let first = out.len();
        let expanded = if custom || crate::shorthand::family_of(&decl.name).is_some() { crate::Expanded::No } else { crate::shorthand::expand_decl(&decl, out) };
        match expanded {
            crate::Expanded::Yes => {}
            crate::Expanded::No => out.push(decl),
            crate::Expanded::Invalid => {
                self.error(pos, format!("'{}' is not a value of '{}'", decl.value, decl.name));
                return;
            }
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
                // (every longhand of a shorthand has the shorthand's span)
                spans.decls.extend(std::iter::repeat_n(DeclSpan { decl, value: v }, out.len() - first));
            }
        }
    }

    /// Skip a bad declaration up to the next `;` (or block end).
    fn skip_decl(&mut self, stops: &[char]) {
        let n = self.diags.len();
        self.scan(stops);
        self.diags.truncate(n);
    }
}

/// The selectors of a nested rule (CSS nesting): `prelude` with `&` for
/// the selectors of the rule around it, `parent`. A selector without `&`
/// gets one in front (`.b` is `& .b`, `> .b` is `& > .b`).
///
/// As in CSS, `&` means `:is(parent)`, and counts as the most specific
/// parent selector. Where the result is the same, the parent's selectors
/// are written in place of `&` instead, since plain selectors match
/// faster than `:is()`: always for an `&` at the start, and anywhere for
/// a parent of one compound (`.a`, `button:hover`).
pub(crate) fn nested_selectors(parent: &[Selector], prelude: &str, pos: Pos) -> Result<Vec<Selector>, Diagnostic> {
    let texts: Vec<String> = parent.iter().map(Selector::to_string).collect();
    let list = texts.join(", ");
    let most = parent.iter().map(|s| s.specificity).max().unwrap_or_default();
    let one_compound = parent.len() == 1 && parent[0].parts.len() == 1;
    let mut out = Vec::new();
    for item in split_top_level(prelude, ',') {
        let item = item.trim();
        if item.is_empty() {
            return Err(diag(pos, "expected a selector, found nothing"));
        }
        let mut amps = ampersands(item);
        let item = if amps.is_empty() {
            amps.push(0);
            format!("& {item}")
        } else {
            item.to_string()
        };
        // the specificity: the selector without `&`, plus the parent's for every `&`
        let probe = replace_at(&item, &amps, |_| format!(":where({list})"));
        let base = match parse_selector_list(&probe, pos)?.as_slice() {
            [one] => one.specificity,
            _ => return Err(diag(pos, "a nested selector must not hold a list")),
        };
        let k = amps.len() as u16;
        let spec = (base.0.saturating_add(most.0.saturating_mul(k)), base.1.saturating_add(most.1.saturating_mul(k)), base.2.saturating_add(most.2.saturating_mul(k)));
        let written: Vec<String> = if parent.len() == 1 {
            vec![replace_at(&item, &amps, |at| if at == 0 || one_compound { texts[0].clone() } else { format!(":is({})", texts[0]) })]
        } else if amps == [0] {
            texts.iter().map(|t| replace_at(&item, &amps, |_| t.clone())).collect()
        } else {
            vec![replace_at(&item, &amps, |_| format!(":is({list})"))]
        };
        for text in written {
            for mut sel in parse_selector_list(&text, pos)? {
                sel.specificity = spec;
                out.push(sel);
            }
        }
    }
    Ok(out)
}

/// The parts of `text` between top-level `sep` chars (outside brackets
/// and strings).
pub(crate) fn split_top_level(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start, mut escaped) = (0i32, None, 0, false);
    for (i, ch) in text.char_indices() {
        match (quote, ch) {
            _ if escaped => escaped = false,
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out
}

/// The byte offsets of the `&` chars of a selector (outside strings).
fn ampersands(text: &str) -> Vec<usize> {
    let (mut out, mut quote, mut escaped) = (Vec::new(), None, false);
    for (i, ch) in text.char_indices() {
        match (quote, ch) {
            _ if escaped => escaped = false,
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '&') => out.push(i),
            _ => {}
        }
    }
    out
}

/// `text` with the one-byte char at each of `at` replaced by `with(offset)`.
fn replace_at(text: &str, at: &[usize], with: impl Fn(usize) -> String) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut last = 0;
    for &i in at {
        out.push_str(&text[last..i]);
        out.push_str(&with(i));
        last = i + 1;
    }
    out.push_str(&text[last..]);
    out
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
        "supported: (min-width: Npx), (max-width: Npx), (min-height: Npx), (max-height: Npx), (renderfi-mode: release|debug|editor), (prefers-reduced-motion: reduce|no-preference), (window-material: none|blur|mica|acrylic|vibrancy|any) joined with 'and'";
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
                // the range form: (width > 400px), (height <= 90px)
                if matches!(name.as_str(), "width" | "height" | "inline-size" | "block-size") {
                    range_feature(&mut c, &name, &mut mq, pos)?;
                    any = true;
                    c.skip_ws();
                    if !c.eof() && !c.starts_with_ci("and") && c.peek() != Some(',') {
                        return Err(diag(c.pos(), format!("expected 'and' between media conditions; {SUPPORTED}")));
                    }
                    continue;
                }
                let is_mode = name == "renderfi-mode";
                let is_material = name == "window-material";
                let is_motion = name == "prefers-reduced-motion";
                let mut unused = None;
                let slot = match name.as_str() {
                    "min-width" => &mut mq.min_width,
                    "max-width" => &mut mq.max_width,
                    "min-height" => &mut mq.min_height,
                    "max-height" => &mut mq.max_height,
                    _ if is_mode || is_material || is_motion => &mut unused,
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
                } else if is_motion {
                    // the user's "reduce motion" setting (`MediaEnv::reduced_motion`)
                    let reduce = match v.to_ascii_lowercase().as_str() {
                        "reduce" => true,
                        "no-preference" => false,
                        _ => return Err(diag(vpos, format!("'{v}' is not a value of prefers-reduced-motion; write reduce or no-preference"))),
                    };
                    if mq.reduced_motion.is_some_and(|r| r != reduce) {
                        return Err(diag(vpos, "reduce and no-preference in one @media never hold together"));
                    }
                    mq.reduced_motion = Some(reduce);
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

/// `(width > 400px)` and its relatives, after the name: the operator, the
/// length and the `)`.
fn range_feature(c: &mut Cursor, name: &str, mq: &mut MediaQuery, pos: Pos) -> Result<(), Diagnostic> {
    let op_start = c.i;
    while c.peek().is_some_and(|ch| matches!(ch, '<' | '>' | '=' | ':')) {
        c.bump();
    }
    let op = &c.src[op_start..c.i];
    let v_start = c.i;
    while c.peek().is_some_and(|ch| ch != ')') {
        c.bump();
    }
    let v = c.src[v_start..c.i].trim();
    if c.peek() != Some(')') {
        return Err(diag(pos, "unclosed '(' in the condition; add ')'"));
    }
    c.bump();
    let px = parse_px(v).ok_or_else(|| diag(pos, format!("'{v}' is not a valid length for '{name}'; write a number with 'px' (e.g. 600px)")))?;
    let (min, max) = if matches!(name, "width" | "inline-size") { (&mut mq.min_width, &mut mq.max_width) } else { (&mut mq.min_height, &mut mq.max_height) };
    let (low, high) = match op {
        ">=" => (Some(px), None),
        ">" => (Some(px.next_up()), None),
        "<=" => (None, Some(px)),
        "<" => (None, Some(px.next_down())),
        "=" | ":" => (Some(px), Some(px)),
        _ => return Err(diag(pos, format!("expected <, <=, >, >= or = after '{name}', found '{op}'"))),
    };
    if let Some(l) = low {
        *min = Some(min.map_or(l, |old| old.max(l)));
    }
    if let Some(h) = high {
        *max = Some(max.map_or(h, |old| old.min(h)));
    }
    Ok(())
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

    /// The query that holds when both hold (`@media` inside `@media`), or
    /// `None` when they never hold together.
    pub fn and(&self, other: &MediaQuery) -> Option<MediaQuery> {
        fn tight(a: Option<f32>, b: Option<f32>, f: fn(f32, f32) -> f32) -> Option<f32> {
            match (a, b) {
                (Some(a), Some(b)) => Some(f(a, b)),
                (a, b) => a.or(b),
            }
        }
        fn same<T: PartialEq + Copy>(a: Option<T>, b: Option<T>) -> Result<Option<T>, ()> {
            match (a, b) {
                (Some(a), Some(b)) if a != b => Err(()),
                (a, b) => Ok(a.or(b)),
            }
        }
        Some(MediaQuery {
            min_width: tight(self.min_width, other.min_width, f32::max),
            max_width: tight(self.max_width, other.max_width, f32::min),
            min_height: tight(self.min_height, other.min_height, f32::max),
            max_height: tight(self.max_height, other.max_height, f32::min),
            mode: same(self.mode, other.mode).ok()?,
            material: same(self.material, other.material).ok()?,
            reduced_motion: same(self.reduced_motion, other.reduced_motion).ok()?,
        })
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
