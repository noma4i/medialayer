// Diagnostic GIF clock bench: the decode loop of one paint in one JNI call.
// Build: clang --target=aarch64-linux-android33 -O2 -fPIC -shared -o libgifclock.so gif_clock.c -ljnigraphics
#include <android/imagedecoder.h>
#include <jni.h>
#include <stddef.h>
#include <stdint.h>

// Own errors sit far below the ANDROID_IMAGE_DECODER_* results, which pass through unchanged.
#define GIF_CLOCK_NULL (-1000)
#define GIF_CLOCK_ARGUMENT (-1001)
#define GIF_CLOCK_LENGTH (-1002)

// Decodes every frame after `previous` up to `index` into `output`, rewinding first when `index` is behind. Returns the decoded count.
JNIEXPORT jint JNICALL Java_com_noma4i_medialayer_ui_GifClockNative_decodeFrames(JNIEnv *env, jobject self, jlong handle, jint previous, jint index, jobject output, jint stride, jint height) {
  (void)self;
  AImageDecoder *decoder = (AImageDecoder *)(intptr_t)handle;
  if (decoder == NULL || output == NULL) return GIF_CLOCK_NULL;
  if (previous < -1 || index < 0 || stride <= 0 || height <= 0) return GIF_CLOCK_ARGUMENT;
  if ((size_t)height > SIZE_MAX / (size_t)stride) return GIF_CLOCK_LENGTH;
  size_t size = (size_t)stride * (size_t)height;
  void *pixels = (*env)->GetDirectBufferAddress(env, output);
  jlong capacity = (*env)->GetDirectBufferCapacity(env, output);
  if (pixels == NULL) return GIF_CLOCK_NULL;
  if (capacity < 0 || (uint64_t)capacity < (uint64_t)size) return GIF_CLOCK_LENGTH;

  jint decoded = previous;
  jint count = 0;
  if (index < decoded) {
    int result = AImageDecoder_rewind(decoder);
    if (result != ANDROID_IMAGE_DECODER_SUCCESS) return result;
    decoded = -1;
  }
  while (decoded < index) {
    if (decoded >= 0) {
      int result = AImageDecoder_advanceFrame(decoder);
      if (result != ANDROID_IMAGE_DECODER_SUCCESS) return result;
    }
    decoded += 1;
    int result = AImageDecoder_decodeImage(decoder, pixels, (size_t)stride, size);
    if (result != ANDROID_IMAGE_DECODER_SUCCESS) return result;
    count += 1;
  }
  return count;
}
