// Extends app.json.
//
// Screen-capture protection (FLAG_SECURE on Android, expo-screen-capture on
// iOS) is on in every build unless the build itself turns it off for UI
// tests, so one generated project makes both kinds of build:
// - Android: ./gradlew assembleRelease -PkeyshoalAllowScreenshots=true
// - iOS:     xcodebuild … KEYSHOAL_ALLOW_SCREENSHOTS=YES
// The app reads the result from its manifest or Info.plist; there is no
// runtime switch.
const {
  withAndroidManifest, withAppBuildGradle, withGradleProperties, withInfoPlist,
} = require('expo/config-plugins');

const FLAG = 'app.keyshoal.ALLOW_SCREENSHOTS';

function withScreenshotFlag(config) {
  config = withAndroidManifest(config, mod => {
    const app = mod.modResults.manifest.application[0];
    app['meta-data'] = (app['meta-data'] ?? []).filter(m => m.$['android:name'] !== FLAG);
    app['meta-data'].push({ $: { 'android:name': FLAG, 'android:value': '${keyshoalAllowScreenshots}' } });
    return mod;
  });
  config = withAppBuildGradle(config, mod => {
    const line = "        manifestPlaceholders.put('keyshoalAllowScreenshots', project.findProperty('keyshoalAllowScreenshots') == 'true' ? 'true' : 'false')";
    if (!mod.modResults.contents.includes('keyshoalAllowScreenshots')) {
      mod.modResults.contents = mod.modResults.contents.replace(/defaultConfig\s*\{\n/, match => match + line + '\n');
    }
    return mod;
  });
  return withInfoPlist(config, mod => {
    mod.modResults.KeyshoalAllowScreenshots = '$(KEYSHOAL_ALLOW_SCREENSHOTS)';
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
