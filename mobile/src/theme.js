// Colours and shapes. Android follows Material 3 (tonal surfaces, pill
// buttons, outlined fields, a navigation bar); iOS keeps the same palette with
// iOS shapes (grouped rounded sections, 50 pt buttons, a tab bar).
import { Platform } from 'react-native';

export const android = Platform.OS === 'android';

// A Material 3 scheme from the Keyshoal green seed (#16624f).
const light = {
  primary: '#006b56', onPrimary: '#ffffff', primaryContainer: '#9ff2d6', onPrimaryContainer: '#002019',
  secondaryContainer: '#cde8de', onSecondaryContainer: '#07201a',
  surface: '#f5fbf7', surfaceContainerLow: '#eff5f1', surfaceContainer: '#e9efeb',
  surfaceContainerHigh: '#e3eae5', surfaceContainerHighest: '#dee4e0',
  onSurface: '#171d1b', onSurfaceVariant: '#3f4945', outline: '#6f7975', outlineVariant: '#bfc9c4',
  error: '#ba1a1a', onError: '#ffffff', errorContainer: '#ffdad6', onErrorContainer: '#410002',
  warnContainer: '#ffdea6', onWarnContainer: '#271900',
  scrim: 'rgba(0,0,0,0.32)', paper: '#ffffff', ink: '#171d1b',
  groupedBackground: '#f2f4f3', groupedCell: '#ffffff', separator: '#d5dbd8',
};
const dark = {
  primary: '#83d5bb', onPrimary: '#00382c', primaryContainer: '#005141', onPrimaryContainer: '#9ff2d6',
  secondaryContainer: '#334b43', onSecondaryContainer: '#cde8de',
  surface: '#0f1513', surfaceContainerLow: '#171d1b', surfaceContainer: '#1b211f',
  surfaceContainerHigh: '#252b29', surfaceContainerHighest: '#303634',
  onSurface: '#dee4e0', onSurfaceVariant: '#bfc9c4', outline: '#89938e', outlineVariant: '#3f4945',
  error: '#ffb4ab', onError: '#690005', errorContainer: '#93000a', onErrorContainer: '#ffdad6',
  warnContainer: '#5c4300', onWarnContainer: '#ffdea6',
  scrim: 'rgba(0,0,0,0.5)', paper: '#ffffff', ink: '#171d1b',
  groupedBackground: '#000000', groupedCell: '#1c1f1e', separator: '#3a403e',
};

export function palette(scheme) {
  return scheme === 'dark' ? dark : light;
}

export const shape = android
  ? { button: 20, buttonHeight: 40, field: 4, card: 12, sheet: 28, fab: 16 }
  : { button: 12, buttonHeight: 50, field: 10, card: 12, sheet: 14, fab: 28 };

export const mono = Platform.select({ ios: 'Menlo', default: 'monospace' });
