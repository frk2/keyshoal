import React, { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { AppState, StyleSheet, View } from 'react-native';
import * as Keyshoal from '../modules/keyshoal-native';
import { Body, Button, Secret, Section, useTheme } from './components';
import { android } from './theme';

const REVEAL_MS = 20_000;

function replacedLabel(at) {
  if (!at) return 'Replaced earlier';
  const date = new Date(at).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
  const time = new Date(at).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  return 'Replaced ' + date + ' at ' + time;
}

// Detail gives this component a new key on a login change or a synced update.
export function PasswordHistory({ id, run, notify }) {
  const c = useTheme();
  const [history, setHistory] = useState(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [revealed, setRevealed] = useState(null);
  const timer = useRef(null);
  const scope = useRef(0);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      const versions = await Keyshoal.versions(id);
      if (cancelled || versions.length !== 1 || versions[0].deleted) return;
      // Pin the dates and actions to one version. If sync replaces it,
      // the core rejects the action instead of reading a different index.
      const { version } = versions[0];
      const dates = await Keyshoal.passwordHistoryDates(id, version);
      if (!cancelled) setHistory({ version, dates });
    }
    load().catch(error => { if (!cancelled && error?.code !== 'LOCKED') setFailed(true); });
    return () => { cancelled = true; };
  }, [id, attempt]);

  useLayoutEffect(() => {
    const subscription = AppState.addEventListener('change', next => {
      if (next !== 'active') {
        scope.current++;
        clearTimeout(timer.current);
        setRevealed(null);
      }
    });
    return () => {
      scope.current++;
      clearTimeout(timer.current);
      subscription.remove();
    };
  }, []);

  const hide = () => {
    clearTimeout(timer.current);
    setRevealed(null);
  };
  const act = (index, copy) => {
    const token = scope.current;
    const isActive = () => token === scope.current && AppState.currentState === 'active';
    if (!isActive()) return;
    if (!copy) {
      hide();
      if (revealed?.index === index) return;
    }
    run(copy ? 'copyPrevious' : 'revealPrevious', async live => {
      const password = await Keyshoal.previousPassword(id, history.version, index);
      if (!isActive()) return;
      live();
      if (copy) {
        await Keyshoal.copy(password);
        if (isActive()) {
          live();
          notify('Previous password copied · clears in 30 s');
        }
      } else {
        setRevealed({ index, password });
        timer.current = setTimeout(() => setRevealed(null), REVEAL_MS);
      }
    });
  };

  if (failed) return <Section title="Previous passwords">
    <View style={s.rowTop}>
      <Body muted style={s.date}>Couldn’t load previous passwords.</Body>
      <Button kind="text" label="Retry" onPress={() => { setFailed(false); setAttempt(value => value + 1); }} />
    </View>
  </Section>;
  if (!history?.dates.length) return null;

  return <Section title="Previous passwords" footer="Up to 5 passwords, newest first.">
    {history.dates.map((at, index) => {
      const shown = revealed?.index === index;
      const label = shown ? 'Hide' : 'Reveal';
      const row = 'previous-password-' + index;
      const date = replacedLabel(at);
      return <View key={row} style={[s.row, index > 0 && {
        borderTopWidth: StyleSheet.hairlineWidth, borderColor: android ? c.outlineVariant : c.separator,
      }]}>
        <View style={s.rowTop}>
          <Body muted style={s.date}>{date}</Body>
          <Button kind="text" testID={row + '-reveal'} label={label}
            accessibilityLabel={label + ' previous password ' + (index + 1) + '. ' + date}
            onPress={() => act(index, false)} />
          <Button kind="text" testID={row + '-copy'} label="Copy"
            accessibilityLabel={'Copy previous password ' + (index + 1) + '. ' + date}
            onPress={() => act(index, true)} />
        </View>
        <Secret testID={row} value={shown ? revealed.password : null} shown={shown} />
      </View>;
    })}
  </Section>;
}

const s = StyleSheet.create({
  row: { paddingHorizontal: 12, paddingBottom: 10 },
  rowTop: { flexDirection: 'row', alignItems: 'center' },
  date: { flex: 1, fontSize: 13, paddingVertical: 4 },
});
