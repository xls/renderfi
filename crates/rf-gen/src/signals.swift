// ---- signals: a property wrapper and a model class (written by hand, on rfWriteSignals, rfGetSignal and rfCreateWatch) ----

/// A type that a signal can hold: Bool, Int, Double, String.
public protocol SignalValue {
    /// The C value. `keep` holds the bytes of a string while the value is used.
    func signalValue(_ keep: inout [UnsafeMutablePointer<CChar>]) -> RfValue
    /// The Swift value of a C value; nil for a value of another kind.
    static func fromSignal(_ v: RfValue) -> Self?
}

private func signalNumber(_ v: RfValue) -> Double? {
    if v.type == RF_VALUE_TYPE_FLOAT { return v.number.0 }
    if v.type == RF_VALUE_TYPE_INT || v.type == RF_VALUE_TYPE_BOOL { return Double(v.integer) }
    return nil
}

extension Bool: SignalValue {
    public func signalValue(_ keep: inout [UnsafeMutablePointer<CChar>]) -> RfValue {
        var v = RfValue()
        v.type = RF_VALUE_TYPE_BOOL
        v.integer = self ? 1 : 0
        return v
    }
    public static func fromSignal(_ v: RfValue) -> Bool? { signalNumber(v).map { $0 != 0 } }
}

extension Int: SignalValue {
    public func signalValue(_ keep: inout [UnsafeMutablePointer<CChar>]) -> RfValue {
        var v = RfValue()
        v.type = RF_VALUE_TYPE_INT
        v.integer = Int64(self)
        return v
    }
    public static func fromSignal(_ v: RfValue) -> Int? { signalNumber(v).map { Int($0) } }
}

extension Double: SignalValue {
    public func signalValue(_ keep: inout [UnsafeMutablePointer<CChar>]) -> RfValue {
        var v = RfValue()
        v.type = RF_VALUE_TYPE_FLOAT
        v.number.0 = self
        return v
    }
    public static func fromSignal(_ v: RfValue) -> Double? { signalNumber(v) }
}

extension String: SignalValue {
    public func signalValue(_ keep: inout [UnsafeMutablePointer<CChar>]) -> RfValue {
        let (p, n) = copyString(self)
        keep.append(p)
        var v = RfValue()
        v.type = RF_VALUE_TYPE_STRING
        v.string = UnsafePointer(p)
        v.stringLength = n
        return v
    }
    public static func fromSignal(_ v: RfValue) -> String? {
        guard v.type == RF_VALUE_TYPE_STRING else { return nil }
        return String(decoding: UnsafeRawBufferPointer(start: v.string, count: v.stringLength), as: UTF8.self)
    }
}

extension Context {
    /// Write one signal by its path: `try ui.setSignal("user.name", "Ada")`.
    /// Its readers follow at the next update.
    public func setSignal<T: SignalValue>(_ path: String, _ value: T) throws {
        try writeSignal(path, RF_SIGNAL_OP_SET, value)
    }

    /// The value of a signal, also of a computed one. nil: no value, or a value of another kind.
    public func signal<T: SignalValue>(_ path: String, as type: T.Type = T.self) -> T? {
        guard let v = try? getSignal(path) else { return nil }
        return T.fromSignal(v)
    }

    /// Make `path` a computed signal of an expression ("cart.price * cart.qty").
    /// It finds what it reads by itself, and it is computed only when it is read and stale.
    public func setComputed(_ path: String, _ expression: String) throws {
        try writeSignal(path, RF_SIGNAL_OP_DEFINE_COMPUTED, expression)
    }

    private func writeSignal<T: SignalValue>(_ path: String, _ op: RfSignalOp, _ value: T) throws {
        var keep: [UnsafeMutablePointer<CChar>] = []
        defer { keep.forEach { $0.deallocate() } }
        let (p, n) = copyString(path)
        keep.append(p)
        var w = RfSignalWrite()
        w.sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE
        w.op = op
        w.path = UnsafePointer(p)
        w.pathLength = n
        w.value = value.signalValue(&keep)
        _ = try check(rfWriteSignals(handle, &w, 1), "rfWriteSignals")
    }

    /// Run a closure when a signal changed: in the update, once per frame at
    /// most for one signal, after the UI followed the change. The watch ends
    /// when the object that comes back goes. Use it for work outside the UI
    /// (save a file, send a request); state that follows from other state is
    /// a computed signal (setComputed).
    public func watch<T: SignalValue>(_ path: String, _ change: @escaping (T) -> Void) throws -> SignalWatch {
        try SignalWatch(self, path) { v in
            if let value = T.fromSignal(v) { change(value) }
        }
    }
}

/// A watch on one signal with a Swift closure. It ends in deinit.
public final class SignalWatch {
    let context: Context
    var handle: RfWatch = 0
    let call: (RfValue) -> Void

    init(_ context: Context, _ path: String, _ call: @escaping (RfValue) -> Void) throws {
        self.context = context
        self.call = call
        let (p, n) = copyString(path)
        defer { p.deallocate() }
        var info = RfWatchInfo()
        info.sType = RF_STRUCTURE_TYPE_WATCH_INFO
        info.kind = RF_WATCH_KIND_PATH
        info.text = UnsafePointer(p)
        info.textLength = n
        let fn: RfWatchFn = { user, change in
            guard let user = user, let change = change else { return }
            Unmanaged<SignalWatch>.fromOpaque(user).takeUnretainedValue().call(change.pointee.value)
        }
        _ = try context.check(rfCreateWatch(context.handle, &info, fn, Unmanaged.passUnretained(self).toOpaque(), &handle), "rfCreateWatch")
    }

    deinit {
        if handle != 0 { rfDestroyWatch(context.handle, handle) }
    }
}

/// The base of a class whose properties are signals:
///
///     final class SignUp: SignalModel {
///         @Signal("form.name") var name = ""
///         @Signal("form.agree") var agree = false
///     }
///     let model = SignUp(ui)
///     model.name = "Ada"                                   // one write
///     model.onChange("form.name") { (name: String) in draft.save(name) }
///
/// A signal that has a value keeps it; one with no value gets the value the
/// property starts with.
open class SignalModel {
    public let context: Context
    var watches: [SignalWatch] = []

    public init(_ context: Context) {
        self.context = context
        // the properties that start with a value write it, when the signal has none
        for child in Mirror(reflecting: self).children {
            (child.value as? SignalStart)?.start(context)
        }
    }

    /// Run a closure when the signal `path` changed (see Context.watch). The
    /// watch lives as long as the model.
    public func onChange<T: SignalValue>(_ path: String, _ change: @escaping (T) -> Void) {
        if let w = try? context.watch(path, change) { watches.append(w) }
    }
}

protocol SignalStart {
    func start(_ context: Context)
}

/// A property of a SignalModel that is a signal: reading it reads the
/// signal, setting it writes the signal.
@propertyWrapper
public struct Signal<Value: SignalValue>: SignalStart {
    public let path: String
    let initial: Value

    public init(wrappedValue: Value, _ path: String) {
        self.path = path
        self.initial = wrappedValue
    }

    @available(*, unavailable, message: "@Signal works on the properties of a SignalModel class")
    public var wrappedValue: Value {
        get { fatalError() }
        set { fatalError() }
    }

    public static subscript<Model: SignalModel>(_enclosingInstance model: Model, wrapped wrappedKeyPath: ReferenceWritableKeyPath<Model, Value>, storage storageKeyPath: ReferenceWritableKeyPath<Model, Signal<Value>>) -> Value {
        get {
            let s = model[keyPath: storageKeyPath]
            return model.context.signal(s.path) ?? s.initial
        }
        set {
            try? model.context.setSignal(model[keyPath: storageKeyPath].path, newValue)
        }
    }

    func start(_ context: Context) {
        if (try? context.getSignal(path)) == nil { try? context.setSignal(path, initial) }
    }
}

