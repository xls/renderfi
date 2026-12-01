// The headless test of the QuickJS host (rf_qjs_host --test DIR) and its
// benchmark (rf_qjs_host --bench). No window: render targets stand in for
// the screen, so script widgets paint. The network test talks to a server
// on 127.0.0.1 that the test starts itself.

#include "completion.h"
#include "host.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <mutex>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <functional>
#include <thread>

#if defined(__unix__) || defined(__APPLE__)
#include <arpa/inet.h>
#include <netinet/in.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#define RFQJS_TEST_SERVER 1
#endif

using namespace qjshost;

int compileScripts(const std::string& assets, const std::string& out);

namespace {

struct Test {
    int failures = 0;
    int passed = 0;
    void check(bool ok, const std::string& what) {
        std::printf("%s %s\n", ok ? "ok  " : "FAIL", what.c_str());
        if (ok) passed++;
        else failures++;
    }
};

RfNode node(Host& h, const char* id) {
    RfNode n = 0;
    rfGetNodeById(h.ui, id, std::strlen(id), &n);
    return n;
}

std::string text(Host& h, const char* id) {
    const char* p = nullptr;
    size_t n = 0;
    if (rfGetText(h.ui, node(h, id), &p, &n) < 0 || !p) return "";
    return std::string(p, n);
}

bool clickNode(Host& h, RfNode n) {
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    if (!n || rfGetNodeBox(h.ui, n, &box) != RF_SUCCESS) return false;
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.x = box.screenBox.x + box.screenBox.width / 2;
    e.y = box.screenBox.y + box.screenBox.height / 2;
    e.type = RF_INPUT_POINTER_MOVE;
    rfInput(h.ui, &e);
    e.type = RF_INPUT_POINTER_DOWN;
    e.button = RF_POINTER_BUTTON_PRIMARY;
    rfInput(h.ui, &e);
    e.type = RF_INPUT_POINTER_UP;
    rfInput(h.ui, &e);
    h.frame();
    return true;
}

bool click(Host& h, const char* id) { return clickNode(h, node(h, id)); }

RfNode inside(Host& h, RfNode scope, const char* selector) {
    RfNode n = 0;
    rfQuerySelector(h.ui, scope, selector, std::strlen(selector), &n);
    return n;
}

// The error diagnostics waiting, joined by newlines.
std::string errors(Host& h) {
    std::string out;
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    while (rfNextDiagnostic(h.ui, &d) == RF_SUCCESS)
        if (d.severity == RF_SEVERITY_ERROR) out += std::string(d.message, d.messageLength) + "\n";
    return out;
}

std::string first(const std::string& s) { return s.substr(0, s.find('\n')); }

bool edit(const std::string& path, const std::string& from, const std::string& to) {
    bool ok = false;
    std::string s = readFile(path, &ok);
    size_t at = s.find(from);
    if (!ok || at == std::string::npos) return false;
    s.replace(at, from.size(), to);
    auto t = fs::last_write_time(path);
    std::ofstream(path, std::ios::binary) << s;
    fs::last_write_time(path, t + std::chrono::seconds(2));
    return true;
}

std::string copyScript(const std::string& dir, const std::string& work, const char* name) {
    fs::create_directories(work);
    std::string to = work + "/" + name;
    fs::copy_file(dir + "/" + name, to, fs::copy_options::overwrite_existing);
    return to;
}

int lineOf(const std::string& text, const std::string& what) {
    size_t at = text.find(what);
    if (at == std::string::npos) return -1;
    int line = 1;
    for (size_t i = 0; i < at; i++)
        if (text[i] == '\n') line++;
    return line;
}

bool replaceIn(std::string& text, const std::string& from, const std::string& to) {
    size_t at = text.find(from);
    if (at == std::string::npos) return false;
    text.replace(at, from.size(), to);
    return true;
}

bool waitFor(Host& h, const std::function<bool()>& done, int ms = 5000) {
    for (int i = 0; i < ms / 10; i++) {
        h.frame();
        if (done()) return true;
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    return false;
}

// A value of a module as text (JSON for objects), "undefined" when it is not there.
std::string valueOf(Host& h, Module& m, const char* name) {
    JSValue v = h.moduleValue(m, name);
    std::string s = "undefined";
    if (!JS_IsUndefined(v)) {
        JSValue j = JS_IsString(v) ? JS_DupValue(h.js, v) : JS_JSONStringify(h.js, v, JS_UNDEFINED, JS_UNDEFINED);
        if (const char* c = JS_ToCString(h.js, j)) {
            s = c;
            JS_FreeCString(h.js, c);
        }
        JS_FreeValue(h.js, j);
    }
    JS_FreeValue(h.js, v);
    return s;
}

// An export of a module namespace as text.
std::string exportOf(Host& h, JSValueConst ns, const char* name) {
    JSValue v = JS_GetPropertyStr(h.js, ns, name);
    JSValue j = JS_IsString(v) ? JS_DupValue(h.js, v) : JS_JSONStringify(h.js, v, JS_UNDEFINED, JS_UNDEFINED);
    std::string s = "undefined";
    if (const char* c = JS_IsUndefined(j) ? nullptr : JS_ToCString(h.js, j)) {
        s = c;
        JS_FreeCString(h.js, c);
    }
    JS_FreeValue(h.js, j);
    JS_FreeValue(h.js, v);
    return s;
}

// Call an exported function of a namespace; its result as text.
std::string callExport(Host& h, JSValueConst ns, const char* name) {
    JSValue f = JS_GetPropertyStr(h.js, ns, name);
    JSValue r = JS_Call(h.js, f, JS_UNDEFINED, 0, nullptr);
    std::string s;
    if (JS_IsException(r)) {
        JSValue e = JS_GetException(h.js);
        s = "exception: " + rfqjs::describe(h.js, e);
        JS_FreeValue(h.js, e);
    } else if (const char* c = JS_ToCString(h.js, r)) {
        s = c;
        JS_FreeCString(h.js, c);
    }
    JS_FreeValue(h.js, r);
    JS_FreeValue(h.js, f);
    h.runJobs();
    return s;
}

// ---- the API from script ----

void testApi(Test& t) {
    std::printf("-- the API: grouped objects, nodes, enums as strings, outs, errors\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    JSValue ns = h.evalModule(R"TS(
const main = ui.getNodeById("host-main")!;
const panel: rf.Node = ui.loadMarkup('<box id="api-panel"><text id="api-text"/><text id="api-two" class="two"/></box>');
main.appendChild(panel);
ui.getNodeById("api-text")!.set("text", "from js");
ui.styles.set("api", "#api-text { color: #ff0000 }");
export const same = ui.getNodeById("api-text")!.equals(panel.querySelector("#api-text"));
export const missing = ui.getNodeById("no-such") === undefined;
let code = "";
try { ui.loadMarkup("<box"); } catch (e: any) { code = e.code + "|" + e.message; }
export const errorCode = code;
export const version = rf.library.getApiVersion();
ui.styles.setSkin("harbor");
export let badEnum = "";
try { ui.styles.setSkin("nope" as any); } catch (e) { badEnum = String(e); }
export const parentIsPanel = ui.getNodeById("api-text")!.parent()!.equals(panel);
export const textBack = ui.getNodeById("api-text")!.text();
const kids = panel.children();
export const childCount = kids.length;
export const kidIsNode = kids[1].equals(ui.getNodeById("api-two"));
export const idIsNumber = typeof panel.id === "number";
)TS", "api.ts");
    t.check(JS_IsObject(ns), "a TypeScript module with API calls runs");
    if (!JS_IsObject(ns)) return;
    h.frame();
    t.check(text(h, "api-text") == "from js", "node.set(\"text\", ...) sets the text (got '" + text(h, "api-text") + "')");
    t.check(exportOf(h, ns, "same") == "true" && exportOf(h, ns, "missing") == "true", "nodes compare with equals(); a missing node is undefined");
    std::string code = exportOf(h, ns, "errorCode");
    t.check(code.rfind("errorParse|rfLoadMarkup failed", 0) == 0, "a failed call throws an Error with the result as code and the library's text: " + code.substr(0, 90));
    t.check(std::atoi(exportOf(h, ns, "version").c_str()) > 0, "rf.library.getApiVersion() (a group without a handle)");
    t.check(exportOf(h, ns, "badEnum").find("'nope' is not a value of Skin") != std::string::npos, "an enum is a string; a wrong one names the type: " + exportOf(h, ns, "badEnum").substr(0, 80));
    t.check(exportOf(h, ns, "parentIsPanel") == "true" && exportOf(h, ns, "textBack") == "from js", "a node out is a Node; a string out is a string");
    t.check(exportOf(h, ns, "childCount") == "2" && exportOf(h, ns, "kidIsNode") == "true", "a two-call array is a JS array of Nodes");
    t.check(exportOf(h, ns, "idIsNumber") == "true", "node.id is a number");
    RfNode n = 0;
    RfValue v{};
    rfQuerySelector(h.ui, 0, "#api-text", 9, &n);
    rfGetComputedValue(h.ui, n, rfIntern(h.ui, "color", 5), &v);
    t.check((uint32_t)v.integer == 0xFFFF0000u, "ui.styles.set adds a stylesheet");
    JS_FreeValue(h.js, ns);
}

// ---- a script file: a button, hot reload, script errors ----

void testHello(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- hello.ts: a button and a counter, hot reload, script errors\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir, work, "hello.ts");
    Plugin* p = h.load(path);
    t.check(p != nullptr, "hello.ts loads");
    if (!p) return;
    h.frame();
    t.check(text(h, "count-label") == "Count: 0", "the label shows the count");
    click(h, "count-button");
    click(h, "count-button");
    t.check(text(h, "count-label") == "Count: 2", "two clicks count to 2 (got '" + text(h, "count-label") + "')");
    RfNode button = node(h, "count-button");
    t.check(edit(path, "\"Count: \"", "\"Clicks: \""), "edit the script");
    h.watch();
    h.frame();
    t.check(text(h, "count-label") == "Clicks: 2", "hot reload: new code, the count is kept (got '" + text(h, "count-label") + "')");
    t.check(node(h, "count-button") == button, "hot reload: the button is the same node");
    t.check(valueOf(h, h.plugins[0]->module, "count") == "2", "hot reload: the top-level count is 2");
    errors(h);
    click(h, "crash-button");
    std::string e = errors(h);
    bool ok = false;
    int line = lineOf(readFile(path, &ok), "gone.set(");
    t.check(e.find("hello.ts:" + std::to_string(line) + ":") != std::string::npos && e.find("rfSetProperty failed") != std::string::npos,
            "a script error becomes a diagnostic with file and line (" + std::to_string(line) + "): " + first(e));
    click(h, "count-button");
    t.check(text(h, "count-label") == "Clicks: 3", "the host goes on after the error");
    t.check(edit(path, "count++;", "count++ +;"), "break the script");
    h.watch();
    h.frame();
    e = errors(h);
    t.check(e.find("hello.ts:") != std::string::npos, "a build error is a diagnostic: " + first(e));
    click(h, "count-button");
    t.check(text(h, "count-label") == "Clicks: 4", "the old code keeps running");
    h.unload(*h.plugins[0]);
    h.frame();
    t.check(node(h, "hello") == 0, "unload removes what the plugin made");
}

// ---- a native widget in TypeScript ----

void testWidget(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- widget.ts: a native widget class, its failure, a stale painter, hot reload\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir, work, "widget.ts");
    Plugin* p = h.load(path);
    t.check(p != nullptr, "widget.ts loads");
    if (!p) return;
    h.frame();
    h.frame();
    int paints = std::atoi(valueOf(h, p->module, "totalPaints").c_str());
    t.check(paints >= 2, "both meters paint (" + std::to_string(paints) + " paints)");
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    rfGetNodeBox(h.ui, node(h, "meter-a"), &box);
    t.check(box.screenBox.width == 220 && box.screenBox.height == 36, "measure() gives the size (" + std::to_string((int)box.screenBox.width) + "x" + std::to_string((int)box.screenBox.height) + ")");
    click(h, "meter-a");
    t.check(valueOf(h, p->module, "lastValue") == "5", "a click: event() takes it, emit() sends an action with the level (got " + valueOf(h, p->module, "lastValue") + ")");
    JSValue ns = JS_DupValue(h.js, p->module.ns);
    std::string stale = callExport(h, ns, "useKeptPainter");
    t.check(stale.find("used outside the callback") != std::string::npos, "a Painter kept after paint throws, not crashes: " + stale.substr(0, 80));
    errors(h);
    RfValue v{};
    v.type = RF_VALUE_TYPE_BOOL;
    v.integer = 1;
    rfSetProperty(h.ui, node(h, "meter-a"), rfIntern(h.ui, "fail", 4), &v);
    RfValue level{};
    level.type = RF_VALUE_TYPE_INT;
    level.integer = 2;
    h.frame();
    h.frame();
    std::string e = errors(h);
    bool ok = false;
    int line = lineOf(readFile(path, &ok), "forced failure");
    t.check(e.find("forced failure") != std::string::npos && e.find(std::to_string(line)) != std::string::npos, "a throw in paint() is a diagnostic with the line " + std::to_string(line) + ": " + first(e));
    int before = std::atoi(valueOf(h, p->module, "totalPaints").c_str());
    rfSetProperty(h.ui, node(h, "meter-b"), rfIntern(h.ui, "level", 5), &level);
    h.frame();
    int after = std::atoi(valueOf(h, p->module, "totalPaints").c_str());
    t.check(after > before, "the other meter paints on");
    // the drawing changes in the file; the widget comes back, the level stays
    v.integer = 0;
    rfSetProperty(h.ui, node(h, "meter-a"), rfIntern(h.ui, "fail", 4), &v);
    t.check(edit(path, "0xff39c27a", "0xff3990c2"), "edit the drawing");
    h.watch();
    h.frame();
    h.frame();
    click(h, "meter-a");
    t.check(valueOf(h, h.plugins[0]->module, "lastValue") == "6", "after a hot reload the meter keeps its level and counts on (got " + valueOf(h, h.plugins[0]->module, "lastValue") + ")");
    JS_FreeValue(h.js, ns);
}

// ---- script sections of markup ----

void testDocumentScript(Test& t) {
    std::printf("-- a <script type=\"text/typescript\"> section of a document: ready, actions, reload from text, unload\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    const std::string page = R"(<box id="doc" style="flex-direction: column; gap: 8">
  <script type="text/typescript">
    let clicks: number = 0;
    let root: rf.Node | null = null;
    function ready(r: rf.Node): void { root = r; show(); }
    function show(): void { root!.querySelector("#doc-label")!.set("text", "Clicks: " + clicks); }
    function bump(): void { clicks++; show(); }
    function crash(): void {
        const gone = ui.loadMarkup("<box/>");
        gone.destroy();
        gone.set("text", "never");
    }
  </script>
  <text id="doc-label"/>
  <button id="doc-bump" on-click="bump"><text>Bump</text></button>
  <button id="doc-crash" on-click="crash"><text>Crash</text></button>
</box>)";
    RfNode doc = 0;
    t.check(rfLoadMarkup(h.ui, page.data(), page.size(), &doc) == RF_SUCCESS, "markup with a TypeScript section loads");
    if (!doc) return;
    rfAppendChild(h.ui, node(h, "host-main"), doc);
    h.frame();
    t.check(h.sections.size() == 1, "the section is a module of the host");
    RfScript id = h.sections.empty() ? 0 : h.sections.begin()->first;
    t.check(text(h, "doc-label") == "Clicks: 0", "ready(root) ran when the tree was built (got '" + text(h, "doc-label") + "')");
    click(h, "doc-bump");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Clicks: 2", "on-click=\"bump\" calls the function (got '" + text(h, "doc-label") + "')");
    errors(h);
    click(h, "doc-crash");
    std::string e = errors(h);
    int line = lineOf(page, "gone.set(");
    t.check(e.find("script:" + std::to_string(line) + ":") != std::string::npos && e.find("rfSetProperty failed") != std::string::npos,
            "a script error names the line of the markup (" + std::to_string(line) + "): " + first(e));
    RfScriptInfo info{};
    rfGetScriptInfo(h.ui, id, &info);
    std::string code(info.source, info.sourceLength);
    replaceIn(code, "\"Clicks: \"", "\"Count: \"");
    t.check(rfReloadScript(h.ui, id, code.data(), code.size()) == RF_SUCCESS, "rfReloadScript with a new text");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Count: 3", "reload from text: new code, the `let` is kept (got '" + text(h, "doc-label") + "')");
    std::string broken = code;
    replaceIn(broken, "clicks++;", "clicks++ +;");
    t.check(rfReloadScript(h.ui, id, broken.data(), broken.size()) == RF_ERROR_PARSE, "a text that does not build is refused");
    uint32_t count = 0;
    rfGetScriptDiagnostics(h.ui, id, &count, nullptr);
    std::vector<RfScriptDiagnostic> ds(count);
    if (count) rfGetScriptDiagnostics(h.ui, id, &count, ds.data());
    int textLine = lineOf(broken, "clicks++ +;");
    t.check(count >= 1 && (int)ds[0].line == textLine, "its diagnostic has the line in the section (" + std::to_string(textLine) + ", got " + std::to_string(count ? ds[0].line : 0) + ")");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Count: 4", "the old code keeps running");
    // a TypeScript construct that needs code: refused with a clear message
    std::string withEnumNs = code;
    replaceIn(withEnumNs, "let clicks", "namespace Store { export const x = 1; }\n    let clicks");
    t.check(rfReloadScript(h.ui, id, withEnumNs.data(), withEnumNs.size()) == RF_ERROR_PARSE, "a namespace with values is refused");
    rfDestroyNode(h.ui, doc);
    h.frame();
    t.check(h.sections.empty(), "destroying the document unloads its script");
}

void testComponentScript(Test& t) {
    std::printf("-- a component with a JavaScript section: one module, every instance is `self`\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    const std::string page = R"(<box id="comp" style="flex-direction: column; gap: 8">
  <component name="js-counter" scoped props="count:int=0 step:int=1">
    <script type="text/javascript">
      export function inc(self, action) {
        self.set("count", Number(self.get("count")) + Number(self.get("step")));
      }
    </script>
    <text class="value">{count}</text>
    <button class="inc" on-click="inc"><text>+</text></button>
  </component>
  <js-counter id="c1"/>
  <js-counter id="c2" count="5" step="2"/>
</box>)";
    RfNode doc = 0;
    t.check(rfLoadMarkup(h.ui, page.data(), page.size(), &doc) == RF_SUCCESS, "a component with a JavaScript section loads");
    if (!doc) {
        const char* why = nullptr;
        size_t n = 0;
        rfGetLastError(h.ui, &why, &n);
        std::printf("   %.*s\n   %s\n", (int)n, why ? why : "", errors(h).c_str());
        return;
    }
    rfAppendChild(h.ui, node(h, "host-main"), doc);
    h.frame();
    clickNode(h, inside(h, node(h, "c1"), ".inc"));
    clickNode(h, inside(h, node(h, "c2"), ".inc"));
    clickNode(h, inside(h, node(h, "c2"), ".inc"));
    RfValue v{};
    rfGetProperty(h.ui, node(h, "c1"), rfIntern(h.ui, "count", 5), &v);
    int64_t c1 = v.integer;
    rfGetProperty(h.ui, node(h, "c2"), rfIntern(h.ui, "count", 5), &v);
    t.check(c1 == 1 && v.integer == 9, "each instance counts in its own props (1 and 9, got " + std::to_string(c1) + " and " + std::to_string(v.integer) + ")");
}

// ---- modules: imports between files, and a hot reload of an imported file ----

void testModules(Test& t, const std::string& work) {
    std::printf("-- ES modules: a section imports a file; a changed file is loaded again, the state stays\n");
    std::string dir = work + "/modules";
    fs::remove_all(dir);
    fs::create_directories(dir + "/lib");
    std::ofstream(dir + "/lib/format.ts") << "export function label(n: number): string {\n    return \"Total: \" + n;\n}\nexport const unit: string = \"pcs\";\n";
    std::ofstream(dir + "/page.rfml") << R"(<box style="flex-direction: column">
  <script type="text/typescript">
    import { label, unit } from "./lib/format.ts";
    let total = 0;
    export function add(): void {
        total += 2;
        ui.getNodeById("mod-label")!.set("text", label(total) + " " + unit);
    }
  </script>
  <text id="mod-label"/>
  <button id="mod-add" on-click="add"><text>Add</text></button>
</box>)";
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    h.baseDir = dir;
    rfSetAssetDirectory(h.ui, dir.data(), dir.size());
    RfNode n = 0;
    t.check(rfLoadMarkupFile(h.ui, "page.rfml", 9, &n) == RF_SUCCESS, "the page loads (its section imports ./lib/format.ts)");
    if (!n) {
        std::printf("   %s\n", errors(h).c_str());
        return;
    }
    rfAppendChild(h.ui, node(h, "host-main"), n);
    h.frame();
    click(h, "mod-add");
    if (text(h, "mod-label").empty()) std::printf("   %s\n", errors(h).c_str());
    t.check(text(h, "mod-label") == "Total: 2 pcs", "the imported functions run (got '" + text(h, "mod-label") + "')");
    edit(dir + "/lib/format.ts", "\"Total: \"", "\"Sum: \"");
    h.watch();
    RfScript id = h.sections.empty() ? 0 : h.sections.begin()->first;
    RfScriptInfo info{};
    rfGetScriptInfo(h.ui, id, &info);
    std::string code(info.source, info.sourceLength);
    t.check(rfReloadScript(h.ui, id, code.data(), code.size()) == RF_SUCCESS, "the section is reloaded");
    click(h, "mod-add");
    t.check(text(h, "mod-label") == "Sum: 4 pcs", "the changed file is loaded again and `total` is kept (got '" + text(h, "mod-label") + "')");
}

// ---- type stripping ----

void testStrip(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- type stripping: a corpus of tricky TypeScript\n");
    std::string corpus = copyScript(dir, work + "/strip", "strip-corpus.ts");
    copyScript(dir, work + "/strip", "strip-helper.ts");
    bool ok = false;
    std::string source = readFile(corpus, &ok);
    ts::Result r = ts::strip(source);
    auto lines = [](const std::string& s) { return std::count(s.begin(), s.end(), '\n'); };
    t.check(ok && r.problems.empty(), "the corpus strips without problems" + (r.problems.empty() ? std::string() : ": line " + std::to_string(r.problems[0].line) + ": " + r.problems[0].message));
    t.check(lines(r.js) == lines(source), "every line stays where it was");
    // a few exact cases
    // the JavaScript with runs of spaces as one space, and whether it kept the length
    auto js = [](const std::string& s) {
        std::string j = ts::strip(s).js, o;
        for (char c : j)
            if (!(c == ' ' && !o.empty() && o.back() == ' ')) o.push_back(c);
        return j.size() == s.size() ? o : "length changed: " + o;
    };
    t.check(js("let a: Map<string, number[]> = new Map<string, number[]>();") == "let a = new Map ();", "generic types in an annotation and a call");
    t.check(js("const x = (y as any)!.z;") == "const x = (y ) .z;", "as and a non-null assertion");
    t.check(js("if (a < b && c > d) f();") == "if (a < b && c > d) f();", "comparisons are not type arguments");
    t.check(js("const o = { a: 1, b: c ? d : e };") == "const o = { a: 1, b: c ? d : e };", "an object literal and a ternary keep their colons");
    t.check(js("type T = { a: string };\nlet v = 1;") == " \nlet v = 1;", "a type alias is erased and keeps its line");
    // what needs code is refused with its line
    auto problem = [](const std::string& s) {
        ts::Result x = ts::strip(s);
        return x.problems.empty() ? std::string() : std::to_string(x.problems[0].line) + ": " + x.problems[0].message;
    };
    std::string pp = problem("class A {\n  constructor(private x: number) {}\n}");
    t.check(pp.rfind("2: a parameter property", 0) == 0, "a parameter property is refused: " + pp.substr(0, 70));
    std::string ns = problem("namespace N { export const a = 1; }");
    t.check(ns.find("namespace with values") != std::string::npos, "a namespace with values is refused");
    t.check(problem("@dec class A {}").find("decorators") != std::string::npos, "a decorator is refused");
    t.check(problem("import fs = require(\"fs\");").find("require") != std::string::npos, "import = require is refused");
    t.check(problem("let v = <any>x;").find("as T") != std::string::npos, "an old <T>x cast is refused");
    t.check(problem("namespace Types { export interface A { x: number } }").empty(), "a namespace of types only is erased");
    // the corpus runs: its checks hold in the JavaScript
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string abs = fs::absolute(corpus).lexically_normal().generic_string();
    Built b;
    std::vector<BuildProblem> problems;
    bool built = build(source, true, abs, 1, b, problems);
    t.check(built, "the stripped corpus compiles" + (problems.empty() ? std::string() : ": " + std::to_string(problems[0].line) + ": " + problems[0].message));
    Module m;
    m.file = corpus;
    bool started = built && h.start(b, m, 0, 0);
    std::string e = errors(h);
    t.check(started && valueOf(h, m, "corpusDone") == "true", "the corpus runs and every check() holds" + (e.empty() ? std::string() : ": " + first(e)));
    if (started) {
        JSValue ns2 = JS_DupValue(h.js, m.ns);
        std::string got = callExport(h, ns2, "lineOfThrow");
        int want = lineOf(source, "new Error(\"here\")");
        t.check(got == std::to_string(want), "an error in the JavaScript has its TypeScript line (" + std::to_string(want) + ", got " + got + ")");
        JS_FreeValue(h.js, ns2);
        h.drop(m);
    }
}

// ---- signals ----

void testSignals(Test& t) {
    std::printf("-- signals from script: ui.data.signal(...).value, set, get, computed\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    JSValue ns = h.evalModule(R"TS(
const panel = ui.loadMarkup('<box><text id="sig-count">{cart.count}</text><text id="sig-total">{cart.total}</text></box>');
ui.getNodeById("host-main")!.appendChild(panel);
const count = ui.data.signal("cart.count", 0);
ui.data.set("cart.price", 2.5);
ui.data.setComputed("cart.total", "cart.count * cart.price");
export function add(): void { count.value = Number(count.value) + 1; }
export function price(): number { return Number(ui.data.get("cart.price")); }
)TS", "signals.ts");
    t.check(JS_IsObject(ns), "the module runs");
    if (!JS_IsObject(ns)) return;
    h.frame();
    callExport(h, ns, "add");
    callExport(h, ns, "add");
    h.frame();
    t.check(text(h, "sig-count") == "2" && text(h, "sig-total") == "5", "the markup follows the signals (count '" + text(h, "sig-count") + "', total '" + text(h, "sig-total") + "')");
    t.check(callExport(h, ns, "price") == "2.5", "ui.data.get reads a signal");
    JS_FreeValue(h.js, ns);
}

void testSignalsFile(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- signals.ts: signal handles, a computed signal, a watch\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    Plugin* p = h.load(copyScript(dir, work, "signals.ts"));
    t.check(p != nullptr, "signals.ts loads");
    if (!p) return;
    h.frame();
    for (int i = 0; i < 3; i++) click(h, "cart-add");
    h.frame();
    t.check(text(h, "cart-count") == "3 items" && text(h, "cart-total") == "Total: 22.5" && text(h, "cart-note") == "full",
            "the markup follows the signals: " + text(h, "cart-count") + ", " + text(h, "cart-total") + ", " + text(h, "cart-note"));
    t.check(std::atoi(valueOf(h, p->module, "saves").c_str()) >= 1, "the watch callback ran (" + valueOf(h, p->module, "saves") + ")");
}

void testMediaFile(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- media.ts: window.matchMedia, its change event, a media signal in markup\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    // (the window has its size before the script runs: queries see it)
    h.width = 1024;
    h.frame();
    Plugin* p = h.load(copyScript(dir, work, "media.ts"));
    t.check(p != nullptr, "media.ts loads");
    if (!p) return;
    JSValue ns = JS_DupValue(h.js, p->module.ns);
    h.width = 1024;
    h.frame();
    h.frame();
    t.check(callExport(h, ns, "layoutNow") == "desktop 0 false" && text(h, "media-layout") == "A side bar",
            "wide: desktop (" + callExport(h, ns, "layoutNow") + ", '" + text(h, "media-layout") + "')");
    h.width = 500;
    h.frame();
    h.frame();
    t.check(callExport(h, ns, "layoutNow") == "phone 1 true" && text(h, "media-layout") == "Tabs at the bottom",
            "narrow: one change event, the markup follows (" + callExport(h, ns, "layoutNow") + ", '" + text(h, "media-layout") + "')");
    h.width = 400;
    h.frame();
    t.check(callExport(h, ns, "layoutNow") == "phone 1 true", "a resize that changes nothing tells nothing (" + callExport(h, ns, "layoutNow") + ")");
    h.width = 900;
    h.frame();
    t.check(callExport(h, ns, "layoutNow") == "desktop 2 false", "wide again: the second change (" + callExport(h, ns, "layoutNow") + ")");
    std::string bad = callExport(h, ns, "badQuery");
    t.check(bad.find("SyntaxError: ") == 0 && bad.find("widht") != std::string::npos, "a query that does not parse throws a SyntaxError: " + bad.substr(0, 120));
    JS_FreeValue(h.js, ns);
}

// ---- async: timers, jobs, Promise forms, fetch with cancel ----

#ifdef RFQJS_TEST_SERVER
// A small HTTP server on 127.0.0.1: /json answers at once, /slow after two seconds.
struct Server {
    int fd = -1;
    int port = 0;
    std::atomic<bool> stop{false};
    std::thread thread;
    std::vector<std::thread> workers;
    std::mutex lock;
    bool start() {
        fd = socket(AF_INET, SOCK_STREAM, 0);
        if (fd < 0) return false;
        int one = 1;
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
        sockaddr_in a{};
        a.sin_family = AF_INET;
        a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        a.sin_port = 0;
        if (bind(fd, (sockaddr*)&a, sizeof a) < 0 || listen(fd, 8) < 0) return false;
        socklen_t n = sizeof a;
        getsockname(fd, (sockaddr*)&a, &n);
        port = ntohs(a.sin_port);
        thread = std::thread([this] { loop(); });
        return true;
    }
    void loop() {
        while (!stop) {
            pollfd p{fd, POLLIN, 0};
            if (poll(&p, 1, 50) <= 0) continue;
            int c = accept(fd, nullptr, nullptr);
            if (c < 0) continue;
            std::lock_guard<std::mutex> g(lock);
            workers.emplace_back([this, c] { serve(c); });
        }
    }
    void serve(int c) {
        std::string req;
        char buf[2048];
        while (req.find("\r\n\r\n") == std::string::npos) {
            pollfd p{c, POLLIN, 0};
            if (poll(&p, 1, 1000) <= 0) break;
            ssize_t n = recv(c, buf, sizeof buf, 0);
            if (n <= 0) break;
            req.append(buf, (size_t)n);
        }
        bool slow = req.find("GET /slow") == 0;
        if (slow) {
            for (int i = 0; i < 200 && !stop; i++) std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        std::string body = slow ? "late" : "{\"hello\":\"world\",\"n\":3}";
        std::string res = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Test: yes\r\nContent-Length: " + std::to_string(body.size()) + "\r\nConnection: close\r\n\r\n" + body;
        send(c, res.data(), res.size(), 0);
        close(c);
    }
    ~Server() {
        stop = true;
        if (thread.joinable()) thread.join();
        for (auto& w : workers)
            if (w.joinable()) w.join();
        if (fd >= 0) close(fd);
    }
};
#endif

void testAsync(Test& t) {
    std::printf("-- async: timers, jobs once per frame, Promise forms, fetch and AbortController\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    JSValue ns = h.evalModule(R"TS(
export const order: string[] = [];
export let timerDone = false;
export let timerAction = "";
Promise.resolve().then(() => order.push("job"));
queueMicrotask(() => order.push("microtask"));
setTimeout(() => { order.push("timeout"); timerDone = true; }, 20);
order.push("sync");
export async function viaTimer(): Promise<void> {
    const a = await ui.setTimerAsync("t.async", 30, false);
    timerAction = a.name + ":" + a.event;
}
viaTimer();
)TS", "async.ts");
    t.check(JS_IsObject(ns), "the module runs");
    if (!JS_IsObject(ns)) return;
    waitFor(h, [&] { return exportOf(h, ns, "timerDone") == "true" && !exportOf(h, ns, "timerAction").empty(); }, 3000);
    t.check(exportOf(h, ns, "order") == "[\"sync\",\"job\",\"microtask\",\"timeout\"]", "jobs run after the code that queued them, timers in a later frame: " + exportOf(h, ns, "order"));
    t.check(exportOf(h, ns, "timerAction") == "t.async:timer", "ui.setTimerAsync resolves with the timer's action (" + exportOf(h, ns, "timerAction") + ")");
    JS_FreeValue(h.js, ns);
#ifdef RFQJS_TEST_SERVER
    Server server;
    t.check(server.start(), "a local HTTP server starts");
    std::string base = "http://127.0.0.1:" + std::to_string(server.port);
    std::string code = R"TS(
export let json = "";
export let header = "";
export let aborted = "";
export let abortMs = -1;
export let rawStatus = 0;
const base = "BASE";
export async function get(): Promise<void> {
    const res = await fetch(base + "/json");
    header = res.headers.get("x-test") ?? "none";
    const data = await res.json();
    json = data.hello + ":" + data.n + ":" + res.status;
}
export async function cancel(): Promise<void> {
    const c = new AbortController();
    const t0 = Date.now();
    setTimeout(() => c.abort(), 50);
    try {
        await fetch(base + "/slow", { signal: c.signal });
        aborted = "not cancelled";
    } catch (e: any) {
        aborted = e.name;
        abortMs = Date.now() - t0;
    }
}
export async function raw(): Promise<void> {
    const { fetch: f, event } = await ui.net.fetchAsync({ url: base + "/json" });
    rawStatus = event.status;
    ui.net.fetchRelease(f);
}
get(); cancel(); raw();
)TS";
    replaceIn(code, "BASE", base);
    JSValue net = h.evalModule(code, "fetch.ts");
    t.check(JS_IsObject(net), "the fetch module runs");
    if (JS_IsObject(net)) {
        waitFor(h, [&] { return !exportOf(h, net, "json").empty() && !exportOf(h, net, "aborted").empty() && exportOf(h, net, "rawStatus") != "0"; }, 6000);
        t.check(exportOf(h, net, "json") == "world:3:200" && exportOf(h, net, "header") == "yes", "fetch() resolves with a Response: json(), status, headers (" + exportOf(h, net, "json") + ")");
        int ms = std::atoi(exportOf(h, net, "abortMs").c_str());
        t.check(exportOf(h, net, "aborted") == "AbortError" && ms >= 0 && ms < 1500, "AbortController.abort() cancels the request (its cancel group): an AbortError after " + std::to_string(ms) + " ms");
        t.check(exportOf(h, net, "rawStatus") == "200", "ui.net.fetchAsync, the Promise form of an async=callback function");
        JS_FreeValue(h.js, net);
    }
#else
    t.check(true, "skipped: the fetch test needs POSIX sockets for its local server");
#endif
}

// ---- the compile stage: the cache, defer, ahead of time ----

const char* kCountingPage = R"(<box style="flex-direction: column">
  <script type="text/typescript">
    let clicks: number = 0;
    function bump(): void { clicks++; }
  </script>
  <box id="bump" on-click="bump" style="width: 60; height: 20"/>
</box>)";

int sectionInt(Host& h, RfScript id, const char* name) {
    Section* s = h.section(id);
    return s ? std::atoi(valueOf(h, s->module, name).c_str()) : -9999;
}

void testCompileStage(Test& t, const std::string& work) {
    std::printf("-- the compile stage: bytecode in the cache, a second start, defer, ahead of time\n");
    std::string cache = work + "/cache";
    fs::remove_all(cache);
    auto start = [&](const std::string& page, int* source, int* cached, int* clicks) {
        Host h;
        h.quiet = true;
        if (!h.init()) return false;
        rfSetScriptCacheDirectory(h.ui, cache.data(), cache.size());
        RfNode n = 0;
        if (rfLoadMarkup(h.ui, page.data(), page.size(), &n) != RF_SUCCESS) return false;
        rfAppendChild(h.ui, node(h, "host-main"), n);
        h.frame();
        click(h, "bump");
        *source = h.sourceBuilds.load();
        *cached = h.cachedBuilds.load();
        *clicks = h.sections.empty() ? -1 : sectionInt(h, h.sections.begin()->first, "clicks");
        return true;
    };
    int source = 0, cached = 0, clicks = 0;
    bool ok = start(kCountingPage, &source, &cached, &clicks);
    t.check(ok && source == 1 && cached == 0 && clicks == 1, "the first start strips and compiles the section, and it runs");
    t.check(fs::exists(cache) && !fs::is_empty(cache), "its bytecode is in the cache folder");
    ok = start(kCountingPage, &source, &cached, &clicks);
    t.check(ok && source == 0 && cached == 1 && clicks == 1, "the second start loads the bytecode and compiles nothing (" + std::to_string(source) + " compiled, " + std::to_string(cached) + " from the cache)");
    std::string changed = kCountingPage;
    replaceIn(changed, "clicks++;", "clicks += 1;");
    ok = start(changed, &source, &cached, &clicks);
    t.check(ok && source == 1 && clicks == 1, "a changed text is compiled again");
    {
        Host h;
        h.quiet = true;
        t.check(h.init(), "host starts");
        std::string page = kCountingPage;
        replaceIn(page, "<script type=\"text/typescript\">", "<script type=\"text/typescript\" defer>");
        replaceIn(page, "function bump(): void { clicks++; }", "function bump(): void { clicks++; }\n    let readies = 0;\n    function ready(): void { readies++; }");
        RfNode n = 0;
        // the build waits on the lock: it cannot be done before the clicks
        h.compileLock.lock();
        bool loaded = rfLoadMarkup(h.ui, page.data(), page.size(), &n) == RF_SUCCESS;
        t.check(loaded, "markup with <script defer> loads at once (the build runs on a worker thread)");
        rfAppendChild(h.ui, node(h, "host-main"), n);
        rfUpdate(h.ui, h.width, h.height);
        t.check(h.sections.empty(), "the deferred section is not started yet");
        click(h, "bump");
        click(h, "bump");
        h.compileLock.unlock();
        bool started = waitFor(h, [&] { return !h.sections.empty(); });
        t.check(started, "the section starts when its build is done");
        h.frame();
        RfScript id = h.sections.empty() ? 0 : h.sections.begin()->first;
        t.check(sectionInt(h, id, "clicks") == 2, "the two clicks waited and ran after the start (" + std::to_string(sectionInt(h, id, "clicks")) + ")");
        t.check(sectionInt(h, id, "readies") == 1, "ready() ran after the start");
        std::string broken = kCountingPage;
        replaceIn(broken, "<script type=\"text/typescript\">", "<script type=\"text/typescript\" async>");
        replaceIn(broken, "function bump(): void { clicks++; }", "function bump(): void { clicks++ +; }");
        errors(h);
        RfNode b = 0;
        rfLoadMarkup(h.ui, broken.data(), broken.size(), &b);
        std::string e;
        waitFor(h, [&] {
            e += errors(h);
            return !e.empty();
        });
        t.check(e.find(":4:") != std::string::npos, "a compile error on the worker thread is a diagnostic with its line: " + first(e));
    }
    {
        std::string assets = work + "/aot";
        fs::remove_all(assets);
        fs::create_directories(assets);
        std::ofstream(assets + "/page.rfml") << kCountingPage;
        t.check(compileScripts(assets, assets + "/rf-script-cache") == 0, "--compile-scripts builds the sections of the folder");
        Host h;
        h.quiet = true;
        t.check(h.init(), "host starts");
        rfSetAssetDirectory(h.ui, assets.data(), assets.size());
        RfNode n = 0;
        t.check(rfLoadMarkupFile(h.ui, "page.rfml", 9, &n) == RF_SUCCESS, "the page loads");
        rfAppendChild(h.ui, node(h, "host-main"), n);
        h.frame();
        click(h, "bump");
        t.check(h.sourceBuilds.load() == 0 && h.cachedBuilds.load() == 1, "the section starts from the artifact made ahead of time, without a compile");
        t.check(!h.sections.empty() && sectionInt(h, h.sections.begin()->first, "clicks") == 1, "and it runs");
    }
}

// ---- the live-script demo (--live): a component's script in a code editor ----

std::string dump(Host& h) {
    const char* p = nullptr;
    size_t n = 0;
    rfDumpTree(h.ui, &p, &n);
    return p ? std::string(p, n) : "";
}

int64_t intProp(Host& h, RfNode n, const char* name) {
    RfValue v{};
    if (rfGetProperty(h.ui, n, rfIntern(h.ui, name, std::strlen(name)), &v) != RF_SUCCESS) return -9999;
    return v.integer;
}

// The name of the module a section runs now (a new build has a new name).
std::string moduleName(Host& h, RfScript id) {
    Section* s = h.section(id);
    return s ? s->module.name : "";
}

// What a user does in the live editor: a new text, then the pause.
void typeText(Host& h, const std::string& code) {
    rfCodeEditorSetText(h.ui, h.live.editor, code.data(), code.size());
    h.live.pause();
}

void testLive(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- live/counter.rfml: a component with a TypeScript section, edited while it runs\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir + "/../live", work + "/live", "counter.rfml");
    t.check(h.openLive(path), "the components file loads and its script runs");
    if (!h.live.script) return;
    RfScript id = h.live.script;
    h.frame();
    h.frame();
    RfNode a = node(h, "counter-a"), b = node(h, "counter-b");
    t.check(intProp(h, a, "count") == 0 && intProp(h, b, "count") == 5, "two instances with their own props");
    t.check(dump(h).find("step 1") != std::string::npos && dump(h).find("step 2") != std::string::npos, "each counter shows its step");
    t.check(sectionInt(h, id, "paints") >= 2, "the widget the script draws paints in both (" + std::to_string(sectionInt(h, id, "paints")) + " paints)");
    clickNode(h, inside(h, a, ".add"));
    clickNode(h, inside(h, b, ".add"));
    clickNode(h, inside(h, b, ".add"));
    t.check(intProp(h, a, "count") == 1 && intProp(h, b, "count") == 9,
            "on-click=\"inc\" calls the script with the instance (a: " + std::to_string(intProp(h, a, "count")) + ", b: " + std::to_string(intProp(h, b, "count")) + ")");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no errors so far" + (e.empty() ? std::string() : ": " + first(e)));
    }

    // the .rfml file changes on disk, the script in it does not: the template
    // is new, the script keeps running
    std::string module = moduleName(h, id);
    t.check(edit(path, "<text>Add</text>", "<text>Plus</text>"), "edit the template in the file");
    t.check(waitFor(h, [&] { return dump(h).find("Plus") != std::string::npos; }), "the changed .rfml is loaded again");
    t.check(moduleName(h, id) == module, "its unchanged script was not reloaded");
    t.check(intProp(h, node(h, "counter-b"), "count") == 9, "the instances kept their props");
    // now the script in the file changes: that section is reloaded
    t.check(edit(path, "count + step)", "count + step + 100)"), "edit the script in the file");
    t.check(waitFor(h, [&] { return !moduleName(h, id).empty() && moduleName(h, id) != module; }), "the changed script section is reloaded");
    t.check(h.live.text().find("count + step + 100") != std::string::npos, "the editor shows the new text");
    clickNode(h, inside(h, node(h, "counter-a"), ".add"));
    t.check(intProp(h, node(h, "counter-a"), "count") == 102, "the new code runs (1 + 1 + 100 = " + std::to_string(intProp(h, node(h, "counter-a"), "count")) + ")");
    a = node(h, "counter-a");
    b = node(h, "counter-b");

    // typing: the text is stripped and applied after a short pause
    std::string code = h.live.text();
    t.check(replaceIn(code, "count + step + 100", "count + step * 10"), "change the text in the editor");
    int applied = h.live.applied;
    int paints = sectionInt(h, id, "paints");
    typeText(h, code);
    t.check(h.live.applied == applied, "nothing is applied at once: the pause runs first");
    t.check(waitFor(h, [&] { return h.live.applied == applied + 1; }), "the text is applied after the pause");
    t.check(h.live.problems.empty(), "no problems");
    clickNode(h, inside(h, a, ".add"));
    t.check(intProp(h, a, "count") == 112, "the new code runs (102 + 1 * 10 = " + std::to_string(intProp(h, a, "count")) + ")");
    t.check(sectionInt(h, id, "paints") >= paints, "the script's top-level lets are kept over the reload");

    // a text that does not build: problems in the editor, the old code runs
    errors(h);
    std::string broken = code;
    replaceIn(broken, "function reset(self: rf.Node): void {", "function reset(self: rf.Node): void { this does not build");
    applied = h.live.applied;
    typeText(h, broken);
    t.check(waitFor(h, [&] { return h.live.applied == applied + 1; }), "a broken text is tried after the pause");
    int line = lineOf(broken, "this does not build");
    t.check(!h.live.problems.empty() && h.live.problems[0].line == line,
            "the syntax error is at its line in the editor (line " + std::to_string(line) + ", got " + std::to_string(h.live.problems.empty() ? 0 : h.live.problems[0].line) + ")" +
                (h.live.problems.empty() ? std::string() : ": " + h.live.problems[0].message));
    {
        RfScriptInfo info{};
        rfGetScriptInfo(h.ui, id, &info);
        std::string e = errors(h);
        std::string where = "counter.rfml:" + std::to_string((int)info.line + line - 1) + ":";
        t.check(e.find(where) != std::string::npos, "the diagnostic names the line of the .rfml file (" + where + "): " + first(e));
    }
    clickNode(h, inside(h, a, ".add"));
    t.check(intProp(h, a, "count") == 122, "the old code keeps running (" + std::to_string(intProp(h, a, "count")) + ")");

    // TypeScript the stripper refuses (it would need code of its own): a problem at its line too
    std::string typed = code;
    replaceIn(typed, "function reset(self: rf.Node): void {", "function reset(self: rf.Node): void {\n    const old = <number>self.get(\"count\");");
    applied = h.live.applied;
    typeText(h, typed);
    t.check(waitFor(h, [&] { return h.live.applied == applied + 1; }), "a text with a <T>value cast is tried after the pause");
    line = lineOf(typed, "<number>");
    t.check(!h.live.problems.empty() && h.live.problems[0].line == line,
            "the stripper's problem is at its line in the editor (line " + std::to_string(line) + ")" + (h.live.problems.empty() ? std::string() : ": " + h.live.problems[0].message));
    errors(h);

    // an error while the script's widget paints: only that widget stops
    std::string throwing = code;
    replaceIn(throwing, "lastValue = value;", "lastValue = value;\n        if (value > 200) throw new Error(\"gauge overflow\");");
    applied = h.live.applied;
    typeText(h, throwing);
    t.check(waitFor(h, [&] { return h.live.applied == applied + 1; }), "a text with a check is applied");
    t.check(h.live.problems.empty(), "a text that builds clears the problems");
    errors(h);
    clickNode(h, inside(h, b, ".reset"));
    for (int i = 0; i < 11; i++) clickNode(h, inside(h, b, ".add")); // 0 + 11 * 20 = 220
    h.frame();
    t.check(intProp(h, b, "count") == 220, "counter-b counts to 220 (" + std::to_string(intProp(h, b, "count")) + ")");
    line = lineOf(throwing, "throw new Error(\"gauge overflow\")");
    bool pointed = false;
    for (const rflive::Problem& p : h.live.problems) pointed = pointed || (p.line == line && p.message.find("gauge overflow") != std::string::npos);
    t.check(pointed, "the error while painting points at its line in the editor (line " + std::to_string(line) + ")" +
                         (h.live.problems.empty() ? std::string() : ": line " + std::to_string(h.live.problems[0].line) + " " + h.live.problems[0].message));
    {
        std::string e = errors(h);
        t.check(e.find("gauge overflow") != std::string::npos, "the failed widget is a diagnostic: " + first(e));
    }
    clickNode(h, inside(h, a, ".add"));
    h.frame(); // (the action came after that frame's paint)
    t.check(sectionInt(h, id, "lastValue") == 132, "the other instance's widget still paints (it shows " + std::to_string(sectionInt(h, id, "lastValue")) + ")");
    clickNode(h, inside(h, b, ".reset"));
    t.check(intProp(h, b, "count") == 0, "the rest of the failed widget's component still works");
    h.frame();
    t.check(sectionInt(h, id, "lastValue") == 132, "the failed widget gets no more callbacks");

    // the fixed text: the type is registered again and the widget comes back
    applied = h.live.applied;
    typeText(h, code);
    t.check(waitFor(h, [&] { return h.live.applied == applied + 1; }), "the fixed text is applied");
    clickNode(h, inside(h, b, ".add"));
    h.frame();
    t.check(sectionInt(h, id, "lastValue") == 20 && h.live.problems.empty(), "the failed widget paints again (it shows " + std::to_string(sectionInt(h, id, "lastValue")) + ")");
}

// Press a key in the UI.
void key(Host& h, RfKey k, RfModifierFlags mods = 0) {
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.type = RF_INPUT_KEY_DOWN;
    e.key = k;
    e.modifiers = mods;
    rfInput(h.ui, &e);
    e.type = RF_INPUT_KEY_UP;
    rfInput(h.ui, &e);
}

void typeIn(Host& h, const std::string& s) {
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.type = RF_INPUT_TEXT;
    e.text = s.data();
    e.textLength = s.size();
    rfInput(h.ui, &e);
}

void testLiveEditorAsksTheHost(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- the live editor asks the host: a list after typing a dot\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir + "/../live", work + "/live-editor", "counter.rfml");
    t.check(h.openLive(path), "the live demo opens");
    h.frame();
    // the user clicks into the editor, goes to the end and types `ui.`
    clickNode(h, h.live.editor);
    key(h, RF_KEY_END, RF_MODIFIER_CTRL_BIT);
    typeIn(h, "\nfunction typed(): void { ui");
    h.frame();
    typeIn(h, ".");
    for (int i = 0; i < 4; i++) h.frame();
    std::string tree = dump(h);
    t.check(tree.find("loadMarkup") != std::string::npos && tree.find("querySelector") != std::string::npos, "the completion list shows the methods of the context (from renderfi.d.ts)");
}

// ---- editor help ----

std::string labels(const qjscomplete::List& l, size_t most = 12) {
    std::string s;
    for (size_t i = 0; i < l.items.size() && i < most; i++) s += (i ? " " : "") + l.items[i].label;
    return s;
}

const qjscomplete::Item* itemOf(const qjscomplete::List& l, const std::string& label) {
    for (auto& i : l.items)
        if (i.label == label) return &i;
    return nullptr;
}

// Complete at the `|` of the code.
qjscomplete::List completeAt(std::string code, char trigger = 0) {
    size_t at = code.find('|');
    code.erase(at, 1);
    return qjscomplete::complete(code, at, trigger, true);
}

void testCompletion(Test& t) {
    std::printf("-- editor help: completion from renderfi.d.ts and the file's own declarations, hover, signatures\n");
    auto l = completeAt("ui.|", '.');
    t.check(itemOf(l, "loadMarkup") && itemOf(l, "querySelector") && itemOf(l, "styles") && itemOf(l, "engine"), "ui. lists the methods and parts of the context: " + labels(l));
    const qjscomplete::Item* lm = itemOf(l, "loadMarkup");
    t.check(lm && lm->doc.find("markup") != std::string::npos && lm->detail.find("loadMarkup(") == 0, "with the docs of the spec and a declaration: " + (lm ? lm->detail : std::string()));
    l = completeAt("ui.styles.s|", '.');
    t.check(itemOf(l, "set") && itemOf(l, "setSkin") && !itemOf(l, "loadMarkup"), "ui.styles.s lists the members of the part that start with s: " + labels(l));
    l = completeAt("ui.engine.plugins.|");
    t.check(itemOf(l, "load") && itemOf(l, "reload"), "a part of a part: " + labels(l));
    l = completeAt("ui.getNodeById(\"a\")!.|");
    t.check(itemOf(l, "set") && itemOf(l, "appendChild") && itemOf(l, "tree"), "a chain: the Node of a call: " + labels(l));
    l = completeAt("ui.getNodeById(\"a\")!.tree.|");
    t.check(itemOf(l, "addItem"), "a part of a node: " + labels(l));
    l = completeAt("function f(n: rf.Node) {\n    n.|\n}");
    t.check(itemOf(l, "setStyle"), "a typed parameter: " + labels(l));
    l = completeAt("const panel = ui.loadMarkup(\"<box/>\");\npanel.|");
    t.check(itemOf(l, "appendChild"), "a variable without a type: its type comes from the initializer");
    l = completeAt("interface Item { title: string; count: number }\nconst it: Item = { title: \"a\", count: 1 };\nit.|");
    t.check(itemOf(l, "title") && itemOf(l, "count"), "the file's own interface: " + labels(l));
    l = completeAt("class Cart {\n    items: string[] = [];\n    add(x: string): void { this.|\n}");
    t.check(itemOf(l, "items") && itemOf(l, "add"), "this. in a class: " + labels(l));
    l = completeAt("function helper(a: number): number { return a; }\nconst total = 1;\nhe|");
    t.check(itemOf(l, "helper"), "the file's own functions and variables: " + labels(l));
    l = completeAt("rf.|");
    t.check(itemOf(l, "trace") && itemOf(l, "library"), "rf. lists the groups without a handle: " + labels(l));
    l = completeAt("const s = ui.data.signal(\"a\", 0);\ns.|");
    t.check(itemOf(l, "value") && itemOf(l, "path"), "a signal handle: " + labels(l));
    l = completeAt("fetch(\"x\").then((r) => r.|)");
    l = completeAt("const c = new AbortController();\nc.|");
    t.check(itemOf(l, "signal") && itemOf(l, "abort"), "the host's own globals (host.d.ts): " + labels(l));
    l = completeAt("// ui.|");
    t.check(l.items.empty(), "nothing completes in a comment");
    l = completeAt("const s = \"ui.|\";");
    t.check(l.items.empty(), "nothing completes in a string");
    // hover and signature help
    std::string code = "ui.loadMarkup(\"<box/>\");";
    qjscomplete::Hover hv;
    t.check(qjscomplete::hover(code, 5, hv) && hv.text.find("loadMarkup(") != std::string::npos && hv.text.find("markup") != std::string::npos, "hover shows the declaration and the doc: " + first(hv.text.substr(hv.text.find('\n') + 1)));
    qjscomplete::Hover hu;
    t.check(qjscomplete::hover("ui.update(1, 2);", 1, hu) && hu.text.find("context") != std::string::npos, "hover on ui");
    std::string call = "ui.styles.set(\"app\", ";
    qjscomplete::Signature sig;
    t.check(qjscomplete::signature(call, call.size(), sig) && sig.active == 1 && sig.label.rfind("set(name: string, css: string)", 0) == 0, "signature help knows the active parameter: " + sig.label);
    // native widgets
    l = completeAt("class Dial implements rf.NativeWidget {\n    |\n}");
    t.check(!l.items.empty() && l.items[0].label == "Implement missing members" && itemOf(l, "paint") && itemOf(l, "measure"), "in a widget class the missing callbacks complete: " + labels(l, 6));
    const qjscomplete::Item* paint = itemOf(l, "paint");
    t.check(paint && paint->insert.find("paint(widget: rf.Widget, painter: rf.Painter): void {") == 0, "as a skeleton with typed parameters: " + (paint ? first(paint->insert) : std::string()));
    l = completeAt("class Dial implements rf.NativeWidget {\n    paint(w: rf.Widget, p: rf.Painter): void {}\n    |\n}");
    t.check(!itemOf(l, "paint") && itemOf(l, "event"), "a callback the class has is not offered again");
    l = completeAt("class Dial {\n    |\n}\nui.engine.types.registerWidget({ name: \"dial\" }, Dial);");
    t.check(itemOf(l, "paint") != nullptr, "a class given to registerWidget is a widget class too");
    l = completeAt("New|");
    t.check(itemOf(l, "New native widget") != nullptr, "at the top level: New native widget");
}

// The "New native widget" template runs: its class registers and paints.
void testWidgetTemplate(Test& t) {
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string code = qjscomplete::widgetTemplate("Gauge", "gauge") +
                       "\nconst g = ui.loadMarkup('<gauge id=\"gauge-1\" style=\"width: 160; height: 24\"/>');\nui.getNodeById(\"host-main\")!.appendChild(g);\n";
    JSValue ns = h.evalModule(code, "template.ts");
    h.frame();
    std::string e = errors(h);
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    rfGetNodeBox(h.ui, node(h, "gauge-1"), &box);
    t.check(JS_IsObject(ns) && e.empty() && box.screenBox.width == 160, "the New native widget template builds, registers and lays out" + (e.empty() ? std::string() : ": " + first(e)));
    JS_FreeValue(h.js, ns);
}

// host.d.ts is current (rf_qjs_host --write-dts writes it).
void testHostDeclarations(Test& t, const std::string& dir) {
    bool ok = false;
    std::string have = readFile(dir + "/../host.d.ts", &ok);
    t.check(ok && have == qjscomplete::hostDeclarations(), "examples/quickjs/host.d.ts is current (rf_qjs_host --write-dts examples/quickjs)");
}

} // namespace

int runTest(const std::string& dir, const std::string& work) {
    Test t;
    testApi(t);
    testHello(t, dir, work);
    testWidget(t, dir, work);
    testDocumentScript(t);
    testComponentScript(t);
    testModules(t, work);
    testStrip(t, dir, work);
    testSignals(t);
    testSignalsFile(t, dir, work);
    testMediaFile(t, dir, work);
    testAsync(t);
    testCompileStage(t, work);
    testLive(t, dir, work);
    testLiveEditorAsksTheHost(t, dir, work);
    testCompletion(t);
    testWidgetTemplate(t);
    testHostDeclarations(t, dir);
    std::printf("%s: %d passed, %d failed\n", t.failures || !t.passed ? "FAILED" : "PASSED", t.passed, t.failures);
    return t.failures || !t.passed ? 1 : 0;
}

int writeDts(const std::string& dir) {
    std::ofstream(dir + "/host.d.ts", std::ios::binary) << qjscomplete::hostDeclarations();
    std::printf("wrote %s/host.d.ts\n", dir.c_str());
    return 0;
}

// ---- the benchmark ----

namespace {

double medianMs(std::vector<double> v) {
    std::sort(v.begin(), v.end());
    return v[v.size() / 2];
}

} // namespace

// The cost of logic in JavaScript: a handler that writes 1 000 signals, and
// a loop of pure JavaScript. The same work in AngelScript (rf_as_host
// --bench) and in Rust (cargo run --release -p renderfi --example script_cost)
// gives the numbers to compare; docs/guide/typescript.md has them.
int runBench() {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    JSValue ns = h.evalModule(R"JS(
export function writeSignals() {
    for (let i = 0; i < 1000; i++) ui.data.set("bench.v" + i, i);
}
const handles = [];
for (let i = 0; i < 1000; i++) handles.push(ui.data.signal("bench.h" + i, 0));
export function writeHandles() {
    for (let i = 0; i < 1000; i++) handles[i].value = i;
}
export function compute() {
    let s = 0;
    for (let i = 0; i < 10000000; i++) s = (s + i * i) % 1000003;
    return s;
}
export function emptyCall() {}
export function writeChanged(base) {
    for (let i = 0; i < 1000; i++) ui.data.set("bench.v" + i, i + base * 1000);
}
)JS", "bench.js");
    if (!JS_IsObject(ns)) return 1;
    auto timeCall = [&](const char* name, int runs) {
        JSValue f = JS_GetPropertyStr(h.js, ns, name);
        std::vector<double> ms;
        for (int i = 0; i < runs; i++) {
            auto t0 = Clock::now();
            JSValue r = JS_Call(h.js, f, JS_UNDEFINED, 0, nullptr);
            auto t1 = Clock::now();
            JS_FreeValue(h.js, r);
            ms.push_back(std::chrono::duration<double, std::milli>(t1 - t0).count());
        }
        JS_FreeValue(h.js, f);
        return medianMs(ms);
    };
    // the same 1 000 writes from C++ through the C API: the floor
    auto native = [&]() {
        std::vector<double> ms;
        for (int run = 0; run < 50; run++) {
            auto t0 = Clock::now();
            for (int i = 0; i < 1000; i++) {
                std::string path = "bench.v" + std::to_string(i);
                RfSignalWrite w{};
                w.sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE;
                w.op = RF_SIGNAL_OP_SET;
                w.path = path.data();
                w.pathLength = path.size();
                w.value.type = RF_VALUE_TYPE_INT;
                w.value.integer = i;
                rfWriteSignals(h.ui, &w, 1);
            }
            ms.push_back(std::chrono::duration<double, std::milli>(Clock::now() - t0).count());
        }
        return medianMs(ms);
    };
    double empty = timeCall("emptyCall", 1000) * 1000.0;
    double js1 = timeCall("writeSignals", 50);
    double js2 = timeCall("writeHandles", 50);
    double c = native();
    double compute = timeCall("compute", 5);
    // the native part: 1 000 texts read the signals; a handler changes all
    // of them, then the update restyles and lays out what changed
    std::string markup = "<box style=\"flex-direction: column\">";
    for (int i = 0; i < 1000; i++) markup += "<text>{bench.v" + std::to_string(i) + "}</text>";
    markup += "</box>";
    RfNode list = 0;
    rfLoadMarkup(h.ui, markup.data(), markup.size(), &list);
    rfAppendChild(h.ui, node(h, "host-main"), list);
    rfUpdate(h.ui, h.width, h.height);
    std::vector<double> upd, handler;
    JSValue f = JS_GetPropertyStr(h.js, ns, "writeChanged");
    for (int i = 0; i < 20; i++) {
        JSValue arg = JS_NewInt32(h.js, i + 1);
        auto t0 = Clock::now();
        JS_FreeValue(h.js, JS_Call(h.js, f, JS_UNDEFINED, 1, &arg));
        auto t1 = Clock::now();
        rfUpdate(h.ui, h.width, h.height);
        auto t2 = Clock::now();
        handler.push_back(std::chrono::duration<double, std::milli>(t1 - t0).count());
        upd.push_back(std::chrono::duration<double, std::milli>(t2 - t1).count());
    }
    JS_FreeValue(h.js, f);
    std::printf("quickjs %s\n", JS_GetVersion());
    std::printf("call of an empty JS function from C:            %8.3f us\n", empty);
    std::printf("handler: 1000 x ui.data.set(path, i)  (JS):     %8.3f ms\n", js1);
    std::printf("handler: 1000 x signal.value = i      (JS):     %8.3f ms\n", js2);
    std::printf("the same 1000 writes from C (rfWriteSignals):   %8.3f ms\n", c);
    std::printf("1000 texts read them: the handler, then rfUpdate: %6.3f ms + %.3f ms\n", medianMs(handler), medianMs(upd));
    std::printf("pure JS loop, 10 000 000 steps:                 %8.1f ms\n", compute);
    JS_FreeValue(h.js, ns);
    return 0;
}
