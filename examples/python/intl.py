"""Locale formatting from Python: numbers, dates, relative time, plural
forms and lists as JavaScript's Intl writes them (rfFormat), and the
locale of a context (rfSetLocale). The code of docs/guide/locale-formatting.md.

    cargo build --release -p rf-capi --features cpu-renderer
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
def show_formats(ui):
    """Intl's options are keyword arguments; the locale is the context's (env.locale)."""
    assert ui.locale.format_number(1234.5, style="currency", currency="EUR") == "€1,234.50"
    assert ui.locale.format_number(1234567, notation="compact", locale="de") == "1,2 Mio."
    t = datetime.datetime(2026, 3, 5, 14, 7, tzinfo=datetime.timezone.utc)
    assert ui.locale.format_date(t, dateStyle="long", timeZone="UTC") == "March 5, 2026"
    assert ui.locale.relative_time(-1, "day", numeric="auto") == "yesterday"
    assert ui.locale.plural(2, type="ordinal") == "two"
    assert ui.locale.format_list(["Anna", "Ben", "Carla"]) == "Anna, Ben, and Carla"
    # numbers and dates in French from now on (the texts keep their language)
    ui.locale.set(rf.RfLocaleInfo(format="fr-FR"))
    assert ui.locale.format_number(0.5, style="percent") == "50 %"
    ui.locale.set(rf.RfLocaleInfo(format="system"))
# endregion


def main():
    with rf.Context(lib, load_default_fonts=False) as ui:
        show_formats(ui)
        try:
            ui.locale.format_number(1, style="currency")
            raise AssertionError("a currency style needs a currency")
        except rf.RenderFiError as e:
            assert "currency" in str(e)
    print("intl.py: ok")


if __name__ == "__main__":
    main()
