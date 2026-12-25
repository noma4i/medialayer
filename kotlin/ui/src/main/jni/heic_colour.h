#ifndef MLHEIC_HEIC_COLOUR_H_
#define MLHEIC_HEIC_COLOUR_H_

#include <array>
#include <cstdint>

extern "C" {
#include <libavcodec/packet.h>
#include <libavutil/frame.h>
}

namespace mlheic {

// Converts 4:2:0 HEVC samples to 8 bit sRGB with alpha 255. No heap work.
class Colour {
 public:
  // Takes the sample format, range, matrix and colour of `frame`. A non-null `icc`
  // replaces the primaries and transfer of the frame. False refuses the picture.
  bool configure(const AVFrame& frame, const AVPacketSideData* icc);

  // Writes 4 bytes. Call only after `configure` returned true, with a frame of the
  // same format and colour, and with x and y inside that frame.
  void pixel(const AVFrame& frame, int x, int y, std::uint8_t* rgba) const;

  static constexpr int kSteps = 1024;
  // Linear light at kSteps + 1 evenly spaced signal values.
  using Curve = std::array<float, kSteps + 1>;

 private:
  enum class Transform { kNone, kMatrix, kHlg, kPq };

  bool read_samples(const AVFrame& frame);
  bool read_icc(const std::uint8_t* data, std::size_t size);
  bool read_nclx(const AVFrame& frame);

  Transform transform_ = Transform::kNone;
  bool wide_ = false;
  float luma_offset_ = 0;
  float luma_scale_ = 0;
  float chroma_offset_ = 0;
  float chroma_scale_ = 0;
  float cr_to_r_ = 0;
  float cb_to_g_ = 0;
  float cr_to_g_ = 0;
  float cb_to_b_ = 0;
  // Linear source RGB to linear sRGB, row by row.
  std::array<float, 9> matrix_{};
  std::array<Curve, 3> curves_{};
  const std::uint8_t* cube_ = nullptr;
};

}  // namespace mlheic

#endif  // MLHEIC_HEIC_COLOUR_H_
