"""A fake logind on the session bus, for apps started with
KEYSHOAL_TEST_LOGIND_BUS=session. The app runs its real code against it:
GetSession("auto"), or GetUser(uid) and the user's Display when "auto"
fails, signals from org.freedesktop.login1 on the session's own path, and
Inhibit("sleep", …, "delay").

Test control, on /test as app.keyshoal.FakeLogind:
    SetAutoSession(b)  make GetSession("auto") fail (false) or work (true)
    Emit(s, b)         "sleep" -> PrepareForSleep(b), "lock" -> Session.Lock,
                       "idle"/"locked" -> PropertiesChanged IdleHint/LockedHint=b
    Held() -> i        open sleep delay inhibitors (fds the app still holds)

Prints "ready" once it owns org.freedesktop.login1.
"""

import os
import select
import sys

import gi

gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib  # noqa: E402

SESSION = '/org/freedesktop/login1/session/_7'
USER = f'/org/freedesktop/login1/user/_{os.getuid()}'

XML = f'''<node>
  <interface name="org.freedesktop.login1.Manager">
    <method name="GetSession"><arg type="s" direction="in"/><arg type="o" direction="out"/></method>
    <method name="GetUser"><arg type="u" direction="in"/><arg type="o" direction="out"/></method>
    <method name="Inhibit">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="h" direction="out"/>
    </method>
    <signal name="PrepareForSleep"><arg type="b"/></signal>
  </interface>
  <interface name="org.freedesktop.login1.Session"><signal name="Lock"/></interface>
  <interface name="org.freedesktop.login1.User"><property name="Display" type="(so)" access="read"/></interface>
  <interface name="app.keyshoal.FakeLogind">
    <method name="SetAutoSession"><arg type="b" direction="in"/></method>
    <method name="Emit"><arg type="s" direction="in"/><arg type="b" direction="in"/></method>
    <method name="Held"><arg type="i" direction="out"/></method>
  </interface>
</node>'''

node = Gio.DBusNodeInfo.new_for_xml(XML)
interface = {i.name: i for i in node.interfaces}
state = {'auto': True, 'inhibitors': []}
connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)


def held():
    """Read ends whose write end (the app's fd) is still open."""
    alive = []
    for fd in state['inhibitors']:
        readable, _, _ = select.select([fd], [], [], 0)
        if readable and os.read(fd, 1) == b'':
            os.close(fd)
            continue
        alive.append(fd)
    state['inhibitors'] = alive
    return len(alive)


def manager(conn, sender, path, iface, method, params, invocation):
    if method == 'GetSession':
        if params.unpack()[0] == 'auto' and not state['auto']:
            invocation.return_dbus_error('org.freedesktop.login1.NoSessionForPID',
                                         'Caller does not belong to any known session.')
        else:
            invocation.return_value(GLib.Variant('(o)', (SESSION,)))
    elif method == 'GetUser':
        invocation.return_value(GLib.Variant('(o)', (USER,)))
    elif method == 'Inhibit':
        what, _, _, mode = params.unpack()
        read, write = os.pipe()
        if what == 'sleep' and mode == 'delay':
            state['inhibitors'].append(read)
        else:
            os.close(read)
        fds = Gio.UnixFDList.new_from_array([write])  # Takes the write end.
        invocation.return_value_with_unix_fd_list(GLib.Variant('(h)', (0,)), fds)


def user_property(conn, sender, path, iface, name):
    return GLib.Variant('(so)', ('7', SESSION))


def control(conn, sender, path, iface, method, params, invocation):
    if method == 'SetAutoSession':
        state['auto'] = params.unpack()[0]
        invocation.return_value(None)
    elif method == 'Held':
        invocation.return_value(GLib.Variant('(i)', (held(),)))
    elif method == 'Emit':
        what, value = params.unpack()
        if what == 'sleep':
            connection.emit_signal(None, '/org/freedesktop/login1', 'org.freedesktop.login1.Manager',
                                   'PrepareForSleep', GLib.Variant('(b)', (value,)))
        elif what == 'lock':
            connection.emit_signal(None, SESSION, 'org.freedesktop.login1.Session', 'Lock', None)
        elif what in ('idle', 'locked'):
            hint = 'IdleHint' if what == 'idle' else 'LockedHint'
            connection.emit_signal(None, SESSION, 'org.freedesktop.DBus.Properties', 'PropertiesChanged',
                                   GLib.Variant('(sa{sv}as)', ('org.freedesktop.login1.Session',
                                                               {hint: GLib.Variant('b', value)}, [])))
        invocation.return_value(None)


connection.register_object('/org/freedesktop/login1', interface['org.freedesktop.login1.Manager'], manager)
connection.register_object(USER, interface['org.freedesktop.login1.User'], None, user_property)
connection.register_object('/test', interface['app.keyshoal.FakeLogind'], control)
loop = GLib.MainLoop()


def acquired(*_):
    print('ready', flush=True)


Gio.bus_own_name_on_connection(connection, 'org.freedesktop.login1', Gio.BusNameOwnerFlags.NONE,
                               acquired, lambda *_: sys.exit('could not own org.freedesktop.login1'))
loop.run()
