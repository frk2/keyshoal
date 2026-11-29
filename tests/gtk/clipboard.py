"""Prints the X clipboard's text of $DISPLAY to stdout (nothing if empty)."""
import sys

import gi

gi.require_version('Gdk', '4.0')
gi.require_version('Gtk', '4.0')
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

Gtk.init()
clipboard = Gdk.Display.get_default().get_clipboard()
loop = GLib.MainLoop()
result = {}


def done(source, task):
    try:
        result['text'] = source.read_text_finish(task)
    except GLib.Error:
        result['text'] = None
    loop.quit()


clipboard.read_text_async(None, done)
GLib.timeout_add(4000, loop.quit)
loop.run()
sys.stdout.write(result.get('text') or '')
