// swift-tools-version: 6.0

import PackageDescription

let package = Package(
  name: "MediaLayer",
  platforms: [
    .iOS(.v17),
    .tvOS(.v17),
    .macOS(.v14)
  ],
  products: [
    .library(name: "MediaLayer", targets: ["MediaLayer"]),
    .library(name: "MediaLayerUI", targets: ["MediaLayerUI"]),
    .library(name: "MediaLayerTesting", targets: ["MediaLayerTesting"]),
    .library(name: "MediaLayerCapture", targets: ["MediaLayerCapture"])
  ],
  dependencies: [
    .package(url: "https://github.com/kean/Nuke", from: "13.2.0")
  ],
  targets: [
    .binaryTarget(name: "MediaLayerBridge", path: "MediaLayerFFI.xcframework"),
    .target(
      name: "MediaLayer",
      dependencies: ["MediaLayerBridge"],
      swiftSettings: [.swiftLanguageMode(.v5)]
    ),
    .target(
      name: "MediaLayerUI",
      dependencies: [
        "MediaLayer",
        .product(name: "Nuke", package: "Nuke")
      ],
      swiftSettings: [.swiftLanguageMode(.v5)]
    ),
    .target(
      name: "MediaLayerTesting",
      dependencies: ["MediaLayer", "MediaLayerUI"],
      swiftSettings: [.swiftLanguageMode(.v5)]
    ),
    .target(
      name: "MediaLayerCapture",
      dependencies: ["MediaLayer", "MediaLayerUI"],
      swiftSettings: [.swiftLanguageMode(.v5)]
    ),
    .testTarget(
      name: "MediaLayerTests",
      dependencies: ["MediaLayer", "MediaLayerTesting"]
    ),
    .testTarget(
      name: "MediaLayerUITests",
      dependencies: ["MediaLayerUI", "MediaLayerCapture", "MediaLayer", "MediaLayerTesting"],
      resources: [.copy("Fixtures")],
      swiftSettings: [.swiftLanguageMode(.v5)]
    )
  ]
)
