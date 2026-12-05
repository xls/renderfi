//! Syntax highlighting for renderfi, with no dependencies.
//!
//! - [`regex`]: a regex engine with no backtracking (a lazy DFA and a Pike
//!   VM over one Thompson NFA). The tokenizer and the editor's find and
//!   replace use it.
//! - [`grammar`](mod@grammar): languages as small data files (states with regex rules
//!   and word lists) and the line tokenizer. Built in: Rust, C/C++, JSON,
//!   CSS, XML/RFML/HTML, Markdown, GLSL/HLSL/WGSL, Python and
//!   JavaScript/TypeScript. [`grammar()`] finds one by name or extension;
//!   [`register`] adds your own.
//! - [`highlight`]: incremental highlighting of a document by line: an
//!   edit tokenizes again only from the changed line until a line ends in
//!   the same state as before.
//! - [`theme`]: colors as CSS variables (`--rf-code-keyword`, ...), with
//!   dark and light defaults.
//!
//! The code editor (`rf_widgets::code`) and the Markdown viewer
//! (`rf-markdown`) both color code with this crate.
//!
//! ```
//! use rf_syntax::{Kind, grammar};
//! let rust = grammar("rs").unwrap();
//! let spans = rust.highlight("let n = 1; // one");
//! let kinds: Vec<Kind> = spans.iter().map(|s| s.1).collect();
//! assert_eq!(kinds, [Kind::Keyword, Kind::Operator, Kind::Number, Kind::Punctuation, Kind::Comment]);
//! ```

pub mod grammar;
pub mod highlight;
pub mod regex;
pub mod theme;

pub use grammar::{BUILTIN, FoldBy, Grammar, GrammarError, Kind, Token, grammar, grammar_for_path, register};
pub use highlight::{GapVec, Highlighter};
pub use theme::Theme;
