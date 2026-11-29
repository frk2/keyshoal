// The Emergency Kit as a one-page PDF, written directly: text in the PDF
// standard fonts, the dashed recovery-key box, a passphrase line and the QR
// as filled squares. No WebView renders it, so nothing outside the app sees
// the kit before the user prints or shares it.
import QRCode from 'qrcode/lib/core/qrcode';

const PAGE_W = 595; // A4 in points
const PAGE_H = 842;
const MARGIN = 56;

/** Text the standard fonts can draw: Latin letters keep their base letter, the rest become "?". */
function latin(text) {
  return String(text).normalize('NFKD').replace(/[̀-ͯ]/g, '')
    .replace(/[‘’]/g, "'").replace(/[“”]/g, '"').replace(/[–—]/g, '-').replace(/·/g, '-')
    .replace(/[^\x20-\x7e]/g, '?');
}

const pdfString = text => '(' + latin(text).replace(/[\\()]/g, c => '\\' + c) + ')';

/** Greedy wrap with Helvetica's average width; good enough for short paragraphs. */
function wrap(text, size, width) {
  const max = Math.floor(width / (size * 0.5));
  const lines = [];
  let line = '';
  for (const word of latin(text).split(' ')) {
    if ((line + ' ' + word).trim().length > max) { lines.push(line); line = word; } else line = (line + ' ' + word).trim();
  }
  if (line) lines.push(line);
  return lines;
}

export function kitPdf(kit, created) {
  const ops = [];
  const text = (font, size, x, y, value) => ops.push(`BT /${font} ${size} Tf ${x} ${y} Td ${pdfString(value)} Tj ET`);
  let y = PAGE_H - MARGIN - 20;

  // QR in the top right, holding only the recovery key.
  const { modules } = QRCode.create(kit.qrPayload, { errorCorrectionLevel: 'M' });
  const qrSize = 120;
  const unit = qrSize / (modules.size + 8);
  const qrX = PAGE_W - MARGIN - qrSize;
  const qrY = PAGE_H - MARGIN - qrSize;
  ops.push('0 g');
  for (let row = 0; row < modules.size; row++) {
    let col = 0;
    while (col < modules.size) {
      if (!modules.get(row, col)) { col++; continue; }
      const start = col;
      while (col < modules.size && modules.get(row, col)) col++;
      const x = qrX + (start + 4) * unit;
      const top = qrY + qrSize - (row + 4) * unit;
      ops.push(`${x.toFixed(2)} ${(top - unit).toFixed(2)} ${((col - start) * unit).toFixed(2)} ${unit.toFixed(2)} re f`);
    }
  }

  text('F2', 22, MARGIN, y, 'Keyshoal Emergency Kit');
  y -= 22;
  ops.push('0.33 g');
  text('F1', 12, MARGIN, y, `${kit.vaultName} - created ${created}`);
  ops.push('0 g');
  y = qrY - 36;

  text('F1', 13, MARGIN, y, 'Recovery key');
  y -= 16;
  const rows = [];
  for (let i = 0; i < kit.groups.length; i += 5) rows.push(kit.groups.slice(i, i + 5).join('-') + (i + 5 < kit.groups.length ? '-' : ''));
  const boxH = rows.length * 30 + 24;
  ops.push('0.45 G 1.2 w [5 3] 0 d');
  ops.push(`${MARGIN} ${y - boxH} ${PAGE_W - 2 * MARGIN} ${boxH} re S`);
  ops.push('[] 0 d');
  rows.forEach((row, i) => {
    const width = row.length * 18 * 0.6;
    text('F3', 18, (PAGE_W - width) / 2, y - 34 - i * 30, row);
  });
  y -= boxH + 34;

  text('F1', 13, MARGIN, y, 'Passphrase (write it here, or keep it only in your head)');
  y -= 34;
  ops.push('0.6 G 0.8 w');
  ops.push(`${MARGIN} ${y} m ${PAGE_W - MARGIN} ${y} l S`);
  y -= 36;

  ops.push('0.33 g');
  const note = 'Print this or save the PDF somewhere offline, apart from your devices. Keyshoal can\'t recover your vault ' +
    'without your passphrase or this key. If you forget the passphrase, choose "Forgot passphrase?" on the unlock screen ' +
    'and type this key, or scan the QR, which holds only the recovery key.';
  for (const line of wrap(note, 11, PAGE_W - 2 * MARGIN)) { text('F1', 11, MARGIN, y, line); y -= 15; }

  const content = ops.join('\n');
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${PAGE_W} ${PAGE_H}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R /F2 6 0 R /F3 7 0 R >> >> >>`,
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>',
    `<< /Title ${pdfString('Keyshoal Emergency Kit')} /Producer (Keyshoal) >>`,
  ];
  let pdf = '%PDF-1.4\n';
  const offsets = [];
  objects.forEach((body, i) => { offsets.push(pdf.length); pdf += `${i + 1} 0 obj\n${body}\nendobj\n`; });
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const offset of offsets) pdf += String(offset).padStart(10, '0') + ' 00000 n \n';
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R /Info ${objects.length} 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return pdf; // ASCII only
}
