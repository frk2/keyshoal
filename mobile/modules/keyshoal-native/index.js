// The small async API the app uses over the Rust core (keyshoal-ffi).
// Errors carry `code` (WRONG_PASSPHRASE, WRONG_RECOVERY_KEY, INPUT, LOCKED, …)
// and a message that can be shown as it is.
import { requireNativeModule } from 'expo-modules-core';

const module = requireNativeModule('KeyshoalNative');

// Expo wraps native errors as "Call to function … has been rejected. → Caused
// by: <message>". Keep only the core's message, which is written for people.
function clean(error) {
  const text = String(error?.message ?? '');
  const at = text.lastIndexOf('Caused by: ');
  if (at >= 0) error.message = text.slice(at + 'Caused by: '.length).trim();
  return error;
}
const native = new Proxy(module, {
  get(target, name) {
    const value = target[name];
    if (typeof value !== 'function') return value;
    return (...args) => {
      const result = value.apply(target, args);
      return result && typeof result.then === 'function' ? result.catch(error => { throw clean(error); }) : result;
    };
  },
});

export const coreVersion = () => native.coreVersion();
export const allowsScreenshots = () => native.allowsScreenshots();
export const lockSettings = () => native.lockSettings();
export const setLockSetting = (name, enabled) => native.setLockSetting(name, enabled);
/** 'noVault' | 'locked' | 'unlocked' */
export const state = () => native.state();

export const create = (passphrase, vaultName) => native.create(passphrase, vaultName);
export const unlock = passphrase => native.unlock(passphrase);
export const join = (setupCode, passphrase) => native.join(setupCode, passphrase);
export const recover = (recoveryKey, newPassphrase) => native.recover(recoveryKey, newPassphrase);
export const lock = () => native.lock();
/** While true, going to the background stops sync but doesn't lock (for print and share sheets). */
export const holdLock = hold => native.holdLock(hold);
export const deleteVault = () => native.deleteVault();
export const changePassphrase = (current, next) => native.changePassphrase(current, next);
export const rotateRecoveryKey = passphrase => native.rotateRecoveryKey(passphrase);

export const emergencyKit = () => native.emergencyKit();
/** True when a new kit's save check hasn't passed yet (create or rotate, then a lock). */
export const kitPending = () => native.kitPending();
export const kitChecked = () => native.kitChecked();
export const kitCheckPositions = () => native.kitCheckPositions();
export const checkKitGroups = (positions, typed) => native.checkKitGroups(positions, typed);
export const setupCode = () => native.setupCode();
export const checkSetupCode = code => native.checkSetupCode(code);
export const checkRecoveryKey = text => native.checkRecoveryKey(text);
export const passphraseStatus = () => native.passphraseStatus();

export const list = () => native.list();
export const search = query => native.search(query);
export const versions = id => native.versions(id);
export const reveal = (id, version = null) => native.reveal(id, version);
export const passwordHistoryDates = (id, version) => native.passwordHistoryDates(id, version);
export const previousPassword = (id, version, index) => native.previousPassword(id, version, index);
export const save = (login, id = null) => native.save(login, id);
/** The owner's name and email: { givenName, familyName, email }, each possibly empty. */
export const identity = () => native.identity();
export const setIdentity = me => native.setIdentity(me);
export const deleteLogin = id => native.deleteLogin(id);
export const resolveConflict = (id, version, stamp) => native.resolveConflict(id, version, stamp);
export const generatePassword = (length = 24) => native.generatePassword(length);

export const syncStart = () => native.syncStart();
export const syncStop = () => native.syncStop();
export const syncNow = () => native.syncNow();
/** { mode: paused|stopped|offline|synced|pending|unavailable, peers, matched, lastSyncMs, revision, running, neighbors } */
export const syncStatus = () => native.syncStatus();

/** Called when the native side locks, including from enabled device triggers. */
export const addLockListener = listener => module.addListener('onLock', listener);

export const copy = text => native.copy(text);
/** Writes base64 data to a file in the app's cache (for sharing) and returns its file:// URI. */
export const writeCacheFile = (name, base64) => native.writeCacheFile(name, base64);
export const removeCacheFile = uri => native.removeCacheFile(uri);
/** Deletes every kit PDF the app wrote to its cache. */
export const removeKitFiles = () => native.removeKitFiles();
