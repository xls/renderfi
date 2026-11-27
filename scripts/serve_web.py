#!/usr/bin/env python3
"""Serve a web build of a renderfi app on this machine.

    python3 scripts/serve_web.py [folder] [port]

`folder` is what scripts/build_web.sh wrote (default: out/web, which lists
the apps); `port` defaults to 8000. Then open http://localhost:8000/.

It is Python's own http.server with two things added:
- `.wasm` files are sent as `application/wasm`, so the browser compiles them
  while they load;
- the headers that make a page "cross-origin isolated" (COOP and COEP).
  renderfi does not need them today; shared memory for threads will.

WebGPU needs a secure page: `localhost` counts as one, another machine's
address needs https.
"""

import http.server
import os
import sys


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "text/javascript",
        ".mjs": "text/javascript",
    }

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        # a build changes the files: never serve an old one
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "out", "web")
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 8000
    if not os.path.isdir(folder):
        sys.exit(f"serve_web: no folder {folder} (run scripts/build_web.sh <app> first)")
    os.chdir(folder)
    # this machine only
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"serving {os.getcwd()} at http://localhost:{port}/ (Ctrl+C stops)")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
