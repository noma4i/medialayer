// HEVC still decoder for HEIF files over FFmpeg n8.0.4 (mov demuxer, HEVC decoder).
// The container is checked before the first FFmpeg call, so other files cost no FFmpeg work.

#include "heic_read.h"

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/error.h>
#include <libavutil/mem.h>
}

#include <algorithm>
#include <array>
#include <bitset>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <memory>
#include <utility>

namespace mlheic {
namespace {

constexpr int kIoBuffer = 32 * 1024;
constexpr int kMaxSide = 16384;
constexpr size_t kMaxInput = 16 * 1024 * 1024;
constexpr unsigned int kMaxTiles = 1024;
constexpr unsigned int kMaxStreams = 2048;
constexpr int64_t kMaxTilePixels = 16 * 1024 * 1024;
// The largest HEVC coding block and the largest FFmpeg stride alignment.
constexpr int64_t kCodedAlign = 64;
constexpr std::int32_t kOne = 1 << 16;
constexpr std::int32_t kUnit = 1 << 30;
constexpr int kMaxBoxes = 4096;
// Every tile seek refills the AVIO buffer, so the budget is larger than the file.
constexpr int64_t kIoSlack = 64 * 1024 * 1024;
constexpr int kMaxIoCalls = 1 << 17;

struct Span {
  const uint8_t* data = nullptr;
  size_t size = 0;
};

uint64_t big_endian(const uint8_t* at, int bytes) {
  uint64_t value = 0;
  for (int i = 0; i < bytes; ++i) value = value << 8 | at[i];
  return value;
}

bool is(const uint8_t* at, const char* name) { return std::memcmp(at, name, 4) == 0; }

// Takes the next box off `rest`. False for a box that does not fit in it.
bool next_box(Span* rest, const uint8_t** type, Span* body) {
  if (rest->size < 8) return false;
  uint64_t size = big_endian(rest->data, 4);
  size_t header = 8;
  if (size == 1) {
    if (rest->size < 16) return false;
    size = big_endian(rest->data + 8, 8);
    header = 16;
  } else if (size == 0) {
    size = rest->size;
  }
  if (size < header || size > rest->size) return false;
  *type = rest->data + 4;
  *body = {rest->data + header, static_cast<size_t>(size) - header};
  rest->data += size;
  rest->size -= static_cast<size_t>(size);
  return true;
}

// Finds the type of the primary item. Refuses overlay items and protected primary items.
bool primary_item(Span pitm, Span iinf, bool* grid) {
  if (pitm.size < 6 || iinf.size < 6) return false;
  const int id_bytes = pitm.data[0] == 0 ? 2 : 4;
  const size_t header = iinf.data[0] == 0 ? 6 : 8;
  if (pitm.size < 4u + id_bytes || iinf.size < header) return false;
  const uint64_t primary = big_endian(pitm.data + 4, id_bytes);
  const uint64_t count = big_endian(iinf.data + 4, static_cast<int>(header - 4));
  if (count == 0 || count > kMaxStreams) return false;
  Span rest{iinf.data + header, iinf.size - header};
  bool found = false;
  for (uint64_t i = 0; i < count; ++i) {
    const uint8_t* type;
    Span item;
    if (!next_box(&rest, &type, &item) || !is(type, "infe") || item.size < 4) return false;
    if (item.data[0] < 2) return false;
    const int bytes = item.data[0] == 2 ? 2 : 4;
    if (item.size < 4u + bytes + 6) return false;
    const uint8_t* kind = item.data + 4 + bytes + 2;
    if (is(kind, "iovl")) return false;
    if (big_endian(item.data + 4, bytes) != primary) continue;
    *grid = is(kind, "grid");
    if (found || big_endian(item.data + 4 + bytes, 2) != 0 || (!*grid && !is(kind, "hvc1"))) {
      return false;
    }
    found = true;
  }
  return found;
}

bool alpha_urn(Span property) {
  static constexpr const char* kAlpha[] = {"urn:mpeg:hevc:2015:auxid:1",
                                           "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha"};
  for (const char* urn : kAlpha) {
    const size_t length = std::strlen(urn) + 1;
    if (property.size >= 4 + length && std::memcmp(property.data + 4, urn, length) == 0) {
      return true;
    }
  }
  return false;
}

bool check_properties(Span iprp) {
  int boxes = 0;
  const uint8_t* type;
  Span body, property;
  while (iprp.size > 0) {
    if (++boxes > kMaxBoxes || !next_box(&iprp, &type, &body)) return false;
    if (!is(type, "ipco")) continue;
    while (body.size > 0) {
      if (++boxes > kMaxBoxes || !next_box(&body, &type, &property)) return false;
      if (is(type, "auxC") && alpha_urn(property)) return false;
    }
  }
  return true;
}

// Camera metadata that is not a box: the signature with its NUL, then the little-endian u32
// length of the whole trailer, which ends the file.
bool camera_trailer(Span rest) {
  static constexpr char kSignature[] = "QTI Debug Metadata";
  constexpr size_t kHeader = sizeof(kSignature) + 4;
  if (rest.size < kHeader || std::memcmp(rest.data, kSignature, sizeof(kSignature)) != 0) {
    return false;
  }
  uint64_t length = 0;
  for (int i = 3; i >= 0; --i) length = length << 8 | rest.data[sizeof(kSignature) + i];
  return length == rest.size;
}

// A HEIF still: still brand first, one `meta`, no tracks, a `hvc1` or `grid` primary item.
// A camera trailer after complete `meta` and `mdat` boxes is cut off `input`.
bool check_container(Span* input, bool* grid) {
  Span file = *input;
  const uint8_t* type;
  Span body, meta, pitm, iinf;
  bool mdat = false;
  if (!next_box(&file, &type, &body) || !is(type, "ftyp") || body.size < 8) return false;
  if (!is(body.data, "heic") && !is(body.data, "heix") && !is(body.data, "heim") &&
      !is(body.data, "heis") && !is(body.data, "mif1")) {
    return false;
  }
  int boxes = 0;
  while (file.size > 0) {
    if (mdat && meta.data && camera_trailer(file)) {
      input->size -= file.size;
      break;
    }
    if (++boxes > kMaxBoxes || !next_box(&file, &type, &body)) return false;
    if (is(type, "moov") || is(type, "moof")) return false;
    if (is(type, "mdat")) mdat = true;
    if (!is(type, "meta")) continue;
    if (meta.data || body.size < 4) return false;
    meta = {body.data + 4, body.size - 4};
  }
  while (meta.size > 0) {
    if (++boxes > kMaxBoxes || !next_box(&meta, &type, &body)) return false;
    if (is(type, "pitm")) pitm = body;
    if (is(type, "iinf")) iinf = body;
    if (is(type, "iprp") && !check_properties(body)) return false;
  }
  return pitm.data && iinf.data && primary_item(pitm, iinf, grid);
}

struct Memory {
  const uint8_t* data;
  int64_t size;
  int64_t budget;
  int64_t position = 0;
  int calls = 0;
};

int read_memory(void* opaque, uint8_t* out, int wanted) {
  Memory* memory = static_cast<Memory*>(opaque);
  if (++memory->calls > kMaxIoCalls || memory->budget <= 0) return AVERROR(EIO);
  const int64_t left = memory->size - memory->position;
  if (left <= 0) return AVERROR_EOF;
  const int count = static_cast<int>(std::min<int64_t>(left, wanted));
  std::memcpy(out, memory->data + memory->position, static_cast<size_t>(count));
  memory->position += count;
  memory->budget -= count;
  return count;
}

int64_t seek_memory(void* opaque, int64_t offset, int whence) {
  Memory* memory = static_cast<Memory*>(opaque);
  if (whence & AVSEEK_SIZE) return memory->size;
  int64_t base = 0;
  switch (whence & ~AVSEEK_FORCE) {
    case SEEK_SET: break;
    case SEEK_CUR: base = memory->position; break;
    case SEEK_END: base = memory->size; break;
    default: return AVERROR(EINVAL);
  }
  if (offset < -base || offset > memory->size - base) return AVERROR(EINVAL);
  memory->position = base + offset;
  return memory->position;
}

int refuse_open(AVFormatContext*, AVIOContext**, const char*, int, AVDictionary**) {
  return AVERROR(EPERM);
}

struct Free {
  void operator()(AVIOContext* p) const {
    av_freep(&p->buffer);
    avio_context_free(&p);
  }
  void operator()(AVFormatContext* p) const { avformat_close_input(&p); }
  void operator()(AVCodecContext* p) const { avcodec_free_context(&p); }
  void operator()(AVFrame* p) const { av_frame_free(&p); }
  void operator()(AVPacket* p) const { av_packet_free(&p); }
};
using Frame = std::unique_ptr<AVFrame, Free>;
using Packets = std::array<std::unique_ptr<AVPacket, Free>, kMaxStreams>;

struct Tile {
  const AVStream* stream;
  int x;
  int y;
};

struct Layout {
  std::array<Tile, kMaxTiles> tiles;
  unsigned int count = 0;
  int tile_width = 0;
  int tile_height = 0;
  // Unrotated visible size.
  int width = 0;
  int height = 0;
  int crop_x = 0;
  int crop_y = 0;
  const AVPacketSideData* side_data = nullptr;
  int nb_side_data = 0;

  const AVPacketSideData* find(AVPacketSideDataType type) const {
    return av_packet_side_data_get(side_data, nb_side_data, type);
  }
};

bool usable_tile(const AVStream* stream) {
  const AVCodecParameters& par = *stream->codecpar;
  return stream->index >= 0 && static_cast<unsigned int>(stream->index) < kMaxStreams &&
         par.codec_type == AVMEDIA_TYPE_VIDEO && par.codec_id == AV_CODEC_ID_HEVC &&
         par.width > 0 && par.width <= kMaxSide && par.height > 0 && par.height <= kMaxSide &&
         static_cast<int64_t>(par.width) * par.height <= kMaxTilePixels;
}

// Every cell of the coded canvas holds exactly one tile, and the canvas holds the crop.
bool grid_layout(const AVFormatContext* format, Layout* layout) {
  const AVStreamGroup* group = nullptr;
  for (unsigned int i = 0; i < format->nb_stream_groups && !group; ++i) {
    const AVStreamGroup* candidate = format->stream_groups[i];
    if (candidate->type == AV_STREAM_GROUP_PARAMS_TILE_GRID &&
        (candidate->disposition & AV_DISPOSITION_DEFAULT)) {
      group = candidate;
    }
  }
  if (!group) return false;
  const AVStreamGroupTileGrid& grid = *group->params.tile_grid;
  if (grid.nb_tiles == 0 || grid.nb_tiles > kMaxTiles || grid.coded_width <= 0 ||
      grid.coded_width > kMaxSide || grid.coded_height <= 0 || grid.coded_height > kMaxSide ||
      grid.width <= 0 || grid.height <= 0 || grid.horizontal_offset < 0 ||
      grid.vertical_offset < 0 || grid.horizontal_offset > grid.coded_width - grid.width ||
      grid.vertical_offset > grid.coded_height - grid.height) {
    return false;
  }
  layout->width = grid.width;
  layout->height = grid.height;
  layout->crop_x = grid.horizontal_offset;
  layout->crop_y = grid.vertical_offset;
  layout->side_data = grid.coded_side_data;
  layout->nb_side_data = grid.nb_coded_side_data;
  if (layout->find(AV_PKT_DATA_FRAME_CROPPING)) return false;

  std::bitset<kMaxTiles> used;
  int columns = 0;
  for (unsigned int i = 0; i < grid.nb_tiles; ++i) {
    const unsigned int index = grid.offsets[i].idx;
    if (index >= group->nb_streams || !usable_tile(group->streams[index])) return false;
    const AVStream* stream = group->streams[index];
    const AVCodecParameters& par = *stream->codecpar;
    if (i == 0) {
      layout->tile_width = par.width;
      layout->tile_height = par.height;
      columns = grid.coded_width / par.width;
      const int64_t cells = static_cast<int64_t>(columns) * (grid.coded_height / par.height);
      if (grid.coded_width % par.width || grid.coded_height % par.height ||
          cells != grid.nb_tiles) {
        return false;
      }
    }
    const int x = grid.offsets[i].horizontal;
    const int y = grid.offsets[i].vertical;
    if (par.width != layout->tile_width || par.height != layout->tile_height || x < 0 || y < 0 ||
        x >= grid.coded_width || y >= grid.coded_height || x % par.width || y % par.height) {
      return false;
    }
    const int cell = y / par.height * columns + x / par.width;
    if (used[cell]) return false;
    used[cell] = true;
    layout->tiles[i] = {stream, x, y};
  }
  layout->count = grid.nb_tiles;
  return true;
}

bool single_layout(const AVFormatContext* format, Layout* layout) {
  const AVStream* primary = nullptr;
  for (unsigned int i = 0; i < format->nb_streams && !primary; ++i) {
    if (format->streams[i]->disposition & AV_DISPOSITION_DEFAULT) primary = format->streams[i];
  }
  if (!primary || !usable_tile(primary)) return false;
  const AVCodecParameters& par = *primary->codecpar;
  layout->tiles[0] = {primary, 0, 0};
  layout->count = 1;
  layout->tile_width = par.width;
  layout->tile_height = par.height;
  layout->side_data = par.coded_side_data;
  layout->nb_side_data = par.nb_coded_side_data;

  // Clean aperture: four little-endian u32 values, top, bottom, left, right.
  int64_t crop[4] = {};
  if (const AVPacketSideData* clean = layout->find(AV_PKT_DATA_FRAME_CROPPING)) {
    if (clean->size < 16) return false;
    for (int i = 0; i < 16; ++i) crop[i / 4] |= static_cast<int64_t>(clean->data[i]) << i % 4 * 8;
  }
  layout->crop_x = static_cast<int>(crop[2]);
  layout->crop_y = static_cast<int>(crop[0]);
  const int64_t width = par.width - crop[2] - crop[3];
  const int64_t height = par.height - crop[0] - crop[1];
  if (width <= 0 || height <= 0) return false;
  layout->width = static_cast<int>(width);
  layout->height = static_cast<int>(height);
  return true;
}

// One packet for each selected stream. Two tiles may name the same stream.
bool read_packets(AVFormatContext* format, const Layout& layout, size_t size, Packets* packets) {
  std::bitset<kMaxStreams> wanted;
  for (unsigned int i = 0; i < layout.count; ++i) wanted[layout.tiles[i].stream->index] = true;
  for (unsigned int i = 0; i < format->nb_streams; ++i) {
    if (i >= kMaxStreams || !wanted[i]) format->streams[i]->discard = AVDISCARD_ALL;
  }
  size_t missing = wanted.count();
  // Items may share bytes, so the sum of the packets has its own limit.
  size_t budget = 2 * size;
  for (unsigned int reads = 0; missing > 0; ++reads) {
    if (reads > 2 * kMaxStreams) return false;
    std::unique_ptr<AVPacket, Free> packet(av_packet_alloc());
    if (!packet || av_read_frame(format, packet.get()) < 0) return false;
    const int index = packet->stream_index;
    if (index < 0 || static_cast<unsigned int>(index) >= kMaxStreams || !wanted[index] ||
        (*packets)[index]) {
      continue;
    }
    if ((packet->flags & AV_PKT_FLAG_CORRUPT) || packet->size <= 0 ||
        static_cast<size_t>(packet->size) > budget) {
      return false;
    }
    budget -= static_cast<size_t>(packet->size);
    (*packets)[index] = std::move(packet);
    --missing;
  }
  return true;
}

// The pixels the decoder may need for one tile: its coded picture padded on both sides.
int64_t scratch_pixels(const Layout& layout) {
  const int64_t width = (layout.tile_width + kCodedAlign - 1) / kCodedAlign * kCodedAlign;
  const int64_t height = (layout.tile_height + kCodedAlign - 1) / kCodedAlign * kCodedAlign;
  return std::min(width * height, kMaxTilePixels);
}

// EXIF orientation of the layout, or 0 for a display matrix that is refused.
int layout_orientation(const Layout& layout, std::int32_t (&display)[9], bool* turned) {
  const AVPacketSideData* matrix = layout.find(AV_PKT_DATA_DISPLAYMATRIX);
  *turned = matrix != nullptr;
  if (!matrix) return 1;
  if (matrix->size < sizeof(display)) return 0;
  std::memcpy(display, matrix->data, sizeof(display));
  return exif_orientation(display);
}

// Orientation in the high 32 bits, scratch pixels in the low ones; 0 is a refusal.
int64_t layout_code(const Layout& layout) {
  std::int32_t display[9] = {};
  bool turned = false;
  const int64_t orientation = layout_orientation(layout, display, &turned);
  return orientation == 0 ? 0 : orientation << 32 | scratch_pixels(layout);
}

// `max_pixels` bounds the visible size only: the coded size of a parameter set is checked here.
int bounded_buffer(AVCodecContext* context, AVFrame* frame, int flags) {
  if (static_cast<int64_t>(frame->width) * frame->height > context->max_pixels) {
    return AVERROR(EINVAL);
  }
  return avcodec_default_get_buffer2(context, frame, flags);
}

// Exactly one clean frame of the declared size. The decoder lives for one tile.
Frame decode_tile(const AVCodec* codec, const AVCodecParameters& par, const AVPacket* packet,
                  int64_t max_pixels) {
  std::unique_ptr<AVCodecContext, Free> context(avcodec_alloc_context3(codec));
  if (!context || avcodec_parameters_to_context(context.get(), &par) < 0) return nullptr;
  context->err_recognition = AV_EF_EXPLODE | AV_EF_CRCCHECK;
  context->thread_count = 1;
  context->max_pixels = max_pixels;
  context->get_buffer2 = bounded_buffer;
  if (avcodec_open2(context.get(), codec, nullptr) < 0 ||
      avcodec_send_packet(context.get(), packet) < 0 ||
      avcodec_send_packet(context.get(), nullptr) < 0) {
    return nullptr;
  }
  Frame frame(av_frame_alloc());
  Frame extra(av_frame_alloc());
  if (!frame || !extra || avcodec_receive_frame(context.get(), frame.get()) < 0 ||
      avcodec_receive_frame(context.get(), extra.get()) != AVERROR_EOF) {
    return nullptr;
  }
  const bool standard = frame->format == AV_PIX_FMT_YUV420P ||
                        frame->format == AV_PIX_FMT_YUVJ420P ||
                        frame->format == AV_PIX_FMT_YUV420P10LE;
  if (!standard || (frame->flags & AV_FRAME_FLAG_CORRUPT) || frame->decode_error_flags ||
      frame->width != par.width || frame->height != par.height || !frame->data[0] ||
      !frame->data[1] || !frame->data[2]) {
    return nullptr;
  }
  return frame;
}

// The container `colr` box wins over the values of the bitstream.
void container_colour(const AVCodecParameters& par, AVFrame* frame) {
  if (frame->format == AV_PIX_FMT_YUVJ420P) frame->color_range = AVCOL_RANGE_JPEG;
  if (par.color_range != AVCOL_RANGE_UNSPECIFIED) frame->color_range = par.color_range;
  if (par.color_primaries != AVCOL_PRI_UNSPECIFIED) frame->color_primaries = par.color_primaries;
  if (par.color_trc != AVCOL_TRC_UNSPECIFIED) frame->color_trc = par.color_trc;
  if (par.color_space != AVCOL_SPC_UNSPECIFIED) frame->colorspace = par.color_space;
}

bool draw_tiles(const Layout& layout, const Packets& packets, void* user, TileFn draw) {
  const int width = layout.width;
  const int height = layout.height;
  const AVCodec* codec = avcodec_find_decoder(AV_CODEC_ID_HEVC);
  if (!codec) return false;
  const AVPacketSideData* icc = layout.find(AV_PKT_DATA_ICC_PROFILE);
  std::int32_t display[9] = {};
  bool turned = false;
  if (layout_orientation(layout, display, &turned) == 0) return false;
  const int64_t max_pixels = scratch_pixels(layout);

  int format = AV_PIX_FMT_NONE;
  for (unsigned int i = 0; i < layout.count; ++i) {
    const Tile& tile = layout.tiles[i];
    const int x = tile.x - layout.crop_x;
    const int y = tile.y - layout.crop_y;
    const int left = std::max(0, -x);
    const int top = std::max(0, -y);
    const int right = std::max(0, x + layout.tile_width - width);
    const int bottom = std::max(0, y + layout.tile_height - height);
    // A tile wholly inside the cropped border has nothing to show.
    if (left + right >= layout.tile_width || top + bottom >= layout.tile_height) continue;
    // An odd left or top cut would move 4:2:0 chroma by half a sample.
    if (left % 2 || top % 2) return false;

    const AVCodecParameters& par = *tile.stream->codecpar;
    Frame frame = decode_tile(codec, par, packets[tile.stream->index].get(), max_pixels);
    if (!frame || (format != AV_PIX_FMT_NONE && frame->format != format)) return false;
    format = frame->format;
    container_colour(par, frame.get());
    frame->crop_left = static_cast<size_t>(left);
    frame->crop_top = static_cast<size_t>(top);
    frame->crop_right = static_cast<size_t>(right);
    frame->crop_bottom = static_cast<size_t>(bottom);
    // Moves plane pointers only. No pixel copy.
    if (av_frame_apply_cropping(frame.get(), AV_FRAME_CROP_UNALIGNED) < 0) return false;

    const AVPacketSideData* profile =
        icc ? icc
            : av_packet_side_data_get(par.coded_side_data, par.nb_coded_side_data,
                                      AV_PKT_DATA_ICC_PROFILE);
    if (!draw(user, *frame, x + left, y + top, profile, turned ? display : nullptr)) return false;
  }
  return true;
}

// An opened and validated still. Members close in reverse order: format, io, memory.
struct Still {
  Memory memory{};
  std::unique_ptr<AVIOContext, Free> io;
  std::unique_ptr<AVFormatContext, Free> format;
  Layout layout;
  size_t boxed = 0;
};

// Checks the container, opens the demuxer and validates the layout. No packet is read.
bool open_still(const uint8_t* data, size_t size, Still* still) {
  bool grid = false;
  Span container{data, size};
  if (!data || size == 0 || size > kMaxInput || !check_container(&container, &grid)) return false;
  // FFmpeg and the packet budget see the boxes only, never a camera trailer.
  const size_t boxed = container.size;
  still->boxed = boxed;

  still->memory = {data, static_cast<int64_t>(boxed), 4 * static_cast<int64_t>(boxed) + kIoSlack};
  unsigned char* buffer = static_cast<unsigned char*>(av_malloc(kIoBuffer));
  if (!buffer) return false;
  still->io.reset(
      avio_alloc_context(buffer, kIoBuffer, 0, &still->memory, read_memory, nullptr, seek_memory));
  if (!still->io) {
    av_free(buffer);
    return false;
  }

  const AVInputFormat* mov = av_find_input_format("mov");
  if (!mov) return false;
  AVFormatContext* raw = avformat_alloc_context();
  if (!raw) return false;
  raw->pb = still->io.get();
  raw->flags |= AVFMT_FLAG_CUSTOM_IO;
  raw->max_streams = kMaxStreams;
  raw->io_open = refuse_open;
  // No protocols: the only allowed name does not exist.
  AVDictionary* options = nullptr;
  if (av_dict_set(&options, "protocol_whitelist", "none", 0) < 0) {
    avformat_free_context(raw);
    return false;
  }
  // A failed open frees `raw`.
  const int opened = avformat_open_input(&raw, nullptr, mov, &options);
  av_dict_free(&options);
  if (opened < 0) return false;
  still->format.reset(raw);
  return grid ? grid_layout(raw, &still->layout) : single_layout(raw, &still->layout);
}

// open_still that also requires the visible size the caller was told.
bool open_expected(const uint8_t* data, size_t size, int width, int height, Still* still) {
  return width > 0 && width <= kMaxSide && height > 0 && height <= kMaxSide &&
         open_still(data, size, still) && still->layout.width == width &&
         still->layout.height == height;
}

}  // namespace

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

std::int64_t workspace(const std::uint8_t* data, std::size_t size, int expectedWidth,
                       int expectedHeight) {
  Still still;
  if (!open_expected(data, size, expectedWidth, expectedHeight, &still)) return 0;
  return layout_code(still.layout);
}

bool dimensions(const uint8_t* data, size_t size, int* width, int* height) {
  Still still;
  if (!width || !height || !open_still(data, size, &still)) return false;
  *width = still.layout.width;
  *height = still.layout.height;
  return true;
}

bool read(const uint8_t* data, size_t size, int expectedWidth, int expectedHeight, void* user,
          TileFn draw, std::int64_t expectedLayout) {
  Still still;
  if (!draw || !open_expected(data, size, expectedWidth, expectedHeight, &still) ||
      (expectedLayout != 0 && layout_code(still.layout) != expectedLayout)) {
    return false;
  }
  Packets packets;
  return read_packets(still.format.get(), still.layout, still.boxed, &packets) &&
         draw_tiles(still.layout, packets, user, draw);
}

}  // namespace mlheic
