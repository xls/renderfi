// The live-script demo of the script hosts (rf_as_host --live, rf_qjs_host
// --live): a code editor shows the script section of a component next to
// two instances of the component. A change is applied with rfReloadScript
// when the user stops typing for a moment. Problems of the script (errors
// of the build, errors while it runs) show in the editor at their lines.
//
// It uses only the C API, so every host shares it: the host gives the
// actions "live.edit" and "live.apply" to handle(), and calls sync() once
// per frame. The language parts stay in the host: the build and the run
// (its script host callbacks), and the answers of the editor (complete,
// hover and signature, which rfCodeEditorAttachScript connects).
#pragma once

#include <renderfi/renderfi.h>

#include <cstdint>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <functional>
#include <string>
#include <vector>

namespace rflive {

struct Problem {
    int line = 0; // in the script text, from 1 (0: not known)
    int column = 0;
    RfSeverity severity = RF_SEVERITY_ERROR;
    std::string message;
};

class LiveEditor {
public:
    RfContext ui = nullptr;
    RfScript script = 0;
    RfNode editor = 0;
    // How often a text of the editor was applied.
    int applied = 0;
    // The problems the editor shows now.
    std::vector<Problem> problems;
    // The pause after the last key before the text is applied.
    static constexpr uint32_t kDelayMs = 250;
    // Called after a text builds, and once after open (the AngelScript host
    // runs the checklist of native widgets here). Optional.
    std::function<void(RfScript)> built;
    // Called with a line to print. Optional.
    std::function<void(const std::string&)> log;

    // Load the components file, show its component twice, and put the
    // script of the component into the editor. `language` is the name of
    // the editor's syntax ("cpp", "typescript").
    bool open(RfContext context, const std::string& path, const std::string& language) {
        ui = context;
        std::filesystem::path file(path);
        std::string dir = file.parent_path().empty() ? "." : file.parent_path().string();
        std::string name = file.filename().string();
        // --live shows the <script> section of components; a script file is
        // run with --window and hot reloads when it is saved
        if (file.extension() != ".rfml") {
            std::fprintf(stderr,
                         "--live takes a .rfml file of components with a <script> section, not %s\n"
                         "  for example: --window --live examples/%s/live/counter.rfml\n"
                         "  a script file runs with --window %s (it reloads when you save it)\n",
                         path.c_str(), language == "typescript" ? "quickjs" : "angelscript", path.c_str());
            return false;
        }
        if (rfCodeEditorRegister(ui) < 0) return false;
        // the file is an asset: renderfi watches it and loads it again when it changes
        if (rfSetAssetDirectory(ui, dir.data(), dir.size()) < 0 || rfLoadComponentsFile(ui, name.data(), name.size()) < 0) {
            const char* why = nullptr;
            size_t n = 0;
            rfGetLastError(ui, &why, &n);
            std::fprintf(stderr, "cannot load %s: %.*s\n", path.c_str(), (int)n, why ? why : "");
            return false;
        }
        std::string panelMarkup = R"(
<box id="live" style="flex-direction: row; flex-grow: 1; gap: 12; padding: 12">
  <box id="live-preview" style="flex-direction: column; gap: 12; width: 300">
    <text style="font-size: 16">Live script</text>
    <text style="white-space: normal">Two instances of one component: the second starts at 5 and counts by 2. Its script is on the right: change it, and it is applied when you stop typing.</text>
    <live-counter id="counter-a"/>
    <live-counter id="counter-b" count="5" step="2"/>
    <text id="live-status" style="white-space: normal"/>
  </box>
  <code-editor id="live-editor" language=")" +
                                  language + R"(" on-change="live.edit" on-request="live.edit" style="flex-grow: 1"/>
</box>)";
        RfNode panel = 0;
        if (rfLoadMarkup(ui, panelMarkup.data(), panelMarkup.size(), &panel) < 0) return false;
        RfNode main = 0;
        rfGetNodeById(ui, "host-main", 9, &main);
        rfAppendChild(ui, main, panel);
        rfGetNodeById(ui, "live-editor", 11, &editor);
        // the script the editor shows: the first one that belongs to a component
        uint32_t count = 0;
        rfEnumerateScripts(ui, &count, nullptr);
        std::vector<RfScript> ids(count);
        if (count) rfEnumerateScripts(ui, &count, ids.data());
        for (uint32_t i = 0; i < count && !script; i++) {
            RfScriptInfo info{};
            if (rfGetScriptInfo(ui, ids[i], &info) == RF_SUCCESS && info.component) script = ids[i];
        }
        sync();
        // region: attach-editor
        // the editor asks the host: completion, the doc beside the list and
        // on hover, signature help (rfCodeEditorNextEvent answers them)
        RfCodeEditorScriptInfo attach{};
        attach.sType = RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO;
        attach.script = script;
        rfCodeEditorAttachScript(ui, editor, &attach);
        // endregion
        if (built && script) built(script);
        showProblems();
        return script != 0 && editor != 0;
    }

    // An action of the UI: true when it was one of the demo's.
    bool handle(const std::string& action) {
        if (!script) return false;
        if (action == "live.edit") {
            edited();
            return true;
        }
        if (action == "live.apply") {
            apply();
            return true;
        }
        return false;
    }

    std::string text() const {
        const char* p = nullptr;
        size_t n = 0;
        if (!editor || rfCodeEditorGetText(ui, editor, &p, &n) < 0 || !p) return "";
        return std::string(p, n);
    }

    // The editor's text changed (its on-change action): start the pause
    // again. A timer of the same name replaces the one that runs.
    void edited() {
        RfCodeEvent e{};
        e.sType = RF_STRUCTURE_TYPE_CODE_EVENT;
        bool changed = false;
        while (rfCodeEditorNextEvent(ui, editor, &e) == RF_SUCCESS) changed = changed || e.type == RF_CODE_EVENT_CHANGE || e.type == RF_CODE_EVENT_RESYNC;
        // (a text the host put there itself is not a change to apply)
        if (changed && text() != source_) pause();
    }

    void pause() {
        static const char kApply[] = "live.apply";
        rfSetTimer(ui, kApply, sizeof kApply - 1, kDelayMs, 0);
    }

    // The pause is over: give the editor's text to the script section.
    // When it does not build, renderfi keeps the old code running.
    RfResult apply() {
        std::string code = text();
        source_ = code;
        RfResult r = rfReloadScript(ui, script, code.data(), code.size());
        if (r >= 0 && built) built(script);
        applied++;
        showProblems();
        if (r >= 0 && log) log("applied the script");
        return r;
    }

    // Every frame: the section's text changed without the editor (the
    // .rfml file was saved by another program): show the new text. And
    // show problems that came up while the script ran.
    void sync() {
        if (!script) return;
        RfScriptInfo info{};
        if (rfGetScriptInfo(ui, script, &info) != RF_SUCCESS) return;
        if (source_.size() != info.sourceLength || std::memcmp(source_.data(), info.source, info.sourceLength) != 0) {
            source_.assign(info.source, info.sourceLength);
            rfCodeEditorSetText(ui, editor, source_.data(), source_.size());
            shown_ = "?";
        }
        showProblems();
    }

    // Put the section's diagnostics into the editor: a squiggle under the
    // line (the message shows when the pointer rests on it) and a red dot
    // in the gutter. The first problem shows below the preview.
    void showProblems() {
        if (!script) return;
        uint32_t count = 0;
        rfGetScriptDiagnostics(ui, script, &count, nullptr);
        std::vector<RfScriptDiagnostic> raw(count);
        if (count) rfGetScriptDiagnostics(ui, script, &count, raw.data());
        std::vector<Problem> now;
        std::string signature;
        for (uint32_t i = 0; i < count; i++) {
            Problem p{(int)raw[i].line, (int)raw[i].column, raw[i].severity, std::string(raw[i].message, raw[i].messageLength)};
            signature += std::to_string(p.line) + ":" + p.message + "\n";
            now.push_back(std::move(p));
        }
        if (signature == shown_) return;
        shown_ = signature;
        problems = now;
        // the lines of the text, for the ends of the squiggles
        std::string code = text();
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
        for (const Problem& p : problems) {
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
        rfCodeEditorSetDiagnostics(ui, editor, marks.data(), (uint32_t)marks.size());
        rfCodeEditorSetMarkers(ui, editor, dots.data(), (uint32_t)dots.size());
        std::string status = "The script runs.";
        if (!problems.empty()) {
            const Problem& first = problems[0];
            status = std::to_string(problems.size()) + (problems.size() == 1 ? " problem" : " problems") + ", line " + std::to_string(first.line) + ": " + first.message;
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
    std::string source_;
    // What showProblems showed last (to do nothing when nothing changed).
    std::string shown_ = "?";
};

} // namespace rflive
