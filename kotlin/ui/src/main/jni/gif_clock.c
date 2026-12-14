// GIF frames by AImageDecoder: open, the decode loop of one paint in one JNI call, delete. Built as libgifclock.so by Android.mk.
#include <android/imagedecoder.h>
#include <jni.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

// Own errors sit far below the ANDROID_IMAGE_DECODER_* results, which pass through unchanged.
#define GIF_CLOCK_NULL (-1000)
#define GIF_CLOCK_ARGUMENT (-1001)
#define GIF_CLOCK_LENGTH (-1002)

static void throw_illegal_state(JNIEnv *env, const char *call, int result) {
  char message[96];
  snprintf(message, sizeof(message), "%s returned %d", call, result);
  jclass type = (*env)->FindClass(env, "java/lang/IllegalStateException");
  if (type != NULL) (*env)->ThrowNew(env, type, message);
}

// Opens a decoder over the direct `input`, which it borrows until delete, scaled to `width` x `height`. A failure throws and returns 0; a tagged pointer may be negative, so only 0 means none.
JNIEXPORT jlong JNICALL Java_com_noma4i_medialayer_ui_GifClockNative_open(JNIEnv *env, jobject self, jobject input, jint width, jint height) {
  (void)self;
  void *bytes = input == NULL ? NULL : (*env)->GetDirectBufferAddress(env, input);
  jlong length = input == NULL ? -1 : (*env)->GetDirectBufferCapacity(env, input);
  if (bytes == NULL || length <= 0 || (uint64_t)length > SIZE_MAX || width <= 0 || height <= 0) {
    throw_illegal_state(env, "open arguments", GIF_CLOCK_ARGUMENT);
    return 0;
  }
  AImageDecoder *decoder = NULL;
  int result = AImageDecoder_createFromBuffer(bytes, (size_t)length, &decoder);
  if (result != ANDROID_IMAGE_DECODER_SUCCESS || decoder == NULL) {
    throw_illegal_state(env, "createFromBuffer", result);
    return 0;
  }
  const AImageDecoderHeaderInfo *header = AImageDecoder_getHeaderInfo(decoder);
  if (width != AImageDecoderHeaderInfo_getWidth(header) || height != AImageDecoderHeaderInfo_getHeight(header)) {
    result = AImageDecoder_setTargetSize(decoder, width, height);
    if (result != ANDROID_IMAGE_DECODER_SUCCESS) {
      AImageDecoder_delete(decoder);
      throw_illegal_state(env, "setTargetSize", result);
      return 0;
    }
  }
  return (jlong)(intptr_t)decoder;
}

JNIEXPORT void JNICALL Java_com_noma4i_medialayer_ui_GifClockNative_delete(JNIEnv *env, jobject self, jlong handle) {
  (void)env;
  (void)self;
  if (handle != 0) AImageDecoder_delete((AImageDecoder *)(intptr_t)handle);
}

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
