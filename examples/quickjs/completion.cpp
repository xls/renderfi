// Editor help for TypeScript and JavaScript (see completion.h).

#include "completion.h"

#include "renderfi_qjs.h"
#include "tsparse.h"

#include <algorithm>
#include <cctype>
#include <cstring>
#include <map>
#include <memory>
#include <set>

namespace qjscomplete {
namespace {

// The globals of the host (examples/quickjs/host.d.ts is written from this text).
const char* const kHostDts = R"TS(// host.d.ts: the globals of the QuickJS host of renderfi (examples/quickjs).
// Written by `rf_qjs_host --write-dts DIR`; do not edit. The API itself is in
// bindings/quickjs/renderfi.d.ts. Use both in a tsconfig.json with a `lib`
// without DOM (["ES2023"]).

/** Print a line on the host's output. */
declare function print(...values: unknown[]): void;

/** The output of the host (each method prints a line). */
interface Console {
    log(...values: unknown[]): void;
    info(...values: unknown[]): void;
    warn(...values: unknown[]): void;
    error(...values: unknown[]): void;
    debug(...values: unknown[]): void;
}
declare const console: Console;

/** Call callback after ms milliseconds (in a frame of the host, on the owner thread). */
declare function setTimeout(callback: (...args: any[]) => void, ms?: number, ...args: any[]): number;
/** Stop a timer of setTimeout. */
declare function clearTimeout(id: number | undefined): void;
/** Call callback every ms milliseconds. */
declare function setInterval(callback: (...args: any[]) => void, ms?: number, ...args: any[]): number;
/** Stop a timer of setInterval. */
declare function clearInterval(id: number | undefined): void;
/** Run callback as a job (a microtask): after the code that runs now, before the next frame. */
declare function queueMicrotask(callback: () => void): void;

/** The signal of an AbortController: give it to fetch to stop the request. It is a cancel group of renderfi (ui.net.createCancelGroup). */
interface AbortSignal {
    readonly aborted: boolean;
    readonly reason: unknown;
    onabort: ((event: { type: string }) => void) | null;
    addEventListener(type: "abort", listener: (event: { type: string }) => void): void;
    removeEventListener(type: "abort", listener: (event: { type: string }) => void): void;
    throwIfAborted(): void;
}
declare var AbortSignal: {
    /** A signal that ends by itself after ms milliseconds (a TimeoutError). */
    timeout(ms: number): AbortSignal;
    /** A signal that has ended already. */
    abort(reason?: unknown): AbortSignal;
};
/** Stops the work that has its signal: abort() cancels the requests (an AbortError). */
declare class AbortController {
    readonly signal: AbortSignal;
    abort(reason?: unknown): void;
}

/** The headers of a response. */
interface Headers {
    get(name: string): string | null;
    has(name: string): boolean;
}
/** The answer of fetch. The body is read already. */
interface Response {
    readonly status: number;
    readonly ok: boolean;
    readonly url: string;
    readonly headers: Headers;
    readonly bodyUsed: boolean;
    text(): Promise<string>;
    json(): Promise<any>;
    arrayBuffer(): Promise<ArrayBuffer>;
}
/** What fetch sends. */
interface RequestInit {
    method?: string;
    headers?: Record<string, string> | [string, string][];
    body?: string | ArrayBuffer | Uint8Array;
    signal?: AbortSignal;
}
/** An HTTP request (ui.net.fetch): the Promise resolves with the response, or rejects (an AbortError when its signal ended). */
declare function fetch(url: string, init?: RequestInit): Promise<Response>;

/** UTF-8 text to bytes. */
declare class TextEncoder {
    encode(text?: string): Uint8Array;
}
/** UTF-8 bytes to text. */
declare class TextDecoder {
    decode(bytes?: ArrayBuffer | Uint8Array): string;
}
/** An error with a name (AbortError, TimeoutError). */
declare class DOMException extends Error {
    constructor(message?: string, name?: string);
}

/** What a MediaQueryList tells its listeners. */
interface MediaQueryListEvent {
    readonly type: "change";
    readonly matches: boolean;
    readonly media: string;
}
/** A media query and whether it holds now, from matchMedia. It is a media signal of renderfi (ui.styles.setMediaSignal): the listeners are told once per change, after a resize or a new setting. */
interface MediaQueryList {
    readonly media: string;
    readonly matches: boolean;
    onchange: ((event: MediaQueryListEvent) => void) | null;
    addEventListener(type: "change", listener: (event: MediaQueryListEvent) => void): void;
    removeEventListener(type: "change", listener: (event: MediaQueryListEvent) => void): void;
    /** The old name of addEventListener("change", ...). */
    addListener(listener: (event: MediaQueryListEvent) => void): void;
    /** The old name of removeEventListener("change", ...). */
    removeListener(listener: (event: MediaQueryListEvent) => void): void;
}
/** Test a media query, as after @media: "(width < 600px)". A query that does not parse throws a SyntaxError that says where. */
declare function matchMedia(query: string): MediaQueryList;
/** The global object, as in a browser: window.matchMedia. */
declare const window: { matchMedia(query: string): MediaQueryList };
)TS";

const char* const kKeywords[] = {"const", "let", "function", "class", "if", "else", "for", "while", "return", "import", "export", "async", "await", "new", "typeof",
                                 "interface", "type", "enum", "extends", "implements", "true", "false", "null", "undefined", "this", "switch", "case", "break", "continue", "try", "catch", "finally", "throw"};

struct Member {
    std::string name;
    ts::Kind kind = ts::Kind::Property;
    std::string type, ret, doc;
    std::vector<ts::Param> params;
};

struct Iface {
    std::string name, doc;
    std::vector<std::string> bases;
    std::vector<Member> members;
};

Member memberOf(const ts::Symbol& s) {
    Member m;
    m.name = s.name;
    m.kind = s.kind;
    m.type = s.type;
    m.ret = s.ret;
    m.doc = s.doc;
    m.params = s.params;
    return m;
}

// The names after `extends` and `implements`: `extends A<T>, B` -> A, B.
std::vector<std::string> basesOf(const std::string& heritage) {
    std::vector<std::string> out;
    size_t i = 0;
    int depth = 0;
    std::string cur;
    auto flush = [&]() {
        size_t a = cur.find_first_not_of(" \t\n");
        if (a != std::string::npos) {
            std::string n = cur.substr(a);
            n = n.substr(0, n.find_first_of(" <\t\n"));
            if (n != "extends" && n != "implements" && !n.empty()) out.push_back(n.substr(n.rfind('.') == std::string::npos ? 0 : n.rfind('.') + 1));
        }
        cur.clear();
    };
    for (; i < heritage.size(); i++) {
        char c = heritage[i];
        if (c == '<') depth++;
        if (c == '>') depth--;
        if (depth == 0 && c == ',') {
            flush();
            continue;
        }
        if (depth == 0 && (heritage.compare(i, 8, "extends ") == 0 || heritage.compare(i, 11, "implements ") == 0)) {
            flush();
            i += heritage[i] == 'e' ? 7 : 10;
            continue;
        }
        if (depth == 0) cur.push_back(c);
    }
    flush();
    return out;
}

// What declarations say: interfaces (and classes), type aliases, the
// globals and the members of namespaces.
struct Model {
    std::map<std::string, Iface> ifaces;
    std::map<std::string, std::string> aliases;
    std::map<std::string, ts::Symbol> globals;
    std::map<std::string, std::map<std::string, ts::Symbol>> namespaces;

    void add(const std::vector<ts::Symbol>& syms, bool declarations) {
        for (const ts::Symbol& s : syms) {
            switch (s.kind) {
            case ts::Kind::Interface:
            case ts::Kind::Class: {
                Iface& i = ifaces[s.name];
                i.name = s.name;
                if (i.doc.empty()) i.doc = s.doc;
                for (auto& b : basesOf(s.heritage)) i.bases.push_back(b);
                break;
            }
            case ts::Kind::TypeAlias: aliases[s.name] = s.type; break;
            default: break;
            }
        }
        for (const ts::Symbol& s : syms) {
            bool member = s.kind == ts::Kind::Property || s.kind == ts::Kind::Method || s.kind == ts::Kind::Field || s.kind == ts::Kind::Getter;
            if (member && !s.container.empty()) {
                Iface& i = ifaces[s.container];
                i.name = s.container;
                i.members.push_back(memberOf(s));
            } else if ((s.kind == ts::Kind::Const || s.kind == ts::Kind::Variable || s.kind == ts::Kind::Function) && !s.container.empty()) {
                namespaces[s.container][s.name] = s;
            } else if (declarations && s.container.empty() && (s.kind == ts::Kind::Const || s.kind == ts::Kind::Variable || s.kind == ts::Kind::Function || s.kind == ts::Kind::Class) && s.topLevel) {
                if (!globals.count(s.name)) globals[s.name] = s;
            }
        }
        // a namespace is a global too (rf)
        for (auto& n : namespaces) {
            if (n.first.empty() || globals.count(n.first)) continue;
            ts::Symbol s;
            s.name = n.first;
            s.kind = ts::Kind::Const;
            s.type = "namespace:" + n.first;
            globals[n.first] = s;
        }
    }
};

const Model& declared() {
    static std::unique_ptr<Model> m;
    if (!m) {
        m = std::make_unique<Model>();
        m->add(ts::strip(rfqjs::declarations(), true).symbols, true);
        m->add(ts::strip(kHostDts, true).symbols, true);
    }
    return *m;
}

bool identChar(char c) { return std::isalnum((unsigned char)c) || c == '_' || c == '$' || (unsigned char)c >= 0x80; }

std::string trim(const std::string& s) {
    size_t a = s.find_first_not_of(" \t\r\n");
    if (a == std::string::npos) return "";
    size_t b = s.find_last_not_of(" \t\r\n");
    return s.substr(a, b - a + 1);
}

// Is the place inside a comment or a string (not in a template's ${})?
bool inCommentOrString(const std::string& t, size_t offset) {
    enum { Code, Line, Block, Single, Double, Tpl } st = Code;
    std::vector<int> braces; // 1: a template substitution
    for (size_t i = 0; i < offset && i < t.size(); i++) {
        char c = t[i];
        char n = i + 1 < t.size() ? t[i + 1] : 0;
        switch (st) {
        case Code:
            if (c == '/' && n == '/') st = Line, i++;
            else if (c == '/' && n == '*') st = Block, i++;
            else if (c == '\'') st = Single;
            else if (c == '"') st = Double;
            else if (c == '`') st = Tpl;
            else if (c == '{') braces.push_back(0);
            else if (c == '}') {
                if (!braces.empty() && braces.back() == 1) st = Tpl;
                if (!braces.empty()) braces.pop_back();
            }
            break;
        case Line:
            if (c == '\n') st = Code;
            break;
        case Block:
            if (c == '*' && n == '/') st = Code, i++;
            break;
        case Single:
        case Double:
            if (c == '\\') i++;
            else if ((st == Single && c == '\'') || (st == Double && c == '"') || c == '\n') st = Code;
            break;
        case Tpl:
            if (c == '\\') i++;
            else if (c == '`') st = Code;
            else if (c == '$' && n == '{') {
                braces.push_back(1);
                st = Code;
                i++;
            }
            break;
        }
    }
    return st != Code;
}

// One step of a chain: a name, a call or an index.
struct Seg {
    enum K { Name, Call, Index } k;
    std::string name;
};

// The chain of the expression that ends just before `end`: `a.b(x).c`.
std::vector<Seg> chainBefore(const std::string& t, size_t end) {
    std::vector<Seg> out;
    size_t i = end;
    auto skipBack = [&](char open, char close) {
        int d = 0;
        while (i > 0) {
            char c = t[--i];
            if (c == close) d++;
            else if (c == open && --d == 0) return true;
        }
        return false;
    };
    while (i > 0) {
        while (i > 0 && (t[i - 1] == ' ' || t[i - 1] == '\t')) i--;
        if (i > 0 && t[i - 1] == '!') i--;
        if (i > 0 && t[i - 1] == ')') {
            if (!skipBack('(', ')')) break;
            out.push_back({Seg::Call, ""});
            continue;
        }
        if (i > 0 && t[i - 1] == ']') {
            if (!skipBack('[', ']')) break;
            out.push_back({Seg::Index, ""});
            continue;
        }
        size_t e = i;
        while (i > 0 && identChar(t[i - 1])) i--;
        if (i == e) break;
        out.push_back({Seg::Name, t.substr(i, e - i)});
        // a generic call `f<T>(...)` is not followed; `?.` and `.` go on
        size_t j = i;
        while (j > 0 && (t[j - 1] == ' ' || t[j - 1] == '\t' || t[j - 1] == '\n')) j--;
        if (j > 1 && t[j - 1] == '.' && t[j - 2] == '?') {
            i = j - 2;
            continue;
        }
        if (j > 0 && t[j - 1] == '.' && !(j > 1 && t[j - 2] == '.')) {
            i = j - 1;
            continue;
        }
        // `new X(...)`
        break;
    }
    std::reverse(out.begin(), out.end());
    return out;
}

// A type as a name to look members up: `rf.Node | undefined` -> Node.
std::string bare(std::string t, bool* array = nullptr) {
    t = trim(t);
    if (array) *array = false;
    // the first part of a union that is not undefined or null
    int depth = 0;
    std::vector<std::string> parts;
    std::string cur;
    for (char c : t) {
        if (c == '<' || c == '(' || c == '{' || c == '[') depth++;
        if (c == '>' || c == ')' || c == '}' || c == ']') depth--;
        if (c == '|' && depth == 0) {
            parts.push_back(trim(cur));
            cur.clear();
            continue;
        }
        cur.push_back(c);
    }
    parts.push_back(trim(cur));
    for (auto& p : parts)
        if (!p.empty() && p != "undefined" && p != "null") {
            t = p;
            break;
        }
    if (t.rfind("readonly ", 0) == 0) t = trim(t.substr(9));
    while (t.size() > 2 && t.front() == '(' && t.back() == ')') t = trim(t.substr(1, t.size() - 2));
    if (t.size() > 2 && t.compare(t.size() - 2, 2, "[]") == 0) {
        if (array) *array = true;
        t = t.substr(0, t.size() - 2);
    }
    size_t lt = t.find('<');
    if (lt != std::string::npos && t.back() == '>') {
        std::string head = t.substr(0, lt), arg = t.substr(lt + 1, t.size() - lt - 2);
        if (head == "Init" || head == "rf.Init" || head == "Partial" || head == "Readonly") return bare(arg, array);
        if (head == "Array" || head == "ReadonlyArray") {
            if (array) *array = true;
            return bare(arg);
        }
        t = head;
    }
    size_t dot = t.rfind('.');
    if (dot != std::string::npos && t.compare(0, 10, "namespace:") != 0) t = t.substr(dot + 1);
    return t;
}

// What a chain is so far.
struct Res {
    enum K { None, Value, Callable, Namespace } k = None;
    std::string type; // Value: its type; Callable: its return type; Namespace: its name
    Member decl;      // the declaration of a member or a function (for signatures and hover)
    bool hasDecl = false;
};

class View {
public:
    const Model& base;
    Model local;
    const std::string& text;
    std::vector<ts::Symbol> syms;
    size_t offset;
    int guard = 0;

    View(const std::string& t, size_t at, bool typescript) : base(declared()), text(t), offset(at) {
        syms = ts::strip(t, typescript).symbols;
        local.add(syms, false);
    }

    const Iface* iface(const std::string& n) const {
        auto it = local.ifaces.find(n);
        if (it != local.ifaces.end()) return &it->second;
        auto jt = base.ifaces.find(n);
        return jt == base.ifaces.end() ? nullptr : &jt->second;
    }

    // Every member of a type, with the members of its bases.
    void members(const std::string& type, std::vector<Member>& out, int depth = 0) const {
        if (depth > 8) return;
        std::string n = bare(type);
        auto al = local.aliases.find(n);
        if (al != local.aliases.end() && al->second != type) return members(al->second, out, depth + 1);
        auto bl = base.aliases.find(n);
        if (bl != base.aliases.end() && bl->second != type) {
            // an object type literal alias: its members are not kept; a union of names is followed
            return members(bl->second, out, depth + 1);
        }
        const Iface* i = iface(n);
        if (!i) return;
        for (const Member& m : i->members)
            if (std::none_of(out.begin(), out.end(), [&](const Member& x) { return x.name == m.name; })) out.push_back(m);
        for (const std::string& b : i->bases) members(b, out, depth + 1);
    }

    const ts::Symbol* symbolAt(const std::string& name) const {
        const ts::Symbol* best = nullptr;
        for (const ts::Symbol& s : syms) {
            if (s.name != name || !s.container.empty()) continue;
            if (s.kind == ts::Kind::Property || s.kind == ts::Kind::EnumMember) continue;
            bool visible = s.scopeStart <= offset && offset <= s.scopeEnd;
            if (!visible) continue;
            if (!best || s.scopeStart >= best->scopeStart) best = &s;
        }
        return best;
    }

    // The class whose body has the place.
    const ts::Symbol* enclosingClass() const {
        const ts::Symbol* best = nullptr;
        for (const ts::Symbol& s : syms)
            if (s.kind == ts::Kind::Class && s.bodyStart < offset && offset <= s.bodyEnd && (!best || s.bodyStart > best->bodyStart)) best = &s;
        return best;
    }

    Res ofSymbol(const ts::Symbol& s) {
        Res r;
        if (s.kind == ts::Kind::Function) {
            r.k = Res::Callable;
            r.type = s.ret;
            r.decl = memberOf(s);
            r.hasDecl = true;
            return r;
        }
        if (s.kind == ts::Kind::Class) {
            r.k = Res::Callable; // new X() gives an X
            r.type = s.name;
            r.decl = memberOf(s);
            r.hasDecl = true;
            return r;
        }
        if (s.type.compare(0, 10, "namespace:") == 0) {
            r.k = Res::Namespace;
            r.type = s.type.substr(10);
            return r;
        }
        r.k = Res::Value;
        r.type = !s.type.empty() ? s.type : infer(s.init);
        r.decl = memberOf(s);
        r.decl.type = r.type;
        r.hasDecl = true;
        return r;
    }

    // The type of an initializer: `new X()`, a call chain, a literal.
    std::string infer(std::string init) {
        init = trim(init);
        if (init.empty() || guard > 6) return "";
        if (init.rfind("await ", 0) == 0) {
            std::string t = infer(init.substr(6));
            if (t.rfind("Promise<", 0) == 0) t = t.substr(8, t.size() - 9);
            return t;
        }
        if (init.rfind("new ", 0) == 0) {
            std::string n = init.substr(4);
            size_t e = n.find_first_of("(< ");
            return n.substr(0, e);
        }
        if (init[0] == '"' || init[0] == '\'' || init[0] == '`') return "string";
        if (std::isdigit((unsigned char)init[0])) return "number";
        if (init == "true" || init == "false") return "boolean";
        guard++;
        std::vector<Seg> chain = chainBefore(init, init.size());
        Res r = resolve(chain);
        guard--;
        return r.k == Res::Value ? r.type : "";
    }

    Res first(const std::string& name) {
        if (name == "this") {
            Res r;
            if (const ts::Symbol* c = enclosingClass()) {
                r.k = Res::Value;
                r.type = c->name;
            }
            return r;
        }
        if (const ts::Symbol* s = symbolAt(name)) return ofSymbol(*s);
        auto it = base.globals.find(name);
        if (it != base.globals.end()) return ofSymbol(it->second);
        return Res{};
    }

    Res memberOfRes(const Res& r, const std::string& name) {
        Res out;
        if (r.k == Res::Namespace) {
            for (const Model* m : {(const Model*)&local, &base}) {
                auto ns = m->namespaces.find(r.type);
                if (ns == m->namespaces.end()) continue;
                auto it = ns->second.find(name);
                if (it != ns->second.end()) return ofSymbol(it->second);
            }
            return out;
        }
        if (r.k != Res::Value) return out;
        std::vector<Member> ms;
        members(r.type, ms);
        for (const Member& m : ms) {
            if (m.name != name) continue;
            out.decl = m;
            out.hasDecl = true;
            if (m.kind == ts::Kind::Method) {
                out.k = Res::Callable;
                out.type = m.ret;
            } else {
                out.k = Res::Value;
                out.type = m.type;
            }
            return out;
        }
        return out;
    }

    Res resolve(const std::vector<Seg>& chain) {
        Res r;
        for (size_t i = 0; i < chain.size(); i++) {
            const Seg& s = chain[i];
            if (s.k == Seg::Name) {
                r = i == 0 ? first(s.name) : memberOfRes(r, s.name);
            } else if (s.k == Seg::Call) {
                if (r.k == Res::Callable) {
                    r.k = Res::Value;
                } else if (r.k == Res::Value) {
                    // a value of a function type: (a: T) => R
                    size_t arrow = r.type.rfind("=>");
                    r.type = arrow == std::string::npos ? "" : trim(r.type.substr(arrow + 2));
                } else {
                    return Res{};
                }
            } else {
                bool array = false;
                std::string e = bare(r.type, &array);
                r.k = Res::Value;
                r.type = array ? e : "";
            }
            if (r.k == Res::None) return r;
        }
        return r;
    }
};

std::string paramsText(const std::vector<ts::Param>& ps, std::vector<std::pair<size_t, size_t>>* ranges, size_t at) {
    std::string o;
    for (size_t i = 0; i < ps.size(); i++) {
        if (i) o += ", ";
        size_t s = o.size();
        o += (ps[i].rest ? "..." : "") + ps[i].name + (ps[i].optional && ps[i].name.find('?') == std::string::npos ? "?" : "") + (ps[i].type.empty() ? "" : ": " + ps[i].type);
        if (ranges) ranges->push_back({at + s, at + o.size()});
    }
    return o;
}

std::string declText(const Member& m) {
    if (m.kind == ts::Kind::Method || m.kind == ts::Kind::Function) return m.name + "(" + paramsText(m.params, nullptr, 0) + ")" + (m.ret.empty() ? "" : ": " + m.ret);
    if (m.kind == ts::Kind::Class) return "class " + m.name;
    return m.name + (m.type.empty() ? "" : ": " + m.type);
}

Kind kindOf(ts::Kind k) {
    switch (k) {
    case ts::Kind::Function: return Function;
    case ts::Kind::Class: return Type;
    case ts::Kind::Method: return Method;
    case ts::Kind::Field: return Field;
    case ts::Kind::Getter:
    case ts::Kind::Property: return Property;
    case ts::Kind::Const: return Constant;
    case ts::Kind::Interface: return Interface;
    case ts::Kind::TypeAlias: return Type;
    case ts::Kind::Enum: return Enum;
    case ts::Kind::EnumMember: return EnumMember;
    default: return Variable;
    }
}

bool startsWith(const std::string& s, const std::string& prefix) {
    if (prefix.size() > s.size()) return false;
    for (size_t i = 0; i < prefix.size(); i++)
        if (std::tolower((unsigned char)s[i]) != std::tolower((unsigned char)prefix[i])) return false;
    return true;
}

// ---- native widgets ----

struct WidgetClass {
    const ts::Symbol* cls = nullptr;
    std::vector<std::string> methods;
};

// The widget class whose body has the place (not inside one of its methods).
bool widgetClassAt(View& v, WidgetClass& out) {
    const ts::Symbol* c = v.enclosingClass();
    if (!c) return false;
    bool widget = c->heritage.find("NativeWidget") != std::string::npos;
    // or a class the text gives to registerWidget
    size_t at = 0;
    while (!widget && (at = v.text.find("registerWidget(", at)) != std::string::npos) {
        size_t close = v.text.find(')', at);
        std::string call = v.text.substr(at, close == std::string::npos ? std::string::npos : close - at);
        size_t k = call.rfind(c->name);
        widget = k != std::string::npos && (k + c->name.size() == call.size() || !identChar(call[k + c->name.size()])) && k > 0 && !identChar(call[k - 1]);
        at += 15;
    }
    if (!widget) return false;
    for (const ts::Symbol& s : v.syms) {
        if (s.container != c->name) continue;
        // inside a method body: not a place for members
        if ((s.kind == ts::Kind::Method || s.kind == ts::Kind::Getter) && s.bodyStart < v.offset && v.offset <= s.bodyEnd) return false;
        out.methods.push_back(s.name);
    }
    out.cls = c;
    return true;
}

std::string skeleton(const Member& m, const std::string& indent, bool typescript, size_t* caret) {
    std::string ps;
    for (size_t i = 0; i < m.params.size(); i++) ps += (i ? ", " : "") + m.params[i].name + (typescript && !m.params[i].type.empty() ? ": rf." + m.params[i].type : "");
    std::string ret = trim(m.ret);
    std::string head = m.name + "(" + ps + ")" + (typescript && !ret.empty() && ret.find('{') == std::string::npos ? ": " + (ret == "void" || ret == "boolean" || ret == "number" ? ret : "rf." + ret) : "") + " {\n" + indent + "    ";
    if (caret) *caret = head.size();
    std::string body;
    if (ret.find("width") != std::string::npos) body = "return { width: 100, height: 24 };";
    else if (ret == "boolean") body = "return false;";
    return head + body + "\n" + indent + "}";
}

// "rf.Widget" for an API type in a skeleton, and plain built-in types.
std::string fixTypes(std::string s) {
    for (const char* t : {"rf.number", "rf.string", "rf.boolean", "rf.void"}) {
        size_t at;
        while ((at = s.find(t)) != std::string::npos) s.erase(at, 3);
    }
    return s;
}

} // namespace

const char* hostDeclarations() { return kHostDts; }

std::string widgetTemplate(const std::string& className, const std::string& typeName) {
    return "class " + className + " implements rf.NativeWidget {\n"
           "    value = 0;\n\n"
           "    create(widget: rf.Widget): void {\n"
           "        this.value = Number(widget.getProperty(\"value\") ?? 0);\n"
           "    }\n\n"
           "    measure(widget: rf.Widget, availableWidth: number, availableHeight: number) {\n"
           "        return { width: 160, height: 24 };\n"
           "    }\n\n"
           "    paint(widget: rf.Widget, painter: rf.Painter): void {\n"
           "        const s = widget.getState();\n"
           "        painter.rect({ x: 0, y: 0, width: s.width, height: s.height }, 6, 0xff1b1f24);\n"
           "        painter.rect({ x: 2, y: 2, width: (s.width - 4) * Math.min(1, this.value / 10), height: s.height - 4 }, 4, 0xff39c27a);\n"
           "    }\n\n"
           "    // a name for screen readers (the checklist of native widgets asks for one)\n"
           "    access(widget: rf.Widget, builder: rf.AccessBuilder): void {\n"
           "        const s = widget.getState();\n"
           "        builder.begin(1, \"meter\", \"" + className + "\", { x: 0, y: 0, width: s.width, height: s.height });\n"
           "        builder.setValue(String(this.value));\n"
           "        builder.end();\n"
           "    }\n"
           "}\n\n"
           "ui.engine.types.registerWidget(\n"
           "    { name: \"" + typeName + "\", base: \"box\", properties: [{ name: \"value\", valueType: \"int\", flags: [\"paint\"], defaultValue: 0 }] },\n"
           "    " + className + ",\n"
           ");\n";
}

List complete(const std::string& text, size_t offset, char trigger, bool typescript) {
    (void)trigger;
    List l;
    if (offset > text.size()) offset = text.size();
    if (inCommentOrString(text, offset)) return l;
    size_t start = offset;
    while (start > 0 && identChar(text[start - 1])) start--;
    l.start = start;
    std::string prefix = text.substr(start, offset - start);
    View v(text, offset, typescript);
    std::set<std::string> seen;
    auto add = [&](Item i) {
        if (!startsWith(i.label, prefix) || !seen.insert(i.label).second) return;
        l.items.push_back(std::move(i));
    };
    // after a dot: the members of what is before it
    size_t j = start;
    while (j > 0 && (text[j - 1] == ' ' || text[j - 1] == '\t')) j--;
    if (j > 0 && text[j - 1] == '.') {
        size_t dot = j - 1;
        if (dot > 0 && text[dot - 1] == '?') dot--;
        Res r = v.resolve(chainBefore(text, dot));
        if (r.k == Res::Namespace) {
            for (const Model* m : {(const Model*)&v.local, &v.base}) {
                auto ns = m->namespaces.find(r.type);
                if (ns == m->namespaces.end()) continue;
                for (auto& it : ns->second) {
                    Member mm = memberOf(it.second);
                    add({it.first, kindOf(it.second.kind), declText(mm), "", it.second.doc, 0});
                }
            }
            return l;
        }
        if (r.k != Res::Value) return l;
        std::vector<Member> ms;
        v.members(r.type, ms);
        for (const Member& m : ms) add({m.name, kindOf(m.kind), declText(m), "", m.doc, 0});
        return l;
    }
    // in a widget class: the callbacks it does not have yet
    WidgetClass wc;
    if (widgetClassAt(v, wc)) {
        std::vector<Member> all;
        v.members("NativeWidget", all);
        size_t ls = text.rfind('\n', start ? start - 1 : 0);
        ls = ls == std::string::npos ? 0 : ls + 1;
        std::string indent;
        for (size_t k = ls; k < start && (text[k] == ' ' || text[k] == '\t'); k++) indent.push_back(text[k]);
        std::vector<const Member*> missing;
        for (const Member& m : all)
            if (m.kind == ts::Kind::Method && std::find(wc.methods.begin(), wc.methods.end(), m.name) == wc.methods.end()) missing.push_back(&m);
        if (!missing.empty()) {
            std::string allText;
            size_t firstCaret = 0;
            for (size_t k = 0; k < missing.size(); k++) {
                size_t caret = 0;
                std::string sk = fixTypes(skeleton(*missing[k], indent, typescript, &caret));
                if (k == 0) firstCaret = caret;
                allText += (k ? "\n\n" + indent : "") + sk;
            }
            Item i{"Implement missing members", Snippet, std::to_string(missing.size()) + " callbacks of NativeWidget", allText, "Put in a skeleton of every callback this widget class does not have yet.", allText.size() - firstCaret};
            l.items.push_back(i); // shown for any word: it is a command
            for (const Member* m : missing) {
                size_t caret = 0;
                std::string sk = fixTypes(skeleton(*m, indent, typescript, &caret));
                add({m->name, Snippet, declText(*m), sk, m->doc, sk.size() - caret});
            }
        }
        return l;
    }
    // the names in scope: the text's own, then the declared globals
    for (const ts::Symbol& s : v.syms) {
        if (!s.container.empty() || s.kind == ts::Kind::Property || s.kind == ts::Kind::EnumMember) continue;
        if (!(s.scopeStart <= offset && offset <= s.scopeEnd)) continue;
        if (s.at >= start && s.at < offset + 1) continue; // the word being typed
        add({s.name, kindOf(s.kind), declText(memberOf(s)), "", s.doc, 0});
    }
    for (auto& it : v.base.globals) add({it.first, kindOf(it.second.kind), it.second.type.rfind("namespace:", 0) == 0 ? "namespace " + it.first : declText(memberOf(it.second)), "", it.second.doc, 0});
    for (const char* k : kKeywords) add({k, Keyword, "", "", "", 0});
    // at the top level: a whole native widget
    bool top = !v.enclosingClass();
    for (const ts::Symbol& s : v.syms)
        if ((s.kind == ts::Kind::Function || s.kind == ts::Kind::Method) && s.bodyStart < offset && offset <= s.bodyEnd) top = false;
    if (top) {
        std::string t = widgetTemplate("Gauge", "gauge");
        if (!typescript) {
            ts::Result r = ts::strip(t, true);
            t = r.js;
        }
        add({"New native widget", Snippet, "a widget class and its registration", t, "A native widget written in script: measure, paint and a name for screen readers, registered as a node type.", 0});
    }
    return l;
}

bool hover(const std::string& text, size_t offset, Hover& out) {
    if (offset > text.size() || inCommentOrString(text, offset)) return false;
    size_t a = offset, b = offset;
    while (a > 0 && identChar(text[a - 1])) a--;
    while (b < text.size() && identChar(text[b])) b++;
    if (a == b) return false;
    View v(text, a, true);
    std::vector<Seg> chain = chainBefore(text, b);
    Res r = v.resolve(chain);
    std::string doc, decl;
    if (r.hasDecl) {
        decl = declText(r.decl);
        doc = r.decl.doc;
    }
    // a callback of a widget class: the doc of NativeWidget
    if (doc.empty() && chain.size() == 1) {
        std::vector<Member> all;
        v.members("NativeWidget", all);
        for (const Member& m : all)
            if (m.name == chain[0].name && v.enclosingClass()) {
                decl = declText(m);
                doc = m.doc;
            }
    }
    if (doc.empty() && decl.empty()) return false;
    out.start = a;
    out.end = b;
    out.text = "```ts\n" + decl + "\n```\n" + doc;
    return true;
}

bool signature(const std::string& text, size_t offset, Signature& out) {
    if (offset > text.size()) return false;
    // the open parenthesis of the call around the place
    int depth = 0;
    size_t commas = 0;
    size_t i = offset;
    bool found = false;
    while (i > 0) {
        char c = text[--i];
        if (inCommentOrString(text, i)) continue;
        if (c == ')' || c == ']' || c == '}') depth++;
        else if (c == '(' || c == '[' || c == '{') {
            if (depth == 0) {
                if (c == '(') found = true;
                break;
            }
            depth--;
        } else if (c == ',' && depth == 0) {
            commas++;
        } else if (c == ';' && depth == 0) {
            break;
        }
    }
    if (!found) return false;
    View v(text, i, true);
    Res r = v.resolve(chainBefore(text, i));
    if (!r.hasDecl || (r.decl.kind != ts::Kind::Method && r.decl.kind != ts::Kind::Function)) return false;
    out.label = r.decl.name + "(";
    std::string ps = paramsText(r.decl.params, &out.params, out.label.size());
    out.label += ps + ")" + (r.decl.ret.empty() ? "" : ": " + r.decl.ret);
    out.active = std::min(commas, r.decl.params.empty() ? 0 : r.decl.params.size() - 1);
    out.doc = r.decl.doc;
    return true;
}

} // namespace qjscomplete
