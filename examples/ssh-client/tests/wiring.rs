//! The wiring between the terminal and the SSH session, with a fake
//! channel in place of SSH: no server, no network.

use renderfi::{Input, Key, Modifiers, Ui};
use ssh_client::bridge::{Auth, Bridge, Command, Event, Size, State, Target};
use ssh_client::ui::Page;
use std::sync::mpsc;

const W: f32 = 900.0;
const H: f32 = 560.0;

/// A page and a bridge whose commands go into a queue the test reads.
fn setup() -> (Ui, Page, Bridge, mpsc::Receiver<Command>) {
    let mut ui = Ui::with_threads(1);
    let page = Page::build(&mut ui, Some("me@example.org:2222"));
    let (tx, rx) = mpsc::channel();
    let bridge = Bridge::new(page.term, move |c| tx.send(c).unwrap());
    (ui, page, bridge, rx)
}

fn turn(ui: &mut Ui, page: &Page, bridge: &mut Bridge) {
    ui.update(W, H);
    let actions = ui.take_actions();
    page.actions(ui, bridge, &mut None, &actions);
    page.show(ui, bridge);
    ui.update(W, H);
}

#[test]
fn targets_parse() {
    assert_eq!(Target::parse("ann@host:2222", "x"), Ok(Target { user: "ann".into(), host: "host".into(), port: 2222 }));
    assert_eq!(Target::parse("host", "bob"), Ok(Target { user: "bob".into(), host: "host".into(), port: 22 }));
    assert!(Target::parse("ann@", "x").is_err());
    assert!(Target::parse("ann@host:port", "x").is_err());
}

#[test]
fn the_terminal_and_the_session_are_joined() {
    let (mut ui, page, mut bridge, commands) = setup();
    turn(&mut ui, &page, &mut bridge);
    // the form: the command line's target, and a password
    ui.set(ui.find("password").unwrap(), "text", "secret").unwrap();
    let (target, auth) = page.form(&ui).unwrap();
    assert_eq!((target.host.as_str(), target.port, auth.clone()), ("example.org", 2222, Auth::Password("secret".into())));
    bridge.connect(target, auth);
    let Ok(Command::Connect { size, .. }) = commands.try_recv() else { panic!("no Connect") };
    assert!(size.cols > 0);
    // the session asks about an unknown host key; the user trusts it
    bridge.event(&mut ui, Event::UnknownHostKey { host: "example.org:2222".into(), fingerprint: "SHA256:abc".into() });
    page.show(&mut ui, &bridge);
    ui.update(W, H);
    assert!(ui.dump_tree().contains("SHA256:abc"));
    bridge.trust_host_key(true);
    assert_eq!(commands.try_recv(), Ok(Command::TrustHostKey(true)));
    // connected: the terminal's size goes to the session at once (window-change)
    bridge.event(&mut ui, Event::Connected);
    turn(&mut ui, &page, &mut bridge);
    let info = rf_terminal::info(&mut ui, page.term).unwrap();
    let sizes: Vec<Size> = commands.try_iter().filter_map(|c| if let Command::Resize(s) = c { Some(s) } else { None }).collect();
    assert_eq!(sizes.last().map(|s| (s.cols, s.rows)), Some((info.cols as u32, info.rows as u32)));
    // the remote's output shows in the terminal
    bridge.event(&mut ui, Event::Output(b"Welcome to example.org\r\n$ ".to_vec()));
    turn(&mut ui, &page, &mut bridge);
    assert!(rf_terminal::text(&mut ui, page.term).unwrap().starts_with("Welcome to example.org\n$"));
    // typed keys go to the session as bytes
    assert_eq!(ui.focused(), Some(page.term));
    let mut actions = ui.input(Input::Text("ls".into()));
    actions.extend(ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() }));
    page.actions(&mut ui, &mut bridge, &mut None, &actions);
    let sent: Vec<u8> = commands.try_iter().filter_map(|c| if let Command::Input(b) = c { Some(b) } else { None }).flatten().collect();
    assert_eq!(sent, b"ls\r");
    // a smaller window: the session gets a window change
    ui.set_style(page.term, "flex-grow: 0; height: 200px; width: 400px").unwrap();
    turn(&mut ui, &page, &mut bridge);
    let resized = commands.try_iter().any(|c| matches!(c, Command::Resize(s) if s.cols < info.cols as u32));
    assert!(resized, "no window change after the resize");
    // the connection ends with an error: the form shows it
    bridge.event(&mut ui, Event::Closed("the server closed the connection".into()));
    page.show(&mut ui, &bridge);
    ui.update(W, H);
    assert_eq!(bridge.state, State::Closed("the server closed the connection".into()));
    assert!(ui.dump_tree().contains("the server closed the connection"));
}
