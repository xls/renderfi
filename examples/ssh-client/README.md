# ssh-client: an SSH client on the terminal widget

A small SSH client: a connect form, then the remote shell in renderfi's `terminal` element. It shows how a real protocol plugs into a terminal in app mode (a `<terminal>` without `command`):

- the bytes the widget sends (`term.input` actions: keys, pastes, the terminal's answers) go to the SSH channel;
- its size (`term.resize`) goes to the server as a window change;
- what the channel reads goes into the widget with `rf_terminal::write`.

The guide page is [docs/guide/terminal.md](../../docs/guide/terminal.md).

## Build and run

```sh
cargo run --manifest-path examples/ssh-client/Cargo.toml -- user@host
cargo run --manifest-path examples/ssh-client/Cargo.toml -- user@host:2222
cargo test --manifest-path examples/ssh-client/Cargo.toml
```

The first build downloads the dependencies (it needs the network once). Native only (TCP): there is no web version.

## What it does

- Connects to `host:port` as `user` (from the command line or the form).
- Logs in with a password, or with a key file (default `~/.ssh/id_ed25519` when it exists), with its passphrase.
- Checks the server's key against `~/.ssh/known_hosts`. An unknown key is shown with its SHA-256 fingerprint in a dialog, and is added to `known_hosts` only when you trust it. A key that does not match `known_hosts` stops the connection.
- Resizes the remote terminal when the window changes size.
- Disconnect, Reconnect (the same host and login), and Other host (back to the form).
- Errors (no route, a refused login, a changed host key) show in the form.

## Files

| file | what it is |
|---|---|
| `src/bridge.rs` | the terminal joined to a session through two queues (commands to it, events from it). No SSH in it |
| `src/net.rs` | the SSH session on russh, on its own thread with a tokio runtime |
| `src/ui.rs` | the page: the form, the terminal, the host key dialog |
| `src/main.rs` | the window and the loop (rf-app) |
| `tests/wiring.rs` | the wiring with a fake channel: no server and no network |

## Why this sample has dependencies from crates.io

renderfi itself has no dependencies from crates.io, and its CI builds offline. SSH needs a lot of cryptography, so this sample uses an SSH library: [russh](https://crates.io/crates/russh) 0.64.1 (Apache-2.0, an SSH client and server in Rust; its cryptography here comes from `ring`) on the [tokio](https://crates.io/crates/tokio) runtime (MIT). That is why it is a Cargo project of its own: it has its own `[workspace]` table and its own `Cargo.lock`, and the root `Cargo.toml` lists it in `exclude`. It is the only sample that does this. The rest of renderfi never builds it.
