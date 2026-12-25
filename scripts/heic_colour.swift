// Generates the HLG and PQ to sRGB lookup cubes with CoreGraphics (macOS only).
//
// Usage: swift scripts/heic_colour.swift <output file>
//
// Output: RGB triples, 8 bit sRGB, 663390 bytes: the HLG cube of side 33, then the PQ
// cube of side 57. Sources are ITU-R 2100 HLG and PQ.
// Grid point i of an axis is the signal value i / (side - 1).
// Red varies fastest, then green, then blue:
// byte offset in a cube = (red + side * green + side * side * blue) * 3.
// heic_colour.cpp reads HLG trilinear and PQ tetrahedral. The checks below do the same.

import CoreGraphics
import Foundation

let hlgSide = 33
let pqSide = 57

/// 16 bit signal codes of one pixel.
struct Signal {
  let red: UInt16
  let green: UInt16
  let blue: UInt16

  var channels: [UInt16] { [red, green, blue] }
}

struct Cube {
  let side: Int
  let points: [[UInt8]]

  func index(_ red: Int, _ green: Int, _ blue: Int) -> Int { red + side * (green + side * blue) }

  func point(_ red: Int, _ green: Int, _ blue: Int) -> [UInt8] { points[index(red, green, blue)] }

  func code(_ step: Int) -> UInt16 { UInt16((Double(step) * 65535 / Double(side - 1)).rounded()) }

  func signal(_ red: Int, _ green: Int, _ blue: Int) -> Signal {
    Signal(red: code(red), green: code(green), blue: code(blue))
  }

  private func cell(_ signal: Signal) -> (base: [Int], part: [Float]) {
    let at = signal.channels.map { Float($0) / 65535 * Float(side - 1) }
    let base = at.map { min(Int($0), side - 2) }
    return (base, (0..<3).map { at[$0] - Float(base[$0]) })
  }

  private func blend(_ corners: [(offset: [Int], weight: Float)], base: [Int]) -> [UInt8] {
    (0..<3).map { channel in
      var value: Float = 0
      for (offset, weight) in corners {
        value += weight * Float(point(base[0] + offset[0], base[1] + offset[1], base[2] + offset[2])[channel])
      }
      return UInt8(min(255, value + 0.5))
    }
  }

  func trilinear(_ signal: Signal) -> [UInt8] {
    let (base, part) = cell(signal)
    let corners = (0..<8).map { corner -> (offset: [Int], weight: Float) in
      let offset = (0..<3).map { corner >> $0 & 1 }
      let weight = (0..<3).reduce(Float(1)) { $0 * (offset[$1] == 1 ? part[$1] : 1 - part[$1]) }
      return (offset, weight)
    }
    return blend(corners, base: base)
  }

  /// Walks from the low corner to the high corner, the axis with the largest fraction first.
  func tetrahedral(_ signal: Signal) -> [UInt8] {
    let (base, part) = cell(signal)
    var offset = [0, 0, 0]
    var previous: Float = 1
    var corners = [(offset: [Int], weight: Float)]()
    for axis in [0, 1, 2].sorted(by: { part[$0] > part[$1] }) {
      corners.append((offset, previous - part[axis]))
      previous = part[axis]
      offset[axis] = 1
    }
    corners.append((offset, previous))
    return blend(corners, base: base)
  }
}

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data("heic_colour: \(message)\n".utf8))
  exit(1)
}

func require(_ condition: Bool, _ message: @autoclosure () -> String) {
  if !condition { fail(message()) }
}

/// Draws 16 bit signals tagged with `source` into sRGB8. Memory row 0 is the top row on both sides.
func render(_ signals: [Signal], width: Int, height: Int, source: CGColorSpace) -> [[UInt8]] {
  require(signals.count == width * height, "raster size mismatch")
  var input = [UInt16]()
  input.reserveCapacity(signals.count * 4)
  for signal in signals {
    for code in signal.channels {
      input.append(code.littleEndian)
    }
    input.append(UInt16.max)
  }
  let layout = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue | CGBitmapInfo.byteOrder16Little.rawValue)
  let bytes = input.withUnsafeBufferPointer { Data(buffer: $0) }
  guard let provider = CGDataProvider(data: bytes as CFData),
    let image = CGImage(
      width: width, height: height, bitsPerComponent: 16, bitsPerPixel: 64, bytesPerRow: width * 8,
      space: source, bitmapInfo: layout, provider: provider, decode: nil, shouldInterpolate: false,
      intent: .defaultIntent
    ),
    let target = CGColorSpace(name: CGColorSpace.sRGB),
    let context = CGContext(
      data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
      space: target, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )
  else { fail("CoreGraphics refused the raster") }
  context.interpolationQuality = .none
  context.setShouldAntialias(false)
  context.setBlendMode(.copy)
  context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
  guard let data = context.data else { fail("the context has no pixels") }
  let pixels = data.assumingMemoryBound(to: UInt8.self)
  return (0..<signals.count).map { index in
    let offset = index / width * context.bytesPerRow + index % width * 4
    require(pixels[offset + 3] == UInt8.max, "output is not opaque")
    return [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
  }
}

/// Draws one signal alone as a flat patch and returns its single colour.
func direct(_ signal: Signal, source: CGColorSpace, label: String) -> [UInt8] {
  let patch = 8
  let flat = render(Array(repeating: signal, count: patch * patch), width: patch, height: patch, source: source)
  require(flat.allSatisfy { $0 == flat[0] }, "\(label): patch \(signal.channels) is \(Set(flat))")
  return flat[0]
}

func cube(side: Int, source: CGColorSpace, label: String) -> Cube {
  var lattice = [Signal]()
  lattice.reserveCapacity(side * side * side)
  let axis = Cube(side: side, points: [])
  for blue in 0..<side {
    for green in 0..<side {
      for red in 0..<side {
        lattice.append(axis.signal(red, green, blue))
      }
    }
  }
  let output = Cube(side: side, points: render(lattice, width: side, height: side * side, source: source))

  // Independent samples: each is drawn alone as a flat patch. A different value means
  // dithering, a wrong axis order or a vertical inversion.
  let top = side - 1
  let steps = [0, 3, 13, top / 2, 27, top]
  for blue in steps {
    for green in steps {
      for red in steps {
        let flat = direct(output.signal(red, green, blue), source: source, label: label)
        require(
          flat == output.point(red, green, blue),
          "\(label): sample \(red),\(green),\(blue) is \(flat), lattice has \(output.point(red, green, blue))"
        )
      }
    }
  }

  var previous: UInt8 = 0
  for step in 0..<side {
    let neutral = output.point(step, step, step)
    require(neutral.max()! - neutral.min()! <= 1, "\(label): neutral \(step) is tinted \(neutral)")
    require(neutral[1] >= previous, "\(label): neutral ramp falls at \(step)")
    previous = neutral[1]
  }
  require(output.point(0, 0, 0) == [0, 0, 0], "\(label): black is \(output.point(0, 0, 0))")
  require(output.point(top, top, top) == [255, 255, 255], "\(label): white is \(output.point(top, top, top))")

  let primaries = [output.point(top, 0, 0), output.point(0, top, 0), output.point(0, 0, top)]
  for (channel, colour) in primaries.enumerated() {
    require(
      (0..<3).allSatisfy { $0 == channel || colour[$0] < colour[channel] },
      "\(label): primary \(channel) is \(colour)"
    )
  }
  return output
}

/// Every channel order of three mid range levels, away from the grid points of both cubes.
let saturated: [Signal] = {
  let levels = [0.30, 0.43, 0.53].map { UInt16(($0 * 65535).rounded()) }
  let orders = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]]
  return orders.map { Signal(red: levels[$0[0]], green: levels[$0[1]], blue: levels[$0[2]]) }
}()

/// Largest channel distance between the lookup and CoreGraphics itself.
func worstError(_ signals: [Signal], source: CGColorSpace, label: String, lookup: (Signal) -> [UInt8]) -> Int {
  signals.map { signal in
    let expected = direct(signal, source: source, label: label)
    let actual = lookup(signal)
    let error = (0..<3).map { abs(Int(expected[$0]) - Int(actual[$0])) }.max()!
    print("heic_colour: \(label) patch \(signal.channels) direct \(expected) lookup \(actual)")
    return error
  }.max()!
}

require(CommandLine.arguments.count == 2, "usage: swift scripts/heic_colour.swift <output file>")
guard let hlgSpace = CGColorSpace(name: CGColorSpace.itur_2100_HLG),
  let pqSpace = CGColorSpace(name: CGColorSpace.itur_2100_PQ)
else { fail("no source colour space") }
let hlg = cube(side: hlgSide, source: hlgSpace, label: "HLG")
let pq = cube(side: pqSide, source: pqSpace, label: "PQ")

let hlgError = worstError(saturated, source: hlgSpace, label: "HLG", lookup: hlg.trilinear)
let pqError = worstError(saturated, source: pqSpace, label: "PQ", lookup: pq.tetrahedral)
// The acceptance sample: 10 bit full range YUV 503, 415, 469 of an A16 PQ still.
let a16 = Signal(red: 28161, green: 34819, blue: 20532)
let a16Error = worstError([a16], source: pqSpace, label: "PQ", lookup: pq.tetrahedral)
print("heic_colour: worst error HLG \(hlgError), PQ \(pqError), PQ A16 \(a16Error)")
require(max(pqError, a16Error) <= 16, "PQ lookup is off by \(max(pqError, a16Error))")

let lookup = Data((hlg.points + pq.points).flatMap { $0 })
require(lookup.count == 663_390, "lookup has \(lookup.count) bytes")
do {
  try lookup.write(to: URL(fileURLWithPath: CommandLine.arguments[1]), options: .atomic)
} catch {
  fail("cannot write the output: \(error)")
}
print("heic_colour: \(lookup.count) bytes written")
