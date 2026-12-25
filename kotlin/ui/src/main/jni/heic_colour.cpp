// Colour conversion of HEVC stills to sRGB: YUV matrix, then ICC or nclx colour.

#include "heic_colour.h"

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <utility>

// Two RGB8 grids, HLG of 33 x 33 x 33 first and PQ of 57 x 57 x 57 second, red varies
// fastest. Each maps a BT.2020 signal to sRGB. PQ needs the finer grid and tetrahedra:
// its saturated colours clip inside a cell.
extern "C" const unsigned char ml_heic_cubes[];

namespace mlheic {
namespace {

constexpr int kHlgSide = 33;
constexpr int kPqSide = 57;
constexpr int kHlgBytes = kHlgSide * kHlgSide * kHlgSide * 3;
constexpr int kOutputSteps = 16383;
constexpr std::uint32_t kMaxTags = 256;
constexpr std::uint32_t kMaxCurveEntries = 65536;

// XYZ with the D50 white of the ICC connection space to linear sRGB with D65 white.
constexpr float kXyzD50ToSrgb[9] = {3.1338561f, -1.6168667f, -0.4906146f,
                                    -0.9787684f, 1.9161415f, 0.0334540f,
                                    0.0719453f, -0.2289914f, 1.4052427f};
constexpr std::array<float, 9> kP3ToSrgb = {1.224940f, -0.224940f, 0.0f,
                                            -0.042057f, 1.042057f, 0.0f,
                                            -0.019638f, -0.078636f, 1.098274f};
constexpr std::array<float, 9> kBt2020ToSrgb = {1.660491f, -0.587641f, -0.072850f,
                                                -0.124550f, 1.132900f, -0.008349f,
                                                -0.018151f, -0.100579f, 1.118730f};
constexpr std::array<float, 9> kIdentity = {1, 0, 0, 0, 1, 0, 0, 0, 1};

float clamp_unit(float value) { return std::min(1.0f, std::max(0.0f, value)); }

std::uint8_t to_byte(float value) {
  return static_cast<std::uint8_t>(clamp_unit(value) * 255.0f + 0.5f);
}

float srgb_eotf(float signal) {
  if (signal <= 0.04045f) return signal / 12.92f;
  return std::pow((signal + 0.055f) / 1.055f, 2.4f);
}

// Inverse of the BT.709, BT.601 and BT.2020 SDR camera curve.
float bt709_to_linear(float signal) {
  if (signal < 0.081f) return signal / 4.5f;
  return std::pow((signal + 0.099f) / 1.099f, 1.0f / 0.45f);
}

std::uint8_t srgb_byte(float linear) {
  static const std::array<std::uint8_t, kOutputSteps + 1> table = [] {
    std::array<std::uint8_t, kOutputSteps + 1> bytes{};
    for (int i = 0; i <= kOutputSteps; ++i) {
      const float v = static_cast<float>(i) / kOutputSteps;
      bytes[i] = to_byte(v <= 0.0031308f ? 12.92f * v
                                         : 1.055f * std::pow(v, 1.0f / 2.4f) - 0.055f);
    }
    return bytes;
  }();
  return table[static_cast<int>(clamp_unit(linear) * kOutputSteps + 0.5f)];
}

std::uint32_t be16(const std::uint8_t* at) { return at[0] << 8 | at[1]; }

std::uint32_t be32(const std::uint8_t* at) { return be16(at) << 16 | be16(at + 2); }

// s15Fixed16Number.
float fixed(const std::uint8_t* at) {
  return static_cast<float>(static_cast<std::int32_t>(be32(at)) / 65536.0);
}

bool is(const std::uint8_t* at, const char* name) { return std::memcmp(at, name, 4) == 0; }

struct Tag {
  const std::uint8_t* data = nullptr;
  std::size_t size = 0;
};

// Refuses a curve that is not finite, falls, or is flat. Clamps it to 0..1.
bool finish_curve(Colour::Curve* curve) {
  float previous = 0;
  for (std::size_t i = 0; i < curve->size(); ++i) {
    float& value = (*curve)[i];
    if (!std::isfinite(value)) return false;
    value = clamp_unit(value);
    // Rounded parametric constants leave a tiny step at the knee.
    if (i > 0 && value < previous - 0.001f) return false;
    previous = value;
  }
  return curve->back() > curve->front();
}

bool table_curve(const Tag& tag, Colour::Curve* out) {
  const std::uint32_t count = be32(tag.data + 8);
  if (count > kMaxCurveEntries || count > (tag.size - 12) / 2) return false;
  const std::uint8_t* entries = tag.data + 12;
  const float gamma = count == 1 ? be16(entries) / 256.0f : 1.0f;
  if (gamma <= 0 || gamma > 10) return false;
  for (int i = 0; i <= Colour::kSteps; ++i) {
    const float signal = static_cast<float>(i) / Colour::kSteps;
    if (count < 2) {
      (*out)[i] = std::pow(signal, gamma);
      continue;
    }
    const float at = signal * (count - 1);
    const std::uint32_t low = std::min(static_cast<std::uint32_t>(at), count - 2);
    const float a = be16(entries + 2 * low);
    const float b = be16(entries + 2 * (low + 1));
    (*out)[i] = (a + (b - a) * (at - low)) / 65535.0f;
  }
  return finish_curve(out);
}

bool parametric_curve(const Tag& tag, Colour::Curve* out) {
  static constexpr int kParameters[] = {1, 3, 4, 5, 7};
  const std::uint32_t kind = be16(tag.data + 8);
  if (kind > 4) return false;
  const int count = kParameters[kind];
  if (tag.size < 12u + 4u * count) return false;
  float p[7] = {};
  for (int i = 0; i < count; ++i) p[i] = fixed(tag.data + 12 + 4 * i);
  const float g = p[0];
  const float a = kind == 0 ? 1.0f : p[1];
  const float b = kind == 0 ? 0.0f : p[2];
  if (g <= 0 || g > 10 || a <= 0) return false;
  // Kinds 1 and 2 start the power part where a * x + b reaches zero.
  const float knee = kind == 0 ? 0.0f : kind < 3 ? -b / a : p[4];
  const float slope = kind < 3 ? 0.0f : p[3];
  const float above = kind == 2 ? p[3] : kind == 4 ? p[5] : 0.0f;
  const float below = kind == 2 ? p[3] : kind == 4 ? p[6] : 0.0f;
  for (int i = 0; i <= Colour::kSteps; ++i) {
    const float x = static_cast<float>(i) / Colour::kSteps;
    (*out)[i] = x >= knee ? std::pow(std::max(0.0f, a * x + b), g) + above : slope * x + below;
  }
  return finish_curve(out);
}

bool icc_curve(const Tag& tag, Colour::Curve* out) {
  if (tag.size < 12) return false;
  if (is(tag.data, "curv")) return table_curve(tag, out);
  if (is(tag.data, "para")) return parametric_curve(tag, out);
  return false;
}

float linear_at(const Colour::Curve& curve, float signal) {
  const float at = clamp_unit(signal) * Colour::kSteps;
  const int low = std::min(static_cast<int>(at), Colour::kSteps - 1);
  return curve[low] + (curve[low + 1] - curve[low]) * (at - low);
}

// The cell of a cube around `rgb`: byte offset of its low corner, byte step of each
// axis and the position inside the cell.
struct Cell {
  int base = 0;
  int stride[3];
  float part[3];
};

// `rgb` is inside 0..1.
template <int kSide>
Cell cell_of(const float (&rgb)[3]) {
  Cell cell{0, {3, 3 * kSide, 3 * kSide * kSide}, {}};
  for (int axis = 0; axis < 3; ++axis) {
    const float at = rgb[axis] * (kSide - 1);
    const int low = std::min(static_cast<int>(at), kSide - 2);
    cell.part[axis] = at - low;
    cell.base += low * cell.stride[axis];
  }
  return cell;
}

std::uint8_t cube_byte(float value) {
  return static_cast<std::uint8_t>(std::min(255.0f, value + 0.5f));
}

void trilinear_pixel(const std::uint8_t* cube, const float (&rgb)[3], std::uint8_t* out) {
  const Cell cell = cell_of<kHlgSide>(rgb);
  for (int channel = 0; channel < 3; ++channel) {
    float value = 0;
    for (int corner = 0; corner < 8; ++corner) {
      int index = cell.base + channel;
      float weight = 1;
      for (int axis = 0; axis < 3; ++axis) {
        const bool high = corner >> axis & 1;
        if (high) index += cell.stride[axis];
        weight *= high ? cell.part[axis] : 1 - cell.part[axis];
      }
      value += weight * cube[index];
    }
    out[channel] = cube_byte(value);
  }
}

// Walks from the low corner to the high corner, the axis with the largest fraction first.
void tetrahedral_pixel(const std::uint8_t* cube, const float (&rgb)[3], std::uint8_t* out) {
  const Cell cell = cell_of<kPqSide>(rgb);
  int first = 0;
  int second = 1;
  int third = 2;
  if (cell.part[first] < cell.part[second]) std::swap(first, second);
  if (cell.part[second] < cell.part[third]) std::swap(second, third);
  if (cell.part[first] < cell.part[second]) std::swap(first, second);
  const int one = cell.base + cell.stride[first];
  const int two = one + cell.stride[second];
  const int far = two + cell.stride[third];
  for (int channel = 0; channel < 3; ++channel) {
    out[channel] = cube_byte((1 - cell.part[first]) * cube[cell.base + channel] +
                             (cell.part[first] - cell.part[second]) * cube[one + channel] +
                             (cell.part[second] - cell.part[third]) * cube[two + channel] +
                             cell.part[third] * cube[far + channel]);
  }
}

}  // namespace

bool Colour::read_samples(const AVFrame& frame) {
  const bool jpeg = frame.format == AV_PIX_FMT_YUVJ420P;
  wide_ = frame.format == AV_PIX_FMT_YUV420P10LE;
  if (!wide_ && !jpeg && frame.format != AV_PIX_FMT_YUV420P) return false;

  // An unspecified range is limited, as H.265 infers it.
  const bool full = jpeg || frame.color_range == AVCOL_RANGE_JPEG;
  if (!full && frame.color_range != AVCOL_RANGE_MPEG &&
      frame.color_range != AVCOL_RANGE_UNSPECIFIED) {
    return false;
  }
  const int unit = wide_ ? 4 : 1;
  const float max = wide_ ? 1023.0f : 255.0f;
  luma_offset_ = full ? 0.0f : 16.0f * unit;
  luma_scale_ = 1.0f / (full ? max : 219.0f * unit);
  chroma_offset_ = 128.0f * unit;
  chroma_scale_ = 1.0f / (full ? max : 224.0f * unit);

  float kr = 0;
  float kb = 0;
  switch (frame.colorspace) {
    case AVCOL_SPC_BT470BG:
    case AVCOL_SPC_SMPTE170M:
      kr = 0.299f;
      kb = 0.114f;
      break;
    case AVCOL_SPC_BT709:
      kr = 0.2126f;
      kb = 0.0722f;
      break;
    case AVCOL_SPC_BT2020_NCL:
      kr = 0.2627f;
      kb = 0.0593f;
      break;
    default:
      return false;
  }
  const float kg = 1.0f - kr - kb;
  cr_to_r_ = 2.0f * (1.0f - kr);
  cb_to_b_ = 2.0f * (1.0f - kb);
  cb_to_g_ = cb_to_b_ * kb / kg;
  cr_to_g_ = cr_to_r_ * kr / kg;
  return true;
}

// An RGB matrix profile: three XYZ colorants and three tone curves.
bool Colour::read_icc(const std::uint8_t* data, std::size_t size) {
  if (!data || size < 132) return false;
  const std::size_t length = be32(data);
  if (length < 132 || length > size || !is(data + 36, "acsp") || !is(data + 16, "RGB ") ||
      !is(data + 20, "XYZ ")) {
    return false;
  }
  if (!is(data + 12, "mntr") && !is(data + 12, "scnr") && !is(data + 12, "spac")) return false;
  const std::uint32_t count = be32(data + 128);
  if (count > kMaxTags || count > (length - 132) / 12) return false;

  static constexpr const char* kColorants[3] = {"rXYZ", "gXYZ", "bXYZ"};
  static constexpr const char* kCurves[3] = {"rTRC", "gTRC", "bTRC"};
  // A colour manager prefers these lookup tables over the matrix.
  static constexpr const char* kTables[] = {"A2B0", "A2B1", "A2B2", "D2B0",
                                            "D2B1", "D2B2", "D2B3"};
  Tag colorants[3];
  Tag curves[3];
  const std::size_t first = 132 + 12u * count;
  for (std::uint32_t i = 0; i < count; ++i) {
    const std::uint8_t* entry = data + 132 + 12 * i;
    const std::size_t offset = be32(entry + 4);
    const std::size_t bytes = be32(entry + 8);
    if (offset < first || offset > length || bytes > length - offset) return false;
    for (const char* table : kTables) {
      if (is(entry, table)) return false;
    }
    for (int channel = 0; channel < 3; ++channel) {
      if (is(entry, kColorants[channel])) colorants[channel] = {data + offset, bytes};
      if (is(entry, kCurves[channel])) curves[channel] = {data + offset, bytes};
    }
  }

  float xyz[9];  // Rows X, Y, Z. Columns red, green, blue.
  for (int channel = 0; channel < 3; ++channel) {
    const Tag& tag = colorants[channel];
    if (tag.size < 20 || !is(tag.data, "XYZ ")) return false;
    for (int row = 0; row < 3; ++row) {
      const float value = fixed(tag.data + 8 + 4 * row);
      if (value < -1.0f || value > 2.0f) return false;
      xyz[3 * row + channel] = value;
    }
    if (!icc_curve(curves[channel], &curves_[channel])) return false;
  }
  // The colorants of a D50 profile add up to the D50 white.
  static constexpr float kWhite[3] = {0.9642f, 1.0f, 0.8249f};
  for (int row = 0; row < 3; ++row) {
    const float sum = xyz[3 * row] + xyz[3 * row + 1] + xyz[3 * row + 2];
    if (std::fabs(sum - kWhite[row]) > 0.02f) return false;
  }
  const float determinant = xyz[0] * (xyz[4] * xyz[8] - xyz[5] * xyz[7]) -
                            xyz[1] * (xyz[3] * xyz[8] - xyz[5] * xyz[6]) +
                            xyz[2] * (xyz[3] * xyz[7] - xyz[4] * xyz[6]);
  if (std::fabs(determinant) < 0.01f) return false;

  for (int row = 0; row < 3; ++row) {
    for (int column = 0; column < 3; ++column) {
      float value = 0;
      for (int k = 0; k < 3; ++k) value += kXyzD50ToSrgb[3 * row + k] * xyz[3 * k + column];
      matrix_[3 * row + column] = value;
    }
  }
  transform_ = Transform::kMatrix;
  return true;
}

bool Colour::read_nclx(const AVFrame& frame) {
  const AVColorPrimaries primaries = frame.color_primaries;
  const AVColorTransferCharacteristic transfer = frame.color_trc;
  if (transfer == AVCOL_TRC_ARIB_STD_B67 || transfer == AVCOL_TRC_SMPTE2084) {
    if (primaries != AVCOL_PRI_BT2020) return false;
    const bool pq = transfer == AVCOL_TRC_SMPTE2084;
    cube_ = ml_heic_cubes + (pq ? kHlgBytes : 0);
    transform_ = pq ? Transform::kPq : Transform::kHlg;
    return true;
  }

  const bool srgb = transfer == AVCOL_TRC_IEC61966_2_1;
  if (!srgb && transfer != AVCOL_TRC_BT709 && transfer != AVCOL_TRC_SMPTE170M &&
      transfer != AVCOL_TRC_BT2020_10 && transfer != AVCOL_TRC_BT2020_12) {
    return false;
  }
  switch (primaries) {
    case AVCOL_PRI_BT709:
      matrix_ = kIdentity;
      break;
    case AVCOL_PRI_SMPTE432:
      matrix_ = kP3ToSrgb;
      break;
    case AVCOL_PRI_BT2020:
      matrix_ = kBt2020ToSrgb;
      break;
    default:
      return false;
  }
  if (srgb && primaries == AVCOL_PRI_BT709) {
    transform_ = Transform::kNone;
    return true;
  }
  for (int i = 0; i <= kSteps; ++i) {
    const float signal = static_cast<float>(i) / kSteps;
    curves_[0][i] = srgb ? srgb_eotf(signal) : bt709_to_linear(signal);
  }
  curves_[1] = curves_[2] = curves_[0];
  transform_ = Transform::kMatrix;
  return true;
}

bool Colour::configure(const AVFrame& frame, const AVPacketSideData* icc) {
  if (!read_samples(frame)) return false;
  if (!icc) return read_nclx(frame);
  // A matrix profile cannot describe HDR, so the two descriptions conflict.
  if (frame.color_trc == AVCOL_TRC_ARIB_STD_B67 || frame.color_trc == AVCOL_TRC_SMPTE2084) {
    return false;
  }
  return read_icc(icc->data, icc->size);
}

void Colour::pixel(const AVFrame& frame, int x, int y, std::uint8_t* rgba) const {
  const auto sample = [&](int plane, int column, int row) -> float {
    const std::uint8_t* line =
        frame.data[plane] + static_cast<std::ptrdiff_t>(row) * frame.linesize[plane];
    if (!wide_) return line[column];
    std::uint16_t value;
    std::memcpy(&value, line + static_cast<std::ptrdiff_t>(column) * 2, sizeof(value));
    return value;
  };
  const float luma = (sample(0, x, y) - luma_offset_) * luma_scale_;
  const float cb = (sample(1, x / 2, y / 2) - chroma_offset_) * chroma_scale_;
  const float cr = (sample(2, x / 2, y / 2) - chroma_offset_) * chroma_scale_;
  const float rgb[3] = {clamp_unit(luma + cr_to_r_ * cr),
                        clamp_unit(luma - cb_to_g_ * cb - cr_to_g_ * cr),
                        clamp_unit(luma + cb_to_b_ * cb)};
  rgba[3] = 255;

  if (transform_ == Transform::kHlg) {
    trilinear_pixel(cube_, rgb, rgba);
    return;
  }
  if (transform_ == Transform::kPq) {
    tetrahedral_pixel(cube_, rgb, rgba);
    return;
  }
  if (transform_ == Transform::kNone) {
    for (int channel = 0; channel < 3; ++channel) rgba[channel] = to_byte(rgb[channel]);
    return;
  }
  float linear[3];
  for (int channel = 0; channel < 3; ++channel) {
    linear[channel] = linear_at(curves_[channel], rgb[channel]);
  }
  for (int row = 0; row < 3; ++row) {
    rgba[row] = srgb_byte(matrix_[3 * row] * linear[0] + matrix_[3 * row + 1] * linear[1] +
                          matrix_[3 * row + 2] * linear[2]);
  }
}

}  // namespace mlheic
