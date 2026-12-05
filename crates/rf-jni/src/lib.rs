//! rf-jni: the Java VM of an Android app, by hand, with no crates.
//!
//! Shared by everything in renderfi that needs Java on Android: the
//! platform layer (`rf-platform`: the keyboard, insets, haptics, the
//! clipboard) and the desktop services (`rf-services`: files, links,
//! share). It is the only JNI helper in the repository: add what is
//! missing here, do not start a second one. On other targets this crate is
//! empty.
//!
//! # The activity
//!
//! renderfi's Android apps run in `com.renderfi.RenderfiActivity`, a
//! small `NativeActivity` subclass that `scripts/build_android.sh` compiles
//! into the APK (`crates/rf-platform/android/`). What native code cannot do
//! (show the keyboard, pick a file, share) are methods of that class:
//! [`call`] calls one on the live activity. Its answers come back through
//! native methods that rf-platform registers ([`Env::register_natives`]).
//!
//! # Calls
//!
//! JNI has no C signatures: each function is a slot of a table, called
//! with the exact types of its arguments. The slots used here are listed
//! with their numbers from `jni.h` (see [`Env::func`]). Method calls use
//! the `...A` variants, which take the arguments as an array of
//! [`Value`]s, so no call is variadic.
//!
//! Each [`call`] runs inside a local frame (`PushLocalFrame`), so the
//! local references it makes are freed when it returns: a native thread
//! that calls into Java often would otherwise keep them all.
//!
//! # Worker threads
//!
//! The network (rf-http, rf-net) calls Java's HTTP and TLS on threads that
//! end. [`thread_env`] attaches such a thread and detaches it when it ends;
//! [`app_class`] finds a class of the app (`FindClass` on a native thread
//! does not see them); [`Global`] keeps a Java object for any thread.

// the items the docs above link to exist only on Android
#![cfg_attr(not(target_os = "android"), allow(rustdoc::broken_intra_doc_links))]
#![cfg(target_os = "android")]

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// A Java object reference (`jobject`).
pub type JObject = *mut c_void;
/// A method id (`jmethodID`).
pub type JMethod = *mut c_void;

/// The VM (`JavaVM*`), set once by rf-platform.
static VM: AtomicUsize = AtomicUsize::new(0);
/// The live activity (a global reference), set by rf-platform at each
/// `onCreate`.
static ACTIVITY: AtomicUsize = AtomicUsize::new(0);

/// A JNI failure: the text of the Java exception, or what was missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An argument of a Java method call (a `jvalue`).
#[derive(Clone, Copy, Debug)]
pub enum Value {
    Bool(bool),
    Int(i32),
    Long(i64),
    Float(f32),
    Object(JObject),
}

/// `jvalue`: 8 bytes; the value in its first bytes (little-endian).
#[repr(C)]
#[derive(Clone, Copy)]
union JValue {
    z: u8,
    i: i32,
    j: i64,
    f: f32,
    l: JObject,
}

impl From<Value> for JValue {
    fn from(v: Value) -> JValue {
        match v {
            Value::Bool(b) => JValue { j: b as i64 },
            Value::Int(i) => JValue { j: i as i64 },
            Value::Long(j) => JValue { j },
            Value::Float(f) => {
                let mut v = JValue { j: 0 };
                v.f = f;
                v
            }
            Value::Object(l) => JValue { l },
        }
    }
}

/// A native method for [`Env::register_natives`]: its name, its JNI
/// signature and the function (`extern "C" fn(env, this, args...)`).
pub struct Native {
    pub name: &'static CStr,
    pub signature: &'static CStr,
    pub function: *mut c_void,
}

#[repr(C)]
struct JNINativeMethod {
    name: *const c_char,
    signature: *const c_char,
    function: *mut c_void,
}

/// Rf-platform calls this in `ANativeActivity_onCreate` (on Android's
/// main thread) with the activity's VM and its object. A new activity (a
/// relaunch) replaces the old one.
///
/// # Safety
/// `vm` is the app's `JavaVM*`; `env` is the `JNIEnv*` of this thread;
/// `activity` is the live activity object.
pub unsafe fn set_activity(vm: *mut c_void, env: *mut c_void, activity: JObject) {
    VM.store(vm as usize, Ordering::SeqCst);
    let e = Env(env);
    // SAFETY: a live env and object of this thread.
    let global = unsafe { e.new_global_ref(activity) };
    let old = ACTIVITY.swap(global as usize, Ordering::SeqCst);
    if old != 0 {
        // SAFETY: the global reference made for the old activity.
        unsafe { e.delete_global_ref(old as JObject) };
    }
    // the answers of requests (`request`) come back through `nativeResult`
    let natives = [Native { name: c"nativeResult", signature: c"(JZ[Ljava/lang/String;)V", function: native_result as *mut c_void }];
    // SAFETY: the activity's class has this static native method; the
    // function has its C signature.
    unsafe {
        let class = e.object_class(activity);
        let _ = e.register_natives(class, &natives);
    }
}

/// What a request is answered with: the values (paths), or the failure.
pub type Answer = Result<Vec<String>, String>;
type Waiting = Box<dyn FnOnce(Answer) + Send>;

static WAITING: Mutex<Vec<(i64, Waiting)>> = Mutex::new(Vec::new());
static NEXT_REQUEST: AtomicI64 = AtomicI64::new(1);

/// A request that Java answers later (a picked file): `f` gets the answer,
/// on the thread that Java answers from. Give the returned number to the
/// Java method; it passes it to `nativeResult`.
pub fn request(f: impl FnOnce(Answer) + Send + 'static) -> i64 {
    let id = NEXT_REQUEST.fetch_add(1, Ordering::SeqCst);
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).push((id, Box::new(f)));
    id
}

/// Ends a request without Java (the call could not be made).
pub fn answer(request: i64, answer: Answer) {
    let f = {
        let mut w = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        w.iter().position(|(id, _)| *id == request).map(|i| w.remove(i).1)
    };
    if let Some(f) = f {
        f(answer);
    }
}

/// `RenderfiActivity.nativeResult(long request, boolean ok, String[] values)`.
unsafe extern "C" fn native_result(env: *mut c_void, _class: JObject, request: i64, ok: u8, values: JObject) {
    let env = Env(env);
    // SAFETY: Java gives a live env and a String[] (or null).
    let values = unsafe { env.texts(values) };
    answer(request, if ok != 0 { Ok(values) } else { Err(values.join(" ")) });
}

/// The env of this thread, attached to the VM when it is not yet (a
/// thread stays attached: renderfi's app thread lives as long as the app).
/// `None` before rf-platform started (not an Android app).
pub fn env() -> Option<Env> {
    let vm = VM.load(Ordering::SeqCst) as *mut *const *const c_void;
    if vm.is_null() {
        return None;
    }
    // JNIInvokeInterface: 4 AttachCurrentThread, 6 GetEnv
    type GetEnv = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, i32) -> i32;
    type Attach = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void) -> i32;
    let mut env: *mut c_void = std::ptr::null_mut();
    // SAFETY: the VM's function table, slots of jni.h.
    unsafe {
        let table = *vm;
        let get_env: GetEnv = std::mem::transmute(*table.add(6));
        const JNI_VERSION_1_6: i32 = 0x0001_0006;
        if get_env(vm as *mut c_void, &mut env, JNI_VERSION_1_6) != 0 {
            let attach: Attach = std::mem::transmute(*table.add(4));
            if attach(vm as *mut c_void, &mut env, std::ptr::null_mut()) != 0 {
                return None;
            }
        }
    }
    (!env.is_null()).then_some(Env(env))
}

/// The live activity (a global reference), null before rf-platform started.
pub fn activity() -> JObject {
    ACTIVITY.load(Ordering::SeqCst) as JObject
}

/// What a Java method returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ret {
    Void,
    Bool,
    Int,
    Object,
}

/// Calls the method `name` (JNI `signature`) of the activity with `args`,
/// inside a local frame. `f` gets the result while the frame lives (read
/// a returned object there). A Java exception becomes an [`Error`].
pub fn call<R>(name: &str, signature: &str, ret: Ret, args: &[Value], f: impl FnOnce(&Env, Value) -> R) -> Result<R, Error> {
    let env = env().ok_or_else(|| Error("no Java VM (not an Android app?)".into()))?;
    let activity = activity();
    if activity.is_null() {
        return Err(Error("no activity".into()));
    }
    env.frame(|env| {
        // SAFETY: a live env of this thread and the live activity.
        unsafe {
            let class = env.object_class(activity);
            let method = env.method(class, name, signature)?;
            let result = env.call_method(activity, method, ret, args)?;
            Ok(f(env, result))
        }
    })
}

/// The env of one thread (`JNIEnv*`). Only used on the thread it is of.
pub struct Env(*mut c_void);

impl Env {
    /// The function in slot `index` of the env's table (numbers from
    /// `jni.h`, `struct JNINativeInterface`).
    unsafe fn func<T: Copy>(&self, index: usize) -> T {
        // SAFETY: a live env; the caller names a slot of jni.h with its type.
        unsafe {
            let table = *(self.0 as *const *const *const c_void);
            std::mem::transmute_copy::<*const c_void, T>(&*table.add(index))
        }
    }

    /// The raw `JNIEnv*`.
    pub fn raw(&self) -> *mut c_void {
        self.0
    }

    /// Runs `f` inside a local frame: the local references it makes are
    /// freed after.
    pub fn frame<R>(&self, f: impl FnOnce(&Env) -> Result<R, Error>) -> Result<R, Error> {
        // 19 PushLocalFrame, 20 PopLocalFrame
        // SAFETY: slots of jni.h with their C types.
        unsafe {
            let push: unsafe extern "C" fn(*mut c_void, i32) -> i32 = self.func(19);
            let pop: unsafe extern "C" fn(*mut c_void, JObject) -> JObject = self.func(20);
            if push(self.0, 32) != 0 {
                self.take_exception();
                return Err(Error("PushLocalFrame failed".into()));
            }
            let r = f(self);
            pop(self.0, std::ptr::null_mut());
            r
        }
    }

    /// The Java exception that is pending (described and cleared), as an
    /// error; `None` when there is none.
    pub fn take_exception(&self) -> Option<Error> {
        // 228 ExceptionCheck, 16 ExceptionDescribe, 17 ExceptionClear
        // SAFETY: slots of jni.h with their C types.
        unsafe {
            let check: unsafe extern "C" fn(*mut c_void) -> u8 = self.func(228);
            if check(self.0) == 0 {
                return None;
            }
            let describe: unsafe extern "C" fn(*mut c_void) = self.func(16);
            let clear: unsafe extern "C" fn(*mut c_void) = self.func(17);
            // (the description goes to the system log)
            describe(self.0);
            clear(self.0);
        }
        Some(Error("a Java exception (see logcat)".into()))
    }

    /// The class of `obj` (a local reference).
    ///
    /// # Safety
    /// `obj` is a live reference.
    pub unsafe fn object_class(&self, obj: JObject) -> JObject {
        // 31 GetObjectClass
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject) -> JObject>(31)(self.0, obj) }
    }

    /// The id of the method `name` with `signature` of `class`.
    ///
    /// # Safety
    /// `class` is a live class reference.
    pub unsafe fn method(&self, class: JObject, name: &str, signature: &str) -> Result<JMethod, Error> {
        let (n, s) = (CString::new(name).unwrap_or_default(), CString::new(signature).unwrap_or_default());
        // 33 GetMethodID
        let id = unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject, *const c_char, *const c_char) -> JMethod>(33)(self.0, class, n.as_ptr(), s.as_ptr()) };
        if id.is_null() {
            self.take_exception();
            return Err(Error(format!("no method {name}{signature}")));
        }
        Ok(id)
    }

    /// Calls `method` of `obj` with `args`; the result as a [`Value`]
    /// (`Int(0)` for a void method).
    ///
    /// # Safety
    /// `obj` is live and `method` is its method, with `ret` and `args`
    /// matching the signature.
    pub unsafe fn call_method(&self, obj: JObject, method: JMethod, ret: Ret, args: &[Value]) -> Result<Value, Error> {
        let a: Vec<JValue> = args.iter().map(|&v| v.into()).collect();
        // 36 CallObjectMethodA, 39 CallBooleanMethodA, 51 CallIntMethodA, 63 CallVoidMethodA
        // SAFETY: slots of jni.h with their C types.
        let v = unsafe {
            match ret {
                Ret::Object => Value::Object(self.func::<unsafe extern "C" fn(*mut c_void, JObject, JMethod, *const JValue) -> JObject>(36)(self.0, obj, method, a.as_ptr())),
                Ret::Bool => Value::Bool(self.func::<unsafe extern "C" fn(*mut c_void, JObject, JMethod, *const JValue) -> u8>(39)(self.0, obj, method, a.as_ptr()) != 0),
                Ret::Int => Value::Int(self.func::<unsafe extern "C" fn(*mut c_void, JObject, JMethod, *const JValue) -> i32>(51)(self.0, obj, method, a.as_ptr())),
                Ret::Void => {
                    self.func::<unsafe extern "C" fn(*mut c_void, JObject, JMethod, *const JValue)>(63)(self.0, obj, method, a.as_ptr());
                    Value::Int(0)
                }
            }
        };
        match self.take_exception() {
            Some(e) => Err(e),
            None => Ok(v),
        }
    }

    /// A Java string of `s` (a local reference).
    pub fn string(&self, s: &str) -> JObject {
        // Java's "modified UTF-8": a NUL inside becomes the end
        let c = CString::new(s.replace('\0', "")).unwrap_or_default();
        // 167 NewStringUTF
        // SAFETY: a slot of jni.h with its C type; a NUL-terminated string.
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, *const c_char) -> JObject>(167)(self.0, c.as_ptr()) }
    }

    /// The text of a Java string ("" for null).
    ///
    /// # Safety
    /// `s` is null or a live `java.lang.String`.
    pub unsafe fn text(&self, s: JObject) -> String {
        if s.is_null() {
            return String::new();
        }
        // 169 GetStringUTFChars, 170 ReleaseStringUTFChars
        // SAFETY: slots of jni.h with their C types; the chars are released.
        unsafe {
            let get: unsafe extern "C" fn(*mut c_void, JObject, *mut u8) -> *const c_char = self.func(169);
            let release: unsafe extern "C" fn(*mut c_void, JObject, *const c_char) = self.func(170);
            let chars = get(self.0, s, std::ptr::null_mut());
            if chars.is_null() {
                return String::new();
            }
            let text = CStr::from_ptr(chars).to_string_lossy().into_owned();
            release(self.0, s, chars);
            text
        }
    }

    /// The texts of a Java `String[]` (empty for null).
    ///
    /// # Safety
    /// `array` is null or a live `String[]`.
    pub unsafe fn texts(&self, array: JObject) -> Vec<String> {
        if array.is_null() {
            return Vec::new();
        }
        // 171 GetArrayLength, 173 GetObjectArrayElement, 23 DeleteLocalRef
        // SAFETY: slots of jni.h with their C types.
        unsafe {
            let len: unsafe extern "C" fn(*mut c_void, JObject) -> i32 = self.func(171);
            let get: unsafe extern "C" fn(*mut c_void, JObject, i32) -> JObject = self.func(173);
            let delete: unsafe extern "C" fn(*mut c_void, JObject) = self.func(23);
            (0..len(self.0, array).max(0))
                .map(|i| {
                    let s = get(self.0, array, i);
                    let t = self.text(s);
                    delete(self.0, s);
                    t
                })
                .collect()
        }
    }

    /// The values of a Java `int[]` (empty for null).
    ///
    /// # Safety
    /// `array` is null or a live `int[]`.
    pub unsafe fn ints(&self, array: JObject) -> Vec<i32> {
        if array.is_null() {
            return Vec::new();
        }
        // 171 GetArrayLength, 203 GetIntArrayRegion
        // SAFETY: slots of jni.h with their C types; the buffer holds `len` ints.
        unsafe {
            let len: unsafe extern "C" fn(*mut c_void, JObject) -> i32 = self.func(171);
            let region: unsafe extern "C" fn(*mut c_void, JObject, i32, i32, *mut i32) = self.func(203);
            let n = len(self.0, array).max(0);
            let mut out = vec![0; n as usize];
            region(self.0, array, 0, n, out.as_mut_ptr());
            out
        }
    }

    /// A new Java `int[]` with a copy of `items` (a local reference).
    pub fn int_array(&self, items: &[i32]) -> Result<JObject, Error> {
        // 179 NewIntArray, 211 SetIntArrayRegion
        // SAFETY: slots of jni.h with their C types; the new array holds
        // `items.len()` ints.
        unsafe {
            let new: unsafe extern "C" fn(*mut c_void, i32) -> JObject = self.func(179);
            let set: unsafe extern "C" fn(*mut c_void, JObject, i32, i32, *const i32) = self.func(211);
            let a = new(self.0, items.len().min(i32::MAX as usize) as i32);
            if a.is_null() {
                return Err(self.take_exception().unwrap_or_else(|| Error("NewIntArray failed".into())));
            }
            set(self.0, a, 0, items.len() as i32, items.as_ptr());
            Ok(a)
        }
    }

    /// A Java `String[]` of `items` (a local reference).
    pub fn strings(&self, items: &[&str]) -> JObject {
        // 6 FindClass, 172 NewObjectArray, 174 SetObjectArrayElement, 23 DeleteLocalRef
        // SAFETY: slots of jni.h with their C types.
        unsafe {
            let find: unsafe extern "C" fn(*mut c_void, *const c_char) -> JObject = self.func(6);
            let new: unsafe extern "C" fn(*mut c_void, i32, JObject, JObject) -> JObject = self.func(172);
            let set: unsafe extern "C" fn(*mut c_void, JObject, i32, JObject) = self.func(174);
            let delete: unsafe extern "C" fn(*mut c_void, JObject) = self.func(23);
            let class = find(self.0, c"java/lang/String".as_ptr());
            let array = new(self.0, items.len() as i32, class, std::ptr::null_mut());
            for (i, item) in items.iter().enumerate() {
                let s = self.string(item);
                set(self.0, array, i as i32, s);
                delete(self.0, s);
            }
            delete(self.0, class);
            array
        }
    }

    /// Makes the native methods of `class` our functions.
    ///
    /// # Safety
    /// `class` is a live class with these native methods; each function
    /// has the C signature of its JNI signature.
    pub unsafe fn register_natives(&self, class: JObject, natives: &[Native]) -> Result<(), Error> {
        let methods: Vec<JNINativeMethod> = natives.iter().map(|n| JNINativeMethod { name: n.name.as_ptr(), signature: n.signature.as_ptr(), function: n.function }).collect();
        // 215 RegisterNatives
        let r = unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject, *const JNINativeMethod, i32) -> i32>(215)(self.0, class, methods.as_ptr(), methods.len() as i32) };
        if r != 0 {
            self.take_exception();
            return Err(Error("RegisterNatives failed".into()));
        }
        Ok(())
    }

    unsafe fn new_global_ref(&self, obj: JObject) -> JObject {
        // 21 NewGlobalRef
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject) -> JObject>(21)(self.0, obj) }
    }

    unsafe fn delete_global_ref(&self, obj: JObject) {
        // 22 DeleteGlobalRef
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject)>(22)(self.0, obj) }
    }
}

/// A shorter form of [`call`] for a method that returns nothing.
pub fn call_void(name: &str, signature: &str, args: &[Value]) -> Result<(), Error> {
    call(name, signature, Ret::Void, args, |_, _| ())
}

/// Like [`call`], with the arguments made inside the call's frame by
/// `args` (Java strings and arrays are local references of that frame).
pub fn call_built<R>(name: &str, signature: &str, ret: Ret, args: impl FnOnce(&Env) -> Vec<Value>, f: impl FnOnce(&Env, Value) -> R) -> Result<R, Error> {
    let env = env().ok_or_else(|| Error("no Java VM (not an Android app?)".into()))?;
    let activity = activity();
    if activity.is_null() {
        return Err(Error("no activity".into()));
    }
    env.frame(|env| {
        let all = args(env);
        // SAFETY: a live env of this thread and the live activity.
        unsafe {
            let class = env.object_class(activity);
            let method = env.method(class, name, signature)?;
            let result = env.call_method(activity, method, ret, &all)?;
            Ok(f(env, result))
        }
    })
}

// --- Threads that end, classes of the app, byte arrays --------------------
//
// For rf-http and rf-net, which call Java (`com.renderfi.Net`) on their own
// worker threads. Kept apart from the activity calls above.

/// `GetEnv`, `AttachCurrentThread` and `DetachCurrentThread` of the VM's
/// table (`JNIInvokeInterface`).
type GetEnvFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, i32) -> i32;
type AttachFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void) -> i32;
type DetachFn = unsafe extern "C" fn(*mut c_void) -> i32;
const JNI_VERSION_1_6: i32 = 0x0001_0006;

/// The VM and the function in `slot` of its table (numbers from `jni.h`,
/// `struct JNIInvokeInterface`: 4 AttachCurrentThread, 5
/// DetachCurrentThread, 6 GetEnv). `None` before rf-platform started.
fn vm_func<T: Copy>(slot: usize) -> Option<(*mut c_void, T)> {
    let vm = VM.load(Ordering::SeqCst) as *mut *const *const c_void;
    if vm.is_null() {
        return None;
    }
    // SAFETY: the VM's function table; the caller names a slot with its type.
    unsafe {
        let table = *vm;
        Some((vm as *mut c_void, std::mem::transmute_copy::<*const c_void, T>(&*table.add(slot))))
    }
}

/// Detaches this thread from the VM when the thread ends, if
/// [`thread_env`] attached it.
struct DetachAtEnd(std::cell::Cell<bool>);

impl Drop for DetachAtEnd {
    fn drop(&mut self) {
        if self.0.get()
            && let Some((vm, detach)) = vm_func::<DetachFn>(5)
        {
            // SAFETY: this thread was attached by `thread_env` and runs no
            // more Java code (it is ending).
            unsafe { detach(vm) };
        }
    }
}

thread_local! {
    static DETACH: DetachAtEnd = const { DetachAtEnd(std::cell::Cell::new(false)) };
}

/// The env of this thread, like [`env`], but for threads that end: a thread
/// that this call attaches is detached again when it ends. (ART stops the
/// app when an attached native thread ends without detaching.) A thread
/// that was attached before stays as it is. `None` before rf-platform
/// started (not an Android app).
pub fn thread_env() -> Option<Env> {
    let (vm, get_env) = vm_func::<GetEnvFn>(6)?;
    let mut env: *mut c_void = std::ptr::null_mut();
    // SAFETY: GetEnv of the live VM.
    if unsafe { get_env(vm, &mut env, JNI_VERSION_1_6) } == 0 && !env.is_null() {
        return Some(Env(env));
    }
    let (vm, attach) = vm_func::<AttachFn>(4)?;
    // SAFETY: AttachCurrentThread of the live VM, no arguments.
    if unsafe { attach(vm, &mut env, std::ptr::null_mut()) } != 0 || env.is_null() {
        return None;
    }
    // (a thread that is ending has no thread-local storage left: then it
    // stays attached, as with `env`)
    let _ = DETACH.try_with(|d| d.0.set(true));
    Some(Env(env))
}

/// A global reference: valid on every thread, deleted on drop.
pub struct Global(JObject);

// SAFETY: a global reference may be used and deleted on any thread.
unsafe impl Send for Global {}
unsafe impl Sync for Global {}

impl Global {
    /// A global reference to `obj`; `None` for null.
    ///
    /// # Safety
    /// `obj` is null or a live reference of `env`'s thread.
    pub unsafe fn new(env: &Env, obj: JObject) -> Option<Global> {
        if obj.is_null() {
            return None;
        }
        // SAFETY: a live reference.
        let g = unsafe { env.new_global_ref(obj) };
        (!g.is_null()).then_some(Global(g))
    }

    /// The reference, for calls.
    pub fn get(&self) -> JObject {
        self.0
    }
}

impl Drop for Global {
    fn drop(&mut self) {
        if let Some(env) = thread_env() {
            // SAFETY: our global reference, deleted once.
            unsafe { env.delete_global_ref(self.0) };
        }
    }
}

/// A class of the app (a name like `"com.renderfi.Net"`), loaded through
/// the activity's class loader. `FindClass` on a native thread sees only
/// the system's classes, not the app's. Load it once and keep it.
pub fn app_class(env: &Env, name: &str) -> Result<Global, Error> {
    let activity = activity();
    if activity.is_null() {
        return Err(Error("no activity".into()));
    }
    env.frame(|env| {
        // SAFETY: a live env of this thread and the live activity; methods
        // of Context and ClassLoader with their signatures.
        unsafe {
            let get_loader = env.method(env.object_class(activity), "getClassLoader", "()Ljava/lang/ClassLoader;")?;
            let Value::Object(loader) = env.call_method(activity, get_loader, Ret::Object, &[])? else { unreachable!() };
            if loader.is_null() {
                return Err(Error("the activity has no class loader".into()));
            }
            let load = env.method(env.object_class(loader), "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;")?;
            let Value::Object(class) = env.call_method(loader, load, Ret::Object, &[Value::Object(env.string(name))])? else { unreachable!() };
            Global::new(env, class).ok_or_else(|| Error(format!("no class {name}")))
        }
    })
}

impl Env {
    /// The id of the static method `name` with `signature` of `class`.
    ///
    /// # Safety
    /// `class` is a live class reference.
    pub unsafe fn static_method(&self, class: JObject, name: &str, signature: &str) -> Result<JMethod, Error> {
        let (n, s) = (CString::new(name).unwrap_or_default(), CString::new(signature).unwrap_or_default());
        // 113 GetStaticMethodID
        let id = unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject, *const c_char, *const c_char) -> JMethod>(113)(self.0, class, n.as_ptr(), s.as_ptr()) };
        if id.is_null() {
            self.take_exception();
            return Err(Error(format!("no static method {name}{signature}")));
        }
        Ok(id)
    }

    /// Calls the static `method` of `class` with `args`, like
    /// [`Env::call_method`].
    ///
    /// # Safety
    /// `method` is a static method of `class`, with `ret` and `args`
    /// matching the signature.
    pub unsafe fn call_static(&self, class: JObject, method: JMethod, ret: Ret, args: &[Value]) -> Result<Value, Error> {
        let a: Vec<JValue> = args.iter().map(|&v| v.into()).collect();
        type F<R> = unsafe extern "C" fn(*mut c_void, JObject, JMethod, *const JValue) -> R;
        // 116 CallStaticObjectMethodA, 119 CallStaticBooleanMethodA,
        // 131 CallStaticIntMethodA, 143 CallStaticVoidMethodA
        // SAFETY: slots of jni.h with their C types.
        let v = unsafe {
            match ret {
                Ret::Object => Value::Object(self.func::<F<JObject>>(116)(self.0, class, method, a.as_ptr())),
                Ret::Bool => Value::Bool(self.func::<F<u8>>(119)(self.0, class, method, a.as_ptr()) != 0),
                Ret::Int => Value::Int(self.func::<F<i32>>(131)(self.0, class, method, a.as_ptr())),
                Ret::Void => {
                    self.func::<F<()>>(143)(self.0, class, method, a.as_ptr());
                    Value::Int(0)
                }
            }
        };
        match self.take_exception() {
            Some(e) => Err(e),
            None => Ok(v),
        }
    }

    /// A new Java `byte[]` of `len` bytes (a local reference).
    pub fn byte_array(&self, len: usize) -> Result<JObject, Error> {
        // 176 NewByteArray
        // SAFETY: a slot of jni.h with its C type.
        let a = unsafe { self.func::<unsafe extern "C" fn(*mut c_void, i32) -> JObject>(176)(self.0, len.min(i32::MAX as usize) as i32) };
        if a.is_null() {
            return Err(self.take_exception().unwrap_or_else(|| Error("NewByteArray failed".into())));
        }
        Ok(a)
    }

    /// Copies `data` into the start of the `byte[]` `array`.
    ///
    /// # Safety
    /// `array` is a live `byte[]` of at least `data.len()` bytes.
    pub unsafe fn set_bytes(&self, array: JObject, data: &[u8]) {
        // 208 SetByteArrayRegion
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject, i32, i32, *const u8)>(208)(self.0, array, 0, data.len() as i32, data.as_ptr()) }
    }

    /// A new Java `byte[]` with a copy of `data` (a local reference).
    pub fn bytes(&self, data: &[u8]) -> Result<JObject, Error> {
        let a = self.byte_array(data.len())?;
        // SAFETY: a new array of data.len() bytes.
        unsafe { self.set_bytes(a, data) };
        Ok(a)
    }

    /// All the bytes of the `byte[]` `array`; empty for null.
    ///
    /// # Safety
    /// `array` is null or a live `byte[]`.
    pub unsafe fn byte_vec(&self, array: JObject) -> Vec<u8> {
        if array.is_null() {
            return Vec::new();
        }
        // 171 GetArrayLength
        // SAFETY: a slot of jni.h with its C type, on a live array.
        let n = unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject) -> i32>(171)(self.0, array) }.max(0) as usize;
        let mut out = vec![0; n];
        // SAFETY: the array has n bytes.
        unsafe { self.get_bytes(array, &mut out) };
        out
    }

    /// Copies the start of the `byte[]` `array` into `out`.
    ///
    /// # Safety
    /// `array` is a live `byte[]` of at least `out.len()` bytes.
    pub unsafe fn get_bytes(&self, array: JObject, out: &mut [u8]) {
        // 200 GetByteArrayRegion
        unsafe { self.func::<unsafe extern "C" fn(*mut c_void, JObject, i32, i32, *mut u8)>(200)(self.0, array, 0, out.len() as i32, out.as_mut_ptr()) }
    }
}
