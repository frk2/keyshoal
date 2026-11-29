// Printing and sharing the Emergency Kit, after the "Keyshoal keys and
// recovery" mockup: the recovery key in groups, a QR holding only the
// recovery key, and a line to write the passphrase on (see pdf.js).
import { Platform } from 'react-native';
import * as Print from 'expo-print';
import * as Sharing from 'expo-sharing';
import * as Keyshoal from '../modules/keyshoal-native';
import { kitPdf } from './pdf';

export function kitDate(ms) {
  return ms ? new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' }) : '';
}

const BASE64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
function base64(ascii) {
  let out = '';
  for (let i = 0; i < ascii.length; i += 3) {
    const [a, b, c] = [ascii.charCodeAt(i), ascii.charCodeAt(i + 1), ascii.charCodeAt(i + 2)];
    const n = (a << 16) | ((b || 0) << 8) | (c || 0);
    out += BASE64[(n >> 18) & 63] + BASE64[(n >> 12) & 63] + (i + 1 < ascii.length ? BASE64[(n >> 6) & 63] : '=') + (i + 2 < ascii.length ? BASE64[n & 63] : '=');
  }
  return out;
}

const pdfBase64 = kit => base64(kitPdf(kit, kitDate(kit.createdAtMs)));

const FILE = 'Keyshoal Emergency Kit.pdf';

// Print and share both take a file in the app's cache: its name becomes the
// print job's name, so the PDF is never passed as a data URI (which would put
// the PDF itself, recovery key included, in the job name). The app deletes
// it when the sheet is done, when it comes back to the foreground, and on lock.

/** Opens the share sheet (Save to Files, Drive, print…) with the kit PDF. */
export async function shareKitPdf(kit) {
  const uri = await Keyshoal.writeCacheFile(FILE, pdfBase64(kit));
  try {
    await Sharing.shareAsync(uri, { mimeType: 'application/pdf', UTI: 'com.adobe.pdf', dialogTitle: 'Save your Emergency Kit' });
  } finally {
    if (Platform.OS === 'ios') await Keyshoal.removeCacheFile(uri).catch(() => {});
  }
}

/** Opens the system print dialog with the kit PDF. No WebView renders it. */
export async function printKit(kit) {
  const uri = await Keyshoal.writeCacheFile(FILE, pdfBase64(kit));
  try {
    await Print.printAsync({ uri });
  } finally {
    // Android resolves as soon as the dialog opens and reads the file later;
    // the app deletes it when it is back in front instead.
    if (Platform.OS === 'ios') await Keyshoal.removeCacheFile(uri).catch(() => {});
  }
}
