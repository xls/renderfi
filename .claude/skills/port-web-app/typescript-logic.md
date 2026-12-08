# Keep the logic in TypeScript, or port it to Rust

A React app's logic can stay TypeScript: the QuickJS host
([typescript.md](../../../docs/guide/typescript.md)) runs `<script type="text/typescript">`
sections and `.ts` files, with `fetch`, `AbortController`, timers, Promises
and typed declarations of the API (`bindings/quickjs/renderfi.d.ts`). The
markup and the CSS are ported as SKILL.md says either way. Decide per piece of code:

| the code | where it goes |
|---|---|
| event handlers, form logic, a reducer, validation, routing decisions | TypeScript: it runs once per event; a handler that writes hundreds of signals costs a fraction of a millisecond |
| fetch calls, JSON to signals, retries, AbortController | TypeScript (`fetch` is there); or rf-net from Rust |
| what React computed each render (`useMemo`, derived values) | neither: an expression in the markup or a computed signal (`ui.data.setComputed`) |
| React's render model: components that run again on each change, a virtual DOM and its diff | neither: the markup is the tree and signals say what changed. Do not run React or a virtual DOM in QuickJS: each change would build and compare trees in an interpreter |
| a list (`items.map(...)`) | the markup: `<repeat>` over a list signal; a handler changes rows, it does not build the list again |
| animation, layout, drawing, anything per frame | neither: CSS transitions, motion values, native widgets; never a script loop per frame |
| heavy computation: parsing big files, sorting 100 000 rows, search indexes, image work | Rust (the app or a plugin): QuickJS is an interpreter, many times slower than Rust for pure computation |
| a custom control that draws itself | a native widget: in Rust for a big one, in TypeScript (a class with `paint`, `measure`, `event`) for a small one |

The steps for TypeScript logic:

1. Copy the module of the logic; replace `document`, `window` and React
   state setters with the renderfi API: `ui.getNodeById`, `node.set`, and
   signals (`const count = ui.data.signal("count", 0); count.value++`).
2. Turn each handler that markup calls into a top-level function of a
   section (`on-click="add"` calls `add(self, action)`), or handle the
   actions in `onAction` of a script file.
3. Keep imports between your own files as relative paths with `.ts`
   (packages from npm do not load: port what you need, or do it in Rust).
4. The host runs the TypeScript subset of Node, Deno and Bun (types are
   erased, not compiled). Things outside it (parameter properties,
   namespaces with values, decorators, `import =`, `export =`, `<T>x`
   casts) are rewritten by hand.
5. Type-check with `tsc --noEmit` and the tsconfig of `examples/quickjs`:
   it sets `erasableSyntaxOnly`, so `tsc` reports the constructs of step 4
   with their lines before the host loads the file. A project that already
   builds with `tsc` or esbuild can load the `.js` output instead.

The rule in one line: handlers in QuickJS are cheap, a React render model in an interpreter is not. See [What not to port to the interpreter](../../../docs/guide/typescript.md#what-not-to-port-to-the-interpreter).

Measure when in doubt: `scripts/build_quickjs_example.sh --bench` prints
what a handler and a loop cost; compare with
`cargo run --release -p renderfi --example script_cost`.
