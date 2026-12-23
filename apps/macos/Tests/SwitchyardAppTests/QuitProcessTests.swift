import AppKit
import Foundation
import SwiftUI
import Testing
import FakeCoreKit
import SwitchyardKit
@testable import Switchyard

/// A quit while a sheet is open, in windows that nobody sees.
@MainActor @Suite(.serialized) struct QuitSheetTests {
    private func window() -> NSWindow {
        _ = NSApplication.shared
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        return window
    }

    private func sheet() -> NSWindow {
        let sheet = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        sheet.isReleasedWhenClosed = false
        return sheet
    }

    @Test func aQuestionIsShownOnTheSheetThatIsOpen() async throws {
        let window = window(); defer { window.orderOut(nil) }
        let open = sheet()
        window.beginSheet(open, completionHandler: nil)
        defer { window.endSheet(open) }
        let presenter = SheetPresenter()
        presenter.view = window.contentView
        let question = ConfirmationQuestion(title: "Quit?", message: "", buttons: [ConfirmationButton(title: "Cancel", role: .cancel) {}])
        await presenter.present(question) {}
        try await Task.sleep(for: .milliseconds(500))
        let alert = try #require(SheetPresenter.current)
        #expect(open.attachedSheet === alert.window && alert.window.isVisible)
        #expect(question.isShown)
        presenter.closeByCode()
    }

    /// AppKit does not even ask the app to quit while a window of it has a sheet that says so, which they all do.
    @Test func aSheetDoesNotKeepTheAppFromBeingAskedToQuit() async throws {
        AppQuit.quitThroughSheets()
        let window = window(); defer { window.orderOut(nil) }
        let open = sheet()
        #expect(open.preventsApplicationTerminationWhenModal)
        window.beginSheet(open, completionHandler: nil)
        defer { window.endSheet(open) }
        try await Task.sleep(for: .milliseconds(300))
        #expect(!open.preventsApplicationTerminationWhenModal)
    }

    /// Every text view and editable field of a view.
    private func inputs(_ view: NSView) -> [NSView] {
        if view is NSTextView || (view as? NSTextField)?.isEditable == true { return [view] }
        return view.subviews.flatMap(inputs)
    }

    private func type(_ text: String, into input: NSView, of window: NSWindow) throws {
        #expect(window.makeFirstResponder(input))
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText(text, replacementRange: editor.selectedRange())
    }

    /// Cmd+Q works with a sheet open, so what was typed into it is asked about like every other unsaved text.
    @Test func whatWasTypedIntoASheetIsUnsavedWork() async throws {
        let server = FakeCoreServer(socketPath: "/tmp/sy-sheets-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = window(); defer { window.orderOut(nil) }
        func settle() async throws { try await Task.sleep(for: .milliseconds(600)) }
        func show(_ view: some View) async throws -> [NSView] {
            window.contentViewController = NSHostingController(rootView: AnyView(view.environment(store)))
            window.setContentSize(NSSize(width: 960, height: 760))
            try await settle()
            return inputs(window.contentView!)
        }
        func check(_ sheet: some View, sentence: String, typing: (([NSView]) throws -> Void)) async throws {
            let inputs = try await show(sheet)
            #expect(store.unsavedWork.isEmpty, "untouched")
            try typing(inputs)
            try await settle()
            #expect(store.unsavedWork == [sentence])
            _ = try await show(Color.clear)
            #expect(store.unsavedWork.isEmpty, "the sheet is gone")
        }

        try await check(NewAgentSheet(), sentence: "A new agent is not started.") { inputs in
            try type("Fix the alarm", into: try #require(inputs.first { $0 is NSTextView }), of: window)
        }
        let item = try #require(store.shownItem("i6"))
        try await check(SendToAgentSheet(item: item), sentence: "An agent for a ticket is not started.") { inputs in
            let branch = try #require(inputs.first { ($0 as? NSTextField)?.stringValue == BranchNaming.suggest(for: item) })
            try type("-mine", into: branch, of: window)
        }
        let plan = store.makeStartPlan(["i6", "i7"])
        try await check(StartAgentsSheet(plan: plan), sentence: "The agents you set up are not started.") { _ in
            plan.values["bug"] = "the port alarm"
        }
        let template = AgentTemplate(name: "Fix", firstPrompt: "Fix it.")
        try await check(SaveTemplateSheet(template: template), sentence: "A template is not saved.") { inputs in
            try type(" all", into: try #require(inputs.first { ($0 as? NSTextField)?.stringValue == "Fix" }), of: window)
        }
    }

    @Test func stoppingBeforeARestartIsNotWaitedForForEver() async {
        let began = ContinuousClock.now
        await AppQuit.within(.milliseconds(200)) { try? await Task.sleep(for: .seconds(20)) }
        #expect(ContinuousClock.now - began < .seconds(10))
    }
}

/// Quits that code starts, in the real program as a process of its own: only there can AppKit wait for an answer
/// that never comes. It runs without a window, focus or sound, from a throwaway bundle, against a fake Core.
@MainActor @Suite(.serialized, .timeLimit(.minutes(2))) struct QuitProcessTests {
    @Test func aQuitFromATaskStopsTheAgentsAndEndsTheApp() async throws {
        let app = try RunningApp(scenario: "quit"); defer { app.cleanUp() }
        try await app.waitForAgents()
        app.go()
        #expect(await app.isGone(within: .seconds(8)))
        #expect(app.core.state.stopAllReasons == ["app_quit"])
        #expect(app.agents.count == 2 && app.agents.allSatisfy { !isRunning($0) })
    }

    @Test func anUpdateReplacesTheAppAndStopsItsAgentsOnce() async throws {
        let app = try RunningApp(scenario: "update"); defer { app.cleanUp() }
        try await app.waitForAgents()
        let registered = app.core.state.registeredClients.count
        try app.installNewVersion()
        app.go()
        #expect(await app.isGone(within: .seconds(20)))
        #expect(await waitFor(.seconds(5)) { !app.newAppSaw.isEmpty })
        #expect(app.newAppSaw == ["agents still running: 0"], "started once, and only after the agents had stopped")
        #expect(app.core.state.stopAllReasons == ["update"])
        #expect(app.core.state.registeredClients.count == registered, "the old app asks the new Core for no agent")
        #expect(app.agents.count == 2, "no agent was started a second time")
        #expect(app.agents.allSatisfy { !isRunning($0) })
    }

    /// Without a window nobody can be asked about the working agents. The app must go on, not wait for ever.
    @Test func aQuitThatCannotAskIsCancelledAndTheNextOneWorks() async throws {
        let app = try RunningApp(scenario: "quit-twice", state: .running); defer { app.cleanUp() }
        try await app.waitForAgents()
        app.go()
        #expect(!(await app.isGone(within: .seconds(2))))
        #expect(app.windowsOnScreen == 0)
        #expect(!(await app.isGone(within: .seconds(5))))
        #expect(app.core.state.stopAllReasons.isEmpty && app.agents.allSatisfy { isRunning($0) })
        app.finishTheWork()
        app.go(again: true)
        #expect(await app.isGone(within: .seconds(8)))
        #expect(app.agents.allSatisfy { !isRunning($0) })
    }

    /// Logging out a few seconds after the owner said yes to a quit: the agents are already being stopped. The logout
    /// must wait for that, once, and then go on; it must not stop them again, nor be refused.
    @Test func aLogoutWhileAConfirmedQuitIsUnderWayJoinsIt() async throws {
        let app = try RunningApp(scenario: "quit-confirmed", state: .running); defer { app.cleanUp() }
        try await app.waitForAgents()
        app.go()
        #expect(await waitFor(.seconds(5)) { app.stops.count == 1 })
        app.logOut()
        #expect(await app.isGone(within: .seconds(12)))
        #expect(app.stops.count == 1, "stopped \(app.stops.count) times: \(app.stops)")
        #expect(app.core.state.stopAllReasons == ["app_quit"])
        #expect(app.agents.allSatisfy { !isRunning($0) })
    }

    @Test func anAppThatHangsWhileItQuitsEndsAnywayWithItsAgents() async throws {
        let app = try RunningApp(scenario: "quit-hangs"); defer { app.cleanUp() }
        try await app.waitForAgents()
        app.go()
        #expect(await app.isGone(within: .seconds(8)))
        #expect(await waitFor(.seconds(5)) { app.agents.allSatisfy { !isRunning($0) } })
    }
}

private func isRunning(_ pid: pid_t) -> Bool { kill(pid, 0) == 0 }

@MainActor private func waitFor(_ limit: Duration, _ condition: () -> Bool) async -> Bool {
    let end = ContinuousClock.now + limit
    while ContinuousClock.now < end { if condition() { return true }; try? await Task.sleep(for: .milliseconds(50)) }
    return condition()
}

@MainActor private final class RunningApp {
    let core: FakeCoreServer
    private let folder: URL, bundle: URL, scenario: String, suite: String
    private let process = Process()

    init(scenario: String, state: SessionState = .waitingOnMe) throws {
        self.scenario = scenario
        folder = URL(fileURLWithPath: "/tmp/sy-quit-\(UUID().uuidString.prefix(8))")
        bundle = folder.appendingPathComponent("Quit Test.app")
        suite = "com.rcsslabs.switchyard.quit-test.\(UUID().uuidString)"
        let programs = bundle.appendingPathComponent("Contents/MacOS"), files = FileManager.default
        try files.createDirectory(at: programs, withIntermediateDirectories: true)
        let built = Bundle(for: RunningApp.self).bundleURL.deletingLastPathComponent().appendingPathComponent("Switchyard")
        try files.copyItem(at: built, to: programs.appendingPathComponent("Switchyard"))
        let info: [String: Any] = ["CFBundleExecutable": "Switchyard", "CFBundleIdentifier": suite, "CFBundlePackageType": "APPL",
                                   "CFBundleShortVersionString": "0.1.0", "LSBackgroundOnly": true]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: bundle.appendingPathComponent("Contents/Info.plist"))
        // Stands in for `yard run`: writes down its process and ends when its terminal closes.
        let yard = folder.appendingPathComponent("yard")
        try "#!/bin/sh\necho $$ >>'\(folder.path)/agents'\nexec sleep 100\n".write(to: yard, atomically: true, encoding: .utf8)
        chmod(yard.path, 0o755)

        let now = Date()
        let sample = FakeCoreState.sample()
        let sessions = ["a", "b"].map { Session(id: $0, name: $0, agent: .claude, workspaceKind: .scratch, path: "/tmp", state: state, createdAt: now, terminal: .wanted, lastEventAt: now) }
        core = FakeCoreServer(socketPath: folder.path + "/core.sock", state: FakeCoreState(
            sessions: sessions, inbox: [], credentials: [], hosts: sample.hosts, repos: [], settings: sample.settings))
        core.state.directTerminalEnabled = true
        core.state.updateStepDelay = .milliseconds(50)
        try core.start()

        process.executableURL = programs.appendingPathComponent("Switchyard")
        process.environment = [
            "HOME": folder.path, "CFFIXED_USER_HOME": folder.path, "TMPDIR": NSTemporaryDirectory(), "PATH": "/usr/bin:/bin",
            "SWITCHYARD_BACKGROUND": "1", "SWITCHYARD_SOCKET": core.socketPath, "SWITCHYARD_YARD": yard.path, "SWITCHYARD_DEFAULTS_SUITE": suite,
            "SWITCHYARD_NO_AUTH": "1", "SWITCHYARD_NO_NOTIFICATIONS": "1", "SWITCHYARD_NO_SOUND": "1",
            "SWITCHYARD_SNAPSHOT_DIR": folder.path, "SWITCHYARD_SCENARIO": scenario,
        ]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
    }

    private func lines(_ name: String) -> [String] {
        ((try? String(contentsOf: folder.appendingPathComponent(name), encoding: .utf8)) ?? "").split(separator: "\n").map(String.init)
    }
    /// The process of every terminal the app ever started.
    var agents: [pid_t] { lines("agents").compactMap { pid_t($0) } }
    /// Every time the agents started to be stopped.
    var stops: [String] { lines("stops") }
    var newAppSaw: [String] { lines("new-app") }

    func waitForAgents() async throws { try #require(await waitFor(.seconds(30)) { agents.count == 2 }) }

    func go(again: Bool = false) { FileManager.default.createFile(atPath: "\(folder.path)/\(scenario)\(again ? "-again" : "").go", contents: nil) }

    /// What macOS sends when the owner logs out: a quit that says why.
    func logOut() {
        let target = NSAppleEventDescriptor(processIdentifier: process.processIdentifier)
        let event = NSAppleEventDescriptor(eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAEQuitApplication), targetDescriptor: target,
                                           returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        event.setAttribute(NSAppleEventDescriptor(enumCode: OSType(kAEReallyLogOut)), forKeyword: AEKeyword(kAEQuitReason))
        _ = AESendMessage(event.aeDesc, nil, AESendMode(kAENoReply), kAEDefaultTimeout)
    }

    func finishTheWork() {
        for var s in core.state.sessions { s.state = .waitingOnMe; core.broadcast(.sessionChanged(s)) }
    }

    /// The owner may be working at this Mac.
    var windowsOnScreen: Int {
        let all = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
        return all.filter { $0[kCGWindowOwnerPID as String] as? pid_t == process.processIdentifier }.count
    }

    func isGone(within limit: Duration) async -> Bool { await waitFor(limit) { !process.isRunning } }

    /// As the installer does: other files at the same place. The new "app" only writes down what still runs.
    func installNewVersion() throws {
        let program = bundle.appendingPathComponent("Contents/MacOS/Switchyard")
        try FileManager.default.removeItem(at: program)
        try """
        #!/bin/sh
        n=0
        # A program that has ended but is not collected yet (state Z) still answers kill -0.
        for pid in $(cat '\(folder.path)/agents'); do
            case "$(ps -o stat= -p "$pid")" in ''|Z*) ;; *) n=$((n + 1)) ;; esac
        done
        echo "agents still running: $n" >>'\(folder.path)/new-app'

        """.write(to: program, atomically: true, encoding: .utf8)
        chmod(program.path, 0o755)
    }

    func cleanUp() {
        if process.isRunning { kill(process.processIdentifier, SIGKILL); process.waitUntilExit() }
        core.stop()
        UserDefaults.standard.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: folder)
    }
}

private struct SilentNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
