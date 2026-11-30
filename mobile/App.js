import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, KeyboardAvoidingView, Platform, StyleSheet, Switch, Text, TextInput, useColorScheme, View } from 'react-native';
import { SafeAreaProvider } from 'react-native-safe-area-context';
import { StatusBar } from 'expo-status-bar';
import { CameraView, useCameraPermissions } from 'expo-camera';
import { enableAppSwitcherProtectionAsync, usePreventScreenCapture } from 'expo-screen-capture';
import * as Keyshoal from './modules/keyshoal-native';
import {
  AppBar, Banner, Body, Button, Chip, Field, IconButton, NavBar, Page, Row, Secret, Section, Theme, Title, Toast, useTheme,
} from './src/components';
import { android, mono, palette } from './src/theme';
import { Qr } from './src/qr';
import { kitDate, printKit, shareKitPdf } from './src/kit';
import { PasswordHistory } from './src/password-history';

const IDLE_LOCK_MS = 60 * 60_000;
const REVEAL_MS = 20_000;
const SETUP_QR_MS = 90_000;
const MIN_PASSPHRASE = 10;
const blankLogin = () => ({ title: '', origin: '', username: '', password: '' });
const message = error => error?.message || 'Keyshoal could not finish.';

export default function App() {
  const scheme = useColorScheme();
  const colors = useMemo(() => palette(scheme), [scheme]);
  const allowCapture = useMemo(() => { try { return Keyshoal.allowsScreenshots(); } catch { return false; } }, []);
  return <SafeAreaProvider>
    <Theme.Provider value={colors}>
      <StatusBar style={scheme === 'dark' ? 'light' : 'dark'} />
      {!allowCapture && <ScreenProtection />}
      <Vault />
    </Theme.Provider>
  </SafeAreaProvider>;
}

function ScreenProtection() {
  usePreventScreenCapture('keyshoal');
  useEffect(() => { enableAppSwitcherProtectionAsync().catch(() => {}); }, []);
  return null;
}

/** Runs one action at a time, drops results that arrive after a lock, and reports errors. */
function useRunner(generation) {
  const [busy, setBusy] = useState(null);
  const [error, setError] = useState('');
  const pending = useRef(false);
  const run = useCallback(async (name, work) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(name);
    setError('');
    const version = generation.current;
    const live = () => { if (version !== generation.current) throw Object.assign(new Error('Locked.'), { code: 'STALE' }); };
    try { await work(live); }
    catch (failure) {
      // A lock came while this ran. If the core finished an unlock, create or
      // recover meanwhile, lock it again so it matches the screen.
      if (failure?.code === 'STALE') Keyshoal.lock().catch(() => {});
      // LOCKED: a lock cancelled the call (the core drops a KDF's result when
      // a lock lands during it). The lock itself clears the screen; no error.
      else if (failure?.code !== 'LOCKED' && version === generation.current) setError(message(failure));
    }
    finally { pending.current = false; setBusy(null); }
  }, [generation]);
  return { busy, error, setError, run };
}

function Vault() {
  const c = useTheme();
  const generation = useRef(0);
  const idle = useRef(null);
  const toastTimer = useRef(null);
  const { busy, error, setError, run } = useRunner(generation);
  const [phase, setPhase] = useState('loading'); // loading | noVault | locked | unlocked
  const [route, setRoute] = useState(null);       // a screen over the phase's main screen
  const [tab, setTab] = useState('logins');
  const [kit, setKit] = useState(null);           // { kit, flow: 'setup' | 'view', note }
  const [toast, setToast] = useState('');
  const [logins, setLogins] = useState([]);
  const [sync, setSync] = useState(null);
  const [paused, setPaused] = useState(false);
  const [lockSettings, setLockSettings] = useState(Keyshoal.lockSettings);
  const [selected, setSelected] = useState(null);
  // Bumped on every lock: the locked and setup screens remount, which drops
  // anything typed into them (recovery key, setup code, passphrases).
  const [epoch, setEpoch] = useState(0);
  const revision = useRef(-1);
  const external = useRef(null);
  const lastActive = useRef(0);
  const lockSettingsRef = useRef(lockSettings);
  const pausedRef = useRef(false);
  pausedRef.current = paused;
  const phaseRef = useRef(phase);
  phaseRef.current = phase;

  const notify = useCallback(text => {
    clearTimeout(toastTimer.current);
    setToast(text);
    toastTimer.current = setTimeout(() => setToast(''), 3500);
  }, []);

  const refresh = useCallback(async () => {
    const list = await Keyshoal.list();
    setLogins(list);
    return list;
  }, []);

  const reset = useCallback(() => {
    generation.current++;
    setEpoch(value => value + 1);
    clearTimeout(idle.current);
    lastActive.current = 0;
    setRoute(null);
    setKit(null);
    setSelected(null);
    setLogins([]);
    setSync(null);
    setTab('logins');
    setError('');
    revision.current = -1;
  }, [setError]);

  const lock = useCallback(() => {
    reset();
    setPhase(current => (current === 'unlocked' ? 'locked' : current));
    Keyshoal.lock().catch(() => {});
  }, [reset]);

  // JS timers pause when suspended, so recheck the deadline on foreground.
  const armIdle = useCallback(() => {
    clearTimeout(idle.current);
    if (!lockSettingsRef.current.inactivity || !lastActive.current) return false;
    const remaining = IDLE_LOCK_MS - (Date.now() - lastActive.current);
    if (remaining <= 0) {
      lock();
      return true;
    }
    idle.current = setTimeout(lock, remaining);
    return false;
  }, [lock]);

  const touch = useCallback(() => {
    lastActive.current = Date.now();
    armIdle();
  }, [armIdle]);

  const updateLockSetting = (name, enabled) => {
    Keyshoal.setLockSetting(name, enabled);
    const next = { ...lockSettingsRef.current, [name]: enabled };
    lockSettingsRef.current = next;
    setLockSettings(next);
    touch();
  };

  // Print and share sheets put the app in the background; keep the vault
  // unlocked for them (sync still stops) until the app is back in front, or
  // lock if that took longer than the idle limit. On iOS they stay inside
  // the app, so nothing changes there. The screen turning off still locks,
  // and a lock closes the sheet (native side).
  const withExternal = useCallback(async work => {
    if (Platform.OS !== 'android') return work();
    external.current = Date.now();
    Keyshoal.holdLock(true);
    try { return await work(); }
    catch (failure) {
      external.current = null;
      Keyshoal.holdLock(false);
      throw failure;
    }
  }, []);

  const opened = useCallback(async () => {
    const version = generation.current;
    setPhase('unlocked');
    setRoute(null);
    setTab('logins');
    await refresh();
    touch();
    if (!paused) await Keyshoal.syncStart().catch(() => {});
    // A new kit whose save check a lock interrupted: show it again first.
    if (await Keyshoal.kitPending().catch(() => false)) {
      const kit = await Keyshoal.emergencyKit();
      if (version === generation.current) {
        setKit({ kit, flow: 'setup', note: 'Finish saving your Emergency Kit: Keyshoal locked before you checked it.' });
        setRoute('kit');
      }
    }
  }, [paused, refresh, touch]);

  useEffect(() => {
    Keyshoal.state().then(state => setPhase(state === 'unlocked' ? 'locked' : state), failure => {
      setError(message(failure));
      setPhase('noVault');
    });
    const change = AppState.addEventListener('change', next => {
      if (next === 'active') {
        const sheet = external.current;
        external.current = null;
        if (sheet) Keyshoal.removeKitFiles().catch(() => {});
        if (!armIdle() && phaseRef.current === 'unlocked') {
          // Native stops sync whenever the app goes into the background.
          // Check the vault before resuming, in case it locked off-screen.
          const version = generation.current;
          Keyshoal.state().then(state => {
            if (version !== generation.current) return;
            if (state !== 'unlocked') {
              reset();
              setPhase(state);
            } else if (!pausedRef.current && AppState.currentState === 'active') {
              Keyshoal.syncStart().catch(() => {});
            }
          }).catch(() => {});
        }
      }
    });
    // Clear every screen that may hold a secret after a native lock.
    const locked = Keyshoal.addLockListener(() => {
      reset();
      setPhase(current => (current === 'unlocked' ? 'locked' : current));
    });
    return () => { change.remove(); locked.remove(); };
  }, [armIdle, reset, setError]);

  // While unlocked: poll sync status, and reload the list when sync brought changes.
  useEffect(() => {
    if (phase !== 'unlocked') return undefined;
    let stopped = false;
    const version = generation.current;
    const poll = async () => {
      try {
        const status = await Keyshoal.syncStatus();
        if (stopped || version !== generation.current) return;
        setSync(status);
        if (status.revision !== revision.current) {
          revision.current = status.revision;
          await refresh();
        }
      } catch { /* locked meanwhile */ }
    };
    poll();
    const timer = setInterval(poll, 1500);
    return () => { stopped = true; clearInterval(timer); };
  }, [phase, refresh]);

  const showKit = (value, flow, note) => { setKit({ kit: value, flow, note }); setRoute('kit'); };

  let screen;
  if (phase === 'loading') {
    screen = <Page><Body muted>Opening Keyshoal…</Body></Page>;
  } else if (phase === 'noVault') {
    screen = <Welcome key={epoch} route={route} setRoute={setRoute} run={run} busy={busy} error={error} setError={setError}
      onCreated={value => { setPhase('unlocked'); showKit(value, 'setup'); refresh().catch(() => {}); touch(); if (!paused) Keyshoal.syncStart().catch(() => {}); }}
      onJoined={async () => { await opened(); notify('Joined. Your logins arrive with the first sync.'); }} />;
  } else if (phase === 'locked') {
    screen = <Locked key={epoch} route={route} setRoute={setRoute} run={run} busy={busy} error={error} setError={setError}
      onUnlocked={opened}
      onRecovered={async () => { await opened(); notify('Passphrase reset. Your other devices get it when they sync.'); }}
      onDeleted={() => { reset(); setPhase('noVault'); notify('This device’s vault was deleted.'); }} />;
  } else if (route === 'kit' && kit) {
    screen = <KitScreen kit={kit.kit} flow={kit.flow} note={kit.note} run={run} busy={busy} error={error} external={withExternal}
      onBack={kit.flow === 'view' ? () => setRoute(null) : null}
      onContinue={() => setRoute('check')} />;
  } else if (route === 'check' && kit) {
    screen = <CheckScreen kit={kit.kit} onShowKit={() => setRoute('kit')}
      onFinish={() => { Keyshoal.kitChecked().catch(() => {}); setRoute(null); setKit(null); setTab('logins'); notify('Emergency Kit checked.'); }} />;
  } else if (route === 'changePassphrase') {
    screen = <ChangePassphrase run={run} busy={busy} error={error} onBack={() => { setError(''); setRoute(null); }}
      onDone={() => { setRoute(null); notify('Passphrase changed. Your other devices get it when they sync.'); }} />;
  } else if (route === 'identity') {
    screen = <IdentityScreen run={run} busy={busy} error={error} onBack={() => { setError(''); setRoute(null); }}
      onDone={() => { setRoute(null); notify('Identity saved. It syncs to your other devices.'); }} />;
  } else if (route === 'rotate') {
    screen = <Rotate run={run} busy={busy} error={error} onBack={() => { setError(''); setRoute(null); }}
      onDone={async result => {
        await refresh();
        showKit(result.kit, 'setup', 'Moved ' + result.moved + (result.moved === 1 ? ' login' : ' logins') +
          ' into the new vault. Your other devices must delete their vault and join again.');
      }} />;
  } else if (route === 'editor') {
    screen = <Editor login={selected?.edit} run={run} busy={busy} error={error} setError={setError}
      onBack={() => { setError(''); setRoute(selected?.id ? 'detail' : null); }}
      onSaved={async id => { await refresh(); setSelected({ id }); setRoute('detail'); notify('Saved.'); }} />;
  } else if (route === 'detail' && selected) {
    const login = logins.find(item => item.id === selected.id);
    screen = !login ? <Page><AppBar title="Login" onBack={() => setRoute(null)} /><Body muted>This login was deleted.</Body></Page>
      : login.conflict
        ? <Conflict login={login} run={run} busy={busy} error={error} onBack={() => setRoute(null)}
          onResolved={async () => { await refresh(); notify('Version kept. It syncs to your other devices.'); }} />
        : <Detail login={login} run={run} busy={busy} error={error} notify={notify} onBack={() => { setError(''); setRoute(null); }}
          onEdit={password => { setSelected({ id: login.id, edit: { ...login, password } }); setRoute('editor'); }}
          onDeleted={async () => { await refresh(); setRoute(null); notify('Login deleted.'); }} />;
  } else {
    const conflicts = logins.filter(item => item.conflict).length;
    screen = <View style={{ flex: 1 }}>
      {tab === 'logins' && <Logins logins={logins} sync={sync} conflicts={conflicts} onLock={lock}
        onOpen={login => { setError(''); setSelected({ id: login.id }); setRoute('detail'); }}
        onNew={() => { setError(''); setSelected(null); setRoute('editor'); }} />}
      {tab === 'devices' && <Devices sync={sync} paused={paused} run={run} busy={busy} error={error} notify={notify} onLock={lock}
        onPause={async () => { setPaused(true); await Keyshoal.syncStop(); }}
        onResume={async () => { setPaused(false); await Keyshoal.syncStart(); }} />}
      {tab === 'settings' && <Settings run={run} busy={busy} error={error} onLock={lock} setRoute={setRoute}
        lockSettings={lockSettings} updateLockSetting={updateLockSetting} onShowKit={value => showKit(value, 'view')} />}
      <NavBar current={tab} onChange={next => { setError(''); setTab(next); }} tabs={[
        { key: 'logins', label: 'Logins', glyph: '⚿', badge: conflicts || null },
        { key: 'devices', label: 'Devices', glyph: '⇄' },
        { key: 'settings', label: 'Settings', glyph: '\u2699\uFE0E' },
      ]} />
    </View>;
  }

  return <View style={{ flex: 1, backgroundColor: android ? c.surface : c.groupedBackground }}
    onTouchStart={touch}>
    <KeyboardAvoidingView style={{ flex: 1 }} behavior={Platform.OS === 'ios' ? 'padding' : undefined}>
      {screen}
    </KeyboardAvoidingView>
    <Toast text={toast} />
  </View>;
}

// ---------------------------------------------------------------------------
// No vault: create or join

function Welcome({ route, setRoute, run, busy, error, setError, onCreated, onJoined }) {
  const [name, setName] = useState('Personal vault');
  const [pass, setPass] = useState('');
  const [confirm, setConfirm] = useState('');
  const [code, setCode] = useState('');
  const [scanning, setScanning] = useState(false);
  const back = () => { setError(''); setPass(''); setConfirm(''); setRoute(null); };
  const edit = set => value => { setError(''); set(value); };

  // The camera shows in place of the join form, and this component stays
  // mounted, so the scanned code lands in the form's state.
  if (route === 'join' && scanning) {
    return <ScanScreen purpose="setup" onCancel={() => setScanning(false)}
      onCode={value => { setScanning(false); edit(setCode)(value); }} />;
  }

  if (route === 'create') {
    const mismatch = confirm.length > 0 && confirm !== pass;
    return <>
      <AppBar title="Create a vault" onBack={back} />
      <Page testID="create-screen" footer={<Button testID="create-submit" label="Create vault" busy={busy === 'create'}
        disabled={pass.length < MIN_PASSPHRASE || pass !== confirm || !name.trim()}
        onPress={() => run('create', async live => {
          const kit = await Keyshoal.create(pass, name.trim());
          live();
          setPass(''); setConfirm('');
          onCreated(kit);
        })} />}>
        <Body muted>Choose a passphrase you can remember. You’ll type it to unlock Keyshoal on every device. Next you’ll save an Emergency Kit, the only way back if you forget it.</Body>
        <Banner text={error} />
        <Field testID="create-name" label="Vault name" value={name} onChangeText={setName} maxLength={64} />
        <Field testID="create-pass" label="Passphrase" secure value={pass} onChangeText={setPass} maxLength={1024}
          help={`At least ${MIN_PASSPHRASE} characters. A few unrelated words work well.`} />
        <Field testID="create-confirm" label="Confirm passphrase" secure value={confirm} onChangeText={setConfirm} maxLength={1024}
          error={mismatch ? 'The passphrases don’t match.' : ''} />
      </Page>
    </>;
  }
  if (route === 'join') {
    return <>
      <AppBar title="Join a vault" onBack={() => { setCode(''); back(); }} />
      <Page testID="join-screen" footer={<Button testID="join-submit" label="Join vault" busy={busy === 'join'}
        disabled={!code.trim() || pass.length === 0}
        onPress={() => run('join', async live => {
          await Keyshoal.checkSetupCode(code);
          await Keyshoal.join(code, pass);
          live();
          setPass(''); setCode('');
          await onJoined();
        })} />}>
        <Body muted>On a device that has your vault, open Devices and choose Show setup QR or Copy setup code. Then enter that vault’s passphrase here.</Body>
        <Banner text={error} />
        <Field testID="join-code" label="Setup code" secure value={code} onChangeText={edit(setCode)} maxLength={600} />
        <Button testID="join-scan" kind="tonal" label="Scan setup QR" onPress={() => setScanning(true)} />
        <Field testID="join-pass" label="Vault passphrase" secure value={pass} onChangeText={edit(setPass)} maxLength={1024} />
      </Page>
    </>;
  }
  return <>
    <AppBar title="" />
    <Page testID="welcome-screen">
      <Hero title="Welcome to Keyshoal" subtitle="A password vault that lives on your devices and syncs between them on your own Wi-Fi. No account, no cloud." />
      <Banner text={error} />
      <Button testID="welcome-create" label="Create a vault" onPress={() => { setError(''); setRoute('create'); }} />
      <Button testID="welcome-join" kind="tonal" label="Join with a setup code" onPress={() => { setError(''); setRoute('join'); }} />
      <Body muted style={{ textAlign: 'center' }}>Already use Keyshoal on another device? Join it to get the same vault here.</Body>
    </Page>
  </>;
}

function Hero({ title, subtitle }) {
  const c = useTheme();
  return <View style={{ alignItems: 'center', gap: 12, paddingTop: 24, paddingBottom: 8 }}>
    <View style={[st.logo, { backgroundColor: c.primaryContainer }]}>
      <Text style={{ fontSize: 28, fontWeight: '800', color: c.onPrimaryContainer }}>KS</Text>
    </View>
    <Title>{title}</Title>
    {!!subtitle && <Body muted style={{ textAlign: 'center' }}>{subtitle}</Body>}
  </View>;
}

// ---------------------------------------------------------------------------
// Locked: unlock, forgot passphrase, delete

function Locked({ route, setRoute, run, busy, error, setError, onUnlocked, onRecovered, onDeleted }) {
  const c = useTheme();
  const [pass, setPass] = useState('');
  const [key, setKey] = useState('');
  const [next, setNext] = useState('');
  const [confirm, setConfirm] = useState('');
  const [typed, setTyped] = useState('');
  const [scanning, setScanning] = useState(false);
  const back = () => { setError(''); setKey(''); setNext(''); setConfirm(''); setTyped(''); setRoute(null); };
  // An error describes the last attempt; editing starts a new one.
  const edit = set => value => { setError(''); set(value); };

  // As in Welcome: the camera replaces the form without unmounting it.
  if (route === 'forgot' && scanning) {
    return <ScanScreen purpose="recovery" onCancel={() => setScanning(false)}
      onCode={value => { setScanning(false); edit(setKey)(value); }} />;
  }

  if (route === 'forgot') {
    const mismatch = confirm.length > 0 && confirm !== next;
    return <>
      <AppBar title="Forgot passphrase" onBack={back} />
      <Page testID="forgot-screen" footer={<Button testID="forgot-submit" label="Set new passphrase" busy={busy === 'recover'}
        disabled={!key.trim() || next.length < MIN_PASSPHRASE || next !== confirm}
        onPress={() => run('recover', async live => {
          await Keyshoal.checkRecoveryKey(key);
          await Keyshoal.recover(key, next);
          live();
          setKey(''); setNext(''); setConfirm('');
          await onRecovered();
        })} />}>
        <Body muted>Type the recovery key from your Emergency Kit, or scan its QR. Then choose a new passphrase. It stays the same vault: your other devices don’t need to join again, and they get the new passphrase when they sync.</Body>
        <Banner text={error} />
        <Field testID="forgot-key" label="Recovery key" secure value={key} onChangeText={edit(setKey)} maxLength={200}
          autoCapitalize="characters" help="14 groups of 4 letters and digits. Dashes and spaces don’t matter." />
        <Button testID="forgot-scan" kind="tonal" label="Scan Emergency Kit QR" onPress={() => setScanning(true)} />
        <Field testID="forgot-pass" label="New passphrase" secure value={next} onChangeText={edit(setNext)} maxLength={1024}
          help={`At least ${MIN_PASSPHRASE} characters.`} />
        <Field testID="forgot-confirm" label="Confirm new passphrase" secure value={confirm} onChangeText={edit(setConfirm)} maxLength={1024}
          error={mismatch ? 'The passphrases don’t match.' : ''} />
      </Page>
    </>;
  }
  if (route === 'delete') {
    return <>
      <AppBar title="Delete vault" onBack={back} />
      <Page testID="delete-screen" footer={<Button testID="delete-submit" kind="danger" label="Delete vault from this device"
        busy={busy === 'delete'} disabled={typed.trim().toLowerCase() !== 'delete'}
        onPress={() => run('delete', async live => {
          await Keyshoal.deleteVault();
          live();
          setTyped('');
          onDeleted();
        })} />}>
        <Banner tone="warn" text="This removes the vault and its key file from this device. Your other devices keep their copies, and you can join one of them again with a setup code." />
        <Body muted>Without another device or your Emergency Kit and passphrase, the logins in this vault can’t be recovered.</Body>
        <Banner text={error} />
        <Field testID="delete-confirm" label="Type delete to confirm" value={typed} onChangeText={edit(setTyped)} maxLength={20} />
      </Page>
    </>;
  }
  return <>
    <AppBar title="" />
    <Page testID="unlock-screen">
      <Hero title="Unlock Keyshoal" subtitle="Your vault on this device" />
      <Banner text={error} testID="unlock-error" />
      <Field testID="unlock-pass" label="Passphrase" secure value={pass} onChangeText={edit(setPass)} maxLength={1024}
        returnKeyType="go" onSubmitEditing={() => pass && unlock()} />
      <Button testID="unlock-submit" label="Unlock" busy={busy === 'unlock'} disabled={!pass} onPress={unlock} />
      <View style={{ gap: 4 }}>
        <Button testID="unlock-forgot" kind="text" label="Forgot passphrase?" onPress={() => { setError(''); setPass(''); setRoute('forgot'); }} />
        <Button testID="unlock-delete" kind="dangerText" label="Delete vault…" onPress={() => { setError(''); setPass(''); setRoute('delete'); }} />
      </View>
    </Page>
  </>;

  function unlock() {
    const input = pass;
    run('unlock', async live => {
      try { await Keyshoal.unlock(input); }
      finally { setPass(''); }
      live();
      await onUnlocked();
    });
  }
}

// ---------------------------------------------------------------------------
// Camera

function ScanScreen({ purpose, onCancel, onCode }) {
  const [permission, requestPermission] = useCameraPermissions();
  const [error, setError] = useState('');
  const done = useRef(false);
  useEffect(() => { if (permission && !permission.granted && permission.canAskAgain) requestPermission(); }, [permission, requestPermission]);
  const check = purpose === 'setup' ? Keyshoal.checkSetupCode : Keyshoal.checkRecoveryKey;
  const title = purpose === 'setup' ? 'Scan setup QR' : 'Scan Emergency Kit QR';
  return <>
    <AppBar title={title} onBack={onCancel} />
    <Page testID="scan-screen">
      <Body muted>{purpose === 'setup' ? 'Show the setup QR from Devices on another unlocked device.' : 'Point the camera at the QR on your printed or saved Emergency Kit.'}</Body>
      <Banner text={error} />
      {permission?.granted
        ? <CameraView style={st.camera} barcodeScannerSettings={{ barcodeTypes: ['qr'] }} onBarcodeScanned={event => {
          if (done.current) return;
          const data = String(event.data ?? '');
          check(data).then(() => { if (!done.current) { done.current = true; onCode(data); } },
            () => setError(purpose === 'setup' ? 'That isn’t a Keyshoal setup QR.' : 'That isn’t a Keyshoal Emergency Kit QR.'));
        }} />
        : <Banner tone="info" text={permission && !permission.canAskAgain ? 'Allow camera access in Settings, or type the code instead.' : 'Keyshoal needs the camera to scan the QR.'} />}
      <Button kind="tonal" label="Type it instead" onPress={onCancel} />
    </Page>
  </>;
}

// ---------------------------------------------------------------------------
// Emergency Kit and the save check

function KitScreen({ kit, flow, note, run, busy, error, external, onBack, onContinue }) {
  const c = useTheme();
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const change = AppState.addEventListener('change', next => { if (next === 'background') setShown(false); });
    return () => change.remove();
  }, []);
  return <>
    <AppBar title="Emergency Kit" onBack={onBack} />
    <Page testID="kit-screen" footer={<>
      <Button testID="kit-pdf" label="Save or share PDF" busy={busy === 'pdf'} onPress={() => run('pdf', () => external(() => shareKitPdf(kit)))} />
      <Button testID="kit-print" kind="tonal" label="Print" busy={busy === 'print'} onPress={() => run('print', () => external(() => printKit(kit)))} />
      {flow === 'setup'
        ? <Button testID="kit-continue" kind="outlined" label="I saved it. Check my kit" onPress={onContinue} />
        : <Button testID="kit-done" kind="text" label="Done" onPress={onBack} />}
    </>}>
      {!!note && <Banner tone="info" text={note} />}
      <Body muted>{flow === 'setup'
        ? 'Save this kit as a PDF or print it, and keep it somewhere offline, apart from your devices. If you forget your passphrase, its recovery key is the only way back into your vault.'
        : 'Print or save your kit again. It holds the recovery key for the vault on this device.'}</Body>
      <Banner text={error} />
      <View testID="kit-sheet" style={[st.sheet, { backgroundColor: c.paper }]}>
        <View style={{ flexDirection: 'row', gap: 12, alignItems: 'flex-start' }}>
          <View style={{ flex: 1, gap: 2 }}>
            <Text style={[st.sheetTitle, { color: c.ink }]}>Keyshoal Emergency Kit</Text>
            <Text testID="kit-vault" style={{ color: '#55605b', fontSize: 13 }}>{kit.vaultName} · created {kitDate(kit.createdAtMs)}</Text>
          </View>
          {shown ? <Qr value={kit.qrPayload} size={84} testID="kit-qr" accessibilityLabel="Recovery key QR" />
            : <View style={[st.qrHidden]}><Text style={{ color: '#7a8580', fontSize: 11, textAlign: 'center' }}>QR hidden</Text></View>}
        </View>
        <Text style={{ color: c.ink, fontSize: 14, marginTop: 6 }}>Recovery key</Text>
        {/* On iOS the shown key is one accessibility element (VoiceOver reads it in order; UI tests copy it). */}
        <View testID="kit-key" style={st.keyBox} accessible={Platform.OS === 'ios' && shown}
          accessibilityLabel={shown ? kit.groups.join('-') : 'Recovery key hidden'}>
          {kit.groups.map((group, i) => <Text key={i} testID={shown ? 'kit-group-' + i : undefined}
            selectable={false} style={[st.group, { color: c.ink }]}>{shown ? group : '••••'}</Text>)}
        </View>
        <Button testID="kit-show-key" kind="text" label={shown ? 'Hide recovery key' : 'Show recovery key'} onPress={() => setShown(!shown)} />
        <Text style={{ color: '#55605b', fontSize: 12, lineHeight: 17 }}>The QR holds only the recovery key. Scan it on the Forgot passphrase screen.</Text>
      </View>
    </Page>
  </>;
}

function CheckScreen({ kit, flowTitle = 'New vault', onShowKit, onFinish }) {
  const [positions, setPositions] = useState(null);
  const [typed, setTyped] = useState(['', '']);
  const [matched, setMatched] = useState(false);
  const [error, setError] = useState('');
  const asked = useRef(null);
  useEffect(() => {
    if (asked.current) { setPositions(asked.current); return; }
    Keyshoal.kitCheckPositions().then(p => {
      const sorted = [...p].sort((a, b) => a - b);
      asked.current = sorted;
      setPositions(sorted);
    }, failure => setError(message(failure)));
  }, [kit]);
  useEffect(() => {
    if (!positions || typed.some(t => t.replace(/[\s-]/g, '').length !== 4)) { setMatched(false); return; }
    let current = true;
    Keyshoal.checkKitGroups(positions, typed.map(t => t.replace(/[\s-]/g, ''))).then(ok => current && setMatched(ok), () => current && setMatched(false));
    return () => { current = false; };
  }, [positions, typed]);
  const complete = positions && typed.every(t => t.replace(/[\s-]/g, '').length === 4);
  return <>
    <AppBar title={flowTitle} />
    <Page testID="check-screen" footer={<>
      <Button testID="check-finish" label="Finish" disabled={!matched} onPress={onFinish} />
      <Button testID="check-show-kit" kind="text" label="Show kit again" onPress={onShowKit} />
    </>}>
      <Title>Check your Emergency Kit</Title>
      <Body muted testID="check-prompt">{positions ? `Type groups ${positions[0] + 1} and ${positions[1] + 1} from your kit.` : ' '}</Body>
      <Banner text={error} />
      {positions && positions.map((position, i) => <View key={position} style={{ gap: 4 }}>
        <Field testID={'check-group-' + i} label={'Group ' + (position + 1)} value={typed[i]} maxLength={6}
          autoCapitalize="characters" style={[st.input4]}
          onChangeText={value => setTyped(previous => previous.map((t, j) => (j === i ? value.toUpperCase() : t)))} />
      </View>)}
      {complete && !matched && <Banner tone="warn" testID="check-mismatch" text="Those groups don’t match your kit. Check the kit and try again." />}
      {matched && <Banner tone="info" testID="check-matched" text="Both groups match. Keep your kit safe." />}
    </Page>
  </>;
}

// ---------------------------------------------------------------------------
// Unlocked: logins

function SyncChip({ sync, conflicts }) {
  if (!sync) return null;
  const people = n => n + (n === 1 ? ' device' : ' devices');
  const text = {
    paused: 'Locked', stopped: 'Sync paused', offline: 'Offline · saved on this device', unavailable: 'Nearby sync unavailable',
    synced: 'Synced · ' + people(sync.peers), pending: 'Syncing · ' + people(sync.peers),
  }[sync.mode] ?? 'Offline';
  const tone = sync.mode === 'synced' ? 'ok' : sync.mode === 'unavailable' ? 'error' : sync.mode === 'pending' ? 'warn' : 'neutral';
  return <View style={{ flexDirection: 'row', gap: 8, flexWrap: 'wrap' }}>
    <Chip testID="sync-status" text={text} tone={tone} />
    {!!conflicts && <Chip text={conflicts + (conflicts === 1 ? ' conflict' : ' conflicts')} tone="error" />}
  </View>;
}

function Logins({ logins, sync, conflicts, onOpen, onNew, onLock }) {
  const c = useTheme();
  const [query, setQuery] = useState('');
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return logins.filter(item => !q || [item.title, item.origin, item.username].some(v => v.toLowerCase().includes(q)));
  }, [logins, query]);
  return <View style={{ flex: 1 }}>
    <AppBar title="Logins" actions={<>
      <IconButton testID="add-login" label="New login" onPress={onNew} />
      <IconButton testID="lock" label="Lock" onPress={onLock} />
    </>} />
    <Page testID="logins-screen" inTabs>
      <SyncChip sync={sync} conflicts={conflicts} />
      <SearchBar value={query} onChangeText={setQuery} />
      {!logins.length && <Body muted testID="logins-empty">No logins yet. Add one, or sync with your other devices.</Body>}
      {!!logins.length && !shown.length && <Body muted>No logins match “{query.trim()}”.</Body>}
      {!!shown.length && <Section>
        {shown.map((item, i) => <Row key={item.id} testID={'login-' + i} title={item.title} last={i === shown.length - 1}
          subtitle={item.conflict ? '⚠ 2 versions · choose one' : [item.username, host(item.origin)].filter(Boolean).join(' · ')}
          badge={item.conflict} onPress={() => onOpen(item)} />)}
      </Section>}
    </Page>
  </View>;
}

const host = origin => origin.replace(/^https?:\/\//, '');

function SearchBar({ value, onChangeText }) {
  const c = useTheme();
  return <View style={[st.search, { backgroundColor: android ? c.surfaceContainerHigh : c.groupedCell, borderRadius: android ? 28 : 10 }]}>
    <Text style={{ color: c.onSurfaceVariant, fontSize: 18 }}>⌕</Text>
    <TextInput testID="search" accessibilityLabel="Search logins" placeholder="Search logins" placeholderTextColor={c.onSurfaceVariant}
      value={value} onChangeText={onChangeText} maxLength={128} autoCapitalize="none" autoCorrect={false}
      style={{ flex: 1, fontSize: 16, color: c.onSurface, paddingVertical: 0 }} />
  </View>;
}

function Detail({ login, run, busy, error, notify, onBack, onEdit, onDeleted }) {
  const [password, setPassword] = useState(null);
  const [deleting, setDeleting] = useState(false);
  const hide = useRef(null);
  useEffect(() => () => clearTimeout(hide.current), []);
  useEffect(() => {
    const change = AppState.addEventListener('change', next => { if (next !== 'active') setPassword(null); });
    return () => change.remove();
  }, []);
  return <>
    <AppBar title={login.title} onBack={onBack}
      actions={<IconButton testID="detail-edit" label="Edit" onPress={() => run('edit', async live => { const p = await Keyshoal.reveal(login.id); live(); onEdit(p); })} />} />
    <Page testID="detail-screen">
      <Banner text={error} />
      <Section>
        <Row title="Website" subtitle={login.origin || 'No website'} />
        <Row title="Username" subtitle={login.username || 'No username'} trailing={!!login.username &&
          <Button kind="text" label="Copy" testID="copy-username" onPress={() => run('copyUser', async () => { await Keyshoal.copy(login.username); notify('Username copied.'); })} />} />
        <Row last title="Password" subtitle={null} trailing={<View style={{ flexDirection: 'row' }}>
          <Button testID="reveal" kind="text" label={password ? 'Hide' : 'Reveal'} onPress={() => {
            clearTimeout(hide.current);
            if (password) { setPassword(null); return; }
            run('reveal', async live => {
              const value = await Keyshoal.reveal(login.id);
              live();
              setPassword(value);
              hide.current = setTimeout(() => setPassword(null), REVEAL_MS);
            });
          }} />
          <Button testID="copy-password" kind="text" label="Copy" onPress={() => run('copy', async live => {
            await Keyshoal.copy(await Keyshoal.reveal(login.id));
            live();
            notify('Password copied · clears in 30 s');
          })} />
        </View>} />
      </Section>
      <View style={{ paddingHorizontal: 16 }}><Secret testID="password" value={password} shown={!!password} /></View>
      <PasswordHistory key={login.id + ':' + login.stamp} id={login.id} run={run} notify={notify} />
      {!deleting ? <Button testID="delete-login" kind="dangerText" label="Delete login" onPress={() => setDeleting(true)} />
        : <Section footer="Deleting syncs to your other devices.">
          <Row title={'Delete “' + login.title + '”?'} />
          <View style={{ flexDirection: 'row', gap: 8, padding: 12, justifyContent: 'flex-end' }}>
            <Button kind="text" label="Cancel" onPress={() => setDeleting(false)} />
            <Button testID="delete-login-confirm" kind="danger" label="Delete" busy={busy === 'deleteLogin'}
              style={{ alignSelf: 'auto' }}
              onPress={() => run('deleteLogin', async live => { await Keyshoal.deleteLogin(login.id); live(); await onDeleted(); })} />
          </View>
        </Section>}
    </Page>
  </>;
}

function Editor({ login, run, busy, error, setError, onBack, onSaved }) {
  const [form, setForm] = useState(() => (login ? { title: login.title, origin: login.origin, username: login.username, password: login.password } : blankLogin()));
  const set = (key, value) => setForm(previous => ({ ...previous, [key]: value }));
  // While the username is empty, one tap puts the owner's email in.
  const [email, setEmail] = useState('');
  useEffect(() => { Keyshoal.identity().then(me => setEmail(me.email), () => {}); }, []);
  return <>
    <AppBar title={login ? 'Edit login' : 'New login'} onBack={onBack} />
    <Page testID="editor-screen" footer={<Button testID="editor-save" label="Save" busy={busy === 'save'}
      disabled={!form.title.trim() || !form.password}
      onPress={() => run('save', async live => {
        const id = await Keyshoal.save(form, login?.id ?? null);
        live();
        await onSaved(id);
      })} />}>
      <Banner text={error} />
      <Field testID="editor-title" label="Title" value={form.title} onChangeText={v => set('title', v)} maxLength={128} />
      <Field testID="editor-origin" label="Website (optional)" value={form.origin} onChangeText={v => set('origin', v)} maxLength={2048}
        placeholder="https://example.com" keyboardType="url" />
      <Field testID="editor-username" label="Username" value={form.username} onChangeText={v => set('username', v)} maxLength={512} />
      {!!email && !form.username && <Button testID="editor-use-email" kind="text" label={'Use ' + email} onPress={() => set('username', email)} />}
      <Field testID="editor-password" label="Password" secure value={form.password} onChangeText={v => set('password', v)} maxLength={1024} />
      <Button testID="editor-generate" kind="tonal" label="Generate a password" onPress={() => run('generate', async () => {
        set('password', await Keyshoal.generatePassword(24));
        setError('');
      })} />
    </Page>
  </>;
}

function Conflict({ login, run, busy, error, onBack, onResolved }) {
  const [versions, setVersions] = useState([]);
  const [password, setPassword] = useState(null);
  const hide = useRef(null);
  useEffect(() => { Keyshoal.versions(login.id).then(setVersions, () => setVersions([])); }, [login.id, login.stamp]);
  useEffect(() => () => clearTimeout(hide.current), []);
  return <>
    <AppBar title="Choose a version" onBack={onBack} />
    <Page testID="conflict-screen">
      <Body muted>“{login.title}” was changed on two devices before they synced. Pick the version to keep. You can do it now or later, offline too; your choice syncs to your other devices.</Body>
      <Banner text={error} />
      {versions.map((v, i) => <Section key={v.version} title={'Version ' + (i + 1)}>
        {v.deleted ? <Row title="Deleted" subtitle="This version deletes the login." />
          : <>
            <Row title={v.title} subtitle={v.origin} />
            <Row title="Username" subtitle={v.username || 'No username'} />
            <Row title="Password" trailing={<Button kind="text" label={password?.version === v.version ? 'Hide' : 'Reveal'}
              testID={'conflict-reveal-' + i} onPress={() => {
                clearTimeout(hide.current);
                if (password?.version === v.version) { setPassword(null); return; }
                run('reveal', async live => {
                  const value = await Keyshoal.reveal(login.id, v.version);
                  live();
                  setPassword({ version: v.version, value });
                  hide.current = setTimeout(() => setPassword(null), REVEAL_MS);
                });
              }} />} />
            <View style={{ paddingHorizontal: 16, paddingBottom: 8 }}><Secret value={password?.value} shown={password?.version === v.version} /></View>
          </>}
        <View style={{ padding: 12 }}>
          <Button testID={'conflict-keep-' + i} kind={i === 0 ? 'filled' : 'tonal'} label={v.deleted ? 'Keep the deletion' : 'Keep version ' + (i + 1)}
            busy={busy === 'resolve'} onPress={() => run('resolve', async live => {
              await Keyshoal.resolveConflict(login.id, v.version, login.stamp);
              live();
              setPassword(null);
              await onResolved();
            })} />
        </View>
      </Section>)}
    </Page>
  </>;
}

// ---------------------------------------------------------------------------
// Unlocked: devices and settings

function Devices({ sync, paused, run, busy, error, notify, onPause, onResume, onLock }) {
  const [code, setCode] = useState(null);
  const hide = useRef(null);
  useEffect(() => () => clearTimeout(hide.current), []);
  useEffect(() => {
    const change = AppState.addEventListener('change', next => { if (next !== 'active') setCode(null); });
    return () => change.remove();
  }, []);
  const last = sync?.lastSyncMs ? new Date(sync.lastSyncMs).toLocaleTimeString() : null;
  return <>
    <AppBar title="Devices" actions={<IconButton testID="lock" label="Lock" onPress={onLock} />} />
    <Page testID="devices-screen" inTabs>
      <Banner text={error} />
      <Section title="Sync" footer="Keyshoal finds your other devices on this Wi-Fi while it’s open and unlocked, and swaps encrypted changes with them. It stops when the app is locked or in the background.">
        <Row title="Status" trailing={<SyncChip sync={sync} />} />
        <Row title="Devices nearby" subtitle={sync ? String(sync.neighbors) + ' found · ' + sync.peers + ' synced in the last 30 s' : '–'} testID="devices-nearby" />
        <Row title="Last synced" subtitle={last ?? 'Not yet in this session'} testID="devices-last" last />
      </Section>
      <View style={{ flexDirection: 'row', gap: 8 }}>
        <Button testID="sync-toggle" kind="tonal" style={{ flex: 1 }} label={paused ? 'Resume sync' : 'Pause sync'}
          onPress={() => run('toggle', paused ? onResume : onPause)} />
        <Button testID="sync-now" style={{ flex: 1 }} label="Sync now" disabled={paused}
          onPress={() => run('syncNow', async () => { await Keyshoal.syncNow(); notify('Syncing with nearby devices…'); })} />
      </View>
      <Section title="Add a device" footer="On the new device, choose Join with a setup code and scan this QR or paste the code. It also needs your passphrase. The code never contains your recovery key, but treat it as private.">
        {code ? <View style={{ alignItems: 'center', padding: 16, gap: 12 }}>
          <Qr value={code} size={230} testID="setup-qr" accessibilityLabel="Keyshoal setup QR" />
          <Body muted>Hides in 90 seconds.</Body>
        </View> : null}
        <View style={{ padding: 12, gap: 8 }}>
          <Button testID="setup-qr-toggle" kind={code ? 'tonal' : 'filled'} label={code ? 'Hide setup QR' : 'Show setup QR'} onPress={() => {
            clearTimeout(hide.current);
            if (code) { setCode(null); return; }
            run('setup', async live => {
              const value = await Keyshoal.setupCode();
              live();
              setCode(value);
              hide.current = setTimeout(() => setCode(null), SETUP_QR_MS);
            });
          }} />
          <Button testID="setup-copy" kind="text" label="Copy setup code" onPress={() => run('copySetup', async live => {
            await Keyshoal.copy(await Keyshoal.setupCode());
            live();
            notify('Setup code copied · clears in 30 s');
          })} />
        </View>
      </Section>
    </Page>
  </>;
}

function Settings({ run, busy, error, onLock, setRoute, onShowKit, lockSettings, updateLockSetting }) {
  const [status, setStatus] = useState(null);
  const [me, setMe] = useState(null);
  useEffect(() => { Keyshoal.passphraseStatus().then(setStatus, () => {}); }, []);
  useEffect(() => { Keyshoal.identity().then(setMe, () => {}); }, []);
  const meText = me ? [[me.givenName, me.familyName].filter(Boolean).join(' '), me.email].filter(Boolean).join(' · ') : '';
  const changed = status?.changedAtMs ? new Date(status.changedAtMs).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' }) : '';
  const lockRow = (name, title) => <Row title={title} trailing={<Switch
    testID={'lock-on-' + name} accessibilityLabel={title} value={lockSettings[name]}
    onValueChange={enabled => updateLockSetting(name, enabled)} />} />;
  return <>
    <AppBar title="Settings" />
    <Page testID="settings-screen" inTabs>
      <Banner text={error} />
      {status?.updatedFromSync && <Banner tone="info" testID="passphrase-synced" text="Your passphrase was changed on another device. Use the new one to unlock." />}
      {status?.invalidChanges > 0 && <Body muted testID="passphrase-invalid">{status.invalidChanges === 1
        ? 'One passphrase change from another device couldn’t be read and was ignored. Your next passphrase change replaces it.'
        : status.invalidChanges + ' passphrase changes from other devices couldn’t be read and were ignored. Your next passphrase change replaces them.'}</Body>}
      <Section title="Passphrase and recovery">
        <Row testID="settings-change-passphrase" title="Change passphrase" subtitle={changed ? 'Set ' + changed : 'Syncs to your other devices'}
          onPress={() => setRoute('changePassphrase')} />
        <Row testID="settings-show-kit" title="Show Emergency Kit" subtitle="Print or save it again" onPress={() => run('kit', async live => {
          const kit = await Keyshoal.emergencyKit();
          live();
          onShowKit(kit);
        })} />
        <Row testID="settings-rotate" title="Rotate recovery key" subtitle="If your kit was lost or seen by someone else" last
          onPress={() => setRoute('rotate')} />
      </Section>
      <Section title="Your identity" footer="Suggested as the username for new logins, and filled into forms by Keyshoal in Chrome on your computer. It syncs to your other devices.">
        <Row testID="settings-identity" title="Name and email" subtitle={meText || 'Not set'} onPress={() => setRoute('identity')} last />
      </Section>
      <Section title="Vault locking" footer={android ? undefined : "Screen lock uses iOS data protection. Turn on “Lock when you leave Keyshoal” to lock every time the app goes into the background."}>
        {lockRow('screen', android ? 'Lock when the screen turns off' : 'Lock when the screen locks')}
        {lockRow('background', 'Lock when you leave Keyshoal')}
        {lockRow('inactivity', 'Lock after 1 hour of inactivity')}
        <Row testID="settings-lock" title="Lock now" onPress={onLock} last />
      </Section>
      <Body muted style={{ textAlign: 'center' }}>Keyshoal {safe(Keyshoal.coreVersion)} · core on this device</Body>
    </Page>
  </>;
}

const safe = fn => { try { return fn(); } catch { return ''; } };

function ChangePassphrase({ run, busy, error, onBack, onDone }) {
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [confirm, setConfirm] = useState('');
  const mismatch = confirm.length > 0 && confirm !== next;
  return <>
    <AppBar title="Change passphrase" onBack={onBack} />
    <Page testID="change-screen" footer={<Button testID="change-submit" label="Change passphrase" busy={busy === 'change'}
      disabled={!current || next.length < MIN_PASSPHRASE || next !== confirm}
      onPress={() => run('change', async live => {
        await Keyshoal.changePassphrase(current, next);
        live();
        setCurrent(''); setNext(''); setConfirm('');
        onDone();
      })} />}>
      <Body muted>Your other devices get the new passphrase when they sync. Your Emergency Kit stays valid.</Body>
      <Banner text={error} />
      <Field testID="change-current" label="Current passphrase" secure value={current} onChangeText={setCurrent} maxLength={1024} />
      <Field testID="change-new" label="New passphrase" secure value={next} onChangeText={setNext} maxLength={1024}
        help={`At least ${MIN_PASSPHRASE} characters.`} />
      <Field testID="change-confirm" label="Confirm new passphrase" secure value={confirm} onChangeText={setConfirm} maxLength={1024}
        error={mismatch ? 'The passphrases don’t match.' : ''} />
    </Page>
  </>;
}

function IdentityScreen({ run, busy, error, onBack, onDone }) {
  const [me, setMe] = useState({ givenName: '', familyName: '', email: '' });
  useEffect(() => { Keyshoal.identity().then(setMe, () => {}); }, []);
  const set = (key, value) => setMe(previous => ({ ...previous, [key]: value }));
  return <>
    <AppBar title="Your identity" onBack={onBack} />
    <Page testID="identity-screen" footer={<Button testID="identity-save" label="Save" busy={busy === 'identity'}
      onPress={() => run('identity', async live => {
        await Keyshoal.setIdentity(me);
        live();
        onDone();
      })} />}>
      <Body muted>Keyshoal suggests your email as the username for new logins, and Chrome on your computer fills these into a form when you ask it to. They're encrypted in your vault and sync to your other devices.</Body>
      <Banner text={error} />
      <Field testID="identity-given" label="First name" value={me.givenName} onChangeText={v => set('givenName', v)} maxLength={128} autoCapitalize="words" />
      <Field testID="identity-family" label="Last name" value={me.familyName} onChangeText={v => set('familyName', v)} maxLength={128} autoCapitalize="words" />
      <Field testID="identity-email" label="Email" value={me.email} onChangeText={v => set('email', v)} maxLength={254}
        keyboardType="email-address" />
    </Page>
  </>;
}

function Rotate({ run, busy, error, onBack, onDone }) {
  const [pass, setPass] = useState('');
  return <>
    <AppBar title="Rotate recovery key" onBack={onBack} />
    <Page testID="rotate-screen" footer={<Button testID="rotate-submit" kind="danger" label="Make a new vault and kit" busy={busy === 'rotate'}
      disabled={!pass} onPress={() => run('rotate', async live => {
        const result = await Keyshoal.rotateRecoveryKey(pass);
        live();
        setPass('');
        await onDone(result);
      })} />}>
      <Banner tone="warn" text="This moves your logins into a new vault with a new recovery key, and shows a new Emergency Kit. Your other devices then have to delete their vault and join again." />
      <Body muted>Do this if your Emergency Kit was lost or someone else saw it, or if you lost a device. Your old kit stops working.</Body>
      <Banner text={error} />
      <Field testID="rotate-pass" label="Passphrase" secure value={pass} onChangeText={setPass} maxLength={1024} />
    </Page>
  </>;
}

const st = StyleSheet.create({
  logo: { width: 72, height: 72, borderRadius: android ? 20 : 18, alignItems: 'center', justifyContent: 'center' },
  camera: { height: 300, borderRadius: 12, overflow: 'hidden' },
  sheet: { padding: 18, borderRadius: 4, gap: 6, borderWidth: 1, borderColor: '#cfd6d2', elevation: 1, shadowColor: '#000', shadowOpacity: 0.08, shadowRadius: 8, shadowOffset: { width: 0, height: 2 } },
  sheetTitle: { fontSize: 18, fontWeight: '700' },
  qrHidden: { width: 84, height: 84, borderWidth: 1, borderColor: '#cfd6d2', borderStyle: 'dashed', alignItems: 'center', justifyContent: 'center', borderRadius: 6 },
  keyBox: { flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'center', borderWidth: 1.5, borderStyle: 'dashed', borderColor: '#8a948f', borderRadius: 4, paddingVertical: 10, paddingHorizontal: 6, columnGap: 10, rowGap: 6 },
  group: { fontFamily: mono, fontSize: 17, fontWeight: '600', letterSpacing: 1, width: 56, textAlign: 'center' },
  input4: { fontFamily: mono, fontSize: 20, letterSpacing: 3 },
  search: { flexDirection: 'row', alignItems: 'center', gap: 8, paddingHorizontal: 12, minHeight: android ? 48 : 44 },
});
