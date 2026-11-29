# JNA and the UniFFI bindings are reached by reflection and from native code.
-dontwarn java.awt.**
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-keep class uniffi.keyshoal_ffi.** { *; }
