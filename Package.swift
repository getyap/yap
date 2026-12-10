// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "yap",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .executable(name: "yap", targets: ["Yap"])
    ],
    dependencies: [
        // On-device Parakeet (Core ML / Neural Engine). Traits off: ASR only, no TTS,
        // diarization, or the ~8 MB NeMo text-normalization engine.
        .package(url: "https://github.com/FluidInference/FluidAudio.git", exact: "0.18.6", traits: [])
    ],
    targets: [
        .target(
            name: "YapCore",
            path: "Sources/YapCore"
        ),
        .executableTarget(
            name: "Yap",
            dependencies: [
                "YapCore",
                .product(name: "FluidAudio", package: "FluidAudio")
            ],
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
