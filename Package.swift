// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "yap",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .executable(name: "yap", targets: ["Yap"])
    ],
    targets: [
        .target(
            name: "YapCore",
            path: "Sources/YapCore"
        ),
        .executableTarget(
            name: "Yap",
            dependencies: ["YapCore"],
            path: "Sources/Yap",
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
            name: "YapTests",
            dependencies: ["YapCore"],
            path: "Tests/YapTests"
        )
    ]
)
