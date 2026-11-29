//! The parser: tokens to a [`Module`]. It knows the part of GLSL that the
//! UI shaders use (see the head of lib.rs) and says so when it meets more.

use crate::ast::*;
use crate::lex::{Tok, Token, lex};

pub fn parse(source: &str, path: &str, stage: Stage) -> Result<Module, String> {
    let tokens = lex(source).map_err(|e| format!("{path}: {e}"))?;
    let mut p = Parser { tokens, pos: 0, structs: Vec::new() };
    let module = p.module(path, stage).map_err(|e| format!("{path}: {e}"))?;
    Ok(module)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// The struct names declared so far: they start declarations.
    structs: Vec<String>,
}

type R<T> = Result<T, String>;

/// Binary operators and their precedence (higher binds tighter).
pub const BINARY: &[(&str, u8)] = &[
    ("||", 2),
    ("&&", 3),
    ("|", 4),
    ("^", 5),
    ("&", 6),
    ("==", 7),
    ("!=", 7),
    ("<", 8),
    (">", 8),
    ("<=", 8),
    (">=", 8),
    ("<<", 9),
    (">>", 9),
    ("+", 10),
    ("-", 10),
    ("*", 11),
    ("/", 11),
    ("%", 11),
];

const ASSIGN: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn tok(&self) -> Option<&Tok> {
        self.peek().map(|t| &t.tok)
    }

    fn line(&self) -> usize {
        self.peek().or(self.tokens.last()).map_or(0, |t| t.line)
    }

    fn err<T>(&self, message: impl std::fmt::Display) -> R<T> {
        let found = match self.tok() {
            Some(t) => format!("{t:?}"),
            None => "the end".to_string(),
        };
        Err(format!("line {}: {message} (found {found})", self.line()))
    }

    fn is_punct(&self, p: &str) -> bool {
        matches!(self.tok(), Some(Tok::Punct(q)) if *q == p)
    }

    fn is_ident(&self, word: &str) -> bool {
        matches!(self.tok(), Some(Tok::Ident(w)) if w == word)
    }

    fn eat_punct(&mut self, p: &str) -> bool {
        let yes = self.is_punct(p);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn eat_ident(&mut self, word: &str) -> bool {
        let yes = self.is_ident(word);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat_punct(p) { Ok(()) } else { self.err(format!("expected `{p}`")) }
    }

    fn ident(&mut self) -> R<String> {
        match self.tok() {
            Some(Tok::Ident(w)) => {
                let w = w.clone();
                self.pos += 1;
                Ok(w)
            }
            _ => self.err("expected a name"),
        }
    }

    fn number(&mut self) -> R<u32> {
        match self.tok() {
            Some(Tok::Number(n)) => {
                let n = n.parse().map_err(|_| format!("line {}: expected a whole number", self.line()))?;
                self.pos += 1;
                Ok(n)
            }
            _ => self.err("expected a number"),
        }
    }

    /// The comment lines (and empty lines) before the next token.
    fn lead(&mut self) -> Vec<String> {
        let mut lead = Vec::new();
        while let Some(t) = self.peek() {
            if t.blank_before && t.own_line {
                lead.push(BLANK.to_string());
            }
            match &t.tok {
                Tok::Comment(c) if t.own_line => {
                    lead.push(c.clone());
                    self.pos += 1;
                }
                _ => break,
            }
        }
        lead
    }

    /// The comment at the end of the line `line`, if the next token is one.
    fn trail(&mut self, line: usize) -> Option<String> {
        match self.peek() {
            Some(Token { tok: Tok::Comment(c), own_line: false, line: l, .. }) if *l == line => {
                let c = c.clone();
                self.pos += 1;
                Some(c)
            }
            _ => None,
        }
    }

    fn last_line(&self) -> usize {
        self.tokens[self.pos - 1].line
    }

    fn directive(&self) -> Option<String> {
        match self.tok() {
            Some(Tok::Directive(d)) => Some(d.clone()),
            _ => None,
        }
    }

    // ---- declarations ----------------------------------------------------

    fn module(&mut self, path: &str, stage: Stage) -> R<Module> {
        if self.directive().is_some_and(|d| d.starts_with("version")) {
            self.pos += 1;
        }
        let mut items = self.items(false)?;
        // The comment at the head of the file, up to its first empty line.
        let mut head = Vec::new();
        if let Some(first) = items.first_mut() {
            let lead = &mut first.notes.lead;
            while lead.first().is_some_and(|l| l == BLANK) {
                lead.remove(0);
            }
            if let Some(end) = lead.iter().position(|l| l == BLANK) {
                head = lead.drain(..end).collect();
            }
        }
        Ok(Module { stage, path: path.to_string(), head, items })
    }

    /// Declarations up to the end of the file or, `in_cond`, to `#endif`.
    fn items(&mut self, in_cond: bool) -> R<Vec<Item>> {
        let mut items = Vec::new();
        loop {
            let lead = self.lead();
            let notes = Notes { lead, trail: None };
            let Some(token) = self.peek() else {
                if in_cond {
                    return self.err("`#endif` is missing");
                }
                if notes.lead.iter().any(|l| l != BLANK) {
                    return self.err("comments at the end of the file");
                }
                return Ok(items);
            };
            if let Tok::Directive(d) = &token.tok {
                let d = d.clone();
                let mut words = d.split_whitespace();
                let (word, name) = (words.next().unwrap_or(""), words.next().unwrap_or("").to_string());
                self.pos += 1;
                match word {
                    "endif" if in_cond => {
                        if notes.lead.iter().any(|l| l != BLANK) {
                            return self.err("comments before `#endif`: put them in front of a declaration");
                        }
                        return Ok(items);
                    }
                    "ifdef" | "ifndef" => {
                        let inner = self.items(true)?;
                        items.push(Item { kind: ItemKind::Cond { name, negate: word == "ifndef", items: inner }, notes });
                    }
                    "define" if words.next().is_none() => items.push(Item { kind: ItemKind::Define(name), notes }),
                    _ => return Err(format!("line {}: the preprocessor line `#{d}` is not supported", self.last_line())),
                }
                continue;
            }
            let mut item = self.item()?;
            item.notes.lead = notes.lead;
            item.notes.trail = self.trail(self.last_line());
            items.push(item);
        }
    }

    /// `layout(a, b = 1)`: the keys and values.
    fn layout(&mut self) -> R<Vec<(String, Option<u32>)>> {
        let mut out = Vec::new();
        if !self.eat_ident("layout") {
            return Ok(out);
        }
        self.expect("(")?;
        loop {
            let key = self.ident()?;
            let value = if self.eat_punct("=") { Some(self.number()?) } else { None };
            out.push((key, value));
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(out)
    }

    fn ty(&mut self) -> R<Type> {
        let name = self.ident()?;
        if let Some(t) = Type::from_glsl(&name) {
            return Ok(t);
        }
        if self.structs.contains(&name) {
            return Ok(Type::Struct(name));
        }
        Err(format!("line {}: unknown type `{name}`", self.last_line()))
    }

    fn is_type_start(&self) -> bool {
        match (self.tok(), self.tokens.get(self.pos + 1).map(|t| &t.tok)) {
            (Some(Tok::Ident(a)), Some(Tok::Ident(_))) => Type::from_glsl(a).is_some() || self.structs.contains(a),
            _ => false,
        }
    }

    fn fields(&mut self) -> R<Vec<Field>> {
        self.expect("{")?;
        let mut fields = Vec::new();
        loop {
            if !self.lead().iter().all(|l| l == BLANK) {
                return self.err("comments inside a struct go at the end of the field's line");
            }
            if self.eat_punct("}") {
                return Ok(fields);
            }
            let ty = self.ty()?;
            let name = self.ident()?;
            self.expect(";")?;
            let trail = self.trail(self.last_line());
            fields.push(Field { ty, name, trail });
        }
    }

    fn item(&mut self) -> R<Item> {
        let layout = self.layout()?;
        let get = |key: &str| layout.iter().find(|(k, _)| k == key).and_then(|(_, v)| *v);
        let has = |key: &str| layout.iter().any(|(k, _)| k == key);
        let mut quals = Vec::new();
        while let Some(Tok::Ident(w)) = self.tok() {
            if !["flat", "in", "out", "uniform", "readonly", "buffer", "const"].contains(&w.as_str()) {
                break;
            }
            quals.push(w.clone());
            self.pos += 1;
        }
        let q = |w: &str| quals.iter().any(|x| x == w);
        let line = self.line();
        let need = |key: &str| get(key).ok_or_else(|| format!("line {line}: the layout has no `{key}`"));
        let kind = if self.eat_ident("struct") {
            let name = self.ident()?;
            self.structs.push(name.clone());
            let fields = self.fields()?;
            self.expect(";")?;
            ItemKind::Struct { name, fields }
        } else if q("uniform") && self.is_ident("sampler2D") {
            self.pos += 1;
            let name = self.ident()?;
            self.expect(";")?;
            ItemKind::Texture { set: need("set")?, binding: need("binding")?, name }
        } else if q("uniform") {
            let block = self.ident()?;
            let fields = self.fields()?;
            let name = self.ident()?;
            self.expect(";")?;
            if has("push_constant") {
                ItemKind::Push { block, name, fields }
            } else {
                ItemKind::Uniform { set: need("set")?, binding: need("binding")?, block, name, fields }
            }
        } else if q("buffer") {
            if !q("readonly") || !has("std430") {
                return self.err("only readonly std430 buffers are supported");
            }
            let block = self.ident()?;
            self.expect("{")?;
            let elem = self.ident()?;
            if !self.structs.contains(&elem) {
                return self.err("a buffer holds an array of a struct");
            }
            let name = self.ident()?;
            self.expect("[")?;
            self.expect("]")?;
            self.expect(";")?;
            self.expect("}")?;
            self.expect(";")?;
            ItemKind::Storage { set: need("set")?, binding: need("binding")?, block, elem, name }
        } else if q("in") || q("out") {
            let ty = self.ty()?;
            let name = self.ident()?;
            self.expect(";")?;
            let location = need("location")?;
            if q("in") {
                ItemKind::Input { location, flat: q("flat"), ty, name }
            } else {
                ItemKind::Output { location, index: get("index").unwrap_or(0), flat: q("flat"), ty, name }
            }
        } else if q("const") {
            let ty = self.ty()?;
            let name = self.ident()?;
            self.expect("=")?;
            let value = self.expr()?;
            self.expect(";")?;
            ItemKind::Const { ty, name, value }
        } else {
            if !quals.is_empty() || !layout.is_empty() {
                return self.err("these qualifiers are not supported here");
            }
            let ty = self.ty()?;
            let name = self.ident()?;
            if self.eat_punct(";") {
                ItemKind::Private { ty, name }
            } else {
                let params = self.params()?;
                let body = self.block()?;
                ItemKind::Function { ret: ty, name, params, body }
            }
        };
        Ok(Item { kind, notes: Notes::default() })
    }

    fn params(&mut self) -> R<Vec<Param>> {
        self.expect("(")?;
        let mut params = Vec::new();
        if self.eat_punct(")") {
            return Ok(params);
        }
        if self.is_ident("void") && matches!(self.tokens.get(self.pos + 1).map(|t| &t.tok), Some(Tok::Punct(")"))) {
            self.pos += 2;
            return Ok(params);
        }
        loop {
            let out = self.eat_ident("out") || self.eat_ident("inout");
            self.eat_ident("in");
            let ty = self.ty()?;
            let name = self.ident()?;
            params.push(Param { ty, name, out });
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(params)
    }

    // ---- statements ------------------------------------------------------

    fn block(&mut self) -> R<Block> {
        self.expect("{")?;
        let open = self.trail(self.last_line());
        let mut block = Block { open, ..Block::default() };
        loop {
            let lead = self.lead();
            if self.eat_punct("}") {
                block.close = lead.into_iter().filter(|l| l != BLANK).collect();
                return Ok(block);
            }
            let stmts = self.stmt_or_cond(lead)?;
            block.stmts.extend(stmts);
        }
    }

    /// Statements up to `#endif`.
    fn cond_body(&mut self) -> R<Vec<Stmt>> {
        let mut out = Vec::new();
        loop {
            let lead = self.lead();
            if self.directive().is_some_and(|d| d == "endif") {
                self.pos += 1;
                if lead.iter().any(|l| l != BLANK) {
                    return self.err("comments before `#endif`: put them in front of a statement");
                }
                return Ok(out);
            }
            if self.peek().is_none() || self.is_punct("}") {
                return self.err("`#endif` is missing");
            }
            out.extend(self.stmt_or_cond(lead)?);
        }
    }

    fn stmt_or_cond(&mut self, lead: Vec<String>) -> R<Vec<Stmt>> {
        if let Some(d) = self.directive() {
            let mut words = d.split_whitespace();
            let (word, name) = (words.next().unwrap_or(""), words.next().unwrap_or("").to_string());
            if word != "ifdef" && word != "ifndef" {
                return self.err(format!("`#{d}` is not supported inside a function"));
            }
            self.pos += 1;
            let body = self.cond_body()?;
            let notes = Notes { lead, trail: None };
            return Ok(vec![Stmt { kind: StmtKind::Cond { name, negate: word == "ifndef", body }, notes }]);
        }
        let mut stmts = self.stmt()?;
        let trail = self.trail(self.last_line());
        if let Some(first) = stmts.first_mut() {
            first.notes.lead = lead;
        }
        if let Some(last) = stmts.last_mut() {
            last.notes.trail = trail;
        }
        Ok(stmts)
    }

    fn stmt(&mut self) -> R<Vec<Stmt>> {
        let one = |kind| Ok(vec![Stmt { kind, notes: Notes::default() }]);
        if self.is_punct("{") {
            return one(StmtKind::Block(self.block()?));
        }
        if self.eat_ident("if") {
            return one(self.if_rest()?);
        }
        if self.eat_ident("for") {
            self.expect("(")?;
            let mut init = self.simple()?;
            if init.len() != 1 {
                return self.err("one declaration in a `for`");
            }
            self.expect(";")?;
            let cond = self.expr()?;
            self.expect(";")?;
            let mut step = self.simple()?;
            self.expect(")")?;
            let body = self.block()?;
            let (init, step) = (Box::new(init.remove(0)), Box::new(step.remove(0)));
            return one(StmtKind::For { init, cond, step, body });
        }
        if self.eat_ident("return") {
            let value = if self.is_punct(";") { None } else { Some(self.expr()?) };
            self.expect(";")?;
            return one(StmtKind::Return(value));
        }
        for (word, kind) in [("break", StmtKind::Break), ("continue", StmtKind::Continue), ("discard", StmtKind::Discard)] {
            if self.eat_ident(word) {
                self.expect(";")?;
                return one(kind);
            }
        }
        let stmts = self.simple()?;
        self.expect(";")?;
        Ok(stmts)
    }

    /// After `if`: the condition, the block and the `else`.
    fn if_rest(&mut self) -> R<StmtKind> {
        self.expect("(")?;
        let cond = self.expr()?;
        self.expect(")")?;
        if !self.is_punct("{") {
            return self.err("the statements of an `if` go in braces");
        }
        let then = self.block()?;
        let els = if self.eat_ident("else") {
            let kind = if self.eat_ident("if") {
                self.if_rest()?
            } else if self.is_punct("{") {
                StmtKind::Block(self.block()?)
            } else {
                return self.err("the statements of an `else` go in braces");
            };
            Some(Box::new(Stmt { kind, notes: Notes::default() }))
        } else {
            None
        };
        Ok(StmtKind::If { cond, then, els })
    }

    /// A declaration, an assignment, `i++` or a call, without the `;`.
    fn simple(&mut self) -> R<Vec<Stmt>> {
        let stmt = |kind| Stmt { kind, notes: Notes::default() };
        if self.is_type_start() {
            let ty = self.ty()?;
            let mut out = Vec::new();
            loop {
                let name = self.ident()?;
                let init = if self.eat_punct("=") { Some(self.expr()?) } else { None };
                out.push(stmt(StmtKind::Decl { ty: ty.clone(), name, init }));
                if !self.eat_punct(",") {
                    return Ok(out);
                }
            }
        }
        let lhs = self.expr()?;
        if let Some(Tok::Punct(p)) = self.tok()
            && let Some(op) = ASSIGN.iter().find(|a| *a == p)
        {
            self.pos += 1;
            let rhs = self.expr()?;
            return Ok(vec![stmt(StmtKind::Assign { lhs, op, rhs })]);
        }
        for op in ["++", "--"] {
            if self.eat_punct(op) {
                return Ok(vec![stmt(StmtKind::Step { lhs, op })]);
            }
        }
        if !matches!(lhs.kind, ExprKind::Call(..)) {
            return self.err("a statement that does nothing");
        }
        Ok(vec![stmt(StmtKind::Expr(lhs))])
    }

    // ---- expressions -----------------------------------------------------

    pub fn expr(&mut self) -> R<Expr> {
        let cond = self.binary(0)?;
        if !self.eat_punct("?") {
            return Ok(cond);
        }
        let a = self.expr()?;
        self.expect(":")?;
        let b = self.expr()?;
        Ok(Expr::new(ExprKind::Ternary(Box::new(cond), Box::new(a), Box::new(b))))
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut lhs = self.unary()?;
        while let Some(Tok::Punct(p)) = self.tok() {
            let Some(&(op, prec)) = BINARY.iter().find(|(o, _)| o == p) else { break };
            if prec <= min {
                break;
            }
            self.pos += 1;
            let rhs = self.binary(prec)?;
            lhs = Expr::new(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> R<Expr> {
        for op in ["-", "!", "~"] {
            if self.eat_punct(op) {
                let e = self.unary()?;
                return Ok(Expr::new(ExprKind::Unary(op, Box::new(e))));
            }
        }
        let mut e = self.primary()?;
        loop {
            if self.eat_punct(".") {
                let name = self.ident()?;
                e = Expr::new(ExprKind::Member(Box::new(e), name));
            } else if self.eat_punct("[") {
                let index = self.expr()?;
                self.expect("]")?;
                e = Expr::new(ExprKind::Index(Box::new(e), Box::new(index)));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> R<Expr> {
        match self.tok().cloned() {
            Some(Tok::Number(n)) => {
                self.pos += 1;
                Ok(Expr::new(ExprKind::Lit(n)))
            }
            Some(Tok::Ident(name)) if name == "true" || name == "false" => {
                self.pos += 1;
                Ok(Expr::new(ExprKind::Lit(name)))
            }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                if self.eat_punct("(") {
                    let mut args = Vec::new();
                    if !self.eat_punct(")") {
                        loop {
                            args.push(self.expr()?);
                            if self.eat_punct(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    Ok(Expr::new(ExprKind::Call(name, args)))
                } else {
                    Ok(Expr::new(ExprKind::Var(name)))
                }
            }
            Some(Tok::Punct("(")) => {
                self.pos += 1;
                let mut e = self.expr()?;
                self.expect(")")?;
                e.paren = true;
                Ok(e)
            }
            _ => self.err("expected an expression"),
        }
    }
}
