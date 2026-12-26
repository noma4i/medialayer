#ifndef MLHEIC_HEIC_READ_H_
#define MLHEIC_HEIC_READ_H_

#include <cstddef>
#include <cstdint>

extern "C" {
#include <libavcodec/packet.h>
#include <libavutil/frame.h>
}

namespace mlheic {

// Receives one decoded tile (or the whole single item).
// The frame holds visible pixels only: x, y, x + width and y + height lie inside the
// expected size. It is 8 or 10 bit 4:2:0, unrotated, and dies when the call returns.
// Colour fields carry the container nclx values when the file has them.
// `icc` is the grid or tile ICC profile, or nullptr. `display` is a 9 entry display
// matrix that the caller applies, or nullptr. A false return stops the read.
using TileFn = bool (*)(void* user, const AVFrame& frame, int x, int y,
                        const AVPacketSideData* icc, const std::int32_t* display);

// Gives the unrotated visible size that `read` accepts. Runs the same container and layout
// checks, reads no packet and allocates no pixels. Returns false on any refusal.
bool dimensions(const std::uint8_t* data, std::size_t size, int* width, int* height);

// EXIF orientation 1..8 of a 9 entry display matrix, 1 for nullptr. Returns 0 for anything
// but a rotation by quarter turns with an optional mirror.
int exif_orientation(const std::int32_t* matrix);

// Same checks as `dimensions` plus the expected size. Gives the EXIF orientation in the high
// 32 bits and the decoder scratch pixels of the largest coded tile in the low ones. Tiles
// decode one after another, so one tile is all the scratch. Returns 0 on any refusal.
std::int64_t workspace(const std::uint8_t* data, std::size_t size, int expectedWidth,
                       int expectedHeight);

// Decodes the primary HEVC still of a HEIF file: one item or one grid.
// `data` stays valid for the whole call. The expected size is the unrotated visible size.
// A nonzero `expectedLayout` is a `workspace` result: another layout is refused before any
// decoder opens. Returns false on any refusal or failure; `draw` may already have received tiles.
bool read(const std::uint8_t* data, std::size_t size, int expectedWidth, int expectedHeight,
          void* user, TileFn draw, std::int64_t expectedLayout = 0);

}  // namespace mlheic

#endif  // MLHEIC_HEIC_READ_H_
