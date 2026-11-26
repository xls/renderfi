"""A native widget in Python: a bar chart that paints text and handles clicks.

    cargo build --release -p rf-capi
    python3 examples/python/widget.py        (writes out/widget_python.png)
"""
import ctypes
import os
import sys

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))
import renderfi as rf  # noqa: E402

lib = rf.load(os.path.join(root_dir, "target", "release", "librenderfi_c.so"))


# region: py-widget
class BarChart(rf.NativeWidget):
    """<bar-chart values="3 7 4" labels="Mon Tue Wed" selected="1"/>"""

    def __init__(self, widget):
        self.read(widget)

    def read(self, widget):
        self.values = [float(v) for v in widget.prop("values").split()]
        self.labels = widget.prop("labels").split()
        self.selected = widget.prop("selected")

    def measure(self, widget, available_width, available_height):
        return 60.0 * len(self.values), 160.0  # CSS width and height win over this

    def bars(self, width, height):
        """The rectangle (x, y, width, height) of every bar."""
        n = max(len(self.values), 1)
        step, top = width / n, max(self.values, default=1.0)
        return [(i * step + 6, height - 20 - (height - 44) * v / top, step - 12, (height - 44) * v / top) for i, v in enumerate(self.values)]

    def paint(self, widget, p):
        s = widget.state()
        accent = int(widget.var("--accent")[1:], 16) | 0xFF000000 if widget.var("--accent") else 0xFF4A8CFF
        p.rect(0, 0, s.width, s.height, 0xFF1B1D21, radius=6)
        for i, (x, y, w, h) in enumerate(self.bars(s.width, s.height)):
            if i == self.selected:
                p.gradient(x, y, w, h, accent, 0xFF204080, radius=3)
            else:
                p.rect(x, y, w, h, 0xFF3A3F47, radius=3)
            # text in the node's CSS font: the value over the bar, the label under it
            value = widget.layout_text(f"{self.values[i]:g}")  # shaped once, measured and drawn
            m = value.metrics()
            p.text_layout(value, x + (w - m.width) / 2, y - m.height - 2, s.color)
            label = self.labels[i] if i < len(self.labels) else ""
            lw, _ = widget.measure_text(label)
            p.text(label, x + (w - lw) / 2, s.height - 18, rf.text_style(0xFF8A9099, s.fontSize))
        if s.focused:
            p.border(0, 0, s.width, s.height, accent, radius=6)

    def event(self, widget, e):
        if e.type == rf.RF_WIDGET_EVENT_POINTER_DOWN:
            width, height = widget.size()
            for i, (x, _, w, _) in enumerate(self.bars(width, height)):
                if x <= e.x < x + w:
                    self.selected = i
                    widget.set("selected", i)            # the property follows: bindings and CSS see it
                    widget.emit("chart.select", self.labels[i])  # an action for the app
                    widget.request_repaint()
            return True
        return False

    def props_changed(self, widget, changed):
        self.read(widget)

    def access(self, widget, b):
        width, height = widget.size()
        for i, (x, y, w, h) in enumerate(self.bars(width, height)):
            b.begin(i + 1, "button", self.labels[i], x, y, w, h)
            b.value(f"{self.values[i]:g}")
            b.action("click")
            b.end()
# endregion


def main():
    info = rf.RfContextCreateInfo(rf.RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, None, rf.RF_MAKE_API_VERSION(0, 1, 0), 1, 1)
    ctx = rf.RfContext()
    assert lib.rfCreateContext(ctypes.byref(info), ctypes.byref(ctx)) == rf.RF_SUCCESS

    # region: py-register
    rf.register_native_widget(lib, ctx, "bar-chart", BarChart, properties={"values": "", "labels": "", "selected": -1}, defaults={"focusable": "true"})

    markup = """
    <box style="flex-direction: column; padding: 20; gap: 12; background-color: #101214; color: #d8dbe0">
      <style> :root { --accent: #ffb43b } </style>
      <text style="font-size: 18">A native widget written in Python</text>
      <bar-chart id="chart" values="3 7 4 9 6" labels="Mon Tue Wed Thu Fri" selected="1" style="height: 180; font-size: 12"/>
    </box>
    """
    p, n = rf.utf8(markup)
    root = rf.RfNode()
    if lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)) != rf.RF_SUCCESS:
        sys.exit("markup error: " + rf.last_error(lib, ctx))
    lib.rfSetRoot(ctx, root)
    lib.rfUpdate(ctx, 480.0, 280.0)
    # endregion

    # a click on the fourth bar: the widget selects it and tells the app
    def send(kind, x, y):
        e = rf.RfInputEvent()
        e.type, e.x, e.y = kind, x, y
        assert lib.rfInput(ctx, ctypes.byref(e)) >= 0

    for kind in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        send(kind, 330.0, 200.0)
    actions = []
    action = rf.RfAction()
    while lib.rfNextAction(ctx, ctypes.byref(action)) == rf.RF_SUCCESS:
        if action.event == rf.RF_ACTION_EMIT:
            actions.append((ctypes.string_at(action.name, action.nameLength).decode(), rf.from_value(action.payload)))
            chart = action.node
    assert actions == [("chart.select", "Thu")], actions
    selected = rf.RfValue()
    assert lib.rfGetProperty(ctx, chart, rf.atom(lib, ctx, "selected"), ctypes.byref(selected)) == rf.RF_SUCCESS
    assert rf.from_value(selected) == 3

    # the app changes a property: the widget hears about it and paints again
    values = rf.string_value("3 7 4 9 12")
    assert lib.rfSetProperty(ctx, chart, rf.atom(lib, ctx, "values"), ctypes.byref(values)) >= 0
    lib.rfUpdate(ctx, 480.0, 280.0)

    text = ctypes.POINTER(ctypes.c_char)()
    length = ctypes.c_size_t()
    assert lib.rfDumpAccessibility(ctx, ctypes.byref(text), ctypes.byref(length)) == rf.RF_SUCCESS
    tree = ctypes.string_at(text, length.value).decode()
    assert 'button "Fri" value="12"' in tree, tree

    os.makedirs(os.path.join(root_dir, "out"), exist_ok=True)
    out = os.path.join(root_dir, "out", "widget_python.png").encode()
    png = rf.RfRenderToPngInfo(rf.RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, None, ctypes.cast(ctypes.c_char_p(out), ctypes.POINTER(ctypes.c_char)), len(out), 480, 280, 1.0)
    assert lib.rfRenderToPng(ctx, ctypes.byref(png)) == rf.RF_SUCCESS
    print("python widget: selected", actions[0][1], "- wrote", out.decode())
    lib.rfDestroyContext(ctx)


main()
