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

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root, "target", "release", lib_name))

# keyword arguments: sType is set, fields left out are zero
info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=1)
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
    # a str for a string field sets the pointer and the length; the struct
    # keeps the bytes, so keep the struct while the C side reads the copy
    field = rf.RfField(name="name", value=rf.string_value(name))
    row = rf.RfRow(key=str(i), pFields=ctypes.pointer(fields[i]), fieldCount=1)
    keep += [field, row]
    fields[i], rows[i] = field, row
lp, ln = rf.utf8("langs")
assert lib.rfSetList(ctx, lp, ln, rows, len(names)) == rf.RF_SUCCESS

out = os.path.join(root, "out", "hello_python.png")
os.makedirs(os.path.join(root, "out"), exist_ok=True)
image = rf.RfRenderToImageInfo(path=out, width=640, height=200)  # PNG: from the extension
assert lib.rfRenderToImage(ctx, ctypes.byref(image), None, None) == rf.RF_SUCCESS
print("wrote", out)

# no path: the bytes come back (valid until the next rfRenderToImage)
image = rf.RfRenderToImageInfo(format=rf.RF_IMAGE_FORMAT_BMP, width=64, height=32)
data, size = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
result = lib.rfRenderToImage(ctx, ctypes.byref(image), ctypes.byref(data), ctypes.byref(size))
if result == rf.RF_SUCCESS:
    assert ctypes.string_at(data, 2) == b"BM", "a BMP file starts with BM"
    print("a BMP of", size.value, "bytes in memory")
else:
    assert result == rf.RF_ERROR_FEATURE_NOT_PRESENT, result  # a build without BMP
lib.rfDestroyContext(ctx)
