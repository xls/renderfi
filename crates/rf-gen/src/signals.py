
# ---- signals ----
#
# Signals are the state of the UI by name ('count', 'user.name', 'todos').
# Markup reads them in braces; these helpers write and read them from
# Python. They are written by hand on rfWriteSignals, rfGetSignal and
# rfCreateWatch.

def _signal_write(op, path):
    w = RfSignalWrite(sType=RF_STRUCTURE_TYPE_SIGNAL_WRITE, op=op)
    w.path, w.pathLength = chars(path)
    return w

def _write_signals(lib, ctx, writes):
    array = (RfSignalWrite * len(writes))(*writes)
    return _ok(lib, ctx, lib.rfWriteSignals(ctx, array, len(writes)), "rfWriteSignals")

def set_signal(lib, ctx, path, value):
    """Write one signal (None takes the value away). Its readers follow at the next update."""
    w = _signal_write(RF_SIGNAL_OP_SET, path)
    w.value = to_value(value)
    return _write_signals(lib, ctx, [w])

def get_signal(lib, ctx, path, default=None):
    """The value of a signal, also of a computed one. `default` for a signal with no value."""
    v = RfValue()
    p, n = utf8(path)
    if _ok(lib, ctx, lib.rfGetSignal(ctx, p, n, ctypes.byref(v)), "rfGetSignal") != RF_SUCCESS:
        return default
    return from_value(v)

def set_computed(lib, ctx, path, expression):
    """Make `path` a computed signal of an expression ('cart.price * cart.qty').
    It finds what it reads by itself, and it is computed only when it is read and stale."""
    w = _signal_write(RF_SIGNAL_OP_DEFINE_COMPUTED, path)
    w.value = to_value(expression)
    return _write_signals(lib, ctx, [w])

def _fields(values, keep):
    array = (RfField * max(len(values), 1))()
    for i, (name, value) in enumerate(values.items()):
        array[i].name, array[i].nameLength = chars(name)
        array[i].value = to_value(value)
        keep.append(array[i].value)
    keep.append(array)
    return array, len(values)

def _rows(rows, keep):
    array = (RfRow * max(len(rows), 1))()
    for i, (key, values) in enumerate(rows):
        array[i].key, array[i].keyLength = chars(str(key))
        array[i].pFields, array[i].fieldCount = _fields(values, keep)
    keep.append(array)
    return array, len(rows)

def set_list(lib, ctx, path, rows):
    """Replace a list signal. `rows` is a list of (key, {field: value}); a row
    that stays (the same key) keeps its nodes."""
    keep = []
    w = _signal_write(RF_SIGNAL_OP_SET_LIST, path)
    w.pRows, w.rowCount = _rows(rows, keep)
    return _write_signals(lib, ctx, [w])

def splice_list(lib, ctx, path, index, remove=0, rows=()):
    """In a list signal, at `index`: take out `remove` rows and put in `rows`."""
    keep = []
    w = _signal_write(RF_SIGNAL_OP_SPLICE_LIST, path)
    w.index, w.removeCount = index, remove
    w.pRows, w.rowCount = _rows(list(rows), keep)
    return _write_signals(lib, ctx, [w])

def patch_row(lib, ctx, path, key, values):
    """Set fields of the row `key` of a list signal: {field: value}."""
    keep = []
    w = _signal_write(RF_SIGNAL_OP_PATCH_ROW, path)
    w.value = to_value(str(key))
    w.pFields, w.fieldCount = _fields(values, keep)
    return _write_signals(lib, ctx, [w])

class SignalChange:
    """What a watch hears: the path of the signal, its value now, and whether
    it is a list whose rows changed. A copy: it can be kept."""
    def __init__(self, c):
        self.watch = c.watch
        self.path = ctypes.string_at(c.path, c.pathLength).decode("utf-8") if c.pathLength else ""
        self.value = from_value(c.value)
        self.list = bool(c.list)

    def __repr__(self):
        return f"SignalChange({self.path!r}, {self.value!r})"

_KINDS = {"path": RF_WATCH_KIND_PATH, "prefix": RF_WATCH_KIND_PREFIX, "expression": RF_WATCH_KIND_EXPRESSION}

class Watch:
    """A watch on signals: `fn(change)` runs in the update when the signal
    changed, once per frame at most for one signal, after the UI followed the
    change. Use it for work outside the UI (save a file, send a request); state
    that follows from other state is a computed signal (set_computed). End it
    with close(), or use it in a `with` block."""
    def __init__(self, lib, ctx, text, fn, kind="path"):
        self._lib, self._ctx = lib, ctx
        self._callback = RfWatchFn(lambda user, change: fn(SignalChange(change.contents)))
        info = RfWatchInfo(sType=RF_STRUCTURE_TYPE_WATCH_INFO, kind=_KINDS[kind])
        info.text, info.textLength = chars(text)
        handle = RfWatch()
        _ok(lib, ctx, lib.rfCreateWatch(ctx, ctypes.byref(info), self._callback, None, ctypes.byref(handle)), "rfCreateWatch")
        self.handle = handle.value

    def close(self):
        if self.handle:
            self._lib.rfDestroyWatch(self._ctx, self.handle)
            self.handle = 0

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False

class signal:
    """A signal as an attribute of a Model: `name = rf.signal("form.name", "")`.
    Reading the attribute reads the signal, setting it writes the signal."""
    def __init__(self, path, default=None):
        self.path, self.default = path, default

    def __get__(self, obj, owner=None):
        if obj is None:
            return self
        return get_signal(obj._lib, obj._ctx, self.path, self.default)

    def __set__(self, obj, value):
        set_signal(obj._lib, obj._ctx, self.path, value)

class Model:
    """A group of signals as a Python object:

        class SignUp(rf.Model):
            name = rf.signal("form.name", "")
            agree = rf.signal("form.agree", False)

        m = SignUp(ui)          # a Context (or lib, ctx)
        m.name = "Ada"

        @m.watch("form.name")
        def save(change): ...

    A signal that has a value keeps it; one with no value gets its default."""
    def __init__(self, lib, ctx=None):
        if ctx is None:  # a Context
            lib, ctx = lib.lib, lib.handle
        self._lib, self._ctx, self._watches = lib, ctx, []
        for cls in type(self).__mro__:
            for s in vars(cls).values():
                if isinstance(s, signal) and s.default is not None and get_signal(lib, ctx, s.path) is None:
                    set_signal(lib, ctx, s.path, s.default)

    def watch(self, text, kind="path"):
        """A decorator: the function runs when the signal `text` changed (see Watch)."""
        def add(fn):
            self._watches.append(Watch(self._lib, self._ctx, text, fn, kind))
            return fn
        return add

    def close(self):
        """End the watches of the model."""
        for w in self._watches:
            w.close()
        self._watches = []
