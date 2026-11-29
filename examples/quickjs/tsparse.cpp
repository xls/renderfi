// TypeScript type stripping and declarations (see tsparse.h).
//
// The tokenizer knows the lexical grammar of JavaScript (template literals
// with their substitutions, regular expressions, comments). The parser is
// loose: it follows statements, expressions, functions, classes, object
// literals and binding patterns only as far as it must to know where a
// type starts and ends. Types are read with a grammar of their own
// (unions, intersections, function types, object and tuple types,
// generics, conditional and template literal types).

#include "tsparse.h"

#include <algorithm>
#include <cctype>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <string_view>

namespace ts {
namespace {

enum class T { End, Ident, Num, Str, Tpl, Regex, Punct, Private };

// The part of a template literal a token is.
enum Tpl : uint8_t { NoTpl = 0, Whole, Head, Middle, Tail };

struct Tok {
    T t = T::End;
    uint32_t s = 0, e = 0;
    bool nl = false;     // a line break before it
    uint8_t tpl = NoTpl; // for T::Tpl
    int doc = -1;        // a /** */ comment right before it
};

bool identStart(unsigned char c) { return std::isalpha(c) || c == '_' || c == '$' || c >= 0x80; }
bool identPart(unsigned char c) { return std::isalnum(c) || c == '_' || c == '$' || c >= 0x80; }

const char* const kPuncts[] = {"...", "===", "!==", "**=", "<<=", "&&=", "||=", "?" "?=", "=>", "==", "!=", "<=", "&&", "||", "??", "?.", "++", "--",
                               "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<"};

// Keywords after which a `/` starts a regular expression, and that do not end an expression.
const char* const kOperatorWords[] = {"return", "typeof", "case", "throw", "yield", "await", "void", "delete", "in", "of", "instanceof", "new", "else", "do", "extends"};

bool isOperatorWord(std::string_view w) {
    for (const char* k : kOperatorWords)
        if (w == k) return true;
    return false;
}

class Lexer {
public:
    const std::string& s;
    std::vector<Tok> toks;
    std::vector<std::pair<size_t, size_t>> docs; // the text ranges of /** */ comments
    std::vector<Problem> problems;

    explicit Lexer(const std::string& src) : s(src) {}

    void run() {
        size_t i = 0, n = s.size();
        bool nl = false;
        int doc = -1;
        std::vector<int> braces; // 1: a template substitution, 0: a brace
        while (i < n) {
            unsigned char c = (unsigned char)s[i];
            if (c == '\n') {
                nl = true;
                i++;
                continue;
            }
            if (std::isspace(c)) {
                i++;
                continue;
            }
            if (c == '/' && i + 1 < n && s[i + 1] == '/') {
                while (i < n && s[i] != '\n') i++;
                continue;
            }
            if (c == '/' && i + 1 < n && s[i + 1] == '*') {
                size_t end = s.find("*/", i + 2);
                end = end == std::string::npos ? n : end + 2;
                for (size_t k = i; k < end; k++)
                    if (s[k] == '\n') nl = true;
                if (i + 2 < n && s[i + 2] == '*' && end - i > 4) {
                    docs.push_back({i + 3, end - 2});
                    doc = (int)docs.size() - 1;
                }
                i = end;
                continue;
            }
            Tok t;
            t.s = (uint32_t)i;
            t.nl = nl;
            t.doc = doc;
            nl = false;
            doc = -1;
            if (c == '`' || (c == '}' && !braces.empty() && braces.back() == 1)) {
                bool head = c == '`';
                if (!head) braces.pop_back();
                i++;
                bool sub = false;
                while (i < n) {
                    if (s[i] == '\\') {
                        i += 2;
                        continue;
                    }
                    if (s[i] == '`') {
                        i++;
                        break;
                    }
                    if (s[i] == '$' && i + 1 < n && s[i + 1] == '{') {
                        i += 2;
                        sub = true;
                        break;
                    }
                    i++;
                }
                t.t = T::Tpl;
                t.tpl = head ? (sub ? Head : Whole) : (sub ? Middle : Tail);
                if (sub) braces.push_back(1);
            } else if (identStart(c) || c == '\\') {
                while (i < n && (identPart((unsigned char)s[i]) || s[i] == '\\')) i++;
                t.t = T::Ident;
            } else if (c == '#' && i + 1 < n && identStart((unsigned char)s[i + 1])) {
                i++;
                while (i < n && identPart((unsigned char)s[i])) i++;
                t.t = T::Private;
            } else if (std::isdigit(c) || (c == '.' && i + 1 < n && std::isdigit((unsigned char)s[i + 1]))) {
                while (i < n && (std::isalnum((unsigned char)s[i]) || s[i] == '.' || s[i] == '_' ||
                                 ((s[i] == '+' || s[i] == '-') && (s[i - 1] == 'e' || s[i - 1] == 'E') && !(s[t.s] == '0' && t.s + 1 < n && (s[t.s + 1] == 'x' || s[t.s + 1] == 'X')))))
                    i++;
                t.t = T::Num;
            } else if (c == '"' || c == '\'') {
                i++;
                while (i < n && s[i] != (char)c && s[i] != '\n') {
                    if (s[i] == '\\') i++;
                    i++;
                }
                if (i < n && s[i] == (char)c) i++;
                t.t = T::Str;
            } else if (c == '/' && regexAllowed()) {
                i++;
                bool cls = false;
                while (i < n && s[i] != '\n') {
                    if (s[i] == '\\') {
                        i += 2;
                        continue;
                    }
                    if (s[i] == '[') cls = true;
                    if (s[i] == ']') cls = false;
                    if (s[i] == '/' && !cls) break;
                    i++;
                }
                i++;
                while (i < n && identPart((unsigned char)s[i])) i++;
                t.t = T::Regex;
            } else {
                t.t = T::Punct;
                size_t len = 1;
                for (const char* p : kPuncts) {
                    size_t l = std::strlen(p);
                    if (s.compare(i, l, p) == 0) {
                        len = l;
                        break;
                    }
                }
                // `?.` followed by a digit is `?` and a number
                if (len == 2 && s.compare(i, 2, "?.") == 0 && i + 2 < n && std::isdigit((unsigned char)s[i + 2])) len = 1;
                if (c == '{') braces.push_back(0);
                if (c == '}' && !braces.empty()) braces.pop_back();
                i += len;
            }
            t.e = (uint32_t)i;
            toks.push_back(t);
        }
        Tok end;
        end.t = T::End;
        end.s = end.e = (uint32_t)n;
        end.nl = true;
        toks.push_back(end);
    }

private:
    bool regexAllowed() const {
        if (toks.empty()) return true;
        const Tok& p = toks.back();
        std::string_view w(s.data() + p.s, p.e - p.s);
        switch (p.t) {
        case T::Ident: return isOperatorWord(w);
        case T::Num:
        case T::Str:
        case T::Regex:
        case T::Private: return false;
        case T::Tpl: return !(p.tpl == Whole || p.tpl == Tail);
        case T::Punct: return !(w == ")" || w == "]" || w == "}");
        default: return true;
        }
    }
};

// Words that start a statement or cannot end an expression.
const char* const kKeywords[] = {"break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "export",
                                 "extends", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "return", "switch", "throw",
                                 "try", "typeof", "var", "void", "while", "with", "let", "yield", "await", "enum"};

bool isKeyword(std::string_view w) {
    for (const char* k : kKeywords)
        if (w == k) return true;
    return false;
}

struct Edit {
    size_t from, to;
    std::string text;
    bool blank; // replace by spaces, keeping line breaks
};

class Parser {
public:
    const std::string& s;
    std::vector<Tok>& toks;
    const std::vector<std::pair<size_t, size_t>>& docs;
    bool typescript;
    Result& out;
    std::vector<Edit> edits;
    // the symbols declared in each open scope (a block, a function body)
    std::vector<std::vector<size_t>> scopes;
    // the names declared as types in this file (interfaces, type aliases)
    std::vector<std::string> typeNames;
    // imported bindings: (name, the edit range of the specifier with its comma)
    struct ImportName {
        std::string name;
        size_t from, to;
    };
    std::vector<ImportName> imports;
    int depth = 0; // of functions and classes: 0 is the top level
    int ambient = 0; // inside `declare`: signatures without bodies are declarations
    std::vector<std::string> namespaces; // the namespaces around the place

    Parser(const std::string& src, Lexer& lx, bool tsmode, Result& r) : s(src), toks(lx.toks), docs(lx.docs), typescript(tsmode), out(r) {}

    // ---- tokens ----

    std::string_view text(size_t i) const { return std::string_view(s.data() + toks[i].s, toks[i].e - toks[i].s); }
    bool is(size_t i, const char* w) const { return i < toks.size() && toks[i].t != T::Str && toks[i].t != T::Tpl && text(i) == w; }
    bool ident(size_t i) const { return i < toks.size() && toks[i].t == T::Ident; }
    bool end(size_t i) const { return i >= toks.size() || toks[i].t == T::End; }
    int lineOf(size_t offset) const { return (int)std::count(s.begin(), s.begin() + (long)std::min(offset, s.size()), '\n') + 1; }

    void problem(size_t i, const std::string& m) {
        size_t off = toks[std::min(i, toks.size() - 1)].s;
        size_t ls = s.rfind('\n', off ? off - 1 : 0);
        ls = ls == std::string::npos || off == 0 ? 0 : ls + 1;
        out.problems.push_back({lineOf(off), (int)(off - ls) + 1, m});
    }

    // Erase tokens [a, b) (b exclusive) as spaces.
    void blank(size_t a, size_t b) {
        if (!typescript || a >= b) return;
        edits.push_back({toks[a].s, toks[b - 1].e, "", true});
    }
    void blankRange(size_t from, size_t to) {
        if (typescript && from < to) edits.push_back({from, to, "", true});
    }
    void replace(size_t from, size_t to, std::string t) { edits.push_back({from, to, std::move(t), false}); }

    std::string src(size_t a, size_t b) const {
        if (a >= b) return "";
        return s.substr(toks[a].s, toks[b - 1].e - toks[a].s);
    }
    std::string docOf(size_t i) const {
        while (i > 0 && i < toks.size() && toks[i].doc < 0 && (is(i - 1, "declare") || is(i - 1, "export") || is(i - 1, "async") || is(i - 1, "default"))) i--;
        if (i >= toks.size() || toks[i].doc < 0) return "";
        auto r = docs[(size_t)toks[i].doc];
        std::string d = s.substr(r.first, r.second - r.first), o;
        // drop the leading stars of the lines
        size_t at = 0;
        while (at <= d.size()) {
            size_t e = d.find('\n', at);
            std::string line = d.substr(at, e == std::string::npos ? std::string::npos : e - at);
            size_t k = line.find_first_not_of(" \t");
            if (k != std::string::npos && line[k] == '*') line = line.substr(k + 1);
            size_t a = line.find_first_not_of(" \t"), z = line.find_last_not_of(" \t\r");
            line = a == std::string::npos ? "" : line.substr(a, z - a + 1);
            if (!o.empty()) o += "\n";
            o += line;
            if (e == std::string::npos) break;
            at = e + 1;
        }
        while (!o.empty() && o.back() == '\n') o.pop_back();
        while (!o.empty() && o[0] == '\n') o.erase(0, 1);
        return o;
    }

    size_t symbol(Symbol sym, size_t nameTok) {
        sym.at = toks[nameTok].s;
        sym.line = lineOf(sym.at);
        sym.topLevel = depth == 0 && scopes.size() <= 1;
        if (!namespaces.empty() && sym.container.empty() && (sym.kind == Kind::Const || sym.kind == Kind::Variable || sym.kind == Kind::Function)) sym.container = namespaces.back();
        if (sym.doc.empty()) sym.doc = docOf(nameTok);
        out.symbols.push_back(std::move(sym));
        size_t k = out.symbols.size() - 1;
        if (!scopes.empty()) scopes.back().push_back(k);
        return k;
    }

    // The matching close bracket of the open bracket at i (or the end).
    size_t match(size_t i) const {
        int d = 0;
        for (size_t k = i; !end(k); k++) {
            if (toks[k].t == T::Punct) {
                std::string_view w = text(k);
                if (w == "(" || w == "[" || w == "{") d++;
                else if (w == ")" || w == "]" || w == "}") {
                    if (--d == 0) return k;
                }
            } else if (toks[k].t == T::Tpl) {
                if (toks[k].tpl == Head) d++;
                else if (toks[k].tpl == Tail) d--;
            }
        }
        return toks.size() - 1;
    }

    // An expression ends at this token (a value is before it).
    bool exprEnd(size_t i) const {
        if (i >= toks.size()) return false;
        switch (toks[i].t) {
        case T::Ident: return !isKeyword(text(i)) || text(i) == "this" || text(i) == "super";
        case T::Num:
        case T::Str:
        case T::Regex:
        case T::Private: return true;
        case T::Tpl: return toks[i].tpl == Whole || toks[i].tpl == Tail;
        case T::Punct: return text(i) == ")" || text(i) == "]" || text(i) == "}";
        default: return false;
        }
    }

    // ---- types ----

    // The end of a type that starts at i (the token after it), or i when no type is there.
    size_t type(size_t i, bool noFunction = false) {
        size_t k = i;
        if (is(k, "|") || is(k, "&")) k++;
        k = typeOperand(k, noFunction);
        if (k == i) return i;
        while (true) {
            if ((is(k, "|") || is(k, "&")) && !end(k + 1)) {
                size_t n = typeOperand(k + 1, noFunction);
                if (n == k + 1) break;
                k = n;
                continue;
            }
            // conditional types: A extends B ? C : D
            if (is(k, "extends") && !toks[k].nl) {
                size_t b = typeOperand(k + 1, true);
                if (b > k + 1 && is(b, "?")) {
                    size_t c = type(b + 1);
                    if (is(c, ":")) {
                        k = type(c + 1);
                        continue;
                    }
                }
            }
            break;
        }
        return k;
    }

    size_t typeOperand(size_t i, bool noFunction) {
        size_t k = i;
        // prefixes
        while (ident(k) && (text(k) == "keyof" || text(k) == "readonly" || text(k) == "unique" || text(k) == "infer") && !end(k + 1) &&
               (ident(k + 1) || is(k + 1, "(") || is(k + 1, "[") || is(k + 1, "{")))
            k++;
        if (is(k, "asserts") && ident(k + 1) && !toks[k + 1].nl) k++;
        size_t start = k;
        if (end(k)) return i;
        if (is(k, "new") && is(k + 1, "(")) k++;
        if (is(k, "<")) { // generic function type
            size_t a = angle(k);
            if (!a) return i;
            k = a;
        }
        if (is(k, "(")) {
            size_t m = match(k);
            if (is(m + 1, "=>")) return type(m + 2);
            if (noFunction && k != start) return i;
            // a parenthesized type
            k = m + 1;
        } else if (is(k, "{") || is(k, "[")) {
            k = match(k) + 1;
        } else if (toks[k].t == T::Str || toks[k].t == T::Num || toks[k].t == T::Tpl) {
            if (toks[k].t == T::Tpl && toks[k].tpl == Head) {
                // a template literal type: skip its substitutions
                int d = 0;
                for (; !end(k); k++) {
                    if (toks[k].t == T::Tpl && toks[k].tpl == Head) d++;
                    if (toks[k].t == T::Tpl && toks[k].tpl == Tail && --d == 0) break;
                }
            }
            k++;
        } else if (is(k, "-") && toks[k + 1].t == T::Num) {
            k += 2;
        } else if (is(k, "typeof")) {
            k++;
            while (ident(k) || is(k, ".")) k++;
            if (is(k, "<")) {
                if (size_t a = angle(k)) k = a;
            }
        } else if (ident(k) && (!isKeyword(text(k)) || text(k) == "void" || text(k) == "this" || text(k) == "null" || text(k) == "undefined")) {
            k++;
            // a type predicate: x is T
            if (is(k, "is") && !toks[k].nl) return type(k + 1);
            while (is(k, ".") && ident(k + 1)) k += 2;
            if (is(k, "<") && !toks[k].nl) {
                size_t a = angle(k);
                if (a) k = a;
            }
        } else {
            return i;
        }
        // postfix: T[] and T[K]
        while (is(k, "[") && !toks[k].nl) k = match(k) + 1;
        return k;
    }

    // The end of `<...>` of types that starts at i (after the `>`), or 0.
    size_t angle(size_t i) {
        if (!is(i, "<")) return 0;
        int d = 0;
        for (size_t k = i; !end(k); k++) {
            std::string_view w = text(k);
            if (toks[k].t == T::Punct) {
                if (w == "<") d++;
                else if (w == ">") {
                    if (--d == 0) return k + 1;
                } else if (w == "(" || w == "[" || w == "{") k = match(k);
                else if (w == ";" || w == ")" || w == "]" || w == "}" || w == "&&" || w == "||" || w == "+" || w == "-" || w == "*" || w == "/" || w == "%" ||
                         w == "!" || w == "==" || w == "===" || w == "!=" || w == "!==" || w == "<=" || w == "++" || w == "--" || w == "?." || w == "**" ||
                         w == "+=" || w == "-=" || w == "??" || w == "<<")
                    return 0;
                else if (w == "=" && !is(k + 1, ">")) {
                    // a default of a type parameter (<T = X>), else not types
                    if (!(k > i && (ident(k - 1) || is(k - 1, ">")))) return 0;
                }
            } else if (toks[k].t == T::Regex) {
                return 0;
            }
        }
        return 0;
    }

    // ---- binding patterns and parameters ----

    // An identifier or a pattern ({...}, [...]) with defaults inside.
    size_t binding(size_t i, std::string* name) {
        if (is(i, "{")) {
            size_t k = i + 1;
            while (!end(k) && !is(k, "}")) {
                if (is(k, "...")) {
                    k = binding(k + 1, nullptr);
                } else {
                    if (is(k, "[")) k = expression(k + 1, Stop::Bracket) + 1;
                    else k++;
                    if (is(k, ":")) k = binding(k + 1, nullptr);
                    if (is(k, "=")) k = expression(k + 1, Stop::Comma);
                }
                if (is(k, ",")) k++;
                else if (!is(k, "}")) break;
            }
            return k + 1;
        }
        if (is(i, "[")) {
            size_t k = i + 1;
            while (!end(k) && !is(k, "]")) {
                if (is(k, ",")) {
                    k++;
                    continue;
                }
                if (is(k, "...")) k++;
                k = binding(k, nullptr);
                if (is(k, "=")) k = expression(k + 1, Stop::Comma);
                if (is(k, ",")) k++;
                else if (!is(k, "]")) break;
            }
            return k + 1;
        }
        if (name && ident(i)) *name = std::string(text(i));
        return ident(i) ? i + 1 : i;
    }

    // The names a pattern declares.
    void patternNames(size_t a, size_t b, std::vector<size_t>& names) {
        if (b == a + 1 && ident(a)) {
            names.push_back(a);
            return;
        }
        for (size_t k = a; k < b; k++) {
            if (!ident(k)) continue;
            // a name: not a key before ':', not after '=' or '.'
            if (is(k + 1, ":") || (k > a && (is(k - 1, "=") || is(k - 1, ".")))) continue;
            if (is(k + 1, ",") || is(k + 1, "}") || is(k + 1, "]") || is(k + 1, "=")) names.push_back(k);
        }
    }

    // Parameters from `(` at i; returns the index after `)`.
    size_t params(size_t i, std::vector<Param>* list, bool constructor) {
        size_t close = match(i);
        size_t k = i + 1;
        while (k < close) {
            size_t start = k;
            if (is(k, "@")) {
                problem(k, "decorators are not supported: TypeScript would turn them into code");
                return close + 1;
            }
            // `this: T` (a type of this, not a parameter)
            if (is(k, "this") && is(k + 1, ":")) {
                size_t e = type(k + 2);
                if (is(e, ",")) e++;
                blank(k, e);
                k = e;
                continue;
            }
            bool modifier = false;
            while (ident(k) && (text(k) == "public" || text(k) == "private" || text(k) == "protected" || text(k) == "readonly" || text(k) == "override") &&
                   (ident(k + 1) || is(k + 1, "{") || is(k + 1, "[")))
                k++, modifier = true;
            if (modifier && typescript) {
                problem(start, std::string("a parameter property (") + (constructor ? "constructor(" : "(") + src(start, k + 1) +
                                   ")) needs code that type stripping does not write: declare the field in the class and assign it in the constructor");
            }
            Param p;
            if (is(k, "...")) {
                p.rest = true;
                k++;
            }
            size_t b = binding(k, &p.name);
            if (p.name.empty()) p.name = src(k, b);
            size_t nameTok = k;
            k = b;
            if (is(k, "?")) {
                p.optional = true;
                blank(k, k + 1);
                k++;
            }
            if (is(k, ":")) {
                size_t e = type(k + 1);
                p.type = src(k + 1, e);
                blank(k, e);
                k = e;
            }
            if (is(k, "=")) {
                p.optional = true;
                k = expression(k + 1, Stop::Comma);
            }
            if (list) {
                list->push_back(p);
                std::vector<size_t> names;
                patternNames(nameTok, b, names);
                for (size_t nt : names) {
                    Symbol sym;
                    sym.name = std::string(text(nt));
                    sym.kind = Kind::Param;
                    if (names.size() == 1) sym.type = p.type;
                    pendingParams.push_back({sym, nt});
                }
            }
            if (is(k, ",")) k++;
            else if (k < close) k = close; // something we do not understand: on to the end
        }
        return close + 1;
    }

    // Parameters wait for the body of their function to get a scope.
    std::vector<std::pair<Symbol, size_t>> pendingParams;

    // ---- functions and classes ----

    // After the name of a function: type parameters, parameters, return
    // type, body. `declStart` is the first token of the declaration (for an
    // overload signature, which is erased whole). Returns the index after it.
    size_t functionRest(size_t i, size_t declStart, Symbol* sym, bool constructor = false, bool member = false) {
        size_t k = i;
        if (is(k, "<")) {
            size_t a = angle(k);
            if (a) {
                blank(k, a);
                k = a;
            }
        }
        if (!is(k, "(")) return k;
        pendingParams.clear();
        std::vector<Param> ps;
        k = params(k, &ps, constructor);
        if (sym) sym->params = ps;
        if (is(k, ":")) {
            size_t e = type(k + 1);
            if (sym) sym->ret = src(k + 1, e);
            blank(k, e);
            k = e;
        }
        if (!is(k, "{")) {
            // an overload signature (or an abstract method): no body
            size_t e = k;
            if (is(e, ";")) e++;
            if (typescript) blank(declStart, e);
            pendingParams.clear();
            if (sym && !ambient) sym->name.clear(); // not a declaration of its own
            return e;
        }
        (void)member;
        return body(k, sym);
    }

    // A function body `{...}` with the pending parameters in its scope.
    size_t body(size_t i, Symbol* sym) {
        size_t close = match(i);
        if (sym) {
            sym->bodyStart = toks[i].s;
            sym->bodyEnd = toks[close].s;
        }
        auto params = std::move(pendingParams);
        pendingParams.clear();
        depth++;
        scopes.emplace_back();
        for (auto& p : params) {
            Symbol x = p.first;
            x.scopeStart = toks[i].s;
            size_t idx = symbol(x, p.second);
            out.symbols[idx].topLevel = false;
        }
        statements(i + 1, close);
        closeScope(toks[close].s);
        depth--;
        return close + 1;
    }

    void closeScope(size_t at) {
        for (size_t k : scopes.back())
            if (out.symbols[k].scopeEnd == (size_t)-1) out.symbols[k].scopeEnd = at;
        scopes.pop_back();
    }

    // `class` at i (a declaration or an expression).
    size_t classDecl(size_t i, size_t declStart, bool exported) {
        size_t k = i + 1;
        Symbol cls;
        cls.kind = Kind::Class;
        cls.exported = exported;
        cls.doc = docOf(declStart);
        size_t nameTok = 0;
        if (ident(k) && !is(k, "extends") && !is(k, "implements")) {
            cls.name = std::string(text(k));
            nameTok = k;
            k++;
        }
        if (is(k, "<")) {
            if (size_t a = angle(k)) {
                blank(k, a);
                k = a;
            }
        }
        size_t heritageStart = k;
        if (is(k, "extends")) {
            k = expression(k + 1, Stop::Heritage);
            if (is(k, "<")) {
                if (size_t a = angle(k)) {
                    blank(k, a);
                    k = a;
                }
            }
        }
        if (is(k, "implements")) {
            size_t e = k + 1;
            while (!end(e) && !is(e, "{")) e = is(e, ",") ? e + 1 : std::max(e + 1, type(e));
            blank(k, e);
            k = e;
        }
        cls.heritage = src(heritageStart, k);
        if (!is(k, "{")) return k;
        size_t close = match(k);
        cls.bodyStart = toks[k].s;
        cls.bodyEnd = toks[close].s;
        if (nameTok) symbol(cls, nameTok);
        classBody(k, close, cls.name);
        return close + 1;
    }

    bool tsModifier(std::string_view w) const {
        return w == "public" || w == "private" || w == "protected" || w == "readonly" || w == "override" || w == "declare" || w == "abstract";
    }

    void classBody(size_t open, size_t close, const std::string& cls) {
        size_t k = open + 1;
        depth++;
        while (k < close) {
            if (is(k, ";") || is(k, ",")) {
                k++;
                continue;
            }
            size_t start = k;
            if (is(k, "@")) {
                problem(k, "decorators are not supported: TypeScript would turn them into code");
                k = close;
                break;
            }
            // modifiers (a modifier word followed by ( = ; : ? ! or a line end is the name)
            bool noBody = false;
            bool isStatic = false, isGet = false, isSet = false;
            auto nameFollows = [&](size_t x) { return !(is(x + 1, "(") || is(x + 1, "=") || is(x + 1, ";") || is(x + 1, ":") || is(x + 1, "?") || is(x + 1, "!") || is(x + 1, "}") || is(x + 1, "<") || toks[x + 1].nl); };
            while (ident(k) && nameFollows(k)) {
                std::string_view w = text(k);
                if (tsModifier(w)) {
                    if (w == "declare" || w == "abstract") noBody = true;
                    blank(k, k + 1);
                } else if (w == "static") {
                    isStatic = true;
                    if (is(k + 1, "{")) break;
                } else if (w == "get") {
                    isGet = true;
                } else if (w == "set") {
                    isSet = true;
                } else if (w != "async" && w != "accessor") {
                    break;
                }
                k++;
            }
            if (is(k, "{") && isStatic) { // a static block
                size_t c = match(k);
                scopes.emplace_back();
                statements(k + 1, c);
                closeScope(toks[c].s);
                k = c + 1;
                continue;
            }
            if (is(k, "*")) k++;
            // an index signature: [key: string]: T
            if (is(k, "[") && ident(k + 1) && is(k + 2, ":")) {
                size_t c = match(k);
                size_t e = c + 1;
                if (is(e, ":")) e = type(e + 1);
                if (is(e, ";")) e++;
                blank(start, e);
                k = e;
                continue;
            }
            size_t nameTok = k;
            std::string name;
            if (is(k, "[")) {
                k = expression(k + 1, Stop::Bracket) + 1;
                name = src(nameTok, k);
            } else {
                name = std::string(text(k));
                k++;
            }
            bool optional = false;
            if (is(k, "?") || is(k, "!")) {
                optional = is(k, "?");
                blank(k, k + 1);
                k++;
            }
            Symbol m;
            m.name = name;
            m.container = cls;
            m.doc = docOf(start);
            if (is(k, "(") || is(k, "<")) {
                m.kind = isGet ? Kind::Getter : Kind::Method;
                if (isSet) m.kind = Kind::Field;
                size_t before = out.symbols.size();
                (void)before;
                Symbol tmp = m;
                if (noBody) {
                    // abstract or declared: a signature only
                    size_t e = functionRest(k, start, &tmp, name == "constructor", true);
                    if (!tmp.name.empty()) blank(start, e);
                    tmp.name = name;
                    k = e;
                    symbol(tmp, nameTok);
                    continue;
                }
                size_t idx = symbol(tmp, nameTok);
                Symbol& ref = out.symbols[idx];
                (void)ref;
                Symbol filled = out.symbols[idx];
                k = functionRest(k, start, &filled, name == "constructor", true);
                if (filled.name.empty()) {
                    // an overload signature: the symbol goes
                    out.symbols.erase(out.symbols.begin() + (long)idx);
                    if (!scopes.empty() && !scopes.back().empty() && scopes.back().back() == idx) scopes.back().pop_back();
                } else {
                    out.symbols[idx] = filled;
                }
                (void)optional;
                continue;
            }
            // a field
            m.kind = Kind::Field;
            if (is(k, ":")) {
                size_t e = type(k + 1);
                m.type = src(k + 1, e);
                blank(k, e);
                k = e;
            }
            if (noBody) {
                size_t e = k;
                if (is(e, "=")) e = expression(e + 1, Stop::Member);
                if (is(e, ";")) e++;
                blank(start, e);
                k = e;
                symbol(m, nameTok);
                continue;
            }
            if (is(k, "=")) {
                size_t e = expression(k + 1, Stop::Member);
                m.init = src(k + 1, e);
                k = e;
            }
            symbol(m, nameTok);
            if (is(k, ";")) k++;
        }
        depth--;
    }

    // ---- statements ----

    void statements(size_t i, size_t close) {
        size_t k = i;
        while (k < close && !end(k)) {
            size_t n = statement(k, close);
            if (n <= k) n = k + 1;
            k = n;
        }
    }

    // `type X = ...` and `interface X {...}`: erased (their declarations are kept for completion).
    size_t typeAlias(size_t i, size_t declStart, bool exported) {
        Symbol sym;
        sym.kind = Kind::TypeAlias;
        sym.name = std::string(text(i + 1));
        sym.exported = exported;
        sym.doc = docOf(declStart);
        typeNames.push_back(sym.name);
        size_t k = i + 2;
        if (is(k, "<")) {
            if (size_t a = angle(k)) k = a;
        }
        if (is(k, "=")) {
            size_t e = type(k + 1);
            sym.type = src(k + 1, e);
            if (e < toks.size() && toks[e].t == T::Str && sym.type.empty()) e++;
            k = e;
        }
        if (is(k, ";")) k++;
        blank(declStart, k);
        symbol(sym, i + 1);
        return k;
    }

    size_t interfaceDecl(size_t i, size_t declStart, bool exported) {
        Symbol sym;
        sym.kind = Kind::Interface;
        sym.name = std::string(text(i + 1));
        sym.exported = exported;
        sym.doc = docOf(declStart);
        typeNames.push_back(sym.name);
        size_t k = i + 2;
        if (is(k, "<")) {
            if (size_t a = angle(k)) k = a;
        }
        size_t h = k;
        while (!end(k) && !is(k, "{")) k++;
        sym.heritage = src(h, k);
        if (!is(k, "{")) return k;
        size_t close = match(k);
        sym.bodyStart = toks[k].s;
        sym.bodyEnd = toks[close].s;
        symbol(sym, i + 1);
        typeMembers(k, close, sym.name);
        blank(declStart, close + 1);
        return close + 1;
    }

    // The members of an interface or an object type literal, as symbols.
    void typeMembers(size_t open, size_t close, const std::string& container) {
        size_t k = open + 1;
        while (k < close) {
            if (is(k, ";") || is(k, ",")) {
                k++;
                continue;
            }
            size_t start = k;
            while (ident(k) && (text(k) == "readonly") && !is(k + 1, ":") && !is(k + 1, "?") && !is(k + 1, "(")) k++;
            if (is(k, "[")) { // an index signature
                size_t c = match(k);
                k = c + 1;
                if (is(k, ":")) k = type(k + 1);
                continue;
            }
            if (is(k, "(") || is(k, "new") || is(k, "<")) { // a call or construct signature
                size_t e = k;
                if (is(e, "new")) e++;
                if (is(e, "<")) e = std::max(e + 1, angle(e));
                if (is(e, "(")) e = match(e) + 1;
                if (is(e, ":")) e = type(e + 1);
                k = std::max(e, k + 1);
                continue;
            }
            Symbol m;
            m.container = container;
            m.doc = docOf(start);
            m.name = toks[k].t == T::Str ? std::string(text(k).substr(1, text(k).size() - 2)) : std::string(text(k));
            size_t nameTok = k;
            k++;
            bool optional = false;
            if (is(k, "?")) {
                optional = true;
                k++;
            }
            if (is(k, "(") || is(k, "<")) {
                m.kind = Kind::Method;
                if (is(k, "<")) k = std::max(k + 1, angle(k));
                size_t c = match(k);
                m.params = paramList(k, c);
                k = c + 1;
                if (is(k, ":")) {
                    size_t e = type(k + 1);
                    m.ret = src(k + 1, e);
                    k = e;
                }
            } else {
                m.kind = Kind::Property;
                if (is(k, ":")) {
                    size_t e = type(k + 1);
                    m.type = src(k + 1, e);
                    k = e;
                }
                if (optional && !m.type.empty()) m.type += " | undefined";
            }
            m.at = toks[nameTok].s;
            m.line = lineOf(m.at);
            out.symbols.push_back(m);
            if (k == start) k++;
        }
    }

    // The parameters of a signature in a type (no edits).
    std::vector<Param> paramList(size_t open, size_t close) {
        std::vector<Param> ps;
        size_t k = open + 1;
        while (k < close) {
            Param p;
            if (is(k, "...")) {
                p.rest = true;
                k++;
            }
            size_t b = is(k, "{") || is(k, "[") ? match(k) + 1 : k + 1;
            p.name = src(k, b);
            k = b;
            if (is(k, "?")) {
                p.optional = true;
                k++;
            }
            if (is(k, ":")) {
                size_t e = type(k + 1);
                p.type = src(k + 1, e);
                k = e;
            }
            ps.push_back(p);
            while (k < close && !is(k, ",")) k++;
            k++;
        }
        return ps;
    }

    // `enum E { A, B = 2 }` -> an object made by a function, on the same lines.
    size_t enumDecl(size_t i, size_t declStart, bool exported, bool isConst) {
        (void)isConst;
        std::string name(text(i + 1));
        size_t open = i + 2;
        if (!is(open, "{")) return open;
        size_t close = match(open);
        Symbol sym;
        sym.kind = Kind::Enum;
        sym.name = name;
        sym.exported = exported;
        sym.doc = docOf(declStart);
        sym.bodyStart = toks[open].s;
        sym.bodyEnd = toks[close].s;
        symbol(sym, i + 1);
        // the head: from `enum` (or `const enum`) to `{`
        size_t headFrom = toks[declStart].s;
        if (exported) headFrom = toks[declStart + 1].s; // keep `export`
        std::string head = "var " + name + " = (function (" + name + ") {";
        if (typescript) replace(isConst && !exported ? toks[i - 1].s : toks[i].s, toks[open].e, head);
        (void)headFrom;
        std::string prev; // the expression of the value before, for auto numbers
        bool prevNumeric = true;
        long next = 0;
        size_t k = open + 1;
        while (k < close) {
            size_t mstart = k;
            std::string member = toks[k].t == T::Str ? std::string(text(k).substr(1, text(k).size() - 2)) : std::string(text(k));
            bool plain = ident(k);
            Symbol em;
            em.kind = Kind::EnumMember;
            em.name = member;
            em.container = name;
            em.doc = docOf(k);
            em.at = toks[k].s;
            em.line = lineOf(em.at);
            out.symbols.push_back(em);
            k++;
            std::string value;
            bool numeric = true;
            if (is(k, "=")) {
                size_t e = expression(k + 1, Stop::Comma);
                value = src(k + 1, e);
                numeric = toks[k + 1].t != T::Str && toks[k + 1].t != T::Tpl;
                // a reference to an earlier member by its bare name works: they are consts
                k = e;
                bool literal = !value.empty() && (std::isdigit((unsigned char)value[0]) || value[0] == '-');
                if (literal) {
                    char* endp = nullptr;
                    long v = std::strtol(value.c_str(), &endp, 0);
                    if (endp && *endp == 0) next = v + 1;
                    else prev = value;
                } else {
                    prev = numeric ? "(" + value + ")" : "";
                }
                if (!literal && numeric) next = 0;
            } else {
                if (!prevNumeric) problem(mstart, "an enum member after a string member needs a value");
                value = prev.empty() ? std::to_string(next) : prev + " + " + std::to_string(next);
                if (!prev.empty()) next++;
                else next++;
            }
            if (!prev.empty() && value.find(prev) == std::string::npos && !is(mstart + 1, "=")) {
            }
            prevNumeric = numeric;
            std::string q = "\"" + member + "\"";
            std::string code;
            if (plain)
                code = "const " + member + " = " + value + "; " + name + "[" + q + "] = " + member + ";" + (numeric ? " " + name + "[" + member + "] = " + q + ";" : "");
            else
                code = name + "[" + q + "] = " + value + ";" + (numeric ? " " + name + "[" + name + "[" + q + "]] = " + q + ";" : "");
            size_t mend = is(k, ",") ? k + 1 : k;
            if (typescript) replace(toks[mstart].s, toks[mend - 1].e, code);
            k = mend;
            if (k == mstart) k++;
        }
        size_t after = close + 1;
        if (is(after, ";")) after++;
        if (typescript) replace(toks[close].s, toks[after - 1].e, "return " + name + "; })({});");
        return after;
    }

    // `let`, `const`, `var`: declarators until `;` or the end of the statement.
    size_t declarators(size_t i, bool exported, Kind kind, size_t close, bool inFor = false) {
        size_t k = i + 1;
        while (k < close && !end(k)) {
            size_t b0 = k;
            std::string name;
            size_t b = binding(k, &name);
            if (b == k) break;
            std::vector<size_t> names;
            patternNames(b0, b, names);
            k = b;
            if (is(k, "!")) {
                blank(k, k + 1);
                k++;
            }
            std::string ty;
            if (is(k, ":")) {
                size_t e = type(k + 1);
                ty = src(k + 1, e);
                blank(k, e);
                k = e;
            }
            std::string init;
            if (is(k, "=")) {
                size_t e = expression(k + 1, inFor ? Stop::ForHead : Stop::Comma);
                init = src(k + 1, e);
                k = e;
            }
            for (size_t nt : names) {
                Symbol sym;
                sym.name = std::string(text(nt));
                sym.kind = kind;
                sym.exported = exported;
                sym.doc = docOf(b0 > i + 1 ? b0 : i);
                if (names.size() == 1) {
                    sym.type = ty;
                    sym.init = init.size() > 400 ? "" : init;
                }
                sym.scopeStart = toks[nt].s;
                symbol(sym, nt);
            }
            if (is(k, ",")) {
                k++;
                continue;
            }
            break;
        }
        if (is(k, ";")) k++;
        return k;
    }

    // Is the token at i the start of a TypeScript declaration word (type, interface, ...)?
    bool tsDecl(size_t i, const char* w) const {
        if (!is(i, w)) return false;
        if (toks[i + 1].nl) return false;
        std::string_view x(w);
        if (x == "type") return ident(i + 1) && (is(i + 2, "=") || is(i + 2, "<"));
        if (x == "interface") return ident(i + 1) && (is(i + 2, "{") || is(i + 2, "extends") || is(i + 2, "<"));
        if (x == "declare") return ident(i + 1) && !is(i + 1, "in");
        if (x == "abstract") return is(i + 1, "class");
        if (x == "namespace" || x == "module") return ident(i + 1) || toks[i + 1].t == T::Str;
        return true;
    }

    size_t statement(size_t i, size_t close) {
        size_t k = i;
        if (is(k, ";")) return k + 1;
        if (is(k, "{")) {
            size_t c = match(k);
            scopes.emplace_back();
            statements(k + 1, c);
            closeScope(toks[c].s);
            return c + 1;
        }
        bool exported = false;
        size_t declStart = k;
        if (is(k, "@") && typescript) {
            problem(k, "decorators are not supported: TypeScript would turn them into code");
            return skipStatement(k);
        }
        if (is(k, "export")) {
            exported = true;
            if (is(k + 1, "=")) {
                problem(k, "`export =` is not supported: use `export default`");
                return skipStatement(k);
            }
            if (is(k + 1, "type") && (is(k + 2, "{") || is(k + 2, "*"))) { // export type {...} from
                size_t e = skipStatement(k);
                blank(k, e);
                return e;
            }
            if (is(k + 1, "{")) return exportList(k + 1);
            if (is(k + 1, "*")) return skipStatement(k);
            if (is(k + 1, "default")) {
                k += 2;
                if (is(k, "abstract") && is(k + 1, "class")) {
                    blank(k, k + 1);
                    k++;
                }
                if (is(k, "interface")) return interfaceDecl(k, declStart, true);
                if (is(k, "class")) return classDecl(k, declStart, true);
                if (is(k, "function") || (is(k, "async") && is(k + 1, "function"))) return functionDecl(k, declStart, true);
                size_t e = expression(k, Stop::Statement);
                if (is(e, ";")) e++;
                return e;
            }
            k++;
        }
        if (is(k, "declare") && tsDecl(k, "declare")) {
            // ambient: parsed for its declarations (completion), then erased
            ambient++;
            size_t x = k + 1;
            size_t e;
            if (is(x, "const") || is(x, "let") || is(x, "var")) e = declarators(x, exported, is(x, "const") ? Kind::Const : Kind::Variable, close);
            else if (is(x, "function") || is(x, "async")) e = functionDecl(x, declStart, exported);
            else if (is(x, "class") || (is(x, "abstract") && is(x + 1, "class"))) e = classDecl(is(x, "abstract") ? x + 1 : x, declStart, exported);
            else if (is(x, "namespace") || is(x, "module") || is(x, "global")) e = namespaceBody(x, close);
            else if (tsDecl(x, "type") || tsDecl(x, "interface") || is(x, "enum") || (is(x, "const") && is(x + 1, "enum"))) e = statement(x, close);
            else e = skipDeclaration(x);
            ambient--;
            blank(declStart, e);
            return e;
        }
        if (tsDecl(k, "type")) return typeAlias(k, declStart, exported);
        if (tsDecl(k, "interface")) return interfaceDecl(k, declStart, exported);
        if ((is(k, "namespace") || is(k, "module")) && tsDecl(k, "namespace")) {
            size_t e = namespaceBody(k, close);
            // a namespace of types only is erased; one with values needs code
            bool values = false;
            for (size_t x = k; x < e; x++)
                if (is(x, "const") || is(x, "let") || is(x, "var") || is(x, "function") || is(x, "class") || is(x, "enum")) values = true;
            if (values && typescript)
                problem(k, "a namespace with values needs code that type stripping does not write: use a module (a file with exports) or an object");
            blank(declStart, e);
            return e;
        }
        if (is(k, "enum") || (is(k, "const") && is(k + 1, "enum"))) {
            bool isConst = is(k, "const");
            if (isConst) k++;
            return enumDecl(k, isConst ? k - 1 : declStart, exported, isConst);
        }
        if (is(k, "abstract") && tsDecl(k, "abstract")) {
            blank(k, k + 1);
            k++;
        }
        if (is(k, "class")) return classDecl(k, declStart, exported);
        if (is(k, "function") || (is(k, "async") && is(k + 1, "function") && !toks[k + 1].nl)) return functionDecl(k, declStart, exported);
        if ((is(k, "let") && (ident(k + 1) || is(k + 1, "{") || is(k + 1, "["))) || is(k, "var"))
            return declarators(k, exported, is(k, "let") || is(k, "var") ? Kind::Variable : Kind::Const, close);
        if (is(k, "const")) return declarators(k, exported, Kind::Const, close);
        if (is(k, "import") && !is(k + 1, "(") && !is(k + 1, ".")) return importDecl(k);
        if (exported) return skipStatement(k);
        if (is(k, "if") || is(k, "while") || is(k, "with")) {
            size_t c = match(k + 1);
            expression(k + 2, Stop::Paren);
            return statement(c + 1, close);
        }
        if (is(k, "for")) {
            size_t h = k + 1;
            if (is(h, "await")) h++;
            size_t c = match(h);
            size_t x = h + 1;
            scopes.emplace_back();
            if (is(x, "let") || is(x, "const") || is(x, "var")) x = declarators(x, false, is(x, "const") ? Kind::Const : Kind::Variable, c, true);
            while (x < c) {
                size_t n = expression(x, Stop::ForHead);
                x = n <= x ? x + 1 : n;
                if (is(x, ";")) x++;
            }
            size_t e = statement(c + 1, close);
            closeScope(toks[std::min(e, toks.size() - 1)].s);
            return e;
        }
        if (is(k, "do")) {
            size_t e = statement(k + 1, close);
            if (is(e, "while")) e = match(e + 1) + 1;
            if (is(e, ";")) e++;
            return e;
        }
        if (is(k, "else") || is(k, "try") || is(k, "finally")) return statement(k + 1, close);
        if (is(k, "catch")) {
            size_t x = k + 1;
            if (is(x, "(")) {
                size_t c = match(x);
                size_t b = binding(x + 1, nullptr);
                if (is(b, ":")) blank(b, type(b + 1));
                x = c + 1;
            }
            return statement(x, close);
        }
        if (is(k, "switch")) {
            size_t c = match(k + 1);
            expression(k + 2, Stop::Paren);
            size_t open = c + 1;
            if (!is(open, "{")) return open;
            size_t bc = match(open);
            scopes.emplace_back();
            size_t x = open + 1;
            while (x < bc) {
                if (is(x, "case")) {
                    x = expression(x + 1, Stop::Statement);
                    if (is(x, ":")) x++;
                    continue;
                }
                if (is(x, "default") && is(x + 1, ":")) {
                    x += 2;
                    continue;
                }
                size_t n = statement(x, bc);
                x = n <= x ? x + 1 : n;
            }
            closeScope(toks[bc].s);
            return bc + 1;
        }
        if ((is(k, "return") || is(k, "throw")) && !toks[k + 1].nl) {
            size_t e = expression(k + 1, Stop::Statement);
            if (is(e, ";")) e++;
            return e;
        }
        if (is(k, "break") || is(k, "continue") || is(k, "return") || is(k, "debugger")) {
            size_t e = k + 1;
            if (ident(e) && !toks[e].nl) e++;
            if (is(e, ";")) e++;
            return e;
        }
        // a label
        if (ident(k) && is(k + 1, ":") && !isKeyword(text(k))) return statement(k + 2, close);
        size_t e = expression(k, Stop::Statement);
        if (is(e, ";")) e++;
        return e;
    }

    // `namespace N { ... }`, `module "m" { ... }`, `global { ... }`: the
    // statements inside, with N as the container of their variables.
    size_t namespaceBody(size_t k, size_t close) {
        size_t x = k + 1;
        std::string name;
        if (!is(k, "global")) {
            name = std::string(text(x));
            while (ident(x) && is(x + 1, ".") && ident(x + 2)) x += 2; // a.b.c
            x++;
        }
        if (!is(x, "{")) return skipDeclaration(k);
        size_t c = match(x);
        namespaces.push_back(name);
        scopes.emplace_back();
        depth++;
        statements(x + 1, std::min(c, close));
        depth--;
        closeScope(toks[c].s);
        namespaces.pop_back();
        return c + 1;
    }

    size_t functionDecl(size_t k, size_t declStart, bool exported) {
        if (is(k, "async")) k++;
        k++; // function
        if (is(k, "*")) k++;
        Symbol f;
        f.kind = Kind::Function;
        f.exported = exported;
        f.doc = docOf(declStart);
        size_t nameTok = 0;
        if (ident(k)) {
            f.name = std::string(text(k));
            nameTok = k;
            k++;
        }
        size_t e = functionRest(k, declStart, &f);
        if (nameTok && !f.name.empty()) {
            // functions are hoisted: visible in the whole scope
            f.scopeStart = scopes.size() > 1 ? 0 : 0;
            symbol(f, nameTok);
        }
        return e;
    }

    // The end of a declaration after `declare` (or of a namespace).
    size_t skipDeclaration(size_t k) {
        size_t x = k;
        while (!end(x)) {
            if (is(x, "{")) {
                size_t c = match(x);
                // a class or a namespace ends with its body; a variable may go on
                if (is(k, "class") || is(k, "namespace") || is(k, "module") || is(k, "global") || is(k, "enum") || is(k, "abstract") || is(k, "interface")) {
                    x = c + 1;
                    break;
                }
                x = c + 1;
                continue;
            }
            if (is(x, ";")) {
                x++;
                break;
            }
            if (x > k && toks[x].nl && !is(x, "|") && !is(x, "&") && !is(x - 1, ",") && !is(x - 1, ":") && !is(x - 1, "=") && !is(x - 1, "|") && !is(x - 1, "&") && !is(x - 1, "=>"))
                break;
            if (is(x, "(") || is(x, "[")) x = match(x);
            x++;
        }
        return x;
    }

    size_t skipStatement(size_t k) {
        size_t x = k;
        while (!end(x) && !is(x, ";")) {
            if (x > k && toks[x].nl && exprEnd(x - 1) && !is(x, "from") && !is(x, "as")) break;
            if (is(x, "{") || is(x, "(") || is(x, "[")) x = match(x);
            x++;
        }
        if (is(x, ";")) x++;
        return x;
    }

    // `export { a, type B, c as d }`: type-only names are erased.
    size_t exportList(size_t open) {
        size_t c = match(open);
        size_t k = open + 1;
        while (k < c) {
            size_t start = k;
            bool typeOnly = is(k, "type") && ident(k + 1) && !is(k + 1, ",") && !is(k + 1, "as");
            std::string name(text(typeOnly ? k + 1 : k));
            while (k < c && !is(k, ",")) k++;
            size_t e = is(k, ",") ? k + 1 : k;
            bool isType = typeOnly || std::find(typeNames.begin(), typeNames.end(), name) != typeNames.end();
            if (isType) blank(start, e);
            k = e;
        }
        size_t e = c + 1;
        if (is(e, "from")) e += 2;
        if (is(e, ";")) e++;
        return e;
    }

    size_t importDecl(size_t k) {
        size_t e = skipStatement(k);
        // `import type X from` and `import type { X } from`: all of it goes
        if (is(k + 1, "type") && (ident(k + 2) || is(k + 2, "{") || is(k + 2, "*")) && !is(k + 2, "from")) {
            blank(k, e);
            return e;
        }
        if (is(k + 1, "=") || (ident(k + 1) && is(k + 2, "=") && typescript)) {
            problem(k, "`import x = require(...)` is not supported: use `import x from \"...\"`");
            return e;
        }
        // the bindings: default, * as ns, { a, type B, c as d }
        for (size_t x = k + 1; x < e; x++) {
            if (is(x, "from")) break;
            if (is(x, "{")) {
                size_t c = match(x);
                size_t y = x + 1;
                while (y < c) {
                    size_t start = y;
                    bool typeOnly = is(y, "type") && ident(y + 1) && !is(y + 1, ",") && !is(y + 1, "as");
                    size_t nameAt = y;
                    while (y < c && !is(y, ",")) {
                        nameAt = y;
                        y++;
                    }
                    size_t se = is(y, ",") ? y + 1 : y;
                    if (typeOnly)
                        blank(start, se);
                    else if (ident(nameAt))
                        addImport(nameAt, start, se);
                    y = se;
                }
                x = c;
                continue;
            }
            if (is(x, "*") && is(x + 1, "as") && ident(x + 2)) {
                addImport(x + 2, x, x + 3);
                x += 2;
                continue;
            }
            if (ident(x) && !is(x, "type") && (is(x + 1, ",") || is(x + 1, "from"))) {
                size_t se = is(x + 1, ",") ? x + 2 : x + 1;
                addImport(x, x, is(x + 1, ",") ? se : x + 1);
            }
        }
        return e;
    }

    void addImport(size_t nameTok, size_t from, size_t to) {
        Symbol sym;
        sym.name = std::string(text(nameTok));
        sym.kind = Kind::Import;
        symbol(sym, nameTok);
        imports.push_back({sym.name, toks[from].s, toks[to - 1].e});
    }

    // ---- expressions ----

    enum class Stop { Statement, Comma, Paren, Bracket, Brace, Member, ForHead, Heritage, Template };

    // Skim an expression from i; returns the index of the token that ends it.
    size_t expression(size_t i, Stop stop) {
        size_t k = i;
        int ternary = 0;
        bool operand = true; // the next token is an operand (not an operator)
        while (!end(k)) {
            const Tok& t = toks[k];
            std::string_view w = text(k);
            if (t.t == T::Punct) {
                if (w == ")" || w == "]" || w == "}") return k;
                if (w == ";") return k;
                if (w == "," && stop != Stop::Paren && stop != Stop::Bracket && stop != Stop::Template) return k;
                if (w == ":") {
                    if (ternary > 0) {
                        ternary--;
                        k++;
                        operand = true;
                        continue;
                    }
                    return k;
                }
            }
            if (t.t == T::Tpl && (t.tpl == Middle || t.tpl == Tail) && stop == Stop::Template) return k;
            if (stop == Stop::Heritage && (is(k, "{") || is(k, "implements") || (is(k, "<") && k > i))) return k;
            if (stop == Stop::ForHead && (is(k, "of") || is(k, "in")) && k > i) return k;
            // ASI: a line break between a value and something that starts a new statement
            if (k > i && t.nl && exprEnd(k - 1) && !operand &&
                (t.t == T::Ident || t.t == T::Num || t.t == T::Str || t.t == T::Private || is(k, "{") || is(k, "!") || is(k, "~") || is(k, "++") || is(k, "--") ||
                 (t.t == T::Tpl && false))) {
                if (!(t.t == T::Ident && (w == "as" || w == "satisfies" || w == "instanceof" || w == "in"))) return k;
            }
            size_t n = term(k, operand, stop, ternary);
            k = n;
        }
        return k;
    }

    // One step of an expression at k; updates `operand`. Returns the next index.
    size_t term(size_t k, bool& operand, Stop stop, int& ternary) {
        (void)stop;
        const Tok& t = toks[k];
        std::string_view w = text(k);
        if (t.t == T::Tpl) {
            if (t.tpl == Whole) {
                operand = false;
                return k + 1;
            }
            // a template with substitutions
            size_t x = k + 1;
            while (!end(x)) {
                x = expression(x, Stop::Template);
                if (end(x)) break;
                if (toks[x].t == T::Tpl && toks[x].tpl == Tail) {
                    x++;
                    break;
                }
                if (toks[x].t == T::Tpl && toks[x].tpl == Middle) {
                    x++;
                    continue;
                }
                x++;
            }
            operand = false;
            return x;
        }
        if (t.t == T::Ident) {
            if (operand) {
                if (w == "function") {
                    size_t x = k + 1;
                    if (is(x, "*")) x++;
                    Symbol f;
                    if (ident(x) && !is(x, "(")) x++;
                    size_t e = functionRest(x, k, &f);
                    operand = false;
                    return e;
                }
                if (w == "class") {
                    size_t e = classDecl(k, k, false);
                    operand = false;
                    return e;
                }
                if (w == "async" && !toks[k + 1].nl && (is(k + 1, "(") || ident(k + 1) || is(k + 1, "function") || is(k + 1, "<"))) {
                    if (is(k + 1, "function")) return term(k + 1, operand, stop, ternary);
                    size_t a = arrow(k + 1);
                    if (a) {
                        operand = false;
                        return a;
                    }
                }
                // x => ...
                if (!isKeyword(w) && is(k + 1, "=>") && !toks[k + 1].nl) {
                    Symbol p;
                    p.name = std::string(w);
                    p.kind = Kind::Param;
                    pendingParams.clear();
                    pendingParams.push_back({p, k});
                    size_t e = arrowBody(k + 2);
                    operand = false;
                    return e;
                }
                if (w == "new" || w == "typeof" || w == "void" || w == "delete" || w == "await" || w == "yield" || w == "in" || w == "of" || w == "instanceof") {
                    operand = true;
                    return k + 1;
                }
                operand = false;
                return k + 1;
            }
            // after a value
            if ((w == "as" || w == "satisfies") && typescript && !toks[k].nl) {
                size_t e = is(k + 1, "const") ? k + 2 : type(k + 1);
                if (e > k + 1) {
                    blank(k, e);
                    return e;
                }
            }
            operand = true;
            return k + 1;
        }
        if (t.t == T::Punct) {
            if (w == "(") {
                if (operand) {
                    size_t a = arrow(k);
                    if (a) {
                        operand = false;
                        return a;
                    }
                }
                size_t c = match(k);
                expressionList(k + 1, c);
                operand = false;
                return c + 1;
            }
            if (w == "[") {
                size_t c = match(k);
                expressionList(k + 1, c);
                operand = false;
                return c + 1;
            }
            if (w == "{") {
                size_t c = match(k);
                if (operand) objectLiteral(k, c);
                else expressionList(k + 1, c);
                operand = false;
                return c + 1;
            }
            if (w == "<" && typescript) {
                if (operand) {
                    // a generic arrow function, or an old cast
                    size_t a = angle(k);
                    if (a && (is(a, "(") || (is(a, "async")))) {
                        size_t ar = arrow(a);
                        if (ar) {
                            blank(k, a);
                            operand = false;
                            return ar;
                        }
                    }
                    if (a) {
                        problem(k, "a `<T>value` cast is not supported: write `value as T`");
                        return a;
                    }
                } else {
                    // type arguments of a call: f<T>(x), new Map<K, V>()
                    size_t a = angle(k);
                    if (a && (is(a, "(") || (toks[a].t == T::Tpl) || is(a, ")") || is(a, ",") || is(a, ";") || is(a, ".") || is(a, "]") || end(a) || toks[a].nl)) {
                        blank(k, a);
                        return a;
                    }
                }
                operand = true;
                return k + 1;
            }
            if (w == "!" && !operand && typescript) {
                // a non-null assertion: x!
                blank(k, k + 1);
                return k + 1;
            }
            if (w == "?") {
                ternary++;
                operand = true;
                return k + 1;
            }
            if (w == "++" || w == "--") return k + 1;
            if (w == "?." || w == ".") {
                operand = false;
                // a member name, also a keyword: a.default, a?.[x], a?.(x)
                if (ident(k + 1) || toks[k + 1].t == T::Private) return k + 2;
                return k + 1;
            }
            if (w == "=>") {
                operand = true;
                return k + 1;
            }
            operand = true;
            return k + 1;
        }
        operand = false;
        return k + 1;
    }

    // Expressions separated by commas until `close` (arguments, array items, ...).
    void expressionList(size_t i, size_t close) {
        size_t k = i;
        while (k < close) {
            if (is(k, ",") || is(k, "...")) {
                k++;
                continue;
            }
            size_t n = expression(k, Stop::Comma);
            k = n <= k ? k + 1 : n;
        }
    }

    // An arrow function from `(` or a name at i (also `async` before it): returns the index after it, or 0.
    size_t arrow(size_t i) {
        size_t k = i;
        if (ident(k) && !isKeyword(text(k)) && is(k + 1, "=>")) {
            pendingParams.clear();
            Symbol p;
            p.name = std::string(text(k));
            p.kind = Kind::Param;
            pendingParams.push_back({p, k});
            return arrowBody(k + 2);
        }
        size_t typeStart = 0, typeEnd = 0;
        if (is(k, "<") && typescript) {
            size_t a = angle(k);
            if (!a) return 0;
            typeStart = k;
            typeEnd = a;
            k = a;
        }
        if (!is(k, "(")) return 0;
        size_t c = match(k);
        size_t after = c + 1;
        size_t retEnd = 0;
        if (is(after, ":") && typescript) {
            size_t e = type(after + 1, true);
            if (e > after + 1 && is(e, "=>") && !toks[e].nl) retEnd = e;
            else return 0;
        } else if (!(is(after, "=>") && !toks[after].nl)) {
            return 0;
        }
        if (typeEnd) blank(typeStart, typeEnd);
        pendingParams.clear();
        std::vector<Param> ps;
        params(k, &ps, false);
        if (retEnd) {
            blank(after, retEnd);
            after = retEnd;
        }
        return arrowBody(after + 1);
    }

    size_t arrowBody(size_t i) {
        if (is(i, "{")) return body(i, nullptr);
        auto params = std::move(pendingParams);
        pendingParams.clear();
        depth++;
        size_t e = expression(i, Stop::Comma);
        depth--;
        (void)params;
        return e;
    }

    // An object literal {...} from `open` to `close`.
    void objectLiteral(size_t open, size_t close) {
        size_t k = open + 1;
        while (k < close) {
            if (is(k, ",")) {
                k++;
                continue;
            }
            if (is(k, "...")) {
                k = expression(k + 1, Stop::Comma);
                continue;
            }
            size_t start = k;
            while (ident(k) && (text(k) == "get" || text(k) == "set" || text(k) == "async") && !(is(k + 1, ":") || is(k + 1, "(") || is(k + 1, ",") || is(k + 1, "}") || is(k + 1, "=")))
                k++;
            if (is(k, "*")) k++;
            if (is(k, "[")) k = expression(k + 1, Stop::Bracket) + 1;
            else k++;
            if (is(k, "?")) { // an optional method in a literal is not JS; leave it
            }
            if (is(k, "(") || is(k, "<")) {
                Symbol f;
                k = functionRest(k, start, &f);
                continue;
            }
            if (is(k, ":")) {
                k = expression(k + 1, Stop::Comma);
                continue;
            }
            if (is(k, "=")) { // a default in a pattern
                k = expression(k + 1, Stop::Comma);
                continue;
            }
            if (k == start) k++;
        }
    }

    // ---- the end: unused imports, the edits ----

    // Imported names that the JavaScript does not use are types: TypeScript
    // leaves them out, and so does this (an import of a type that has no
    // value at run time would fail).
    void dropTypeImports() {
        if (!typescript) return;
        // where the JavaScript has code (outside the blanks)
        std::vector<std::pair<size_t, size_t>> blanks;
        for (const Edit& e : edits)
            if (e.blank) blanks.push_back({e.from, e.to});
        std::sort(blanks.begin(), blanks.end());
        auto erased = [&](size_t off) {
            auto it = std::upper_bound(blanks.begin(), blanks.end(), std::make_pair(off, (size_t)-1));
            if (it == blanks.begin()) return false;
            --it;
            return off >= it->first && off < it->second;
        };
        for (const ImportName& im : imports) {
            bool used = false;
            for (size_t k = 0; k < toks.size() && !used; k++) {
                if (toks[k].t != T::Ident || text(k) != im.name) continue;
                if (toks[k].s >= im.from && toks[k].s < im.to) continue;
                if (k > 0 && (is(k - 1, ".") || is(k - 1, "?."))) continue;
                if (erased(toks[k].s)) continue;
                used = true;
            }
            if (!used) edits.push_back({im.from, im.to, "", true});
        }
    }

    std::string apply() {
        std::sort(edits.begin(), edits.end(), [](const Edit& a, const Edit& b) { return a.from < b.from || (a.from == b.from && a.to > b.to); });
        std::string o;
        o.reserve(s.size() + 64);
        size_t at = 0;
        for (const Edit& e : edits) {
            if (e.from < at) {
                // inside an edit that is done already
                if (e.to <= at) continue;
            }
            size_t from = std::max(e.from, at);
            o.append(s, at, from - at);
            if (e.blank) {
                for (size_t k = from; k < e.to; k++) o.push_back(s[k] == '\n' || s[k] == '\r' ? s[k] : ' ');
            } else {
                o += e.text;
                for (size_t k = from; k < e.to; k++)
                    if (s[k] == '\n') o.push_back('\n');
            }
            at = e.to;
        }
        o.append(s, at, std::string::npos);
        return o;
    }
};

} // namespace

Result strip(const std::string& source, bool typescript) {
    Result r;
    Lexer lx(source);
    lx.run();
    Parser p(source, lx, typescript, r);
    p.scopes.emplace_back();
    p.statements(0, lx.toks.size() - 1);
    p.closeScope(source.size());
    p.dropTypeImports();
    r.js = typescript ? p.apply() : source;
    for (const Problem& x : lx.problems) r.problems.push_back(x);
    // symbols without a name (a function expression's) are of no use
    r.symbols.erase(std::remove_if(r.symbols.begin(), r.symbols.end(), [](const Symbol& s) { return s.name.empty(); }), r.symbols.end());
    return r;
}

} // namespace ts
