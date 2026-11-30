"""A terminal fed by the app, from Python: the pattern of an SSH client.
The code of docs/guide/terminal.md.

    cargo build --release -p rf-capi --features cpu-renderer
    python3 examples/python/terminal.py

The "remote" is a tiny line-based shell in this script (FakeRemote): no
network and no server. With paramiko it would be a channel; the comments
say where it plugs in. This script does not need paramiko.
"""
import ctypes
import os
import sys

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))
import renderfi as rf

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", lib_name))

W, H = 700.0, 400.0


class FakeRemote:
    """The other side: it echoes what is typed and runs `echo`, `size` and `exit`."""

    def __init__(self):
        self.line, self.out, self.size, self.closed = "", b"", (80, 24), False
        self.out += b"fake remote ready\r\n$ "

    def send(self, data):
        for ch in data.decode("utf-8", "replace"):
            if ch == "\r":
                self.out += b"\r\n" + self.run(self.line.strip()) + (b"" if self.closed else b"$ ")
                self.line = ""
            elif ch == "\x7f":
                if self.line:
                    self.line = self.line[:-1]
                    self.out += b"\x08 \x08"
            elif ch.isprintable():
                self.line += ch
                self.out += ch.encode()

    def run(self, line):
        cmd, _, rest = line.partition(" ")
        if cmd == "echo":
            return rest.encode() + b"\r\n"
        if cmd == "size":
            return b"%d columns, %d rows\r\n" % self.size
        if cmd == "exit":
            self.closed = True
            return b"logout\r\n"
        return (cmd + ": command not found\r\n").encode() if cmd else b""

    def resize(self, cols, rows):
        self.size = (cols, rows)

    def recv(self):
        data, self.out = self.out, b""
        return data


def text(ptr, length):
    return ctypes.string_at(ptr, length).decode()


# region: py-terminal
def pump(ui, term, remote):
    """One turn of the app's loop: the update, then the terminal's actions
    go to the remote and its answer goes into the terminal."""
    ui.update(W, H)
    while (a := ui.next_action()) is not None:
        if a.event != rf.RF_ACTION_EMIT or a.node != term.handle:
            continue
        name, payload = text(a.name, a.nameLength), rf.from_value(a.payload)
        if name == "term.input":
            remote.send(payload.encode())  # paramiko: channel.send(payload)
        elif name == "term.resize":
            cols, rows, _, _ = map(int, payload.split())
            remote.resize(cols, rows)  # paramiko: channel.resize_pty(cols, rows)
    # paramiko: data = channel.recv(65536) on a reader thread; the loop takes it here
    data = remote.recv()
    if data:
        term.terminal.write(data)  # rfTerminalWrite: shown at the next update


def run_session(ui):
    ui.engine.types.enable_terminal()  # rfEnableTerminal
    ui.set_root(ui.load_markup('<box><terminal id="remote" style="width: 640px; height: 360px"/></box>'))
    term = ui.get_node_by_id("remote")
    remote = FakeRemote()  # paramiko: client.connect(...); channel = client.invoke_shell()
    for _ in range(3):
        pump(ui, term, remote)
    term.focus()
    for line in ("echo hello from python", "size"):
        ui.input(rf.RfInputEvent(type=rf.RF_INPUT_TEXT, text=line))  # the binding fills textLength
        ui.input(rf.RfInputEvent(type=rf.RF_INPUT_KEY_DOWN, key=rf.RF_KEY_ENTER))
        for _ in range(3):
            pump(ui, term, remote)
    return term
# endregion


def main():
    with rf.Context(lib) as ui:
        term = run_session(ui)
        screen = term.terminal.get_text()
        assert "hello from python\n" in screen, screen
        info = term.terminal.get_info()
        assert info.mode == rf.RF_TERMINAL_MODE_APP
        assert "%d columns, %d rows" % (info.columns, info.rows) in screen, screen
        # find a text in the screen: it is selected
        term.terminal.find(rf.RfTerminalFindInfo(pText="HELLO", flags=rf.RF_TERMINAL_FIND_BACKWARD_BIT))
        print("terminal.py: ok (%dx%d cells)" % (info.columns, info.rows))


if __name__ == "__main__":
    main()
