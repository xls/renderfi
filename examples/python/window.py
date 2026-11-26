"""A windowed renderfi app in Python (ctypes): a real window, widgets, rfRun.

    cargo build --release -p rf-capi
    python3 examples/python/window.py            # opens the window
    python3 examples/python/window.py --test     # checks on the headless backend

RF_AUTOCLOSE_MS=2000 closes the window after two seconds.
"""
import ctypes
import os
import sys

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))
import renderfi as rf

name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", name))


def check(result):
    if result < 0:
        raise RuntimeError(f"renderfi call failed ({result}): {rf.last_error(lib, None)}")
    return result

# region: py-window
MARKUP = """
<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>
  <text style='font-size: 20'>Hello from Python</text>
  <button id='add' on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>
  <text id='count'>Clicked 0 times</text>
  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>
  <text id='level'>Volume 25</text>
</box>
"""


def make_app(headless=False):
    info = rf.RfAppCreateInfo()  # sType is set
    info.apiVersion = rf.RF_HEADER_VERSION
    info.name, info.nameLength = rf.chars("Hello")
    info.renderer = rf.RF_RENDERER_PREFERENCE_AUTO
    info.flags = rf.RF_APP_HEADLESS_BIT if headless else 0
    app = rf.RfApp()
    check(lib.rfCreateApp(ctypes.byref(info), ctypes.byref(app)))
    return app


def make_ui():
    ci = rf.RfContextCreateInfo(rf.RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, None, rf.RF_HEADER_VERSION, 0, 1)
    ctx = rf.RfContext()
    check(lib.rfCreateContext(ctypes.byref(ci), ctypes.byref(ctx)))
    check(lib.rfEnableWidgets(ctx))  # <button>, <slider>, <select>, <tree-view>, ...
    root = rf.RfNode()
    p, n = rf.utf8(MARKUP)
    check(lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)))
    check(lib.rfSetRoot(ctx, root))
    return ctx


def make_window(app, ctx):
    wi = rf.RfWindowCreateInfo()
    wi.context = ctx
    wi.title, wi.titleLength = rf.chars("renderfi from Python")
    wi.width, wi.height = 480, 320
    wi.resizable = wi.decorations = 1
    wi.quitOnClose = 1  # the close button ends rfRun
    window = rf.RfWindow()
    check(lib.rfCreateWindow(app, ctypes.byref(wi), ctypes.byref(window)))
    return window


def node(ctx, id):
    n = rf.RfNode()
    p, size = rf.utf8(id)
    check(lib.rfGetNodeById(ctx, p, size, ctypes.byref(n)))
    return n


def set_text(ctx, id, text):
    v = rf.string_value(text)
    check(lib.rfSetProperty(ctx, node(ctx, id), rf.atom(lib, ctx, "text"), ctypes.byref(v)))


class Counter:
    """What the frame callback does: the actions change the UI."""

    def __init__(self, ctx):
        self.ctx, self.clicks = ctx, 0

    def handle_actions(self):
        a = rf.RfAction()
        while lib.rfNextAction(self.ctx, ctypes.byref(a)) == rf.RF_SUCCESS:
            name = ctypes.string_at(a.name, a.nameLength).decode()
            if name == "add":
                self.clicks += 1
                set_text(self.ctx, "count", f"Clicked {self.clicks} times")
            elif name == "volume":
                v = rf.RfValue()
                check(lib.rfGetProperty(self.ctx, a.node, rf.atom(lib, self.ctx, "value"), ctypes.byref(v)))
                set_text(self.ctx, "level", f"Volume {v.number[0]:.0f}")


def main():
    app = make_app()
    ctx = make_ui()
    window = make_window(app, ctx)
    counter = Counter(ctx)
    # keep the ctypes callback alive while rfRun may call it
    frame = rf.RfFrameFn(lambda user, app: (counter.handle_actions(), 1)[1])
    check(lib.rfRun(app, frame, None))  # sleeps while nothing changes
    lib.rfDestroyWindow(window)
    lib.rfDestroyContext(ctx)
    lib.rfDestroyApp(app)
# endregion


def test():
    """The same app on the headless backend, driven without a person."""
    app = make_app(headless=True)
    ctx = make_ui()
    window = make_window(app, ctx)
    assert lib.rfPollEvents(app, 0) == rf.RF_SUCCESS
    e = rf.RfAppEvent()
    events = []
    while lib.rfNextAppEvent(app, ctypes.byref(e)) == rf.RF_SUCCESS:
        events.append(e.type)
    assert events == [rf.RF_APP_EVENT_RESIZED], events
    assert lib.rfRenderWindow(window) == rf.RF_SUCCESS
    assert lib.rfRenderWindow(window) == rf.RF_EMPTY  # idle: nothing drawn
    state = rf.RfWindowState()
    check(lib.rfGetWindowState(window, ctypes.byref(state)))
    assert (state.width, state.height) == (480, 320), (state.width, state.height)
    # a click on the button (input given to the context the window shows)
    r = rf.RfRect()
    check(lib.rfGetLayout(ctx, node(ctx, "add"), ctypes.byref(r)))
    ev = rf.RfInputEvent()
    ev.x, ev.y = r.x + r.width / 2, r.y + r.height / 2
    for t in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        ev.type = t
        check(lib.rfInput(ctx, ctypes.byref(ev)))
    counter = Counter(ctx)
    turns = []

    def on_frame(user, app_):
        counter.handle_actions()
        turns.append(1)
        return 0  # one turn is enough
    frame = rf.RfFrameFn(on_frame)
    lib.rfWakeApp(app)  # the headless loop would wait for a wake otherwise
    check(lib.rfRun(app, frame, None))
    assert turns == [1] and counter.clicks == 1, (turns, counter.clicks)
    assert lib.rfRenderWindow(window) == rf.RF_SUCCESS  # the new text is drawn
    lib.rfDestroyWindow(window)
    lib.rfDestroyContext(ctx)
    lib.rfDestroyApp(app)
    print("window.py: headless checks passed")


if __name__ == "__main__":
    test() if "--test" in sys.argv else main()
