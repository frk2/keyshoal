"""Drives the real Keyshoal GTK app through AT-SPI, the accessibility API.

Each App runs the keyshoal binary with its own config and runtime folders
on its own Xvfb display. All apps share the D-Bus session (and so the
AT-SPI registry) the test runs in: start tests under dbus-run-session.

Only fixed test values are typed. Screenshots black out the recovery key,
QR codes and revealed passwords before they are written.
"""

import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import gi

gi.require_version('Atspi', '2.0')
gi.require_version('Gio', '2.0')
from gi.repository import Atspi, Gio, GLib  # noqa: E402

PASSPHRASE = 'Synthetic automation fixture only'
NEW_PASSPHRASE = 'Second synthetic fixture phrase'
LOGIN_PASSWORD = 'Fixture-password-1'
WAIT = float(os.environ.get('KEYSHOAL_TEST_WAIT', '20'))
EVIDENCE = os.environ.get('KEYSHOAL_EVIDENCE')
SETTLE = 0.3
# GTK reports window coordinates inside the client-side shadow.
SHADOW = 10


class Failure(AssertionError):
    pass


def binary():
    return os.environ.get('KEYSHOAL_TEST_BINARY') or str(
        Path(__file__).resolve().parents[2] / 'target' / 'debug' / 'keyshoal')


def until(check, message, timeout=WAIT, interval=0.1):
    """Polls check() until it returns something truthy."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            value = check()
        except gi.repository.GLib.Error:
            value = None
        if value:
            return value
        if time.monotonic() > deadline:
            raise Failure(message)
        time.sleep(interval)


def start_xvfb(size='1280x860'):
    """Starts a private Xvfb and returns (process, ':N')."""
    read, write = os.pipe()
    process = subprocess.Popen(
        [os.environ.get('KEYSHOAL_XVFB', 'Xvfb'), '-displayfd', str(write), '-screen', '0', size + 'x24',
         '-nolisten', 'tcp', '-noreset'],
        pass_fds=(write,), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    os.close(write)
    data = b''
    while not data.endswith(b'\n'):
        chunk = os.read(read, 16)
        if not chunk:
            raise Failure('Xvfb did not start')
        data += chunk
    os.close(read)
    return process, ':' + data.decode().strip()


# Older AT-SPI (Ubuntu 24.04) names some roles differently.
ROLE_ALIASES = {'push button': 'button', 'password text': 'text', 'switch': 'toggle button'}


def role_of(node):
    name = node.get_role_name()
    return ROLE_ALIASES.get(name, name)


def walk(node):
    yield node
    for i in range(node.get_child_count()):
        child = node.get_child_at_index(i)
        if child is not None:
            yield from walk(child)


def showing(node):
    states = node.get_state_set()
    return states.contains(Atspi.StateType.SHOWING) and states.contains(Atspi.StateType.VISIBLE)


class FakeLogind:
    """tests/gtk/fake_logind.py on this session bus. Start it before the
    apps: they look up their logind session when they start."""

    def __init__(self):
        self.process = subprocess.Popen([sys.executable, str(Path(__file__).resolve().parent / 'fake_logind.py')],
                                         stdout=subprocess.PIPE, text=True)
        if self.process.stdout.readline().strip() != 'ready':
            raise Failure('the fake logind did not start')
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)

    def call(self, method, signature=None, args=None):
        params = GLib.Variant(signature, args) if signature else None
        reply = self.bus.call_sync('org.freedesktop.login1', '/test', 'app.keyshoal.FakeLogind', method,
                                   params, None, Gio.DBusCallFlags.NONE, 5000, None)
        return reply.unpack() if reply else None

    def emit(self, what, value=True):
        self.call('Emit', '(sb)', (what, value))

    def held(self):
        """Sleep delay inhibitors the apps hold now."""
        return self.call('Held')[0]

    def wait_held(self, count, timeout=WAIT):
        until(lambda: self.held() == count, f'expected {count} sleep inhibitors, not {self.held()}', timeout)

    def set_auto_session(self, works):
        self.call('SetAutoSession', '(b)', (works,))

    label = 'fake logind'

    def dump(self):
        return f'{self.held()} sleep inhibitors held'

    def close(self, keep=False):
        self.process.terminate()
        self.process.wait(5)


class App:
    def __init__(self, label, folder=None, env=None, size='1280x860'):
        self.label = label
        self.own_folder = folder is None
        self.folder = Path(folder or tempfile.mkdtemp(prefix='ks-gtk-'))
        self.config = self.folder / 'config'
        self.runtime = self.folder / 'run'
        for path in (self.config, self.runtime, self.folder / 'cache'):
            path.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.size = tuple(int(n) for n in size.split('x'))
        self.xvfb, self.display = start_xvfb(size)
        self.env = dict(os.environ)
        self.env.update({
            'DISPLAY': self.display, 'GDK_BACKEND': 'x11', 'GSK_RENDERER': 'cairo',
            'GDK_DEBUG': 'no-portals', 'GTK_A11Y': 'atspi', 'NO_AT_BRIDGE': '0',
            'XDG_CONFIG_HOME': str(self.config), 'XDG_RUNTIME_DIR': str(self.runtime),
            'XDG_CACHE_HOME': str(self.folder / 'cache'),
            # Every replica is its own app instance.
            'KEYSHOAL_DATA_DIR': str(self.config / 'keyshoal'),
            'KEYSHOAL_TEST_LOGIND_BUS': 'session',
            # Keep the host's real logind (and its idle or lock signals) out:
            # the tests drive the fake one on the session bus.
            'DBUS_SYSTEM_BUS_ADDRESS': 'unix:path=/nonexistent/keyshoal-test',
            # Keep the host's printers out of the print dialog.
            'CUPS_SERVER': str(self.folder / 'no-cups.sock'),
        })
        self.env.pop('WAYLAND_DISPLAY', None)
        self.env.update(env or {})
        self.log = open(self.folder / 'app.log', 'wb')
        self.start()

    @property
    def data_dir(self):
        return self.config / 'keyshoal'

    def start(self):
        # In its own folder: Print to File writes output.pdf to the working directory.
        self.process = subprocess.Popen([binary()], env=self.env, stdout=self.log, stderr=subprocess.STDOUT,
                                        cwd=self.folder)
        self.root = until(self._find_app, f'{self.label}: the app did not appear on the accessibility bus')
        until(lambda: self.frame(), f'{self.label}: no window')

    def _find_app(self):
        if self.process.poll() is not None:
            raise Failure(f'{self.label}: keyshoal exited with {self.process.returncode}')
        desktop = Atspi.get_desktop(0)
        for i in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(i)
            if app is not None and app.get_process_id() == self.process.pid and app.get_child_count():
                return app
        return None

    def frame(self):
        for i in range(self.root.get_child_count()):
            child = self.root.get_child_at_index(i)
            if child is not None and role_of(child) == 'frame' and showing(child):
                return child
        return None

    def windows(self):
        return [self.root.get_child_at_index(i) for i in range(self.root.get_child_count())]

    # --- finding -----------------------------------------------------------

    def all(self, role=None, name=None, contains=None):
        found = []
        for window in self.windows():
            if window is None or not showing(window):
                continue
            for node in walk(window):
                node_role = role_of(node)
                role = ROLE_ALIASES.get(role, role)
                # A heading is a label too.
                if role and node_role != role and not (role == 'label' and node_role == 'heading'):
                    continue
                node_name = node.get_name() or ''
                if name is not None and node_name != name:
                    continue
                if contains is not None and contains not in node_name:
                    continue
                if showing(node):
                    found.append(node)
        return found

    def find(self, role=None, name=None, contains=None, timeout=WAIT):
        what = f'{role} {name or contains!r}'
        return until(lambda: (self.all(role, name, contains) or [None])[0],
                     f'{self.label}: no {what} on screen', timeout)

    def has(self, role=None, name=None, contains=None):
        return bool(self.all(role, name, contains))

    def gone(self, role=None, name=None, contains=None, timeout=WAIT):
        until(lambda: not self.has(role, name, contains), f'{self.label}: {role} {name or contains!r} stayed', timeout)

    def error(self):
        """The text of the error line on screen, or ''."""
        for node in self.all('label'):
            if node.get_description() == 'Error' and node.get_name():
                return node.get_name()
        return ''

    def wait_error(self, contains=''):
        return until(lambda: contains in self.error() and self.error(),
                     f'{self.label}: no error containing {contains!r} (now {self.error()!r})')

    def label_text(self, contains):
        return self.find('label', contains=contains).get_name()

    def dump(self):
        """The showing accessible tree, for failure reports (no field text)."""
        lines = []
        for window in self.windows():
            if window is None:
                continue
            stack = [(window, 0)]
            while stack:
                node, depth = stack.pop()
                if showing(node) and (node.get_name() or role_of(node) not in ('panel', 'grouping', 'filler')):
                    lines.append('  ' * min(depth, 12) + f'{role_of(node)} {node.get_name()!r}')
                for i in reversed(range(node.get_child_count())):
                    child = node.get_child_at_index(i)
                    if child is not None:
                        stack.append((child, depth + 1))
        return '\n'.join(lines)

    # --- acting ------------------------------------------------------------

    def click(self, name, role='button', timeout=WAIT):
        roles = (role,) if isinstance(role, str) else role

        def ready():
            for candidate in roles:
                for node in self.all(candidate, name):
                    if node.get_state_set().contains(Atspi.StateType.SENSITIVE):
                        for i in range(node.get_n_actions()):
                            if node.get_action_name(i) in ('click', 'activate', 'press', 'toggle'):
                                return node, i
            return None
        node, i = until(ready, f'{self.label}: no enabled, clickable {" or ".join(roles)} {name!r}', timeout)
        node.do_action(i)
        # GTK runs the action from its main loop, after this call returns.
        time.sleep(SETTLE)
        return node

    def type(self, name, text, role=None):
        roles = (role,) if role else ('text', 'password text', 'entry')
        node = until(lambda: next((n for r in roles for n in self.all(r, name)), None),
                     f'{self.label}: no field {name!r}')
        Atspi.EditableText.set_text_contents(node, text)
        return node

    def field_text(self, name, role=None):
        roles = (role,) if role else ('text', 'password text', 'entry')
        node = next(n for r in roles for n in self.all(r, name))
        return Atspi.Text.get_text(node, 0, -1)

    def select_row(self, title):
        """Selects a login in the list, as a click would."""
        logins = self.find('list', 'Logins')
        def row():
            for i in range(logins.get_child_count()):
                child = logins.get_child_at_index(i)
                if child is not None and (child.get_name() or '').startswith(title):
                    return i, child
            return None
        index, child = until(row, f'{self.label}: no login {title!r} in the list')
        Atspi.Selection.select_child(logins, index)
        for i in range(child.get_n_actions()):
            if child.get_action_name(i) in ('activate', 'click'):
                child.do_action(i)
        return child

    def menu(self, item):  # noqa: D401
        self.click('Main menu', role='toggle button')
        def entry():
            for node in self.all('menu item') + self.all('check menu item'):
                if label_of(node) == item:
                    return node
            return None
        node = until(entry, f'{self.label}: no menu item {item!r}')
        try:
            node.do_action(0)
        except gi.repository.GLib.Error:
            pass  # The popover closes and its item goes away before replying.

    # --- evidence ----------------------------------------------------------

    def extents(self, node):
        rect = node.get_extents(Atspi.CoordType.WINDOW)
        return rect.x + SHADOW, rect.y + SHADOW, rect.width, rect.height

    def pixels(self):
        """The display as rows of (r, g, b), captured in memory only."""
        width, height = self.size
        raw = subprocess.run(['ffmpeg', '-loglevel', 'error', '-f', 'x11grab', '-draw_mouse', '0', '-i', self.display,
                              '-frames:v', '1', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'],
                             check=True, capture_output=True, env=self.env).stdout
        return lambda x, y: tuple(raw[(y * width + x) * 3:(y * width + x) * 3 + 3])

    def app_icon_shown(self, title):
        """Whether the Keyshoal icon, and not GTK's grey missing-image
        placeholder, is drawn above the status page titled `title`."""
        x, y, w, _ = self.extents(self.find('label', title))
        pixel = self.pixels()
        centre = x + w // 2
        blue = 0
        for py in range(max(0, y - 150), max(0, y - 8), 2):
            for px in range(max(0, centre - 70), min(self.size[0], centre + 70), 2):
                r, g, b = pixel(px, py)
                # The icon's sea is #3584e4 to #1a5fb4; the placeholder is grey.
                if b > 160 and b - r > 80:
                    blue += 1
        return blue > 300

    def screenshot(self, name, redact=(), whole_screen=False):
        """Saves the window (or the whole display) to
        $KEYSHOAL_EVIDENCE/name.png, with each node in `redact` covered by
        a black box first."""
        if not EVIDENCE:
            return
        Path(EVIDENCE).mkdir(parents=True, exist_ok=True)
        time.sleep(0.4)  # let animations settle
        frame = self.frame()
        width, height = frame.get_extents(Atspi.CoordType.SCREEN).width, frame.get_extents(Atspi.CoordType.SCREEN).height
        filters = []
        for node in redact:
            x, y, w, h = self.extents(node)
            filters.append(f'drawbox=x={x - 4}:y={y - 4}:w={w + 8}:h={h + 8}:color=black:t=fill')
        if not whole_screen:
            filters.append(f'crop={width}:{height}:0:0')
        subprocess.run(['ffmpeg', '-loglevel', 'error', '-y', '-f', 'x11grab', '-draw_mouse', '0',
                        '-i', self.display, '-frames:v', '1', '-vf', ','.join(filters),
                        str(Path(EVIDENCE) / f'{name}.png')], check=True, env=self.env)

    def close(self, keep=False):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.xvfb.terminate()
        self.xvfb.wait()
        self.log.close()
        if self.own_folder and not keep:
            shutil.rmtree(self.folder, ignore_errors=True)

    def restart(self):
        """Stops the app and starts it again on the same folders."""
        self.process.send_signal(signal.SIGTERM)
        self.process.wait(5)
        self.start()


# --- flows shared by the tests -----------------------------------------------

def create_vault(app, passphrase=PASSPHRASE, name='Personal vault', shots=False):
    """Creates a vault and passes the save check. Returns nothing: the
    recovery key is read off the screen only to pass the check."""
    app.click('Create a new vault')
    app.type('Vault name', name)
    app.type('Passphrase', passphrase)
    app.type('Confirm passphrase', passphrase)
    if shots:
        app.screenshot('02-create-vault')
    app.click('Create vault')
    app.find('label', 'Your Emergency Kit')
    groups = read_kit(app)
    if shots:
        app.screenshot('03-emergency-kit', redact=kit_secrets(app))
    app.click('Continue')
    pass_check(app, groups, shots)
    return groups


def read_kit(app):
    """The 14 groups shown on the kit page, from their accessible labels."""
    groups = {}
    for node in app.all('label'):
        name = node.get_name() or ''
        if name.startswith('Group ') and name[6:].isdigit():
            groups[int(name[6:])] = Atspi.Text.get_text(node, 0, -1)
    if len(groups) != 14:
        raise Failure(f'{app.label}: the kit shows {len(groups)} groups, not 14')
    return groups


def open_print_dialog(app):
    """From the kit page: Print or save PDF…, until GTK's print dialog shows."""
    app.click('Print or save PDF…')
    return app.find('dialog', 'Print', timeout=30)


def print_to_file(app):
    """In the open print dialog, picks Print to File and prints. Returns
    the PDF, written to the app's working directory."""
    dialog = app.find('dialog', 'Print', timeout=30)
    printers = until(lambda: next((n for n in walk(dialog) if role_of(n) == 'list'
                                   and 'Selection' in n.get_interfaces()), None), 'no printer list')
    # until() needs a truthy value, and the index may be 0.
    (index,) = until(lambda: next(((i,) for i in range(printers.get_child_count())
                                   if printers.get_child_at_index(i).get_name() == 'Print to File'), None),
                     'no Print to File printer')
    Atspi.Selection.select_child(printers, index)
    app.find('label', 'Output format:')
    app.click('Print')
    pdf = Path(app.folder) / 'output.pdf'
    until(lambda: pdf.exists() and pdf.stat().st_size > 1000 and not app.has('dialog', 'Print'),
          'Print to File wrote no PDF', 30)
    return pdf


def kit_secrets(app):
    return [n for n in app.all('label') if (n.get_name() or '').startswith('Group ')] + \
        app.all('image', 'Recovery key QR code')


def pass_check(app, groups, shots=False):
    prompt = app.label_text('Type groups ')
    words = prompt.split()
    first, second = int(words[2]), int(words[4])
    finish = app.find('button', 'Finish')
    if finish.get_state_set().contains(Atspi.StateType.SENSITIVE):
        raise Failure('Finish is enabled before the check')
    # A wrong group keeps Finish disabled.
    app.type(f'Group {first}', groups[first])
    app.type(f'Group {second}', 'ZZZZ' if groups[second] != 'ZZZZ' else 'YYYY')
    time.sleep(0.3)
    if app.find('button', 'Finish').get_state_set().contains(Atspi.StateType.SENSITIVE):
        raise Failure('Finish is enabled with a wrong group')
    app.type(f'Group {second}', groups[second])
    if shots:
        app.screenshot('04-save-check', redact=app.all('text', f'Group {first}') + app.all('text', f'Group {second}'))
    app.click('Finish')
    app.find('toggle button', 'Main menu')


def unlock(app, passphrase=PASSPHRASE):
    app.find('label', 'Unlock Keyshoal')
    app.type('Passphrase', passphrase)
    app.click('Unlock')
    app.find('toggle button', 'Main menu')
    # The unlock page fades out; wait until it is really gone.
    app.gone('label', 'Unlock Keyshoal')


def lock(app):
    app.menu('Lock')
    app.find('label', 'Unlock Keyshoal')


def add_login(app, title, website, username, password=LOGIN_PASSWORD, generate=False):
    app.click('Add login')
    app.find('label', 'New login')
    app.type('Title', title)
    app.type('Website', website)
    app.type('Username', username)
    if generate:
        app.click('Generate password')
        until(lambda: len(app.field_text('Password', 'password text')) == 28, 'no generated password')
    else:
        app.type('Password', password, role='password text')
    app.click('Save')
    app.gone('label', 'New login')
    app.find('heading', title)


def set_identity(app, given, family, email):
    """Saves the owner's identity through Your identity… in the main menu."""
    app.menu('Your identity…')
    app.find('button', 'Save')
    app.type('First name', given)
    app.type('Last name', family)
    app.type('Email', email)
    app.click('Save')
    app.find('label', 'Identity saved.')


def identity(app):
    """The identity the dialog shows, then closes it."""
    app.menu('Your identity…')
    app.find('button', 'Save')
    shown = [app.field_text(name) for name in ('First name', 'Last name', 'Email')]
    app.click('Cancel')
    app.gone('label', contains='They’re encrypted in your vault')
    return shown


def edit_login(app, title, new_title, generate=True, website=None):
    app.select_row(title)
    app.find('heading', title)
    app.click('Edit')
    app.find('label', 'Edit login')
    app.type('Title', new_title)
    if website is not None:
        app.type('Website', website)
    if generate:
        before = app.field_text('Password', 'password text')
        app.click('Generate password')
        # The field reports masked text, so this only sees the length change.
        until(lambda: app.field_text('Password', 'password text') != before, 'the password did not change')
    app.click('Save')
    app.gone('label', 'Edit login')
    app.find('heading', new_title)
    return revealed_password(app)


def revealed_password(app):
    """Reveals the shown login's password, reads it, and hides it again."""
    app.click('Reveal password', role='toggle button')
    def value():
        for row in app.all('list item', 'Password'):
            for node in walk(row):
                name = node.get_name() or ''
                if role_of(node) == 'label' and name not in ('Password', '••••••••••••'):
                    return name
        return None
    secret = until(value, f'{app.label}: the password was not revealed')
    app.click('Hide password', role='toggle button')
    return secret

def password_history(app, title, count):
    """Selects a login and reads its `count` previous passwords, newest first."""
    app.select_row(title)
    app.find('toggle button', f'Reveal previous password {count}')
    out = []
    n = 1
    while app.has('toggle button', f'Reveal previous password {n}'):
        app.click(f'Reveal previous password {n}', role='toggle button')
        def value():
            rows = [row for row in app.all('list item') if (row.get_name() or '').startswith('Replaced')]
            if len(rows) < n:
                return None
            for node in walk(rows[n - 1]):
                name = node.get_name() or ''
                if role_of(node) == 'label' and not name.startswith('Replaced') and name != '••••••••••••':
                    return name
            return None
        out.append(until(value, f'{app.label}: previous password {n} was not revealed'))
        app.click(f'Reveal previous password {n}', role='toggle button')
        n += 1
    return out

SYNC_WAIT = 90


def keep_version(app, title):
    """In the conflict chooser, keeps the version with this title."""
    app.find('label', 'Choose a version')
    buttons = {n.get_description().split(': ', 1)[1]: n for n in app.all('button', 'Keep this version')}
    if title not in buttons:
        raise Failure(f'{app.label}: no version {title!r} among {sorted(buttons)}')
    buttons[title].do_action(0)
    time.sleep(SETTLE)
    app.find('heading', title)
    return sorted(buttons)


def clipboard(app):
    """The text on the app's X clipboard, read by a separate GTK client."""
    return subprocess.run([sys.executable, str(Path(__file__).resolve().parent / 'clipboard.py')], env=app.env,
                          capture_output=True, text=True, timeout=15).stdout


def setup_code(app):
    """Copies the setup code from Devices and returns it."""
    app.menu('Devices')
    app.click('Copy setup code')
    app.find('label', 'Setup code copied · clears in 30 s')
    code = until(lambda: clipboard(app), 'no setup code on the clipboard')
    app.click('Close')
    app.gone('label', 'Add a device')
    return code


def join(app, code, passphrase=PASSPHRASE):
    app.click('Join with a setup code')
    app.type('Setup code', code)
    app.type('Passphrase', passphrase)
    app.click('Join vault')
    app.find('toggle button', 'Main menu')


def has_login(app, title):
    return title in row_titles(app) if app.has('list', 'Logins') else False


def wait_login(app, title, present=True):
    until(lambda: has_login(app, title) == present,
          f'{app.label}: {title!r} {"never arrived" if present else "stayed"}', SYNC_WAIT, 0.5)


def set_paused(app, paused):
    app.menu('Pause sync')
    if paused:
        wait_status(app, 'Sync paused', 10)
    else:
        until(lambda: not sync_status(app).startswith('Sync paused'), f'{app.label}: still paused', 10)


def row_titles(app):
    """The titles of the logins in the list, in order."""
    logins = app.find('list', 'Logins')
    titles = []
    for i in range(logins.get_child_count()):
        child = logins.get_child_at_index(i)
        if child is not None and role_of(child) == 'list item' and showing(child):
            titles.append(row_title(child))
    return titles


def label_of(node):
    """A node's name, or the text of the label it is labelled by."""
    if node.get_name():
        return node.get_name()
    for relation in node.get_relation_set():
        if relation.get_relation_type() == Atspi.RelationType.LABELLED_BY and relation.get_n_targets():
            target = relation.get_target(0)
            text = target.get_name()
            if not text and 'Text' in target.get_interfaces():
                text = Atspi.Text.get_text(target, 0, -1)
            if text:
                return text
    return ''


def row_title(row):
    for node in walk(row):
        if role_of(node) == 'label' and node.get_name():
            return node.get_name()
    return row.get_name() or ''


def sync_status(app):
    """The header subtitle, such as 'Synced · 2 devices'."""
    for node in app.all('label'):
        name = node.get_name() or ''
        if name.startswith(('Synced', 'Syncing', 'Offline', 'Sync paused', 'Sync unavailable')):
            return name
    return ''


def wait_status(app, prefix, timeout=60):
    return until(lambda: sync_status(app).startswith(prefix) and sync_status(app),
                 f'{app.label}: sync status stayed {sync_status(app)!r}, not {prefix!r}', timeout, 0.25)

