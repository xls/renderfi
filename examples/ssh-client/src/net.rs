//! The SSH session on russh, on a thread with its own tokio runtime. The
//! UI talks to it only through [`Command`]s and [`Event`]s (bridge.rs).

use crate::bridge::{Auth, Command, Event, Size, Target};
use russh::client::{self, Handle};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Where events go: the UI's queue, and a wake of its loop.
pub type Notify = Arc<dyn Fn(Event) + Send + Sync>;

/// Start the network thread. The returned sender takes the UI's commands.
pub fn start(notify: Notify) -> mpsc::UnboundedSender<Command> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("ssh".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("a tokio runtime");
            rt.block_on(run(rx, notify));
        })
        .expect("the ssh thread");
    tx
}

/// One session after the other: wait for Connect, run the session until it
/// closes, then wait again (reconnect).
async fn run(mut commands: mpsc::UnboundedReceiver<Command>, notify: Notify) {
    while let Some(c) = commands.recv().await {
        if let Command::Connect { target, auth, size } = c {
            let why = match session(&target, auth, size, &mut commands, &notify).await {
                Ok(()) => String::new(),
                Err(e) => e,
            };
            notify(Event::Closed(why));
        }
    }
}

/// Checks the server's key against `~/.ssh/known_hosts` and asks the user
/// about a key it does not know.
struct Client {
    host: String,
    port: u16,
    notify: Notify,
    answers: mpsc::UnboundedReceiver<bool>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            (self.notify)(Event::Status("the server sent a certificate; this sample only checks plain host keys".into()));
            return Ok(false);
        };
        match russh::keys::check_known_hosts(&self.host, self.port, key) {
            Ok(true) => Ok(true),
            Ok(false) => {
                let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
                (self.notify)(Event::UnknownHostKey { host: format!("{}:{}", self.host, self.port), fingerprint });
                let yes = self.answers.recv().await.unwrap_or(false);
                if yes && let Err(e) = russh::keys::known_hosts::learn_known_hosts(&self.host, self.port, key) {
                    (self.notify)(Event::Status(format!("the key is trusted for now, but not saved: {e}")));
                }
                Ok(yes)
            }
            // the key changed: maybe an attack; never connect
            Err(e) => {
                (self.notify)(Event::Status(format!("the host key of {} does not match known_hosts ({e}): not connecting", self.host)));
                Ok(false)
            }
        }
    }
}

async fn session(target: &Target, auth: Auth, size: Size, commands: &mut mpsc::UnboundedReceiver<Command>, notify: &Notify) -> Result<(), String> {
    notify(Event::Status(format!("connecting to {}:{}", target.host, target.port)));
    let (answer_tx, answers) = mpsc::unbounded_channel();
    let client = Client { host: target.host.clone(), port: target.port, notify: notify.clone(), answers };
    let config = Arc::new(client::Config::default());
    let connect = client::connect(config, (target.host.as_str(), target.port), client);
    tokio::pin!(connect);
    // the user answers the host key question while the connect runs
    let mut handle: Handle<Client> = loop {
        tokio::select! {
            r = &mut connect => break r.map_err(|e| format!("cannot connect to {}:{}: {e}", target.host, target.port))?,
            c = commands.recv() => match c {
                Some(Command::TrustHostKey(yes)) => { let _ = answer_tx.send(yes); }
                Some(Command::Disconnect) | None => return Err("cancelled".into()),
                Some(_) => {}
            },
        }
    };
    notify(Event::Status(format!("authenticating as {}", target.user)));
    let ok = match auth {
        Auth::Password(p) => handle.authenticate_password(&target.user, p).await,
        Auth::KeyFile { path, passphrase } => {
            let key = russh::keys::load_secret_key(&path, passphrase.as_deref()).map_err(|e| format!("cannot read the key {}: {e}", path.display()))?;
            let hash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
            handle.authenticate_publickey(&target.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await
        }
    }
    .map_err(|e| format!("authentication failed: {e}"))?;
    if !ok.success() {
        return Err(format!("the server did not accept the login of {}", target.user));
    }
    let mut channel = handle.channel_open_session().await.map_err(|e| format!("cannot open a session: {e}"))?;
    channel.request_pty(false, "xterm-256color", size.cols, size.rows, size.width_px, size.height_px, &[]).await.map_err(|e| e.to_string())?;
    channel.request_shell(true).await.map_err(|e| e.to_string())?;
    notify(Event::Connected);
    loop {
        tokio::select! {
            msg = channel.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => notify(Event::Output(data.to_vec())),
                Some(ChannelMsg::ExitStatus { exit_status }) if exit_status != 0 => notify(Event::Status(format!("the shell exited with {exit_status}"))),
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
            c = commands.recv() => match c {
                Some(Command::Input(bytes)) => channel.data_bytes(bytes).await.map_err(|e| e.to_string())?,
                Some(Command::Resize(s)) => channel.window_change(s.cols, s.rows, s.width_px, s.height_px).await.map_err(|e| e.to_string())?,
                Some(Command::Disconnect) | None => break,
                Some(_) => {}
            },
        }
    }
    let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
    Ok(())
}
