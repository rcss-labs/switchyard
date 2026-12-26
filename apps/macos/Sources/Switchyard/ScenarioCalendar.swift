import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of the calendar card under Settings, Sources, or of the row above the Inbox, for the one scene that
/// scripts/shoot-calendar.sh gives the fake Core (its --calendar) and the app (SWITCHYARD_CALENDAR_SCENE). The usual
/// and the smallest window. Every calendar and account in the fake is invented.
@MainActor
enum CalendarTour {
    static let settingsScenes: Set<String> = ["noClient", "client", "twoAccounts", "signInWaiting", "signInFailed"]

    static func run(model: AppModel, dir: String) async {
        let store = model.store
        let scene = ProcessInfo.processInfo.environment["SWITCHYARD_CALENDAR_SCENE"] ?? ""
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.0) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded || !store.calendar.supported { await wait(0.1) }
        for _ in 0..<100 where store.calendar.accounts == nil { await wait(0.1) }

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1440, height: 900), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1440, height: 900))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        func shot(_ name: String) async {
            await wait(1.4)
            Snapshotter.shootWithPopovers(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }

        // The calendar card is the last one of its page.
        func toEnd() {
            func scrolls(_ view: NSView) -> [NSScrollView] { ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrolls) }
            let pages = window.contentView.map(scrolls)?.filter { $0.frame.width > 400 } ?? []
            guard let document = pages.max(by: { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) })?.documentView else { return }
            document.scroll(NSPoint(x: 0, y: document.isFlipped ? document.frame.height : 0))
        }
        let inSettings = settingsScenes.contains(scene)

        if inSettings {
            UserDefaults.standard.set(SettingsPage.sources.rawValue, forKey: "settings.pane")
            store.route = .settings
        } else {
            store.route = .inbox
        }
        await wait()
        if inSettings { toEnd() }
        await shot("calendar-\(scene)")
        if ProcessInfo.processInfo.environment["SWITCHYARD_CALENDAR_USUAL_ONLY"] != "1" {
            window.setContentSize(NSSize(width: 960, height: 600))
            await wait(0.5)
            if inSettings { toEnd() }
            await shot("calendar-\(scene)-small")
        }
        await model.terminals.endAll()
        exit(0)
    }
}
