// swift-tools-version: 6.0
import PackageDescription

// test.sh --critical: linking the app a second time, for the tests in its own process, takes longer
// than all critical tests together.
let kitTestsOnly = Context.environment["SWITCHYARD_KIT_TESTS_ONLY"] == "1"

let package = Package(
    name: "Switchyard",
    platforms: [.macOS(.v15)],
    products: [
        .executable(name: "Switchyard", targets: ["Switchyard"]),
        .executable(name: "FakeCore", targets: ["FakeCore"]),
    ],
    targets: [
        // Models, JSON-RPC client with reconnect, observable store. No UI.
        .target(name: "SwitchyardKit"),
        // Ghostty's terminal, built from its source by scripts/build-ghostty.sh.
        .binaryTarget(name: "GhosttyKit", path: ".ghostty/GhosttyKit.xcframework"),
        // In-process socket server that speaks docs/api.md with sample data.
        .target(name: "FakeCoreKit", dependencies: ["SwitchyardKit"]),
        .executableTarget(name: "FakeCore", dependencies: ["FakeCoreKit"]),
        .executableTarget(
            name: "Switchyard",
            dependencies: ["SwitchyardKit", "GhosttyKit"],
            linkerSettings: [.linkedLibrary("c++"), .linkedFramework("Carbon"), .linkedFramework("Metal"), .linkedFramework("QuartzCore")]
        ),
        .testTarget(name: "SwitchyardKitTests", dependencies: ["SwitchyardKit", "FakeCoreKit"]),
    ] + (kitTestsOnly ? [] : [
        .testTarget(name: "SwitchyardAppTests", dependencies: ["Switchyard", "SwitchyardKit", "FakeCoreKit"]),
    ])
)
