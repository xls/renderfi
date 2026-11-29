// Editor help for TypeScript and JavaScript: completion, hover docs and
// signature help for the code an editor shows. The host (host.cpp) answers
// renderfi's script host questions (RfScriptHostInfo.complete, .hover,
// .signature) with it.
//
// QuickJS keeps no types, so the answers come from declarations:
// - the API: renderfi.d.ts, which rf-gen writes from the spec (the bindings
//   give its text: rfqjs::declarations()), with the docs of the spec;
// - the host's own globals (console, setTimeout, fetch, AbortController):
//   hostDeclarations(), also written as examples/quickjs/host.d.ts;
// - the text as the editor has it now, read by the parser of the type
//   stripper (tsparse.h): its functions, classes with their members,
//   interfaces, type aliases, variables with their types or initializers,
//   and the parameters and locals of the function at the place.
// A chain such as `ui.getNodeById("a").tree.` is followed member by member
// through the declared types.
//
// Native widgets: in a class that implements NativeWidget (or that the
// text gives to registerWidget) the callbacks it does not have yet complete
// as method skeletons, and "Implement missing members" puts all of them
// in. At the top level, "New native widget" puts in a widget class and its
// registration.
#pragma once

#include <cstddef>
#include <string>
#include <utility>
#include <vector>

namespace qjscomplete {

// What an item is (the icon in the list); the values of RfScriptItemKind.
enum Kind { Text = 0, Keyword, Function, Method, Field, Property, Variable, Type, Interface, Enum, EnumMember, Constant, Namespace, Snippet };

struct Item {
    std::string label;
    Kind kind = Text;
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

List complete(const std::string& text, size_t offset, char trigger, bool typescript = true);
bool hover(const std::string& text, size_t offset, Hover& out);
bool signature(const std::string& text, size_t offset, Signature& out);

// The declarations of the host's globals (host.d.ts).
const char* hostDeclarations();

// A native widget class and its registration that run: `className`
// registered as the node type `typeName`.
std::string widgetTemplate(const std::string& className, const std::string& typeName);

} // namespace qjscomplete
