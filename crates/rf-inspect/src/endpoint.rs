//! Where a running app listens, and how tools find it.
//!
//! Each app that serves the protocol writes one small JSON file into the
//! inspection folder ([`dir`]): its process id, name, mode, address and
//! token. Tools list the folder ([`list`]). Files of apps that are gone
//! are removed when found.

use rf_util::Json;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The address an app listens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// A Unix socket (Linux, macOS): only the user can open it.
    Unix(PathBuf),
    /// TCP on the loopback interface (Windows, or when asked for).
    Tcp(SocketAddr),
}

/// One app that serves the protocol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub pid: u32,
    /// The app's name (its window title or binary name).
    pub app: String,
    /// `release`, `debug` or `editor`.
    pub mode: String,
    pub address: Address,
    /// The secret a client sends first (`Inspector.attach`).
    pub token: String,
    /// The file that describes the endpoint.
    pub file: PathBuf,
}

/// The inspection folder: the environment variable `RF_INSPECT_DIR`, else
/// `$XDG_RUNTIME_DIR/renderfi-inspect`, else a folder for the user in the
/// temp directory (on Windows `%LOCALAPPDATA%\renderfi\inspect`).
pub fn dir() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = rf_util::env::text("RF_INSPECT_DIR") {
        return d.into();
    }
    if cfg!(windows) {
        if let Some(d) = var("LOCALAPPDATA") {
            return d.join("renderfi").join("inspect");
        }
    } else if let Some(d) = var("XDG_RUNTIME_DIR") {
        return d.join("renderfi-inspect");
    }
    let user = var("USER").or_else(|| var("USERNAME")).unwrap_or_else(|| "user".into());
    std::env::temp_dir().join(format!("renderfi-inspect-{}", user.to_string_lossy()))
}

/// Make the folder, for the user only where the system can say so.
#[cfg(feature = "agent")]
pub(crate) fn make_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        // a new folder is closed to others from the start
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        // it was there: look before any change. Through a link the change
        // of the permissions would land on another folder.
        if !std::fs::symlink_metadata(dir)?.file_type().is_dir() {
            return Err(io::Error::other(format!("{}: the inspection folder is a link or not a folder", dir.display())));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    Ok(())
}

/// The folder holds the token: it must be a real folder of this user that
/// nobody else can look into. A folder in a shared temp directory could
/// have been made by somebody else first (also as a link to another place).
/// Returns the user id of the folder's owner (this user).
#[cfg(unix)]
pub(crate) fn check_dir(dir: &Path) -> io::Result<u32> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let refuse = |why: &str| Err(io::Error::other(format!("{}: {why}", dir.display())));
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return refuse("the inspection folder is a link or not a folder");
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return refuse("other users can open the inspection folder");
    }
    // whose is it? A file made now belongs to this process's user.
    let probe = dir.join(format!(".owner-{}", std::process::id()));
    let _ = std::fs::remove_file(&probe);
    let mine = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).and_then(|f| f.metadata()).map(|m| m.uid());
    let _ = std::fs::remove_file(&probe);
    if mine? != meta.uid() {
        return refuse("the inspection folder belongs to another user");
    }
    Ok(meta.uid())
}

#[cfg(not(unix))]
pub(crate) fn check_dir(_: &Path) -> io::Result<u32> {
    Ok(0) // (%LOCALAPPDATA% is the user's own on Windows)
}

/// Is `path` a plain file (no link) of user `owner`, the kind of file an
/// app writes for its endpoint?
fn is_own_file(path: &Path, owner: u32) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.file_type().is_file() && meta.uid() == owner
    }
    #[cfg(not(unix))]
    {
        let _ = owner;
        meta.file_type().is_file()
    }
}

/// Is `path` a socket that an app made in the inspection folder `dir`: a
/// Unix socket (no link, no other kind of file), directly in the folder,
/// of user `owner`? Only such a file is ever removed besides the endpoint
/// files themselves.
#[cfg(unix)]
fn is_own_socket(path: &Path, dir: &Path, owner: u32) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let Some(name) = path.file_name() else { return false };
    // (compare the place by its parts: no `..`, no other folder)
    if path != dir.join(name) {
        return false;
    }
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket() && m.uid() == owner)
}

#[cfg(not(unix))]
fn is_own_socket(_: &Path, _: &Path, _: u32) -> bool {
    false
}

impl Endpoint {
    pub fn to_json(&self) -> Json {
        let (transport, address) = match &self.address {
            Address::Unix(p) => ("unix", p.display().to_string()),
            Address::Tcp(a) => ("tcp", a.to_string()),
        };
        Json::obj([("pid", self.pid.into()), ("app", self.app.as_str().into()), ("mode", self.mode.as_str().into()), ("transport", transport.into()), ("address", address.into()), ("token", self.token.as_str().into())])
    }

    /// Read an endpoint file. `None` when it is not one.
    pub fn read(file: &Path) -> Option<Endpoint> {
        let v = Json::parse(&std::fs::read_to_string(file).ok()?).ok()?;
        let address = match v.get("transport").as_str()? {
            "unix" => Address::Unix(PathBuf::from(v.get("address").as_str()?)),
            // only this computer: a file that names another host is not an
            // endpoint (a tool must never send a token over the network)
            "tcp" => Address::Tcp(v.get("address").as_str()?.parse().ok().filter(|a: &SocketAddr| a.ip().is_loopback())?),
            _ => return None,
        };
        Some(Endpoint { pid: v.get("pid").as_u64()? as u32, app: v.get("app").as_str()?.to_string(), mode: v.get("mode").as_str().unwrap_or("").to_string(), address, token: v.get("token").as_str()?.to_string(), file: file.to_path_buf() })
    }

    /// Write the endpoint file (readable by the user only).
    #[cfg(feature = "agent")]
    pub(crate) fn write(&self) -> io::Result<()> {
        // a new file, never one that is already there (it could be a link,
        // or a file somebody else can read)
        let _ = std::fs::remove_file(&self.file);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&self.file)?.write_all(self.to_json().pretty().as_bytes())
    }

    /// Open a connection to the app.
    pub fn open(&self) -> io::Result<Stream> {
        match &self.address {
            #[cfg(unix)]
            Address::Unix(p) => std::os::unix::net::UnixStream::connect(p).map(Stream::Unix),
            #[cfg(not(unix))]
            Address::Unix(_) => Err(io::Error::other("Unix sockets are not available on this system")),
            Address::Tcp(a) => TcpStream::connect_timeout(a, Duration::from_secs(2)).map(Stream::Tcp),
        }
    }
}

/// The apps that serve the protocol now, by process id. Files of apps that
/// no longer answer are removed.
///
/// The folder must be a real folder of this user that is closed to other
/// users (the same check as the app side makes). From any other folder
/// nothing is read and nothing is removed: its files could come from
/// somebody else. Only two kinds of file are ever removed, both made by an
/// app of this user in this folder: an endpoint file (a plain `.json`
/// file) and its Unix socket. A path that an endpoint file names is never
/// removed because the file names it: it must be a socket, directly in
/// the folder, of this user.
pub fn list(dir: &Path) -> Vec<Endpoint> {
    let Ok(owner) = check_dir(dir) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
        if !is_own_file(&path, owner) {
            continue;
        }
        let Some(endpoint) = Endpoint::read(&path) else { continue };
        if endpoint.open().is_ok() {
            out.push(endpoint);
        } else {
            let _ = std::fs::remove_file(&path);
            if let Address::Unix(socket) = &endpoint.address
                && is_own_socket(socket, dir, owner)
            {
                let _ = std::fs::remove_file(socket);
            }
        }
    }
    out.sort_by_key(|e| e.pid);
    out
}

/// A connection: a Unix socket or a TCP socket.
#[derive(Debug)]
pub enum Stream {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
    Tcp(TcpStream),
}

impl Stream {
    pub fn try_clone(&self) -> io::Result<Stream> {
        Ok(match self {
            #[cfg(unix)]
            Stream::Unix(s) => Stream::Unix(s.try_clone()?),
            Stream::Tcp(s) => Stream::Tcp(s.try_clone()?),
        })
    }

    /// How long a read waits (`None`: for ever).
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.set_read_timeout(timeout),
            Stream::Tcp(s) => s.set_read_timeout(timeout),
        }
    }

    /// Close both directions (reads and writes on all clones end).
    pub fn shutdown(&self) {
        let _ = match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.shutdown(std::net::Shutdown::Both),
            Stream::Tcp(s) => s.shutdown(std::net::Shutdown::Both),
        };
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.read(buf),
            Stream::Tcp(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.write(buf),
            Stream::Tcp(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.flush(),
            Stream::Tcp(s) => s.flush(),
        }
    }
}
