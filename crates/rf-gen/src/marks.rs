//! The checks of the binding marks: ownership and lifetime (`own=`,
//! `destroy=`, `life=`), nullability (`nullable`, `nonnull`, `optional`),
//! `empty`, the callback marks (`thread=`, `reenter=`) and `async=`.
//!
//! Every emitter reads these marks instead of guessing from names or doc
//! text, so a mark that is missing is an error here, and the message says
//! which mark to add and where.

use crate::spec::{Dir, Func, Item, Life, Own, Param, Reenter, Spec};

/// True when values of the struct `name` hold pointers into memory of the
/// library (strings, arrays, RfValue), so an out parameter of it needs a
/// lifetime. `pNext` does not count: the library sets it to NULL.
pub fn holds_pointers(spec: &Spec, name: &str) -> bool {
    let Some(s) = spec.struct_(name) else { return false };
    s.fields.iter().any(|f| (f.ty.ptr > 0 && f.name != "pNext") || (f.ty.base != name && holds_pointers(spec, &f.ty.base)))
}

/// A pointer, a dispatchable handle or a callback: something that can be NULL.
pub fn pointer_like(spec: &Spec, ty: &crate::spec::CType) -> bool {
    ty.ptr > 0 || spec.handle(&ty.base).is_some_and(|h| h.dispatchable) || spec.callbacks().any(|c| c.name == ty.base)
}

/// True when the doc text says NULL can be given or come back.
fn doc_says_null(doc: &str) -> bool {
    doc.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "NULL")
}

pub fn validate(spec: &Spec) -> Result<(), String> {
    for item in &spec.items {
        match item {
            Item::Handle(h) => check_handle(spec, h)?,
            Item::Callback(cb) => {
                if cb.reenter == Some(Reenter::All) && cb.thread != "owner" {
                    return Err(format!(
                        " callback {}: thread={} with reenter=all: a callback off the owner thread cannot call every function; use reenter=limited or reenter=none",
                        cb.name, cb.thread
                    ));
                }
                check_return(spec, cb)?;
                for p in &cb.params {
                    if p.life.is_some() || p.destroy.is_some() || p.nullable {
                        return Err(format!(" callback {}({}): the parameters of a callback are valid during the call; life=, destroy= and nullable are for functions", cb.name, p.name));
                    }
                }
            }
            Item::Fn(f) => check_fn(spec, f)?,
            Item::Struct(s) => {
                for field in &s.fields {
                    let like = pointer_like(spec, &field.ty) && field.name != "pNext";
                    if field.nullable && !like {
                        return Err(format!(" {}.{}: nullable is for pointers, dispatchable handles and callbacks", s.name, field.name));
                    }
                    if like && !field.nullable && doc_says_null(&field.doc) {
                        return Err(format!(" {}.{}: its doc says it can be NULL: add the mark nullable after the field name", s.name, field.name));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_handle(spec: &Spec, h: &crate::spec::Handle) -> Result<(), String> {
    match (h.own, &h.destroy) {
        (Own::Caller, None) => Err(format!(" handle {}: own=caller needs destroy=<the function that frees it>", h.name)),
        (Own::Caller, Some(d)) => {
            let f = spec.func(d).ok_or_else(|| format!(" handle {}: destroy={d} is not a function of the spec", h.name))?;
            // the handle first, or second after the dispatchable handle it belongs to (rfDestroyOwner(context, owner))
            let first = f.params.first().is_some_and(|p| p.ty.base == h.name && p.ty.ptr == 0);
            let second = f.params.len() == 2
                && spec.handle(&f.params[0].ty.base).is_some_and(|parent| parent.dispatchable)
                && f.params[1].ty.base == h.name
                && f.params[1].ty.ptr == 0;
            if !((first && f.params.len() == 1) || second) {
                return Err(format!(" handle {}: destroy={d} must take the handle (or a dispatchable parent handle and then the handle) and nothing else", h.name));
            }
            Ok(())
        }
        (_, Some(_)) => Err(format!(" handle {}: destroy= is only for own=caller", h.name)),
        _ => Ok(()),
    }
}

/// A pointer-like return says if it can be NULL.
fn check_return(spec: &Spec, f: &Func) -> Result<(), String> {
    let like = pointer_like(spec, &f.ret);
    match (like, f.ret_nullable) {
        (true, None) => Err(format!(" {}: say if the returned {} can be NULL: write `-> {} nullable` or `-> {} nonnull`", f.name, f.ret.c(), f.ret.c(), f.ret.c())),
        (false, Some(_)) => Err(format!(" {}: nullable/nonnull is for pointer, dispatchable handle and callback returns", f.name)),
        _ => Ok(()),
    }
}

/// What an out parameter gives back that needs a lifetime: memory or a
/// handle the caller must not keep longer than its life. None: a plain
/// value (a number, a struct of numbers, a weak handle).
fn needs_life(spec: &Spec, p: &Param) -> Option<&'static str> {
    if p.ty.ptr >= 2 {
        return Some("an out pointer");
    }
    if let Some(h) = spec.handle(&p.ty.base)
        && h.own != Own::Weak
    {
        return Some("a handle");
    }
    holds_pointers(spec, &p.ty.base).then_some("a struct with pointers")
}

/// Partners sit next to each other, so every binding pairs them the same
/// way: a string (in or out) is followed by its length, and the count of the
/// two-call idiom comes right before its array.
fn check_pairs(f: &Func) -> Result<(), String> {
    for (i, p) in f.params.iter().enumerate() {
        let Some(l) = p.len.as_deref() else { continue };
        let Some(j) = f.params.iter().position(|q| q.name == l) else { continue };
        let text = p.ty.base == "char" && ((p.dir == Dir::In && p.ty.ptr == 1) || (p.dir == Dir::Out && p.ty.ptr == 2));
        if text && j != i + 1 {
            return Err(format!(" {}({}): put its length {l} right after it", f.name, p.name));
        }
        if p.dir == Dir::Out && f.params[j].dir == Dir::InOut && j + 1 != i {
            return Err(format!(" {}({}): put the count {l} of the two-call idiom right before it", f.name, p.name));
        }
    }
    Ok(())
}

fn check_fn(spec: &Spec, f: &Func) -> Result<(), String> {
    let returns_result = f.ret.base == "RfResult" && f.ret.ptr == 0;
    if f.empty && !returns_result {
        return Err(format!(" {}: `empty` (may return RF_EMPTY) needs an RfResult return", f.name));
    }
    if !f.empty && f.doc.contains("RF_EMPTY") {
        return Err(format!(" {}: its doc says it may return RF_EMPTY: add the mark `empty` after thread=", f.name));
    }
    check_return(spec, f)?;
    check_pairs(f)?;
    for p in &f.params {
        let at = format!("{}({})", f.name, p.name);
        if p.dir == Dir::In {
            if p.life.is_some() || p.destroy.is_some() || p.nullable {
                return Err(format!(" {at}: life=, destroy= and nullable are for out parameters (an in pointer that may be NULL is `optional`)"));
            }
            continue;
        }
        if p.life.is_some() && p.destroy.is_some() {
            return Err(format!(" {at}: life= and destroy= both: the caller owns it (destroy=) or it is lent (life=)"));
        }
        let handle = spec.handle(&p.ty.base).filter(|_| p.ty.ptr == 1);
        match needs_life(spec, p) {
            Some(what) if p.life.is_none() && p.destroy.is_none() => {
                let owned = handle.and_then(|h| h.destroy.as_deref()).map(|d| format!(", or destroy={d} when the caller owns it")).unwrap_or_default();
                return Err(format!(" {at}: {what} given back needs its lifetime: add life=next|callback|change|context|static|borrowed{owned}"));
            }
            None if p.life.is_some() || p.destroy.is_some() => {
                return Err(format!(" {at}: a plain value needs no life= or destroy="));
            }
            _ => {}
        }
        if let Some(d) = &p.destroy {
            match handle {
                Some(h) if h.destroy.as_ref() == Some(d) => {}
                Some(h) => return Err(format!(" {at}: destroy={d}, but {} is freed with {}", h.name, h.destroy.as_deref().unwrap_or("nothing (it is not own=caller)"))),
                None => return Err(format!(" {at}: destroy= is for handles that the caller owns")),
            }
        }
        if let Some(h) = handle
            && h.own == Own::Callback
            && p.life != Some(Life::Callback)
        {
            return Err(format!(" {at}: {} is lent to a callback (own=callback): mark it life=callback", h.name));
        }
        let like = p.ty.ptr >= 2 || handle.is_some();
        if p.nullable && !like {
            return Err(format!(" {at}: nullable is for out pointers and handles"));
        }
        if like && !p.nullable && ((!p.optional && doc_says_null(&p.doc)) || (f.empty && f.params.iter().filter(|q| q.dir != Dir::In).count() == 1)) {
            return Err(format!(" {at}: it can come back NULL (or the null handle with RF_EMPTY): add the mark nullable"));
        }
    }
    // a request id is the key of an answer that comes later
    if let Some(p) = f.params.iter().find(|p| p.dir == Dir::Out && p.name == "pRequest")
        && f.asyncop.as_ref().is_none_or(|a| a.key_param != p.name)
    {
        return Err(format!(
            " {}: it gives a request id, so its answer comes later: add async=app-event|action key={}:<event field> done=<event> and/or fail=<event>",
            f.name, p.name
        ));
    }
    if let Some(a) = f.asyncop.as_ref().filter(|a| a.channel == crate::spec::Channel::Callback) {
        if !returns_result || f.thread != "owner" {
            return Err(format!(" {}: an async function returns RfResult and runs on the owner thread", f.name));
        }
        let (cb, s, _) = spec.callback_event(f, a).ok_or_else(|| {
            format!(" {}: async=callback key={}: the param must be a callback type whose events come as a `const <struct>*` param", f.name, a.key_param)
        })?;
        if cb.thread != "owner" {
            return Err(format!(" {}: async=callback needs a callback called on the owner thread ({} is not)", f.name, cb.name));
        }
        let field = s.fields.iter().find(|x| x.name == a.key_field).ok_or_else(|| format!(" {}: {} is not a field of {}", f.name, a.key_field, s.name))?;
        let values = spec.enums().find(|e| e.name == field.ty.base).ok_or_else(|| format!(" {}: {}.{} is not an enum", f.name, s.name, field.name))?;
        if a.done.is_none() || a.fail.is_some() {
            return Err(format!(" {}: async=callback needs done=<value of {}> and no fail=", f.name, values.name));
        }
        for v in [&a.done].into_iter().flatten() {
            if !values.values.iter().any(|(n, _, _)| n == v) {
                return Err(format!(" {}: {v} is not a value of {}", f.name, values.name));
            }
        }
    } else if let Some(a) = &f.asyncop {
        let (event_struct, _, event_enum) = a.channel.event_struct();
        if !returns_result || f.thread != "owner" {
            return Err(format!(" {}: an async function returns RfResult and runs on the owner thread", f.name));
        }
        let values = spec.enums().find(|e| e.name == event_enum).ok_or_else(|| format!(" {}: async={} needs the enum {event_enum}", f.name, a.channel.name()))?;
        for v in [&a.done, &a.fail].into_iter().flatten() {
            if !values.values.iter().any(|(n, _, _)| n == v) {
                return Err(format!(" {}: {v} is not a value of {event_enum}", f.name));
            }
        }
        if a.done.is_none() && a.fail.is_none() {
            return Err(format!(" {}: async= needs done=<event> and/or fail=<event>", f.name));
        }
        let key = f.params.iter().find(|p| p.name == a.key_param).ok_or_else(|| format!(" {}: key={} is not a parameter", f.name, a.key_param))?;
        let s = spec.struct_(event_struct).ok_or_else(|| format!(" {}: async={} needs the struct {event_struct}", f.name, a.channel.name()))?;
        let field = s.fields.iter().find(|x| x.name == a.key_field).ok_or_else(|| format!(" {}: {} is not a field of {event_struct}", f.name, a.key_field))?;
        let string_key = key.ty.base == "char" && field.ty.base == "char";
        if !string_key && key.ty.base != field.ty.base {
            return Err(format!(" {}: the key {} ({}) and {event_struct}.{} ({}) differ in type", f.name, key.name, key.ty.base, field.name, field.ty.base));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::spec;

    const BASE: &str = "api t 0.1.0\nenum RfResult int32_t \"\"\n  RF_SUCCESS 0 \"\"\n  RF_EMPTY 3 \"\"\nend\n";

    fn check(text: &str) -> Result<(), String> {
        let s = spec::parse(&format!("{BASE}{text}"))?;
        spec::validate(&s)
    }

    fn refused(text: &str, want: &str) {
        let e = check(text).expect_err("the spec must be refused");
        assert!(e.contains(want), "wanted {want:?} in: {e}");
    }

    #[test]
    fn a_handle_says_who_frees_it() {
        let e = spec::parse(&format!("{BASE}handle RfThing dispatchable \"\"\n")).unwrap_err();
        assert!(e.contains("own=caller destroy=<fn>"), "{e}");
        refused("handle RfThing dispatchable own=caller \"\"\n", "own=caller needs destroy=");
        refused("handle RfThing dispatchable own=caller destroy=rfFree \"\"\n", "destroy=rfFree is not a function");
        refused("handle RfThing u64 own=weak destroy=rfFree \"\"\n", "only for own=caller");
        check("handle RfThing dispatchable own=caller destroy=rfFree \"\"\nfn rfFree -> void thread=owner \"\"\n  in RfThing thing \"\"\nend\n").unwrap();
    }

    #[test]
    fn an_out_pointer_says_how_long_it_lives() {
        let f = |marks: &str| format!("fn rfName -> RfResult thread=owner \"\"\n  out const char** pName len=pLength {marks}\"\"\n  out size_t* pLength \"\"\nend\n");
        refused(&f(""), "rfName(pName): an out pointer given back needs its lifetime: add life=");
        check(&f("life=next ")).unwrap();
        refused(&f("life=next destroy=rfX "), "life= and destroy= both");
        refused("fn rfF -> RfResult thread=owner \"\"\n  out uint32_t* pCount life=next \"\"\nend\n", "a plain value needs no life=");
        refused("fn rfF -> RfResult thread=owner \"\"\n  in uint32_t count nullable \"\"\nend\n", "are for out parameters");
    }

    #[test]
    fn handles_given_back_say_who_owns_them() {
        let h = "handle RfThing dispatchable own=caller destroy=rfFree \"\"\nfn rfFree -> void thread=owner \"\"\n  in RfThing thing \"\"\nend\n";
        let make = |marks: &str| format!("{h}fn rfMake -> RfResult thread=owner \"\"\n  out RfThing* pThing {marks}\"\"\nend\n");
        refused(&make(""), "or destroy=rfFree when the caller owns it");
        check(&make("destroy=rfFree ")).unwrap();
        check(&make("life=borrowed ")).unwrap();
        refused(&make("destroy=rfOther "), "is freed with rfFree");
        let lent = "handle RfPen dispatchable own=callback \"\"\nfn rfPen -> RfResult thread=owner \"\"\n  out RfPen* pPen life=next \"\"\nend\n";
        refused(lent, "mark it life=callback");
    }

    #[test]
    fn empty_and_nullable_are_marked() {
        refused("fn rfNext -> RfResult thread=owner \"Or RF_EMPTY.\"\nend\n", "add the mark `empty`");
        check("fn rfNext -> RfResult thread=owner empty \"Or RF_EMPTY.\"\nend\n").unwrap();
        refused("fn rfCount -> uint32_t thread=owner empty \"\"\nend\n", "needs an RfResult return");
        let node = |marks: &str| format!("handle RfNode u64 own=weak \"\"\nfn rfRoot -> RfResult thread=owner empty \"\"\n  out RfNode* pNode {marks}\"\"\nend\n");
        refused(&node(""), "add the mark nullable");
        check(&node("nullable ")).unwrap();
        refused("callback RfFn -> void thread=owner reenter=all \"\"\nend\nfn rfGet -> RfFn thread=free \"\"\nend\n", "write `-> RfFn nullable` or `-> RfFn nonnull`");
        refused("struct RfS \"\"\n  const char* name \"Or NULL.\"\n  size_t nameLength \"\"\nend\n", "RfS.name: its doc says it can be NULL");
        refused("struct RfS \"\"\n  uint32_t n nullable \"\"\nend\n", "nullable is for pointers");
    }

    #[test]
    fn callbacks_say_their_thread_and_reentry() {
        let e = spec::parse(&format!("{BASE}callback RfFn -> void reenter=none \"\"\nend\n")).unwrap_err();
        assert!(e.contains("thread=owner|any|worker"), "{e}");
        let e = spec::parse(&format!("{BASE}callback RfFn -> void thread=owner \"\"\nend\n")).unwrap_err();
        assert!(e.contains("reenter=all|limited|none"), "{e}");
        refused("callback RfFn -> void thread=worker reenter=all \"\"\nend\n", "cannot call every function");
        check("callback RfFn -> void thread=worker reenter=none \"\"\nend\n").unwrap();
    }

    #[test]
    fn async_functions_name_their_answer() {
        let events = "enum RfAppEventType int32_t \"\"\n  RF_APP_EVENT_DONE 0 \"\"\n  RF_APP_EVENT_FAILED 1 \"\"\nend\nstruct RfAppEvent \"\"\n  RfAppEventType type \"\"\n  uint64_t request \"\"\nend\n";
        let f = |marks: &str| format!("{events}fn rfAsk -> RfResult thread=owner {marks}\"\"\n  out uint64_t* pRequest \"\"\nend\n");
        refused(&f(""), "add async=app-event|action key=pRequest:<event field>");
        check(&f("async=app-event done=RF_APP_EVENT_DONE fail=RF_APP_EVENT_FAILED key=pRequest:request ")).unwrap();
        refused(&f("async=app-event done=RF_APP_EVENT_NONE key=pRequest:request "), "is not a value of RfAppEventType");
        refused(&f("async=app-event done=RF_APP_EVENT_DONE key=pRequest:window "), "window is not a field of RfAppEvent");
        let e = spec::parse(&format!("{BASE}{}", f("async=app-event "))).unwrap_err();
        assert!(e.contains("key=<param>:<event field>"), "{e}");
    }

    #[test]
    fn async_callbacks_name_the_event_that_ends_them() {
        let types = "enum RfDoneType int32_t \"\"\n  RF_DONE_PROGRESS 0 \"\"\n  RF_DONE_END 1 \"\"\nend\nstruct RfDone \"\"\n  RfDoneType type \"\"\nend\n";
        let cb = |thread: &str| format!("callback RfDoneFn -> void thread={thread} reenter=none \"\"\n  in void* userData \"\"\n  in const RfDone* pEvent \"\"\nend\n");
        let f = |thread: &str, marks: &str| format!("{types}{}fn rfWork -> RfResult thread=owner {marks}\"\"\n  in RfDoneFn callback \"\"\n  in void* userData \"\"\nend\n", cb(thread));
        check(&f("owner", "async=callback key=callback:type done=RF_DONE_END ")).unwrap();
        refused(&f("owner", "async=callback key=callback:type done=RF_NOPE "), "is not a value of RfDoneType");
        refused(&f("owner", "async=callback key=callback:kind done=RF_DONE_END "), "kind is not a field of RfDone");
        refused(&f("worker", "async=callback key=callback:type done=RF_DONE_END "), "on the owner thread");
        refused(&f("owner", "async=callback key=userData:type done=RF_DONE_END "), "must be a callback type");
    }
}
