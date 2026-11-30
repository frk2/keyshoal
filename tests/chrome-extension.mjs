// The extension's fixed ID and the native host manifest the packages
// install, for the tests. No dependencies, so the .deb check can use it
// before npm ci.
import assert from 'node:assert/strict';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

/**
 * The extension's ID, from the public key in its manifest: the first 32 hex
 * digits of the key's SHA-256, written with the letters a to p.
 */
export function extensionId(extension = path.resolve('extension')) {
  const { key } = JSON.parse(readFileSync(path.join(extension, 'manifest.json'), 'utf8'));
  assert.ok(key, 'The extension manifest has no "key", so its ID would depend on its folder.');
  return createHash('sha256').update(Buffer.from(key, 'base64')).digest('hex').slice(0, 32)
    .replace(/[0-9a-f]/g, hex => String.fromCharCode(97 + Number.parseInt(hex, 16)));
}

/** The host manifest the packages install, for `relay` (absolute on Linux, relative on Windows). */
export function hostManifest(relay, id = extensionId()) {
  return {
    name: 'com.keyshoal.desktop', description: 'Keyshoal local vault bridge', path: relay, type: 'stdio',
    allowed_origins: ['chrome-extension://' + id + '/']
  };
}
