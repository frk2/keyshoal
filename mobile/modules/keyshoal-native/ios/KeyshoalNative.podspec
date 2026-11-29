Pod::Spec.new do |s|
  s.name             = 'KeyshoalNative'
  s.version          = '0.3.0'
  s.summary          = 'The Keyshoal Rust core (keyshoal-ffi) and Bonjour peer sync for the Expo app'
  s.homepage         = 'https://github.com/frk2/keyshoal'
  s.author           = 'Keyshoal contributors'
  s.license          = { :type => 'MIT' }
  s.platforms        = { :ios => '16.4' }
  s.source           = { :git => 'https://github.com/frk2/keyshoal.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  # Generated/ comes from mobile/scripts/build-rust-ios.sh: the UniFFI Swift
  # bindings, their C header and module map, and the static XCFramework.
  s.source_files     = '*.swift', 'Generated/keyshoal_ffi.swift'
  s.preserve_paths   = 'Generated/include/*'
  s.vendored_frameworks = 'Generated/KeyshoalFFI.xcframework'
  s.pod_target_xcconfig = {
    'SWIFT_INCLUDE_PATHS' => '$(PODS_TARGET_SRCROOT)/Generated/include',
    'HEADER_SEARCH_PATHS' => '$(PODS_TARGET_SRCROOT)/Generated/include'
  }
  s.swift_version    = '5.9'
end
