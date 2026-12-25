# libgifclock.so binds by the JNI name of this class and its methods.
-keep class com.noma4i.medialayer.ui.GifClockNative { *; }

# libmlheic.so binds by the JNI name of this class and its methods.
-keep class com.noma4i.medialayer.ui.HeicNative { *; }

# AImageDecoder borrows the buffer until delete, so the field that holds it stays.
-keepclassmembers class com.noma4i.medialayer.ui.GifPixels { java.nio.ByteBuffer input; }
