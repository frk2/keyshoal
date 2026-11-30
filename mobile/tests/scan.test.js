// Scanning a QR on the Join and Forgot passphrase screens fills the form.
// The setup QR is the one the Linux app draws (tests/fixtures, checked
// against the GTK renderer by crates/keyshoal-gtk/src/qr.rs). The camera and
// the Rust core are stand-ins: the camera reports what jsQR reads from the
// image, and the core accepts only the fixture's code.
//   npm -w @keyshoal/mobile test
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import React from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react-native';
import jsQR from 'jsqr';
import { PNG } from 'pngjs';
import App from '../App';

const fixtures = join(__dirname, '..', '..', 'tests', 'fixtures');
const SETUP_CODE = readFileSync(join(fixtures, 'linux-setup-qr.txt'), 'utf8').trim();
// The spec's test vector recovery key (docs/spec.md, "Test vectors").
const RECOVERY_QR = 'keyshoal-recovery:810M4GT48N34EJ29995MRKAE9X852MJKAHANCNTRB5D5PQ2XBSFSN3EJ';

function readQr(file) {
  const png = PNG.sync.read(readFileSync(join(fixtures, file)));
  return jsQR(new Uint8ClampedArray(png.data), png.width, png.height)?.data;
}

let mockState = 'noVault';
const mockCamera = { onBarcodeScanned: null };

jest.mock('react-native-safe-area-context', () => require('react-native-safe-area-context/jest/mock').default);
jest.mock('expo-screen-capture', () => ({ usePreventScreenCapture: () => {}, enableAppSwitcherProtectionAsync: async () => {} }));
jest.mock('expo-print', () => ({}));
jest.mock('expo-sharing', () => ({}));
jest.mock('expo-camera', () => {
  const { View } = require('react-native');
  return {
    useCameraPermissions: () => [{ granted: true, canAskAgain: true }, async () => {}],
    CameraView: props => { mockCamera.onBarcodeScanned = props.onBarcodeScanned; return <View testID="camera" />; },
  };
});
jest.mock('../modules/keyshoal-native', () => {
  const reject = text => Promise.reject(Object.assign(new Error(text), { code: 'INPUT' }));
  return {
    allowsScreenshots: () => true,
    lockSettings: () => ({ inactivity: false, background: false, screenLock: true }),
    state: async () => mockState,
    addLockListener: () => ({ remove() {} }),
    // The core trims a setup code; a recovery key ignores case, dashes and spaces.
    checkSetupCode: jest.fn(async code => (code.trim() === mockSetupCode() ? undefined : reject('Not a setup code.'))),
    checkRecoveryKey: jest.fn(async text => (text.startsWith('keyshoal-recovery:') ? undefined : reject('Not a recovery key.'))),
    // The test stops at the call: the stand-in refuses the passphrase.
    join: jest.fn(() => Promise.reject(Object.assign(new Error('Wrong passphrase.'), { code: 'WRONG_PASSPHRASE' }))),
    lock: async () => {},
  };
});
// jest.mock factories may only use names that start with "mock".
const mockSetupCode = () => SETUP_CODE;
const Keyshoal = require('../modules/keyshoal-native');

async function start(state) {
  mockState = state;
  mockCamera.onBarcodeScanned = null;
  await render(<App />);
}

async function scan(data) {
  expect(mockCamera.onBarcodeScanned).toEqual(expect.any(Function));
  await act(async () => { mockCamera.onBarcodeScanned({ type: 'qr', data }); });
}

beforeEach(() => jest.clearAllMocks());

test('the Linux setup QR image reads back as its setup code', () => {
  expect(readQr('linux-setup-qr.png')).toBe(SETUP_CODE);
});

test('a scanned setup QR fills the Join form and joins with that code', async () => {
  await start('noVault');
  await fireEvent.press(screen.getByTestId('welcome-join'));
  await fireEvent.press(screen.getByTestId('join-scan'));
  expect(screen.getByTestId('scan-screen')).toBeTruthy();

  await scan(readQr('linux-setup-qr.png'));

  expect(screen.queryByTestId('scan-screen')).toBeNull();
  expect(screen.getByTestId('join-code').props.value).toBe(SETUP_CODE);
  await fireEvent.changeText(screen.getByTestId('join-pass'), 'a passphrase');
  await fireEvent.press(screen.getByTestId('join-submit'));
  expect(Keyshoal.join).toHaveBeenCalledWith(SETUP_CODE, 'a passphrase');
  expect(screen.getByText('Wrong passphrase.')).toBeTruthy();
});

test('a QR that is not a setup code keeps the camera open and fills nothing', async () => {
  await start('noVault');
  await fireEvent.press(screen.getByTestId('welcome-join'));
  await fireEvent.press(screen.getByTestId('join-scan'));
  await scan('https://example.com/');
  expect(screen.getByTestId('scan-screen')).toBeTruthy();
  expect(screen.getByText('That isn’t a Keyshoal setup QR.')).toBeTruthy();
  await fireEvent.press(screen.getByText('Type it instead'));
  expect(screen.getByTestId('join-code').props.value).toBe('');
});

test('a scanned Emergency Kit QR fills the recovery key', async () => {
  await start('locked');
  await fireEvent.press(screen.getByText('Forgot passphrase?'));
  await fireEvent.press(screen.getByTestId('forgot-scan'));
  await scan(RECOVERY_QR);
  expect(screen.queryByTestId('scan-screen')).toBeNull();
  expect(screen.getByTestId('forgot-key').props.value).toBe(RECOVERY_QR);
});
