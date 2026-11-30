"""Requests as asyncio futures, cancel groups and the router from Python.
The code of docs/guide/async.md and docs/guide/navigation.md.

    cargo build --release -p rf-capi --features cpu-renderer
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


# region: py-async
async def pump(ui, *futures):
    """The event loop of the app: update delivers the requests' events (on
    this thread); asyncio runs the code that awaits them."""
    while not all(f.done() for f in futures):
        ui.update(300.0, 200.0)
        await asyncio.sleep(0.005)


async def load_items(ui, url, group):
    """useEffect(() => { fetch(url, { signal }) ... }) without the effect:
    the request is started by the code that needs it and stops with its group."""
    done = ui.net.fetch_async(rf.RfFetchInfo(url=url, cancelGroup=group))
    await pump(ui, done)
    answer = await done
    try:
        if answer.event.error != rf.RF_NET_OK:
            return "error: " + answer.texts["message"]
        return ui.net.fetch_get_body(answer.handle).decode()  # the bytes, copied
    finally:
        ui.net.fetch_release(answer.handle)
# endregion


def group(ui, timeout_ms=0, parent=0):
    """A cancel group (an AbortController); the raw value of its handle."""
    return ui.net.create_cancel_group(rf.RfCancelGroupInfo(timeoutMs=timeout_ms, parent=parent))


async def requests(ui, base):
    screen = group(ui)
    items = await load_items(ui, base + "/items", screen)
    assert '"Ann"' in items, items
    # two slow requests of one screen: leaving it stops both
    slow = [ui.net.fetch_async(rf.RfFetchInfo(url=base + "/slow", cancelGroup=g)) for g in (screen, group(ui, parent=screen))]
    ui.net.cancel(screen)
    await pump(ui, *slow)
    for f in slow:
        assert f.result().event.error == rf.RF_NET_ERROR_CANCELLED, f.result().texts
        ui.net.fetch_release(f.result().handle)
    # AbortSignal.timeout(50)
    started = time.monotonic()
    text = await load_items(ui, base + "/slow", group(ui, timeout_ms=50))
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

def navigate(ui, kind, url="", delta=0):
    return ui.router.navigate(rf.RfNavigateInfo(kind=kind, url=url, delta=delta))

def router(ui):
    ui.set_root(ui.load_markup(ROUTES))
    navigate(ui, rf.RF_NAVIGATE_START, "/")
    navigate(ui, rf.RF_NAVIGATE_PUSH, "/users/ann")
    r = ui.router.get_route()
    assert ctypes.string_at(r.pattern, r.patternLength) == b"/users/:id"
    assert r.canGoBack
    assert navigate(ui, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_SUCCESS
    assert navigate(ui, rf.RF_NAVIGATE_GO, delta=-1) == rf.RF_EMPTY  # nothing before the first page
    names = []
    while (a := ui.next_action()) is not None:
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
    with rf.Context(lib, load_default_fonts=False) as ui:
        router(ui)
        asyncio.run(requests(ui, base))
    server.shutdown()


if __name__ == "__main__":
    main()
