// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "fishpr-mac",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .executable(name: "fishpr", targets: ["Fishpr"])
    ],
    targets: [
        .target(
            name: "FishprCore",
            path: "Sources/FishprCore"
        ),
        .executableTarget(
            name: "Fishpr",
            dependencies: ["FishprCore"],
            path: "Sources/Fishpr",
            resources: [
                .process("Resources")
            ],
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("Carbon"),
                .linkedFramework("ApplicationServices"),
                .linkedFramework("ServiceManagement")
            ]
        ),
        .executableTarget(
            name: "FishprTests",
            dependencies: ["FishprCore"],
            path: "Tests/FishprTests"
        )
    ]
)
