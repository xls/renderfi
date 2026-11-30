//! The remote terminal of the example without a window: keys go to the
//! fake remote as `term.input`, its answers come back into the screen.

use renderfi::{Input, Key, Modifiers, Ui};
use terminal_demo::{FakeRemote, Link};

const W: f32 = 900.0;
const H: f32 = 500.0;

/// One turn of the app's loop: an update, then the actions go over the
/// link and the remote's answer comes back.
fn turn(ui: &mut Ui, link: &mut Link) {
    ui.update(W, H);
    let actions = ui.take_actions();
    link.actions(&actions);
    link.receive(ui);
    ui.update(W, H);
}

#[test]
fn keys_go_to_the_remote_and_its_answers_show() {
    let mut ui = Ui::with_threads(1);
    let (local, remote) = terminal_demo::build(&mut ui, false);
    assert!(local.is_none());
    let mut link = Link { node: remote, remote: FakeRemote::connect() };
    link.receive(&mut ui);
    turn(&mut ui, &mut link);
    ui.focus(Some(remote));
    // typed text and Enter come out as term.input actions and reach the remote
    for text in ["echo hello there", "size"] {
        let mut actions = ui.input(Input::Text(text.into()));
        actions.extend(ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() }));
        link.actions(&actions);
        link.receive(&mut ui);
        turn(&mut ui, &mut link);
    }
    let screen = rf_terminal::text(&mut ui, remote).unwrap();
    assert!(screen.contains("$ echo hello there\nhello there\n"), "{screen}");
    // the remote got the terminal's size from term.resize
    let info = rf_terminal::info(&mut ui, remote).unwrap();
    assert!(screen.contains(&format!("{} columns, {} rows", info.cols, info.rows)), "{screen}");
    // the other side closes
    let mut actions = ui.input(Input::Text("exit".into()));
    actions.extend(ui.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() }));
    link.actions(&actions);
    assert!(link.remote.closed);
}
