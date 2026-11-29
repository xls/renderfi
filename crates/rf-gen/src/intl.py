
# ---- locale formatting (written by hand, on rfFormat and rfSetLocale) ----
#
# Intl of JavaScript for Python: the options are keyword arguments with
# Intl's names. The locale is the context's (env.locale) unless `locale`
# is given.

def _intl(lib, ctx, kind, value=0.0, value2=0.0, unit=None, items=None, locale=None, options=None):
    import json
    info = RfFormatInfo(sType=RF_STRUCTURE_TYPE_FORMAT_INFO, kind=kind, value=float(value), value2=float(value2))
    if locale:
        info.locale = locale
    if unit:
        info.unit = unit
    if options:
        info.options = json.dumps(options)
    keep = []
    if items:
        array = (RfFormatItem * len(items))()
        for i, text in enumerate(items):
            b = str(text).encode("utf-8")
            keep.append(b)
            array[i].text = ctypes.cast(ctypes.c_char_p(b), ctypes.POINTER(ctypes.c_char))
            array[i].textLength = len(b)
        info.pItems = array
        info.itemCount = len(items)
    p = ctypes.POINTER(ctypes.c_char)()
    n = ctypes.c_size_t()
    _ok(lib, ctx, lib.rfFormat(ctx, ctypes.byref(info), ctypes.byref(p), ctypes.byref(n)), "rfFormat")
    return ctypes.string_at(p, n.value).decode("utf-8")

def _millis(t):
    """A datetime (aware or UTC), or milliseconds since 1970."""
    if hasattr(t, "timestamp"):
        return t.timestamp() * 1000.0
    return float(t)

def format_number(lib, ctx, x, locale=None, **options):
    """`format_number(lib, ctx, 1234.5, style="currency", currency="EUR")`, as Intl.NumberFormat."""
    return _intl(lib, ctx, RF_FORMAT_NUMBER, x, locale=locale, options=options)

def format_date(lib, ctx, t, locale=None, **options):
    """A datetime or ms since 1970: `format_date(lib, ctx, t, dateStyle="medium", timeZone="UTC")`."""
    return _intl(lib, ctx, RF_FORMAT_DATE, _millis(t), locale=locale, options=options)

def format_date_range(lib, ctx, start, end, locale=None, **options):
    """Two times as one range (formatRange)."""
    return _intl(lib, ctx, RF_FORMAT_DATE_RANGE, _millis(start), _millis(end), locale=locale, options=options)

def relative_time(lib, ctx, value, unit, locale=None, **options):
    """`relative_time(lib, ctx, -1, "day", numeric="auto")` -> "yesterday"."""
    return _intl(lib, ctx, RF_FORMAT_RELATIVE_TIME, value, unit=unit, locale=locale, options=options)

def plural(lib, ctx, n, locale=None, **options):
    """The plural form of n: "one", "few", "other"... (`type="ordinal"` for 1st, 2nd)."""
    return _intl(lib, ctx, RF_FORMAT_PLURAL, n, locale=locale, options=options)

def format_list(lib, ctx, items, locale=None, **options):
    """`format_list(lib, ctx, ["a", "b", "c"])` -> "a, b, and c"."""
    return _intl(lib, ctx, RF_FORMAT_LIST, items=list(items), locale=locale, options=options)

def set_locale(lib, ctx, language=None, format=None):
    """The language of the texts and the locale of numbers and dates: a tag, "system", or None to keep it."""
    info = RfLocaleInfo(sType=RF_STRUCTURE_TYPE_LOCALE_INFO)
    if language is not None:
        info.language = language
    if format is not None:
        info.format = format
    return _ok(lib, ctx, lib.rfSetLocale(ctx, ctypes.byref(info)), "rfSetLocale")
