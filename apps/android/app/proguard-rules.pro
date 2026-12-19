# Preserve generic signatures, inner classes, exceptions, and runtime annotations (e.g. JNA @Structure.FieldOrder).
-keepattributes Signature,InnerClasses,EnclosingMethod,Exceptions,*Annotation*

# Preserve UniFFI generated bindings, callback listeners, and JNA runtime symbols when R8 is enabled.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.limes.android.ffi.** { *; }
-keep class * implements com.limes.android.ffi.CoreEventListener { *; }
-keepnames class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.Structure {
    <fields>;
    <init>(...);
    <methods>;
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
