// The Emergency Kit as a printable page, after the "Keyshoal keys and
// recovery" mockup: the recovery key in groups, a QR holding only the
// recovery key, and a line to write the passphrase on.
import * as Print from 'expo-print';
import * as Sharing from 'expo-sharing';
import * as Keyshoal from '../modules/keyshoal-native';
import { qrSvg } from './qr';

const escape = text => String(text).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

export function kitDate(ms) {
  return ms ? new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' }) : '';
}

export function kitHtml(kit) {
  const rows = [];
  for (let i = 0; i < kit.groups.length; i += 5) rows.push(kit.groups.slice(i, i + 5).join('-'));
  return `<!doctype html><html><head><meta charset="utf-8"><style>
  @page { margin: 18mm; }
  body { font: 12pt -apple-system, Roboto, "Helvetica Neue", Arial, sans-serif; color: #171d1b; }
  .sheet { border: 1px solid #bbb; padding: 26px 30px; max-width: 520px; }
  .qr { float: right; margin: 0 0 12px 16px; }
  h1 { font-size: 20pt; margin: 0; }
  .mut { color: #555; }
  .key { font: 600 16pt Menlo, "Roboto Mono", monospace; letter-spacing: .05em; line-height: 1.9;
         margin: 14px 0; padding: 10px; border: 1.5px dashed #888; text-align: center; clear: both; }
  .line { border-bottom: 1px solid #999; height: 26px; margin: 4px 0 16px; }
  small { font-size: 9.5pt; }
  </style></head><body><div class="sheet">
  <div class="qr">${qrSvg(kit.qrPayload, 120)}</div>
  <h1>Keyshoal Emergency Kit</h1>
  <div class="mut">${escape(kit.vaultName)} · created ${escape(kitDate(kit.createdAtMs))}</div>
  <p style="margin-top:18px">Recovery key</p>
  <div class="key">${rows.map(escape).join('-<br>')}</div>
  <p>Passphrase (write it here, or keep it only in your head)</p>
  <div class="line"></div>
  <p class="mut"><small>Print this or save the PDF somewhere offline, apart from your devices.
  Keyshoal can't recover your vault without your passphrase or this key. If you forget the
  passphrase, choose “Forgot passphrase?” on the unlock screen and type this key, or scan the QR,
  which holds only the recovery key.</small></p>
  </div></body></html>`;
}

/** Writes the kit PDF, opens the share sheet (Save to Files, Drive, AirDrop, print…), then deletes the file. */
export async function shareKitPdf(kit) {
  const { uri } = await Print.printToFileAsync({ html: kitHtml(kit) });
  try {
    await Sharing.shareAsync(uri, { mimeType: 'application/pdf', UTI: 'com.adobe.pdf', dialogTitle: 'Save your Emergency Kit' });
  } finally {
    await Keyshoal.removeCacheFile(uri).catch(() => {});
  }
}

export const printKit = kit => Print.printAsync({ html: kitHtml(kit) });
