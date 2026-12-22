import AppKit
import SwiftUI
import SwitchyardKit

/// Development aid for checking the app against the real Core (scripts/run-real-core.sh).
/// `first`: create a scratch agent, approve a gated command, open the diff, then quit.
/// `second`: reopen and report whether the same agent is shown. Results go to scenario.txt.
@MainActor
enum Scenario {
    private static var log = ""
    private static func note(_ line: String, dir: String) {
        log += line + "\n"
        try? log.write(toFile: "\(dir)/scenario.txt", atomically: true, encoding: .utf8)
    }

    private static func wait(_ what: String, timeout: Double = 20, _ condition: @MainActor () async -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end { if await condition() { return true }; try? await Task.sleep(for: .milliseconds(150)) }
        return false
    }

    private static func terminalText(_ id: String, model: AppModel) -> String {
        model.terminals.terminal(for: id).view.screenText
    }

    static func run(_ name: String, model: AppModel, dir: String) async {
        if name.hasPrefix("direct-") { await DirectScenario.run(name, model: model, dir: dir); return }
        let store = model.store
        NSApp.appearance = NSAppearance(named: .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        guard await wait("core", { store.hasLoaded }) else { note("FAIL: never connected to Core", dir: dir); NSApp.terminate(nil); return }
        try? await Task.sleep(for: .seconds(1))

        if name == "second" {
            log = (try? String(contentsOfFile: "\(dir)/scenario.txt", encoding: .utf8)) ?? ""
            note("reopened: route=\(store.route.saved) tab=\(store.tab.rawValue)", dir: dir)
            if let expected = try? String(contentsOfFile: "\(dir)/agent-id.txt", encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines) {
                note(store.route == .agent(expected) ? "PASS: same agent \(expected) is selected" : "FAIL: expected agent \(expected)", dir: dir)
                note(store.tab == .diff ? "PASS: same tab (diff)" : "FAIL: tab is \(store.tab.rawValue)", dir: dir)
                try? await Task.sleep(for: .seconds(3))
                note(terminalText(expected, model: model).contains("fake agent ready") ? "PASS: terminal re-attached to the running agent" : "FAIL: terminal shows no agent output", dir: dir)
            }
            Snapshotter.capture(name: "reopened", into: dir)
            NSApp.terminate(nil)
            return
        }

        // first
        guard let session = await store.createAgent(CreateSession(name: "real-scratch", workspace: .scratch, planFirst: false)) else {
            note("FAIL: could not create the agent: \(store.toast?.message ?? "no message")", dir: dir); NSApp.terminate(nil); return
        }
        try? "\(session.id)\n".write(toFile: "\(dir)/agent-id.txt", atomically: true, encoding: .utf8)
        note("created agent \(session.id) state=\(session.state.rawValue)", dir: dir)
        store.open(agent: session.id)
        note(await wait("running", { store.session(session.id)?.state == .running }) ? "PASS: agent is running" : "FAIL: agent state \(store.session(session.id)?.state.rawValue ?? "?")", dir: dir)
        note(await wait("agent output", { terminalText(session.id, model: model).contains("fake agent ready") }) ? "PASS: terminal shows the agent" : "FAIL: no agent output in the terminal", dir: dir)
        Snapshotter.capture(name: "real-1-terminal", into: dir)

        model.terminals.terminal(for: session.id).send("run curl https://e2e.example/x\r")
        let asked = await wait("approval", { !store.pendingApprovals(for: session.id).isEmpty })
        note(asked ? "PASS: approval appeared in the app" : "FAIL: no approval appeared", dir: dir)
        try? await Task.sleep(for: .seconds(1))
        Snapshotter.capture(name: "real-2-approval", into: dir)
        if let approval = store.pendingApprovals(for: session.id).first {
            await store.decide(approvalId: approval.id, decision: .once)
            note(await wait("ran", { terminalText(session.id, model: model).contains("ran: curl") }) ? "PASS: command ran after Allow once" : "FAIL: command did not run", dir: dir)
        }

        // Give the diff something to show: a new file, marked for the diff the way git does.
        let path = store.session(session.id)?.path ?? session.path
        try? "hello from the real core run\n".write(toFile: "\(path)/notes.txt", atomically: true, encoding: .utf8)
        let git = Process()
        git.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        git.arguments = ["-C", path, "add", "-N", "notes.txt"]
        try? git.run(); git.waitUntilExit()
        store.open(agent: session.id, tab: .diff)
        try? await Task.sleep(for: .seconds(2))
        let diff = try? await store.client.diff(session.id)
        note(diff?.patch.contains("notes.txt") == true ? "PASS: diff lists notes.txt" : "FAIL: diff is \(String(describing: diff?.patch.prefix(80)))", dir: dir)
        Snapshotter.capture(name: "real-3-diff", into: dir)
        try? await Task.sleep(for: .seconds(1))
        note("quitting", dir: dir)
        NSApp.terminate(nil)
    }
}
