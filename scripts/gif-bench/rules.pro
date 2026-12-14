# Diagnostic GIF clock bench: replaces kotlin/ui/rules.pro in a temporary checkout only.
# The instrumentation and the test run from the minified app itself, so nothing they reach by name may be renamed or removed.
-keepattributes *Annotation*,InnerClasses,EnclosingMethod,Signature
-keep class androidx.test.** { *; }
-keep class org.junit.** { *; }
-keep class junit.** { *; }
-keep class org.hamcrest.** { *; }
-keep class com.noma4i.medialayer.ui.GifClockDeviceTest { *; }
-keep class com.noma4i.medialayer.ui.GifBitmapDeviceTest { *; }
-keep class com.noma4i.medialayer.ui.GifAarTest { *; }
-keep class com.noma4i.medialayer.ui.CameraAarTest { *; }

# check=idle reads the internal clock by reflection. Diagnostic APK only.
-keep class com.noma4i.medialayer.ui.GifClock { *; }

# JNA reads interface and method names at run time.
-keep class com.sun.jna.** { *; }
-keep interface * extends com.sun.jna.Library { *; }

# AImageDecoder borrows the buffer until delete. Check the input field in the release mapping.
-keepclassmembers class com.noma4i.medialayer.ui.NativeGifPainter { java.nio.ByteBuffer input; }

# The test compares this class by name.
-keepnames class coil3.size.ScaleDrawable

-dontwarn java.awt.**
-dontwarn java.lang.management.**
-dontwarn javax.lang.model.**
-dontwarn com.google.errorprone.annotations.**
