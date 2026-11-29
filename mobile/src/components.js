// Small building blocks in the platform's look: Material 3 on Android,
// iOS grouped style on iPhone.
import React, { createContext, useContext, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { android, mono, shape } from './theme';

export const Theme = createContext(null);
export const useTheme = () => useContext(Theme);

export function AppBar({ title, subtitle, onBack, actions, large }) {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  return <View style={[{ paddingTop: insets.top, backgroundColor: android ? c.surface : c.groupedBackground }]}>
    <View style={s.appBar}>
      {onBack ? <Pressable testID="back" accessibilityRole="button" accessibilityLabel="Back" onPress={onBack} hitSlop={12}
        style={s.appBarIcon}><Text style={{ fontSize: 24, color: android ? c.onSurface : c.primary }}>{android ? '←' : '‹'}</Text></Pressable>
        : <View style={{ width: 8 }} />}
      <View style={{ flex: 1 }}>
        {!large && <Text numberOfLines={1} style={[s.appBarTitle, { color: c.onSurface }, !android && { textAlign: onBack ? 'left' : 'left' }]}>{title}</Text>}
        {!large && !!subtitle && <Text numberOfLines={1} style={{ color: c.onSurfaceVariant, fontSize: 12 }}>{subtitle}</Text>}
      </View>
      <View style={{ flexDirection: 'row', gap: 4 }}>{actions}</View>
    </View>
    {large && <View style={{ paddingHorizontal: 16, paddingBottom: 12 }}>
      <Text style={[s.largeTitle, { color: c.onSurface }]}>{title}</Text>
      {!!subtitle && <Text style={{ color: c.onSurfaceVariant, fontSize: 14, marginTop: 2 }}>{subtitle}</Text>}
    </View>}
  </View>;
}

export function IconButton({ label, glyph, onPress, testID }) {
  const c = useTheme();
  return <Pressable testID={testID} accessibilityRole="button" accessibilityLabel={label} onPress={onPress} hitSlop={8}
    style={({ pressed }) => [s.textAction, pressed && { opacity: 0.6 }]}>
    <Text style={{ color: c.primary, fontSize: glyph ? 20 : 15, fontWeight: '600' }}>{glyph ?? label}</Text>
  </Pressable>;
}

export function Page({ children, testID, footer }) {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  return <View style={{ flex: 1, backgroundColor: android ? c.surface : c.groupedBackground }}>
    <ScrollView testID={testID} keyboardShouldPersistTaps="handled"
      contentContainerStyle={[s.page, { paddingBottom: (footer ? 16 : 24) + (footer ? 0 : insets.bottom) }]}>
      {children}
    </ScrollView>
    {footer && <View style={[s.footer, { paddingBottom: 12 + insets.bottom, backgroundColor: android ? c.surface : c.groupedBackground }]}>{footer}</View>}
  </View>;
}

export function Title({ children, testID }) {
  const c = useTheme();
  return <Text testID={testID} accessibilityRole="header" style={[s.title, { color: c.onSurface }]}>{children}</Text>;
}

export function Body({ children, muted, style, testID, selectable }) {
  const c = useTheme();
  return <Text testID={testID} selectable={selectable} style={[s.body, { color: muted ? c.onSurfaceVariant : c.onSurface }, style]}>{children}</Text>;
}

export function Button({ label, onPress, kind = 'filled', disabled, busy, testID, style }) {
  const c = useTheme();
  const look = {
    filled: { bg: c.primary, fg: c.onPrimary },
    tonal: { bg: c.secondaryContainer, fg: c.onSecondaryContainer },
    outlined: { bg: 'transparent', fg: c.primary, border: c.outline },
    text: { bg: 'transparent', fg: c.primary },
    danger: { bg: c.error, fg: c.onError },
    dangerText: { bg: 'transparent', fg: c.error },
  }[kind];
  const plain = kind === 'text' || kind === 'dangerText';
  return <Pressable testID={testID} accessibilityRole="button" accessibilityLabel={label}
    accessibilityState={{ disabled: Boolean(disabled || busy), busy: Boolean(busy) }}
    disabled={disabled || busy} onPress={onPress}
    style={({ pressed }) => [s.button, {
      backgroundColor: look.bg, borderColor: look.border ?? 'transparent', borderWidth: look.border ? 1 : 0,
      minHeight: plain && !android ? 44 : shape.buttonHeight, borderRadius: shape.button,
      paddingHorizontal: plain ? 12 : 24, alignSelf: plain ? 'center' : 'stretch',
    }, pressed && { opacity: 0.75 }, (disabled || busy) && { opacity: 0.38 }, style]}>
    {busy ? <ActivityIndicator color={look.fg} /> :
      <Text style={[s.buttonText, { color: look.fg, fontSize: android ? 14 : 17, fontWeight: android ? '500' : '600' }]}>{label}</Text>}
  </Pressable>;
}

export function Field({ label, secure, value, onChangeText, testID, help, error, multiline, autoFocus, ...input }) {
  const c = useTheme();
  const [focused, setFocused] = useState(false);
  const [shown, setShown] = useState(false);
  const border = error ? c.error : focused ? c.primary : c.outline;
  return <View style={{ gap: 4 }}>
    <View style={[s.field, {
      borderColor: android ? border : 'transparent', borderWidth: android ? (focused ? 2 : 1) : 0,
      backgroundColor: android ? 'transparent' : c.groupedCell, borderRadius: shape.field,
    }]}>
      <View style={{ flex: 1 }}>
        <Text style={[s.fieldLabel, { color: error ? c.error : focused ? c.primary : c.onSurfaceVariant }]}>{label}</Text>
        <TextInput testID={testID} accessibilityLabel={label} value={value} onChangeText={onChangeText}
          autoCapitalize="none" autoCorrect={false} spellCheck={false} autoComplete="off" importantForAutofill="no"
          secureTextEntry={Boolean(secure) && !shown} multiline={multiline} autoFocus={autoFocus}
          onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
          placeholderTextColor={c.outline} selectionColor={c.primary}
          style={[s.input, { color: c.onSurface }, multiline && { minHeight: 64, textAlignVertical: 'top' }]} {...input} />
      </View>
      {secure && <Pressable testID={testID ? testID + '-show' : undefined} accessibilityRole="button"
        accessibilityLabel={shown ? 'Hide ' + label : 'Show ' + label} onPress={() => setShown(!shown)} hitSlop={8} style={{ padding: 6 }}>
        <Text style={{ color: c.onSurfaceVariant, fontSize: 13, fontWeight: '600' }}>{shown ? 'Hide' : 'Show'}</Text>
      </Pressable>}
    </View>
    {!!(error || help) && <Text style={{ color: error ? c.error : c.onSurfaceVariant, fontSize: 12, paddingHorizontal: android ? 16 : 4 }}>{error || help}</Text>}
  </View>;
}

export function Banner({ text, tone = 'error', testID }) {
  const c = useTheme();
  if (!text) return null;
  const bg = { error: c.errorContainer, info: c.secondaryContainer, warn: c.warnContainer }[tone];
  const fg = { error: c.onErrorContainer, info: c.onSecondaryContainer, warn: c.onWarnContainer }[tone];
  return <View testID={testID} accessibilityRole={tone === 'error' ? 'alert' : undefined} accessibilityLiveRegion="polite"
    style={[s.banner, { backgroundColor: bg }]}><Text style={{ color: fg, fontSize: 14, lineHeight: 20 }}>{text}</Text></View>;
}

export function Section({ title, children, footer }) {
  const c = useTheme();
  return <View style={{ gap: 6 }}>
    {!!title && <Text style={[s.sectionTitle, { color: android ? c.primary : c.onSurfaceVariant }]}>{android ? title : title.toUpperCase()}</Text>}
    <View style={[s.section, {
      backgroundColor: android ? c.surfaceContainerLow : c.groupedCell,
      borderRadius: android ? shape.card : 10,
    }]}>{children}</View>
    {!!footer && <Text style={{ color: c.onSurfaceVariant, fontSize: 13, paddingHorizontal: 16, lineHeight: 18 }}>{footer}</Text>}
  </View>;
}

export function Row({ title, subtitle, onPress, trailing, testID, last, danger, badge }) {
  const c = useTheme();
  const content = <View style={[s.row, !last && { borderBottomWidth: StyleSheet.hairlineWidth, borderColor: android ? c.outlineVariant : c.separator }]}>
    <View style={{ flex: 1, gap: 2 }}>
      <Text numberOfLines={1} style={{ color: danger ? c.error : c.onSurface, fontSize: 16 }}>{title}</Text>
      {!!subtitle && <Text numberOfLines={1} style={{ color: badge ? c.error : c.onSurfaceVariant, fontSize: 14 }}>{subtitle}</Text>}
    </View>
    {trailing}
    {onPress && !trailing && <Text style={{ color: c.outline, fontSize: 18 }}>{android ? '' : '›'}</Text>}
  </View>;
  if (!onPress) return <View testID={testID}>{content}</View>;
  return <Pressable testID={testID} accessibilityRole="button" accessibilityLabel={title} onPress={onPress}
    android_ripple={{ color: c.outlineVariant }} style={({ pressed }) => pressed && !android && { backgroundColor: c.surfaceContainerHigh }}>
    {content}
  </Pressable>;
}

export function Secret({ value, shown, testID }) {
  const c = useTheme();
  return <Text testID={testID} selectable={false} style={{ fontFamily: mono, fontSize: 16, color: c.onSurface, letterSpacing: shown ? 0 : 2 }}>
    {shown ? value : '••••••••••••'}
  </Text>;
}

export function Fab({ label, onPress, testID }) {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  return <Pressable testID={testID} accessibilityRole="button" accessibilityLabel={label} onPress={onPress}
    style={({ pressed }) => [s.fab, { backgroundColor: c.primaryContainer, borderRadius: shape.fab, bottom: 16 + (android ? 0 : insets.bottom * 0) }, pressed && { opacity: 0.85 }]}>
    <Text style={{ color: c.onPrimaryContainer, fontSize: 22, lineHeight: 24 }}>＋</Text>
    <Text style={{ color: c.onPrimaryContainer, fontSize: 14, fontWeight: '600' }}>{label}</Text>
  </Pressable>;
}

export function NavBar({ tabs, current, onChange }) {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  return <View accessibilityRole="tablist" style={[s.nav, {
    paddingBottom: insets.bottom + (android ? 12 : 2),
    backgroundColor: android ? c.surfaceContainer : c.groupedCell,
    borderTopWidth: android ? 0 : StyleSheet.hairlineWidth, borderColor: c.separator,
  }]}>
    {tabs.map(tab => {
      const on = tab.key === current;
      return <Pressable key={tab.key} testID={'tab-' + tab.key} accessibilityRole="tab" accessibilityState={{ selected: on }}
        accessibilityLabel={tab.label} onPress={() => onChange(tab.key)} style={s.navItem}>
        <View style={s.navIndicator}>
          {/* A layer mounted with its colour: Android drops the radius when a colour is added later. */}
          {android && on && <View style={[StyleSheet.absoluteFill, { borderRadius: 16, backgroundColor: c.secondaryContainer }]} />}
          <Text style={{ fontSize: 18, color: on ? (android ? c.onSecondaryContainer : c.primary) : c.onSurfaceVariant }}>{tab.glyph}</Text>
          {!!tab.badge && <View style={[s.badge, { backgroundColor: c.error }]}><Text style={{ color: c.onError, fontSize: 10, fontWeight: '700' }}>{tab.badge}</Text></View>}
        </View>
        <Text style={{ fontSize: 12, fontWeight: on ? '700' : '500', color: on ? (android ? c.onSurface : c.primary) : c.onSurfaceVariant }}>{tab.label}</Text>
      </Pressable>;
    })}
  </View>;
}

export function Toast({ text }) {
  const c = useTheme();
  if (!text) return null;
  return <View pointerEvents="none" style={[s.toast, { backgroundColor: android ? '#2c3230' : 'rgba(40,44,43,0.94)' }]}>
    <Text testID="toast" style={{ color: '#eef2ef', fontSize: 14 }}>{text}</Text>
  </View>;
}

export function Chip({ text, tone = 'neutral', testID }) {
  const c = useTheme();
  const bg = { neutral: c.surfaceContainerHigh, ok: c.secondaryContainer, warn: c.warnContainer, error: c.errorContainer }[tone];
  const fg = { neutral: c.onSurfaceVariant, ok: c.onSecondaryContainer, warn: c.onWarnContainer, error: c.onErrorContainer }[tone];
  return <View style={[s.chip, { backgroundColor: bg }]}><Text testID={testID} style={{ color: fg, fontSize: 13, fontWeight: '600' }}>{text}</Text></View>;
}

const s = StyleSheet.create({
  appBar: { flexDirection: 'row', alignItems: 'center', minHeight: 56, paddingHorizontal: 4, gap: 4 },
  appBarIcon: { width: 48, height: 48, alignItems: 'center', justifyContent: 'center' },
  appBarTitle: { fontSize: 20, fontWeight: android ? '400' : '600' },
  largeTitle: { fontSize: android ? 28 : 34, fontWeight: android ? '400' : '700', letterSpacing: android ? 0 : 0.3 },
  textAction: { minWidth: 44, height: 44, paddingHorizontal: 10, alignItems: 'center', justifyContent: 'center' },
  page: { padding: 16, gap: 16, width: '100%', maxWidth: 640, alignSelf: 'center' },
  footer: { paddingHorizontal: 16, paddingTop: 8, gap: 8, width: '100%', maxWidth: 640, alignSelf: 'center' },
  title: { fontSize: android ? 24 : 28, fontWeight: android ? '400' : '700' },
  body: { fontSize: android ? 14 : 15, lineHeight: android ? 20 : 21 },
  button: { justifyContent: 'center', alignItems: 'center', paddingVertical: 8 },
  buttonText: { letterSpacing: android ? 0.1 : 0 },
  field: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: android ? 16 : 14, paddingVertical: 6, minHeight: 56 },
  fieldLabel: { fontSize: 12 },
  input: { fontSize: 16, paddingVertical: 4, paddingHorizontal: 0, minHeight: 30 },
  banner: { padding: 14, borderRadius: 12 },
  sectionTitle: { fontSize: android ? 14 : 13, fontWeight: android ? '600' : '400', paddingHorizontal: 16 },
  section: { overflow: 'hidden' },
  row: { flexDirection: 'row', alignItems: 'center', paddingHorizontal: 16, paddingVertical: 12, minHeight: 56, gap: 12 },
  fab: { position: 'absolute', right: 16, height: 56, paddingHorizontal: 18, flexDirection: 'row', alignItems: 'center', gap: 8, elevation: 3, shadowColor: '#000', shadowOpacity: 0.2, shadowRadius: 6, shadowOffset: { width: 0, height: 2 } },
  nav: { flexDirection: 'row', paddingTop: 10 },
  navItem: { flex: 1, alignItems: 'center', gap: 4 },
  navIndicator: { width: 64, height: 32, borderRadius: 16, alignItems: 'center', justifyContent: 'center' },
  badge: { position: 'absolute', top: 0, right: 12, minWidth: 16, height: 16, borderRadius: 8, alignItems: 'center', justifyContent: 'center', paddingHorizontal: 3 },
  toast: { position: 'absolute', left: 16, right: 16, bottom: android ? 180 : 110, padding: 14, borderRadius: android ? 4 : 12, alignItems: 'flex-start' },
  chip: { alignSelf: 'flex-start', paddingHorizontal: 12, paddingVertical: 6, borderRadius: 8 },
});
