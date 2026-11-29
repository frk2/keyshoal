// QR codes drawn from the `qrcode` package's matrix: as React Native views
// (one view per horizontal run of dark modules) and as SVG for the kit PDF.
import React, { useMemo } from 'react';
import { View } from 'react-native';
import QRCode from 'qrcode/lib/core/qrcode';

function matrix(text) {
  const { modules } = QRCode.create(text, { errorCorrectionLevel: 'M' });
  return { size: modules.size, dark: (x, y) => modules.get(y, x) };
}

function runs(text) {
  const { size, dark } = matrix(text);
  const out = [];
  for (let y = 0; y < size; y++) {
    let x = 0;
    while (x < size) {
      if (!dark(x, y)) { x++; continue; }
      const start = x;
      while (x < size && dark(x, y)) x++;
      out.push([start, y, x - start]);
    }
  }
  return { size, runs: out };
}

export function Qr({ value, size = 220, testID, accessibilityLabel }) {
  const code = useMemo(() => runs(value), [value]);
  const quiet = 4;
  const unit = size / (code.size + quiet * 2);
  return <View testID={testID} accessible accessibilityRole="image" accessibilityLabel={accessibilityLabel}
    style={{ width: size, height: size, backgroundColor: '#fff', borderRadius: 8 }}>
    {code.runs.map(([x, y, w]) => <View key={x + ',' + y} style={{
      position: 'absolute', backgroundColor: '#000',
      left: (x + quiet) * unit, top: (y + quiet) * unit, width: w * unit + 0.5, height: unit + 0.5,
    }} />)}
  </View>;
}

export function qrSvg(value, size = 150) {
  const code = runs(value);
  const quiet = 4;
  const total = code.size + quiet * 2;
  const path = code.runs.map(([x, y, w]) => `M${x + quiet} ${y + quiet}h${w}v1h-${w}z`).join('');
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${total} ${total}" shape-rendering="crispEdges"><rect width="${total}" height="${total}" fill="#fff"/><path d="${path}" fill="#000"/></svg>`;
}
