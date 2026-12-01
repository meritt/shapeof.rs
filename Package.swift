// swift-tools-version: 6.4
import Foundation
import PackageDescription

let release: (url: String, checksum: String)? = (url: "https://github.com/meritt/shapeof.rs/releases/download/v0.2.0/shapeof-v0.2.0-xcframework.zip", checksum: "aebb2f99a108ef4c7e01fdd663fac60a1a4988f66fbf0b308fbc7be9c2378465")

let local = "packages/swift/ShapeOfFFI.xcframework"
let ffi: Target
if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + local) {
    ffi = .binaryTarget(name: "ShapeOfFFI", path: local)
} else if let release {
    ffi = .binaryTarget(name: "ShapeOfFFI", url: release.url, checksum: release.checksum)
} else {
    fatalError("no released ShapeOfFFI yet: build \(local) with `cargo xtask xcframework`")
}

let package = Package(
    name: "ShapeOf",
    platforms: [.macOS(.v27)],
    products: [
        .library(name: "ShapeOf", targets: ["ShapeOf"]),
    ],
    targets: [
        ffi,
        .target(name: "ShapeOf", dependencies: ["ShapeOfFFI"], path: "packages/swift/Sources/ShapeOf"),
        .testTarget(name: "ShapeOfTests", dependencies: ["ShapeOf"], path: "packages/swift/Tests/ShapeOfTests"),
    ]
)
