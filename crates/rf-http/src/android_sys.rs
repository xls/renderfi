//! Java's HTTP and TLS for native code on Android (also used by rf-net).
//!
//! Android gives native code no TLS library: Java has it. The Java side is
//! `com.renderfi.Net` (`crates/rf-platform/android/com/renderfi/Net.java`,
//! compiled into every APK by `scripts/build_android.sh`); this module
//! calls it through rf-jni:
//!
//! - [`Http`]: one exchange with `HttpURLConnection` (http and https).
//! - [`Socket`]: a TCP connection, made TLS on request (`SSLSocket`, with
//!   the certificate and its host name checked), as a byte stream.
//!
//! Every call blocks its thread. Call them on worker threads, never on
//! Android's main thread (Android refuses network calls there). A thread
//! that calls them is attached to the Java VM and detached when it ends
//! ([`rf_jni::thread_env`]).

use rf_jni::{Env, Global, JObject, Ret, Value};
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The size of the Java buffer for one read or write.
const CHUNK: usize = 64 << 10;

/// What kind of failure Java had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Timeout,
    /// TLS: the handshake, the certificate or its host name.
    Tls,
    InvalidUrl,
    Unsupported,
    Io,
}

/// A failure of a Java call: its kind and the text of the exception.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    pub text: String,
}

impl Failure {
    fn io(text: impl Into<String>) -> Failure {
        Failure { kind: Kind::Io, text: text.into() }
    }

    /// Java's "kind\ttext".
    fn parse(s: &str) -> Failure {
        let (kind, text) = s.split_once('\t').unwrap_or(("io", s));
        let kind = match kind {
            "timeout" => Kind::Timeout,
            "tls" => Kind::Tls,
            "url" => Kind::InvalidUrl,
            "unsupported" => Kind::Unsupported,
            _ => Kind::Io,
        };
        Failure { kind, text: if text.is_empty() { "the Java call failed".into() } else { text.into() } }
    }
}

impl From<rf_jni::Error> for Failure {
    fn from(e: rf_jni::Error) -> Failure {
        Failure::io(e.0)
    }
}

impl From<Failure> for crate::Error {
    fn from(f: Failure) -> crate::Error {
        match f.kind {
            Kind::Timeout => crate::Error::Timeout,
            Kind::Tls => crate::Error::Io(format!("TLS: {}", f.text)),
            Kind::InvalidUrl => crate::Error::InvalidUrl(f.text),
            Kind::Unsupported => crate::Error::Unsupported(f.text),
            Kind::Io => crate::Error::Io(f.text),
        }
    }
}

/// The env of this thread.
fn env() -> Result<Env, Failure> {
    rf_jni::thread_env().ok_or_else(|| Failure::io("no Java VM (not an Android app?)"))
}

/// `com.renderfi.Net`, loaded once (a global reference kept for ever).
fn net_class(env: &Env) -> Result<JObject, Failure> {
    static CLASS: AtomicUsize = AtomicUsize::new(0);
    let c = CLASS.load(Ordering::Acquire);
    if c != 0 {
        return Ok(c as JObject);
    }
    let class = rf_jni::app_class(env, "com.renderfi.Net").map_err(|e| Failure::io(format!("{e} (is Net.java in the APK?)")))?;
    let raw = class.get();
    match CLASS.compare_exchange(0, raw as usize, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            std::mem::forget(class);
            Ok(raw)
        }
        // another thread was first: use its reference, drop ours
        Err(other) => Ok(other as JObject),
    }
}

/// A time limit as Java's milliseconds: 0 is none, so a limit is at least 1.
fn ms(limit: Option<Duration>) -> i32 {
    limit.map_or(0, |d| d.as_millis().clamp(1, i32::MAX as u128) as i32)
}

/// A Java object of `com.renderfi.Net` (an `Http` or a `Conn`) and the
/// buffers for its reads and writes.
struct Obj {
    obj: Global,
    /// One `byte[]` for reads and one for writes: a reader and a writer
    /// may work at the same time.
    read_buf: Mutex<Option<Global>>,
    write_buf: Mutex<Option<Global>>,
}

impl Obj {
    /// From what a static factory of `Net` returned; a failure it kept
    /// (its `error()`) is the error.
    fn from_factory(env: &Env, obj: JObject) -> Result<Obj, Failure> {
        // SAFETY: a live local reference of this thread.
        let obj = unsafe { Global::new(env, obj) }.ok_or_else(|| Failure::io("the Java call made no object"))?;
        let o = Obj { obj, read_buf: Mutex::new(None), write_buf: Mutex::new(None) };
        o.check()?;
        Ok(o)
    }

    /// Calls the method `name` (`signature`) with the arguments `args`
    /// makes, inside a local frame; `f` reads the result.
    fn call<R>(&self, name: &str, signature: &str, ret: Ret, args: impl FnOnce(&Env) -> Vec<Value>, f: impl FnOnce(&Env, Value) -> R) -> Result<R, Failure> {
        let env = env()?;
        let mut out = None;
        env.frame(|env| {
            let a = args(env);
            // SAFETY: our live object; the signature is of Net.java.
            unsafe {
                let method = env.method(env.object_class(self.obj.get()), name, signature)?;
                let v = env.call_method(self.obj.get(), method, ret, &a)?;
                out = Some(f(env, v));
            }
            Ok(())
        })?;
        out.ok_or_else(|| Failure::io("the Java call returned nothing"))
    }

    fn text(&self, name: &str) -> String {
        // SAFETY: the method returns a String.
        self.call(name, "()Ljava/lang/String;", Ret::Object, |_| Vec::new(), |env, v| match v {
            Value::Object(s) => unsafe { env.text(s) },
            _ => String::new(),
        })
        .unwrap_or_default()
    }

    /// The failure the object kept, if any.
    fn check(&self) -> Result<(), Failure> {
        let e = self.text("error");
        if e.is_empty() { Ok(()) } else { Err(Failure::parse(&e)) }
    }

    fn void(&self, name: &str) {
        let _ = self.call(name, "()V", Ret::Void, |_| Vec::new(), |_, _| ());
    }

    /// `boolean write(byte[] data, int n)`, in chunks.
    fn write(&self, data: &[u8]) -> Result<(), Failure> {
        let mut slot = self.write_buf.lock().unwrap_or_else(|e| e.into_inner());
        for piece in data.chunks(CHUNK) {
            let env = env()?;
            let buf = buffer(&env, &mut slot)?;
            // SAFETY: the buffer holds CHUNK bytes.
            unsafe { env.set_bytes(buf, piece) };
            let ok = self.call("write", "([BI)Z", Ret::Bool, |_| vec![Value::Object(buf), Value::Int(piece.len() as i32)], |_, v| matches!(v, Value::Bool(true)))?;
            if !ok {
                return Err(self.check().err().unwrap_or_else(|| Failure::io("the write failed")));
            }
        }
        Ok(())
    }

    /// `int read(byte[] buf, int n)`: bytes into `out`, 0 at the end.
    fn read(&self, out: &mut [u8]) -> Result<usize, Failure> {
        let mut slot = self.read_buf.lock().unwrap_or_else(|e| e.into_inner());
        let env = env()?;
        let buf = buffer(&env, &mut slot)?;
        let want = out.len().min(CHUNK);
        let n = self.call("read", "([BI)I", Ret::Int, |_| vec![Value::Object(buf), Value::Int(want as i32)], |_, v| if let Value::Int(n) = v { n } else { -2 })?;
        match n {
            -1 => Ok(0),
            n if n >= 0 => {
                let n = (n as usize).min(want);
                // SAFETY: the buffer holds CHUNK bytes, `n` of them new.
                unsafe { env.get_bytes(buf, &mut out[..n]) };
                Ok(n)
            }
            _ => Err(self.check().err().unwrap_or_else(|| Failure::io("the read failed"))),
        }
    }
}

/// The `byte[CHUNK]` kept in `slot`, made at the first use.
fn buffer(env: &Env, slot: &mut Option<Global>) -> Result<JObject, Failure> {
    if slot.is_none() {
        // SAFETY: a live local reference of this frame.
        *slot = env.frame(|env| env.byte_array(CHUNK).map(|a| unsafe { Global::new(env, a) }))?;
    }
    slot.as_ref().map(Global::get).ok_or_else(|| Failure::io("no Java array"))
}

/// Calls the static factory `name` of `Net` and wraps what it returns.
fn factory(name: &str, signature: &str, args: impl FnOnce(&Env) -> Vec<Value>) -> Result<Obj, Failure> {
    let env = env()?;
    let class = net_class(&env)?;
    let mut made: Option<Result<Obj, Failure>> = None;
    env.frame(|env| {
        let a = args(env);
        // SAFETY: the class's static method with this signature.
        unsafe {
            let m = env.static_method(class, name, signature)?;
            if let Value::Object(o) = env.call_static(class, m, Ret::Object, &a)? {
                made = Some(Obj::from_factory(env, o));
            }
        }
        Ok(())
    })?;
    made.unwrap_or_else(|| Err(Failure::io("the Java call made no object")))
}

/// The body of an [`Http`] exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyLen {
    None,
    /// This many bytes.
    Fixed(u64),
    /// A length that is not known: sent chunked.
    Unknown,
}

/// One HTTP exchange with Java's `HttpURLConnection`. Methods may be called
/// from any thread; [`Http::cancel`] stops a call that blocks on another.
pub struct Http(Obj);

impl Http {
    /// Opens an exchange; nothing is sent yet. `read`: the limit of each
    /// read (`None`: none). `follow`: Java follows redirects (else they
    /// come back as they are). Android adds `Accept-Encoding: gzip` and
    /// decodes the body when `headers` has no `Accept-Encoding`.
    #[allow(clippy::too_many_arguments)]
    pub fn open(url: &str, method: &str, headers: &[(&str, &str)], connect: Duration, read: Option<Duration>, insecure: bool, follow: bool, body: BodyLen) -> Result<Http, Failure> {
        let length = match body {
            BodyLen::None => -1,
            BodyLen::Fixed(n) => n.min(i64::MAX as u64) as i64,
            BodyLen::Unknown => -2,
        };
        let flat: Vec<&str> = headers.iter().flat_map(|(n, v)| [*n, *v]).collect();
        let obj = factory("http", "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;IIZZJ)Lcom/renderfi/Net$Http;", |env| {
            vec![
                Value::Object(env.string(url)),
                Value::Object(env.string(method)),
                Value::Object(env.strings(&flat)),
                Value::Int(ms(Some(connect))),
                Value::Int(ms(read)),
                Value::Bool(insecure),
                Value::Bool(follow),
                Value::Long(length),
            ]
        })?;
        Ok(Http(obj))
    }

    /// Sends body bytes (the first call connects).
    pub fn write(&self, data: &[u8]) -> Result<(), Failure> {
        self.0.write(data)
    }

    /// Ends the request and waits for the status.
    pub fn finish(&self) -> Result<u16, Failure> {
        let status = self.0.call("finish", "()I", Ret::Int, |_| Vec::new(), |_, v| if let Value::Int(n) = v { n } else { -1 })?;
        match u16::try_from(status) {
            Ok(s) if (100..1000).contains(&s) => Ok(s),
            _ => Err(self.0.check().err().unwrap_or_else(|| Failure::io("the server sent no valid HTTP response"))),
        }
    }

    /// The reason phrase, or empty.
    pub fn status_text(&self) -> String {
        self.0.text("message")
    }

    /// The URL of the response (after redirects when Java followed them).
    pub fn url(&self) -> String {
        self.0.text("url")
    }

    /// The response headers in their order (each `Set-Cookie` on its own).
    pub fn headers(&self) -> Vec<(String, String)> {
        // SAFETY: the method returns a String[].
        let flat = self.0.call("headers", "()[Ljava/lang/String;", Ret::Object, |_| Vec::new(), |env, v| match v {
            Value::Object(a) => unsafe { env.texts(a) },
            _ => Vec::new(),
        });
        flat.unwrap_or_default().as_chunks::<2>().0.iter().map(|[n, v]| (n.clone(), v.clone())).collect()
    }

    /// Body bytes into `out`; 0 at the end.
    pub fn read(&self, out: &mut [u8]) -> Result<usize, Failure> {
        self.0.read(out)
    }

    /// Stops the exchange (from any thread): a blocked call fails.
    pub fn cancel(&self) {
        self.0.void("cancel");
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        // a body read to its end leaves the connection for the next request
        self.0.void("close");
    }
}

/// A TCP connection through Java, made TLS on request. One thread may read
/// while another writes; [`Socket::close`] works from any thread.
pub struct Socket(Obj);

impl Socket {
    /// Connects to `host` (a name or an address, without brackets) within
    /// `timeout`.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Socket, Failure> {
        let obj = factory("connect", "(Ljava/lang/String;II)Lcom/renderfi/Net$Conn;", |env| vec![Value::Object(env.string(host)), Value::Int(port as i32), Value::Int(ms(Some(timeout)))])?;
        Ok(Socket(obj))
    }

    /// The address it connected to.
    pub fn address(&self) -> Option<IpAddr> {
        self.0.text("address").split('%').next().and_then(|a| a.parse().ok())
    }

    /// The TLS handshake; the certificate and its host name are checked
    /// unless `insecure`.
    pub fn secure(&self, host: &str, insecure: bool) -> Result<(), Failure> {
        let ok = self.0.call("secure", "(Ljava/lang/String;Z)Z", Ret::Bool, |env| vec![Value::Object(env.string(host)), Value::Bool(insecure)], |_, v| matches!(v, Value::Bool(true)))?;
        if ok { Ok(()) } else { Err(self.0.check().err().unwrap_or_else(|| Failure { kind: Kind::Tls, text: "the TLS handshake failed".into() })) }
    }

    /// The limit of each read; `None`: none.
    pub fn set_timeout(&self, limit: Option<Duration>) {
        let _ = self.0.call("timeout", "(I)V", Ret::Void, |_| vec![Value::Int(ms(limit))], |_, _| ());
    }

    /// Bytes into `out`; 0 when the peer closed.
    pub fn read(&self, out: &mut [u8]) -> Result<usize, Failure> {
        self.0.read(out)
    }

    pub fn write(&self, data: &[u8]) -> Result<(), Failure> {
        self.0.write(data)
    }

    /// Closes the connection: a blocked read returns.
    pub fn close(&self) {
        self.0.void("close");
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.close();
    }
}

