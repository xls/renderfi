//! Tests of the expression language: values, operators, functions, the
//! limits, and a fuzz test (random text never panics, never runs long).

use super::*;
use std::collections::HashMap;

/// Signals for a test: values by path, and lists as rows of fields.
#[derive(Default)]
struct World {
    values: HashMap<&'static str, Value>,
    lists: HashMap<&'static str, Vec<Vec<(&'static str, Value)>>>,
}

struct At<'a> {
    world: &'a World,
    names: &'a [Box<str>],
}

impl Scope for At<'_> {
    fn get(&mut self, name: usize) -> Value {
        self.world.values.get(&*self.names[name]).cloned().unwrap_or_default()
    }
    fn rows(&mut self, name: usize) -> Option<usize> {
        self.world.lists.get(&*self.names[name]).map(Vec::len)
    }
    fn each(&mut self, name: usize, field: &str, f: &mut dyn FnMut(&Value)) {
        for row in self.world.lists.get(&*self.names[name]).into_iter().flatten() {
            f(row.iter().find(|(n, _)| *n == field).map_or(&Value::Null, |(_, v)| v));
        }
    }
}

fn world() -> World {
    let mut w = World::default();
    w.values.insert("count", Value::Int(3));
    w.values.insert("price", Value::Float(2.5));
    w.values.insert("user.name", Value::from("Ada"));
    w.values.insert("done", Value::Bool(true));
    w.values.insert("open", Value::Bool(false));
    w.values.insert("empty", Value::from(""));
    w.lists.insert(
        "todos",
        vec![
            vec![("done", Value::Bool(true)), ("minutes", Value::Int(10))],
            vec![("done", Value::Bool(false)), ("minutes", Value::Int(25))],
            vec![("done", Value::Bool(true)), ("minutes", Value::Int(5))],
        ],
    );
    w.lists.insert("none", Vec::new());
    w
}

fn eval(src: &str) -> Value {
    let e = Expr::parse(src, false).unwrap_or_else(|e| panic!("{src}: {e}"));
    let w = world();
    let (v, bad) = e.eval(&mut At { world: &w, names: &e.names });
    assert!(!bad, "{src}: a type problem");
    v
}

fn bad(src: &str) -> bool {
    let e = Expr::parse(src, false).unwrap();
    let w = world();
    e.eval(&mut At { world: &w, names: &e.names }).1
}

fn err(src: &str) -> String {
    Expr::parse(src, false).unwrap_err().to_string()
}

#[test]
fn values_and_arithmetic() {
    assert_eq!(eval("12"), Value::Int(12));
    assert_eq!(eval("0.5"), Value::Float(0.5));
    assert_eq!(eval("'a' + \"b\""), Value::from("ab"));
    assert_eq!(eval("count * 2"), Value::Int(6));
    assert_eq!(eval("count + price"), Value::Float(5.5));
    assert_eq!(eval("7 / 2"), Value::Float(3.5)); // as in JavaScript, not 3
    assert_eq!(eval("6 / 2"), Value::Int(3));
    assert_eq!(eval("7 % 4"), Value::Int(3));
    assert_eq!(eval("-count + 1"), Value::Int(-2));
    assert_eq!(eval("2 + 3 * 4"), Value::Int(14));
    assert_eq!(eval("(2 + 3) * 4"), Value::Int(20));
    assert_eq!(eval("1e3"), Value::Int(1000));
    assert_eq!(eval("missing + 1"), Value::Int(1)); // no value is null, and null is 0 in arithmetic
}

#[test]
fn text_joins_as_javascript_does() {
    assert_eq!(eval("count + ' open'"), Value::from("3 open"));
    assert_eq!(eval("'n=' + 7 / 2"), Value::from("n=3.5"));
    assert_eq!(eval("'' + done"), Value::from("true"));
    assert_eq!(eval("user.name + '!'"), Value::from("Ada!"));
    assert_eq!(eval("price * 2 + '%'"), Value::from("5%"));
}

#[test]
fn compare_and_logic() {
    assert_eq!(eval("count > 2"), Value::Bool(true));
    assert_eq!(eval("count >= 4"), Value::Bool(false));
    assert_eq!(eval("user.name == 'Ada'"), Value::Bool(true));
    assert_eq!(eval("count == '3'"), Value::Bool(true)); // == converts
    assert_eq!(eval("count === '3'"), Value::Bool(false)); // === does not
    assert_eq!(eval("count !== 3"), Value::Bool(false));
    assert_eq!(eval("missing == null"), Value::Bool(true));
    assert_eq!(eval("0 == null"), Value::Bool(false));
    assert_eq!(eval("'a' < 'b'"), Value::Bool(true));
    assert_eq!(eval("!open"), Value::Bool(true));
    // && and || give one of their sides, as in JavaScript
    assert_eq!(eval("done && 'yes'"), Value::from("yes"));
    assert_eq!(eval("open && 'yes'"), Value::Bool(false));
    assert_eq!(eval("empty || 'none'"), Value::from("none"));
    assert_eq!(eval("missing ?? 'none'"), Value::from("none"));
    assert_eq!(eval("empty ?? 'none'"), Value::from(""));
    assert_eq!(eval("done ? 'task done' : 'task'"), Value::from("task done"));
    assert_eq!(eval("open ? 1 : done ? 2 : 3"), Value::Int(2));
    assert_eq!(eval("count > 0 ? count + ' open' : 'All done'"), Value::from("3 open"));
}

#[test]
fn functions() {
    assert_eq!(eval("abs(-3)"), Value::Int(3));
    assert_eq!(eval("round(2.5)"), Value::Int(3));
    assert_eq!(eval("round(-2.5)"), Value::Int(-2)); // as Math.round
    assert_eq!(eval("floor(2.7) + ceil(2.1)"), Value::Int(5));
    assert_eq!(eval("min(3, 1, 2)"), Value::Int(1));
    assert_eq!(eval("max(count, 10)"), Value::Int(10));
    assert_eq!(eval("clamp(150, 0, 100)"), Value::Int(100));
    assert_eq!(eval("fixed(price, 2)"), Value::from("2.50"));
    assert_eq!(eval("upper(user.name)"), Value::from("ADA"));
    assert_eq!(eval("lower('ABC')"), Value::from("abc"));
    assert_eq!(eval("trim('  a b  ')"), Value::from("a b"));
    assert_eq!(eval("contains(user.name, 'd')"), Value::Bool(true));
    assert_eq!(eval("plural(count, 'item', 'items')"), Value::from("items"));
    assert_eq!(eval("count + ' ' + plural(1, 'item', 'items')"), Value::from("3 item"));
    assert_eq!(eval("len(user.name)"), Value::Int(3));
    assert_eq!(eval("len(trim(' ab '))"), Value::Int(2));
    assert_eq!(eval("user.name.length"), Value::Int(3));
}

#[test]
fn list_functions() {
    assert_eq!(eval("len(todos)"), Value::Int(3));
    assert_eq!(eval("todos.length"), Value::Int(3));
    assert_eq!(eval("count(todos, 'done')"), Value::Int(2));
    assert_eq!(eval("sum(todos, 'minutes')"), Value::Int(40));
    assert_eq!(eval("min(todos, 'minutes')"), Value::Int(5));
    assert_eq!(eval("max(todos, 'minutes')"), Value::Int(25));
    assert_eq!(eval("any(todos, 'done')"), Value::Bool(true));
    assert_eq!(eval("all(todos, 'done')"), Value::Bool(false));
    assert_eq!(eval("count(todos, 'done') + ' of ' + len(todos) + ' done'"), Value::from("2 of 3 done"));
    assert_eq!(eval("todos.length == 0 ? 'Nothing to do' : ''"), Value::from(""));
    // an empty list
    assert_eq!(eval("len(none)"), Value::Int(0));
    assert_eq!(eval("sum(none, 'x')"), Value::Int(0));
    assert_eq!(eval("all(none, 'x')"), Value::Bool(true));
    assert_eq!(eval("any(none, 'x')"), Value::Bool(false));
    assert_eq!(eval("min(none, 'x')"), Value::Null);
}

#[test]
fn class_lists() {
    assert_eq!(eval("['row', done && 'done', open && 'open']"), Value::from("row done"));
    assert_eq!(eval("['a', null, '', 'b']"), Value::from("a b"));
    assert_eq!(eval("[]"), Value::from(""));
}

#[test]
fn texts_with_bindings() {
    let t = |src: &str| {
        let parts = split(src).unwrap();
        let e = Expr::template(src, &parts).unwrap();
        let w = world();
        e.eval(&mut At { world: &w, names: &e.names }).0
    };
    assert_eq!(t("Hello {user.name}, you have {count} mails."), Value::from("Hello Ada, you have 3 mails."));
    assert_eq!(t("{count * 2}"), Value::from("6"));
    // null, true and false show as nothing, as in JSX
    assert_eq!(t("a{missing}b{done}c{open && 'x'}d"), Value::from("abcd"));
    assert_eq!(t("{done ? \"}\" : '{'}"), Value::from("}"));
    assert_eq!(split("a {b"), Err(2));
    assert_eq!(split("plain"), Ok(vec![Part::Text("plain")]));
}

#[test]
fn what_an_expression_reads() {
    let e = Expr::parse("a.b + a.b * c + len(todos) + count(items, 'x')", false).unwrap();
    assert_eq!(e.names.iter().map(|n| &**n).collect::<Vec<_>>(), ["a.b", "c", "todos", "items"]);
    assert_eq!(Expr::parse("user.name", false).unwrap().plain_path(), Some("user.name"));
    assert_eq!(Expr::parse("user.name + ''", false).unwrap().plain_path(), None);
}

#[test]
fn handlers() {
    let e = Expr::parse("open = !open", true).unwrap();
    assert_eq!(e.assign.as_deref(), Some("open"));
    assert_eq!(e.names.iter().map(|n| &**n).collect::<Vec<_>>(), ["open"]);
    let e = Expr::parse("form.count = form.count + step", true).unwrap();
    assert_eq!(e.assign.as_deref(), Some("form.count"));
    // only in a handler, and only one
    assert!(err("open = !open").contains("only allowed in a handler"));
    assert!(Expr::parse("open", true).unwrap_err().message.contains("one assignment"));
    assert!(Expr::parse("a = b = c", true).is_err());
    assert!(Expr::parse("true = 1", true).is_err());
    assert!(Expr::parse("a == b", true).is_err());
}

#[test]
fn errors_say_what_to_do() {
    assert!(err("count +").contains("ends too early"));
    assert!(err("a b").contains("no operator"));
    assert!(err("lenn(x)").contains("did you mean 'len'"));
    assert!(err("foo(x)").contains("the functions are: len, count, sum"));
    assert!(err("count(todos)").contains("count(todos, \"done\")"));
    assert!(err("clamp(1)").contains("clamp(x, low, high)"));
    assert!(err("`a`").contains("write a text as"));
    assert!(err("a ?? b || c").contains("add brackets"));
    assert!(err("a; b").contains("one value"));
    assert!(err("a => b").contains("only allowed"));
    assert!(err("undefined").contains("use null"));
    assert!(err("'abc").contains("does not end"));
    assert!(err("{a: 1}").contains("not part of the expression language"));
    assert_eq!(Expr::parse("  count +", false).unwrap_err().col, 10);
    // a wrong type is null and a flag, never a panic
    assert!(bad("upper(done ? todos : 1) * 'x'"));
    assert_eq!(eval("1 / 0"), Value::Null); // no number, and no warning: signals with no value yet are 0
    assert_eq!(eval("(missing / missing ?? 0) + '%'"), Value::from("0%"));
    assert!(bad("'a' * 2"));
}

#[test]
fn limits() {
    // steps
    let long = (0..200).map(|i| format!("a{i}")).collect::<Vec<_>>().join(" + ");
    assert!(err(&long).contains("too long"));
    // nesting
    let deep = "(".repeat(40) + "1" + &")".repeat(40);
    assert!(err(&deep).contains("nests more than"));
    assert!(err(&("!".repeat(40) + "a")).contains("nests more than"));
    // the size of a text
    let mut w = World::default();
    w.values.insert("s", Value::from("x".repeat(40_000)));
    let e = Expr::parse("s + s", false).unwrap();
    let (v, bad) = e.eval(&mut At { world: &w, names: &e.names });
    assert!(bad && v == Value::Null);
}

/// A small generator of random numbers (xorshift), so the test needs no crate.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Random text: it parses or it gives an error with a place; what
/// parses runs to an end, within the limits, with no panic.
#[test]
fn fuzz_parser_and_evaluator() {
    const PIECES: &[&str] = &[
        "a", "b.c", "todos", "user.name", "count", "1", "2.5", "0", "'x'", "\"y z\"", "true", "false", "null", "+", "-", "*", "/", "%", "==", "!=", "===", "!==", "<", "<=", ">", ">=", "&&", "||", "??", "!", "?", ":",
        "(", ")", "[", "]", ",", "=", ".", "len(", "count(", "sum(", "min(", "max(", "any(", "all(", "abs(", "round(", "clamp(", "fixed(", "upper(", "trim(", "contains(", "plural(", "length", ".length", " ", "{", "}", "`", ";", "\\", "'", "\"",
        "é", "1e999", "9999999999999999999", "$", "_",
    ];
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => vec![1, 2, 3, 4, 5],
    };
    let w = world();
    for seed in seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let mut parsed = 0;
        for _ in 0..20_000 {
            let n = 1 + rng.below(24);
            let mut src = String::new();
            for _ in 0..n {
                src.push_str(PIECES[rng.below(PIECES.len())]);
                if rng.below(3) == 0 {
                    src.push(' ');
                }
            }
            for handler in [false, true] {
                match Expr::parse(&src, handler) {
                    Ok(e) => {
                        parsed += 1;
                        assert!(e.ops.len() <= MAX_STEPS, "seed {seed}: {src}");
                        let (v, _) = e.eval(&mut At { world: &w, names: &e.names });
                        if let Value::String(s) = &v {
                            assert!(s.len() <= MAX_TEXT, "seed {seed}: {src}");
                        }
                    }
                    Err(e) => assert!(e.col >= 1 && e.col <= src.len() + 1 && !e.message.is_empty(), "seed {seed}: {src}: {e}"),
                }
            }
            // as a text with bindings
            if let Ok(parts) = split(&src)
                && let Ok(e) = Expr::template(&src, &parts)
            {
                let _ = e.eval(&mut At { world: &w, names: &e.names });
            }
        }
        assert!(parsed > 100, "seed {seed}: only {parsed} random expressions parsed; the test is too weak");
    }
}

/// Random well-formed expressions, each compared with the same
/// expression computed by a second, simple evaluator on the tree.
#[test]
fn random_expressions_match_a_tree_evaluator() {
    enum Tree {
        Num(i64),
        Name(&'static str),
        Bin(&'static str, Box<Tree>, Box<Tree>),
        Not(Box<Tree>),
        If(Box<Tree>, Box<Tree>, Box<Tree>),
    }
    fn make(rng: &mut Rng, depth: u32) -> Tree {
        if depth == 0 || rng.below(4) == 0 {
            return if rng.below(2) == 0 { Tree::Num(rng.below(20) as i64 - 5) } else { Tree::Name(["count", "done", "open"][rng.below(3)]) };
        }
        match rng.below(8) {
            0 => Tree::Not(Box::new(make(rng, depth - 1))),
            1 => Tree::If(Box::new(make(rng, depth - 1)), Box::new(make(rng, depth - 1)), Box::new(make(rng, depth - 1))),
            _ => Tree::Bin(["+", "-", "*", "<", ">=", "==", "&&", "||"][rng.below(8)], Box::new(make(rng, depth - 1)), Box::new(make(rng, depth - 1))),
        }
    }
    fn show(t: &Tree) -> String {
        match t {
            Tree::Num(n) if *n < 0 => format!("({n})"),
            Tree::Num(n) => n.to_string(),
            Tree::Name(n) => n.to_string(),
            Tree::Bin(op, a, b) => format!("({} {op} {})", show(a), show(b)),
            Tree::Not(a) => format!("!({})", show(a)),
            Tree::If(c, a, b) => format!("({} ? {} : {})", show(c), show(a), show(b)),
        }
    }
    // numbers only: true is 1, false and null are 0
    fn run(t: &Tree) -> f64 {
        match t {
            Tree::Num(n) => *n as f64,
            Tree::Name("count") => 3.0,
            Tree::Name("done") => 1.0,
            Tree::Name(_) => 0.0,
            Tree::Not(a) => (run(a) == 0.0) as u8 as f64,
            Tree::If(c, a, b) => {
                if run(c) != 0.0 {
                    run(a)
                } else {
                    run(b)
                }
            }
            Tree::Bin(op, a, b) => {
                let (x, y) = (run(a), run(b));
                match *op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "<" => (x < y) as u8 as f64,
                    ">=" => (x >= y) as u8 as f64,
                    "==" => (x == y) as u8 as f64,
                    "&&" => {
                        if x == 0.0 {
                            x
                        } else {
                            y
                        }
                    }
                    _ => {
                        if x != 0.0 {
                            x
                        } else {
                            y
                        }
                    }
                }
            }
        }
    }
    let w = world();
    for seed in 1..=5u64 {
        let mut rng = Rng(seed.wrapping_mul(0x2545F4914F6CDD1D) | 1);
        for _ in 0..2000 {
            let t = make(&mut rng, 4);
            let src = show(&t);
            let e = Expr::parse(&src, false).unwrap_or_else(|e| panic!("seed {seed}: {src}: {e}"));
            let (v, _) = e.eval(&mut At { world: &w, names: &e.names });
            let got = number(&v).unwrap_or(f64::NAN);
            assert_eq!(got, run(&t), "seed {seed}: {src} gave {v:?}");
        }
    }
}

#[test]
fn numbers_as_text_like_javascript() {
    for (n, want) in [
        (0.0, "0"),
        (-0.0, "0"),
        (3.0, "3"),
        (-3.0, "-3"),
        (0.5, "0.5"),
        (-0.25, "-0.25"),
        (0.1 + 0.2, "0.30000000000000004"),
        (123456.789, "123456.789"),
        (1e21, "1e+21"),
        (1.5e21, "1.5e+21"),
        (1e20, "100000000000000000000"),
        (1e15, "1000000000000000"),
        (0.000001, "0.000001"),
        (1e-7, "1e-7"),
        (1.5e-7, "1.5e-7"),
        (-1e-7, "-1e-7"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
    ] {
        assert_eq!(number_text(n), want, "{n:?}");
        assert_eq!(text(&Value::Float(n)), want);
    }
}

#[test]
fn string_and_joined_text_follow_javascript() {
    // (in the test world, done is true and open is false)
    assert_eq!(eval("String(done)"), Value::from("true"));
    assert_eq!(eval("String(open)"), Value::from("false"));
    assert_eq!(eval("String(missing)"), Value::from("null"));
    assert_eq!(eval("String(2.50)"), Value::from("2.5"));
    assert_eq!(eval("String(user.name)"), Value::from("Ada"));
    // + with a text is a join, as in a template string
    assert_eq!(eval("'a:' + done + ',' + open + ',' + missing"), Value::from("a:true,false,null"));
    assert_eq!(eval("'n=' + 1 / 10000000"), Value::from("n=1e-7"));
    // a class list drops true, false, null, '' and 0 (as clsx does)
    assert_eq!(eval("['a', true, false, 0, 1, 'b']"), Value::from("a 1 b"));
}

#[test]
fn text_with_bindings_follows_jsx() {
    let t = |src: &str| {
        let parts = split(src).unwrap();
        let e = Expr::template(src, &parts).unwrap();
        let w = world();
        e.eval(&mut At { world: &w, names: &e.names }).0
    };
    // JSX: true, false and null are nothing; a number or a text is itself
    assert_eq!(t("[{open}][{done}][{missing}]"), Value::from("[][][]"));
    assert_eq!(t("[{String(open)}][{String(done)}][{String(missing)}]"), Value::from("[false][true][null]"));
    assert_eq!(t("{done ? 'yes' : 'no'}"), Value::from("yes"));
    assert_eq!(t("{0}|{1 / 10000000}"), Value::from("0|1e-7"));
}
