"""Requests as asyncio futures, cancel groups and the router from Python.
The code of docs/guide/async.md and docs/guide/navigation.md.

    cargo build --release -p rf-capi
    python3 examples/python/async_fetch.py

The requests go to a small server of this script on 127.0.0.1: no other host.
"""
import asyncio
import ctypes
import http.server
import os
import sys
import threading
import time

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))
import renderfi as rf

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", lib_name))


class Handler(http.server.BaseHTTPRequestHandler):
    """/items answers at once; /slow after 5 seconds (it is cancelled first)."""

    def do_GET(self):
        if self.path == "/slow":
            time.sleep(5)
        body = b'[{"id": 1, "name": "Ann"}]'
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except OSError:
            pass  # the client went away (a cancelled request)

    def log_message(self, *args):
        pass


def body(ctx, handle):
    p, n = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
    rf._ok(lib, ctx, lib.rfFetchGetBody(ctx, handle, ctypes.byref(p), ctypes.byref(n)), "rfFetchGetBody")
    return ctypes.string_at(p, n.value).decode()


# region: py-async
async def pump(ctx, *futures):
    """The event loop of the app: rfUpdate delivers the requests' events (on
    this thread); asyncio runs the code that awaits them."""
    while not all(f.done() for f in futures):
        rf._ok(lib, ctx, lib.rfUpdate(ctx, 300.0, 200.0), "rfUpdate")
        await asyncio.sleep(0.005)


async def load_items(ctx, url, group):
    """useEffect(() => { fetch(url, { signal }) ... }) without the effect:
    the request is started by the code that needs it and stops with its group."""
    info = rf.RfFetchInfo(url=url, cancelGroup=group)
    done = rf.fetch_async(lib, ctx, info)
    await pump(ctx, done)
    answer = await done
    try:
        if answer.event.error != rf.RF_NET_OK:
            return "error: " + answer.texts["message"]
        return body(ctx, answer.handle)
    finally:
        lib.rfFetchRelease(ctx, answer.handle)
# endregion


def group(ctx, timeout_ms=0, parent=0):
    info = rf.RfCancelGroupInfo(timeoutMs=timeout_ms, parent=parent)
    g = rf.RfCancelGroup()
    rf._ok(lib, ctx, lib.rfCreateCancelGroup(ctx, ctypes.byref(info), ctypes.byref(g)), "rfCreateCancelGroup")
    return g.value


async def requests(ctx, base):
    screen = group(ctx)
    items = await load_items(ctx, base + "/items", screen)
    assert '"Ann"' in items, items
    # two slow requests of one screen: leaving it stops both
    slow = [rf.fetch_async(lib, ctx, rf.RfFetchInfo(url=base + "/slow", cancelGroup=g)) for g in (screen, group(ctx, parent=screen))]
    rf._ok(lib, ctx, lib.rfCancel(ctx, screen), "rfCancel")
    await pump(ctx, *slow)
    for f in slow:
        assert f.result().event.error == rf.RF_NET_ERROR_CANCELLED, f.result().texts
        lib.rfFetchRelease(ctx, f.result().handle)
    # AbortSignal.timeout(50)
    started = time.monotonic()
    text = await load_items(ctx, base + "/slow", group(ctx, timeout_ms=50))
    assert text.startswith("error:") and time.monotonic() - started < 4, text
    print("requests: ok")


# region: py-router
ROUTES = """<box>
  <nav-link id="to-ann" to="/users/ann">Ann</nav-link>
  <routes>
    <route path="/"><text>Home</text></route>
    <route path="/users/:id"><text id="name" text={route.params.id}/></route>
  </routes>
</box>"""

def navigate(ctx, kind, url="", delta=0):
    info = rf.RfNavigateInfo(kind=kind, url=url, delta=delta)
    return rf._ok(lib, ctx, lib.rfNavigate(ctx, ctypes.byref(info)), "rfNavigate")

def router(ctx):
    root = rf.RfNode()
    p, n = rf.utf8(ROUTES)
    rf._ok(lib, ctx, lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)), "rfLoadMarkup")
    rf._ok(lib, ctx, lib.rfSetRoot(ctx, root), "rfSetRoot")
    navigate(ctx, rf.RF_NAVIGATE_START, "/")
    navigate(ctx, rf.RF_NAVIGATE_PUSH, "/users/ann")
    r = rf.RfRouteInfo()
    rf._ok(lib, ctx, lib.rfGetRoute(ctx, ctypes.byref(r)), "rfGetRoute")
    assert ctypes.string_at(r.pattern, r.patternLength) == b"/users/:id"
    assert r.canGoBack
    assert navigate(ctx, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_SUCCESS
    assert navigate(ctx, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_EMPTY  # nothing before the first page
    names = []
    a = rf.RfAction()
    while lib.rfNextAction(ctx, ctypes.byref(a)) == rf.RF_SUCCESS:
        if a.event == rf.RF_ACTION_NAVIGATE:
            names.append(ctypes.string_at(a.name, a.nameLength).decode())
    assert names == ["/", "/users/ann", "/"], names
    print("router: ok")
# endregion


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:
        router(ctx)
        asyncio.run(requests(ctx, base))
    server.shutdown()


if __name__ == "__main__":
    main()
