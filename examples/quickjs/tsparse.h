// TypeScript to JavaScript by type stripping, and the declarations of a
// file, for the QuickJS host of renderfi (examples/quickjs).
//
// strip() erases what only TypeScript has: type annotations, interfaces,
// type aliases, `declare`, generics, `as` and `satisfies` casts, the `!` of
// non-null assertions, `?` of optional parameters, the access modifiers of
// class members, `implements`, overload signatures, `import type` and the
// imported names that are used only as types. Erased text becomes spaces,
// so every line and every column of the JavaScript is where it was in the
// TypeScript: an error line of the JavaScript is the line in the file, and
// no source map is needed. An `enum` becomes an object (on the same lines).
//
// It does not check types. What TypeScript turns into code of its own is
// refused with a clear message (a problem with its line): parameter
// properties (`constructor(private x: number)`), namespaces with values,
// decorators, `import x = require()`, `export =` and `<T>x` casts.
//
// The same parser collects the declarations of the file (functions,
// classes and their members, variables with their types or initializers,
// interfaces, type aliases, imports), with their places and doc comments:
// the host gives actions to the top-level functions of a section, keeps
// the top-level variables over a hot reload, and completes code with them.
#pragma once

#include <cstddef>
#include <string>
#include <vector>

namespace ts {

struct Problem {
    int line = 0;   // from 1
    int column = 0; // from 1
    std::string message;
};

struct Param {
    std::string name;
    std::string type; // the annotation, or ""
    bool optional = false;
    bool rest = false;
};

enum class Kind { Function, Class, Method, Field, Getter, Variable, Const, Param, Import, Interface, TypeAlias, Enum, EnumMember, Property };

// One declaration of the file.
struct Symbol {
    std::string name;
    Kind kind = Kind::Variable;
    std::string type;      // the type annotation (or a type alias's type), or ""
    std::string init;      // the initializer (for a variable without a type), or ""
    std::vector<Param> params;
    std::string ret;       // the return type of a function or a method, or ""
    std::string container; // the class or interface of a member, or ""
    std::string heritage;  // `extends ...` and `implements ...` of a class or an interface
    std::string doc;       // the text of a /** */ comment before it
    size_t at = 0;         // the offset of the name
    size_t scopeStart = 0; // where the name can be used
    size_t scopeEnd = (size_t)-1;
    size_t bodyStart = 0, bodyEnd = 0; // a class, an interface or a function: its braces
    int line = 0;
    bool topLevel = false;
    bool exported = false;
};

struct Result {
    // The JavaScript, line for line and column for column.
    std::string js;
    std::vector<Problem> problems;
    std::vector<Symbol> symbols;
};

// Strip a TypeScript text into JavaScript. With typescript=false the text
// is JavaScript: nothing is stripped, the symbols are collected.
Result strip(const std::string& source, bool typescript = true);

} // namespace ts
