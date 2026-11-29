"""The Python code of docs/guide/c-and-bindings.md.

    cargo build --release -p rf-capi
    python3 examples/python/guide.py
"""
import ctypes
import os
import sys
import threading
import time

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))

# region: py-helpers
import renderfi as rf

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", lib_name))  # every function has its types

def check(result):
    """Negative results are errors. rfGetLastError has the details of a parse error."""
    if result < 0:
        raise RuntimeError(f"renderfi call failed: {result}")
    return result

keep = []  # ctypes does not keep the bytes of a string value alive: hold them here

def value(text):
    v = rf.string_value(text)
    keep.append(v)
    return v

def field(name, text):
    f = rf.RfField(name=name, value=value(text))  # a str sets the pointer and the length
    keep.append(f)  # it holds the bytes of name
    return f

def set_property(ctx, node, prop, text):
    check(lib.rfSetProperty(ctx, node, rf.atom(lib, ctx, prop), ctypes.byref(value(text))))

def make(ctx, parent, type_name, classes=None, css=None, text=None):
    """A node with its place and looks in one call. parent 0: no parent. None: not set."""
    ci = rf.RfNodeCreateInfo(sType=rf.RF_STRUCTURE_TYPE_NODE_CREATE_INFO, parent=parent)
    ci.typeName, ci.typeNameLength = rf.chars(type_name)
    if classes is not None:
        ci.classes, ci.classesLength = rf.chars(classes)
    if css is not None:
        ci.style, ci.styleLength = rf.chars(css)
    if text is not None:
        ci.text, ci.textLength = rf.chars(text)
    node = rf.RfNode()
    check(lib.rfCreateNode(ctx, ctypes.byref(ci), ctypes.byref(node)))
    return node
# endregion

# region: py-setup
MARKUP = """
<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>
  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>
  <text id='title'>{title} ({len(files)} files)</text>
  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>
  <canvas src='plot' style='height: 60; background-color: #111317'/>
</box>
"""

def setup(ctx):
    """Load markup, style it, fill its data, and add a button made in code."""
    root = rf.RfNode()
    p, n = rf.utf8(MARKUP)
    if lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)) != rf.RF_SUCCESS:
        raise RuntimeError("markup: " + rf.last_error(lib, ctx))
    check(lib.rfSetRoot(ctx, root))

    name, css = rf.utf8("theme"), rf.utf8(".btn:hover { background-color: #454953 }")
    check(lib.rfSetStylesheet(ctx, name[0], name[1], css[0], css[1]))

    # the state is in signals: the markup reads them in braces
    rf.set_signal(lib, ctx, "title", "Hello from Python")
    rf.set_list(lib, ctx, "files", [("a", {"name": "main.py"}), ("b", {"name": "renderfi.py"})])

    # markup gives no handles to its nodes: keep the handles of nodes you make yourself
    button = make(ctx, root, "box", classes="btn")
    set_property(ctx, button, "on-click", "go")
    make(ctx, button, "text", text="Go")
    return root, button
# endregion

# region: py-signals
class Cart(rf.Model):
    """Signals as attributes: reading reads the signal, setting writes it."""
    price = rf.signal("cart.price", 2.5)
    qty = rf.signal("cart.qty", 2)
    total = rf.signal("cart.total")  # a computed signal: see below

def signals(ctx):
    cart = Cart(lib, ctx)
    # a value that follows from other values is a computed signal: an expression,
    # with no code and no list of dependencies
    rf.set_computed(lib, ctx, "cart.total", "cart.price * cart.qty")
    saves = []

    @cart.watch("cart.total")  # a watch: for work outside the UI (save, send)
    def save(change):
        saves.append(change.value)

    cart.qty = 4
    assert cart.total == 10, cart.total  # true at once: computed when it is read
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # the readers follow here, and the watch runs once
    assert saves == [10], saves
    cart.close()
# endregion

# region: py-input
def click(ctx, node):
    """Click a node like a user. Returns the names of the actions it caused."""
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # input needs a layout
    r = rf.RfRect()
    check(lib.rfGetLayout(ctx, node, ctypes.byref(r)))
    e = rf.RfInputEvent()
    e.x, e.y = r.x + r.width / 2, r.y + r.height / 2
    for kind in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        e.type = kind
        check(lib.rfInput(ctx, ctypes.byref(e)))
    names = []
    a = rf.RfAction()
    while lib.rfNextAction(ctx, ctypes.byref(a)) == rf.RF_SUCCESS:  # RF_EMPTY when done
        names.append(ctypes.string_at(a.name, a.nameLength).decode())  # copy: valid until the next input or update
    return names
# endregion

# region: py-marks
def marks():
    """The helpers made from the spec's marks: a context freed by `with`, None
    for RF_EMPTY, and a future for an answer that comes later."""
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:  # rfDestroyContext at the end of the block
        assert rf.get_root(lib, ctx) is None  # no root yet: RF_EMPTY
        pending = rf.Pending()
        due = pending.set_timer(lib, ctx, "tick", 1, 0)  # no asyncio loop runs: a concurrent future
        while not due.done():
            time.sleep(0.005)
            check(lib.rfUpdate(ctx, 100.0, 100.0))  # rfUpdate queues the timer's action
            while (action := rf.next_action(lib, ctx)) is not None:
                pending.feed(action)  # the answer completes the future
        return due.result().texts["name"]
# endregion

# region: py-bulk
def bulk(ctx, parent):
    """Bulk set: CSS text for a node, and many typed properties of a node in one call.
    Each call is checked first, so a bad part changes nothing."""
    card = make(ctx, parent, "box", classes="panel wide", css="padding: 8px 16px; margin: 0 auto")
    css, n = rf.utf8("color: #ffa040; flex: 1")  # like the style attribute of HTML
    check(lib.rfSetStyle(ctx, card, css, n))
    bad, n = rf.utf8("color: #ff0000; width: wide")
    assert lib.rfSetStyle(ctx, card, bad, n) == rf.RF_ERROR_INVALID_ARGUMENT  # the color stays
    props = (rf.RfPropertyValue * 2)()  # a property by name, or by atom when `property` is not 0
    for p in props:
        p.sType = rf.RF_STRUCTURE_TYPE_PROPERTY_VALUE
    props[0].name, props[0].nameLength = rf.chars("opacity")
    props[0].value = value("0.9")
    props[1].property = rf.atom(lib, ctx, "on-click")
    props[1].value = value("open.card")
    check(lib.rfSetProperties(ctx, card, props, 2))
    return card
# endregion

# region: py-draw
def draw(ctx):
    """A canvas takes draw commands. An image takes premultiplied 0xAARRGGBB pixels."""
    cmds = (rf.RfDrawCommand * 3)()
    cmds[0].verb, cmds[0].v[0], cmds[0].v[1] = rf.RF_DRAW_VERB_MOVE_TO, 0, 50
    cmds[1].verb = rf.RF_DRAW_VERB_CUBIC_TO
    for i, v in enumerate([80, 50, 120, 5, 300, 10]):
        cmds[1].v[i] = v
    cmds[2].verb, cmds[2].color, cmds[2].v[0] = rf.RF_DRAW_VERB_STROKE, 0xFF4A8CFF, 2
    name = rf.utf8("plot")
    check(lib.rfSetDrawing(ctx, name[0], name[1], cmds, 3))
    pixels = (ctypes.c_uint32 * 4)(0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF)
    dots = rf.utf8("dots")
    check(lib.rfSetImage(ctx, dots[0], dots[1], 2, 2, pixels, 4))
# endregion

# region: py-tree
def query_all(ctx, selector, scope=0):
    """The nodes that match a CSS selector, with the two-call idiom: count, then fill."""
    p, n = rf.utf8(selector)
    count = ctypes.c_uint32()
    check(lib.rfQuerySelectorAll(ctx, scope, p, n, ctypes.byref(count), None))
    nodes = (rf.RfNode * count.value)()
    check(lib.rfQuerySelectorAll(ctx, scope, p, n, ctypes.byref(count), nodes))
    return list(nodes[:count.value])

def text_of(ctx, node):
    p, n = ctypes.POINTER(ctypes.c_char)(), ctypes.c_size_t()
    check(lib.rfGetText(ctx, node, ctypes.byref(p), ctypes.byref(n)))
    return ctypes.string_at(p, n.value).decode()  # copy: valid until the next text call

def read_tree(ctx):
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # boxes and computed values come from the last update
    rows = query_all(ctx, "repeat > text")
    box = rf.RfNodeBox()  # extensible structs are made with their sType set
    check(lib.rfGetNodeBox(ctx, rows[0], ctypes.byref(box)))
    parent = rf.RfNode()
    check(lib.rfGetParent(ctx, rows[0], ctypes.byref(parent)))
    return [text_of(ctx, r) for r in rows], box.borderBox.y, parent.value
# endregion

# region: py-life
class Wrapper:
    """The object a script host keeps for a node."""
    def __init__(self, node):
        self.node = node

wrappers = {}  # user data id -> Wrapper: keeps them alive until their node is destroyed

@rf.RfNodesDestroyedFn  # keep the ctypes callback object alive as long as the context
def nodes_destroyed(user_data, nodes, count):
    for i in range(count):
        wrappers.pop(nodes[i].userData or 0, None)  # the node is gone: drop its wrapper

def wrap(ctx, node):
    w = Wrapper(node)
    wrappers[id(w)] = w
    check(lib.rfSetNodeUserData(ctx, node, id(w)))  # a pointer-sized value: here the object's id
    return w

def wrapper_of(ctx, node):
    data = ctypes.c_void_p()
    check(lib.rfGetNodeUserData(ctx, node, ctypes.byref(data)))
    return wrappers.get(data.value or 0)
# endregion

# region: py-thread
def add_from_thread(ctx, parent):
    """Another thread may call the functions marked `any` in the spec. Its changes are
    queued, and applied together at the next rfUpdate on the owner thread."""
    def work():
        ci = rf.RfNodeCreateInfo(sType=rf.RF_STRUCTURE_TYPE_NODE_CREATE_INFO, parent=parent)
        ci.typeName, ci.typeNameLength = rf.chars("text")
        ci.text, ci.textLength = rf.chars("added from a worker thread")
        text = rf.RfNode()  # the handle is valid at once
        assert lib.rfCreateNode(ctx, ctypes.byref(ci), ctypes.byref(text)) == rf.RF_QUEUED
    t = threading.Thread(target=work)
    t.start()
    t.join()
# endregion

# region: py-observers
def observers():
    """A resize observer and an intersection observer (ResizeObserver,
    IntersectionObserver). The entries of a frame come after rfUpdate."""
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, workerThreads=1, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:
        markup = rf.utf8("<box style='flex-direction: column'>"
                         "<box id='list' style='flex-direction: column; height: 100; overflow: scroll'>"
                         "<box id='a' style='height: 80; flex-shrink: 0'/><box id='b' style='height: 80; flex-shrink: 0'/>"
                         "</box></box>")
        root = rf.RfNode()
        check(lib.rfLoadMarkup(ctx, markup[0], markup[1], ctypes.byref(root)))
        check(lib.rfSetRoot(ctx, root))
        check(lib.rfUpdate(ctx, 300.0, 200.0))
        def node(name):
            n, p = rf.RfNode(), rf.utf8(name)
            check(lib.rfGetNodeById(ctx, p[0], p[1], ctypes.byref(n)))
            return n
        thresholds = (ctypes.c_float * 2)(0.0, 1.0)
        seen_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_INTERSECTION, root=node("list"),
                                      pThresholds=thresholds, thresholdCount=2, rootMargin="0px 0px 50px 0px")
        sizes_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_RESIZE, resizeBox=rf.RF_RESIZE_BOX_BORDER_BOX)
        with rf.create_observer(lib, ctx, seen_info) as seen, rf.create_observer(lib, ctx, sizes_info) as sizes:
            for name in ("a", "b"):
                check(lib.rfObserve(ctx, seen, node(name)))
            check(lib.rfObserve(ctx, sizes, node("a")))
            check(lib.rfUpdate(ctx, 300.0, 200.0))
            entries = []
            while (e := rf.next_observer_entry(lib, ctx)) is not None:  # None: RF_EMPTY
                entries.append((e.kind, e.isIntersecting, round(e.intersectionRatio, 3), e.borderBox.height))
            return entries
# endregion

info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, workerThreads=1, loadDefaultFonts=1)
ctx = rf.RfContext()
check(lib.rfCreateContext(ctypes.byref(info), ctypes.byref(ctx)))
root, button = setup(ctx)
draw(ctx)
signals(ctx)
bulk(ctx, root)
assert click(ctx, button) == ["go"], "the click made no action"
texts, top, parent = read_tree(ctx)
assert texts == ["main.py", "renderfi.py"] and top > 0 and parent != 0, (texts, top, parent)
check(lib.rfSetNodesDestroyedCallback(ctx, nodes_destroyed, None))
w = wrap(ctx, button)
assert wrapper_of(ctx, button) is w
check(lib.rfDestroyNode(ctx, button))
check(lib.rfUpdate(ctx, 480.0, 300.0))  # the destroy callback runs here
assert not wrappers, "the wrapper of the destroyed button was dropped"
add_from_thread(ctx, root)
assert marks() == "tick"
# a in view; b shows 20 of 80 px, and the margin adds 50 below the list
assert observers() == [(rf.RF_OBSERVER_KIND_INTERSECTION, 1, 1.0, 0.0), (rf.RF_OBSERVER_KIND_INTERSECTION, 1, 0.875, 0.0),
                       (rf.RF_OBSERVER_KIND_RESIZE, 0, 0.0, 80.0)], observers()

os.makedirs(os.path.join(root_dir, "out"), exist_ok=True)
out = os.path.join(root_dir, "out", "guide_python.png")
check(lib.rfRenderToImage(ctx, ctypes.byref(rf.RfRenderToImageInfo(path=out, width=480, height=300)), None, None))
print("wrote", out)
lib.rfDestroyContext(ctx)
