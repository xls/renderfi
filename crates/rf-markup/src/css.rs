//! CSS parsing: rules, declarations, `@media`. Recovers like browsers do:
//! a bad declaration is skipped up to the next `;`, a bad rule up to the end
//! of its `{}` block.

use crate::cursor::{Cursor, MAX_DIAGNOSTICS, diag};
use crate::selector::parse_selector_list;
use crate::{DeclSpan, Declaration, Diagnostic, MediaQuery, Pos, Rule, RuleSpan, Selector, SheetSpans, Span, Stylesheet};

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
    (Stylesheet { rules, keyframes: p.keyframes, imports: p.imports, scope: 0, spans: p.spans.map(Box::new), layers: p.layers, properties: p.properties, font_faces: p.font_faces, position_tries: p.position_tries, counter_styles: p.counter_styles, custom_media: p.custom_media }, p.diags)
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
    media: Option<crate::Media>,
    at: Option<std::sync::Arc<crate::AtRules>>,
}

impl Scope {
    /// This scope with `change` made to its at-rules.
    fn with(&self, change: impl FnOnce(&mut crate::AtRules)) -> Scope {
        let mut at = self.at.as_deref().cloned().unwrap_or_default();
        change(&mut at);
        Scope { media: self.media.clone(), at: Some(std::sync::Arc::new(at)) }
    }
}

struct CssParser<'a> {
    /// `@layer` names, in the order they are first named.
    layers: Vec<String>,
    properties: Vec<crate::PropertyRule>,
    font_faces: Vec<crate::FontFace>,
    position_tries: Vec<crate::PositionTry>,
    counter_styles: Vec<crate::CounterStyle>,
    custom_media: Vec<crate::CustomMedia>,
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
    /// How many `{` blocks are open around the cursor.
    depth: usize,
    /// How deep the brackets of the last [`CssParser::scan`] went.
    scan_depth: usize,
}

/// How deep `{}` blocks can be inside each other (nested rules and
/// at-rules). The parser calls itself once per level. Deeper blocks are
/// skipped with an error.
const MAX_BLOCK_DEPTH: usize = 32;

/// The longest selector text that CSS nesting may build. Each level can
/// write the parent's selectors more than once (`& &`), so the text can
/// double per level.
const MAX_NESTED_SELECTOR: usize = 64 * 1024;

/// What stopped a scan of balanced CSS text.
#[derive(PartialEq)]
enum Stop {
    Eof,
    Char(char),
}

impl<'a> CssParser<'a> {
    fn new(src: &'a str, base: Pos) -> CssParser<'a> {
        CssParser { layers: Vec::new(), properties: Vec::new(), font_faces: Vec::new(), position_tries: Vec::new(), counter_styles: Vec::new(), custom_media: Vec::new(), c: Cursor::new(src, base), diags: Vec::new(), keyframes: Vec::new(), imports: Vec::new(), spans: None, offset: 0, record: false, values: None, depth: 0, scan_depth: 0 }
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
        self.scan_depth = 0;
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
                '(' | '[' | '{' => {
                    depth.push((ch, pos));
                    self.scan_depth = self.scan_depth.max(depth.len());
                }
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
        let selectors = selectors.and_then(|s| element_pseudo(s, pos));
        match selectors {
            Ok((selectors, pseudo)) => {
                let selectors_span = self.span(start, start + prelude.trim_end().len());
                let first = out.len();
                self.rule_body(scope, &selectors, Some((start, selectors_span)), pos, open, out);
                if let Some(pseudo) = pseudo {
                    for r in &mut out[first..] {
                        rename_for(pseudo, &mut r.declarations, &mut |p, m| self.diags.push(diag(p, m)));
                    }
                }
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
        if self.too_deep(open) {
            return;
        }
        self.depth += 1;
        self.rule_body_inner(scope, selectors, head, pos, open, out);
        self.depth -= 1;
    }

    /// At the block depth limit: report it, skip the block (its `{` is
    /// consumed) and return true.
    fn too_deep(&mut self, open: Pos) -> bool {
        if self.depth < MAX_BLOCK_DEPTH {
            return false;
        }
        self.error(open, format!("blocks are nested more than {MAX_BLOCK_DEPTH} deep; the block was skipped"));
        self.skip_block(open);
        true
    }

    fn rule_body_inner(&mut self, scope: &Scope, selectors: &[Selector], head: Option<(usize, Span)>, pos: Pos, open: Pos, out: &mut Vec<Rule>) {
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
        let mut selectors = selectors.to_vec();
        if scope.at.as_ref().is_some_and(|a| a.starting) {
            // (the subject of each selector matches only in its starting style)
            for s in &mut selectors {
                if let Some(last) = s.parts.last_mut().filter(|c| !c.pseudo.contains(&crate::PseudoClass::Starting)) {
                    last.pseudo.push(crate::PseudoClass::Starting);
                }
            }
        }
        out.push(Rule { selectors, declarations, media: scope.media.clone(), pos, at: scope.at.clone() });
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
        // (at most 16 parts: every part is one layer inside the one before)
        let valid = |n: &str| !n.is_empty() && n.split('.').count() <= 16 && n.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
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
                // (inside another `@container`: both hold)
                let outer = scope.at.as_ref().and_then(|a| a.container.clone()).map(Box::new);
                let query = crate::atrule::parse_container(prelude, pos).map(|q| crate::ContainerQuery { outer, ..q });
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
            ("scope", Some(open)) => {
                // @scope (start) [to (end)] { rules }: the rules as if nested in `start`
                let p = prelude.trim();
                let (start, end) = match p.find(") to") {
                    Some(at) => (&p[..=at], Some(p[at + 4..].trim())),
                    None => (p, None),
                };
                let inner = start.trim().strip_prefix('(').and_then(|s| s.strip_suffix(')'));
                let parsed = match inner {
                    Some(sel) => match parent {
                        Some(outer) => nested_selectors(outer, sel, pos),
                        None => parse_selector_list(sel, pos),
                    },
                    None => Err(diag(pos, "@scope needs a selector in parentheses: @scope (.card) { ... }; @scope without one is not supported")),
                };
                // the lower limit: `to (.b)`, its `:scope` the root
                let limit = match end.map(|e| e.strip_prefix('(').and_then(|s| s.strip_suffix(')')).map(str::trim)) {
                    None => Ok(None),
                    Some(Some(sel)) if !sel.is_empty() => match &parsed {
                        Ok(root) => nested_selectors(root, sel, pos).map(Some),
                        Err(_) => Ok(None),
                    },
                    Some(_) => Err(diag(pos, "the lower limit of @scope needs a selector in parentheses: @scope (.card) to (.content) { ... }")),
                };
                match parsed.and_then(|root| limit.map(|l| (root, l))) {
                    Ok((root, limit)) => {
                        let first = out.len();
                        self.group_block(scope, Some(&root), pos, open, out);
                        if let Some(limit) = limit {
                            // the rules of the block hold only above the limit
                            let bound = Box::new(crate::ScopeLimit { root: root.clone(), limit });
                            for rule in &mut out[first..] {
                                for s in &mut rule.selectors {
                                    if let Some(last) = s.parts.last_mut() {
                                        last.pseudo.push(crate::PseudoClass::InScope(bound.clone()));
                                    }
                                }
                            }
                        }
                    }
                    Err(d) => {
                        self.error(d.pos, format!("{}; the @scope block was skipped", d.message));
                        self.skip_block(open);
                    }
                }
            }
            // @starting-style { rules }, also inside a rule: the starting
            // style of a node that appears (CSS Transitions 2)
            ("starting-style", Some(open)) => self.group_block(&scope.with(|a| a.starting = true), parent, pos, open, out),
            ("position-try", Some(open)) => {
                let decls = self.parse_decl_list(Some(open));
                if nested {
                    self.error(pos, "@position-try must be at the top level of the sheet");
                } else {
                    let mut warnings = Vec::new();
                    match crate::atrule::position_try(prelude.trim(), decls, pos, &mut |p, m| warnings.push((p, m))) {
                        Ok(t) => self.position_tries.push(t),
                        Err(d) => self.error(d.pos, d.message),
                    }
                    for (p, m) in warnings {
                        self.error(p, m);
                    }
                }
            }
            ("custom-media", None) => {
                let p = prelude.trim();
                let (name, query) = p.split_once(char::is_whitespace).unwrap_or((p, ""));
                let dashed = name.len() > 2 && name.starts_with("--") && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
                let query = query.trim();
                if nested {
                    self.error(pos, "@custom-media must be at the top level of the sheet");
                } else if !dashed || query.is_empty() {
                    self.error(pos, format!("'{p}' is not a custom media query; write @custom-media --narrow (max-width: 30em);"));
                } else {
                    let media = match query.to_ascii_lowercase().as_str() {
                        "true" => Ok(crate::Media::ALWAYS),
                        "false" => Ok(crate::Media::Or(Vec::new())),
                        _ => crate::media::parse_media_list(query, pos),
                    };
                    match media {
                        Ok(media) => self.custom_media.push(crate::CustomMedia { name: name.to_string(), media, when: None }),
                        Err(d) => self.error(d.pos, format!("{}; the @custom-media rule was skipped", d.message)),
                    }
                }
            }
            ("custom-media", Some(open)) => {
                self.error(pos, "@custom-media takes no block: @custom-media --narrow (max-width: 30em);");
                self.skip_block(open);
            }
            ("counter-style", Some(open)) => {
                let decls = self.parse_decl_list(Some(open));
                if nested {
                    self.error(pos, "@counter-style must be at the top level of the sheet");
                } else {
                    let mut warnings = Vec::new();
                    match crate::counter_style::counter_style_rule(prelude, &decls, pos, &mut |p, m| warnings.push((p, m))) {
                        Ok(c) => self.counter_styles.push(c),
                        Err(m) => self.error(pos, m),
                    }
                    for (p, m) in warnings {
                        self.error(p, m);
                    }
                }
            }
            ("supports" | "container" | "property" | "scope" | "starting-style" | "position-try" | "counter-style", None) => self.error(pos, format!("@{name} needs a '{{ ... }}' block")),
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
            match parse_import(prelude, prelude_pos) {
                Ok(mut imp) if !nested && out.is_empty() && self.keyframes.is_empty() => {
                    imp.pos = pos;
                    if let Some(l) = imp.layer.as_ref().filter(|l| !l.starts_with('\0')) {
                        let l = l.clone();
                        self.note_layer(&l);
                    }
                    self.imports.push(imp);
                }
                Ok(_) => self.error(pos, "@import must come before all rules; move it to the top"),
                Err(m) => self.error(pos, m),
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
            self.error(pos, format!("unsupported at-rule '@{name}' was skipped; supported: @media, @keyframes, @import, @layer, @supports, @container, @property, @font-face, @scope, @starting-style, @position-try, @counter-style, @custom-media{hint}"));
            if has_block {
                self.skip_block(open);
            }
            return;
        }
        if !has_block {
            self.error(pos, "@media needs a '{ ... }' block of rules");
            return;
        }
        match crate::media::parse_media_list(prelude, prelude_pos) {
            // @media inside @media: both must hold
            Ok(mq) => {
                let media = match scope.media.clone() {
                    Some(outer) => outer.and(mq),
                    None => mq,
                };
                self.group_block(&Scope { media: Some(media), at: scope.at.clone() }, parent, pos, open, out)
            }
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
            None => {
                if self.too_deep(open) {
                    return;
                }
                self.depth += 1;
                self.parse_rules(scope, Some(open), out);
                self.depth -= 1;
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
            let mut decls = self.parse_decl_list(Some(block));
            // `!important` in a keyframe is not allowed: the declaration is
            // dropped (CSS Animations 1)
            decls.retain(|d| !d.important);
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
        rf_util::sort::sort_by(&mut frames, |a, b| a.0.total_cmp(&b.0));
        crate::shorthand::expand_keyframes(&mut frames);
        self.keyframes.push(crate::Keyframes { name: name.to_string(), frames, pos, when: None });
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
        // (the value parsers call themselves once per bracket level)
        if self.scan_depth > rf_util::text::MAX_NESTING {
            self.error(pos, format!("the value of '{raw_name}' is nested more than {} deep; the declaration was skipped", rf_util::text::MAX_NESTING));
            return;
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

/// `::selection` and `::-webkit-scrollbar` rules become rules for the
/// element itself (their declarations get other names, see
/// [`rename_for`]). All selectors of the list must be of the same kind.
fn element_pseudo(mut selectors: Vec<Selector>, pos: Pos) -> Result<(Vec<Selector>, Option<crate::Generated>), Diagnostic> {
    use crate::Generated;
    let kind = |s: &Selector| s.parts.last().and_then(|c| c.generated).filter(|g| *g == Generated::Selection || g.is_scrollbar());
    let first = selectors.first().and_then(kind);
    if selectors.iter().any(|s| kind(s) != first) {
        return Err(diag(pos, "::selection and the ::-webkit-scrollbar parts cannot share a selector list with other selectors; write a rule of their own"));
    }
    if first.is_some() {
        for s in &mut selectors {
            if let Some(c) = s.parts.last_mut() {
                c.generated = None;
            }
        }
    }
    // a list of only `::first-line`, `::first-letter` and `::placeholder`
    // selectors: its declarations are checked (see `rename_for`)
    let part = |s: &Selector| s.parts.last().and_then(|c| c.generated).filter(|g| g.is_text_part());
    if first.is_none() && selectors.iter().all(|s| part(s).is_some()) {
        let letter = selectors.iter().any(|s| part(s) == Some(Generated::FirstLetter));
        let placeholder = selectors.iter().any(|s| part(s) == Some(Generated::Placeholder));
        return Ok((selectors, Some(if placeholder { Generated::Placeholder } else if letter { Generated::FirstLetter } else { Generated::FirstLine })));
    }
    Ok((selectors, first))
}

/// Can a `::first-line` or `::first-letter` rule set `name`? The font,
/// color, background color and text properties, as on the web. Custom
/// properties too.
fn text_part_takes(name: &str) -> bool {
    name.starts_with("--")
        || name.starts_with("font")
        || name.starts_with("text-decoration")
        || name.starts_with("text-underline")
        || matches!(name, "color" | "background-color" | "letter-spacing" | "word-spacing" | "line-height" | "text-shadow" | "text-transform" | "vertical-align" | "-webkit-font-smoothing" | "text-rendering")
}

/// Can a `::placeholder` rule set `name`? What a `::first-line` rule
/// takes (CSS Pseudo-Elements 4), and as in Chromium, whose placeholder
/// is a box of its own, `opacity` and `text-align`.
fn placeholder_takes(name: &str) -> bool {
    text_part_takes(name) || matches!(name, "opacity" | "text-align")
}

/// The declarations of a `::first-line`, `::first-letter` or
/// `::placeholder` rule that the text takes; the others are left out with
/// a warning. The other parts of `background` are left out quietly: only
/// its color is drawn.
fn text_part_decls(pseudo: crate::Generated, decls: &mut Vec<Declaration>, warn: &mut dyn FnMut(Pos, String)) {
    let letter = pseudo == crate::Generated::FirstLetter;
    let placeholder = pseudo == crate::Generated::Placeholder;
    let what = if placeholder { "::placeholder" } else if letter { "::first-letter" } else { "::first-line" };
    decls.retain_mut(|d| {
        let n = d.name.as_str();
        if placeholder && n == "placeholder-color" {
            // (the color of the placeholder is its `color` here)
            d.name = "color".to_string();
            return true;
        }
        if if placeholder { placeholder_takes(n) } else { text_part_takes(n) } {
            return true;
        }
        if n.starts_with("background-") {
            return false;
        }
        if letter && (n.starts_with("margin") || n.starts_with("padding") || n.starts_with("border")) {
            warn(d.pos, format!("'{n}' does nothing in a ::first-letter rule: as for a span, the margin, padding and border of a piece of text are not drawn"));
        } else if placeholder {
            warn(d.pos, format!("'{n}' does nothing in a {what} rule; it takes the font, color, opacity, background-color and text properties"));
        } else {
            warn(d.pos, format!("'{n}' does nothing in a {what} rule; it takes the font, color, background-color and text properties"));
        }
        false
    });
}

/// The declarations of a `::selection` rule as the element's own: `color`
/// is `selection-color`, `background-color` (and `background`) is
/// `selection-background-color`. Other properties are left out with a
/// warning. (The other pseudo-elements: see `text_part_decls` and
/// `scrollbar_decls`.)
fn rename_for(pseudo: crate::Generated, decls: &mut Vec<Declaration>, warn: &mut dyn FnMut(Pos, String)) {
    if pseudo.is_text_part() {
        return text_part_decls(pseudo, decls, warn);
    }
    if pseudo.is_scrollbar() {
        return scrollbar_decls(pseudo, decls, warn);
    }
    decls.retain_mut(|d| {
        let to = match d.name.as_str() {
            "color" => "selection-color",
            "background-color" => "selection-background-color",
            // (the longhands of `background`: only its color counts)
            "background-image" | "background-size" | "background-position" | "background-repeat" | "background-gradient-to" | "background-origin" | "background-clip" => return false,
            n => {
                warn(d.pos, format!("'{n}' does nothing in a ::selection rule; it takes color and background-color"));
                return false;
            }
        };
        d.name = to.to_string();
        true
    });
}

/// The declarations of a `::-webkit-scrollbar` rule (or of one of its
/// parts) as the scroll container's own: the scroll bar variables of
/// renderfi and `scrollbar-width`.
///
/// | rule | property | becomes |
/// |---|---|---|
/// | `::-webkit-scrollbar` | `display: none` | `scrollbar-width: none` |
/// | `::-webkit-scrollbar` | `width` (else `height`) | `--rf-scrollbar-size` and `--rf-scrollbar-hover-size` |
/// | `::-webkit-scrollbar`, `-track` | `background-color` | `--rf-scrollbar-track-color` |
/// | `::-webkit-scrollbar-thumb` | `background-color` | `--rf-scrollbar-color` |
/// | `::-webkit-scrollbar-thumb` | `border-radius` | `--rf-scrollbar-radius` |
/// | `::-webkit-scrollbar-thumb:hover` | `background-color` | `--rf-scrollbar-hover-color` |
/// | `::-webkit-scrollbar-thumb:active` | `background-color` | `--rf-scrollbar-active-color` |
///
/// The other parts of `background`, the borders (the inset of a thumb
/// with a transparent border), margins and shadows are left out quietly;
/// other properties with a warning. The corner, the buttons and the
/// resizer take nothing: the bars float and have none.
fn scrollbar_decls(pseudo: crate::Generated, decls: &mut Vec<Declaration>, warn: &mut dyn FnMut(Pos, String)) {
    use crate::Generated as G;
    let mut out: Vec<Declaration> = Vec::new();
    // (`height` counts only when there is no `width`: one size for both bars)
    let has_width = decls.iter().any(|d| d.name == "width");
    let what = match pseudo {
        G::Scrollbar => "::-webkit-scrollbar",
        G::ScrollbarTrack => "::-webkit-scrollbar-track",
        _ => "::-webkit-scrollbar-thumb",
    };
    for d in decls.drain(..) {
        let n = d.name.as_str();
        let radius = n.ends_with("radius") && n.starts_with("border");
        let quiet = (n.starts_with("background") && n != "background-color") || (n.starts_with("border") && !radius) || n.starts_with("margin") || n.starts_with("padding") || n.starts_with("--") || matches!(n, "box-shadow" | "outline");
        let to: &[&str] = match (pseudo, n) {
            (G::ScrollbarOther, _) => &[],
            (G::Scrollbar, "display") if d.value.trim().eq_ignore_ascii_case("none") => &["scrollbar-width"],
            (G::Scrollbar, "display") => &[],
            (G::Scrollbar, "width") => &["--rf-scrollbar-size", "--rf-scrollbar-hover-size"],
            (G::Scrollbar, "height") if !has_width => &["--rf-scrollbar-size", "--rf-scrollbar-hover-size"],
            (G::Scrollbar, "height") => &[],
            (G::Scrollbar | G::ScrollbarTrack, "background-color") => &["--rf-scrollbar-track-color"],
            (G::ScrollbarThumb, "background-color") => &["--rf-scrollbar-color"],
            (G::ScrollbarThumbHover, "background-color") => &["--rf-scrollbar-hover-color"],
            (G::ScrollbarThumbActive, "background-color") => &["--rf-scrollbar-active-color"],
            // (one radius for all corners: the first one that is set)
            (G::ScrollbarThumb, _) if radius && !out.iter().any(|o| o.name == "--rf-scrollbar-radius") => &["--rf-scrollbar-radius"],
            _ if quiet || radius => &[],
            _ => {
                warn(d.pos, format!("'{n}' does nothing in a {what} rule; ::-webkit-scrollbar takes display: none, width, height and background-color, ::-webkit-scrollbar-thumb takes background-color and border-radius (and :hover, :active), ::-webkit-scrollbar-track takes background-color"));
                &[]
            }
        };
        for name in to {
            let mut copy = d.clone();
            copy.name = name.to_string();
            if radius {
                // (`4px 4px`: the first value)
                copy.value = d.value.split_ascii_whitespace().next().unwrap_or("0").to_string();
            }
            out.push(copy);
        }
    }
    *decls = out;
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
        // (`:scope` in @scope is the scope's root: the same as `&`)
        let item = item.replace(":scope", "&");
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
            if text.len() > MAX_NESTED_SELECTOR {
                return Err(diag(pos, "the nested selector is too long: the rules are nested too deep with '&' in them"));
            }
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

impl MediaQuery {
    /// True when a viewport of `(width, height)` px satisfies every bound.
    /// Bounds are inclusive, like CSS (`min-width: 600px` matches 600).
    pub fn matches(&self, viewport: (f32, f32)) -> bool {
        let (w, h) = viewport;
        self.min_width.is_none_or(|m| w >= m)
            && self.max_width.is_none_or(|m| w <= m)
            && self.min_height.is_none_or(|m| h >= m)
            && self.max_height.is_none_or(|m| h <= m)
            && self.orientation.is_none_or(|landscape| landscape == (w > h))
            && (self.min_aspect.is_none() && self.max_aspect.is_none() || self.aspect_fits(w, h))
    }

    fn aspect_fits(&self, w: f32, h: f32) -> bool {
        let r = if h > 0.0 { w / h } else { f32::INFINITY };
        self.min_aspect.is_none_or(|m| r >= m) && self.max_aspect.is_none_or(|m| r <= m)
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
            reduced_transparency: same(self.reduced_transparency, other.reduced_transparency).ok()?,
            window_inactive: same(self.window_inactive, other.window_inactive).ok()?,
            orientation: same(self.orientation, other.orientation).ok()?,
            min_aspect: tight(self.min_aspect, other.min_aspect, f32::max),
            max_aspect: tight(self.max_aspect, other.max_aspect, f32::min),
            color_scheme: same(self.color_scheme, other.color_scheme).ok()?,
            contrast: same(self.contrast, other.contrast).ok()?,
            hover: same(self.hover, other.hover).ok()?,
            pointer: same(self.pointer, other.pointer).ok()?,
            any_hover: same(self.any_hover, other.any_hover).ok()?,
            any_pointer: self.any_pointer | other.any_pointer,
            min_resolution: tight(self.min_resolution, other.min_resolution, f32::max),
            max_resolution: tight(self.max_resolution, other.max_resolution, f32::min),
            high_range: same(self.high_range, other.high_range).ok()?,
        })
    }
}

/// An `@import` prelude: the file (`"a.css"`, `'a.css'`, `url(a.css)` or
/// `url("a.css")`), then `layer` or `layer(name)`, `supports(...)` and a
/// media list, each when written, in that order.
fn parse_import(prelude: &str, pos: Pos) -> Result<crate::Import, String> {
    let p = prelude.trim();
    let need = || "@import needs a file: @import \"theme.css\"; or @import url(theme.css);".to_string();
    // the file: up to the end of the string or of `url(...)`
    let end = if p.starts_with(['"', '\'']) {
        let q = p.as_bytes()[0] as char;
        p[1..].find(q).map(|i| i + 2)
    } else if p.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("url(")) {
        p.find(')').map(|i| i + 1)
    } else {
        None
    };
    let end = end.ok_or_else(need)?;
    let href = import_href(&p[..end]).ok_or_else(need)?;
    let mut rest = p[end..].trim_start();
    let mut imp = crate::Import { href, ..Default::default() };
    let word = |rest: &str, w: &str| rest.get(..w.len()).is_some_and(|h| h.eq_ignore_ascii_case(w)) && !rest[w.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
    if word(rest, "layer") {
        let after = rest[5..].trim_start();
        if let Some(inner) = rest[5..].strip_prefix('(') {
            let close = inner.find(')').ok_or("unclosed '(' of layer(; add ')'")?;
            let name = inner[..close].trim();
            let valid = !name.is_empty() && name.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
            if !valid {
                return Err(format!("'{name}' is not a layer name; write @import url(a.css) layer(base);"));
            }
            imp.layer = Some(name.to_string());
            rest = inner[close + 1..].trim_start();
        } else {
            imp.layer = Some(format!("\0import {} {}:{}", imp.href, pos.line, pos.col));
            rest = after;
        }
    }
    if rest.get(..9).is_some_and(|h| h.eq_ignore_ascii_case("supports(")) {
        let close = crate::atrule::closing(rest, 8).ok_or("unclosed '(' of supports(; add ')'")?;
        let inner = rest[9..close].trim();
        // `supports(display: grid)` is a declaration; else a condition
        let cond = if inner.starts_with('(') || inner.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("not ")) || inner.get(..9).is_some_and(|h| h.eq_ignore_ascii_case("selector(")) { inner.to_string() } else { format!("({inner})") };
        imp.supports = Some(crate::atrule::parse_supports(&cond, pos).map_err(|d| d.message)?);
        rest = rest[close + 1..].trim_start();
    }
    if !rest.is_empty() {
        imp.media = Some(crate::media::parse_media_list(rest, pos).map_err(|d| d.message)?);
    }
    Ok(imp)
}

/// The file of an `@import`: `"a.css"`, `'a.css'`, `url(a.css)` or
/// `url("a.css")`.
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
