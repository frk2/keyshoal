import { app, BrowserWindow, clipboard, ipcMain, powerMonitor, session } from 'electron';
import { randomBytes } from 'node:crypto';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import QRCode from 'qrcode';
import { generatePassword, isId } from '@keyshoal/vault';
import { Replica, vaultIdOf } from '@keyshoal/vault/replica';
import { KEYRING_BYTES, keyringVaultId } from '@keyshoal/vault';
import { decodeSetup, encodeSetup, MAX_JOURNAL } from '@keyshoal/vault/protocol';
import { privateDirectory, readPrivate, removePrivate, renamePrivate, writePrivate } from './files.js';
import { PeerNetwork } from './sync.js';
import { answerNative, startBridge } from './bridge.js';
import { checkWindowsVault, startWindowsBridge, windowsDataDirectory } from './windows.js';

const ROOT = path.dirname(fileURLToPath(import.meta.url));
const PAGE = path.join(ROOT, 'index.html');
const windows = process.platform === 'win32';
const windowsHost = windows ? path.join(
  app.isPackaged ? path.join(path.dirname(app.getPath('exe')), 'chrome') : path.dirname(ROOT),
  'keyshoal-chrome-host.exe'
) : null;
const LOCK_MS = 5 * 60 * 1000;
let dir, vaultFile, keyFile, pendingKeyFile, win, hub, bridge, active, securityKey, unlockPending, clipboardValue, clipboardTimer, lockTimer;
let generation = 0;
let bridgeReady = false;
let bridgeError = '';

function sendChanged() {
  if (win && !win.isDestroyed() && !win.webContents.isDestroyed()) win.webContents.send('vault:changed');
}
function clearClipboard() {
  clearTimeout(clipboardTimer);
  if (clipboardValue !== undefined && clipboard.readText() === clipboardValue) clipboard.clear();
  clipboardValue = undefined;
}
function writeClipboard(value) {
  clearClipboard();
  clipboardValue = value;
  clipboard.writeText(value);
  clipboardTimer = setTimeout(clearClipboard, 30_000);
}
function lock() {
  generation++;
  clearTimeout(lockTimer);
  hub?.stop();
  active?.close();
  active = undefined;
  securityKey = undefined;
  clearClipboard();
  sendChanged();
}
function touch() {
  clearTimeout(lockTimer);
  if (active) lockTimer = setTimeout(lock, LOCK_MS);
}
function vault() {
  if (!active) throw new Error('Unlock your vault first.');
  return active;
}
function commit(bytes) {
  writePrivate(vaultFile, bytes);
  vault().replace(bytes);
  sendChanged();
}
// Recovery writes the new vault's key file to a pending name first, then the
// new vault, then moves the key file into place. If Keyshoal stops between
// those steps, the pending file is kept only when it matches the vault.
function readKeyring(bytes = readPrivate(vaultFile, MAX_JOURNAL)) {
  const pending = readPrivate(pendingKeyFile, KEYRING_BYTES);
  if (pending) {
    let matches = false;
    try { matches = Boolean(bytes) && keyringVaultId(pending) === vaultIdOf(bytes); } catch { /* damaged */ }
    if (matches) renamePrivate(pendingKeyFile, keyFile);
    else removePrivate(pendingKeyFile);
  }
  const keyring = readPrivate(keyFile, KEYRING_BYTES);
  if (!keyring || !bytes) return undefined;
  try { return keyringVaultId(keyring) === vaultIdOf(bytes) ? keyring : undefined; }
  catch { return undefined; }
}
function status() {
  const bytes = active ? undefined : readPrivate(vaultFile, MAX_JOURNAL);
  return {
    state: active ? 'open' : bytes ? 'locked' : 'new',
    keyring: active ? true : Boolean(bytes && readKeyring(bytes)),
    catalogue: active ? active.catalogue() : [],
    sync: hub.status(), bridgeReady, bridgeError
  };
}
async function access(mode, input, secret, extra) {
  if (active || unlockPending) throw new Error('A vault is already open or unlocking.');
  unlockPending = true;
  const start = generation;
  let next, key = secret, keyring, moved;
  try {
    const bytes = readPrivate(vaultFile, MAX_JOURNAL);
    if (mode === 'create') {
      if (bytes) throw new Error('A vault already exists.');
      const result = await Replica.create(input, randomBytes);
      next = result.vault;
      key = result.securityKey;
      keyring = await next.sealKeyring(input, key, true);
    } else if (mode === 'join') {
      if (bytes) throw new Error('A vault already exists on this device.');
      const setup = decodeSetup(secret);
      key = setup.key;
      next = await Replica.join(setup.bootstrap, input, key, randomBytes);
      keyring = await next.sealKeyring(input, key);
    } else if (mode === 'recover') {
      if (!bytes) throw new Error('There is no vault on this device to recover.');
      const existing = readKeyring(bytes);
      if (!existing) throw new Error('This device has no key file for the vault. Unlock it once with the passphrase and security key.');
      if (input !== extra) throw new Error('The passphrases don’t match.');
      const result = await Replica.recover(bytes, existing, secret, input, randomBytes);
      next = result.vault;
      key = result.securityKey;
      moved = result.moved;
      keyring = await next.sealKeyring(input, key, true);
    } else {
      if (!bytes) throw new Error('Create a vault first.');
      if (windows) checkWindowsVault(windowsHost, vaultFile);
      const existing = readKeyring(bytes);
      if (existing) ({ vault: next, securityKey: key } = await Replica.unlockWithPassphrase(bytes, existing, input, randomBytes));
      else {
        // A vault from an earlier version, or restored without its key file:
        // both secrets once, then this device remembers them in a key file.
        next = await Replica.unlock(bytes, input, key, randomBytes);
        keyring = await next.sealKeyring(input, key);
      }
    }
    if (start !== generation) throw new Error('Unlock cancelled.');
    if (mode === 'recover') {
      writePrivate(pendingKeyFile, keyring);
      writePrivate(vaultFile, next.bytes());
      renamePrivate(pendingKeyFile, keyFile);
    } else {
      if (mode !== 'unlock' || bytes.subarray(0, 8).toString('ascii') !== 'KSREPL02') writePrivate(vaultFile, next.bytes());
      if (keyring) writePrivate(keyFile, keyring);
    }
    active = next;
    securityKey = key;
    touch();
    void hub.start();
    return ['create', 'recover'].includes(mode) ? { securityKey: key, recovered: mode === 'recover', moved } : {};
  } catch (error) {
    next?.close();
    throw error;
  } finally {
    unlockPending = false;
  }
}
// Deletes this device's vault and key file. Other replicas keep their copies.
function deleteVault(confirmation) {
  if (confirmation !== 'delete') throw new Error('Type delete to confirm.');
  if (unlockPending) throw new Error('Wait for the vault to finish unlocking.');
  lock();
  for (const file of [pendingKeyFile, keyFile, vaultFile]) removePrivate(file);
  sendChanged();
}
const trustedId = id => {
  if (!isId(id)) throw new Error('Invalid login or device.');
  return id;
};

function checkEdit(id, stamp) {
  if (vault().recordStamp(trustedId(id)) !== stamp) {
    throw new Error('This login changed during sync. Reopen it before editing or deleting.');
  }
}

const handlers = {
  status,
  create: pass => access('create', pass),
  unlock: (pass, key) => access('unlock', pass, key),
  join: (pass, setup) => access('join', pass, setup),
  recover: (key, pass, confirm) => access('recover', pass, key, confirm),
  deleteVault,
  lock,
  activity: () => touch(),
  reveal: (id, version) => vault().reveal(trustedId(id), version),
  variants: id => vault().variants(trustedId(id)),
  resolve: (id, version, stamp) => {
    commit(vault().resolve(trustedId(id), version, stamp));
    hub.changed();
  },
  recovery: () => { vault(); return securityKey; },
  copy: id => {
    writeClipboard(vault().reveal(trustedId(id)));
  },
  generate: () => { vault(); return generatePassword(randomBytes); },
  save: (fields, id, stamp) => {
    if (id !== undefined) checkEdit(id, stamp);
    const next = vault().withLogin(fields, id === undefined ? undefined : trustedId(id));
    commit(next.bytes);
    hub.changed();
    return next.id;
  },
  remove: (id, stamp) => { checkEdit(id, stamp); commit(vault().withoutLogin(id)); hub.changed(); },
  startSync: () => hub.start(),
  stopSync: () => hub.stop(),
  syncNow: () => hub.syncNow(),
  copySetup: () => writeClipboard(encodeSetup(securityKey, vault().bootstrap())),
  invite: async () => {
    const time = generation;
    const image = await QRCode.toDataURL(encodeSetup(securityKey, vault().bootstrap()), {
      errorCorrectionLevel: 'M', width: 360, margin: 4
    });
    if (time !== generation) throw new Error('Setup was cancelled.');
    return { image, expires: Date.now() + 90_000 };
  }
};

function window() {
  win = new BrowserWindow({
    width: 1040, height: 750, minWidth: 400, minHeight: 540, backgroundColor: '#f6f5ee',
    show: false, autoHideMenuBar: true, title: 'Keyshoal',
    webPreferences: {
      preload: path.join(ROOT, 'preload.cjs'),
      sandbox: true, contextIsolation: true, nodeIntegration: false, devTools: false,
      webSecurity: true, webviewTag: false, spellcheck: false
    }
  });
  win.removeMenu();
  win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  win.webContents.on('will-navigate', event => event.preventDefault());
  win.webContents.on('will-frame-navigate', event => event.preventDefault());
  win.webContents.on('will-attach-webview', event => event.preventDefault());
  win.webContents.on('render-process-gone', lock);
  win.on('close', lock);
  win.once('ready-to-show', () => win.show());
  win.loadFile(PAGE);
}

function open() {
  if (!windows) process.umask(0o077);
  dir = windows ? windowsDataDirectory(windowsHost) : privateDirectory(path.join(app.getPath('appData'), 'keyshoal'));
  vaultFile = path.join(dir, 'logins.vault');
  keyFile = path.join(dir, 'logins.keys');
  pendingKeyFile = path.join(dir, 'logins.keys.pending');
  app.setPath('userData', privateDirectory(path.join(dir, 'desktop')));
  if (!app.requestSingleInstanceLock()) return app.quit();
  app.on('second-instance', () => { if (win && !win.isDestroyed()) win.show(); });
  app.whenReady().then(async () => {
    session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
    session.defaultSession.setPermissionCheckHandler(() => false);
    session.defaultSession.on('will-download', event => event.preventDefault());
    session.defaultSession.webRequest.onBeforeRequest(({ url }, done) =>
      done({ cancel: !url.startsWith('file:') && !url.startsWith('data:') }));
    hub = new PeerNetwork(() => active, commit, sendChanged);
    try {
      const respond = request => answerNative(active, request);
      bridge = windows ? await startWindowsBridge(windowsHost, respond) : await startBridge(process.env.XDG_RUNTIME_DIR, respond);
      bridgeReady = Boolean(bridge);
      bridge?.onClose?.(() => {
        bridgeReady = false;
        bridgeError = 'The Windows Chrome bridge stopped. Restart Keyshoal to reconnect.';
        sendChanged();
      });
    } catch {
      bridgeError = 'Could not start the per-user Chrome bridge.';
    }
    ipcMain.handle('vault:call', async (event, action, ...args) => {
      if (!win || win.isDestroyed() || event.sender !== win.webContents ||
          event.senderFrame !== win.webContents.mainFrame || event.senderFrame.url !== pathToFileURL(PAGE).href ||
          typeof action !== 'string' || !Object.hasOwn(handlers, action)) return { error: 'Request denied.' };
      try {
        if (!['status', 'activity'].includes(action)) touch();
        return { result: await handlers[action](...args) };
      } catch (error) {
        return { error: error.code ? 'The operation could not access local storage or networking.' : error.message };
      }
    });
    for (const event of ['suspend', 'lock-screen']) powerMonitor.on(event, lock);
    window();
  }).catch(() => {
    process.stderr.write('Keyshoal could not initialize the private vault directory.\n');
    app.exit(1);
  });
}
app.enableSandbox();
app.on('before-quit', () => { lock(); bridge?.close(); });
app.on('window-all-closed', () => app.quit());
try { open(); }
catch {
  process.stderr.write('Keyshoal could not initialize the private vault directory.\n');
  app.exit(1);
}
