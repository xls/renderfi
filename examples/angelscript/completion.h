// Editor help for AngelScript: completion, hover docs and signature help
// for the code an editor shows, from the live engine and a light scanner of
// the text. The host (host.cpp) answers renderfi's script host questions
// (RfScriptHostInfo.complete, .hover, .signature) with it. Nothing here
// knows renderfi's C API: the docs of the API come from the generated
// bindings (rfas::doc), so this file is the part a host of another language
// writes again for its own language.
//
// Where the answers come from:
// - the engine (asIScriptEngine reflection): object types and their
//   methods and properties, global functions and properties, enums,
//   funcdefs. That includes what plugins registered while the app runs;
// - the module built from the text last (its classes, functions, globals);
// - a scanner of the text as the editor has it now: its classes with
//   their fields and methods, functions, globals, and the parameters and
//   local variables of the function at the place. It resolves chains
//   (`ui.querySelector(root, "#a").`), `this`, and `Enum::`.
//
// Native widgets: in a class that implements NativeWidget the callbacks it
// does not have yet complete as method skeletons, and "Implement missing
// members" puts all of them in. At the top level, "New native widget"
// puts in a widget class that runs and keeps the rules of the engine.
#pragma once

#include <angelscript.h>

#include <functional>
#include <string>
#include <utility>
#include <vector>

namespace ascomplete {

// What an item is (the icon in the list).
enum class Kind { Text, Keyword, Function, Method, Field, Property, Variable, Type, Interface, Enum, EnumMember, Constant, Namespace, Snippet };

struct Item {
    std::string label;
    Kind kind = Kind::Text;
    std::string detail; // a declaration or a type
    std::string insert; // what goes in; empty: the label
    std::string doc;    // rich text: a line is a paragraph, ``` a code block
    size_t caretBack = 0;
};

struct List {
    size_t start = 0; // the items replace the text from here to the place
    std::vector<Item> items;
};

struct Hover {
    size_t start = 0, end = 0;
    std::string text;
};

struct Signature {
    std::string label;
    std::vector<std::pair<size_t, size_t>> params; // bytes in label
    size_t active = 0;
    std::string doc;
};

// What there is besides the text.
struct Scope {
    asIScriptEngine* engine = nullptr;
    // The module built from this code last (may be null: the text never built).
    asIScriptModule* module = nullptr;
    // The doc of an item of the API, by key: "Context", "Context::setProperty",
    // "getFeatures", "RF_SUCCESS" (the generated rfas::doc, and the host's own).
    std::function<const char*(const std::string& key)> doc;
};

List complete(const Scope& scope, const std::string& text, size_t offset, char trigger);
bool hover(const Scope& scope, const std::string& text, size_t offset, Hover& out);
bool signature(const Scope& scope, const std::string& text, size_t offset, Signature& out);

// A method a native widget class may have (from the generated bindings).
struct WidgetMethod {
    std::string name, decl, doc;
};
void setWidgetMethods(std::vector<WidgetMethod> methods);

// A class of the text that implements NativeWidget.
struct WidgetClass {
    std::string name;
    int line = 0; // of the class line, from 1, in the text
    // its methods and the line each starts on
    std::vector<std::pair<std::string, int>> methods;
    size_t bodyEnd = 0; // the offset of its closing brace
};
std::vector<WidgetClass> widgetClasses(const std::string& text);

// The skeletons of the callbacks the widget class at `offset` does not
// have yet, each line after the first indented by `indent` ("" when there
// are none or the place is not in such a class). `caret` gets the place
// in the result for the caret (in the body of the first one).
std::string missingMembers(const std::string& text, size_t offset, const std::string& indent, size_t* caret);

// A native widget class and its registration that build and run:
// `className` registered as the node type `typeName`. With `withLoad` the
// registration is a `void load()`; else a function to call from load().
std::string widgetTemplate(const std::string& className, const std::string& typeName, bool withLoad);

} // namespace ascomplete
