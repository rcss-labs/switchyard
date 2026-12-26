import AppKit
import SwiftUI
import SwitchyardKit

/// Every quit that code starts. Quits by the owner or by macOS arrive in `AppDelegate` on their own.
@MainActor
enum AppQuit {
    enum Phase {
        case running
        /// The agents are being stopped, and for an update the new version started; the quit follows by itself.
        case leaving
        /// Everything was asked and stopped: the app goes without another question.
        case ready
    }
    static var phase = Phase.running
    /// Logout or shutdown came while a quit that the owner agreed to was stopping the agents: it is answered when that ends.
    static var systemWaits = false

    /// Quits as Cmd+Q does. The run loop starts it, never the main queue: the answer "later" makes AppKit wait in
    /// a run loop of its own, and as long as a block or a task of the main queue is what waits there, no other one
    /// runs, so the answer would never come.
    static func request() {
        RunLoop.main.perform(inModes: [.default]) { MainActor.assumeIsolated { NSApp.terminate(nil) } }
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }

    /// Waits for `work`, at most `limit`. What is not done by then is left running.
    static func within(_ limit: Duration, _ work: @escaping @MainActor () async -> Void) async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            var waiting: CheckedContinuation<Void, Never>? = continuation
            let finish = { @MainActor in waiting?.resume(); waiting = nil }
            Task { await work(); finish() }
            Task { try? await Task.sleep(for: limit); finish() }
        }
    }

    private static var sheets: (any NSObjectProtocol)?

    /// AppKit does not even ask the app to quit (Cmd+Q, the menu, logging out) while a sheet that says so is open,
    /// as every sheet does.
    static func quitThroughSheets() {
        guard sheets == nil else { return }
        sheets = NotificationCenter.default.addObserver(forName: NSWindow.willBeginSheetNotification, object: nil, queue: .main) { note in
            guard let window = note.object as? NSWindow else { return }
            // The sheet is not yet the window's when this is told.
            Task { @MainActor in window.attachedSheet?.preventsApplicationTerminationWhenModal = false }
        }
    }

    /// Everything is stopped: the logout that waited for it goes on, or else the app quits as asked.
    static func finish() {
        phase = .ready
        if systemWaits { NSApp.reply(toApplicationShouldTerminate: true) } else { request() }
    }

    /// Longer than stopping the agents and closing the terminals may take (`AppDelegate.stopAgents`).
    static var limit: TimeInterval = 22
    private static var ending = false

    /// Once the quit is agreed the app goes, even if something in it hangs. Its terminals close with it, and
    /// `yard run` then stops its agent the same way as after a crash.
    static func endAtTheLatest() {
        guard !ending else { return }
        ending = true
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + limit) { _exit(0) }
    }
}

/// The one question asked before the app goes away (Cmd+Q, the menu bar's Quit, a restart for an update,
/// logging out) while something is edited or typed and not saved or sent: a global file, a template, a comment.
/// Closing the window does not quit the app and keeps it all in memory, so it needs no question.
@MainActor
enum UnsavedEdits {
    /// What would be lost, one sentence each.
    static var unsaved: (() -> [String])?

    /// True when the app may go away now: nothing is unsaved, or the owner chose to discard.
    static func mayQuit(verb: String, gerund: String) -> Bool {
        guard let lost = unsaved?(), !lost.isEmpty else { return true }
        let alert = NSAlert()
        alert.messageText = "\(verb) with unsaved changes?"
        alert.informativeText = "\(lost.joined(separator: " ")) \(gerund) now loses \(lost.count == 1 ? "it" : "them")."
        alert.addButton(withTitle: "Keep Editing")
        alert.addButton(withTitle: "\(verb) and Discard")
        return alert.runModal() == .alertSecondButtonReturn
    }
}

extension View {
    /// What this sheet would lose if the app quit now; nil: nothing.
    func countsAsUnsaved(_ sentence: String?) -> some View { modifier(UnsavedSheet(sentence: sentence)) }
}

private struct UnsavedSheet: ViewModifier {
    @Environment(AppStore.self) private var store
    @State private var id = UUID()
    let sentence: String?

    func body(content: Content) -> some View {
        content
            .onChange(of: sentence, initial: true) { _, now in store.keepTyped(now, of: id) }
            .onDisappear { store.keepTyped(nil, of: id) }
    }
}

/// Replaces the running app by the version that was installed over it. The agents run in this app's terminals, so
/// they stop first; the new app is started only then, and Core offers them to it.
@MainActor
enum AppRelauncher {
    static func relaunch(_ model: AppModel) {
        let url = Bundle.main.bundleURL
        guard AppQuit.phase == .running, url.pathExtension == "app",
              UnsavedEdits.mayQuit(verb: "Restart", gerund: "Restarting") else { model.store.restartDidNotHappen(); return }
        AppQuit.phase = .leaving
        Task {
            // What hangs is left behind: its terminals close when this app goes, and `yard run` stops its agent then.
            await AppQuit.within(.seconds(AppQuit.limit)) {
                await model.store.stopForRestart()
                await model.terminals.endAll()
            }
            let configuration = NSWorkspace.OpenConfiguration()
            configuration.createsNewApplicationInstance = true
            configuration.activates = !BackgroundRun.isOn
            do {
                // Quit only once the new instance exists, so a failed start leaves the app running.
                _ = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
            } catch {
                AppQuit.phase = .running
                model.store.restartDidNotHappen()
                if AppQuit.systemWaits { AppQuit.finish() }
                return
            }
            AppQuit.endAtTheLatest()
            AppQuit.finish()
        }
    }
}

/// Why macOS asks the app to quit. Logout, restart and shutdown cannot wait for an answer.
enum QuitCause {
    case owner, system
    @MainActor static var current: QuitCause {
        guard let why = NSAppleEventManager.shared().currentAppleEvent?.attributeDescriptor(forKeyword: AEKeyword(kAEQuitReason))?.enumCodeValue else { return .owner }
        let system: [OSType] = [OSType(kAEShutDown), OSType(kAERestart), OSType(kAEReallyLogOut)]
        return system.contains(why) ? .system : .owner
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        AppQuit.quitThroughSheets()
        guard !BackgroundRun.isOn else { NSApp.setActivationPolicy(.prohibited); return }
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
        clearOldQuestions?()
    }

    func applicationWillTerminate(_ notification: Notification) { MainActor.assumeIsolated { withdrawQuestions?() } }

    /// The notifications of questions: an earlier run's at start, this one's at quit.
    var clearOldQuestions: (@MainActor () -> Void)?
    var withdrawQuestions: (@MainActor () -> Void)?

    /// A `switchyard://` address or an item of Spotlight.
    var openPlace: (@MainActor (OpenPlace) -> Void)?

    func application(_ application: NSApplication, open urls: [URL]) {
        MainActor.assumeIsolated { for url in urls { openPlace?(OpenPlace(address: url)) } }
    }

    func application(_ application: NSApplication, continue userActivity: NSUserActivity,
                     restorationHandler: @escaping ([any NSUserActivityRestoring]) -> Void) -> Bool {
        guard let place = SpotlightIndex.place(of: userActivity) else { return false }
        MainActor.assumeIsolated { openPlace?(place) }
        return true
    }

    /// Stops the agents and closes the terminals before the app goes away, so that their programs can end properly.
    var stopAgents: (@MainActor (QuitCause) async -> Void)?
    /// Agents are working, so the owner is asked.
    var mustAsk: (@MainActor () -> Bool)?
    /// Asks, once, as a sheet of the window (shown if it was closed): whether the owner agreed.
    var askToStop: (@MainActor () async -> Bool)?

    /// For the scenarios of the tests, which change what the owner would be asked.
    @MainActor static weak var current: AppDelegate?

    @MainActor func connect(to model: AppModel) {
        AppDelegate.current = self
        openPlace = { model.places.open($0) }
        clearOldQuestions = { model.notifier.withdrawLeftOver() }
        withdrawQuestions = { model.notifier.withdrawAll() }
        mustAsk = { model.store.quitQuestion(reason: .quit) != nil }
        askToStop = { await model.store.askToStop(for: .quit) }
        // Agents first stop the way their CLI expects (Core waits at most 10 s), then the terminals close.
        // The terminals get the time `yard run` needs to stop its agent when Core could not do it. At logout and
        // shutdown the whole wait is shorter than the 20 s the system gives.
        stopAgents = { cause in
            let began = ContinuousClock.now
            await model.store.stopAllRuns(reason: .appQuit, limit: cause == .system ? .seconds(8) : .seconds(10))
            let left = Duration.seconds(10) - (ContinuousClock.now - began)
            await model.terminals.endAll(limit: cause == .system ? max(.seconds(2), min(left, TerminalProcesses.stopLimit)) : TerminalProcesses.stopLimit)
        }
        UnsavedEdits.unsaved = { model.store.unsavedWork }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated {
            if AppQuit.phase == .ready { return .terminateNow }
            let cause = QuitCause.current
            // Logout and shutdown cannot wait for an answer: nothing is asked, the agents are stopped correctly.
            if cause == .owner {
                // A quit or restart that is under way ends the app by itself in a moment.
                guard AppQuit.phase != .leaving, UnsavedEdits.mayQuit(verb: "Quit", gerund: "Quitting") else { return .terminateCancel }
            }
            guard let stopAgents else { return .terminateNow }
            // The agents are already being stopped. Stopping them a second time at once would race the first, and
            // refusing would cancel the logout: it joins the quit and goes on when that is done.
            if cause == .system, AppQuit.phase == .leaving {
                AppQuit.systemWaits = true
                // A restart sets its own limit only once the new app has started, which may never happen.
                AppQuit.endAtTheLatest()
                return .terminateLater
            }
            if cause == .owner, mustAsk?() == true, let askToStop {
                // Not "later": AppKit would hold the whole app until the answer. The quit goes on by itself afterwards.
                Task {
                    guard await askToStop(), AppQuit.phase == .running else { return }
                    AppQuit.phase = .leaving
                    AppQuit.endAtTheLatest()
                    await stopAgents(cause)
                    AppQuit.finish()
                }
                return .terminateCancel
            }
            AppQuit.endAtTheLatest()
            Task {
                await stopAgents(cause)
                sender.reply(toApplicationShouldTerminate: true)
            }
            return .terminateLater
        }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}
