"""UI smoke test of the GTK app, through AT-SPI, on private Xvfb displays.

Run under a private D-Bus session:
    dbus-run-session -- python3 tests/gtk/ui_smoke.py
KEYSHOAL_TEST_BINARY picks the binary (default target/debug/keyshoal) and
KEYSHOAL_EVIDENCE the screenshot folder.

Covers: create, the Emergency Kit and its save check, printing the kit to
PDF, add/edit/delete/search logins, reveal and copy with the 30 s
clipboard clear, lock and unlock, lock on suspend and session lock, the
inactivity lock, change passphrase, forgot passphrase, rotate recovery key,
Devices and the setup QR, the Chrome dialog, the narrow one-column layout, and delete vault.
"""

import os
import stat
import subprocess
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


def mode(path):
    return stat.S_IMODE(os.stat(path).st_mode)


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
    print(f'GTK UI smoke passed: {len(STEPS)} checks.')


def run(apps):
    folder = Path(os.environ.get('KEYSHOAL_TEST_TMP') or '/tmp') / f'ks-gtk-smoke-{os.getpid()}'
    folder.mkdir(parents=True, exist_ok=True)
    # The apps find their logind session through this fake, with the same
    # GetSession("auto") lookup they use against the real logind.
    logind = d.FakeLogind()
    apps.append(logind)
    a = App('main', folder=folder / 'main')
    apps.append(a)

    # --- Create, kit, save check -----------------------------------------
    a.find('label', 'Welcome to Keyshoal')
    time.sleep(0.5)
    assert a.app_icon_shown('Welcome to Keyshoal'), \
        'The status page shows the missing-image placeholder instead of the app icon (no SVG pixbuf loader?)'
    a.screenshot('01-welcome')
    step('the status page shows the app icon, not the missing-image placeholder')
    a.click('Join with a setup code')
    a.type('Setup code', 'keyshoal-v3:NOT-A-REAL-CODE')
    a.type('Passphrase', d.PASSPHRASE)
    logind.emit('lock')
    a.find('label', 'Welcome to Keyshoal')
    a.click('Join with a setup code')
    assert a.field_text('Setup code') == '' and a.field_text('Passphrase') == '', 'the join form kept its text'
    a.click('Back')
    step('a session lock before any vault exists clears the Join form')
    a.click('Create a new vault')
    a.type('Passphrase', 'too short')
    a.type('Confirm passphrase', 'too short')
    a.click('Create vault')
    a.wait_error('at least 10 characters')
    a.click('Back')
    groups = d.create_vault(a, shots=True)
    recovery_key = '-'.join(groups[i] for i in range(1, 15))
    step('create a vault, see the Emergency Kit, pass the save check (wrong group keeps Finish off)')
    assert logind.held() == 0, 'sleep locking should be off by default'
    logind.emit('sleep', True)
    logind.emit('idle', True)
    time.sleep(0.5)
    assert not a.has('label', 'Unlock Keyshoal'), 'sleep or idle locked with default settings'
    logind.emit('sleep', False)
    step('the default ignores sleep and desktop idle and takes no sleep inhibitor')
    data = a.data_dir
    assert mode(data) == 0o700, oct(mode(data))
    files = sorted(p.name for p in data.iterdir())
    assert files == ['keyshoal-v3.keys', 'keyshoal-v3.vault'], files
    assert all(mode(data / f) == 0o600 for f in files)
    step('vault folder is 0700 and both files 0600 in $XDG_CONFIG_HOME/keyshoal')
    a.find('label', 'No logins yet')
    a.screenshot('05-empty-vault')

    # --- Logins --------------------------------------------------------------
    d.add_login(a, 'Demo login', 'https://example.com/sign-in', 'demo-login')
    a.find('label', 'https://example.com')
    a.screenshot('06-login-detail')
    a.click('Reveal password', role='toggle button')
    until(lambda: a.has('label', d.LOGIN_PASSWORD), 'reveal did not show the password')
    a.screenshot('07-password-revealed')  # The fixed test password only.
    a.click('Hide password', role='toggle button')
    until(lambda: not a.has('label', d.LOGIN_PASSWORD), 'hide did not hide the password')
    step('add a login, reveal and hide its password')

    a.click('Copy password')
    a.find('label', 'Password copied · clears in 30 s')
    assert d.clipboard(a) == d.LOGIN_PASSWORD, 'the clipboard does not hold the password'
    step('copy the password to the clipboard')

    d.add_login(a, 'Second login', 'shop.example.org', 'buyer', generate=True)
    a.find('label', 'https://shop.example.org')
    a.type('Search logins', 'shop')
    until(lambda: d.row_titles(a) == ['Second login'], 'search did not filter')
    a.type('Search logins', 'nothing-matches')
    a.find('label', 'No matching logins')
    a.screenshot('08-search-no-match')
    a.type('Search logins', '')
    a.select_row('Second login')
    a.find('heading', 'Second login')
    a.click('Delete')
    a.find('label', 'Delete “Second login”?')
    logind.emit('lock')
    a.find('label', 'Unlock Keyshoal')
    a.gone('label', 'Delete “Second login”?')
    d.unlock(a)
    assert 'Second login' in d.row_titles(a), 'a confirmation closed by a lock still deleted'
    step('a lock closes an open delete confirmation without deleting')
    a.select_row('Second login')
    a.find('heading', 'Second login')
    a.click('Delete')
    a.find('label', 'Delete “Second login”?')
    a.screenshot('09-delete-login-confirm')
    a.click('Delete login', role='button')
    until(lambda: not a.has('heading', 'Second login'), 'the login was not deleted')
    a.select_row('Demo login')
    step('generate a password, search, and delete a login with confirmation')

    edited = d.edit_login(a, 'Demo login', 'Demo login edited', website='')
    a.gone('label', 'https://example.com')
    a.screenshot('10-login-edited')
    step('edit a login, clear its website and generate a password')

    # --- Clipboard clears after 30 s ------------------------------------------
    # Copied again here: the lock above already cleared the first copy.
    a.click('Copy password')
    copied_at = time.monotonic()
    until(lambda: d.clipboard(a) == edited, 'the edited password was not copied')
    remaining = 30 - (time.monotonic() - copied_at)
    if remaining > 0:
        assert d.clipboard(a) == edited, 'the clipboard was cleared too early'
        time.sleep(remaining + 2)
    until(lambda: d.clipboard(a) == '', 'the clipboard was not cleared after 30 s', timeout=10, interval=1)
    step('the clipboard is cleared 30 s after copying')

    # --- Lock and unlock -------------------------------------------------------
    d.lock(a)
    time.sleep(0.5)
    assert a.app_icon_shown('Unlock Keyshoal'), 'The unlock page shows the missing-image placeholder'
    a.screenshot('11-unlock')
    a.type('Passphrase', 'not the passphrase')
    a.click('Unlock')
    a.wait_error('Wrong passphrase.')
    a.screenshot('12-unlock-wrong-passphrase')
    d.unlock(a)
    a.select_row('Demo login edited')
    a.find('heading', 'Demo login edited')
    step('lock from the menu; a wrong passphrase is refused; unlock')

    a.menu('Vault locking…')
    a.find('label', 'Vault locking')
    a.screenshot('12b-vault-locking-defaults')
    # GTK 4.14 exposes switches as check boxes. Newer GTK exposes switches.
    switch_roles = ('toggle button', 'check box')
    a.click('Lock when the computer sleeps', role=switch_roles)
    logind.wait_held(1)
    logind.emit('sleep', True)
    a.find('label', 'Unlock Keyshoal')
    # The inhibitor goes only after the core locked, then the system may sleep.
    logind.wait_held(0)
    logind.emit('sleep', False)
    time.sleep(1)
    assert logind.held() == 0, 'a locked vault must not hold the sleep inhibitor after resume'
    d.unlock(a)
    logind.wait_held(1)
    step('PrepareForSleep(true) locks, then releases the sleep inhibitor; unlocking takes a new one')
    logind.emit('lock')
    a.find('label', 'Unlock Keyshoal')
    d.unlock(a)
    step('Session.Lock on the session found by GetSession("auto") locks the vault')

    a.menu('Vault locking…')
    a.click('Lock when the screen locks', role=switch_roles)
    saved = (data / 'vault-lock.ini').read_text()
    assert 'ScreenLock=false' in saved and 'Sleep=true' in saved, 'lock choices were not saved'
    logind.emit('locked', True)
    time.sleep(0.5)
    assert not a.has('label', 'Unlock Keyshoal'), 'disabled screen lock still locked the vault'
    a.click('Lock when the screen locks', role=switch_roles)
    logind.emit('locked', True)
    a.find('label', 'Unlock Keyshoal')
    d.unlock(a)
    step('screen and sleep preferences are saved on this device and take effect immediately')

    a.menu('Vault locking…')
    a.click('Lock now')
    a.find('label', 'Unlock Keyshoal')
    d.unlock(a)
    step('Lock now in Vault locking immediately locks the vault')

    # --- Change passphrase -------------------------------------------------------
    a.menu('Change passphrase…')
    a.find('label', 'Change passphrase')
    a.type('Current passphrase', d.PASSPHRASE)
    a.type('New passphrase', d.NEW_PASSPHRASE)
    a.type('Confirm new passphrase', d.NEW_PASSPHRASE)
    a.screenshot('13-change-passphrase')
    a.click('Change passphrase', role='button')
    a.find('label', 'Passphrase changed. Your other devices get it when they sync.')
    d.lock(a)
    a.type('Passphrase', d.PASSPHRASE)
    a.click('Unlock')
    a.wait_error('Wrong passphrase.')
    d.unlock(a, d.NEW_PASSPHRASE)
    step('change passphrase: the new one unlocks and the old one is refused')

    # --- Forgot passphrase ---------------------------------------------------------
    d.lock(a)
    a.click('Forgot passphrase?')
    a.find('label', 'Forgot passphrase')
    a.type('Recovery key', recovery_key)
    a.type('New passphrase', d.PASSPHRASE)
    logind.emit('lock')
    a.find('label', 'Unlock Keyshoal')
    a.click('Forgot passphrase?')
    a.find('label', 'Forgot passphrase')
    assert a.field_text('Recovery key') == '' and a.field_text('New passphrase') == '', \
        'the recovery form kept the key after a lock'
    step('a session lock while locked clears a typed recovery key')
    # Change a character in the middle; the last one also carries padding bits.
    typo = groups.copy()
    typo[7] = ('0' if typo[7][0] != '0' else '1') + typo[7][1:]
    a.type('Recovery key', '-'.join(typo[i] for i in range(1, 15)))
    a.type('New passphrase', d.PASSPHRASE)
    a.type('Confirm new passphrase', d.PASSPHRASE)
    a.click('Set new passphrase')
    a.wait_error()
    a.type('Recovery key', recovery_key)
    a.screenshot('14-forgot-passphrase', redact=a.all('text', 'Recovery key'))
    a.click('Set new passphrase')
    a.find('toggle button', 'Main menu')
    a.select_row('Demo login edited')
    d.lock(a)
    d.unlock(a, d.PASSPHRASE)
    step('forgot passphrase: a mistyped key is refused; the recovery key sets a new passphrase on the same vault')

    # --- Emergency Kit again, printed to PDF ------------------------------------------
    a.menu('Show Emergency Kit')
    a.find('label', 'Your Emergency Kit')
    assert d.read_kit(a) == groups, 'the kit shown again differs'
    d.open_print_dialog(a)
    pdf = d.print_to_file(a)
    text = subprocess.run(['pdftotext', str(pdf), '-'], capture_output=True, text=True, check=True).stdout
    assert 'Keyshoal Emergency Kit' in text and 'Personal vault' in text
    assert all(group in text for group in groups.values()), 'the PDF lacks the recovery key'
    pdf.unlink()
    a.click('Done')
    a.find('toggle button', 'Main menu')
    assert 'keep that file offline' in ' '.join(text.split())
    step('Show Emergency Kit again, and print it with the print dialog’s Print to File as a PDF')

    # --- Devices -------------------------------------------------------------------------
    a.menu('Devices')
    a.find('label', 'Add a device')
    a.click('Show setup QR')
    qr = a.find('image', 'Setup QR code')
    a.screenshot('15-devices', redact=[qr])
    a.click('Copy setup code')
    a.find('label', 'Setup code copied · clears in 30 s')
    code = until(lambda: d.clipboard(a), 'the clipboard is empty')
    assert code.startswith('keyshoal-v3:'), 'no setup code on the clipboard'
    a.click('Pause sync')
    a.find('button', 'Resume sync')
    until(lambda: d.sync_status(a).startswith('Sync paused'), 'pause did not show')
    a.click('Resume sync')
    a.find('button', 'Pause sync')
    a.click('Close')
    a.gone('label', 'Add a device')
    step('Devices: show the setup QR, copy the setup code, pause and resume sync')

    # --- Chrome ----------------------------------------------------------------------------
    a.menu('Chrome…')
    a.find('label', 'Keyshoal helper')
    if Path('/etc/opt/chrome/native-messaging-hosts/com.keyshoal.desktop.json').exists():
        a.find('label', 'Installed for Google Chrome and Chromium')
    else:
        a.find('label', contains='Not installed')
    a.find('label', 'Chrome hasn’t connected since Keyshoal started')
    a.find('label', 'Add the extension')
    a.find('label', '/usr/lib/keyshoal/chrome/extension')
    a.screenshot('15b-chrome')
    a.click('Copy folder path')
    a.find('label', 'Folder path copied')
    until(lambda: d.clipboard(a) == '/usr/lib/keyshoal/chrome/extension', 'the folder path was not copied')
    a.click('Close')
    a.gone('label', 'Keyshoal helper')
    step('Chrome: the helper the package registered, no connection yet, the steps, copy the folder path')

    # --- Your identity ---------------------------------------------------------------------
    a.menu('Your identity…')
    a.find('button', 'Save')
    a.type('Email', 'not an email')
    a.click('Save')
    a.wait_error('Enter an email address like name@example.com, or leave it empty.')
    a.type('First name', 'Sam')
    a.type('Last name', 'Rivera')
    a.type('Email', 'sam@example.test')
    a.screenshot('15c-identity')
    a.click('Save')
    a.find('label', 'Identity saved.')
    assert d.identity(a) == ['Sam', 'Rivera', 'sam@example.test'], 'the identity was not saved'
    a.click('Add login')
    a.find('label', 'New login')
    a.find('button', 'Use sam@example.test')
    a.screenshot('15d-new-login-offers-email')
    a.click('Use sam@example.test')
    until(lambda: a.field_text('Username') == 'sam@example.test', 'Use sam@example.test did not fill the username')
    until(lambda: not any(d.showing(n) for n in a.all('button', 'Use sam@example.test')), 'the email button stayed after use')
    a.click('Cancel')
    a.gone('label', 'New login')
    step('Your identity: an invalid email is refused, the identity is saved, and a new login can use its email')

    # --- Rotate recovery key ---------------------------------------------------------------
    a.menu('Rotate recovery key…')
    a.find('label', 'Rotate recovery key?')
    a.type('Passphrase', d.PASSPHRASE, role='password text')
    a.screenshot('16-rotate-confirm')
    a.click('Rotate recovery key')
    a.find('label', 'Your new Emergency Kit')
    new_groups = d.read_kit(a)
    assert new_groups != groups, 'rotation kept the recovery key'
    a.screenshot('17-rotated-kit', redact=d.kit_secrets(a))
    a.click('Continue')
    d.pass_check(a, new_groups)
    a.find('label', 'New recovery key in use. Moved 1 login into the new vault. Other devices must delete their vault and join again.')
    a.select_row('Demo login edited')
    assert d.identity(a) == ['Sam', 'Rivera', 'sam@example.test'], 'rotation lost the identity'
    d.lock(a)
    a.click('Forgot passphrase?')
    a.type('Recovery key', recovery_key)
    a.type('New passphrase', d.NEW_PASSPHRASE)
    a.type('Confirm new passphrase', d.NEW_PASSPHRASE)
    a.click('Set new passphrase')
    a.wait_error('Wrong recovery key.')
    a.click('Back')
    d.unlock(a)
    step('rotate recovery key: a new kit and check, logins and identity kept, the old key no longer works')

    # --- Narrow window: one column ------------------------------------------------------------
    # This app finds its session through GetUser(uid) and the user's Display,
    # as when GetSession("auto") fails outside a session.
    d.lock(a)
    logind.set_auto_session(False)
    narrow = App('narrow', folder=folder / 'narrow', size='420x760', env={'KEYSHOAL_IDLE_LOCK_SECONDS': '0'})
    logind.set_auto_session(True)
    apps.append(narrow)
    d.create_vault(narrow)
    d.add_login(narrow, 'Narrow login', '', 'phone-size')
    narrow.find('heading', 'Narrow login')
    narrow.screenshot('18-narrow-detail')
    narrow.click('Back')
    narrow.find('toggle button', 'Main menu')
    narrow.screenshot('19-narrow-list')
    step('a narrow window folds the split view into one column with a Back button')
    logind.emit('locked', True)
    narrow.find('label', 'Unlock Keyshoal')
    step('LockedHint on the session found through GetUser → Display locks the vault')
    narrow.close()
    apps.remove(narrow)
    d.unlock(a)

    # --- Inactivity lock and the real print dialog ---------------------------------------
    idle = App('idle', folder=folder / 'idle', env={'KEYSHOAL_IDLE_LOCK_SECONDS': '12'})
    apps.append(idle)
    # A lock on the kit page, before the save check: the vault exists but
    # the kit was never confirmed. The next unlock shows it again.
    idle.click('Create a new vault')
    idle.type('Passphrase', d.PASSPHRASE)
    idle.type('Confirm passphrase', d.PASSPHRASE)
    idle.click('Create vault')
    idle.find('label', 'Your Emergency Kit')
    logind.emit('lock')
    idle.find('label', 'Unlock Keyshoal')
    a.find('label', 'Unlock Keyshoal')  # The main app shares the session.
    idle.type('Passphrase', d.PASSPHRASE)
    idle.click('Unlock')
    idle.find('label', 'Your Emergency Kit')
    idle_groups = d.read_kit(idle)
    idle.click('Continue')
    d.pass_check(idle, idle_groups)
    d.lock(idle)
    d.unlock(idle)
    assert not idle.has('label', 'Your Emergency Kit'), 'a confirmed kit came back'
    step('a kit a lock interrupted comes back with its save check at the next unlock, and only until it passes')
    d.unlock(a)
    idle.menu('Show Emergency Kit')
    d.open_print_dialog(idle)
    idle.find('label', 'Print to File', timeout=30)
    idle.screenshot('20-print-dialog', redact=d.kit_secrets(idle), whole_screen=True)
    # A lock closes the print dialog, so it can't print the key afterwards.
    logind.emit('lock')
    idle.find('label', 'Unlock Keyshoal')
    until(lambda: not idle.has('dialog', 'Print'), 'the print dialog survived the lock')
    assert not list(Path(idle.folder).glob('*.pdf')), 'something was printed'
    step('locking closes an open print dialog of the Emergency Kit')
    # The main app shares the session, so it locked too.
    a.find('label', 'Unlock Keyshoal')
    d.unlock(a)
    d.unlock(idle)
    started = time.monotonic()
    idle.find('label', 'Unlock Keyshoal', timeout=40)
    waited = time.monotonic() - started
    assert waited > 5, f'locked after only {waited:.0f} s'
    idle.screenshot('21-locked-when-idle')
    idle.close()
    apps.remove(idle)
    step('the print dialog offers Print to File; the inactivity timer locks the vault')

    # --- Delete vault ------------------------------------------------------------------------
    d.lock(a)
    a.click('Delete vault from this computer…')
    a.find('label', 'Delete vault from this computer?')
    delete = a.find('button', 'Delete vault')
    if delete.get_state_set().contains(d.Atspi.StateType.SENSITIVE):
        raise Failure('Delete vault is enabled before typing delete')
    a.type('Type delete to confirm', 'delete')
    a.screenshot('22-delete-vault-confirm')
    a.click('Delete vault')
    a.find('label', 'Welcome to Keyshoal')
    assert sorted(p.name for p in data.iterdir()) == ['vault-lock.ini'], 'only device preferences should remain'
    a.restart()
    a.find('label', 'Welcome to Keyshoal')
    step('delete vault needs the typed confirmation, removes both files, and the app starts fresh')


if __name__ == '__main__':
    try:
        main()
    except Failure as error:
        print('not ok -', error, file=sys.stderr)
        sys.exit(1)
