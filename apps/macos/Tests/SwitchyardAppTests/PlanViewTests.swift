import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The plan screen in a real window.
@MainActor @Suite(.serialized) struct PlanViewTests {
    /// 2000 steps in 50 goals.
    private func large(_ note: String) -> Plan {
        let goals = (0..<50).map { g in
            PlanGoal("g\(g)", "Goal \(g)", done: 0, total: 40,
                     steps: (0..<40).map { PlanStep("\($0)", "Step \($0) of goal \(g)", $0 == 0 ? .running : .todo, note: $0 == 0 ? note : nil) })
        }
        return Plan(groups: [PlanGroup("v", "Version 9", goals: goals)], counts: PlanCounts(running: 50, todo: 1950))
    }

    /// Who, since when and why are never pushed out: they get a line of their own.
    @Test func aLongTitleSendsTheStatesWordsToASecondLine() {
        let store = AppStore(client: CoreClient(socketPath: "/tmp/sy-plan-none.sock"), notifier: SilentNotifier())
        func height(_ title: String) -> CGFloat {
            let step = PlanStep("a", title, .failed, since: Date(), note: "the linker was not found")
            let row = NSHostingController(rootView: PlanStepRow(goal: "g", step: step, now: Date()).environment(store))
            return row.sizeThatFits(in: CGSize(width: 500, height: 2000)).height
        }
        #expect(height(String(repeating: "Package for every desktop ", count: 6)) > height("Package") * 1.4)
    }

    /// Only All agents shows what "seen" covers: closing over one agent's page sends nothing.
    @Test(arguments: [(all: true, sent: 1), (all: false, sent: 0)])
    func closingTheWindowMovesSeen(all: Bool, sent: Int) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-plan-close-\(all)-\(getpid()).sock")
        server.state.planEnabled = true
        server.state.plan = FakeCoreState.planFixture("plan.json")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where store.plan.plan == nil { try await Task.sleep(for: .milliseconds(50)) }
        let agent = try #require(store.plan.agents.lines.first).id
        store.plan.choose(all ? PlanChoice.all : agent)
        store.route = .plan
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 600), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: PlanView().environment(store))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        try await Task.sleep(for: .milliseconds(500))
        #expect(store.plan.choice == (all ? PlanChoice.all : agent))
        #expect(server.state.planSeenCount == 0)
        window.close()
        // The whole wait when nothing is to be sent.
        for _ in 0..<40 where sent == 0 || server.state.planSeenCount < sent { try await Task.sleep(for: .milliseconds(50)) }
        #expect(server.state.planSeenCount == sent)
    }

    private func scrollView(_ view: NSView) -> NSScrollView? {
        if let found = view as? NSScrollView, (found.documentView?.frame.height ?? 0) > 2000 { return found }
        return view.subviews.lazy.compactMap { scrollView($0) }.first
    }

    @Test func anUpdateOfALongPlanIsDrawnAtOnceAndKeepsThePlace() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-plan-\(getpid()).sock")
        server.state.planEnabled = true
        server.state.plan = large("first")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where store.plan.plan == nil { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: PlanView().environment(store))
        window.setContentSize(NSSize(width: 1100, height: 700))
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(800))
        let scroll = try #require(scrollView(window.contentView!))
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 900))
        scroll.reflectScrolledClipView(scroll.contentView)
        try await Task.sleep(for: .milliseconds(500))
        let place = scroll.contentView.bounds.origin.y
        #expect(place > 500)
        let clock = ContinuousClock()
        var slowest = Duration.zero
        for n in 0..<5 {
            server.state.plan = large("update \(n)")
            let plan = try await store.client.plan()
            #expect(plan.counts.total == 2000)
            let start = clock.now
            server.broadcast(.planChanged)
            while store.plan.plan != plan, clock.now - start < .seconds(5) { try await Task.sleep(for: .milliseconds(1)) }
            window.contentView!.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            slowest = max(slowest, clock.now - start)
        }
        try await Task.sleep(for: .milliseconds(300))
        print("plan update of 2000 steps, slowest: \(slowest)")
        #expect(slowest < .seconds(1))
        #expect(scrollView(window.contentView!) === scroll)
        #expect(abs(scroll.contentView.bounds.origin.y - place) < 2)
    }
}

private struct SilentNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
