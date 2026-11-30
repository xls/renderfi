"""The Python code of docs/guide/c-and-bindings.md.

    cargo build --release -p rf-capi --features cpu-renderer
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

def make(ui, parent, type_name, classes=None, css=None, text=None):
    """A node with its place and looks in one call. parent 0: no parent. None: not set."""
    ci = rf.RfNodeCreateInfo(parent=rf.handle_of(parent), typeName=type_name)  # a str sets the pointer and the length
    if classes is not None:
        ci.classes = classes
    if css is not None:
        ci.style = css
    if text is not None:
        ci.text = text
    return ui.create_node(ci)  # a Node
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

def setup(ui):
    """Load markup, style it, fill its data, and add a button made in code."""
    root = ui.load_markup(MARKUP)  # a negative result raises rf.RenderFiError with the parse problems
    ui.set_root(root)
    ui.styles.set("theme", ".btn:hover { background-color: #454953 }")

    # the state is in signals: the markup reads them in braces
    ui.data.set("title", "Hello from Python")
    ui.data.set_list("files", [("a", {"name": "main.py"}), ("b", {"name": "renderfi.py"})])

    # markup gives no handles to its nodes: keep the nodes you make yourself
    button = make(ui, root, "box", classes="btn")
    button.set("on-click", "go")  # a property by its name; a str, number or bool is the value
    make(ui, button, "text", text="Go")
    return root, button
# endregion

# region: py-signals
class Cart(rf.Model):
    """Signals as attributes: reading reads the signal, setting writes it."""
    price = rf.signal("cart.price", 2.5)
    qty = rf.signal("cart.qty", 2)
    total = rf.signal("cart.total")  # a computed signal: see below

def signals(ui):
    cart = Cart(ui)
    # a value that follows from other values is a computed signal: an expression,
    # with no code and no list of dependencies
    ui.data.set_computed("cart.total", "cart.price * cart.qty")
    saves = []

    @cart.watch("cart.total")  # a watch: for work outside the UI (save, send)
    def save(change):
        saves.append(change.value)

    cart.qty = 4
    assert cart.total == 10, cart.total  # true at once: computed when it is read
    ui.update(480.0, 300.0)  # the readers follow here, and the watch runs once
    assert saves == [10], saves
    cart.close()
# endregion

# region: py-input
def click(ui, node):
    """Click a node like a user. Returns the names of the actions it caused."""
    ui.update(480.0, 300.0)  # input needs a layout
    r = node.layout()  # an out parameter is the return value
    e = rf.RfInputEvent()
    e.x, e.y = r.x + r.width / 2, r.y + r.height / 2
    for kind in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        e.type = kind
        ui.input(e)
    names = []
    while (a := ui.next_action()) is not None:  # None: RF_EMPTY, no more actions
        names.append(ctypes.string_at(a.name, a.nameLength).decode())  # copy: valid until the next input or update
    return names
# endregion

# region: py-marks
def marks():
    """The helpers made from the spec's marks: a context freed by `with`, None
    for RF_EMPTY, and a future for an answer that comes later."""
    with rf.Context(lib, load_default_fonts=False) as ui:  # rfDestroyContext at the end of the block
        assert ui.get_root() is None  # no root yet: RF_EMPTY
        pending = rf.Pending()
        due = pending.set_timer(lib, ui.handle, "tick", 1, 0)  # no asyncio loop runs: a concurrent future
        while not due.done():
            time.sleep(0.005)
            ui.update(100.0, 100.0)  # update queues the timer's action
            while (action := ui.next_action()) is not None:
                pending.feed(action)  # the answer completes the future
        return due.result().texts["name"]
# endregion

# region: py-bulk
def bulk(ui, parent):
    """Bulk set: CSS text for a node, and many typed properties of a node in one call.
    Each call is checked first, so a bad part changes nothing."""
    card = make(ui, parent, "box", classes="panel wide", css="padding: 8px 16px; margin: 0 auto")
    card.set_style("color: #ffa040; flex: 1")  # like the style attribute of HTML
    try:
        card.set_style("color: #ff0000; width: wide")
    except rf.RenderFiError as e:
        assert e.code == rf.RF_ERROR_INVALID_ARGUMENT  # the color stays
    keep = [rf.string_value("0.9"), rf.string_value("open.card")]  # the values hold their bytes
    props = (rf.RfPropertyValue * 2)()  # a property by name, or by atom when `property` is not 0
    for p in props:
        p.sType = rf.RF_STRUCTURE_TYPE_PROPERTY_VALUE
    props[0].name, props[0].nameLength = rf.chars("opacity")
    props[0].value = keep[0]
    props[1].property = ui.atom("on-click")
    props[1].value = keep[1]
    card.set_properties(props)  # a list or a ctypes array; the count is filled in
    return card
# endregion

# region: py-draw
def draw(ui):
    """A canvas takes draw commands. An image takes premultiplied 0xAARRGGBB pixels."""
    cmds = [rf.RfDrawCommand() for _ in range(3)]
    cmds[0].verb, cmds[0].v[0], cmds[0].v[1] = rf.RF_DRAW_VERB_MOVE_TO, 0, 50
    cmds[1].verb = rf.RF_DRAW_VERB_CUBIC_TO
    for i, v in enumerate([80, 50, 120, 5, 300, 10]):
        cmds[1].v[i] = v
    cmds[2].verb, cmds[2].color, cmds[2].v[0] = rf.RF_DRAW_VERB_STROKE, 0xFF4A8CFF, 2
    ui.assets.set_drawing("plot", cmds)
    ui.assets.set_image("dots", 2, 2, [0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF])
# endregion

# region: py-tree
def read_tree(ui):
    ui.update(480.0, 300.0)  # boxes and computed values come from the last update
    rows = ui.query_selector_all("repeat > text")  # a list of Node; row.query_selector_all: below a node
    box = rows[0].box()  # None (RF_EMPTY) for a node that is not laid out
    parent = rows[0].parent()
    return [r.text() for r in rows], box.borderBox.y, parent  # text is copied into a str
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

def wrap(node):
    w = Wrapper(node)
    wrappers[id(w)] = w
    node.set_user_data(id(w))  # a pointer-sized value: here the object's id
    return w

def wrapper_of(ui, node):
    data = ctypes.c_void_p()
    rf._ok(lib, ui.handle, lib.rfGetNodeUserData(ui.handle, node.handle, ctypes.byref(data)), "rfGetNodeUserData")  # the raw layer
    return wrappers.get(data.value or 0)
# endregion

# region: py-thread
def add_from_thread(ui, parent):
    """Another thread may call the functions marked `any` in the spec. Its changes are
    queued, and applied together at the next update on the owner thread."""
    def work():
        ci = rf.RfNodeCreateInfo(parent=parent.handle, typeName="text", text="added from a worker thread")
        ui.create_node(ci)  # the node is valid at once (RF_QUEUED)
    t = threading.Thread(target=work)
    t.start()
    t.join()
# endregion

# region: py-observers
def observers():
    """A resize observer and an intersection observer (ResizeObserver,
    IntersectionObserver). The entries of a frame come after update."""
    with rf.Context(lib, worker_threads=1, load_default_fonts=False) as ui:
        ui.set_root(ui.load_markup("<box style='flex-direction: column'>"
                                   "<box id='list' style='flex-direction: column; height: 100; overflow: scroll'>"
                                   "<box id='a' style='height: 80; flex-shrink: 0'/><box id='b' style='height: 80; flex-shrink: 0'/>"
                                   "</box></box>"))
        ui.update(300.0, 200.0)
        node = ui.get_node_by_id
        thresholds = (ctypes.c_float * 2)(0.0, 1.0)
        seen_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_INTERSECTION, root=node("list").handle,
                                      pThresholds=thresholds, thresholdCount=2, rootMargin="0px 0px 50px 0px")
        sizes_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_RESIZE, resizeBox=rf.RF_RESIZE_BOX_BORDER_BOX)
        with rf.create_observer(lib, ui.handle, seen_info) as seen, rf.create_observer(lib, ui.handle, sizes_info) as sizes:
            for name in ("a", "b"):
                ui.observers.observe(seen, node(name))
            ui.observers.observe(sizes, node("a"))
            ui.update(300.0, 200.0)
            entries = []
            while (e := ui.observers.next_entry()) is not None:  # None: RF_EMPTY
                entries.append((e.kind, e.isIntersecting, round(e.intersectionRatio, 3), e.borderBox.height))
            return entries
# endregion

# region: py-media
def media(ui):
    """A phone and a desktop layout: a media signal (window.matchMedia)."""
    ui.update(1000.0, 600.0)
    ui.styles.set_media_signal(rf.RfMediaSignalInfo(name="phone", query="(width < 600px)"))
    ui.update(1000.0, 600.0)
    changes = []
    with ui.data.watch("media.phone", lambda change: changes.append(change.value)):
        ui.update(400.0, 600.0)  # narrow: told once
        ui.update(380.0, 600.0)  # still narrow: nothing
        assert changes == [True], changes
        assert rf.get_signal(ui.lib, ui.handle, "media.phone") is True
    assert not ui.styles.match_media("(min-width: 900px)")  # tested once, now
    try:
        ui.styles.match_media("(widht < 600px)")
        raise AssertionError("a query that does not parse is an error")
    except rf.RenderFiError as e:
        assert "widht" in str(e), e
    ui.update(480.0, 300.0)
# endregion

ui = rf.Context(lib, worker_threads=1)
media(ui)
root, button = setup(ui)
draw(ui)
signals(ui)
bulk(ui, root)
assert click(ui, button) == ["go"], "the click made no action"
texts, top, parent = read_tree(ui)
assert texts == ["main.py", "renderfi.py"] and top > 0 and parent, (texts, top, parent)
rf._ok(lib, ui.handle, lib.rfSetNodesDestroyedCallback(ui.handle, nodes_destroyed, None), "rfSetNodesDestroyedCallback")
w = wrap(button)
assert wrapper_of(ui, button) is w
button.destroy()
ui.update(480.0, 300.0)  # the destroy callback runs here
assert not wrappers, "the wrapper of the destroyed button was dropped"
add_from_thread(ui, root)
assert marks() == "tick"
# a in view; b shows 20 of 80 px, and the margin adds 50 below the list
assert observers() == [(rf.RF_OBSERVER_KIND_INTERSECTION, 1, 1.0, 0.0), (rf.RF_OBSERVER_KIND_INTERSECTION, 1, 0.875, 0.0),
                       (rf.RF_OBSERVER_KIND_RESIZE, 0, 0.0, 80.0)], observers()

os.makedirs(os.path.join(root_dir, "out"), exist_ok=True)
out = os.path.join(root_dir, "out", "guide_python.png")
ui.render_to_image(rf.RfRenderToImageInfo(path=out, width=480, height=300))
print("wrote", out)
ui.close()
