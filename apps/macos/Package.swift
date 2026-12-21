// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Switchyard",
    platforms: [.macOS(.v15)],
    products: [
        .executable(name: "Switchyard", targets: ["Switchyard"]),
        .executable(name: "FakeCore", targets: ["FakeCore"]),
    ],
    dependencies: [
        .package(url: "https://github.com/migueldeicaza/SwiftTerm", from: "1.2.0"),
    ],
    targets: [
        // Models, JSON-RPC client with reconnect, observable store. No UI.
        .target(name: "SwitchyardKit"),
        // In-process socket server that speaks docs/api.md with sample data.
        .target(name: "FakeCoreKit", dependencies: ["SwitchyardKit"]),
        .executableTarget(name: "FakeCore", dependencies: ["FakeCoreKit"]),
        .executableTarget(
            name: "Switchyard",
            dependencies: ["SwitchyardKit", .product(name: "SwiftTerm", package: "SwiftTerm")]
        ),
        .testTarget(name: "SwitchyardAppTests", dependencies: ["Switchyard", "SwitchyardKit", "FakeCoreKit"]),
        .testTarget(name: "SwitchyardKitTests", dependencies: ["SwitchyardKit", "FakeCoreKit"]),
    ]
)
