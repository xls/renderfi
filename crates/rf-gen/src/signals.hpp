// ---- signals: typed handles and watches (written by hand, on rfWriteSignals, rfGetSignal and rfCreateWatch) ----

namespace detail {
inline RfValue signal_value(bool v) { RfValue o{}; o.type = RF_VALUE_TYPE_BOOL; o.integer = v; return o; }
inline RfValue signal_value(double v) { RfValue o{}; o.type = RF_VALUE_TYPE_FLOAT; o.number[0] = v; return o; }
inline RfValue signal_value(float v) { return signal_value(static_cast<double>(v)); }
inline RfValue signal_value(std::string_view v) { RfValue o{}; o.type = RF_VALUE_TYPE_STRING; o.string = v.data(); o.stringLength = v.size(); return o; }
inline RfValue signal_value(const std::string& v) { return signal_value(std::string_view(v)); }
inline RfValue signal_value(const char* v) { return signal_value(std::string_view(v)); }
template <class T, std::enable_if_t<std::is_integral_v<T> && !std::is_same_v<T, bool>, int> = 0>
RfValue signal_value(T v) { RfValue o{}; o.type = RF_VALUE_TYPE_INT; o.integer = static_cast<int64_t>(v); return o; }

inline double signal_number(const RfValue& v) { return v.type == RF_VALUE_TYPE_FLOAT ? v.number[0] : static_cast<double>(v.integer); }
template <class T> T signal_as(const RfValue& v) {
    if constexpr (std::is_same_v<T, bool>) return signal_number(v) != 0;
    else if constexpr (std::is_arithmetic_v<T>) return static_cast<T>(signal_number(v));
    else return v.type == RF_VALUE_TYPE_STRING ? T(v.string, v.stringLength) : T();
}
} // namespace detail

/// Write one signal by its path: `rf::setSignal(ui, "user.name", "Ada")`.
/// The readers of the signal follow at the next update.
template <class T> void setSignal(Context& ui, std::string_view path, const T& value) {
    RfSignalWrite w = init<RfSignalWrite>();
    w.op = RF_SIGNAL_OP_SET;
    w.path = path.data();
    w.pathLength = path.size();
    w.value = detail::signal_value(value);
    ui.writeSignals(&w, 1);
}

/// Make `path` a computed signal of an expression: `rf::setComputed(ui,
/// "cart.total", "cart.price * cart.qty")`. It finds what it reads by
/// itself, and it is computed only when it is read and stale.
inline void setComputed(Context& ui, std::string_view path, std::string_view expression) {
    RfSignalWrite w = init<RfSignalWrite>();
    w.op = RF_SIGNAL_OP_DEFINE_COMPUTED;
    w.path = path.data();
    w.pathLength = path.size();
    w.value = detail::signal_value(expression);
    ui.writeSignals(&w, 1);
}

/// A typed signal: `rf::Signal<int64_t> count{ui, "count", 0}; count = 3;
/// count += 1; int64_t n = count;`. T is bool, an integer, a floating point
/// number or std::string. A signal that has a value keeps it; one with no
/// value gets `initial`. The context must outlive the signal.
template <class T> class Signal {
public:
    Signal(Context& ui, std::string path, const T& initial = T{}) : ui_(&ui), path_(std::move(path)) {
        if (!ui_->getSignal(path_)) set(initial);
    }
    /// The value now (the default of T for a signal with no value).
    T get() const {
        std::optional<RfValue> v = ui_->getSignal(path_);
        return v ? detail::signal_as<T>(*v) : T{};
    }
    /// Write a value. An equal value does nothing.
    void set(const T& value) { setSignal(*ui_, path_, value); }
    operator T() const { return get(); }
    Signal& operator=(const T& value) { set(value); return *this; }
    template <class U> Signal& operator+=(const U& by) { set(get() + by); return *this; }
    template <class U> Signal& operator-=(const U& by) { set(get() - by); return *this; }
    const std::string& path() const { return path_; }

private:
    Context* ui_;
    std::string path_;
};

/// A watch with a C++ callable: `auto w = rf::watch(ui, "form.name",
/// [&](const RfSignalChange& c) { save(c); });`. The callable runs in the
/// update, once per frame at most for one signal, after the UI followed the
/// change. Move-only: the watch ends when the object goes. Use it for work
/// outside the UI (save a file, send a request); state that follows from
/// other state is a computed signal (rf::setComputed).
class SignalWatch {
public:
    using Fn = std::function<void(const RfSignalChange&)>;
    SignalWatch(Context& ui, RfWatchKind kind, std::string_view text, Fn fn) : ctx_(ui.handle()), fn_(std::make_unique<Fn>(std::move(fn))) {
        RfWatchInfo info = init<RfWatchInfo>();
        info.kind = kind;
        info.text = text.data();
        info.textLength = text.size();
        check(ctx_, rfCreateWatch(ctx_, &info, &SignalWatch::call, fn_.get(), &h_), "rfCreateWatch");
    }
    ~SignalWatch() { if (h_) rfDestroyWatch(ctx_, h_); }
    SignalWatch(const SignalWatch&) = delete;
    SignalWatch& operator=(const SignalWatch&) = delete;
    SignalWatch(SignalWatch&& o) noexcept : ctx_(o.ctx_), h_(std::exchange(o.h_, 0)), fn_(std::move(o.fn_)) {}
    SignalWatch& operator=(SignalWatch&& o) noexcept { std::swap(ctx_, o.ctx_); std::swap(h_, o.h_); std::swap(fn_, o.fn_); return *this; }
    RfWatch handle() const { return h_; }

private:
    static void RF_CALL call(void* user, const RfSignalChange* change) { (*static_cast<Fn*>(user))(*change); }
    RfContext ctx_;
    RfWatch h_ = 0;
    std::unique_ptr<Fn> fn_;
};

/// Watch one signal (see SignalWatch).
inline SignalWatch watch(Context& ui, std::string_view path, SignalWatch::Fn fn) { return SignalWatch(ui, RF_WATCH_KIND_PATH, path, std::move(fn)); }
/// Watch the value of an expression: the callable runs when it is another value.
inline SignalWatch watchExpression(Context& ui, std::string_view expression, SignalWatch::Fn fn) { return SignalWatch(ui, RF_WATCH_KIND_EXPRESSION, expression, std::move(fn)); }

