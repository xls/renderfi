// The AngelScript host for renderfi: a small C++ program that embeds
// AngelScript, gives scripts the renderfi C API through the bindings rf-gen
// generates (bindings/angelscript), and loads each script file as a plugin
// with its own owner, so that a plugin can be unloaded, and hot reloaded
// with its state kept. renderfi itself knows nothing about AngelScript.
//
// It is also the script host of markup (rfRegisterScriptHost): a
// <script type="text/angelscript"> section of a document or a component is
// built into a module of its own, actions call its functions by name, and
// the text can be changed while it runs (--live shows it in a code editor).
//
//   scripts/build_angelscript_example.sh             build it and run the test
//   out/angelscript/rf_as_host --window a.as b.as    a window; edit a script while it runs
//   out/angelscript/rf_as_host a.as b.as             headless: run, print the tree, exit
//   out/angelscript/rf_as_host --window --live examples/angelscript/live/counter.rfml
//                                                    a component's script in an editor, applied as you type
//   out/angelscript/rf_as_host --test DIR            the headless test of the scripts in DIR
//   out/angelscript/rf_as_host --plugins DIR a.as    native plugins (rfLoadPlugins) first: their
//                                                    functions are script functions (gaugeSetLevel)
//   out/angelscript/rf_as_host --language-server [--plugins DIR] [a.as ...]
//                                                    serve completion, hover docs and signature help
//                                                    for .as files on stdin and stdout (an editor starts it)
//   out/angelscript/rf_as_host --bench               what logic in AngelScript costs (to compare
//                                                    with rf_qjs_host --bench and Rust)
//   out/angelscript/rf_as_host --compile-scripts ASSETS OUT
//                                                    build the script sections of the markup in ASSETS
//                                                    ahead of time into OUT (rf-bundle pack --compile-scripts)
//
// The host is the reference for other script languages: the script host of
// markup (load, unload, reload, call), the compile stage (compile builds a
// section into a module on any thread; its bytecode is the artifact the
// cache keeps), and editor help (completion.cpp answers complete, hover and
// signature from the live engine).
//
// What a script may define (all optional):
//   void load()                       after every (re)load, with the plugin's owner current
//   void unload()                     before the plugin is unloaded (not before a reload)
//   void onAction(const Action &in)   every action of the UI (each plugin gets each action)
// What the host gives scripts: `Context@ ui`, `void print(const string &in)`,
// `throw(string)`, math (sin, sqrt, ...), and a box with id "host-main" to put
// their UI in.
//
// What a script section of markup may define (all optional):
//   void load()                       after every (re)load, before the markup around it is built
//   void unload()                     before the section is unloaded
//   void NAME(...)                    called for the action NAME (on-click="NAME"), in one of the forms
//                                       void NAME()                             void NAME(const Action &in)
//                                       void NAME(Node self)                    void NAME(Node self, const Action &in)
//                                     `self` is the component instance (null in a document's script)
//   void ready(const Action &in a)    a document's script: its tree is built, a.node is the root

#include <angelscript.h>
#include "completion.h"
#include "renderfi_as.h"
#include "scriptarray.h"
#include "scripthelper.h"
#include "scriptmath.h"
#include "scriptstdstring.h"

#include <cctype>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <functional>
#include <algorithm>
#include <atomic>
#include <map>
#include <memory>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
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

// A function of a native plugin, bound as a script function. The binding
// lives as long as the engine; `call` is NULL while no plugin has the
// function (it was unloaded), and a hot reload puts the new code in place.
struct PluginFunction {
    std::string name;
    std::vector<RfValueType> params;
    RfValueType result = RF_VALUE_TYPE_NULL;
    RfFunctionCallFn call = nullptr;
    RfContext ui = nullptr;
    // the config group of its declaration, removed when no script uses it
    std::string group;
};

// The script type of a value type of the registry (RfFunctionInfo).
static const char* scriptType(RfValueType t, bool param) {
    switch (t) {
    case RF_VALUE_TYPE_BOOL: return "bool";
    case RF_VALUE_TYPE_INT: return "int64";
    case RF_VALUE_TYPE_FLOAT: return "double";
    case RF_VALUE_TYPE_STRING: return param ? "const string &in" : nullptr;
    case RF_VALUE_TYPE_COLOR: return "uint";
    case RF_VALUE_TYPE_NODE: return "Node";
    case RF_VALUE_TYPE_NULL: return param ? nullptr : "void";
    default: return nullptr;
    }
}

// rfGaugeSetLevel -> gaugeSetLevel: the name a script calls.
static std::string scriptName(const std::string& c) {
    std::string n = c.compare(0, 2, "rf") == 0 ? c.substr(2) : c;
    if (!n.empty()) n[0] = (char)std::tolower((unsigned char)n[0]);
    return n;
}

// The call of every function of a native plugin from script: the arguments
// become RfValues, the result comes back, a negative result is a script
// exception with the text of rfGetLastError.
static void callPluginFunction(asIScriptGeneric* gen) {
    auto* f = static_cast<PluginFunction*>(gen->GetAuxiliary());
    asIScriptContext* c = asGetActiveContext();
    if (!f->call) {
        if (c) c->SetException((f->name + ": its plugin is not loaded").c_str());
        return;
    }
    std::vector<RfValue> args(f->params.size());
    for (size_t i = 0; i < f->params.size(); i++) {
        RfValue& v = args[i];
        v.type = f->params[i];
        switch (f->params[i]) {
        case RF_VALUE_TYPE_BOOL: v.integer = gen->GetArgByte((asUINT)i) != 0; break;
        case RF_VALUE_TYPE_INT: v.integer = (int64_t)gen->GetArgQWord((asUINT)i); break;
        case RF_VALUE_TYPE_FLOAT: v.number[0] = gen->GetArgDouble((asUINT)i); break;
        case RF_VALUE_TYPE_COLOR: v.integer = gen->GetArgDWord((asUINT)i); break;
        case RF_VALUE_TYPE_NODE: v.integer = (int64_t)*static_cast<RfNode*>(gen->GetArgObject((asUINT)i)); break;
        case RF_VALUE_TYPE_STRING: {
            auto* str = static_cast<std::string*>(gen->GetArgAddress((asUINT)i));
            v.string = str->data();
            v.stringLength = str->size();
            break;
        }
        default: break;
        }
    }
    RfValue out{};
    RfResult r = f->call(f->ui, args.data(), (uint32_t)args.size(), &out);
    if (r < 0) {
        const char* m = nullptr;
        size_t n = 0;
        rfGetLastError(f->ui, &m, &n);
        if (c) c->SetException((f->name + " failed: " + std::string(m ? m : "", n)).c_str());
        return;
    }
    switch (f->result) {
    case RF_VALUE_TYPE_BOOL: gen->SetReturnByte(out.integer != 0); break;
    case RF_VALUE_TYPE_INT: gen->SetReturnQWord((asQWORD)out.integer); break;
    case RF_VALUE_TYPE_FLOAT: gen->SetReturnDouble(out.number[0]); break;
    case RF_VALUE_TYPE_COLOR: gen->SetReturnDWord((asDWORD)out.integer); break;
    case RF_VALUE_TYPE_NODE: {
        RfNode node = (RfNode)out.integer;
        gen->SetReturnObject(&node);
        break;
    }
    default: break;
    }
}

// AngelScript bytecode in memory: what the compile stage saves and restores.
class ByteStream : public asIBinaryStream {
public:
    std::vector<uint8_t> data;
    size_t at = 0;
    int Write(const void* p, asUINT size) override {
        const uint8_t* b = static_cast<const uint8_t*>(p);
        data.insert(data.end(), b, b + size);
        return 0;
    }
    int Read(void* p, asUINT size) override {
        if (at + size > data.size()) return -1;
        std::memcpy(p, data.data() + at, size);
        at += size;
        return 0;
    }
};

// What the compile stage makes of a section: a built module. renderfi keeps
// it (and its bytecode, in the cache) until load or reload takes it.
struct BuiltSection {
    asIScriptModule* module = nullptr;
};

// The problems of a compile that runs on this thread (any thread): the
// engine's message callback writes them here instead of reporting them.
struct CompileSink {
    int firstLine = 1;
    std::vector<std::string> messages;
    std::vector<RfScriptDiagnostic> diags;
};
static thread_local CompileSink* t_sink = nullptr;

struct Plugin {
    std::string path;
    std::string name;
    asIScriptModule* module = nullptr;
    RfOwner owner = 0;
    fs::file_time_type mtime{};
};

// A script section of markup (<script type="text/angelscript">) that runs.
struct Section {
    RfScript id = 0;
    asIScriptModule* module = nullptr;
    // The file for messages (the .rfml file, or the src file).
    std::string name;
    // Lines of the module are lines of the file: the section's text starts
    // on line `firstLine` of it.
    int firstLine = 1;
};

static const char kScriptType[] = "text/angelscript";

class Host {
public:
    RfContext ui = nullptr;
    asIScriptEngine* engine = nullptr;
    RfNode root = 0;
    std::vector<std::unique_ptr<Plugin>> plugins;
    // The script sections of markup that run, by their handle.
    std::map<RfScript, Section> sections;
    // The functions of native plugins, bound as script functions, by name.
    std::map<std::string, std::unique_ptr<PluginFunction>> pluginFunctions;
    // The docs of names the host gives scripts, for editors.
    std::map<std::string, std::string> hostDocs;
    // One build at a time: AngelScript compiles one module at a time, and
    // the compile stage may run on a worker thread (defer, async).
    std::mutex compileLock;
    // Modules of artifacts that were never started, freed on the owner thread.
    std::mutex discardLock;
    std::vector<asIScriptModule*> toDiscard;
    std::thread::id ownerThread = std::this_thread::get_id();
    // How often the compile stage built a section from its text, and from bytecode.
    std::atomic<int> sourceBuilds{0}, cachedBuilds{0};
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

        // the compile stage may build on a worker thread
        asPrepareMultithread();
        engine = asCreateScriptEngine();
        engine->SetMessageCallback(asFUNCTION(messageCallback), this, asCALL_CDECL);
        // a build runs no script code (it may run on a worker thread): the
        // globals are made when the module starts (ResetGlobalVars)
        engine->SetEngineProperty(asEP_INIT_GLOBAL_VARS_AFTER_BUILD, false);
        engine->SetContextCallbacks(requestContext, returnContext, nullptr);
        RegisterStdString(engine);
        RegisterScriptArray(engine, true);
        RegisterScriptMath(engine);
        RegisterExceptionRoutines(engine);
        if (rfas::registerApi(engine) < 0) return false;
        engine->RegisterGlobalProperty("Context@ ui", &ui);
        rfas::setContext(engine, &ui); // Node methods act on `ui`
        engine->RegisterGlobalFunction("void print(const string &in)", asFUNCTION(scriptPrint), asCALL_GENERIC, this);
        hostDocs["ui"] = "The context of the host: the UI that scripts change. Its methods are the renderfi C API (rfSetProperty is ui.setProperty).";
        hostDocs["print"] = "Print a line on the host's output.";
        // the methods a native widget class may have, for editors
        size_t methodCount = 0;
        const rfas::WidgetMethod* methods = rfas::widgetMethods(&methodCount);
        std::vector<ascomplete::WidgetMethod> list;
        for (size_t i = 0; i < methodCount; i++) list.push_back({methods[i].name, methods[i].decl, methods[i].doc});
        ascomplete::setWidgetMethods(list);
        version_ = engineVersion();

        // region: register-script-host
        // the script host of markup: <script type="text/angelscript"> sections
        RfScriptHostInfo hi{};
        hi.sType = RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO;
        hi.types = kScriptType; // "text/angelscript"; several types are separated by spaces
        hi.typesLength = sizeof kScriptType - 1;
        hi.userData = this;
        hi.load = sectionLoad;     // build and start a section
        hi.unload = sectionUnload; // stop it and free its module
        hi.reload = sectionReload; // a new text: keep the state, or keep the old code
        hi.call = sectionCall;     // an action: call the script function of its name
        hi.extensions = "as";      // .as files: editors and the language server ask this host
        hi.extensionsLength = 2;
        hi.complete = assistComplete;   // a completion list (completion.cpp)
        hi.hover = assistHover;         // the doc of the thing at a place
        hi.signature = assistSignature; // the signature of the call around a place
        hi.compile = sectionCompile; // text -> a built module (any thread), or bytecode -> a module
        hi.free = artifactFree;      // a module that was never started
        hi.version = version_.data(); // the engine and the API: a part of the cache key
        hi.versionLength = version_.size();
        if (rfRegisterScriptHost(ui, &hi) < 0) return false;
        // endregion
        rfas::setErrorHook(errorHook, this);
        return true;
    }

    ~Host() {
        rfas::setErrorHook(nullptr, nullptr);
        // the script sections are unloaded while the engine is still there
        if (ui && engine) rfUnregisterScriptHost(ui, kScriptType, sizeof kScriptType - 1);
        // the nodes go first: their script objects are released by the
        // destroy callbacks, while the engine is still there
        if (ui) rfDestroyContext(ui);
        discardPending();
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

    // ---- native plugins (rfLoadPlugins) ----
    //
    // A native plugin adds widget types, providers and functions. Its widget
    // types are used by name in markup like built-in ones; its functions are
    // in the registry (rfEnumerateFunctions) with their argument types, and
    // the host binds each one as a global script function (rfGaugeSetLevel
    // is gaugeSetLevel). Load native plugins before the scripts that call
    // them: a script binds its calls when it is built.

    // region: native-plugins
    // Load the native plugins of a folder and bind their functions.
    int loadNativePlugins(const std::string& folder) {
        RfPluginLoadInfo info{};
        info.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
        info.path = folder.data();
        info.pathLength = folder.size();
        info.flags = RF_PLUGIN_LOAD_COPY_BIT; // they can be built again while the host runs
        uint32_t loaded = 0;
        if (rfLoadPlugins(ui, &info, &loaded) < 0) return -1;
        bindPluginFunctions();
        return (int)loaded;
    }

    // Hot reload a native plugin: its functions get the new code. Scripts
    // keep their bindings, so a function whose arguments did not change
    // goes on working without a rebuild of the script.
    bool reloadNativePlugin(const std::string& name) {
        bool ok = rfReloadPlugin(ui, name.data(), name.size()) >= 0;
        bindPluginFunctions();
        return ok;
    }

    // Unload a native plugin: its functions throw a script exception from
    // now on, and their declarations go once no script uses them.
    bool unloadNativePlugin(const std::string& name) {
        bool ok = rfUnloadPlugin(ui, name.data(), name.size()) == RF_SUCCESS;
        bindPluginFunctions();
        return ok;
    }

    // Bind the functions of the registry: new ones get a declaration in a
    // config group of their own, known ones get the code that is loaded
    // now, and the ones no plugin has any more get none.
    void bindPluginFunctions() {
        // (no build may run while the engine's functions change)
        std::lock_guard<std::mutex> lock(compileLock);
        for (auto& [name, f] : pluginFunctions) f->call = nullptr;
        uint32_t count = 0;
        rfEnumerateFunctions(ui, &count, nullptr);
        std::vector<RfFunctionInfo> infos(count);
        for (RfFunctionInfo& i : infos) i.sType = RF_STRUCTURE_TYPE_FUNCTION_INFO;
        if (count) rfEnumerateFunctions(ui, &count, infos.data());
        for (uint32_t k = 0; k < count; k++) {
            const RfFunctionInfo& info = infos[k];
            std::string name(info.name, info.nameLength);
            std::vector<RfValueType> params(info.pParamTypes, info.pParamTypes + info.paramCount);
            auto it = pluginFunctions.find(name);
            if (it != pluginFunctions.end() && it->second->params == params && it->second->result == info.resultType) {
                it->second->call = info.call; // the same declaration, the code loaded now
                continue;
            }
            if (it != pluginFunctions.end()) {
                // new arguments: the old declaration goes first, when no script uses it
                if (engine->RemoveConfigGroup(it->second->group.c_str()) < 0) {
                    rfas::report(ui, info.owner, RF_SEVERITY_WARNING, name + ": its arguments changed; build the scripts that call it again");
                    continue;
                }
                pluginFunctions.erase(it);
            }
            std::string decl = scriptType(info.resultType, false) ? scriptType(info.resultType, false) : "";
            decl += " " + scriptName(name) + "(";
            bool bindable = !decl.empty() && decl[0] != ' ';
            for (size_t p = 0; p < params.size(); p++) {
                const char* t = scriptType(params[p], true);
                if (!t) bindable = false;
                decl += (p ? ", " : "") + std::string(t ? t : "");
            }
            decl += ")";
            if (!bindable) continue;
            auto f = std::make_unique<PluginFunction>();
            f->name = name;
            f->params = params;
            f->result = info.resultType;
            f->call = info.call;
            f->ui = ui;
            f->group = "plugin-function:" + name;
            hostDocs[scriptName(name)] = std::string(info.doc ? info.doc : "", info.docLength);
            engine->BeginConfigGroup(f->group.c_str());
            int r = engine->RegisterGlobalFunction(decl.c_str(), asFUNCTION(callPluginFunction), asCALL_GENERIC, f.get());
            engine->EndConfigGroup();
            if (r < 0) {
                rfas::report(ui, info.owner, RF_SEVERITY_ERROR, name + ": cannot be bound as '" + decl + "'");
                engine->RemoveConfigGroup(f->group.c_str());
                continue;
            }
            pluginFunctions[name] = std::move(f);
        }
        // the declarations of functions that are gone, when no script uses them
        for (auto it = pluginFunctions.begin(); it != pluginFunctions.end();) {
            if (!it->second->call && engine->RemoveConfigGroup(it->second->group.c_str()) >= 0)
                it = pluginFunctions.erase(it);
            else
                ++it;
        }
    }
    // endregion

    // Call a function of a plugin by its declaration (nothing when the script
    // has none), with the plugin's owner current. A script error becomes a
    // diagnostic. Returns false when the script failed.
    bool call(Plugin& p, const char* decl, const std::function<void(asIScriptContext*)>& args = {},
              const std::function<void(asIScriptContext*)>& result = {}) {
        asIScriptFunction* fn = p.module->GetFunctionByDecl(decl);
        if (!fn) return true;
        RfOwner previous = 0;
        rfSetCurrentOwner(ui, p.owner, &previous);
        bool ok = execute(fn, args, result, [&](asIScriptContext* c) {
            std::string msg = p.name + ": " + rfas::describe(c);
            rfas::report(ui, p.owner, RF_SEVERITY_ERROR, msg);
            log("script error: " + msg);
        });
        rfSetCurrentOwner(ui, previous, nullptr);
        return ok;
    }

    // Run a script function to its end. `failed` gets the context when the
    // script threw or ran too long.
    bool execute(asIScriptFunction* fn, const std::function<void(asIScriptContext*)>& args, const std::function<void(asIScriptContext*)>& result,
                 const std::function<void(asIScriptContext*)>& failed) {
        Deadline deadline;
        asIScriptContext* c = engine->RequestContext();
        bool ok = c->Prepare(fn) >= 0;
        if (ok && args) args(c);
        ok = ok && c->Execute() == asEXECUTION_FINISHED;
        if (ok && result) result(c);
        if (!ok && failed) failed(c);
        engine->ReturnContext(c);
        return ok;
    }

    // ---- script sections of markup (rfRegisterScriptHost) ----
    //
    // renderfi keeps each <script type="text/angelscript"> and calls these
    // four functions. The section's owner is current during each call, so
    // what the script registers belongs to its section.

    Section* section(RfScript id) {
        auto it = sections.find(id);
        return it == sections.end() ? nullptr : &it->second;
    }

    // Report a problem of a section with its line in the file. renderfi
    // wants the line inside the section's text, and adds the file itself.
    void reportSection(const Section& s, RfSeverity severity, int fileLine, int column, const std::string& message, RfNode about = 0) {
        RfScriptDiagnostic d{};
        d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
        d.severity = severity;
        d.line = fileLine >= s.firstLine ? (uint32_t)(fileLine - s.firstLine + 1) : 0;
        d.column = column > 0 ? (uint32_t)column : 0;
        d.node = about;
        d.message = message.data();
        d.messageLength = message.size();
        rfReportScriptDiagnostic(ui, s.id, &d);
        if (!quiet) std::fprintf(stderr, "%s: %s:%d: %s\n", severity == RF_SEVERITY_ERROR ? "error" : "warning", s.name.c_str(), fileLine, message.c_str());
    }

    // A script exception (or a script that ran too long) in code of a section.
    void reportFailure(const Section& s, asIScriptContext* c, RfNode about = 0) {
        if (c->GetState() != asEXECUTION_EXCEPTION) {
            reportSection(s, RF_SEVERITY_ERROR, 0, 0, rfas::describe(c), about);
            return;
        }
        int column = 0;
        int line = c->GetExceptionLineNumber(&column, nullptr);
        std::string what = c->GetExceptionString() ? c->GetExceptionString() : "exception";
        if (asIScriptFunction* f = c->GetExceptionFunction()) what += std::string(" (in ") + f->GetDeclaration() + ")";
        reportSection(s, RF_SEVERITY_ERROR, line, column, what, about);
    }

    // Build the text of a section into a new module. Compiler messages
    // become diagnostics of the section.
    asIScriptModule* buildSection(const RfScriptInfo& info, Section& s) {
        s.id = info.script;
        s.name = info.fileLength ? std::string(info.file, info.fileLength) : "script";
        s.firstLine = (int)info.line;
        // the artifact of the compile stage: the module is built already
        if (info.artifact) {
            BuiltSection* b = static_cast<BuiltSection*>(info.artifact);
            asIScriptModule* m = b->module;
            delete b;
            if (m->ResetGlobalVars(nullptr) < 0) {
                m->Discard();
                return nullptr;
            }
            return m;
        }
        std::string name = "section" + std::to_string(info.script) + "#" + std::to_string(++moduleCount_);
        asIScriptModule* m = engine->GetModule(name.c_str(), asGM_ALWAYS_CREATE);
        int r = 0;
        {
            std::lock_guard<std::mutex> lock(compileLock);
            compilingSection_ = &s;
            // the line offset makes the module's lines the lines of the file
            r = m->AddScriptSection(s.name.c_str(), info.source, info.sourceLength, s.firstLine - 1);
            if (r >= 0) r = m->Build();
            compilingSection_ = nullptr;
        }
        if (r >= 0) r = m->ResetGlobalVars(nullptr);
        if (r < 0) {
            m->Discard();
            return nullptr;
        }
        return m;
    }

    // Call `void NAME()` of a section, if it has one.
    void callSection(Section& s, const char* decl) {
        asIScriptFunction* fn = s.module->GetFunctionByDecl(decl);
        if (!fn) return;
        RfScript id = s.id;
        execute(fn, {}, {}, [&](asIScriptContext* c) {
            if (Section* now = section(id)) reportFailure(*now, c);
        });
    }

    // ---- the compile stage (RfScriptHostInfo.compile) ----
    //
    // A section is built into a module apart from being started: on a worker
    // thread for <script defer> and <script async>, from the cache when
    // renderfi has its bytecode (RF_SCRIPT_COMPILE_CACHED). load and reload
    // get the module in RfScriptInfo.artifact and only start it. A build runs
    // no script code (the globals are made when it starts), so it touches
    // nothing that runs.

    // The version of what a build depends on: AngelScript, the C API, and
    // the functions the engine has now. Old bytecode that does not fit fails
    // to load and is built again.
    std::string engineVersion() {
        uint64_t hash = 1469598103934665603ull;
        auto eat = [&](const std::string& t) {
            for (unsigned char c : t) hash = (hash ^ c) * 1099511628211ull;
        };
        for (asUINT i = 0; i < engine->GetGlobalFunctionCount(); i++) eat(engine->GetGlobalFunctionByIndex(i)->GetDeclaration(true, true));
        for (asUINT i = 0; i < engine->GetObjectTypeCount(); i++) {
            asITypeInfo* t = engine->GetObjectTypeByIndex(i);
            eat(t->GetName());
            for (asUINT k = 0; k < t->GetMethodCount(); k++) eat(t->GetMethodByIndex(k)->GetDeclaration());
        }
        char hex[17];
        std::snprintf(hex, sizeof hex, "%016llx", (unsigned long long)hash);
        return std::string("angelscript ") + ANGELSCRIPT_VERSION_STRING + " rfapi " + std::to_string(RF_HEADER_VERSION) + " " + hex;
    }

    // region: compile-stage
    static RfResult RF_CALL sectionCompile(void* user, const RfScriptCompileInfo* info, RfScriptArtifact* out) {
        Host* h = static_cast<Host*>(user);
        // what is handed out stays valid until the next compile on this thread
        static thread_local std::vector<uint8_t> bytes;
        static thread_local CompileSink sink;
        sink = CompileSink{};
        sink.firstLine = (int)info->line;
        std::string file = info->fileLength ? std::string(info->file, info->fileLength) : "script";
        std::string name = "section" + std::to_string(info->script) + "#" + std::to_string(++h->moduleCount_);
        int r = 0;
        asIScriptModule* m = nullptr;
        {
            std::lock_guard<std::mutex> lock(h->compileLock);
            m = h->engine->GetModule(name.c_str(), asGM_ALWAYS_CREATE);
            t_sink = &sink;
            (info->mode == RF_SCRIPT_COMPILE_CACHED ? h->cachedBuilds : h->sourceBuilds)++;
            if (info->mode == RF_SCRIPT_COMPILE_CACHED) {
                ByteStream in;
                in.data.assign(info->pCached, info->pCached + info->cachedSize);
                r = m->LoadByteCode(&in);
            } else {
                // the line offset makes the module's lines the lines of the file
                r = m->AddScriptSection(file.c_str(), info->source, info->sourceLength, (int)info->line - 1);
                if (r >= 0) r = m->Build();
            }
            t_sink = nullptr;
            if (r >= 0 && info->mode == RF_SCRIPT_COMPILE_SOURCE) {
                ByteStream o;
                if (m->SaveByteCode(&o) >= 0) bytes = std::move(o.data);
                else bytes.clear();
            }
            if (r < 0) m->Discard();
        }
        // a thread of renderfi that only compiled: AngelScript's data of it goes
        if (std::this_thread::get_id() != h->ownerThread) asThreadCleanup();
        if (r < 0) {
            for (size_t i = 0; i < sink.diags.size(); i++) {
                sink.diags[i].message = sink.messages[i].data();
                sink.diags[i].messageLength = sink.messages[i].size();
            }
            out->pDiagnostics = sink.diags.data();
            out->diagnosticCount = (uint32_t)sink.diags.size();
            return RF_ERROR_PARSE;
        }
        if (info->mode == RF_SCRIPT_COMPILE_SOURCE && !bytes.empty()) {
            out->pData = bytes.data();
            out->dataSize = bytes.size();
        }
        out->artifact = new BuiltSection{m};
        return RF_SUCCESS;
    }

    // A module that was never started (it may come on any thread): it is
    // discarded on the owner thread, at the next load or when the host ends.
    static void RF_CALL artifactFree(void* user, void* artifact) {
        Host* h = static_cast<Host*>(user);
        BuiltSection* b = static_cast<BuiltSection*>(artifact);
        std::lock_guard<std::mutex> lock(h->discardLock);
        h->toDiscard.push_back(b->module);
        delete b;
    }
    // endregion

    void discardPending() {
        std::vector<asIScriptModule*> gone;
        {
            std::lock_guard<std::mutex> lock(discardLock);
            gone.swap(toDiscard);
        }
        for (asIScriptModule* m : gone) m->Discard();
    }

    // ---- editor help (RfScriptHostInfo.complete, hover, signature) ----

    // What there is besides the text: the engine, the module of the code
    // (a section, or a plugin file), and the docs.
    ascomplete::Scope scopeOf(const RfScriptQuery& q) {
        ascomplete::Scope scope;
        scope.engine = engine;
        if (q.script) {
            if (Section* s = section(q.script)) scope.module = s->module;
        } else if (q.fileLength) {
            std::string file(q.file, q.fileLength);
            std::error_code ec;
            for (auto& p : plugins)
                if (p->path == file || fs::equivalent(p->path, file, ec)) scope.module = p->module;
        }
        scope.doc = [this](const std::string& key) -> const char* {
            auto it = hostDocs.find(key);
            if (it != hostDocs.end()) return it->second.c_str();
            return rfas::doc(key);
        };
        return scope;
    }

    static RfScriptItemKind itemKind(ascomplete::Kind k) {
        switch (k) {
        case ascomplete::Kind::Keyword: return RF_SCRIPT_ITEM_KEYWORD;
        case ascomplete::Kind::Function: return RF_SCRIPT_ITEM_FUNCTION;
        case ascomplete::Kind::Method: return RF_SCRIPT_ITEM_METHOD;
        case ascomplete::Kind::Field: return RF_SCRIPT_ITEM_FIELD;
        case ascomplete::Kind::Property: return RF_SCRIPT_ITEM_PROPERTY;
        case ascomplete::Kind::Variable: return RF_SCRIPT_ITEM_VARIABLE;
        case ascomplete::Kind::Type: return RF_SCRIPT_ITEM_TYPE;
        case ascomplete::Kind::Interface: return RF_SCRIPT_ITEM_INTERFACE;
        case ascomplete::Kind::Enum: return RF_SCRIPT_ITEM_ENUM;
        case ascomplete::Kind::EnumMember: return RF_SCRIPT_ITEM_ENUM_MEMBER;
        case ascomplete::Kind::Constant: return RF_SCRIPT_ITEM_CONSTANT;
        case ascomplete::Kind::Namespace: return RF_SCRIPT_ITEM_NAMESPACE;
        case ascomplete::Kind::Snippet: return RF_SCRIPT_ITEM_SNIPPET;
        default: return RF_SCRIPT_ITEM_TEXT;
        }
    }

    static RfScriptAnswer answer(RfScriptAnswerKind kind) {
        RfScriptAnswer a{};
        a.sType = RF_STRUCTURE_TYPE_SCRIPT_ANSWER;
        a.kind = kind;
        return a;
    }

    // region: editor-help
    static RfResult RF_CALL assistComplete(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        std::string text(q->text, q->textLength);
        ascomplete::List list = ascomplete::complete(h->scopeOf(*q), text, q->offset, (char)q->trigger);
        for (const ascomplete::Item& i : list.items) {
            RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_ITEM);
            a.itemKind = itemKind(i.kind);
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

    static RfResult RF_CALL assistHover(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        ascomplete::Hover hv;
        if (!ascomplete::hover(h->scopeOf(*q), std::string(q->text, q->textLength), q->offset, hv)) return RF_EMPTY;
        RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_HOVER);
        a.doc = hv.text.data();
        a.docLength = hv.text.size();
        a.start = hv.start;
        a.end = hv.end;
        return rfAnswerScriptQuery(h->ui, &a);
    }

    static RfResult RF_CALL assistSignature(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        ascomplete::Signature sig;
        if (!ascomplete::signature(h->scopeOf(*q), std::string(q->text, q->textLength), q->offset, sig)) return RF_EMPTY;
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

    // ---- the checklist of native widgets on script widgets ----
    //
    // rfCheckNativeWidgets runs widget types through the rules of the engine
    // (focus, Tab, disabled, user-select, copy, the cursor, screen readers)
    // in new contexts. Its setup registers the types there: the host runs
    // the section's load() again with `ui` set to the new context, so the
    // classes register as they do in the app. `ui` stays the new context
    // while the check drives the widget (its methods use `ui` too), and is
    // the app's again when rfCheckNativeWidgets returns. Each problem
    // becomes a warning of the section at the line of the callback the rule
    // is about.

    struct CheckRun {
        Host* host;
        asIScriptFunction* load;
    };

    static RfResult RF_CALL checkSetup(void* user, RfContext fresh) {
        CheckRun* run = static_cast<CheckRun*>(user);
        Host* h = run->host;
        h->ui = fresh; // what scripts see as `ui` (checkSection puts the app's back)
        h->execute(run->load, {}, {}, {});
        return RF_SUCCESS;
    }

    // The method a rule is about, for the line of its problem.
    static const char* methodOf(RfWidgetRule rule) {
        switch (rule) {
        case RF_WIDGET_RULE_SCREEN_READER: return "access";
        case RF_WIDGET_RULE_TAB:
        case RF_WIDGET_RULE_TAB_OUT:
        case RF_WIDGET_RULE_DISABLED: return "event";
        case RF_WIDGET_RULE_FOCUS_RING: return "paint";
        case RF_WIDGET_RULE_CURSOR: return "cursor";
        default: return "";
        }
    }

    static const char* ruleName(RfWidgetRule rule) {
        switch (rule) {
        case RF_WIDGET_RULE_SCREEN_READER: return "screen reader";
        case RF_WIDGET_RULE_TAB: return "Tab";
        case RF_WIDGET_RULE_TAB_OUT: return "Tab out";
        case RF_WIDGET_RULE_FOCUS_RING: return "focus ring";
        case RF_WIDGET_RULE_DISABLED: return "disabled";
        case RF_WIDGET_RULE_USER_SELECT: return "user-select";
        case RF_WIDGET_RULE_COPY: return "copy";
        case RF_WIDGET_RULE_CURSOR: return "cursor";
        default: return "check";
        }
    }

    // The node type a widget class is registered as: in
    // `ui.registerWidget(info, "Class")`, the `info.name = "..."` before it.
    static std::string typeOfClass(const std::string& text, const std::string& cls) {
        size_t at = 0;
        while ((at = text.find("registerWidget(", at)) != std::string::npos) {
            size_t close = text.find(')', at);
            std::string call = text.substr(at + 15, close == std::string::npos ? std::string::npos : close - at - 15);
            at += 15;
            size_t comma = call.find(',');
            if (comma == std::string::npos || call.find("\"" + cls + "\"", comma) == std::string::npos) continue;
            std::string var = call.substr(0, comma);
            var.erase(std::remove_if(var.begin(), var.end(), [](char c) { return std::isspace((unsigned char)c); }), var.end());
            std::string assign = var + ".name = \"";
            size_t name = text.rfind(assign, at);
            if (name == std::string::npos) continue;
            size_t start = name + assign.size(), end = text.find('"', start);
            return text.substr(start, end - start);
        }
        return "";
    }

    // region: checklist
    // Run the checklist on the widget classes of a section; their problems
    // become warnings of the section at the lines of the class. Returns how
    // many problems there are.
    int checkSection(RfScript id) {
        Section* s = section(id);
        if (!s) return 0;
        RfScriptInfo info{};
        if (rfGetScriptInfo(ui, id, &info) != RF_SUCCESS) return 0;
        std::string text(info.source, info.sourceLength);
        std::vector<ascomplete::WidgetClass> classes = ascomplete::widgetClasses(text);
        asIScriptFunction* load = s->module->GetFunctionByDecl("void load()");
        if (classes.empty() || !load) return 0;
        // the types of the classes: only they are checked
        std::string types;
        for (const ascomplete::WidgetClass& c : classes) {
            std::string t = typeOfClass(text, c.name);
            if (!t.empty()) types += (types.empty() ? "" : " ") + t;
        }
        if (types.empty()) return 0;
        CheckRun run{this, load};
        RfWidgetCheckInfo ci{};
        ci.sType = RF_STRUCTURE_TYPE_WIDGET_CHECK_INFO;
        ci.setup = checkSetup;
        ci.userData = &run;
        ci.types = types.data();
        ci.typesLength = types.size();
        uint32_t count = 0;
        RfContext app = ui;
        RfResult r = rfCheckNativeWidgets(app, &ci, &count, nullptr);
        ui = app;
        if (r < 0) return 0;
        std::vector<RfWidgetProblem> problems(count);
        if (count) rfCheckNativeWidgets(ui, &ci, &count, problems.data());
        for (uint32_t i = 0; i < count; i++) {
            std::string type(problems[i].type, problems[i].typeLength);
            // the class of the type, and the line of the callback the rule is about
            const ascomplete::WidgetClass* cls = &classes[0];
            for (const ascomplete::WidgetClass& c : classes)
                if (typeOfClass(text, c.name) == type) cls = &c;
            int line = cls->line;
            std::string method = methodOf(problems[i].rule);
            for (auto& m : cls->methods)
                if (m.first == method) line = m.second;
            std::string message = "the checklist of native widgets: <" + type + "> (class " + cls->name + ") breaks the " + ruleName(problems[i].rule) +
                                  " rule: " + std::string(problems[i].message, problems[i].messageLength);
            RfScriptDiagnostic d{};
            d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
            d.severity = RF_SEVERITY_WARNING;
            d.line = (uint32_t)line;
            d.message = message.data();
            d.messageLength = message.size();
            rfReportScriptDiagnostic(ui, id, &d);
        }
        return (int)count;
    }
    // endregion

    // region: script-host-callbacks
    static RfResult RF_CALL sectionLoad(void* user, const RfScriptInfo* info) {
        Host* h = static_cast<Host*>(user);
        h->discardPending();
        Section s;
        s.module = h->buildSection(*info, s);
        // (when it does not build, the messages are reported, and renderfi
        // keeps the section: a reload with a text that builds loads it)
        if (!s.module) return RF_ERROR_PARSE;
        h->sections[s.id] = s;
        h->callSection(h->sections[s.id], "void load()");
        return RF_SUCCESS;
    }

    static void RF_CALL sectionUnload(void* user, const RfScriptInfo* info) {
        Host* h = static_cast<Host*>(user);
        Section* s = h->section(info->script);
        if (!s) return;
        h->callSection(*s, "void unload()");
        s->module->Discard();
        h->sections.erase(info->script);
    }

    // A new text for a running section: build it; when it builds, the new
    // module gets the old one's globals and runs load() again. renderfi
    // calls this between rfBeginOwnerReload and rfEndOwnerReload, so what
    // load() does not register again goes away. When it does not build,
    // the old module keeps running.
    static RfResult RF_CALL sectionReload(void* user, const RfScriptInfo* info, const char*, size_t) {
        Host* h = static_cast<Host*>(user);
        Section* old = h->section(info->script);
        if (!old) return sectionLoad(user, info);
        Section fresh;
        fresh.module = h->buildSection(*info, fresh);
        if (!fresh.module) return RF_ERROR_PARSE;
        rfas::copyGlobals(old->module, fresh.module);
        asIScriptModule* before = old->module;
        *old = fresh;
        h->callSection(*old, "void load()");
        before->Discard();
        h->log("reloaded " + fresh.name);
        return RF_SUCCESS;
    }

    // An action for a section: call the script function of its name.
    static RfResult RF_CALL sectionCall(void* user, const RfScriptInfo* info, RfNode instance, const RfAction* action) {
        Host* h = static_cast<Host*>(user);
        Section* s = h->section(info->script);
        if (!s) return RF_EMPTY;
        std::string name(action->name ? action->name : "", action->nameLength);
        asIScriptFunction* fn = s->module->GetFunctionByName(name.c_str());
        if (!fn) return RF_EMPTY;
        // void f(), void f(const Action &in), void f(Node), void f(Node, const Action &in)
        int nodeType = h->engine->GetTypeIdByDecl("Node");
        int actionType = h->engine->GetTypeIdByDecl("Action");
        asUINT count = fn->GetParamCount();
        int types[2] = {0, 0};
        for (asUINT i = 0; i < count && i < 2; i++) fn->GetParam(i, &types[i]);
        bool fits = count == 0 || (count == 1 && (types[0] == nodeType || types[0] == actionType)) || (count == 2 && types[0] == nodeType && types[1] == actionType);
        RfScript id = s->id;
        if (!fits) {
            h->reportSection(*s, RF_SEVERITY_ERROR, 0, 0,
                             "the action '" + name + "' cannot call " + fn->GetDeclaration() + ": write it as void " + name + "(), (const Action &in), (Node self) or (Node self, const Action &in)");
            return RF_SUCCESS;
        }
        rfas::Holder holder;
        h->execute(
            fn,
            [&](asIScriptContext* c) {
                for (asUINT i = 0; i < count; i++) {
                    if (types[i] == nodeType)
                        c->SetArgObject(i, &instance);
                    else
                        rfas::setArg(c, i, *action, holder);
                }
            },
            {},
            [&](asIScriptContext* c) {
                if (Section* now = h->section(id)) h->reportFailure(*now, c, action->node);
            });
        return RF_SUCCESS;
    }
    // endregion

    // A script callback of the bindings failed (a method of a script widget,
    // a callback function): when the code is a section's, report it there
    // with its line. The bindings then stop that widget only (rfWidgetFail).
    static void errorHook(asIScriptContext* failed, RfContext, void* user) {
        Host* h = static_cast<Host*>(user);
        asIScriptFunction* f = failed->GetState() == asEXECUTION_EXCEPTION ? failed->GetExceptionFunction() : failed->GetFunction();
        asIScriptModule* module = f ? f->GetModule() : nullptr;
        if (!module) return;
        for (auto& it : h->sections) {
            if (it.second.module == module) {
                h->reportFailure(it.second, failed);
                return;
            }
        }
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
            if (name == "live.edit") {
                liveEdited();
                continue;
            }
            if (name == "live.apply") {
                liveApply();
                continue;
            }
            for (size_t i = 0; i < plugins.size(); i++) {
                rfas::Holder holder;
                call(*plugins[i], "void onAction(const Action &in)", [&](asIScriptContext* c) { rfas::setArg(c, 0, a, holder); });
            }
        }
        liveSync();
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

    // ---- the live-script demo (--live FILE.rfml) ----
    //
    // A code editor shows the script section of a component next to
    // instances of the component. A change is applied with rfReloadScript
    // when the user stops typing for a moment. Problems of the script
    // (compiler errors, errors while it runs) show in the editor.

    struct Problem {
        int line = 0; // in the script text, from 1 (0: not known)
        int column = 0;
        RfSeverity severity = RF_SEVERITY_ERROR;
        std::string message;
    };

    RfScript liveScript = 0;
    RfNode liveEditor = 0;
    // How often a text of the editor was applied.
    int liveApplied = 0;
    // The problems the editor shows now.
    std::vector<Problem> liveProblems;
    // The pause after the last key before the text is applied.
    static constexpr uint32_t kLiveDelayMs = 250;

    // Load the components file, show its component twice, and put the
    // script of the component into the editor.
    bool openLive(const std::string& path) {
        fs::path file(path);
        std::string dir = file.parent_path().empty() ? "." : file.parent_path().string();
        std::string name = file.filename().string();
        if (rfCodeEditorRegister(ui) < 0) return false;
        // the file is an asset: renderfi watches it and loads it again when it changes
        if (rfSetAssetDirectory(ui, dir.data(), dir.size()) < 0 || rfLoadComponentsFile(ui, name.data(), name.size()) < 0) {
            const char* why = nullptr;
            size_t n = 0;
            rfGetLastError(ui, &why, &n);
            std::fprintf(stderr, "cannot load %s: %.*s\n", path.c_str(), (int)n, why ? why : "");
            return false;
        }
        static const char kLive[] = R"(
<box id="live" style="flex-direction: row; flex-grow: 1; gap: 12; padding: 12">
  <box id="live-preview" style="flex-direction: column; gap: 12; width: 300">
    <text style="font-size: 16">Live script</text>
    <text style="white-space: normal">Two instances of one component: the second starts at 5 and counts by 2. Its script is on the right: change it, and it is applied when you stop typing.</text>
    <live-counter id="counter-a"/>
    <live-counter id="counter-b" count="5" step="2"/>
    <text id="live-status" style="white-space: normal"/>
  </box>
  <code-editor id="live-editor" language="cpp" on-change="live.edit" on-request="live.edit" style="flex-grow: 1"/>
</box>)";
        RfNode panel = 0;
        if (rfLoadMarkup(ui, kLive, sizeof kLive - 1, &panel) < 0) return false;
        RfNode main = 0;
        rfGetNodeById(ui, "host-main", 9, &main);
        rfAppendChild(ui, main, panel);
        rfGetNodeById(ui, "live-editor", 11, &liveEditor);
        // the script the editor shows: the first one that belongs to a component
        uint32_t count = 0;
        rfEnumerateScripts(ui, &count, nullptr);
        std::vector<RfScript> ids(count);
        rfEnumerateScripts(ui, &count, ids.data());
        for (uint32_t i = 0; i < count && !liveScript; i++) {
            RfScriptInfo info{};
            if (rfGetScriptInfo(ui, ids[i], &info) == RF_SUCCESS && info.component) liveScript = ids[i];
        }
        liveSync();
        // region: attach-editor
        // the editor asks this host: completion, the doc beside the list and
        // on hover, signature help (rfCodeEditorNextEvent answers them)
        RfCodeEditorScriptInfo attach{};
        attach.sType = RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO;
        attach.script = liveScript;
        rfCodeEditorAttachScript(ui, liveEditor, &attach);
        // endregion
        // the checklist on the widget classes of the script: warnings at their lines
        checkSection(liveScript);
        liveShowProblems();
        return liveScript != 0 && liveEditor != 0;
    }

    std::string liveText() {
        const char* p = nullptr;
        size_t n = 0;
        if (rfCodeEditorGetText(ui, liveEditor, &p, &n) < 0 || !p) return "";
        return std::string(p, n);
    }

    // The editor's text changed (its on-change action): start the pause
    // again. A timer of the same name replaces the one that runs.
    void liveEdited() {
        RfCodeEvent e{};
        e.sType = RF_STRUCTURE_TYPE_CODE_EVENT;
        bool changed = false;
        while (rfCodeEditorNextEvent(ui, liveEditor, &e) == RF_SUCCESS) changed = changed || e.type == RF_CODE_EVENT_CHANGE || e.type == RF_CODE_EVENT_RESYNC;
        // (a text the host put there itself is not a change to apply)
        if (changed && liveText() != liveSource_) livePause();
    }

    void livePause() {
        static const char kApply[] = "live.apply";
        rfSetTimer(ui, kApply, sizeof kApply - 1, kLiveDelayMs, 0);
    }

    // The pause is over: give the editor's text to the script section.
    // When it does not build, renderfi keeps the old code running.
    void liveApply() {
        std::string code = liveText();
        liveSource_ = code;
        RfResult r = rfReloadScript(ui, liveScript, code.data(), code.size());
        // the widget classes of a text that builds: the checklist, as warnings at their lines
        if (r >= 0) checkSection(liveScript);
        liveApplied++;
        liveShowProblems();
        if (r >= 0) log("applied the script");
    }

    // Every frame: the section's text changed without the editor (the
    // .rfml file was saved by another program): show the new text. And
    // show problems that came up while the script ran.
    void liveSync() {
        if (!liveScript) return;
        RfScriptInfo info{};
        if (rfGetScriptInfo(ui, liveScript, &info) != RF_SUCCESS) return;
        if (liveSource_.size() != info.sourceLength || std::memcmp(liveSource_.data(), info.source, info.sourceLength) != 0) {
            liveSource_.assign(info.source, info.sourceLength);
            rfCodeEditorSetText(ui, liveEditor, liveSource_.data(), liveSource_.size());
            liveShown_ = "?";
        }
        liveShowProblems();
    }

    // Put the section's diagnostics into the editor: a squiggle under the
    // line (the message shows when the pointer rests on it) and a red dot
    // in the gutter.
    void liveShowProblems() {
        uint32_t count = 0;
        rfGetScriptDiagnostics(ui, liveScript, &count, nullptr);
        std::vector<RfScriptDiagnostic> raw(count);
        if (count) rfGetScriptDiagnostics(ui, liveScript, &count, raw.data());
        std::vector<Problem> problems;
        std::string signature;
        for (uint32_t i = 0; i < count; i++) {
            Problem p{(int)raw[i].line, (int)raw[i].column, raw[i].severity, std::string(raw[i].message, raw[i].messageLength)};
            signature += std::to_string(p.line) + ":" + p.message + "\n";
            problems.push_back(std::move(p));
        }
        if (signature == liveShown_) return;
        liveShown_ = signature;
        liveProblems = problems;
        // the lines of the text, for the ends of the squiggles
        std::string code = liveText();
        std::vector<size_t> lengths;
        for (size_t at = 0;;) {
            size_t end = code.find('\n', at);
            lengths.push_back((end == std::string::npos ? code.size() : end) - at);
            if (end == std::string::npos) break;
            at = end + 1;
        }
        std::vector<RfCodeDiagnostic> marks;
        std::vector<RfCodeMarker> dots;
        static const char kSource[] = "script";
        for (const Problem& p : liveProblems) {
            if (p.line < 1 || (size_t)p.line > lengths.size()) continue;
            RfCodeDiagnostic d{};
            d.sType = RF_STRUCTURE_TYPE_CODE_DIAGNOSTIC;
            d.start.line = d.end.line = (uint32_t)p.line - 1;
            d.start.column = 0;
            d.end.column = (uint32_t)lengths[(size_t)p.line - 1];
            d.severity = p.severity == RF_SEVERITY_ERROR ? RF_CODE_SEVERITY_ERROR : p.severity == RF_SEVERITY_WARNING ? RF_CODE_SEVERITY_WARNING : RF_CODE_SEVERITY_INFO;
            d.message = p.message.data();
            d.messageLength = p.message.size();
            d.source = kSource;
            d.sourceLength = sizeof kSource - 1;
            marks.push_back(d);
            if (p.severity == RF_SEVERITY_ERROR) {
                RfCodeMarker m{};
                m.sType = RF_STRUCTURE_TYPE_CODE_MARKER;
                m.line = (uint32_t)p.line - 1;
                m.kind = RF_CODE_MARKER_BREAKPOINT;
                dots.push_back(m);
            }
        }
        rfCodeEditorSetDiagnostics(ui, liveEditor, marks.data(), (uint32_t)marks.size());
        rfCodeEditorSetMarkers(ui, liveEditor, dots.data(), (uint32_t)dots.size());
        std::string status = "The script runs.";
        if (!liveProblems.empty()) {
            const Problem& first = liveProblems[0];
            status = std::to_string(liveProblems.size()) + (liveProblems.size() == 1 ? " problem" : " problems") + ", line " + std::to_string(first.line) + ": " + first.message;
        }
        RfNode label = 0;
        rfGetNodeById(ui, "live-status", 11, &label);
        RfValue v{};
        v.type = RF_VALUE_TYPE_STRING;
        v.string = status.data();
        v.stringLength = status.size();
        rfSetProperty(ui, label, rfIntern(ui, "text", 4), &v);
    }

private:
    // The text the editor and the section agreed on last.
    std::string liveSource_;
    // What liveShowProblems showed last (to do nothing when nothing changed).
    std::string liveShown_ = "?";
    Plugin* compiling_ = nullptr;
    Section* compilingSection_ = nullptr;
    std::atomic<unsigned> moduleCount_{0};
    std::string version_;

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
        int r = 0;
        {
            std::lock_guard<std::mutex> lock(compileLock);
            compiling_ = &p;
            r = m->AddScriptSection(p.path.c_str(), code.data(), code.size());
            if (r >= 0) r = m->Build();
            compiling_ = nullptr;
        }
        // (the build runs no script code: the globals are made now)
        if (r >= 0) r = m->ResetGlobalVars(nullptr);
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
        RfSeverity sev = msg->type == asMSGTYPE_ERROR ? RF_SEVERITY_ERROR : RF_SEVERITY_WARNING;
        if (CompileSink* sink = t_sink) {
            // the compile stage (maybe on a worker thread): lines in the section's text
            sink->messages.push_back(msg->message);
            RfScriptDiagnostic d{};
            d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
            d.severity = sev;
            d.line = msg->row >= sink->firstLine ? (uint32_t)(msg->row - sink->firstLine + 1) : 0;
            d.column = msg->col > 0 ? (uint32_t)msg->col : 0;
            sink->diags.push_back(d);
            return;
        }
        if (h->compilingSection_) {
            // a script section of markup: a diagnostic of the section
            h->reportSection(*h->compilingSection_, sev, msg->row, msg->col, msg->message);
            return;
        }
        std::string text = std::string(msg->section) + ":" + std::to_string(msg->row) + ":" + std::to_string(msg->col) + ": " + msg->message;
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

static void testSignals(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- signals.as: typed signals, a computed signal, a watch\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    Plugin* p = h.load(copyScript(dir, work, "signals.as"));
    t.check(p != nullptr, "signals.as loads");
    if (!p) return;
    h.frame();
    t.check(text(h, "cart-count") == "0 items", "the markup reads the signal (got '" + text(h, "cart-count") + "')");
    t.check(text(h, "cart-total") == "Total: 0", "a computed signal shows (got '" + text(h, "cart-total") + "')");
    click(h, "cart-add");
    h.frame();
    t.check(text(h, "cart-count") == "1 item", "a typed signal written by the script (got '" + text(h, "cart-count") + "')");
    t.check(text(h, "cart-total") == "Total: 7.5", "the computed signal follows (got '" + text(h, "cart-total") + "')");
    t.check(text(h, "cart-note") == "some", "ui.setSignal writes a text (got '" + text(h, "cart-note") + "')");
    click(h, "cart-add");
    click(h, "cart-add");
    h.frame();
    t.check(text(h, "cart-total") == "Total: 22.5" && text(h, "cart-note") == "full", "three items (got '" + text(h, "cart-total") + "', '" + text(h, "cart-note") + "')");
    t.check(globalInt(h.plugins[0].get(), "saves") >= 2, "the watch ran when the total changed (saves: " + std::to_string(globalInt(h.plugins[0].get(), "saves")) + ")");
    std::string e = errors(h);
    t.check(e.empty(), "no errors" + (e.empty() ? std::string() : ": " + e));
}

static void testMedia(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- media.as: MediaQueryList, a watch on it, a media signal in markup\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    // (the window has its size before the script runs: queries see it)
    h.width = 1024;
    h.frame();
    Plugin* p = h.load(copyScript(dir, work, "media.as"));
    t.check(p != nullptr, "media.as loads");
    if (!p) return;
    h.width = 1024;
    h.frame();
    h.frame();
    t.check(text(h, "media-layout") == "A side bar" && globalInt(p, "changes") == 0, "wide: a side bar (got '" + text(h, "media-layout") + "', changes " + std::to_string(globalInt(p, "changes")) + ")");
    h.width = 500;
    h.frame();
    h.frame();
    t.check(text(h, "media-layout") == "Tabs at the bottom" && globalInt(p, "changes") == 1, "narrow: the markup follows, one change (got '" + text(h, "media-layout") + "', changes " + std::to_string(globalInt(p, "changes")) + ")");
    h.width = 400;
    h.frame();
    t.check(globalInt(p, "changes") == 1, "a resize that changes nothing tells nothing");
    h.width = 900;
    h.frame();
    t.check(globalInt(p, "changes") == 2, "wide again: the second change");
    std::string e = errors(h);
    t.check(e.empty(), "no errors" + (e.empty() ? std::string() : ": " + e));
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

// ---- script sections of markup ----

static RfNode inside(Host& h, RfNode scope, const char* selector) {
    RfNode n = 0;
    rfQuerySelector(h.ui, scope, selector, std::strlen(selector), &n);
    return n;
}

static bool clickNode(Host& h, RfNode n) {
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

static int64_t intProp(Host& h, RfNode n, const char* name) {
    RfValue v{};
    if (rfGetProperty(h.ui, n, rfIntern(h.ui, name, std::strlen(name)), &v) != RF_SUCCESS) return -9999;
    return v.integer;
}

// A global int of a script section's module.
static int sectionInt(Host& h, RfScript id, const char* name) {
    Section* s = h.section(id);
    if (!s) return -9999;
    int i = s->module->GetGlobalVarIndexByName(name);
    return i < 0 ? -9999 : *static_cast<int*>(s->module->GetAddressOfGlobalVar((asUINT)i));
}

// The line (from 1) of the first place `what` is at in `text`.
static int lineOf(const std::string& text, const std::string& what) {
    size_t at = text.find(what);
    if (at == std::string::npos) return -1;
    int line = 1;
    for (size_t i = 0; i < at; i++)
        if (text[i] == '\n') line++;
    return line;
}

static bool replaceIn(std::string& text, const std::string& from, const std::string& to) {
    size_t at = text.find(from);
    if (at == std::string::npos) return false;
    text.replace(at, from.size(), to);
    return true;
}

// Frames until `done` says so (at most about five seconds).
static bool waitFor(Host& h, const std::function<bool()>& done) {
    for (int i = 0; i < 250; i++) {
        h.frame();
        if (done()) return true;
        std::this_thread::sleep_for(std::chrono::milliseconds(20));
    }
    return false;
}

// What a user does in the live editor: a new text, then the pause.
static void typeText(Host& h, const std::string& code) {
    rfCodeEditorSetText(h.ui, h.liveEditor, code.data(), code.size());
    h.livePause();
}

static void testDocumentScript(Test& t) {
    std::printf("-- a <script> section of a document: ready, actions, reload from text, unload\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    const std::string page = R"(<box id="doc" style="flex-direction: column; gap: 8">
  <script type="text/angelscript">
    int clicks = 0;
    Node root;
    void ready(const Action &in a) { root = a.node; show(); }
    void show() { root.querySelector("#doc-label").set("text", Value("Clicks: " + clicks)); }
    void bump() { clicks++; show(); }
    void crash() {
        Node nothing;
        nothing.set("text", Value("never"));
    }
  </script>
  <text id="doc-label"/>
  <button id="doc-bump" on-click="bump"><text>Bump</text></button>
  <button id="doc-crash" on-click="crash"><text>Crash</text></button>
</box>)";
    RfNode doc = 0;
    t.check(rfLoadMarkup(h.ui, page.data(), page.size(), &doc) == RF_SUCCESS, "markup with a script section loads");
    if (!doc) return;
    rfAppendChild(h.ui, node(h, "host-main"), doc);
    h.frame();
    t.check(h.sections.size() == 1, "the section is a module of the host");
    RfScript id = h.sections.empty() ? 0 : h.sections.begin()->first;
    t.check(text(h, "doc-label") == "Clicks: 0", "ready() ran when the tree was built (got '" + text(h, "doc-label") + "')");
    click(h, "doc-bump");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Clicks: 2", "on-click=\"bump\" calls the script function (got '" + text(h, "doc-label") + "')");

    errors(h);
    click(h, "doc-crash");
    std::string e = errors(h);
    int line = lineOf(page, "nothing.set(");
    t.check(e.find("script:" + std::to_string(line) + ":") != std::string::npos && e.find("rfSetProperty failed") != std::string::npos,
            "a script error names the line of the markup (" + std::to_string(line) + "): " + e.substr(0, e.find('\n')));
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Clicks: 3", "the script goes on after the error");

    // a new text for the section: the globals stay, the new code runs
    RfScriptInfo info{};
    rfGetScriptInfo(h.ui, id, &info);
    std::string code(info.source, info.sourceLength);
    replaceIn(code, "\"Clicks: \"", "\"Count: \"");
    t.check(rfReloadScript(h.ui, id, code.data(), code.size()) == RF_SUCCESS, "rfReloadScript with a new text");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Count: 4", "reload from text: new code, the count is kept (got '" + text(h, "doc-label") + "')");
    std::string broken = code;
    replaceIn(broken, "clicks++;", "clicks++; this does not build;");
    t.check(rfReloadScript(h.ui, id, broken.data(), broken.size()) == RF_ERROR_PARSE, "a text that does not build is refused");
    click(h, "doc-bump");
    t.check(text(h, "doc-label") == "Count: 5", "the old code keeps running");

    // the document goes: the section is unloaded with it
    rfDestroyNode(h.ui, doc);
    h.frame();
    t.check(h.sections.empty(), "destroying the document unloads its script");

    // a type nobody registered: a clear error
    const std::string lua = "<box><script type=\"text/lua\">x = 1</script></box>";
    RfNode none = 0;
    t.check(rfLoadMarkup(h.ui, lua.data(), lua.size(), &none) == RF_ERROR_PARSE, "a script type without a host does not load");
    const char* why = nullptr;
    size_t n = 0;
    rfGetLastError(h.ui, &why, &n);
    std::string message(why ? why : "", n);
    t.check(message.find("no script host is registered for 'text/lua'") != std::string::npos && message.find("text/angelscript") != std::string::npos,
            "the error names the type and the hosts there are");
}

static void testLive(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- live/counter.rfml: a component with a script section, edited while it runs\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir + "/../live", work + "/live", "counter.rfml");
    t.check(h.openLive(path), "the components file loads and its script runs");
    if (!h.liveScript) return;
    RfScript id = h.liveScript;
    h.frame();
    h.frame();
    RfNode a = node(h, "counter-a"), b = node(h, "counter-b");
    t.check(intProp(h, a, "count") == 0 && intProp(h, b, "count") == 5, "two instances with their own props");
    t.check(dump(h).find("step 1") != std::string::npos && dump(h).find("step 2") != std::string::npos, "each counter shows its step");
    t.check(sectionInt(h, id, "paints") >= 2, "the widget the script draws paints in both (" + std::to_string(sectionInt(h, id, "paints")) + " paints)");
    clickNode(h, inside(h, a, ".add"));
    clickNode(h, inside(h, b, ".add"));
    clickNode(h, inside(h, b, ".add"));
    t.check(intProp(h, a, "count") == 1 && intProp(h, b, "count") == 9, "on-click=\"inc\" calls the script with the instance (a: " + std::to_string(intProp(h, a, "count")) +
                                                                              ", b: " + std::to_string(intProp(h, b, "count")) + ")");
    {
        std::string e = errors(h);
        t.check(e.empty(), "no errors so far" + (e.empty() ? std::string() : ": " + e));
    }

    // the .rfml file changes on disk, the script in it does not: the template
    // is new, the script keeps running
    asIScriptModule* module = h.section(id)->module;
    t.check(edit(path, "<text>Add</text>", "<text>Plus</text>"), "edit the template in the file");
    t.check(waitFor(h, [&] { return dump(h).find("Plus") != std::string::npos; }), "the changed .rfml is loaded again");
    t.check(h.section(id) && h.section(id)->module == module, "its unchanged script was not reloaded");
    t.check(intProp(h, node(h, "counter-b"), "count") == 9, "the instances kept their props");
    // now the script in the file changes: that section is reloaded
    t.check(edit(path, "count + step)", "count + step + 100)"), "edit the script in the file");
    t.check(waitFor(h, [&] { return h.section(id) && h.section(id)->module != module; }), "the changed script section is reloaded");
    t.check(h.liveText().find("count + step + 100") != std::string::npos, "the editor shows the new text");
    clickNode(h, inside(h, node(h, "counter-a"), ".add"));
    t.check(intProp(h, node(h, "counter-a"), "count") == 102, "the new code runs (1 + 1 + 100 = " + std::to_string(intProp(h, node(h, "counter-a"), "count")) + ")");
    a = node(h, "counter-a");
    b = node(h, "counter-b");

    // typing: the text is applied after a short pause
    std::string code = h.liveText();
    t.check(replaceIn(code, "count + step + 100", "count + step * 10"), "change the text in the editor");
    int applied = h.liveApplied;
    int paints = sectionInt(h, id, "paints");
    typeText(h, code);
    t.check(h.liveApplied == applied, "nothing is applied at once: the pause runs first");
    t.check(waitFor(h, [&] { return h.liveApplied == applied + 1; }), "the text is applied after the pause");
    t.check(h.liveProblems.empty(), "no problems");
    clickNode(h, inside(h, a, ".add"));
    t.check(intProp(h, a, "count") == 112, "the new code runs (102 + 1 * 10 = " + std::to_string(intProp(h, a, "count")) + ")");
    t.check(sectionInt(h, id, "paints") >= paints, "the script's globals are kept over the reload");

    // a text that does not build: problems in the editor, the old code runs
    errors(h);
    std::string broken = code;
    replaceIn(broken, "void reset(Node self) {", "void reset(Node self) { this does not build");
    applied = h.liveApplied;
    typeText(h, broken);
    t.check(waitFor(h, [&] { return h.liveApplied == applied + 1; }), "a broken text is tried after the pause");
    int line = lineOf(broken, "this does not build");
    t.check(!h.liveProblems.empty() && h.liveProblems[0].line == line,
            "the compiler error is at its line in the editor (line " + std::to_string(line) + ", got " + std::to_string(h.liveProblems.empty() ? 0 : h.liveProblems[0].line) + ")");
    {
        RfScriptInfo info{};
        rfGetScriptInfo(h.ui, id, &info);
        std::string e = errors(h);
        std::string where = "counter.rfml:" + std::to_string((int)info.line + line - 1) + ":";
        t.check(e.find(where) != std::string::npos, "the diagnostic names the line of the .rfml file (" + where + "): " + e.substr(0, e.find('\n')));
    }
    clickNode(h, inside(h, a, ".add"));
    t.check(intProp(h, a, "count") == 122, "the old code keeps running (" + std::to_string(intProp(h, a, "count")) + ")");

    // an error while the script's widget paints: only that widget stops
    std::string throwing = code;
    replaceIn(throwing, "lastValue = value;", "lastValue = value;\n        if (value > 200) throw(\"gauge overflow\");");
    applied = h.liveApplied;
    typeText(h, throwing);
    t.check(waitFor(h, [&] { return h.liveApplied == applied + 1; }), "a text with a check is applied");
    t.check(h.liveProblems.empty(), "a text that builds clears the problems");
    errors(h);
    clickNode(h, inside(h, b, ".reset"));
    for (int i = 0; i < 11; i++) clickNode(h, inside(h, b, ".add")); // 0 + 11 * 20 = 220
    h.frame();
    t.check(intProp(h, b, "count") == 220, "counter-b counts to 220 (" + std::to_string(intProp(h, b, "count")) + ")");
    line = lineOf(throwing, "throw(\"gauge overflow\")");
    bool pointed = false;
    for (const Host::Problem& p : h.liveProblems) pointed = pointed || (p.line == line && p.message.find("gauge overflow") != std::string::npos);
    t.check(pointed, "the error while painting points at its line in the editor (line " + std::to_string(line) + ")");
    {
        std::string e = errors(h);
        t.check(e.find("gauge overflow") != std::string::npos, "the failed widget is a diagnostic: " + e.substr(0, e.find('\n')));
    }
    clickNode(h, inside(h, a, ".add"));
    h.frame(); // (the action came after that frame's paint)
    t.check(sectionInt(h, id, "lastValue") == 132, "the other instance's widget still paints (it shows " + std::to_string(sectionInt(h, id, "lastValue")) + ")");
    clickNode(h, inside(h, b, ".reset"));
    t.check(intProp(h, b, "count") == 0, "the rest of the failed widget's component still works");
    h.frame();
    t.check(sectionInt(h, id, "lastValue") == 132, "the failed widget gets no more callbacks");

    // the fixed text: the type is registered again and the widget comes back
    applied = h.liveApplied;
    typeText(h, code);
    t.check(waitFor(h, [&] { return h.liveApplied == applied + 1; }), "the fixed text is applied");
    clickNode(h, inside(h, b, ".add"));
    h.frame();
    t.check(sectionInt(h, id, "lastValue") == 20 && h.liveProblems.empty(), "the failed widget paints again (it shows " + std::to_string(sectionInt(h, id, "lastValue")) + ")");
}

// Native plugins: the gauge plugin (C, examples/plugins/gauge) built as a
// shared library into RF_AS_PLUGINS. A script uses its widget and its
// functions; a hot reload keeps the script working; after an unload the
// call is a script error, and the host goes on.
static void testNativePlugins(Test& t, const std::string& work) {
    const char* folder = std::getenv("RF_AS_PLUGINS");
    if (!folder || !fs::is_directory(folder)) {
        std::printf("-- native plugins: skipped (RF_AS_PLUGINS is not a folder)\n");
        return;
    }
    std::printf("-- native plugins: the gauge plugin's widget and functions from a script\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "native plugins: host starts");
    t.check(h.loadNativePlugins(folder) == 1, "native plugins: the gauge loads");
    fs::create_directories(work);
    std::string path = work + "/native.as";
    {
        std::ofstream f(path);
        f << "Node gauge;\n"
             "void load() {\n"
             "    gauge = ui.getNodeById(\"native-gauge\");\n"
             "    if (gauge.isNull()) {\n"
             "        gauge = ui.loadMarkup(\"<plugin-gauge id='native-gauge'/>\");\n"
             "        ui.getNodeById(\"host-main\").appendChild(gauge);\n"
             "    }\n"
             "    gaugeSetLevel(gauge, 0.25);\n"
             "}\n"
             "double level() { return gaugeGetLevel(gauge); }\n";
    }
    Plugin* p = h.load(path);
    t.check(p != nullptr, "native plugins: a script that calls them builds");
    if (!p) return;
    h.frame();
    auto level = [&]() {
        double v = -1;
        bool ok = h.call(*p, "double level()", {}, [&](asIScriptContext* c) { v = c->GetReturnDouble(); });
        return ok ? v : -1;
    };
    t.check(node(h, "native-gauge") != 0, "native plugins: the plugin's widget is in the tree");
    t.check(level() == 0.25, "native plugins: gaugeSetLevel and gaugeGetLevel work from script");
    t.check(h.reloadNativePlugin("gauge"), "native plugins: hot reload");
    h.frame();
    t.check(level() == 0.25, "native plugins: after the reload the script calls the new code");
    errors(h);
    t.check(h.unloadNativePlugin("gauge"), "native plugins: unload");
    t.check(node(h, "native-gauge") == 0, "native plugins: the widget goes with the plugin");
    t.check(level() == -1, "native plugins: a call after the unload is a script error");
    std::string e = errors(h);
    t.check(e.find("its plugin is not loaded") != std::string::npos, "native plugins: the error says the plugin is gone: " + e.substr(0, e.find('\n')));
}

static int compileScripts(const std::string& assets, const std::string& out);

// ---- editor help: completion, hover, signature help, widget authoring ----

// The labels of a list, joined by spaces (for messages).
static std::string labels(const ascomplete::List& l, size_t most = 12) {
    std::string s;
    for (size_t i = 0; i < l.items.size() && i < most; i++) s += (i ? " " : "") + l.items[i].label;
    return s;
}

static const ascomplete::Item* itemOf(const ascomplete::List& l, const std::string& label) {
    for (const ascomplete::Item& i : l.items)
        if (i.label == label) return &i;
    return nullptr;
}

// Complete at the place of the marker `|` in `code` (the marker is taken out).
static ascomplete::List completeAt(Host& h, std::string code, char trigger = 0, RfScript script = 0) {
    size_t at = code.find('|');
    code.erase(at, 1);
    RfScriptQuery q{};
    q.script = script;
    return ascomplete::complete(h.scopeOf(q), code, at, trigger);
}

static bool hoverAt(Host& h, std::string code, ascomplete::Hover& out) {
    size_t at = code.find('|');
    code.erase(at, 1);
    RfScriptQuery q{};
    return ascomplete::hover(h.scopeOf(q), code, at, out);
}

// The text with the item put in at the marker (what the editor does).
static std::string insertAt(std::string code, const ascomplete::List& l, const ascomplete::Item& i) {
    size_t at = code.find('|');
    code.erase(at, 1);
    code.replace(l.start, at - l.start, i.insert.empty() ? i.label : i.insert);
    return code;
}

// Load a document with one script section; its handle (0 when it failed).
static RfScript loadSection(Host& h, const std::string& code, RfNode* root = nullptr) {
    std::string page = "<box id=\"page\" style=\"flex-direction: column\">\n<script type=\"text/angelscript\">\n" + code + "</script>\n</box>";
    RfNode n = 0;
    if (rfLoadMarkup(h.ui, page.data(), page.size(), &n) != RF_SUCCESS) return 0;
    rfAppendChild(h.ui, node(h, "host-main"), n);
    if (root) *root = n;
    uint32_t count = 0;
    rfEnumerateScripts(h.ui, &count, nullptr);
    std::vector<RfScript> ids(count);
    rfEnumerateScripts(h.ui, &count, ids.data());
    return count ? ids.back() : 0;
}

static std::vector<std::string> sectionProblems(Host& h, RfScript id) {
    uint32_t count = 0;
    rfGetScriptDiagnostics(h.ui, id, &count, nullptr);
    std::vector<RfScriptDiagnostic> raw(count);
    if (count) rfGetScriptDiagnostics(h.ui, id, &count, raw.data());
    std::vector<std::string> out;
    for (auto& d : raw) out.push_back(std::to_string(d.line) + ": " + std::string(d.message, d.messageLength));
    return out;
}

static std::string joined(const std::vector<std::string>& v) {
    std::string s;
    for (auto& x : v) s += x + "; ";
    return s;
}

static void testCompletion(Test& t) {
    std::printf("-- editor help: completion from the engine and the text, hover, signature help\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    const std::string code = R"(int counter = 0;
Node root;

class Meter : NativeWidget {
    int value = 3;
    void paint(Widget@ w, Painter@ p) {
        WidgetState s = w.getState();
        |
    }
}

void bump(Node self) {
    Node label = root.querySelector("#label");
    label.set("text", Value("" + counter));
}
)";
    // the API from the engine, with the docs of the spec
    ascomplete::List l = completeAt(h, std::string(code).replace(code.find('|'), 1, "ui.|"), '.');
    const ascomplete::Item* sp = itemOf(l, "loadMarkup");
    t.check(sp && sp->kind == ascomplete::Kind::Method && sp->doc.find("Build markup") != std::string::npos, "ui. lists the methods of Context with the spec's docs (" + labels(l) + ")");
    // the parts of the context are properties: ui.styles. lists the methods of UiStyles
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "ui.styles.|"), '.');
    t.check(itemOf(l, "set") && itemOf(l, "setSkin") && !itemOf(l, "loadMarkup"), "ui.styles. lists the methods of the styles (" + labels(l) + ")");
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "ui.|"), '.');
    t.check(l.start == code.find('|') + 3, "the list replaces the word after the dot");
    // a chain: a call, then its result's members
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "ui.querySelector(\"#a\").|"), '.');
    t.check(itemOf(l, "isNull") && itemOf(l, "id") && itemOf(l, "set"), "a chain: ui.querySelector(...). lists the members of Node (" + labels(l) + ")");
    // a local variable of the method, and its value type
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "s.|"), '.');
    t.check(itemOf(l, "width") && itemOf(l, "focused"), "a local: s. lists the fields of WidgetState (" + labels(l) + ")");
    // a parameter
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "w.req|"));
    t.check(itemOf(l, "requestRepaint") && !itemOf(l, "getState"), "a parameter: w.req lists Widget's request methods (" + labels(l) + ")");
    // this, the fields of the class
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "this.|"), '.');
    t.check(itemOf(l, "value") && itemOf(l, "paint"), "this. lists the fields and methods of the class (" + labels(l) + ")");
    // names in view: locals, members, globals, functions of the text, the API
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "co|"));
    t.check(itemOf(l, "counter") != nullptr, "a global of the text completes (" + labels(l) + ")");
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "s|"));
    t.check(itemOf(l, "s") && itemOf(l, "setRoot") == nullptr, "a local completes; methods need their object");
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "pri|"));
    t.check(itemOf(l, "print") != nullptr, "a function of the host completes");
    // Enum::
    l = completeAt(h, std::string(code).replace(code.find('|'), 1, "Result::|"), ':');
    t.check(itemOf(l, "RF_SUCCESS") && itemOf(l, "RF_ERROR_PARSE"), "Result:: lists the values of the enum");
    // nothing in a comment or a string
    t.check(completeAt(h, "// ui.|", '.').items.empty() && completeAt(h, "string s = \"ui.|", '.').items.empty(), "nothing in a comment or a string");

    // hover: the API's doc, the host's doc, a widget callback with the contract
    ascomplete::Hover hv;
    t.check(hoverAt(h, "void f() { ui.loadMark|up(\"<box/>\"); }", hv) && hv.text.find("Build markup") != std::string::npos, "hover on a method: its declaration and doc");
    t.check(hoverAt(h, "void f() { u|i.update(); }", hv) && hv.text.find("context of the host") != std::string::npos, "hover on ui: the host's doc");
    std::string widget = "class G : NativeWidget {\n    void pa|int(Widget@ w, Painter@ p) {}\n    bool event(Widget@ w, const WidgetEvent &in e) {\n        w.foc|us();\n        return false;\n    }\n}\n";
    std::string first = widget;
    first.erase(first.find("foc|") + 3, 1);
    t.check(hoverAt(h, first, hv) && hv.text.find("Called by the engine") != std::string::npos && hv.text.find("focus") != std::string::npos,
            "hover on a widget callback: what the engine calls it for, and what the engine does");
    std::string second = widget;
    second.erase(second.find("pa|") + 2, 1);
    t.check(hoverAt(h, second, hv) && hv.text.find("Not needed for a press") != std::string::npos, "hover on w.focus(): the engine gives the focus on a press");

    // signature help in a call
    {
        std::string c = "void f(Node n) { ui.getNodeById(\"a\").appendChild(n); ui.data.setComputed(\"a\", ";
        RfScriptQuery q{};
        ascomplete::Signature sig;
        bool ok = ascomplete::signature(h.scopeOf(q), c, c.size(), sig);
        t.check(ok && sig.label.find("setComputed(const string&in path") != std::string::npos && sig.active == 1 && sig.params.size() == 2,
                "signature help: the declaration and the parameter at the place (" + sig.label + ")");
        c = "void f() { Rect r = Rect(1, ";
        ok = ascomplete::signature(h.scopeOf(q), c, c.size(), sig);
        t.check(ok && sig.label.rfind("Rect(", 0) == 0 && sig.active == 1, "signature help for a constructor (" + sig.label + ")");
    }

    // the module of a section: its own declarations after the build
    RfScript id = loadSection(h, "int built = 1;\nclass Built { int x; }\nvoid ready(const Action &in a) {}\n");
    t.check(id != 0, "a section builds");
    l = completeAt(h, "void f() { bui| }", 0, id);
    t.check(itemOf(l, "built") != nullptr, "the module's globals complete (" + labels(l) + ")");
}

// The functions of a native plugin complete like the API: the engine has
// them since the plugin was loaded, with the doc of the plugin's spec.
static void testPluginCompletion(Test& t) {
    const char* folder = std::getenv("RF_AS_PLUGINS");
    if (!folder || !fs::is_directory(folder)) {
        std::printf("-- completion of plugin functions: skipped (RF_AS_PLUGINS is not a folder)\n");
        return;
    }
    std::printf("-- completion of plugin functions\n");
    Host h;
    h.quiet = true;
    t.check(h.init() && h.loadNativePlugins(folder) == 1, "the gauge plugin loads");
    ascomplete::List l = completeAt(h, "void f(Node n) { gaugeS| }");
    const ascomplete::Item* it = itemOf(l, "gaugeSetLevel");
    t.check(it && it->detail.find("gaugeSetLevel(Node") != std::string::npos && !it->doc.empty(), "a function the plugin registered completes, with its declaration and doc (" + labels(l) + ")");
    std::string c = "void f(Node n) { gaugeSetLevel(n, ";
    RfScriptQuery q{};
    ascomplete::Signature sig;
    t.check(ascomplete::signature(h.scopeOf(q), c, c.size(), sig) && sig.active == 1, "and has signature help");
}

static void testWidgetAuthoring(Test& t) {
    std::printf("-- widget authoring: missing callbacks, implement missing members, the new widget template\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string code = "class Dial : NativeWidget {\n    void paint(Widget@ w, Painter@ p) {}\n    |\n}\n";
    ascomplete::List l = completeAt(h, code);
    const ascomplete::Item* all = l.items.empty() ? nullptr : &l.items[0];
    t.check(all && all->label == "Implement missing members", "in a widget class the first item is \"Implement missing members\"");
    t.check(itemOf(l, "measure") && itemOf(l, "event") && itemOf(l, "access") && itemOf(l, "create") && !itemOf(l, "paint"),
            "the callbacks it does not have yet complete; paint is there already (" + labels(l, 14) + ")");
    const ascomplete::Item* ev = itemOf(l, "event");
    t.check(ev && ev->insert.rfind("bool event(Widget@ widget, const WidgetEvent &in event) {", 0) == 0 && ev->insert.find("return false;") != std::string::npos,
            "a callback goes in as a skeleton with its full signature");
    t.check(ev && ev->doc.find("Tab") != std::string::npos, "its doc says what the engine does for it");
    t.check(ev && ev->caretBack > 0 && ev->caretBack < ev->insert.size(), "the caret goes into its body");
    // put all of them in: the class builds and registers
    std::string full = insertAt(code, l, *all) + "\nvoid load() {\n    TypeCreateInfo info;\n    info.name = \"dial\";\n    info.base = \"box\";\n    ui.engine.types.registerWidget(info, \"Dial\");\n}\n";
    RfScript id = loadSection(h, full);
    std::vector<std::string> problems = sectionProblems(h, id);
    t.check(id && problems.empty(), "the class with every member put in builds: " + joined(problems));
    RfTypeId ty = 0;
    t.check(rfFindType(h.ui, rfIntern(h.ui, "dial", 4), &ty) == RF_SUCCESS, "and registers as a native widget");
    size_t caret = 0;
    std::string again = ascomplete::missingMembers(full, full.find("void paint") + 1, "    ", &caret);
    t.check(again.empty(), "after the command no member is missing");

    // the template of a new widget: it builds, registers, paints
    l = completeAt(h, "|");
    const ascomplete::Item* tmpl = itemOf(l, "New native widget");
    t.check(tmpl && tmpl->insert.find("class MyWidget : NativeWidget") != std::string::npos && tmpl->insert.find("void load()") != std::string::npos,
            "at the top level \"New native widget\" puts in a class and its registration");
    if (!tmpl) return;
    id = loadSection(h, tmpl->insert);
    problems = sectionProblems(h, id);
    t.check(id && problems.empty(), "the template builds: " + joined(problems));
    const std::string page = "<box id=\"tmpl\"><my-widget id=\"w1\" value=\"5\"/></box>";
    RfNode n = 0;
    t.check(rfLoadMarkup(h.ui, page.data(), page.size(), &n) == RF_SUCCESS, "the markup uses <my-widget/>");
    rfAppendChild(h.ui, node(h, "host-main"), n);
    h.frame();
    h.frame();
    RfNodeBox box{};
    box.sType = RF_STRUCTURE_TYPE_NODE_BOX;
    t.check(rfGetNodeBox(h.ui, node(h, "w1"), &box) == RF_SUCCESS && box.screenBox.width >= 100, "the widget measures itself and shows");
    std::string e = errors(h);
    t.check(e.empty(), "the template runs without errors" + (e.empty() ? std::string() : ": " + e));
    // a text with a load() already: the template registers in a function of its own
    l = completeAt(h, "void load() {}\n|");
    tmpl = itemOf(l, "New native widget");
    t.check(tmpl && tmpl->insert.find("void registerMyWidget()") != std::string::npos, "next to a load() the template has a function to call from it");
}

// ---- the checklist of native widgets on script widgets ----

static void testTakesText(Test& t) {
    std::printf("-- a script widget says with takesText() that it takes typed text\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    const std::string code = R"(class Editor : NativeWidget {
    string text;
    void paint(Widget@ w, Painter@ p) {}
    bool takesText() { return true; }
    bool event(Widget@ w, const WidgetEvent &in e) {
        if (e.type == RF_WIDGET_EVENT_TEXT) text += "x";
        return false;
    }
}

class Chart : NativeWidget {
    void paint(Widget@ w, Painter@ p) {}
}

class Failing : NativeWidget {
    void paint(Widget@ w, Painter@ p) {}
    bool takesText() { throw("no answer"); return true; }
}

void load() {
    string[] names = {"ts-editor", "ts-chart", "ts-failing"};
    string[] classes = {"Editor", "Chart", "Failing"};
    for (uint i = 0; i < names.length(); i++) {
        TypeCreateInfo info;
        info.name = names[i];
        info.base = "box";
        ui.engine.types.registerWidget(info, classes[i]);
    }
}
)";
    t.check(loadSection(h, code) != 0, "the section builds");
    t.check(rfas::widgetFlag(h.engine, h.ui, "ts-editor", "takesText"), "a class with takesText() that gives true takes text: the IME is allowed and typed text comes");
    t.check(!rfas::widgetFlag(h.engine, h.ui, "ts-chart", "takesText"), "a class without takesText() leaves the keys to the app");
    t.check(!rfas::widgetFlag(h.engine, h.ui, "ts-failing", "takesText"), "a takesText() that throws counts as false");
    t.check(!rfas::widgetFlag(h.engine, h.ui, "ts-none", "takesText"), "an unknown type takes no text");
    // the typed text reaches the widget that takes it
    RfNode n = 0;
    std::string markup = "<box><ts-editor id=\"ts-ed\" style=\"width: 100; height: 40\"/></box>";
    RfResult made = rfLoadMarkup(h.ui, markup.data(), markup.size(), &n);
    t.check(made == RF_SUCCESS, "a node of the type is made (" + std::to_string((int)made) + ")");
    rfAppendChild(h.ui, node(h, "host-main"), n);
    h.frame();
    rfFocus(h.ui, node(h, "ts-ed"));
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.type = RF_INPUT_TEXT;
    e.text = "ab";
    e.textLength = 2;
    rfInput(h.ui, &e);
    std::string err = errors(h);
    t.check(err.empty(), "typed text reaches the widget without errors" + (err.empty() ? std::string() : ": " + err));
}

static void testChecklist(Test& t) {
    std::printf("-- the checklist of native widgets on script widgets: problems at the lines of the class\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    // a widget that breaks two rules: no name for screen readers, and it keeps the Tab key
    const std::string code = R"(class Knob : NativeWidget {
    int turns = 0;
    void paint(Widget@ w, Painter@ p) {
        WidgetState s = w.getState();
        p.rect(Rect(0, 0, s.width, s.height), 4, s.focusVisible ? 0xFF7DFFB0 : 0xFF2C333B);
    }
    bool event(Widget@ w, const WidgetEvent &in e) {
        if (e.type == RF_WIDGET_EVENT_KEY_DOWN && e.key == RF_KEY_TAB) {
            turns++;
            return true;
        }
        return false;
    }
}

void load() {
    TypeCreateInfo info;
    info.name = "knob";
    info.base = "box";
    Field focus;
    focus.name = "focusable";
    focus.value = Value(true);
    info.defaults.insertLast(focus);
    ui.engine.types.registerWidget(info, "Knob");
}
)";
    RfScript id = loadSection(h, code);
    t.check(id != 0 && sectionProblems(h, id).empty(), "the widget's section builds");
    auto start = Clock::now();
    int n = h.checkSection(id);
    long ms = (long)std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now() - start).count();
    std::vector<std::string> problems = sectionProblems(h, id);
    t.check(n >= 2, "the checklist finds the problems (" + std::to_string(n) + ", in " + std::to_string(ms) + " ms): " + joined(problems));
    // (the section text starts with the line break after <script>)
    int classLine = lineOf("\n" + code, "class Knob"), eventLine = lineOf("\n" + code, "bool event(");
    bool reader = false, tab = false;
    for (const std::string& p : problems) {
        reader = reader || (p.rfind(std::to_string(classLine) + ": ", 0) == 0 && p.find("screen reader") != std::string::npos);
        tab = tab || (p.rfind(std::to_string(eventLine) + ": ", 0) == 0 && p.find("Tab out") != std::string::npos);
    }
    t.check(reader, "no name for screen readers: a warning at the class line (" + std::to_string(classLine) + "), as the class has no access()");
    t.check(tab, "the Tab key kept: a warning at the line of event() (" + std::to_string(eventLine) + ")");
    t.check(rfGetNodeById(h.ui, "host-main", 9, nullptr) != RF_ERROR_INVALID_HANDLE && node(h, "host-main") != 0, "the app's context is `ui` again after the check");

    // the fixed widget keeps every rule
    std::string fixed = code;
    replaceIn(fixed, "if (e.type == RF_WIDGET_EVENT_KEY_DOWN && e.key == RF_KEY_TAB) {", "if (e.type == RF_WIDGET_EVENT_KEY_DOWN && e.key == RF_KEY_UP) {");
    replaceIn(fixed, "    bool event(", "    void access(Widget@ w, AccessBuilder@ b) {\n        WidgetState s = w.getState();\n        b.begin(1, \"slider\", \"Knob\", Rect(0, 0, s.width, s.height));\n        b.setValue(\"\" + turns);\n        b.end();\n    }\n    bool event(");
    t.check(rfReloadScript(h.ui, id, fixed.data(), fixed.size()) == RF_SUCCESS, "the fixed text builds");
    n = h.checkSection(id);
    t.check(n == 0, "the fixed widget keeps every rule: " + joined(sectionProblems(h, id)));

    // the template of a new widget keeps the rules
    RfScriptQuery q{};
    ascomplete::List l = ascomplete::complete(h.scopeOf(q), "", 0, 0);
    const ascomplete::Item* tmpl = itemOf(l, "New native widget");
    RfScript tid = tmpl ? loadSection(h, tmpl->insert) : 0;
    n = tid ? h.checkSection(tid) : -1;
    t.check(n == 0, "the \"New native widget\" template keeps every rule of the checklist: " + (tid ? joined(sectionProblems(h, tid)) : std::string("it did not load")));

    // the live demo's gauge keeps them too: its editor shows no warning
    std::string e = errors(h);
    t.check(e.find("[script") == std::string::npos || e.find("checklist") != std::string::npos, "the warnings are diagnostics of the sections");
}

// Press a key in the UI.
static void key(Host& h, RfKey k, RfModifierFlags mods = 0) {
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.type = RF_INPUT_KEY_DOWN;
    e.key = k;
    e.modifiers = mods;
    rfInput(h.ui, &e);
    e.type = RF_INPUT_KEY_UP;
    rfInput(h.ui, &e);
}

static void typeIn(Host& h, const std::string& s) {
    RfInputEvent e{};
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.type = RF_INPUT_TEXT;
    e.text = s.data();
    e.textLength = s.size();
    rfInput(h.ui, &e);
}

static void testEditorAsksTheHost(Test& t, const std::string& dir, const std::string& work) {
    std::printf("-- the live editor asks the host: a list after typing a dot\n");
    Host h;
    h.quiet = true;
    t.check(h.init(), "host starts");
    std::string path = copyScript(dir + "/../live", work + "/live-editor", "counter.rfml");
    t.check(h.openLive(path), "the live demo opens");
    h.frame();
    // the user clicks into the editor, goes to the end and types `ui.`
    std::string code = h.liveText();
    clickNode(h, h.liveEditor);
    key(h, RF_KEY_END, RF_MODIFIER_CTRL_BIT);
    typeIn(h, "\nvoid typed() { ui");
    h.frame();
    typeIn(h, ".");
    for (int i = 0; i < 4; i++) h.frame();
    std::string tree = dump(h);
    t.check(tree.find("loadMarkup") != std::string::npos && tree.find("querySelector") != std::string::npos, "the completion list shows the methods of Context");
}

// ---- the compile stage: the cache, defer, ahead of time ----

static const char* kCountingPage = R"(<box style="flex-direction: column">
  <script type="text/angelscript">
    int clicks = 0;
    void bump() { clicks++; }
  </script>
  <box id="bump" on-click="bump" style="width: 60; height: 20"/>
</box>)";

static void testCompileStage(Test& t, const std::string& work) {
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
    t.check(ok && source == 1 && cached == 0 && clicks == 1, "the first start compiles the section and it runs");
    t.check(fs::exists(cache) && !fs::is_empty(cache), "its bytecode is in the cache folder");
    ok = start(kCountingPage, &source, &cached, &clicks);
    t.check(ok && source == 0 && cached == 1 && clicks == 1, "the second start loads the bytecode and compiles nothing (" + std::to_string(source) + " compiled, " + std::to_string(cached) + " from the cache)");
    std::string changed = std::string(kCountingPage);
    replaceIn(changed, "clicks++;", "clicks += 1;");
    ok = start(changed, &source, &cached, &clicks);
    t.check(ok && source == 1 && clicks == 1, "a changed text is compiled again");

    // <script defer>: the markup shows first, a click waits for the script
    {
        Host h;
        h.quiet = true;
        t.check(h.init(), "host starts");
        std::string page = kCountingPage;
        replaceIn(page, "<script type=\"text/angelscript\">", "<script type=\"text/angelscript\" defer>");
        replaceIn(page, "void bump() { clicks++; }", "void bump() { clicks++; }\n    int readies = 0;\n    void ready(const Action &in a) { readies++; }");
        RfNode n = 0;
        // the build waits on the lock: it cannot be done before the clicks
        h.compileLock.lock();
        bool loaded = rfLoadMarkup(h.ui, page.data(), page.size(), &n) == RF_SUCCESS;
        t.check(loaded, "markup with <script defer> loads at once (the build runs in the background)");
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
        RfScriptInfo info{};
        rfGetScriptInfo(h.ui, id, &info);
        t.check(info.timing == RF_SCRIPT_TIMING_DEFER, "the section says it is deferred");
        // a compile error of a deferred section: a diagnostic at its line
        std::string broken = kCountingPage;
        replaceIn(broken, "<script type=\"text/angelscript\">", "<script type=\"text/angelscript\" async>");
        replaceIn(broken, "void bump() { clicks++; }", "void bump() { clicks++ }");
        errors(h);
        RfNode b = 0;
        rfLoadMarkup(h.ui, broken.data(), broken.size(), &b);
        std::string e;
        waitFor(h, [&] {
            e += errors(h);
            return !e.empty();
        });
        t.check(e.find("Expected ';'") != std::string::npos && e.find(":4:") != std::string::npos, "a compile error in the background is a diagnostic with its line: " + e.substr(0, e.find('\n')));
    }

    // ahead of time: the artifacts of a folder, then a start from them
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

static int runTest(const std::string& dir, const std::string& work) {
    Test t;
    testNativePlugins(t, work);
    testHello(t, dir, work);
    testSignals(t, dir, work);
    testMedia(t, dir, work);
    testWidget(t, dir, work);
    testEditor(t, dir, work);
    testDocumentScript(t);
    testLive(t, dir, work);
    testCompletion(t);
    testPluginCompletion(t);
    testWidgetAuthoring(t);
    testTakesText(t);
    testChecklist(t);
    testEditorAsksTheHost(t, dir, work);
    testCompileStage(t, work);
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

// region: language-server
// An editor (VS Code, Neovim) starts the host as its language server for .as
// files: completion, hover docs and signature help come from this engine,
// with the API of the bindings and the functions of the plugins. The
// plugin files given are loaded, so their own declarations complete too.
static int languageServer(const std::vector<std::string>& pluginFolders, const std::vector<std::string>& files) {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    for (const std::string& d : pluginFolders) h.loadNativePlugins(d);
    for (const std::string& f : files) h.load(f);
    return rfRunLanguageServer(h.ui) == RF_SUCCESS ? 0 : 1;
}
// endregion

// Build the script sections of the markup in an asset folder ahead of time
// (what `rf-bundle pack --compile-scripts` runs).
static int compileScripts(const std::string& assets, const std::string& out) {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    if (rfSetAssetDirectory(h.ui, assets.data(), assets.size()) < 0) return 1;
    RfCompileScriptsInfo info{};
    info.sType = RF_STRUCTURE_TYPE_COMPILE_SCRIPTS_INFO;
    info.outputDirectory = out.data();
    info.outputDirectoryLength = out.size();
    uint32_t written = 0;
    RfResult r = rfCompileScripts(h.ui, &info, &written);
    h.printDiagnostics();
    std::fprintf(stderr, "rf_as_host: %u script sections compiled into %s\n", written, out.c_str());
    return r < 0 ? 1 : 0;
}

// The cost of logic in AngelScript: the same work as `rf_qjs_host --bench`
// and the Rust example script_cost, to compare (docs/guide/typescript.md).
static int runBench() {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    static const char kCode[] = R"(
void writeSignals() {
    for (int i = 0; i < 1000; i++) ui.data.set("bench.v" + i, Value(int64(i)));
}
array<IntSignal> handles;
void makeHandles() {
    for (int i = 0; i < 1000; i++) handles.insertLast(IntSignal(ui, "bench.h" + i, 0));
}
void writeHandles() {
    for (int i = 0; i < 1000; i++) handles[i] = int64(i);
}
int64 result = 0;
void compute() {
    int64 s = 0;
    for (int64 i = 0; i < 10000000; i++) s = (s + i * i) % 1000003;
    result = s;
}
void emptyCall() {}
)";
    asIScriptModule* m = h.engine->GetModule("bench", asGM_ALWAYS_CREATE);
    if (m->AddScriptSection("bench", kCode, sizeof kCode - 1) < 0 || m->Build() < 0 || m->ResetGlobalVars(nullptr) < 0) return 1;
    auto run = [&](const char* decl, int runs) {
        asIScriptFunction* fn = m->GetFunctionByDecl(decl);
        std::vector<double> ms;
        for (int i = 0; i < runs; i++) {
            auto t0 = Clock::now();
            h.execute(fn, {}, {}, {});
            ms.push_back(std::chrono::duration<double, std::milli>(Clock::now() - t0).count());
        }
        std::sort(ms.begin(), ms.end());
        return ms[ms.size() / 2];
    };
    run("void makeHandles()", 1);
    double empty = run("void emptyCall()", 1000) * 1000.0;
    double bySet = run("void writeSignals()", 50);
    double byHandle = run("void writeHandles()", 50);
    // a long loop needs more than the 2 seconds a script call may take
    g_deadline = Clock::time_point::max() - std::chrono::hours(1);
    double loop = run("void compute()", 5);
    std::printf("angelscript %s\n", asGetLibraryVersion());
    std::printf("call of an empty script function from C:        %8.3f us\n", empty);
    std::printf("handler: 1000 x ui.data.set(path, Value(i)):    %8.3f ms\n", bySet);
    std::printf("handler: 1000 x IntSignal = i:                  %8.3f ms\n", byHandle);
    std::printf("pure script loop, 10 000 000 steps:             %8.1f ms\n", loop);
    return 0;
}

int main(int argc, char** argv) {
    std::vector<std::string> files, pluginFolders;
    std::string live;
    bool window = false, serve = false;
    for (int i = 1; i < argc; i++) {
        std::string a = argv[i];
        if (a == "--live" && i + 1 < argc) {
            live = argv[++i];
            continue;
        }
        if (a == "--test" && i + 1 < argc) {
            std::string work = std::getenv("RF_AS_WORK") ? std::getenv("RF_AS_WORK") : "out/angelscript/work";
            return runTest(argv[i + 1], work);
        }
        if (a == "--plugins" && i + 1 < argc) {
            pluginFolders.push_back(argv[++i]);
            continue;
        }
        if (a == "--compile-scripts" && i + 2 < argc) return compileScripts(argv[i + 1], argv[i + 2]);
        if (a == "--bench") return runBench();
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
    if (serve) return languageServer(pluginFolders, files);
    if (files.empty() && live.empty()) {
        std::fprintf(stderr,
                     "usage: rf_as_host [--window] [--plugins DIR] script.as...  |  rf_as_host [--window] --live FILE.rfml  |  rf_as_host --test DIR\n"
                     "       rf_as_host --language-server [--plugins DIR] [script.as...]  |  rf_as_host --compile-scripts ASSETS OUT\n");
        return 2;
    }
    Host h;
    if (!h.init()) {
        std::fprintf(stderr, "cannot start: no context or the bindings did not register\n");
        return 1;
    }
    // native plugins first: the scripts call their functions
    for (const std::string& d : pluginFolders)
        if (h.loadNativePlugins(d) < 0) std::fprintf(stderr, "cannot load the plugins of %s\n", d.c_str());
    for (const std::string& f : files)
        if (!h.load(f)) std::fprintf(stderr, "cannot load %s\n", f.c_str());
    if (!live.empty() && !h.openLive(live)) std::fprintf(stderr, "cannot open the live demo with %s\n", live.c_str());
    if (window) return runWindow(h);
    for (int i = 0; i < 3; i++) h.frame();
    std::printf("%s", dump(h).c_str());
    h.printDiagnostics();
    return 0;
}
