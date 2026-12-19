# Preserve UniFFI generated bindings and JNA runtime symbols when R8 is enabled.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.limes.android.ffi.** { *; }
-keepnames class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.Structure {
    public <fields>;
    public <methods>;
}
-keepclassmembers class * implements com.sun.jna.Callback {
    *;
}
-dontwarn java.awt.**
-dontwarn javax.naming.**
-dontwarn org.osgi.**
-dontwarn com.sun.jna.**

# Preserve pure-Java ZXing QR classes
-keep class com.google.zxing.** { *; }
