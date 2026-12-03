// The QuickJS host of renderfi: JavaScript and TypeScript. A small C++
// program that embeds QuickJS (quickjs-ng), gives scripts the renderfi C API
// through the bindings rf-gen generates (bindings/quickjs), and loads each
// script file as a plugin with its own owner. renderfi itself knows nothing
// about JavaScript.
//
// It is the script host of markup for <script type="text/typescript"> and
// <script type="text/javascript"> (also "module" and "application/javascript"):
// each section is an ES module of its own, actions call its top-level
// functions by name, and a new text keeps the module's `let` and `var`.
// The text can be changed while it runs (--live shows it in a code editor).
//
//   scripts/build_quickjs_example.sh                 build it and run the test
//   out/quickjs/rf_qjs_host --window a.ts b.js       a window; edit a script while it runs
//   out/quickjs/rf_qjs_host a.ts                     headless: run, print the tree, exit
//   out/quickjs/rf_qjs_host --window --live examples/quickjs/live/counter.rfml
//                                                    a component's script in an editor, applied as you type
//   out/quickjs/rf_qjs_host --test DIR               the headless test of the scripts in DIR
//   out/quickjs/rf_qjs_host --bench                  the cost of a handler and of pure JavaScript
//   out/quickjs/rf_qjs_host --language-server [a.ts ...]
//                                                    completion, hover docs and signature help for
//                                                    .ts and .js files on stdin and stdout
//   out/quickjs/rf_qjs_host --compile-scripts ASSETS OUT
//                                                    build the script sections of ASSETS ahead of time
//
// The split: logic runs in JavaScript; everything of a frame (style, layout,
// text, drawing, animation) stays native. A handler writes signals or
// properties, and the engine does the rest at the next update.
//
// What a script (a file or a section) may define, all optional:
//   load()                          after every (re)load, with the owner current
//   unload()                        before it is unloaded (not before a reload)
//   onAction(action)                every action of the UI (script files)
//   NAME(self, action)              a section: the action NAME (on-click="NAME");
//                                   self is the component instance, null in a document
//   ready(root, action)             a section of a document: its tree is built
// What the host gives scripts: `ui` and `rf` (the bindings), console, print,
// setTimeout, setInterval, queueMicrotask, fetch, AbortController,
// AbortSignal, TextEncoder, TextDecoder, matchMedia (also as
// window.matchMedia), and a box with id "host-main".

#include "host.h"
#include "completion.h"

#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <functional>
#include <sstream>

namespace qjshost {

const char kScriptTypes[] = "text/typescript application/typescript text/javascript application/javascript module";

bool isTypeScript(const std::string& s) {
    auto ends = [&](const char* x) {
        size_t n = std::strlen(x);
        return s.size() >= n && s.compare(s.size() - n, n, x) == 0;
    };
    return s.find("typescript") != std::string::npos || ends(".ts") || ends(".mts") || ends(".tsx");
}

std::string readFile(const std::string& path, bool* ok) {
    std::ifstream f(path, std::ios::binary);
    std::stringstream s;
    s << f.rdbuf();
    *ok = f.good() || f.eof();
    if (!f.is_open()) *ok = false;
    return s.str();
}

// ---- runaway scripts ----

static Clock::time_point g_deadline = Clock::time_point::max();

Deadline::Deadline(int ms) : saved(g_deadline) {
    if (g_deadline == Clock::time_point::max()) g_deadline = Clock::now() + std::chrono::milliseconds(ms);
}
Deadline::~Deadline() { g_deadline = saved; }

static int interruptHandler(JSContext*, void*) { return Clock::now() > g_deadline ? 1 : 0; }

// ---- the built form of a text ----

static void putU32(std::vector<uint8_t>& o, uint32_t v) {
    for (int i = 0; i < 4; i++) o.push_back((uint8_t)(v >> (8 * i)));
}
static void putStr(std::vector<uint8_t>& o, const std::string& s) {
    putU32(o, (uint32_t)s.size());
    o.insert(o.end(), s.begin(), s.end());
}

std::vector<uint8_t> Built::save() const {
    std::vector<uint8_t> o = {'R', 'F', 'Q', 'J', 1};
    putStr(o, name);
    putU32(o, (uint32_t)names.size());
    for (auto& n : names) putStr(o, n);
    putU32(o, (uint32_t)mutables.size());
    for (auto& n : mutables) putStr(o, n);
    putU32(o, (uint32_t)bytecode.size());
    o.insert(o.end(), bytecode.begin(), bytecode.end());
    return o;
}

bool Built::restore(const uint8_t* p, size_t n, Built& out) {
    size_t at = 5;
    if (n < 5 || std::memcmp(p, "RFQJ\x01", 5) != 0) return false;
    auto u32 = [&](uint32_t* v) {
        if (at + 4 > n) return false;
        *v = (uint32_t)p[at] | (uint32_t)p[at + 1] << 8 | (uint32_t)p[at + 2] << 16 | (uint32_t)p[at + 3] << 24;
        at += 4;
        return true;
    };
    auto str = [&](std::string* s) {
        uint32_t l = 0;
        if (!u32(&l) || at + l > n) return false;
        s->assign(reinterpret_cast<const char*>(p + at), l);
        at += l;
        return true;
    };
    uint32_t count = 0;
    if (!str(&out.name) || !u32(&count)) return false;
    out.names.resize(count);
    for (auto& s : out.names)
        if (!str(&s)) return false;
    if (!u32(&count)) return false;
    out.mutables.resize(count);
    for (auto& s : out.mutables)
        if (!str(&s)) return false;
    if (!u32(&count) || at + count > n) return false;
    out.bytecode.assign(p + at, p + at + count);
    return true;
}

// The end of every module: the host reads and writes its top-level names
// through these two functions (actions, and the state over a hot reload).
static std::string epilogue(const std::vector<std::string>& names, const std::vector<std::string>& mutables) {
    std::string o = "\n;export function __rf_get(n) { try { switch (n) {";
    for (auto& n : names) o += " case \"" + n + "\": return " + n + ";";
    o += " } } catch (e) {} return undefined; }\nexport function __rf_set(n, v) { switch (n) {";
    for (auto& n : mutables) o += " case \"" + n + "\": " + n + " = v; return true;";
    o += " } return false; }\n";
    return o;
}

static void namesOf(const ts::Result& r, std::vector<std::string>& names, std::vector<std::string>& mutables) {
    for (const ts::Symbol& s : r.symbols) {
        if (!s.topLevel || s.name.rfind("__rf_", 0) == 0) continue;
        switch (s.kind) {
        case ts::Kind::Function:
        case ts::Kind::Class:
        case ts::Kind::Const:
        case ts::Kind::Import:
        case ts::Kind::Enum:
            if (std::find(names.begin(), names.end(), s.name) == names.end()) names.push_back(s.name);
            break;
        case ts::Kind::Variable:
            if (std::find(names.begin(), names.end(), s.name) == names.end()) names.push_back(s.name);
            if (std::find(mutables.begin(), mutables.end(), s.name) == mutables.end()) mutables.push_back(s.name);
            break;
        default: break;
        }
    }
}

// The line (from 1) after `module:` in the first line of a stack that has it.
int Host::lineIn(const std::string& stack, const std::string& module, int* column) {
    size_t at = 0;
    while ((at = stack.find(module + ":", at)) != std::string::npos) {
        // the name must stand alone (not the end of a longer name)
        bool alone = at == 0 || stack[at - 1] == '(' || stack[at - 1] == ' ';
        size_t k = at + module.size() + 1;
        if (alone && k < stack.size() && std::isdigit((unsigned char)stack[k])) {
            int line = std::atoi(stack.c_str() + k);
            size_t c = stack.find(':', k);
            if (column) *column = c != std::string::npos && c < stack.find('\n', k) ? std::atoi(stack.c_str() + c + 1) : 0;
            return line;
        }
        at = k;
    }
    return 0;
}

// The text, the stack and the line of a thrown value.
static std::string valueText(JSContext* js, JSValueConst v) {
    const char* c = JS_ToCString(js, v);
    std::string s = c ? c : "(a value that has no text)";
    if (c) JS_FreeCString(js, c);
    return s;
}

static std::string stackOf(JSContext* js, JSValueConst e) {
    if (!JS_IsObject(e)) return "";
    JSValue st = JS_GetPropertyStr(js, e, "stack");
    std::string s = JS_IsString(st) ? valueText(js, st) : "";
    JS_FreeValue(js, st);
    return s;
}

// A build compiles one module; QuickJS loads the modules it imports while it
// compiles (it does not link them). The build runtime gives an empty module
// for each: the bytecode names its imports, and load() resolves them for real.
static JSModuleDef* emptyModule(JSContext* ctx, const char* name, void*) {
    JSValue v = JS_Eval(ctx, "", 0, name, JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(v)) return nullptr;
    JSModuleDef* m = static_cast<JSModuleDef*>(JS_VALUE_GET_PTR(v));
    JS_FreeValue(ctx, v);
    return m;
}

bool build(const std::string& source, bool typescript, const std::string& moduleName, int firstLine, Built& out, std::vector<BuildProblem>& problems) {
    ts::Result r = ts::strip(source, typescript);
    for (const ts::Problem& p : r.problems) problems.push_back({p.line, p.column, p.message});
    if (!problems.empty()) return false;
    out.name = moduleName;
    out.names.clear();
    out.mutables.clear();
    namesOf(r, out.names, out.mutables);
    std::string code(firstLine > 1 ? (size_t)(firstLine - 1) : 0, '\n');
    code += r.js;
    code += epilogue(out.names, out.mutables);
    // a runtime of its own: a build may run on any thread
    JSRuntime* rt = JS_NewRuntime();
    JS_SetModuleLoaderFunc(rt, nullptr, emptyModule, nullptr);
    JSContext* c = JS_NewContext(rt);
    JSValue v = JS_Eval(c, code.c_str(), code.size(), moduleName.c_str(), JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    bool ok = !JS_IsException(v);
    if (!ok) {
        JSValue e = JS_GetException(c);
        int column = 0;
        int line = Host::lineIn(stackOf(c, e), moduleName, &column);
        problems.push_back({line ? line - firstLine + 1 : 0, column, valueText(c, e)});
        JS_FreeValue(c, e);
    } else {
        size_t n = 0;
        uint8_t* bytes = JS_WriteObject(c, &n, v, JS_WRITE_OBJ_BYTECODE);
        if (bytes) {
            out.bytecode.assign(bytes, bytes + n);
            js_free(c, bytes);
        } else {
            ok = false;
            problems.push_back({0, 0, "the module could not be written as bytecode"});
        }
        JS_FreeValue(c, v);
    }
    JS_FreeContext(c);
    JS_FreeRuntime(rt);
    return ok;
}

// ---- the module loader: imports between script files ----

static std::string withoutVersion(const std::string& n) {
    size_t q = n.find_first_of("?#");
    return q == std::string::npos ? n : n.substr(0, q);
}

static std::string normalPath(const fs::path& p) { return p.lexically_normal().generic_string(); }

static char* moduleNormalize(JSContext* ctx, const char* base, const char* name, void* opaque) {
    Host* h = static_cast<Host*>(opaque);
    std::string n = name;
    std::string path;
    if (n.rfind("./", 0) == 0 || n.rfind("../", 0) == 0) {
        fs::path dir = fs::path(withoutVersion(base)).parent_path();
        path = normalPath(dir / n);
    } else if (!n.empty() && fs::path(n).is_absolute()) {
        path = normalPath(n);
    } else {
        JS_ThrowReferenceError(ctx, "cannot import '%s': import script files by a path that starts with ./ or ../ (packages are not supported)", name);
        return nullptr;
    }
    auto exists = [&](const std::string& p) {
        std::error_code ec;
        fs::path full = fs::path(p).is_absolute() ? fs::path(p) : fs::path(h->baseDir) / p;
        return fs::is_regular_file(full, ec);
    };
    if (!exists(path)) {
        for (const char* ext : {".ts", ".js", ".mts", ".mjs", "/index.ts", "/index.js"}) {
            if (exists(path + ext)) {
                path += ext;
                break;
            }
        }
    }
    int gen = h->fileGenerations[path];
    std::string out = gen ? path + "?v=" + std::to_string(gen) : path;
    std::vector<std::string>& who = h->importers[path];
    std::string importer = withoutVersion(base);
    if (std::find(who.begin(), who.end(), importer) == who.end()) who.push_back(importer);
    char* r = static_cast<char*>(js_malloc(ctx, out.size() + 1));
    if (r) std::memcpy(r, out.c_str(), out.size() + 1);
    return r;
}

static JSModuleDef* moduleLoad(JSContext* ctx, const char* name, void* opaque) {
    Host* h = static_cast<Host*>(opaque);
    std::string path = withoutVersion(name);
    fs::path full = fs::path(path).is_absolute() ? fs::path(path) : fs::path(h->baseDir) / path;
    bool ok = false;
    std::string text = readFile(full.string(), &ok);
    if (!ok) {
        JS_ThrowReferenceError(ctx, "cannot read the module '%s' (%s)", path.c_str(), full.string().c_str());
        return nullptr;
    }
    std::error_code ec;
    h->fileTimes[path] = fs::last_write_time(full, ec);
    ts::Result r = ts::strip(text, isTypeScript(path));
    if (!r.problems.empty()) {
        JS_ThrowSyntaxError(ctx, "%s:%d: %s", path.c_str(), r.problems[0].line, r.problems[0].message.c_str());
        return nullptr;
    }
    std::vector<std::string> names, mutables;
    namesOf(r, names, mutables);
    std::string code = r.js + epilogue(names, mutables);
    JSValue v = JS_Eval(ctx, code.c_str(), code.size(), name, JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(v)) return nullptr;
    JSModuleDef* m = static_cast<JSModuleDef*>(JS_VALUE_GET_PTR(v));
    JS_FreeValue(ctx, v);
    return m;
}

// ---- what the host gives scripts ----

static Host* hostOf(JSContext* js) { return static_cast<Host*>(rfqjs::hostData(js)); }

static JSValue jsPrint(JSContext* js, JSValueConst, int argc, JSValueConst* argv) {
    std::string line;
    for (int i = 0; i < argc; i++) line += (i ? " " : "") + valueText(js, argv[i]);
    Host* h = hostOf(js);
    h->printed.push_back(line);
    if (h->printed.size() > 200) h->printed.erase(h->printed.begin());
    h->log(line);
    return JS_UNDEFINED;
}

static JSValue addTimer(JSContext* js, int argc, JSValueConst* argv, bool repeat) {
    Host* h = hostOf(js);
    if (argc < 1 || !JS_IsFunction(js, argv[0])) return JS_ThrowTypeError(js, "setTimeout and setInterval need a function");
    int32_t ms = 0;
    if (argc > 1) JS_ToInt32(js, &ms, argv[1]);
    if (ms < 0) ms = 0;
    Timer t;
    t.id = h->nextTimer++;
    t.due = Clock::now() + std::chrono::milliseconds(ms);
    t.intervalMs = repeat ? std::max(1, ms) : -1;
    t.fn = JS_DupValue(js, argv[0]);
    for (int i = 2; i < argc; i++) t.args.push_back(JS_DupValue(js, argv[i]));
    h->timers[t.id] = t;
    return JS_NewUint32(js, t.id);
}

static JSValue jsSetTimeout(JSContext* js, JSValueConst, int argc, JSValueConst* argv) { return addTimer(js, argc, argv, false); }
static JSValue jsSetInterval(JSContext* js, JSValueConst, int argc, JSValueConst* argv) { return addTimer(js, argc, argv, true); }

static void freeTimer(JSContext* js, Timer& t) {
    JS_FreeValue(js, t.fn);
    for (JSValue& a : t.args) JS_FreeValue(js, a);
    t.args.clear();
}

static JSValue jsClearTimer(JSContext* js, JSValueConst, int argc, JSValueConst* argv) {
    Host* h = hostOf(js);
    uint32_t id = 0;
    if (argc > 0 && JS_ToUint32(js, &id, argv[0]) == 0) {
        auto it = h->timers.find(id);
        if (it != h->timers.end()) {
            freeTimer(js, it->second);
            h->timers.erase(it);
        }
    }
    return JS_UNDEFINED;
}

static JSValue jsUtf8Decode(JSContext* js, JSValueConst, int, JSValueConst* argv) {
    size_t n = 0;
    uint8_t* p = JS_GetArrayBuffer(js, &n, argv[0]);
    if (!p) {
        JS_FreeValue(js, JS_GetException(js));
        p = JS_GetUint8Array(js, &n, argv[0]);
    }
    if (!p) return JS_ThrowTypeError(js, "decode: expected an ArrayBuffer or a Uint8Array");
    return JS_NewStringLen(js, reinterpret_cast<const char*>(p), n);
}

static JSValue jsUtf8Encode(JSContext* js, JSValueConst, int, JSValueConst* argv) {
    size_t n = 0;
    const char* c = JS_ToCStringLen(js, &n, argv[0]);
    if (!c) return JS_EXCEPTION;
    JSValue b = JS_NewArrayBufferCopy(js, reinterpret_cast<const uint8_t*>(c), n);
    JS_FreeCString(js, c);
    return b;
}

// console, TextEncoder and TextDecoder, AbortController, AbortSignal, fetch and
// matchMedia, written in JavaScript on the bindings (ui.net.fetch and the cancel
// groups; ui.styles.setMediaSignal and a watch).
static const char* kPrelude = R"JS(
(function () {
    const g = globalThis;
    const text = (x) => {
        if (typeof x === "string") return x;
        if (x instanceof Error) return String(x) + (x.stack ? "\n" + x.stack : "");
        if (x && typeof x === "object" && typeof x.toString === "function" && x.toString !== Object.prototype.toString && !Array.isArray(x)) return String(x);
        try { return JSON.stringify(x); } catch (e) { return String(x); }
    };
    const out = (...a) => __hostPrint(a.map(text).join(" "));
    g.console = { log: out, info: out, debug: out, warn: out, error: out, trace: out };
    class TextEncoder { get encoding() { return "utf-8"; } encode(s = "") { return new Uint8Array(__hostEncode(String(s))); } }
    class TextDecoder { get encoding() { return "utf-8"; } decode(b) { return b === undefined ? "" : __hostDecode(b instanceof ArrayBuffer ? b : b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength)); } }
    g.TextEncoder = TextEncoder;
    g.TextDecoder = TextDecoder;
    class DOMException extends Error {
        constructor(message = "", name = "Error") { super(message); this.name = name; }
    }
    if (!g.DOMException) g.DOMException = DOMException;
    const net = ui.net;
    const groups = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((h) => { try { net.destroyCancelGroup(h); } catch (e) {} }) : null;
    class AbortSignal {
        constructor() { this.aborted = false; this.reason = undefined; this.onabort = null; this._listeners = []; this._group = 0; this._timeoutMs = 0; }
        // the cancel group of the signal (made when a request needs it)
        _handle() {
            if (!this._group) {
                this._group = net.createCancelGroup({ timeoutMs: this._timeoutMs });
                if (groups) groups.register(this, this._group);
                if (this.aborted) net.cancel(this._group);
            }
            return this._group;
        }
        addEventListener(type, fn) { if (type === "abort") this._listeners.push(fn); }
        removeEventListener(type, fn) { this._listeners = this._listeners.filter((f) => f !== fn); }
        throwIfAborted() { if (this.aborted) throw this.reason; }
        _abort(reason) {
            if (this.aborted) return;
            this.aborted = true;
            this.reason = reason;
            if (this._group) net.cancel(this._group);
            const ev = { type: "abort", target: this };
            if (typeof this.onabort === "function") this.onabort(ev);
            for (const f of this._listeners) f(ev);
        }
        static abort(reason) { const s = new AbortSignal(); s._abort(reason ?? new DOMException("This operation was aborted", "AbortError")); return s; }
        // a signal that ends by itself: the cancel group's time limit
        static timeout(ms) {
            const s = new AbortSignal();
            s._timeoutMs = Math.max(1, ms | 0);
            s._handle();
            setTimeout(() => s._abort(new DOMException("The operation timed out", "TimeoutError")), s._timeoutMs + 1);
            return s;
        }
    }
    class AbortController {
        constructor() { this.signal = new AbortSignal(); }
        abort(reason) { this.signal._abort(reason ?? new DOMException("This operation was aborted", "AbortError")); }
    }
    g.AbortSignal = AbortSignal;
    g.AbortController = AbortController;
    const requests = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((f) => { try { net.fetchRelease(f); } catch (e) {} }) : null;
    class Headers {
        constructor(get) { this._get = get; }
        get(name) { const v = this._get(String(name)); return v === undefined ? null : v; }
        has(name) { return this.get(name) !== null; }
    }
    class Response {
        constructor(handle, status, body, url) {
            this.status = status; this.ok = status >= 200 && status < 300; this.statusText = ""; this.url = url; this.bodyUsed = false;
            this._body = body;
            this.headers = new Headers((n) => net.fetchGetHeader(handle, n));
            if (requests) requests.register(this, handle);
        }
        async arrayBuffer() { this.bodyUsed = true; return this._body; }
        async text() { this.bodyUsed = true; return __hostDecode(this._body); }
        async json() { return JSON.parse(await this.text()); }
    }
    g.Headers = Headers;
    g.Response = Response;
    const methods = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
    g.fetch = function fetch(input, init = {}) {
        return new Promise((resolve, reject) => {
            const signal = init.signal;
            if (signal && signal.aborted) { reject(signal.reason); return; }
            const url = String(input);
            const info = { url, headers: [] };
            const m = String(init.method || "GET").toUpperCase();
            if (methods.includes(m)) info.method = m.toLowerCase();
            else { info.method = "custom"; info.customMethod = m; }
            const h = init.headers;
            if (h) {
                const pairs = Array.isArray(h) ? h : Object.entries(h);
                for (const [name, value] of pairs) info.headers.push({ name: String(name), value: String(value) });
            }
            if (init.body !== undefined && init.body !== null) {
                const b = init.body;
                info.bodyKind = typeof b === "string" ? "text" : "bytes";
                info.body = typeof b === "string" ? new Uint8Array(__hostEncode(b)) : new Uint8Array(b instanceof ArrayBuffer ? b : b.buffer);
            }
            if (signal) info.cancelGroup = signal._handle();
            let handle = 0;
            const done = (f, ev) => {
                if (ev.type !== "done") return;
                if (ev.error !== "ok") {
                    try { net.fetchRelease(f); } catch (e) {}
                    if (ev.error === "errorCancelled") reject(signal && signal.reason ? signal.reason : new DOMException("This operation was aborted", "AbortError"));
                    else if (ev.error === "errorTimeout") reject(new DOMException("The operation timed out", "TimeoutError"));
                    else reject(new TypeError("fetch failed: " + (ev.message || ev.error)));
                    return;
                }
                resolve(new Response(f, ev.status, net.fetchGetBody(f), url));
            };
            try { handle = net.fetch(info, done); } catch (e) { reject(e); }
        });
    };
    // matchMedia: a MediaQueryList on a media signal of renderfi
    // (ui.styles.setMediaSignal). One signal per query text; the change
    // event is a watch on it, so nothing runs while nothing changes.
    const mediaName = (q) => {
        let h = 2166136261;
        for (let i = 0; i < q.length; i++) h = Math.imul(h ^ q.charCodeAt(i), 16777619) >>> 0;
        return "q" + h.toString(16);
    };
    class MediaQueryList {
        constructor(query) {
            this.media = query.trim() === "" ? "all" : query;
            this._path = "media." + mediaName(this.media);
            this._listeners = [];
            this._onchange = null;
            this._watch = 0;
            this._last = false;
            try { ui.styles.setMediaSignal({ name: this._path.slice(6), query: this.media }); }
            catch (e) { throw new SyntaxError(String(e && e.message ? e.message : e)); }
        }
        get matches() { return ui.data.get(this._path) === true; }
        get onchange() { return this._onchange; }
        set onchange(fn) { this._onchange = typeof fn === "function" ? fn : null; if (this._onchange) this._listen(); }
        addEventListener(type, fn) {
            if (type !== "change" || typeof fn !== "function" || this._listeners.includes(fn)) return;
            this._listeners.push(fn);
            this._listen();
        }
        removeEventListener(type, fn) { if (type === "change") this._listeners = this._listeners.filter((f) => f !== fn); }
        addListener(fn) { this.addEventListener("change", fn); }
        removeListener(fn) { this.removeEventListener("change", fn); }
        // the watch, made with the first listener (it belongs to the script's
        // owner); it tells only a value that is not the one before
        _listen() {
            if (this._watch) return;
            this._last = this.matches;
            this._watch = ui.data.createWatch({ kind: "path", text: this._path }, (c) => {
                const matches = c.value === true;
                if (matches === this._last) return;
                this._last = matches;
                const ev = { type: "change", matches, media: this.media, target: this };
                if (this._onchange) this._onchange(ev);
                for (const f of this._listeners.slice()) f(ev);
            });
        }
    }
    g.MediaQueryList = MediaQueryList;
    g.matchMedia = function matchMedia(query) { return new MediaQueryList(String(query)); };
    if (g.window === undefined) g.window = g;
})();
)JS";

// ---- the host ----

static const char* kShell = R"(
<box id="host-root">
  <box id="host-main"/>
</box>)";

static const char* kShellStyle = R"(
#host-root { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); font-size: 12 }
#host-main { flex-direction: column; flex-grow: 1 }
)";

// Unhandled rejections: a diagnostic with the line, like an error.
static void rejectionTracker(JSContext* js, JSValueConst, JSValueConst reason, bool handled, void* opaque) {
    if (handled) return;
    Host* h = static_cast<Host*>(opaque);
    std::string msg = "an unhandled Promise rejection: " + rfqjs::describe(js, reason);
    rfqjs::setHostData(js, h);
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    d.severity = RF_SEVERITY_ERROR;
    d.message = msg.data();
    d.messageLength = msg.size();
    rfReportDiagnostic(h->ui, &d);
    h->log(msg);
}

// A script callback of the bindings threw (a widget method, a callback):
// when the code is a section's, report it there with its line.
static void errorHook(JSContext* js, JSValueConst exception, RfContext, void* user) {
    Host* h = static_cast<Host*>(user);
    std::string stack = stackOf(js, exception);
    for (auto& it : h->sections) {
        int column = 0;
        int line = Host::lineIn(stack, it.second.module.name, &column);
        if (line) {
            h->reportSection(it.second, RF_SEVERITY_ERROR, line, column, valueText(js, exception));
            return;
        }
    }
}

bool Host::init() {
    RfContextCreateInfo ci{};
    ci.sType = RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO;
    ci.apiVersion = RF_HEADER_VERSION;
    ci.loadDefaultFonts = 1;
    if (rfCreateContext(&ci, &ui) < 0) return false;
    if (rfEnableWidgets(ui) < 0) return false;
    static const char kHost[] = "host";
    if (rfSetStylesheet(ui, kHost, sizeof kHost - 1, kShellStyle, std::strlen(kShellStyle)) < 0) return false;
    if (rfLoadMarkup(ui, kShell, std::strlen(kShell), &root) < 0) return false;
    rfSetRoot(ui, root);

    rt = JS_NewRuntime();
    js = JS_NewContext(rt);
    JS_SetInterruptHandler(rt, interruptHandler, nullptr);
    JS_SetModuleLoaderFunc(rt, moduleNormalize, moduleLoad, this);
    JS_SetHostPromiseRejectionTracker(rt, rejectionTracker, this);
    if (rfqjs::install(js, ui) < 0) return false;
    rfqjs::setHostData(js, this);
    rfqjs::setErrorHook(errorHook, this);
    // the host runs the jobs: after its own calls and once per frame, never
    // inside a callback of the library (rfUpdate, painting)
    rfqjs::setAfterCallHook([](JSContext*, void*) {}, nullptr);
    JSValue global = JS_GetGlobalObject(js);
    auto fn = [&](const char* name, JSCFunction* f, int n) { JS_SetPropertyStr(js, global, name, JS_NewCFunction(js, f, name, n)); };
    fn("print", jsPrint, 1);
    fn("__hostPrint", jsPrint, 1);
    fn("setTimeout", jsSetTimeout, 2);
    fn("setInterval", jsSetInterval, 2);
    fn("clearTimeout", jsClearTimer, 1);
    fn("clearInterval", jsClearTimer, 1);
    fn("__hostDecode", jsUtf8Decode, 1);
    fn("__hostEncode", jsUtf8Encode, 1);
    JS_FreeValue(js, global);
    JSValue r = JS_Eval(js, kPrelude, std::strlen(kPrelude), "<host prelude>", JS_EVAL_TYPE_GLOBAL);
    if (JS_IsException(r)) {
        JSValue e = JS_GetException(js);
        std::fprintf(stderr, "the prelude failed: %s\n", rfqjs::describe(js, e).c_str());
        JS_FreeValue(js, e);
        return false;
    }
    JS_FreeValue(js, r);

    // the version of what a build depends on: QuickJS and the API
    uint64_t hash = 1469598103934665603ull;
    for (const char* p = rfqjs::declarations(); *p; p++) hash = (hash ^ (unsigned char)*p) * 1099511628211ull;
    version_ = std::string("quickjs ") + JS_GetVersion() + " api " + std::to_string(hash) + " host 1";

    // region: register-script-host
    // the script host of markup: <script type="text/typescript"> and JavaScript sections
    RfScriptHostInfo hi{};
    hi.sType = RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO;
    hi.types = kScriptTypes; // "text/typescript ... text/javascript ... module"
    hi.typesLength = std::strlen(kScriptTypes);
    hi.userData = this;
    hi.load = sectionLoad;     // start a built module (or build it now)
    hi.unload = sectionUnload; // unload(), then drop the module
    hi.reload = sectionReload; // a new text: the new module gets the old `let`s
    hi.call = sectionCall;     // an action: the top-level function of its name
    hi.extensions = "ts js mts mjs"; // editors and the language server ask this host
    hi.extensionsLength = std::strlen(hi.extensions);
    hi.complete = assistComplete;   // completion from renderfi.d.ts and the file's own declarations
    hi.hover = assistHover;
    hi.signature = assistSignature;
    hi.compile = sectionCompile; // strip the types and compile to bytecode, on any thread
    hi.free = artifactFree;
    hi.version = version_.data();
    hi.versionLength = version_.size();
    if (rfRegisterScriptHost(ui, &hi) < 0) return false;
    // endregion
    return true;
}

Host::~Host() {
    rfqjs::setErrorHook(nullptr, nullptr);
    // the sections are unloaded while the JS runtime is still there
    if (ui && js) {
        std::string types = kScriptTypes;
        size_t at = 0;
        while (at < types.size()) {
            size_t e = types.find(' ', at);
            if (e == std::string::npos) e = types.size();
            rfUnregisterScriptHost(ui, types.data() + at, e - at);
            at = e + 1;
        }
    }
    // the nodes go first: their script objects are released by the destroy callbacks
    if (ui) rfDestroyContext(ui);
    if (js) {
        for (auto& p : plugins) drop(p->module);
        for (auto& t : timers) freeTimer(js, t.second);
        timers.clear();
        rfqjs::shutdown(js);
        JS_FreeContext(js);
    }
    if (rt) JS_FreeRuntime(rt);
}

void Host::log(const std::string& line) {
    if (!quiet) std::printf("%s\n", line.c_str());
}

void Host::runJobs() {
    Deadline deadline;
    JSContext* c = nullptr;
    for (int i = 0; i < 100000 && JS_IsJobPending(rt); i++) {
        if (JS_ExecutePendingJob(rt, &c) < 0) {
            JSValue e = JS_GetException(c ? c : js);
            std::string stack = stackOf(js, e);
            bool reported = false;
            for (auto& it : sections) {
                if (lineIn(stack, it.second.module.name, nullptr)) {
                    reportException(it.second.module, it.first, 0, e);
                    reported = true;
                    break;
                }
            }
            if (!reported) {
                std::string msg = rfqjs::describe(js, e);
                RfDiagnostic d{};
                d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
                d.severity = RF_SEVERITY_ERROR;
                d.message = msg.data();
                d.messageLength = msg.size();
                rfReportDiagnostic(ui, &d);
                log("script error: " + msg);
            }
            JS_FreeValue(js, e);
        }
    }
}

void Host::runTimers() {
    Clock::time_point now = Clock::now();
    std::vector<uint32_t> due;
    for (auto& t : timers)
        if (t.second.due <= now) due.push_back(t.first);
    for (uint32_t id : due) {
        auto it = timers.find(id);
        if (it == timers.end()) continue;
        Timer t = it->second;
        if (t.intervalMs < 0) {
            timers.erase(it);
        } else {
            it->second.due = now + std::chrono::milliseconds(t.intervalMs);
            t.fn = JS_DupValue(js, t.fn);
            for (JSValue& a : t.args) a = JS_DupValue(js, a);
        }
        Deadline deadline;
        JSValue r = JS_Call(js, t.fn, JS_UNDEFINED, (int)t.args.size(), t.args.data());
        if (JS_IsException(r)) {
            JSValue e = JS_GetException(js);
            errorHook(js, e, ui, this);
            log("script error in a timer: " + rfqjs::describe(js, e));
            JS_FreeValue(js, e);
        }
        JS_FreeValue(js, r);
        freeTimer(js, t);
        runJobs();
    }
}

JSValue Host::moduleValue(Module& m, const char* name) {
    if (!JS_IsObject(m.ns)) return JS_UNDEFINED;
    JSValue get = JS_GetPropertyStr(js, m.ns, "__rf_get");
    JSValue n = JS_NewString(js, name);
    JSValue v = JS_IsFunction(js, get) ? JS_Call(js, get, JS_UNDEFINED, 1, &n) : JS_UNDEFINED;
    JS_FreeValue(js, n);
    JS_FreeValue(js, get);
    if (JS_IsException(v)) {
        JS_FreeValue(js, JS_GetException(js));
        return JS_UNDEFINED;
    }
    return v;
}

bool Host::callModule(Module& m, RfOwner owner, const char* name, int argc, JSValue* argv, JSValue* result) {
    JSValue fn = moduleValue(m, name);
    if (!JS_IsFunction(js, fn)) {
        JS_FreeValue(js, fn);
        return true;
    }
    RfOwner previous = 0;
    if (owner) rfSetCurrentOwner(ui, owner, &previous);
    bool ok = true;
    {
        Deadline deadline;
        JSValue r = JS_Call(js, fn, JS_UNDEFINED, argc, argv);
        if (JS_IsException(r)) {
            JSValue e = JS_GetException(js);
            RfScript sid = 0;
            for (auto& it : sections)
                if (&it.second.module == &m) sid = it.first;
            reportException(m, sid, owner, e);
            JS_FreeValue(js, e);
            ok = false;
        } else if (result) {
            *result = r;
            r = JS_UNDEFINED;
        }
        JS_FreeValue(js, r);
    }
    JS_FreeValue(js, fn);
    runJobs();
    if (owner) rfSetCurrentOwner(ui, previous, nullptr);
    return ok;
}

JSValue Host::evalModule(const std::string& code, const std::string& name) {
    Built b;
    std::vector<BuildProblem> problems;
    if (!build(code, isTypeScript(name), name + "#" + std::to_string(++moduleCount_), 1, b, problems)) {
        for (auto& p : problems) log(name + ":" + std::to_string(p.line) + ": " + p.message);
        return JS_UNDEFINED;
    }
    Module m;
    m.file = name;
    if (!start(b, m, 0, 0)) return JS_UNDEFINED;
    return m.ns;
}

bool Host::start(const Built& b, Module& m, RfScript sectionId, RfOwner owner) {
    m.name = b.name;
    m.names = b.names;
    m.mutables = b.mutables;
    JSValue obj = JS_ReadObject(js, b.bytecode.data(), b.bytecode.size(), JS_READ_OBJ_BYTECODE);
    auto failed = [&]() {
        JSValue e = JS_GetException(js);
        reportException(m, sectionId, owner, e);
        JS_FreeValue(js, e);
        return false;
    };
    if (JS_IsException(obj)) return failed();
    if (JS_VALUE_GET_TAG(obj) != JS_TAG_MODULE) {
        JS_FreeValue(js, obj);
        return false;
    }
    JSModuleDef* md = static_cast<JSModuleDef*>(JS_VALUE_GET_PTR(obj));
    RfOwner previous = 0;
    if (owner) rfSetCurrentOwner(ui, owner, &previous);
    bool ok = true;
    {
        Deadline deadline;
        if (JS_ResolveModule(js, obj) < 0) {
            JS_FreeValue(js, obj);
            ok = failed();
        } else {
            JSValue p = JS_EvalFunction(js, obj);
            if (JS_IsException(p)) {
                ok = failed();
            } else {
                runJobs();
                if (JS_PromiseState(js, p) == JS_PROMISE_REJECTED) {
                    JSValue e = JS_PromiseResult(js, p);
                    reportException(m, sectionId, owner, e);
                    JS_FreeValue(js, e);
                    ok = false;
                }
                JS_FreeValue(js, p);
            }
        }
    }
    if (owner) rfSetCurrentOwner(ui, previous, nullptr);
    if (!ok) return false;
    m.ns = JS_GetModuleNamespace(js, md);
    return true;
}

void Host::copyState(Module& from, Module& to) {
    if (!JS_IsObject(from.ns) || !JS_IsObject(to.ns)) return;
    JSValue set = JS_GetPropertyStr(js, to.ns, "__rf_set");
    for (const std::string& n : to.mutables) {
        if (std::find(from.mutables.begin(), from.mutables.end(), n) == from.mutables.end()) continue;
        JSValue args[2] = {JS_NewString(js, n.c_str()), moduleValue(from, n.c_str())};
        JSValue r = JS_Call(js, set, JS_UNDEFINED, 2, args);
        JS_FreeValue(js, r);
        JS_FreeValue(js, args[0]);
        JS_FreeValue(js, args[1]);
    }
    JS_FreeValue(js, set);
}

void Host::drop(Module& m) {
    JS_FreeValue(js, m.ns);
    m.ns = JS_UNDEFINED;
}

// ---- script files as plugins ----

bool Host::buildFile(const std::string& path, Built& b, RfOwner owner) {
    bool ok = false;
    std::string code = readFile(path, &ok);
    if (!ok) {
        std::string m = "cannot read " + path;
        RfDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
        d.severity = RF_SEVERITY_ERROR;
        d.owner = owner;
        d.message = m.data();
        d.messageLength = m.size();
        rfReportDiagnostic(ui, &d);
        return false;
    }
    std::vector<BuildProblem> problems;
    // a new module name for each build: the old module runs until the new one starts
    unsigned n = ++moduleCount_;
    std::string name = n == 1 ? path : path + "?r=" + std::to_string(n);
    sourceBuilds++;
    if (build(code, isTypeScript(path), name, 1, b, problems)) return true;
    for (auto& p : problems) {
        std::string m = path + ":" + std::to_string(p.line) + ":" + std::to_string(p.column) + ": " + p.message;
        RfDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
        d.severity = RF_SEVERITY_ERROR;
        d.owner = owner;
        d.message = m.data();
        d.messageLength = m.size();
        rfReportDiagnostic(ui, &d);
        if (!quiet) std::fprintf(stderr, "error: %s\n", m.c_str());
    }
    return false;
}

Plugin* Host::load(const std::string& path) {
    std::error_code same;
    for (auto& q : plugins)
        if (fs::equivalent(q->path, path, same)) return q.get();
    auto p = std::make_unique<Plugin>();
    p->path = path;
    p->name = fs::path(path).stem().string();
    std::error_code ec;
    p->mtime = fs::last_write_time(path, ec);
    if (rfCreateOwner(ui, p->name.data(), p->name.size(), &p->owner) < 0) return nullptr;
    Built b;
    p->module.file = path;
    if (!buildFile(path, b, p->owner) || !start(b, p->module, 0, p->owner)) {
        rfDestroyOwner(ui, p->owner);
        return nullptr;
    }
    Plugin* raw = p.get();
    plugins.push_back(std::move(p));
    callModule(raw->module, raw->owner, "load", 0, nullptr);
    return raw;
}

bool Host::reload(Plugin& p) {
    std::error_code ec;
    p.mtime = fs::last_write_time(p.path, ec);
    Built b;
    if (!buildFile(p.path, b, p.owner)) return false;
    Module fresh;
    fresh.file = p.path;
    rfBeginOwnerReload(ui, p.owner);
    bool ok = start(b, fresh, 0, p.owner);
    if (ok) {
        copyState(p.module, fresh);
        drop(p.module);
        p.module = fresh;
        callModule(p.module, p.owner, "load", 0, nullptr);
    }
    rfEndOwnerReload(ui, p.owner);
    if (ok) log("reloaded " + p.path);
    return ok;
}

void Host::unload(Plugin& p) {
    callModule(p.module, p.owner, "unload", 0, nullptr);
    rfDestroyOwner(ui, p.owner);
    drop(p.module);
    for (size_t i = 0; i < plugins.size(); i++) {
        if (plugins[i].get() == &p) {
            plugins.erase(plugins.begin() + (long)i);
            break;
        }
    }
}

void Host::watch() {
    // imported files that changed get a new generation: the next import loads them again
    std::vector<std::string> changed;
    for (auto& f : fileTimes) {
        std::error_code ec;
        fs::path full = fs::path(f.first).is_absolute() ? fs::path(f.first) : fs::path(baseDir) / f.first;
        auto t = fs::last_write_time(full, ec);
        if (!ec && t != f.second) {
            f.second = t;
            fileGenerations[f.first]++;
            changed.push_back(f.first);
        }
    }
    // what imports them (also through other files) is loaded again
    for (size_t i = 0; i < changed.size(); i++) {
        for (const std::string& who : importers[changed[i]]) {
            if (std::find(changed.begin(), changed.end(), who) == changed.end()) {
                if (fileTimes.count(who)) fileGenerations[who]++;
                changed.push_back(who);
            }
        }
    }
    // (an importer is named by its file: the markup file of a section, the path of a plugin)
    auto isChanged = [&](const std::string& file) { return std::find(changed.begin(), changed.end(), file) != changed.end(); };
    std::vector<RfScript> ids;
    for (auto& s : sections)
        if (isChanged(withoutVersion(s.second.module.name))) ids.push_back(s.first);
    for (RfScript id : ids) reloadSection(id);
    for (auto& p : plugins)
        if (isChanged(withoutVersion(p->module.name))) p->mtime = {}; // reloaded below
    for (size_t i = 0; i < plugins.size(); i++) {
        Plugin& p = *plugins[i];
        std::error_code ec;
        auto t = fs::last_write_time(p.path, ec);
        if (!ec && t != p.mtime) reload(p);
    }
}

// ---- script sections of markup ----

bool Host::reloadSection(RfScript id) {
    Section* s = section(id);
    RfScriptInfo info{};
    if (!s || rfGetScriptInfo(ui, id, &info) != RF_SUCCESS) return false;
    rfBeginOwnerReload(ui, info.owner);
    RfResult r = sectionReload(this, &info, info.source, info.sourceLength);
    rfEndOwnerReload(ui, info.owner);
    return r == RF_SUCCESS;
}

Section* Host::section(RfScript id) {
    auto it = sections.find(id);
    return it == sections.end() ? nullptr : &it->second;
}

void Host::reportSection(const Section& s, RfSeverity severity, int fileLine, int column, const std::string& message, RfNode about) {
    RfScriptDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
    d.severity = severity;
    d.line = fileLine >= s.module.firstLine ? (uint32_t)(fileLine - s.module.firstLine + 1) : 0;
    d.column = column > 0 ? (uint32_t)column : 0;
    d.node = about;
    d.message = message.data();
    d.messageLength = message.size();
    rfReportScriptDiagnostic(ui, s.id, &d);
    if (!quiet) std::fprintf(stderr, "%s: %s:%d: %s\n", severity == RF_SEVERITY_ERROR ? "error" : "warning", s.module.file.c_str(), fileLine, message.c_str());
}

void Host::reportException(const Module& m, RfScript sid, RfOwner owner, JSValueConst e, RfNode about) {
    int column = 0;
    std::string stack = stackOf(js, e);
    int line = lineIn(stack, m.name, &column);
    std::string what = valueText(js, e);
    if (sid) {
        if (Section* s = section(sid)) {
            reportSection(*s, RF_SEVERITY_ERROR, line, column, what, about);
            return;
        }
        // a section that is starting: a diagnostic of its text
        RfScriptDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
        d.severity = RF_SEVERITY_ERROR;
        d.line = line >= m.firstLine ? (uint32_t)(line - m.firstLine + 1) : 0;
        d.column = (uint32_t)std::max(0, column);
        d.message = what.data();
        d.messageLength = what.size();
        rfReportScriptDiagnostic(ui, sid, &d);
        if (!quiet) std::fprintf(stderr, "error: %s:%d: %s\n", m.file.c_str(), line, what.c_str());
        return;
    }
    std::string msg = (m.file.empty() ? withoutVersion(m.name) : m.file) + ":" + std::to_string(line) + ": " + what;
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    d.severity = RF_SEVERITY_ERROR;
    d.owner = owner;
    d.message = msg.data();
    d.messageLength = msg.size();
    rfReportDiagnostic(ui, &d);
    log("script error: " + msg);
}

// The problems of a build of a section, as its diagnostics (lines in its text).
static thread_local std::vector<std::string> t_messages;
static thread_local std::vector<RfScriptDiagnostic> t_diags;

static void diagsOf(const std::vector<BuildProblem>& problems) {
    t_messages.clear();
    t_diags.clear();
    for (auto& p : problems) t_messages.push_back(p.message);
    for (size_t i = 0; i < problems.size(); i++) {
        RfScriptDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
        d.severity = RF_SEVERITY_ERROR;
        d.line = (uint32_t)std::max(0, problems[i].line);
        d.column = (uint32_t)std::max(0, problems[i].column);
        d.message = t_messages[i].data();
        d.messageLength = t_messages[i].size();
        t_diags.push_back(d);
    }
}

static std::string sectionName(const RfScriptInfo& info, unsigned n) {
    std::string file = info.fileLength ? std::string(info.file, info.fileLength) : "script";
    return file + "#" + std::to_string(info.script) + "." + std::to_string(n);
}

// region: script-host-callbacks
// Build (when no artifact came) and start a section, then its load().
RfResult RF_CALL Host::sectionLoad(void* user, const RfScriptInfo* info) {
    Host* h = static_cast<Host*>(user);
    Section s;
    s.id = info->script;
    s.module.file = info->fileLength ? std::string(info->file, info->fileLength) : "script";
    s.module.firstLine = (int)info->line;
    std::unique_ptr<Built> b(static_cast<Built*>(info->artifact));
    if (!b) {
        b = std::make_unique<Built>();
        std::vector<BuildProblem> problems;
        h->sourceBuilds++;
        std::string type(info->type, info->typeLength);
        if (!build(std::string(info->source, info->sourceLength), isTypeScript(type), sectionName(*info, ++h->moduleCount_), (int)info->line, *b, problems)) {
            for (auto& p : problems) {
                Section tmp = s;
                h->reportSection(tmp, RF_SEVERITY_ERROR, p.line + (int)info->line - 1, p.column, p.message);
            }
            return RF_ERROR_PARSE;
        }
    }
    if (!h->start(*b, s.module, s.id, info->owner)) return RF_ERROR_PARSE;
    h->sections[s.id] = s;
    h->callModule(h->sections[s.id].module, info->owner, "load", 0, nullptr);
    return RF_SUCCESS;
}

void RF_CALL Host::sectionUnload(void* user, const RfScriptInfo* info) {
    Host* h = static_cast<Host*>(user);
    Section* s = h->section(info->script);
    if (!s) return;
    h->callModule(s->module, info->owner, "unload", 0, nullptr);
    h->drop(s->module);
    h->sections.erase(info->script);
}

// A new text for a running section: build and start it; the new module
// gets the old one's `let`s and `var`s and runs load(). renderfi calls this
// between rfBeginOwnerReload and rfEndOwnerReload, so what load() does not
// register again goes away. When it does not build, the old module runs on.
RfResult RF_CALL Host::sectionReload(void* user, const RfScriptInfo* info, const char*, size_t) {
    Host* h = static_cast<Host*>(user);
    Section* old = h->section(info->script);
    if (!old) return sectionLoad(user, info);
    std::unique_ptr<Built> b(static_cast<Built*>(info->artifact));
    Module fresh;
    fresh.file = info->fileLength ? std::string(info->file, info->fileLength) : "script";
    fresh.firstLine = (int)info->line;
    if (!b) {
        b = std::make_unique<Built>();
        std::vector<BuildProblem> problems;
        h->sourceBuilds++;
        std::string type(info->type, info->typeLength);
        if (!build(std::string(info->source, info->sourceLength), isTypeScript(type), sectionName(*info, ++h->moduleCount_), (int)info->line, *b, problems)) {
            for (auto& p : problems) h->reportSection(*old, RF_SEVERITY_ERROR, p.line + (int)info->line - 1, p.column, p.message);
            return RF_ERROR_PARSE;
        }
    }
    if (!h->start(*b, fresh, info->script, info->owner)) return RF_ERROR_PARSE;
    h->copyState(old->module, fresh);
    h->drop(old->module);
    old->module = fresh;
    h->callModule(old->module, info->owner, "load", 0, nullptr);
    h->log("reloaded " + fresh.file);
    return RF_SUCCESS;
}

// An action for a section: the top-level function of its name, with the
// instance (null in a document) and the action. `ready` gets the root.
RfResult RF_CALL Host::sectionCall(void* user, const RfScriptInfo* info, RfNode instance, const RfAction* action) {
    Host* h = static_cast<Host*>(user);
    Section* s = h->section(info->script);
    if (!s) return RF_EMPTY;
    std::string name(action->name ? action->name : "", action->nameLength);
    if (name.empty() || name.rfind("__rf_", 0) == 0) return RF_EMPTY;
    JSValue fn = h->moduleValue(s->module, name.c_str());
    bool callable = JS_IsFunction(h->js, fn);
    JS_FreeValue(h->js, fn);
    if (!callable) return RF_EMPTY;
    bool ready = name == "ready";
    JSValue args[2] = {ready ? rfqjs::node(h->js, action->node) : instance ? rfqjs::node(h->js, instance) : JS_NULL, rfqjs::toJS(h->js, *action)};
    h->callModule(s->module, info->owner, name.c_str(), 2, args);
    JS_FreeValue(h->js, args[0]);
    JS_FreeValue(h->js, args[1]);
    return RF_SUCCESS;
}
// endregion

// region: compile-stage
// The compile stage: strip the types, compile the module to bytecode in a
// runtime of its own (any thread), and give the bytes to the cache. A
// build runs no script code, so a worker thread touches nothing that runs.
RfResult RF_CALL Host::sectionCompile(void* user, const RfScriptCompileInfo* info, RfScriptArtifact* out) {
    Host* h = static_cast<Host*>(user);
    static thread_local std::vector<uint8_t> bytes;
    std::lock_guard<std::mutex> lock(h->compileLock);
    auto b = std::make_unique<Built>();
    if (info->mode == RF_SCRIPT_COMPILE_CACHED) {
        h->cachedBuilds++;
        if (!Built::restore(info->pCached, info->cachedSize, *b)) return RF_ERROR_PARSE;
        out->artifact = b.release();
        return RF_SUCCESS;
    }
    h->sourceBuilds++;
    RfScriptInfo fake{};
    fake.script = info->script;
    fake.file = info->file;
    fake.fileLength = info->fileLength;
    std::vector<BuildProblem> problems;
    std::string type(info->type, info->typeLength);
    if (!build(std::string(info->source, info->sourceLength), isTypeScript(type), sectionName(fake, ++h->moduleCount_), (int)info->line, *b, problems)) {
        diagsOf(problems);
        out->pDiagnostics = t_diags.data();
        out->diagnosticCount = (uint32_t)t_diags.size();
        return RF_ERROR_PARSE;
    }
    bytes = b->save();
    out->pData = bytes.data();
    out->dataSize = bytes.size();
    out->artifact = b.release();
    return RF_SUCCESS;
}

// An artifact that was never started (any thread): only memory.
void RF_CALL Host::artifactFree(void*, void* artifact) { delete static_cast<Built*>(artifact); }
// endregion

// ---- frames and actions ----

void Host::dispatch() {
    RfAction a{};
    a.sType = RF_STRUCTURE_TYPE_ACTION;
    while (rfNextAction(ui, &a) == RF_SUCCESS) {
        std::string name(a.name ? a.name : "", a.nameLength);
        if (live.handle(name)) continue;
        rfqjs::onAction(js, a);
        if (name == "host.watch") {
            watch();
            continue;
        }
        if (name == "host.quit") quit = true;
        for (size_t i = 0; i < plugins.size(); i++) {
            JSValue arg = rfqjs::toJS(js, a);
            callModule(plugins[i]->module, plugins[i]->owner, "onAction", 1, &arg);
            JS_FreeValue(js, arg);
        }
    }
    runJobs();
    live.sync();
}

// The live-script demo: the editor and the preview are the shared ones
// (examples/scripting/live_editor.h); the build, the run and the answers
// of the editor are this host's (its script host callbacks).
bool Host::openLive(const std::string& path) {
    fs::path file(path);
    baseDir = file.parent_path().empty() ? "." : file.parent_path().string();
    live.log = [this](const std::string& line) { log(line); };
    return live.open(ui, path, "typescript");
}

void Host::frame() {
    runTimers();
    runJobs();
    {
        Deadline deadline;
        rfUpdate(ui, width, height);
        static const char kTarget[] = "host.frame";
        rfCreateTarget(ui, kTarget, sizeof kTarget - 1, (uint32_t)width, (uint32_t)height);
        rfRenderNodeToTarget(ui, kTarget, sizeof kTarget - 1, root, 1.0f, 0);
    }
    // the jobs that callbacks of the frame queued (fetch answers, watches)
    runJobs();
    dispatch();
}

void Host::printDiagnostics() {
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    while (rfNextDiagnostic(ui, &d) == RF_SUCCESS) {
        const char* sev = d.severity == RF_SEVERITY_ERROR ? "error" : d.severity == RF_SEVERITY_WARNING ? "warning" : "info";
        std::fprintf(stderr, "%s: %.*s\n", sev, (int)d.messageLength, d.message);
    }
}

// ---- editor help ----

// region: editor-help
static RfScriptAnswer answer(RfScriptAnswerKind kind) {
    RfScriptAnswer a{};
    a.sType = RF_STRUCTURE_TYPE_SCRIPT_ANSWER;
    a.kind = kind;
    return a;
}

RfResult RF_CALL Host::assistComplete(void* user, const RfScriptQuery* q) {
    Host* h = static_cast<Host*>(user);
    std::string text(q->text, q->textLength);
    qjscomplete::List list = qjscomplete::complete(text, q->offset, (char)q->trigger, isTypeScript(std::string(q->type, q->typeLength) + std::string(q->file, q->fileLength)));
    for (const qjscomplete::Item& i : list.items) {
        RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_ITEM);
        a.itemKind = (RfScriptItemKind)i.kind;
        a.label = i.label.data();
        a.labelLength = i.label.size();
        a.detail = i.detail.data();
        a.detailLength = i.detail.size();
        a.insert = i.insert.data();
        a.insertLength = i.insert.size();
        a.doc = i.doc.data();
        a.docLength = i.doc.size();
        a.start = list.start;
        a.caretBack = (uint32_t)i.caretBack;
        rfAnswerScriptQuery(h->ui, &a);
    }
    return list.items.empty() ? RF_EMPTY : RF_SUCCESS;
}

RfResult RF_CALL Host::assistHover(void* user, const RfScriptQuery* q) {
    Host* h = static_cast<Host*>(user);
    qjscomplete::Hover hv;
    if (!qjscomplete::hover(std::string(q->text, q->textLength), q->offset, hv)) return RF_EMPTY;
    RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_HOVER);
    a.doc = hv.text.data();
    a.docLength = hv.text.size();
    a.start = hv.start;
    a.end = hv.end;
    return rfAnswerScriptQuery(h->ui, &a);
}

RfResult RF_CALL Host::assistSignature(void* user, const RfScriptQuery* q) {
    Host* h = static_cast<Host*>(user);
    qjscomplete::Signature sig;
    if (!qjscomplete::signature(std::string(q->text, q->textLength), q->offset, sig)) return RF_EMPTY;
    std::vector<uint32_t> ranges;
    for (auto& p : sig.params) {
        ranges.push_back((uint32_t)p.first);
        ranges.push_back((uint32_t)p.second);
    }
    RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_SIGNATURE);
    a.label = sig.label.data();
    a.labelLength = sig.label.size();
    a.doc = sig.doc.data();
    a.docLength = sig.doc.size();
    a.pParamRanges = ranges.data();
    a.paramRangeCount = (uint32_t)ranges.size();
    a.activeParam = (uint32_t)sig.active;
    return rfAnswerScriptQuery(h->ui, &a);
}
// endregion

} // namespace qjshost

using namespace qjshost;

int runTest(const std::string& dir, const std::string& work);
int runBench();
int writeDts(const std::string& dir);

// ---- with a window ----

static RfBool32 RF_CALL windowFrame(void* user, RfApp app) {
    Host* h = static_cast<Host*>(user);
    h->runTimers();
    h->runJobs();
    h->dispatch();
    h->printDiagnostics();
    RfAppEvent e{};
    e.sType = RF_STRUCTURE_TYPE_APP_EVENT;
    while (rfNextAppEvent(app, &e) == RF_SUCCESS) rfqjs::onAppEvent(h->js, e);
    return h->quit ? 0 : 1;
}

static int runWindow(Host& h) {
    RfAppCreateInfo ai{};
    ai.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
    ai.apiVersion = RF_HEADER_VERSION;
    ai.name = "renderfi QuickJS host";
    ai.nameLength = std::strlen(ai.name);
    ai.id = "org.renderfi.quickjs";
    ai.idLength = std::strlen(ai.id);
    RfApp app = nullptr;
    if (rfCreateApp(&ai, &app) < 0) return 1;
    RfWindowCreateInfo wi{};
    wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO;
    wi.context = h.ui;
    wi.title = ai.name;
    wi.titleLength = ai.nameLength;
    wi.width = 1100;
    wi.height = 700;
    wi.resizable = 1;
    wi.decorations = 1;
    wi.quitOnClose = 1;
    RfWindow window = nullptr;
    if (rfCreateWindow(app, &wi, &window) < 0) return 1;
    // wake up twice a second for changed scripts, and often for timers
    static const char kWatch[] = "host.watch";
    rfSetTimer(h.ui, kWatch, sizeof kWatch - 1, 500, 1);
    static const char kTick[] = "host.tick";
    rfSetTimer(h.ui, kTick, sizeof kTick - 1, 16, 1);
    rfRun(app, windowFrame, &h);
    rfDestroyWindow(window);
    rfDestroyApp(app);
    return 0;
}

// region: language-server
// An editor (VS Code, Neovim) starts the host as its language server for .ts
// and .js files: completion, hover docs and signature help come from the
// declarations of the API (renderfi.d.ts) and the file's own declarations.
static int languageServer(const std::vector<std::string>& files) {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    for (const std::string& f : files) h.load(f);
    return rfRunLanguageServer(h.ui) == RF_SUCCESS ? 0 : 1;
}
// endregion

// Build the script sections of the markup in an asset folder ahead of time
// (what `rf-bundle pack --compile-scripts` runs).
int compileScripts(const std::string& assets, const std::string& out) {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    h.baseDir = assets;
    if (rfSetAssetDirectory(h.ui, assets.data(), assets.size()) < 0) return 1;
    RfCompileScriptsInfo info{};
    info.sType = RF_STRUCTURE_TYPE_COMPILE_SCRIPTS_INFO;
    info.outputDirectory = out.data();
    info.outputDirectoryLength = out.size();
    uint32_t written = 0;
    RfResult r = rfCompileScripts(h.ui, &info, &written);
    h.printDiagnostics();
    std::fprintf(stderr, "rf_qjs_host: %u script sections compiled into %s\n", written, out.c_str());
    return r < 0 ? 1 : 0;
}

int main(int argc, char** argv) {
    std::vector<std::string> files;
    std::string live;
    bool window = false, serve = false;
    for (int i = 1; i < argc; i++) {
        std::string a = argv[i];
        if (a == "--live" && i + 1 < argc) {
            live = argv[++i];
            continue;
        }
        if (a == "--test" && i + 1 < argc) {
            std::string work = std::getenv("RF_QJS_WORK") ? std::getenv("RF_QJS_WORK") : "out/quickjs/work";
            return runTest(argv[i + 1], work);
        }
        if (a == "--bench") return runBench();
        if (a == "--write-dts" && i + 1 < argc) return writeDts(argv[i + 1]);
        if (a == "--compile-scripts" && i + 2 < argc) return compileScripts(argv[i + 1], argv[i + 2]);
        if (a == "--language-server") {
            serve = true;
            continue;
        }
        if (a == "--stdio") continue;
        if (a == "--window")
            window = true;
        else
            files.push_back(a);
    }
    if (serve) return languageServer(files);
    if (files.empty() && live.empty()) {
        std::fprintf(stderr,
                     "usage: rf_qjs_host [--window] script.ts...  |  rf_qjs_host [--window] --live FILE.rfml\n"
                     "       rf_qjs_host --test DIR  |  rf_qjs_host --bench\n"
                     "       rf_qjs_host --language-server [script.ts...]  |  rf_qjs_host --compile-scripts ASSETS OUT\n");
        return 2;
    }
    Host h;
    if (!h.init()) {
        std::fprintf(stderr, "cannot start: no context, or the bindings did not install\n");
        return 1;
    }
    for (const std::string& f : files)
        if (!h.load(f)) std::fprintf(stderr, "cannot load %s\n", f.c_str());
    if (!live.empty() && !h.openLive(live)) std::fprintf(stderr, "cannot open the live demo with %s\n", live.c_str());
    if (window) return runWindow(h);
    for (int i = 0; i < 3; i++) h.frame();
    const char* p = nullptr;
    size_t n = 0;
    rfDumpTree(h.ui, &p, &n);
    if (p) std::printf("%.*s", (int)n, p);
    h.printDiagnostics();
    return 0;
}
