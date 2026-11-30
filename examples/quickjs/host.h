// The QuickJS host of renderfi: JavaScript and TypeScript (see host.cpp).
#pragma once

#include "renderfi_qjs.h"
#include "tsparse.h"
#include "../scripting/live_editor.h"

#include <atomic>
#include <chrono>
#include <filesystem>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace qjshost {

namespace fs = std::filesystem;
using Clock = std::chrono::steady_clock;

// The MIME types of the host: TypeScript (stripped to JavaScript) and JavaScript.
extern const char kScriptTypes[];

bool isTypeScript(const std::string& mimeOrPath);

// What the compile stage makes of a text: QuickJS bytecode of a module and
// the top-level names of the text. It can be written as bytes (the cache)
// and read back on any thread; only load() touches the JS runtime.
struct Built {
    std::string name;                // the module name (the file and the section)
    std::vector<uint8_t> bytecode;   // JS_WriteObject of the compiled module
    std::vector<std::string> names;  // top-level declarations: functions, classes, variables
    std::vector<std::string> mutables; // top-level `let` and `var`: kept over a hot reload
    std::vector<uint8_t> save() const;
    static bool restore(const uint8_t* p, size_t n, Built& out);
};

// The problems of a build, with lines in the text.
struct BuildProblem {
    int line = 0, column = 0;
    std::string message;
};

// Build a text into a module (any thread: a JS runtime of its own).
// `firstLine` is the line of the file where the text starts.
bool build(const std::string& source, bool typescript, const std::string& moduleName, int firstLine, Built& out, std::vector<BuildProblem>& problems);

// A module that runs: its namespace and what the build knew of it.
struct Module {
    std::string name; // the module name (a stack names it)
    std::string file; // the file for messages
    int firstLine = 1;
    JSValue ns = JS_UNDEFINED; // the module namespace
    std::vector<std::string> names, mutables;
};

// A script file loaded as a plugin, with its own owner.
struct Plugin {
    std::string path;
    std::string name;
    RfOwner owner = 0;
    Module module;
    fs::file_time_type mtime{};
};

// A script section of markup (<script type="text/typescript">) that runs.
struct Section {
    RfScript id = 0;
    Module module;
};

// A timer of setTimeout and setInterval.
struct Timer {
    uint32_t id = 0;
    Clock::time_point due;
    int intervalMs = -1; // -1: once
    JSValue fn = JS_UNDEFINED;
    std::vector<JSValue> args;
};

class Host {
public:
    RfContext ui = nullptr;
    JSRuntime* rt = nullptr;
    JSContext* js = nullptr;
    RfNode root = 0;
    std::vector<std::unique_ptr<Plugin>> plugins;
    std::map<RfScript, Section> sections;
    std::map<uint32_t, Timer> timers;
    uint32_t nextTimer = 1;
    // Where module paths that are not absolute start (the asset folder, or ".").
    std::string baseDir = ".";
    // The generation of each imported file: a changed file gets a new module.
    std::map<std::string, int> fileGenerations;
    std::map<std::string, fs::file_time_type> fileTimes;
    // Who imports each file: module names (of sections, plugins and files).
    std::map<std::string, std::vector<std::string>> importers;
    std::thread::id ownerThread = std::this_thread::get_id();
    std::atomic<int> sourceBuilds{0}, cachedBuilds{0};
    // Locks builds out (the test holds it to keep a deferred build waiting).
    std::mutex compileLock;
    float width = 1024, height = 768;
    bool quiet = false;
    bool quit = false;
    // The last lines print() and console.log() gave (the test reads them).
    std::vector<std::string> printed;
    // The live-script demo (--live FILE.rfml): a component's script section
    // in a code editor next to the running component, applied as you type
    // (examples/scripting/live_editor.h, shared with the AngelScript host).
    rflive::LiveEditor live;

    bool init();
    ~Host();

    // Script files as plugins.
    Plugin* load(const std::string& path);
    bool reload(Plugin& p);
    void unload(Plugin& p);
    void watch();
    // Load a components file and show its component next to its script in
    // the editor (--live).
    bool openLive(const std::string& path);

    // A frame without a window: timers, layout, paint into a render
    // target (so script widgets paint), then the actions go to the scripts.
    void frame();
    void dispatch();
    // Run the Promise jobs (microtasks) and the timers that are due.
    void runJobs();
    void runTimers();
    void printDiagnostics();
    void log(const std::string& line);

    // Evaluate a text as a module (for the test and the bench): its namespace, or undefined.
    JSValue evalModule(const std::string& code, const std::string& name);

    // Call a function of a module by name with the owner current; false when it threw.
    bool callModule(Module& m, RfOwner owner, const char* fn, int argc, JSValue* argv, JSValue* result = nullptr);

    // The value of a top-level variable of a module (through its __rf_get).
    JSValue moduleValue(Module& m, const char* name);

    Section* section(RfScript id);
    void reportSection(const Section& s, RfSeverity severity, int fileLine, int column, const std::string& message, RfNode about = 0);
    // A thrown value in code of a section: a diagnostic at its line.
    void reportException(const Module& m, RfScript section, RfOwner owner, JSValueConst exception, RfNode about = 0);
    // The line in `module` (a module name) of the first frame of a stack, or 0.
    static int lineIn(const std::string& stack, const std::string& module, int* column);

    std::string version() const { return version_; }

    // Script host callbacks (rfRegisterScriptHost).
    static RfResult RF_CALL sectionLoad(void* user, const RfScriptInfo* info);
    static void RF_CALL sectionUnload(void* user, const RfScriptInfo* info);
    static RfResult RF_CALL sectionReload(void* user, const RfScriptInfo* info, const char* old, size_t oldLength);
    static RfResult RF_CALL sectionCall(void* user, const RfScriptInfo* info, RfNode instance, const RfAction* action);
    static RfResult RF_CALL sectionCompile(void* user, const RfScriptCompileInfo* info, RfScriptArtifact* out);
    static void RF_CALL artifactFree(void* user, void* artifact);
    static RfResult RF_CALL assistComplete(void* user, const RfScriptQuery* q);
    static RfResult RF_CALL assistHover(void* user, const RfScriptQuery* q);
    static RfResult RF_CALL assistSignature(void* user, const RfScriptQuery* q);

    // Start a built module (owner thread): read the bytecode, load its
    // imports, run its top-level code and the jobs it queued.
    bool start(const Built& b, Module& m, RfScript section, RfOwner owner);
    // Copy the top-level `let` and `var` of one module into another (hot reload).
    void copyState(Module& from, Module& to);
    void drop(Module& m);
    // Build the text of a section again and start it, with its state (an
    // imported file changed; the text is the same, so renderfi does not ask).
    bool reloadSection(RfScript id);

private:
    std::string version_;
    std::atomic<unsigned> moduleCount_{0};
    bool buildFile(const std::string& path, Built& b, RfOwner owner);
};

// The deadline of the script call that runs (the interrupt handler stops it after it).
struct Deadline {
    Clock::time_point saved;
    explicit Deadline(int ms = 2000);
    ~Deadline();
};

std::string readFile(const std::string& path, bool* ok);

} // namespace qjshost
