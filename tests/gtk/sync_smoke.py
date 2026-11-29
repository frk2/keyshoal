"""Three GTK replicas syncing over the LAN transport (DNS-SD + TCP).

Run under a private D-Bus session:
    dbus-run-session -- python3 tests/gtk/sync_smoke.py
The host needs local multicast. Each replica has its own folders and
display; they find each other on the real network interfaces.

Covers: join with a setup code, logins reaching every replica, sync status
with two peers, a conflict from offline edits and its resolution reaching
the others, a delete reaching the others, and a passphrase change reaching
another replica through sync.
"""

import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import driver as d  # noqa: E402
from driver import App, Failure, until  # noqa: E402

STEPS = []


def step(name):
    STEPS.append(name)
    print('ok -', name, flush=True)


def main():
    apps = []
    try:
        run(apps)
    except Exception:
        for app in apps:
            print(f'--- {app.label} on screen:\n{app.dump()}', file=sys.stderr)
        raise
    finally:
        for app in apps:
            app.close(keep=os.environ.get('KEYSHOAL_KEEP') == '1')
    print(f'GTK sync smoke passed: {len(STEPS)} checks.')


def run(apps):
    root = Path(os.environ.get('KEYSHOAL_TEST_TMP') or '/tmp') / f'ks-gtk-sync-{os.getpid()}'
    env = {'KEYSHOAL_IDLE_LOCK_SECONDS': '0'}
    a = App('A', folder=root / 'a', env=env)
    apps.append(a)
    d.create_vault(a)
    d.add_login(a, 'Shared login', 'https://shared.example', 'everyone')
    code = d.setup_code(a)
    assert code.startswith('keyshoal-v3:')

    b = App('B', folder=root / 'b', env=env)
    apps.append(b)
    d.join(b, code)
    b.find('label', contains='Joined.')
    b.screenshot('sync-01-joined-b')
    d.wait_login(b, 'Shared login')
    d.wait_status(a, 'Synced · 1 device', d.SYNC_WAIT)
    step('B joins with A’s setup code and the passphrase, and receives A’s login')

    c = App('C', folder=root / 'c', env=env)
    apps.append(c)
    d.join(c, code)
    d.wait_login(c, 'Shared login')
    d.wait_status(a, 'Synced · 2 devices', d.SYNC_WAIT)
    a.screenshot('sync-02-a-synced-with-two')
    a.menu('Devices')
    a.find('label', 'Add a device')
    until(lambda: a.has('label', contains='Up to date with 2 devices'), 'Devices does not show two peers', d.SYNC_WAIT)
    a.screenshot('sync-03-devices-two-peers', redact=a.all('image', 'Setup QR code'))
    a.click('Close')
    step('C joins too; A is synced with 2 devices')

    d.add_login(b, 'Added on B', 'https://b.example', 'from-b')
    d.wait_login(a, 'Added on B')
    d.wait_login(c, 'Added on B')
    step('a login added on B reaches A and C')

    # Offline edits on A and B make a conflict.
    d.set_paused(a, True)
    d.set_paused(b, True)
    d.edit_login(a, 'Shared login', 'Edited on A')
    d.edit_login(b, 'Shared login', 'Edited on B')
    d.set_paused(a, False)
    d.set_paused(b, False)
    until(lambda: 'conflict' in d.sync_status(a), 'A shows no conflict', d.SYNC_WAIT, 0.5)
    conflicted = until(lambda: next((t for t in d.row_titles(a) if t.startswith('Edited on')), None), 'no row')
    a.select_row(conflicted)
    a.find('label', 'Choose a version')
    a.screenshot('sync-04-conflict-chooser')
    assert d.keep_version(a, 'Edited on B') == ['Edited on A', 'Edited on B']
    a.find('heading', 'Edited on B')
    for app in (a, b, c):
        until(lambda app=app: d.row_titles(app).count('Edited on B') == 1 and 'Edited on A' not in d.row_titles(app)
              and 'conflict' not in d.sync_status(app), f'{app.label}: the resolution did not arrive', d.SYNC_WAIT, 0.5)
    a.screenshot('sync-05-conflict-resolved')
    step('offline edits on A and B make a conflict; keeping B’s version resolves it on every replica')

    c.select_row('Added on B')
    c.click('Delete')
    c.click('Delete login')
    d.wait_login(c, 'Added on B', present=False)
    d.wait_login(a, 'Added on B', present=False)
    d.wait_login(b, 'Added on B', present=False)
    step('a delete on C reaches A and B')

    a.menu('Change passphrase…')
    a.type('Current passphrase', d.PASSPHRASE)
    a.type('New passphrase', d.NEW_PASSPHRASE)
    a.type('Confirm new passphrase', d.NEW_PASSPHRASE)
    a.click('Change passphrase', role='button')
    a.find('label', 'Passphrase changed. Your other devices get it when they sync.')
    b.find('label', 'Your passphrase was changed on another device. Use the new one next time you unlock.',
           timeout=d.SYNC_WAIT)
    b.screenshot('sync-06-passphrase-from-sync')
    d.lock(b)
    b.type('Passphrase', d.PASSPHRASE)
    b.click('Unlock')
    b.wait_error('Wrong passphrase.')
    d.unlock(b, d.NEW_PASSPHRASE)
    for app in (a, b, c):
        app.screenshot(f'sync-07-final-{app.label.lower()}')
    step('a passphrase change on A reaches B by sync: B unlocks with the new one only')


if __name__ == '__main__':
    started = time.monotonic()
    try:
        main()
    except Failure as error:
        print('not ok -', error, file=sys.stderr)
        sys.exit(1)
    print(f'({time.monotonic() - started:.0f} s)')
