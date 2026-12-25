// JNI of HeicNative: decodes a HEIF still with heic_read, converts it with heic_colour and
// downsamples by pixel centres straight into the Bitmap, with no full size canvas.

#include <android/bitmap.h>
#include <jni.h>

#include <cstddef>
#include <cstdint>
#include <cstring>

#include "heic_colour.h"
#include "heic_read.h"

namespace mlheic {
namespace {

constexpr jint kRefused = 0;
constexpr std::int32_t kOne = 1 << 16;
constexpr std::int32_t kUnit = 1 << 30;
constexpr std::uint32_t kBytesPerPixel = 4;

// EXIF orientation of a display matrix: a, b, c, d of p' = a p + c q, q' = b p + d q.
// Returns 0 for anything but a rotation by quarter turns with an optional mirror.
int exif_orientation(const std::int32_t* matrix) {
  if (!matrix) return 1;
  if (matrix[2] != 0 || matrix[5] != 0 || matrix[8] != kUnit) return 0;
  static constexpr std::int32_t kLinear[8][4] = {
      {kOne, 0, 0, kOne},   {-kOne, 0, 0, kOne}, {-kOne, 0, 0, -kOne}, {kOne, 0, 0, -kOne},
      {0, kOne, kOne, 0},   {0, kOne, -kOne, 0}, {0, -kOne, -kOne, 0}, {0, -kOne, kOne, 0},
  };
  for (int i = 0; i < 8; ++i) {
    if (matrix[0] == kLinear[i][0] && matrix[1] == kLinear[i][1] && matrix[3] == kLinear[i][2] &&
        matrix[4] == kLinear[i][3]) {
      return i + 1;
    }
  }
  return 0;
}

// The source sample under the centre of output pixel `target`.
int source_index(int target, int source_size, int target_size) {
  return static_cast<int>((2 * static_cast<std::int64_t>(target) + 1) * source_size /
                          (2 * static_cast<std::int64_t>(target_size)));
}

// The first output pixel whose source sample is at or after `edge`.
int first_target(int edge, int source_size, int target_size) {
  return static_cast<int>(
      (2 * static_cast<std::int64_t>(edge) * target_size + source_size - 1) /
      (2 * static_cast<std::int64_t>(source_size)));
}

struct Canvas {
  std::uint8_t* pixels;
  std::size_t stride;
  int width;
  int height;
  int source_width;
  int source_height;
  std::int64_t covered = 0;
  int orientation = 0;
};

bool draw_tile(void* user, const AVFrame& frame, int x, int y, const AVPacketSideData* icc,
               const std::int32_t* display) {
  Canvas& canvas = *static_cast<Canvas*>(user);
  const int orientation = exif_orientation(display);
  if (orientation == 0 || (canvas.orientation != 0 && orientation != canvas.orientation)) {
    return false;
  }
  canvas.orientation = orientation;
  if (x < 0 || y < 0 || frame.width <= 0 || frame.height <= 0 ||
      frame.width > canvas.source_width - x || frame.height > canvas.source_height - y) {
    return false;
  }

  Colour colour;
  if (!colour.configure(frame, icc)) return false;

  const int left = first_target(x, canvas.source_width, canvas.width);
  const int right = first_target(x + frame.width, canvas.source_width, canvas.width);
  const int top = first_target(y, canvas.source_height, canvas.height);
  const int bottom = first_target(y + frame.height, canvas.source_height, canvas.height);
  for (int v = top; v < bottom; ++v) {
    const int row = source_index(v, canvas.source_height, canvas.height) - y;
    std::uint8_t* out = canvas.pixels + static_cast<std::size_t>(v) * canvas.stride +
                        static_cast<std::size_t>(left) * kBytesPerPixel;
    for (int u = left; u < right; ++u, out += kBytesPerPixel) {
      colour.pixel(frame, source_index(u, canvas.source_width, canvas.width) - x, row, out);
    }
  }
  // Tiles do not overlap, so the count alone shows a hole.
  canvas.covered += static_cast<std::int64_t>(right - left) * (bottom - top);
  return true;
}

class Lock {
 public:
  Lock(JNIEnv* env, jobject bitmap) : env_(env), bitmap_(bitmap) {
    if (AndroidBitmap_lockPixels(env_, bitmap_, &pixels_) != ANDROID_BITMAP_RESULT_SUCCESS) {
      pixels_ = nullptr;
    }
  }
  ~Lock() {
    if (pixels_) AndroidBitmap_unlockPixels(env_, bitmap_);
  }
  Lock(const Lock&) = delete;
  Lock& operator=(const Lock&) = delete;

  std::uint8_t* pixels() const { return static_cast<std::uint8_t*>(pixels_); }

 private:
  JNIEnv* env_;
  jobject bitmap_;
  void* pixels_ = nullptr;
};

jint decode(JNIEnv* env, jobject input, jint length, jint width, jint height, jobject output) {
  if (!input || !output || length <= 0 || width <= 0 || height <= 0) return kRefused;
  const void* data = env->GetDirectBufferAddress(input);
  if (!data || env->GetDirectBufferCapacity(input) < length) return kRefused;

  AndroidBitmapInfo info{};
  if (AndroidBitmap_getInfo(env, output, &info) != ANDROID_BITMAP_RESULT_SUCCESS ||
      info.format != ANDROID_BITMAP_FORMAT_RGBA_8888 || info.width == 0 || info.height == 0 ||
      info.width > static_cast<std::uint32_t>(width) ||
      info.height > static_cast<std::uint32_t>(height) ||
      info.stride / kBytesPerPixel < info.width) {
    return kRefused;
  }
  const Lock lock(env, output);
  if (!lock.pixels()) return kRefused;

  Canvas canvas{lock.pixels(), info.stride, static_cast<int>(info.width),
                static_cast<int>(info.height), width, height};
  const bool complete =
      read(static_cast<const std::uint8_t*>(data), static_cast<std::size_t>(length), width, height,
           &canvas, draw_tile) &&
      canvas.covered == static_cast<std::int64_t>(canvas.width) * canvas.height;
  if (complete) return canvas.orientation;

  // A refusal leaves no part of the picture behind.
  for (int v = 0; v < canvas.height; ++v) {
    std::memset(canvas.pixels + static_cast<std::size_t>(v) * canvas.stride, 0,
                static_cast<std::size_t>(canvas.width) * kBytesPerPixel);
  }
  return kRefused;
}

// Width in the high 32 bits, height in the low 32 bits.
jlong visible_size(JNIEnv* env, jobject input, jint length) {
  if (!input || length <= 0) return kRefused;
  const void* data = env->GetDirectBufferAddress(input);
  if (!data || env->GetDirectBufferCapacity(input) < length) return kRefused;
  int width = 0;
  int height = 0;
  if (!dimensions(static_cast<const std::uint8_t*>(data), static_cast<std::size_t>(length), &width,
                  &height)) {
    return kRefused;
  }
  return static_cast<jlong>(width) << 32 | static_cast<jlong>(height);
}

}  // namespace
}  // namespace mlheic

extern "C" JNIEXPORT jint JNICALL Java_com_noma4i_medialayer_ui_HeicNative_decode(
    JNIEnv* env, jobject, jobject input, jint length, jint width, jint height, jobject output) {
  return mlheic::decode(env, input, length, width, height, output);
}

extern "C" JNIEXPORT jlong JNICALL Java_com_noma4i_medialayer_ui_HeicNative_dimensions(
    JNIEnv* env, jobject, jobject input, jint length) {
  return mlheic::visible_size(env, input, length);
}
