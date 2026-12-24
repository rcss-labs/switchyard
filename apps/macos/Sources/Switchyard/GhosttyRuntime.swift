import AppKit
import GhosttyKit
import os

/// The app's single instance of Ghostty's terminal library, with Switchyard's own settings.
/// The owner's Ghostty configuration is never read. A program may put text on the clipboard. It is not given
/// the clipboard's content, as in Terminal.app, and Switchyard sends its own desktop notifications.
@MainActor
final class GhosttyRuntime {
    static let shared = GhosttyRuntime()

    /// nil when the library could not start; terminals then show a message.
    private(set) var app: ghostty_app_t?
    /// Where copied text goes. Tests use their own.
    var pasteboard = NSPasteboard.general
    var openLink: (URL) -> Void = { NSWorkspace.shared.open($0) }
    /// The bell of every terminal. Tests count its rings instead of hearing them.
    let bell = Bell()

    /// What does not depend on the look.
    private static let settings = [
        "term = xterm-256color",
        "window-vsync = true",
        "window-padding-x = 5",
        "window-padding-y = 2",
        // One line per wheel step, as many as the fingers cover on a trackpad.
        "mouse-scroll-multiplier = precision:1,discrete:1",
        // No shortcuts of Ghostty's own. Copy, Paste and Select All come from the Edit menu.
        "keybind = clear",
        // What Terminal.app sends for these keys, where Ghostty sends something else.
        "keybind = shift+enter=text:\\x1b\\r",
        "keybind = alt+arrow_left=text:\\x1bb",
        "keybind = alt+arrow_right=text:\\x1bf",
        "clipboard-read = deny",
        "clipboard-write = allow",
        "clipboard-paste-protection = false",
        "copy-on-select = false",
        "title-report = false",
        "desktop-notifications = false",
        "progress-style = false",
        "shell-integration = none",
        "macos-auto-secure-input = false",
        "auto-update = off",
        "confirm-close-surface = false",
        "quit-after-last-window-closed = false",
    ]

    private init() {
        // Set when the app is started from a Ghostty window; they would point the library at that app.
        // Only here: Ghostty keeps a pointer to the environment, so nothing may change it later.
        unsetenv("GHOSTTY_RESOURCES_DIR")
        unsetenv("GHOSTTY_LOG")
        // Only the program name: Ghostty would take the app's own arguments for its own.
        let arguments = UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>.allocate(capacity: 2)
        arguments[0] = strdup("Switchyard")
        arguments[1] = nil
        guard ghostty_init(1, arguments) == GHOSTTY_SUCCESS, let config = Self.config(TerminalLook.current(dark: true), scale: 1) else { return }
        defer { ghostty_config_free(config) }

        var runtime = Self.callbacks()
        app = ghostty_app_new(&runtime, config)
        guard let app else { return }
        ghostty_app_set_focus(app, NSApplication.shared.isActive)

        let center = NotificationCenter.default
        for (name, active) in [(NSApplication.didBecomeActiveNotification, true), (NSApplication.didResignActiveNotification, false)] {
            center.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { if let app = GhosttyRuntime.shared.app { ghostty_app_set_focus(app, active) } }
            }
        }
        center.addObserver(forName: NSTextInputContext.keyboardSelectionDidChangeNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { if let app = GhosttyRuntime.shared.app { ghostty_app_keyboard_changed(app) } }
        }
    }

    /// The caller frees it.
    static func config(_ look: TerminalLook, scale: Double) -> ghostty_config_t? {
        // The library takes settings from files only.
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("switchyard-terminal-\(UUID().uuidString).conf")
        defer { try? FileManager.default.removeItem(at: file) }
        let text = (settings + look.settings(scale: scale)).joined(separator: "\n") + "\n"
        guard (try? text.write(to: file, atomically: true, encoding: .utf8)) != nil, let config = ghostty_config_new() else { return nil }
        ghostty_config_load_file(config, file.path)
        ghostty_config_finalize(config)
        return config
    }

    /// What Ghostty does not accept in the settings.
    static func problems(in look: TerminalLook, scale: Double) -> [String] {
        guard shared.app != nil, let config = config(look, scale: scale) else { return ["Ghostty did not start"] }
        defer { ghostty_config_free(config) }
        return (0..<ghostty_config_diagnostics_count(config)).map { String(cString: ghostty_config_get_diagnostic(config, $0).message) }
    }

    // MARK: Calls from the library

    /// Not on the main actor: the library calls from its own threads.
    private nonisolated static func callbacks() -> ghostty_runtime_config_s {
        ghostty_runtime_config_s(
            userdata: nil,
            supports_selection_clipboard: false,
            wakeup_cb: { _ in GhosttyRuntime.wakeUp() },
            action_cb: { _, target, action in GhosttyRuntime.perform(action, on: target) },
            // Pasting is done by the view, on the owner's request. Every other read is a program's.
            read_clipboard_cb: { _, _, _, _, _, _ in GHOSTTY_CLIPBOARD_READ_UNSUPPORTED },
            // Asked only about reads that were started, and none is.
            confirm_read_clipboard_cb: { _, _, _, _ in },
            write_clipboard_cb: { _, clipboard, contents, count, _ in
                GhosttyRuntime.write(contents, count: count, to: clipboard)
            },
            close_surface_cb: { _, _ in }
        )
    }

    private nonisolated static let tickPending = OSAllocatedUnfairLock(initialState: false)

    /// Comes from any thread, often many times before the main thread gets to it: one tick serves them all.
    private nonisolated static func wakeUp() {
        let alreadyPending = tickPending.withLock { pending in
            defer { pending = true }
            return pending
        }
        guard !alreadyPending else { return }
        DispatchQueue.main.async {
            tickPending.withLock { $0 = false }
            if let app = shared.app { ghostty_app_tick(app) }
        }
    }

    private nonisolated static func view(_ userdata: UnsafeMutableRawPointer?) -> GhosttyTerminalView? {
        userdata.map { Unmanaged<GhosttyTerminalView>.fromOpaque($0).takeUnretainedValue() }
    }

    /// Everything else Ghostty can ask of its app (windows, tabs, splits, updates, notifications,
    /// opening its settings) has no counterpart here; false says so.
    private nonisolated static func perform(_ action: ghostty_action_s, on target: ghostty_target_s) -> Bool {
        let view = target.tag == GHOSTTY_TARGET_SURFACE ? Self.view(ghostty_surface_userdata(target.target.surface)) : nil
        switch action.tag {
        case GHOSTTY_ACTION_SHOW_CHILD_EXITED:
            let code = Int32(bitPattern: action.action.child_exited.exit_code)
            onMain { view?.programExited(code) }
            return true
        case GHOSTTY_ACTION_OPEN_URL:
            // Always "handled": Ghostty would otherwise open it a second time.
            let link = action.action.open_url
            let text = link.url.map { String(decoding: UnsafeRawBufferPointer(start: $0, count: Int(link.len)), as: UTF8.self) }
            onMain { if let url = text.flatMap(linkURL) { shared.openLink(url) } }
            return true
        case GHOSTTY_ACTION_MOUSE_SHAPE:
            let shape = action.action.mouse_shape
            onMain { view?.pointer = shape }
            return true
        case GHOSTTY_ACTION_SCROLLBAR:
            let bar = action.action.scrollbar
            onMain { view?.hasHistory = bar.total > bar.len }
            return true
        case GHOSTTY_ACTION_RING_BELL:
            onMain { GhosttyRuntime.shared.bell.ring() }
            return true
        default:
            return false
        }
    }

    /// Ghostty reports from the main thread, except for a few that its other threads may send.
    private nonisolated static func onMain(_ work: @escaping @MainActor @Sendable () -> Void) {
        if Thread.isMainThread { MainActor.assumeIsolated(work) } else { DispatchQueue.main.async(execute: work) }
    }

    /// As Ghostty does it: what has no scheme is a file path.
    nonisolated static func linkURL(_ text: String) -> URL? {
        if let url = URL(string: text), url.scheme != nil { return url }
        guard !text.isEmpty else { return nil }
        return URL(fileURLWithPath: (text as NSString).expandingTildeInPath)
    }

    private nonisolated static func write(_ contents: UnsafePointer<ghostty_clipboard_content_s>?, count: Int,
                                          to clipboard: ghostty_clipboard_e) {
        guard clipboard == GHOSTTY_CLIPBOARD_STANDARD, let contents else { return }
        for index in 0..<count where contents[index].mime.map({ String(cString: $0) }) == "text/plain" {
            guard let data = contents[index].data else { return }
            let text = String(decoding: UnsafeRawBufferPointer(start: data, count: contents[index].len), as: UTF8.self)
            onMain { shared.copy(text) }
            return
        }
    }

    /// A copy was written since the main thread last came round.
    private var justCopied = false
    /// The newest copy after that one.
    private var laterCopy: String?

    /// Each write waits for the system's clipboard service, and one tick can bring thousands from a program that
    /// copies in a loop. The first is written at once; of the others only the newest can still be pasted.
    private func copy(_ text: String) {
        guard !justCopied else { laterCopy = text; return }
        justCopied = true
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        DispatchQueue.main.async { [self] in
            justCopied = false
            if let text = laterCopy { laterCopy = nil; copy(text) }
        }
    }
}

/// The sound of a terminal's bell, a few times a second at most as in a terminal: an agent that prints
/// bells in a loop must not make a noise without end. `play` is replaceable; it is silent while tests
/// or a screenshot run (SWITCHYARD_NO_SOUND=1, a test bundle, a snapshot directory), whatever a test replaces.
@MainActor
final class Bell {
    var maxPerSecond = 3
    var now: () -> ContinuousClock.Instant = { .now }
    var play: () -> Void = { if !Bell.isQuiet { NSSound.beep() } }

    static var isQuiet: Bool {
        let env = ProcessInfo.processInfo.environment
        return env["SWITCHYARD_NO_SOUND"] == "1" || env["SWITCHYARD_SNAPSHOT_DIR"] != nil
            || env["XCTestConfigurationFilePath"] != nil || env["XCTestBundlePath"] != nil || NSClassFromString("XCTestCase") != nil
            || Bundle.main.bundlePath.hasSuffix(".xctest") || Bundle.main.bundlePath.contains("swiftpm-testing")
            // With Xcode the test runner lies in a folder that says nothing; its own name does.
            || ProcessInfo.processInfo.processName.hasPrefix("swiftpm-testing") || ProcessInfo.processInfo.processName == "xctest"
    }
    private var recent: [ContinuousClock.Instant] = []

    /// A bell arrived. Returns whether it made a sound.
    @discardableResult
    func ring() -> Bool {
        let time = now()
        recent.removeAll { time - $0 >= .seconds(1) }
        guard recent.count < maxPerSecond else { return false }
        recent.append(time)
        play()
        return true
    }
}
