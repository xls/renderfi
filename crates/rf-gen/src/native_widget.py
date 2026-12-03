
# ---- native widgets ----
#
# A native widget in Python: derive from NativeWidget, override paint and
# what else the widget needs, and register the class with
# register_native_widget. The helper wraps the ctypes callbacks, keeps them
# and the instances alive, and gives the callbacks small wrapper objects
# (Widget, Painter, TextLayout, Children, AccessBuilder, InspectBuilder)
# instead of raw handles.
# Colors are straight alpha 0xAARRGGBB; coordinates are local to the node's
# content box. A callback in Python costs microseconds per call: fine for a
# chart or a custom control, too slow for 100 000 rectangles per frame.

def to_value(v):
    """An RfValue for a Python value (None, bool, int, float, str or an RfValue)."""
    if isinstance(v, RfValue):
        return v
    if isinstance(v, str):
        return string_value(v)
    out = RfValue()
    if v is None:
        out.type = RF_VALUE_TYPE_NULL
    elif isinstance(v, bool):
        out.type = RF_VALUE_TYPE_BOOL
        out.integer = int(v)
    elif isinstance(v, int):
        out.type = RF_VALUE_TYPE_INT
        out.integer = v
    else:
        out.type = RF_VALUE_TYPE_FLOAT
        out.number[0] = float(v)
    return out

def from_value(v):
    """The Python value of an RfValue (strings are copied, so it can be kept)."""
    t = v.type
    if t == RF_VALUE_TYPE_BOOL:
        return bool(v.integer)
    if t in (RF_VALUE_TYPE_INT, RF_VALUE_TYPE_COLOR, RF_VALUE_TYPE_ATOM, RF_VALUE_TYPE_NODE):
        return v.integer
    if t in (RF_VALUE_TYPE_FLOAT, RF_VALUE_TYPE_LENGTH):
        return v.number[0]
    if t == RF_VALUE_TYPE_STRING:
        return ctypes.string_at(v.string, v.stringLength).decode("utf-8")
    if t == RF_VALUE_TYPE_EDGES:
        return tuple(v.number)
    return None

def _check(result, what):
    if result < 0:
        raise RuntimeError(f"{what} failed: {result}")
    return result

def _rect(x, y, width, height):
    return ctypes.byref(RfRect(x, y, width, height))

def text_style(color, size=0.0, bold=False, monospace=False):
    """How to draw or measure text. Size 0: the node's CSS font-size."""
    return RfTextStyle(color=color, fontSize=size, bold=int(bold), monospace=int(monospace))

def _style_arg(style):
    return ctypes.byref(style) if style is not None else None

class TextLayout:
    """Text shaped by Widget.layout_text. Valid until the callback returns."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle

    def metrics(self):
        """An RfTextMetrics: width, height, lineCount, textLength."""
        m = RfTextMetrics()
        _check(self._lib.rfTextLayoutGetMetrics(self.handle, ctypes.byref(m)), "rfTextLayoutGetMetrics")
        return m

    def line(self, index):
        """An RfTextLine: start, end (bytes), top, height, baseline, width."""
        line = RfTextLine()
        _check(self._lib.rfTextLayoutGetLine(self.handle, index, ctypes.byref(line)), "rfTextLayoutGetLine")
        return line

    def caret(self, offset):
        """Where a caret at a byte offset goes: (x, top, height)."""
        r = RfRect()
        _check(self._lib.rfTextLayoutGetCaret(self.handle, offset, ctypes.byref(r)), "rfTextLayoutGetCaret")
        return r.x, r.y, r.height

    def hit_test(self, x, y):
        """The byte offset of the character boundary nearest to a point."""
        offset = ctypes.c_size_t()
        _check(self._lib.rfTextLayoutHitTest(self.handle, x, y, ctypes.byref(offset)), "rfTextLayoutHitTest")
        return offset.value

    def selection_rects(self, start, end):
        """The rectangles (x, y, width, height) covering bytes start..end, one per line."""
        count = ctypes.c_uint32()
        _check(self._lib.rfTextLayoutGetSelectionRects(self.handle, start, end, ctypes.byref(count), None), "rfTextLayoutGetSelectionRects")
        rects = (RfRect * count.value)()
        _check(self._lib.rfTextLayoutGetSelectionRects(self.handle, start, end, ctypes.byref(count), rects), "rfTextLayoutGetSelectionRects")
        return [(r.x, r.y, r.width, r.height) for r in rects[: count.value]]

class Widget:
    """A widget's view of its node during one callback (an RfWidget)."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle
        self._state = None

    def state(self):
        """An RfWidgetState: context, node, width, height, pixelScale, time, focused, color, fontSize..."""
        if self._state is None:
            self._state = RfWidgetState()
            _check(self._lib.rfWidgetGetState(self.handle, ctypes.byref(self._state)), "rfWidgetGetState")
        return self._state

    def size(self):
        s = self.state()
        return s.width, s.height

    def atom(self, name):
        return atom(self._lib, self.state().context, name)

    def prop(self, name):
        """A property of the node as a Python value (the default when unset)."""
        v = RfValue()
        _check(self._lib.rfWidgetGetProperty(self.handle, self.atom(name), ctypes.byref(v)), "rfWidgetGetProperty")
        return from_value(v)

    def var(self, name):
        """A CSS variable in effect at the node ('--rf-accent'), or None."""
        p, n = utf8(name)
        text = ctypes.POINTER(ctypes.c_char)()
        length = ctypes.c_size_t()
        if self._lib.rfWidgetGetVariable(self.handle, p, n, ctypes.byref(text), ctypes.byref(length)) != RF_SUCCESS:
            return None
        return ctypes.string_at(text, length.value).decode("utf-8")

    def measure_text(self, text, style=None, max_width=0.0):
        """(width, height) of text in the engine's fonts."""
        p, n = utf8(text)
        w, h = ctypes.c_float(), ctypes.c_float()
        _check(self._lib.rfWidgetMeasureText(self.handle, p, n, _style_arg(style), max_width, ctypes.byref(w), ctypes.byref(h)), "rfWidgetMeasureText")
        return w.value, h.value

    def layout_text(self, text, style=None, max_width=0.0):
        """Shape text: a TextLayout, valid until this callback returns."""
        p, n = utf8(text)
        handle = RfTextLayout()
        _check(self._lib.rfWidgetLayoutText(self.handle, p, n, _style_arg(style), max_width, ctypes.byref(handle)), "rfWidgetLayoutText")
        return TextLayout(self._lib, handle)

    def request_repaint(self):
        _check(self._lib.rfWidgetRequestRepaint(self.handle), "rfWidgetRequestRepaint")

    def request_layout(self):
        _check(self._lib.rfWidgetRequestLayout(self.handle), "rfWidgetRequestLayout")

    def request_frame(self):
        _check(self._lib.rfWidgetRequestFrame(self.handle), "rfWidgetRequestFrame")

    def focus(self):
        _check(self._lib.rfWidgetFocus(self.handle), "rfWidgetFocus")

    def emit(self, name, payload=None):
        """Send an action to the app (RF_ACTION_EMIT with this name and payload)."""
        p, n = utf8(name)
        v = to_value(payload)
        _check(self._lib.rfWidgetEmit(self.handle, p, n, ctypes.byref(v)), "rfWidgetEmit")

    def set(self, name, value):
        """Set a property of the node (applied when the callback returns)."""
        v = to_value(value)
        _check(self._lib.rfWidgetSetProperty(self.handle, self.atom(name), ctypes.byref(v)), "rfWidgetSetProperty")

    def set_ime_area(self, x, y, width, height):
        """Tell the input method where the caret is (local coordinates)."""
        _check(self._lib.rfWidgetSetImeArea(self.handle, _rect(x, y, width, height)), "rfWidgetSetImeArea")

    def clear_ime_area(self):
        _check(self._lib.rfWidgetSetImeArea(self.handle, None), "rfWidgetSetImeArea")

    def children(self):
        """The child nodes of the node (RfNode numbers), in tree order."""
        count = ctypes.c_uint32()
        _check(self._lib.rfWidgetGetChildren(self.handle, ctypes.byref(count), None), "rfWidgetGetChildren")
        nodes = (RfNode * count.value)()
        _check(self._lib.rfWidgetGetChildren(self.handle, ctypes.byref(count), nodes), "rfWidgetGetChildren")
        return list(nodes[: count.value])

    def measure_child(self, child, available_width, available_height):
        """(width, height) a child node wants in the room offered (measure and layout callbacks)."""
        size = RfSize()
        _check(self._lib.rfWidgetMeasureChild(self.handle, child, available_width, available_height, ctypes.byref(size)), "rfWidgetMeasureChild")
        return size.width, size.height

class Painter:
    """Draws a widget in local coordinates (an RfPainter)."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle

    def rect(self, x, y, width, height, color, radius=0.0):
        _check(self._lib.rfPaintRect(self.handle, _rect(x, y, width, height), radius, color), "rfPaintRect")

    def gradient(self, x, y, width, height, top_color, bottom_color, radius=0.0):
        _check(self._lib.rfPaintGradient(self.handle, _rect(x, y, width, height), radius, top_color, bottom_color), "rfPaintGradient")

    def border(self, x, y, width, height, color, line_width=1.0, radius=0.0):
        _check(self._lib.rfPaintBorder(self.handle, _rect(x, y, width, height), radius, line_width, color), "rfPaintBorder")

    def text(self, text, x, y, style=None):
        """One line of text with its top left corner at (x, y). style: text_style(...)."""
        p, n = utf8(text)
        _check(self._lib.rfPaintText(self.handle, p, n, _style_arg(style), x, y), "rfPaintText")

    def text_layout(self, layout, x, y, color):
        _check(self._lib.rfPaintTextLayout(self.handle, layout.handle, x, y, color), "rfPaintTextLayout")

    def path(self, points, fill=None, stroke=None, stroke_width=1.0, close=False):
        """Straight lines through points [(x, y), ...], filled and/or stroked."""
        commands = (RfDrawCommand * (len(points) + 3))()
        n = 0
        for i, (x, y) in enumerate(points):
            commands[n].verb = RF_DRAW_VERB_MOVE_TO if i == 0 else RF_DRAW_VERB_LINE_TO
            commands[n].v[0], commands[n].v[1] = x, y
            n += 1
        if close:
            commands[n].verb = RF_DRAW_VERB_CLOSE
            n += 1
        if fill is not None:
            commands[n].verb, commands[n].color = RF_DRAW_VERB_FILL, fill
            n += 1
        if stroke is not None:
            commands[n].verb, commands[n].color = RF_DRAW_VERB_STROKE, stroke
            commands[n].v[0] = stroke_width
            n += 1
        _check(self._lib.rfPaintPath(self.handle, commands, n), "rfPaintPath")

    def commands(self, commands):
        """Draw an array of RfDrawCommand (curves and all)."""
        _check(self._lib.rfPaintPath(self.handle, commands, len(commands)), "rfPaintPath")

    def image(self, name, x, y, width, height):
        """An app image (rfSetImage). False: no image with that name."""
        p, n = utf8(name)
        return _check(self._lib.rfPaintImage(self.handle, p, n, _rect(x, y, width, height)), "rfPaintImage") == RF_SUCCESS

    def push_clip(self, x, y, width, height, radius=0.0):
        _check(self._lib.rfPaintPushClip(self.handle, _rect(x, y, width, height), radius), "rfPaintPushClip")

    def pop_clip(self):
        _check(self._lib.rfPaintPopClip(self.handle), "rfPaintPopClip")

    def push_transform(self, a, b, c, d, e, f):
        """x' = a x + c y + e, y' = b x + d y + f, until pop_transform."""
        _check(self._lib.rfPaintPushTransform(self.handle, (ctypes.c_float * 6)(a, b, c, d, e, f)), "rfPaintPushTransform")

    def pop_transform(self):
        _check(self._lib.rfPaintPopTransform(self.handle), "rfPaintPopTransform")

class AccessBuilder:
    """Describes the parts inside a widget to screen readers (an RfAccessBuilder)."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle

    def begin(self, id, role, name, x, y, width, height):
        rp, rn = utf8(role)
        np, nn = utf8(name)
        _check(self._lib.rfAccessBegin(self.handle, id, rp, rn, np, nn, _rect(x, y, width, height)), "rfAccessBegin")

    def value(self, text):
        p, n = utf8(text)
        _check(self._lib.rfAccessSetValue(self.handle, p, n), "rfAccessSetValue")

    def action(self, name):
        p, n = utf8(name)
        _check(self._lib.rfAccessAddAction(self.handle, p, n), "rfAccessAddAction")

    def end(self):
        _check(self._lib.rfAccessEnd(self.handle), "rfAccessEnd")

class InspectBuilder:
    """Describes the parts inside a widget to tools (an RfInspectBuilder)."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle

    def begin(self, kind, id, x, y, width, height):
        """Start a part; parts begun before its end() are inside it. id: a stable name or index."""
        kp, kn = utf8(kind)
        ip, iname = utf8(str(id))
        _check(self._lib.rfInspectBegin(self.handle, kp, kn, ip, iname, _rect(x, y, width, height)), "rfInspectBegin")

    def end(self):
        _check(self._lib.rfInspectEnd(self.handle), "rfInspectEnd")

    def label(self, text):
        p, n = utf8(text)
        _check(self._lib.rfInspectSetLabel(self.handle, p, n), "rfInspectSetLabel")

    def state(self, selected=False, hover=False, focused=False, disabled=False):
        flags = (RF_REGION_STATE_SELECTED_BIT if selected else 0) | (RF_REGION_STATE_HOVER_BIT if hover else 0) | (RF_REGION_STATE_FOCUSED_BIT if focused else 0) | (RF_REGION_STATE_DISABLED_BIT if disabled else 0)
        _check(self._lib.rfInspectSetState(self.handle, flags), "rfInspectSetState")

    def prop(self, name, value, editable=False):
        """A property. editable: a tool may change it (NativeWidget.set_region gets it)."""
        p, n = utf8(name)
        v = to_value(value)
        _check(self._lib.rfInspectAddProperty(self.handle, p, n, ctypes.byref(v), int(editable)), "rfInspectAddProperty")

    def edit(self, name, value):
        self.prop(name, value, True)

    def choice(self, name, value, choices, editable=False):
        """A property that is one of some words."""
        p, n = utf8(name)
        vp, vn = utf8(value)
        cp, cn = utf8("\n".join(choices))
        _check(self._lib.rfInspectAddChoice(self.handle, p, n, vp, vn, cp, cn, int(editable)), "rfInspectAddChoice")

    def var(self, name):
        """A CSS variable that styles the part ('--rf-grid-row-height')."""
        p, n = utf8(name)
        _check(self._lib.rfInspectAddVariable(self.handle, p, n), "rfInspectAddVariable")

    def access(self, access_id):
        _check(self._lib.rfInspectSetAccessId(self.handle, access_id), "rfInspectSetAccessId")

class Children:
    """The child nodes during NativeWidget.layout (an RfChildren)."""

    def __init__(self, lib, handle):
        self._lib, self.handle = lib, handle

    def __len__(self):
        count = ctypes.c_uint32()
        _check(self._lib.rfChildrenGetCount(self.handle, ctypes.byref(count)), "rfChildrenGetCount")
        return count.value

    def node(self, index):
        node = RfNode()
        _check(self._lib.rfChildrenGetNode(self.handle, index, ctypes.byref(node)), "rfChildrenGetNode")
        return node.value

    def measure(self, index, available_width, available_height):
        """(width, height) the child wants in the room offered."""
        size = RfSize()
        _check(self._lib.rfChildrenMeasure(self.handle, index, available_width, available_height, ctypes.byref(size)), "rfChildrenMeasure")
        return size.width, size.height

    def place(self, index, x, y, width, height):
        """Put the child's box there (local coordinates). A child not placed is hidden."""
        _check(self._lib.rfChildrenPlace(self.handle, index, _rect(x, y, width, height)), "rfChildrenPlace")

class NativeWidget:
    """Base class of a widget written in Python. One object is made per node
    (the constructor gets the node's Widget) and dropped with the node. All
    calls come on the context's owner thread. The Widget, Painter and other
    arguments are valid only during the call: do not keep them."""

    def __init__(self, widget):
        pass

    def measure(self, widget, available_width, available_height):
        """Return (width, height), or None for no size of its own."""
        return None

    def paint(self, widget, painter):
        raise NotImplementedError

    def event(self, widget, event):
        """event is an RfWidgetEvent. Return True when it was used."""
        return False

    def cursor(self, x, y):
        """A cursor keyword ('grab') at a local position, or None."""
        return None

    def props_changed(self, widget, changed):
        """changed: the names of the properties that changed."""

    def access(self, widget, builder):
        """Describe the parts inside with the AccessBuilder."""

    def layout(self, widget, width, height, children):
        """Place the child nodes. Overriding this makes the widget place them itself."""

    def inspect(self, widget, builder):
        """Describe the parts inside for tools with the InspectBuilder. Not
        overridden: the parts are the nodes of access()."""

    def set_region(self, widget, path, name, value):
        """A tool changes an editable property of a part (path: 'row:12/cell:3').
        Return None when done, or a text that says why it cannot be done."""
        return "the widget does not change parts"

    takes_text = False
    """True for a widget that takes typed text (a code editor, a terminal):
    the app loop passes typed text to it while it has the focus, and keys
    are not app shortcuts."""

    select = RF_WIDGET_SELECT_NONE
    """What the widget offers the user to select and copy: a class sets
    RF_WIDGET_SELECT_WHOLE (selected as a whole, by user-select) or
    RF_WIDGET_SELECT_OWN (it keeps its own selection). The engine does the
    rest: the press, the highlight, Ctrl+C, the edit menu."""

    def copy(self, widget):
        """The content for the clipboard: the text, or (text, html). None:
        nothing to copy."""
        return None

    def destroy(self):
        """The node was destroyed."""

# What must stay alive while a type is registered: the callback objects,
# their table and the instances, by (context, type name).
_native_types = {}

def event_text(event):
    """The text of an RfWidgetEvent (TEXT, IME_PREEDIT, ACCESS_ACTION)."""
    return ctypes.string_at(event.text, event.textLength).decode("utf-8") if event.textLength else ""

def register_native_widget(lib, ctx, name, cls, base="box", properties=None, defaults=None):
    """Register cls (a NativeWidget subclass) as the node type `name`.

    properties: {name: default} of new properties (a float, int, bool or
    str default gives the type). defaults: {property: css text} for
    properties of the base ('focusable': 'true'). Returns the RfTypeId.
    """
    import traceback

    instances = {}
    counter = [0]
    atoms = {}

    def guard(default):
        # an exception must not cross into C: report it, return the default
        def wrap(fn):
            def call(*args):
                try:
                    return fn(*args)
                except Exception:
                    traceback.print_exc()
                    return default
            return call
        return wrap

    def overrides(method):
        return getattr(cls, method) is not getattr(NativeWidget, method)

    @guard(None)
    def create(_user, widget):
        counter[0] += 1
        instances[counter[0]] = cls(Widget(lib, widget))
        return counter[0]

    @guard(None)
    def destroy(_user, instance):
        obj = instances.pop(instance, None)
        if obj is not None:
            obj.destroy()

    @guard(0)
    def measure(instance, widget, aw, ah, pw, ph):
        size = instances[instance].measure(Widget(lib, widget), aw, ah)
        if size is None:
            return 0
        pw[0], ph[0] = size
        return 1

    @guard(None)
    def paint(instance, widget, painter):
        instances[instance].paint(Widget(lib, widget), Painter(lib, painter))

    @guard(0)
    def event(instance, widget, e):
        return 1 if instances[instance].event(Widget(lib, widget), e[0]) else 0

    @guard(0)
    def cursor(instance, x, y):
        word = instances[instance].cursor(x, y)
        if word is None:
            return 0
        if word not in atoms:
            atoms[word] = atom(lib, ctx, word)
        return atoms[word]

    @guard(None)
    def props_changed(instance, widget, changed, count):
        names = []
        for i in range(count):
            text = ctypes.POINTER(ctypes.c_char)()
            length = ctypes.c_size_t()
            lib.rfGetAtomName(ctx, changed[i], ctypes.byref(text), ctypes.byref(length))
            names.append(ctypes.string_at(text, length.value).decode("utf-8"))
        instances[instance].props_changed(Widget(lib, widget), names)

    @guard(None)
    def access(instance, widget, builder):
        instances[instance].access(Widget(lib, widget), AccessBuilder(lib, builder))

    @guard(None)
    def layout(instance, widget, width, height, children):
        instances[instance].layout(Widget(lib, widget), width, height, Children(lib, children))

    @guard(None)
    def inspect(instance, widget, builder):
        instances[instance].inspect(Widget(lib, widget), InspectBuilder(lib, builder))

    def set_region(instance, widget, path, path_length, name, name_length, value):
        try:
            text = lambda p, n: ctypes.string_at(p, n).decode("utf-8")
            error = instances[instance].set_region(Widget(lib, widget), text(path, path_length), text(name, name_length), from_value(value[0]))
        except Exception as e:
            traceback.print_exc()
            error = str(e) or type(e).__name__
        if error is None:
            return RF_SUCCESS
        p, n = utf8(str(error))
        lib.rfWidgetSetRegionError(widget, p, n)
        return RF_ERROR_INVALID_ARGUMENT

    @guard(0)
    def copy(instance, widget):
        clip = instances[instance].copy(Widget(lib, widget))
        if clip is None:
            return 0
        text, html = (clip, None) if isinstance(clip, str) else clip
        content = RfClipboardContent()
        content.sType = RF_STRUCTURE_TYPE_CLIPBOARD_CONTENT
        content.text, content.textLength = chars(text)
        if html:
            content.html, content.htmlLength = chars(html)
        return 1 if lib.rfWidgetSetClipboard(widget, ctypes.byref(content)) >= 0 else 0

    info = RfNativeWidgetInfo()
    info.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO
    info.create = RfWidgetCreateFn(create)
    info.destroy = RfWidgetDestroyFn(destroy)
    info.paint = RfWidgetPaintFn(paint)
    # only what the class overrides: the engine skips the rest without a call
    if overrides("measure"):
        info.measure = RfWidgetMeasureFn(measure)
    if overrides("event"):
        info.event = RfWidgetEventFn(event)
    if overrides("cursor"):
        info.cursor = RfWidgetCursorFn(cursor)
    if overrides("props_changed"):
        info.propsChanged = RfWidgetPropsChangedFn(props_changed)
    if overrides("access"):
        info.access = RfWidgetAccessFn(access)
    if overrides("layout"):
        info.layout = RfWidgetLayoutFn(layout)
    info.takesText = 1 if cls.takes_text else 0
    # the callbacks for tools, chained to the table
    tools = RfNativeWidgetInspectInfo()
    tools.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INSPECT_INFO
    if overrides("inspect"):
        tools.inspect = RfWidgetInspectFn(inspect)
    if overrides("set_region"):
        tools.setRegion = RfWidgetSetRegionFn(set_region)
    if overrides("inspect") or overrides("set_region"):
        info.pNext = ctypes.cast(ctypes.pointer(tools), ctypes.c_void_p)
    # what the class offers for selection and copy, chained too
    select = RfNativeWidgetSelectInfo()
    select.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_SELECT_INFO
    select.kind = cls.select
    select.copy = RfWidgetCopyFn(copy)
    if cls.select != RF_WIDGET_SELECT_NONE:
        select.pNext = info.pNext
        info.pNext = ctypes.cast(ctypes.pointer(select), ctypes.c_void_p)

    keep = [info, tools, select, instances, create, destroy, measure, paint, event, cursor, props_changed, access, layout, inspect, set_region, copy]

    def chars(text):
        b = text.encode("utf-8")
        keep.append(b)
        return ctypes.cast(ctypes.c_char_p(b), ctypes.POINTER(ctypes.c_char)), len(b)

    kinds = {bool: RF_VALUE_TYPE_BOOL, int: RF_VALUE_TYPE_INT, float: RF_VALUE_TYPE_FLOAT, str: RF_VALUE_TYPE_STRING}
    properties = properties or {}
    props = (RfPropertyDesc * max(len(properties), 1))()
    for i, (pname, default) in enumerate(properties.items()):
        props[i].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC  # arrays do not run __init__
        props[i].name, props[i].nameLength = chars(pname)
        props[i].valueType = kinds[type(default)]
        props[i].flags = RF_PROPERTY_PAINT_BIT
        value = to_value(default)
        keep.append(value)  # the bytes of a string default
        props[i].defaultValue = value
    defaults = defaults or {}
    fields = (RfField * max(len(defaults), 1))()
    for i, (fname, text) in enumerate(defaults.items()):
        fields[i].name, fields[i].nameLength = chars(fname)
        value = to_value(str(text))
        keep.append(value)
        fields[i].value = value

    ci = RfTypeCreateInfo()
    ci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO
    ci.pNext = ctypes.cast(ctypes.pointer(info), ctypes.c_void_p)
    ci.name, ci.nameLength = chars(name)
    ci.base, ci.baseLength = chars(base)
    ci.pProperties, ci.propertyCount = props, len(properties)
    ci.pDefaults, ci.defaultCount = fields, len(defaults)
    type_id = RfTypeId()
    result = lib.rfRegisterType(ctx, ctypes.byref(ci), ctypes.byref(type_id))
    if result < 0:
        raise RuntimeError(f"rfRegisterType '{name}' failed ({result}): {last_error(lib, ctx)}")
    _native_types[(ctypes.cast(ctx, ctypes.c_void_p).value, name)] = keep
    return type_id.value
