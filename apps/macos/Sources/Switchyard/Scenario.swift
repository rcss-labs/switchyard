import AppKit
import SwiftUI
import SwitchyardKit

/// Lets a test run the real app while somebody works at this Mac: no window, no Dock or menu bar icon, no focus.
/// Only with a socket of its own, so that it can never be the owner's app.
enum BackgroundRun {
    static let isOn: Bool = {
        let env = ProcessInfo.processInfo.environment
        return env["SWITCHYARD_BACKGROUND"] == "1" && !(env["SWITCHYARD_SOCKET"] ?? "").isEmpty
    }()
}

/// Development aid for checking the app against the real Core (scripts/run-direct.sh): the scenarios are in
/// `DirectScenario`. Results go to scenario.txt.
@MainActor
enum Scenario {
    static func run(_ name: String, model: AppModel, dir: String) async {
        let store = model.store
        func wait(_ condition: @MainActor () -> Bool) async { while !condition() { try? await Task.sleep(for: .milliseconds(100)) } }
        // `<name>.go` in the output folder says when: the test first looks at the running app.
        func go(_ which: String = "") async { await wait { FileManager.default.fileExists(atPath: "\(dir)/\(name)\(which).go") } }
        switch name {
        case "quit":
            await go()
            AppQuit.request()
        case "quit-twice":
            await go()
            AppQuit.request()
            await go("-again")
            AppQuit.request()
        case "quit-hangs":
            await go()
            AppQuit.limit = 2
            AppQuit.endAtTheLatest()
            sleep(60)
        case "update":
            await go()
            await store.installUpdate()
        case "restart-after-update":
            await go()
            await wait { store.coreUpdatedTo != nil }
            store.restartApp()
        default: await DirectScenario.run(name, model: model, dir: dir)
        }
    }
}
