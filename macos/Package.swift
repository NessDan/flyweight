// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "Flyweight",
    platforms: [
        .macOS(.v13)
    ],
    products: [
        .library(name: "FlyweightCore", targets: ["FlyweightCore"]),
        .executable(name: "Flyweight", targets: ["Flyweight"])
    ],
    targets: [
        .target(
            name: "FlyweightCore",
            path: "Sources/FlyweightCore",
            linkerSettings: [
                .linkedFramework("AudioToolbox")
            ]
        ),
        .executableTarget(
            name: "Flyweight",
            dependencies: ["FlyweightCore"],
            path: "Sources/Flyweight",
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("UniformTypeIdentifiers")
            ]
        ),
        .testTarget(
            name: "FlyweightCoreTests",
            dependencies: ["FlyweightCore"],
            path: "Tests/FlyweightCoreTests"
        )
    ]
)
