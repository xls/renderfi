"""Locale formatting from Python: numbers, dates, relative time, plural
forms and lists as JavaScript's Intl writes them (rfFormat), and the
locale of a context (rfSetLocale). The code of docs/guide/locale-formatting.md.

    cargo build --release -p rf-capi
    python3 examples/python/intl.py
"""
import datetime
import os
import sys

root_dir = os.path.join(os.path.dirname(__file__), "..", "..")
sys.path.insert(0, os.path.join(root_dir, "bindings", "python"))
import renderfi as rf

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", lib_name))


# region: intl
def show_formats(ctx):
    """Intl's options are keyword arguments; the locale is the context's (env.locale)."""
    assert rf.format_number(lib, ctx, 1234.5, style="currency", currency="EUR") == "€1,234.50"
    assert rf.format_number(lib, ctx, 1234567, notation="compact", locale="de") == "1,2 Mio."
    t = datetime.datetime(2026, 3, 5, 14, 7, tzinfo=datetime.timezone.utc)
    assert rf.format_date(lib, ctx, t, dateStyle="long", timeZone="UTC") == "March 5, 2026"
    assert rf.relative_time(lib, ctx, -1, "day", numeric="auto") == "yesterday"
    assert rf.plural(lib, ctx, 2, type="ordinal") == "two"
    assert rf.format_list(lib, ctx, ["Anna", "Ben", "Carla"]) == "Anna, Ben, and Carla"
    # numbers and dates in French from now on (the texts keep their language)
    rf.set_locale(lib, ctx, format="fr-FR")
    assert rf.format_number(lib, ctx, 0.5, style="percent") == "50 %"
    rf.set_locale(lib, ctx, format="system")
# endregion


def main():
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:
        show_formats(ctx)
        try:
            rf.format_number(lib, ctx, 1, style="currency")
            raise AssertionError("a currency style needs a currency")
        except rf.RenderFiError as e:
            assert "currency" in str(e)
    print("intl.py: ok")


if __name__ == "__main__":
    main()
