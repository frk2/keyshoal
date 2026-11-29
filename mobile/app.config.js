// Extends app.json. Builds for automated UI tests set KEYSHOAL_ALLOW_SCREENSHOTS=1
// so the emulator and simulator can capture the screen; every other build keeps
// screen-capture protection (FLAG_SECURE on Android, expo-screen-capture on iOS).
const { withAndroidManifest, withGradleProperties, withInfoPlist } = require('expo/config-plugins');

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

// The Rust core is built for these two ABIs only (mobile/scripts/build-rust-android.sh).
function withAbis(config) {
  return withGradleProperties(config, mod => {
    mod.modResults = mod.modResults.filter(item => item.key !== 'reactNativeArchitectures');
    mod.modResults.push({ type: 'property', key: 'reactNativeArchitectures', value: 'arm64-v8a,x86_64' });
    return mod;
  });
}

module.exports = ({ config }) => withAbis(withScreenshotFlag(config));
