# Preserve UniFFI generated bindings and JNA runtime symbols when R8 is enabled later.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.limes.android.ffi.** { *; }
