// ---- locale formatting: Intl of JavaScript (written by hand, on rfFormat) ----

extension Context {
    /// One rfFormat call; the texts live while it runs. `options` is Intl's
    /// options as a JavaScript object or JSON: `"{style: 'percent'}"`.
    private func intl(_ kind: RfFormatKind, _ value: Double, _ value2: Double = 0, unit: String? = nil, items: [String] = [], options: String, locale: String?) throws -> String {
        var info = RfFormatInfo()
        info.kind = kind
        info.value = value
        info.value2 = value2
        let o = copyString(options)
        defer { o.0.deallocate() }
        info.options = UnsafePointer(o.0)
        info.optionsLength = o.1
        let u = unit.map { copyString($0) }
        defer { u?.0.deallocate() }
        info.unit = u.map { UnsafePointer($0.0) }
        info.unitLength = u?.1 ?? 0
        let l = locale.map { copyString($0) }
        defer { l?.0.deallocate() }
        info.locale = l.map { UnsafePointer($0.0) }
        info.localeLength = l?.1 ?? 0
        let texts = items.map { copyString($0) }
        defer { texts.forEach { $0.0.deallocate() } }
        var array = texts.map { t -> RfFormatItem in
            var item = RfFormatItem()
            item.text = UnsafePointer(t.0)
            item.textLength = t.1
            return item
        }
        return try array.withUnsafeMutableBufferPointer { buf in
            info.pItems = UnsafePointer(buf.baseAddress)
            info.itemCount = UInt32(buf.count)
            return try self.locale.format(info)
        }
    }

    /// `try ui.formatNumber(1234.5, options: "{style: 'currency', currency: 'EUR'}")`, as Intl.NumberFormat.
    public func formatNumber(_ x: Double, options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_NUMBER, x, options: options, locale: locale)
    }

    /// A time (seconds since 1970, like Date.timeIntervalSince1970) as Intl.DateTimeFormat writes it.
    public func formatDate(_ secondsSince1970: Double, options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_DATE, secondsSince1970 * 1000, options: options, locale: locale)
    }

    /// Two times (seconds since 1970) as one range.
    public func formatDateRange(_ start: Double, _ end: Double, options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_DATE_RANGE, start * 1000, end * 1000, options: options, locale: locale)
    }

    /// `try ui.relativeTime(-1, "day", options: "{numeric: 'auto'}")` -> "yesterday".
    public func relativeTime(_ value: Double, _ unit: String, options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_RELATIVE_TIME, value, unit: unit, options: options, locale: locale)
    }

    /// The plural form of n: "one", "few", "other"... (`"{type: 'ordinal'}"` for 1st, 2nd).
    public func plural(_ n: Double, options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_PLURAL, n, options: options, locale: locale)
    }

    /// `try ui.formatList(["a", "b", "c"])` -> "a, b, and c".
    public func formatList(_ items: [String], options: String = "", locale: String? = nil) throws -> String {
        try intl(RF_FORMAT_LIST, 0, items: items, options: options, locale: locale)
    }
}

