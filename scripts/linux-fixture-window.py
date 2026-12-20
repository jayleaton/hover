#!/usr/bin/env python3
"""A safe GTK 3 window for the Linux desktop control check.

Prints one JSON line when it is mapped and one for every action it receives,
so `examples/linux_check.rs` can prove what really arrived.

  python3 scripts/linux-fixture-window.py [--overlay]
"""
import json
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402


def say(**fields):
    print(json.dumps(fields), flush=True)


def fixture():
    win = Gtk.Window(title="Hover Fixture")
    win.set_default_size(720, 420)
    win.connect("destroy", Gtk.main_quit)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin=12)
    win.add(box)
    row = Gtk.Box(spacing=8)
    box.pack_start(row, False, False, 0)
    for name in ("Refresh", "Export", "Archive", "Preview"):
        button = Gtk.Button(label=name)
        button.connect("clicked", lambda _b, n=name: say(clicked=n))
        row.pack_start(button, True, True, 0)
    entry = Gtk.Entry()
    entry.set_placeholder_text("Note")
    entry.get_accessible().set_name("Note")
    entry.connect("activate", lambda e: say(submitted=e.get_text()))
    entry.connect("changed", lambda e: say(text=e.get_text()))
    box.pack_start(entry, False, False, 0)
    secret = Gtk.Entry(visibility=False)
    secret.get_accessible().set_name("Password")
    secret.set_no_show_all(True)
    box.pack_start(secret, False, False, 0)
    scroller = Gtk.ScrolledWindow(vexpand=True)
    items = Gtk.ListBox()
    for i in range(80):
        items.add(Gtk.Label(label=f"Item {i + 1}", xalign=0))
    scroller.add(items)
    adjustment = scroller.get_vadjustment()
    adjustment.connect("value-changed", lambda a: say(scrolled=round(a.get_value())))
    box.pack_start(scroller, True, True, 0)

    def key(_w, event):
        mods = event.state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.MOD1_MASK)
        names = []
        if mods & Gdk.ModifierType.CONTROL_MASK:
            names.append("ctrl")
        if mods & Gdk.ModifierType.MOD1_MASK:
            names.append("alt")
        names.append(Gdk.keyval_name(event.keyval) or "")
        say(key="+".join(names), code=event.hardware_keycode)
        if names == ["ctrl", "p"]:
            secret.show()
        return False

    win.connect("key-press-event", key)

    def mapped(*_):
        GLib.timeout_add(250, lambda: say(ready=True) and False)

    win.connect("map-event", mapped)
    win.show_all()


def overlay():
    win = Gtk.Window(title="Hover Overlay")
    win.set_default_size(300, 200)
    win.connect("destroy", Gtk.main_quit)
    win.add(Gtk.Label(label="Covering window"))
    win.connect("map-event", lambda *_: say(overlay_ready=True))
    win.show_all()


if __name__ == "__main__":
    overlay() if "--overlay" in sys.argv else fixture()
    Gtk.main()
