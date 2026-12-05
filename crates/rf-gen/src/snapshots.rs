//! Emitter snapshots: what every emitter writes for a small spec that uses
//! each mark. The expected lines are written here by hand, so a change of a
//! rule shows up as a failing line, not as a file to bless.

use crate::spec;

const SPEC: &str = r#"api t 0.1.0
group ui handle=RfContext "The context."
group ui.owners words=Owner "Owners."
group node handle=RfNode words=Node "A node."
group pen handle=RfPen words=Pen "A pen."
typedef RfBool32 uint32_t ""
handle RfContext dispatchable own=caller destroy=rfDestroyContext "A context."
handle RfNode u64 own=weak "A node."
handle RfPen dispatchable own=callback "A pen, lent to a callback."
handle RfOwner u64 own=caller destroy=rfDestroyOwner "An owner."
enum RfResult int32_t ""
  RF_SUCCESS 0 ""
  RF_EMPTY 3 ""
  RF_ERROR_IO -8 ""
end
enum RfStructureType int32_t ""
  RF_STRUCTURE_TYPE_ACTION 1 ""
  RF_STRUCTURE_TYPE_INFO 2 ""
end
enum RfActionEvent int32_t ""
  RF_ACTION_CLICK 0 ""
  RF_ACTION_TIMER 20 ""
end
struct RfAction stype=RF_STRUCTURE_TYPE_ACTION "An action."
  RfStructureType sType ""
  const void* pNext ""
  RfActionEvent event ""
  const char* name ""
  size_t nameLength ""
end
struct RfInfo stype=RF_STRUCTURE_TYPE_INFO "Info."
  RfStructureType sType ""
  const void* pNext ""
  const char* title nullable "NULL: no title."
  size_t titleLength ""
end
callback RfWakeFn -> void thread=any reenter=none "Wake up."
  in void* userData ""
end
callback RfTickFn -> void thread=owner reenter=all "Tick."
  in void* userData ""
  in uint32_t count ""
end
fn rfCreateContext -> RfResult thread=free group=ui ""
  out RfContext* pContext destroy=rfDestroyContext ""
end
fn rfDestroyContext -> void thread=owner group=ui ""
  in RfContext context ""
end
fn rfGetLastError -> RfResult thread=free group=ui ""
  in RfContext context ""
  out const char** pMessage len=pLength life=next ""
  out size_t* pLength ""
end
fn rfNextAction -> RfResult thread=owner empty group=ui "The next action, or RF_EMPTY."
  in RfContext context ""
  out RfAction* pAction life=next ""
end
fn rfGetRoot -> RfResult thread=owner empty group=ui "The root, or RF_EMPTY."
  in RfContext context ""
  out RfNode* pNode nullable ""
end
fn rfGetName -> RfResult thread=owner group=node as=name "A name."
  in RfContext context ""
  in RfNode node ""
  out const char** pName len=pLength life=change ""
  out size_t* pLength ""
end
fn rfGetChildren -> RfResult thread=owner group=node as=children ""
  in RfContext context ""
  in RfNode node ""
  inout uint32_t* pCount ""
  out RfNode* pChildren len=pCount optional ""
end
fn rfSetInfo -> RfResult thread=owner group=ui ""
  in RfContext context ""
  in const RfInfo* pInfo ""
end
fn rfCreateOwner -> RfResult thread=owner group=ui.owners ""
  in RfContext context ""
  in const char* name len=nameLength ""
  in size_t nameLength ""
  out RfOwner* pOwner destroy=rfDestroyOwner ""
end
fn rfDestroyOwner -> RfResult thread=owner group=ui.owners ""
  in RfContext context ""
  in RfOwner owner ""
end
fn rfSetTimer -> RfResult thread=owner async=action done=RF_ACTION_TIMER key=name:name group=ui "Start a timer."
  in RfContext context ""
  in const char* name len=nameLength ""
  in size_t nameLength ""
  in uint32_t intervalMs ""
end
fn rfOnTick -> RfResult thread=owner group=ui ""
  in RfContext context ""
  in RfTickFn callback optional ""
  in void* userData optional ""
end
fn rfSetWake -> RfResult thread=owner group=ui ""
  in RfContext context ""
  in RfWakeFn callback optional ""
  in void* userData optional ""
end
fn rfPenLine -> RfResult thread=owner group=pen ""
  in RfPen pen ""
  in float x ""
end
"#;

fn parsed() -> spec::Spec {
    let s = spec::parse(SPEC).unwrap();
    spec::validate(&s).unwrap();
    s
}

fn has(text: &str, lines: &[&str]) {
    for l in lines {
        assert!(text.contains(l), "missing:\n{l}\n--- in ---\n{text}");
    }
}

#[test]
fn c_header_says_the_marks() {
    let h = crate::emit_c::header(&parsed());
    has(&h, &[
        "/* A context. [own: caller, destroy: rfDestroyContext] */",
        "/* A pen, lent to a callback. [own: callback] */",
        "/* Wake up. [thread: any, reenter: none] */",
        "    const char* title; /* NULL: no title. [nullable] */",
        "/* The next action, or RF_EMPTY. [thread: owner] [may return RF_EMPTY]",
        " * pName (out, len=pLength, life=change)",
        " * pContext (out, destroy=rfDestroyContext)",
        "/* Start a timer. [thread: owner] [async: the answer comes as an RfAction whose event is RF_ACTION_TIMER, with RfAction.name = name]",
    ]);
}

#[test]
fn json_has_the_marks() {
    let j = crate::emit_json::schema(&parsed());
    has(&j, &[
        "\"own\": \"caller\", \"destroy\": \"rfDestroyContext\"",
        "\"thread\": \"any\", \"reenter\": \"none\"",
        "\"empty\": true",
        "\"async\": {\"channel\": \"action\", \"done\": \"RF_ACTION_TIMER\", \"fail\": null, \"keyParam\": \"name\", \"keyField\": \"name\"}",
        "\"life\": \"change\", \"destroy\": null",
        "\"nullable\": true",
    ]);
}

#[test]
fn cpp_frees_owned_results_and_has_optional_and_futures() {
    let h = crate::emit_cpp::header(&parsed());
    has(&h, &[
        "class Owner {",
        "    ~Owner() { if (h_) rfDestroyOwner(parent_, h_); }",
        "    Owner create(std::string_view name) const { RfOwner pOwner{}; check(ctx_, rfCreateOwner(ctx_, name.data(), name.size(), &pOwner), \"rfCreateOwner\"); return Owner(ctx_, pOwner); }",
        "    std::optional<RfAction> nextAction() { RfAction pAction{}; pAction.sType = RF_STRUCTURE_TYPE_ACTION; if (check(ctx_, rfNextAction(ctx_, &pAction), \"rfNextAction\") == RF_EMPTY) return std::nullopt; return pAction; }",
        "    Node getRoot() {",
        "    /// A name. [The result is valid until what it describes changes.]",
        "    std::string_view name() const {",
        "    std::vector<Node> children() const {",
        "class Node {",
        "class UiOwners {",
        "    UiOwners owners;",
        "        owners = UiOwners(ctx_);",
        "class Pending {",
        "    std::future<ActionAnswer> setTimer(RfContext context, std::string_view name, uint32_t intervalMs) {",
        "    void feed(const RfAction& e) {",
        "class Pen {",
    ]);
}

#[test]
fn python_has_none_with_blocks_and_futures() {
    let p = crate::emit_python::binding(&parsed());
    has(&p, &[
        "def next_action(lib, context):",
        "    if _ok(lib, context, lib.rfNextAction(context, ctypes.byref(pAction)), \"rfNextAction\") == RF_EMPTY:\n        return None\n    return pAction",
        "    return pNode.value",
        "def create_owner(lib, context, name):",
        "    return Owned(lib.rfDestroyOwner, pOwner, context)",
        "def create_context(lib):",
        "    return Owned(lib.rfDestroyContext, pContext, None)",
        "class Context:",
        "        self.owners = UiOwners(self)",
        "    def get_root(self):",
        "        return Node(ui, pNode.value)",
        "    def children(self):",
        "class UiOwners:",
        "    def create(self, name):",
        "class Pending:",
        "    def set_timer(self, lib, context, name, intervalMs):",
        "        return self._wait(RfAction, RF_ACTION_TIMER, None, lambda e: _text(e, \"name\"), _key(name))",
    ]);
}

#[test]
fn swift_has_optionals_owners_async_and_sendable() {
    let s = crate::emit_swift::binding(&parsed());
    has(&s, &[
        "public func nextAction() throws -> RfAction? {",
        "        if res__ == Int32(RF_EMPTY.rawValue) { return nil }\n        ui.pending.feed(pAction_)",
        "public final class Owner {",
        "        rfDestroyOwner(context.handle, handle)",
        "public func create(_ name: String) throws -> Owner {",
        "public var owners: UiOwners { UiOwners(ui: self) }",
        "public func setTimerAsync(_ name: String, _ intervalMs: UInt32) async throws -> ActionAnswer {",
        "public typealias WakeHandler = @Sendable () -> Void",
        "public typealias TickHandler = (UInt32) -> Void",
        "    public var title: String?",
    ]);
}

#[test]
fn angelscript_follows_the_marks() {
    let out = crate::emit_angelscript::generate(&parsed());
    // made and freed by the host; a callback off the owner thread cannot run a script
    let ruled: Vec<&str> = out.ruled.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(ruled, ["rfCreateContext", "rfDestroyContext", "rfSetWake"]);
    assert!(out.unbound.is_empty(), "{:?}", out.unbound);
    has(&out.predefined, &["Node getRoot();", "bool nextAction(Action &out action);", "Owner create(const string &in name);", "UiOwners@ get_owners() property;", "string name();", "void onTick(TickFn@+ callback);"]);
    // a lent handle is checked on every call; a nullable string field is NULL when empty
    has(&out.source, &["if (!checkLive(self, \"Pen\")) return;", "c.title = m.title.empty() ? nullptr : m.title.data();"]);
}

#[test]
fn quickjs_follows_the_marks() {
    let out = crate::emit_quickjs::generate(&parsed());
    // the same rules as AngelScript leave out the same functions
    let ruled: Vec<&str> = out.ruled.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(ruled, ["rfCreateContext", "rfDestroyContext", "rfSetWake"]);
    assert!(out.unbound.is_empty(), "{:?}", out.unbound);
    has(&out.dts, &[
        "    interface Context {",
        "        readonly owners: UiOwners;",
        "        nextAction(): Action | undefined;",
        "        getRoot(): Node | undefined;",
        "        setTimerAsync(name: string, intervalMs: number): Promise<Action>;",
        "        onTick(callback?: TickFn | null): void;",
        "    type TickFn = (count: number) => void;",
        "    type ActionEvent = \"click\" | \"timer\";",
        "        title: string | null;",
        "    interface Node {",
        "        name(): string;",
        "        children(): Node[];",
        "    interface Pen {",
        "        line(x: number): void;",
        "declare const ui: rf.Context;",
    ]);
    // a lent handle is checked on every call; an owner is a number; the async form waits for the action
    has(&out.source, &[
        "if (!getHandle(js, this_val, g_class_RfPen, \"Pen\", true, &self)) return JS_EXCEPTION;",
        "return newNum(js, o3);",
        "return pendingAnswer(js, Channel::Action, (int32_t)RF_ACTION_TIMER, (int32_t)-1, std::move(key), &k_rfSetTimer);",
    ]);
}

#[test]
fn rust_and_abi_use_the_shared_table() {
    let s = parsed();
    let r = crate::emit_rust::abi(&s);
    has(&r, &["pub type PFN_rfGetName = unsafe extern \"C\" fn(RfContext, RfNode, *mut *const c_char, *mut usize) -> RfResult;", "/// A context. \\[own: caller, destroy: rfDestroyContext\\]"]);
    let l = crate::abi::layouts(&s);
    let info = l.iter().find(|l| l.name == "RfInfo").unwrap();
    assert_eq!((info.size, info.align), (32, 8));
}
