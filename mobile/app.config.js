// Extends app.json. Builds for automated UI tests set KEYSHOAL_ALLOW_SCREENSHOTS=1
// so the emulator and simulator can capture the screen; every other build keeps
// screen-capture protection (FLAG_SECURE on Android, expo-screen-capture on iOS).
const { withAndroidManifest, withInfoPlist } = require('expo/config-plugins');

const allow = process.env.KEYSHOAL_ALLOW_SCREENSHOTS === '1';

function withScreenshotFlag(config) {
  config = withAndroidManifest(config, mod => {
    const app = mod.modResults.manifest.application[0];
    app['meta-data'] = (app['meta-data'] ?? []).filter(m => m.$['android:name'] !== 'app.keyshoal.ALLOW_SCREENSHOTS');
    if (allow) app['meta-data'].push({ $: { 'android:name': 'app.keyshoal.ALLOW_SCREENSHOTS', 'android:value': 'true' } });
    return mod;
  });
  return withInfoPlist(config, mod => {
    if (allow) mod.modResults.KeyshoalAllowScreenshots = true;
    else delete mod.modResults.KeyshoalAllowScreenshots;
    return mod;
  });
}

module.exports = ({ config }) => withScreenshotFlag({
  ...config,
  name: allow ? 'Keyshoal (test)' : config.name,
});
