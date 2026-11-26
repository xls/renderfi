"""renderfi from Python, through the binding generated from the spec.

    cargo build --release -p rf-capi
    python3 examples/python/hello.py
"""
import ctypes
import os
import sys

root = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root, "bindings", "python"))
import renderfi as rf  # noqa: E402

lib = rf.load(os.path.join(root, "target", "release", "librenderfi_c.so"))

info = rf.RfContextCreateInfo(rf.RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, None, rf.RF_MAKE_API_VERSION(0, 1, 0), 0, 1)
ctx = rf.RfContext()
assert lib.rfCreateContext(ctypes.byref(info), ctypes.byref(ctx)) == rf.RF_SUCCESS

markup = """
<box style="flex-direction: column; padding: 24; gap: 10; background-color: #1d1f23; color: #d8dbe0">
  <style> .title { font-size: 26 } .py { color: #ffd43b } </style>
  <text class="title">Hello from <b class="py">Python</b></text>
  <text>Every type and function here was generated from spec/renderfi.rfspec.</text>
  <repeat each={langs} style="flex-direction: row; gap: 8">
    <text text={item.name} style="padding: 4 10; border-radius: 4; background-color: #2f3238"/>
  </repeat>
</box>
"""
p, n = rf.utf8(markup)
root_node = rf.RfNode()
if lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root_node)) != rf.RF_SUCCESS:
    sys.exit("markup error: " + rf.last_error(lib, ctx))
lib.rfSetRoot(ctx, root_node)

# a data list: rows of fields
names = ["C", "Rust", "Python", "Swift", "C#"]
keep = []
fields = (rf.RfField * len(names))()
rows = (rf.RfRow * len(names))()
for i, name in enumerate(names):
    fname = b"name"
    v = rf.string_value(name)
    keep += [fname, v]
    fields[i] = rf.RfField(ctypes.cast(ctypes.c_char_p(fname), ctypes.POINTER(ctypes.c_char)), len(fname), v)
    key = str(i).encode()
    keep.append(key)
    rows[i] = rf.RfRow(ctypes.cast(ctypes.c_char_p(key), ctypes.POINTER(ctypes.c_char)), len(key), ctypes.pointer(fields[i]), 1)
lp, ln = rf.utf8("langs")
assert lib.rfSetList(ctx, lp, ln, rows, len(names)) == rf.RF_SUCCESS

out = os.path.join(root, "out", "hello_python.png").encode()
os.makedirs(os.path.join(root, "out"), exist_ok=True)
png = rf.RfRenderToPngInfo(rf.RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO, None, ctypes.cast(ctypes.c_char_p(out), ctypes.POINTER(ctypes.c_char)), len(out), 640, 200, 1.0)
assert lib.rfRenderToPng(ctx, ctypes.byref(png)) == rf.RF_SUCCESS
print("wrote", out.decode())
lib.rfDestroyContext(ctx)
