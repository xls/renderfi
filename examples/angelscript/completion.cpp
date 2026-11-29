// Editor help for AngelScript (see completion.h).

#include "completion.h"

#include <algorithm>
#include <cctype>
#include <cstring>
#include <set>

namespace ascomplete {
namespace {

// ---- the text: tokens ----

struct Tok {
    enum Type { Ident, Number, String, Punct } type;
    size_t at, end;
    std::string s;
};

bool identStart(char c) {
    return std::isalpha((unsigned char)c) || c == '_';
}

bool identChar(char c) {
    return std::isalnum((unsigned char)c) || c == '_';
}

// The tokens of text[0..limit): comments are left out, a string is one token.
std::vector<Tok> lex(const std::string& text, size_t limit = std::string::npos) {
    std::vector<Tok> out;
    size_t n = std::min(limit, text.size()), i = 0;
    while (i < n) {
        char c = text[i];
        if (std::isspace((unsigned char)c)) {
            i++;
        } else if (c == '/' && i + 1 < n && text[i + 1] == '/') {
            while (i < n && text[i] != '\n') i++;
        } else if (c == '/' && i + 1 < n && text[i + 1] == '*') {
            size_t e = text.find("*/", i + 2);
            i = e == std::string::npos ? n : e + 2;
        } else if (c == '"' && text.compare(i, 3, "\"\"\"") == 0) {
            size_t e = text.find("\"\"\"", i + 3);
            size_t end = e == std::string::npos ? n : std::min(n, e + 3);
            out.push_back({Tok::String, i, end, ""});
            i = end;
        } else if (c == '"' || c == '\'') {
            size_t j = i + 1;
            while (j < n && text[j] != c && text[j] != '\n') j += text[j] == '\\' ? 2 : 1;
            j = std::min(n, j + 1);
            out.push_back({Tok::String, i, j, ""});
            i = j;
        } else if (identStart(c)) {
            size_t j = i;
            while (j < n && identChar(text[j])) j++;
            out.push_back({Tok::Ident, i, j, text.substr(i, j - i)});
            i = j;
        } else if (std::isdigit((unsigned char)c)) {
            size_t j = i;
            while (j < n && (std::isalnum((unsigned char)text[j]) || text[j] == '.')) j++;
            out.push_back({Tok::Number, i, j, text.substr(i, j - i)});
            i = j;
        } else if (c == ':' && i + 1 < n && text[i + 1] == ':') {
            out.push_back({Tok::Punct, i, i + 2, "::"});
            i += 2;
        } else {
            out.push_back({Tok::Punct, i, i + 1, std::string(1, c)});
            i++;
        }
    }
    return out;
}

// Is the place inside a comment or a string?
bool inCommentOrString(const std::string& text, size_t offset) {
    size_t i = 0, n = std::min(offset, text.size());
    while (i < n) {
        char c = text[i];
        if (c == '/' && i + 1 < text.size() && text[i + 1] == '/') {
            size_t e = text.find('\n', i);
            if (e == std::string::npos || e >= offset) return true;
            i = e;
        } else if (c == '/' && i + 1 < text.size() && text[i + 1] == '*') {
            size_t e = text.find("*/", i + 2);
            if (e == std::string::npos || e + 2 > offset) return true;
            i = e + 2;
        } else if (c == '"' || c == '\'') {
            size_t j = i + 1;
            while (j < text.size() && text[j] != c && text[j] != '\n') j += text[j] == '\\' ? 2 : 1;
            if (j >= offset) return true;
            i = j + 1;
        } else {
            i++;
        }
    }
    return false;
}

const std::set<std::string>& keywords() {
    static const std::set<std::string> k = {
        "and", "abstract", "auto", "bool", "break", "case", "cast", "catch", "class", "const", "continue", "default", "do", "double", "else", "enum", "explicit", "external",
        "false", "final", "float", "for", "from", "funcdef", "function", "get", "if", "import", "in", "inout", "int", "interface", "int8", "int16", "int32", "int64", "is",
        "mixin", "namespace", "not", "null", "or", "out", "override", "private", "property", "protected", "return", "set", "shared", "super", "switch", "this", "true", "try",
        "typedef", "uint", "uint8", "uint16", "uint32", "uint64", "void", "while", "xor"};
    return k;
}

// Words that start a statement, never a type.
bool notAType(const std::string& w) {
    static const std::set<std::string> k = {"return", "if", "else", "while", "for", "do", "switch", "case", "break", "continue", "try", "catch", "default", "and", "or", "not",
                                            "xor", "is", "cast", "null", "true", "false", "this", "super", "in", "out", "inout", "import", "funcdef", "typedef", "namespace",
                                            "class", "interface", "enum", "shared", "external", "abstract", "final", "override", "private", "protected", "mixin", "function"};
    return k.count(w) != 0;
}

// The text of a type with its spaces made single.
std::string squeeze(const std::string& s) {
    std::string o;
    bool space = false;
    for (char c : s) {
        if (std::isspace((unsigned char)c)) {
            space = !o.empty();
            continue;
        }
        if (space) o += ' ';
        space = false;
        o += c;
    }
    return o;
}

// ---- the text: an outline of its declarations ----

struct Var {
    std::string name, type;
    size_t at = 0;
};

struct Func {
    std::string name, ret, params; // params: the text between the parentheses
    std::string owner;             // the class of a method
    size_t at = 0, bodyStart = 0, bodyEnd = 0;
    std::vector<Var> paramVars;
    std::string decl() const { return squeeze((ret.empty() ? "" : ret + " ") + name + "(" + params + ")"); }
};

struct Class {
    std::string name;
    std::vector<std::string> bases;
    bool isInterface = false;
    size_t at = 0, bodyStart = 0, bodyEnd = 0;
    std::vector<Var> fields;
    std::vector<Func> methods;
};

struct EnumDecl {
    std::string name;
    std::vector<std::string> values;
};

struct Outline {
    std::vector<Class> classes;
    std::vector<Func> funcs;
    std::vector<Var> globals;
    std::vector<EnumDecl> enums;
    const Class* cls(const std::string& name) const {
        for (const Class& c : classes)
            if (c.name == name) return &c;
        return nullptr;
    }
};

struct Parser {
    const std::string& text;
    const std::vector<Tok>& t;

    bool is(size_t i, const char* s) const { return i < t.size() && t[i].s == s && t[i].type != Tok::String; }

    // The token after the bracket that opens at i: (, [, { or <.
    size_t skipGroup(size_t i) const {
        const std::string open = t[i].s;
        const std::string close = open == "(" ? ")" : open == "[" ? "]" : open == "{" ? "}" : ">";
        int depth = 0;
        for (; i < t.size(); i++) {
            if (t[i].type != Tok::Punct) continue;
            if (t[i].s == open) depth++;
            if (t[i].s == close && --depth == 0) return i + 1;
            if (open == "<" && (t[i].s == ";" || t[i].s == "{" || t[i].s == ")")) return i; // not a template
        }
        return t.size();
    }

    // A type at i: the index after it, or i when there is none.
    size_t type(size_t i) const {
        size_t j = i;
        if (is(j, "const")) j++;
        if (j >= t.size() || t[j].type != Tok::Ident || notAType(t[j].s)) return i;
        j++;
        while (is(j, "::") && j + 1 < t.size() && t[j + 1].type == Tok::Ident) j += 2;
        if (is(j, "<")) j = skipGroup(j);
        for (;;) {
            if (is(j, "@") || is(j, "const")) {
                j++;
            } else if (is(j, "&")) {
                j++;
                if (is(j, "in") || is(j, "out") || is(j, "inout")) j++;
            } else if (is(j, "[") && is(j + 1, "]")) {
                j += 2;
            } else {
                break;
            }
        }
        return j;
    }

    std::string textOf(size_t a, size_t b) const { return a < b ? squeeze(text.substr(t[a].at, t[b - 1].end - t[a].at)) : ""; }

    // The parameters of a function: "Type name" pieces between the parentheses at i.
    std::vector<Var> params(size_t open, size_t close) const {
        std::vector<Var> out;
        size_t i = open + 1;
        while (i < close) {
            size_t e = type(i);
            if (e > i && e < close && t[e].type == Tok::Ident) out.push_back({t[e].s, textOf(i, e), t[e].at});
            // to the next comma at this depth
            int depth = 0;
            while (i < close) {
                if (t[i].s == "(" || t[i].s == "<" || t[i].s == "[") depth++;
                if (t[i].s == ")" || t[i].s == ">" || t[i].s == "]") depth--;
                if (t[i].s == "," && depth <= 0 && t[i].type == Tok::Punct) break;
                i++;
            }
            i++;
        }
        return out;
    }

    // Declarations from i to the closing brace (or the end): the top level, a
    // class body or a namespace. Returns the index after the closing brace.
    size_t block(size_t i, Outline& o, Class* owner) {
        while (i < t.size()) {
            if (is(i, "}")) return i + 1;
            if (is(i, ";")) {
                i++;
                continue;
            }
            size_t k = i;
            while (k < t.size() && t[k].type == Tok::Ident && (t[k].s == "shared" || t[k].s == "abstract" || t[k].s == "final" || t[k].s == "external" || t[k].s == "private" || t[k].s == "protected"))
                k++;
            if ((is(k, "class") || is(k, "interface")) && k + 1 < t.size() && t[k + 1].type == Tok::Ident) {
                Class c;
                c.name = t[k + 1].s;
                c.isInterface = t[k].s == "interface";
                c.at = t[k + 1].at;
                size_t j = k + 2;
                if (is(j, ":")) {
                    j++;
                    while (j < t.size() && !is(j, "{") && !is(j, ";")) {
                        if (t[j].type == Tok::Ident) c.bases.push_back(t[j].s);
                        j++;
                    }
                }
                if (!is(j, "{")) {
                    i = j + 1;
                    continue;
                }
                c.bodyStart = t[j].at;
                Outline inner;
                Class* self = &c;
                size_t after = block(j + 1, inner, self);
                c.bodyEnd = after - 1 < t.size() ? t[after - 1].at : text.size();
                o.classes.push_back(c);
                for (Class& nested : inner.classes) o.classes.push_back(nested);
                i = after;
                continue;
            }
            if (is(k, "enum") && k + 1 < t.size() && t[k + 1].type == Tok::Ident) {
                EnumDecl e;
                e.name = t[k + 1].s;
                size_t j = k + 2;
                while (j < t.size() && !is(j, "{") && !is(j, ";")) j++;
                if (is(j, "{")) {
                    size_t end = skipGroup(j);
                    bool expect = true;
                    for (size_t q = j + 1; q + 1 < end; q++) {
                        if (expect && t[q].type == Tok::Ident) e.values.push_back(t[q].s);
                        expect = t[q].s == ",";
                    }
                    j = end;
                }
                o.enums.push_back(e);
                i = j;
                continue;
            }
            if (is(k, "namespace") && k + 2 < t.size() && is(k + 2, "{")) {
                i = block(k + 3, o, owner);
                continue;
            }
            if (is(k, "funcdef") || is(k, "typedef") || is(k, "import") || is(k, "mixin")) {
                while (i < t.size() && !is(i, ";")) i++;
                continue;
            }
            // a constructor or destructor of the class
            size_t nameAt = std::string::npos, retEnd = k;
            if (owner && is(k, "~")) k++;
            if (owner && k < t.size() && t[k].s == owner->name && is(k + 1, "(")) {
                nameAt = k;
            } else {
                size_t e = type(k);
                if (e > k && e < t.size() && t[e].type == Tok::Ident && !notAType(t[e].s)) {
                    nameAt = e;
                    retEnd = e;
                }
            }
            if (nameAt == std::string::npos) {
                // something else at this level: skip a statement or a group
                if (is(i, "{") || is(i, "(") || is(i, "[")) {
                    i = skipGroup(i);
                } else {
                    i++;
                }
                continue;
            }
            if (is(nameAt + 1, "(")) {
                Func f;
                f.name = t[nameAt].s;
                f.ret = retEnd > k ? textOf(k, retEnd) : "";
                f.at = t[nameAt].at;
                size_t close = skipGroup(nameAt + 1);
                f.params = close - 1 > nameAt + 1 ? text.substr(t[nameAt + 1].end, t[close - 1].at - t[nameAt + 1].end) : "";
                f.params = squeeze(f.params);
                f.paramVars = params(nameAt + 1, close - 1);
                size_t j = close;
                while (j < t.size() && t[j].type == Tok::Ident) j++; // const, override, final, property
                if (is(j, "{")) {
                    f.bodyStart = t[j].at;
                    size_t end = skipGroup(j);
                    f.bodyEnd = end - 1 < t.size() ? t[end - 1].at : text.size();
                    i = end;
                } else {
                    f.bodyStart = f.bodyEnd = 0;
                    i = j + 1;
                }
                if (owner) {
                    f.owner = owner->name;
                    owner->methods.push_back(f);
                } else {
                    o.funcs.push_back(f);
                }
                continue;
            }
            // variables: Type a = 1, b;
            std::string ty = textOf(k, retEnd);
            size_t j = nameAt;
            while (j < t.size()) {
                if (t[j].type == Tok::Ident) {
                    Var v{t[j].s, ty, t[j].at};
                    (owner ? owner->fields : o.globals).push_back(v);
                }
                // to the next comma or semicolon at this depth
                j++;
                while (j < t.size() && !is(j, ",") && !is(j, ";")) {
                    if (is(j, "(") || is(j, "{") || is(j, "[")) {
                        j = skipGroup(j);
                    } else {
                        j++;
                    }
                }
                if (!is(j, ",")) break;
                j++;
            }
            i = j + 1;
        }
        return t.size();
    }
};

Outline outline(const std::string& text) {
    std::vector<Tok> toks = lex(text);
    Parser p{text, toks};
    Outline o;
    p.block(0, o, nullptr);
    return o;
}

// The place: the class and the function it is in.
struct Place {
    const Class* cls = nullptr; // the class body the place is in (maybe in a method of it)
    const Func* fn = nullptr;   // the function or method whose body the place is in
};

Place placeOf(const Outline& o, size_t offset) {
    Place p;
    for (const Class& c : o.classes)
        if (offset > c.bodyStart && offset <= c.bodyEnd) {
            if (!p.cls || c.bodyStart > p.cls->bodyStart) p.cls = &c;
        }
    auto inside = [&](const Func& f) { return f.bodyEnd > f.bodyStart && offset > f.bodyStart && offset <= f.bodyEnd; };
    if (p.cls) {
        for (const Func& f : p.cls->methods)
            if (inside(f)) p.fn = &f;
    } else {
        for (const Func& f : o.funcs)
            if (inside(f)) p.fn = &f;
    }
    return p;
}

// The local variables of `fn` that are in view at `offset` (and its parameters).
std::vector<Var> locals(const std::string& text, const Func* fn, size_t offset) {
    std::vector<Var> out;
    if (!fn) return out;
    out = fn->paramVars;
    std::vector<Tok> toks = lex(text, offset);
    Parser p{text, toks};
    std::vector<std::pair<Var, int>> vars;
    int depth = 0;
    for (size_t i = 0; i < toks.size(); i++) {
        if (toks[i].at <= fn->bodyStart) continue;
        const std::string& s = toks[i].s;
        if (toks[i].type == Tok::Punct && s == "{") depth++;
        if (toks[i].type == Tok::Punct && s == "}") {
            depth--;
            vars.erase(std::remove_if(vars.begin(), vars.end(), [&](const std::pair<Var, int>& v) { return v.second > depth; }), vars.end());
            continue;
        }
        // a declaration starts a statement (or the first part of a for)
        bool start = i == 0 || (toks[i - 1].type == Tok::Punct && (toks[i - 1].s == "{" || toks[i - 1].s == ";" || toks[i - 1].s == "}" || toks[i - 1].s == "("));
        if (!start) continue;
        size_t e = p.type(i);
        if (e > i && e < toks.size() && toks[e].type == Tok::Ident && !notAType(toks[e].s)) {
            bool decl = e + 1 >= toks.size() || toks[e + 1].s == "=" || toks[e + 1].s == ";" || toks[e + 1].s == "," || toks[e + 1].s == ":" || toks[e + 1].s == "(";
            if (decl && !(toks[e + 1 < toks.size() ? e + 1 : e].s == "(" && toks[i].s == "return")) vars.push_back({{toks[e].s, p.textOf(i, e), toks[e].at}, depth});
        }
    }
    for (auto& v : vars) out.push_back(v.first);
    return out;
}

// ---- types ----

// "const array<Atom>@ &in" -> "array<Atom>"; "Context@" -> "Context".
std::string bare(std::string ty) {
    ty = squeeze(ty);
    for (const char* w : {"const ", "&inout", "&in", "&out"}) {
        size_t at;
        while ((at = ty.find(w)) != std::string::npos) ty.erase(at, std::strlen(w));
    }
    ty.erase(std::remove_if(ty.begin(), ty.end(), [](char c) { return c == '@' || c == '&' || c == ' '; }), ty.end());
    if (ty.size() > 2 && ty.compare(ty.size() - 2, 2, "[]") == 0) ty = "array<" + ty.substr(0, ty.size() - 2) + ">";
    if (ty.compare(0, 2, "::") == 0) ty = ty.substr(2);
    return ty;
}

// "array<Atom>" -> "array"
std::string baseName(const std::string& ty) {
    std::string b = bare(ty);
    size_t lt = b.find('<');
    if (lt != std::string::npos) b = b.substr(0, lt);
    size_t ns = b.rfind("::");
    return ns == std::string::npos ? b : b.substr(ns + 2);
}

// "array<Atom>" -> "Atom"
std::string subType(const std::string& ty) {
    std::string b = bare(ty);
    size_t lt = b.find('<'), gt = b.rfind('>');
    return lt != std::string::npos && gt > lt ? b.substr(lt + 1, gt - lt - 1) : "";
}

struct Member {
    std::string name;
    Kind kind = Kind::Field;
    std::string decl; // for the list and the doc
    std::string type; // the type it gives (a field's type, a method's return type)
    std::string doc;
    bool callable = false;
    asIScriptFunction* fn = nullptr;
};

struct Ctx {
    const Scope& scope;
    const std::string& text;
    Outline o;
    size_t offset;
    Place place;

    std::string doc(const std::string& key) const {
        if (!scope.doc) return "";
        const char* d = scope.doc(key);
        return d ? d : "";
    }

    asITypeInfo* typeInfo(const std::string& ty) const {
        std::string b = bare(ty);
        if (b.empty()) return nullptr;
        asITypeInfo* ti = nullptr;
        if (scope.module) ti = scope.module->GetTypeInfoByDecl(b.c_str());
        if (!ti && scope.engine) ti = scope.engine->GetTypeInfoByDecl(b.c_str());
        if (!ti && scope.module) ti = scope.module->GetTypeInfoByName(baseName(b).c_str());
        if (!ti && scope.engine) ti = scope.engine->GetTypeInfoByName(baseName(b).c_str());
        return ti;
    }

    std::string typeName(int typeId) const { return scope.engine ? squeeze(scope.engine->GetTypeDeclaration(typeId, true)) : ""; }

    // The declaration of an engine function, with names.
    static std::string declOf(asIScriptFunction* f) { return f ? f->GetDeclaration(false, false, true) : ""; }

    std::string returnOf(asIScriptFunction* f, const std::string& sub) const {
        asDWORD flags = 0;
        std::string r = typeName(f->GetReturnTypeId(&flags));
        if (!sub.empty() && (bare(r) == "T" || r.find("<T>") != std::string::npos)) {
            std::string b = bare(r);
            return b == "T" ? sub : b.replace(b.find("<T>"), 3, "<" + sub + ">");
        }
        return r;
    }

    // The members of a type: a class of the text first, then the engine's.
    std::vector<Member> members(const std::string& ty, int depth = 0) const {
        std::vector<Member> out;
        if (depth > 8) return out;
        std::string name = baseName(ty), sub = subType(ty);
        std::set<std::string> seen;
        if (const Class* c = o.cls(name)) {
            for (const Var& v : c->fields) out.push_back({v.name, Kind::Field, v.type + " " + v.name, v.type, "", false, nullptr});
            for (const Func& f : c->methods) {
                if (f.name == c->name || f.name == "~" + c->name) continue;
                out.push_back({f.name, Kind::Method, f.decl(), f.ret, widgetDoc(*c, f.name), true, nullptr});
            }
            for (const Member& m : out) seen.insert(m.name);
            for (const std::string& b : c->bases)
                for (Member& m : members(b, depth + 1))
                    if (seen.insert(m.name).second) out.push_back(m);
            return out;
        }
        asITypeInfo* ti = typeInfo(ty);
        if (!ti) return out;
        std::string tname = ti->GetName();
        for (asUINT i = 0; i < ti->GetPropertyCount(); i++) {
            const char* pname = nullptr;
            int typeId = 0;
            bool isPrivate = false, isProtected = false;
            ti->GetProperty(i, &pname, &typeId, &isPrivate, &isProtected);
            if (!pname || isPrivate || isProtected) continue;
            std::string t = typeName(typeId);
            out.push_back({pname, Kind::Field, squeeze(ti->GetPropertyDeclaration(i, false)), t, doc(tname + "::" + pname), false, nullptr});
            seen.insert(pname);
        }
        for (asUINT i = 0; i < ti->GetMethodCount(); i++) {
            asIScriptFunction* f = ti->GetMethodByIndex(i);
            std::string n = f->GetName();
            // operators are not typed by name; get_x and set_x are the property x
            if (n.size() > 2 && n.compare(0, 2, "op") == 0 && std::isupper((unsigned char)n[2])) continue;
            if ((n.compare(0, 4, "get_") == 0 || n.compare(0, 4, "set_") == 0) && n.size() > 4) {
                std::string p = n.substr(4);
                if (seen.insert(p).second) out.push_back({p, Kind::Property, returnOf(f, sub) + " " + p, returnOf(f, sub), doc(tname + "::" + p), false, nullptr});
                continue;
            }
            std::string d = declOf(f);
            if (!sub.empty()) {
                size_t at;
                while ((at = d.find(" T")) != std::string::npos && (at + 2 >= d.size() || !identChar(d[at + 2]))) d.replace(at + 1, 1, sub);
            }
            out.push_back({n, Kind::Method, d, returnOf(f, sub), doc(tname + "::" + n), true, f});
        }
        if (asITypeInfo* base = ti->GetBaseType()) {
            for (Member& m : members(base->GetName(), depth + 1))
                if (seen.insert(m.name + (m.callable ? "()" : "")).second) out.push_back(m);
        }
        return out;
    }

    // The doc of a method of a widget class: what the engine calls it for.
    std::string widgetDoc(const Class& c, const std::string& method) const;

    // The type of a name with no chain before it. `call`: it is called.
    std::string nameType(const std::string& name, bool call) const {
        if (name == "this" && place.cls) return place.cls->name;
        if (!call) {
            for (const Var& v : locals(text, place.fn, offset))
                if (v.name == name) return v.type;
        }
        if (place.cls) {
            for (const Member& m : members(place.cls->name))
                if (m.name == name && m.callable == call) return m.type;
        }
        for (const Var& v : o.globals)
            if (!call && v.name == name) return v.type;
        for (const Func& f : o.funcs)
            if (call && f.name == name) return f.ret;
        if (o.cls(name)) return name;
        if (scope.module) {
            for (asUINT i = 0; !call && i < scope.module->GetGlobalVarCount(); i++) {
                const char* n = nullptr;
                int typeId = 0;
                scope.module->GetGlobalVar(i, &n, nullptr, &typeId);
                if (n && name == n) return typeName(typeId);
            }
            if (call)
                if (asIScriptFunction* f = scope.module->GetFunctionByName(name.c_str())) return returnOf(f, "");
        }
        if (asIScriptEngine* e = scope.engine) {
            for (asUINT i = 0; !call && i < e->GetGlobalPropertyCount(); i++) {
                const char* n = nullptr;
                int typeId = 0;
                e->GetGlobalPropertyByIndex(i, &n, nullptr, &typeId);
                if (n && name == n) return typeName(typeId);
            }
            for (asUINT i = 0; call && i < e->GetGlobalFunctionCount(); i++) {
                asIScriptFunction* f = e->GetGlobalFunctionByIndex(i);
                if (name == f->GetName()) return returnOf(f, "");
            }
        }
        // a type: `Rect(...)` makes one
        if (typeInfo(name)) return name;
        return "";
    }
};

// One part of a chain: `ui`, `querySelector(...)`, `items[0]`.
struct Seg {
    std::string name;
    bool call = false, index = false;
    std::string sep; // the separator after it: "." or "::"
};

// The chain before `wordStart` (`a.b(...).`), nearest last. False when what
// is before is not a chain the scanner follows.
bool chainBefore(const std::string& text, size_t wordStart, std::vector<Seg>& out, std::string& sep) {
    size_t p = wordStart;
    auto skipSpace = [&]() {
        while (p > 0 && std::isspace((unsigned char)text[p - 1])) p--;
    };
    skipSpace();
    if (p > 0 && text[p - 1] == '.') {
        sep = ".";
        p--;
    } else if (p > 1 && text[p - 1] == ':' && text[p - 2] == ':') {
        sep = "::";
        p -= 2;
    } else {
        return true; // no chain
    }
    std::string next = sep;
    for (int guard = 0; guard < 64; guard++) {
        skipSpace();
        Seg s;
        s.sep = next;
        // postfixes: calls and indexes, from the right
        while (p > 0 && (text[p - 1] == ')' || text[p - 1] == ']')) {
            char close = text[p - 1], open = close == ')' ? '(' : '[';
            int depth = 0;
            size_t q = p;
            while (q > 0) {
                q--;
                if (text[q] == close) depth++;
                if (text[q] == open && --depth == 0) break;
            }
            if (depth != 0) return false;
            (close == ')' ? s.call : s.index) = true;
            p = q;
            skipSpace();
        }
        size_t end = p;
        while (p > 0 && identChar(text[p - 1])) p--;
        if (p == end) return false;
        s.name = text.substr(p, end - p);
        out.insert(out.begin(), s);
        skipSpace();
        if (p > 0 && text[p - 1] == '.') {
            next = ".";
            p--;
        } else if (p > 1 && text[p - 1] == ':' && text[p - 2] == ':') {
            next = "::";
            p -= 2;
        } else {
            return true;
        }
    }
    return false;
}

// The type a chain gives, or "" when it cannot be followed.
std::string chainType(const Ctx& c, const std::vector<Seg>& chain) {
    if (chain.empty()) return "";
    std::string ty;
    size_t i = 0;
    if (chain[0].sep == "::") {
        // Enum::VALUE, ns::name: the scope itself (the caller lists it)
        return chain[0].name;
    }
    ty = c.nameType(chain[0].name, chain[0].call);
    if (chain[0].index) ty = subType(ty).empty() ? ty : subType(ty);
    for (i = 1; i < chain.size() && !ty.empty(); i++) {
        std::string next;
        for (const Member& m : c.members(ty))
            if (m.name == chain[i].name && m.callable == chain[i].call) {
                next = m.type;
                break;
            }
        if (next.empty()) {
            for (const Member& m : c.members(ty))
                if (m.name == chain[i].name) next = m.type;
        }
        ty = next;
        if (chain[i].index && !subType(ty).empty()) ty = subType(ty);
    }
    return ty;
}

// What the methods of widget classes are, from the generated bindings.
std::vector<WidgetMethod>& widgetMethodList() {
    static std::vector<WidgetMethod> m;
    return m;
}

const WidgetMethod* widgetMethod(const std::string& name) {
    for (const WidgetMethod& m : widgetMethodList())
        if (m.name == name) return &m;
    return nullptr;
}

bool isWidgetClass(const Outline& o, const Class& c, int depth = 0) {
    if (depth > 8) return false;
    for (const std::string& b : c.bases) {
        if (b == "NativeWidget") return true;
        if (const Class* base = o.cls(b))
            if (isWidgetClass(o, *base, depth + 1)) return true;
    }
    return false;
}

// The words of the engine's contract that every widget class gets.
const char* kContract =
    "The engine does for every widget: the focus on a press and with Tab, the focus ring of CSS (:focus-visible), disabled and inert (no input, the dimmed look, "
    "the not-allowed cursor), user-select and copy, the edit keys as commands, the node in the accessibility tree. The class only adds what is its own.";

std::string Ctx::widgetDoc(const Class& c, const std::string& method) const {
    if (!isWidgetClass(o, c)) return "";
    const WidgetMethod* m = widgetMethod(method);
    if (!m) return "";
    return "Called by the engine: NativeWidget::" + m->name + ".\n" + m->doc;
}

// ---- items ----

std::string lower(std::string s) {
    for (char& c : s) c = (char)std::tolower((unsigned char)c);
    return s;
}

// Does `label` fit the word typed so far? (the letters in order, any case)
bool fits(const std::string& label, const std::string& word) {
    if (word.empty()) return true;
    std::string l = lower(label), w = lower(word);
    if (l[0] != w[0]) return false;
    size_t i = 0;
    for (char c : l)
        if (i < w.size() && c == w[i]) i++;
    return i == w.size();
}

std::string codeDoc(const std::string& decl, const std::string& doc) {
    std::string d = "```\n" + decl + "\n```";
    if (!doc.empty()) d += "\n" + doc;
    return d;
}

// The leading spaces of the line `offset` is on.
std::string indentAt(const std::string& text, size_t offset) {
    size_t start = text.rfind('\n', offset == 0 ? 0 : offset - 1);
    start = start == std::string::npos ? 0 : start + 1;
    size_t e = start;
    while (e < text.size() && (text[e] == ' ' || text[e] == '\t')) e++;
    return text.substr(start, e - start);
}

// The unit of indentation of the text (4 spaces, or a tab).
std::string unitOf(const std::string& text) {
    size_t at = 0;
    while ((at = text.find('\n', at)) != std::string::npos) {
        at++;
        if (at < text.size() && text[at] == '\t') return "\t";
        size_t n = 0;
        while (at + n < text.size() && text[at + n] == ' ') n++;
        if (n > 0 && n <= 8) return std::string(n, ' ');
    }
    return "    ";
}

// A method skeleton: `decl {`, a body, `}`; lines after the first indented
// by `base`. `caret` gets the place for the caret in the result.
std::string skeleton(const WidgetMethod& m, const std::string& base, const std::string& unit, size_t* caret) {
    std::string ret = m.decl.substr(0, m.decl.find(' '));
    std::string body;
    if (m.name == "measure") {
        body = "width = 0;\n" + base + unit + "height = 0;\n" + base + unit + "return false; // no size of its own: CSS sizes it";
    } else if (ret == "bool") {
        body = "return false;";
    } else if (ret == "Atom") {
        body = "return 0; // the node's CSS cursor";
    } else if (ret == "Result") {
        body = "return RF_SUCCESS;";
    }
    std::string s = m.decl + " {\n" + base + unit;
    if (caret) *caret = s.size();
    s += body + "\n" + base + "}";
    return s;
}

std::vector<WidgetMethod> missingOf(const Outline& o, const Class& c) {
    std::vector<WidgetMethod> out;
    for (const WidgetMethod& m : widgetMethodList()) {
        bool has = false;
        for (const Func& f : c.methods) has = has || f.name == m.name;
        if (!has) out.push_back(m);
    }
    (void)o;
    return out;
}

Kind kindOfType(asITypeInfo* ti) {
    asDWORD f = ti->GetFlags();
    if (f & asOBJ_ENUM) return Kind::Enum;
    if (f & asOBJ_FUNCDEF) return Kind::Type;
    if (ti->GetFuncdefSignature()) return Kind::Type;
    if ((f & asOBJ_SCRIPT_OBJECT) && ti->GetSize() == 0 && !(f & asOBJ_REF)) return Kind::Interface;
    return Kind::Type;
}

} // namespace

void setWidgetMethods(std::vector<WidgetMethod> methods) {
    widgetMethodList() = std::move(methods);
}

std::vector<WidgetClass> widgetClasses(const std::string& text) {
    Outline o = outline(text);
    std::vector<WidgetClass> out;
    auto lineOf = [&](size_t at) { return (int)std::count(text.begin(), text.begin() + (long)std::min(at, text.size()), '\n') + 1; };
    for (const Class& c : o.classes) {
        if (!isWidgetClass(o, c)) continue;
        WidgetClass w;
        w.name = c.name;
        w.line = lineOf(c.at);
        w.bodyEnd = c.bodyEnd;
        for (const Func& f : c.methods) w.methods.push_back({f.name, lineOf(f.at)});
        out.push_back(w);
    }
    return out;
}

std::string missingMembers(const std::string& text, size_t offset, const std::string& indent, size_t* caret) {
    Outline o = outline(text);
    Place p = placeOf(o, offset);
    if (!p.cls || !isWidgetClass(o, *p.cls)) return "";
    std::string unit = unitOf(text), out;
    bool first = true;
    for (const WidgetMethod& m : missingOf(o, *p.cls)) {
        size_t at = 0;
        std::string s = skeleton(m, indent, unit, &at);
        if (!first) out += "\n\n" + indent;
        if (first && caret) *caret = out.size() + at;
        out += s;
        first = false;
    }
    return out;
}

std::string widgetTemplate(const std::string& cls, const std::string& type, bool withLoad) {
    std::string s =
        "// A native widget. The engine does the focus (a press, Tab), the focus\n"
        "// ring of CSS, disabled and inert, user-select, copy and the cursor:\n"
        "// the class only draws, measures, takes its own input and describes itself.\n"
        "class " + cls + " : NativeWidget {\n"
        "    int value = 0;\n"
        "\n"
        "    // once for each new node: read its properties\n"
        "    void create(Widget@ widget) {\n"
        "        value = int(widget.getProperty(ui.engine.types.intern(\"value\")).integer);\n"
        "    }\n"
        "\n"
        "    bool measure(Widget@ widget, float availableWidth, float availableHeight, float &out width, float &out height) {\n"
        "        width = 160;\n"
        "        height = 24;\n"
        "        return true;\n"
        "    }\n"
        "\n"
        "    void paint(Widget@ widget, Painter@ painter) {\n"
        "        WidgetState s = widget.getState();\n"
        "        painter.rect(Rect(0, 0, s.width, s.height), 4, 0xFF2C333B);\n"
        "        painter.rect(Rect(2, 2, (s.width - 4) * value / 10, s.height - 4), 3, 0xFF39C27A);\n"
        "    }\n"
        "\n"
        "    void propsChanged(Widget@ widget, const array<Atom>@ changed) {\n"
        "        value = int(widget.getProperty(ui.engine.types.intern(\"value\")).integer);\n"
        "    }\n"
        "\n"
        "    // screen readers: the node is there already; give its value\n"
        "    void access(Widget@ widget, AccessBuilder@ builder) {\n"
        "        WidgetState s = widget.getState();\n"
        "        builder.begin(1, \"meter\", \"" + cls + "\", Rect(0, 0, s.width, s.height));\n"
        "        builder.setValue(\"\" + value);\n"
        "        builder.end();\n"
        "    }\n"
        "}\n"
        "\n";
    std::string reg =
        "    TypeCreateInfo info;\n"
        "    info.name = \"" + type + "\";\n"
        "    info.base = \"box\";\n"
        "    PropertyDesc value;\n"
        "    value.name = \"value\";\n"
        "    value.valueType = RF_VALUE_TYPE_INT;\n"
        "    value.flags = RF_PROPERTY_PAINT_BIT;\n"
        "    value.defaultValue = Value(int64(3));\n"
        "    info.properties.insertLast(value);\n"
        "    ui.engine.types.registerWidget(info, \"" + cls + "\");\n";
    if (withLoad) return s + "// the markup uses <" + type + "/> once this ran\nvoid load() {\n" + reg + "}\n";
    return s + "// call it from load(): the markup uses <" + type + "/> once it ran\nvoid register" + cls + "() {\n" + reg + "}\n";
}

List complete(const Scope& scope, const std::string& text, size_t offset, char trigger) {
    List out;
    offset = std::min(offset, text.size());
    if (inCommentOrString(text, offset)) return out;
    size_t ws = offset;
    while (ws > 0 && identChar(text[ws - 1])) ws--;
    std::string word = text.substr(ws, offset - ws);
    out.start = ws;
    // a number is no name
    if (!word.empty() && std::isdigit((unsigned char)word[0])) return out;
    Ctx c{scope, text, outline(text), offset, {}};
    c.place = placeOf(c.o, offset);
    std::vector<Seg> chain;
    std::string sep;
    if (!chainBefore(text, ws, chain, sep)) return out;
    // a single ':' (a ternary, a label, a base class list) asks for nothing
    if (trigger == ':' && sep != "::") return out;
    std::set<std::string> seen;
    auto add = [&](Item i) {
        if (!fits(i.label, word) || !seen.insert(i.label + "\x01" + i.detail).second) return;
        out.items.push_back(std::move(i));
    };

    if (!chain.empty() && sep == ".") {
        std::string ty = chainType(c, chain);
        for (const Member& m : c.members(ty)) add({m.name, m.kind, m.decl, "", codeDoc(m.decl, m.doc), 0});
        return out;
    }
    if (!chain.empty() && sep == "::") {
        std::string scopeName;
        for (const Seg& s : chain) scopeName += (scopeName.empty() ? "" : "::") + s.name;
        // an enum of the text or of the engine: its values
        for (const EnumDecl& e : c.o.enums)
            if (e.name == scopeName)
                for (const std::string& v : e.values) add({v, Kind::EnumMember, e.name, "", "", 0});
        if (asITypeInfo* ti = c.typeInfo(scopeName)) {
            for (asUINT i = 0; i < ti->GetEnumValueCount(); i++) {
                asINT64 v = 0;
                const char* n = ti->GetEnumValueByIndex(i, &v);
                add({n, Kind::EnumMember, std::string(ti->GetName()) + " = " + std::to_string(v), "", c.doc(n), 0});
            }
        }
        // a namespace of the engine: its functions and types
        if (asIScriptEngine* e = scope.engine) {
            for (asUINT i = 0; i < e->GetGlobalFunctionCount(); i++) {
                asIScriptFunction* f = e->GetGlobalFunctionByIndex(i);
                if (f->GetNamespace() && scopeName == f->GetNamespace()) add({f->GetName(), Kind::Function, Ctx::declOf(f), "", codeDoc(Ctx::declOf(f), c.doc(f->GetName())), 0});
            }
        }
        return out;
    }

    // no chain: what is in view at the place
    bool memberLevel = c.place.cls && !c.place.fn;
    if (memberLevel) {
        // in a class body: the callbacks a widget class does not have yet
        if (isWidgetClass(c.o, *c.place.cls)) {
            std::string base = indentAt(text, offset), unit = unitOf(text);
            // (the word typed so far is on the line: the base is before it)
            std::vector<WidgetMethod> missing = missingOf(c.o, *c.place.cls);
            for (const WidgetMethod& m : missing) {
                size_t caret = 0;
                std::string s = skeleton(m, base, unit, &caret);
                add({m.name, Kind::Snippet, m.decl, s, codeDoc(m.decl, m.doc), s.size() - caret});
            }
            if (!missing.empty()) {
                size_t caret = 0;
                std::string all = missingMembers(text, offset, base, &caret);
                std::string names;
                for (const WidgetMethod& m : missing) names += (names.empty() ? "" : ", ") + m.name;
                Item i{"Implement missing members", Kind::Snippet, std::to_string(missing.size()) + " callbacks", all,
                       "Puts in a skeleton of each callback the class does not have yet: " + names + ".\n" + kContract, all.size() - caret};
                // (it matches any word: it is a command)
                if (seen.insert(i.label).second) out.items.insert(out.items.begin(), i);
            }
        }
    }
    bool topLevel = !c.place.cls && !c.place.fn;
    if (topLevel) {
        bool hasLoad = false;
        for (const Func& f : c.o.funcs) hasLoad = hasLoad || f.name == "load";
        std::string cls = "MyWidget";
        for (int n = 2; c.o.cls(cls); n++) cls = "MyWidget" + std::to_string(n);
        std::string type = cls == "MyWidget" ? "my-widget" : "my-widget-" + cls.substr(8);
        std::string t = widgetTemplate(cls, type, !hasLoad);
        Item i{"New native widget", Kind::Snippet, "a widget class and its registration", t,
               "A native widget class that builds and runs, and its registration as a node type.\n" + std::string(kContract), 0};
        if (seen.insert(i.label).second) out.items.push_back(i);
    }
    if (c.place.fn) {
        for (const Var& v : locals(text, c.place.fn, offset)) add({v.name, Kind::Variable, v.type, "", "", 0});
    }
    if (c.place.cls && c.place.fn) {
        for (const Member& m : c.members(c.place.cls->name)) add({m.name, m.kind, m.decl, "", codeDoc(m.decl, m.doc), 0});
        add({"this", Kind::Keyword, c.place.cls->name + "@", "", "", 0});
    }
    {
        for (const Var& v : c.o.globals) add({v.name, Kind::Variable, v.type, "", "", 0});
        for (const Func& f : c.o.funcs) add({f.name, Kind::Function, f.decl(), "", "", 0});
        for (const Class& k : c.o.classes) add({k.name, k.isInterface ? Kind::Interface : Kind::Type, (k.isInterface ? "interface " : "class ") + k.name, "", "", 0});
        for (const EnumDecl& e : c.o.enums) {
            add({e.name, Kind::Enum, "enum " + e.name, "", "", 0});
            for (const std::string& v : e.values) add({v, Kind::EnumMember, e.name, "", "", 0});
        }
    }
    if (asIScriptModule* m = scope.module) {
        for (asUINT i = 0; i < m->GetGlobalVarCount(); i++) {
            const char* n = nullptr;
            int typeId = 0;
            m->GetGlobalVar(i, &n, nullptr, &typeId);
            if (n) add({n, Kind::Variable, c.typeName(typeId), "", "", 0});
        }
        for (asUINT i = 0; i < m->GetFunctionCount(); i++) {
            asIScriptFunction* f = m->GetFunctionByIndex(i);
            add({f->GetName(), Kind::Function, Ctx::declOf(f), "", "", 0});
        }
    }
    if (asIScriptEngine* e = scope.engine) {
        for (asUINT i = 0; i < e->GetGlobalPropertyCount(); i++) {
            const char* n = nullptr;
            int typeId = 0;
            e->GetGlobalPropertyByIndex(i, &n, nullptr, &typeId);
            if (n) add({n, Kind::Variable, c.typeName(typeId), "", codeDoc(c.typeName(typeId) + " " + n, c.doc(n)), 0});
        }
        for (asUINT i = 0; i < e->GetGlobalFunctionCount(); i++) {
            asIScriptFunction* f = e->GetGlobalFunctionByIndex(i);
            if (f->GetNamespace() && *f->GetNamespace()) continue;
            add({f->GetName(), Kind::Function, Ctx::declOf(f), "", codeDoc(Ctx::declOf(f), c.doc(f->GetName())), 0});
        }
        for (asUINT i = 0; i < e->GetObjectTypeCount(); i++) {
            asITypeInfo* ti = e->GetObjectTypeByIndex(i);
            add({ti->GetName(), kindOfType(ti), ti->GetName(), "", c.doc(ti->GetName()), 0});
        }
        for (asUINT i = 0; i < e->GetFuncdefCount(); i++) {
            asITypeInfo* ti = e->GetFuncdefByIndex(i);
            add({ti->GetName(), Kind::Type, Ctx::declOf(ti->GetFuncdefSignature()), "", c.doc(ti->GetName()), 0});
        }
        for (asUINT i = 0; i < e->GetTypedefCount(); i++) {
            asITypeInfo* ti = e->GetTypedefByIndex(i);
            add({ti->GetName(), Kind::Type, "typedef", "", c.doc(ti->GetName()), 0});
        }
        // enum values come in view without their enum; the list holds them
        // once a word starts (there are many)
        bool values = !word.empty();
        for (asUINT i = 0; i < e->GetEnumCount(); i++) {
            asITypeInfo* ti = e->GetEnumByIndex(i);
            add({ti->GetName(), Kind::Enum, std::string("enum ") + ti->GetName(), "", c.doc(ti->GetName()), 0});
            for (asUINT k = 0; values && k < ti->GetEnumValueCount(); k++) {
                asINT64 v = 0;
                const char* n = ti->GetEnumValueByIndex(k, &v);
                add({n, Kind::EnumMember, std::string(ti->GetName()) + " = " + std::to_string(v), "", c.doc(n), 0});
            }
        }
    }
    for (const std::string& k : keywords()) add({k, Kind::Keyword, "", "", "", 0});
    return out;
}

bool hover(const Scope& scope, const std::string& text, size_t offset, Hover& out) {
    offset = std::min(offset, text.size());
    if (inCommentOrString(text, offset)) return false;
    size_t a = offset, b = offset;
    while (a > 0 && identChar(text[a - 1])) a--;
    while (b < text.size() && identChar(text[b])) b++;
    if (a == b || !identStart(text[a])) return false;
    std::string name = text.substr(a, b - a);
    Ctx c{scope, text, outline(text), offset, {}};
    c.place = placeOf(c.o, offset);
    size_t after = b;
    while (after < text.size() && std::isspace((unsigned char)text[after])) after++;
    bool call = after < text.size() && text[after] == '(';
    out.start = a;
    out.end = b;
    std::vector<Seg> chain;
    std::string sep;
    if (!chainBefore(text, a, chain, sep)) return false;
    auto give = [&](const std::string& decl, const std::string& doc) {
        out.text = codeDoc(decl, doc);
        return true;
    };
    if (!chain.empty() && sep == ".") {
        std::string ty = chainType(c, chain);
        for (const Member& m : c.members(ty))
            if (m.name == name && (m.callable == call || !call)) return give(m.decl, m.doc);
        return false;
    }
    if (!chain.empty() && sep == "::") {
        std::string d = c.doc(name);
        return d.empty() ? false : give(name, d);
    }
    // a method of a widget class, where it is declared: what the engine calls it for
    if (c.place.cls && !c.place.fn && isWidgetClass(c.o, *c.place.cls)) {
        for (const Func& f : c.place.cls->methods)
            if (f.name == name && f.at == a) {
                std::string d = c.widgetDoc(*c.place.cls, name);
                if (!d.empty()) return give(f.decl(), d + "\n" + kContract);
            }
    }
    // the class line of a widget class: the contract
    for (const Class& k : c.o.classes)
        if (k.at == a && isWidgetClass(c.o, k)) {
            std::vector<WidgetMethod> missing = missingOf(c.o, k);
            std::string names;
            for (const WidgetMethod& m : missing) names += (names.empty() ? "" : ", ") + m.name;
            return give("class " + k.name + " : NativeWidget", std::string(kContract) + (names.empty() ? "" : "\nIt can also have: " + names + "."));
        }
    if (c.place.fn)
        for (const Var& v : locals(text, c.place.fn, offset))
            if (v.name == name) return give(v.type + " " + v.name, "");
    if (c.place.cls)
        for (const Member& m : c.members(c.place.cls->name))
            if (m.name == name) return give(m.decl, m.doc);
    for (const Var& v : c.o.globals)
        if (v.name == name) return give(v.type + " " + v.name, "");
    for (const Func& f : c.o.funcs)
        if (f.name == name) return give(f.decl(), "");
    if (asIScriptEngine* e = scope.engine) {
        for (asUINT i = 0; i < e->GetGlobalPropertyCount(); i++) {
            const char* n = nullptr;
            int typeId = 0;
            e->GetGlobalPropertyByIndex(i, &n, nullptr, &typeId);
            if (n && name == n) return give(c.typeName(typeId) + " " + n, c.doc(n));
        }
        for (asUINT i = 0; i < e->GetGlobalFunctionCount(); i++) {
            asIScriptFunction* f = e->GetGlobalFunctionByIndex(i);
            if (name == f->GetName()) return give(Ctx::declOf(f), c.doc(name));
        }
        for (asUINT i = 0; i < e->GetEnumCount(); i++) {
            asITypeInfo* ti = e->GetEnumByIndex(i);
            for (asUINT k = 0; k < ti->GetEnumValueCount(); k++) {
                asINT64 v = 0;
                if (name == ti->GetEnumValueByIndex(k, &v)) return give(std::string(ti->GetName()) + " " + name + " = " + std::to_string(v), c.doc(name));
            }
        }
    }
    if (asITypeInfo* ti = c.typeInfo(name)) return give(std::string(kindOfType(ti) == Kind::Enum ? "enum " : "class ") + ti->GetName(), c.doc(ti->GetName()));
    if (const Class* k = c.o.cls(name)) return give("class " + k->name, "");
    return false;
}

bool signature(const Scope& scope, const std::string& text, size_t offset, Signature& out) {
    offset = std::min(offset, text.size());
    if (inCommentOrString(text, offset)) return false;
    // the innermost open parenthesis before the place, and the commas after it
    std::vector<Tok> toks = lex(text, offset);
    std::vector<std::pair<size_t, size_t>> open; // (token index, commas)
    for (size_t i = 0; i < toks.size(); i++) {
        if (toks[i].type != Tok::Punct) continue;
        if (toks[i].s == "(" || toks[i].s == "[" || toks[i].s == "{") open.push_back({i, 0});
        if ((toks[i].s == ")" || toks[i].s == "]" || toks[i].s == "}") && !open.empty()) open.pop_back();
        if (toks[i].s == "," && !open.empty()) open.back().second++;
        if (toks[i].s == ";") open.clear();
    }
    while (!open.empty() && toks[open.back().first].s != "(") open.pop_back();
    if (open.empty()) return false;
    size_t paren = toks[open.back().first].at, active = open.back().second;
    size_t ws = paren;
    while (ws > 0 && std::isspace((unsigned char)text[ws - 1])) ws--;
    size_t we = ws;
    while (ws > 0 && identChar(text[ws - 1])) ws--;
    if (ws == we) return false;
    std::string name = text.substr(ws, we - ws);
    Ctx c{scope, text, outline(text), offset, {}};
    c.place = placeOf(c.o, offset);
    std::vector<Seg> chain;
    std::string sep;
    if (!chainBefore(text, ws, chain, sep)) return false;
    // the candidates: their declarations and docs
    std::vector<std::pair<std::string, std::string>> found;
    if (!chain.empty() && sep == ".") {
        for (const Member& m : c.members(chainType(c, chain)))
            if (m.callable && m.name == name) found.push_back({m.decl, m.doc});
    } else if (chain.empty()) {
        if (c.place.cls)
            for (const Member& m : c.members(c.place.cls->name))
                if (m.callable && m.name == name) found.push_back({m.decl, m.doc});
        for (const Func& f : c.o.funcs)
            if (f.name == name) found.push_back({f.decl(), ""});
        if (asIScriptEngine* e = scope.engine) {
            for (asUINT i = 0; i < e->GetGlobalFunctionCount(); i++) {
                asIScriptFunction* f = e->GetGlobalFunctionByIndex(i);
                if (name == f->GetName()) found.push_back({Ctx::declOf(f), c.doc(name)});
            }
            // a constructor of a value type: Rect(...)
            if (asITypeInfo* ti = e->GetTypeInfoByName(name.c_str())) {
                for (asUINT i = 0; i < ti->GetBehaviourCount(); i++) {
                    asEBehaviours beh;
                    asIScriptFunction* f = ti->GetBehaviourByIndex(i, &beh);
                    if (beh == asBEHAVE_CONSTRUCT && f->GetParamCount() > 0) {
                        std::string d = Ctx::declOf(f);
                        size_t sp = d.find(' ');
                        found.push_back({name + d.substr(d.find('(') == std::string::npos ? sp : d.find('(')), c.doc(name)});
                    }
                }
                for (asUINT i = 0; i < ti->GetFactoryCount(); i++) {
                    asIScriptFunction* f = ti->GetFactoryByIndex(i);
                    if (f->GetParamCount() == 0) continue;
                    std::string d = Ctx::declOf(f);
                    found.push_back({name + d.substr(d.find('(')), c.doc(name)});
                }
            }
        }
    }
    if (found.empty()) return false;
    // the first one with enough parameters
    size_t pick = 0;
    for (size_t i = 0; i < found.size(); i++) {
        size_t commas = 0;
        int depth = 0;
        const std::string& d = found[i].first;
        size_t lp = d.find('(');
        for (size_t k = lp + 1; k < d.size(); k++) {
            if (d[k] == '(' || d[k] == '<') depth++;
            if (d[k] == ')' || d[k] == '>') depth--;
            if (d[k] == ',' && depth == 0) commas++;
        }
        if (commas >= active) {
            pick = i;
            break;
        }
    }
    out.label = found[pick].first;
    out.doc = found[pick].second;
    out.active = active;
    out.params.clear();
    size_t lp = out.label.find('('), start = lp + 1;
    int depth = 0;
    for (size_t k = lp + 1; k < out.label.size(); k++) {
        char ch = out.label[k];
        if (ch == '(' || ch == '<') depth++;
        if ((ch == ')' || ch == '>') && depth > 0) {
            depth--;
            continue;
        }
        if ((ch == ',' && depth == 0) || (ch == ')' && depth == 0)) {
            size_t a = start, b = k;
            while (a < b && out.label[a] == ' ') a++;
            if (b > a) out.params.push_back({a, b});
            start = k + 1;
            if (ch == ')') break;
        }
    }
    return true;
}

} // namespace ascomplete
