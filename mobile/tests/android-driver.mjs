// A small UI driver for the Android app over adb and uiautomator, with no
// test hooks in the app: React Native testIDs appear as resource-ids.
// Typed values go to `adb shell input text` and are never printed.
import { execFile } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { promisify } from 'node:util';

const run = promisify(execFile);
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

export const PACKAGE = 'app.keyshoal.vault';

function decode(value) {
  return value.replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&#10;/g, '\n').replace(/&amp;/g, '&');
}

function parse(xml) {
  const nodes = [];
  for (const match of xml.matchAll(/<node ([^>]*?)\/?>/g)) {
    const attrs = {};
    for (const [, key, value] of match[1].matchAll(/([\w-]+)="([^"]*)"/g)) attrs[key] = decode(value);
    const [x1, y1, x2, y2] = (attrs.bounds?.match(/\d+/g) ?? [0, 0, 0, 0]).map(Number);
    nodes.push({
      id: attrs['resource-id'] ?? '', text: attrs.text ?? '', desc: attrs['content-desc'] ?? '',
      enabled: attrs.enabled === 'true', password: attrs.password === 'true', className: attrs.class ?? '',
      x1, y1, x2, y2, cx: Math.round((x1 + x2) / 2), cy: Math.round((y1 + y2) / 2),
    });
  }
  return nodes;
}

export class Device {
  constructor(serial, { evidence, prefix = '' } = {}) {
    this.serial = serial;
    this.evidence = evidence;
    this.prefix = prefix;
  }

  adb(...args) {
    return run('adb', ['-s', this.serial, ...args], { maxBuffer: 64 << 20, encoding: 'buffer' }).then(r => r.stdout);
  }

  async shell(...args) {
    return (await this.adb('shell', ...args)).toString();
  }

  async dump() {
    for (let attempt = 0; attempt < 5; attempt++) {
      try {
        const xml = (await this.adb('exec-out', 'uiautomator', 'dump', '/dev/tty')).toString();
        const nodes = parse(xml);
        // A loaded CI emulator can show "System UI isn't responding": wait for it.
        if (nodes.some(n => /isn.t responding/i.test(n.text))) {
          const wait = nodes.find(n => /^Wait$/i.test(n.text));
          if (wait) {
            console.log(`  ${this.serial}: dismissed a "not responding" dialog`);
            await this.shell('input', 'tap', String(wait.cx), String(wait.cy));
            await sleep(1000);
            continue;
          }
        }
        if (nodes.length) return nodes;
      } catch { /* the window was changing */ }
      await sleep(300);
    }
    throw new Error('uiautomator returned no window');
  }

  async find(id, nodes) {
    return (nodes ?? await this.dump()).find(n => n.id === id) ?? null;
  }

  async findText(pattern, nodes) {
    const re = pattern instanceof RegExp ? pattern : new RegExp(pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'i');
    return (nodes ?? await this.dump()).find(n => re.test(n.text) || re.test(n.desc)) ?? null;
  }

  /** Waits for an element by testID, scrolling the screen if it is below the fold. */
  async waitFor(id, { timeout = 20_000, scroll = true } = {}) {
    const end = Date.now() + timeout;
    let swipes = 0;
    while (Date.now() < end) {
      const nodes = await this.dump();
      const node = nodes.find(n => n.id === id);
      if (node && node.y2 > node.y1) return node;
      if (scroll && swipes < 4 && nodes.some(n => n.className.endsWith('ScrollView'))) {
        swipes++;
        await this.swipeUp();
      } else {
        await sleep(400);
      }
    }
    throw new Error(`${this.serial}: ${id} did not appear`);
  }

  async waitForText(pattern, { timeout = 20_000 } = {}) {
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      const node = await this.findText(pattern);
      if (node) return node;
      await sleep(400);
    }
    throw new Error(`${this.serial}: text ${pattern} did not appear`);
  }

  async waitGone(id, { timeout = 20_000 } = {}) {
    const end = Date.now() + timeout;
    while (Date.now() < end) {
      if (!(await this.find(id))) return;
      await sleep(400);
    }
    throw new Error(`${this.serial}: ${id} did not go away`);
  }

  async swipeUp() {
    const size = (await this.shell('wm', 'size')).match(/(\d+)x(\d+)/);
    const [w, h] = size ? [Number(size[1]), Number(size[2])] : [1080, 2400];
    await this.shell('input', 'swipe', String(w / 2), String(h * 0.7), String(w / 2), String(h * 0.35), '300');
    await sleep(500);
  }

  async tap(id, options) {
    // The keyboard moves the layout and covers the footer; close it first.
    await this.hideKeyboard();
    const node = await this.waitFor(id, options);
    if (!node.enabled) throw new Error(`${this.serial}: ${id} is disabled`);
    await this.shell('input', 'tap', String(node.cx), String(node.cy));
    await sleep(350);
  }

  async tapText(pattern) {
    const node = await this.waitForText(pattern);
    await this.shell('input', 'tap', String(node.cx), String(node.cy));
    await sleep(350);
  }

  /**
   * Types into a field. The value is passed to adb only. A secure field is
   * read back through its Show toggle (in memory, never printed) and typed
   * again if the keyboard dropped or added a character.
   */
  async type(id, value) {
    for (let attempt = 0; attempt < 3; attempt++) {
      if (attempt) await this.clear(id);
      await this.tap(id);
      await sleep(300);
      // Short chunks: React Native's controlled inputs drop keys typed too fast.
      for (let i = 0; i < value.length; i += 4) {
        const chunk = value.slice(i, i + 4);
        const escaped = chunk.replace(/[\\'"`$&|;<>()!*?#~]/g, c => '\\' + c).replace(/ /g, '%s');
        await this.shell('input', 'text', escaped);
        await sleep(120);
      }
      await sleep(250);
      if (await this.typedCorrectly(id, value)) return;
    }
    throw new Error(`${this.serial}: could not type into ${id}`);
  }

  async typedCorrectly(id, value) {
    const field = await this.find(id);
    if (!field) return true;
    if (!field.password) return field.text === value || !field.text;
    const show = await this.find(id + '-show');
    if (!show) return true;
    await this.tap(id + '-show');
    const text = (await this.find(id))?.text ?? '';
    await this.tap(id + '-show');
    return text === value || text === value.toUpperCase();
  }

  async clear(id) {
    await this.tap(id);
    await this.shell('input', 'keyevent', 'KEYCODE_MOVE_END');
    for (let i = 0; i < 3; i++) await this.shell('input', 'keyevent', ...Array(40).fill('KEYCODE_DEL'));
  }

  async hideKeyboard() {
    const state = await this.shell('dumpsys input_method | grep -m1 mInputShown || true').catch(() => '');
    const shown = state.includes('mInputShown=true');
    // BACK closes only the keyboard while it is shown; ESC would leave touch mode.
    if (shown) {
      await this.shell('input', 'keyevent', 'KEYCODE_BACK');
      // A key event leaves touch mode, which draws focus boxes; a tap on the
      // status bar returns to touch mode without touching the app.
      await this.shell('input', 'tap', '540', '8');
    }
    await sleep(300);
  }

  async back() {
    await this.shell('input', 'keyevent', 'KEYCODE_BACK');
    await sleep(500);
  }

  async enabled(id) {
    return (await this.waitFor(id)).enabled;
  }

  async text(id) {
    const node = await this.waitFor(id);
    return node.text || node.desc;
  }

  async screenshot(name) {
    await this.hideKeyboard();
    await sleep(700);
    const png = await this.adb('exec-out', 'screencap', '-p');
    if (this.evidence) {
      mkdirSync(this.evidence, { recursive: true });
      writeFileSync(join(this.evidence, this.prefix + name + '.png'), png);
    }
    console.log(`  screenshot ${this.prefix}${name}`);
    return png;
  }

  async launch({ clear = false } = {}) {
    if (clear) await this.shell('pm', 'clear', PACKAGE);
    await this.shell('am', 'force-stop', PACKAGE);
    await this.shell('am', 'start', '-W', '-n', PACKAGE + '/.MainActivity');
    await sleep(1500);
  }
}

/** On a failure, saves what each device shows and names its visible texts, for the CI artifact. */
export async function onFailure(devices, error) {
  console.error(error.message);
  for (const device of devices) {
    try {
      const nodes = await device.dump();
      const texts = nodes.filter(n => n.text && !n.password).map(n => n.text).slice(0, 25);
      console.error(`${device.serial} shows: ${JSON.stringify(texts)}`);
      await device.screenshot('failure-' + device.serial);
    } catch (failure) {
      console.error(`${device.serial}: no failure capture (${failure.message})`);
    }
  }
  process.exit(1);
}

export async function step(name, body) {
  const started = Date.now();
  process.stdout.write(`• ${name}\n`);
  await body();
  console.log(`  ok (${((Date.now() - started) / 1000).toFixed(1)} s)`);
}

export function assert(condition, text) {
  if (!condition) throw new Error('Assertion failed: ' + text);
}
