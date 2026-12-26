import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The calendar card, the row above the Inbox and the menu in every scene of the fake Core. With
/// SWITCHYARD_SNAPSHOT_DIR set, each is also written there as a picture.
@MainActor @Suite(.serialized) struct CalendarViewTests {
    private func shown(_ view: some View, _ scene: FakeCalendar.Scene, name: String, height: CGFloat,
                       check: (NSHostingController<AnyView>, AppStore) -> Void = { _, _ in }) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-calendar-\(getpid()).sock")
        server.state.offerCalendar(scene)
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoCalendarNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where store.calendar.accounts == nil || store.calendar.now == nil || store.calendar.hold == nil {
            try await Task.sleep(for: .milliseconds(50))
        }
        #expect(store.calendar.accounts != nil)
        let host = NSHostingController(rootView: AnyView(view.environment(store).frame(width: 640)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = host
        window.setContentSize(NSSize(width: 640, height: height))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(600))
        if let dir = ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DIR"] {
            Snapshotter.write(host.view, to: "\(dir)/calendar-\(name)-\(scene.rawValue).png")
        }
        check(host, store)
    }

    @Test(arguments: [FakeCalendar.Scene.noClient, .twoAccounts, .signInWaiting, .signInFailed])
    func theCardInEveryState(scene: FakeCalendar.Scene) async throws {
        try await shown(Form { CalendarCardSection() }.formStyle(.grouped), scene, name: "card", height: 800)
    }

    @Test(arguments: [FakeCalendar.Scene.meetingHeld, .manualHold, .problem, .meeting, .free])
    func theRowInEveryForm(scene: FakeCalendar.Scene) async throws {
        try await shown(HoldRow(), scene, name: "row", height: 80) { host, store in
            #expect(store.calendar.row(clock: Date()) != nil)
            #expect(host.sizeThatFits(in: NSSize(width: 640, height: 400)).height > 20)
        }
    }

    @Test(arguments: [FakeCalendar.Scene.client, .manualHold])
    func theMenuWithItsEntry(scene: FakeCalendar.Scene) async throws {
        try await shown(MenuBarView(), scene, name: "menu", height: 260) { _, store in
            #expect(store.calendar.menu?.releases == (scene == .manualHold))
        }
    }
}

private struct NoCalendarNotifier: Notifying {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {}
    func ask(_ notice: AskNotice) {}
    func withdraw(_ id: String) {}
    func tell(_ id: String, title: String, body: String, sessionId: String) {}
}
