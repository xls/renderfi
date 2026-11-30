//! The page of the client and what its buttons do.

use crate::bridge::{Auth, Bridge, State, Target};
use renderfi::{Action, NodeId, Ui};
use std::path::PathBuf;

pub const PAGE: &str = r##"
<box class="app">
  <box id="form" class="form">
    <text class="title">Connect with SSH</text>
    <box class="row"><text class="label">Host</text><input id="target" class="field" placeholder="user@host or user@host:port" on-submit="connect"/></box>
    <box class="row"><text class="label">Password</text><input id="password" class="field" password="true" placeholder="empty: log in with the key file" on-submit="connect"/></box>
    <box class="row"><text class="label">Key file</text><input id="key" class="field" placeholder="~/.ssh/id_ed25519"/></box>
    <box class="row"><text class="label">Passphrase</text><input id="passphrase" class="field" password="true" placeholder="of the key file, if it has one" on-submit="connect"/></box>
    <box class="buttons"><box class="button" focusable="true" role="button" on-click="connect" on-key="connect"><text>Connect</text></box></box>
    <text id="error" class="error"/>
  </box>
  <box id="session" class="session hidden">
    <box class="bar">
      <text id="status" class="status"/>
      <box class="button" role="button" on-click="disconnect"><text>Disconnect</text></box>
      <box class="button" role="button" on-click="reconnect"><text>Reconnect</text></box>
      <box class="button" role="button" on-click="form"><text>Other host</text></box>
    </box>
    <terminal id="term" class="term"/>
  </box>
  <box id="hostkey" class="dialog hidden">
    <box class="card">
      <text class="title">Unknown host key</text>
      <text id="hostkey-text" class="note"/>
      <box class="buttons">
        <box class="button" role="button" on-click="hostkey.trust"><text>Trust and connect</text></box>
        <box class="button" role="button" on-click="hostkey.reject"><text>Cancel</text></box>
      </box>
    </box>
  </box>
</box>"##;

pub const CSS: &str = r#"
.app { width: 100%; height: 100%; background-color: #101216; color: #e4e6eb; font-size: 14px; position: relative; }
.hidden { display: none; }
.form { flex-direction: column; gap: 10px; padding: 24px; width: 520px; }
.title { font-size: 18px; font-weight: bold; }
.row { flex-direction: row; align-items: center; gap: 10px; }
.label { width: 90px; color: #9aa3b2; }
.field { flex-grow: 1; padding: 6px 8px; border: 1px solid #3a404c; border-radius: 4px; background-color: #181b21; }
.buttons { flex-direction: row; gap: 8px; }
.button { padding: 6px 12px; border-radius: 4px; background-color: #2d5bd7; cursor: pointer; }
.button:hover { background-color: #3a6cf0; }
.error { color: #ff7a85; }
.session { flex-direction: column; width: 100%; height: 100%; }
.bar { flex-direction: row; align-items: center; gap: 8px; padding: 6px 10px; }
.status { flex-grow: 1; color: #9aa3b2; }
.term { flex-grow: 1; min-height: 0; }
.dialog { position: absolute; left: 0; top: 0; width: 100%; height: 100%; background-color: #00000099; align-items: center; justify-content: center; }
.card { flex-direction: column; gap: 12px; padding: 20px; width: 460px; background-color: #1d2129; border-radius: 8px; }
.note { white-space: pre-wrap; }
"#;

/// The page and its nodes.
pub struct Page {
    pub term: NodeId,
    form: NodeId,
    session: NodeId,
    hostkey: NodeId,
}

fn find(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("#{id} is in the page"))
}

fn text_of(ui: &Ui, id: &str) -> String {
    ui.get(find(ui, id), "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn set_text(ui: &mut Ui, id: &str, text: &str) {
    let _ = ui.set(find(ui, id), "text", text);
}

/// `~/x` with the home folder.
fn expand(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}

impl Page {
    /// Build the page. `target`: the command line's `user@host`, if any.
    pub fn build(ui: &mut Ui, target: Option<&str>) -> Page {
        rf_terminal::install(ui).expect("the terminal type");
        ui.set_stylesheet("ssh-client", CSS).expect("the page's CSS");
        let root = ui.load_markup(PAGE).expect("the page");
        ui.set_root(root).expect("root");
        let page = Page { term: find(ui, "term"), form: find(ui, "form"), session: find(ui, "session"), hostkey: find(ui, "hostkey") };
        if let Some(t) = target {
            set_text(ui, "target", t);
        }
        let key = expand("~/.ssh/id_ed25519");
        if key.exists() {
            set_text(ui, "key", "~/.ssh/id_ed25519");
        }
        ui.focus(ui.find(if target.is_some() { "password" } else { "target" }));
        page
    }

    /// What the form says: where to and how to log in.
    pub fn form(&self, ui: &Ui) -> Result<(Target, Auth), String> {
        let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let target = Target::parse(&text_of(ui, "target"), &user)?;
        let password = text_of(ui, "password");
        let key = text_of(ui, "key");
        let auth = if !password.is_empty() {
            Auth::Password(password)
        } else if !key.trim().is_empty() {
            let passphrase = Some(text_of(ui, "passphrase")).filter(|p| !p.is_empty());
            Auth::KeyFile { path: expand(key.trim()), passphrase }
        } else {
            return Err("give a password or a key file".into());
        };
        Ok((target, auth))
    }

    /// The buttons, then the terminal's actions for the session.
    pub fn actions(&self, ui: &mut Ui, bridge: &mut Bridge, last: &mut Option<(Target, Auth)>, actions: &[Action]) {
        for a in actions {
            match &*a.name {
                "connect" => match self.form(ui) {
                    Ok((target, auth)) => {
                        set_text(ui, "error", "");
                        *last = Some((target.clone(), auth.clone()));
                        bridge.connect(target, auth);
                    }
                    Err(e) => set_text(ui, "error", &e),
                },
                "disconnect" => bridge.disconnect(),
                "reconnect" => {
                    if let Some((t, auth)) = last.clone() {
                        bridge.disconnect();
                        bridge.connect(t, auth);
                    }
                }
                "form" => {
                    bridge.disconnect();
                    bridge.state = State::Idle;
                }
                "hostkey.trust" => bridge.trust_host_key(true),
                "hostkey.reject" => bridge.trust_host_key(false),
                _ => {}
            }
        }
        bridge.actions(actions);
    }

    /// Show what the bridge's state says: the form or the terminal, the
    /// host key question, the status and the errors.
    pub fn show(&self, ui: &mut Ui, bridge: &Bridge) {
        let in_session = matches!(bridge.state, State::Connected | State::Connecting | State::AskingHostKey { .. }) || matches!(&bridge.state, State::Closed(why) if why.is_empty());
        let _ = ui.set_class(self.form, "hidden", in_session);
        let _ = ui.set_class(self.session, "hidden", !in_session);
        let asking = matches!(bridge.state, State::AskingHostKey { .. });
        let _ = ui.set_class(self.hostkey, "hidden", !asking);
        if let State::AskingHostKey { host, fingerprint } = &bridge.state {
            set_text(ui, "hostkey-text", &format!("{host} is not in ~/.ssh/known_hosts.\nIts key: {fingerprint}\n\nTrust it only when you know this is the key of that host. A trusted key is added to known_hosts."));
        }
        if let State::Closed(why) = &bridge.state
            && !why.is_empty()
        {
            set_text(ui, "error", why);
        }
        set_text(ui, "status", &bridge.status);
        if in_session && ui.focused() != Some(self.term) && !asking && matches!(bridge.state, State::Connected) {
            ui.focus(Some(self.term));
        }
    }
}
