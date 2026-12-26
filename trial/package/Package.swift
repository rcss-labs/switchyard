// swift-tools-version: 6.0
// Throwaway app of the launcher trial. run.sh builds it twice: as it is, and with
// -Xswiftc -DTRIAL_INTENTS, so that an error in the App Intents part cannot lose the other answers.
import PackageDescription

let package = Package(
    name: "SwitchyardTrial",
    platforms: [.macOS(.v15)],
    products: [.executable(name: "SwitchyardTrial", targets: ["SwitchyardTrial"])],
    targets: [.executableTarget(name: "SwitchyardTrial")],
    swiftLanguageModes: [.v5]
)
