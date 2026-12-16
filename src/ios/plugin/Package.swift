// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "PoreaderPlugin",
    platforms: [.iOS(.v16)],
    products: [
        .library(name: "PoreaderPlugin", type: .static, targets: ["PoreaderPlugin"])
    ],
    targets: [
        .target(
            name: "PoreaderPlugin",
            path: "Sources",
            linkerSettings: [
                .linkedFramework("AVFoundation"),
                .linkedFramework("MediaPlayer"),
                .linkedFramework("UIKit")
            ]
        )
    ]
)
