"""A windowed renderfi app in Python (ctypes): a real window, widgets, rfRun.

    cargo build --release -p rf-capi --features cpu-renderer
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
    # sType is set; a str sets the pointer and the length of name
    info = rf.RfAppCreateInfo(apiVersion=rf.RF_HEADER_VERSION, name="Hello", renderer=rf.RF_RENDERER_PREFERENCE_AUTO,
                              flags=rf.RF_APP_HEADLESS_BIT if headless else 0)
    return rf.App.create(lib, info)  # an App: close() (or `with`) frees it


def make_ui():
    ui = rf.Context(lib)
    ui.enable_widgets()  # <button>, <slider>, <select>, <tree-view>, ...
    ui.set_root(ui.load_markup(MARKUP))
    return ui


def make_window(app, ui):
    # quitOnClose: the close button ends the run loop
    wi = rf.RfWindowCreateInfo(context=ui.handle, title="renderfi from Python", width=480, height=320, resizable=1, decorations=1, quitOnClose=1)
    return app.create_window(wi)  # a Window


class Counter:
    """What the frame callback does: the actions change the UI."""

    def __init__(self, ui):
        self.ui, self.clicks = ui, 0

    def handle_actions(self):
        ui = self.ui
        while (a := ui.next_action()) is not None:
            name = ctypes.string_at(a.name, a.nameLength).decode()
            if name == "add":
                self.clicks += 1
                ui.get_node_by_id("count").set("text", f"Clicked {self.clicks} times")
            elif name == "volume":
                v = ui.node(a.node).get("value")  # a Node from the handle in the action
                ui.get_node_by_id("level").set("text", f"Volume {v.number[0]:.0f}")


def run(app, on_frame):
    # rfRun takes a callback: the raw layer. Keep the ctypes callback alive while it runs.
    frame = rf.RfFrameFn(on_frame)
    rf._ok(lib, None, lib.rfRun(app.handle, frame, None), "rfRun")


def main():
    app = make_app()
    ui = make_ui()
    window = make_window(app, ui)
    counter = Counter(ui)
    run(app, lambda user, app_: (counter.handle_actions(), 1)[1])  # sleeps while nothing changes
    window.close()
    ui.close()
    app.close()
# endregion


def test():
    """The same app on the headless backend, driven without a person."""
    app = make_app(headless=True)
    ui = make_ui()
    window = make_window(app, ui)
    assert app.poll_events(0) == rf.RF_SUCCESS
    events = []
    while (e := app.next_event()) is not None:
        events.append(e.type)
    assert events == [rf.RF_APP_EVENT_RESIZED], events
    assert window.render() == rf.RF_SUCCESS
    assert window.render() == rf.RF_EMPTY  # idle: nothing drawn
    state = window.get_state()
    assert (state.width, state.height) == (480, 320), (state.width, state.height)
    # a click on the button (input given to the context the window shows)
    r = ui.get_node_by_id("add").layout()
    ev = rf.RfInputEvent()
    ev.x, ev.y = r.x + r.width / 2, r.y + r.height / 2
    for t in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        ev.type = t
        ui.input(ev)
    counter = Counter(ui)
    turns = []

    def on_frame(user, app_):
        counter.handle_actions()
        turns.append(1)
        return 0  # one turn is enough
    app.wake()  # the headless loop would wait for a wake otherwise
    run(app, on_frame)
    assert turns == [1] and counter.clicks == 1, (turns, counter.clicks)
    assert window.render() == rf.RF_SUCCESS  # the new text is drawn
    window.close()
    ui.close()
    app.close()
    print("window.py: headless checks passed")


if __name__ == "__main__":
    test() if "--test" in sys.argv else main()
