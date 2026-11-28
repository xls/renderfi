// The AngelScript host for renderfi: a small C++ program that embeds
// AngelScript, gives scripts the renderfi C API through the bindings rf-gen
// generates (bindings/angelscript), and loads each script file as a plugin
// with its own owner, so that a plugin can be unloaded, and hot reloaded
// with its state kept. renderfi itself knows nothing about AngelScript.
//
//   scripts/build_angelscript_example.sh             build it and run the test
//   out/angelscript/rf_as_host --window a.as b.as    a window; edit a script while it runs
//   out/angelscript/rf_as_host a.as b.as             headless: run, print the tree, exit
//   out/angelscript/rf_as_host --test DIR            the headless test of the scripts in DIR
//
// What a script may define (all optional):
//   void load()                       after every (re)load, with the plugin's owner current
//   void unload()                     before the plugin is unloaded (not before a reload)
//   void onAction(const Action &in)   every action of the UI (each plugin gets each action)
// What the host gives scripts: `Context@ ui`, `void print(const string &in)`,
// `throw(string)`, math (sin, sqrt, ...), and a box with id "host-main" to put
// their UI in.

#include <angelscript.h>
#include "renderfi_as.h"
#include "scriptarray.h"
#include "scripthelper.h"
#include "scriptmath.h"
#include "scriptstdstring.h"

#include <chrono>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <functional>
#include <memory>
#include <sstream>
#include <string>
#include <vector>

namespace fs = std::filesystem;
using Clock = std::chrono::steady_clock;

// ---- runaway scripts ----

// Every script call the host starts (and the callbacks during it) must end
// before this time, or the line callback aborts it: an endless loop in a
// plugin becomes a diagnostic, not a hung editor.
static Clock::time_point g_deadline = Clock::time_point::max();

struct Deadline {
    Clock::time_point saved;
    explicit Deadline(int ms = 2000) : saved(g_deadline) {
        if (g_deadline == Clock::time_point::max()) g_deadline = Clock::now() + std::chrono::milliseconds(ms);
    }
    ~Deadline() { g_deadline = saved; }
};

static void lineCallback(asIScriptContext* ctx, void*) {
    static thread_local unsigned n = 0;
    if ((++n & 1023) == 0 && Clock::now() > g_deadline) ctx->Abort();
}

// The engine's context pool: every context gets the line callback.
static std::vector<asIScriptContext*> g_pool;

static asIScriptContext* requestContext(asIScriptEngine* engine, void*) {
    if (!g_pool.empty()) {
        asIScriptContext* c = g_pool.back();
        g_pool.pop_back();
        return c;
    }
    asIScriptContext* c = engine->CreateContext();
    c->SetLineCallback(asFUNCTION(lineCallback), nullptr, asCALL_CDECL);
    return c;
}

static void returnContext(asIScriptEngine*, asIScriptContext* c, void*) {
    c->Unprepare();
    g_pool.push_back(c);
}

// ---- the host ----

static const char* kShell = R"(
<box id="host-root">
  <box id="host-main"/>
</box>)";

// The shell's look: the skin's theme colors (rfEnableWidgets loads the skin).
static const char* kShellStyle = R"(
#host-root { flex-direction: column; background-color: var(--bg); color: var(--fg); font-size: 12 }
#host-main { flex-direction: column; flex-grow: 1 }
)";

static std::string readFile(const std::string& path, bool* ok) {
    std::ifstream f(path, std::ios::binary);
    std::stringstream s;
    s << f.rdbuf();
    *ok = f.good() || f.eof();
    return s.str();
}

struct Plugin {
    std::string path;
    std::string name;
    asIScriptModule* module = nullptr;
    RfOwner owner = 0;
    fs::file_time_type mtime{};
};

class Host {
public:
    RfContext ui = nullptr;
    asIScriptEngine* engine = nullptr;
    RfNode root = 0;
    std::vector<std::unique_ptr<Plugin>> plugins;
    float width = 1024, height = 768;
    bool quiet = false;
    bool quit = false;

    bool init() {
        RfContextCreateInfo ci{};
        ci.sType = RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO;
        ci.apiVersion = RF_HEADER_VERSION;
        ci.loadDefaultFonts = 1;
        if (rfCreateContext(&ci, &ui) < 0) return false;
        // the widgets, with the look the Rust apps have (the default skin)
        if (rfEnableWidgets(ui) < 0) return false;
        static const char kHost[] = "host";
        if (rfSetStylesheet(ui, kHost, sizeof kHost - 1, kShellStyle, std::strlen(kShellStyle)) < 0) return false;
        if (rfLoadMarkup(ui, kShell, std::strlen(kShell), &root) < 0) return false;
        rfSetRoot(ui, root);

        engine = asCreateScriptEngine();
        engine->SetMessageCallback(asFUNCTION(messageCallback), this, asCALL_CDECL);
        engine->SetContextCallbacks(requestContext, returnContext, nullptr);
        RegisterStdString(engine);
        RegisterScriptArray(engine, true);
        RegisterScriptMath(engine);
        RegisterExceptionRoutines(engine);
        if (rfas::registerApi(engine) < 0) return false;
        engine->RegisterGlobalProperty("Context@ ui", &ui);
        engine->RegisterGlobalFunction("void print(const string &in)", asFUNCTION(scriptPrint), asCALL_GENERIC, this);
        return true;
    }

    ~Host() {
        // the nodes go first: their script objects are released by the
        // destroy callbacks, while the engine is still there
        if (ui) rfDestroyContext(ui);
        for (auto& p : plugins)
            if (p->module) p->module->Discard();
        if (engine) {
            rfas::shutdown(engine);
            for (asIScriptContext* c : g_pool) c->Release();
            g_pool.clear();
            engine->ShutDownAndRelease();
        }
    }

    // Load a script file as a new plugin: an owner, a module, then load().
    Plugin* load(const std::string& path) {
        // the same file twice would register everything twice
        std::error_code same;
        for (auto& q : plugins) {
            if (fs::equivalent(q->path, path, same)) {
                log("already loaded: " + path);
                return q.get();
            }
        }
        auto p = std::make_unique<Plugin>();
        p->path = path;
        p->name = fs::path(path).stem().string();
        std::error_code ec;
        p->mtime = fs::last_write_time(path, ec);
        if (rfCreateOwner(ui, p->name.data(), p->name.size(), &p->owner) < 0) return nullptr;
        asIScriptModule* m = nullptr;
        if (!compile(*p, &m)) {
            rfDestroyOwner(ui, p->owner);
            return nullptr;
        }
        p->module = m;
        Plugin* raw = p.get();
        plugins.push_back(std::move(p));
        call(*raw, "void load()");
        return raw;
    }

    // Hot reload: compile the file again; when it builds, the new module gets
    // the old one's globals, registers again under the same owner (what it
    // does not register again goes away), and the old module is dropped. A
    // file that does not build leaves the old code running.
    bool reload(Plugin& p) {
        std::error_code ec;
        p.mtime = fs::last_write_time(p.path, ec);
        asIScriptModule* fresh = nullptr;
        if (!compile(p, &fresh)) return false;
        rfas::copyGlobals(p.module, fresh);
        asIScriptModule* old = p.module;
        rfBeginOwnerReload(ui, p.owner);
        p.module = fresh;
        call(p, "void load()");
        rfEndOwnerReload(ui, p.owner);
        old->Discard();
        log("reloaded " + p.path);
        return true;
    }

    // Unload: unload(), then everything the plugin registered goes.
    void unload(Plugin& p) {
        call(p, "void unload()");
        rfDestroyOwner(ui, p.owner);
        p.module->Discard();
        for (size_t i = 0; i < plugins.size(); i++) {
            if (plugins[i].get() == &p) {
                plugins.erase(plugins.begin() + (long)i);
                break;
            }
        }
    }

    // Reload the plugins whose files changed.
    void watch() {
        for (size_t i = 0; i < plugins.size(); i++) {
            Plugin& p = *plugins[i];
            std::error_code ec;
            auto t = fs::last_write_time(p.path, ec);
            if (!ec && t != p.mtime) reload(p);
        }
    }

    // Call a function of a plugin by its declaration (nothing when the script
    // has none), with the plugin's owner current. A script error becomes a
    // diagnostic. Returns false when the script failed.
    bool call(Plugin& p, const char* decl, const std::function<void(asIScriptContext*)>& args = {},
              const std::function<void(asIScriptContext*)>& result = {}) {
        asIScriptFunction* fn = p.module->GetFunctionByDecl(decl);
        if (!fn) return true;
        Deadline deadline;
        RfOwner previous = 0;
        rfSetCurrentOwner(ui, p.owner, &previous);
        asIScriptContext* c = engine->RequestContext();
        bool ok = c->Prepare(fn) >= 0;
        if (ok && args) args(c);
        ok = ok && c->Execute() == asEXECUTION_FINISHED;
        if (ok && result) result(c);
        if (!ok) {
            std::string msg = p.name + ": " + rfas::describe(c);
            rfas::report(ui, p.owner, RF_SEVERITY_ERROR, msg);
            log("script error: " + msg);
        }
        engine->ReturnContext(c);
        rfSetCurrentOwner(ui, previous, nullptr);
        return ok;
    }

    // Give every action to every plugin's onAction.
    void dispatch() {
        RfAction a{};
        a.sType = RF_STRUCTURE_TYPE_ACTION;
        while (rfNextAction(ui, &a) == RF_SUCCESS) {
            std::string name(a.name ? a.name : "", a.nameLength);
            if (name == "host.watch") {
                watch();
                continue;
            }
            if (name == "host.quit") quit = true;
            for (size_t i = 0; i < plugins.size(); i++) {
                rfas::Holder holder;
                call(*plugins[i], "void onAction(const Action &in)", [&](asIScriptContext* c) { rfas::setArg(c, 0, a, holder); });
            }
        }
    }

    // A frame without a window: layout, then paint into a render target, so
    // that native widgets (and their scripts) paint too.
    void frame() {
        Deadline deadline;
        rfUpdate(ui, width, height);
        static const char kTarget[] = "host.frame";
        rfCreateTarget(ui, kTarget, sizeof kTarget - 1, (uint32_t)width, (uint32_t)height);
        rfRenderNodeToTarget(ui, kTarget, sizeof kTarget - 1, root, 1.0f, 0);
        dispatch();
    }

    void printDiagnostics() {
        RfDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
        while (rfNextDiagnostic(ui, &d) == RF_SUCCESS) {
            const char* sev = d.severity == RF_SEVERITY_ERROR ? "error" : d.severity == RF_SEVERITY_WARNING ? "warning" : "info";
            std::fprintf(stderr, "%s: %.*s\n", sev, (int)d.messageLength, d.message);
        }
    }

    void log(const std::string& line) {
        if (!quiet) std::printf("%s\n", line.c_str());
    }

private:
    Plugin* compiling_ = nullptr;
    unsigned moduleCount_ = 0;

    bool compile(Plugin& p, asIScriptModule** out) {
        bool ok = false;
        std::string code = readFile(p.path, &ok);
        if (!ok) {
            rfas::report(ui, p.owner, RF_SEVERITY_ERROR, "cannot read " + p.path);
            return false;
        }
        // a new module name each time: the old module runs until the new one
        // builds. The number counts over the whole host, so two plugins never
        // share a name (AngelScript would drop the first module silently).
        std::string name = p.name + "#" + std::to_string(++moduleCount_);
        asIScriptModule* m = engine->GetModule(name.c_str(), asGM_ALWAYS_CREATE);
        compiling_ = &p;
        int r = m->AddScriptSection(p.path.c_str(), code.data(), code.size());
        if (r >= 0) r = m->Build();
        compiling_ = nullptr;
        if (r < 0) {
            m->Discard();
            return false;
        }
        *out = m;
        return true;
    }

    // Compiler messages: errors and warnings become diagnostics with file and line.
    static void messageCallback(const asSMessageInfo* msg, void* param) {
        Host* h = static_cast<Host*>(param);
        if (msg->type == asMSGTYPE_INFORMATION) return;
        std::string text = std::string(msg->section) + ":" + std::to_string(msg->row) + ":" + std::to_string(msg->col) + ": " + msg->message;
        RfSeverity sev = msg->type == asMSGTYPE_ERROR ? RF_SEVERITY_ERROR : RF_SEVERITY_WARNING;
        if (h->ui) rfas::report(h->ui, h->compiling_ ? h->compiling_->owner : 0, sev, text);
        if (!h->quiet) std::fprintf(stderr, "%s: %s\n", sev == RF_SEVERITY_ERROR ? "error" : "warning", text.c_str());
    }

    static void scriptPrint(asIScriptGeneric* gen) {
        Host* h = static_cast<Host*>(gen->GetAuxiliary());
        h->log(*static_cast<const std::string*>(gen->GetArgAddress(0)));
    }
};

// ---- the headless test ----

struct Test {
    int failures = 0;
    void check(bool ok, const std::string& what) {
        std::printf("%s %s\n", ok ? "ok  " : "FAIL", what.c_str());
        if (!ok) failures++;
    }
};

static RfNode node(Host& h, const char* id) {
    RfNode n = 0;
    rfGetNodeById(h.ui, id, std::strlen(id), &n);
    return n;
}

static std::string text(Host& h, const char* id) {
    const char* p = nullptr;
    size_t n = 0;
    if (rfGetText(h.ui, node(h, id), &p, &n) < 0 || !p) return "";
    return std::string(p, n);
}

static std::string dump(Host& h) {
    const char* p = nullptr;
    size_t n = 0;
    rfDumpTree(h.ui, &p, &n);
    return p ? std::string(p, n) : "";
}

// A click at the middle of a node, then a frame (which gives the actions to the scripts).
static bool click(Host& h, const char* id) {
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    if (rfGetNodeBox(h.ui, node(h, id), &box) != RF_SUCCESS) return false;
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

static int globalInt(Plugin* p, const char* name) {
    if (!p) return -9999;
    int i = p->module->GetGlobalVarIndexByName(name);
    return i < 0 ? -9999 : *static_cast<int*>(p->module->GetAddressOfGlobalVar((asUINT)i));
}

// The error diagnostics waiting, joined by newlines.
static std::string errors(Host& h) {
    std::string out;
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    while (rfNextDiagnostic(h.ui, &d) == RF_SUCCESS)
        if (d.severity == RF_SEVERITY_ERROR) out += std::string(d.message, d.messageLength) + "\n";
    return out;
}

// Replace text in a file and give it a new time, as an editor would.
static bool edit(const std::string& path, const std::string& from, const std::string& to) {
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

// A node is laid out with a size (not hidden behind another tab).
static bool shown(Host& h, const char* id) {
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    return rfGetNodeBox(h.ui, node(h, id), &box) == RF_SUCCESS && box.screenBox.width > 1 && box.screenBox.height > 1;
}

// The computed color of a CSS property at the first node a selector finds.
static uint32_t colorAt(Host& h, const char* selector, const char* property) {
    RfNode n = 0;
    if (rfQuerySelector(h.ui, 0, selector, std::strlen(selector), &n) != RF_SUCCESS) return 0;
    RfValue v{};
    if (rfGetComputedValue(h.ui, n, rfIntern(h.ui, property, std::strlen(property)), &v) != RF_SUCCESS) return 0;
    return (uint32_t)v.integer;
}

static bool isInside(Host& h, RfNode n, RfNode ancestor) {
    for (int i = 0; n && i < 64; i++) {
        if (n == ancestor) return true;
        RfNode parent = 0;
        rfGetParent(h.ui, n, &parent);
        n = parent;
    }
    return false;
}

static std::string copyScript(const std::string& dir, const std::string& work, const char* name) {
    fs::create_directories(work);
    std::string to = work + "/" + name;
    fs::copy_file(dir + "/" + name, to, fs::copy_options::overwrite_existing);
    return to;
}

static void testHello(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- hello.as: a button and a counter, hot reload, script errors\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir, work, "hello.as");
    Plugin* p = h.load(path);
    t.check(p != nullptr, "hello.as loads");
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
    t.check(globalInt(h.plugins[0].get(), "count") == 2, "hot reload: the global count is 2");

    errors(h);
    click(h, "crash-button");
    std::string e = errors(h);
    t.check(e.find("hello.as:") != std::string::npos && e.find("rfSetProperty failed") != std::string::npos,
            "a script error becomes a diagnostic with file and line: " + e.substr(0, e.find('\n')));
    click(h, "count-button");
    t.check(text(h, "count-label") == "Clicks: 3", "the host goes on after the error");

    t.check(edit(path, "void show() {", "void show() { this does not build"), "break the script");
    h.watch();
    e = errors(h);
    t.check(e.find("hello.as:") != std::string::npos, "a build error is a diagnostic: " + e.substr(0, e.find('\n')));
    click(h, "count-button");
    t.check(text(h, "count-label") == "Clicks: 4", "the old code keeps running when the new one does not build");
}

static void testWidget(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- widget.as: a native widget class in script, a forced exception, reload\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir, work, "widget.as");
    Plugin* p = h.load(path);
    t.check(p != nullptr, "widget.as loads");
    if (!p) return;
    h.frame();
    h.frame();
    t.check(globalInt(h.plugins[0].get(), "totalPaints") >= 2, "the script widgets paint (" + std::to_string(globalInt(h.plugins[0].get(), "totalPaints")) + " paints)");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no errors so far" + (e.empty() ? std::string() : ": " + e));
    }
    click(h, "meter-a");
    t.check(globalInt(h.plugins[0].get(), "lastValue") == 4, "a click raises the level to 4 (an event, then an action)");
    t.check(text(h, "meter-status") == "Level: 4", "the app shows the level");

    // a script that keeps a Painter@ after paint gets an exception, not a crash
    {
        int caught = 0;
        h.call(*h.plugins[0], "bool staleHandleIsCaught()", {}, [&](asIScriptContext* c) { caught = c->GetReturnByte(); });
        t.check(caught == 1, "a callback handle used after its callback throws a script exception");
    }

    // the app makes the widget's paint throw
    RfValue on{};
    on.type = RF_VALUE_TYPE_BOOL;
    on.integer = 1;
    rfSetProperty(h.ui, node(h, "meter-a"), rfIntern(h.ui, "fail", 4), &on);
    h.frame();
    std::string e = errors(h);
    t.check(e.find("forced failure") != std::string::npos && e.find("widget.as:") != std::string::npos,
            "the script exception is a diagnostic: " + e.substr(0, e.find('\n')));
    click(h, "meter-a");
    t.check(globalInt(h.plugins[0].get(), "lastValue") == 4, "the failed widget gets no more callbacks");
    click(h, "meter-b");
    t.check(globalInt(h.plugins[0].get(), "lastValue") == 8, "the other meter still works");

    // fix the script: a reload registers the type again and the widget comes back with its state
    t.check(edit(path, "if (failing) throw(\"forced failure\");", "if (failing) color = 0xFFE04040;"), "fix the script");
    h.watch();
    h.frame();
    click(h, "meter-a");
    t.check(globalInt(h.plugins[0].get(), "lastValue") == 5, "after the reload meter-a works again and kept its level (4 + 1 = " +
                                                                  std::to_string(globalInt(h.plugins[0].get(), "lastValue")) + ")");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no new errors after the fix" + (e.empty() ? std::string() : ": " + e));
    }
}

static void testEditor(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- modeler.as + plugin.as: a dock editor, a plugin, unload and reload\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    Plugin* modeler = h.load(copyScript(dir, work, "modeler.as"));
    t.check(modeler != nullptr, "modeler.as loads");
    if (!modeler) return;
    h.frame();
    t.check(node(h, "dock") && node(h, "outliner") && node(h, "viewport") && node(h, "props"), "the dock has an outliner, a viewport and properties");
    std::string tree = dump(h);
    t.check(tree.find("Pillar") != std::string::npos, "the outliner lists the scene objects");
    t.check(globalInt(modeler, "viewportRenders") >= 1, "the viewport scene was set");
    h.call(*modeler, "void select(int)", [](asIScriptContext* c) { c->SetArgDWord(0, 1); });
    t.check(globalInt(modeler, "selected") == 1, "selecting an object");
    t.check(colorAt(h, "dock-tabs", "background-color") == 0xFF2F3238u, "the widgets' default skin is on (the dock's tab strip has its color)");
    t.check(shown(h, "props-panel") && shown(h, "outliner-panel"), "the modeler's panels show");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no errors in the modeler" + (e.empty() ? std::string() : ": " + e));
    }

    std::string pluginPath = copyScript(dir, work, "plugin.as");
    Plugin* plugin = h.load(pluginPath);
    t.check(plugin != nullptr, "plugin.as loads");
    if (!plugin) return;
    h.frame();
    RfNode panel = node(h, "lights-panel");
    t.check(panel && isInside(h, panel, node(h, "dock")), "the plugin's panel is docked in the editor");
    RfNode item = node(h, "lights-menu");
    t.check(item && isInside(h, item, node(h, "menu-view")), "the plugin's menu item is in the View menu");
    t.check(shown(h, "lights-panel") && shown(h, "props-panel") && shown(h, "outliner-panel") && shown(h, "viewport-panel"),
            "the plugin's panel is added next to the editor's panels, which all still show");
    h.frame(); // the grid fills on the plugin's one-shot timer
    h.frame();
    t.check(dump(h).find("Intensity") != std::string::npos, "the property grid shows the script type's fields");
    h.call(*plugin, "void setIntensity(float)", [](asIScriptContext* c) { c->SetArgFloat(0, 2.5f); });

    t.check(edit(pluginPath, "string name = \"Key light\";", "string name = \"Fill light\";"), "edit the plugin");
    h.watch();
    h.frame();
    t.check(node(h, "lights-panel") == panel && node(h, "lights-menu") == item, "hot reload keeps the panel and the menu item");
    t.check(globalInt(h.plugins[1].get(), "edits") == 1, "hot reload keeps the plugin's counter");

    h.unload(*h.plugins[1]);
    h.frame();
    t.check(!node(h, "lights-panel") && !node(h, "lights-menu"), "unloading removes the panel and the menu item");
    t.check(node(h, "dock") && node(h, "outliner"), "the editor stays");
    plugin = h.load(pluginPath);
    h.frame();
    t.check(plugin && node(h, "lights-panel") && isInside(h, node(h, "lights-panel"), node(h, "dock")), "loading it again docks the panel again");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no errors in the editor" + (e.empty() ? std::string() : ": " + e));
    }
}

static int runTest(const std::string& dir, const std::string& work) {
    Test t;
    testHello(t, dir, work);
    testWidget(t, dir, work);
    testEditor(t, dir, work);
    std::printf("%s: %d failed\n", t.failures ? "FAILED" : "PASSED", t.failures);
    return t.failures ? 1 : 0;
}

// ---- with a window ----

static RfBool32 RF_CALL windowFrame(void* user, RfApp app) {
    Host* h = static_cast<Host*>(user);
    g_deadline = Clock::now() + std::chrono::seconds(2);
    h->dispatch();
    h->printDiagnostics();
    RfAppEvent e{};
    e.sType = RF_STRUCTURE_TYPE_APP_EVENT;
    while (rfNextAppEvent(app, &e) == RF_SUCCESS) {
    }
    return h->quit ? 0 : 1;
}

static int runWindow(Host& h) {
    RfAppCreateInfo ai{};
    ai.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
    ai.apiVersion = RF_HEADER_VERSION;
    ai.name = "renderfi AngelScript host";
    ai.nameLength = std::strlen(ai.name);
    ai.id = "org.renderfi.angelscript";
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
    // wake up twice a second to look for changed scripts
    static const char kWatch[] = "host.watch";
    rfSetTimer(h.ui, kWatch, sizeof kWatch - 1, 500, 1);
    rfRun(app, windowFrame, &h);
    rfDestroyWindow(window);
    rfDestroyApp(app);
    return 0;
}

int main(int argc, char** argv) {
    std::vector<std::string> files;
    bool window = false;
    for (int i = 1; i < argc; i++) {
        std::string a = argv[i];
        if (a == "--test" && i + 1 < argc) {
            std::string work = std::getenv("RF_AS_WORK") ? std::getenv("RF_AS_WORK") : "out/angelscript/work";
            return runTest(argv[i + 1], work);
        }
        if (a == "--window")
            window = true;
        else
            files.push_back(a);
    }
    if (files.empty()) {
        std::fprintf(stderr, "usage: rf_as_host [--window] script.as...  |  rf_as_host --test DIR\n");
        return 2;
    }
    Host h;
    if (!h.init()) {
        std::fprintf(stderr, "cannot start: no context or the bindings did not register\n");
        return 1;
    }
    for (const std::string& f : files)
        if (!h.load(f)) std::fprintf(stderr, "cannot load %s\n", f.c_str());
    if (window) return runWindow(h);
    for (int i = 0; i < 3; i++) h.frame();
    std::printf("%s", dump(h).c_str());
    h.printDiagnostics();
    return 0;
}
