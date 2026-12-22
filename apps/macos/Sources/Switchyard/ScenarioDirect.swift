import AppKit
import SwiftUI
import SwitchyardKit

/// Development aid for checking the direct terminals against the real Core (scripts/run-direct.sh).
/// `direct-a`: two agents, one never shown; typing; switching; the update and quit questions.
/// `direct-b`: reopen after a quit or a crash and see what comes back. `direct-c`: wait to be killed.
/// `direct-d`: stay open while Core is killed and started again.
@MainActor
enum DirectScenario {
    private static var log = ""
    private static func note(_ line: String, dir: String) {
        log += line + "\n"
        try? log.write(toFile: "\(dir)/scenario.txt", atomically: true, encoding: .utf8)
    }

    private static func wait(timeout: Double = 25, _ condition: @MainActor () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end { if condition() { return true }; try? await Task.sleep(for: .milliseconds(150)) }
        return condition()
    }

    private static func text(_ id: String, _ model: AppModel) -> String { model.terminals.existing(id)?.view.screenText ?? "" }

    /// Answers the question of the window with the confirming button, after a picture of it.
    private static func answer(store: AppStore, dir: String, picture: String, button: Int) async {
        guard await wait(timeout: 10, { store.pendingStop != nil }) else { note("FAIL: no question was asked (\(picture))", dir: dir); return }
        try? await Task.sleep(for: .milliseconds(800))
        Snapshotter.capture(name: picture, into: dir)
        store.pendingStop?.resolve(.button(button))
    }

    static func run(_ name: String, model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        log = (try? String(contentsOfFile: "\(dir)/scenario.txt", encoding: .utf8)) ?? ""
        guard await wait({ store.hasLoaded }) else { note("FAIL \(name): never connected to Core", dir: dir); NSApp.terminate(nil); return }
        note(store.directTerminal ? "PASS \(name): Core offers direct terminals" : "FAIL \(name): Core does not offer direct_terminal", dir: dir)
        try? await Task.sleep(for: .seconds(1))
        let ids = (try? String(contentsOfFile: "\(dir)/agents.txt", encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []

        switch name {
        case "direct-a":
            var made: [Session] = []
            for n in ["alpha", "beta"] {
                if let s = await store.createAgent(CreateSession(name: n, workspace: .scratch, planFirst: false)) { made.append(s) }
            }
            guard made.count == 2 else { note("FAIL: could not create the agents: \(store.toast?.message ?? "")", dir: dir); NSApp.terminate(nil); return }
            let (a, b) = (made[0].id, made[1].id)
            try? "\(a)\n\(b)\n".write(toFile: "\(dir)/agents.txt", atomically: true, encoding: .utf8)
            store.open(agent: a)
            note(await wait({ text(a, model).contains("fake agent ready") }) ? "PASS: the shown agent runs in its terminal" : "FAIL: no output of agent A: \(text(a, model).prefix(120))", dir: dir)
            note(await wait({ text(b, model).contains("fake agent ready") }) ? "PASS: the agent that was never shown runs too" : "FAIL: agent B shows nothing: \(text(b, model).prefix(120))", dir: dir)
            if let v = model.terminals.existing(b)?.view { note(!v.isDrawing && v.window == nil ? "PASS: it is not drawing" : "FAIL: the hidden terminal draws", dir: dir) }
            note(await wait({ store.session(a)?.terminal == .live && store.session(b)?.terminal == .live }) ? "PASS: Core sees both runs as live" : "FAIL: terminal status A=\(String(describing: store.session(a)?.terminal)) B=\(String(describing: store.session(b)?.terminal))", dir: dir)
            Snapshotter.capture(name: "direct-1-terminal", into: dir)
            // The update question: the agents are working, so it names them; Cancel changes nothing.
            note(await wait({ store.workingAgents.count == 2 }) ? "PASS: both agents count as working" : "FAIL: working agents: \(store.workingAgents.map(\.id)) states \(store.sessions.filter { [a, b].contains($0.id) }.map { $0.state.rawValue })", dir: dir)
            store.previewUpdate(UpdateStatus(currentVersion: "0.1.0", available: AvailableUpdate(version: "9.9.9", notes: "", url: "", size: 1)))
            let update = Task { await store.askToStop(for: .update) }
            await answer(store: store, dir: dir, picture: "direct-3-update-question", button: 0)
            note(await update.value ? "FAIL: Cancel went on" : "PASS: Cancel on the update question changes nothing", dir: dir)
            note(await wait(timeout: 3, { store.session(a)?.terminal == .live }) ? "PASS: agents still running after Cancel" : "FAIL: agents stopped after Cancel", dir: dir)
            // Typing, and switching agents keeps each terminal's history.
            model.terminals.existing(a)?.send("hello from the owner\r")
            note(await wait({ text(a, model).contains("hello from the owner") }) ? "PASS: typing reaches the terminal" : "FAIL: typed text not shown", dir: dir)
            store.open(agent: b); try? await Task.sleep(for: .milliseconds(600))
            store.open(agent: a); try? await Task.sleep(for: .milliseconds(600))
            note(text(a, model).contains("hello from the owner") ? "PASS: switching agents kept the terminal's history" : "FAIL: history lost after switching", dir: dir)
            Snapshotter.capture(name: "direct-2-switched", into: dir)
            // Quit.
            Task { await answer(store: store, dir: dir, picture: "direct-4-quit-question", button: 1) }
            note("quitting", dir: dir)
            DispatchQueue.main.async { NSApp.terminate(nil) }

        case "direct-b", "direct-b2":
            note("\(name): states after reopening", dir: dir)
            try? await Task.sleep(for: .seconds(6))
            for id in ids {
                let s = store.session(id)
                note("  \(id): state=\(s?.state.rawValue ?? "?") reason=\(s?.waitingReason?.rawValue ?? "-") terminal=\(s?.terminal.rawValue ?? "?") interruption=\(s?.interruption?.cause.rawValue ?? "-") hasTerminal=\(model.terminals.existing(id) != nil)", dir: dir)
            }
            Snapshotter.capture(name: "\(name)-reopened", into: dir)
            for id in ids where store.session(id)?.waitingReason == .interrupted {
                store.open(agent: id)
                await store.continueSession(id)
                note(await wait({ text(id, model).contains("fake agent ready") && text(id, model).contains("resumed") }) ? "PASS: \(id) continued with its conversation" : "FAIL: \(id) did not continue: \(text(id, model).prefix(160))", dir: dir)
            }
            Snapshotter.capture(name: "\(name)-continued", into: dir)
            Task { await answer(store: store, dir: dir, picture: "\(name)-quit-question", button: 1) }
            DispatchQueue.main.async { NSApp.terminate(nil) }

        case "direct-c":
            if let first = ids.first { store.open(agent: first) }
            try? await Task.sleep(for: .seconds(4))
            try? "ready\n".write(toFile: "\(dir)/ready.txt", atomically: true, encoding: .utf8)
            try? await Task.sleep(for: .seconds(120))

        case "direct-d":
            try? "ready\n".write(toFile: "\(dir)/ready.txt", atomically: true, encoding: .utf8)
            note(await wait(timeout: 60, { store.connection != .connected }) ? "PASS: the app noticed Core went away" : "FAIL: still connected", dir: dir)
            Snapshotter.capture(name: "direct-d-disconnected", into: dir)
            note(await wait(timeout: 90, { store.connection == .connected }) ? "PASS: the app reconnected" : "FAIL: never reconnected", dir: dir)
            try? await Task.sleep(for: .seconds(8))
            for id in ids {
                let s = store.session(id)
                note("  \(id): state=\(s?.state.rawValue ?? "?") terminal=\(s?.terminal.rawValue ?? "?") hasTerminal=\(model.terminals.existing(id) != nil) exited=\(model.terminals.existing(id)?.exited ?? false)", dir: dir)
            }
            Snapshotter.capture(name: "direct-d-reconnected", into: dir)
            Task { await answer(store: store, dir: dir, picture: "direct-d-quit-question", button: 1) }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        default: note("FAIL: unknown scenario \(name)", dir: dir); NSApp.terminate(nil)
        }
    }
}
