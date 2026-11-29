# The binding marks, and what an emitter does with each

The marks are written in `spec/renderfi.rfspec` (its head has the syntax). `crates/rf-gen/src/marks.rs` checks them, so an emitter can trust them. The long table is in [c-and-bindings.md](../../../docs/guide/c-and-bindings.md#binding-marks-in-the-spec).

| mark | where | what the emitter does |
|---|---|---|
| `own=caller destroy=<fn>` | a handle | the wrapper type owns the handle and calls `fn` when it goes (RAII, `deinit`, a context manager) |
| `own=callback` | a handle | valid only during the callback: a script binding checks every use; a compiled binding does not let it escape |
| `own=weak` | a handle | a value type with the 64-bit id. It can be kept anywhere; a stale one gives an error |
| `destroy=<fn>` | an out parameter | the caller owns what comes back: wrap it in the owning type |
| `life=next`, `callback`, `change`, `context`, `static`, `borrowed` | an out parameter | how long a pointer given back lives. Copy strings at once unless the life is `context` or `static` |
| `len=<p>` | a pointer parameter or field | `p` holds the count or the string length. The binding takes one array or string and fills `p` |
| `len=<number>` | a pointer parameter | a fixed count: check it |
| `optional` | in: may be null; out: the caller may pass null | an overload or a default argument without it |
| `nullable` | out, field, return | null has a meaning: give the language's optional type |
| `empty` | a function | it may return `RF_EMPTY`: give an optional or a bool |
| `thread=free`, `any`, `owner` | a function | which thread may call it. Keep `owner` functions on the owner thread |
| `thread=owner`, `any`, `worker` | a callback | the thread it is called on. A script binding leaves out callbacks off the owner thread |
| `reenter=all`, `limited`, `none` | a callback | whether it may call the library |
| `async=app-event` or `action`, `key=`, `done=`, `fail=` | a function | the answer comes later as an event or an action: bind it as an awaitable where the language has them |
| `read` | a function | it changes nothing: safe for tools |
| `feature=<name>` | a function, a struct | it belongs to an optional part: register or expose it only when `rfGetFeatures` has the bit |
| `stype=<VALUE>` | a struct | the binding sets `sType`; the user never does |
| `group=<path>` | a function | the object it is a method of (`ui`, `ui.styles`, `node`, `node.tree`, `window`, `trace`). Read it through `Model::members(path)`, never from the C name |
| `as=<name>` | a function | its method name, when the rule (the name without `rf` and the group's words) gives a poor one. `Model::method(f)` gives the name either way |
| `also=<path>` | a function of a node group | also a method of that context group, with node 0 (`ui.querySelector`) |
| `group <path> handle= words=` | a line of its own | a group: the handle a root wraps, the words its method names drop, the doc of the object |

## A new mark

Add a mark when two emitters would have to guess the same fact.

1. Add the syntax to the parser, `crates/rf-gen/src/spec.rs`, and to the head of the spec.
2. Add the check to `crates/rf-gen/src/marks.rs` with a test. The error must name the function, the parameter and the mark to add.
3. Give the model a field for it (`crates/rf-gen/src/model.rs`), so no emitter reads the raw text.
4. Use it in every emitter that needs it, and add a case to `crates/rf-gen/src/snapshots.rs`.
5. Add a row to the table in the guide.
