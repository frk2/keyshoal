// Checks that each expected screenshot exists and is not blank (a screen
// with capture protection on comes out as one flat colour).
//   node mobile/tests/check-screens.mjs <dir> <name>...
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { PNG } from 'pngjs';

const [dir, ...names] = process.argv.slice(2);
let failed = false;
for (const name of names) {
  try {
    const png = PNG.sync.read(readFileSync(join(dir, name + '.png')));
    const colours = new Set();
    for (let i = 0; i < png.data.length && colours.size < 50; i += 4 * 997) colours.add(png.data.readUInt32BE(i));
    if (colours.size < 8) throw new Error('looks blank');
    console.log(`ok ${name} (${png.width}×${png.height})`);
  } catch (error) {
    failed = true;
    console.error(`missing or blank: ${name}: ${error.message}`);
  }
}
process.exit(failed ? 1 : 0);
