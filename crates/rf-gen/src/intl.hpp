// ---- locale formatting: Intl of JavaScript (written by hand, on rfFormat) ----
// `options` are Intl's options as a JavaScript object or JSON:
// rf::formatNumber(ui, 1234.5, "{style: 'currency', currency: 'EUR'}").
// An empty locale is the context's (env.locale).

namespace detail {
inline std::string intl(Context& ui, RfFormatKind kind, double value, double value2, std::string_view unit, const RfFormatItem* items, uint32_t count, std::string_view options, std::string_view locale) {
    FormatInfo i;
    i.kind = kind;
    i.value = value;
    i.value2 = value2;
    i.unit = unit;
    i.pItems = items;
    i.itemCount = count;
    i.options = options;
    i.locale = locale;
    return std::string(ui.locale.format(i));
}
} // namespace detail

/// A number as Intl.NumberFormat writes it.
inline std::string formatNumber(Context& ui, double x, std::string_view options = {}, std::string_view locale = {}) {
    return detail::intl(ui, RF_FORMAT_NUMBER, x, 0, {}, nullptr, 0, options, locale);
}
/// A time (ms since 1970 UTC) as Intl.DateTimeFormat writes it.
inline std::string formatDate(Context& ui, double ms, std::string_view options = {}, std::string_view locale = {}) {
    return detail::intl(ui, RF_FORMAT_DATE, ms, 0, {}, nullptr, 0, options, locale);
}
/// Two times as one range (formatRange).
inline std::string formatDateRange(Context& ui, double start, double end, std::string_view options = {}, std::string_view locale = {}) {
    return detail::intl(ui, RF_FORMAT_DATE_RANGE, start, end, {}, nullptr, 0, options, locale);
}
/// `rf::relativeTime(ui, -1, "day", "{numeric: 'auto'}")` -> "yesterday".
inline std::string relativeTime(Context& ui, double value, std::string_view unit, std::string_view options = {}, std::string_view locale = {}) {
    return detail::intl(ui, RF_FORMAT_RELATIVE_TIME, value, 0, unit, nullptr, 0, options, locale);
}
/// The plural form of n: "one", "few", "other"... ("{type: 'ordinal'}" for 1st, 2nd).
inline std::string plural(Context& ui, double n, std::string_view options = {}, std::string_view locale = {}) {
    return detail::intl(ui, RF_FORMAT_PLURAL, n, 0, {}, nullptr, 0, options, locale);
}
/// `rf::formatList(ui, {"a", "b", "c"})` -> "a, b, and c".
inline std::string formatList(Context& ui, std::initializer_list<std::string_view> items, std::string_view options = {}, std::string_view locale = {}) {
    std::vector<RfFormatItem> c;
    c.reserve(items.size());
    for (std::string_view s : items) c.push_back(RfFormatItem{s.data(), s.size()});
    return detail::intl(ui, RF_FORMAT_LIST, 0, 0, {}, c.data(), static_cast<uint32_t>(c.size()), options, locale);
}

